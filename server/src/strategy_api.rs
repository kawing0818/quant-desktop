use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{FixedOffset, Utc};
use quant_core::datasource::market_clock::MarketSession;
use quant_core::domain::{KLineData, MinuteData, Quote};
use quant_core::strategy::{
    benchmark_index_for, compute_benchmark_regimes, evaluate_live_signal_raw,
    evaluate_stock_profile, is_eligible_a_share, latest_benchmark_regime, supports_position,
    ConfidenceLevel, IntradayContext, LiveSignal, MarketRegime, SignalDebouncer, StockPosition,
    StockStrategyProfile, StrategyOverviewResponse, BENCHMARK_INDICES, MIN_BARS_FOR_BACKTEST,
    STRATEGY_ENGINE_VERSION,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::auth::{json_error, AuthUser};
use crate::db::ServerDb;
use crate::state::AppState;

const DAILY_BARS_FETCH_COUNT: u32 = 360;
const MAX_CONCURRENT_FETCHES: usize = 4;

fn beijing_today_dash() -> String {
    let offset = FixedOffset::east_opt(8 * 3600).expect("UTC+8 valid");
    Utc::now()
        .with_timezone(&offset)
        .format("%Y-%m-%d")
        .to_string()
}

fn beijing_now_iso() -> String {
    let offset = FixedOffset::east_opt(8 * 3600).expect("UTC+8 valid");
    Utc::now()
        .with_timezone(&offset)
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
}

pub fn sym_key(market: &str, code: &str) -> String {
    format!("{}:{}", market, code)
}

#[derive(Default)]
struct EngineInner {
    /// `"CN:sh600519"` -> `(bars, updated_day_bj)`
    daily_bars: HashMap<String, (Vec<KLineData>, String)>,
    /// `"CN:sh600519"` -> `(profile, updated_day_bj)`
    profiles: HashMap<String, (StockStrategyProfile, String)>,
    /// `"sh000001"` -> `(date -> regime, updated_day_bj)`
    benchmark_regimes: HashMap<String, (HashMap<String, MarketRegime>, String)>,
    /// `"sh000001"` -> latest regime
    benchmark_latest: HashMap<String, MarketRegime>,
    /// Per-user anti-flicker signal debouncers
    debouncers: HashMap<i64, SignalDebouncer>,
    /// Symbols currently being fetched/analyzed in background
    in_flight: HashSet<String>,
}

/// Server-side shared A-share strategy backtest & real-time signal service.
///
/// Daily K-lines and 1-year `StockStrategyProfile`s are symbol-scoped and shared
/// across users (persisted to SQLite + cached in memory), while positions and
/// anti-flicker debouncers remain user-scoped.
pub struct ServerStrategyEngine {
    db: Arc<ServerDb>,
    inner: Mutex<EngineInner>,
    fetch_sem: Arc<Semaphore>,
}

impl ServerStrategyEngine {
    pub fn new(db: Arc<ServerDb>) -> Self {
        let engine = Self {
            db,
            inner: Mutex::new(EngineInner::default()),
            fetch_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES)),
        };
        engine.restore_from_db();
        engine
    }

    fn restore_from_db(&self) {
        let klines = self.db.get_all_strategy_daily_klines().unwrap_or_default();
        let profiles = self.db.get_all_strategy_profiles().unwrap_or_default();

        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for (code, market, bars, updated_day) in klines {
            let key = sym_key(&market, &code);
            if BENCHMARK_INDICES.iter().any(|(c, _)| *c == code.as_str()) {
                let series = compute_benchmark_regimes(&bars);
                let latest = latest_benchmark_regime(&bars);
                st.benchmark_regimes
                    .insert(code.clone(), (series, updated_day.clone()));
                st.benchmark_latest.insert(code.clone(), latest);
            }
            st.daily_bars.insert(key, (bars, updated_day));
        }
        for (profile, updated_day) in profiles {
            let key = sym_key(&profile.market, &profile.code);
            st.profiles.insert(key, (profile, updated_day));
        }
    }

    /// Non-blocking warm-up called from `/api/ticker/feed` so 2s polling never stalls.
    pub fn ensure_warmup_background(
        self: &Arc<Self>,
        state: &AppState,
        entries: Vec<(String, String, String)>,
    ) {
        let today = beijing_today_dash();
        let mut to_run: Vec<(String, String, String)> = Vec::new();
        {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            for (code, market, name) in entries {
                if !is_eligible_a_share(&code, &market) {
                    continue;
                }
                let key = sym_key(&market, &code);
                let fresh = st
                    .profiles
                    .get(&key)
                    .map(|(p, day)| {
                        day == &today
                            && p.bar_count >= MIN_BARS_FOR_BACKTEST
                            && p.engine_version == STRATEGY_ENGINE_VERSION
                    })
                    .unwrap_or(false)
                    && st
                        .daily_bars
                        .get(&key)
                        .map(|(b, day)| day == &today && b.len() >= MIN_BARS_FOR_BACKTEST)
                        .unwrap_or(false);
                if fresh || st.in_flight.contains(&key) {
                    continue;
                }
                st.in_flight.insert(key);
                to_run.push((code, market, name));
            }
        }
        if to_run.is_empty() {
            return;
        }

        let engine = Arc::clone(self);
        let st_clone = state.clone();
        tokio::spawn(async move {
            engine.ensure_benchmarks(&st_clone, false).await;
            let mut handles = Vec::with_capacity(to_run.len());
            for (code, market, name) in to_run {
                let eng = Arc::clone(&engine);
                let app = st_clone.clone();
                handles.push(tokio::spawn(async move {
                    let key = sym_key(&market, &code);
                    let _ = eng.analyze_single(&app, &code, &market, &name, false).await;
                    let mut guard = eng.inner.lock().unwrap_or_else(|e| e.into_inner());
                    guard.in_flight.remove(&key);
                }));
            }
            for h in handles {
                let _ = h.await;
            }
        });
    }

    /// Analyze a batch of symbols with bounded concurrency, awaiting completion.
    pub async fn ensure_analyzed(
        self: &Arc<Self>,
        state: &AppState,
        entries: &[(String, String, String)],
        force: bool,
    ) {
        self.ensure_benchmarks(state, force).await;

        let today = beijing_today_dash();
        let mut pending: Vec<(String, String, String)> = Vec::new();
        {
            let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            for (code, market, name) in entries {
                if !is_eligible_a_share(code, market) {
                    continue;
                }
                let key = sym_key(market, code);
                if !force {
                    let fresh = st
                        .profiles
                        .get(&key)
                        .map(|(p, day)| {
                            day == &today
                                && p.bar_count >= MIN_BARS_FOR_BACKTEST
                                && p.engine_version == STRATEGY_ENGINE_VERSION
                        })
                        .unwrap_or(false)
                        && st
                            .daily_bars
                            .get(&key)
                            .map(|(b, day)| day == &today && b.len() >= MIN_BARS_FOR_BACKTEST)
                            .unwrap_or(false);
                    if fresh {
                        continue;
                    }
                }
                pending.push((code.clone(), market.clone(), name.clone()));
            }
        }

        if pending.is_empty() {
            return;
        }

        let mut handles = Vec::with_capacity(pending.len());
        for (code, market, name) in pending {
            let eng = Arc::clone(self);
            let app = state.clone();
            handles.push(tokio::spawn(async move {
                let _ = eng.analyze_single(&app, &code, &market, &name, force).await;
            }));
        }
        for h in handles {
            let _ = h.await;
        }
    }

    async fn ensure_benchmarks(&self, state: &AppState, force: bool) {
        let today = beijing_today_dash();
        let missing: Vec<&'static str> = {
            let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            BENCHMARK_INDICES
                .iter()
                .map(|&(code, _)| code)
                .filter(|&code| {
                    force
                        || st
                            .benchmark_regimes
                            .get(code)
                            .map(|(m, day)| day != &today || m.is_empty())
                            .unwrap_or(true)
                })
                .collect()
        };

        if missing.is_empty() {
            return;
        }

        for code in missing {
            let _permit = self.fetch_sem.acquire().await;
            let bars = fetch_daily_kline_with_fallback(state, code, "CN").await;
            if bars.len() >= 25 {
                let series = compute_benchmark_regimes(&bars);
                let latest = latest_benchmark_regime(&bars);
                let _ = self.db.upsert_strategy_daily_kline(code, "CN", &bars, &today);
                let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                st.daily_bars
                    .insert(sym_key("CN", code), (bars, today.clone()));
                st.benchmark_regimes
                    .insert(code.to_string(), (series, today.clone()));
                st.benchmark_latest.insert(code.to_string(), latest);
            }
        }
    }

    pub async fn analyze_single(
        &self,
        state: &AppState,
        code: &str,
        market: &str,
        name: &str,
        force: bool,
    ) -> Option<StockStrategyProfile> {
        if !is_eligible_a_share(code, market) {
            return None;
        }

        let today = beijing_today_dash();
        let key = sym_key(market, code);

        if !force {
            let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((profile, day)) = st.profiles.get(&key) {
                if day == &today && profile.bar_count >= MIN_BARS_FOR_BACKTEST {
                    return Some(profile.clone());
                }
            }
        }

        let _permit = self.fetch_sem.acquire().await;
        let fetched = fetch_daily_kline_with_fallback(state, code, market).await;
        let bars = if fetched.len() >= 30 {
            let _ = self
                .db
                .upsert_strategy_daily_kline(code, market, &fetched, &today);
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.daily_bars
                .insert(key.clone(), (fetched.clone(), today.clone()));
            fetched
        } else {
            let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.daily_bars
                .get(&key)
                .map(|(b, _)| b.clone())
                .unwrap_or(fetched)
        };

        if bars.is_empty() {
            return None;
        }

        let bench_code = benchmark_index_for(code);
        let bench_map = {
            let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.benchmark_regimes
                .get(bench_code)
                .map(|(m, _)| m.clone())
                .unwrap_or_default()
        };

        let profile = evaluate_stock_profile(
            code,
            market,
            name,
            &bars,
            &bench_map,
            beijing_now_iso(),
        );
        let _ = self.db.upsert_strategy_profile(&profile, &today);
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.profiles
            .insert(key, (profile.clone(), today));
        Some(profile)
    }

    pub fn get_cached_profile(&self, code: &str, market: &str) -> Option<StockStrategyProfile> {
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.profiles
            .get(&sym_key(market, code))
            .map(|(p, _)| p.clone())
    }

    pub fn get_benchmark_regimes(&self) -> HashMap<String, MarketRegime> {
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.benchmark_latest.clone()
    }

    pub fn is_analyzing_any(&self, keys: &[String]) -> (bool, usize) {
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let mut in_prog = 0usize;
        for k in keys {
            if st.in_flight.contains(k) {
                in_prog += 1;
            }
        }
        (in_prog > 0, in_prog)
    }

    /// Evaluate real-time signals for a user's eligible A-shares strictly in memory.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_live_signals_for_user(
        &self,
        user_id: i64,
        entries: &[(String, String, String)],
        quote_map: &HashMap<String, Quote>,
        positions_map: &HashMap<String, StockPosition>,
        market_up: u32,
        market_down: u32,
        volume_ratios: &HashMap<String, f64>,
        vwap_map: &HashMap<String, f64>,
        immediate: bool,
    ) -> HashMap<String, LiveSignal> {
        let today = beijing_today_dash();
        let now_ts = Utc::now().timestamp();
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());

        // Snapshot needed immutable inputs before borrowing debouncer mutably
        let mut eval_inputs = Vec::new();
        for (code, market, name) in entries {
            if !is_eligible_a_share(code, market) {
                continue;
            }
            let key = sym_key(market, code);
            let Some(quote) = quote_map.get(&key) else {
                continue;
            };
            let Some((profile, _)) = st.profiles.get(&key) else {
                continue;
            };
            let Some((bars, _)) = st.daily_bars.get(&key) else {
                continue;
            };
            let bench_regime = st.benchmark_latest.get(benchmark_index_for(code)).copied();
            let active_open = profile
                .best_eval()
                .and_then(|e| e.active_open_trade.clone());

            eval_inputs.push((
                key,
                code.clone(),
                market.clone(),
                if quote.name.is_empty() {
                    name.clone()
                } else {
                    quote.name.clone()
                },
                bars.clone(),
                quote.clone(),
                profile.best_strategy,
                profile.confidence,
                profile.win_rate,
                profile.oos_win_rate,
                active_open,
                bench_regime,
            ));
        }

        let debouncer = st
            .debouncers
            .entry(user_id)
            .or_insert_with(|| SignalDebouncer::new(3, 45));

        let mut out = HashMap::with_capacity(eval_inputs.len());
        for (
            key,
            code,
            market,
            name,
            bars,
            quote,
            best_strategy,
            confidence,
            win_rate,
            oos_win_rate,
            active_open,
            bench_regime,
        ) in eval_inputs
        {
            let pos = positions_map.get(&key);
            let ctx = IntradayContext {
                today_date: today.clone(),
                benchmark_regime: bench_regime,
                market_up,
                market_down,
                volume_ratio: volume_ratios.get(&key).copied(),
                vwap: vwap_map.get(&key).copied(),
            };
            let raw = evaluate_live_signal_raw(
                &code,
                &market,
                &name,
                &bars,
                &quote,
                best_strategy,
                confidence,
                win_rate,
                oos_win_rate,
                active_open.as_ref(),
                pos,
                &ctx,
                now_ts,
            );
            let stable = if immediate {
                debouncer.apply_immediate(&key, raw)
            } else {
                debouncer.update(&key, raw)
            };
            out.insert(key, stable);
        }
        out
    }
}

