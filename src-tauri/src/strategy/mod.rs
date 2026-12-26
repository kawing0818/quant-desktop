use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, Timelike};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::cache::QuoteCache;
use crate::datasource::board_strength::StockBoardClient;
use crate::datasource::market::MarketOverviewClient;
use crate::datasource::market_clock::{
    beijing_now, beijing_now_iso, beijing_today_dash, MarketSession,
};
use crate::datasource::volume_compare::VolumeCompareClient;
use crate::datasource::DataSourceManager;
use crate::db::Database;
use crate::domain::{sym_key, Quote};
use crate::events::emit_or_warn;

use quant_core::strategy::{
    benchmark_index_for, day_key, evaluate_symbol_signal_from_base, fetch_daily_kline_clean,
    fetch_intraday_patterns_batch, is_cn_etf, is_eligible_a_share, is_strategy_eligible,
    prioritize_intraday_targets, strip_today_incomplete_if_trading, supports_position, LiveSignal,
    SharedStrategyCore, SignalDebouncer, SignalKind, StockPosition, StockStrategyProfile,
    StrategyOverviewResponse, DAILY_FETCH_COUNT, MAX_INTRADAY_TARGETS, MIN_BARS_FOR_BACKTEST,
    STRATEGY_ENGINE_VERSION,
};

/// 缓存内至少达到该根数且最新日期不过期时，无需重复拉取历史日 K。
const DAILY_FRESH_MIN_BARS: usize = 450;
/// 个股主行业映射本地缓存有效期（7 天）。
const INDUSTRY_MAP_MAX_AGE_SECS: i64 = 86_400 * 7;
/// 后台批量同步并发上限（保护上游行情接口，防止限流）。
const SYNC_CONCURRENCY: usize = 3;
/// 盘中辅助上下文（量比/市场宽度/候选股 VWAP/行业涨跌）刷新周期。
const INTRADAY_AUX_INTERVAL_SECS: u64 = 30;

#[derive(Debug, Clone, Serialize)]
pub struct StrategyProgressEvent {
    pub analyzing: bool,
    pub done: usize,
    pub total: usize,
}

/// 盘中实时触发的新买卖点提醒事件（同一轮合并推送，前端按提醒范围过滤展示）。
#[derive(Debug, Clone, Serialize)]
pub struct SignalAlertEvent {
    pub signal: LiveSignal,
    pub previous_kind: Option<SignalKind>,
    pub triggered_at: i64,
}

/// 盘中提醒状态追踪器：按北京时间自然日维护 `(sym_key, kind)` 当日去重集合。
#[derive(Debug, Default)]
struct IntradayAlertTracker {
    date: String,
    alerted: HashSet<(String, SignalKind)>,
}

impl IntradayAlertTracker {
    fn roll_day(&mut self, today: &str) {
        if self.date != today {
            self.date = today.to_string();
            self.alerted.clear();
        }
    }

    fn seed_baseline(&mut self, today: &str, key: &str, kind: SignalKind) {
        self.roll_day(today);
        if kind.is_actionable() {
            self.alerted.insert((key.to_string(), kind));
        }
    }

    fn check_and_record(
        &mut self,
        today: &str,
        key: &str,
        prev_kind: Option<SignalKind>,
        next: &LiveSignal,
        triggered_at: i64,
    ) -> Option<SignalAlertEvent> {
        self.roll_day(today);
        if !next.kind.is_actionable() {
            return None;
        }
        let Some(prev) = prev_kind else {
            self.alerted.insert((key.to_string(), next.kind));
            return None;
        };
        if prev == next.kind {
            return None;
        }
        self.alerted
            .insert((key.to_string(), next.kind))
            .then(|| SignalAlertEvent {
                signal: next.clone(),
                previous_kind: Some(prev),
                triggered_at,
            })
    }

    fn remove(&mut self, key: &str) {
        self.alerted.retain(|(k, _)| k != key);
    }
}

struct EngineState {
    core: SharedStrategyCore,
    watchlist_cache: Vec<crate::domain::WatchItem>,
    watchlist_loaded: bool,
    positions: HashMap<String, StockPosition>,
    live_signals: HashMap<String, LiveSignal>,
    debouncer: SignalDebouncer,
    alert_tracker: IntradayAlertTracker,
    volume_ratios: HashMap<String, (f64, Instant)>,
    market_breadth: (u32, u32),
    analyzing: bool,
    progress_done: usize,
    progress_total: usize,
}

impl EngineState {
    fn new() -> Self {
        Self {
            core: SharedStrategyCore::default(),
            watchlist_cache: Vec::new(),
            watchlist_loaded: false,
            positions: HashMap::new(),
            live_signals: HashMap::new(),
            debouncer: SignalDebouncer::new(3, 30),
            alert_tracker: IntradayAlertTracker::default(),
            volume_ratios: HashMap::new(),
            market_breadth: (0, 0),
            analyzing: false,
            progress_done: 0,
            progress_total: 0,
        }
    }
}

