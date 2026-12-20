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

/// Single-bar stack-allocated snapshot of every price/indicator scalar needed for entry & exit evaluation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EvalPoint {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: u64,
    pub prev_close: Option<f64>,
    pub close_20_ago: Option<f64>,
    pub ma5: Option<f64>,
    pub ma10: Option<f64>,
    pub ma20: Option<f64>,
    pub ma30: Option<f64>,
    pub ma60: Option<f64>,
    pub prev_ma10: Option<f64>,
    pub prev_ma20: Option<f64>,
    pub ma60_prev10: Option<f64>,
    pub weekly_ma5: Option<f64>,
    pub weekly_ma10: Option<f64>,
    pub atr14: Option<f64>,
    pub rsi6: Option<f64>,
    pub rsi14: Option<f64>,
    pub macd_hist: Option<f64>,
    pub prev_macd_hist: Option<f64>,
    pub boll_mid: Option<f64>,
    pub boll_lower: Option<f64>,
    pub boll_bw_pct60: Option<f64>,
    pub prev_boll_bw_pct60: Option<f64>,
    pub vol_ma5_prev: Option<f64>,
    pub vol_ma20_prev: Option<f64>,
    pub prev_high20_close: Option<f64>,
    pub bias20: Option<f64>,
}

impl EvalPoint {
    pub(crate) fn from_series(bars: &[KLineData], ind: &IndicatorSeries, i: usize) -> Self {
        let b = &bars[i];
        let prev_idx = i.checked_sub(1);
        Self {
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
            prev_close: prev_idx.map(|p| bars[p].close),
            close_20_ago: i.checked_sub(20).map(|p| bars[p].close),
            ma5: ind.ma5[i],
            ma10: ind.ma10[i],
            ma20: ind.ma20[i],
            ma30: ind.ma30[i],
            ma60: ind.ma60[i],
            prev_ma10: prev_idx.and_then(|p| ind.ma10[p]),
            prev_ma20: prev_idx.and_then(|p| ind.ma20[p]),
            ma60_prev10: ind.ma60[i.saturating_sub(10)],
            weekly_ma5: ind.weekly_ma5[i],
            weekly_ma10: ind.weekly_ma10[i],
            atr14: ind.atr14[i],
            rsi6: ind.rsi6[i],
            rsi14: ind.rsi14[i],
            macd_hist: ind.macd_hist[i],
            prev_macd_hist: prev_idx.and_then(|p| ind.macd_hist[p]),
            boll_mid: ind.boll_mid[i],
            boll_lower: ind.boll_lower[i],
            boll_bw_pct60: ind.boll_bw_pct60[i],
            prev_boll_bw_pct60: prev_idx.and_then(|p| ind.boll_bw_pct60[p]),
            vol_ma5_prev: ind.vol_ma5_prev[i],
            vol_ma20_prev: ind.vol_ma20_prev[i],
            prev_high20_close: ind.prev_high20_close[i],
            bias20: ind.bias20[i],
        }
    }

    #[inline]
    fn vol_ratio(volume: u64, base: Option<f64>) -> Option<f64> {
        let b = base?;
        (b > 0.0).then_some(volume as f64 / b)
    }

    #[inline]
    pub(crate) fn vol_ratio5(&self) -> Option<f64> {
        Self::vol_ratio(self.volume, self.vol_ma5_prev)
    }

    #[inline]
    pub(crate) fn vol_ratio20(&self) -> Option<f64> {
        Self::vol_ratio(self.volume, self.vol_ma20_prev)
    }
}

/// 判断第 `i` 根 K 线是否为涨停封死/一字涨停（无法正常买入）。
pub fn is_limit_up_blocked(code: &str, bars: &[KLineData], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    let prev_close = bars[i - 1].close;
    let b = &bars[i];
    is_limit_up_values(code, prev_close, b.close, b.high)
}

