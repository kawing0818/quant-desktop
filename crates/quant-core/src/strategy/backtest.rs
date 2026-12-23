use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::KLineData;
use super::indicators::IndicatorSeries;
use super::regime::{day_key, MarketRegime};
use super::strength::{StrengthPoint, StrengthSeries};
use super::templates::{
    diagnose_stage, evaluate_entry_point, evaluate_exit_point, is_limit_down_locked,
    DeepPullbackState, EvalPoint, ExitReason, OpenTradeState, StageDiagnosis, StockStage,
    StrategyId,
};
use super::universe::{is_cn_etf, round_trip_cost_rate_for, STOCK_ROUND_TRIP_COST_RATE};

/// A 股个股双边综合交易成本（0.30%，ETF 使用 `universe::ETF_ROUND_TRIP_COST_RATE = 0.15%`）。
pub const ROUND_TRIP_COST_RATE: f64 = STOCK_ROUND_TRIP_COST_RATE;

/// 最少需要的日 K 根数（含指标与相对强度预热）才能开展回测。
pub const MIN_BARS_FOR_BACKTEST: usize = 140;

/// 完整 2.5 年回测评估窗口（交易日数）。
pub const EVAL_WINDOW_DAYS: usize = 625;

/// 历史遗留 1 年窗口常量（保留兼容引用）。
pub const ONE_YEAR_EVAL_DAYS: usize = 242;

/// 经验贝叶斯胜率收缩先验（向 45% 先验收缩，等效样本量 6 笔）。
pub const PRIOR_WIN_RATE: f64 = 0.45;
pub const PRIOR_STRENGTH: f64 = 6.0;

/// 策略画像置信度等级（经 65%/35% Walk-Forward 样本外验证与经验贝叶斯收缩）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceLevel {
    /// 未达置信门槛或样本外失效：不强推买点
    Low,
    /// 中等置信度：收缩胜率/期望收益达标，样本数适中
    Medium,
    /// 高置信度：全样本与样本外均表现稳健
    High,
}

/// Legacy preference enum kept purely for backward-compatible wire deserialization.
/// Unified strategy mode ignores preference switching and always evaluates `TrendPullback`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyPreference {
    #[default]
    Balanced,
}

impl<'de> Deserialize<'de> for StrategyPreference {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let _raw = Option::<String>::deserialize(deserializer)?;
        Ok(StrategyPreference::Balanced)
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

/// 单只标的在统一策略下的 2.5 年回测与 Walk-Forward 评估结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrategyEvalResult {
    pub strategy: StrategyId,
    pub strategy_name: String,
    pub confidence: ConfidenceLevel,
    pub trade_count: usize,
    pub win_count: usize,
    pub win_rate: f64,
    #[serde(default)]
    pub shrunk_win_rate: f64,
    pub avg_win_pct: f64,
    pub avg_loss_pct: f64,
    pub profit_factor: f64,
    pub expectancy_pct: f64,
    #[serde(default)]
    pub adj_expectancy_pct: f64,
    pub total_return_pct: f64,
    pub max_drawdown_pct: f64,
    pub avg_holding_days: f64,
    #[serde(default)]
    pub eval_days: usize,
    pub oos_trade_count: usize,
    pub oos_win_rate: f64,
    pub oos_expectancy_pct: f64,
    pub oos_total_return_pct: f64,
    pub trades: Vec<TradeRecord>,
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
    #[serde(default)]
    pub unrealized_pnl_pct: f64,
    #[serde(default)]
    pub is_oos: bool,
    #[serde(default)]
    pub armed_ma10: bool,
    #[serde(default)]
    pub ma10_warn: bool,
    #[serde(default)]
    pub partial_tp_done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_tp_price: Option<f64>,
}

/// 严格无未来函数的「当前趋势段、回调分期与 N 字止损」诊断摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendContextSummary {
    pub in_uptrend: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trend_start_date: Option<String>,
    pub trend_days: usize,
    pub trend_return_pct: f64,
    pub weekly_bullish: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validated_ma: Option<String>,
    pub ma_above_pct: u8,
    pub ma_bounce_count: usize,
    pub trend_regime_trade_count: usize,
    pub trend_regime_return_pct: f64,
    // ── Unified 「趋势分时回调」 stage fields ──
    #[serde(default)]
    pub stage: StockStage,
    #[serde(default)]
    pub daily_bullish: bool,
    #[serde(default)]
    pub pullback_days: u16,
    #[serde(default)]
    pub pullback_depth_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_ma_period: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_ma_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n_stop_price: Option<f64>,
    #[serde(default)]
    pub b_wave_ready: bool,
    #[serde(default)]
    pub stage_note: String,
}

#[inline]
pub fn shrink_win_rate(win_count: usize, trade_count: usize) -> f64 {
    if trade_count == 0 {
        return 0.0;
    }
    ((win_count as f64 + PRIOR_STRENGTH * PRIOR_WIN_RATE) / (trade_count as f64 + PRIOR_STRENGTH))
        * 100.0
}

#[inline]
pub fn adjust_expectancy(expectancy_pct: f64, trade_count: usize) -> f64 {
    if trade_count == 0 {
        return 0.0;
    }
    expectancy_pct * (trade_count as f64 / (trade_count as f64 + 5.0))
}