/// 跨窗口统一的 A 股与场内 ETF 波段回测与盘中实时买卖点引擎。
pub struct StrategyEngine {
    db: Arc<Database>,
    ds_manager: Arc<DataSourceManager>,
    quote_cache: Arc<QuoteCache>,
    market_client: Arc<MarketOverviewClient>,
    volume_client: Arc<VolumeCompareClient>,
    board_client: Arc<StockBoardClient>,
    state: Mutex<EngineState>,
    sync_lock: tokio::sync::Mutex<()>,
}

impl StrategyEngine {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Arc<Database>,
        ds_manager: Arc<DataSourceManager>,
        quote_cache: Arc<QuoteCache>,
        market_client: Arc<MarketOverviewClient>,
        volume_client: Arc<VolumeCompareClient>,
        board_client: Arc<StockBoardClient>,
    ) -> Self {
        Self {
            db,
            ds_manager,
            quote_cache,
            market_client,
            volume_client,
            board_client,
            state: Mutex::new(EngineState::new()),
            sync_lock: tokio::sync::Mutex::new(()),
        }
    }

    fn recent_trading_cutoff_date() -> String {
        let mut d = beijing_now().date_naive() - chrono::Duration::days(1);
        while matches!(d.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
            d -= chrono::Duration::days(1);
        }
        d.format("%Y-%m-%d").to_string()
    }

    /// 启动时从 SQLite 恢复缓存的日 K、行业日 K、策略画像与持仓，零网络等待即刻产出初始信号。
    pub fn restore_from_db(&self) {
        let watchlist = self.db.get_watchlist().unwrap_or_default();
        let profiles = self.db.get_all_strategy_profiles().unwrap_or_default();
        let positions = self.db.get_all_positions().unwrap_or_default();
        let industry_map = self
            .db
            .get_stock_industry_map(INDUSTRY_MAP_MAX_AGE_SECS)
            .unwrap_or_default();
        let all_klines = self.db.get_all_daily_klines().unwrap_or_default();
        let today = beijing_today_dash();

        let eligible_set: HashSet<String> = watchlist
            .iter()
            .filter(|w| is_strategy_eligible(&w.code, &w.market))
            .map(|w| sym_key(&w.market, &w.code))
            .collect();
        let kline_rows: Vec<_> = all_klines
            .into_iter()
            .filter_map(|(k, bars)| {
                let (market, code) = k.split_once(':')?;
                Some((code.to_string(), market.to_string(), bars, String::new()))
            })
            .collect();
        let profile_rows: Vec<_> = profiles
            .into_iter()
            .map(|p| {
                let day = day_key(&p.updated_at).to_string();
                (p, day)
            })
            .collect();

        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.core.industry_map = industry_map;
            st.core
                .restore_klines_and_profiles(kline_rows, profile_rows, Some(&eligible_set), &today);
            for pos in positions {
                if supports_position(&pos.code, &pos.market) {
                    st.positions.insert(sym_key(&pos.market, &pos.code), pos);
                }
            }
            st.watchlist_cache = watchlist;
            st.watchlist_loaded = true;
        }

        self.evaluate_all_in_memory(true, false);
    }

    pub fn spawn_background_tasks(self: &Arc<Self>, app_handle: AppHandle) {
        let engine = self.clone();
        let app_for_init = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            engine.sync_and_analyze_watchlist(&app_for_init, false).await;
        });

        let engine_aux = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(6)).await;
            loop {
                if MarketSession::current().is_trading() {
                    engine_aux.refresh_intraday_aux(&app_handle, false).await;
                }
                tokio::time::sleep(Duration::from_secs(INTRADAY_AUX_INTERVAL_SECS)).await;
            }
        });
    }

    pub fn on_quotes_updated(self: &Arc<Self>, app_handle: &AppHandle, immediate: bool) {
        let (signals, alerts) = self.evaluate_all_in_memory(immediate, !immediate);
        if let Some(updated) = signals {
            emit_or_warn(app_handle, "signals-updated", &updated);
        }
        if !alerts.is_empty() {
            emit_or_warn(app_handle, "signal-triggered", &alerts);
        }
    }

    pub fn on_watchlist_changed(self: &Arc<Self>, app_handle: AppHandle) {
        let engine = self.clone();
        tauri::async_runtime::spawn(async move {
            let watchlist = engine.db.get_watchlist().unwrap_or_default();
            let alive: HashSet<String> = watchlist
                .iter()
                .filter(|w| is_strategy_eligible(&w.code, &w.market))
                .map(|w| sym_key(&w.market, &w.code))
                .collect();

            let mut missing = false;
            {
                let mut st = engine.state.lock().unwrap_or_else(|e| e.into_inner());
                let is_bench = |k: &str| {
                    k.strip_prefix("CN:").is_some_and(|c| {
                        quant_core::strategy::BENCHMARK_INDICES
                            .iter()
                            .any(|(b, _)| *b == c)
                    })
                };
                let stale_keys: HashSet<String> = st
                    .live_signals
                    .keys()
                    .chain(st.core.daily_bars.keys())
                    .chain(st.core.live_histories.keys())
                    .filter(|k| !is_bench(k) && !alive.contains(*k))
                    .cloned()
                    .collect();
                for k in stale_keys {
                    st.live_signals.remove(&k);
                    st.debouncer.remove(&k);
                    st.alert_tracker.remove(&k);
                    st.core.remove_symbol(&k);
                }
                for item in &watchlist {
                    if !is_strategy_eligible(&item.code, &item.market) {
                        continue;
                    }
                    let key = sym_key(&item.market, &item.code);
                    let up_to_date = st
                        .core
                        .profiles
                        .get(&key)
                        .is_some_and(|(p, _)| p.engine_version == STRATEGY_ENGINE_VERSION)
                        && st.core.daily_bars.contains_key(&key);
                    if !up_to_date {
                        missing = true;
                        break;
                    }
                }
                st.watchlist_cache = watchlist;
                st.watchlist_loaded = true;
            }

            if missing {
                engine.sync_and_analyze_watchlist(&app_handle, false).await;
            } else if let (Some(signals), _) = engine.evaluate_all_in_memory(true, false) {
                emit_or_warn(&app_handle, "signals-updated", &signals);
            }
        });
    }

    async fn ensure_benchmarks_and_industries(
        &self,
        eligible: &[(String, String, String)],
        freshness: &HashMap<String, (usize, String)>,
        cutoff: &str,
        force_fetch: bool,
    ) {
        let mut needed_benchmarks: HashSet<&'static str> = eligible
            .iter()
            .map(|(code, _, _)| benchmark_index_for(code))
            .collect();
        needed_benchmarks.insert("sh000852");
        needed_benchmarks.insert("sh000001");
        let today = beijing_today_dash();

        for &bench_code in &needed_benchmarks {
            let bench_key = sym_key("CN", bench_code);
            let need_fetch = force_fetch
                || Self::needs_daily_refresh_from_freshness(freshness.get(&bench_key), None, cutoff);
            if need_fetch {
                let bars = fetch_daily_kline_clean(&self.ds_manager, bench_code, "CN").await;
                if !bars.is_empty() {
                    let _ = self.db.upsert_daily_klines(bench_code, "CN", &bars);
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.core.insert_benchmark(bench_code, bars, today.clone());
                }
            } else {
                let has_mem = self
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .core
                    .daily_bars
                    .get(&bench_key)
                    .is_some_and(|(b, _)| !b.is_empty());
                if !has_mem {
                    if let Ok(bars) = self.db.get_daily_klines(bench_code, "CN") {
                        if !bars.is_empty() {
                            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                            st.core.insert_benchmark(bench_code, bars, today.clone());
                        }
                    }
                }
            }
        }

        let gp_a_pairs: Vec<(String, String)> = eligible
            .iter()
            .filter(|(code, market, _)| is_eligible_a_share(code, market))
            .map(|(code, market, _)| (code.clone(), market.clone()))
            .collect();
        if gp_a_pairs.is_empty() {
            return;
        }

        let mut known_industries = self
            .db
            .get_stock_industry_map(INDUSTRY_MAP_MAX_AGE_SECS)
            .unwrap_or_default();
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            for (k, v) in &st.core.industry_map {
                known_industries.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }

        let (resolved, newly_discovered) = self
            .board_client
            .resolve_primary_industries(&gp_a_pairs, &known_industries)
            .await;
        if !newly_discovered.is_empty() {
            if let Err(e) = self.db.upsert_stock_industry_batch(&newly_discovered) {
                log::warn!("[strategy] failed to persist stock_industry_cache: {}", e);
            }
        }

        let mut unique_bks: HashSet<String> = HashSet::new();
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            for (k, pair) in resolved {
                unique_bks.insert(pair.0.clone());
                st.core.industry_map.insert(k, pair);
            }
        }

        let mut missing_bks = Vec::new();
        for bk in &unique_bks {
            let ind_key = sym_key("IND", bk);
            if force_fetch
                || Self::needs_daily_refresh_from_freshness(freshness.get(&ind_key), None, cutoff)
            {
                missing_bks.push(bk.clone());
            } else {
                let has_mem = self
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .core
                    .industry_bars
                    .get(bk)
                    .is_some_and(|(b, _)| !b.is_empty());
                if !has_mem {
                    if let Ok(bars) = self.db.get_daily_klines(bk, "IND") {
                        if !bars.is_empty() {
                            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                            st.core.insert_industry_bars(bk.clone(), bars, today.clone());
                        }
                    }
                }
            }
        }

        if !missing_bks.is_empty() {
            let fetched_ind = self
                .board_client
                .fetch_industry_daily_history(&missing_bks, DAILY_FETCH_COUNT as usize)
                .await;
            let mut to_insert = Vec::with_capacity(fetched_ind.len());
            for (bk, raw_bars) in fetched_ind {
                if raw_bars.is_empty() {
                    continue;
                }
                let completed = strip_today_incomplete_if_trading(&raw_bars);
                let to_store = if !completed.is_empty() {
                    completed
                } else {
                    raw_bars
                };
                let _ = self.db.upsert_daily_klines(&bk, "IND", &to_store);
                let effective = self.db.get_daily_klines(&bk, "IND").unwrap_or(to_store);
                to_insert.push((bk, effective));
            }
            if !to_insert.is_empty() {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                for (bk, bars) in to_insert {
                    st.core.insert_industry_bars(bk, bars, today.clone());
                }
            }
        }
    }

    pub async fn sync_and_analyze_watchlist(
        self: &Arc<Self>,
        app_handle: &AppHandle,
        force_fetch: bool,
    ) {
        {
            let _guard = self.sync_lock.lock().await;
            let watchlist = self.db.get_watchlist().unwrap_or_default();
            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.watchlist_cache = watchlist.clone();
                st.watchlist_loaded = true;
            }
            let eligible: Vec<(String, String, String)> = watchlist
                .into_iter()
                .filter(|w| is_strategy_eligible(&w.code, &w.market))
                .map(|w| (w.code, w.market, w.name))
                .collect();

            let total = eligible.len();
            self.set_progress(app_handle, true, 0, total);

            let cutoff = Self::recent_trading_cutoff_date();
            let freshness = self.db.get_daily_kline_freshness().unwrap_or_default();
            self.ensure_benchmarks_and_industries(&eligible, &freshness, &cutoff, force_fetch)
                .await;

            let cached_profiles: HashMap<String, Arc<StockStrategyProfile>> = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.core
                    .profiles
                    .iter()
                    .map(|(k, (p, _))| (k.clone(), Arc::clone(p)))
                    .collect()
            };

            let done_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let sem = Arc::new(tokio::sync::Semaphore::new(SYNC_CONCURRENCY));
            let mut join_set = tokio::task::JoinSet::new();
            for (code, market, name) in eligible {
                let engine = Arc::clone(self);
                let sem = sem.clone();
                let done_counter = done_counter.clone();
                let app = app_handle.clone();
                let key = sym_key(&market, &code);
                let need_fetch = force_fetch
                    || Self::needs_daily_refresh_from_freshness(
                        freshness.get(&key),
                        cached_profiles.get(&key).map(Arc::as_ref),
                        &cutoff,
                    );
                join_set.spawn(async move {
                    let _permit = sem.acquire().await.ok();
                    engine.analyze_one_inner(&code, &market, &name, need_fetch).await;
                    let done = done_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    engine.set_progress(&app, true, done, total);
                    tokio::time::sleep(Duration::from_millis(60)).await;
                });
            }
            while join_set.join_next().await.is_some() {}

            self.set_progress(app_handle, false, total, total);
            emit_or_warn(app_handle, "strategy-profiles-updated", ());
            if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
                emit_or_warn(app_handle, "signals-updated", &signals);
            }
        }

        self.refresh_intraday_aux(app_handle, true).await;
    }

    async fn analyze_one_inner(&self, code: &str, market: &str, name: &str, need_fetch: bool) {
        if !is_strategy_eligible(code, market) {
            return;
        }
        let key = sym_key(market, code);
        let bars = if need_fetch {
            let fetched = fetch_daily_kline_clean(&self.ds_manager, code, market).await;
            if !fetched.is_empty() {
                let _ = self.db.upsert_daily_klines(code, market, &fetched);
                self.db.get_daily_klines(code, market).unwrap_or(fetched)
            } else {
                self.db.get_daily_klines(code, market).unwrap_or_default()
            }
        } else {
            let cached = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.core.daily_bars.get(&key).map(|(b, _)| (**b).clone())
            };
            match cached {
                Some(b) if !b.is_empty() => b,
                _ => self.db.get_daily_klines(code, market).unwrap_or_default(),
            }
        };

        if bars.is_empty() {
            return;
        }

        let profile = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.core
                .evaluate_profile_for_bars(code, market, name, &bars, beijing_now_iso())
        };
        if let Err(e) = self.db.upsert_strategy_profile(&profile) {
            log::warn!(
                "[strategy] failed to persist profile for {}:{}: {}",
                market, code, e
            );
        }

        let today = beijing_today_dash();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.core
            .insert_daily_and_profile(key, Arc::new(bars), profile, &today);
    }

    async fn refresh_intraday_aux(&self, app_handle: &AppHandle, silent: bool) {
        let breadth = if let Some(sum) = self
            .market_client
            .cached_summary(Duration::from_secs(60))
        {
            Some((sum.up, sum.down))
        } else {
            self.market_client
                .fetch_market_breadth()
                .await
                .ok()
                .map(|(u, d, _)| (u, d))
        };

        let eligible_pairs: Vec<(String, String)> = self
            .db
            .get_watchlist()
            .unwrap_or_default()
            .into_iter()
            .filter(|w| is_strategy_eligible(&w.code, &w.market))
            .map(|w| (w.code, w.market))
            .collect();

        let deltas = if !eligible_pairs.is_empty() {
            self.volume_client
                .fetch_ticker_deltas(eligible_pairs.clone())
                .await
        } else {
            HashMap::new()
        };

        let mut known_industries = self
            .db
            .get_stock_industry_map(INDUSTRY_MAP_MAX_AGE_SECS)
            .unwrap_or_default();
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            for (k, v) in &st.core.industry_map {
                known_industries.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }

        let (live_industry, newly_discovered) = if !eligible_pairs.is_empty() {
            self.board_client
                .fetch_live_industry_quotes(&eligible_pairs, &known_industries)
                .await
        } else {
            (HashMap::new(), Vec::new())
        };

        if !newly_discovered.is_empty() {
            if let Err(e) = self.db.upsert_stock_industry_batch(&newly_discovered) {
                log::warn!("[strategy] failed to persist stock_industry_cache: {}", e);
            }
        }

        let today = beijing_today_dash();
        let (index_pc, targets) = if MarketSession::current().is_trading() {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let idx_pc = st.core.sh000852_prev_close_if_stale(&today);
            let targets: Vec<(String, String)> =
                prioritize_intraday_targets(st.live_signals.values(), MAX_INTRADAY_TARGETS)
                    .into_iter()
                    .filter(|(c, m)| {
                        st.core
                            .daily_bars
                            .get(&sym_key(m, c))
                            .is_some_and(|(b, _)| !b.is_empty())
                    })
                    .collect();
            (idx_pc, targets)
        } else {
            (None, Vec::new())
        };

        let (index_status, fresh_intraday) =
            fetch_intraday_patterns_batch(&self.ds_manager, &today, index_pc, targets).await;

        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if let Some(b) = breadth {
                st.market_breadth = b;
            }
            for (k, d) in deltas {
                if let Some(vr) = d.volume_ratio.filter(|v| v.is_finite() && *v > 0.0) {
                    st.volume_ratios.insert(k, (vr, now));
                }
            }
            st.core
                .merge_live_industry_quotes(newly_discovered, live_industry, now);
            st.core
                .update_intraday_results(index_status, fresh_intraday, now);
        }

        let (signals, alerts) = self.evaluate_all_in_memory(silent, !silent);
        if let Some(updated) = signals {
            emit_or_warn(app_handle, "signals-updated", &updated);
        }
        if !alerts.is_empty() {
            emit_or_warn(app_handle, "signal-triggered", &alerts);
        }
    }

    fn needs_daily_refresh_from_freshness(
        entry: Option<&(usize, String)>,
        profile: Option<&StockStrategyProfile>,
        cutoff: &str,
    ) -> bool {
        match entry {
            Some((count, last)) if *count >= DAILY_FRESH_MIN_BARS => day_key(last) < cutoff,
            Some((count, last)) if *count >= MIN_BARS_FOR_BACKTEST && day_key(last) >= cutoff => {
                match profile {
                    Some(p) => {
                        p.engine_version != STRATEGY_ENGINE_VERSION
                            || day_key(&p.last_bar_date) < cutoff
                    }
                    None => true,
                }
            }
            _ => true,
        }
    }

    fn set_progress(&self, app_handle: &AppHandle, analyzing: bool, done: usize, total: usize) {
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.analyzing = analyzing;
            st.progress_done = done;
            st.progress_total = total;
        }
        emit_or_warn(
            app_handle,
            "strategy-analysis-progress",
            &StrategyProgressEvent {
                analyzing,
                done,
                total,
            },
        );
    }

    fn sort_alert_events(alerts: &mut [SignalAlertEvent]) {
        alerts.sort_by(|a, b| {
            b.signal
                .kind
                .sort_rank()
                .cmp(&a.signal.kind.sort_rank())
                .then_with(|| {
                    b.signal
                        .win_rate
                        .partial_cmp(&a.signal.win_rate)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| b.signal.score.cmp(&a.signal.score))
        });
    }

    fn evaluate_all_in_memory(
        &self,
        immediate: bool,
        allow_alerts: bool,
    ) -> (Option<Vec<LiveSignal>>, Vec<SignalAlertEvent>) {
        let needs_watchlist = !self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .watchlist_loaded;
        let fetched_watchlist = needs_watchlist.then(|| self.db.get_watchlist().unwrap_or_default());
        let quotes: HashMap<String, Quote> = self
            .quote_cache
            .get_all_quotes()
            .into_iter()
            .map(|q| (sym_key(&q.market, &q.code), q))
            .collect();

        let today = beijing_today_dash();
        let now_bj = beijing_now();
        let hhmm = now_bj.hour() * 100 + now_bj.minute();
        let now_ts = chrono::Utc::now().timestamp();
        let now_inst = Instant::now();
        let session = MarketSession::current();
        let is_trading = session.is_trading();
        let is_session_open = session.is_session_open();
        let emit_alerts = allow_alerts && !immediate && is_trading;

        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let st = &mut *guard;
        if let Some(wl) = fetched_watchlist {
            if !st.watchlist_loaded {
                st.watchlist_cache = wl;
                st.watchlist_loaded = true;
            }
        }
        let breadth = st.market_breadth;

        let mut changed_any = false;
        let mut results: Vec<LiveSignal> = Vec::with_capacity(st.watchlist_cache.len());
        let mut alerts: Vec<SignalAlertEvent> = Vec::new();

        for item in &st.watchlist_cache {
            if !is_strategy_eligible(&item.code, &item.market) {
                continue;
            }
            let key = sym_key(&item.market, &item.code);
            let Some(quote) = quotes.get(&key) else {
                continue;
            };
            if st.core.ensure_live_history(&key, &today).is_none() {
                continue;
            }
            let prepared = Arc::clone(st.core.live_histories.get(&key).unwrap());

            let vol_ratio = st
                .volume_ratios
                .get(&key)
                .filter(|(_, ts)| now_inst.duration_since(*ts) < Duration::from_secs(120))
                .map(|(v, _)| *v);
            let intraday = st
                .core
                .intraday_snapshots
                .get(&key)
                .filter(|(_, ts)| now_inst.duration_since(*ts) < Duration::from_secs(120))
                .map(|(s, _)| s.clone());
            let industry_live_pct = if is_cn_etf(&item.code, &item.market) {
                None
            } else {
                st.core
                    .live_industry_quotes
                    .get(&key)
                    .filter(|(_, ts)| {
                        !is_trading || now_inst.duration_since(*ts) < Duration::from_secs(120)
                    })
                    .and_then(|(q, _)| q.industry_d1)
            };

            let ctx = st.core.build_intraday_context(
                &item.code,
                &item.market,
                &key,
                &today,
                hhmm,
                is_session_open,
                breadth,
                vol_ratio,
                intraday,
                industry_live_pct,
            );

            let prev_kind = st.live_signals.get(&key).map(|s| s.kind);
            let profile = st.core.profiles.get(&key).map(|(p, _)| p.as_ref());
            let pos = st.positions.get(&key);
            let confirmed = evaluate_symbol_signal_from_base(
                &mut st.debouncer,
                &key,
                &item.code,
                &item.market,
                &item.name,
                &prepared,
                quote,
                profile,
                pos,
                &ctx,
                now_ts,
                immediate,
            );

            if emit_alerts {
                if let Some(ev) = st
                    .alert_tracker
                    .check_and_record(&today, &key, prev_kind, &confirmed, now_ts)
                {
                    alerts.push(ev);
                }
            } else {
                st.alert_tracker.seed_baseline(&today, &key, confirmed.kind);
            }

            let is_diff = match st.live_signals.get(&key) {
                Some(prev) => {
                    prev.kind != confirmed.kind
                        || prev.badge_text != confirmed.badge_text
                        || prev.reason != confirmed.reason
                        || prev.score != confirmed.score
                        || prev.has_position != confirmed.has_position
                        || (prev.current_price - confirmed.current_price).abs() > 0.0005
                        || prev.radar_status != confirmed.radar_status
                        || prev.resonance_tag != confirmed.resonance_tag
                        || prev.key_level_price != confirmed.key_level_price
                        || prev.setup != confirmed.setup
                        || prev.backtest_trade_count != confirmed.backtest_trade_count
                        || prev.n_stop_price != confirmed.n_stop_price
                        || prev.stop_loss_price != confirmed.stop_loss_price
                }
                None => true,
            };
            if is_diff {
                changed_any = true;
            }
            st.live_signals.insert(key, confirmed.clone());
            results.push(confirmed);
        }

        if !alerts.is_empty() {
            Self::sort_alert_events(&mut alerts);
        }

        ((changed_any || immediate).then_some(results), alerts)
    }

    // ── 对外查询与写操作（供 commands/strategy.rs 调用） ──

    pub fn get_overview(&self) -> StrategyOverviewResponse {
        let watchlist = self.db.get_watchlist().unwrap_or_default();
        let mut eligible_keys = Vec::new();
        let mut skipped_non_a_count = 0usize;
        for w in watchlist {
            if is_strategy_eligible(&w.code, &w.market) {
                eligible_keys.push(sym_key(&w.market, &w.code));
            } else {
                skipped_non_a_count += 1;
            }
        }

        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let profiles: Vec<StockStrategyProfile> = eligible_keys
            .iter()
            .filter_map(|key| st.core.profiles.get(key).map(|(p, _)| (**p).clone()))
            .collect();

        StrategyOverviewResponse::build(
            profiles,
            eligible_keys.len(),
            skipped_non_a_count,
            st.core.benchmarks.all_latest(),
            st.analyzing,
            st.progress_done,
            st.progress_total,
        )
    }

    pub fn get_live_signals(&self) -> Vec<LiveSignal> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.live_signals.values().cloned().collect()
    }

    pub fn get_stock_detail(&self, code: &str, market: &str) -> Option<StockStrategyProfile> {
        if !is_strategy_eligible(code, market) {
            return None;
        }
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.core
            .profiles
            .get(&sym_key(market, code))
            .map(|(p, _)| (**p).clone())
    }

    pub fn get_positions(&self) -> Vec<StockPosition> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.positions.values().cloned().collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_position(
        &self,
        app_handle: &AppHandle,
        code: String,
        market: String,
        cost_price: f64,
        quantity: Option<f64>,
        stop_loss_pct: Option<f64>,
        take_profit_pct: Option<f64>,
        stop_loss_price: Option<f64>,
        entry_date: Option<String>,
        auto_stop_price: Option<f64>,
        partial_tp_done: Option<bool>,
    ) -> Result<StockPosition, String> {
        if !supports_position(&code, &market) {
            return Err("指数不支持设置持仓成本".to_string());
        }
        let mut pos = StockPosition::validated_new(
            code.clone(),
            market.clone(),
            cost_price,
            quantity,
            stop_loss_pct,
            take_profit_pct,
            stop_loss_price,
            beijing_now_iso(),
        )?
        .with_tracking(entry_date, auto_stop_price, partial_tp_done.unwrap_or(false))?;
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.core.freeze_entry_low(&mut pos);
        }
        self.db
            .upsert_position(&pos)
            .map_err(|e| format!("保存持仓失败: {}", e))?;

        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.positions.insert(sym_key(&market, &code), pos.clone());
        }
        emit_or_warn(app_handle, "positions-changed", ());
        if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
            emit_or_warn(app_handle, "signals-updated", &signals);
        }
        Ok(pos)
    }

    pub fn delete_position(
        &self,
        app_handle: &AppHandle,
        code: &str,
        market: &str,
    ) -> Result<(), String> {
        self.db
            .delete_position(code, market)
            .map_err(|e| format!("删除持仓失败: {}", e))?;
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.positions.remove(&sym_key(market, code));
        }
        emit_or_warn(app_handle, "positions-changed", ());
        if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
            emit_or_warn(app_handle, "signals-updated", &signals);
        }
        Ok(())
    }

    pub async fn refresh_single_stock(
        &self,
        app_handle: &AppHandle,
        code: &str,
        market: &str,
    ) -> Result<Option<StockStrategyProfile>, String> {
        if !is_strategy_eligible(code, market) {
            return Ok(None);
        }
        let _guard = self.sync_lock.lock().await;
        let name = self
            .db
            .get_watchlist()
            .unwrap_or_default()
            .into_iter()
            .find(|w| w.code == code && w.market == market)
            .map(|w| w.name)
            .unwrap_or_else(|| code.to_string());

        let cutoff = Self::recent_trading_cutoff_date();
        let freshness = self.db.get_daily_kline_freshness().unwrap_or_default();
        let eligible = vec![(code.to_string(), market.to_string(), name.clone())];
        self.ensure_benchmarks_and_industries(&eligible, &freshness, &cutoff, false)
            .await;

        self.analyze_one_inner(code, market, &name, true).await;
        emit_or_warn(app_handle, "strategy-profiles-updated", ());
        if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
            emit_or_warn(app_handle, "signals-updated", &signals);
        }
        Ok(self.get_stock_detail(code, market))
    }

    pub fn reload_positions(&self, app_handle: &AppHandle) {
        let positions = self.db.get_all_positions().unwrap_or_default();
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.positions.clear();
            for pos in positions {
                if supports_position(&pos.code, &pos.market) {
                    st.positions.insert(sym_key(&pos.market, &pos.code), pos);
                }
            }
        }
        emit_or_warn(app_handle, "positions-changed", ());
        if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
            emit_or_warn(app_handle, "signals-updated", &signals);
        }
    }
}

