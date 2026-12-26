use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::indicators::IndicatorSeries;
use super::regime::{day_key, MarketRegime};
use super::templates::{daily_entry, is_limit_down_locked, weekly_up, ExitReason, RadarSetup};
use super::universe::{is_cn_etf, round_trip_cost_rate_for, STOCK_ROUND_TRIP_COST_RATE};
use crate::domain::KLineData;

/// A 股个股双边综合交易成本（0.30%，ETF 使用 `universe::ETF_ROUND_TRIP_COST_RATE = 0.15%`）。
pub const ROUND_TRIP_COST_RATE: f64 = STOCK_ROUND_TRIP_COST_RATE;

/// 最少需要的日 K 根数才能开展回测。
pub const MIN_BARS_FOR_BACKTEST: usize = 140;

/// 最多评估 750 根日线，均线预热不计入交易。
pub const EVAL_WINDOW_DAYS: usize = 750;

/// 策略画像置信度等级。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceLevel {
    /// 未达置信门槛或样本不足
    #[default]
    Low,
    /// 中等置信度
    Medium,
    /// 高置信度
    High,
}

/// 单笔历史回测模拟交易记录（供主界面逐笔明细与 K 线 B/S 标注使用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<RadarSetup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regime: Option<MarketRegime>,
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
}

/// 统一雷达策略的近 2.5 年回测汇总。
#[derive(Debug, Clone, Default)]
pub struct BacktestSummary {
    pub confidence: ConfidenceLevel,
    pub trade_count: usize,
    pub win_rate: f64,
    pub profit_factor: f64,
    pub expectancy_pct: f64,
    pub total_return_pct: f64,
    pub max_drawdown_pct: f64,
    pub avg_holding_days: f64,
    pub trades: Vec<TradeRecord>,
    #[cfg(test)]
    pub open_entry: Option<(String, f64)>,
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

/// 针对单只标的运行严格 T+1 统一雷达策略回测。
pub fn backtest_strategy(
    code: &str,
    market: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    regimes: &[MarketRegime],
) -> BacktestSummary {
    let n = bars.len();
    if n < MIN_BARS_FOR_BACKTEST {
        return BacktestSummary::default();
    }

    let eval_start = n.saturating_sub(EVAL_WINDOW_DAYS).max(65);
    let is_etf = is_cn_etf(code, market);
    let cost_rate = round_trip_cost_rate_for(code, market);
    let px = |p: f64| {
        if is_etf {
            format!("{p:.3}")
        } else {
            format!("{p:.2}")
        }
    };

    let weekly = weekly_up(bars);
    let mut next_entry = HashMap::new();
    let mut trades = Vec::new();
    #[cfg(test)]
    let mut open_entry = None;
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
            });
            i = j + 1;
        } else {
            #[cfg(test)]
            {
                open_entry = Some((entry_date, stop));
            }
            break;
        }
    }

    #[allow(unused_mut)]
    let mut summary = summarize_trades(trades);
    #[cfg(test)]
    {
        summary.open_entry = open_entry;
    }
    summary
}

fn summarize_trades(trades: Vec<TradeRecord>) -> BacktestSummary {
    let trade_count = trades.len();
    if trade_count == 0 {
        return BacktestSummary::default();
    }

    let (mut win_count, mut sum_days) = (0usize, 0usize);
    let (mut sum_win, mut sum_loss, mut sum_ret, mut equity, mut peak_eq, mut max_dd) =
        (0.0f64, 0.0f64, 0.0f64, 1.0f64, 1.0f64, 0.0f64);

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
    }

    let win_rate = (win_count as f64 / trade_count as f64) * 100.0;
    let profit_factor = if sum_loss > 1e-6 {
        (sum_win / sum_loss).min(99.9)
    } else if sum_win > 0.0 {
        9.99
    } else {
        0.0
    };

    BacktestSummary {
        confidence: classify_confidence(trade_count, profit_factor, win_rate),
        trade_count,
        win_rate: round2(win_rate),
        profit_factor: round2(profit_factor),
        expectancy_pct: round2(sum_ret / trade_count as f64),
        total_return_pct: round2((equity - 1.0) * 100.0),
        max_drawdown_pct: round2(max_dd),
        avg_holding_days: round2(sum_days as f64 / trade_count as f64),
        trades,
        #[cfg(test)]
        open_entry: None,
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
    use crate::strategy::regime::compute_benchmark_regimes_with_latest;
    use crate::strategy::templates::setup_bars;
    use crate::strategy::universe::ETF_ROUND_TRIP_COST_RATE;
    use RadarSetup::*;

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

    fn replay(bars: &[KLineData], regime: MarketRegime) -> BacktestSummary {
        let regimes = vec![regime; bars.len()];
        backtest_strategy("sh600519", "CN", bars, &IndicatorSeries::compute(bars), &regimes)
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
    fn enforces_t_plus_1_and_applies_stock_vs_etf_costs() {
        let (stock, bench) = make_trending_pullback_series(850);
        let ind = IndicatorSeries::compute(&stock);
        let (regime_map, _) = compute_benchmark_regimes_with_latest(&bench);
        let regimes = compute_regime_slice(&stock, &regime_map);

        let stock_res = backtest_strategy("sh600519", "CN", &stock, &ind, &regimes);
        assert!(!stock_res.trades.is_empty(), "周期性趋势回踩序列应能触发统一策略交易");
        for t in &stock_res.trades {
            assert!(t.holding_days >= 1, "严格满足 A 股 T+1 持仓至少 1 日");
            let gross_pct = ((t.exit_price - t.entry_price) / t.entry_price) * 100.0;
            assert!(
                (t.return_pct - (gross_pct - ROUND_TRIP_COST_RATE * 100.0)).abs() <= 0.02,
                "个股应扣除 0.30% 双边成本"
            );
        }

        let etf_res = backtest_strategy("sh510300", "CN", &stock, &ind, &regimes);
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
    fn insufficient_bars_returns_low_confidence() {
        let (stock, bench) = make_trending_pullback_series(130);
        let ind = IndicatorSeries::compute(&stock);
        let (regime_map, _) = compute_benchmark_regimes_with_latest(&bench);
        let regimes = compute_regime_slice(&stock, &regime_map);
        let res = backtest_strategy("sh600519", "CN", &stock, &ind, &regimes);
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
    fn three_entries_and_hard_blocks() {
        for setup in [BreakoutA2, PullbackMa20A1, DeepReboundB1] {
            let mut b = setup_bars(setup);
            let r = replay(&b, MarketRegime::Neutral);
            assert_eq!(
                r.open_entry.as_ref().map(|(d, _)| d.as_str()),
                Some(b[180].date.as_str()),
                "{setup:?}"
            );
            assert!(replay(&b, MarketRegime::Bearish).open_entry.is_none());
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
            assert!(replay(&b, MarketRegime::Neutral).open_entry.is_none());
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
        assert!(replay(&b, MarketRegime::Neutral).open_entry.is_none());
    }

    #[test]
    fn t_plus_one_locked_board_and_stops() {
        let mut b = setup_bars(BreakoutA2);
        b[180].low = 85.0;
        let stop = replay(&b, MarketRegime::Neutral).open_entry.unwrap().1;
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
            "setup",
            "regime",
        ] {
            legacy.as_object_mut().unwrap().remove(key);
        }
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
