pub mod universe;
pub mod indicators;
pub mod intraday;
pub mod regime;
pub mod templates;
pub mod backtest;
pub mod realtime;
pub mod runtime;

use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::KLineData;

pub use backtest::{
    backtest_strategy, BacktestSummary, ConfidenceLevel, TradeRecord, EVAL_WINDOW_DAYS,
    MIN_BARS_FOR_BACKTEST, ROUND_TRIP_COST_RATE,
};
pub use indicators::IndicatorSeries;
pub use intraday::{
    analyze_intraday_patterns, compute_index_intraday_status, compute_intraday_vwap,
    IntradayPatternSnapshot,
};
pub use realtime::{
    evaluate_live_signal, evaluate_symbol_signal_from_base, trim_stale_last_close,
    IntradayContext, LiveSignal, PreparedLiveHistory, SignalDebouncer, SignalKind, StockPosition,
    NEARBY_MA_PERIODS,
};
pub use runtime::{
    fetch_daily_kline_clean, fetch_intraday_patterns_batch, prioritize_intraday_targets,
    strip_today_incomplete_if_trading, SharedStrategyCore, DAILY_FETCH_COUNT, INDEX_STATUS_TTL,
    INTRADAY_FETCH_CONCURRENCY, MAX_INTRADAY_TARGETS,
};
pub use regime::{
    adjust_regime_intraday, compute_benchmark_regimes_with_latest,
    compute_composite_market_regimes, day_key, BenchmarkRegimeStore, IntradayMarketAdjustment,
    MarketRegime,
};
pub use templates::{AttentionTier, ExitReason, RadarSetup, RadarStatus};
pub use universe::{
    benchmark_index_for, is_cn_etf, is_eligible_a_share, is_strategy_eligible, limit_rate_for,
    round_trip_cost_rate_for, supports_position, BENCHMARK_INDICES, ETF_ROUND_TRIP_COST_RATE,
    STOCK_ROUND_TRIP_COST_RATE,
};

pub fn sector_is_strong(bars: Option<&[KLineData]>, live_pct: Option<f64>) -> Option<bool> {
    let daily = bars.filter(|b| b.len() >= 20).map(|b| {
        b[b.len() - 1].close >= b[b.len() - 20..].iter().map(|k| k.close).sum::<f64>() / 20.0
    });
    match (daily, live_pct) {
        (None, None) => None,
        _ => Some(daily == Some(true) || live_pct >= Some(0.0)),
    }
}

/// 策略回测引擎版本号：升级策略模板、评级口径或字段结构时递增，用于自动失效桌面端/服务端旧缓存。
pub const STRATEGY_ENGINE_VERSION: u32 = 9;

/// 单只 A 股或场内 ETF 的近 2.5 年雷达策略回测画像（落盘 `strategy_profiles` 并返回给前端）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockStrategyProfile {
    pub code: String,
    pub market: String,
    pub name: String,
    pub benchmark_code: String,
    pub confidence: ConfidenceLevel,
    pub win_rate: f64,
    pub profit_factor: f64,
    pub expectancy_pct: f64,
    pub total_return_pct: f64,
    pub max_drawdown_pct: f64,
    pub trade_count: usize,
    pub avg_holding_days: f64,
    pub bar_count: usize,
    /// 最近 1 根参与回测的日期
    pub last_bar_date: String,
    pub updated_at: String,
    /// 策略引擎版本（旧缓存缺此字段反序列化为 0，触发自动重算）
    #[serde(default)]
    pub engine_version: u32,
    /// 主行业名称（仅 A 股个股）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub industry_name: Option<String>,
    /// 逐笔历史模拟交易明细
    #[serde(default)]
    pub trades: Vec<TradeRecord>,
}

/// Strategy evaluation context carrying benchmark regimes and optional industry name.
#[derive(Debug, Clone)]
pub struct StockEvalContext<'a> {
    pub bench_regimes: &'a HashMap<String, MarketRegime>,
    pub industry_name: Option<String>,
}

impl<'a> StockEvalContext<'a> {
    pub fn new(bench_regimes: &'a HashMap<String, MarketRegime>) -> Self {
        Self {
            bench_regimes,
            industry_name: None,
        }
    }
}

/// 策略回测画像汇总响应（含自动排除非支持标的的透明统计）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrategyOverviewResponse {
    pub profiles: Vec<StockStrategyProfile>,
    pub eligible_count: usize,
    pub skipped_non_a_count: usize,
    pub high_confidence_count: usize,
    pub medium_confidence_count: usize,
    pub benchmark_regimes: HashMap<String, MarketRegime>,
    pub analyzing: bool,
    pub progress_done: usize,
    pub progress_total: usize,
}

