use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::KLineData;
use super::indicators::IndicatorSeries;
use super::regime::{day_key, MarketRegime};
use super::templates::{
    evaluate_entry, evaluate_exit, is_limit_down_locked, ExitReason, OpenTradeState, StrategyId,
};

/// A 股双边综合交易成本（买入万2.5佣金 + 卖出万2.5佣金 + 卖出万5印花税 + 双边0.2%滑点 = 0.30%）。
pub const ROUND_TRIP_COST_RATE: f64 = 0.003;

/// 最少需要的日 K 根数（约半年，含 60 根指标预热）才能开展回测。
pub const MIN_BARS_FOR_BACKTEST: usize = 120;

/// 完整 1 年回测评估窗口（交易日数）。
pub const ONE_YEAR_EVAL_DAYS: usize = 242;

/// 策略画像置信度等级（经 Walk-Forward 样本外验证）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceLevel {
    /// 未达高胜率门槛或样本外失效：不强推买点
    Low,
    /// 中等置信度：胜率与期望收益达标，样本数适中
    Medium,
    /// 高置信度：全样本与样本外均表现稳健
    High,
}

impl ConfidenceLevel {
    pub fn label(self) -> &'static str {
        match self {
            ConfidenceLevel::High => "高置信",
            ConfidenceLevel::Medium => "中置信",
            ConfidenceLevel::Low => "弱/不适用",
        }
    }
}

/// 单笔历史回测模拟交易记录（供主界面逐笔明细与 K 线 B/S 标注使用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeRecord {
    pub strategy: StrategyId,
    pub entry_date: String,
    pub entry_price: f64,
    pub exit_date: String,
    pub exit_price: f64,
    pub holding_days: usize,
    /// 扣除佣金/印花税/滑点后的净收益率（%）
    pub return_pct: f64,
    pub exit_reason: ExitReason,
    pub entry_reason: String,
    pub exit_note: String,
    /// 该笔交易是否落在样本外（Out-of-Sample）验证区间
    pub is_oos: bool,
}

/// 单只股票在单套策略下的 1 年回测与 Walk-Forward 评估结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrategyEvalResult {
    pub strategy: StrategyId,
    pub strategy_name: String,
    pub confidence: ConfidenceLevel,
    pub trade_count: usize,
    pub win_count: usize,
    pub win_rate: f64,
    pub avg_win_pct: f64,
    pub avg_loss_pct: f64,
    pub profit_factor: f64,
    pub expectancy_pct: f64,
    pub total_return_pct: f64,
    pub max_drawdown_pct: f64,
    pub avg_holding_days: f64,
    pub oos_trade_count: usize,
    pub oos_win_rate: f64,
    pub oos_expectancy_pct: f64,
    pub oos_total_return_pct: f64,
    pub trades: Vec<TradeRecord>,
    /// 若截至最后一根已完成日 K 仍处于模拟持仓状态，供盘中实时引擎延续追踪卖点
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_open_trade: Option<ActiveOpenTradeSnapshot>,
}

/// 持久化/内存传递用的「当前未平仓模拟买点」快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveOpenTradeSnapshot {
    pub strategy: StrategyId,
    pub entry_date: String,
    pub entry_price: f64,
    pub stop_loss: f64,
    pub target_price: f64,
    pub breakout_level: Option<f64>,
    pub peak_high: f64,
    pub entry_atr: f64,
    pub holding_days: usize,
}

