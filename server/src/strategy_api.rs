use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Timelike;
use chrono::Utc;
use quant_core::datasource::board_strength::LiveStrengthQuote;
use quant_core::datasource::market_clock::{
    beijing_now, beijing_now_iso, beijing_today_dash, current_radar_timing, MarketSession,
};
use quant_core::domain::{sym_key, KLineData, MinuteData, Quote, RadarPhase, SyncPayload};
use quant_core::strategy::{
    analyze_intraday_patterns, benchmark_index_for, compute_index_intraday_status, day_key,
    evaluate_stock_profile_with_context, evaluate_symbol_signal_from_base, is_cn_etf,
    is_eligible_a_share, is_strategy_eligible, sector_is_strong, supports_position,
    BenchmarkRegimeStore, IntradayContext, IntradayPatternSnapshot, LiveSignal, MarketRegime,
    PreparedLiveHistory, SignalDebouncer, StockEvalContext, StockPosition, StockStrategyProfile,
    StrategyOverviewResponse, StrategyPreference, StrengthTag, BENCHMARK_INDICES,
    MIN_BARS_FOR_BACKTEST, STRATEGY_ENGINE_VERSION,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::auth::{json_error, AuthUser};
use crate::db::ServerDb;
use crate::market_api::{default_market, fetch_quotes_cached, SymbolQuery};
use crate::state::AppState;

const DAILY_BARS_FETCH_COUNT: u32 = 750;
const MAX_CONCURRENT_FETCHES: usize = 4;
const INTRADAY_REFRESH_CONCURRENCY: usize = 3;
const MAX_INTRADAY_TARGETS: usize = 12;
const LIVE_STRENGTH_TTL_TRADING: Duration = Duration::from_secs(30);
const LIVE_STRENGTH_TTL_CLOSED: Duration = Duration::from_secs(120);
const INTRADAY_TTL_TRADING: Duration = Duration::from_secs(30);
const INTRADAY_TTL_CLOSED: Duration = Duration::from_secs(120);
const SETTING_CHART_COMPARE_MARKET_MODE: &str = "chart_compare_market_mode";

pub(crate) fn normalize_strategy_preference(_raw: &str) -> &'static str {
    "balanced"
}

pub(crate) fn parse_strategy_preference(_raw: &str) -> StrategyPreference {
    StrategyPreference::Balanced
}

fn user_pref_from_payload(_payload: &SyncPayload) -> StrategyPreference {
    StrategyPreference::Balanced
}

fn user_market_mode_from_payload(payload: &SyncPayload) -> &'static str {
    match payload
        .settings
        .get(SETTING_CHART_COMPARE_MARKET_MODE)
        .map(String::as_str)
    {
        Some("weighted") => "weighted",
        _ => "leading",
    }
}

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

struct UserSignalTracker {
    debouncer: SignalDebouncer,
    strength_tags: HashMap<String, StrengthTag>,
}

impl UserSignalTracker {
    fn new() -> Self {
        Self {
            debouncer: SignalDebouncer::new(3, 45),
            strength_tags: HashMap::new(),
        }
    }
}

#[derive(Default)]
struct SharedEngineInner {
    /// `"CN:sh600519"` -> `(bars, updated_day_bj)`
    daily_bars: HashMap<String, (Arc<Vec<KLineData>>, String)>,
    /// `"CN:sh600519"` -> `(bk_code, industry_name)` (GP-A only)
    industry_map: HashMap<String, (String, String)>,
    /// `"BK0475"` -> `(bars, updated_day_bj)` (persisted under `market = "IND"`)
    industry_bars: HashMap<String, (Arc<Vec<KLineData>>, String)>,
    /// `"CN:sh600519"` -> precomputed O(1) live indicator tail state
    live_histories: HashMap<String, Arc<PreparedLiveHistory>>,
    /// `"CN:sh600519"` -> `(profile (Balanced), updated_day_bj)`
    profiles: HashMap<String, (Arc<StockStrategyProfile>, String)>,
    /// Shared benchmark index regimes (daily map + latest state)
    benchmarks: BenchmarkRegimeStore,
    index_status: Option<((f64, bool), Instant)>,
    /// `"sh000001"` -> `updated_day_bj`
    benchmark_updated_day: HashMap<String, String>,
    /// `"CN:sh600519"` -> `(quote, market_mode, fetched_at)`
    live_strength_quotes: HashMap<String, (LiveStrengthQuote, String, Instant)>,
    /// `"CN:sh600519"` -> `(snapshot, fetched_at)` for 1-min intraday microstructure radar
    intraday_snapshots: HashMap<String, (IntradayPatternSnapshot, Instant)>,
}

