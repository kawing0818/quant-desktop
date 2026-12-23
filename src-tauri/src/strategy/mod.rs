use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Datelike;
use chrono::Timelike;
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::cache::QuoteCache;
use crate::datasource::board_strength::{LiveStrengthQuote, StockBoardClient};
use crate::datasource::leading::IndexLeadingClient;
use crate::datasource::market::MarketOverviewClient;
use crate::datasource::market_clock::{
    beijing_now, beijing_now_iso, beijing_today_dash, current_radar_timing, MarketSession,
};
use crate::datasource::volume_compare::VolumeCompareClient;
use crate::datasource::DataSourceManager;
use crate::db::{keys, Database};
use crate::domain::{sym_key, KLineData, Quote};
use crate::events::emit_or_warn;

use quant_core::strategy::{
    analyze_intraday_patterns, benchmark_index_for, compute_index_intraday_status, day_key,
    evaluate_stock_profile_with_context, evaluate_symbol_signal_from_base, is_cn_etf,
    is_eligible_a_share, is_strategy_eligible, sector_is_strong, supports_position, AttentionTier,
    BenchmarkRegimeStore, IntradayContext, IntradayPatternSnapshot, LiveSignal,
    PreparedLiveHistory, SignalDebouncer, SignalKind, StockEvalContext, StockPosition,
    StockStrategyProfile, StrategyOverviewResponse, StrategyPreference, BENCHMARK_INDICES,
    MIN_BARS_FOR_BACKTEST, STRATEGY_ENGINE_VERSION,
};

/// 每次同步前复权日 K 拉取根数：覆盖近 2.5 年（~625 交易日）+ 125 根指标预热期。
const DAILY_FETCH_COUNT: u32 = 750;
/// 缓存内至少达到该根数且最新日期不过期时，无需重复拉取历史日 K。
const DAILY_FRESH_MIN_BARS: usize = 450;
/// 个股主行业映射本地缓存有效期（7 天）。
const INDUSTRY_MAP_MAX_AGE_SECS: i64 = 86_400 * 7;
/// 后台批量同步并发上限（保护上游行情接口，防止限流）。
const SYNC_CONCURRENCY: usize = 3;
/// 盘中辅助上下文（量比/市场宽度/候选股 VWAP/行业相对强弱）刷新周期。
const INTRADAY_AUX_INTERVAL_SECS: u64 = 30;
/// 每轮最多抽检 1 分钟分时微观形态的候选标的数量（持仓、已触发和接近买点）。
const MAX_INTRADAY_CANDIDATES_PER_TICK: usize = 12;
const INTRADAY_FETCH_CONCURRENCY: usize = 3;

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
///
/// - 静默基线（启动缓存、首次拿到报价、回测初始化、非交易时段、持仓变更）只记录不提醒；
/// - 交易时段内仅当标的从既有状态跃迁至新的可操作态且当日同类型尚未提醒过时产出事件；
/// - 临界价反复抖动 `Buy -> Neutral -> Buy` 当日不再刷屏，但 `WatchBuy -> Buy` 或
///   升级至 `StopLoss` 等不同等级会立刻提醒。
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
        // 冷启动或新增标的第一次收到报价时视为静默基线，避免把历史已存在的买点误报为"刚触发"。
        let Some(prev) = prev_kind else {
            self.alerted.insert((key.to_string(), next.kind));
            return None;
        };
        if prev == next.kind {
            return None;
        }
        if self.alerted.insert((key.to_string(), next.kind)) {
            Some(SignalAlertEvent {
                signal: next.clone(),
                previous_kind: Some(prev),
                triggered_at,
            })
        } else {
            None
        }
    }

    fn remove(&mut self, key: &str) {
        self.alerted.retain(|(k, _)| k != key);
    }
}

struct EngineState {
    daily_bars: HashMap<String, Vec<KLineData>>,
    benchmark_bars: HashMap<String, Vec<KLineData>>,
    industry_map: HashMap<String, (String, String)>,
    industry_bars: HashMap<String, Vec<KLineData>>,
    live_histories: HashMap<String, PreparedLiveHistory>,
    watchlist_cache: Vec<crate::domain::WatchItem>,
    watchlist_loaded: bool,
    benchmarks: BenchmarkRegimeStore,
    index_status: Option<((f64, bool), Instant)>,
    profiles: HashMap<String, StockStrategyProfile>,
    positions: HashMap<String, StockPosition>,
    live_signals: HashMap<String, LiveSignal>,
    debouncer: SignalDebouncer,
    alert_tracker: IntradayAlertTracker,
    volume_ratios: HashMap<String, (f64, Instant)>,
    intraday_cache: HashMap<String, (IntradayPatternSnapshot, Instant)>,
    live_strength_quotes: HashMap<String, (LiveStrengthQuote, Instant)>,
    market_mode: String,
    market_breadth: (u32, u32),
    analyzing: bool,
    progress_done: usize,
    progress_total: usize,
}