pub(crate) fn compute_regime_slice(
    bars: &[KLineData],
    regime_by_day: &HashMap<String, MarketRegime>,
) -> Vec<MarketRegime> {
    bars.iter()
        .map(|b| {
            regime_by_day
                .get(day_key(&b.date))
                .copied()
                .unwrap_or(MarketRegime::Neutral)
        })
        .collect()
}

/// Run the causal `DeepPullbackState` over `bars[0..bars.len()]` returning state at the last bar.
pub(crate) fn replay_deep_pullback_state(
    bars: &[KLineData],
    ind: &IndicatorSeries,
) -> DeepPullbackState {
    let mut deep = DeepPullbackState::default();
    for i in 0..bars.len() {
        deep.step(
            ind.pullback_days[i],
            ind.pullback_depth_pct[i],
            bars[i].close,
            bars[i].high,
            bars[i].low,
            ind.ma5[i],
        );
    }
    deep
}

/// 针对单只标的运行近 2.5 年严格 T+1 + 65%/35% Walk-Forward 统一策略回测。
pub fn backtest_strategy(
    code: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    regime_by_day: &HashMap<String, MarketRegime>,
    strategy: StrategyId,
) -> StrategyEvalResult {
    if bars.len() < MIN_BARS_FOR_BACKTEST {
        return empty_eval(strategy, 0);
    }
    let regimes = compute_regime_slice(bars, regime_by_day);
    let strength = StrengthSeries::empty(bars.len());
    backtest_strategy_with_context(code, "CN", bars, ind, &regimes, &strength, strategy)
}

pub(crate) fn backtest_strategy_with_context(
    code: &str,
    market: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    regimes: &[MarketRegime],
    strength: &StrengthSeries,
    strategy: StrategyId,
) -> StrategyEvalResult {
    let n = bars.len();
    if n < MIN_BARS_FOR_BACKTEST {
        return empty_eval(strategy, 0);
    }

    let min_start = 65usize;
    let eval_start = n.saturating_sub(EVAL_WINDOW_DAYS).max(min_start);
    let eval_len = n.saturating_sub(eval_start);
    if eval_len < 40 {
        return empty_eval(strategy, eval_len);
    }
    let oos_start = eval_start + (eval_len * 65) / 100;
    let is_etf = is_cn_etf(code, market);
    let cost_rate = round_trip_cost_rate_for(code, market);

    let mut deep = DeepPullbackState::default();
    // Warm up deep-pullback state strictly before eval_start
    for i in 0..eval_start {
        deep.step(
            ind.pullback_days[i],
            ind.pullback_depth_pct[i],
            bars[i].close,
            bars[i].high,
            bars[i].low,
            ind.ma5[i],
        );
    }

    let mut trades: Vec<TradeRecord> = Vec::new();
    let mut pending_stop = false;
    let mut open_trade: Option<(OpenTradeState, String, String, bool)> = None;

    for i in eval_start..n {
        deep.step(
            ind.pullback_days[i],
            ind.pullback_depth_pct[i],
            bars[i].close,
            bars[i].high,
            bars[i].low,
            ind.ma5[i],
        );
        let day = day_key(&bars[i].date);
        let regime = regimes.get(i).copied().unwrap_or(MarketRegime::Neutral);
        let sp: StrengthPoint = strength.point(i);
        let pt = EvalPoint::from_series(bars, ind, i, sp, is_etf, None);

        if let Some((mut trade, entry_date, entry_reason, is_oos)) = open_trade.take() {
            if bars[i].high > trade.peak_high {
                trade.peak_high = bars[i].high;
            }
            if bars[i].close > trade.peak_close {
                trade.peak_close = bars[i].close;
            }
            let held = i.saturating_sub(trade.entry_index);
            trade.armed_ma10 |=
                super::templates::arm_ma10(held, trade.entry_price, trade.peak_close, pt.close, pt.ma10);

            let can_act = held > 0 && !is_limit_down_locked(code, bars, i);
            if held > 0
                && !can_act
                && (pt.low <= trade.stop_loss
                    || (trade.partial_tp_done && pt.close < trade.entry_price * 0.985))
            {
                pending_stop = true;
            }
            let stopped_first = pending_stop || pt.low <= trade.stop_loss;
            if can_act && !stopped_first && !trade.partial_tp_done && pt.close >= trade.target_price
            {
                let tp_ret =
                    ((pt.close - trade.entry_price) / trade.entry_price - cost_rate) * 100.0;
                trade.partial_tp_done = true;
                trade.partial_tp_price = Some(pt.close);
                trade.partial_tp_ret_pct = Some(tp_ret);
            }

            let exit = if can_act && pending_stop {
                pending_stop = false;
                Some(super::templates::ExitDecision {
                    price: pt.open,
                    reason: ExitReason::StopLoss,
                    note: "止损遇一字跌停，顺延至首个可交易日开盘".to_string(),
                })
            } else if can_act {
                evaluate_exit_point(strategy, &pt, held, &trade, None)
            } else {
                None
            };

            if let Some(decision) = exit {
                let final_ret_pct =
                    ((decision.price - trade.entry_price) / trade.entry_price - cost_rate) * 100.0;
                let (return_pct, exit_reason, exit_note) = if let (Some(tp_px), Some(tp_ret)) =
                    (trade.partial_tp_price, trade.partial_tp_ret_pct)
                {
                    let blended = 0.40 * tp_ret + 0.60 * final_ret_pct;
                    let reason = if decision.reason == ExitReason::StopLoss && blended > 0.0 {
                        ExitReason::TakeProfit
                    } else {
                        decision.reason
                    };
                    let note = format!(
                        "先止盈40%@{:.2}，余仓{}（综合{:+.1}%）", tp_px, decision.note, blended
                    );
                    (blended, reason, note)
                } else {
                    (final_ret_pct, decision.reason, decision.note)
                };
                trades.push(TradeRecord {
                    strategy,
                    entry_date,
                    entry_price: trade.entry_price,
                    exit_date: day.to_string(),
                    exit_price: decision.price,
                    holding_days: held,
                    return_pct: round2(return_pct),
                    exit_reason,
                    entry_reason,
                    exit_note,
                    is_oos,
                });
            } else {
                trade.ma10_warn = trade.armed_ma10 && pt.ma10.is_some_and(|m10| pt.close < m10);
                open_trade = Some((trade, entry_date, entry_reason, is_oos));
            }
            continue;
        }

        if let Some(eval) = evaluate_entry_point(strategy, code, &pt, i, regime, deep, None) {
            if eval.triggered {
                let atr_floor = if is_etf { 0.005 } else { 0.010 };
                let entry_atr = ind.atr14[i]
                    .unwrap_or(bars[i].close * 0.02)
                    .max(bars[i].close * atr_floor);
                let state = OpenTradeState {
                    entry_index: i,
                    entry_price: bars[i].close,
                    stop_loss: eval.stop_loss,
                    target_price: eval.target_price,
                    breakout_level: None,
                    peak_high: bars[i].high,
                    peak_close: bars[i].close,
                    entry_atr,
                    armed_ma10: false,
                    ma10_warn: false,
                    partial_tp_done: false,
                    partial_tp_price: None,
                    partial_tp_ret_pct: None,
                };
                // A filled B-wave setup cannot be reused for the next entry.
                if deep.b_wave_ready {
                    deep.reset();
                }
                open_trade = Some((state, day.to_string(), eval.reason, i >= oos_start));
            }
        }
    }

    let last_close = bars.last().map(|b| b.close).unwrap_or(0.0);
    let active_open_trade = open_trade.map(|(t, entry_date, _, is_oos)| {
        let cur_leg = if t.entry_price > 0.0 && last_close > 0.0 {
            (((last_close - t.entry_price) / t.entry_price) - cost_rate) * 100.0
        } else {
            0.0
        };
        let unrealized_pnl_pct = if let Some(tp_ret) = t.partial_tp_ret_pct {
            round2(0.40 * tp_ret + 0.60 * cur_leg)
        } else {
            round2(cur_leg)
        };
        ActiveOpenTradeSnapshot {
            strategy,
            entry_date,
            entry_price: round4(t.entry_price),
            stop_loss: round4(if t.partial_tp_done {
                t.stop_loss.max(t.entry_price * 0.985)
            } else {
                t.stop_loss
            }),
            target_price: round4(t.target_price),
            breakout_level: t.breakout_level.map(round4),
            peak_high: round4(t.peak_high),
            entry_atr: round4(t.entry_atr),
            holding_days: n.saturating_sub(1).saturating_sub(t.entry_index),
            unrealized_pnl_pct,
            is_oos,
            armed_ma10: t.armed_ma10,
            ma10_warn: t.ma10_warn,
            partial_tp_done: t.partial_tp_done,
            partial_tp_price: t.partial_tp_price.map(round4),
        }
    });

    summarize_trades(strategy, trades, active_open_trade, eval_len)
}