/// Server-side shared A-share & ETF strategy backtest & real-time signal service.
///
/// Daily K-lines, industry daily K-lines, precomputed `PreparedLiveHistory` states, and
/// 2.5-year `StockStrategyProfile`s (stored under `Balanced`) are symbol-scoped and shared
/// behind a `RwLock` so concurrent readers evaluate in parallel. Per-user strategy preference,
/// positions, strength hysteresis tags, and anti-flicker debouncers remain user-scoped.
pub struct ServerStrategyEngine {
    db: Arc<ServerDb>,
    shared: RwLock<SharedEngineInner>,
    in_flight: Mutex<HashSet<String>>,
    intraday_in_flight: Mutex<HashSet<String>>,
    trackers: RwLock<HashMap<i64, Arc<Mutex<UserSignalTracker>>>>,
    fetch_sem: Arc<Semaphore>,
}

impl ServerStrategyEngine {
    pub fn new(db: Arc<ServerDb>) -> Self {
        let engine = Self {
            db,
            shared: RwLock::new(SharedEngineInner::default()),
            in_flight: Mutex::new(HashSet::new()),
            intraday_in_flight: Mutex::new(HashSet::new()),
            trackers: RwLock::new(HashMap::new()),
            fetch_sem: Arc::new(Semaphore::new(MAX_CONCURRENT_FETCHES)),
        };
        engine.restore_from_db();
        engine
    }

