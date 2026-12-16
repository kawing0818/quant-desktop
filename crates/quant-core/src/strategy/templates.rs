use serde::{Deserialize, Serialize};
use crate::domain::KLineData;
use super::indicators::IndicatorSeries;
use super::regime::MarketRegime;
use super::universe::limit_rate_for;

/// 内置 4 套低自由度波段策略（适配 A 股 T+1，覆盖短打 2~15 天与中线均线波段 10~45 天）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyId {
    /// 均线波段（MA10/MA20 中线趋势持仓，高盈亏比）
    MaTrendSwing,
    /// 顺势回踩低吸（多头深回踩洗盘到位后低吸）
    TrendPullback,
    /// 低波收敛放量突破（动量启动）
    VolumeBreakout,
    /// 震荡超跌反弹（均值回归）
    OversoldRebound,
}

impl StrategyId {
    pub const ALL: [StrategyId; 4] = [
        StrategyId::MaTrendSwing,
        StrategyId::TrendPullback,
        StrategyId::VolumeBreakout,
        StrategyId::OversoldRebound,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            StrategyId::MaTrendSwing => "均线波段",
            StrategyId::TrendPullback => "顺势回踩",
            StrategyId::VolumeBreakout => "放量突破",
            StrategyId::OversoldRebound => "超跌反弹",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            StrategyId::MaTrendSwing => "波段",
            StrategyId::TrendPullback => "回踩",
            StrategyId::VolumeBreakout => "突破",
            StrategyId::OversoldRebound => "反弹",
        }
    }

    pub fn max_holding_days(self) -> usize {
        match self {
            StrategyId::MaTrendSwing => 45,
            StrategyId::TrendPullback => 15,
            StrategyId::VolumeBreakout => 10,
            StrategyId::OversoldRebound => 7,
        }
    }
}

/// 策略入场判定结果（含完全触发与临近买点状态）。
#[derive(Debug, Clone)]
pub struct EntryEvaluation {
    /// 是否完全满足买点条件
    pub triggered: bool,
    /// 未完全触发时，是否进入「临近买点」观察区
    pub near_trigger: bool,
    /// 条件达成度评分 `[0, 100]`
    pub score: u8,
    /// 建议止损价（严格 < 当前价）
    pub stop_loss: f64,
    /// 建议目标止盈价（严格 > 当前价）
    pub target_price: f64,
    /// 触发或临近的核心参考价位（如 MA10/MA20 支撑位、20日突破位、BOLL下轨）
    pub reference_price: f64,
    /// 简明中文依据
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitReason {
    StopLoss,
    TakeProfit,
    TrailingStop,
    VolumeStall,
    TimeStop,
}

impl ExitReason {
    pub fn label(self) -> &'static str {
        match self {
            ExitReason::StopLoss => "破位止损",
            ExitReason::TakeProfit => "达标止盈",
            ExitReason::TrailingStop => "移动止盈",
            ExitReason::VolumeStall => "放量滞涨",
            ExitReason::TimeStop => "时间退出",
        }
    }
}

#[derive(Debug, Clone)]
pub struct OpenTradeState {
    pub entry_index: usize,
    pub entry_date: String,
    pub entry_price: f64,
    pub stop_loss: f64,
    pub target_price: f64,
    pub breakout_level: Option<f64>,
    pub peak_high: f64,
    pub entry_atr: f64,
}

#[derive(Debug, Clone)]
pub struct ExitDecision {
    pub reason: ExitReason,
    pub note: String,
}

/// 判断第 `i` 根 K 线是否为涨停封死/一字涨停（无法正常买入）。
pub fn is_limit_up_blocked(code: &str, bars: &[KLineData], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    let prev_close = bars[i - 1].close;
    if prev_close <= 0.0 {
        return false;
    }
    let limit = limit_rate_for(code);
    let b = &bars[i];
    let pct = (b.close - prev_close) / prev_close;
    pct >= limit - 0.004 && (b.close - b.high).abs() <= prev_close * 0.001
}

