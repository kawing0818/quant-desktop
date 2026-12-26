//! Shared runtime state & pure/async pipeline helpers used by both desktop (`StrategyEngine`)
//! and server (`ServerStrategyEngine`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

use crate::datasource::board_strength::LiveIndustryQuote;
use crate::datasource::market_clock::{beijing_today_dash, MarketSession};
use crate::datasource::DataSourceManager;
use crate::domain::{sym_key, KLineData};

use super::backtest::MIN_BARS_FOR_BACKTEST;
use super::intraday::{
    analyze_intraday_patterns, compute_index_intraday_status, IntradayPatternSnapshot,
};
use super::realtime::{
    IntradayContext, LiveSignal, PreparedLiveHistory, StockPosition,
};
use super::regime::{day_key, BenchmarkRegimeStore};
use super::templates::AttentionTier;
use super::universe::{is_cn_etf, is_strategy_eligible, BENCHMARK_INDICES};
use super::{
    evaluate_stock_profile_with_context, sector_is_strong, StockEvalContext, StockStrategyProfile,
};

/// 每次同步前复权日 K 拉取根数：覆盖近 2.5 年（~625 交易日）+ 125 根指标预热期。
pub const DAILY_FETCH_COUNT: u32 = 750;
/// 每轮最多抽检 1 分钟分时微观形态的候选标的数量（持仓、已触发和接近买点）。
pub const MAX_INTRADAY_TARGETS: usize = 12;
pub const INTRADAY_FETCH_CONCURRENCY: usize = 3;
pub const INDEX_STATUS_TTL: Duration = Duration::from_secs(30);

/// 盘中（非 `Closed`）不把尚未收盘的今日在途日 K 写死进历史缓存表，避免盘中陈旧价污染后续计算。
pub fn strip_today_incomplete_if_trading(bars: &[KLineData]) -> Vec<KLineData> {
    if matches!(MarketSession::current(), MarketSession::Closed) {
        return bars.to_vec();
    }
    let today = beijing_today_dash();
    bars.iter()
        .filter(|b| day_key(&b.date) < today.as_str())
        .cloned()
        .collect()
}

/// Fetch daily K-lines via `DataSourceManager` with fallback and strip incomplete today bar
/// during trading hours.
pub async fn fetch_daily_kline_clean(
    ds_manager: &DataSourceManager,
    code: &str,
    market: &str,
) -> Vec<KLineData> {
    let raw = ds_manager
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
    let completed = strip_today_incomplete_if_trading(&raw);
    if !completed.is_empty() {
        completed
    } else {
        raw
    }
}

/// Prioritize symbols for 1-minute intraday microstructure sampling:
/// held positions first, then `BuyTriggered`, then `BuyApproaching`, capped at `max_targets`.
pub fn prioritize_intraday_targets<'a>(
    signals: impl IntoIterator<Item = &'a LiveSignal>,
    max_targets: usize,
) -> Vec<(String, String)> {
    let mut ordered: Vec<(u8, String, String)> = signals
        .into_iter()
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
    ordered.truncate(max_targets);
    ordered
        .into_iter()
        .map(|(_, code, market)| (code, market))
        .collect()
}

