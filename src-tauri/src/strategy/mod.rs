use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{Datelike, FixedOffset, Utc};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::cache::QuoteCache;
use crate::datasource::market::MarketOverviewClient;
use crate::datasource::market_clock::MarketSession;
use crate::datasource::volume_compare::VolumeCompareClient;
use crate::datasource::DataSourceManager;
use crate::db::Database;
use crate::domain::{KLineData, Quote};
use crate::events::emit_or_warn;

use quant_core::strategy::{
    benchmark_index_for, compute_benchmark_regimes, day_key, evaluate_live_signal_raw,
    evaluate_stock_profile, is_eligible_a_share, latest_benchmark_regime, supports_position,
    ConfidenceLevel, IntradayContext, LiveSignal, MarketRegime, SignalDebouncer, SignalKind,
    StockPosition, StockStrategyProfile, StrategyId, StrategyOverviewResponse, BENCHMARK_INDICES,
    STRATEGY_ENGINE_VERSION,
};

/// 每次同步前复权日 K 拉取根数：覆盖近 1 年（~242 交易日）+ 120 根指标预热期。
const DAILY_FETCH_COUNT: u32 = 360;
/// 缓存内至少达到该根数且最新日期不过期时，无需重复拉取历史日 K。
const DAILY_FRESH_MIN_BARS: usize = 240;
/// 后台批量同步并发上限（保护上游行情接口，防止限流）。
const SYNC_CONCURRENCY: usize = 3;
/// 盘中辅助上下文（量比/市场宽度/候选股 VWAP）刷新周期。
const INTRADAY_AUX_INTERVAL_SECS: u64 = 30;
/// 每轮最多抽检当日分时 VWAP 的候选标的数量（仅针对买/临买/卖候选股，杜绝全自选分时风暴）。
const MAX_VWAP_CANDIDATES_PER_TICK: usize = 6;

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
    bench_bars: HashMap<String, Vec<KLineData>>,
    bench_regimes_by_day: HashMap<String, HashMap<String, MarketRegime>>,
    bench_latest_regime: HashMap<String, MarketRegime>,
    profiles: HashMap<String, StockStrategyProfile>,
    positions: HashMap<String, StockPosition>,
    live_signals: HashMap<String, LiveSignal>,
    debouncer: SignalDebouncer,
    alert_tracker: IntradayAlertTracker,
    volume_ratios: HashMap<String, (f64, Instant)>,
    vwap_cache: HashMap<String, (f64, Instant)>,
    market_breadth: (u32, u32),
    analyzing: bool,
    progress_done: usize,
    progress_total: usize,
}

impl EngineState {
    fn new() -> Self {
        Self {
            daily_bars: HashMap::new(),
            bench_bars: HashMap::new(),
            bench_regimes_by_day: HashMap::new(),
            bench_latest_regime: HashMap::new(),
            profiles: HashMap::new(),
            positions: HashMap::new(),
            live_signals: HashMap::new(),
            debouncer: SignalDebouncer::new(3, 30),
            alert_tracker: IntradayAlertTracker::default(),
            volume_ratios: HashMap::new(),
            vwap_cache: HashMap::new(),
            market_breadth: (0, 0),
            analyzing: false,
            progress_done: 0,
            progress_total: 0,
        }
    }
}

/// 跨窗口统一的 A 股短线波段回测与盘中实时买卖点引擎。
pub struct StrategyEngine {
    db: Arc<Database>,
    ds_manager: Arc<DataSourceManager>,
    quote_cache: Arc<QuoteCache>,
    market_client: Arc<MarketOverviewClient>,
    volume_client: Arc<VolumeCompareClient>,
    state: Mutex<EngineState>,
    sync_lock: tokio::sync::Mutex<()>,
}