#[inline]
pub(crate) fn is_limit_up_values(code: &str, prev_close: f64, close: f64, high: f64) -> bool {
    if prev_close <= 0.0 {
        return false;
    }
    let limit = limit_rate_for(code);
    let pct = (close - prev_close) / prev_close;
    pct >= limit - 0.004 && (close - high).abs() <= prev_close * 0.001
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

/// Single-source-of-truth entry evaluation operating on a stack-allocated `EvalPoint`.
///
/// When `include_near == false` (backtest path), near-trigger checks and non-triggered
/// `format!(...)` reason allocations are skipped entirely.
pub(crate) fn evaluate_entry_point(
    strategy: StrategyId,
    code: &str,
    pt: &EvalPoint,
    bar_index: usize,
    regime: MarketRegime,
    override_vol_ratio: Option<f64>,
    include_near: bool,
) -> Option<EntryEvaluation> {
    if bar_index < 60 {
        return None;
    }
    if let Some(prev_close) = pt.prev_close {
        if is_limit_up_values(code, prev_close, pt.close, pt.high) {
            return None;
        }
    }
    if !pt.close.is_finite() || pt.close <= 0.0 {
        return None;
    }
    let atr = pt.atr14?.max(pt.close * 0.012);
    let vol_ratio5 = override_vol_ratio.or_else(|| pt.vol_ratio5())?;

    match strategy {
        StrategyId::MaTrendSwing => {
            eval_ma_trend_swing(pt, regime, atr, vol_ratio5, include_near)
        }
        StrategyId::TrendPullback => {
            eval_trend_pullback(pt, regime, atr, vol_ratio5, include_near)
        }
        StrategyId::VolumeBreakout => {
            eval_volume_breakout(pt, regime, atr, vol_ratio5, include_near)
        }
        StrategyId::OversoldRebound => {
            eval_oversold_rebound(pt, regime, atr, vol_ratio5, include_near)
        }
    }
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
    let pt = EvalPoint::from_series(bars, ind, i);
    evaluate_entry_point(strategy, code, &pt, i, regime, override_vol_ratio, true)
}

fn eval_ma_trend_swing(
    pt: &EvalPoint,
    regime: MarketRegime,
    atr: f64,
    vol_ratio5: f64,
    include_near: bool,
) -> Option<EntryEvaluation> {
    let ma10 = pt.ma10?;
    let ma20 = pt.ma20?;
    let ma60 = pt.ma60?;
    let prev_ma10 = pt.prev_ma10?;
    let prev_ma20 = pt.prev_ma20?;
    let bias20 = pt.bias20?;

    // 1. 站稳 60 日中期趋势线，且未过度追高（乖离 <= 12%）
    let above_ma60 = pt.close > ma60;
    let not_overheated = bias20 <= 12.0;
    if !above_ma60 || !not_overheated {
        return None;
    }

    // 2. MA10 上穿 MA20 启动波段，且收盘站上 MA10
    let golden_cross = ma10 > ma20 && prev_ma10 <= prev_ma20 && pt.close >= ma10;
    let triggered = golden_cross;
    if !triggered {
        if !include_near {
            return None;
        }
        let ma_gap_ratio = (ma10 - ma20) / ma20.max(1e-6);
        let near_trigger = ma10 <= ma20
            && ma_gap_ratio >= -0.015
            && pt.close >= ma20
            && pt.close >= pt.open;
        if !near_trigger {
            return None;
        }
    }

    let regime_bonus = regime != MarketRegime::Bearish;
    let weekly_bull = match (pt.weekly_ma5, pt.weekly_ma10) {
        (Some(w5), Some(w10)) => w5 > w10 && pt.close >= w10,
        _ => false,
    };

    // 宽幅灾难硬止损（约 -10%），避免正常均线洗盘被甩下车；波段目标仅作界面参考，不硬封顶退出
    let stop_loss = (pt.close * 0.90)
        .min(pt.close - 2.2 * atr)
        .max(pt.close * 0.88);
    let target_price = (pt.close + 4.5 * atr).max(pt.close * 1.28);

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
        score,
        stop_loss,
        target_price,
        reference_price: ma20,
        reason,
    })
}