/// Concurrently fetch 1-minute bars for optional CSI-1000 thermometer (`sh000852`) plus
/// prioritized candidate symbols, returning `(index_status, symbol_snapshots)`.
pub async fn fetch_intraday_patterns_batch(
    ds_manager: &Arc<DataSourceManager>,
    today: &str,
    index_prev_close: Option<f64>,
    targets: Vec<(String, String)>,
) -> (Option<(f64, bool)>, HashMap<String, IntradayPatternSnapshot>) {
    enum MinuteUpdate {
        Index((f64, bool)),
        Symbol(String, IntradayPatternSnapshot),
    }

    let mut work: Vec<(String, String, Option<f64>)> = Vec::with_capacity(targets.len() + 1);
    if let Some(pc) = index_prev_close {
        work.push(("sh000852".into(), "CN".into(), Some(pc)));
    }
    for (code, market) in targets {
        work.push((code, market, None));
    }
    if work.is_empty() {
        return (None, HashMap::new());
    }

    let sem = Arc::new(Semaphore::new(INTRADAY_FETCH_CONCURRENCY));
    let mut join_set = tokio::task::JoinSet::new();
    for (code, market, idx_pc) in work {
        let ds = Arc::clone(ds_manager);
        let sem = Arc::clone(&sem);
        let today_c = today.to_string();
        join_set.spawn(async move {
            let _permit = sem.acquire().await.ok()?;
            let bars = ds
                .fetch_minute_with_fallback(&code, &market, |_, _, _| {})
                .await;
            if bars.is_empty() {
                return None;
            }
            if let Some(pc) = idx_pc {
                return compute_index_intraday_status(&bars, &today_c, pc).map(MinuteUpdate::Index);
            }
            let snap = analyze_intraday_patterns(&bars, &today_c);
            Some(MinuteUpdate::Symbol(sym_key(&market, &code), snap))
        });
    }

    let mut index_status = None;
    let mut snaps = HashMap::new();
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok(Some(MinuteUpdate::Index(st))) => index_status = Some(st),
            Ok(Some(MinuteUpdate::Symbol(k, snap))) => {
                snaps.insert(k, snap);
            }
            _ => {}
        }
    }
    (index_status, snaps)
}

/// Shared symbol-scoped in-memory store for daily bars, benchmarks, industries,
/// precomputed `PreparedLiveHistory`, profiles, and short-lived intraday caches.
#[derive(Default)]
pub struct SharedStrategyCore {
    pub daily_bars: HashMap<String, (Arc<Vec<KLineData>>, String)>,
    pub industry_map: HashMap<String, (String, String)>,
    pub industry_bars: HashMap<String, (Arc<Vec<KLineData>>, String)>,
    pub live_histories: HashMap<String, Arc<PreparedLiveHistory>>,
    pub profiles: HashMap<String, (Arc<StockStrategyProfile>, String)>,
    pub benchmarks: BenchmarkRegimeStore,
    pub benchmark_updated_day: HashMap<String, String>,
    pub index_status: Option<((f64, bool), Instant)>,
    pub live_industry_quotes: HashMap<String, (LiveIndustryQuote, Instant)>,
    pub intraday_snapshots: HashMap<String, (IntradayPatternSnapshot, Instant)>,
}

impl SharedStrategyCore {
    /// Unified 2-pass restore from SQLite klines & strategy profiles.
    ///
    /// Pass 1 loads benchmarks & `IND` industry bars; Pass 2 builds `PreparedLiveHistory`
    /// for eligible stocks/ETFs (optionally restricted to `eligible_filter`).
    pub fn restore_klines_and_profiles(
        &mut self,
        klines: Vec<(String, String, Vec<KLineData>, String)>,
        profiles: Vec<(StockStrategyProfile, String)>,
        eligible_filter: Option<&HashSet<String>>,
        today: &str,
    ) {
        let mut deferred: Vec<(String, Arc<Vec<KLineData>>)> = Vec::new();
        for (code, market, bars, updated_day) in klines {
            if bars.is_empty() {
                continue;
            }
            let key = sym_key(&market, &code);
            let bars_arc = Arc::new(bars);
            if market == "IND" {
                self.industry_bars.insert(code, (bars_arc, updated_day));
            } else if market == "CN" && BENCHMARK_INDICES.iter().any(|(c, _)| *c == code.as_str()) {
                self.benchmarks.update(&code, &bars_arc);
                self.benchmark_updated_day.insert(code, updated_day.clone());
                self.daily_bars.insert(key, (bars_arc, updated_day));
            } else if is_strategy_eligible(&code, &market)
                && eligible_filter.is_none_or(|f| f.contains(&key))
            {
                deferred.push((key.clone(), Arc::clone(&bars_arc)));
                self.daily_bars.insert(key, (bars_arc, updated_day));
            }
        }
        for (key, bars_arc) in deferred {
            let lh = Arc::new(PreparedLiveHistory::from_historical(&bars_arc, today));
            self.live_histories.insert(key, lh);
        }
        for (profile, updated_day) in profiles {
            if is_strategy_eligible(&profile.code, &profile.market) {
                let key = sym_key(&profile.market, &profile.code);
                self.profiles.insert(key, (Arc::new(profile), updated_day));
            }
        }
    }

