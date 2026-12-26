use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{Timelike, Utc};
use quant_core::datasource::board_strength::LiveIndustryQuote;
use quant_core::datasource::market_clock::{
    beijing_now, beijing_now_iso, beijing_today_dash, MarketSession,
};
use quant_core::domain::{sym_key, KLineData, MinuteData, Quote, SyncPayload};
use quant_core::strategy::{
    analyze_intraday_patterns, evaluate_symbol_signal_from_base, fetch_daily_kline_clean,
    fetch_intraday_patterns_batch, is_cn_etf, is_eligible_a_share, is_strategy_eligible,
    prioritize_intraday_targets, supports_position, IntradayPatternSnapshot, LiveSignal,
    MarketRegime, PreparedLiveHistory, SharedStrategyCore, SignalDebouncer, StockPosition,
    StockStrategyProfile, StrategyOverviewResponse, BENCHMARK_INDICES, DAILY_FETCH_COUNT,
    MAX_INTRADAY_TARGETS, MIN_BARS_FOR_BACKTEST, STRATEGY_ENGINE_VERSION,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::auth::{json_error, AuthUser};
use crate::db::ServerDb;
use crate::market_api::{default_market, fetch_quotes_cached, SymbolQuery};
use crate::state::AppState;

const MAX_CONCURRENT_FETCHES: usize = 4;
const LIVE_INDUSTRY_TTL_TRADING: Duration = Duration::from_secs(30);
const LIVE_INDUSTRY_TTL_CLOSED: Duration = Duration::from_secs(120);
const INTRADAY_TTL_TRADING: Duration = Duration::from_secs(30);
const INTRADAY_TTL_CLOSED: Duration = Duration::from_secs(120);

/// Check whether a cached strategy profile is still fresh for `today` (`YYYY-MM-DD`).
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

/// Server-side shared A-share & ETF strategy backtest & real-time signal service.
///
/// Symbol-scoped klines, profiles, and precomputed `PreparedLiveHistory` live in
/// `RwLock<SharedStrategyCore>` for concurrent readers; anti-flicker debouncers are user-scoped.
pub struct ServerStrategyEngine {
    db: Arc<ServerDb>,
    shared: RwLock<SharedStrategyCore>,
    in_flight: Mutex<HashSet<String>>,
    intraday_in_flight: Mutex<HashSet<String>>,
    trackers: RwLock<HashMap<i64, Arc<Mutex<SignalDebouncer>>>>,
    fetch_sem: Arc<Semaphore>,
}

impl ServerStrategyEngine {
    pub fn new(db: Arc<ServerDb>) -> Self {
        let engine = Self {
            db,
            shared: RwLock::new(SharedStrategyCore::default()),
            in_flight: Mutex::new(HashSet::new()),
            intraday_in_flight: Mutex::new(HashSet::new()),
            trackers: RwLock::new(HashMap::new()),
            fetch_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES)),
        };
        engine.restore_from_db();
        engine
    }

    fn debouncer_for_user(&self, user_id: i64) -> Arc<Mutex<SignalDebouncer>> {
        if let Some(t) = self
            .trackers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user_id)
        {
            return Arc::clone(t);
        }
        let mut guard = self.trackers.write().unwrap_or_else(|e| e.into_inner());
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
        self.shared
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .restore_klines_and_profiles(klines, profiles, None, &today);
    }

    fn is_symbol_fresh(st: &SharedStrategyCore, key: &str, today: &str) -> bool {
        st.profiles
            .get(key)
            .is_some_and(|(p, day)| day == today && is_profile_fresh(p, today))
            && st
                .daily_bars
                .get(key)
                .is_some_and(|(b, day)| day == today && b.len() >= MIN_BARS_FOR_BACKTEST)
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
            entries
                .into_iter()
                .filter(|(c, m, _)| is_strategy_eligible(c, m))
                .filter_map(|(code, market, name)| {
                    let key = sym_key(&market, &code);
                    (!Self::is_symbol_fresh(&st, &key, &today)).then_some((key, code, market, name))
                })
                .collect()
        };
        if stale.is_empty() {
            return;
        }

        let to_run: Vec<(String, String, String)> = {
            let mut inflight = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            stale
                .into_iter()
                .filter_map(|(key, code, market, name)| {
                    inflight.insert(key).then_some((code, market, name))
                })
                .collect()
        };
        if to_run.is_empty() {
            return;
        }

        let engine = Arc::clone(self);
        let st_clone = state.clone();
        tokio::spawn(async move {
            engine.ensure_benchmarks(&st_clone, false).await;
            engine.ensure_industries_for(&st_clone, &to_run, false).await;
            let mut handles = Vec::with_capacity(to_run.len());
            for (code, market, name) in to_run {
                let eng = Arc::clone(&engine);
                let app = st_clone.clone();
                handles.push(tokio::spawn(async move {
                    let key = sym_key(&market, &code);
                    let _ = eng.analyze_single(&app, &code, &market, &name, false).await;
                    eng.in_flight
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&key);
                }));
            }
            for h in handles {
                let _ = h.await;
            }
        });
    }

    pub async fn ensure_analyzed(
        self: &Arc<Self>,
        state: &AppState,
        entries: &[(String, String, String)],
        force: bool,
    ) {
        self.ensure_benchmarks(state, force).await;

        let today = beijing_today_dash();
        let pending: Vec<(String, String, String)> = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            entries
                .iter()
                .filter(|(c, m, _)| is_strategy_eligible(c, m))
                .filter(|(c, m, _)| force || !Self::is_symbol_fresh(&st, &sym_key(m, c), &today))
                .cloned()
                .collect()
        };
        if pending.is_empty() {
            return;
        }

        self.ensure_industries_for(state, &pending, force).await;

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
                        || st.benchmark_updated_day.get(code).map(String::as_str) != Some(&today)
                })
                .collect()
        };

        for code in missing {
            let _permit = self.fetch_sem.acquire().await;
            let bars = fetch_daily_kline_clean(&state.ds_manager, code, "CN").await;
            if bars.len() >= 25 {
                let _ = self.db.upsert_strategy_daily_kline(code, "CN", &bars, &today);
                self.shared
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert_benchmark(code, bars, today.clone());
            }
        }
    }

    async fn ensure_industries_for(
        &self,
        state: &AppState,
        entries: &[(String, String, String)],
        force: bool,
    ) {
        let gp_a_pairs: Vec<(String, String)> = entries
            .iter()
            .filter(|(code, market, _)| is_eligible_a_share(code, market))
            .map(|(code, market, _)| (code.clone(), market.clone()))
            .collect();
        if gp_a_pairs.is_empty() {
            return;
        }

        let known = self
            .shared
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .industry_map
            .clone();
        let (resolved, _) = state
            .board_client
            .resolve_primary_industries(&gp_a_pairs, &known)
            .await;

        let today = beijing_today_dash();
        let mut unique_bks = HashSet::new();
        {
            let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
            for (k, pair) in resolved {
                unique_bks.insert(pair.0.clone());
                st.industry_map.insert(k, pair);
            }
        }

        let missing_bks: Vec<String> = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            unique_bks
                .into_iter()
                .filter(|bk| {
                    force
                        || st
                            .industry_bars
                            .get(bk)
                            .is_none_or(|(b, day)| day != &today || b.len() < MIN_BARS_FOR_BACKTEST)
                })
                .collect()
        };

        if !missing_bks.is_empty() {
            let fetched = state
                .board_client
                .fetch_industry_daily_history(&missing_bks, DAILY_FETCH_COUNT as usize)
                .await;
            let mut updates = Vec::with_capacity(fetched.len());
            for (bk, bars) in fetched {
                if !bars.is_empty() {
                    let _ = self.db.upsert_strategy_daily_kline(&bk, "IND", &bars, &today);
                    updates.push((bk, bars));
                }
            }
            if !updates.is_empty() {
                let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
                for (bk, bars) in updates {
                    st.insert_industry_bars(bk, bars, today.clone());
                }
            }
        }
    }

    pub async fn get_fresh_live_industry_quotes(
        &self,
        state: &AppState,
        items: &[(String, String)],
    ) -> HashMap<String, LiveIndustryQuote> {
        let ttl = if MarketSession::current().is_trading() {
            LIVE_INDUSTRY_TTL_TRADING
        } else {
            LIVE_INDUSTRY_TTL_CLOSED
        };

        let mut out = HashMap::with_capacity(items.len());
        let mut stale = Vec::new();
        let known_industries: HashMap<String, (String, String)>;
        {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            known_industries = st.industry_map.clone();
            let now = Instant::now();
            for (code, market) in items {
                if !is_eligible_a_share(code, market) {
                    continue;
                }
                let key = sym_key(market, code);
                if let Some((q, ts)) = st.live_industry_quotes.get(&key) {
                    if now.duration_since(*ts) < ttl {
                        out.insert(key, q.clone());
                        continue;
                    }
                }
                stale.push((code.clone(), market.clone()));
            }
        }

        if stale.is_empty() {
            return out;
        }

        let (fetched, newly_discovered) = state
            .board_client
            .fetch_live_industry_quotes(&stale, &known_industries)
            .await;

        if !fetched.is_empty() || !newly_discovered.is_empty() {
            for (k, q) in &fetched {
                out.insert(k.clone(), q.clone());
            }
            self.shared
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .merge_live_industry_quotes(newly_discovered, fetched, Instant::now());
        }
        out
    }

    pub async fn analyze_single(
        &self,
        state: &AppState,
        code: &str,
        market: &str,
        name: &str,
        force: bool,
    ) -> Option<StockStrategyProfile> {
        if !is_strategy_eligible(code, market) {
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

        if is_eligible_a_share(code, market) {
            let single = [(code.to_string(), market.to_string(), name.to_string())];
            self.ensure_industries_for(state, &single, false).await;
        }

        let _permit = self.fetch_sem.acquire().await;
        let fetched = fetch_daily_kline_clean(&state.ds_manager, code, market).await;
        let bars: Arc<Vec<KLineData>> = if fetched.len() >= 30 {
            let _ = self.db.upsert_strategy_daily_kline(code, market, &fetched, &today);
            Arc::new(fetched)
        } else {
            self.shared
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .daily_bars
                .get(&key)
                .map(|(b, _)| Arc::clone(b))
                .unwrap_or_else(|| Arc::new(fetched))
        };

        if bars.is_empty() {
            return None;
        }

        let profile = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            st.evaluate_profile_for_bars(code, market, name, &bars, beijing_now_iso())
        };
        let _ = self.db.upsert_strategy_profile(&profile, &today);
        let result = profile.clone();
        self.shared
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert_daily_and_profile(key, bars, profile, &today);
        Some(result)
    }

    pub fn get_cached_profile(&self, code: &str, market: &str) -> Option<StockStrategyProfile> {
        self.shared
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .profiles
            .get(&sym_key(market, code))
            .map(|(p, _)| (**p).clone())
    }

    pub fn get_benchmark_regimes(&self) -> HashMap<String, MarketRegime> {
        self.shared
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .benchmarks
            .all_latest()
    }

    pub fn get_cached_intraday(&self, key: &str) -> Option<IntradayPatternSnapshot> {
        let ttl = if MarketSession::current().is_trading() {
            INTRADAY_TTL_TRADING
        } else {
            INTRADAY_TTL_CLOSED
        };
        self.shared
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .intraday_snapshots
            .get(key)
            .filter(|(_, ts)| ts.elapsed() < ttl)
            .map(|(s, _)| s.clone())
    }

    pub fn refresh_intraday_background(
        self: &Arc<Self>,
        state: &AppState,
        targets: Vec<(String, String)>,
    ) {
        if !MarketSession::current().is_trading() {
            return;
        }
        let today = beijing_today_dash();
        let (index_pc, stale): (Option<f64>, Vec<(String, String, String)>) = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            let idx_pc = st.sh000852_prev_close_if_stale(&today);
            let mut list = Vec::new();
            for (code, market) in targets {
                if list.len() >= MAX_INTRADAY_TARGETS {
                    break;
                }
                if !is_strategy_eligible(&code, &market) {
                    continue;
                }
                let key = sym_key(&market, &code);
                if st
                    .intraday_snapshots
                    .get(&key)
                    .is_some_and(|(_, ts)| ts.elapsed() < INTRADAY_TTL_TRADING)
                {
                    continue;
                }
                if st.daily_bars.get(&key).is_some_and(|(b, _)| !b.is_empty()) {
                    list.push((key, code, market));
                }
            }
            (idx_pc, list)
        };

        let (run_idx, run_targets, tracked_keys) = {
            let mut inflight = self.intraday_in_flight.lock().unwrap_or_else(|e| e.into_inner());
            let mut keys = Vec::new();
            let run_idx = index_pc.filter(|_| {
                let k = sym_key("CN", "sh000852");
                if inflight.insert(k.clone()) {
                    keys.push(k);
                    true
                } else {
                    false
                }
            });
            let mut run_targets = Vec::new();
            for (key, code, market) in stale {
                if inflight.insert(key.clone()) {
                    keys.push(key);
                    run_targets.push((code, market));
                }
            }
            (run_idx, run_targets, keys)
        };
        if run_idx.is_none() && run_targets.is_empty() {
            return;
        }

        let engine = Arc::clone(self);
        let ds = Arc::clone(&state.ds_manager);
        tokio::spawn(async move {
            let (idx_st, snaps) =
                fetch_intraday_patterns_batch(&ds, &today, run_idx, run_targets).await;
            engine
                .shared
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .update_intraday_results(idx_st, snaps, Instant::now());
            let mut inflight = engine
                .intraday_in_flight
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for k in tracked_keys {
                inflight.remove(&k);
            }
        });
    }

    pub fn get_nearby_ma_prior_sums(
        &self,
        symbols: &[(usize, &str, &str, Option<f64>)],
        today_bj: &str,
    ) -> Vec<(usize, Option<[Option<f64>; 6]>)> {
        self.shared
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .nearby_ma_prior_sums(symbols, today_bj)
    }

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
        intraday_map: &HashMap<String, IntradayPatternSnapshot>,
        live_industry_quotes: &HashMap<String, LiveIndustryQuote>,
        is_session_open: bool,
        immediate: bool,
    ) -> HashMap<String, LiveSignal> {
        let today = beijing_today_dash();
        let now_bj = beijing_now();
        let hhmm = now_bj.hour() * 100 + now_bj.minute();
        let now_ts = Utc::now().timestamp();

        let stale_keys: Vec<(String, Arc<Vec<KLineData>>)> = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            entries
                .iter()
                .filter(|(c, m, _)| is_strategy_eligible(c, m))
                .filter_map(|(code, market, _)| {
                    let key = sym_key(market, code);
                    if !quote_map.contains_key(&key)
                        || (!st.profiles.contains_key(&key) && !positions_map.contains_key(&key))
                    {
                        return None;
                    }
                    let needs = st
                        .live_histories
                        .get(&key)
                        .is_none_or(|lh| !lh.is_for_today(&today));
                    needs.then(|| {
                        st.daily_bars
                            .get(&key)
                            .map(|(bars, _)| (key, Arc::clone(bars)))
                    })?
                })
                .collect()
        };
        if !stale_keys.is_empty() {
            let rebuilt: Vec<_> = stale_keys
                .into_iter()
                .map(|(k, bars)| (k, Arc::new(PreparedLiveHistory::from_historical(&bars, &today))))
                .collect();
            let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
            for (k, lh) in rebuilt {
                st.live_histories.insert(k, lh);
            }
        }

        let debouncer_arc = self.debouncer_for_user(user_id);
        let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
        let mut debouncer = debouncer_arc.lock().unwrap_or_else(|e| e.into_inner());

        let mut out = HashMap::with_capacity(entries.len());
        for (code, market, name) in entries {
            if !is_strategy_eligible(code, market) {
                continue;
            }
            let key = sym_key(market, code);
            let Some(quote) = quote_map.get(&key) else {
                continue;
            };
            let cached_profile = st.profiles.get(&key).map(|(p, _)| p.as_ref());
            if cached_profile.is_none() && !positions_map.contains_key(&key) {
                continue;
            }
            let Some(lh) = st.live_histories.get(&key) else {
                continue;
            };

            let industry_live_pct = if is_cn_etf(code, market) {
                None
            } else {
                live_industry_quotes.get(&key).and_then(|q| q.industry_d1)
            };
            let display_name = if quote.name.is_empty() {
                name.as_str()
            } else {
                quote.name.as_str()
            };
            let ctx = st.build_intraday_context(
                code,
                market,
                &key,
                &today,
                hhmm,
                is_session_open,
                (market_up, market_down),
                volume_ratios.get(&key).copied(),
                intraday_map.get(&key).cloned(),
                industry_live_pct,
            );
            let stable = evaluate_symbol_signal_from_base(
                &mut debouncer,
                &key,
                code,
                market,
                display_name,
                lh,
                quote,
                cached_profile,
                positions_map.get(&key),
                &ctx,
                now_ts,
                immediate,
            );
            out.insert(key, stable);
        }
        out
    }
}