pub fn notify_watchlist_changed(app_handle: &AppHandle) {
    if let Some(engine) = app_handle.try_state::<Arc<StrategyEngine>>() {
        engine.inner().clone().on_watchlist_changed(app_handle.clone());
    }
}

pub fn notify_positions_reloaded(app_handle: &AppHandle) {
    if let Some(engine) = app_handle.try_state::<Arc<StrategyEngine>>() {
        engine.inner().reload_positions(app_handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quant_core::strategy::MarketRegime;

    fn sample_live_signal(code: &str, name: &str, kind: SignalKind, win_rate: f64) -> LiveSignal {
        LiveSignal {
            attention_tier: Default::default(),
            radar_status: Default::default(),
            setup: None,
            key_level_price: None,
            key_level_label: None,
            invalidation_price: None,
            invalidation_pct: None,
            resonance_tag: None,
            backtest_trade_count: 0,
            code: code.to_string(),
            market: "CN".to_string(),
            name: name.to_string(),
            kind,
            win_rate,
            score: 85,
            current_price: 100.0,
            stop_loss_price: Some(95.0),
            volume_ratio: Some(1.1),
            market_regime: MarketRegime::Bullish,
            has_position: false,
            reason: "测试触发".to_string(),
            badge_text: "平台突破".to_string(),
            n_stop_price: Some(95.0),
            updated_at: 1_700_000_000,
        }
    }

    #[test]
    fn intraday_alert_tracker_suppresses_baseline_and_first_seen() {
        let mut tracker = IntradayAlertTracker::default();
        let today = "2026-12-15";
        let key = "CN:sh600519";

        tracker.seed_baseline(today, key, SignalKind::Buy);
        let sig_buy = sample_live_signal("sh600519", "贵州茅台", SignalKind::Buy, 68.0);
        assert!(tracker
            .check_and_record(today, key, Some(SignalKind::Neutral), &sig_buy, 100)
            .is_none());

        let key2 = "CN:sz300750";
        let sig2 = sample_live_signal("sz300750", "宁德时代", SignalKind::Buy, 65.0);
        assert!(tracker
            .check_and_record(today, key2, None, &sig2, 101)
            .is_none());
    }

    #[test]
    fn intraday_alert_tracker_emits_distinct_transitions_and_dedupes_same_day() {
        let mut tracker = IntradayAlertTracker::default();
        let today = "2026-12-15";
        let key = "CN:sh600519";

        let watch = sample_live_signal("sh600519", "贵州茅台", SignalKind::WatchBuy, 68.0);
        let ev1 = tracker.check_and_record(today, key, Some(SignalKind::Neutral), &watch, 100);
        assert!(ev1.is_some());
        assert_eq!(ev1.unwrap().previous_kind, Some(SignalKind::Neutral));

        assert!(tracker
            .check_and_record(today, key, Some(SignalKind::WatchBuy), &watch, 102)
            .is_none());

        let buy = sample_live_signal("sh600519", "贵州茅台", SignalKind::Buy, 68.0);
        let ev2 = tracker.check_and_record(today, key, Some(SignalKind::WatchBuy), &buy, 110);
        assert!(ev2.is_some());
        assert_eq!(ev2.unwrap().signal.kind, SignalKind::Buy);

        assert!(tracker
            .check_and_record(today, key, Some(SignalKind::Neutral), &buy, 150)
            .is_none());

        let stop = sample_live_signal("sh600519", "贵州茅台", SignalKind::StopLoss, 68.0);
        let ev3 = tracker.check_and_record(today, key, Some(SignalKind::Buy), &stop, 200);
        assert!(ev3.is_some());
        assert_eq!(ev3.unwrap().signal.kind, SignalKind::StopLoss);

        let tomorrow = "2026-12-16";
        let ev4 = tracker.check_and_record(tomorrow, key, Some(SignalKind::Neutral), &buy, 900);
        assert!(ev4.is_some());
    }

    #[test]
    fn sort_alert_events_prioritizes_stop_loss_then_buy_sell_watch_and_win_rate() {
        let mut list = vec![
            SignalAlertEvent {
                signal: sample_live_signal("sz000001", "平安银行", SignalKind::WatchBuy, 80.0),
                previous_kind: Some(SignalKind::Neutral),
                triggered_at: 1,
            },
            SignalAlertEvent {
                signal: sample_live_signal("sh600519", "贵州茅台", SignalKind::Buy, 65.0),
                previous_kind: Some(SignalKind::Neutral),
                triggered_at: 1,
            },
            SignalAlertEvent {
                signal: sample_live_signal("sz300750", "宁德时代", SignalKind::StopLoss, 55.0),
                previous_kind: Some(SignalKind::Hold),
                triggered_at: 1,
            },
            SignalAlertEvent {
                signal: sample_live_signal("sz002594", "比亚迪", SignalKind::Buy, 75.0),
                previous_kind: Some(SignalKind::WatchBuy),
                triggered_at: 1,
            },
            SignalAlertEvent {
                signal: sample_live_signal("sh601318", "中国平安", SignalKind::Sell, 70.0),
                previous_kind: Some(SignalKind::Hold),
                triggered_at: 1,
            },
        ];

        StrategyEngine::sort_alert_events(&mut list);
        let codes: Vec<&str> = list.iter().map(|e| e.signal.code.as_str()).collect();
        assert_eq!(
            codes,
            vec!["sz300750", "sz002594", "sh600519", "sh601318", "sz000001"]
        );
    }
}