/// 判断第 `i` 根 K 线是否为一字跌停（无法正常卖出，回测需顺延）。
pub fn is_limit_down_locked(code: &str, bars: &[KLineData], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    let prev_close = bars[i - 1].close;
    if prev_close <= 0.0 {
        return false;
    }
    let limit = limit_rate_for(code);
    let b = &bars[i];
    let pct = (b.close - prev_close) / prev_close;
    pct <= -(limit - 0.004) && (b.high - b.low).abs() <= prev_close * 0.001
}

/// 在索引 `i` 评估某套策略的买点与临近买点状态（严格无未来函数）。
///
/// `override_vol_ratio` 用于盘中实时评估时传入 `VolumeCompare` 同分钟量比，
/// 回测模式传 `None`（使用当日成交量 / 前 5 日均量）。
pub fn evaluate_entry(
    strategy: StrategyId,
    code: &str,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    i: usize,
    regime: MarketRegime,
    override_vol_ratio: Option<f64>,
) -> Option<EntryEvaluation> {
    if i < 60 || i >= bars.len() {
        return None;
    }
    if is_limit_up_blocked(code, bars, i) {
        return None;
    }
    let bar = &bars[i];
    if !bar.close.is_finite() || bar.close <= 0.0 {
        return None;
    }
    let atr = ind.atr14[i]?.max(bar.close * 0.012);
    let vol_ratio5 = override_vol_ratio.or_else(|| ind.vol_ratio5(bars, i))?;

    match strategy {
        StrategyId::MaTrendSwing => eval_ma_trend_swing(bars, ind, i, regime, atr, vol_ratio5),
        StrategyId::TrendPullback => eval_trend_pullback(bars, ind, i, regime, atr, vol_ratio5),
        StrategyId::VolumeBreakout => eval_volume_breakout(bars, ind, i, regime, atr, vol_ratio5),
        StrategyId::OversoldRebound => eval_oversold_rebound(bars, ind, i, regime, atr, vol_ratio5),
    }
}

fn eval_ma_trend_swing(
    bars: &[KLineData],
    ind: &IndicatorSeries,
    i: usize,
    regime: MarketRegime,
    atr: f64,
    vol_ratio5: f64,
) -> Option<EntryEvaluation> {
    let b = &bars[i];
    let ma10 = ind.ma10[i]?;
    let ma20 = ind.ma20[i]?;
    let ma60 = ind.ma60[i]?;
    let prev_ma10 = ind.ma10[i - 1]?;
    let prev_ma20 = ind.ma20[i - 1]?;
    let bias20 = ind.bias20[i]?;

    // 1. 站稳 60 日中期趋势线，且未过度追高（乖离 <= 12%）
    let above_ma60 = b.close > ma60;
    let not_overheated = bias20 <= 12.0;
    if !above_ma60 || !not_overheated {
        return None;
    }

    // 2. MA10 上穿 MA20 启动波段，且收盘站上 MA10
    let golden_cross = ma10 > ma20 && prev_ma10 <= prev_ma20 && b.close >= ma10;
    let regime_bonus = regime != MarketRegime::Bearish;
    let weekly_bull = match (ind.weekly_ma5[i], ind.weekly_ma10[i]) {
        (Some(w5), Some(w10)) => w5 > w10 && b.close >= w10,
        _ => false,
    };

    // 宽幅灾难硬止损（约 -10%），避免正常均线洗盘被甩下车；波段目标仅作界面参考，不硬封顶退出
    let stop_loss = (b.close * 0.90)
        .min(b.close - 2.2 * atr)
        .max(b.close * 0.88);
    let target_price = (b.close + 4.5 * atr).max(b.close * 1.28);

    let mut score: u8 = 25;
    if golden_cross {
        score += 35;
    }
    if weekly_bull {
        score += 15;
    }
    if regime_bonus {
        score += 10;
    }
    if vol_ratio5 >= 0.9 {
        score += 10;
    }
    if bias20 <= 6.0 {
        score += 5;
    }

    let triggered = golden_cross;
    let ma_gap_ratio = (ma10 - ma20) / ma20.max(1e-6);
    let near_trigger = !triggered
        && ma10 <= ma20
        && ma_gap_ratio >= -0.015
        && b.close >= ma20
        && b.close >= b.open;

    if !triggered && !near_trigger {
        return None;
    }

    let reason = if triggered {
        if weekly_bull {
            format!("MA10上穿MA20启动波段（周线多头，乖离 {:.1}%）", bias20)
        } else {
            format!("MA10上穿MA20启动波段（站稳MA60，乖离 {:.1}%）", bias20)
        }
    } else {
        format!("MA10逼近MA20即将金叉（乖离 {:.1}%），观察波段启动", bias20)
    };

    Some(EntryEvaluation {
        triggered,
        near_trigger,
        score,
        stop_loss,
        target_price,
        reference_price: ma20,
        reason,
    })
}