fn eval_trend_pullback(
    pt: &EvalPoint,
    regime: MarketRegime,
    atr: f64,
    vol_ratio5: f64,
    include_near: bool,
) -> Option<EntryEvaluation> {
    let prev_close = pt.prev_close?;
    let ma10 = pt.ma10?;
    let ma20 = pt.ma20?;
    let ma30 = pt.ma30?;
    let ma60 = pt.ma60?;
    let rsi6 = pt.rsi6?;
    let bias20 = pt.bias20?;
    let ma60_prev10 = pt.ma60_prev10?;

    // 1. 中期多头底盘：MA60 走平/向上或 MA20 >= MA60，且价格未深破 MA60
    let trend_ok = (ma60 >= ma60_prev10 * 0.995 || ma20 >= ma60) && pt.close >= ma60 * 0.955;
    if !trend_ok {
        return None;
    }

    // 2. 等待有效洗盘到位（深回踩 MA20 下沿或触及 MA30，同时 RSI6 回落至超卖区）
    let near_ma30 = pt.low <= ma30 * 1.01 && bias20 <= -1.5;
    let deep_dip = bias20 <= -3.5 || near_ma30;
    let rsi_cooled = rsi6 <= 42.0;

    // 3. 缩量/温和量能止跌企稳
    let range = (pt.high - pt.low).max(1e-6);
    let lower_wick = pt.open.min(pt.close) - pt.low;
    let candle_stabilized = pt.close >= pt.open * 0.995
        || pt.close > prev_close
        || (lower_wick / range >= 0.35 && pt.close >= ma60 * 0.955);
    let vol_healthy = vol_ratio5 <= 1.35;

    // 相对强度放行：大盘非弱势，或个股自身仍处 MA20 >= MA60 强势结构
    let regime_ok = regime != MarketRegime::Bearish || (ma20 >= ma60 && pt.close >= ma60);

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

    let triggered = regime_ok && deep_dip && rsi_cooled && candle_stabilized && vol_healthy;
    if !triggered {
        if !include_near {
            return None;
        }
        let near_trigger = regime_ok
            && (bias20 <= -2.0 || pt.low <= ma30 * 1.02)
            && rsi6 <= 46.0
            && score >= 60;
        if !near_trigger {
            return None;
        }
    }

    let stop_loss = (pt.close - 2.2 * atr)
        .max(pt.close * 0.91)
        .min(pt.close * 0.98);
    let target_price = (pt.close + 2.6 * atr).max(pt.close * 1.06);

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
        score,
        stop_loss,
        target_price,
        reference_price: support.min(ma10),
        reason,
    })
}

fn eval_volume_breakout(
    pt: &EvalPoint,
    regime: MarketRegime,
    atr: f64,
    vol_ratio5: f64,
    include_near: bool,
) -> Option<EntryEvaluation> {
    let prev_high20 = pt.prev_high20_close?;
    let bias20 = pt.bias20?;
    let ma20 = pt.ma20?;
    let bw_pct = pt.boll_bw_pct60.unwrap_or(0.5);

    // 1. 前期低波蓄势（布林带宽处于近 60 日下半区，或 15 日振幅收敛）
    let prev_bw_pct = pt.prev_boll_bw_pct60.unwrap_or(bw_pct);
    let tight_base = prev_bw_pct <= 0.55 && pt.close >= ma20;
    if !tight_base || bias20 > 12.0 {
        return None;
    }

    let breakout = pt.close > prev_high20;
    let bullish_body = pt.close > pt.open;
    let range = (pt.high - pt.low).max(1e-6);
    let upper_wick_ratio = (pt.high - pt.close) / range;
    let solid_candle = bullish_body && upper_wick_ratio <= 0.45;
    let vol_ratio20 = pt.vol_ratio20().unwrap_or(vol_ratio5);
    let volume_surge = vol_ratio5 >= 1.50 && vol_ratio20 >= 1.30;
    let strong_relative = pt
        .ma60
        .map(|m60| ma20 >= m60 && pt.close > m60)
        .unwrap_or(false);
    let regime_ok = regime != MarketRegime::Bearish || strong_relative;

    let triggered = regime_ok && breakout && solid_candle && volume_surge;
    if !triggered {
        if !include_near {
            return None;
        }
        let dist_to_break_pct = ((pt.close - prev_high20) / prev_high20) * 100.0;
        let near_trigger = regime_ok
            && dist_to_break_pct >= -2.2
            && dist_to_break_pct <= 0.8
            && vol_ratio5 >= 1.15
            && bullish_body;
        if !near_trigger {
            return None;
        }
    }

    let stop_loss = (prev_high20 * 0.97)
        .max(pt.close - 1.5 * atr)
        .max(pt.close * 0.925)
        .min(pt.close * 0.985);
    let target_price = (pt.close + 3.0 * atr).max(pt.close * 1.06);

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
        score,
        stop_loss,
        target_price,
        reference_price: prev_high20,
        reason,
    })
}