impl StrategyEngine {
    pub fn new(
        db: Arc<Database>,
        ds_manager: Arc<DataSourceManager>,
        quote_cache: Arc<QuoteCache>,
        market_client: Arc<MarketOverviewClient>,
        volume_client: Arc<VolumeCompareClient>,
    ) -> Self {
        Self {
            db,
            ds_manager,
            quote_cache,
            market_client,
            volume_client,
            state: Mutex::new(EngineState::new()),
            sync_lock: tokio::sync::Mutex::new(()),
        }
    }

    #[inline]
    fn sym_key(market: &str, code: &str) -> String {
        format!("{}:{}", market, code)
    }

    fn beijing_today() -> String {
        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        Utc::now().with_timezone(&tz).format("%Y-%m-%d").to_string()
    }

    fn beijing_now_iso() -> String {
        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        Utc::now()
            .with_timezone(&tz)
            .format("%Y-%m-%dT%H:%M:%S")
            .to_string()
    }

    /// 计算用于判断本地日 K 是否新鲜的最小基准日期（上一个工作日，容忍周末/小长假）。
    fn recent_trading_cutoff_date() -> String {
        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        let mut d = Utc::now().with_timezone(&tz).date_naive() - chrono::Duration::days(1);
        while matches!(d.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
            d -= chrono::Duration::days(1);
        }
        d.format("%Y-%m-%d").to_string()
    }

    /// 启动时从 SQLite 恢复缓存的日 K、策略画像与持仓，零网络等待即刻产出初始信号。
    pub fn restore_from_db(&self) {
        let watchlist = self.db.get_watchlist().unwrap_or_default();
        let profiles = self.db.get_all_strategy_profiles().unwrap_or_default();
        let positions = self.db.get_all_positions().unwrap_or_default();

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for p in profiles {
            if is_eligible_a_share(&p.code, &p.market) {
                st.profiles.insert(Self::sym_key(&p.market, &p.code), p);
            }
        }
        for pos in positions {
            if supports_position(&pos.code, &pos.market) {
                st.positions.insert(Self::sym_key(&pos.market, &pos.code), pos);
            }
        }
        for &(idx_code, _) in BENCHMARK_INDICES {
            if let Ok(bars) = self.db.get_daily_klines(idx_code, "CN") {
                if !bars.is_empty() {
                    let regimes = compute_benchmark_regimes(&bars);
                    let latest = latest_benchmark_regime(&bars);
                    st.bench_bars.insert(idx_code.to_string(), bars);
                    st.bench_regimes_by_day.insert(idx_code.to_string(), regimes);
                    st.bench_latest_regime.insert(idx_code.to_string(), latest);
                }
            }
        }
        for item in &watchlist {
            if !is_eligible_a_share(&item.code, &item.market) {
                continue;
            }
            if let Ok(bars) = self.db.get_daily_klines(&item.code, &item.market) {
                if !bars.is_empty() {
                    st.daily_bars
                        .insert(Self::sym_key(&item.market, &item.code), bars);
                }
            }
        }
        drop(st);

        // 基于本地缓存报价生成首帧实时信号（不发事件，建立当日静默基线）
        self.evaluate_all_in_memory(true, false);
    }