/// Sort strategy profiles consistently across desktop & server:
/// `confidence DESC, profit_factor DESC, win_rate DESC`.
pub fn sort_profiles_by_rank(profiles: &mut [StockStrategyProfile]) {
    profiles.sort_by(|a, b| {
        b.confidence
            .cmp(&a.confidence)
            .then_with(|| {
                b.profit_factor
                    .partial_cmp(&a.profit_factor)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| {
                b.win_rate
                    .partial_cmp(&a.win_rate)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
}

impl StrategyOverviewResponse {
    pub fn build(
        mut profiles: Vec<StockStrategyProfile>,
        eligible_count: usize,
        skipped_non_a_count: usize,
        benchmark_regimes: HashMap<String, MarketRegime>,
        analyzing: bool,
        progress_done: usize,
        progress_total: usize,
    ) -> Self {
        let mut high_confidence_count = 0usize;
        let mut medium_confidence_count = 0usize;
        for p in &profiles {
            match p.confidence {
                ConfidenceLevel::High => high_confidence_count += 1,
                ConfidenceLevel::Medium => medium_confidence_count += 1,
                ConfidenceLevel::Low => {}
            }
        }
        sort_profiles_by_rank(&mut profiles);
        Self {
            profiles,
            eligible_count,
            skipped_non_a_count,
            high_confidence_count,
            medium_confidence_count,
            benchmark_regimes,
            analyzing,
            progress_done,
            progress_total,
        }
    }
}

/// 对单只 A 股或场内 ETF 运行三形态雷达策略近 2.5 年回测。
pub fn evaluate_stock_profile_with_context(
    code: &str,
    market: &str,
    name: &str,
    bars: &[KLineData],
    ctx: &StockEvalContext<'_>,
    updated_at: String,
) -> StockStrategyProfile {
    let is_etf = is_cn_etf(code, market);
    let benchmark_code = benchmark_index_for(code).to_string();
    let ind = IndicatorSeries::compute(bars);
    let regimes = backtest::compute_regime_slice(bars, ctx.bench_regimes);
    let summary = backtest_strategy(code, market, bars, &ind, &regimes);

    let last_bar_date = bars
        .last()
        .map(|b| day_key(&b.date).to_string())
        .unwrap_or_default();

    StockStrategyProfile {
        code: code.to_string(),
        market: market.to_string(),
        name: name.to_string(),
        benchmark_code,
        confidence: summary.confidence,
        win_rate: summary.win_rate,
        profit_factor: summary.profit_factor,
        expectancy_pct: summary.expectancy_pct,
        total_return_pct: summary.total_return_pct,
        max_drawdown_pct: summary.max_drawdown_pct,
        trade_count: summary.trade_count,
        avg_holding_days: summary.avg_holding_days,
        bar_count: bars.len(),
        last_bar_date,
        updated_at,
        engine_version: STRATEGY_ENGINE_VERSION,
        industry_name: if is_etf {
            None
        } else {
            ctx.industry_name.clone()
        },
        trades: summary.trades,
    }
}

pub fn evaluate_stock_profile(
    code: &str,
    market: &str,
    name: &str,
    bars: &[KLineData],
    bench_regimes: &HashMap<String, MarketRegime>,
    updated_at: String,
) -> StockStrategyProfile {
    let ctx = StockEvalContext::new(bench_regimes);
    evaluate_stock_profile_with_context(code, market, name, bars, &ctx, updated_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_profile(
        code: &str,
        confidence: ConfidenceLevel,
        profit_factor: f64,
        win_rate: f64,
    ) -> StockStrategyProfile {
        StockStrategyProfile {
            code: code.to_string(),
            market: "CN".to_string(),
            name: code.to_string(),
            benchmark_code: "sh000001".to_string(),
            confidence,
            win_rate,
            profit_factor,
            expectancy_pct: 1.5,
            total_return_pct: 10.0,
            max_drawdown_pct: 5.0,
            trade_count: 6,
            avg_holding_days: 5.0,
            bar_count: 200,
            last_bar_date: "2026-12-19".to_string(),
            updated_at: "2026-12-19T15:00:00".to_string(),
            engine_version: STRATEGY_ENGINE_VERSION,
            industry_name: None,
            trades: vec![],
        }
    }

    #[test]
    fn overview_build_counts_and_sorts_by_rank() {
        let resp = StrategyOverviewResponse::build(
            vec![
                dummy_profile("high_lo", ConfidenceLevel::High, 1.5, 62.0),
                dummy_profile("med", ConfidenceLevel::Medium, 2.0, 65.0),
                dummy_profile("low", ConfidenceLevel::Low, 1.0, 40.0),
                dummy_profile("high_hi", ConfidenceLevel::High, 3.0, 70.0),
                dummy_profile("high_mid", ConfidenceLevel::High, 2.5, 60.0),
            ],
            5,
            2,
            HashMap::new(),
            false,
            5,
            5,
        );
        assert_eq!(resp.high_confidence_count, 3);
        assert_eq!(resp.medium_confidence_count, 1);
        assert_eq!(resp.eligible_count, 5);
        assert_eq!(resp.skipped_non_a_count, 2);
        let codes: Vec<&str> = resp.profiles.iter().map(|p| p.code.as_str()).collect();
        assert_eq!(codes, vec!["high_hi", "high_mid", "high_lo", "med", "low"]);
    }
}