async fn fetch_daily_kline_with_fallback(
    state: &AppState,
    code: &str,
    market: &str,
) -> Vec<KLineData> {
    let active_name = state.ds_manager.active_name();
    let mut best = Vec::new();
    if let Some(src) = state.ds_manager.get_source(&active_name) {
        if let Ok(bars) = src
            .fetch_kline(code, market, "daily", None, Some(DAILY_BARS_FETCH_COUNT))
            .await
        {
            if bars.len() >= MIN_BARS_FOR_BACKTEST {
                return bars;
            }
            best = bars;
        }
    }
    for (name, src) in state.ds_manager.all_sources() {
        if name == active_name {
            continue;
        }
        if let Ok(bars) = src
            .fetch_kline(code, market, "daily", None, Some(DAILY_BARS_FETCH_COUNT))
            .await
        {
            if bars.len() > best.len() {
                best = bars;
                if best.len() >= MIN_BARS_FOR_BACKTEST {
                    return best;
                }
            }
        }
    }
    best
}

pub fn compute_vwap_from_bars(bars: &[MinuteData]) -> Option<f64> {
    let mut pv = 0.0_f64;
    let mut vol = 0.0_f64;
    for b in bars {
        if b.price.is_finite() && b.price > 0.0 && b.volume > 0 {
            let v = b.volume as f64;
            pv += b.price * v;
            vol += v;
        }
    }
    (vol > 0.0).then_some(pv / vol)
}

