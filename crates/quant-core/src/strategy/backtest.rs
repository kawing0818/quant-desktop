use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::domain::KLineData;
use super::indicators::IndicatorSeries;
use super::regime::{day_key, MarketRegime};
use super::templates::{
    evaluate_entry_point, evaluate_exit_point, is_limit_down_locked, EvalPoint, ExitReason,
    OpenTradeState, StrategyId,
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
    /// 按最后一根已完成日 K 计算的模拟在途净浮盈亏（%，已扣除双边 0.30% 成本）
    #[serde(default)]
    pub unrealized_pnl_pct: f64,
    /// 该笔在途交易的买入点是否落在样本外（OOS）区间
    #[serde(default)]
    pub is_oos: bool,
}

/// 严格无未来函数的「当前趋势段与有效验证均线」诊断摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendContextSummary {
    /// 当前是否处于连续多头趋势段（连续 >= 5 个交易日满足 MA20 >= MA60*0.99 且 close >= MA60*0.97）
    pub in_uptrend: bool,
    /// 当前连续趋势段起算日期（YYYY-MM-DD）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trend_start_date: Option<String>,
    /// 当前趋势段已持续交易日数
    pub trend_days: usize,
    /// 当前趋势段累计涨跌幅（%）
    pub trend_return_pct: f64,
    /// 滚动周线是否处于多头（周 MA5 > 周 MA10 且现价 >= 周 MA10）
    pub weekly_bullish: bool,
    /// 近 45 个交易日验证最有效的支撑均线（MA10 / MA20 / MA30）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validated_ma: Option<String>,
    /// 该均线近 45 日线上运行占比（0~100）
    pub ma_above_pct: u8,
    /// 该均线近 45 日有效回踩反弹验证次数（严格无未来函数）
    pub ma_bounce_count: usize,
    /// 首选策略在当前趋势段内的信号笔数（含在途波段）
    pub trend_regime_trade_count: usize,
    /// 首选策略在当前趋势段内的累计净收益（%，含在途波段）
    pub trend_regime_return_pct: f64,
}

/// Precompute a dense per-bar regime slice once per stock so all 4 strategies avoid repeated HashMap lookups.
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

/// 针对单只股票 + 单套策略运行近 1 年严格 T+1 + Walk-Forward 回测。
pub fn backtest_strategy(
    code: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    regime_by_day: &HashMap<String, MarketRegime>,
    strategy: StrategyId,
) -> StrategyEvalResult {
    if bars.len() < MIN_BARS_FOR_BACKTEST {
        return empty_eval(strategy);
    }
    let regimes = compute_regime_slice(bars, regime_by_day);
    backtest_strategy_with_regimes(code, bars, ind, &regimes, strategy)
}