impl EngineState {
    fn new() -> Self {
        Self {
            daily_bars: HashMap::new(),
            benchmark_bars: HashMap::new(),
            industry_map: HashMap::new(),
            industry_bars: HashMap::new(),
            live_histories: HashMap::new(),
            watchlist_cache: Vec::new(),
            watchlist_loaded: false,
            index_status: None,
            benchmarks: BenchmarkRegimeStore::new(),
            profiles: HashMap::new(),
            positions: HashMap::new(),
            live_signals: HashMap::new(),
            debouncer: SignalDebouncer::new(3, 30),
            alert_tracker: IntradayAlertTracker::default(),
            volume_ratios: HashMap::new(),
            intraday_cache: HashMap::new(),
            live_strength_quotes: HashMap::new(),
            market_mode: "leading".to_string(),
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
    leading_client: Arc<IndexLeadingClient>,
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
        leading_client: Arc<IndexLeadingClient>,
    ) -> Self {
        Self {
            db,
            ds_manager,
            quote_cache,
            market_client,
            volume_client,
            board_client,
            leading_client,
            state: Mutex::new(EngineState::new()),
            sync_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// 计算用于判断本地日 K 是否新鲜的最小基准日期（上一个工作日，容忍周末/小长假）。
    fn recent_trading_cutoff_date() -> String {
        let mut d = beijing_now().date_naive() - chrono::Duration::days(1);
        while matches!(d.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
            d -= chrono::Duration::days(1);
        }
        d.format("%Y-%m-%d").to_string()
    }

    /// 启动时从 SQLite 恢复缓存的日 K、行业日 K、策略画像、偏好与持仓，零网络等待即刻产出初始信号。
    pub fn restore_from_db(&self) {
        let watchlist = self.db.get_watchlist().unwrap_or_default();
        let profiles = self.db.get_all_strategy_profiles().unwrap_or_default();
        let positions = self.db.get_all_positions().unwrap_or_default();
        let industry_map = self
            .db
            .get_stock_industry_map(INDUSTRY_MAP_MAX_AGE_SECS)
            .unwrap_or_default();
        let market_mode = self
            .db
            .get_setting(keys::CHART_COMPARE_MARKET_MODE)
            .ok()
            .flatten()
            .map(|m| if m == "weighted" { "weighted" } else { "leading" }.to_string())
            .unwrap_or_else(|| "leading".to_string());
        let mut all_klines = self.db.get_all_daily_klines().unwrap_or_default();
        let today = beijing_today_dash();

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.market_mode = market_mode;
        st.industry_map = industry_map;

        for p in profiles {
            if is_strategy_eligible(&p.code, &p.market) {
                st.profiles.insert(sym_key(&p.market, &p.code), p);
            }
        }
        for pos in positions {
            if supports_position(&pos.code, &pos.market) {
                st.positions.insert(sym_key(&pos.market, &pos.code), pos);
            }
        }
        for &(idx_code, _) in BENCHMARK_INDICES {
            if let Some(bars) = all_klines.remove(&sym_key("CN", idx_code)) {
                if !bars.is_empty() {
                    st.benchmarks.update(idx_code, &bars);
                    st.benchmark_bars.insert(idx_code.to_string(), bars);
                }
            }
        }
        let ind_keys: Vec<String> = all_klines
            .keys()
            .filter(|k| k.starts_with("IND:"))
            .cloned()
            .collect();
        for ik in ind_keys {
            if let Some(bars) = all_klines.remove(&ik) {
                if !bars.is_empty() {
                    let bk = ik.strip_prefix("IND:").unwrap_or(&ik).to_string();
                    st.industry_bars.insert(bk, bars);
                }
            }
        }
        for item in &watchlist {
            if !is_strategy_eligible(&item.code, &item.market) {
                continue;
            }
            let key = sym_key(&item.market, &item.code);
            if let Some(bars) = all_klines.remove(&key) {
                if !bars.is_empty() {
                    let is_etf = is_cn_etf(&item.code, &item.market);
                    let bench_bars = st
                        .benchmark_bars
                        .get(benchmark_index_for(&item.code))
                        .map(Vec::as_slice);
                    let ind_bars = if is_etf {
                        None
                    } else {
                        st.industry_map
                            .get(&key)
                            .and_then(|(bk, _)| st.industry_bars.get(bk))
                            .map(Vec::as_slice)
                    };
                    let prepared = PreparedLiveHistory::from_historical_with_context(
                        &bars, bench_bars, ind_bars, is_etf, &today,
                    );
                    st.live_histories.insert(key.clone(), prepared);
                    st.daily_bars.insert(key, bars);
                }
            }
        }
        st.watchlist_cache = watchlist;
        st.watchlist_loaded = true;
        drop(st);

        // 基于本地缓存报价生成首帧实时信号（不发事件，建立当日静默基线）
        self.evaluate_all_in_memory(true, false);
    }

    /// 启动后台任务：延迟 1.5s 增量补齐缺失的 2.5 年日 K 并完成回测，随后运行盘中辅助上下文刷新循环。
    pub fn spawn_background_tasks(self: &Arc<Self>, app_handle: AppHandle) {
        let engine = self.clone();
        let app_for_init = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            engine.sync_and_analyze_watchlist(&app_for_init, false).await;
        });

        let engine_aux = self.clone();
        tauri::async_runtime::spawn(async move {
            // 首次稍等几秒让报价与概览就绪
            tokio::time::sleep(Duration::from_secs(6)).await;
            loop {
                if MarketSession::current().is_trading() {
                    engine_aux.refresh_intraday_aux(&app_handle, false).await;
                }
                tokio::time::sleep(Duration::from_secs(INTRADAY_AUX_INTERVAL_SECS)).await;
            }
        });
    }

    /// 供 `Scheduler` 在每次 2 秒报价更新后调用（纯内存计算，耗时 < 1ms，绝不阻塞行情抓取）。
    pub fn on_quotes_updated(self: &Arc<Self>, app_handle: &AppHandle, immediate: bool) {
        let (signals, alerts) = self.evaluate_all_in_memory(immediate, !immediate);
        if let Some(updated) = signals {
            emit_or_warn(app_handle, "signals-updated", &updated);
        }
        if !alerts.is_empty() {
            emit_or_warn(app_handle, "signal-triggered", &alerts);
        }
    }

    /// 响应自选列表增删：清理已删除标的的信号，并为新增 A 股/ETF 在后台补齐日 K 与回测画像。
    pub fn on_watchlist_changed(self: &Arc<Self>, app_handle: AppHandle) {
        let engine = self.clone();
        tauri::async_runtime::spawn(async move {
            let watchlist = engine.db.get_watchlist().unwrap_or_default();
            let alive: HashSet<String> = watchlist
                .iter()
                .filter(|w| is_strategy_eligible(&w.code, &w.market))
                .map(|w| sym_key(&w.market, &w.code))
                .collect();

            let mut missing = Vec::new();
            {
                let mut st = engine.state.lock().unwrap_or_else(|e| e.into_inner());
                let stale_keys: HashSet<String> = st
                    .live_signals
                    .keys()
                    .chain(st.daily_bars.keys())
                    .chain(st.live_histories.keys())
                    .filter(|k| !alive.contains(*k))
                    .cloned()
                    .collect();
                for k in stale_keys {
                    st.live_signals.remove(&k);
                    st.debouncer.remove(&k);
                    st.alert_tracker.remove(&k);
                    st.daily_bars.remove(&k);
                    st.live_histories.remove(&k);
                    st.live_strength_quotes.remove(&k);
                }
                for item in &watchlist {
                    if !is_strategy_eligible(&item.code, &item.market) {
                        continue;
                    }
                    let key = sym_key(&item.market, &item.code);
                    let up_to_date = st
                        .profiles
                        .get(&key)
                        .map(|p| p.engine_version == STRATEGY_ENGINE_VERSION)
                        .unwrap_or(false)
                        && st.daily_bars.contains_key(&key);
                    if !up_to_date {
                        missing.push((item.code.clone(), item.market.clone(), item.name.clone()));
                    }
                }
                st.watchlist_cache = watchlist;
                st.watchlist_loaded = true;
            }

            if !missing.is_empty() {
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
        // 1. 确保基准指数近 2.5 年（750 根）日 K 就绪（始终包含中证1000温度计 sh000852）
        let mut needed_benchmarks: HashSet<&'static str> = eligible
            .iter()
            .map(|(code, _, _)| benchmark_index_for(code))
            .collect();
        needed_benchmarks.insert("sh000852");
        needed_benchmarks.insert("sh000001");
        for &bench_code in &needed_benchmarks {
            let bench_key = sym_key("CN", bench_code);
            let need_fetch = force_fetch
                || Self::needs_daily_refresh_from_freshness(
                    freshness.get(&bench_key),
                    None,
                    cutoff,
                );
            if need_fetch {
                if let Some(bars) = self.fetch_daily_kline_with_fallback(bench_code, "CN").await {
                    let completed = Self::strip_today_incomplete_if_trading(&bars);
                    let effective = if !completed.is_empty() {
                        let _ = self.db.upsert_daily_klines(bench_code, "CN", &completed);
                        completed
                    } else {
                        bars
                    };
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.benchmarks.update(bench_code, &effective);
                    st.benchmark_bars.insert(bench_code.to_string(), effective);
                }
            } else {
                let has_mem = {
                    let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.benchmark_bars
                        .get(bench_code)
                        .map(|b| !b.is_empty())
                        .unwrap_or(false)
                };
                if !has_mem {
                    if let Ok(bars) = self.db.get_daily_klines(bench_code, "CN") {
                        if !bars.is_empty() {
                            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                            st.benchmarks.update(bench_code, &bars);
                            st.benchmark_bars.insert(bench_code.to_string(), bars);
                        }
                    }
                }
            }
        }

        // 2. 仅为 A 股个股（GP-A）解析主行业并拉取缺失/过期的 750 根行业日 K（ETF 跳过行业查询）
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
            for (k, v) in &st.industry_map {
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
                st.industry_map.insert(k, pair);
            }
        }

        let mut missing_bks: Vec<String> = Vec::new();
        for bk in &unique_bks {
            let ind_key = sym_key("IND", bk);
            if force_fetch
                || Self::needs_daily_refresh_from_freshness(
                    freshness.get(&ind_key),
                    None,
                    cutoff,
                )
            {
                missing_bks.push(bk.clone());
            } else {
                let has_mem = {
                    let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.industry_bars
                        .get(bk)
                        .map(|b| !b.is_empty())
                        .unwrap_or(false)
                };
                if !has_mem {
                    if let Ok(bars) = self.db.get_daily_klines(bk, "IND") {
                        if !bars.is_empty() {
                            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                            st.industry_bars.insert(bk.clone(), bars);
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
                let completed = Self::strip_today_incomplete_if_trading(&raw_bars);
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
                    st.industry_bars.insert(bk, bars);
                }
            }
        }
    }

    /// 同步基准大盘指数 + 行业日 K + 自选 A 股/场内 ETF 近 2.5 年前复权日 K 并运行 Walk-Forward 回测。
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

            // 1 & 2. 确保基准指数与 A 股主行业 750 根日 K 就绪
            self.ensure_benchmarks_and_industries(&eligible, &freshness, &cutoff, force_fetch)
                .await;

            let cached_profiles: HashMap<String, StockStrategyProfile> = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.profiles.clone()
            };

            // 3. 限流并发拉取自选 A 股/ETF 近 2.5 年前复权日 K 并运行回测画像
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
                        cached_profiles.get(&key),
                        &cutoff,
                    );
                join_set.spawn(async move {
                    let _permit = sem.acquire().await.ok();
                    engine
                        .analyze_one_inner(&code, &market, &name, need_fetch)
                        .await;
                    let done = done_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    engine.set_progress(&app, true, done, total);
                    // 温和节流，防止短时大量日 K 请求触发上游限频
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

        // 同步完成后立即刷新一次辅助上下文（含行业/大盘实时强弱），保证盘后/盘前也具备完整上下文
        self.refresh_intraday_aux(app_handle, true).await;
    }

    async fn analyze_one_inner(
        &self,
        code: &str,
        market: &str,
        name: &str,
        need_fetch: bool,
    ) {
        if !is_strategy_eligible(code, market) {
            return;
        }
        let key = sym_key(market, code);
        let bars = if need_fetch {
            match self.fetch_daily_kline_with_fallback(code, market).await {
                Some(raw) if !raw.is_empty() => {
                    let completed = Self::strip_today_incomplete_if_trading(&raw);
                    let to_store = if !completed.is_empty() {
                        completed
                    } else {
                        raw
                    };
                    let _ = self.db.upsert_daily_klines(code, market, &to_store);
                    self.db.get_daily_klines(code, market).unwrap_or(to_store)
                }
                _ => self.db.get_daily_klines(code, market).unwrap_or_default(),
            }
        } else {
            let cached = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.daily_bars.get(&key).cloned()
            };
            match cached {
                Some(b) if !b.is_empty() => b,
                _ => self.db.get_daily_klines(code, market).unwrap_or_default(),
            }
        };

        if bars.is_empty() {
            return;
        }

        let is_etf = is_cn_etf(code, market);
        let bench_code = benchmark_index_for(code);
        let (bench_regimes, bench_bars, industry_name, industry_bars) = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let regimes = st
                .benchmarks
                .composite_regimes()
                .cloned()
                .unwrap_or_default();
            let b_bars = st.benchmark_bars.get(bench_code).cloned();
            let (i_name, i_bars) = if is_etf {
                (None, None)
            } else {
                match st.industry_map.get(&key) {
                    Some((bk, nm)) => (Some(nm.clone()), st.industry_bars.get(bk).cloned()),
                    None => (None, None),
                }
            };
            (regimes, b_bars, i_name, i_bars)
        };

        let ctx = StockEvalContext {
            bench_bars: bench_bars.as_deref(),
            bench_regimes: &bench_regimes,
            industry_bars: industry_bars.as_deref(),
            industry_name,
            preference: StrategyPreference::Balanced,
        };
        let updated_at = beijing_now_iso();
        let profile =
            evaluate_stock_profile_with_context(code, market, name, &bars, &ctx, updated_at);
        if let Err(e) = self.db.upsert_strategy_profile(&profile) {
            log::warn!(
                "[strategy] failed to persist profile for {}:{}: {}",
                market, code, e
            );
        }

        let prepared = PreparedLiveHistory::from_historical_with_context(
            &bars,
            bench_bars.as_deref(),
            industry_bars.as_deref(),
            is_etf,
            &beijing_today_dash(),
        );
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.daily_bars.insert(key.clone(), bars);
        st.live_histories.insert(key.clone(), prepared);
        st.profiles.insert(key, profile);
    }

    /// 交易时段每 30 秒（及同步完成后）低频刷新盘中辅助上下文（市场宽度、个股量比、候选股 VWAP、行业/基准实时强弱）。
    async fn refresh_intraday_aux(&self, app_handle: &AppHandle, silent: bool) {
        // 1. 市场涨跌家数（优先复用 MarketOverviewClient 缓存，零重复网络开销）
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

        // 2. 自选 A 股与 ETF 同分钟量比（复用 VolumeCompareClient 内部缓存与并发限流）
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

        // 3. 刷新大盘基准与主行业实时相对强弱行情（A 股附带行业 d1/d5/d20，ETF 仅基准）
        let market_mode = self
            .db
            .get_setting(keys::CHART_COMPARE_MARKET_MODE)
            .ok()
            .flatten()
            .map(|m| if m == "weighted" { "weighted" } else { "leading" }.to_string())
            .unwrap_or_else(|| "leading".to_string());

        let mut known_industries = self
            .db
            .get_stock_industry_map(INDUSTRY_MAP_MAX_AGE_SECS)
            .unwrap_or_default();
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            for (k, v) in &st.industry_map {
                known_industries.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }

        let (live_strength, newly_discovered) = if !eligible_pairs.is_empty() {
            self.board_client
                .fetch_live_strength_quotes(
                    &eligible_pairs,
                    &known_industries,
                    &self.leading_client,
                    &market_mode,
                )
                .await
        } else {
            (HashMap::new(), Vec::new())
        };

        if !newly_discovered.is_empty() {
            if let Err(e) = self.db.upsert_stock_industry_batch(&newly_discovered) {
                log::warn!("[strategy] failed to persist stock_industry_cache: {}", e);
            }
        }

        // 4. 筛选持仓、已触发和接近买点的标的，并发 3 抓取 1 分钟分时并计算微观形态雷达
        let today = beijing_today_dash();
        let now_for_vr = Instant::now();
        let quote_prev_map: HashMap<String, f64> = self
            .quote_cache
            .get_all_quotes()
            .into_iter()
            .filter_map(|q| {
                let pc = q.price - q.change;
                (pc.is_finite() && pc > 0.0).then_some((sym_key(&q.market, &q.code), pc))
            })
            .collect();
        let mut intraday_candidates: Vec<(
            String,
            String,
            f64,
            Option<f64>,
            Vec<f64>,
            Vec<f64>,
            Option<f64>,
        )> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut ordered: Vec<(u8, String, String)> = st
                .live_signals
                .values()
                .filter(|s| {
                    s.has_position
                        || matches!(
                            s.attention_tier,
                            AttentionTier::BuyTriggered | AttentionTier::BuyApproaching
                        )
                })
                .map(|s| {
                    let prio = if s.has_position {
                        3
                    } else if s.attention_tier == AttentionTier::BuyTriggered {
                        2
                    } else {
                        1
                    };
                    (prio, s.code.clone(), s.market.clone())
                })
                .collect();
            ordered.sort_by(|a, b| b.0.cmp(&a.0));
            ordered.truncate(MAX_INTRADAY_CANDIDATES_PER_TICK);

            ordered
                .into_iter()
                .filter_map(|(_, code, market)| {
                    let key = sym_key(&market, &code);
                    let hist = st.daily_bars.get(&key)?;
                    if hist.is_empty() {
                        return None;
                    }
                    let q_prev = quote_prev_map.get(&key).copied();
                    let lh = st.live_histories.get(&key);
                    let prev_close = lh
                        .and_then(|h| h.prev_bar_close(q_prev))
                        .or(q_prev)
                        .unwrap_or_else(|| hist.last().map(|b| b.close).unwrap_or(0.0));
                    let prev_ma5 = lh
                        .map(|h| h.prev_closes_for_ma5(q_prev).to_vec())
                        .unwrap_or_default();
                    let prev_ma10 = lh
                        .map(|h| h.prev_closes_for_ma10(q_prev).to_vec())
                        .unwrap_or_default();
                    let support_ma = st
                        .profiles
                        .get(&key)
                        .and_then(|p| p.trend_summary.as_ref())
                        .and_then(|t| t.support_ma_price);
                    let vr = deltas
                        .get(&key)
                        .and_then(|d| d.volume_ratio)
                        .or_else(|| {
                            st.volume_ratios
                                .get(&key)
                                .filter(|(_, ts)| now_for_vr.duration_since(*ts) < Duration::from_secs(120))
                                .map(|(v, _)| *v)
                        });
                    Some((code, market, prev_close, support_ma, prev_ma5, prev_ma10, vr))
                })
                .collect()
        };

        if Self::is_trading_session() {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !st
                .index_status
                .is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(30))
            {
                if let Some(pc) = st
                    .benchmark_bars
                    .get("sh000852")
                    .and_then(|bars| {
                        bars.iter()
                            .rev()
                            .find(|b| day_key(&b.date) < today.as_str())
                    })
                    .map(|b| b.close)
                {
                    intraday_candidates.insert(
                        0,
                        (
                            "sh000852".into(),
                            "CN".into(),
                            pc,
                            None,
                            vec![],
                            vec![],
                            None,
                        ),
                    );
                }
            }
        } else {
            intraday_candidates.clear();
        }
        enum MinuteUpdate {
            Index((f64, bool)),
            Symbol(String, IntradayPatternSnapshot),
        }
        let mut fresh_intraday: HashMap<String, IntradayPatternSnapshot> = HashMap::new();
        let sem = Arc::new(tokio::sync::Semaphore::new(INTRADAY_FETCH_CONCURRENCY));
        let mut join_set = tokio::task::JoinSet::new();
        for (code, market, prev_close, support_ma, prev_ma5, prev_ma10, vr) in intraday_candidates {
            let ds = Arc::clone(&self.ds_manager);
            let sem = Arc::clone(&sem);
            let today_c = today.clone();
            join_set.spawn(async move {
                let _permit = sem.acquire().await.ok();
                let bars = ds
                    .fetch_minute_with_fallback(&code, &market, |_, _, _| {})
                    .await;
                if bars.is_empty() {
                    return None;
                }
                if code == "sh000852" {
                    return compute_index_intraday_status(&bars, &today_c, prev_close)
                        .map(MinuteUpdate::Index);
                }
                let snap = analyze_intraday_patterns(
                    &bars,
                    &today_c,
                    prev_close,
                    support_ma,
                    &prev_ma5,
                    &prev_ma10,
                    vr,
                );
                Some(MinuteUpdate::Symbol(sym_key(&market, &code), snap))
            });
        }
        while let Some(res) = join_set.join_next().await {
            match res {
                Ok(Some(MinuteUpdate::Index(status))) => {
                    self.state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .index_status = Some((status, Instant::now()))
                }
                Ok(Some(MinuteUpdate::Symbol(k, snap))) => {
                    fresh_intraday.insert(k, snap);
                }
                _ => {}
            }
        }

        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            st.market_mode = market_mode;
            if let Some(b) = breadth {
                st.market_breadth = b;
            }
            for (k, d) in deltas {
                if let Some(vr) = d.volume_ratio.filter(|v| v.is_finite() && *v > 0.0) {
                    st.volume_ratios.insert(k, (vr, now));
                }
            }
            for (code, market, bk, name) in newly_discovered {
                st.industry_map.insert(sym_key(&market, &code), (bk, name));
            }
            for (k, lsq) in live_strength {
                if let (Some(bk), Some(nm)) = (&lsq.industry_code, &lsq.industry_name) {
                    st.industry_map
                        .entry(k.clone())
                        .or_insert_with(|| (bk.clone(), nm.clone()));
                }
                st.live_strength_quotes.insert(k, (lsq, now));
            }
            for (k, snap) in fresh_intraday {
                st.intraday_cache.insert(k, (snap, now));
            }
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

    /// 盘中（15:00 之前）不把尚未收盘的今日在途日 K 写死进历史缓存表，避免盘中陈旧价污染后续计算。
    fn strip_today_incomplete_if_trading(bars: &[KLineData]) -> Vec<KLineData> {
        let session = MarketSession::current();
        let today = beijing_today_dash();
        let keep_today = matches!(session, MarketSession::Closed);
        bars.iter()
            .filter(|b| keep_today || day_key(&b.date) < today.as_str())
            .cloned()
            .collect()
    }

    async fn fetch_daily_kline_with_fallback(
        &self,
        code: &str,
        market: &str,
    ) -> Option<Vec<KLineData>> {
        let bars = self
            .ds_manager
            .fetch_kline_with_fallback(
                code,
                market,
                "daily",
                None,
                Some(DAILY_FETCH_COUNT),
                MIN_BARS_FOR_BACKTEST,
                |_, _, _| {},
            )
            .await;
        (!bars.is_empty()).then_some(bars)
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

    fn is_trading_session() -> bool {
        MarketSession::current().is_trading()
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

    /// 纯内存重算全部自选 A 股/ETF 实时信号；返回有更新时的最新信号列表及盘中新触发的提醒事件。
    fn evaluate_all_in_memory(
        &self,
        immediate: bool,
        allow_alerts: bool,
    ) -> (Option<Vec<LiveSignal>>, Vec<SignalAlertEvent>) {
        let needs_watchlist = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            !st.watchlist_loaded
        };
        let fetched_watchlist = needs_watchlist.then(|| self.db.get_watchlist().unwrap_or_default());
        let quotes: HashMap<String, Quote> = self
            .quote_cache
            .get_all_quotes()
            .into_iter()
            .map(|q| (sym_key(&q.market, &q.code), q))
            .collect();
        let live_index_pcts: HashMap<String, f64> = self
            .quote_cache
            .get_indices()
            .into_iter()
            .filter(|idx| idx.change_pct.is_finite())
            .map(|idx| {
                let code = idx
                    .code
                    .strip_prefix("s_")
                    .unwrap_or(&idx.code)
                    .to_string();
                (code, idx.change_pct)
            })
            .collect();

        let today = beijing_today_dash();
        let now_bj = beijing_now();
        let hhmm = now_bj.hour() * 100 + now_bj.minute();
        let now_ts = chrono::Utc::now().timestamp();
        let now_inst = Instant::now();
        let is_trading = Self::is_trading_session();
        let emit_alerts = allow_alerts && !immediate && is_trading;
        let (phase, allow_sector_lag, vol_progress) = current_radar_timing();

        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let st = &mut *guard;
        if let Some(wl) = fetched_watchlist {
            if !st.watchlist_loaded {
                st.watchlist_cache = wl;
                st.watchlist_loaded = true;
            }
        }
        let (m_up, m_down) = st.market_breadth;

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
            let Some(hist_bars) = st.daily_bars.get(&key) else {
                continue;
            };
            let is_etf = is_cn_etf(&item.code, &item.market);
            let bench_code = benchmark_index_for(&item.code);

            let needs_prepare = st
                .live_histories
                .get(&key)
                .map(|h| !h.is_for_today(&today))
                .unwrap_or(true);
            if needs_prepare {
                let bench_bars = st.benchmark_bars.get(bench_code).map(Vec::as_slice);
                let ind_bars = if is_etf {
                    None
                } else {
                    st.industry_map
                        .get(&key)
                        .and_then(|(bk, _)| st.industry_bars.get(bk))
                        .map(Vec::as_slice)
                };
                let prepared = PreparedLiveHistory::from_historical_with_context(
                    hist_bars, bench_bars, ind_bars, is_etf, &today,
                );
                st.live_histories.insert(key.clone(), prepared);
            }
            let prepared = st.live_histories.get(&key).unwrap();

            let bench_regime = st.benchmarks.latest_for(&item.code);
            let vol_ratio = st
                .volume_ratios
                .get(&key)
                .filter(|(_, ts)| now_inst.duration_since(*ts) < Duration::from_secs(120))
                .map(|(v, _)| *v);
            let intraday = st
                .intraday_cache
                .get(&key)
                .filter(|(_, ts)| now_inst.duration_since(*ts) < Duration::from_secs(120))
                .map(|(s, _)| s.clone());
            let vwap = intraday.as_ref().and_then(|s| s.vwap);

            let lsq = st
                .live_strength_quotes
                .get(&key)
                .filter(|(_, ts)| !is_trading || now_inst.duration_since(*ts) < Duration::from_secs(120))
                .map(|(q, _)| q);
            let cached_index_pct = live_index_pcts.get(bench_code).copied();
            let benchmark_live_pct = if st.market_mode == "weighted" {
                cached_index_pct.or_else(|| lsq.and_then(|q| q.benchmark_d1))
            } else {
                lsq.and_then(|q| q.benchmark_d1).or(cached_index_pct)
            };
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

            let prev_sig = st.live_signals.get(&key);
            let prev_kind = prev_sig.map(|s| s.kind);
            let previous_strength_tag = prev_sig
                .and_then(|s| s.strength_context.as_ref())
                .and_then(|c| c.tag);

            let index = st
                .index_status
                .filter(|(_, at)| at.elapsed() < Duration::from_secs(30))
                .map(|(status, _)| status);
            let sector_bars = st
                .industry_map
                .get(&key)
                .and_then(|(bk, _)| st.industry_bars.get(bk))
                .map(Vec::as_slice);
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
                market_up: m_up,
                market_down: m_down,
                volume_ratio: vol_ratio,
                vwap,
                intraday,
                phase,
                allow_sector_lag,
                vol_progress,
                benchmark_live_pct,
                industry_name,
                industry_live_pct,
                industry_d5,
                industry_d20,
                previous_strength_tag,
            };

            let confirmed = evaluate_symbol_signal_from_base(
                &mut st.debouncer,
                &key,
                &item.code,
                &item.market,
                &item.name,
                prepared,
                quote,
                st.profiles.get(&key),
                st.positions.get(&key),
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
                        || prev.position_pnl_pct != confirmed.position_pnl_pct
                        || prev.stage != confirmed.stage
                        || prev.radar_status != confirmed.radar_status
                        || prev.resonance_tag != confirmed.resonance_tag
                        || prev.key_level_price != confirmed.key_level_price
                        || prev.setup != confirmed.setup
                        || prev.backtest_trade_count != confirmed.backtest_trade_count
                        || prev.intraday_tag != confirmed.intraday_tag
                        || prev.n_stop_price != confirmed.n_stop_price
                        || prev.stop_loss_price != confirmed.stop_loss_price
                        || prev.target_price != confirmed.target_price
                    || prev.strength_context.as_ref().and_then(|c| c.tag)
                            != confirmed.strength_context.as_ref().and_then(|c| c.tag)
                        || prev.strength_context.as_ref().map(|c| &c.metric_text)
                            != confirmed.strength_context.as_ref().map(|c| &c.metric_text)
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

        let updated = if changed_any || immediate {
            Some(results)
        } else {
            None
        };
        (updated, alerts)
    }

    // ── 对外查询与写操作（供 commands/strategy.rs 调用） ──

    pub fn get_overview(&self) -> StrategyOverviewResponse {
        let watchlist = self.db.get_watchlist().unwrap_or_default();
        let mut eligible_keys: Vec<(String, String, String)> = Vec::new();
        let mut skipped_non_a_count = 0usize;
        for w in watchlist {
            if is_strategy_eligible(&w.code, &w.market) {
                eligible_keys.push((sym_key(&w.market, &w.code), w.code, w.market));
            } else {
                skipped_non_a_count += 1;
            }
        }

        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let profiles: Vec<StockStrategyProfile> = eligible_keys
            .iter()
            .filter_map(|(key, _, _)| st.profiles.get(key).cloned())
            .collect();

        StrategyOverviewResponse::build(
            profiles,
            eligible_keys.len(),
            skipped_non_a_count,
            st.benchmarks.all_latest(),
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
        let key = sym_key(market, code);
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.profiles.get(&key).cloned()
    }

    pub fn get_positions(&self) -> Vec<StockPosition> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.positions.values().cloned().collect()
    }

    /// 更新缓存的大盘对照模式（`leading` / `weighted`）并立即重算实时信号。
    pub fn apply_market_mode(&self, app_handle: &AppHandle, raw_mode: &str) {
        let mode = if raw_mode == "weighted" {
            "weighted"
        } else {
            "leading"
        }
        .to_string();
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.market_mode = mode;
        }
        if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
            emit_or_warn(app_handle, "signals-updated", &signals);
        }
    }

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
            if let Some(history) = st.live_histories.get(&sym_key(&market, &code)) {
                pos.freeze_entry_low(history);
            }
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