/// 针对单只股票 + 单套策略运行近 1 年严格 T+1 + Walk-Forward 回测。
pub fn backtest_strategy(
    code: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    regime_by_day: &HashMap<String, MarketRegime>,
    strategy: StrategyId,
) -> StrategyEvalResult {
    let n = bars.len();
    if n < MIN_BARS_FOR_BACKTEST {
        return empty_eval(strategy);
    }

    // 至少保留 65 根预热给 MA60/BOLL60，其余（最多 242 交易日 ≈ 1 年）作为评估区间
    let min_start = 65usize;
    let eval_start = n.saturating_sub(ONE_YEAR_EVAL_DAYS).max(min_start);
    let eval_len = n.saturating_sub(eval_start);
    if eval_len < 40 {
        return empty_eval(strategy);
    }
    // Walk-Forward 切分：前 2/3 样本内，后 1/3（约 80 交易日）样本外
    let oos_start = eval_start + (eval_len * 2) / 3;

    let mut trades: Vec<TradeRecord> = Vec::new();
    let mut open_trade: Option<(OpenTradeState, String, bool)> = None;

    for i in eval_start..n {
        let day = day_key(&bars[i].date);
        let regime = regime_by_day
            .get(day)
            .copied()
            .unwrap_or(MarketRegime::Neutral);

        if let Some((mut trade, entry_reason, is_oos)) = open_trade.take() {
            // 更新持仓期最高价（含当日）
            if bars[i].high > trade.peak_high {
                trade.peak_high = bars[i].high;
            }
            // T+1：严格 i > entry_index 才允许卖出，且一字跌停顺延
            let exit = if i > trade.entry_index && !is_limit_down_locked(code, bars, i) {
                evaluate_exit(strategy, bars, ind, i, &trade, None)
            } else {
                None
            };

            if let Some(decision) = exit {
                let raw_ret = (bars[i].close - trade.entry_price) / trade.entry_price;
                let net_ret_pct = (raw_ret - ROUND_TRIP_COST_RATE) * 100.0;
                trades.push(TradeRecord {
                    strategy,
                    entry_date: trade.entry_date,
                    entry_price: trade.entry_price,
                    exit_date: day.to_string(),
                    exit_price: bars[i].close,
                    holding_days: i - trade.entry_index,
                    return_pct: round2(net_ret_pct),
                    exit_reason: decision.reason,
                    entry_reason,
                    exit_note: decision.note,
                    is_oos,
                });
            } else {
                open_trade = Some((trade, entry_reason, is_oos));
            }
            continue;
        }

        // 空仓状态检查买点
        if let Some(eval) = evaluate_entry(strategy, code, bars, ind, i, regime, None) {
            if eval.triggered {
                let entry_atr = ind.atr14[i].unwrap_or(bars[i].close * 0.02);
                let breakout_level = if strategy == StrategyId::VolumeBreakout {
                    ind.prev_high20_close[i]
                } else {
                    None
                };
                let state = OpenTradeState {
                    entry_index: i,
                    entry_date: day.to_string(),
                    entry_price: bars[i].close,
                    stop_loss: eval.stop_loss,
                    target_price: eval.target_price,
                    breakout_level,
                    peak_high: bars[i].high,
                    entry_atr,
                };
                open_trade = Some((state, eval.reason, i >= oos_start));
            }
        }
    }

    let active_open_trade = open_trade.map(|(t, _, _)| ActiveOpenTradeSnapshot {
        strategy,
        entry_date: t.entry_date,
        entry_price: round4(t.entry_price),
        stop_loss: round4(t.stop_loss),
        target_price: round4(t.target_price),
        breakout_level: t.breakout_level.map(round4),
        peak_high: round4(t.peak_high),
        entry_atr: round4(t.entry_atr),
        holding_days: n.saturating_sub(1).saturating_sub(t.entry_index),
    });

    summarize_trades(strategy, trades, active_open_trade)
}

