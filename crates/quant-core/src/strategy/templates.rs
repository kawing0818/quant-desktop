use serde::{Deserialize, Serialize};
use crate::domain::KLineData;
use super::indicators::IndicatorSeries;
use super::regime::MarketRegime;
use super::strength::{StrengthPoint, StrengthTag};
use super::universe::{is_cn_etf, limit_rate_for};

/// 内置 4 套低自由度波段策略（适配 A 股 T+1 与场内 ETF，覆盖短打 2~15 天与中线均线波段 10~45 天）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyId {
    /// 均线波段（MA10/MA20 中线趋势持仓，高盈亏比）
    MaTrendSwing,
    /// 顺势回踩低吸（多头回踩有效支撑均线企稳低吸）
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

/// 策略连续评分中的单因子归因条目（仅实时/详情展示路径填充，回测热路径零分配）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactorScore {
    pub label: String,
    pub score: u8,
    pub max_score: u8,
}

/// 策略入场判定结果（含完全触发与临近买点状态）。
#[derive(Debug, Clone)]
pub struct EntryEvaluation {
    /// 是否完全满足买点条件
    pub triggered: bool,
    /// 条件达成度连续评分 `[0, 100]`
    pub score: u8,
    /// 建议止损价（严格 < 当前价）
    pub stop_loss: f64,
    /// 建议目标止盈价（严格 > 当前价）
    pub target_price: f64,
    /// 触发或临近的核心参考价位（如有效支撑均线、20日突破位、BOLL下轨）
    pub reference_price: f64,
    /// 简明中文依据
    pub reason: String,
    /// 因子得分拆解（`include_near == false` 回测路径为空 Vec）
    pub factors: Vec<FactorScore>,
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

/// Linear ramp clamped to `[0.0, 1.0]`, supporting both ascending (`lo < hi`)
/// and descending (`lo > hi`) ramps.
#[inline]
pub(crate) fn ramp(x: f64, lo: f64, hi: f64) -> f64 {
    if !x.is_finite() || (hi - lo).abs() < 1e-12 {
        return 0.0;
    }
    ((x - lo) / (hi - lo)).clamp(0.0, 1.0)
}

/// Single-bar stack-allocated snapshot of every price/indicator/strength scalar needed
/// for entry & exit evaluation.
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
    pub ma60: Option<f64>,
    pub prev_ma10: Option<f64>,
    pub prev_ma20: Option<f64>,
    pub ma60_prev10: Option<f64>,
    pub weekly_ma5: Option<f64>,
    pub weekly_ma10: Option<f64>,
    pub atr14: Option<f64>,
    pub atr_pct: Option<f64>,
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
    pub z_bias20: Option<f64>,
    pub ret20_pct: Option<f64>,
    pub active_support_ma: Option<(u8, f64)>,
    pub strength: StrengthPoint,
    pub is_etf: bool,
    pub above_vwap: Option<bool>,
}