struct TradeStats {
    trade_count: usize,
    win_count: usize,
    win_rate: f64,
    shrunk_win_rate: f64,
    avg_win_pct: f64,
    avg_loss_pct: f64,
    profit_factor: f64,
    expectancy_pct: f64,
    adj_expectancy_pct: f64,
    total_return_pct: f64,
    max_dd: f64,
    avg_holding_days: f64,
    oos_count: usize,
    oos_win_rate: f64,
    oos_expectancy_pct: f64,
    oos_total_return_pct: f64,
    sum_win: f64,
    sum_loss: f64,
    oos_sum_ret: f64,
}

#[inline]
fn pct_ratio(part: usize, total: usize) -> f64 {
    if total > 0 {
        (part as f64 / total as f64) * 100.0
    } else {
        0.0
    }
}

impl TradeStats {
    #[allow(clippy::too_many_arguments)]
    fn from_totals(
        trade_count: usize,
        win_count: usize,
        sum_win: f64,
        sum_loss: f64,
        sum_ret: f64,
        sum_days: usize,
        equity: f64,
        max_dd: f64,
        oos_count: usize,
        oos_wins: usize,
        oos_sum_ret: f64,
        oos_eq: f64,
    ) -> Self {
        let loss_count = trade_count.saturating_sub(win_count);
        let expectancy_pct = if trade_count > 0 {
            sum_ret / trade_count as f64
        } else {
            0.0
        };
        Self {
            trade_count,
            win_count,
            win_rate: pct_ratio(win_count, trade_count),
            shrunk_win_rate: shrink_win_rate(win_count, trade_count),
            avg_win_pct: if win_count > 0 {
                sum_win / win_count as f64
            } else {
                0.0
            },
            avg_loss_pct: if loss_count > 0 {
                sum_loss / loss_count as f64
            } else {
                0.0
            },
            profit_factor: calc_profit_factor(sum_win, sum_loss),
            expectancy_pct,
            adj_expectancy_pct: adjust_expectancy(expectancy_pct, trade_count),
            total_return_pct: (equity - 1.0) * 100.0,
            max_dd,
            avg_holding_days: if trade_count > 0 {
                sum_days as f64 / trade_count as f64
            } else {
                0.0
            },
            oos_count,
            oos_win_rate: pct_ratio(oos_wins, oos_count),
            oos_expectancy_pct: if oos_count > 0 {
                oos_sum_ret / oos_count as f64
            } else {
                0.0
            },
            oos_total_return_pct: (oos_eq - 1.0) * 100.0,
            sum_win,
            sum_loss,
            oos_sum_ret,
        }
    }
}