// ── Shared Sync Payload Parsers ──

#[derive(Debug, Clone)]
pub struct UserWatchItem {
    pub code: String,
    pub market: String,
    pub name: String,
}

pub fn extract_user_watchlist(payload: Option<&serde_json::Value>) -> Vec<UserWatchItem> {
    let raw_items = payload
        .and_then(|p| {
            p.pointer("/watchlist/items")
                .or_else(|| p.get("items"))
                .and_then(|v| v.as_array())
        })
        .cloned()
        .unwrap_or_default();

    raw_items
        .into_iter()
        .filter_map(|v| {
            let code = v.get("code")?.as_str()?.trim().to_string();
            if code.is_empty() {
                return None;
            }
            let market = v
                .get("market")
                .and_then(|m| m.as_str())
                .unwrap_or("CN")
                .trim()
                .to_string();
            let name = v
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or(&code)
                .to_string();
            Some(UserWatchItem { code, market, name })
        })
        .collect()
}

pub fn extract_user_positions(payload: Option<&serde_json::Value>) -> Vec<StockPosition> {
    let Some(arr) = payload
        .and_then(|p| p.get("positions"))
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| serde_json::from_value::<StockPosition>(v.clone()).ok())
        .filter(|p| !p.code.trim().is_empty() && p.cost_price.is_finite() && p.cost_price > 0.0)
        .collect()
}