fn eval_trend_pullback(
    bars: &[KLineData],
    ind: &IndicatorSeries,
    i: usize,
    regime: MarketRegime,
    atr: f64,
    vol_ratio5: f64,
) -> Option<EntryEvaluation> {
    let b = &bars[i];
    let prev = &bars[i - 1];
    let ma10 = ind.ma10[i]?;
    let ma20 = ind.ma20[i]?;
    let ma30 = ind.ma30[i]?;
    let ma60 = ind.ma60[i]?;
    let rsi6 = ind.rsi6[i]?;
    let bias20 = ind.bias20[i]?;
    let ma60_prev10 = ind.ma60[i.saturating_sub(10)]?;

    // 1. 中期多头底盘：MA60 走平/向上或 MA20 >= MA60，且价格未深破 MA60
    let trend_ok = (ma60 >= ma60_prev10 * 0.995 || ma20 >= ma60) && b.close >= ma60 * 0.955;
    if !trend_ok {
        return None;
    }

    // 2. 等待有效洗盘到位（深回踩 MA20 下沿或触及 MA30，同时 RSI6 回落至超卖区）
    let near_ma30 = b.low <= ma30 * 1.01 && bias20 <= -1.5;
    let deep_dip = bias20 <= -3.5 || near_ma30;
    let rsi_cooled = rsi6 <= 42.0;

    // 3. 缩量/温和量能止跌企稳
    let range = (b.high - b.low).max(1e-6);
    let lower_wick = b.open.min(b.close) - b.low;
    let candle_stabilized = b.close >= b.open * 0.995
        || b.close > prev.close
        || (lower_wick / range >= 0.35 && b.close >= ma60 * 0.955);
    let vol_healthy = vol_ratio5 <= 1.35;

    // 相对强度放行：大盘非弱势，或个股自身仍处 MA20 >= MA60 强势结构
    let regime_ok = regime != MarketRegime::Bearish || (ma20 >= ma60 && b.close >= ma60);

    let stop_loss = (b.close - 2.2 * atr)
        .max(b.close * 0.91)
        .min(b.close * 0.98);
    let target_price = (b.close + 2.6 * atr).max(b.close * 1.06);

    let mut score: u8 = 20;
    if deep_dip {
        score += 25;
    }
    if rsi_cooled {
        score += 20;
    }
    if candle_stabilized {
        score += 15;
    }
    if vol_healthy {
        score += 10;
    }
    if regime != MarketRegime::Bearish {
        score += 10;
    }

    let triggered =
        regime_ok && deep_dip && rsi_cooled && candle_stabilized && vol_healthy;

    let near_trigger = !triggered
        && regime_ok
        && (bias20 <= -2.0 || b.low <= ma30 * 1.02)
        && rsi6 <= 46.0
        && score >= 60;

    if !triggered && !near_trigger {
        return None;
    }

    let support = if near_ma30 { ma30 } else { ma20 };
    let support_label = if near_ma30 { "MA30" } else { "MA20" };
    let reason = if triggered {
        format!(
            "多头深回踩{}企稳（乖离 {:.1}%，RSI6 {:.0}，量比 {:.2}x）",
            support_label, bias20, rsi6, vol_ratio5
        )
    } else {
        format!(
            "回落临近{}低吸区（乖离 {:.1}%，RSI6 {:.0}），等待止跌确认",
            support_label, bias20, rsi6
        )
    };

    Some(EntryEvaluation {
        triggered,
        near_trigger,
        score,
        stop_loss,
        target_price,
        reference_price: support.min(ma10),
        reason,
    })
}