pub(crate) fn backtest_strategy_with_regimes(
    code: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    regimes: &[MarketRegime],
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
    let mut open_trade: Option<(OpenTradeState, String, String, bool)> = None;

    for i in eval_start..n {
        let day = day_key(&bars[i].date);
        let regime = regimes.get(i).copied().unwrap_or(MarketRegime::Neutral);
        let pt = EvalPoint::from_series(bars, ind, i);

        if let Some((mut trade, entry_date, entry_reason, is_oos)) = open_trade.take() {
            // 更新持仓期最高价（含当日）
            if bars[i].high > trade.peak_high {
                trade.peak_high = bars[i].high;
            }
            // T+1：严格 i > entry_index 才允许卖出，且一字跌停顺延
            let exit = if i > trade.entry_index && !is_limit_down_locked(code, bars, i) {
                evaluate_exit_point(strategy, &pt, i - trade.entry_index, &trade, None)
            } else {
                None
            };

            if let Some(decision) = exit {
                let raw_ret = (bars[i].close - trade.entry_price) / trade.entry_price;
                let net_ret_pct = (raw_ret - ROUND_TRIP_COST_RATE) * 100.0;
                trades.push(TradeRecord {
                    strategy,
                    entry_date,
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
                open_trade = Some((trade, entry_date, entry_reason, is_oos));
            }
            continue;
        }

        // 空仓状态检查买点
        if let Some(eval) = evaluate_entry_point(strategy, code, &pt, i, regime, None, false) {
            if eval.triggered {
                let entry_atr = ind.atr14[i].unwrap_or(bars[i].close * 0.02);
                let breakout_level = if strategy == StrategyId::VolumeBreakout {
                    ind.prev_high20_close[i]
                } else {
                    None
                };
                let state = OpenTradeState {
                    entry_index: i,
                    entry_price: bars[i].close,
                    stop_loss: eval.stop_loss,
                    target_price: eval.target_price,
                    breakout_level,
                    peak_high: bars[i].high,
                    entry_atr,
                };
                open_trade = Some((state, day.to_string(), eval.reason, i >= oos_start));
            }
        }
    }

    let last_close = bars.last().map(|b| b.close).unwrap_or(0.0);
    let active_open_trade = open_trade.map(|(t, entry_date, _, is_oos)| {
        let unrealized_pnl_pct = if t.entry_price > 0.0 && last_close > 0.0 {
            round2((((last_close - t.entry_price) / t.entry_price) - ROUND_TRIP_COST_RATE) * 100.0)
        } else {
            0.0
        };
        ActiveOpenTradeSnapshot {
            strategy,
            entry_date,
            entry_price: round4(t.entry_price),
            stop_loss: round4(t.stop_loss),
            target_price: round4(t.target_price),
            breakout_level: t.breakout_level.map(round4),
            peak_high: round4(t.peak_high),
            entry_atr: round4(t.entry_atr),
            holding_days: n.saturating_sub(1).saturating_sub(t.entry_index),
            unrealized_pnl_pct,
            is_oos,
        }
    });

    summarize_trades(strategy, trades, active_open_trade)
}

struct TradeStats {
    trade_count: usize,
    win_count: usize,
    win_rate: f64,
    avg_win_pct: f64,
    avg_loss_pct: f64,
    profit_factor: f64,
    expectancy_pct: f64,
    total_return_pct: f64,
    max_dd: f64,
    avg_holding_days: f64,
    oos_count: usize,
    oos_win_rate: f64,
    oos_expectancy_pct: f64,
    oos_total_return_pct: f64,
    // Raw sums kept for OOS open-winner adjustment in `classify_confidence`
    sum_win: f64,
    sum_loss: f64,
    oos_sum_ret: f64,
}

#[inline]
fn pct_ratio(part: usize, total: usize) -> f64 {
    if total > 0 { (part as f64 / total as f64) * 100.0 } else { 0.0 }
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
        Self {
            trade_count,
            win_count,
            win_rate: pct_ratio(win_count, trade_count),
            avg_win_pct: if win_count > 0 { sum_win / win_count as f64 } else { 0.0 },
            avg_loss_pct: if loss_count > 0 { sum_loss / loss_count as f64 } else { 0.0 },
            profit_factor: calc_profit_factor(sum_win, sum_loss),
            expectancy_pct: if trade_count > 0 { sum_ret / trade_count as f64 } else { 0.0 },
            total_return_pct: (equity - 1.0) * 100.0,
            max_dd,
            avg_holding_days: if trade_count > 0 { sum_days as f64 / trade_count as f64 } else { 0.0 },
            oos_count,
            oos_win_rate: pct_ratio(oos_wins, oos_count),
            oos_expectancy_pct: if oos_count > 0 { oos_sum_ret / oos_count as f64 } else { 0.0 },
            oos_total_return_pct: (oos_eq - 1.0) * 100.0,
            sum_win,
            sum_loss,
            oos_sum_ret,
        }
    }
}

#[inline]
fn calc_profit_factor(sum_win: f64, sum_loss: f64) -> f64 {
    if sum_loss > 1e-6 { (sum_win / sum_loss).min(99.9) } else if sum_win > 0.0 { 9.99 } else { 0.0 }
}

#[inline]
fn is_qualifying_oos_open_winner(op: &ActiveOpenTradeSnapshot) -> bool {
    op.is_oos && op.holding_days >= 5 && op.unrealized_pnl_pct >= 5.0
}

fn summarize_trades(
    strategy: StrategyId,
    trades: Vec<TradeRecord>,
    active_open_trade: Option<ActiveOpenTradeSnapshot>,
) -> StrategyEvalResult {
    if trades.is_empty() {
        let mut res = empty_eval(strategy);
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
        trades.len(), win_count, sum_win, sum_loss, sum_ret, sum_days,
        equity, max_dd, oos_count, oos_wins, oos_sum_ret, oos_eq,
    );

    let confidence = classify_confidence(strategy, &stats, active_open_trade.as_ref());

    StrategyEvalResult {
        strategy,
        strategy_name: strategy.display_name().to_string(),
        confidence,
        trade_count: stats.trade_count,
        win_count: stats.win_count,
        win_rate: round2(stats.win_rate),
        avg_win_pct: round2(stats.avg_win_pct),
        avg_loss_pct: round2(stats.avg_loss_pct),
        profit_factor: round2(stats.profit_factor),
        expectancy_pct: round2(stats.expectancy_pct),
        total_return_pct: round2(stats.total_return_pct),
        max_drawdown_pct: round2(stats.max_dd),
        avg_holding_days: round2(stats.avg_holding_days),
        oos_trade_count: stats.oos_count,
        oos_win_rate: round2(stats.oos_win_rate),
        oos_expectancy_pct: round2(stats.oos_expectancy_pct),
        oos_total_return_pct: round2(stats.oos_total_return_pct),
        trades,
        active_open_trade,
    }
}

/// 双轨置信度评级：
/// - **高胜率短打轨**（全策略通用）：适合超跌反弹 / 顺势回踩等快进快出策略；
/// - **高盈亏比趋势波段轨**（`MaTrendSwing` / `VolumeBreakout`）：认可「胜率 35%–50% × 高盈亏比 ≥ 2.0 × 高 Profit Factor」的趋势肥尾特征；
///   对于趋势波段策略，若当前在途模拟持仓位于 OOS、已持有 ≥ 5 天且浮盈 ≥ +5%，纳入样本外有效性参考（不改动已平仓逐笔表）。
fn classify_confidence(
    strategy: StrategyId,
    stats: &TradeStats,
    active_open_trade: Option<&ActiveOpenTradeSnapshot>,
) -> ConfidenceLevel {
    let (win_rate, avg_win_pct, avg_loss_pct, profit_factor, expectancy_pct, oos_win_rate, oos_expectancy_pct) = (
        stats.win_rate,
        stats.avg_win_pct,
        stats.avg_loss_pct,
        stats.profit_factor,
        stats.expectancy_pct,
        stats.oos_win_rate,
        stats.oos_expectancy_pct,
    );

    // 轨道 1：高胜率短打标准
    let oos_strong = stats.oos_count >= 2 && oos_win_rate >= 50.0 && oos_expectancy_pct > 0.0;
    if stats.trade_count >= 6
        && win_rate >= 60.0
        && profit_factor >= 1.2
        && expectancy_pct > 0.0
        && oos_strong
    {
        return ConfidenceLevel::High;
    }

    // 轨道 2：高盈亏比趋势波段标准（均线波段 / 放量突破）
    let is_trend_strategy = matches!(
        strategy,
        StrategyId::MaTrendSwing | StrategyId::VolumeBreakout
    );
    if is_trend_strategy {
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
            avg_win_pct
        };
        let eff_payoff = if avg_loss_pct > 1e-6 {
            eff_avg_win / avg_loss_pct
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

        if eff_count >= 3
            && eff_win_rate >= 35.0
            && eff_payoff >= 2.0
            && eff_pf >= 1.8
            && eff_exp >= 2.0
            && eff_oos_count >= 1
            && eff_oos_exp > 0.0
        {
            return ConfidenceLevel::High;
        }
        if eff_count >= 2
            && eff_win_rate >= 28.0
            && eff_pf >= 1.35
            && eff_exp >= 0.8
            && (eff_oos_count == 0 || eff_oos_exp >= 0.0)
        {
            return ConfidenceLevel::Medium;
        }
    }

    let oos_acceptable =
        stats.oos_count == 0 || (oos_win_rate >= 40.0 && oos_expectancy_pct >= -0.5);
    if stats.trade_count >= 4 && win_rate >= 55.0 && expectancy_pct > 0.0 && oos_acceptable {
        return ConfidenceLevel::Medium;
    }
    ConfidenceLevel::Low
}

/// 在全部策略评估结果中挑选最适合该股的策略（样本外表现优先，兼顾高胜率短打与高盈亏比趋势波段）。
pub fn select_best_strategy(evals: &[StrategyEvalResult]) -> usize {
    let mut best_idx = 0usize;
    let mut best_key = (-1i32, f64::NEG_INFINITY);
    for (idx, e) in evals.iter().enumerate() {
        let conf_rank = match e.confidence {
            ConfidenceLevel::High => 2,
            ConfidenceLevel::Medium => 1,
            ConfidenceLevel::Low => 0,
        };
        let open_bonus = e
            .active_open_trade
            .as_ref()
            .filter(|op| is_qualifying_oos_open_winner(op))
            .map(|op| (op.unrealized_pnl_pct * 0.15).min(3.5))
            .unwrap_or(0.0);

        let score = if e.strategy == StrategyId::MaTrendSwing {
            let oos_bonus = if e.oos_trade_count > 0 {
                e.oos_expectancy_pct * 1.2 + open_bonus
            } else if open_bonus > 0.0 {
                open_bonus
            } else {
                -0.8
            };
            e.expectancy_pct * 1.8
                + e.profit_factor.min(4.0) * 0.8
                + oos_bonus
                - e.max_drawdown_pct * 0.04
                + (e.trade_count.min(8) as f64) * 0.10
        } else {
            let oos_bonus = if e.oos_trade_count > 0 {
                e.oos_expectancy_pct * 1.5 + (e.oos_win_rate - 50.0) * 0.05
            } else {
                -1.0
            };
            e.expectancy_pct * 2.0
                + (e.win_rate - 50.0) * 0.08
                + e.profit_factor.min(4.0) * 0.5
                + oos_bonus
                - e.max_drawdown_pct * 0.05
                + (e.trade_count.min(12) as f64) * 0.08
        };
        let key = (conf_rank, score);
        if key.0 > best_key.0 || (key.0 == best_key.0 && key.1 > best_key.1) {
            best_key = key;
            best_idx = idx;
        }
    }
    best_idx
}

/// 计算严格无未来函数的「当前趋势段与有效验证均线」摘要（仅读取 `bars[0..=last]`）。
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

    // 1. 当前连续多头趋势段：从最新交易日往前连续满足 MA20 >= MA60*0.99 且 close >= MA60*0.97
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

    // 2. 滚动周线多头判定
    let weekly_bullish = match (ind.weekly_ma5[last], ind.weekly_ma10[last]) {
        (Some(w5), Some(w10)) => w5 > w10 && last_close >= w10,
        _ => false,
    };

    // 3. 近 45 个交易日验证最有效的支撑均线（MA10 / MA20 / MA30）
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

    // 4. 首选策略在当前趋势段内的信号表现（含在途模拟波段）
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

    Some(TrendContextSummary {
        in_uptrend,
        trend_start_date,
        trend_days,
        trend_return_pct,
        weekly_bullish,
        validated_ma,
        ma_above_pct,
        ma_bounce_count,
        trend_regime_trade_count: tr_count,
        trend_regime_return_pct,
    })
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
        let all_trades: Vec<TradeRecord> = StrategyId::ALL
            .iter()
            .flat_map(|&s| backtest_strategy("sh600519", &stock, &ind, &regimes, s).trades)
            .collect();
        assert!(!all_trades.is_empty(), "周期性趋势回踩序列应能触发策略交易");
        for t in &all_trades {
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
        let mk_stats = |trade_count, win_count, sum_win, sum_loss, oos_count, oos_wins, oos_sum_ret| {
            TradeStats::from_totals(
                trade_count, win_count, sum_win, sum_loss, sum_win - sum_loss,
                trade_count * 5, 1.0, 5.0, oos_count, oos_wins, oos_sum_ret, 1.0,
            )
        };

        // 样本内高胜率但样本外失效，不得给 High 置信度
        let fail_stats = mk_stats(10, 7, 42.0, 21.0, 3, 1, -4.5);
        let conf = classify_confidence(StrategyId::OversoldRebound, &fail_stats, None);
        assert_ne!(conf, ConfidenceLevel::High);
        assert_eq!(conf, ConfidenceLevel::Low);

        // 样本内外都稳健时才给 High（短打高胜率轨）
        let pass_stats = mk_stats(8, 5, 36.0, 20.0, 3, 2, 5.4);
        let high = classify_confidence(StrategyId::OversoldRebound, &pass_stats, None);
        assert_eq!(high, ConfidenceLevel::High);
    }

    #[test]
    fn dual_track_confidence_rewards_high_payoff_trend_swing() {
        // 均线波段：4 笔、胜率 50%、盈亏比 4.0（均盈 +24%、均亏 -6%）、PF 4.0、OOS 为正 -> 应评高置信
        let trend_stats = TradeStats::from_totals(4, 2, 48.0, 12.0, 36.0, 40, 1.36, 6.0, 1, 1, 20.0, 1.2);
        assert_eq!(
            classify_confidence(StrategyId::MaTrendSwing, &trend_stats, None),
            ConfidenceLevel::High
        );

        // 在途 OOS 大赚波段纳入有效性验证：闭仓 2 笔(1胜1负) + 在途 OOS +18%(持有12天) -> 应达高置信
        let open = ActiveOpenTradeSnapshot {
            strategy: StrategyId::MaTrendSwing,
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
        };
        let open_stats = TradeStats::from_totals(2, 1, 18.0, 6.0, 12.0, 20, 1.12, 6.0, 0, 0, 0.0, 1.0);
        assert_eq!(
            classify_confidence(StrategyId::MaTrendSwing, &open_stats, Some(&open)),
            ConfidenceLevel::High
        );
    }

    #[test]
    fn trend_summary_detects_uptrend_without_lookahead() {
        let (stock, bench) = make_trending_pullback_series();
        let ind = IndicatorSeries::compute(&stock);
        let regimes = compute_benchmark_regimes(&bench);
        let eval = backtest_strategy("sh600519", &stock, &ind, &regimes, StrategyId::MaTrendSwing);
        let summary = compute_trend_summary(&stock, &ind, &eval).expect("320 根日 K 应产出趋势摘要");
        assert!(summary.in_uptrend);
        assert!(summary.trend_days >= 20);
        assert!(summary.weekly_bullish);
    }
}