    /// 供单独刷新某一只 A 股或场内 ETF 2.5 年日 K 与回测画像使用。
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

        self.analyze_one_inner(code, market, &name, true)
            .await;
        emit_or_warn(app_handle, "strategy-profiles-updated", ());
        if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
            emit_or_warn(app_handle, "signals-updated", &signals);
        }
        Ok(self.get_stock_detail(code, market))
    }
    /// 从 SQLite 重新加载全部持仓（供云端拉取同步快照后刷新内存并重算实时信号）。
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

/// 供自选增删/导入/同步命令调用的安全通知入口：清理已删标的信号并为新增 A 股补跑回测。
pub fn notify_watchlist_changed(app_handle: &AppHandle) {
    if let Some(engine) = app_handle.try_state::<Arc<StrategyEngine>>() {
        engine.inner().clone().on_watchlist_changed(app_handle.clone());
    }
}

/// 供云同步拉取快照后重载持仓与实时信号的安全通知入口。
pub fn notify_positions_reloaded(app_handle: &AppHandle) {
    if let Some(engine) = app_handle.try_state::<Arc<StrategyEngine>>() {
        engine.inner().reload_positions(app_handle);
    }
}

/// 供设置变更或云同步拉取后即时更新大盘对照基准模式的安全通知入口。
pub fn notify_market_mode_changed(app_handle: &AppHandle, raw_mode: &str) {
    if let Some(engine) = app_handle.try_state::<Arc<StrategyEngine>>() {
        engine.inner().apply_market_mode(app_handle, raw_mode);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quant_core::strategy::{ConfidenceLevel, MarketRegime, StockStage, StrategyId};

    fn sample_live_signal(code: &str, name: &str, kind: SignalKind, win_rate: f64) -> LiveSignal {
        LiveSignal {
            attention_tier: Default::default(),
            radar_status: Default::default(),
            setup: Default::default(),
            key_level_price: Default::default(),
            key_level_label: Default::default(),
            invalidation_price: Default::default(),
            invalidation_pct: Default::default(),
            resonance_tag: Default::default(),
            sample_low: Default::default(),
            backtest_trade_count: Default::default(),
            backtest_win_rate: Default::default(),
            backtest_profit_factor: Default::default(),
            backtest_avg_return_pct: Default::default(),
            code: code.to_string(),
            market: "CN".to_string(),
            name: name.to_string(),
            kind,
            strategy: StrategyId::TrendPullback,
            strategy_name: "顺势回踩".to_string(),
            confidence: ConfidenceLevel::High,
            win_rate,
            shrunk_win_rate: win_rate,
            oos_win_rate: 60.0,
            is_etf: false,
            score: 85,
            current_price: 100.0,
            reference_price: Some(99.5),
            stop_loss_price: Some(95.0),
            target_price: Some(110.0),
            volume_ratio: Some(1.1),
            vwap_diff_pct: Some(0.2),
            market_regime: MarketRegime::Bullish,
            position_pnl_pct: None,
            has_position: false,
            reason: "测试触发".to_string(),
            badge_text: "买·1h均".to_string(),
            strength_context: None,
            factors: Vec::new(),
            stage: StockStage::PullbackReady,
            intraday_tag: None,
            pullback_days: 7,
            pullback_depth_pct: 8.0,
            n_stop_price: Some(95.0),
            updated_at: 1_700_000_000,
        }
    }

    #[test]
    fn intraday_alert_tracker_suppresses_baseline_and_first_seen() {
        let mut tracker = IntradayAlertTracker::default();
        let today = "2026-12-15";
        let key = "CN:sh600519";

        // 启动恢复 / 静默基线标记 Buy，后续从 Neutral 再回 Buy 当日不重复提醒
        tracker.seed_baseline(today, key, SignalKind::Buy);
        let sig_buy = sample_live_signal("sh600519", "贵州茅台", SignalKind::Buy, 68.0);
        assert!(tracker
            .check_and_record(today, key, Some(SignalKind::Neutral), &sig_buy, 100)
            .is_none());

        // 另一只股首次有报价（prev_kind = None）同样视为静默基线，不误报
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

        // Neutral -> WatchBuy 触发
        let watch = sample_live_signal("sh600519", "贵州茅台", SignalKind::WatchBuy, 68.0);
        let ev1 = tracker.check_and_record(today, key, Some(SignalKind::Neutral), &watch, 100);
        assert!(ev1.is_some());
        assert_eq!(ev1.unwrap().previous_kind, Some(SignalKind::Neutral));

        // 持续保持 WatchBuy 不重复触发
        assert!(tracker
            .check_and_record(today, key, Some(SignalKind::WatchBuy), &watch, 102)
            .is_none());

        // 升级为 Buy 立即触发
        let buy = sample_live_signal("sh600519", "贵州茅台", SignalKind::Buy, 68.0);
        let ev2 = tracker.check_and_record(today, key, Some(SignalKind::WatchBuy), &buy, 110);
        assert!(ev2.is_some());
        assert_eq!(ev2.unwrap().signal.kind, SignalKind::Buy);

        // 当日跌回 Neutral 再回到 Buy：同类型去重不刷屏
        assert!(tracker
            .check_and_record(today, key, Some(SignalKind::Neutral), &buy, 150)
            .is_none());

        // 若突然触发 StopLoss（不同且更高危类型），立即触发
        let stop = sample_live_signal("sh600519", "贵州茅台", SignalKind::StopLoss, 68.0);
        let ev3 = tracker.check_and_record(today, key, Some(SignalKind::Buy), &stop, 200);
        assert!(ev3.is_some());
        assert_eq!(ev3.unwrap().signal.kind, SignalKind::StopLoss);

        // 次日跨天自动归零，Buy 允许再次提醒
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