fn eval_volume_breakout(
    bars: &[KLineData],
    ind: &IndicatorSeries,
    i: usize,
    regime: MarketRegime,
    atr: f64,
    vol_ratio5: f64,
) -> Option<EntryEvaluation> {
    let b = &bars[i];
    let prev_high20 = ind.prev_high20_close[i]?;
    let bias20 = ind.bias20[i]?;
    let ma20 = ind.ma20[i]?;
    let bw_pct = ind.boll_bw_pct60[i].unwrap_or(0.5);

    // 1. 前期低波蓄势（布林带宽处于近 60 日下半区，或 15 日振幅收敛）
    let prev_bw_pct = ind.boll_bw_pct60[i - 1].unwrap_or(bw_pct);
    let tight_base = prev_bw_pct <= 0.55 && b.close >= ma20;
    if !tight_base || bias20 > 12.0 {
        return None;
    }

    let breakout = b.close > prev_high20;
    let bullish_body = b.close > b.open;
    let range = (b.high - b.low).max(1e-6);
    let upper_wick_ratio = (b.high - b.close) / range;
    let solid_candle = bullish_body && upper_wick_ratio <= 0.45;
    let vol_ratio20 = ind.vol_ratio20(bars, i).unwrap_or(vol_ratio5);
    let volume_surge = vol_ratio5 >= 1.50 && vol_ratio20 >= 1.30;
    let strong_relative = ind
        .ma60[i]
        .map(|m60| ma20 >= m60 && b.close > m60)
        .unwrap_or(false);
    let regime_ok = regime != MarketRegime::Bearish || strong_relative;

    let stop_loss = (prev_high20 * 0.97)
        .max(b.close - 1.5 * atr)
        .max(b.close * 0.925)
        .min(b.close * 0.985);
    let target_price = (b.close + 3.0 * atr).max(b.close * 1.06);

    let mut score: u8 = 20;
    if breakout {
        score += 30;
    }
    if volume_surge {
        score += 20;
    }
    if solid_candle {
        score += 15;
    }
    if regime_ok {
        score += 15;
    }

    let triggered = regime_ok && breakout && solid_candle && volume_surge;
    let dist_to_break_pct = ((b.close - prev_high20) / prev_high20) * 100.0;
    let near_trigger = !triggered
        && regime_ok
        && dist_to_break_pct >= -2.2
        && dist_to_break_pct <= 0.8
        && vol_ratio5 >= 1.15
        && bullish_body;

    if !triggered && !near_trigger {
        return None;
    }

    let reason = if triggered {
        format!(
            "收敛后放量突破20日高点（量比 {:.2}x，乖离 {:.1}%）",
            vol_ratio5, bias20
        )
    } else {
        format!(
            "蓄势临近20日突破位 {:.2}（量比 {:.2}x）",
            prev_high20, vol_ratio5
        )
    };

    Some(EntryEvaluation {
        triggered,
        near_trigger,
        score,
        stop_loss,
        target_price,
        reference_price: prev_high20,
        reason,
    })
}

