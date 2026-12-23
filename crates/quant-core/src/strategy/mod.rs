pub mod universe;
pub mod indicators;
pub mod intraday;
pub mod regime;
pub mod strength;
pub mod templates;
pub mod backtest;
pub mod realtime;

use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::KLineData;

pub use backtest::{
    backtest_strategy, compute_trend_summary, select_best_strategy, select_best_strategy_for,
    ActiveOpenTradeSnapshot, ConfidenceLevel, StrategyEvalResult, StrategyPreference, TradeRecord,
    TrendContextSummary, EVAL_WINDOW_DAYS, MIN_BARS_FOR_BACKTEST, ONE_YEAR_EVAL_DAYS,
    PRIOR_STRENGTH, PRIOR_WIN_RATE, ROUND_TRIP_COST_RATE,
};
pub use indicators::IndicatorSeries;
pub use intraday::{
    analyze_intraday_patterns, compute_index_intraday_status, compute_intraday_vwap,
    IntradayPatternSnapshot,
};
pub use realtime::{
    evaluate_live_signal_from_base, evaluate_live_signal_raw,
    evaluate_live_signal_raw_with_context, evaluate_symbol_signal_debounced,
    evaluate_symbol_signal_from_base, merge_live_daily_bars, trim_stale_last_close,
    IntradayContext, LiveSignal, PreparedLiveHistory, SignalDebouncer, SignalKind, StockPosition,
    NEARBY_MA_PERIODS,
};
pub use regime::{
    adjust_regime_intraday, compute_benchmark_regimes, compute_benchmark_regimes_with_latest,
    compute_composite_market_regimes, day_key, latest_benchmark_regime, BenchmarkRegimeStore,
    IntradayMarketAdjustment, MarketRegime,
};
pub use strength::{
    classify_strength_context, compute_strength_event_stats, StrengthContext, StrengthEventStat,
    StrengthLiveTail, StrengthSeries, StrengthTag,
};
pub use templates::{
    AttentionTier, ExitReason, FactorScore, RadarSetup, RadarStatus, StageDiagnosis, StockStage,
    StrategyId,
};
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
pub const STRATEGY_ENGINE_VERSION: u32 = 7;

/// 单只 A 股或场内 ETF 的 2.5 年统一策略画像（落盘 `strategy_profiles` 并返回给前端策略工作台）。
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
    #[serde(default)]
    pub shrunk_win_rate: f64,
    pub oos_win_rate: f64,
    pub profit_factor: f64,
    pub expectancy_pct: f64,
    pub total_return_pct: f64,
    pub max_drawdown_pct: f64,
    pub trade_count: usize,
    pub oos_trade_count: usize,
    pub avg_holding_days: f64,
    #[serde(default)]
    pub eval_days: usize,
    pub bar_count: usize,
    /// 最近 1 根参与回测的日期
    pub last_bar_date: String,
    pub updated_at: String,
    /// 策略引擎版本（旧缓存缺此字段反序列化为 0，触发自动重算）
    #[serde(default)]
    pub engine_version: u32,
    /// 是否为场内 ETF
    #[serde(default)]
    pub is_etf: bool,
    /// 主行业名称（仅 A 股个股）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub industry_name: Option<String>,
    /// 各客观强弱状态发生后 5 日统计表现
    #[serde(default)]
    pub strength_stats: Vec<StrengthEventStat>,
    /// 当前趋势段、回调分期与 N 字止损诊断（严格无未来函数）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trend_summary: Option<TrendContextSummary>,
    /// 统一策略评估结果（长度为 1，含逐笔交易明细与当前模拟持仓快照）
    pub all_strategies: Vec<StrategyEvalResult>,
}

impl StockStrategyProfile {
    pub fn best_eval(&self) -> Option<&StrategyEvalResult> {
        self.all_strategies
            .iter()
            .find(|s| s.strategy == self.best_strategy)
            .or_else(|| self.all_strategies.first())
    }