// ── Shared Sync Snapshot & Intraday Helpers ──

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

pub(crate) fn collect_intraday_snapshots(
    state: &AppState,
    symbols: impl IntoIterator<Item = (String, String)>,
    today: &str,
) -> HashMap<String, IntradayPatternSnapshot> {
    let mut map = HashMap::new();
    for (code, market) in symbols {
        let key = sym_key(&market, &code);
        if let Some(snap) = state.strategy_engine.get_cached_intraday(&key) {
            map.insert(key, snap);
            continue;
        }
        let cache_key = format!("intraday:{}", key);
        if let Some(bars) = state.market_cache.get_arc::<Vec<MinuteData>>(&cache_key) {
            if !bars.is_empty() {
                let snap = analyze_intraday_patterns(&bars, today);
                if snap.bar_count > 0 {
                    map.insert(key, snap);
                }
            }
        }
    }
    map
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
    #[serde(default)]
    pub stop_loss_price: Option<f64>,
    #[serde(default)]
    pub entry_date: Option<String>,
    #[serde(default)]
    pub auto_stop_price: Option<f64>,
    #[serde(default)]
    pub partial_tp_done: bool,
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
    let positions = payload.positions.unwrap_or_default();
    let positions_map: HashMap<String, StockPosition> = positions
        .iter()
        .map(|p| (sym_key(&p.market, &p.code), p.clone()))
        .collect();

    let mut eligible_entries = Vec::new();
    let mut skipped_non_a_count = 0usize;
    for it in &payload.watchlist.items {
        if is_strategy_eligible(&it.code, &it.market) {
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
    } else if !eligible_entries.is_empty() {
        state
            .strategy_engine
            .ensure_analyzed(state, &eligible_entries, force)
            .await;
    }

    let session = MarketSession::current();
    let quote_map = fetch_quotes_for_entries(state, &eligible_entries, session).await;
    let (up, down) = read_cached_breadth(state, session);

    let mut profiles = Vec::new();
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
    let eligible_pairs: Vec<(String, String)> = eligible_entries
        .iter()
        .map(|(code, market, _)| (code.clone(), market.clone()))
        .collect();
    let ratios = strategy_volume_ratios(state, &eligible_pairs).await;
    let intraday_map = collect_intraday_snapshots(state, eligible_pairs.iter().cloned(), &today);
    let live_industry_quotes = if !eligible_pairs.is_empty() {
        state
            .strategy_engine
            .get_fresh_live_industry_quotes(state, &eligible_pairs)
            .await
    } else {
        HashMap::new()
    };

    let signal_map = state.strategy_engine.evaluate_live_signals_for_user(
        user_id,
        &eligible_entries,
        &quote_map,
        &positions_map,
        up,
        down,
        &ratios,
        &intraday_map,
        &live_industry_quotes,
        session.is_session_open(),
        true,
    );

    refresh_signal_minutes(state, &signal_map);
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

    if !is_strategy_eligible(&code, &market) {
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
    let display_name = q
        .name
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            payload
                .watchlist
                .items
                .into_iter()
                .find(|w| w.code == code && w.market == market)
                .map(|w| w.name)
        })
        .unwrap_or_else(|| code.clone());

    state.strategy_engine.ensure_benchmarks(&state, false).await;
    let profile = state
        .strategy_engine
        .analyze_single(&state, &code, &market, &display_name, false)
        .await;

    let signal = recompute_single_signal(
        &state,
        user.user_id,
        &code,
        &market,
        &display_name,
        position.as_ref(),
    )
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

    let mut position = match StockPosition::validated_new(
        code.clone(),
        market.clone(),
        req.cost_price,
        req.quantity,
        req.stop_loss_pct,
        req.take_profit_pct,
        req.stop_loss_price,
        beijing_now_iso(),
    )
    .and_then(|p| p.with_tracking(req.entry_date, req.auto_stop_price, req.partial_tp_done))
    {
        Ok(p) => p,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, msg),
    };

    state
        .strategy_engine
        .shared
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .freeze_entry_low(&mut position);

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
    if !is_strategy_eligible(code, market) {
        return None;
    }
    let key = sym_key(market, code);
    let entry = vec![(code.to_string(), market.to_string(), display_name.to_string())];
    let session = MarketSession::current();
    let quote_map = fetch_quotes_for_entries(state, &entry, session).await;
    let (up, down) = read_cached_breadth(state, session);
    let today = beijing_today_dash();
    let pair = vec![(code.to_string(), market.to_string())];
    let ratios = strategy_volume_ratios(state, &pair).await;
    let intraday_map = collect_intraday_snapshots(state, pair.clone(), &today);
    let live_industry_quotes = state
        .strategy_engine
        .get_fresh_live_industry_quotes(state, &pair)
        .await;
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
        &ratios,
        &intraday_map,
        &live_industry_quotes,
        session.is_session_open(),
        true,
    );
    refresh_signal_minutes(state, &map);
    map.get(&key).cloned()
}