fn eval_oversold_rebound(
    pt: &EvalPoint,
    _regime: MarketRegime,
    atr: f64,
    vol_ratio5: f64,
    include_near: bool,
) -> Option<EntryEvaluation> {
    let prev_close = pt.prev_close?;
    let boll_lower = pt.boll_lower?;
    let boll_mid = pt.boll_mid?;
    let ma10 = pt.ma10?;
    let rsi6 = pt.rsi6?;
    let rsi14 = pt.rsi14?;
    let bias20 = pt.bias20?;

    // 排除单边崩盘股（20 日跌幅超 28% 或深度破位远低于 MA60）
    let ret20 = match pt.close_20_ago {
        Some(c20) if c20 > 0.0 => (pt.close - c20) / c20,
        _ => 0.0,
    };
    if ret20 < -0.28 {
        return None;
    }
    if let Some(m60) = pt.ma60 {
        if pt.close < m60 * 0.78 {
            return None;
        }
    }

    let touched_lower = pt.low <= boll_lower * 1.012 || bias20 <= -6.5;
    let rsi_oversold = rsi6 <= 28.0 || rsi14 <= 34.0;

    let range = (pt.high - pt.low).max(1e-6);
    let lower_wick = pt.open.min(pt.close) - pt.low;
    let macd_turning = match (pt.macd_hist, pt.prev_macd_hist) {
        (Some(cur), Some(p)) => cur > p,
        _ => false,
    };
    let reversal_bar = pt.close >= pt.open * 0.996
        || (lower_wick / range >= 0.40)
        || (pt.close > prev_close && macd_turning);
    let vol_ok = vol_ratio5 <= 1.25 || (pt.close > pt.open && vol_ratio5 >= 0.85);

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
    if !triggered {
        if !include_near {
            return None;
        }
        let near_trigger = touched_lower && (rsi6 <= 34.0 || bias20 <= -5.5) && score >= 60;
        if !near_trigger {
            return None;
        }
    }

    let stop_loss = (pt.low * 0.985)
        .min(pt.close - 1.5 * atr)
        .max(pt.close * 0.925);
    let target_price = ma10.max(boll_mid).max(pt.close * 1.035);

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
        score,
        stop_loss,
        target_price,
        reference_price: boll_lower,
        reason,
    })
}