    /// 启动后台任务：延迟 1.5s 增量补齐缺失的 1 年日 K 并完成回测，随后运行盘中辅助上下文刷新循环。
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
                let session = MarketSession::current();
                if matches!(
                    session,
                    MarketSession::MorningTrade | MarketSession::AfternoonTrade
                ) {
                    engine_aux.refresh_intraday_aux(&app_handle).await;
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

    /// 响应自选列表增删：清理已删除标的的信号，并为新增 A 股在后台补齐 1 年日 K 与回测画像。
    pub fn on_watchlist_changed(self: &Arc<Self>, app_handle: AppHandle) {
        let engine = self.clone();
        tauri::async_runtime::spawn(async move {
            let watchlist = engine.db.get_watchlist().unwrap_or_default();
            let alive: HashSet<String> = watchlist
                .iter()
                .filter(|w| is_eligible_a_share(&w.code, &w.market))
                .map(|w| Self::sym_key(&w.market, &w.code))
                .collect();

            let mut missing = Vec::new();
            {
                let mut st = engine.state.lock().unwrap_or_else(|e| e.into_inner());
                let stale_keys: Vec<String> = st
                    .live_signals
                    .keys()
                    .filter(|k| !alive.contains(*k))
                    .cloned()
                    .collect();
                for k in stale_keys {
                    st.live_signals.remove(&k);
                    st.debouncer.remove(&k);
                    st.alert_tracker.remove(&k);
                }
                for item in &watchlist {
                    if !is_eligible_a_share(&item.code, &item.market) {
                        continue;
                    }
                    let key = Self::sym_key(&item.market, &item.code);
                    let up_to_date = st
                        .profiles
                        .get(&key)
                        .map(|p| p.engine_version == STRATEGY_ENGINE_VERSION)
                        .unwrap_or(false);
                    if !up_to_date {
                        missing.push((item.code.clone(), item.market.clone(), item.name.clone()));
                    }
                }
            }

            if !missing.is_empty() {
                engine.sync_and_analyze_watchlist(&app_handle, false).await;
            } else if let (Some(signals), _) = engine.evaluate_all_in_memory(true, false) {
                emit_or_warn(&app_handle, "signals-updated", &signals);
            }
        });
    }

    /// 同步基准大盘指数 + 自选 A 股（严格过滤排除 ETF/LOF/指数）近 1 年前复权日 K 并运行 Walk-Forward 回测。
    pub async fn sync_and_analyze_watchlist(&self, app_handle: &AppHandle, force_fetch: bool) {
        let _guard = self.sync_lock.lock().await;

        let watchlist = self.db.get_watchlist().unwrap_or_default();
        let eligible: Vec<(String, String, String)> = watchlist
            .into_iter()
            .filter(|w| is_eligible_a_share(&w.code, &w.market))
            .map(|w| (w.code, w.market, w.name))
            .collect();

        let total = eligible.len();
        self.set_progress(app_handle, true, 0, total);

        let cutoff = Self::recent_trading_cutoff_date();

        // 1. 确保基准指数近 1 年日 K 就绪
        let needed_benchmarks: HashSet<&'static str> = eligible
            .iter()
            .map(|(code, _, _)| benchmark_index_for(code))
            .collect();
        for &bench_code in &needed_benchmarks {
            let need_fetch = force_fetch || self.needs_daily_refresh(bench_code, "CN", &cutoff);
            if need_fetch {
                if let Some(bars) = self.fetch_daily_kline_with_fallback(bench_code, "CN").await {
                    let completed = Self::strip_today_incomplete_if_trading(&bars);
                    if !completed.is_empty() {
                        let _ = self.db.upsert_daily_klines(bench_code, "CN", &completed);
                    }
                    let effective = if !completed.is_empty() { completed } else { bars };
                    let regimes = compute_benchmark_regimes(&effective);
                    let latest = latest_benchmark_regime(&effective);
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.bench_bars.insert(bench_code.to_string(), effective);
                    st.bench_regimes_by_day
                        .insert(bench_code.to_string(), regimes);
                    st.bench_latest_regime
                        .insert(bench_code.to_string(), latest);
                }
            }
        }

        // 2. 限流并发拉取自选 A 股近 1 年前复权日 K 并运行回测画像
        let done_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sem = Arc::new(tokio::sync::Semaphore::new(SYNC_CONCURRENCY));
        let mut futs = Vec::with_capacity(total);
        for (code, market, name) in eligible {
            let sem = sem.clone();
            let done_counter = done_counter.clone();
            let cutoff = cutoff.clone();
            let app = app_handle.clone();
            futs.push(async move {
                let _permit = sem.acquire().await.ok();
                self.analyze_one_inner(&code, &market, &name, force_fetch, &cutoff)
                    .await;
                let done = done_counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                self.set_progress(&app, true, done, total);
                // 温和节流，防止短时大量日 K 请求触发上游限频
                tokio::time::sleep(Duration::from_millis(60)).await;
            });
        }
        futures_join_all(futs).await;

        self.set_progress(app_handle, false, total, total);
        emit_or_warn(app_handle, "strategy-profiles-updated", ());
        if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
            emit_or_warn(app_handle, "signals-updated", &signals);
        }
    }