impl EvalPoint {
    pub(crate) fn from_series(
        bars: &[KLineData],
        ind: &IndicatorSeries,
        i: usize,
        strength: StrengthPoint,
        is_etf: bool,
        above_vwap: Option<bool>,
    ) -> Self {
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
            ma60: ind.ma60[i],
            prev_ma10: prev_idx.and_then(|p| ind.ma10[p]),
            prev_ma20: prev_idx.and_then(|p| ind.ma20[p]),
            ma60_prev10: ind.ma60[i.saturating_sub(10)],
            weekly_ma5: ind.weekly_ma5[i],
            weekly_ma10: ind.weekly_ma10[i],
            atr14: ind.atr14[i],
            atr_pct: ind.atr_pct[i],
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
            z_bias20: ind.z_bias20[i],
            ret20_pct: ind.ret20_pct[i],
            active_support_ma: ind.active_support_ma[i],
            strength,
            is_etf,
            above_vwap,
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

#[inline]
fn relative_strength_points(
    pt: &EvalPoint,
    regime: MarketRegime,
    max_pts: f64,
    prefer_short: bool,
    strong_lead_boost: bool,
) -> u8 {
    let rs20p = pt.strength.rs20_pct120.unwrap_or(0.5);
    let rs5p = pt.strength.rs5_pct120.unwrap_or(0.5);
    let mut base = if prefer_short {
        0.55 * rs20p + 0.45 * rs5p
    } else {
        0.75 * rs20p + 0.25 * rs5p
    };
    if pt.is_etf {
        // ETFs have no industry layer; benchmark RS carries full weight.
        base = base.clamp(0.0, 1.0);
    }
    match pt.strength.tag {
        Some(StrengthTag::CounterStrong) => base = (base + 0.25).clamp(0.0, 1.0),
        Some(StrengthTag::SectorLead) => {
            base = (base + if strong_lead_boost { 0.30 } else { 0.18 }).clamp(0.0, 1.0);
        }
        Some(StrengthTag::SectorLag) => base = (base - 0.25).clamp(0.0, 1.0),
        Some(StrengthTag::SustainedWeak) => base = 0.0,
        None => {}
    }
    let mut pts = ramp(base, 0.15, 0.85) * max_pts;
    if regime == MarketRegime::Bearish
        && !matches!(
            pt.strength.tag,
            Some(StrengthTag::CounterStrong | StrengthTag::SectorLead)
        )
    {
        pts *= 0.75;
    }
    pts.round().clamp(0.0, max_pts) as u8
}

#[inline]
fn mk_factor(label: &str, score: u8, max_score: u8) -> FactorScore {
    FactorScore {
        label: label.to_string(),
        score: score.min(max_score),
        max_score,
    }
}

/// Single-source-of-truth entry evaluation operating on a stack-allocated `EvalPoint`.
///
/// When `include_near == false` (backtest hot loop), near-trigger checks and `factors`
/// allocations are skipped entirely.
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
    let atr_floor = if pt.is_etf { 0.005 } else { 0.010 };
    let atr = pt.atr14?.max(pt.close * atr_floor);
    let vol_ratio5 = override_vol_ratio.or_else(|| pt.vol_ratio5())?;

    match strategy {
        StrategyId::MaTrendSwing => {
            eval_ma_trend_swing(code, pt, regime, atr, vol_ratio5, include_near)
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
    let pt = EvalPoint::from_series(
        bars,
        ind,
        i,
        StrengthPoint::default(),
        is_cn_etf(code, "CN"),
        None,
    );
    evaluate_entry_point(strategy, code, &pt, i, regime, override_vol_ratio, true)
}

fn eval_ma_trend_swing(
    code: &str,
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
    let z_bias20 = pt.z_bias20.unwrap_or((pt.close - ma20) / atr);

    // Hard guardrails
    if pt.close < ma60 - 0.5 * atr
        || z_bias20 > 4.0
        || pt.strength.tag == Some(StrengthTag::SustainedWeak)
    {
        return None;
    }

    let golden_cross = ma10 > ma20 && prev_ma10 <= prev_ma20 && pt.close >= ma10;
    let reclaim_support = pt
        .active_support_ma
        .is_some_and(|(_, sp)| pt.low <= sp + 0.8 * atr && pt.close >= sp)
        && ma10 >= ma20 * 0.992
        && pt.close > pt.open;
    let core_signal = golden_cross || reclaim_support;

    let ma_gap_atr = (ma10 - ma20) / atr;
    if !core_signal {
        if !include_near {
            return None;
        }
        let near_cross = ma10 <= ma20
            && ma_gap_atr >= -0.8
            && pt.close >= ma20 - 0.3 * atr
            && pt.close >= pt.open;
        if !near_cross {
            return None;
        }
    }

    // Continuous 100-point scoring
    let shape_pts = if golden_cross {
        18.0
    } else if reclaim_support {
        16.0
    } else {
        10.0 * ramp(ma_gap_atr, -0.8, 0.0)
    };
    let ma60_slope_atr = pt.ma60_prev10.map(|p| (ma60 - p) / atr).unwrap_or(0.0);
    let ma10_slope_atr = (ma10 - prev_ma10) / atr;
    let slope_pts = 12.0
        * (0.5 * ramp(ma10_slope_atr, -0.05, 0.15) + 0.5 * ramp(ma60_slope_atr, -0.3, 0.8));
    let s_ma = (shape_pts + slope_pts).round().clamp(0.0, 30.0) as u8;

    let s_weekly = match (pt.weekly_ma5, pt.weekly_ma10) {
        (Some(w5), Some(w10)) => (12.0 * ramp((w5 - w10) / atr, -0.5, 0.8)
            + 8.0 * ramp((pt.close - w10) / atr, -0.5, 1.0))
            .round()
            .clamp(0.0, 20.0) as u8,
        _ => 10,
    };
    let s_rs = relative_strength_points(pt, regime, 20.0, false, true);
    let s_bias = (ramp(z_bias20, 4.0, 1.2) * 15.0).round().clamp(0.0, 15.0) as u8;
    let s_vol = (ramp(vol_ratio5, 0.55, 1.35) * 15.0).round().clamp(0.0, 15.0) as u8;
    let score = s_ma + s_weekly + s_rs + s_bias + s_vol;

    let sector_lag = pt.strength.tag == Some(StrengthTag::SectorLag);
    let triggered = core_signal && score >= 70 && !sector_lag;
    if !triggered && (!include_near || score < 55) {
        return None;
    }

    let limit = limit_rate_for(code);
    let max_stop = if pt.is_etf {
        0.08
    } else {
        0.14_f64.min(limit * 1.1)
    };
    let min_stop = if pt.is_etf { 0.03 } else { 0.05 };
    let stop_loss =
        (pt.close - 2.6 * atr).clamp(pt.close * (1.0 - max_stop), pt.close * (1.0 - min_stop));
    let target_price = pt.close + 5.0 * atr;
    let ref_price = if reclaim_support {
        pt.active_support_ma.map(|(_, p)| p).unwrap_or(ma20)
    } else {
        ma20
    };

    let factors = if include_near {
        vec![
            mk_factor("均线结构", s_ma, 30),
            mk_factor("周线多头", s_weekly, 20),
            mk_factor("相对强度", s_rs, 20),
            mk_factor("乖离健康", s_bias, 15),
            mk_factor("量能配合", s_vol, 15),
        ]
    } else {
        Vec::new()
    };

    let reason = if triggered {
        if golden_cross {
            format!(
                "MA10上穿MA20启动波段（评分 {}，乖离 {:.2}ATR）",
                score, z_bias20
            )
        } else {
            let sup_p = pt.active_support_ma.map(|(p, _)| p).unwrap_or(20);
            format!(
                "回踩MA{}验证支撑后重新转强（评分 {}，乖离 {:.2}ATR）",
                sup_p, score, z_bias20
            )
        }
    } else if sector_lag && core_signal && score >= 70 {
        format!(
            "均线波段达标（评分 {}），但板块走强个股掉队暂观察",
            score
        )
    } else {
        format!(
            "临近均线波段启动区（评分 {}，乖离 {:.2}ATR），观察确认",
            score, z_bias20
        )
    };

    Some(EntryEvaluation {
        triggered,
        score,
        stop_loss,
        target_price,
        reference_price: ref_price,
        reason,
        factors,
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
    let ma20 = pt.ma20?;
    let ma60 = pt.ma60?;
    let rsi6 = pt.rsi6?;
    let ma60_prev10 = pt.ma60_prev10?;

    // Hard guardrails
    let trend_ok = (ma60 >= ma60_prev10 * 0.995 || ma20 >= ma60) && pt.close >= ma60 - 1.6 * atr;
    let range = (pt.high - pt.low).max(1e-6);
    let bar_pos = ((pt.close - pt.low) / range).clamp(0.0, 1.0);
    let dist_dump = vol_ratio5 >= 1.6 && bar_pos < 0.35 && pt.close < pt.open;
    let regime_ok = regime != MarketRegime::Bearish
        || (ma20 >= ma60 && pt.close >= ma60)
        || pt.strength.tag == Some(StrengthTag::CounterStrong);

    if !trend_ok
        || dist_dump
        || pt.strength.tag == Some(StrengthTag::SustainedWeak)
        || !regime_ok
    {
        return None;
    }

    let (sup_period, sup_price) = pt.active_support_ma.unwrap_or((20, ma20));
    let z_dist = (pt.close - sup_price) / atr;

    // Continuous 100-point scoring
    let prox_f = if z_dist < -1.0 {
        ramp(z_dist, -2.5, -1.0)
    } else if z_dist <= 0.3 {
        1.0
    } else {
        ramp(z_dist, 1.8, 0.3)
    };
    let s_prox = (prox_f * 25.0).round().clamp(0.0, 25.0) as u8;
    let s_rsi = (ramp(rsi6, 52.0, 28.0) * 20.0).round().clamp(0.0, 20.0) as u8;

    let lower_wick_ratio = ((pt.open.min(pt.close) - pt.low) / range).clamp(0.0, 1.0);
    let body_stab = ramp((pt.close - pt.open) / atr, -0.4, 0.3);
    let prev_stab = ramp((pt.close - prev_close) / atr, -0.5, 0.3);
    let wick_stab = ramp(lower_wick_ratio, 0.10, 0.45);
    let base_stab = body_stab.max(wick_stab).max(prev_stab * 0.9);
    let vwap_bonus = if pt.above_vwap == Some(true) { 0.25 } else { 0.0 };
    let s_stab = ((base_stab * 0.85 + vwap_bonus).clamp(0.0, 1.0) * 20.0)
        .round()
        .clamp(0.0, 20.0) as u8;

    let s_vol = (ramp(vol_ratio5, 1.55, 0.75) * 15.0)
        .round()
        .clamp(0.0, 15.0) as u8;
    let s_rs = relative_strength_points(pt, regime, 20.0, true, true);
    let score = s_prox + s_rsi + s_stab + s_vol + s_rs;

    let sector_lag = pt.strength.tag == Some(StrengthTag::SectorLag);
    let triggered = score >= 72 && !sector_lag;
    if !triggered && (!include_near || score < 56) {
        return None;
    }

    let stop_loss = (pt.close - 2.2 * atr)
        .max(pt.close * (1.0 - if pt.is_etf { 0.06 } else { 0.11 }))
        .min(pt.close * 0.985);
    let target_price = (pt.close + 2.8 * atr)
        .max(pt.close * (1.0 + if pt.is_etf { 0.03 } else { 0.05 }));

    let factors = if include_near {
        vec![
            mk_factor("回踩位置", s_prox, 25),
            mk_factor("RSI降温", s_rsi, 20),
            mk_factor("企稳形态", s_stab, 20),
            mk_factor("缩量健康", s_vol, 15),
            mk_factor("相对强度", s_rs, 20),
        ]
    } else {
        Vec::new()
    };

    let reason = if triggered {
        format!(
            "顺势回踩MA{}企稳（距支撑 {:.2}ATR，RSI6 {:.0}，量比 {:.2}x）",
            sup_period, z_dist, rsi6, vol_ratio5
        )
    } else if sector_lag && score >= 72 {
        format!(
            "回踩MA{}评分达标（{}），但板块强个股掉队暂观察",
            sup_period, score
        )
    } else {
        format!(
            "临近MA{}回踩低吸区（距支撑 {:.2}ATR，RSI6 {:.0}），等待企稳确认",
            sup_period, z_dist, rsi6
        )
    };

    Some(EntryEvaluation {
        triggered,
        score,
        stop_loss,
        target_price,
        reference_price: sup_price,
        reason,
        factors,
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
    let ma20 = pt.ma20?;
    let z_bias20 = pt.z_bias20.unwrap_or((pt.close - ma20) / atr);

    let range = (pt.high - pt.low).max(1e-6);
    let upper_wick_ratio = ((pt.high - pt.close) / range).clamp(0.0, 1.0);
    let solid_candle = pt.close > pt.open && upper_wick_ratio <= 0.45;
    let strong_relative = pt
        .ma60
        .is_some_and(|m60| ma20 >= m60 && pt.close > m60);
    let regime_ok = regime != MarketRegime::Bearish
        || strong_relative
        || pt.strength.tag == Some(StrengthTag::SectorLead);
    let breakout = pt.close > prev_high20;
    let near_breakout = (pt.close - prev_high20) / atr >= -0.9;

    // Hard guardrails
    if z_bias20 > 4.0
        || pt.close < ma20 - 0.3 * atr
        || !solid_candle
        || pt.strength.tag == Some(StrengthTag::SustainedWeak)
        || !regime_ok
        || (!breakout && !(include_near && near_breakout))
    {
        return None;
    }

    // Continuous 100-point scoring
    let prev_bw_pct = pt.prev_boll_bw_pct60.or(pt.boll_bw_pct60).unwrap_or(0.5);
    let s_squeeze = (ramp(prev_bw_pct, 0.70, 0.25) * 25.0)
        .round()
        .clamp(0.0, 25.0) as u8;

    let vr20 = pt.vol_ratio20().unwrap_or(vol_ratio5);
    let s_vol = ((0.6 * ramp(vol_ratio5, 1.05, 1.90) + 0.4 * ramp(vr20, 0.95, 1.65)) * 25.0)
        .round()
        .clamp(0.0, 25.0) as u8;

    let body_ratio = ((pt.close - pt.open) / range).clamp(0.0, 1.0);
    let s_body = ((0.55 * ramp(body_ratio, 0.25, 0.80) + 0.45 * ramp(upper_wick_ratio, 0.45, 0.05))
        * 15.0)
        .round()
        .clamp(0.0, 15.0) as u8;

    let s_rs = relative_strength_points(pt, regime, 25.0, false, true);

    let mut align: f64 = 0.0;
    if pt.ma10.is_some_and(|m10| m10 >= ma20) {
        align += 0.5;
    }
    if strong_relative {
        align += 0.5;
    }
    let s_align = (align * 10.0).round().clamp(0.0, 10.0) as u8;
    let score = s_squeeze + s_vol + s_body + s_rs + s_align;

    let sector_lag = pt.strength.tag == Some(StrengthTag::SectorLag);
    let triggered = breakout && score >= 72 && !sector_lag;
    if !triggered && (!include_near || score < 56) {
        return None;
    }

    let stop_loss = (prev_high20 - 0.8 * atr)
        .max(pt.close - 1.8 * atr)
        .max(pt.close * (1.0 - if pt.is_etf { 0.05 } else { 0.09 }))
        .min(pt.close * 0.985);
    let target_price = pt.close + 3.2 * atr;

    let factors = if include_near {
        vec![
            mk_factor("波动收敛", s_squeeze, 25),
            mk_factor("放量动能", s_vol, 25),
            mk_factor("实体饱满", s_body, 15),
            mk_factor("主线强度", s_rs, 25),
            mk_factor("均线排列", s_align, 10),
        ]
    } else {
        Vec::new()
    };

    let reason = if triggered {
        format!(
            "收敛后放量突破20日高点（量比 {:.2}x，乖离 {:.2}ATR）",
            vol_ratio5, z_bias20
        )
    } else if sector_lag && breakout && score >= 72 {
        format!(
            "放量突破评分达标（{}），但板块强个股掉队暂观察",
            score
        )
    } else {
        format!(
            "蓄势临近20日突破位 {:.2}（量比 {:.2}x，评分 {}）",
            prev_high20, vol_ratio5, score
        )
    };

    Some(EntryEvaluation {
        triggered,
        score,
        stop_loss,
        target_price,
        reference_price: prev_high20,
        reason,
        factors,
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
    let ma20 = pt.ma20?;
    let rsi6 = pt.rsi6?;
    let rsi14 = pt.rsi14?;
    let z_bias20 = pt.z_bias20.unwrap_or((pt.close - ma20) / atr);

    // Volatility-normalized crash filter
    let ret20_pct = pt.ret20_pct.unwrap_or_else(|| {
        pt.close_20_ago
            .filter(|&c| c > 0.0)
            .map(|c| ((pt.close / c) - 1.0) * 100.0)
            .unwrap_or(0.0)
    });
    let sigma_floor = if pt.is_etf { 0.35 } else { 0.60 };
    let sigma_stock = pt
        .strength
        .sigma_stock
        .unwrap_or(if pt.is_etf { 1.0 } else { 2.2 })
        .max(sigma_floor);
    let z_ret20 = ret20_pct / (sigma_stock * 20.0_f64.sqrt());
    if !z_ret20.is_finite() || z_ret20 < -3.2 {
        return None;
    }
    if let Some(m60) = pt.ma60 {
        if pt.close < m60 - 5.0 * atr {
            return None;
        }
    }

    let oversold = pt.low <= boll_lower * 1.012 || z_bias20 <= -1.8;
    if !oversold {
        return None;
    }

    // Continuous 100-point scoring
    let depth = ramp(z_bias20, -1.5, -3.2);
    let touch = if pt.low <= boll_lower {
        1.0
    } else {
        ramp((pt.low - boll_lower) / atr, 0.8, 0.0)
    };
    let s_depth = ((0.65 * depth + 0.35 * touch) * 30.0)
        .round()
        .clamp(0.0, 30.0) as u8;

    let s_rsi = (ramp(rsi6, 38.0, 18.0).max(ramp(rsi14, 42.0, 26.0)) * 25.0)
        .round()
        .clamp(0.0, 25.0) as u8;

    let range = (pt.high - pt.low).max(1e-6);
    let lower_wick_ratio = ((pt.open.min(pt.close) - pt.low) / range).clamp(0.0, 1.0);
    let body_rev = ramp((pt.close - pt.open) / atr, -0.3, 0.4);
    let wick_rev = ramp(lower_wick_ratio, 0.15, 0.50);
    let macd_bonus = match (pt.macd_hist, pt.prev_macd_hist) {
        (Some(cur), Some(prev)) if cur > prev => 0.25,
        _ => 0.0,
    };
    let vwap_bonus = if pt.above_vwap == Some(true) { 0.20 } else { 0.0 };
    let prev_up = if pt.close > prev_close { 0.15 } else { 0.0 };
    let s_rev = ((body_rev.max(wick_rev) * 0.75 + macd_bonus + vwap_bonus + prev_up)
        .clamp(0.0, 1.0)
        * 25.0)
        .round()
        .clamp(0.0, 25.0) as u8;

    let vol_health = if pt.close > pt.open {
        ramp(vol_ratio5, 0.55, 1.25)
    } else {
        ramp(vol_ratio5, 1.65, 0.70)
    };
    let cs_bonus = if pt.strength.tag == Some(StrengthTag::CounterStrong) {
        0.35
    } else {
        0.0
    };
    let s_vol = ((vol_health * 0.8 + cs_bonus).clamp(0.0, 1.0) * 20.0)
        .round()
        .clamp(0.0, 20.0) as u8;
    let score = s_depth + s_rsi + s_rev + s_vol;

    let sector_lag = pt.strength.tag == Some(StrengthTag::SectorLag);
    let triggered = score >= 72 && !sector_lag;
    if !triggered && (!include_near || score < 56) {
        return None;
    }

    let stop_loss = (pt.low - 0.5 * atr)
        .min(pt.close - 1.6 * atr)
        .max(pt.close * (1.0 - if pt.is_etf { 0.05 } else { 0.09 }));
    let target_price = ma10.max(boll_mid).max(pt.close + 1.8 * atr);

    let factors = if include_near {
        vec![
            mk_factor("超跌深度", s_depth, 30),
            mk_factor("RSI超卖", s_rsi, 25),
            mk_factor("反转企稳", s_rev, 25),
            mk_factor("量能/抗跌", s_vol, 20),
        ]
    } else {
        Vec::new()
    };

    let reason = if triggered {
        format!(
            "超跌触及下轨企稳（RSI6 {:.0}，乖离 {:.2}ATR）",
            rsi6, z_bias20
        )
    } else if sector_lag && score >= 72 {
        format!(
            "超跌反弹评分达标（{}），但板块强个股掉队暂观察",
            score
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
        factors,
    })
}

/// Single-source-of-truth ATR-scaled exit evaluation operating on a stack-allocated `EvalPoint`.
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
    let atr = trade.entry_atr.max(trade.entry_price * 0.008);
    let gain = pt.close - trade.entry_price;
    let gain_pct = (gain / trade.entry_price) * 100.0;
    let peak_gain = trade.peak_high - trade.entry_price;
    let vol_ratio5 = override_vol_ratio.or_else(|| pt.vol_ratio5());

    // 0. 均线波段专属出场：按 ATR 缩放，让大波段充分奔跑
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
                    reason: if gain >= 0.0 {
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
        if peak_gain >= 5.5 * atr && pt.close <= trade.peak_high - 2.6 * atr {
            return Some(ExitDecision {
                reason: ExitReason::TrailingStop,
                note: format!(
                    "波段大涨后回撤触发宽幅移动止盈（现价 {:.2}，{:+.1}%）",
                    pt.close, gain_pct
                ),
            });
        }
        if holding_days >= strategy.max_holding_days() && gain < 2.5 * atr {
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
            if pt.close < m60 - 1.8 * atr {
                return Some(ExitDecision {
                    reason: ExitReason::StopLoss,
                    note: format!("有效跌破MA60趋势底线({:.2})", m60),
                });
            }
        }
    }
    if strategy == StrategyId::VolumeBreakout {
        if let Some(lvl) = trade.breakout_level {
            if pt.close < lvl - 0.9 * atr {
                return Some(ExitDecision {
                    reason: ExitReason::StopLoss,
                    note: format!("跌回突破位({:.2})下方，防假突破", lvl),
                });
            }
        }
    }

    // 2. 放量滞涨阴线（已有盈利时高位出货迹象）
    if gain >= 1.2 * atr && pt.close < pt.open {
        if let Some(vr) = vol_ratio5 {
            if vr >= 1.80 {
                return Some(ExitDecision {
                    reason: ExitReason::VolumeStall,
                    note: format!("高位放量阴线（量比 {:.2}x，浮盈 +{:.1}%）", vr, gain_pct),
                });
            }
        }
    }

    // 3. 目标止盈（ATR 缩放）
    if strategy == StrategyId::OversoldRebound {
        let rev_target = pt.ma10.or(pt.boll_mid).unwrap_or(trade.target_price);
        if pt.close >= rev_target - 0.15 * atr && gain >= 0.7 * atr {
            return Some(ExitDecision {
                reason: ExitReason::TakeProfit,
                note: format!("反抽至均线目标 {:.2}（+{:.1}%）", rev_target, gain_pct),
            });
        }
    } else if strategy == StrategyId::TrendPullback {
        if pt.close >= trade.target_price
            || pt
                .ma10
                .is_some_and(|m10| pt.close >= m10 + 0.6 * atr && gain >= 1.5 * atr)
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

    // 4. 移动止盈（ATR 缩放）
    if strategy == StrategyId::TrendPullback {
        if peak_gain >= 1.8 * atr && pt.close <= trade.peak_high - 1.5 * atr && gain >= 0.8 * atr {
            return Some(ExitDecision {
                reason: ExitReason::TrailingStop,
                note: format!("浮盈回撤触发移动止盈（现价 {:.2}）", pt.close),
            });
        }
    } else if peak_gain >= 1.4 * atr {
        let trail_stop = trade.peak_high - 1.5 * atr;
        let broken_ma5 = pt
            .ma5
            .is_some_and(|m5| pt.close < m5 && gain > 0.2 * atr);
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
    let pt = EvalPoint::from_series(bars, ind, i, StrengthPoint::default(), false, None);
    evaluate_exit_point(strategy, &pt, i - trade.entry_index, trade, override_vol_ratio)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_pullback_point(close: f64, atr: f64, is_etf: bool, strength: StrengthPoint) -> EvalPoint {
        let ma20 = 100.0;
        let ma60 = 96.0;
        let sup = ma20;
        EvalPoint {
            open: close - 0.1 * atr,
            high: close + 0.35 * atr,
            low: close - 0.55 * atr,
            close,
            volume: 80_000,
            prev_close: Some(close - 0.05 * atr),
            close_20_ago: Some(98.0),
            ma5: Some(100.2),
            ma10: Some(100.4),
            ma20: Some(ma20),
            ma60: Some(ma60),
            prev_ma10: Some(100.3),
            prev_ma20: Some(99.9),
            ma60_prev10: Some(95.0),
            weekly_ma5: Some(100.0),
            weekly_ma10: Some(97.5),
            atr14: Some(atr),
            atr_pct: Some((atr / close) * 100.0),
            rsi6: Some(32.0),
            rsi14: Some(46.0),
            macd_hist: Some(0.1),
            prev_macd_hist: Some(0.0),
            boll_mid: Some(ma20),
            boll_lower: Some(ma20 - 2.0 * atr),
            boll_bw_pct60: Some(0.30),
            prev_boll_bw_pct60: Some(0.30),
            vol_ma5_prev: Some(100_000.0),
            vol_ma20_prev: Some(100_000.0),
            prev_high20_close: Some(101.0),
            z_bias20: Some((close - ma20) / atr),
            ret20_pct: Some(((close / 98.0) - 1.0) * 100.0),
            active_support_ma: Some((20, sup)),
            strength,
            is_etf,
            above_vwap: Some(true),
        }
    }

    #[test]
    fn ramp_supports_ascending_and_descending() {
        assert!((ramp(-1.0, 0.0, 10.0) - 0.0).abs() < 1e-12);
        assert!((ramp(5.0, 0.0, 10.0) - 0.5).abs() < 1e-12);
        assert!((ramp(15.0, 0.0, 10.0) - 1.0).abs() < 1e-12);

        assert!((ramp(60.0, 52.0, 28.0) - 0.0).abs() < 1e-12);
        assert!((ramp(40.0, 52.0, 28.0) - 0.5).abs() < 1e-12);
        assert!((ramp(20.0, 52.0, 28.0) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn volatility_adaptive_pullback_triggers_for_both_etf_and_star_stock() {
        let strength = StrengthPoint {
            rs20_pct120: Some(0.75),
            rs5_pct120: Some(0.70),
            sigma_stock: Some(1.0),
            ..StrengthPoint::default()
        };
        // Low-vol ETF: ATR = 0.8%, pullback = -0.5% (~-0.625 ATR)
        let etf_pt = base_pullback_point(99.5, 0.8, true, strength);
        let etf_eval = evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh510300",
            &etf_pt,
            100,
            MarketRegime::Bullish,
            Some(0.80),
            true,
        )
        .expect("low-vol ETF should qualify at -0.5%");
        assert!(etf_eval.triggered, "ETF score={}", etf_eval.score);
        assert!(!etf_eval.factors.is_empty());
        assert!(etf_eval.stop_loss < etf_pt.close && etf_eval.target_price > etf_pt.close);

        // High-vol STAR stock: ATR = 4.0%, pullback = -2.5% (~-0.625 ATR)
        let star_strength = StrengthPoint {
            sigma_stock: Some(3.0),
            ..strength
        };
        let star_pt = base_pullback_point(97.5, 4.0, false, star_strength);
        let star_eval = evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh688981",
            &star_pt,
            100,
            MarketRegime::Bullish,
            Some(0.80),
            true,
        )
        .expect("high-vol STAR stock should qualify at -2.5%");
        assert!(star_eval.triggered, "STAR score={}", star_eval.score);
        assert_eq!(etf_eval.score, star_eval.score, "identical z-distance should yield identical score");

        // Backtest mode (`include_near = false`) must NOT allocate factors
        let bt_eval = evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh688981",
            &star_pt,
            100,
            MarketRegime::Bullish,
            Some(0.80),
            false,
        )
        .unwrap();
        assert!(bt_eval.triggered);
        assert!(bt_eval.factors.is_empty());
    }

    #[test]
    fn continuous_scoring_avoids_hard_cliff_veto() {
        let strength = StrengthPoint {
            rs20_pct120: Some(0.75),
            rs5_pct120: Some(0.70),
            ..StrengthPoint::default()
        };
        let mut pt_a = base_pullback_point(98.5, 2.0, false, strength);
        pt_a.rsi6 = Some(41.9);
        let mut pt_b = pt_a;
        pt_b.rsi6 = Some(42.1);

        let a = evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh600519",
            &pt_a,
            100,
            MarketRegime::Bullish,
            Some(0.85),
            true,
        )
        .unwrap();
        let b = evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh600519",
            &pt_b,
            100,
            MarketRegime::Bullish,
            Some(0.85),
            true,
        )
        .unwrap();
        assert!((a.score as i16 - b.score as i16).abs() <= 2);
        assert_eq!(a.triggered, b.triggered);
    }

    #[test]
    fn sector_lag_downgrades_and_sustained_weak_blocks_trend_entries() {
        let lag_strength = StrengthPoint {
            rs20_pct120: Some(0.80),
            rs5_pct120: Some(0.75),
            tag: Some(StrengthTag::SectorLag),
            ..StrengthPoint::default()
        };
        let lag_pt = base_pullback_point(99.0, 2.0, false, lag_strength);
        let lag_eval = evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh600519",
            &lag_pt,
            100,
            MarketRegime::Bullish,
            Some(0.80),
            true,
        )
        .expect("SectorLag should downgrade to watch when include_near=true");
        assert!(!lag_eval.triggered);
        assert!(lag_eval.reason.contains("掉队"));

        let weak_strength = StrengthPoint {
            tag: Some(StrengthTag::SustainedWeak),
            ..lag_strength
        };
        let weak_pt = base_pullback_point(99.0, 2.0, false, weak_strength);
        assert!(evaluate_entry_point(
            StrategyId::TrendPullback,
            "sh600519",
            &weak_pt,
            100,
            MarketRegime::Bullish,
            Some(0.80),
            true,
        )
        .is_none());
        assert!(evaluate_entry_point(
            StrategyId::MaTrendSwing,
            "sh600519",
            &weak_pt,
            100,
            MarketRegime::Bullish,
            Some(1.0),
            true,
        )
        .is_none());
        assert!(evaluate_entry_point(
            StrategyId::VolumeBreakout,
            "sh600519",
            &weak_pt,
            100,
            MarketRegime::Bullish,
            Some(2.0),
            true,
        )
        .is_none());
    }
}
