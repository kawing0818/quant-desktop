use super::indicators::IndicatorSeries;
use super::regime::{day_key, MarketRegime};
use crate::domain::KLineData;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::templates::{
    daily_entry, diagnose_stage, is_limit_down_locked, weekly_up, DeepPullbackState, EvalPoint,
    ExitReason, RadarSetup, StageDiagnosis, StockStage, StrategyId,
};
use super::universe::{is_cn_etf, round_trip_cost_rate_for, STOCK_ROUND_TRIP_COST_RATE};

/// A 股个股双边综合交易成本（0.30%，ETF 使用 `universe::ETF_ROUND_TRIP_COST_RATE = 0.15%`）。
pub const ROUND_TRIP_COST_RATE: f64 = STOCK_ROUND_TRIP_COST_RATE;

/// 最少需要的日 K 根数（含指标与相对强度预热）才能开展回测。
pub const MIN_BARS_FOR_BACKTEST: usize = 140;

/// 最多评估 750 根日线，均线预热不计入交易。
pub const EVAL_WINDOW_DAYS: usize = 750;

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<RadarSetup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regime: Option<MarketRegime>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_stop_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_return_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entry_rules: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exit_rules: Vec<String>,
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

/// 针对单只标的运行严格 T+1 + 65%/35% Walk-Forward 统一策略回测。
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

    backtest_strategy_with_context(code, "CN", bars, ind, &regimes, strategy)
}