fn eval_oversold_rebound(
    bars: &[KLineData],
    ind: &IndicatorSeries,
    i: usize,
    _regime: MarketRegime,
    atr: f64,
    vol_ratio5: f64,
) -> Option<EntryEvaluation> {
    let b = &bars[i];
    let prev = &bars[i - 1];
    let boll_lower = ind.boll_lower[i]?;
    let boll_mid = ind.boll_mid[i]?;
    let ma10 = ind.ma10[i]?;
    let rsi6 = ind.rsi6[i]?;
    let rsi14 = ind.rsi14[i]?;
    let bias20 = ind.bias20[i]?;

    // 排除单边崩盘股（20 日跌幅超 28% 或深度破位远低于 MA60）
    let ret20 = if i >= 20 && bars[i - 20].close > 0.0 {
        (b.close - bars[i - 20].close) / bars[i - 20].close
    } else {
        0.0
    };
    if ret20 < -0.28 {
        return None;
    }
    if let Some(m60) = ind.ma60[i] {
        if b.close < m60 * 0.78 {
            return None;
        }
    }

    let touched_lower = b.low <= boll_lower * 1.012 || bias20 <= -6.5;
    let rsi_oversold = rsi6 <= 28.0 || rsi14 <= 34.0;

    let range = (b.high - b.low).max(1e-6);
    let lower_wick = b.open.min(b.close) - b.low;
    let macd_turning = match (ind.macd_hist[i], ind.macd_hist[i - 1]) {
        (Some(cur), Some(p)) => cur > p,
        _ => false,
    };
    let reversal_bar = b.close >= b.open * 0.996
        || (lower_wick / range >= 0.40)
        || (b.close > prev.close && macd_turning);
    let vol_ok = vol_ratio5 <= 1.25 || (b.close > b.open && vol_ratio5 >= 0.85);

    let stop_loss = (b.low * 0.985)
        .min(b.close - 1.5 * atr)
        .max(b.close * 0.925);
    let target_price = ma10.max(boll_mid).max(b.close * 1.035);

    let mut score: u8 = 20;
    if touched_lower {
        score += 30;
    }
    if rsi_oversold {
        score += 25;
    }
    if reversal_bar {
        score += 15;
    }
    if vol_ok {
        score += 10;
    }

    let triggered = touched_lower && rsi_oversold && reversal_bar && vol_ok;
    let near_trigger =
        !triggered && touched_lower && (rsi6 <= 34.0 || bias20 <= -5.5) && score >= 60;

    if !triggered && !near_trigger {
        return None;
    }

    let reason = if triggered {
        format!(
            "超跌触及下轨企稳（RSI6 {:.0}，乖离 {:.1}%）",
            rsi6, bias20
        )
    } else {
        format!(
            "进入超跌区（RSI6 {:.0}，下轨 {:.2}），等待止跌信号",
            rsi6, boll_lower
        )
    };

    Some(EntryEvaluation {
        triggered,
        near_trigger,
        score,
        stop_loss,
        target_price,
        reference_price: boll_lower,
        reason,
    })
}