#[inline]
fn calc_profit_factor(sum_win: f64, sum_loss: f64) -> f64 {
    if sum_loss > 1e-6 {
        (sum_win / sum_loss).min(99.9)
    } else if sum_win > 0.0 {
        9.99
    } else {
        0.0
    }
}

#[inline]
fn is_qualifying_oos_open_winner(op: &ActiveOpenTradeSnapshot) -> bool {
    op.is_oos && op.holding_days >= 5 && op.unrealized_pnl_pct >= 5.0
}

fn summarize_trades(
    strategy: StrategyId,
    trades: Vec<TradeRecord>,
    active_open_trade: Option<ActiveOpenTradeSnapshot>,
    eval_days: usize,
) -> StrategyEvalResult {
    if trades.is_empty() {
        let mut res = empty_eval(strategy, eval_days);
        res.active_open_trade = active_open_trade;
        return res;
    }

    let (mut win_count, mut sum_days, mut oos_count, mut oos_wins) = (0usize, 0usize, 0usize, 0usize);
    let (mut sum_win, mut sum_loss, mut sum_ret, mut equity, mut peak_eq, mut max_dd) =
        (0.0f64, 0.0f64, 0.0f64, 1.0f64, 1.0f64, 0.0f64);
    let (mut oos_sum_ret, mut oos_eq) = (0.0f64, 1.0f64);

    for t in &trades {
        sum_ret += t.return_pct;
        sum_days += t.holding_days;
        if t.return_pct > 0.0 {
            win_count += 1;
            sum_win += t.return_pct;
        } else {
            sum_loss += t.return_pct.abs();
        }
        equity *= 1.0 + t.return_pct / 100.0;
        peak_eq = peak_eq.max(equity);
        max_dd = max_dd.max(((peak_eq - equity) / peak_eq) * 100.0);
        if t.is_oos {
            oos_count += 1;
            oos_sum_ret += t.return_pct;
            oos_eq *= 1.0 + t.return_pct / 100.0;
            if t.return_pct > 0.0 {
                oos_wins += 1;
            }
        }
    }

    let stats = TradeStats::from_totals(
        trades.len(),
        win_count,
        sum_win,
        sum_loss,
        sum_ret,
        sum_days,
        equity,
        max_dd,
        oos_count,
        oos_wins,
        oos_sum_ret,
        oos_eq,
    );

    let confidence = classify_confidence(&stats, active_open_trade.as_ref());

    StrategyEvalResult {
        strategy,
        strategy_name: strategy.display_name().to_string(),
        confidence,
        trade_count: stats.trade_count,
        win_count: stats.win_count,
        win_rate: round2(stats.win_rate),
        shrunk_win_rate: round2(stats.shrunk_win_rate),
        avg_win_pct: round2(stats.avg_win_pct),
        avg_loss_pct: round2(stats.avg_loss_pct),
        profit_factor: round2(stats.profit_factor),
        expectancy_pct: round2(stats.expectancy_pct),
        adj_expectancy_pct: round2(stats.adj_expectancy_pct),
        total_return_pct: round2(stats.total_return_pct),
        max_drawdown_pct: round2(stats.max_dd),
        avg_holding_days: round2(stats.avg_holding_days),
        eval_days,
        oos_trade_count: stats.oos_count,
        oos_win_rate: round2(stats.oos_win_rate),
        oos_expectancy_pct: round2(stats.oos_expectancy_pct),
        oos_total_return_pct: round2(stats.oos_total_return_pct),
        trades,
        active_open_trade,
    }
}