pub(crate) async fn strategy_volume_ratios(
    state: &AppState,
    pairs: &[(String, String)],
) -> HashMap<String, f64> {
    if pairs.is_empty() || !MarketSession::current().is_trading() {
        return HashMap::new();
    }
    state
        .volume_compare_client
        .fetch_ticker_deltas(pairs.to_vec())
        .await
        .into_iter()
        .filter_map(|(key, delta)| Some((key, delta.volume_ratio?)))
        .collect()
}

pub(crate) fn refresh_signal_minutes(state: &AppState, signals: &HashMap<String, LiveSignal>) {
    let targets = prioritize_intraday_targets(signals.values(), MAX_INTRADAY_TARGETS);
    state
        .strategy_engine
        .refresh_intraday_background(state, targets);
}

#[cfg(test)]
mod tests {
    use super::*;
    use quant_core::strategy::{ConfidenceLevel, SignalKind};

    fn make_profile(updated_at: &str, bar_count: usize, engine_version: u32) -> StockStrategyProfile {
        StockStrategyProfile {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            name: "贵州茅台".to_string(),
            benchmark_code: "sh000001".to_string(),
            confidence: ConfidenceLevel::High,
            win_rate: 65.0,
            profit_factor: 1.8,
            expectancy_pct: 2.0,
            total_return_pct: 18.0,
            max_drawdown_pct: 6.0,
            trade_count: 8,
            avg_holding_days: 5.0,
            bar_count,
            last_bar_date: "2026-12-19".to_string(),
            updated_at: updated_at.to_string(),
            engine_version,
            industry_name: None,
            trades: vec![],
        }
    }

