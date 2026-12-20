pub mod universe;
pub mod indicators;
pub mod regime;
pub mod templates;
pub mod backtest;
pub mod realtime;

use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::KLineData;

pub use backtest::{
    backtest_strategy, compute_trend_summary, select_best_strategy, ActiveOpenTradeSnapshot,
    ConfidenceLevel, StrategyEvalResult, TradeRecord, TrendContextSummary, MIN_BARS_FOR_BACKTEST,
    ONE_YEAR_EVAL_DAYS, ROUND_TRIP_COST_RATE,
};
pub use indicators::IndicatorSeries;
pub use realtime::{
    compute_intraday_vwap, evaluate_live_signal_from_base, evaluate_live_signal_raw,
    evaluate_symbol_signal_debounced, evaluate_symbol_signal_from_base, merge_live_daily_bars,
    trim_stale_last_close, IntradayContext, LiveSignal, PreparedLiveHistory, SignalDebouncer,
    SignalKind, StockPosition, NEARBY_MA_PERIODS,
};
pub use regime::{
    adjust_regime_intraday, compute_benchmark_regimes, compute_benchmark_regimes_with_latest,
    day_key, latest_benchmark_regime, BenchmarkRegimeStore, IntradayMarketAdjustment, MarketRegime,
};
pub use templates::{ExitReason, StrategyId};
pub use universe::{
    benchmark_index_for, is_eligible_a_share, limit_rate_for, supports_position, BENCHMARK_INDICES,
};

/// 策略回测引擎版本号：升级策略模板、评级口径或字段结构时递增，用于自动失效桌面端/服务端旧缓存。
pub const STRATEGY_ENGINE_VERSION: u32 = 2;

/// 单只 A 股的 1 年综合策略画像（落盘 `strategy_profiles` 并返回给前端策略工作台）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockStrategyProfile {
    pub code: String,
    pub market: String,
    pub name: String,
    pub benchmark_code: String,
    pub best_strategy: StrategyId,
    pub best_strategy_name: String,
    pub confidence: ConfidenceLevel,
    pub win_rate: f64,
    pub oos_win_rate: f64,
    pub profit_factor: f64,
    pub expectancy_pct: f64,
    pub total_return_pct: f64,
    pub max_drawdown_pct: f64,
    pub trade_count: usize,
    pub oos_trade_count: usize,
    pub avg_holding_days: f64,
    pub bar_count: usize,
    /// 最近 1 根参与回测的日期
    pub last_bar_date: String,
    pub updated_at: String,
    /// 策略引擎版本（旧缓存缺此字段反序列化为 0，触发自动重算）
    #[serde(default)]
    pub engine_version: u32,
    /// 当前趋势段与近 45 日有效验证均线诊断（严格无未来函数）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trend_summary: Option<TrendContextSummary>,
    /// 全部 4 套策略横向评估结果（含逐笔交易明细与当前模拟持仓快照）
    pub all_strategies: Vec<StrategyEvalResult>,
}

impl StockStrategyProfile {
    pub fn best_eval(&self) -> Option<&StrategyEvalResult> {
        self.all_strategies
            .iter()
            .find(|s| s.strategy == self.best_strategy)
            .or_else(|| self.all_strategies.first())
    }
}

/// 策略工作台汇总响应（含自动排除 ETF/指数的透明统计）。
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
/// `confidence DESC, win_rate DESC, expectancy_pct DESC`.
pub fn sort_profiles_by_rank(profiles: &mut [StockStrategyProfile]) {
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
}

impl StrategyOverviewResponse {
    /// Build a sorted strategy overview response and compute High/Medium confidence counts.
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

/// 对单只 A 股基于历史前复权日 K 与对应基准大盘日 K 运行全部 4 套波段策略的 1 年回测。
pub fn evaluate_stock_profile(
    code: &str,
    market: &str,
    name: &str,
    bars: &[KLineData],
    bench_regimes: &HashMap<String, MarketRegime>,
    updated_at: String,
) -> StockStrategyProfile {
    let benchmark_code = benchmark_index_for(code).to_string();
    let ind = IndicatorSeries::compute(bars);
    let regimes = backtest::compute_regime_slice(bars, bench_regimes);

    let all_strategies: Vec<StrategyEvalResult> = StrategyId::ALL
        .iter()
        .map(|&s| backtest::backtest_strategy_with_regimes(code, bars, &ind, &regimes, s))
        .collect();

    let best_idx = select_best_strategy(&all_strategies);
    let best = &all_strategies[best_idx];
    let trend_summary = compute_trend_summary(bars, &ind, best);

    let last_bar_date = bars
        .last()
        .map(|b| day_key(&b.date).to_string())
        .unwrap_or_default();

    StockStrategyProfile {
        code: code.to_string(),
        market: market.to_string(),
        name: name.to_string(),
        benchmark_code,
        best_strategy: best.strategy,
        best_strategy_name: best.strategy_name.clone(),
        confidence: best.confidence,
        win_rate: best.win_rate,
        oos_win_rate: best.oos_win_rate,
        profit_factor: best.profit_factor,
        expectancy_pct: best.expectancy_pct,
        total_return_pct: best.total_return_pct,
        max_drawdown_pct: best.max_drawdown_pct,
        trade_count: best.trade_count,
        oos_trade_count: best.oos_trade_count,
        avg_holding_days: best.avg_holding_days,
        bar_count: bars.len(),
        last_bar_date,
        updated_at,
        engine_version: STRATEGY_ENGINE_VERSION,
        trend_summary,
        all_strategies,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_profile(
        code: &str,
        confidence: ConfidenceLevel,
        win_rate: f64,
        expectancy_pct: f64,
    ) -> StockStrategyProfile {
        StockStrategyProfile {
            code: code.to_string(),
            market: "CN".to_string(),
            name: code.to_string(),
            benchmark_code: "sh000001".to_string(),
            best_strategy: StrategyId::TrendPullback,
            best_strategy_name: "顺势回踩".to_string(),
            confidence,
            win_rate,
            oos_win_rate: 50.0,
            profit_factor: 1.5,
            expectancy_pct,
            total_return_pct: 10.0,
            max_drawdown_pct: 5.0,
            trade_count: 6,
            oos_trade_count: 2,
            avg_holding_days: 5.0,
            bar_count: 200,
            last_bar_date: "2026-12-19".to_string(),
            updated_at: "2026-12-19T15:00:00".to_string(),
            engine_version: STRATEGY_ENGINE_VERSION,
            trend_summary: None,
            all_strategies: vec![],
        }
    }

    #[test]
    fn overview_build_counts_and_sorts_by_rank() {
        let resp = StrategyOverviewResponse::build(
            vec![
                dummy_profile("low", ConfidenceLevel::Low, 80.0, 5.0),
                dummy_profile("med", ConfidenceLevel::Medium, 65.0, 2.0),
                dummy_profile("hi_lo_exp", ConfidenceLevel::High, 62.0, 1.5),
                dummy_profile("hi_hi_exp", ConfidenceLevel::High, 62.0, 3.0),
                dummy_profile("hi_best_wr", ConfidenceLevel::High, 70.0, 1.0),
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
        assert_eq!(codes, vec!["hi_best_wr", "hi_hi_exp", "hi_lo_exp", "med", "low"]);
    }
}