    async fn analyze_one_inner(
        &self,
        code: &str,
        market: &str,
        name: &str,
        force_fetch: bool,
        cutoff: &str,
    ) {
        if !is_eligible_a_share(code, market) {
            return;
        }
        let key = Self::sym_key(market, code);
        let need_fetch = force_fetch || self.needs_daily_refresh(code, market, cutoff);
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

        let bench_code = benchmark_index_for(code);
        let bench_regimes = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.bench_regimes_by_day
                .get(bench_code)
                .cloned()
                .unwrap_or_default()
        };

        let updated_at = Self::beijing_now_iso();
        let profile = evaluate_stock_profile(code, market, name, &bars, &bench_regimes, updated_at);
        if let Err(e) = self.db.upsert_strategy_profile(&profile) {
            log::warn!(
                "[strategy] failed to persist profile for {}:{}: {}",
                market, code, e
            );
        }

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.daily_bars.insert(key.clone(), bars);
        st.profiles.insert(key, profile);
    }

    /// 交易时段每 30 秒低频刷新盘中辅助上下文（市场宽度、个股量比、候选股 VWAP）。
    async fn refresh_intraday_aux(&self, app_handle: &AppHandle) {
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

        // 2. 自选 A 股同分钟量比（复用 VolumeCompareClient 内部缓存与并发限流）
        let eligible_pairs: Vec<(String, String)> = self
            .db
            .get_watchlist()
            .unwrap_or_default()
            .into_iter()
            .filter(|w| is_eligible_a_share(&w.code, &w.market))
            .map(|w| (w.code, w.market))
            .collect();

        let deltas = if !eligible_pairs.is_empty() {
            self.volume_client.fetch_ticker_deltas(eligible_pairs).await
        } else {
            HashMap::new()
        };

        // 3. 挑出当前处于 Buy/WatchBuy/Sell/StopLoss 候选态的极少数标的抽检当日分时 VWAP
        let vwap_candidates: Vec<(String, String)> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut list: Vec<(String, String)> = st
                .live_signals
                .values()
                .filter(|s| s.kind.is_actionable() || s.has_position)
                .map(|s| (s.code.clone(), s.market.clone()))
                .collect();
            list.truncate(MAX_VWAP_CANDIDATES_PER_TICK);
            list
        };

        let today = Self::beijing_today();
        let mut fresh_vwaps: HashMap<String, f64> = HashMap::new();
        for (code, market) in vwap_candidates {
            if let Some(vwap) = self.fetch_intraday_vwap(&code, &market, &today).await {
                fresh_vwaps.insert(Self::sym_key(&market, &code), vwap);
            }
        }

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
            for (k, v) in fresh_vwaps {
                st.vwap_cache.insert(k, (v, now));
            }
        }

        let (signals, alerts) = self.evaluate_all_in_memory(false, true);
        if let Some(updated) = signals {
            emit_or_warn(app_handle, "signals-updated", &updated);
        }
        if !alerts.is_empty() {
            emit_or_warn(app_handle, "signal-triggered", &alerts);
        }
    }

    async fn fetch_intraday_vwap(&self, code: &str, market: &str, today: &str) -> Option<f64> {
        let source = self.ds_manager.active_source()?;
        let bars = source.fetch_minute_data(code, market).await.ok()?;
        let mut sum_pv = 0.0;
        let mut sum_v = 0.0;
        for b in bars {
            if day_key(&b.time) != today {
                continue;
            }
            if b.price > 0.0 && b.price.is_finite() && b.volume > 0 {
                let v = b.volume as f64;
                sum_pv += b.price * v;
                sum_v += v;
            }
        }
        if sum_v > 0.0 {
            Some(sum_pv / sum_v)
        } else {
            None
        }
    }

    fn needs_daily_refresh(&self, code: &str, market: &str, cutoff: &str) -> bool {
        let bars = self.db.get_daily_klines(code, market).unwrap_or_default();
        if bars.len() < DAILY_FRESH_MIN_BARS {
            return true;
        }
        match bars.last().map(|b| day_key(&b.date)) {
            Some(last) => last < cutoff,
            None => true,
        }
    }

    /// 盘中（15:00 之前）不把尚未收盘的今日在途日 K 写死进历史缓存表，避免盘中陈旧价污染后续计算。
    fn strip_today_incomplete_if_trading(bars: &[KLineData]) -> Vec<KLineData> {
        let session = MarketSession::current();
        let today = Self::beijing_today();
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
        let active = self.ds_manager.active_name();
        if let Some(src) = self.ds_manager.get_source(&active) {
            if let Ok(bars) = src
                .fetch_kline(code, market, "daily", None, Some(DAILY_FETCH_COUNT))
                .await
            {
                if bars.len() >= 20 {
                    return Some(bars);
                }
            }
        }
        for (name, src) in self.ds_manager.all_sources() {
            if name == active {
                continue;
            }
            if let Ok(bars) = src
                .fetch_kline(code, market, "daily", None, Some(DAILY_FETCH_COUNT))
                .await
            {
                if bars.len() >= 20 {
                    return Some(bars);
                }
            }
        }
        None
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
        matches!(
            MarketSession::current(),
            MarketSession::MorningTrade | MarketSession::AfternoonTrade
        )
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

    /// 纯内存重算全部自选 A 股实时信号；返回有更新时的最新信号列表及盘中新触发的提醒事件。
    fn evaluate_all_in_memory(
        &self,
        immediate: bool,
        allow_alerts: bool,
    ) -> (Option<Vec<LiveSignal>>, Vec<SignalAlertEvent>) {
        let watchlist = self.db.get_watchlist().unwrap_or_default();
        let quotes: HashMap<String, Quote> = self
            .quote_cache
            .get_all_quotes()
            .into_iter()
            .map(|q| (Self::sym_key(&q.market, &q.code), q))
            .collect();

        let today = Self::beijing_today();
        let now_ts = Utc::now().timestamp();
        let now_inst = Instant::now();
        let emit_alerts = allow_alerts && !immediate && Self::is_trading_session();

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (m_up, m_down) = st.market_breadth;

        let mut changed_any = false;
        let mut results: Vec<LiveSignal> = Vec::new();
        let mut alerts: Vec<SignalAlertEvent> = Vec::new();

        for item in watchlist {
            if !is_eligible_a_share(&item.code, &item.market) {
                continue;
            }
            let key = Self::sym_key(&item.market, &item.code);
            let Some(quote) = quotes.get(&key) else {
                continue;
            };
            let Some(hist_bars) = st.daily_bars.get(&key).cloned() else {
                continue;
            };

            let (best_strategy, confidence, win_rate, oos_win_rate, open_trade) =
                if let Some(p) = st.profiles.get(&key) {
                    (
                        p.best_strategy,
                        p.confidence,
                        p.win_rate,
                        p.oos_win_rate,
                        p.best_eval().and_then(|e| e.active_open_trade.clone()),
                    )
                } else {
                    (
                        StrategyId::TrendPullback,
                        ConfidenceLevel::Low,
                        0.0,
                        0.0,
                        None,
                    )
                };

            let bench_code = benchmark_index_for(&item.code);
            let bench_regime = st.bench_latest_regime.get(bench_code).copied();
            let vol_ratio = st
                .volume_ratios
                .get(&key)
                .filter(|(_, ts)| now_inst.duration_since(*ts) < Duration::from_secs(120))
                .map(|(v, _)| *v);
            let vwap = st
                .vwap_cache
                .get(&key)
                .filter(|(_, ts)| now_inst.duration_since(*ts) < Duration::from_secs(120))
                .map(|(v, _)| *v);
            let pos = st.positions.get(&key).cloned();

            let ctx = IntradayContext {
                today_date: today.clone(),
                benchmark_regime: bench_regime,
                market_up: m_up,
                market_down: m_down,
                volume_ratio: vol_ratio,
                vwap,
            };

            let raw = evaluate_live_signal_raw(
                &item.code,
                &item.market,
                &item.name,
                &hist_bars,
                quote,
                best_strategy,
                confidence,
                win_rate,
                oos_win_rate,
                open_trade.as_ref(),
                pos.as_ref(),
                &ctx,
                now_ts,
            );

            let prev_kind = st.live_signals.get(&key).map(|s| s.kind);
            let confirmed = if immediate {
                st.debouncer.apply_immediate(&key, raw)
            } else {
                st.debouncer.update(&key, raw)
            };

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
                        || prev.has_position != confirmed.has_position
                        || (prev.current_price - confirmed.current_price).abs() > 0.0005
                        || prev.position_pnl_pct != confirmed.position_pnl_pct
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
            if is_eligible_a_share(&w.code, &w.market) {
                eligible_keys.push((Self::sym_key(&w.market, &w.code), w.code, w.market));
            } else {
                skipped_non_a_count += 1;
            }
        }

        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut profiles: Vec<StockStrategyProfile> = Vec::new();
        let mut high_confidence_count = 0usize;
        let mut medium_confidence_count = 0usize;

        for (key, _, _) in &eligible_keys {
            if let Some(p) = st.profiles.get(key) {
                match p.confidence {
                    ConfidenceLevel::High => high_confidence_count += 1,
                    ConfidenceLevel::Medium => medium_confidence_count += 1,
                    ConfidenceLevel::Low => {}
                }
                profiles.push(p.clone());
            }
        }

        // 默认按置信度 → 样本外胜率 → 1年胜率排序，高胜率标的优先展示
        profiles.sort_by(|a, b| {
            b.confidence
                .cmp(&a.confidence)
                .then_with(|| {
                    b.win_rate
                        .partial_cmp(&a.win_rate)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| {
                    b.expectancy_pct
                        .partial_cmp(&a.expectancy_pct)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });

        StrategyOverviewResponse {
            profiles,
            eligible_count: eligible_keys.len(),
            skipped_non_a_count,
            high_confidence_count,
            medium_confidence_count,
            benchmark_regimes: st.bench_latest_regime.clone(),
            analyzing: st.analyzing,
            progress_done: st.progress_done,
            progress_total: st.progress_total,
        }
    }

    pub fn get_live_signals(&self) -> Vec<LiveSignal> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.live_signals.values().cloned().collect()
    }

    pub fn get_stock_detail(&self, code: &str, market: &str) -> Option<StockStrategyProfile> {
        if !is_eligible_a_share(code, market) {
            return None;
        }
        let key = Self::sym_key(market, code);
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.profiles.get(&key).cloned()
    }

    pub fn get_positions(&self) -> Vec<StockPosition> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.positions.values().cloned().collect()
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
    ) -> Result<StockPosition, String> {
        if !supports_position(&code, &market) {
            return Err("指数不支持设置持仓成本".to_string());
        }
        if !cost_price.is_finite() || cost_price <= 0.0 {
            return Err("成本价必须大于 0".to_string());
        }
        let pos = StockPosition {
            code: code.clone(),
            market: market.clone(),
            cost_price,
            quantity: quantity.filter(|&v| v.is_finite() && v > 0.0),
            stop_loss_pct: stop_loss_pct.filter(|&v| v.is_finite() && v > 0.0 && v <= 50.0),
            take_profit_pct: take_profit_pct.filter(|&v| v.is_finite() && v > 0.0 && v <= 300.0),
            updated_at: Self::beijing_now_iso(),
        };
        self.db
            .upsert_position(&pos)
            .map_err(|e| format!("保存持仓失败: {}", e))?;

        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.positions
                .insert(Self::sym_key(&market, &code), pos.clone());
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
            st.positions.remove(&Self::sym_key(market, code));
        }
        emit_or_warn(app_handle, "positions-changed", ());
        if let (Some(signals), _) = self.evaluate_all_in_memory(true, false) {
            emit_or_warn(app_handle, "signals-updated", &signals);
        }
        Ok(())
    }

    /// 供单独刷新某一只 A 股 1 年日 K 与回测画像使用。
    pub async fn refresh_single_stock(
        &self,
        app_handle: &AppHandle,
        code: &str,
        market: &str,
    ) -> Result<Option<StockStrategyProfile>, String> {
        if !is_eligible_a_share(code, market) {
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
        let bench_code = benchmark_index_for(code);
        if self.needs_daily_refresh(bench_code, "CN", &cutoff) {
            if let Some(bars) = self.fetch_daily_kline_with_fallback(bench_code, "CN").await {
                let completed = Self::strip_today_incomplete_if_trading(&bars);
                let effective = if !completed.is_empty() {
                    let _ = self.db.upsert_daily_klines(bench_code, "CN", &completed);
                    completed
                } else {
                    bars
                };
                let regimes = compute_benchmark_regimes(&effective);
                let latest = latest_benchmark_regime(&effective);
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.bench_bars.insert(bench_code.to_string(), effective);
                st.bench_regimes_by_day
                    .insert(bench_code.to_string(), regimes);
                st.bench_latest_regime
                    .insert(bench_code.to_string(), latest);
            }
        }

        self.analyze_one_inner(code, market, &name, true, &cutoff)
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
                    st.positions.insert(Self::sym_key(&pos.market, &pos.code), pos);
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

/// 轻量并发 await 助手（避免额外引入 `futures` crate 依赖）。
/// 已完成的 future 必须立即置空，绝不能在后续 poll 中再次唤醒（否则 async fn 会 panic）。
async fn futures_join_all<F>(futs: Vec<F>)
where
    F: std::future::Future<Output = ()>,
{
    let mut slots: Vec<Option<std::pin::Pin<Box<F>>>> =
        futs.into_iter().map(|f| Some(Box::pin(f))).collect();
    std::future::poll_fn(|cx| {
        let mut all_done = true;
        for slot in &mut slots {
            if let Some(fut) = slot.as_mut() {
                if fut.as_mut().poll(cx).is_ready() {
                    *slot = None;
                } else {
                    all_done = false;
                }
            }
        }
        if all_done {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn sample_live_signal(code: &str, name: &str, kind: SignalKind, win_rate: f64) -> LiveSignal {
        LiveSignal {
            code: code.to_string(),
            market: "CN".to_string(),
            name: name.to_string(),
            kind,
            strategy: StrategyId::TrendPullback,
            strategy_name: "顺势回踩".to_string(),
            confidence: ConfidenceLevel::High,
            win_rate,
            oos_win_rate: 60.0,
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
            badge_text: "买·回踩".to_string(),
            updated_at: 1_700_000_000,
        }
    }

    #[tokio::test]
    async fn futures_join_all_does_not_repoll_completed_futures() {
        let completed = Arc::new(AtomicUsize::new(0));
        let mut futs = Vec::new();
        for delay_ms in [5u64, 25, 10, 40, 1] {
            let c = completed.clone();
            futs.push(async move {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                c.fetch_add(1, Ordering::SeqCst);
            });
        }
        futures_join_all(futs).await;
        assert_eq!(completed.load(Ordering::SeqCst), 5);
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