    #[test]
    fn is_profile_fresh_rejects_stale_engine_version_date_and_bar_count() {
        let today = "2026-12-19";
        let fresh = make_profile(
            "2026-12-19T10:30:00",
            MIN_BARS_FOR_BACKTEST,
            STRATEGY_ENGINE_VERSION,
        );
        assert!(is_profile_fresh(&fresh, today));

        let old_ver = make_profile(
            "2026-12-19T10:30:00",
            MIN_BARS_FOR_BACKTEST,
            STRATEGY_ENGINE_VERSION - 1,
        );
        assert!(
            !is_profile_fresh(&old_ver, today),
            "old engine_version updated today must be stale"
        );

        let yesterday = make_profile(
            "2026-12-18T15:00:00",
            MIN_BARS_FOR_BACKTEST,
            STRATEGY_ENGINE_VERSION,
        );
        assert!(!is_profile_fresh(&yesterday, today));

        let too_short = make_profile(
            "2026-12-19T10:30:00",
            MIN_BARS_FOR_BACKTEST - 1,
            STRATEGY_ENGINE_VERSION,
        );
        assert!(!is_profile_fresh(&too_short, today));
    }

    #[test]
    fn server_engine_isolates_debouncers_per_user() {
        let db = Arc::new(ServerDb::open_in_memory().unwrap());
        let engine = ServerStrategyEngine::new(db);
        let d1 = engine.debouncer_for_user(1);
        let d2 = engine.debouncer_for_user(2);
        assert!(!Arc::ptr_eq(&d1, &d2));

        let mk = |kind: SignalKind, ts: i64| LiveSignal {
            attention_tier: Default::default(),
            radar_status: Default::default(),
            setup: None,
            key_level_price: None,
            key_level_label: None,
            invalidation_price: None,
            invalidation_pct: None,
            resonance_tag: None,
            backtest_trade_count: 0,
            code: "sh600519".into(),
            market: "CN".into(),
            name: "贵州茅台".into(),
            kind,
            win_rate: 60.0,
            score: 50,
            current_price: 1500.0,
            stop_loss_price: None,
            volume_ratio: None,
            market_regime: MarketRegime::Bullish,
            has_position: false,
            reason: String::new(),
            badge_text: String::new(),
            n_stop_price: None,
            updated_at: ts,
        };
        assert_eq!(d1.lock().unwrap().update("CN:sh600519", mk(SignalKind::Neutral, 1)).kind, SignalKind::Neutral);
        assert_eq!(d1.lock().unwrap().update("CN:sh600519", mk(SignalKind::Buy, 2)).kind, SignalKind::Neutral);
        // User 2 first observation is unaffected by user 1's debouncer state
        assert_eq!(d2.lock().unwrap().update("CN:sh600519", mk(SignalKind::Buy, 2)).kind, SignalKind::Buy);
    }
}