pub(crate) fn backtest_strategy_with_context(
    code: &str,
    market: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    regimes: &[MarketRegime],
    strategy: StrategyId,
) -> StrategyEvalResult {
    let n = bars.len();
    if n < MIN_BARS_FOR_BACKTEST {
        return empty_eval(strategy, 0);
    }

    let eval_start = n.saturating_sub(EVAL_WINDOW_DAYS).max(65);
    let eval_len = n.saturating_sub(eval_start);

    let oos_start = eval_start + (eval_len * 65) / 100;
    let is_etf = is_cn_etf(code, market);
    let cost_rate = round_trip_cost_rate_for(code, market);

    let weekly = weekly_up(bars);
    let mut next_entry = HashMap::new();
    let mut trades = vec![];
    let mut active = None;
    let mut i = eval_start;
    while i < n {
        let regime = regimes[i];
        let Some((setup, entry)) = daily_entry(code, bars, i, regime, is_etf, weekly[i], None)
        else {
            i += 1;
            continue;
        };
        if next_entry.get(&setup).is_some_and(|&next| i < next) {
            i += 1;
            continue;
        }
        next_entry.insert(setup, i + 6);
        let bullish = regime == MarketRegime::Bullish;
        let max_hold = if bullish { 15 } else { 8 };
        let price = bars[i].close;
        let initial_stop = entry.stop_loss;
        let mut stop = initial_stop;
        let mut breakeven_armed = false;
        let px = |p: f64| {
            if is_etf {
                format!("{p:.3}")
            } else {
                format!("{p:.2}")
            }
        };
        // The high before a close-fill was never available to the holder.
        let mut peak = price;
        let mut exit = None;
        for j in i + 1..n {
            if is_limit_down_locked(code, bars, j) {
                continue;
            }
            let b = &bars[j];
            let decision = if b.open <= stop {
                (
                    b.open,
                    ExitReason::StopLoss,
                    "跳空破位止损",
                    format!("开盘 {} ≤ 止损 {}", px(b.open), px(stop)),
                )
            } else if b.low <= stop {
                (
                    stop,
                    ExitReason::StopLoss,
                    "触及止损",
                    format!("最低 {} ≤ 止损 {}", px(b.low), px(stop)),
                )
            } else {
                peak = peak.max(b.high);
                if peak >= price * 1.08 {
                    breakeven_armed = true;
                    stop = stop.max(price * 1.01)
                }
                if bullish && peak >= price * 1.08 && ind.ma10[j].is_some_and(|ma| b.close < ma) {
                    (
                        b.close,
                        ExitReason::TrailingStop,
                        "顺风破MA10止盈",
                        format!("收盘 {} < MA10 {}", px(b.close), px(ind.ma10[j].unwrap())),
                    )
                } else if !bullish
                    && peak >= price * 1.06
                    && ind.ma5[j].is_some_and(|ma| b.close < ma)
                {
                    (
                        b.close,
                        ExitReason::TrailingStop,
                        "震荡破MA5止盈",
                        format!("收盘 {} < MA5 {}", px(b.close), px(ind.ma5[j].unwrap())),
                    )
                } else if !bullish
                    && b.close >= price * 1.12
                    && b.close < bars[j - 1].close * (1.0 + super::limit_rate_for(code) - 0.006)
                {
                    (
                        b.close,
                        ExitReason::TakeProfit,
                        "短线达标止盈",
                        format!("收盘 {} ≥ 目标 {}（+12%）", px(b.close), px(price * 1.12)),
                    )
                } else if j - i >= max_hold {
                    (
                        b.close,
                        ExitReason::TimeStop,
                        "到期离场",
                        format!("持仓满 {max_hold} 个交易日，收盘 {}", px(b.close)),
                    )
                } else {
                    continue;
                }
            };
            exit = Some((j, decision));
            break;
        }
        let is_oos = i >= oos_start;
        let entry_date = day_key(&bars[i].date).to_string();
        if let Some((j, (fill, exit_reason, note, trigger))) = exit {
            let peak_return_pct = round2((peak / price - 1.0) * 100.0);
            let return_pct = round4((fill / price - 1.0 - cost_rate) * 100.0);
            let mut exit_rules = vec![format!(
                "持有 {} 个交易日，期间最高浮盈 {peak_return_pct:+.1}%",
                j - i
            )];
            if breakeven_armed {
                exit_rules.push(format!("浮盈达+8%后止损已上移至保本位 {}", px(stop)));
            }
            exit_rules.push(format!("{note} · {trigger}"));
            exit_rules.push(format!(
                "净收益 {return_pct:+.2}%（已扣双边成本 {:.2}%）",
                cost_rate * 100.0
            ));
            trades.push(TradeRecord {
                strategy,
                setup: Some(setup),
                regime: Some(regime),
                entry_date,
                entry_price: round4(price),
                exit_date: day_key(&bars[j].date).into(),
                exit_price: round4(fill),
                holding_days: j - i,
                return_pct,
                initial_stop_price: Some(round4(initial_stop)),
                peak_return_pct: Some(peak_return_pct),
                entry_rules: entry.entry_rules,
                exit_rules,
                exit_reason,
                entry_reason: entry.reason,
                exit_note: note.into(),
                is_oos,
            });
            i = j + 1;
        } else {
            active = Some(ActiveOpenTradeSnapshot {
                strategy,
                entry_date,
                entry_price: price,
                stop_loss: stop,
                target_price: entry.target_price,
                breakout_level: (setup == RadarSetup::BreakoutA2).then_some(entry.reference_price),
                peak_high: peak,
                entry_atr: ind.atr14[i].unwrap_or_default(),
                holding_days: n - 1 - i,
                unrealized_pnl_pct: round2((bars[n - 1].close / price - 1.0 - cost_rate) * 100.0),
                is_oos,
                armed_ma10: bullish && peak >= price * 1.08,
                ma10_warn: false,
                partial_tp_done: false,
                partial_tp_price: None,
            });
            break;
        }
    }
    summarize_trades(strategy, trades, active, eval_len)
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

    let (mut win_count, mut sum_days, mut oos_count, mut oos_wins) =
        (0usize, 0usize, 0usize, 0usize);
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

    let confidence = classify_confidence(stats.trade_count, stats.profit_factor, stats.win_rate);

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

fn classify_confidence(count: usize, pf: f64, win: f64) -> ConfidenceLevel {
    if count < 4 {
        ConfidenceLevel::Low
    } else if pf >= 1.5 && win >= 50.0 {
        ConfidenceLevel::High
    } else if pf >= 1.1 {
        ConfidenceLevel::Medium
    } else {
        ConfidenceLevel::Low
    }
}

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
    let last_pt = EvalPoint::from_series(bars, ind, last);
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
                8 => (0.032, 320_000u64),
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
        let (stock, bench) = make_trending_pullback_series(850);
        let ind = IndicatorSeries::compute(&stock);
        let regimes = compute_benchmark_regimes(&bench);

        let stock_res = backtest_strategy(
            "sh600519",
            &stock,
            &ind,
            &regimes,
            StrategyId::TrendPullback,
        );
        assert_eq!(stock_res.eval_days, EVAL_WINDOW_DAYS);
        assert!(
            !stock_res.trades.is_empty(),
            "周期性趋势回踩序列应能触发统一策略交易"
        );
        for t in &stock_res.trades {
            assert!(t.holding_days >= 1, "严格满足 A 股 T+1 持仓至少 1 日");
            let gross_pct = ((t.exit_price - t.entry_price) / t.entry_price) * 100.0;
            assert!(
                (t.return_pct - (gross_pct - ROUND_TRIP_COST_RATE * 100.0)).abs() <= 0.02,
                "个股应扣除 0.30% 双边成本"
            );
        }

        let etf_res = backtest_strategy(
            "sh510300",
            &stock,
            &ind,
            &regimes,
            StrategyId::TrendPullback,
        );
        assert!(!etf_res.trades.is_empty(), "ETF 回测应能触发统一策略交易");
        for t in &etf_res.trades {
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
        let res = backtest_strategy(
            "sh600519",
            &stock,
            &ind,
            &regimes,
            StrategyId::TrendPullback,
        );
        assert_eq!(res.confidence, ConfidenceLevel::Low);
        assert_eq!(res.trade_count, 0);
    }

    #[test]
    fn confidence_requires_four_closed_trades() {
        use ConfidenceLevel::*;
        for (n, pf, win, want) in [
            (3, 9.0, 100.0, Low),
            (4, 1.5, 50.0, High),
            (4, 1.5, 49.0, Medium),
            (4, 1.1, 20.0, Medium),
            (8, 1.09, 60.0, Low),
        ] {
            assert_eq!(classify_confidence(n, pf, win), want);
        }
    }
    #[test]
    fn trend_summary_populates_stage_and_dual_uptrend_fields() {
        let (stock, bench) = make_trending_pullback_series(320);
        let ind = IndicatorSeries::compute(&stock);
        let regimes = compute_benchmark_regimes(&bench);
        let eval = backtest_strategy(
            "sh600519",
            &stock,
            &ind,
            &regimes,
            StrategyId::TrendPullback,
        );
        let summary =
            compute_trend_summary(&stock, &ind, &eval).expect("320 根日 K 应产出趋势摘要");
        assert!(summary.in_uptrend);
        assert!(summary.daily_bullish);
        assert!(summary.weekly_bullish);
        assert!(!summary.stage_note.is_empty());
        assert_eq!(summary.pullback_days, 0);
        assert_eq!(
            summary.n_stop_price, None,
            "a fresh high has no post-peak low"
        );
    }

    use super::super::templates::setup_bars;
    use RadarSetup::*;
    fn replay(bars: &[KLineData], regime: MarketRegime) -> StrategyEvalResult {
        let map = bars.iter().map(|b| (b.date.clone(), regime)).collect();
        backtest_strategy(
            "sh600519",
            bars,
            &IndicatorSeries::compute(bars),
            &map,
            StrategyId::TrendPullback,
        )
    }
    fn append(bars: &mut Vec<KLineData>, o: f64, h: f64, l: f64, c: f64) {
        let day = chrono::NaiveDate::parse_from_str(&bars.last().unwrap().date, "%Y-%m-%d")
            .unwrap()
            .succ_opt()
            .unwrap();
        bars.push(KLineData {
            date: day.to_string(),
            open: o,
            high: h,
            low: l,
            close: c,
            volume: 1000,
            turnover: 0.0,
        });
    }
    #[test]
    fn three_entries_and_hard_blocks() {
        for setup in [BreakoutA2, PullbackMa20A1, DeepReboundB1] {
            let mut b = setup_bars(setup);
            let r = replay(&b, MarketRegime::Neutral);
            assert_eq!(
                r.active_open_trade.as_ref().map(|t| t.entry_date.as_str()),
                Some(b[180].date.as_str()),
                "{setup:?}"
            );
            assert!(replay(&b, MarketRegime::Bearish)
                .active_open_trade
                .is_none());
            append(&mut b, 90.0, 94.0, 88.0, 92.0);
            let t = replay(&b, MarketRegime::Neutral).trades.pop().unwrap();
            assert_eq!(
                (
                    t.setup,
                    t.regime,
                    t.holding_days,
                    t.exit_price,
                    t.exit_note.as_str()
                ),
                (
                    Some(setup),
                    Some(MarketRegime::Neutral),
                    1,
                    90.0,
                    "跳空破位止损"
                )
            );
        }
        for (setup, base) in [(BreakoutA2, 65.0), (PullbackMa20A1, 75.0)] {
            let mut b = setup_bars(setup);
            b[120].close = base;
            assert!(replay(&b, MarketRegime::Neutral)
                .active_open_trade
                .is_none());
        }
        let mut b = setup_bars(PullbackMa20A1);
        for bar in &mut b[176..180] {
            bar.close = 104.0;
            bar.low = 103.5;
        }
        b[180].close = 105.5;
        b[180].high = 105.6;
        b[180].open = 104.0;
        b[180].low = 103.5;
        assert!(replay(&b, MarketRegime::Neutral)
            .active_open_trade
            .is_none());
    }
    #[test]
    fn t_plus_one_locked_board_and_stops() {
        let mut b = setup_bars(BreakoutA2);
        b[180].low = 85.0;
        let stop = replay(&b, MarketRegime::Neutral)
            .active_open_trade
            .unwrap()
            .stop_loss;
        let mut locked = b.clone();
        append(&mut locked, 90.9, 90.9, 90.9, 90.9);
        append(&mut locked, 89.0, 93.0, 88.0, 90.0);
        let t = replay(&locked, MarketRegime::Neutral).trades.pop().unwrap();
        assert_eq!((t.exit_price, t.holding_days), (89.0, 2));
        append(&mut b, 101.0, 102.0, 90.0, 100.0);
        let t = replay(&b, MarketRegime::Neutral).trades.pop().unwrap();
        assert_eq!((t.exit_price, t.holding_days), (round4(stop), 1));
        b[180].close = 107.5;
        b[180].high = 108.0;
        assert!(replay(&b, MarketRegime::Neutral).trades.is_empty());
    }
    #[test]
    fn future_bars_do_not_rewrite_fills_or_weekly_trend() {
        let mut bars = setup_bars(DeepReboundB1);
        append(&mut bars, 90.0, 94.0, 88.0, 92.0);
        let prefix = weekly_up(&bars);
        let first = replay(&bars, MarketRegime::Neutral).trades.remove(0);
        assert!(first.is_oos);
        append(&mut bars, 92.0, 150.0, 10.0, 130.0);
        assert_eq!(prefix, weekly_up(&bars)[..prefix.len()]);
        let next = replay(&bars, MarketRegime::Neutral).trades.remove(0);
        assert_eq!(
            serde_json::to_value(&first).unwrap(),
            serde_json::to_value(next).unwrap()
        );
        assert!(first.initial_stop_price.unwrap() < first.entry_price);
        assert_eq!(first.peak_return_pct, Some(0.0));
        assert!(first.entry_rules.iter().any(|s| s.contains("MA60")));
        assert!(first
            .exit_rules
            .iter()
            .any(|s| s.contains(&first.exit_note)));
        let mut legacy = serde_json::to_value(first).unwrap();
        for key in [
            "entry_rules",
            "exit_rules",
            "initial_stop_price",
            "peak_return_pct",
        ] {
            legacy.as_object_mut().unwrap().remove(key);
        }
        legacy.as_object_mut().unwrap().remove("setup");
        legacy.as_object_mut().unwrap().remove("regime");
        let decoded: TradeRecord = serde_json::from_value(legacy).unwrap();
        assert!(decoded.entry_rules.is_empty() && decoded.exit_rules.is_empty());
        assert_eq!(
            (decoded.initial_stop_price, decoded.peak_return_pct),
            (None, None)
        );
        assert_eq!((decoded.setup, decoded.regime), (None, None));
    }

    #[test]
    fn adaptive_profit_and_time_exits() {
        use MarketRegime::*;
        let mut b = setup_bars(BreakoutA2);
        append(&mut b, 102.0, 110.0, 101.0, 109.0);
        let mut target = b.clone();
        append(&mut target, 110.0, 115.0, 108.0, 114.0);
        assert_eq!(
            replay(&target, Neutral).trades[0].exit_reason,
            ExitReason::TakeProfit
        );
        assert!(replay(&target, Bullish).trades.is_empty());
        let profit = replay(&target, Neutral).trades.remove(0);
        assert_eq!(
            profit.peak_return_pct,
            Some(round2((115.0 / profit.entry_price - 1.0) * 100.0))
        );
        assert!(profit.exit_rules.iter().any(|rule| rule.contains("保本位")));
        assert!(profit
            .exit_rules
            .iter()
            .any(|rule| rule.contains("双边成本")));
        for _ in 0..3 {
            append(&mut b, 109.0, 110.0, 108.0, 109.0)
        }
        append(&mut b, 108.0, 109.0, 104.0, 105.0);
        assert_eq!(replay(&b, Neutral).trades[0].exit_note, "震荡破MA5止盈");
        assert!(replay(&b, Bullish).trades.is_empty());
        append(&mut b, 105.0, 106.0, 103.0, 103.5);
        assert_eq!(replay(&b, Bullish).trades[0].exit_note, "顺风破MA10止盈");
        for (regime, days) in [(Bullish, 15), (Neutral, 8)] {
            let mut b = setup_bars(BreakoutA2);
            for _ in 0..days {
                append(&mut b, 101.0, 102.0, 100.0, 101.0)
            }
            let t = replay(&b, regime).trades.pop().unwrap();
            assert_eq!(
                (t.exit_reason, t.holding_days),
                (ExitReason::TimeStop, days)
            );
        }
    }
}