// ── REST Payloads & Handlers ──

#[derive(Debug, Serialize)]
pub struct MobileStrategyBundle {
    pub overview: StrategyOverviewResponse,
    pub signals: Vec<LiveSignal>,
    pub positions: Vec<StockPosition>,
}

#[derive(Debug, Serialize)]
pub struct MobileStockStrategyDetail {
    pub profile: Option<StockStrategyProfile>,
    pub signal: Option<LiveSignal>,
    pub position: Option<StockPosition>,
}

#[derive(Debug, Deserialize)]
pub struct DetailQuery {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RefreshReq {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub market: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertPositionReq {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
    pub cost_price: f64,
    #[serde(default)]
    pub quantity: Option<f64>,
    #[serde(default)]
    pub stop_loss_pct: Option<f64>,
    #[serde(default)]
    pub take_profit_pct: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct PositionMutateResp {
    pub version: i64,
    pub position: Option<StockPosition>,
    pub signal: Option<LiveSignal>,
}

fn default_market() -> String {
    "CN".to_string()
}

async fn fetch_quotes_for_entries(
    state: &AppState,
    entries: &[(String, String, String)],
) -> HashMap<String, Quote> {
    let mut by_market: HashMap<String, Vec<String>> = HashMap::new();
    for (code, market, _) in entries {
        by_market
            .entry(market.clone())
            .or_default()
            .push(code.clone());
    }
    let Some(source) = state.ds_manager.active_source() else {
        return HashMap::new();
    };
    let mut map = HashMap::new();
    for (mkt, mut codes) in by_market {
        codes.sort();
        codes.dedup();
        if codes.is_empty() {
            continue;
        }
        if let Ok(list) = source.fetch_realtime(&codes, &mkt).await {
            for q in list {
                map.insert(sym_key(&q.market, &q.code), q);
            }
        }
    }
    map
}

fn read_cached_breadth(state: &AppState, session: MarketSession) -> (u32, u32) {
    let max_age = Duration::from_secs(session.overview_interval().max(60));
    state
        .overview_client
        .cached_summary(max_age)
        .map(|s| (s.up, s.down))
        .unwrap_or((0, 0))
}

async fn build_user_strategy_bundle(
    state: &AppState,
    user_id: i64,
    force: bool,
    single_target: Option<(String, String)>,
) -> MobileStrategyBundle {
    let payload_val = state
        .db
        .get_sync_snapshot(user_id)
        .ok()
        .flatten()
        .and_then(|row| serde_json::from_str::<serde_json::Value>(&row.payload_json).ok());

    let watch_items = extract_user_watchlist(payload_val.as_ref());
    let positions = extract_user_positions(payload_val.as_ref());
    let positions_map: HashMap<String, StockPosition> = positions
        .iter()
        .map(|p| (sym_key(&p.market, &p.code), p.clone()))
        .collect();

    let mut eligible_entries: Vec<(String, String, String)> = Vec::new();
    let mut skipped_non_a_count = 0usize;
    for it in &watch_items {
        if is_eligible_a_share(&it.code, &it.market) {
            eligible_entries.push((it.code.clone(), it.market.clone(), it.name.clone()));
        } else {
            skipped_non_a_count += 1;
        }
    }

    if let Some((ref c, ref m)) = single_target {
        let name = eligible_entries
            .iter()
            .find(|(ec, em, _)| ec == c && em == m)
            .map(|(_, _, n)| n.clone())
            .unwrap_or_else(|| c.clone());
        state.strategy_engine.ensure_benchmarks(state, false).await;
        let _ = state
            .strategy_engine
            .analyze_single(state, c, m, &name, true)
            .await;
    } else {
        state
            .strategy_engine
            .ensure_analyzed(state, &eligible_entries, force)
            .await;
    }

    let session = MarketSession::current();
    let quote_map = fetch_quotes_for_entries(state, &eligible_entries).await;
    let (up, down) = read_cached_breadth(state, session);

    let mut profiles: Vec<StockStrategyProfile> = Vec::new();
    let mut high_confidence_count = 0usize;
    let mut medium_confidence_count = 0usize;
    for (code, market, name) in &eligible_entries {
        if let Some(mut p) = state.strategy_engine.get_cached_profile(code, market) {
            if let Some(q) = quote_map.get(&sym_key(market, code)) {
                if !q.name.is_empty() {
                    p.name = q.name.clone();
                }
            } else if p.name.is_empty() {
                p.name = name.clone();
            }
            match p.confidence {
                ConfidenceLevel::High => high_confidence_count += 1,
                ConfidenceLevel::Medium => medium_confidence_count += 1,
                ConfidenceLevel::Low => {}
            }
            profiles.push(p);
        }
    }

    // Collect cached intraday VWAPs if already warm (zero extra upstream calls)
    let mut vwap_map = HashMap::new();
    for (code, market, _) in &eligible_entries {
        let k_plain = format!("intraday:{}:{}", market, code);
        if let Some(bars) = state.market_cache.get::<Vec<MinuteData>>(&k_plain) {
            if let Some(v) = compute_vwap_from_bars(&bars) {
                vwap_map.insert(sym_key(market, code), v);
            }
        }
    }

    let signal_map = state.strategy_engine.evaluate_live_signals_for_user(
        user_id,
        &eligible_entries,
        &quote_map,
        &positions_map,
        up,
        down,
        &HashMap::new(),
        &vwap_map,
        true,
    );

    let overview = StrategyOverviewResponse {
        eligible_count: eligible_entries.len(),
        skipped_non_a_count,
        high_confidence_count,
        medium_confidence_count,
        benchmark_regimes: state.strategy_engine.get_benchmark_regimes(),
        analyzing: false,
        progress_done: profiles.len(),
        progress_total: eligible_entries.len(),
        profiles,
    };

    MobileStrategyBundle {
        overview,
        signals: signal_map.into_values().collect(),
        positions,
    }
}

pub async fn strategy_overview(State(state): State<AppState>, user: AuthUser) -> Response {
    let bundle = build_user_strategy_bundle(&state, user.user_id, false, None).await;
    (StatusCode::OK, Json(bundle)).into_response()
}

pub async fn strategy_refresh(
    State(state): State<AppState>,
    user: AuthUser,
    body: Option<Json<RefreshReq>>,
) -> Response {
    let single = body.and_then(|Json(r)| {
        let c = r.code?.trim().to_string();
        if c.is_empty() {
            return None;
        }
        let m = r
            .market
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "CN".to_string());
        Some((c, m))
    });
    let bundle = build_user_strategy_bundle(&state, user.user_id, true, single).await;
    (StatusCode::OK, Json(bundle)).into_response()
}

pub async fn strategy_detail(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<DetailQuery>,
) -> Response {
    let code = q.code.trim().to_string();
    let market = if q.market.trim().is_empty() {
        "CN".to_string()
    } else {
        q.market.trim().to_string()
    };

    let payload_val = state
        .db
        .get_sync_snapshot(user.user_id)
        .ok()
        .flatten()
        .and_then(|row| serde_json::from_str::<serde_json::Value>(&row.payload_json).ok());
    let positions = extract_user_positions(payload_val.as_ref());
    let pos_key = sym_key(&market, &code);
    let position = positions
        .iter()
        .find(|p| sym_key(&p.market, &p.code) == pos_key)
        .cloned();

    if !is_eligible_a_share(&code, &market) {
        return (
            StatusCode::OK,
            Json(MobileStockStrategyDetail {
                profile: None,
                signal: None,
                position,
            }),
        )
            .into_response();
    }
    let watch_name = q.name.filter(|s| !s.trim().is_empty()).or_else(|| {
        extract_user_watchlist(payload_val.as_ref())
            .into_iter()
            .find(|w| w.code == code && w.market == market)
            .map(|w| w.name)
    });
    let display_name = watch_name.unwrap_or_else(|| code.clone());

    state.strategy_engine.ensure_benchmarks(&state, false).await;
    let profile = state
        .strategy_engine
        .analyze_single(&state, &code, &market, &display_name, false)
        .await;

    let entry = vec![(code.clone(), market.clone(), display_name)];
    let quote_map = fetch_quotes_for_entries(&state, &entry).await;
    let session = MarketSession::current();
    let (up, down) = read_cached_breadth(&state, session);

    let mut positions_map = HashMap::new();
    if let Some(ref p) = position {
        positions_map.insert(pos_key.clone(), p.clone());
    }

    let mut vwap_map = HashMap::new();
    let k_plain = format!("intraday:{}:{}", market, code);
    if let Some(bars) = state.market_cache.get::<Vec<MinuteData>>(&k_plain) {
        if let Some(v) = compute_vwap_from_bars(&bars) {
            vwap_map.insert(pos_key.clone(), v);
        }
    }

    let signal_map = state.strategy_engine.evaluate_live_signals_for_user(
        user.user_id,
        &entry,
        &quote_map,
        &positions_map,
        up,
        down,
        &HashMap::new(),
        &vwap_map,
        true,
    );

    (
        StatusCode::OK,
        Json(MobileStockStrategyDetail {
            profile,
            signal: signal_map.get(&pos_key).cloned(),
            position,
        }),
    )
        .into_response()
}

pub async fn upsert_position(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<UpsertPositionReq>,
) -> Response {
    let code = req.code.trim().to_string();
    let market = if req.market.trim().is_empty() {
        "CN".to_string()
    } else {
        req.market.trim().to_string()
    };

    if !supports_position(&code, &market) {
        return json_error(StatusCode::BAD_REQUEST, "指数不支持设置持仓成本");
    }
    if !req.cost_price.is_finite() || req.cost_price <= 0.0 {
        return json_error(StatusCode::BAD_REQUEST, "持仓成本价必须大于 0");
    }

    let position = StockPosition {
        code: code.clone(),
        market: market.clone(),
        cost_price: req.cost_price,
        quantity: req.quantity.filter(|v| v.is_finite() && *v > 0.0),
        stop_loss_pct: req.stop_loss_pct.filter(|v| v.is_finite() && *v > 0.0),
        take_profit_pct: req.take_profit_pct.filter(|v| v.is_finite() && *v > 0.0),
        updated_at: beijing_now_iso(),
    };

    let version = match state
        .db
        .mutate_user_position(user.user_id, &code, &market, Some(position.clone()))
    {
        Ok((v, _)) => v,
        Err(e) => {
            tracing::error!("upsert_position db error: {}", e);
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "保存持仓失败");
        }
    };

