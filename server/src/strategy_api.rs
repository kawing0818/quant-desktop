use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use quant_core::datasource::board_strength::RadarHistoryInputs;
use quant_core::datasource::market_clock::{beijing_now_iso, beijing_today_dash, MarketSession};
use quant_core::domain::{sym_key, KLineData, MinuteData, Quote, SyncPayload};
use quant_core::strategy::{
    compute_intraday_vwap, evaluate_symbol_signal_from_base, is_eligible_a_share,
    supports_position, BenchmarkRegimeStore, IntradayContext, LiveSignal, MarketRegime,
    PreparedLiveHistory, SignalDebouncer, StockPosition, StockStrategyProfile,
    StrategyOverviewResponse, BENCHMARK_INDICES, MIN_BARS_FOR_BACKTEST, STRATEGY_ENGINE_VERSION,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::auth::{json_error, AuthUser};
use crate::db::ServerDb;
use crate::market_api::{default_market, fetch_quotes_cached, SymbolQuery};
use crate::state::AppState;

const DAILY_BARS_FETCH_COUNT: u32 = 360;
const MAX_CONCURRENT_FETCHES: usize = 4;

/// Check whether a cached strategy profile is still fresh for `today` (`YYYY-MM-DD`):
/// updated today, built from at least `MIN_BARS_FOR_BACKTEST` bars, and matching the
/// current `STRATEGY_ENGINE_VERSION`.
pub(crate) fn is_profile_fresh(profile: &StockStrategyProfile, today: &str) -> bool {
    profile.updated_at.starts_with(today)
        && profile.bar_count >= MIN_BARS_FOR_BACKTEST
        && profile.engine_version == STRATEGY_ENGINE_VERSION
}

fn normalize_symbol(code: &str, market: &str) -> (String, String) {
    let code = code.trim().to_string();
    let m = market.trim();
    let market = if m.is_empty() { "CN" } else { m }.to_string();
    (code, market)
}

#[derive(Default)]
struct SharedEngineInner {
    /// `"CN:sh600519"` -> `(bars, updated_day_bj)`
    daily_bars: HashMap<String, (Arc<Vec<KLineData>>, String)>,
    /// `"CN:sh600519"` -> precomputed O(1) live indicator tail state
    live_histories: HashMap<String, Arc<PreparedLiveHistory>>,
    /// `"CN:sh600519"` -> `(profile, updated_day_bj)`
    profiles: HashMap<String, (Arc<StockStrategyProfile>, String)>,
    /// Shared benchmark index regimes (daily map + latest state)
    benchmarks: BenchmarkRegimeStore,
    /// `"sh000001"` -> `updated_day_bj`
    benchmark_updated_day: HashMap<String, String>,
}

/// Server-side shared A-share strategy backtest & real-time signal service.
///
/// Daily K-lines, precomputed `PreparedLiveHistory` states, and 1-year `StockStrategyProfile`s
/// are symbol-scoped and shared behind a `RwLock` so concurrent readers evaluate in parallel.
/// Positions and anti-flicker debouncers remain user-scoped with per-user locks.
pub struct ServerStrategyEngine {
    db: Arc<ServerDb>,
    shared: RwLock<SharedEngineInner>,
    in_flight: Mutex<HashSet<String>>,
    debouncers: RwLock<HashMap<i64, Arc<Mutex<SignalDebouncer>>>>,
    fetch_sem: Arc<Semaphore>,
}

impl ServerStrategyEngine {
    pub fn new(db: Arc<ServerDb>) -> Self {
        let engine = Self {
            db,
            shared: RwLock::new(SharedEngineInner::default()),
            in_flight: Mutex::new(HashSet::new()),
            debouncers: RwLock::new(HashMap::new()),
            fetch_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES)),
        };
        engine.restore_from_db();
        engine
    }

    fn debouncer_for_user(&self, user_id: i64) -> Arc<Mutex<SignalDebouncer>> {
        if let Some(d) = self
            .debouncers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user_id)
        {
            return Arc::clone(d);
        }
        let mut guard = self.debouncers.write().unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            guard
                .entry(user_id)
                .or_insert_with(|| Arc::new(Mutex::new(SignalDebouncer::new(3, 45)))),
        )
    }

    fn restore_from_db(&self) {
        let today = beijing_today_dash();
        let klines = self.db.get_all_strategy_daily_klines().unwrap_or_default();
        let profiles = self.db.get_all_strategy_profiles().unwrap_or_default();

        let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
        for (code, market, bars, updated_day) in klines {
            let key = sym_key(&market, &code);
            if BENCHMARK_INDICES.iter().any(|(c, _)| *c == code.as_str()) {
                st.benchmarks.update(&code, &bars);
                st.benchmark_updated_day
                    .insert(code.clone(), updated_day.clone());
            } else if is_eligible_a_share(&code, &market) && !bars.is_empty() {
                let lh = Arc::new(PreparedLiveHistory::from_historical(&bars, &today));
                st.live_histories.insert(key.clone(), lh);
            }
            st.daily_bars.insert(key, (Arc::new(bars), updated_day));
        }
        for (profile, updated_day) in profiles {
            let key = sym_key(&profile.market, &profile.code);
            st.profiles.insert(key, (Arc::new(profile), updated_day));
        }
    }

    /// Non-blocking warm-up called from `/api/ticker/feed` so 2s polling never stalls.
    pub fn ensure_warmup_background(
        self: &Arc<Self>,
        state: &AppState,
        entries: Vec<(String, String, String)>,
    ) {
        let today = beijing_today_dash();
        let stale: Vec<(String, String, String, String)> = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            let mut missing = Vec::new();
            for (code, market, name) in entries {
                if !is_eligible_a_share(&code, &market) {
                    continue;
                }
                let key = sym_key(&market, &code);
                let fresh = st
                    .profiles
                    .get(&key)
                    .map(|(p, day)| day == &today && is_profile_fresh(p, &today))
                    .unwrap_or(false)
                    && st
                        .daily_bars
                        .get(&key)
                        .map(|(b, day)| day == &today && b.len() >= MIN_BARS_FOR_BACKTEST)
                        .unwrap_or(false);
                if !fresh {
                    missing.push((key, code, market, name));
                }
            }
            missing
        };
        if stale.is_empty() {
            return;
        }

        let mut to_run: Vec<(String, String, String)> = Vec::new();
        {
            let mut inflight = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            for (key, code, market, name) in stale {
                if inflight.insert(key) {
                    to_run.push((code, market, name));
                }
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
                    let mut inflight = eng.in_flight.lock().unwrap_or_else(|e| e.into_inner());
                    inflight.remove(&key);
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
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            for (code, market, name) in entries {
                if !is_eligible_a_share(code, market) {
                    continue;
                }
                let key = sym_key(market, code);
                if !force {
                    let fresh = st
                        .profiles
                        .get(&key)
                        .map(|(p, day)| day == &today && is_profile_fresh(p, &today))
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
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            BENCHMARK_INDICES
                .iter()
                .map(|&(code, _)| code)
                .filter(|&code| {
                    force
                        || !st.benchmarks.has_index(code)
                        || st
                            .benchmark_updated_day
                            .get(code)
                            .map(|day| day != &today)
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
                let _ = self.db.upsert_strategy_daily_kline(code, "CN", &bars, &today);
                let bars_arc = Arc::new(bars);
                let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
                st.benchmarks.update(code, &bars_arc);
                st.benchmark_updated_day.insert(code.to_string(), today.clone());
                st.daily_bars
                    .insert(sym_key("CN", code), (bars_arc, today.clone()));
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
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            if let Some((profile, day)) = st.profiles.get(&key) {
                if day == &today && is_profile_fresh(profile, &today) {
                    return Some((**profile).clone());
                }
            }
        }

        let _permit = self.fetch_sem.acquire().await;
        let fetched = fetch_daily_kline_with_fallback(state, code, market).await;
        let bars: Arc<Vec<KLineData>> = if fetched.len() >= 30 {
            let _ = self
                .db
                .upsert_strategy_daily_kline(code, market, &fetched, &today);
            let lh = Arc::new(PreparedLiveHistory::from_historical(&fetched, &today));
            let bars_arc = Arc::new(fetched);
            let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
            st.daily_bars
                .insert(key.clone(), (Arc::clone(&bars_arc), today.clone()));
            st.live_histories.insert(key.clone(), lh);
            bars_arc
        } else {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            st.daily_bars
                .get(&key)
                .map(|(b, _)| Arc::clone(b))
                .unwrap_or_else(|| Arc::new(fetched))
        };

        if bars.is_empty() {
            return None;
        }

        let bench_map = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            st.benchmarks.regimes_for(code).cloned().unwrap_or_default()
        };

        let profile = quant_core::strategy::evaluate_stock_profile(
            code,
            market,
            name,
            &bars,
            &bench_map,
            beijing_now_iso(),
        );
        let _ = self.db.upsert_strategy_profile(&profile, &today);
        let profile_arc = Arc::new(profile.clone());
        let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
        st.profiles.insert(key, (profile_arc, today));
        Some(profile)
    }

    pub fn get_cached_profile(&self, code: &str, market: &str) -> Option<StockStrategyProfile> {
        let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
        st.profiles
            .get(&sym_key(market, code))
            .map(|(p, _)| (**p).clone())
    }

    pub fn get_benchmark_regimes(&self) -> HashMap<String, MarketRegime> {
        let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
        st.benchmarks.all_latest()
    }

    /// Read-only snapshot of cached daily bars for the requested symbols + `BENCHMARK_INDICES`.
    pub fn radar_daily_bars_snapshot(&self, symbols: &[(String, String)]) -> RadarHistoryInputs {
        let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
        let mut stocks: HashMap<String, Vec<KLineData>> = HashMap::with_capacity(symbols.len());
        for (code, market) in symbols {
            let key = sym_key(market, code);
            if let Some((bars, _)) = st.daily_bars.get(&key) {
                if !bars.is_empty() {
                    stocks.insert(key, (**bars).clone());
                }
            }
        }
        let mut benchmarks: HashMap<String, Vec<KLineData>> =
            HashMap::with_capacity(BENCHMARK_INDICES.len());
        for &(idx_code, _) in BENCHMARK_INDICES {
            let key = sym_key("CN", idx_code);
            if let Some((bars, _)) = st.daily_bars.get(&key) {
                if !bars.is_empty() {
                    benchmarks.insert(idx_code.to_string(), (**bars).clone());
                }
            }
        }
        RadarHistoryInputs { stocks, benchmarks }
    }

    /// Resolve precomputed nearby-MA prior sums for a batch of ticker items under one read lock.
    pub fn get_nearby_ma_prior_sums(
        &self,
        symbols: &[(usize, &str, &str, Option<f64>)],
        today_bj: &str,
    ) -> Vec<(usize, Option<[Option<f64>; 6]>)> {
        let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::with_capacity(symbols.len());
        let mut key_buf = [0u8; 32];
        for &(idx, code, market, prev_close) in symbols {
            let k_len = market.len() + 1 + code.len();
            let sums = if k_len <= key_buf.len() {
                key_buf[..market.len()].copy_from_slice(market.as_bytes());
                key_buf[market.len()] = b':';
                key_buf[market.len() + 1..k_len].copy_from_slice(code.as_bytes());
                std::str::from_utf8(&key_buf[..k_len])
                    .ok()
                    .and_then(|k| st.live_histories.get(k))
                    .filter(|lh| lh.is_for_today(today_bj))
                    .map(|lh| lh.nearby_ma_prior_sums(prev_close))
            } else {
                let key = sym_key(market, code);
                st.live_histories
                    .get(&key)
                    .filter(|lh| lh.is_for_today(today_bj))
                    .map(|lh| lh.nearby_ma_prior_sums(prev_close))
            };
            out.push((idx, sums));
        }
        out
    }

    /// Evaluate real-time signals for a user's eligible A-shares strictly in memory.
    ///
    /// Symbols with a manual position are evaluated even if the strategy profile is not yet warm,
    /// ensuring stop-loss / take-profit alerts are never dropped during initial warm-up.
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

        // Refresh only missing/stale PreparedLiveHistory entries (e.g. midnight rollover)
        let stale_bars: Vec<(String, Arc<Vec<KLineData>>)> = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            let mut missing = Vec::new();
            for (code, market, _) in entries {
                if !is_eligible_a_share(code, market) {
                    continue;
                }
                let key = sym_key(market, code);
                if !quote_map.contains_key(&key) {
                    continue;
                }
                if !st.profiles.contains_key(&key) && !positions_map.contains_key(&key) {
                    continue;
                }
                let needs_build = st
                    .live_histories
                    .get(&key)
                    .map(|lh| !lh.is_for_today(&today))
                    .unwrap_or(true);
                if needs_build {
                    if let Some((bars, _)) = st.daily_bars.get(&key) {
                        missing.push((key, Arc::clone(bars)));
                    }
                }
            }
            missing
        };
        if !stale_bars.is_empty() {
            let rebuilt: Vec<(String, Arc<PreparedLiveHistory>)> = stale_bars
                .into_iter()
                .map(|(k, bars)| (k, Arc::new(PreparedLiveHistory::from_historical(&bars, &today))))
                .collect();
            let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
            for (k, lh) in rebuilt {
                st.live_histories.insert(k, lh);
            }
        }

        // Lock ordering: fetch debouncer Arc first (releases debouncers map lock), then
        // hold shared.read() + per-user debouncer lock for zero-clone parallel evaluation.
        let debouncer_arc = self.debouncer_for_user(user_id);
        let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
        let mut debouncer = debouncer_arc.lock().unwrap_or_else(|e| e.into_inner());

        let mut out = HashMap::with_capacity(entries.len());
        for (code, market, name) in entries {
            if !is_eligible_a_share(code, market) {
                continue;
            }
            let key = sym_key(market, code);
            let Some(quote) = quote_map.get(&key) else {
                continue;
            };
            let profile = st.profiles.get(&key).map(|(p, _)| p.as_ref());
            let has_pos = positions_map.contains_key(&key);
            if profile.is_none() && !has_pos {
                continue;
            }
            let Some(lh) = st.live_histories.get(&key) else {
                continue;
            };
            let bench_regime = st.benchmarks.latest_for(code);
            let display_name = if quote.name.is_empty() {
                name.as_str()
            } else {
                quote.name.as_str()
            };
            let pos = positions_map.get(&key);
            let ctx = IntradayContext {
                today_date: today.clone(),
                benchmark_regime: bench_regime,
                market_up,
                market_down,
                volume_ratio: volume_ratios.get(&key).copied(),
                vwap: vwap_map.get(&key).copied(),
            };
            let stable = evaluate_symbol_signal_from_base(
                &mut debouncer,
                &key,
                code,
                market,
                display_name,
                lh,
                quote,
                profile,
                pos,
                &ctx,
                now_ts,
                immediate,
            );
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
    state
        .ds_manager
        .fetch_kline_with_fallback(
            code,
            market,
            "daily",
            None,
            Some(DAILY_BARS_FETCH_COUNT),
            MIN_BARS_FOR_BACKTEST,
            |_, _, _| {},
        )
        .await
}

// ── Shared Sync Snapshot & VWAP Helpers ──

pub(crate) fn load_user_sync_payload(state: &AppState, user_id: i64) -> SyncPayload {
    state
        .db
        .get_sync_snapshot(user_id)
        .ok()
        .flatten()
        .and_then(|row| serde_json::from_str::<serde_json::Value>(&row.payload_json).ok())
        .map(|val| SyncPayload::from_json_value_compat(&val))
        .unwrap_or_default()
}

pub(crate) fn collect_cached_vwaps(
    state: &AppState,
    symbols: impl IntoIterator<Item = (String, String)>,
    today: &str,
) -> HashMap<String, f64> {
    let mut vwap_map = HashMap::new();
    for (code, market) in symbols {
        let key = sym_key(&market, &code);
        let cache_key = format!("intraday:{}", key);
        if let Some(bars) = state.market_cache.get_arc::<Vec<MinuteData>>(&cache_key) {
            if let Some(v) = compute_intraday_vwap(&bars, today) {
                vwap_map.insert(key, v);
            }
        }
    }
    vwap_map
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

async fn fetch_quotes_for_entries(
    state: &AppState,
    entries: &[(String, String, String)],
    session: MarketSession,
) -> HashMap<String, Quote> {
    let mut by_market: HashMap<String, Vec<String>> = HashMap::new();
    for (code, market, _) in entries {
        by_market
            .entry(market.clone())
            .or_default()
            .push(code.clone());
    }
    let mut map = HashMap::new();
    for (mkt, codes) in by_market {
        for q in fetch_quotes_cached(state, &mkt, &codes, session).await.iter() {
            map.insert(sym_key(&q.market, &q.code), q.clone());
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
    let payload = load_user_sync_payload(state, user_id);
    let watch_items = &payload.watchlist.items;
    let positions = payload.positions.unwrap_or_default();
    let positions_map: HashMap<String, StockPosition> = positions
        .iter()
        .map(|p| (sym_key(&p.market, &p.code), p.clone()))
        .collect();

    let mut eligible_entries: Vec<(String, String, String)> = Vec::new();
    let mut skipped_non_a_count = 0usize;
    for it in watch_items {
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
    let quote_map = fetch_quotes_for_entries(state, &eligible_entries, session).await;
    let (up, down) = read_cached_breadth(state, session);

    let mut profiles: Vec<StockStrategyProfile> = Vec::new();
    for (code, market, name) in &eligible_entries {
        if let Some(mut p) = state.strategy_engine.get_cached_profile(code, market) {
            if let Some(q) = quote_map.get(&sym_key(market, code)) {
                if !q.name.is_empty() {
                    p.name = q.name.clone();
                }
            } else if p.name.is_empty() {
                p.name = name.clone();
            }
            profiles.push(p);
        }
    }

    let today = beijing_today_dash();
    let vwap_map = collect_cached_vwaps(
        state,
        eligible_entries
            .iter()
            .map(|(code, market, _)| (code.clone(), market.clone())),
        &today,
    );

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

    let overview = StrategyOverviewResponse::build(
        profiles,
        eligible_entries.len(),
        skipped_non_a_count,
        state.strategy_engine.get_benchmark_regimes(),
        false,
        eligible_entries.len(),
        eligible_entries.len(),
    );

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
        let (c, m) = normalize_symbol(r.code.as_deref()?, r.market.as_deref().unwrap_or(""));
        (!c.is_empty()).then_some((c, m))
    });
    let bundle = build_user_strategy_bundle(&state, user.user_id, true, single).await;
    (StatusCode::OK, Json(bundle)).into_response()
}

pub async fn strategy_detail(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<DetailQuery>,
) -> Response {
    let (code, market) = normalize_symbol(&q.code, &q.market);
    let payload = load_user_sync_payload(&state, user.user_id);
    let positions = payload.positions.unwrap_or_default();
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
        payload
            .watchlist
            .items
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

    let signal =
        recompute_single_signal(&state, user.user_id, &code, &market, &display_name, position.as_ref())
            .await;

    (
        StatusCode::OK,
        Json(MobileStockStrategyDetail {
            profile,
            signal,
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
    let (code, market) = normalize_symbol(&req.code, &req.market);

    if !supports_position(&code, &market) {
        return json_error(StatusCode::BAD_REQUEST, "指数不支持设置持仓成本");
    }

    let position = match StockPosition::validated_new(
        code.clone(),
        market.clone(),
        req.cost_price,
        req.quantity,
        req.stop_loss_pct,
        req.take_profit_pct,
        beijing_now_iso(),
    ) {
        Ok(p) => p,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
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

    let signal =
        recompute_single_signal(&state, user.user_id, &code, &market, &code, Some(&position)).await;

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
    Query(q): Query<SymbolQuery>,
) -> Response {
    let (code, market) = normalize_symbol(&q.code, &q.market);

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

    let signal = recompute_single_signal(&state, user.user_id, &code, &market, &code, None).await;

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
    display_name: &str,
    pos: Option<&StockPosition>,
) -> Option<LiveSignal> {
    if !is_eligible_a_share(code, market) {
        return None;
    }
    let key = sym_key(market, code);
    let entry = vec![(code.to_string(), market.to_string(), display_name.to_string())];
    let session = MarketSession::current();
    let quote_map = fetch_quotes_for_entries(state, &entry, session).await;
    let (up, down) = read_cached_breadth(state, session);
    let today = beijing_today_dash();
    let vwap_map = collect_cached_vwaps(state, [(code.to_string(), market.to_string())], &today);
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
        &vwap_map,
        true,
    );
    map.get(&key).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use quant_core::strategy::{ConfidenceLevel, StrategyId};

    fn make_profile(updated_at: &str, bar_count: usize, engine_version: u32) -> StockStrategyProfile {
        StockStrategyProfile {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            name: "贵州茅台".to_string(),
            benchmark_code: "sh000001".to_string(),
            best_strategy: StrategyId::TrendPullback,
            best_strategy_name: "顺势回踩".to_string(),
            confidence: ConfidenceLevel::High,
            win_rate: 65.0,
            oos_win_rate: 60.0,
            profit_factor: 1.8,
            expectancy_pct: 2.0,
            total_return_pct: 18.0,
            max_drawdown_pct: 6.0,
            trade_count: 8,
            oos_trade_count: 3,
            avg_holding_days: 5.0,
            bar_count,
            last_bar_date: "2026-12-19".to_string(),
            updated_at: updated_at.to_string(),
            engine_version,
            trend_summary: None,
            all_strategies: vec![],
        }
    }

    #[test]
    fn is_profile_fresh_rejects_stale_engine_version_date_and_bar_count() {
        let today = "2026-12-19";
        let fresh = make_profile("2026-12-19T10:30:00", MIN_BARS_FOR_BACKTEST, STRATEGY_ENGINE_VERSION);
        assert!(is_profile_fresh(&fresh, today));

        let old_ver = make_profile(
            "2026-12-19T10:30:00",
            MIN_BARS_FOR_BACKTEST,
            STRATEGY_ENGINE_VERSION - 1,
        );
        assert!(!is_profile_fresh(&old_ver, today), "old engine_version updated today must be stale");

        let yesterday = make_profile("2026-12-18T15:00:00", MIN_BARS_FOR_BACKTEST, STRATEGY_ENGINE_VERSION);
        assert!(!is_profile_fresh(&yesterday, today));

        let too_short = make_profile(
            "2026-12-19T10:30:00",
            MIN_BARS_FOR_BACKTEST - 1,
            STRATEGY_ENGINE_VERSION,
        );
        assert!(!is_profile_fresh(&too_short, today));
    }
}