fn classify_confidence(
    stats: &TradeStats,
    active_open_trade: Option<&ActiveOpenTradeSnapshot>,
) -> ConfidenceLevel {
    if stats.trade_count >= 10
        && stats.oos_count >= 3
        && stats.shrunk_win_rate >= 55.0
        && stats.profit_factor >= 1.35
        && stats.expectancy_pct > 0.3
        && stats.oos_win_rate >= 48.0
        && stats.oos_expectancy_pct > 0.0
    {
        return ConfidenceLevel::High;
    }

    let open_winner = active_open_trade.filter(|op| is_qualifying_oos_open_winner(op));
    let bonus = open_winner.map(|o| o.unrealized_pnl_pct).unwrap_or(0.0);
    let eff_count = stats.trade_count + usize::from(open_winner.is_some());
    let eff_wins = stats.win_count + usize::from(open_winner.is_some());
    let eff_sum_win = stats.sum_win + bonus;
    let eff_sum_ret = (stats.sum_win - stats.sum_loss) + bonus;
    let eff_win_rate = pct_ratio(eff_wins, eff_count);
    let eff_avg_win = if eff_wins > 0 {
        eff_sum_win / eff_wins as f64
    } else {
        stats.avg_win_pct
    };
    let eff_payoff = if stats.avg_loss_pct > 1e-6 {
        eff_avg_win / stats.avg_loss_pct
    } else if eff_avg_win > 0.0 {
        4.0
    } else {
        0.0
    };
    let eff_pf = calc_profit_factor(eff_sum_win, stats.sum_loss);
    let eff_exp = if eff_count > 0 {
        eff_sum_ret / eff_count as f64
    } else {
        0.0
    };
    let eff_oos_count = stats.oos_count + usize::from(open_winner.is_some());
    let eff_oos_exp = if eff_oos_count > 0 {
        (stats.oos_sum_ret + bonus) / eff_oos_count as f64
    } else {
        0.0
    };

    if stats.oos_count >= 1
        && eff_count >= 5
        && eff_oos_count >= 2
        && eff_win_rate >= 35.0
        && eff_payoff >= 2.0
        && eff_pf >= 1.7
        && eff_exp >= 1.5
        && eff_oos_exp > 0.0
    {
        return ConfidenceLevel::High;
    }
    if eff_count >= 3
        && eff_win_rate >= 28.0
        && eff_pf >= 1.25
        && eff_exp >= 0.5
        && (eff_oos_count == 0 || eff_oos_exp >= 0.0)
    {
        return ConfidenceLevel::Medium;
    }
    if stats.trade_count >= 6
        && stats.shrunk_win_rate >= 50.0
        && stats.expectancy_pct > 0.0
        && (stats.oos_count == 0 || stats.oos_expectancy_pct >= -0.3)
    {
        return ConfidenceLevel::Medium;
    }
    ConfidenceLevel::Low
}

/// Always selects the single unified strategy (index 0).
pub fn select_best_strategy_for(_evals: &[StrategyEvalResult], _pref: StrategyPreference) -> usize {
    0
}

pub fn select_best_strategy(_evals: &[StrategyEvalResult]) -> usize {
    0
}