/// 在索引 `i`（严格满足 `i > trade.entry_index`，即 T+1）评估持仓/虚拟仓位的技术卖点。
pub fn evaluate_exit(
    strategy: StrategyId,
    bars: &[KLineData],
    ind: &IndicatorSeries,
    i: usize,
    trade: &OpenTradeState,
    override_vol_ratio: Option<f64>,
) -> Option<ExitDecision> {
    if i <= trade.entry_index || i >= bars.len() {
        return None;
    }
    let b = &bars[i];
    let holding_days = i - trade.entry_index;
    let gain_pct = ((b.close - trade.entry_price) / trade.entry_price) * 100.0;
    let peak_gain = trade.peak_high - trade.entry_price;
    let ma5 = ind.ma5[i];
    let ma10 = ind.ma10[i];
    let ma20 = ind.ma20[i];
    let ma60 = ind.ma60[i];
    let boll_mid = ind.boll_mid[i];
    let vol_ratio5 = override_vol_ratio.or_else(|| ind.vol_ratio5(bars, i));

    // 0. 均线波段专属出场：不设 2.5×ATR 收益封顶与破 MA5 过早离场，让大波段充分奔跑
    if strategy == StrategyId::MaTrendSwing {
        if b.close <= trade.stop_loss {
            return Some(ExitDecision {
                reason: ExitReason::StopLoss,
                note: format!("跌破波段硬止损位 {:.2}", trade.stop_loss),
            });
        }
        if let (Some(m10), Some(m20)) = (ma10, ma20) {
            if m10 < m20 {
                return Some(ExitDecision {
                    reason: if gain_pct >= 0.0 {
                        ExitReason::TrailingStop
                    } else {
                        ExitReason::StopLoss
                    },
                    note: format!(
                        "MA10({:.2})下穿MA20({:.2})趋势转弱退出（{:+.1}%）",
                        m10, m20, gain_pct
                    ),
                });
            }
        }
        let peak_gain_pct = ((trade.peak_high - trade.entry_price) / trade.entry_price) * 100.0;
        if peak_gain_pct >= 28.0 && b.close <= trade.peak_high - 2.5 * trade.entry_atr {
            return Some(ExitDecision {
                reason: ExitReason::TrailingStop,
                note: format!(
                    "波段大涨后回撤触发宽幅移动止盈（现价 {:.2}，{:+.1}%）",
                    b.close, gain_pct
                ),
            });
        }
        if holding_days >= strategy.max_holding_days() && gain_pct < 15.0 {
            return Some(ExitDecision {
                reason: ExitReason::TimeStop,
                note: format!("持仓满 {} 个交易日且未走出主升段，按纪律退出", holding_days),
            });
        }
        return None;
    }

    // 1. 止损优先（保护本金）
    if b.close <= trade.stop_loss {
        return Some(ExitDecision {
            reason: ExitReason::StopLoss,
            note: format!("跌破止损位 {:.2}", trade.stop_loss),
        });
    }
    if strategy == StrategyId::TrendPullback {
        if let Some(m60) = ma60 {
            if b.close < m60 * 0.94 {
                return Some(ExitDecision {
                    reason: ExitReason::StopLoss,
                    note: format!("有效跌破MA60趋势底线({:.2})", m60),
                });
            }
        }
    }
    if strategy == StrategyId::VolumeBreakout {
        if let Some(lvl) = trade.breakout_level {
            if b.close < lvl * 0.975 {
                return Some(ExitDecision {
                    reason: ExitReason::StopLoss,
                    note: format!("跌回突破位({:.2})下方，防假突破", lvl),
                });
            }
        }
    }

    // 2. 放量滞涨阴线（已有盈利时高位出货迹象）
    if gain_pct >= 3.0 && b.close < b.open {
        if let Some(vr) = vol_ratio5 {
            if vr >= 1.80 {
                return Some(ExitDecision {
                    reason: ExitReason::VolumeStall,
                    note: format!("高位放量阴线（量比 {:.2}x，浮盈 +{:.1}%）", vr, gain_pct),
                });
            }
        }
    }

    // 3. 目标止盈
    if strategy == StrategyId::OversoldRebound {
        let rev_target = ma10.or(boll_mid).unwrap_or(trade.target_price);
        if b.close >= rev_target * 0.995 && gain_pct >= 1.5 {
            return Some(ExitDecision {
                reason: ExitReason::TakeProfit,
                note: format!("反抽至均线目标 {:.2}（+{:.1}%）", rev_target, gain_pct),
            });
        }
    } else if strategy == StrategyId::TrendPullback {
        if b.close >= trade.target_price
            || ma10.is_some_and(|m10| b.close >= m10 * 1.02 && gain_pct >= 3.5)
        {
            return Some(ExitDecision {
                reason: ExitReason::TakeProfit,
                note: format!("回踩修复达标止盈（现价 {:.2}，+{:.1}%）", b.close, gain_pct),
            });
        }
    } else if b.close >= trade.target_price {
        return Some(ExitDecision {
            reason: ExitReason::TakeProfit,
            note: format!("到达波段目标位 {:.2}（+{:.1}%）", trade.target_price, gain_pct),
        });
    }

    // 4. 移动止盈
    if strategy == StrategyId::TrendPullback {
        if peak_gain >= trade.entry_atr * 1.8
            && b.close <= trade.peak_high - trade.entry_atr * 1.5
            && gain_pct >= 2.0
        {
            return Some(ExitDecision {
                reason: ExitReason::TrailingStop,
                note: format!("浮盈回撤触发移动止盈（现价 {:.2}）", b.close),
            });
        }
    } else if peak_gain >= trade.entry_atr * 1.4 {
        let trail_stop = trade.peak_high - trade.entry_atr * 1.5;
        let broken_ma5 = ma5.map(|m5| b.close < m5 && gain_pct > 0.5).unwrap_or(false);
        if b.close <= trail_stop || broken_ma5 {
            return Some(ExitDecision {
                reason: ExitReason::TrailingStop,
                note: format!("浮盈回撤触发移动止盈（现价 {:.2}）", b.close),
            });
        }
    }

    // 5. 时间止损（短线波段避免资金长期钝化）
    if holding_days >= strategy.max_holding_days() {
        return Some(ExitDecision {
            reason: ExitReason::TimeStop,
            note: format!("持仓满 {} 个交易日按纪律退出", holding_days),
        });
    }

    None
}