    pub fn insert_benchmark(&mut self, code: &str, bars: Vec<KLineData>, updated_day: String) {
        if bars.is_empty() {
            return;
        }
        let bars_arc = Arc::new(bars);
        self.benchmarks.update(code, &bars_arc);
        self.benchmark_updated_day
            .insert(code.to_string(), updated_day.clone());
        self.daily_bars
            .insert(sym_key("CN", code), (bars_arc, updated_day));
    }

    pub fn insert_industry_bars(&mut self, bk: String, bars: Vec<KLineData>, updated_day: String) {
        if !bars.is_empty() {
            self.industry_bars.insert(bk, (Arc::new(bars), updated_day));
        }
    }

    pub fn evaluate_profile_for_bars(
        &self,
        code: &str,
        market: &str,
        name: &str,
        bars: &[KLineData],
        updated_at: String,
    ) -> StockStrategyProfile {
        let key = sym_key(market, code);
        let regimes = self
            .benchmarks
            .composite_regimes()
            .cloned()
            .unwrap_or_default();
        let industry_name = if is_cn_etf(code, market) {
            None
        } else {
            self.industry_map.get(&key).map(|(_, nm)| nm.clone())
        };
        let ctx = StockEvalContext {
            bench_regimes: &regimes,
            industry_name,
        };
        evaluate_stock_profile_with_context(code, market, name, bars, &ctx, updated_at)
    }

    pub fn insert_daily_and_profile(
        &mut self,
        key: String,
        bars: Arc<Vec<KLineData>>,
        profile: StockStrategyProfile,
        today: &str,
    ) {
        let lh = Arc::new(PreparedLiveHistory::from_historical(&bars, today));
        self.daily_bars.insert(key.clone(), (bars, today.to_string()));
        self.live_histories.insert(key.clone(), lh);
        self.profiles
            .insert(key, (Arc::new(profile), today.to_string()));
    }

    /// Return CSI 1000 (`sh000852`) prior close when intraday index status is missing or stale.
    pub fn sh000852_prev_close_if_stale(&self, today: &str) -> Option<f64> {
        if self
            .index_status
            .is_some_and(|(_, at)| at.elapsed() < INDEX_STATUS_TTL)
        {
            return None;
        }
        self.daily_bars
            .get(&sym_key("CN", "sh000852"))
            .and_then(|(bars, _)| bars.iter().rev().find(|b| day_key(&b.date) < today))
            .map(|b| b.close)
    }