fn summarize_trades(
    strategy: StrategyId,
    trades: Vec<TradeRecord>,
    active_open_trade: Option<ActiveOpenTradeSnapshot>,
) -> StrategyEvalResult {
    let trade_count = trades.len();
    if trade_count == 0 {
        let mut res = empty_eval(strategy);
        res.active_open_trade = active_open_trade;
        return res;
    }

    let mut win_count = 0usize;
    let mut sum_win = 0.0;
    let mut sum_loss = 0.0;
    let mut loss_count = 0usize;
    let mut sum_ret = 0.0;
    let mut sum_days = 0usize;
    let mut equity = 1.0f64;
    let mut peak_eq = 1.0f64;
    let mut max_dd = 0.0f64;

    let mut oos_count = 0usize;
    let mut oos_wins = 0usize;
    let mut oos_sum_ret = 0.0;
    let mut oos_eq = 1.0f64;

    for t in &trades {
        sum_ret += t.return_pct;
        sum_days += t.holding_days;
        if t.return_pct > 0.0 {
            win_count += 1;
            sum_win += t.return_pct;
        } else {
            loss_count += 1;
            sum_loss += t.return_pct.abs();
        }
        equity *= 1.0 + t.return_pct / 100.0;
        if equity > peak_eq {
            peak_eq = equity;
        }
        let dd = ((peak_eq - equity) / peak_eq) * 100.0;
        if dd > max_dd {
            max_dd = dd;
        }

        if t.is_oos {
            oos_count += 1;
            oos_sum_ret += t.return_pct;
            oos_eq *= 1.0 + t.return_pct / 100.0;
            if t.return_pct > 0.0 {
                oos_wins += 1;
            }
        }
    }

    let win_rate = (win_count as f64 / trade_count as f64) * 100.0;
    let avg_win_pct = if win_count > 0 {
        sum_win / win_count as f64
    } else {
        0.0
    };
    let avg_loss_pct = if loss_count > 0 {
        sum_loss / loss_count as f64
    } else {
        0.0
    };
    let profit_factor = if sum_loss > 1e-6 {
        (sum_win / sum_loss).min(99.9)
    } else if sum_win > 0.0 {
        9.99
    } else {
        0.0
    };
    let expectancy_pct = sum_ret / trade_count as f64;
    let total_return_pct = (equity - 1.0) * 100.0;
    let avg_holding_days = sum_days as f64 / trade_count as f64;

    let oos_win_rate = if oos_count > 0 {
        (oos_wins as f64 / oos_count as f64) * 100.0
    } else {
        0.0
    };
    let oos_expectancy_pct = if oos_count > 0 {
        oos_sum_ret / oos_count as f64
    } else {
        0.0
    };
    let oos_total_return_pct = (oos_eq - 1.0) * 100.0;

    let confidence = classify_confidence(
        trade_count,
        win_rate,
        profit_factor,
        expectancy_pct,
        oos_count,
        oos_win_rate,
        oos_expectancy_pct,
    );

    StrategyEvalResult {
        strategy,
        strategy_name: strategy.display_name().to_string(),
        confidence,
        trade_count,
        win_count,
        win_rate: round2(win_rate),
        avg_win_pct: round2(avg_win_pct),
        avg_loss_pct: round2(avg_loss_pct),
        profit_factor: round2(profit_factor),
        expectancy_pct: round2(expectancy_pct),
        total_return_pct: round2(total_return_pct),
        max_drawdown_pct: round2(max_dd),
        avg_holding_days: round2(avg_holding_days),
        oos_trade_count: oos_count,
        oos_win_rate: round2(oos_win_rate),
        oos_expectancy_pct: round2(oos_expectancy_pct),
        oos_total_return_pct: round2(oos_total_return_pct),
        trades,
        active_open_trade,
    }
}

fn classify_confidence(
    trade_count: usize,
    win_rate: f64,
    profit_factor: f64,
    expectancy_pct: f64,
    oos_count: usize,
    oos_win_rate: f64,
    oos_expectancy_pct: f64,
) -> ConfidenceLevel {
    let oos_strong = oos_count >= 2 && oos_win_rate >= 50.0 && oos_expectancy_pct > 0.0;
    if trade_count >= 6
        && win_rate >= 60.0
        && profit_factor >= 1.2
        && expectancy_pct > 0.0
        && oos_strong
    {
        return ConfidenceLevel::High;
    }
    let oos_acceptable = oos_count == 0 || (oos_win_rate >= 40.0 && oos_expectancy_pct >= -0.5);
    if trade_count >= 4 && win_rate >= 55.0 && expectancy_pct > 0.0 && oos_acceptable {
        return ConfidenceLevel::Medium;
    }
    ConfidenceLevel::Low
}

/// 在 3 套策略评估结果中挑选最适合该股的策略（样本外表现优先，防样本内过拟合）。
pub fn select_best_strategy(evals: &[StrategyEvalResult]) -> usize {
    let mut best_idx = 0usize;
    let mut best_key = (-1i32, f64::NEG_INFINITY);
    for (idx, e) in evals.iter().enumerate() {
        let conf_rank = match e.confidence {
            ConfidenceLevel::High => 2,
            ConfidenceLevel::Medium => 1,
            ConfidenceLevel::Low => 0,
        };
        let oos_bonus = if e.oos_trade_count > 0 {
            e.oos_expectancy_pct * 1.5 + (e.oos_win_rate - 50.0) * 0.05
        } else {
            -1.0
        };
        let score = e.expectancy_pct * 2.0
            + (e.win_rate - 50.0) * 0.08
            + e.profit_factor.min(4.0) * 0.5
            + oos_bonus
            - e.max_drawdown_pct * 0.05
            + (e.trade_count.min(12) as f64) * 0.08;
        let key = (conf_rank, score);
        if key.0 > best_key.0 || (key.0 == best_key.0 && key.1 > best_key.1) {
            best_key = key;
            best_idx = idx;
        }
    }
    best_idx
}