    let signal = recompute_single_signal(&state, user.user_id, &code, &market, Some(&position)).await;

    (
        StatusCode::OK,
        Json(PositionMutateResp {
            version,
            position: Some(position),
            signal,
        }),
    )
        .into_response()
}

pub async fn delete_position(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<DetailQuery>,
) -> Response {
    let code = q.code.trim().to_string();
    let market = if q.market.trim().is_empty() {
        "CN".to_string()
    } else {
        q.market.trim().to_string()
    };

    let version = match state
        .db
        .mutate_user_position(user.user_id, &code, &market, None)
    {
        Ok((v, _)) => v,
        Err(e) => {
            tracing::error!("delete_position db error: {}", e);
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "清除持仓失败");
        }
    };

    let signal = recompute_single_signal(&state, user.user_id, &code, &market, None).await;

    (
        StatusCode::OK,
        Json(PositionMutateResp {
            version,
            position: None,
            signal,
        }),
    )
        .into_response()
}

async fn recompute_single_signal(
    state: &AppState,
    user_id: i64,
    code: &str,
    market: &str,
    pos: Option<&StockPosition>,
) -> Option<LiveSignal> {
    if !is_eligible_a_share(code, market) {
        return None;
    }
    let key = sym_key(market, code);
    let entry = vec![(code.to_string(), market.to_string(), code.to_string())];
    let quote_map = fetch_quotes_for_entries(state, &entry).await;
    let session = MarketSession::current();
    let (up, down) = read_cached_breadth(state, session);
    let mut positions_map = HashMap::new();
    if let Some(p) = pos {
        positions_map.insert(key.clone(), p.clone());
    }
    let map = state.strategy_engine.evaluate_live_signals_for_user(
        user_id,
        &entry,
        &quote_map,
        &positions_map,
        up,
        down,
        &HashMap::new(),
        &HashMap::new(),
        true,
    );
    map.get(&key).cloned()
}