    fn tracker_for_user(&self, user_id: i64) -> Arc<Mutex<UserSignalTracker>> {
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
                .or_insert_with(|| Arc::new(Mutex::new(UserSignalTracker::new()))),
        )
    }

    fn restore_from_db(&self) {
        let today = beijing_today_dash();
        let klines = self.db.get_all_strategy_daily_klines().unwrap_or_default();
        let profiles = self.db.get_all_strategy_profiles().unwrap_or_default();

        let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
        let mut deferred_eligible: Vec<(String, String, Arc<Vec<KLineData>>)> = Vec::new();

        // Pass 1: benchmarks & industry boards (`market = "IND"`)
        for (code, market, bars, updated_day) in klines {
            let key = sym_key(&market, &code);
            let bars_arc = Arc::new(bars);
            if market == "IND" {
                st.industry_bars.insert(code, (bars_arc, updated_day));
            } else if BENCHMARK_INDICES.iter().any(|(c, _)| *c == code.as_str()) {
                st.benchmarks.update(&code, &bars_arc);
                st.benchmark_updated_day
                    .insert(code, updated_day.clone());
                st.daily_bars.insert(key, (bars_arc, updated_day));
            } else {
                if is_strategy_eligible(&code, &market) && !bars_arc.is_empty() {
                    deferred_eligible.push((code, market, Arc::clone(&bars_arc)));
                }
                st.daily_bars.insert(key, (bars_arc, updated_day));
            }
        }

        // Pass 2: build PreparedLiveHistory with benchmark context already populated
        for (code, market, bars_arc) in deferred_eligible {
            let key = sym_key(&market, &code);
            let is_etf = is_cn_etf(&code, &market);
            let bench_key = sym_key("CN", benchmark_index_for(&code));
            let bench_bars = st
                .daily_bars
                .get(&bench_key)
                .map(|(b, _)| b.as_slice());
            let ind_bars = if is_etf {
                None
            } else {
                st.industry_map
                    .get(&key)
                    .and_then(|(bk, _)| st.industry_bars.get(bk))
                    .map(|(b, _)| b.as_slice())
            };
            let lh = Arc::new(PreparedLiveHistory::from_historical_with_context(
                &bars_arc, bench_bars, ind_bars, is_etf, &today,
            ));
            st.live_histories.insert(key, lh);
        }

        for (profile, updated_day) in profiles {
            if is_strategy_eligible(&profile.code, &profile.market) {
                let key = sym_key(&profile.market, &profile.code);
                st.profiles.insert(key, (Arc::new(profile), updated_day));
            }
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
                if !is_strategy_eligible(&code, &market) {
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
            engine.ensure_industries_for(&st_clone, &to_run, false).await;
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
                if !is_strategy_eligible(code, market) {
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

        let known = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            st.industry_map.clone()
        };
        let (resolved, _) = state
            .board_client
            .resolve_primary_industries(&gp_a_pairs, &known)
            .await;

        let today = beijing_today_dash();
        let mut unique_bks: HashSet<String> = HashSet::new();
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
                            .map(|(b, day)| day != &today || b.len() < MIN_BARS_FOR_BACKTEST)
                            .unwrap_or(true)
                })
                .collect()
        };

        if !missing_bks.is_empty() {
            let fetched = state
                .board_client
                .fetch_industry_daily_history(&missing_bks, DAILY_BARS_FETCH_COUNT as usize)
                .await;
            let mut updates: Vec<(String, Arc<Vec<KLineData>>)> = Vec::with_capacity(fetched.len());
            for (bk, bars) in fetched {
                if !bars.is_empty() {
                    let _ = self.db.upsert_strategy_daily_kline(&bk, "IND", &bars, &today);
                    updates.push((bk, Arc::new(bars)));
                }
            }
            if !updates.is_empty() {
                let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
                for (bk, bars_arc) in updates {
                    st.industry_bars.insert(bk, (bars_arc, today.clone()));
                }
            }
        }
    }

    /// Cached lightweight live benchmark & primary industry quote fetcher (30s trading / 120s closed).
    pub async fn get_fresh_live_strength_quotes(
        &self,
        state: &AppState,
        items: &[(String, String)],
        market_mode: &str,
    ) -> HashMap<String, LiveStrengthQuote> {
        let ttl = if MarketSession::current().is_trading() {
            LIVE_STRENGTH_TTL_TRADING
        } else {
            LIVE_STRENGTH_TTL_CLOSED
        };
        let normalized_mode = if market_mode == "weighted" {
            "weighted"
        } else {
            "leading"
        };

        let mut out: HashMap<String, LiveStrengthQuote> = HashMap::with_capacity(items.len());
        let mut stale: Vec<(String, String)> = Vec::new();
        let known_industries: HashMap<String, (String, String)>;
        {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            known_industries = st.industry_map.clone();
            let now = Instant::now();
            for (code, market) in items {
                if !is_strategy_eligible(code, market) {
                    continue;
                }
                let key = sym_key(market, code);
                if let Some((q, cached_mode, ts)) = st.live_strength_quotes.get(&key) {
                    if cached_mode == normalized_mode && now.duration_since(*ts) < ttl {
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
            .fetch_live_strength_quotes(
                &stale,
                &known_industries,
                &state.leading_client,
                normalized_mode,
            )
            .await;

        if !fetched.is_empty() || !newly_discovered.is_empty() {
            let now = Instant::now();
            let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
            for (code, market, bk, name) in newly_discovered {
                st.industry_map.insert(sym_key(&market, &code), (bk, name));
            }
            for (k, q) in fetched {
                if let (Some(bk), Some(nm)) = (&q.industry_code, &q.industry_name) {
                    st.industry_map
                        .entry(k.clone())
                        .or_insert_with(|| (bk.clone(), nm.clone()));
                }
                out.insert(k.clone(), q.clone());
                st.live_strength_quotes
                    .insert(k, (q, normalized_mode.to_string(), now));
            }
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
        let fetched = fetch_daily_kline_with_fallback(state, code, market).await;
        let bars: Arc<Vec<KLineData>> = if fetched.len() >= 30 {
            let _ = self
                .db
                .upsert_strategy_daily_kline(code, market, &fetched, &today);
            let bars_arc = Arc::new(fetched);
            let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
            st.daily_bars
                .insert(key.clone(), (Arc::clone(&bars_arc), today.clone()));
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

        let is_etf = is_cn_etf(code, market);
        let bench_key = sym_key("CN", benchmark_index_for(code));
        let (bench_map, bench_bars, industry_name, industry_bars) = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            let regimes = st
                .benchmarks
                .composite_regimes()
                .cloned()
                .unwrap_or_default();
            let b_bars = st.daily_bars.get(&bench_key).map(|(b, _)| Arc::clone(b));
            let (i_name, i_bars) = if is_etf {
                (None, None)
            } else {
                match st.industry_map.get(&key) {
                    Some((bk, nm)) => (
                        Some(nm.clone()),
                        st.industry_bars.get(bk).map(|(b, _)| Arc::clone(b)),
                    ),
                    None => (None, None),
                }
            };
            (regimes, b_bars, i_name, i_bars)
        };

        let ctx = StockEvalContext {
            bench_bars: bench_bars.as_deref().map(Vec::as_slice),
            bench_regimes: &bench_map,
            industry_bars: industry_bars.as_deref().map(Vec::as_slice),
            industry_name,
            preference: StrategyPreference::Balanced,
        };
        let profile = evaluate_stock_profile_with_context(
            code,
            market,
            name,
            &bars,
            &ctx,
            beijing_now_iso(),
        );
        let lh = Arc::new(PreparedLiveHistory::from_historical_with_context(
            &bars,
            bench_bars.as_deref().map(Vec::as_slice),
            industry_bars.as_deref().map(Vec::as_slice),
            is_etf,
            &today,
        ));
        let _ = self.db.upsert_strategy_profile(&profile, &today);
        let profile_arc = Arc::new(profile.clone());
        let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
        st.live_histories.insert(key.clone(), lh);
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

    pub fn get_cached_intraday(&self, key: &str) -> Option<IntradayPatternSnapshot> {
        let ttl = if MarketSession::current().is_trading() {
            INTRADAY_TTL_TRADING
        } else {
            INTRADAY_TTL_CLOSED
        };
        let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
        st.intraday_snapshots
            .get(key)
            .filter(|(_, ts)| ts.elapsed() < ttl)
            .map(|(s, _)| s.clone())
    }

    /// Lightweight background 1-min intraday microstructure refresh (30s TTL, concurrency 3)
    /// for held positions and `PullbackReady` stocks so Mobile Ticker Bar receives real
    /// intraday radar signals automatically.
    pub fn refresh_intraday_background(
        self: &Arc<Self>,
        state: &AppState,
        targets: Vec<(String, String, Option<f64>)>,
    ) {
        if !MarketSession::current().is_trading() {
            return;
        }
        let ttl = INTRADAY_TTL_TRADING;
        let today = beijing_today_dash();
        let mut stale: Vec<(String, String, String, f64, Option<f64>, Vec<f64>, Vec<f64>, Option<f64>)> = Vec::new();
        {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            if !st.index_status.is_some_and(|(_, at)| at.elapsed() < ttl) {
                let key = sym_key("CN", "sh000852");
                if let Some(pc) = st
                    .daily_bars
                    .get(&key)
                    .and_then(|(bars, _)| {
                        bars.iter()
                            .rev()
                            .find(|b| day_key(&b.date) < today.as_str())
                    })
                    .map(|b| b.close)
                {
                    stale.push((
                        key,
                        "sh000852".into(),
                        "CN".into(),
                        pc,
                        None,
                        vec![],
                        vec![],
                        None,
                    ));
                }
            }
            let max_count = stale.len() + MAX_INTRADAY_TARGETS;
            for (code, market, vr) in targets {
                if stale.len() >= max_count {
                    break;
                }
                if !is_strategy_eligible(&code, &market) {
                    continue;
                }
                let key = sym_key(&market, &code);
                if st
                    .intraday_snapshots
                    .get(&key)
                    .is_some_and(|(_, ts)| ts.elapsed() < ttl)
                {
                    continue;
                }
                let Some((bars, _)) = st.daily_bars.get(&key) else {
                    continue;
                };
                if bars.is_empty() {
                    continue;
                }
                let lh = st.live_histories.get(&key);
                let prev_close = lh
                    .and_then(|h| h.prev_bar_close(None))
                    .unwrap_or_else(|| bars.last().map(|b| b.close).unwrap_or(0.0));
                let prev_ma5 = lh
                    .map(|h| h.prev_closes_for_ma5(None).to_vec())
                    .unwrap_or_default();
                let prev_ma10 = lh
                    .map(|h| h.prev_closes_for_ma10(None).to_vec())
                    .unwrap_or_default();
                let support_ma = st
                    .profiles
                    .get(&key)
                    .and_then(|(p, _)| p.trend_summary.as_ref())
                    .and_then(|t| t.support_ma_price);
                stale.push((key, code, market, prev_close, support_ma, prev_ma5, prev_ma10, vr));
            }
        }
        if stale.is_empty() {
            return;
        }
        let mut to_run = Vec::new();
        {
            let mut inflight = self.intraday_in_flight.lock().unwrap_or_else(|e| e.into_inner());
            for item in stale {
                if inflight.insert(item.0.clone()) {
                    to_run.push(item);
                }
            }
        }
        if to_run.is_empty() {
            return;
        }
        let engine = Arc::clone(self);
        let ds = Arc::clone(&state.ds_manager);
        let sem = Arc::new(Semaphore::new(INTRADAY_REFRESH_CONCURRENCY));
        tokio::spawn(async move {
            let mut handles = Vec::with_capacity(to_run.len());
            for (key, code, market, prev_close, support_ma, prev_ma5, prev_ma10, vr) in to_run {
                let eng = Arc::clone(&engine);
                let ds = Arc::clone(&ds);
                let sem = Arc::clone(&sem);
                let today_c = today.clone();
                handles.push(tokio::spawn(async move {
                    let _permit = sem.acquire().await;
                    let bars = ds
                        .fetch_minute_with_fallback(&code, &market, |_, _, _| {})
                        .await;
                    if code == "sh000852" {
                        if let Some(status) =
                            compute_index_intraday_status(&bars, &today_c, prev_close)
                        {
                            eng.shared
                                .write()
                                .unwrap_or_else(|e| e.into_inner())
                                .index_status = Some((status, Instant::now()));
                        }
                    } else if !bars.is_empty() {
                        let snap = analyze_intraday_patterns(
                            &bars,
                            &today_c,
                            prev_close,
                            support_ma,
                            &prev_ma5,
                            &prev_ma10,
                            vr,
                        );
                        let mut st = eng.shared.write().unwrap_or_else(|e| e.into_inner());
                        st.intraday_snapshots.insert(key.clone(), (snap, Instant::now()));
                    }
                    let mut inflight = eng.intraday_in_flight.lock().unwrap_or_else(|e| e.into_inner());
                    inflight.remove(&key);
                }));
            }
            for h in handles {
                let _ = h.await;
            }
        });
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

    /// Evaluate real-time signals for a user's eligible A-shares & ETFs strictly in memory.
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
        intraday_map: &HashMap<String, IntradayPatternSnapshot>,
        _user_pref: StrategyPreference,
        live_strength_quotes: &HashMap<String, LiveStrengthQuote>,
        phase_timing: (RadarPhase, bool, f64),
        immediate: bool,
    ) -> HashMap<String, LiveSignal> {
        let today = beijing_today_dash();
        let now_bj = beijing_now();
        let hhmm = now_bj.hour() * 100 + now_bj.minute();
        let now_ts = Utc::now().timestamp();
        let (phase, allow_sector_lag, vol_progress) = phase_timing;

        // Refresh only missing/stale PreparedLiveHistory entries (e.g. midnight rollover)
        let stale_keys: Vec<(String, String, String, Arc<Vec<KLineData>>)> = {
            let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
            let mut missing = Vec::new();
            for (code, market, _) in entries {
                if !is_strategy_eligible(code, market) {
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
                        missing.push((key, code.clone(), market.clone(), Arc::clone(bars)));
                    }
                }
            }
            missing
        };
        if !stale_keys.is_empty() {
            let rebuilt: Vec<(String, Arc<PreparedLiveHistory>)> = {
                let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
                stale_keys
                    .into_iter()
                    .map(|(k, code, market, bars)| {
                        let is_etf = is_cn_etf(&code, &market);
                        let bench_key = sym_key("CN", benchmark_index_for(&code));
                        let bench_bars = st
                            .daily_bars
                            .get(&bench_key)
                            .map(|(b, _)| b.as_slice());
                        let ind_bars = if is_etf {
                            None
                        } else {
                            st.industry_map
                                .get(&k)
                                .and_then(|(bk, _)| st.industry_bars.get(bk))
                                .map(|(b, _)| b.as_slice())
                        };
                        (
                            k,
                            Arc::new(PreparedLiveHistory::from_historical_with_context(
                                &bars, bench_bars, ind_bars, is_etf, &today,
                            )),
                        )
                    })
                    .collect()
            };
            let mut st = self.shared.write().unwrap_or_else(|e| e.into_inner());
            for (k, lh) in rebuilt {
                st.live_histories.insert(k, lh);
            }
        }

        // Lock ordering: fetch tracker Arc first (releases trackers map lock), then
        // hold shared.read() + per-user tracker lock for parallel evaluation.
        let tracker_arc = self.tracker_for_user(user_id);
        let st = self.shared.read().unwrap_or_else(|e| e.into_inner());
        let mut tracker = tracker_arc.lock().unwrap_or_else(|e| e.into_inner());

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
            let has_pos = positions_map.contains_key(&key);
            if cached_profile.is_none() && !has_pos {
                continue;
            }
            let Some(lh) = st.live_histories.get(&key) else {
                continue;
            };

            let profile_ref = cached_profile;

            let is_etf = is_cn_etf(code, market);
            let bench_regime = st.benchmarks.latest_for(code);
            let lsq = live_strength_quotes.get(&key);
            let (industry_name, industry_live_pct, industry_d5, industry_d20) = if is_etf {
                (None, None, None, None)
            } else {
                (
                    lsq.and_then(|q| q.industry_name.clone())
                        .or_else(|| st.industry_map.get(&key).map(|(_, n)| n.clone())),
                    lsq.and_then(|q| q.industry_d1),
                    lsq.and_then(|q| q.industry_d5),
                    lsq.and_then(|q| q.industry_d20),
                )
            };
            let previous_strength_tag = tracker.strength_tags.get(&key).copied();

            let display_name = if quote.name.is_empty() {
                name.as_str()
            } else {
                quote.name.as_str()
            };
            let pos = positions_map.get(&key);
            // collect_intraday_snapshots has already checked TTL and today's bars.
            let intraday = intraday_map.get(&key).cloned();
            let vwap = intraday.as_ref().and_then(|s| s.vwap);
            let index = st
                .index_status
                .filter(|(_, at)| at.elapsed() < Duration::from_secs(30))
                .map(|(status, _)| status);
            let sector_bars = st
                .industry_map
                .get(&key)
                .and_then(|(bk, _)| st.industry_bars.get(bk))
                .map(|(bars, _)| bars.as_slice());
            let ctx = IntradayContext {
                beijing_hhmm: Some(hhmm),
                composite_regime: st.benchmarks.latest_composite(),
                index_intraday_pct: index.map(|v| v.0),
                index_above_vwap: index.map(|v| v.1),
                sector_strong: if is_etf {
                    None
                } else {
                    sector_is_strong(sector_bars, industry_live_pct)
                },
                today_date: today.clone(),
                benchmark_regime: bench_regime,
                market_up,
                market_down,
                volume_ratio: volume_ratios.get(&key).copied(),
                vwap,
                intraday,
                phase,
                allow_sector_lag,
                vol_progress,
                benchmark_live_pct: lsq.and_then(|q| q.benchmark_d1),
                industry_name,
                industry_live_pct,
                industry_d5,
                industry_d20,
                previous_strength_tag,
            };
            let stable = evaluate_symbol_signal_from_base(
                &mut tracker.debouncer,
                &key,
                code,
                market,
                display_name,
                lh,
                quote,
                profile_ref,
                pos,
                &ctx,
                now_ts,
                immediate,
            );
            if let Some(tag) = stable.strength_context.as_ref().and_then(|c| c.tag) {
                tracker.strength_tags.insert(key.clone(), tag);
            } else {
                tracker.strength_tags.remove(&key);
            }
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
    let mut bars = state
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
        .await;
    if !matches!(MarketSession::current(), MarketSession::Closed) {
        let today = beijing_today_dash();
        bars.retain(|b| day_key(&b.date) < today.as_str());
    }
    bars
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

pub(crate) fn collect_intraday_snapshots(
    state: &AppState,
    symbols: impl IntoIterator<Item = (String, String)>,
    volume_ratios: &HashMap<String, f64>,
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
                let (prev_close, support_ma, prev_ma5, prev_ma10) = {
                    let st = state.strategy_engine.shared.read().unwrap_or_else(|e| e.into_inner());
                    let lh = st.live_histories.get(&key);
                    let pc = lh
                        .and_then(|h| h.prev_bar_close(None))
                        .unwrap_or_else(|| bars.first().map(|b| b.price).unwrap_or(0.0));
                    let pm5 = lh.map(|h| h.prev_closes_for_ma5(None).to_vec()).unwrap_or_default();
                    let pm10 = lh.map(|h| h.prev_closes_for_ma10(None).to_vec()).unwrap_or_default();
                    let sma = st
                        .profiles
                        .get(&key)
                        .and_then(|(p, _)| p.trend_summary.as_ref())
                        .and_then(|t| t.support_ma_price);
                    (pc, sma, pm5, pm10)
                };
                let snap = analyze_intraday_patterns(
                    &bars,
                    today,
                    prev_close,
                    support_ma,
                    &prev_ma5,
                    &prev_ma10,
                    volume_ratios.get(&key).copied(),
                );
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

#[derive(Debug, Deserialize)]
pub struct SetPreferenceReq {
    #[allow(dead_code)]
    #[serde(default)]
    pub preference: String,
}

#[derive(Debug, Serialize)]
pub struct SetPreferenceResp {
    pub version: i64,
    pub preference: String,
    #[serde(flatten)]
    pub bundle: MobileStrategyBundle,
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
    let user_pref = user_pref_from_payload(&payload);
    let market_mode = user_market_mode_from_payload(&payload);
    let watch_items = &payload.watchlist.items;
    let positions = payload.positions.unwrap_or_default();
    let positions_map: HashMap<String, StockPosition> = positions
        .iter()
        .map(|p| (sym_key(&p.market, &p.code), p.clone()))
        .collect();

    let mut eligible_entries: Vec<(String, String, String)> = Vec::new();
    let mut skipped_non_a_count = 0usize;
    for it in watch_items {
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
            p.apply_preference(user_pref);
            profiles.push(p);
        }
    }

    let today = beijing_today_dash();
    let eligible_pairs: Vec<(String, String)> = eligible_entries
        .iter()
        .map(|(code, market, _)| (code.clone(), market.clone()))
        .collect();
    let ratios = strategy_volume_ratios(state, &eligible_pairs).await;
    let intraday_map =
        collect_intraday_snapshots(state, eligible_pairs.iter().cloned(), &ratios, &today);
    let live_strength_quotes = if !eligible_pairs.is_empty() {
        state
            .strategy_engine
            .get_fresh_live_strength_quotes(state, &eligible_pairs, market_mode)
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
        user_pref,
        &live_strength_quotes,
        current_radar_timing(),
        true,
    );

    refresh_signal_minutes(state, &signal_map);
    let overview = StrategyOverviewResponse::build_with_preference(
        profiles,
        eligible_entries.len(),
        skipped_non_a_count,
        state.strategy_engine.get_benchmark_regimes(),
        false,
        eligible_entries.len(),
        eligible_entries.len(),
        user_pref,
    );

    MobileStrategyBundle {
        overview,
        signals: signal_map.into_values().collect(),
        positions,
    }
}

/// Benign no-op compatibility endpoint for older mobile clients.
pub async fn set_preference(
    State(state): State<AppState>,
    user: AuthUser,
    Json(_req): Json<SetPreferenceReq>,
) -> Response {
    let version = state
        .db
        .get_sync_snapshot(user.user_id)
        .ok()
        .flatten()
        .map(|r| r.version)
        .unwrap_or(0);
    let bundle = build_user_strategy_bundle(&state, user.user_id, false, None).await;
    (
        StatusCode::OK,
        Json(SetPreferenceResp {
            version,
            preference: "balanced".to_string(),
            bundle,
        }),
    )
        .into_response()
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
    let user_pref = user_pref_from_payload(&payload);
    let market_mode = user_market_mode_from_payload(&payload);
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
        .await
        .map(|mut p| {
            p.apply_preference(user_pref);
            p
        });

    let signal = recompute_single_signal(
        &state,
        user.user_id,
        &code,
        &market,
        &display_name,
        position.as_ref(),
        user_pref,
        market_mode,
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

    {
        let st = state.strategy_engine.shared.read().unwrap_or_else(|e| e.into_inner());
        if let Some(history) = st.live_histories.get(&sym_key(&market, &code)) {
            position.freeze_entry_low(history);
        }
    }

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

    let payload = load_user_sync_payload(&state, user.user_id);
    let user_pref = user_pref_from_payload(&payload);
    let market_mode = user_market_mode_from_payload(&payload);
    let signal = recompute_single_signal(
        &state,
        user.user_id,
        &code,
        &market,
        &code,
        Some(&position),
        user_pref,
        market_mode,
    )
    .await;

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

    let payload = load_user_sync_payload(&state, user.user_id);
    let user_pref = user_pref_from_payload(&payload);
    let market_mode = user_market_mode_from_payload(&payload);
    let signal = recompute_single_signal(
        &state,
        user.user_id,
        &code,
        &market,
        &code,
        None,
        user_pref,
        market_mode,
    )
    .await;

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

#[allow(clippy::too_many_arguments)]
async fn recompute_single_signal(
    state: &AppState,
    user_id: i64,
    code: &str,
    market: &str,
    display_name: &str,
    pos: Option<&StockPosition>,
    user_pref: StrategyPreference,
    market_mode: &str,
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
    let intraday_map = collect_intraday_snapshots(state, pair.clone(), &ratios, &today);
    let live_strength_quotes = state
        .strategy_engine
        .get_fresh_live_strength_quotes(state, &pair, market_mode)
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
        user_pref,
        &live_strength_quotes,
        current_radar_timing(),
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
    use quant_core::strategy::AttentionTier;
    let mut targets: Vec<_> = signals
        .values()
        .filter(|s| {
            s.has_position
                || matches!(
                    s.attention_tier,
                    AttentionTier::BuyTriggered | AttentionTier::BuyApproaching
                )
        })
        .collect();
    targets.sort_by_key(|s| {
        (
            !s.has_position,
            s.attention_tier != AttentionTier::BuyTriggered,
        )
    });
    state.strategy_engine.refresh_intraday_background(
        state,
        targets
            .into_iter()
            .map(|s| (s.code.clone(), s.market.clone(), s.volume_ratio))
            .collect(),
    );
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
            shrunk_win_rate: 58.0,
            oos_win_rate: 60.0,
            profit_factor: 1.8,
            expectancy_pct: 2.0,
            total_return_pct: 18.0,
            max_drawdown_pct: 6.0,
            trade_count: 8,
            oos_trade_count: 3,
            avg_holding_days: 5.0,
            eval_days: 625,
            bar_count,
            last_bar_date: "2026-12-19".to_string(),
            updated_at: updated_at.to_string(),
            engine_version,
            is_etf: false,
            industry_name: None,
            strength_stats: vec![],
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