fn empty_eval(strategy: StrategyId) -> StrategyEvalResult {
    StrategyEvalResult {
        strategy,
        strategy_name: strategy.display_name().to_string(),
        confidence: ConfidenceLevel::Low,
        trade_count: 0,
        win_count: 0,
        win_rate: 0.0,
        avg_win_pct: 0.0,
        avg_loss_pct: 0.0,
        profit_factor: 0.0,
        expectancy_pct: 0.0,
        total_return_pct: 0.0,
        max_drawdown_pct: 0.0,
        avg_holding_days: 0.0,
        oos_trade_count: 0,
        oos_win_rate: 0.0,
        oos_expectancy_pct: 0.0,
        oos_total_return_pct: 0.0,
        trades: vec![],
        active_open_trade: None,
    }
}

#[inline]
pub fn round2(v: f64) -> f64 {
    if v.is_finite() {
        (v * 100.0).round() / 100.0
    } else {
        0.0
    }
}

#[inline]
pub fn round4(v: f64) -> f64 {
    if v.is_finite() {
        (v * 10000.0).round() / 10000.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::regime::compute_benchmark_regimes;

    fn make_trending_pullback_series() -> (Vec<KLineData>, Vec<KLineData>) {
        // 构造 320 根温和上行并带周期性缩量回踩的模拟日 K
        let mut stock = Vec::with_capacity(320);
        let mut bench = Vec::with_capacity(320);
        let mut price = 10.0f64;
        for i in 0..320 {
            let phase = i % 22;
            let (ret, vol) = match phase {
                0..=11 => (0.008, 130_000u64), // 温和上涨
                12..=15 => (-0.014, 72_000u64), // 缩量回踩
                16 => (0.012, 85_000u64),       // 缩量企稳反弹
                _ => (0.006, 115_000u64),
            };
            let prev = price;
            price = (price * (1.0 + ret)).max(1.0);
            let open = if ret >= 0.0 {
                prev * 0.998
            } else {
                prev * 1.002
            };
            let high = open.max(price) * 1.008;
            let low = open.min(price) * 0.992;
            let year = 2025 + (i / 250);
            let rem = i % 250;
            let month = (rem / 21) + 1;
            let day = (rem % 21) + 1;
            let date = format!("{:04}-{:02}-{:02}", year, month.min(12), day.min(28));
            stock.push(KLineData {
                date: date.clone(),
                open,
                high,
                low,
                close: price,
                volume: vol,
                turnover: price * vol as f64,
            });
            let b_close = 3000.0 + i as f64 * 2.0;
            bench.push(KLineData {
                date,
                open: b_close - 2.0,
                high: b_close + 5.0,
                low: b_close - 5.0,
                close: b_close,
                volume: 5_000_000,
                turnover: b_close * 5_000_000.0,
            });
        }
        (stock, bench)
    }

    #[test]
    fn enforces_t_plus_1_and_applies_costs() {
        let (stock, bench) = make_trending_pullback_series();
        let ind = IndicatorSeries::compute(&stock);
        let regimes = compute_benchmark_regimes(&bench);
        let res = backtest_strategy("sh600519", &stock, &ind, &regimes, StrategyId::TrendPullback);
        assert!(res.trade_count > 0, "周期性顺势回踩序列应能触发交易");
        for t in &res.trades {
            assert!(t.holding_days >= 1, "严格满足 A 股 T+1 持仓至少 1 日");
            let gross_pct = ((t.exit_price - t.entry_price) / t.entry_price) * 100.0;
            assert!(
                (t.return_pct - (gross_pct - ROUND_TRIP_COST_RATE * 100.0)).abs() <= 0.02,
                "应扣除双边佣金、印花税与滑点"
            );
        }
    }

    #[test]
    fn insufficient_bars_returns_low_confidence() {
        let (stock, bench) = make_trending_pullback_series();
        let short = &stock[..80];
        let ind = IndicatorSeries::compute(short);
        let regimes = compute_benchmark_regimes(&bench[..80]);
        let res = backtest_strategy("sh600519", short, &ind, &regimes, StrategyId::TrendPullback);
        assert_eq!(res.confidence, ConfidenceLevel::Low);
        assert_eq!(res.trade_count, 0);
    }

    #[test]
    fn walk_forward_downgrades_when_oos_fails() {
        // 样本内高胜率但样本外失效，不得给 High 置信度
        let conf = classify_confidence(10, 70.0, 2.0, 3.0, 3, 33.3, -1.5);
        assert_ne!(conf, ConfidenceLevel::High);
        assert_eq!(conf, ConfidenceLevel::Low);

        // 样本内外都稳健时才给 High
        let high = classify_confidence(8, 65.0, 1.8, 2.2, 3, 66.7, 1.8);
        assert_eq!(high, ConfidenceLevel::High);
    }
}