    pub fn ensure_live_history(&mut self, key: &str, today: &str) -> Option<&PreparedLiveHistory> {
        let needs_prepare = self
            .live_histories
            .get(key)
            .map(|h| !h.is_for_today(today))
            .unwrap_or(true);
        if needs_prepare {
            let (bars, _) = self.daily_bars.get(key)?;
            let lh = Arc::new(PreparedLiveHistory::from_historical(bars, today));
            self.live_histories.insert(key.to_string(), lh);
        }
        self.live_histories.get(key).map(Arc::as_ref)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_intraday_context(
        &self,
        code: &str,
        market: &str,
        key: &str,
        today: &str,
        hhmm: u32,
        is_session_open: bool,
        market_breadth: (u32, u32),
        volume_ratio: Option<f64>,
        intraday: Option<IntradayPatternSnapshot>,
        industry_live_pct: Option<f64>,
    ) -> IntradayContext {
        let is_etf = is_cn_etf(code, market);
        let vwap = intraday.as_ref().and_then(|s| s.vwap);
        let index = self
            .index_status
            .filter(|(_, at)| at.elapsed() < INDEX_STATUS_TTL)
            .map(|(status, _)| status);
        let sector_bars = if is_etf {
            None
        } else {
            self.industry_map
                .get(key)
                .and_then(|(bk, _)| self.industry_bars.get(bk))
                .map(|(bars, _)| bars.as_slice())
        };
        IntradayContext {
            is_trading: is_session_open,
            beijing_hhmm: Some(hhmm),
            composite_regime: self.benchmarks.latest_composite(),
            index_intraday_pct: index.map(|v| v.0),
            index_above_vwap: index.map(|v| v.1),
            sector_strong: if is_etf {
                None
            } else {
                sector_is_strong(sector_bars, industry_live_pct)
            },
            today_date: today.to_string(),
            benchmark_regime: self.benchmarks.latest_for(code),
            market_up: market_breadth.0,
            market_down: market_breadth.1,
            volume_ratio,
            vwap,
            intraday,
        }
    }

    pub fn freeze_entry_low(&self, pos: &mut StockPosition) {
        if let Some(history) = self.live_histories.get(&sym_key(&pos.market, &pos.code)) {
            pos.freeze_entry_low(history);
        }
    }

    pub fn merge_live_industry_quotes(
        &mut self,
        newly_discovered: Vec<(String, String, String, String)>,
        quotes: HashMap<String, LiveIndustryQuote>,
        now: Instant,
    ) {
        for (code, market, bk, name) in newly_discovered {
            self.industry_map.insert(sym_key(&market, &code), (bk, name));
        }
        for (k, q) in quotes {
            self.industry_map
                .entry(k.clone())
                .or_insert_with(|| (q.industry_code.clone(), q.industry_name.clone()));
            self.live_industry_quotes.insert(k, (q, now));
        }
    }

    pub fn update_intraday_results(
        &mut self,
        index_status: Option<(f64, bool)>,
        snaps: HashMap<String, IntradayPatternSnapshot>,
        now: Instant,
    ) {
        if let Some(st) = index_status {
            self.index_status = Some((st, now));
        }
        for (k, snap) in snaps {
            self.intraday_snapshots.insert(k, (snap, now));
        }
    }

    pub fn remove_symbol(&mut self, key: &str) {
        self.daily_bars.remove(key);
        self.live_histories.remove(key);
        self.live_industry_quotes.remove(key);
        self.intraday_snapshots.remove(key);
    }

    /// Resolve precomputed nearby-MA prior sums for a batch of ticker items.
    pub fn nearby_ma_prior_sums(
        &self,
        symbols: &[(usize, &str, &str, Option<f64>)],
        today_bj: &str,
    ) -> Vec<(usize, Option<[Option<f64>; 6]>)> {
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
                    .and_then(|k| self.live_histories.get(k))
                    .filter(|lh| lh.is_for_today(today_bj))
                    .map(|lh| lh.nearby_ma_prior_sums(prev_close))
            } else {
                self.live_histories
                    .get(&sym_key(market, code))
                    .filter(|lh| lh.is_for_today(today_bj))
                    .map(|lh| lh.nearby_ma_prior_sums(prev_close))
            };
            out.push((idx, sums));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::{MarketRegime, RadarStatus, SignalKind};

    fn mk_bars(dates: &[(&str, f64)]) -> Vec<KLineData> {
        dates
            .iter()
            .map(|&(d, c)| KLineData {
                date: d.to_string(),
                open: c * 0.99,
                high: c * 1.02,
                low: c * 0.98,
                close: c,
                volume: 100_000,
                turnover: c * 100_000.0,
            })
            .collect()
    }

    fn mk_sig(code: &str, has_pos: bool, tier: AttentionTier) -> LiveSignal {
        LiveSignal {
            attention_tier: tier,
            radar_status: RadarStatus::WatchQuiet,
            setup: None,
            key_level_price: None,
            key_level_label: None,
            invalidation_price: None,
            invalidation_pct: None,
            resonance_tag: None,
            backtest_trade_count: 0,
            code: code.to_string(),
            market: "CN".to_string(),
            name: code.to_string(),
            kind: SignalKind::Neutral,
            win_rate: 50.0,
            score: 10,
            current_price: 10.0,
            stop_loss_price: None,
            volume_ratio: None,
            market_regime: MarketRegime::Neutral,
            has_position: has_pos,
            reason: String::new(),
            badge_text: String::new(),
            n_stop_price: None,
            updated_at: 1,
        }
    }

    #[test]
    fn restore_builds_benchmarks_industries_histories_and_excludes_today_from_index_prev_close() {
        let mut core = SharedStrategyCore::default();
        let zz = mk_bars(&[("2026-12-18", 6000.0), ("2026-12-21", 6050.0)]);
        let ind = mk_bars(&[("2026-12-18", 1000.0)]);
        let stock = mk_bars(&[("2026-12-17", 10.0), ("2026-12-18", 10.5)]);
        core.restore_klines_and_profiles(
            vec![
                ("sh000852".into(), "CN".into(), zz, "2026-12-21".into()),
                ("BK1033".into(), "IND".into(), ind, "2026-12-18".into()),
                ("sh600519".into(), "CN".into(), stock, "2026-12-18".into()),
            ],
            vec![],
            None,
            "2026-12-21",
        );

        assert!(core.benchmarks.has_index("sh000852"));
        assert!(core.industry_bars.contains_key("BK1033"));
        assert!(core.live_histories.contains_key("CN:sh600519"));
        // Excludes today's bar ("2026-12-21") and returns prior close 6000.0
        assert_eq!(core.sh000852_prev_close_if_stale("2026-12-21"), Some(6000.0));
        // Fresh index_status suppresses refetch
        core.index_status = Some(((0.5, true), Instant::now()));
        assert_eq!(core.sh000852_prev_close_if_stale("2026-12-21"), None);
    }

    #[test]
    fn prioritize_intraday_targets_orders_positions_then_triggered_then_approaching_and_caps() {
        let mut signals = vec![
            mk_sig("quiet", false, AttentionTier::Quiet),
            mk_sig("near1", false, AttentionTier::BuyApproaching),
            mk_sig("trig1", false, AttentionTier::BuyTriggered),
            mk_sig("pos1", true, AttentionTier::Quiet),
        ];
        for i in 0..15 {
            signals.push(mk_sig(
                &format!("near_extra_{i}"),
                false,
                AttentionTier::BuyApproaching,
            ));
        }
        let targets = prioritize_intraday_targets(signals.iter(), MAX_INTRADAY_TARGETS);
        assert_eq!(targets.len(), MAX_INTRADAY_TARGETS);
        assert_eq!(targets[0].0, "pos1");
        assert_eq!(targets[1].0, "trig1");
        assert!(targets.iter().all(|(c, _)| c != "quiet"));
    }

    #[test]
    fn build_intraday_context_isolates_etf_from_sector_resonance_and_respects_ttl() {
        let mut core = SharedStrategyCore::default();
        core.industry_map
            .insert("CN:sh600519".into(), ("BK1033".into(), "白酒".into()));
        core.index_status = Some(((-0.5, false), Instant::now() - Duration::from_secs(60)));

        let ctx_stock = core.build_intraday_context(
            "sh600519",
            "CN",
            "CN:sh600519",
            "2026-12-21",
            1030,
            true,
            (2000, 1000),
            Some(1.4),
            None,
            Some(1.2),
        );
        assert_eq!(ctx_stock.sector_strong, Some(true));
        // Stale index_status (>30s) must be dropped
        assert_eq!(ctx_stock.index_intraday_pct, None);

        let ctx_etf = core.build_intraday_context(
            "sh510300",
            "CN",
            "CN:sh510300",
            "2026-12-21",
            1030,
            true,
            (2000, 1000),
            Some(1.4),
            None,
            Some(1.2),
        );
        assert_eq!(ctx_etf.sector_strong, None);
    }
}