    pub fn stage(&self) -> StockStage {
        self.trend_summary
            .as_ref()
            .map(|t| t.stage)
            .unwrap_or(StockStage::TrendBroken)
    }

    /// No-op compatibility hook (unified strategy has no preference switching).
    pub fn apply_preference(&mut self, _pref: StrategyPreference) {}
}

/// Strategy evaluation context carrying optional benchmark/industry histories.
#[derive(Debug, Clone)]
pub struct StockEvalContext<'a> {
    pub bench_bars: Option<&'a [KLineData]>,
    pub bench_regimes: &'a HashMap<String, MarketRegime>,
    pub industry_bars: Option<&'a [KLineData]>,
    pub industry_name: Option<String>,
    pub preference: StrategyPreference,
}

impl<'a> StockEvalContext<'a> {
    pub fn new(bench_regimes: &'a HashMap<String, MarketRegime>) -> Self {
        Self {
            bench_bars: None,
            bench_regimes,
            industry_bars: None,
            industry_name: None,
            preference: StrategyPreference::Balanced,
        }
    }
}

/// 策略工作台汇总响应（含自动排除非支持标的的透明统计）。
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
    #[serde(default)]
    pub preference: StrategyPreference,
}

/// Sort strategy profiles consistently across desktop & server:
/// `stage priority (PullbackReady > WaitBWave > WaitPullback > TrendBroken), confidence DESC, profit_factor DESC, win_rate DESC`.
pub fn sort_profiles_by_rank(profiles: &mut [StockStrategyProfile]) {
    let stage_rank = |p: &StockStrategyProfile| -> u8 {
        match p.stage() {
            StockStage::PullbackReady => 4,
            StockStage::WaitBWave => 3,
            StockStage::WaitPullback => 2,
            StockStage::TrendBroken => 1,
        }
    };
    profiles.sort_by(|a, b| {
        stage_rank(b)
            .cmp(&stage_rank(a))
            .then_with(|| b.confidence.cmp(&a.confidence))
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
    #[allow(clippy::too_many_arguments)]
    pub fn build_with_preference(
        mut profiles: Vec<StockStrategyProfile>,
        eligible_count: usize,
        skipped_non_a_count: usize,
        benchmark_regimes: HashMap<String, MarketRegime>,
        analyzing: bool,
        progress_done: usize,
        progress_total: usize,
        _preference: StrategyPreference,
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
            preference: StrategyPreference::Balanced,
        }
    }

    pub fn build(
        profiles: Vec<StockStrategyProfile>,
        eligible_count: usize,
        skipped_non_a_count: usize,
        benchmark_regimes: HashMap<String, MarketRegime>,
        analyzing: bool,
        progress_done: usize,
        progress_total: usize,
    ) -> Self {
        Self::build_with_preference(
            profiles,
            eligible_count,
            skipped_non_a_count,
            benchmark_regimes,
            analyzing,
            progress_done,
            progress_total,
            StrategyPreference::Balanced,
        )
    }
}

/// 对单只 A 股或场内 ETF 运行统一策略「趋势分时回调」2.5 年回测。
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
    let strength = StrengthSeries::compute(
        bars,
        ctx.bench_bars,
        if is_etf { None } else { ctx.industry_bars },
        is_etf,
    );
    let eval_start = bars.len().saturating_sub(EVAL_WINDOW_DAYS).max(65);
    let strength_stats = compute_strength_event_stats(bars, &strength, eval_start);

    let eval = backtest::backtest_strategy_with_context(
        code,
        market,
        bars,
        &ind,
        &regimes,
        StrategyId::TrendPullback,
    );
    let trend_summary = compute_trend_summary(bars, &ind, &eval);

    let last_bar_date = bars
        .last()
        .map(|b| day_key(&b.date).to_string())
        .unwrap_or_default();

    StockStrategyProfile {
        code: code.to_string(),
        market: market.to_string(),
        name: name.to_string(),
        benchmark_code,
        best_strategy: eval.strategy,
        best_strategy_name: eval.strategy_name.clone(),
        confidence: eval.confidence,
        win_rate: eval.win_rate,
        shrunk_win_rate: eval.shrunk_win_rate,
        oos_win_rate: eval.oos_win_rate,
        profit_factor: eval.profit_factor,
        expectancy_pct: eval.expectancy_pct,
        total_return_pct: eval.total_return_pct,
        max_drawdown_pct: eval.max_drawdown_pct,
        trade_count: eval.trade_count,
        oos_trade_count: eval.oos_trade_count,
        avg_holding_days: eval.avg_holding_days,
        eval_days: eval.eval_days,
        bar_count: bars.len(),
        last_bar_date,
        updated_at,
        engine_version: STRATEGY_ENGINE_VERSION,
        is_etf,
        industry_name: if is_etf {
            None
        } else {
            ctx.industry_name.clone()
        },
        strength_stats,
        trend_summary,
        all_strategies: vec![eval],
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
        stage: StockStage,
        confidence: ConfidenceLevel,
        profit_factor: f64,
        win_rate: f64,
    ) -> StockStrategyProfile {
        StockStrategyProfile {
            code: code.to_string(),
            market: "CN".to_string(),
            name: code.to_string(),
            benchmark_code: "sh000001".to_string(),
            best_strategy: StrategyId::TrendPullback,
            best_strategy_name: StrategyId::TrendPullback.display_name().to_string(),
            confidence,
            win_rate,
            shrunk_win_rate: win_rate,
            oos_win_rate: 50.0,
            profit_factor,
            expectancy_pct: 1.5,
            total_return_pct: 10.0,
            max_drawdown_pct: 5.0,
            trade_count: 6,
            oos_trade_count: 2,
            avg_holding_days: 5.0,
            eval_days: 625,
            bar_count: 200,
            last_bar_date: "2026-12-19".to_string(),
            updated_at: "2026-12-19T15:00:00".to_string(),
            engine_version: STRATEGY_ENGINE_VERSION,
            is_etf: false,
            industry_name: None,
            strength_stats: vec![],
            trend_summary: Some(TrendContextSummary {
                in_uptrend: stage != StockStage::TrendBroken,
                trend_start_date: None,
                trend_days: 10,
                trend_return_pct: 5.0,
                weekly_bullish: stage != StockStage::TrendBroken,
                validated_ma: Some("MA20".to_string()),
                ma_above_pct: 80,
                ma_bounce_count: 2,
                trend_regime_trade_count: 1,
                trend_regime_return_pct: 3.0,
                stage,
                daily_bullish: stage != StockStage::TrendBroken,
                pullback_days: 7,
                pullback_depth_pct: 8.0,
                support_ma_period: Some(20),
                support_ma_price: Some(10.0),
                n_stop_price: Some(9.6),
                b_wave_ready: false,
                stage_note: "test".to_string(),
            }),
            all_strategies: vec![],
        }
    }

    #[test]
    fn overview_build_counts_and_sorts_by_stage_then_rank() {
        let resp = StrategyOverviewResponse::build(
            vec![
                dummy_profile("broken", StockStage::TrendBroken, ConfidenceLevel::High, 3.0, 70.0),
                dummy_profile("wait_pb", StockStage::WaitPullback, ConfidenceLevel::Medium, 2.0, 65.0),
                dummy_profile("wait_b", StockStage::WaitBWave, ConfidenceLevel::Low, 1.0, 40.0),
                dummy_profile("ready_lo", StockStage::PullbackReady, ConfidenceLevel::High, 1.5, 62.0),
                dummy_profile("ready_hi", StockStage::PullbackReady, ConfidenceLevel::High, 2.5, 60.0),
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
        assert_eq!(codes, vec!["ready_hi", "ready_lo", "wait_b", "wait_pb", "broken"]);
    }
}