/// Single-source-of-truth exit evaluation operating on a stack-allocated `EvalPoint`.
pub(crate) fn evaluate_exit_point(
    strategy: StrategyId,
    pt: &EvalPoint,
    holding_days: usize,
    trade: &OpenTradeState,
    override_vol_ratio: Option<f64>,
) -> Option<ExitDecision> {
    if holding_days == 0 {
        return None;
    }
    let gain_pct = ((pt.close - trade.entry_price) / trade.entry_price) * 100.0;
    let peak_gain = trade.peak_high - trade.entry_price;
    let vol_ratio5 = override_vol_ratio.or_else(|| pt.vol_ratio5());

    // 0. 均线波段专属出场：不设 2.5×ATR 收益封顶与破 MA5 过早离场，让大波段充分奔跑
    if strategy == StrategyId::MaTrendSwing {
        if pt.close <= trade.stop_loss {
            return Some(ExitDecision {
                reason: ExitReason::StopLoss,
                note: format!("跌破波段硬止损位 {:.2}", trade.stop_loss),
            });
        }
        if let (Some(m10), Some(m20)) = (pt.ma10, pt.ma20) {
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
        if peak_gain_pct >= 28.0 && pt.close <= trade.peak_high - 2.5 * trade.entry_atr {
            return Some(ExitDecision {
                reason: ExitReason::TrailingStop,
                note: format!(
                    "波段大涨后回撤触发宽幅移动止盈（现价 {:.2}，{:+.1}%）",
                    pt.close, gain_pct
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
    if pt.close <= trade.stop_loss {
        return Some(ExitDecision {
            reason: ExitReason::StopLoss,
            note: format!("跌破止损位 {:.2}", trade.stop_loss),
        });
    }
    if strategy == StrategyId::TrendPullback {
        if let Some(m60) = pt.ma60 {
            if pt.close < m60 * 0.94 {
                return Some(ExitDecision {
                    reason: ExitReason::StopLoss,
                    note: format!("有效跌破MA60趋势底线({:.2})", m60),
                });
            }
        }
    }
    if strategy == StrategyId::VolumeBreakout {
        if let Some(lvl) = trade.breakout_level {
            if pt.close < lvl * 0.975 {
                return Some(ExitDecision {
                    reason: ExitReason::StopLoss,
                    note: format!("跌回突破位({:.2})下方，防假突破", lvl),
                });
            }
        }
    }

    // 2. 放量滞涨阴线（已有盈利时高位出货迹象）
    if gain_pct >= 3.0 && pt.close < pt.open {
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
        let rev_target = pt.ma10.or(pt.boll_mid).unwrap_or(trade.target_price);
        if pt.close >= rev_target * 0.995 && gain_pct >= 1.5 {
            return Some(ExitDecision {
                reason: ExitReason::TakeProfit,
                note: format!("反抽至均线目标 {:.2}（+{:.1}%）", rev_target, gain_pct),
            });
        }
    } else if strategy == StrategyId::TrendPullback {
        if pt.close >= trade.target_price
            || pt.ma10.is_some_and(|m10| pt.close >= m10 * 1.02 && gain_pct >= 3.5)
        {
            return Some(ExitDecision {
                reason: ExitReason::TakeProfit,
                note: format!("回踩修复达标止盈（现价 {:.2}，+{:.1}%）", pt.close, gain_pct),
            });
        }
    } else if pt.close >= trade.target_price {
        return Some(ExitDecision {
            reason: ExitReason::TakeProfit,
            note: format!("到达波段目标位 {:.2}（+{:.1}%）", trade.target_price, gain_pct),
        });
    }

    // 4. 移动止盈
    if strategy == StrategyId::TrendPullback {
        if peak_gain >= trade.entry_atr * 1.8
            && pt.close <= trade.peak_high - trade.entry_atr * 1.5
            && gain_pct >= 2.0
        {
            return Some(ExitDecision {
                reason: ExitReason::TrailingStop,
                note: format!("浮盈回撤触发移动止盈（现价 {:.2}）", pt.close),
            });
        }
    } else if peak_gain >= trade.entry_atr * 1.4 {
        let trail_stop = trade.peak_high - trade.entry_atr * 1.5;
        let broken_ma5 = pt.ma5.map(|m5| pt.close < m5 && gain_pct > 0.5).unwrap_or(false);
        if pt.close <= trail_stop || broken_ma5 {
            return Some(ExitDecision {
                reason: ExitReason::TrailingStop,
                note: format!("浮盈回撤触发移动止盈（现价 {:.2}）", pt.close),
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
    let pt = EvalPoint::from_series(bars, ind, i);
    evaluate_exit_point(strategy, &pt, i - trade.entry_index, trade, override_vol_ratio)
}