/// Strictly causal trend + pullback staging summary for the latest daily bar.
pub fn compute_trend_summary(
    bars: &[KLineData],
    ind: &IndicatorSeries,
    best_eval: &StrategyEvalResult,
) -> Option<TrendContextSummary> {
    let n = bars.len();
    if n < 65 {
        return None;
    }
    let last = n - 1;
    let last_close = bars[last].close;
    if !last_close.is_finite() || last_close <= 0.0 {
        return None;
    }

    let mut start_idx = last;
    let mut steps = 0usize;
    while start_idx > 60 {
        let ok = match (ind.ma20[start_idx], ind.ma60[start_idx]) {
            (Some(m20), Some(m60)) => m20 >= m60 * 0.99 && bars[start_idx].close >= m60 * 0.97,
            _ => false,
        };
        if !ok {
            break;
        }
        steps += 1;
        start_idx -= 1;
    }
    let in_uptrend = steps >= 5;
    let (trend_start_date, trend_days, trend_return_pct) = if in_uptrend {
        let first_in_trend = (start_idx + 1).min(last);
        let base_close = bars[first_in_trend].close;
        let ret = if base_close > 0.0 {
            round2(((last_close - base_close) / base_close) * 100.0)
        } else {
            0.0
        };
        (
            Some(day_key(&bars[first_in_trend].date).to_string()),
            steps,
            ret,
        )
    } else {
        (None, 0, 0.0)
    };

    let lookback = 45usize.min(last.saturating_sub(10));
    let mut best_ma: Option<(f64, &'static str, u8, usize)> = None;
    if lookback >= 20 {
        let candidates: [(&'static str, &[Option<f64>]); 3] = [
            ("MA10", &ind.ma10),
            ("MA20", &ind.ma20),
            ("MA30", &ind.ma30),
        ];
        if let Some(m60_last) = ind.ma60[last] {
            for (label, series) in candidates {
                let (Some(ma_cur), Some(ma_prev10)) =
                    (series[last], series[last.saturating_sub(10)])
                else {
                    continue;
                };
                if ma_cur <= ma_prev10 || ma_cur < m60_last * 0.995 {
                    continue;
                }
                let mut above = 0usize;
                let mut bounces = 0usize;
                let mut last_bounce: Option<usize> = None;
                let win_start = last + 1 - lookback;
                for k in win_start..=last {
                    let Some(mk) = series[k] else { continue };
                    if bars[k].close >= mk * 0.985 {
                        above += 1;
                    }
                    let spaced = last_bounce.map(|lb| k >= lb + 4).unwrap_or(true);
                    if spaced && bars[k].low <= mk * 1.02 && bars[k].close >= mk * 0.985 {
                        if k + 2 <= last {
                            if let Some(mk2) = series[k + 2] {
                                if bars[k + 2].close >= mk2 * 0.99 {
                                    bounces += 1;
                                    last_bounce = Some(k);
                                }
                            }
                        }
                    }
                }
                let ratio = above as f64 / lookback as f64;
                if ratio >= 0.72 && bounces >= 1 {
                    let score = ratio * 60.0 + (bounces.min(4) as f64) * 10.0;
                    let pct = (ratio * 100.0).round().clamp(0.0, 100.0) as u8;
                    if best_ma.map(|b| score > b.0).unwrap_or(true) {
                        best_ma = Some((score, label, pct, bounces));
                    }
                }
            }
        }
    }
    let (validated_ma, ma_above_pct, ma_bounce_count) = match best_ma {
        Some((_, lbl, pct, b)) => (Some(lbl.to_string()), pct, b),
        None => (None, 0, 0),
    };

    let mut tr_count = 0usize;
    let mut tr_eq = 1.0f64;
    if let Some(ref start_day) = trend_start_date {
        for t in &best_eval.trades {
            if day_key(&t.entry_date) >= start_day.as_str() {
                tr_count += 1;
                tr_eq *= 1.0 + t.return_pct / 100.0;
            }
        }
        if let Some(ref op) = best_eval.active_open_trade {
            if day_key(&op.entry_date) >= start_day.as_str() {
                tr_count += 1;
                tr_eq *= 1.0 + op.unrealized_pnl_pct / 100.0;
            }
        }
    }
    let trend_regime_return_pct = if tr_count > 0 {
        round2((tr_eq - 1.0) * 100.0)
    } else {
        0.0
    };

    let deep = replay_deep_pullback_state(bars, ind);
    let last_pt = EvalPoint::from_series(bars, ind, last, StrengthPoint::default(), false, None);
    let diag: StageDiagnosis = diagnose_stage(&last_pt, deep);

    Some(TrendContextSummary {
        in_uptrend,
        trend_start_date,
        trend_days,
        trend_return_pct,
        weekly_bullish: diag.weekly_bullish,
        validated_ma,
        ma_above_pct,
        ma_bounce_count,
        trend_regime_trade_count: tr_count,
        trend_regime_return_pct,
        stage: diag.stage,
        daily_bullish: diag.daily_bullish,
        pullback_days: diag.pullback_days,
        pullback_depth_pct: diag.pullback_depth_pct,
        support_ma_period: diag.support_ma_period,
        support_ma_price: diag.support_ma_price,
        n_stop_price: diag.n_stop_price,
        b_wave_ready: diag.b_wave_ready,
        stage_note: diag.stage_note,
    })
}

fn empty_eval(strategy: StrategyId, eval_days: usize) -> StrategyEvalResult {
    StrategyEvalResult {
        strategy,
        strategy_name: strategy.display_name().to_string(),
        confidence: ConfidenceLevel::Low,
        trade_count: 0,
        win_count: 0,
        win_rate: 0.0,
        shrunk_win_rate: 0.0,
        avg_win_pct: 0.0,
        avg_loss_pct: 0.0,
        profit_factor: 0.0,
        expectancy_pct: 0.0,
        adj_expectancy_pct: 0.0,
        total_return_pct: 0.0,
        max_drawdown_pct: 0.0,
        avg_holding_days: 0.0,
        eval_days,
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
    use crate::strategy::universe::ETF_ROUND_TRIP_COST_RATE;

    fn make_trending_pullback_series(count: usize) -> (Vec<KLineData>, Vec<KLineData>) {
        let mut stock = Vec::with_capacity(count);
        let mut bench = Vec::with_capacity(count);
        let mut price = 10.0f64;
        for i in 0..count {
            let phase = i % 24;
            let (ret, vol) = match phase {
                0..=11 => (0.009, 130_000u64),
                12..=17 => (-0.014, 72_000u64),
                18 => (0.020, 95_000u64),
                _ => (0.007, 115_000u64),
            };
            let prev = price;
            price = (price * (1.0 + ret)).max(1.0);
            let open = if ret >= 0.0 {
                prev * 0.996
            } else {
                prev * 1.003
            };
            let high = open.max(price) * 1.006;
            let low = open.min(price) * 0.994;
            let year = 2024 + (i / 250);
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
    fn enforces_t_plus_1_and_applies_stock_vs_etf_costs() {
        let (stock, bench) = make_trending_pullback_series(700);
        let ind = IndicatorSeries::compute(&stock);
        let regimes = compute_benchmark_regimes(&bench);

        let stock_res = backtest_strategy("sh600519", &stock, &ind, &regimes, StrategyId::TrendPullback);
        assert_eq!(stock_res.eval_days, EVAL_WINDOW_DAYS);
        assert!(!stock_res.trades.is_empty(), "周期性趋势回踩序列应能触发统一策略交易");
        for t in &stock_res.trades {
            assert!(t.holding_days >= 1, "严格满足 A 股 T+1 持仓至少 1 日");
            if t.exit_note.contains("先止盈40%") {
                assert!(
                    t.return_pct.is_finite(),
                    "分批止盈综合收益应扣除个股 0.30% 双边成本"
                );
                continue;
            }
            let gross_pct = ((t.exit_price - t.entry_price) / t.entry_price) * 100.0;
            assert!(
                (t.return_pct - (gross_pct - ROUND_TRIP_COST_RATE * 100.0)).abs() <= 0.02,
                "个股应扣除 0.30% 双边成本"
            );
        }

        let etf_res = backtest_strategy("sh510300", &stock, &ind, &regimes, StrategyId::TrendPullback);
        assert!(!etf_res.trades.is_empty(), "ETF 回测应能触发统一策略交易");
        for t in &etf_res.trades {
            if t.exit_note.contains("先止盈40%") {
                assert!(
                    t.return_pct.is_finite(),
                    "分批止盈综合收益应扣除 ETF 0.15% 双边成本"
                );
                continue;
            }
            let gross_pct = ((t.exit_price - t.entry_price) / t.entry_price) * 100.0;
            assert!(
                (t.return_pct - (gross_pct - ETF_ROUND_TRIP_COST_RATE * 100.0)).abs() <= 0.02,
                "ETF 应扣除 0.15% 双边成本"
            );
        }
    }

    #[test]
    fn empirical_bayes_shrinks_small_sample_win_rate() {
        let shrunk = shrink_win_rate(3, 3);
        assert!(shrunk < 64.0 && shrunk > 63.0, "got {}", shrunk);
        assert_eq!(shrink_win_rate(0, 0), 0.0);

        let adj = adjust_expectancy(10.0, 3);
        assert!((adj - 3.75).abs() < 1e-9);
    }

    #[test]
    fn insufficient_bars_returns_low_confidence() {
        let (stock, bench) = make_trending_pullback_series(130);
        let ind = IndicatorSeries::compute(&stock);
        let regimes = compute_benchmark_regimes(&bench);
        let res = backtest_strategy("sh600519", &stock, &ind, &regimes, StrategyId::TrendPullback);
        assert_eq!(res.confidence, ConfidenceLevel::Low);
        assert_eq!(res.trade_count, 0);
    }

    #[test]
    fn walk_forward_downgrades_when_oos_fails_and_rejects_open_only_high() {
        let mk_stats = |trade_count, win_count, sum_win, sum_loss, oos_count, oos_wins, oos_sum_ret| {
            TradeStats::from_totals(
                trade_count,
                win_count,
                sum_win,
                sum_loss,
                sum_win - sum_loss,
                trade_count * 5,
                1.0,
                5.0,
                oos_count,
                oos_wins,
                oos_sum_ret,
                1.0,
            )
        };

        let fail_stats = mk_stats(12, 9, 48.0, 18.0, 4, 1, -4.5);
        assert_eq!(classify_confidence(&fail_stats, None), ConfidenceLevel::Low);

        let pass_stats = mk_stats(12, 9, 48.0, 18.0, 4, 3, 6.4);
        assert_eq!(classify_confidence(&pass_stats, None), ConfidenceLevel::High);

        let open = ActiveOpenTradeSnapshot {
            strategy: StrategyId::TrendPullback,
            entry_date: "2026-11-20".to_string(),
            entry_price: 10.0,
            stop_loss: 9.0,
            target_price: 12.8,
            breakout_level: None,
            peak_high: 12.0,
            entry_atr: 0.5,
            holding_days: 12,
            unrealized_pnl_pct: 18.0,
            is_oos: true,
            armed_ma10: true,
            ma10_warn: false,
            partial_tp_done: false,
            partial_tp_price: None,
        };
        let open_only_stats = mk_stats(4, 2, 36.0, 12.0, 0, 0, 0.0);
        assert_eq!(
            classify_confidence(&open_only_stats, Some(&open)),
            ConfidenceLevel::Medium
        );

        let closed_plus_open = mk_stats(4, 2, 36.0, 12.0, 1, 1, 12.0);
        assert_eq!(
            classify_confidence(&closed_plus_open, Some(&open)),
            ConfidenceLevel::High
        );
    }

    #[test]
    fn trend_summary_populates_stage_and_dual_uptrend_fields() {
        let (stock, bench) = make_trending_pullback_series(320);
        let ind = IndicatorSeries::compute(&stock);
        let regimes = compute_benchmark_regimes(&bench);
        let eval = backtest_strategy("sh600519", &stock, &ind, &regimes, StrategyId::TrendPullback);
        let summary = compute_trend_summary(&stock, &ind, &eval).expect("320 根日 K 应产出趋势摘要");
        assert!(summary.in_uptrend);
        assert!(summary.daily_bullish);
        assert!(summary.weekly_bullish);
        assert!(!summary.stage_note.is_empty());
        assert_eq!(summary.pullback_days, 0);
        assert_eq!(summary.n_stop_price, None, "a fresh high has no post-peak low");
    }

    fn push_bar(bars: &mut Vec<KLineData>, i: usize, open: f64, high: f64, low: f64, close: f64, volume: u64) {
        let year = 2024 + (i / 250);
        let rem = i % 250;
        let month = (rem / 21) + 1;
        let day = (rem % 21) + 1;
        bars.push(KLineData {
            date: format!("{:04}-{:02}-{:02}", year, month.min(12), day.min(28)),
            open,
            high,
            low,
            close,
            volume,
            turnover: close * volume as f64,
        });
    }

    fn make_v5_entry_prefix(up_bars: usize, pullback_bars: usize) -> Vec<KLineData> {
        let mut bars = Vec::new();
        let mut price = 10.0f64;
        for i in 0..up_bars {
            let prev = price;
            price *= 1.007;
            push_bar(
                &mut bars,
                i,
                prev * 0.998,
                price * 1.004,
                prev * 0.996,
                price,
                130_000,
            );
        }
        for k in 0..pullback_bars {
            let i = up_bars + k;
            let prev = price;
            price *= 0.989;
            push_bar(
                &mut bars,
                i,
                prev * 1.002,
                prev * 1.003,
                price * 0.996,
                price,
                72_000,
            );
        }
        // Bullish rebound reclaiming MA5 without chasing > +5%
        let i = up_bars + pullback_bars;
        let prev = price;
        price *= 1.028;
        push_bar(
            &mut bars,
            i,
            prev * 0.997,
            price * 1.004,
            prev * 0.994,
            price,
            95_000,
        );
        bars
    }

    #[test]
    fn fixed_entry_stop_precedes_recovery_and_gaps_fill_at_open() {
        let bars = make_v5_entry_prefix(150, 8);
        let i = bars.len();
        let cost = bars[i - 1].close;
        let ind = IndicatorSeries::compute(&bars);
        let stop = ind.n_low[i - 1].unwrap();
        let replay = |stock: &[KLineData]| {
            backtest_strategy(
                "sh600519",
                stock,
                &IndicatorSeries::compute(stock),
                &HashMap::new(),
                StrategyId::TrendPullback,
            )
        };
        let open = replay(&bars).active_open_trade.unwrap();
        assert_eq!(open.holding_days, 0);
        for (price, fill) in [(cost, stop), (stop * 0.98, stop * 0.98)] {
            let mut stock = bars.clone();
            push_bar(&mut stock, i, price, cost * 1.09, fill * 0.995, cost * 1.08, 100_000);
            let result = replay(&stock);
            let trade = result.trades.last().unwrap();
            assert_eq!(trade.exit_reason, ExitReason::StopLoss);
            assert_eq!(trade.holding_days, 1);
            assert_eq!(trade.exit_price, fill);
            assert!(!trade.exit_note.contains("先止盈"));
        }

        let mut locked = bars;
        let limit = cost * 0.9;
        push_bar(&mut locked, i, limit, limit, limit, limit, 2_000);
        assert!(replay(&locked).active_open_trade.is_some());
        push_bar(&mut locked, i + 1, limit, cost, limit, cost, 100_000);
        let result = replay(&locked);
        let trade = result.trades.last().unwrap();
        assert_eq!(trade.holding_days, 2);
        assert_eq!(trade.exit_price, limit);
        assert!(trade.exit_note.contains("一字跌停"));
    }

    #[test]
    fn partial_tp_soft_stop_keeps_rallied_then_reverted_trade_profitable() {
        let mut stock = make_v5_entry_prefix(150, 8);
        let entry_close = stock.last().unwrap().close;
        let start = stock.len();
        // Rally through TP1
        let mut price = entry_close;
        for k in 0..4 {
            let prev = price;
            price *= 1.025;
            push_bar(
                &mut stock,
                start + k,
                prev * 1.002,
                price * 1.004,
                prev * 0.998,
                price,
                120_000,
            );
        }
        // Revert to the -1.5% soft protection floor
        let revert_close = entry_close * 0.984;
        let i = stock.len();
        push_bar(
            &mut stock,
            i,
            price * 0.995,
            price * 0.996,
            revert_close * 0.998,
            revert_close,
            140_000,
        );

        let ind = IndicatorSeries::compute(&stock);
        let regimes = HashMap::new();
        let res = backtest_strategy("sh600519", &stock, &ind, &regimes, StrategyId::TrendPullback);
        let closed = res.trades.iter().find(|t| t.exit_note.contains("先止盈40%"));
        if let Some(t) = closed {
            assert!(
                t.return_pct > 0.0,
                "40% partial TP + -1.5% remainder should stay net profitable, got {}",
                t.return_pct
            );
            assert_eq!(t.exit_reason, ExitReason::TakeProfit);
            assert!(t.exit_note.contains("余仓触保护止损") || t.exit_note.contains("综合"));
        } else if let Some(op) = res.active_open_trade.as_ref() {
            assert!(
                op.partial_tp_done,
                "open trade should have booked 40% partial TP before reverting"
            );
            assert!(op.unrealized_pnl_pct > 0.0);
        } else {
            panic!(
                "expected a partial-TP trade or open snapshot, trades={:?} open={:?}",
                res.trades, res.active_open_trade
            );
        }
    }

    #[test]
    fn smart_ma10_arming_prevents_day2_premature_exit_while_n_stop_holds() {
        let mut stock = make_v5_entry_prefix(150, 8);
        let entry_idx = stock.len() - 1;
        let entry_close = stock.last().unwrap().close;
        // Day-2 mild dip: close below MA10, still above N-stop, peak_close < +2%
        let day2_close = entry_close * 0.992;
        let day2_idx = stock.len();
        push_bar(
            &mut stock,
            day2_idx,
            entry_close * 0.998,
            entry_close * 1.004,
            day2_close * 0.997,
            day2_close,
            90_000,
        );

        let ind = IndicatorSeries::compute(&stock);
        let last = stock.len() - 1;
        assert!(
            ind.n_low[last].is_some_and(|nl| day2_close > nl * 0.99),
            "Day-2 close must remain above N-stop"
        );
        let regimes = HashMap::new();
        let res = backtest_strategy("sh600519", &stock, &ind, &regimes, StrategyId::TrendPullback);
        let entered = res
            .active_open_trade
            .as_ref()
            .is_some_and(|op| op.entry_price == (entry_close * 10000.0).round() / 10000.0)
            || res.trades.iter().any(|t| (t.entry_price - entry_close).abs() < 1e-6);
        assert!(
            entered,
            "V5 fixture must open on the rebound bar {}, trades={:?} open={:?}",
            entry_idx,
            res.trades,
            res.active_open_trade
        );
        assert!(
            res.trades.iter().all(|t| t.holding_days != 1 || t.exit_reason != ExitReason::TrailingStop),
            "smart MA10 arming must not exit on Day-2 while N-stop holds: {:?}",
            res.trades
        );
        let op = res
            .active_open_trade
            .as_ref()
            .expect("Day-2 dip should keep the trade open while N-stop holds");
        assert!(!op.armed_ma10, "Day-2 without +2% peak or 3 held days must keep MA10 unarmed");
        assert_eq!(op.holding_days, 1);
    }
}
