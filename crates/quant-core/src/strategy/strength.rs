//! Strictly causal cross-sectional relative strength & objective market-state module.
//!
//! Absorbs the statistical beta/alpha/industry baseline and the 4 objective market states
//! (`CounterStrong`, `SectorLead`, `SectorLag`, `SustainedWeak`) without the conflicting
//! `StrongPullback` label (pullback logic lives solely in `templates::TrendPullback`).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::domain::{KLineData, Quote, RadarPhase};
use super::backtest::round2;
use super::indicators::true_range;
use super::regime::day_key;

const RETURN_WINDOW_DAYS: usize = 60;
const RS_PERCENTILE_WINDOW: usize = 120;
const MIN_BENCH_RETURN_OBS: usize = 10;
const MIN_IND_RETURN_OBS: usize = 15;
const MIN_RS_OBS: usize = 10;
const EARLY_PHASE_MULT: f64 = 1.35;
const HYSTERESIS_FACTOR: f64 = 0.78;

/// Objective cross-sectional strength tag (4 mutually exclusive states, no `StrongPullback`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrengthTag {
    /// 逆势抗跌（大盘/宽度走弱时 β 校准 α 显著抗跌）
    CounterStrong,
    /// 主线共振（主行业走强且个股放量领涨共振）
    SectorLead,
    /// 强板掉队（相关性达标的主行业大涨但个股明显跑输）
    SectorLag,
    /// 持续偏弱（5 日与 20 日持续跑输基准且跌破 MA20）
    SustainedWeak,
}

impl StrengthTag {
    pub const ALL: [StrengthTag; 4] = [
        StrengthTag::CounterStrong,
        StrengthTag::SectorLead,
        StrengthTag::SectorLag,
        StrengthTag::SustainedWeak,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StrengthTag::CounterStrong => "逆势抗跌",
            StrengthTag::SectorLead => "主线共振",
            StrengthTag::SectorLag => "强板掉队",
            StrengthTag::SustainedWeak => "持续偏弱",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            StrengthTag::CounterStrong => "逆势",
            StrengthTag::SectorLead => "共振",
            StrengthTag::SectorLag => "掉队",
            StrengthTag::SustainedWeak => "偏弱",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            StrengthTag::CounterStrong => "up",
            StrengthTag::SectorLead => "up",
            StrengthTag::SectorLag => "down",
            StrengthTag::SustainedWeak => "weak",
        }
    }

    pub fn priority(self) -> u8 {
        match self {
            StrengthTag::CounterStrong => 4,
            StrengthTag::SectorLead => 3,
            StrengthTag::SectorLag => 2,
            StrengthTag::SustainedWeak => 1,
        }
    }
}

/// User-facing strength snapshot attached to every `LiveSignal`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrengthContext {
    pub tag: Option<StrengthTag>,
    pub label: String,
    pub short_tag: String,
    pub tone: String,
    pub metric_text: String,
    pub industry_name: Option<String>,
    pub alpha_d1: Option<f64>,
    pub rs5: Option<f64>,
    pub rs20: Option<f64>,
    pub rs20_pct: Option<f64>,
    pub phase: RadarPhase,
    pub note: String,
}

/// Historical forward 5-day outcome summary for each `StrengthTag`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrengthEventStat {
    pub tag: StrengthTag,
    pub label: String,
    pub count: usize,
    pub win_rate_5d: f64,
    pub avg_return_5d: f64,
}

/// Single-bar stack-allocated relative strength metrics used inside entry scoring & live eval.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StrengthPoint {
    pub sigma_stock: Option<f64>,
    pub sigma_market: Option<f64>,
    pub beta: f64,
    pub sigma_alpha: Option<f64>,
    pub alpha_d1: Option<f64>,
    pub rs5: Option<f64>,
    pub rs20: Option<f64>,
    #[allow(dead_code)]
    pub rs5_pct120: Option<f64>,
    pub rs20_pct120: Option<f64>,
    pub ind_corr: Option<f64>,
    pub ind_d1: Option<f64>,
    pub ind_ex1: Option<f64>,
    pub ind_ex5: Option<f64>,
    pub ind_ex20: Option<f64>,
    pub sigma_industry: Option<f64>,
    pub sigma_ex_industry: Option<f64>,
    pub tag: Option<StrengthTag>,
}

impl Default for StrengthPoint {
    fn default() -> Self {
        Self {
            sigma_stock: None,
            sigma_market: None,
            beta: 1.0,
            sigma_alpha: None,
            alpha_d1: None,
            rs5: None,
            rs20: None,
            rs5_pct120: None,
            rs20_pct120: None,
            ind_corr: None,
            ind_d1: None,
            ind_ex1: None,
            ind_ex5: None,
            ind_ex20: None,
            sigma_industry: None,
            sigma_ex_industry: None,
            tag: None,
        }
    }
}

/// Input bundle for the shared pure classifier `classify_strength_context`.
#[derive(Debug, Clone, Copy)]
pub struct StrengthClassifyInput<'a> {
    pub code: &'a str,
    pub is_etf: bool,
    pub stock_d1: Option<f64>,
    pub market_d1: Option<f64>,
    pub close: f64,
    pub ma20: Option<f64>,
    pub atr_pct: Option<f64>,
    pub industry_name: Option<&'a str>,
    pub phase: RadarPhase,
    pub allow_sector_lag: bool,
    pub market_up: u32,
    pub market_down: u32,
    pub bar_pos: Option<f64>,
    pub above_vwap: Option<bool>,
    pub eff_vr: Option<f64>,
    pub previous_tag: Option<StrengthTag>,
}

#[inline]
fn fallback_scale(code: &str, is_etf: bool) -> f64 {
    if code.starts_with("bj") {
        1.75
    } else if code.starts_with("sz30") || code.starts_with("sh68") {
        1.45
    } else if is_etf {
        0.75
    } else {
        1.0
    }
}

#[inline]
fn clean_opt_pct(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite())
}

#[inline]
fn phase_prefix(phase: RadarPhase) -> &'static str {
    match phase {
        RadarPhase::Early => "[盘初观察·待确认] ",
        RadarPhase::Intraday => "[盘中实时] ",
        RadarPhase::Late => "[尾盘确认] ",
        RadarPhase::Closed => "[收盘确认] ",
    }
}

#[inline]
fn push_capped<const CAP: usize>(buf: &mut [f64; CAP], len: &mut usize, val: f64) {
    if *len < CAP {
        buf[*len] = val;
        *len += 1;
    } else if CAP > 0 {
        buf.copy_within(1..CAP, 0);
        buf[CAP - 1] = val;
    }
}

#[inline]
fn winsorized_std_buf(values: &[f64]) -> Option<f64> {
    let n = values.len();
    if n < 2 || n > RETURN_WINDOW_DAYS {
        return None;
    }
    let mut sorted = [0.0f64; RETURN_WINDOW_DAYS];
    sorted[..n].copy_from_slice(values);
    sorted[..n].sort_unstable_by(|a, b| a.total_cmp(b));
    let trim = (n as f64 * 0.05).floor() as usize;
    let lo = sorted[trim.min(n - 1)];
    let hi = sorted[n.saturating_sub(1 + trim).max(trim.min(n - 1))];

    let mut sum = 0.0;
    for &v in values {
        sum += v.clamp(lo, hi);
    }
    let mean = sum / n as f64;
    let mut var_sum = 0.0;
    for &v in values {
        let d = v.clamp(lo, hi) - mean;
        var_sum += d * d;
    }
    let std = (var_sum / (n - 1) as f64).sqrt();
    std.is_finite().then_some(std)
}

#[inline]
fn ols_beta_clamped(r_s: &[f64], r_m: &[f64]) -> f64 {
    let n = r_s.len().min(r_m.len());
    if n < 5 {
        return 1.0;
    }
    let mean_s: f64 = r_s[..n].iter().sum::<f64>() / n as f64;
    let mean_m: f64 = r_m[..n].iter().sum::<f64>() / n as f64;
    let mut cov = 0.0;
    let mut var_m = 0.0;
    for i in 0..n {
        let ds = r_s[i] - mean_s;
        let dm = r_m[i] - mean_m;
        cov += ds * dm;
        var_m += dm * dm;
    }
    if !var_m.is_finite() || var_m <= 1e-9 {
        return 1.0;
    }
    let b = cov / var_m;
    if b.is_finite() {
        b.clamp(0.2, 2.0)
    } else {
        1.0
    }
}

#[inline]
fn pearson_corr(x: &[f64], y: &[f64]) -> Option<f64> {
    let n = x.len().min(y.len());
    if n < 2 {
        return None;
    }
    let mx: f64 = x[..n].iter().sum::<f64>() / n as f64;
    let my: f64 = y[..n].iter().sum::<f64>() / n as f64;
    let mut cov = 0.0;
    let mut vx = 0.0;
    let mut vy = 0.0;
    for i in 0..n {
        let dx = x[i] - mx;
        let dy = y[i] - my;
        cov += dx * dy;
        vx += dx * dx;
        vy += dy * dy;
    }
    let denom = (vx * vy).sqrt();
    if !denom.is_finite() || denom <= 1e-9 {
        return None;
    }
    let r = (cov / denom).clamp(-1.0, 1.0);
    r.is_finite().then_some(r)
}

#[inline]
fn percentile_rank_window(hist: &[f64], cur: f64) -> Option<f64> {
    if !cur.is_finite() {
        return None;
    }
    let total = hist.len() + 1;
    if total < MIN_RS_OBS {
        return None;
    }
    let mut le = 1usize;
    for &x in hist {
        if x <= cur {
            le += 1;
        }
    }
    Some(le as f64 / total as f64)
}

#[inline]
fn build_bench_stats(
    r_s: &[f64],
    r_m: &[f64],
    sigma_alpha_floor: f64,
) -> (Option<f64>, f64, Option<f64>) {
    if r_s.len() < MIN_BENCH_RETURN_OBS || r_m.len() < MIN_BENCH_RETURN_OBS {
        return (None, 1.0, None);
    }
    let n = r_s.len().min(r_m.len()).min(RETURN_WINDOW_DAYS);
    let sigma_market = winsorized_std_buf(&r_m[..n]).unwrap_or(0.40).max(0.40);
    let beta = ols_beta_clamped(&r_s[..n], &r_m[..n]);
    let mut res = [0.0f64; RETURN_WINDOW_DAYS];
    for i in 0..n {
        res[i] = r_s[i] - beta * r_m[i];
    }
    let sigma_alpha = winsorized_std_buf(&res[..n])
        .unwrap_or(sigma_alpha_floor)
        .max(sigma_alpha_floor);
    (Some(sigma_market), beta, Some(sigma_alpha))
}

#[inline]
fn build_ind_stats(
    r_s: &[f64],
    r_i: &[f64],
    r_ex: &[f64],
) -> (Option<f64>, Option<f64>, Option<f64>) {
    if r_s.len() < MIN_IND_RETURN_OBS || r_i.len() < MIN_IND_RETURN_OBS {
        return (None, None, None);
    }
    let n = r_s.len().min(r_i.len()).min(r_ex.len()).min(RETURN_WINDOW_DAYS);
    (
        pearson_corr(&r_s[..n], &r_i[..n]),
        winsorized_std_buf(&r_i[..n]).map(|v| v.max(0.50)),
        winsorized_std_buf(&r_ex[..n]).map(|v| v.max(0.60)),
    )
}

#[inline]
fn excess_ret_from_aligned(s_arr: &[f64], ref_arr: &[f64], s_cur: f64, ref_cur: f64, lag: usize) -> Option<f64> {
    let n = s_arr.len().min(ref_arr.len());
    if n < lag {
        return None;
    }
    let s0 = s_arr[n - lag];
    let r0 = ref_arr[n - lag];
    if s0 <= 0.0 || r0 <= 0.0 || !s_cur.is_finite() || !ref_cur.is_finite() {
        return None;
    }
    let ex = ((s_cur / s0) - 1.0) * 100.0 - ((ref_cur / r0) - 1.0) * 100.0;
    ex.is_finite().then_some(ex)
}

/// Pure, single-source-of-truth classifier shared by historical `StrengthSeries::compute`
/// and O(1) live `StrengthLiveTail::eval_live`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn classify_strength_context_inner(
    pt: &StrengthPoint,
    input: &StrengthClassifyInput<'_>,
) -> StrengthContext {
    let phase = input.phase;
    let phase_mult = if phase == RadarPhase::Early {
        EARLY_PHASE_MULT
    } else {
        1.0
    };
    let h_for = |cand: StrengthTag| -> f64 {
        if matches!(phase, RadarPhase::Intraday | RadarPhase::Late)
            && input.previous_tag == Some(cand)
        {
            HYSTERESIS_FACTOR
        } else {
            1.0
        }
    };
    let s1 = clean_opt_pct(input.stock_d1);
    let m1 = clean_opt_pct(input.market_d1);
    let i1 = clean_opt_pct(pt.ind_d1);
    let scale = fallback_scale(input.code, input.is_etf);
    let atr_pct_floor = if input.is_etf { 0.5 } else { 0.8 };
    let atr_pct = input
        .atr_pct
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or_else(|| pt.sigma_stock.map(|s| s * 1.4).unwrap_or(2.0 * scale))
        .max(atr_pct_floor);
    let bar_pos = input
        .bar_pos
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0));
    let above_vwap = input.above_vwap;
    let eff_vr = input.eff_vr.filter(|v| v.is_finite() && *v > 0.0);
    let prefix = phase_prefix(phase);
    let ind_name_owned = input
        .industry_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let ind_label = ind_name_owned.as_deref().unwrap_or("行业");

    let breadth_total = input.market_up.saturating_add(input.market_down);
    let breadth_weak = breadth_total >= 500
        && (input.market_down as f64) / (breadth_total as f64) >= 0.70;

    let build = |tag: Option<StrengthTag>, metric_text: String, note: String| StrengthContext {
        tag,
        label: tag.map(|t| t.label().to_string()).unwrap_or_default(),
        short_tag: tag.map(|t| t.short_tag().to_string()).unwrap_or_default(),
        tone: tag.map(|t| t.tone().to_string()).unwrap_or_default(),
        metric_text,
        industry_name: ind_name_owned.clone(),
        alpha_d1: pt.alpha_d1.map(round2),
        rs5: pt.rs5.map(round2),
        rs20: pt.rs20.map(round2),
        rs20_pct: pt.rs20_pct120.map(|p| round2(p * 100.0)),
        phase,
        note,
    };

    // 1. CounterStrong (逆势抗跌, priority 4)
    if let (Some(sv1), Some(mv1)) = (s1, m1) {
        let h = h_for(StrengthTag::CounterStrong);
        let candle_ok = bar_pos.map(|p| p >= 0.35 * h).unwrap_or(true)
            && !(phase != RadarPhase::Closed
                && above_vwap == Some(false)
                && bar_pos.unwrap_or(0.5) < 0.50);

        let hit = if let (Some(sigma_market), Some(sigma_alpha)) = (pt.sigma_market, pt.sigma_alpha)
        {
            let m_weak = mv1 <= -0.8_f64.max(0.9 * sigma_market) * phase_mult * h
                || (breadth_weak && mv1 <= -0.3 * h);
            let alpha1 = pt.alpha_d1.unwrap_or(sv1 - pt.beta * mv1);
            let alpha_floor: f64 = if input.is_etf { 0.65 } else { 1.0 };
            let alpha_ok = alpha1 >= alpha_floor.max(1.1 * sigma_alpha) * phase_mult * h;
            let hold_floor: f64 = if input.is_etf { -0.3 } else { -0.4 };
            let hold_ok = sv1 >= hold_floor.min(-0.25 * atr_pct);
            let ind_ok = pt
                .ind_ex1
                .map(|ex1| ex1 >= -0.5_f64.max(0.5 * pt.sigma_ex_industry.unwrap_or(1.0)))
                .unwrap_or(true);
            (m_weak && alpha_ok && hold_ok && ind_ok && candle_ok).then_some((alpha1, true))
        } else {
            let m_weak = mv1 <= -0.8 * phase_mult * h || (breadth_weak && mv1 <= -0.3);
            let hold_ok = sv1 >= -0.3 * scale;
            let ex_m1 = sv1 - mv1;
            let ex_ok = ex_m1 >= 1.2 * scale * phase_mult * h;
            let ind_ok = pt.ind_ex1.map(|ex1| ex1 >= -0.5 * scale).unwrap_or(true);
            (m_weak && hold_ok && ex_ok && ind_ok && candle_ok).then_some((ex_m1, false))
        };

        if let Some((metric_val, is_alpha)) = hit {
            let (metric_text, diff_note) = if is_alpha {
                (
                    format!("α{metric_val:+.1}%"),
                    format!("β校准α {metric_val:+.2}%"),
                )
            } else {
                (
                    format!("超额{metric_val:+.1}%"),
                    format!("逆势跑赢 {metric_val:+.2}%"),
                )
            };
            let ind_note = i1
                .map(|iv1| format!("，{ind_label} {iv1:+.2}%"))
                .unwrap_or_default();
            return build(
                Some(StrengthTag::CounterStrong),
                metric_text,
                format!("{prefix}基准 {mv1:+.2}%，标的 {sv1:+.2}%（{diff_note}）{ind_note}"),
            );
        }
    }

    // 2. SectorLead (主线共振, priority 3)
    if let (Some(iv1), Some(ex_i1), Some(sv1), Some(mv1)) = (i1, pt.ind_ex1, s1, m1) {
        let h = h_for(StrengthTag::SectorLead);
        let hit = if let (Some(sigma_ind), Some(sigma_ex), Some(sigma_alpha)) =
            (pt.sigma_industry, pt.sigma_ex_industry, pt.sigma_alpha)
        {
            let i_ok = iv1 >= 1.3_f64.max(0.9 * sigma_ind) * phase_mult * h;
            let s_ok = sv1 >= 2.0_f64.max(0.8 * atr_pct) * phase_mult * h;
            let ex_i_ok = ex_i1 >= 1.0_f64.max(0.8 * sigma_ex) * h;
            let alpha1 = pt.alpha_d1.unwrap_or(sv1 - pt.beta * mv1);
            let alpha_ok = alpha1 >= 1.5_f64.max(1.1 * sigma_alpha) * phase_mult * h;
            let vol_ok = eff_vr.map(|v| v >= 1.15 * h).unwrap_or(true);
            let candle_ok = bar_pos.map(|p| p >= 0.55 * h).unwrap_or(true)
                && !(phase != RadarPhase::Closed && above_vwap == Some(false));
            i_ok && s_ok && ex_i_ok && alpha_ok && vol_ok && candle_ok
        } else {
            iv1 >= 1.5 * phase_mult * h
                && sv1 >= 2.5 * scale * phase_mult * h
                && ex_i1 >= 1.0 * scale * h
                && (sv1 - mv1) >= 1.5 * scale * phase_mult * h
        };
        if hit {
            let vr_note = eff_vr
                .map(|v| format!("，量比{v:.2}"))
                .unwrap_or_default();
            return build(
                Some(StrengthTag::SectorLead),
                format!("板{iv1:+.1}%"),
                format!(
                    "{prefix}{ind_label}走强 {iv1:+.2}%，个股领涨 {sv1:+.2}%（超额 {ex_i1:+.2}%{vr_note}）"
                ),
            );
        }
    }

    // 3. SectorLag (强板掉队, priority 2)
    if input.allow_sector_lag {
        if let (Some(iv1), Some(ex_i1), Some(sv1)) = (i1, pt.ind_ex1, s1) {
            let h = h_for(StrengthTag::SectorLag);
            let hit = if let (Some(sigma_ind), Some(sigma_ex)) =
                (pt.sigma_industry, pt.sigma_ex_industry)
            {
                let corr_ok = pt.ind_corr.map(|c| c >= 0.35).unwrap_or(true);
                let i_strong = iv1 >= 1.8_f64.max(1.2 * sigma_ind) * h;
                let lag_deep = ex_i1 <= -1.8_f64.max(1.1 * sigma_ex) * h;
                let s_weak = sv1 <= 0.5_f64.min(0.3 * atr_pct)
                    && (above_vwap != Some(true) || sv1 <= 0.0);
                corr_ok && i_strong && lag_deep && s_weak
            } else {
                iv1 >= 2.0 * h && ex_i1 <= -2.0 * scale * h && sv1 <= 0.5 * scale
            };
            if hit {
                return build(
                    Some(StrengthTag::SectorLag),
                    format!("板{iv1:+.1}%"),
                    format!(
                        "{prefix}{ind_label}大涨 {iv1:+.2}%，个股 {sv1:+.2}%（跑输 {ex_i1:+.2}%），注意掉队风险"
                    ),
                );
            }
        }
    }

    // 4. SustainedWeak (持续偏弱, priority 1)
    if let (Some(sv1), Some(rs5), Some(rs20)) = (s1, pt.rs5, pt.rs20) {
        let h = h_for(StrengthTag::SustainedWeak);
        let hit = if let Some(sigma_stock) = pt.sigma_stock {
            let below_ma20 = input
                .ma20
                .map(|m| input.close < m)
                .unwrap_or(true);
            let rs20_base = if input.is_etf { -2.5 } else { -4.0 };
            let pct_ok = pt.rs20_pct120.map(|p| p <= 0.20).unwrap_or(true);
            let ex20_ok = rs20 <= rs20_base * h && rs20 <= -1.6 * sigma_stock * h && pct_ok;
            let rs5_floor: f64 = if input.is_etf { 1.2 } else { 2.0 };
            let ex5_ok = rs5 <= -rs5_floor.max(0.9 * sigma_stock) * h;
            let s1_ok = sv1 <= 1.0_f64.min(0.4 * atr_pct);
            let ind_weak = if pt.ind_corr.unwrap_or(1.0) >= 0.35 {
                pt.ind_ex5.map(|e5| e5 <= -1.5 * h).unwrap_or(true)
                    && pt.ind_ex20.map(|e20| e20 <= -3.0 * h).unwrap_or(true)
            } else {
                true
            };
            below_ma20 && ex20_ok && ex5_ok && s1_ok && ind_weak
        } else {
            let ind_weak = pt.ind_ex5.map(|e5| e5 <= -1.5 * scale * h).unwrap_or(true)
                && pt.ind_ex20.map(|e20| e20 <= -3.0 * scale * h).unwrap_or(true);
            rs5 <= -2.5 * scale * h
                && rs20 <= -5.0 * scale * h
                && sv1 <= 1.0 * scale
                && ind_weak
        };
        if hit {
            let tail = if eff_vr.map(|v| v >= 1.3).unwrap_or(false) {
                "放量走弱/超跌，防盲目追空、等右侧企稳"
            } else {
                "缩量持续跑输，弱势格局暂观望"
            };
            let note = match (pt.ind_ex5, pt.ind_ex20) {
                (Some(ex5), Some(ex20)) => format!(
                    "{prefix}近5日相对基准 {rs5:+.1}%（相对{ind_label} {ex5:+.1}%），近20日相对基准 {rs20:+.1}%（相对{ind_label} {ex20:+.1}%），{tail}"
                ),
                _ => format!(
                    "{prefix}近5日相对基准 {rs5:+.1}%，近20日相对基准 {rs20:+.1}%，{tail}"
                ),
            };
            return build(
                Some(StrengthTag::SustainedWeak),
                format!("20日{rs20:+.1}%"),
                note,
            );
        }
    }

    build(None, String::new(), String::new())
}

/// Public wrapper to classify a `StrengthContext` from explicit scalar metrics.
#[allow(clippy::too_many_arguments)]
pub fn classify_strength_context(
    code: &str,
    is_etf: bool,
    stock_d1: Option<f64>,
    market_d1: Option<f64>,
    alpha_d1: Option<f64>,
    rs5: Option<f64>,
    rs20: Option<f64>,
    rs20_pct120: Option<f64>,
    close: f64,
    ma20: Option<f64>,
    atr_pct: Option<f64>,
    industry_name: Option<&str>,
    ind_d1: Option<f64>,
    ind_ex1: Option<f64>,
    ind_ex5: Option<f64>,
    ind_ex20: Option<f64>,
    phase: RadarPhase,
    allow_sector_lag: bool,
    market_up: u32,
    market_down: u32,
    bar_pos: Option<f64>,
    above_vwap: Option<bool>,
    eff_vr: Option<f64>,
    previous_tag: Option<StrengthTag>,
) -> StrengthContext {
    let pt = StrengthPoint {
        alpha_d1,
        rs5,
        rs20,
        rs20_pct120,
        ind_d1,
        ind_ex1,
        ind_ex5,
        ind_ex20,
        ..StrengthPoint::default()
    };
    let input = StrengthClassifyInput {
        code,
        is_etf,
        stock_d1,
        market_d1,
        close,
        ma20,
        atr_pct,
        industry_name,
        phase,
        allow_sector_lag,
        market_up,
        market_down,
        bar_pos,
        above_vwap,
        eff_vr,
        previous_tag,
    };
    classify_strength_context_inner(&pt, &input)
}

/// Strictly causal historical relative strength series aligned by `day_key(&bar.date)`.
#[derive(Debug, Clone)]
pub struct StrengthSeries {
    pub(crate) points: Vec<StrengthPoint>,
}

impl StrengthSeries {
    pub fn empty(len: usize) -> Self {
        Self {
            points: vec![StrengthPoint::default(); len],
        }
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn tag_at(&self, i: usize) -> Option<StrengthTag> {
        self.points.get(i).and_then(|p| p.tag)
    }

    #[allow(dead_code)]
    #[inline]
    pub(crate) fn point(&self, i: usize) -> StrengthPoint {
        self.points.get(i).copied().unwrap_or_default()
    }

    /// Compute strictly causal relative strength series: index `i` ONLY reads `0..=i`.
    pub fn compute(
        stock_bars: &[KLineData],
        bench_bars: Option<&[KLineData]>,
        industry_bars: Option<&[KLineData]>,
        is_etf: bool,
    ) -> Self {
        let n = stock_bars.len();
        if n == 0 {
            return Self { points: Vec::new() };
        }
        let sigma_floor = if is_etf { 0.35 } else { 0.60 };

        let bench_map: Option<HashMap<&str, f64>> = bench_bars.map(|bars| {
            let mut map = HashMap::with_capacity(bars.len());
            for b in bars {
                if b.close.is_finite() && b.close > 0.0 {
                    map.insert(day_key(&b.date), b.close);
                }
            }
            map
        });
        let ind_map: Option<HashMap<&str, f64>> = industry_bars.map(|bars| {
            let mut map = HashMap::with_capacity(bars.len());
            for b in bars {
                if b.close.is_finite() && b.close > 0.0 {
                    map.insert(day_key(&b.date), b.close);
                }
            }
            map
        });

        let mut points = Vec::with_capacity(n);

        // Stock-only rolling 60d returns
        let mut r_stock = [0.0f64; RETURN_WINDOW_DAYS];
        let mut r_stock_len = 0usize;

        // Benchmark-aligned rolling buffers
        let mut aligned_s = [0.0f64; 20];
        let mut aligned_m = [0.0f64; 20];
        let mut aligned_len = 0usize;
        let mut r_pair_s = [0.0f64; RETURN_WINDOW_DAYS];
        let mut r_pair_m = [0.0f64; RETURN_WINDOW_DAYS];
        let mut r_pair_len = 0usize;
        let mut rs5_win = [0.0f64; RS_PERCENTILE_WINDOW];
        let mut rs5_win_len = 0usize;
        let mut rs20_win = [0.0f64; RS_PERCENTILE_WINDOW];
        let mut rs20_win_len = 0usize;

        // Industry-aligned rolling buffers
        let mut ind_aligned_s = [0.0f64; 20];
        let mut ind_aligned_i = [0.0f64; 20];
        let mut ind_aligned_len = 0usize;
        let mut ind_r_s = [0.0f64; RETURN_WINDOW_DAYS];
        let mut ind_r_i = [0.0f64; RETURN_WINDOW_DAYS];
        let mut ind_r_ex = [0.0f64; RETURN_WINDOW_DAYS];
        let mut ind_r_len = 0usize;

        // Inline causal MA20, Wilder ATR14, and prev volume MA5 for daily tag classification
        let mut ma20_sum = 0.0;
        let mut atr_init_sum = 0.0;
        let mut atr14_cur: Option<f64> = None;
        let mut vol_sum5 = 0.0;

        for i in 0..n {
            let b = &stock_bars[i];
            let s_close = b.close;
            let day = day_key(&b.date);

            // MA20
            ma20_sum += s_close;
            if i >= 20 {
                ma20_sum -= stock_bars[i - 20].close;
            }
            let ma20 = (i + 1 >= 20).then_some(ma20_sum / 20.0);

            // Wilder ATR14
            if i >= 1 {
                let tr = true_range(b.high, b.low, stock_bars[i - 1].close);
                if i <= 14 {
                    atr_init_sum += tr;
                    if i == 14 {
                        atr14_cur = Some(atr_init_sum / 14.0);
                    }
                } else if let Some(prev) = atr14_cur {
                    atr14_cur = Some((prev * 13.0 + tr) / 14.0);
                }
            }
            let atr_pct = atr14_cur
                .filter(|&a| a.is_finite() && s_close > 0.0)
                .map(|a| (a / s_close) * 100.0);

            // Prev 5d volume ratio
            let vol_ma5_prev = if i >= 5 {
                Some(vol_sum5 / 5.0)
            } else {
                None
            };
            let eff_vr = vol_ma5_prev
                .filter(|&base| base > 0.0 && b.volume > 0)
                .map(|base| b.volume as f64 / base);
            if i >= 5 {
                vol_sum5 -= stock_bars[i - 5].volume as f64;
            }
            vol_sum5 += b.volume as f64;

            // Stock daily return
            let stock_d1 = if i >= 1 {
                let prev_c = stock_bars[i - 1].close;
                if prev_c.is_finite() && prev_c > 0.0 && s_close.is_finite() && s_close > 0.0 {
                    let rs = ((s_close / prev_c) - 1.0) * 100.0;
                    if rs.is_finite() {
                        push_capped(&mut r_stock, &mut r_stock_len, rs);
                        Some(rs)
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };

            let sigma_stock = if r_stock_len >= MIN_BENCH_RETURN_OBS {
                winsorized_std_buf(&r_stock[..r_stock_len])
                    .map(|v| v.max(sigma_floor))
            } else {
                None
            };

            // Benchmark alignment
            let mut m_d1 = None;
            let mut alpha_d1 = None;
            let mut rs5 = None;
            let mut rs20 = None;
            let mut rs5_pct120 = None;
            let mut rs20_pct120 = None;

            let m_close_opt = bench_map
                .as_ref()
                .and_then(|map| map.get(day).copied())
                .filter(|_| s_close.is_finite() && s_close > 0.0);

            if let Some(m_close) = m_close_opt {
                if aligned_len >= 1 {
                    let prev_s = aligned_s[aligned_len - 1];
                    let prev_m = aligned_m[aligned_len - 1];
                    if prev_s > 0.0 && prev_m > 0.0 {
                        let rs = ((s_close / prev_s) - 1.0) * 100.0;
                        let rm = ((m_close / prev_m) - 1.0) * 100.0;
                        if rs.is_finite() && rm.is_finite() {
                            m_d1 = Some(rm);
                            push_capped(&mut r_pair_s, &mut r_pair_len, rs);
                            push_capped(&mut r_pair_m, &mut r_pair_len, rm);
                        }
                    }
                }

                rs5 = excess_ret_from_aligned(
                    &aligned_s[..aligned_len],
                    &aligned_m[..aligned_len],
                    s_close,
                    m_close,
                    5,
                );
                rs20 = excess_ret_from_aligned(
                    &aligned_s[..aligned_len],
                    &aligned_m[..aligned_len],
                    s_close,
                    m_close,
                    20,
                );

                push_capped(&mut aligned_s, &mut aligned_len, s_close);
                push_capped(&mut aligned_m, &mut aligned_len, m_close);

                if let Some(v) = rs5 {
                    let hist_end = rs5_win_len.min(RS_PERCENTILE_WINDOW - 1);
                    let hist_start = rs5_win_len.saturating_sub(RS_PERCENTILE_WINDOW - 1);
                    rs5_pct120 = percentile_rank_window(&rs5_win[hist_start..hist_start + hist_end], v);
                    push_capped(&mut rs5_win, &mut rs5_win_len, v);
                }
                if let Some(v) = rs20 {
                    let hist_end = rs20_win_len.min(RS_PERCENTILE_WINDOW - 1);
                    let hist_start = rs20_win_len.saturating_sub(RS_PERCENTILE_WINDOW - 1);
                    rs20_pct120 =
                        percentile_rank_window(&rs20_win[hist_start..hist_start + hist_end], v);
                    push_capped(&mut rs20_win, &mut rs20_win_len, v);
                }
            }

            let (sigma_market, beta, sigma_alpha) =
                build_bench_stats(&r_pair_s[..r_pair_len], &r_pair_m[..r_pair_len], sigma_floor);

            if let (Some(rm), true) = (m_d1, r_pair_len >= 1) {
                let rs_last = r_pair_s[r_pair_len - 1];
                alpha_d1 = Some(rs_last - beta * rm);
            }

            // Industry alignment
            let mut ind_d1 = None;
            let mut ind_ex1 = None;
            let mut ind_ex5 = None;
            let mut ind_ex20 = None;
            let i_close_opt = ind_map
                .as_ref()
                .and_then(|map| map.get(day).copied())
                .filter(|_| s_close.is_finite() && s_close > 0.0);

            if let Some(i_close) = i_close_opt {
                if ind_aligned_len >= 1 {
                    let prev_s = ind_aligned_s[ind_aligned_len - 1];
                    let prev_i = ind_aligned_i[ind_aligned_len - 1];
                    if prev_s > 0.0 && prev_i > 0.0 {
                        let rs = ((s_close / prev_s) - 1.0) * 100.0;
                        let ri = ((i_close / prev_i) - 1.0) * 100.0;
                        if rs.is_finite() && ri.is_finite() {
                            let ex = rs - ri;
                            ind_d1 = Some(ri);
                            ind_ex1 = Some(ex);
                            let mut l1 = ind_r_len;
                            let mut l2 = ind_r_len;
                            let mut l3 = ind_r_len;
                            push_capped(&mut ind_r_s, &mut l1, rs);
                            push_capped(&mut ind_r_i, &mut l2, ri);
                            push_capped(&mut ind_r_ex, &mut l3, ex);
                            ind_r_len = l1;
                        }
                    }
                }
                ind_ex5 = excess_ret_from_aligned(
                    &ind_aligned_s[..ind_aligned_len],
                    &ind_aligned_i[..ind_aligned_len],
                    s_close,
                    i_close,
                    5,
                );
                ind_ex20 = excess_ret_from_aligned(
                    &ind_aligned_s[..ind_aligned_len],
                    &ind_aligned_i[..ind_aligned_len],
                    s_close,
                    i_close,
                    20,
                );
                let mut a1 = ind_aligned_len;
                let mut a2 = ind_aligned_len;
                push_capped(&mut ind_aligned_s, &mut a1, s_close);
                push_capped(&mut ind_aligned_i, &mut a2, i_close);
                ind_aligned_len = a1;
            }

            let (ind_corr, sigma_industry, sigma_ex_industry) = build_ind_stats(
                &ind_r_s[..ind_r_len],
                &ind_r_i[..ind_r_len],
                &ind_r_ex[..ind_r_len],
            );

            let mut pt = StrengthPoint {
                sigma_stock,
                sigma_market,
                beta,
                sigma_alpha,
                alpha_d1,
                rs5,
                rs20,
                rs5_pct120,
                rs20_pct120,
                ind_corr,
                ind_d1,
                ind_ex1,
                ind_ex5,
                ind_ex20,
                sigma_industry,
                sigma_ex_industry,
                tag: None,
            };

            let bar_pos = if b.high > b.low && b.high.is_finite() && b.low.is_finite() {
                Some(((s_close - b.low) / (b.high - b.low)).clamp(0.0, 1.0))
            } else {
                None
            };
            let ctx = classify_strength_context_inner(
                &pt,
                &StrengthClassifyInput {
                    code: if is_etf { "sh510300" } else { "sh600000" },
                    is_etf,
                    stock_d1,
                    market_d1: m_d1,
                    close: s_close,
                    ma20,
                    atr_pct,
                    industry_name: None,
                    phase: RadarPhase::Closed,
                    allow_sector_lag: true,
                    market_up: 0,
                    market_down: 0,
                    bar_pos,
                    above_vwap: None,
                    eff_vr,
                    previous_tag: None,
                },
            );
            pt.tag = ctx.tag;
            points.push(pt);
        }

        Self { points }
    }
}

/// Fixed-size O(1) tail state precomputed from completed prior bars (`< today_date`)
/// so every 2s live quote tick computes `StrengthPoint` + `StrengthContext` with zero heap allocations.
#[derive(Debug, Clone)]
pub struct StrengthLiveTail {
    is_etf: bool,
    prev_stock_close: Option<f64>,
    stock_closes_20: [f64; 20],
    stock_closes_len: u8,
    r_stock: [f64; RETURN_WINDOW_DAYS - 1],
    r_stock_len: u8,

    aligned_s: [f64; 20],
    aligned_m: [f64; 20],
    aligned_len: u8,
    r_pair_s: [f64; RETURN_WINDOW_DAYS - 1],
    r_pair_m: [f64; RETURN_WINDOW_DAYS - 1],
    r_pair_len: u8,
    rs5_hist: [f64; RS_PERCENTILE_WINDOW - 1],
    rs5_hist_len: u8,
    rs20_hist: [f64; RS_PERCENTILE_WINDOW - 1],
    rs20_hist_len: u8,

    ind_aligned_s: [f64; 20],
    ind_aligned_i: [f64; 20],
    ind_aligned_len: u8,
    ind_r_s: [f64; RETURN_WINDOW_DAYS - 1],
    ind_r_i: [f64; RETURN_WINDOW_DAYS - 1],
    ind_r_ex: [f64; RETURN_WINDOW_DAYS - 1],
    ind_r_len: u8,
}

impl Default for StrengthLiveTail {
    fn default() -> Self {
        Self {
            is_etf: false,
            prev_stock_close: None,
            stock_closes_20: [0.0; 20],
            stock_closes_len: 0,
            r_stock: [0.0; RETURN_WINDOW_DAYS - 1],
            r_stock_len: 0,
            aligned_s: [0.0; 20],
            aligned_m: [0.0; 20],
            aligned_len: 0,
            r_pair_s: [0.0; RETURN_WINDOW_DAYS - 1],
            r_pair_m: [0.0; RETURN_WINDOW_DAYS - 1],
            r_pair_len: 0,
            rs5_hist: [0.0; RS_PERCENTILE_WINDOW - 1],
            rs5_hist_len: 0,
            rs20_hist: [0.0; RS_PERCENTILE_WINDOW - 1],
            rs20_hist_len: 0,
            ind_aligned_s: [0.0; 20],
            ind_aligned_i: [0.0; 20],
            ind_aligned_len: 0,
            ind_r_s: [0.0; RETURN_WINDOW_DAYS - 1],
            ind_r_i: [0.0; RETURN_WINDOW_DAYS - 1],
            ind_r_ex: [0.0; RETURN_WINDOW_DAYS - 1],
            ind_r_len: 0,
        }
    }
}

impl StrengthLiveTail {
    /// Precompute tail state from already-sorted, deduplicated completed prior bars (`< today_date`).
    pub fn from_prior(
        prior: &[KLineData],
        bench_bars: Option<&[KLineData]>,
        industry_bars: Option<&[KLineData]>,
        is_etf: bool,
    ) -> Self {
        let mut st = Self {
            is_etf,
            ..Self::default()
        };
        if prior.is_empty() {
            return st;
        }

        let bench_map: Option<HashMap<&str, f64>> = bench_bars.map(|bars| {
            let mut map = HashMap::with_capacity(bars.len());
            for b in bars {
                if b.close.is_finite() && b.close > 0.0 {
                    map.insert(day_key(&b.date), b.close);
                }
            }
            map
        });
        let ind_map: Option<HashMap<&str, f64>> = industry_bars.map(|bars| {
            let mut map = HashMap::with_capacity(bars.len());
            for b in bars {
                if b.close.is_finite() && b.close > 0.0 {
                    map.insert(day_key(&b.date), b.close);
                }
            }
            map
        });

        let mut sc_len = 0usize;
        let mut rs_len = 0usize;
        let mut aligned_len = 0usize;
        let mut rpair_len = 0usize;
        let mut rs5_len = 0usize;
        let mut rs20_len = 0usize;
        let mut ind_al_len = 0usize;
        let mut ind_r_len = 0usize;

        for (i, b) in prior.iter().enumerate() {
            let s_close = b.close;
            let day = day_key(&b.date);

            if s_close.is_finite() && s_close > 0.0 {
                push_capped(&mut st.stock_closes_20, &mut sc_len, s_close);
            }

            if i >= 1 {
                let prev_c = prior[i - 1].close;
                if prev_c.is_finite() && prev_c > 0.0 && s_close.is_finite() && s_close > 0.0 {
                    let rs = ((s_close / prev_c) - 1.0) * 100.0;
                    if rs.is_finite() {
                        push_capped(&mut st.r_stock, &mut rs_len, rs);
                    }
                }
            }

            if let Some(m_close) = bench_map
                .as_ref()
                .and_then(|map| map.get(day).copied())
                .filter(|_| s_close.is_finite() && s_close > 0.0)
            {
                if aligned_len >= 1 {
                    let prev_s = st.aligned_s[aligned_len - 1];
                    let prev_m = st.aligned_m[aligned_len - 1];
                    if prev_s > 0.0 && prev_m > 0.0 {
                        let rs = ((s_close / prev_s) - 1.0) * 100.0;
                        let rm = ((m_close / prev_m) - 1.0) * 100.0;
                        if rs.is_finite() && rm.is_finite() {
                            let mut l1 = rpair_len;
                            let mut l2 = rpair_len;
                            push_capped(&mut st.r_pair_s, &mut l1, rs);
                            push_capped(&mut st.r_pair_m, &mut l2, rm);
                            rpair_len = l1;
                        }
                    }
                }

                let rs5 = excess_ret_from_aligned(
                    &st.aligned_s[..aligned_len],
                    &st.aligned_m[..aligned_len],
                    s_close,
                    m_close,
                    5,
                );
                let rs20 = excess_ret_from_aligned(
                    &st.aligned_s[..aligned_len],
                    &st.aligned_m[..aligned_len],
                    s_close,
                    m_close,
                    20,
                );

                let mut al1 = aligned_len;
                let mut al2 = aligned_len;
                push_capped(&mut st.aligned_s, &mut al1, s_close);
                push_capped(&mut st.aligned_m, &mut al2, m_close);
                aligned_len = al1;

                if let Some(v) = rs5 {
                    push_capped(&mut st.rs5_hist, &mut rs5_len, v);
                }
                if let Some(v) = rs20 {
                    push_capped(&mut st.rs20_hist, &mut rs20_len, v);
                }
            }

            if let Some(i_close) = ind_map
                .as_ref()
                .and_then(|map| map.get(day).copied())
                .filter(|_| s_close.is_finite() && s_close > 0.0)
            {
                if ind_al_len >= 1 {
                    let prev_s = st.ind_aligned_s[ind_al_len - 1];
                    let prev_i = st.ind_aligned_i[ind_al_len - 1];
                    if prev_s > 0.0 && prev_i > 0.0 {
                        let rs = ((s_close / prev_s) - 1.0) * 100.0;
                        let ri = ((i_close / prev_i) - 1.0) * 100.0;
                        if rs.is_finite() && ri.is_finite() {
                            let mut l1 = ind_r_len;
                            let mut l2 = ind_r_len;
                            let mut l3 = ind_r_len;
                            push_capped(&mut st.ind_r_s, &mut l1, rs);
                            push_capped(&mut st.ind_r_i, &mut l2, ri);
                            push_capped(&mut st.ind_r_ex, &mut l3, rs - ri);
                            ind_r_len = l1;
                        }
                    }
                }
                let mut a1 = ind_al_len;
                let mut a2 = ind_al_len;
                push_capped(&mut st.ind_aligned_s, &mut a1, s_close);
                push_capped(&mut st.ind_aligned_i, &mut a2, i_close);
                ind_al_len = a1;
            }
        }

        let last_c = prior.last().map(|b| b.close).filter(|v| v.is_finite() && *v > 0.0);
        st.prev_stock_close = last_c;
        st.stock_closes_len = sc_len as u8;
        st.r_stock_len = rs_len as u8;
        st.aligned_len = aligned_len as u8;
        st.r_pair_len = rpair_len as u8;
        st.rs5_hist_len = rs5_len as u8;
        st.rs20_hist_len = rs20_len as u8;
        st.ind_aligned_len = ind_al_len as u8;
        st.ind_r_len = ind_r_len as u8;
        st
    }

    /// Evaluate live `(StrengthPoint, StrengthContext)` in strict O(1) with zero heap allocations
    /// for indicator math (only allocating Strings inside the returned `StrengthContext`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn eval_live(
        &self,
        code: &str,
        quote: &Quote,
        ma20: Option<f64>,
        atr_pct: Option<f64>,
        eff_vr: Option<f64>,
        above_vwap: Option<bool>,
        benchmark_live_pct: Option<f64>,
        industry_name: Option<&str>,
        industry_live_pct: Option<f64>,
        industry_d5: Option<f64>,
        industry_d20: Option<f64>,
        phase: RadarPhase,
        allow_sector_lag: bool,
        market_up: u32,
        market_down: u32,
        previous_tag: Option<StrengthTag>,
    ) -> (StrengthPoint, StrengthContext) {
        let sigma_floor = if self.is_etf { 0.35 } else { 0.60 };
        let close = quote.price;
        let high = if quote.high > 0.0 {
            quote.high.max(close)
        } else {
            close
        };
        let low = if quote.low > 0.0 {
            quote.low.min(close)
        } else {
            close
        };
        let bar_pos = (high > low && high.is_finite() && low.is_finite())
            .then(|| ((close - low) / (high - low)).clamp(0.0, 1.0));

        // Stock daily return & 60d sigma_stock
        let stock_d1 = self.prev_stock_close.and_then(|pc| {
            if pc > 0.0 && close.is_finite() && close > 0.0 {
                let r = ((close / pc) - 1.0) * 100.0;
                r.is_finite().then_some(r)
            } else {
                None
            }
        });
        let mut rs_buf = [0.0f64; RETURN_WINDOW_DAYS];
        let mut rs_len = self.r_stock_len as usize;
        rs_buf[..rs_len].copy_from_slice(&self.r_stock[..rs_len]);
        if let Some(r) = stock_d1 {
            push_capped(&mut rs_buf, &mut rs_len, r);
        }
        let sigma_stock = (rs_len >= MIN_BENCH_RETURN_OBS)
            .then(|| winsorized_std_buf(&rs_buf[..rs_len]).map(|v| v.max(sigma_floor)))
            .flatten();

        // Benchmark live step
        let m1 = clean_opt_pct(benchmark_live_pct);
        let mut rps_buf = [0.0f64; RETURN_WINDOW_DAYS];
        let mut rpm_buf = [0.0f64; RETURN_WINDOW_DAYS];
        let mut rp_len = self.r_pair_len as usize;
        rps_buf[..rp_len].copy_from_slice(&self.r_pair_s[..rp_len]);
        rpm_buf[..rp_len].copy_from_slice(&self.r_pair_m[..rp_len]);

        let mut rs5 = None;
        let mut rs20 = None;
        let mut rs5_pct120 = None;
        let mut rs20_pct120 = None;
        let mut has_pair_live = false;
        let al_len = self.aligned_len as usize;
        if let Some(rm) = m1 {
            if al_len >= 1 && close.is_finite() && close > 0.0 {
                let prev_s = self.aligned_s[al_len - 1];
                let prev_m = self.aligned_m[al_len - 1];
                if prev_s > 0.0 && prev_m > 0.0 {
                    let live_m_close = prev_m * (1.0 + rm / 100.0);
                    let rs = ((close / prev_s) - 1.0) * 100.0;
                    if rs.is_finite() && live_m_close.is_finite() && live_m_close > 0.0 {
                        let mut l1 = rp_len;
                        let mut l2 = rp_len;
                        push_capped(&mut rps_buf, &mut l1, rs);
                        push_capped(&mut rpm_buf, &mut l2, rm);
                        rp_len = l1;
                        has_pair_live = true;
                        rs5 = excess_ret_from_aligned(
                            &self.aligned_s[..al_len],
                            &self.aligned_m[..al_len],
                            close,
                            live_m_close,
                            5,
                        );
                        rs20 = excess_ret_from_aligned(
                            &self.aligned_s[..al_len],
                            &self.aligned_m[..al_len],
                            close,
                            live_m_close,
                            20,
                        );
                        if let Some(v) = rs5 {
                            rs5_pct120 = percentile_rank_window(
                                &self.rs5_hist[..self.rs5_hist_len as usize],
                                v,
                            );
                        }
                        if let Some(v) = rs20 {
                            rs20_pct120 = percentile_rank_window(
                                &self.rs20_hist[..self.rs20_hist_len as usize],
                                v,
                            );
                        }
                    }
                }
            }
        }

        let (sigma_market, beta, sigma_alpha) =
            build_bench_stats(&rps_buf[..rp_len], &rpm_buf[..rp_len], sigma_floor);
        let alpha_d1 = match (m1, has_pair_live) {
            (Some(rm), true) if rp_len >= 1 => Some(rps_buf[rp_len - 1] - beta * rm),
            (Some(rm), false) => stock_d1.map(|rs| rs - beta * rm),
            _ => None,
        };

        // Industry live step
        let i1 = clean_opt_pct(industry_live_pct);
        let mut irs_buf = [0.0f64; RETURN_WINDOW_DAYS];
        let mut iri_buf = [0.0f64; RETURN_WINDOW_DAYS];
        let mut irex_buf = [0.0f64; RETURN_WINDOW_DAYS];
        let mut ir_len = self.ind_r_len as usize;
        irs_buf[..ir_len].copy_from_slice(&self.ind_r_s[..ir_len]);
        iri_buf[..ir_len].copy_from_slice(&self.ind_r_i[..ir_len]);
        irex_buf[..ir_len].copy_from_slice(&self.ind_r_ex[..ir_len]);

        let mut ind_d1 = None;
        let mut ind_ex1 = None;
        let mut ind_ex5 = None;
        let mut ind_ex20 = None;
        let ia_len = self.ind_aligned_len as usize;
        let sc_len = self.stock_closes_len as usize;

        if let Some(ri) = i1 {
            ind_d1 = Some(ri);
            if ia_len >= 1 && close.is_finite() && close > 0.0 {
                let prev_s = self.ind_aligned_s[ia_len - 1];
                let prev_i = self.ind_aligned_i[ia_len - 1];
                if prev_s > 0.0 && prev_i > 0.0 {
                    let live_i_close = prev_i * (1.0 + ri / 100.0);
                    let rs = ((close / prev_s) - 1.0) * 100.0;
                    if rs.is_finite() && live_i_close.is_finite() && live_i_close > 0.0 {
                        let ex = rs - ri;
                        ind_ex1 = Some(ex);
                        let mut l1 = ir_len;
                        let mut l2 = ir_len;
                        let mut l3 = ir_len;
                        push_capped(&mut irs_buf, &mut l1, rs);
                        push_capped(&mut iri_buf, &mut l2, ri);
                        push_capped(&mut irex_buf, &mut l3, ex);
                        ir_len = l1;
                        ind_ex5 = excess_ret_from_aligned(
                            &self.ind_aligned_s[..ia_len],
                            &self.ind_aligned_i[..ia_len],
                            close,
                            live_i_close,
                            5,
                        );
                        ind_ex20 = excess_ret_from_aligned(
                            &self.ind_aligned_s[..ia_len],
                            &self.ind_aligned_i[..ia_len],
                            close,
                            live_i_close,
                            20,
                        );
                    }
                }
            } else {
                ind_ex1 = stock_d1.map(|rs| rs - ri);
            }
        }

        // Caller-provided live 5d/20d industry returns override historical alignment when available
        if let Some(id5) = clean_opt_pct(industry_d5) {
            if sc_len >= 5 && close.is_finite() && close > 0.0 {
                let s0 = self.stock_closes_20[sc_len - 5];
                if s0 > 0.0 {
                    ind_ex5 = Some(((close / s0) - 1.0) * 100.0 - id5);
                }
            }
        }
        if let Some(id20) = clean_opt_pct(industry_d20) {
            if sc_len >= 20 && close.is_finite() && close > 0.0 {
                let s0 = self.stock_closes_20[sc_len - 20];
                if s0 > 0.0 {
                    ind_ex20 = Some(((close / s0) - 1.0) * 100.0 - id20);
                }
            }
        }

        let (ind_corr, sigma_industry, sigma_ex_industry) =
            build_ind_stats(&irs_buf[..ir_len], &iri_buf[..ir_len], &irex_buf[..ir_len]);

        let mut pt = StrengthPoint {
            sigma_stock,
            sigma_market,
            beta,
            sigma_alpha,
            alpha_d1,
            rs5,
            rs20,
            rs5_pct120,
            rs20_pct120,
            ind_corr,
            ind_d1,
            ind_ex1,
            ind_ex5,
            ind_ex20,
            sigma_industry,
            sigma_ex_industry,
            tag: None,
        };

        let ctx = classify_strength_context_inner(
            &pt,
            &StrengthClassifyInput {
                code,
                is_etf: self.is_etf,
                stock_d1,
                market_d1: m1,
                close,
                ma20,
                atr_pct,
                industry_name,
                phase,
                allow_sector_lag,
                market_up,
                market_down,
                bar_pos,
                above_vwap,
                eff_vr,
                previous_tag,
            },
        );
        pt.tag = ctx.tag;
        (pt, ctx)
    }
}

/// Compute forward 5-day event outcomes for each `StrengthTag` with a 5-bar per-tag cooldown.
pub fn compute_strength_event_stats(
    bars: &[KLineData],
    series: &StrengthSeries,
    eval_start: usize,
) -> Vec<StrengthEventStat> {
    let end = bars.len().min(series.len()).saturating_sub(5);
    StrengthTag::ALL
        .iter()
        .map(|&tag| {
            let mut count = 0usize;
            let mut wins = 0usize;
            let mut sum_ret = 0.0f64;
            let mut last_event: Option<usize> = None;

            if eval_start < end {
                for i in eval_start..end {
                    if series.tag_at(i) != Some(tag) {
                        continue;
                    }
                    let cooled = last_event.map(|prev| i >= prev + 5).unwrap_or(true);
                    if !cooled {
                        continue;
                    }
                    let entry = bars[i].close;
                    let exit = bars[i + 5].close;
                    if entry.is_finite() && exit.is_finite() && entry > 0.0 {
                        let ret = ((exit / entry) - 1.0) * 100.0;
                        if ret.is_finite() {
                            count += 1;
                            sum_ret += ret;
                            if ret > 0.0 {
                                wins += 1;
                            }
                            last_event = Some(i);
                        }
                    }
                }
            }

            StrengthEventStat {
                tag,
                label: tag.label().to_string(),
                count,
                win_rate_5d: if count > 0 {
                    round2((wins as f64 / count as f64) * 100.0)
                } else {
                    0.0
                },
                avg_return_5d: if count > 0 {
                    round2(sum_ret / count as f64)
                } else {
                    0.0
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_bar(date: &str, close: f64, volume: u64) -> KLineData {
        KLineData {
            date: date.to_string(),
            open: close * 0.996,
            high: close * 1.01,
            low: close * 0.99,
            close,
            volume,
            turnover: close * volume as f64,
        }
    }

    fn make_series_pair(n: usize) -> (Vec<KLineData>, Vec<KLineData>, Vec<KLineData>) {
        let mut stock = Vec::with_capacity(n);
        let mut bench = Vec::with_capacity(n);
        let mut ind = Vec::with_capacity(n);
        let mut sp = 100.0f64;
        let mut mp = 3000.0f64;
        let mut ip = 1000.0f64;
        for i in 0..n {
            let y = 2025 + (i / 250);
            let rem = i % 250;
            let m = 1 + (rem / 21);
            let d = 1 + (rem % 21);
            let date = format!("{y:04}-{:02}-{:02}", m.min(12), d.min(28));
            let rm = ((i as f64) * 0.37).sin() * 0.012;
            let ri = rm * 1.05 + ((i as f64) * 0.21).cos() * 0.008;
            let rs = rm * 1.15 + ((i as f64) * 0.19).sin() * 0.015;
            mp *= 1.0 + rm;
            ip *= 1.0 + ri;
            sp *= 1.0 + rs;
            stock.push(mk_bar(&date, sp, 1_000_000 + (i as u64 % 5) * 120_000));
            bench.push(mk_bar(&date, mp, 20_000_000));
            ind.push(mk_bar(&date, ip, 8_000_000));
        }
        (stock, bench, ind)
    }

    fn assert_opt_close(a: Option<f64>, b: Option<f64>, label: &str) {
        match (a, b) {
            (Some(x), Some(y)) => assert!(
                (x - y).abs() < 1e-10,
                "{label}: {x} vs {y}"
            ),
            (None, None) => {}
            _ => panic!("{label}: {a:?} vs {b:?}"),
        }
    }

    #[test]
    fn strength_series_is_strictly_causal() {
        let (mut stock, mut bench, mut ind) = make_series_pair(180);
        let cut = 120;
        let trunc_series = StrengthSeries::compute(
            &stock[..=cut],
            Some(&bench[..=cut]),
            Some(&ind[..=cut]),
            false,
        );

        // Dramatically mutate future bars > cut
        for i in (cut + 1)..stock.len() {
            stock[i].close *= 0.4;
            stock[i].high *= 0.4;
            stock[i].low *= 0.4;
            bench[i].close *= 1.8;
            ind[i].close *= 2.2;
        }
        let full_series =
            StrengthSeries::compute(&stock, Some(&bench), Some(&ind), false);

        for i in 0..=cut {
            let a = trunc_series.point(i);
            let b = full_series.point(i);
            assert_opt_close(a.sigma_stock, b.sigma_stock, &format!("sigma_stock[{i}]"));
            assert_opt_close(a.sigma_market, b.sigma_market, &format!("sigma_market[{i}]"));
            assert!((a.beta - b.beta).abs() < 1e-10, "beta[{i}]");
            assert_opt_close(a.sigma_alpha, b.sigma_alpha, &format!("sigma_alpha[{i}]"));
            assert_opt_close(a.alpha_d1, b.alpha_d1, &format!("alpha_d1[{i}]"));
            assert_opt_close(a.rs5, b.rs5, &format!("rs5[{i}]"));
            assert_opt_close(a.rs20, b.rs20, &format!("rs20[{i}]"));
            assert_opt_close(a.rs5_pct120, b.rs5_pct120, &format!("rs5_pct120[{i}]"));
            assert_opt_close(a.rs20_pct120, b.rs20_pct120, &format!("rs20_pct120[{i}]"));
            assert_opt_close(a.ind_corr, b.ind_corr, &format!("ind_corr[{i}]"));
            assert_opt_close(a.ind_d1, b.ind_d1, &format!("ind_d1[{i}]"));
            assert_opt_close(a.ind_ex1, b.ind_ex1, &format!("ind_ex1[{i}]"));
            assert_opt_close(a.ind_ex5, b.ind_ex5, &format!("ind_ex5[{i}]"));
            assert_opt_close(a.ind_ex20, b.ind_ex20, &format!("ind_ex20[{i}]"));
            assert_eq!(a.tag, b.tag, "tag[{i}]");
        }
    }

    #[test]
    fn strength_live_tail_matches_full_series() {
        let (stock, bench, ind) = make_series_pair(180);
        let last = stock.len() - 1;
        let prior_s = &stock[..last];
        let prior_b = &bench[..last];
        let prior_i = &ind[..last];
        let live_bar = &stock[last];
        let prev_s = prior_s.last().unwrap().close;
        let prev_b = prior_b.last().unwrap().close;
        let prev_i = prior_i.last().unwrap().close;

        let m1 = ((bench[last].close / prev_b) - 1.0) * 100.0;
        let i1 = ((ind[last].close / prev_i) - 1.0) * 100.0;
        let quote = Quote {
            code: "sh600519".into(),
            market: "CN".into(),
            name: "test".into(),
            price: live_bar.close,
            change: live_bar.close - prev_s,
            change_pct: ((live_bar.close / prev_s) - 1.0) * 100.0,
            open: live_bar.open,
            high: live_bar.high,
            low: live_bar.low,
            volume: live_bar.volume,
            turnover: live_bar.turnover,
            turnover_rate: None,
            timestamp: 1_765_000_000,
        };

        let full = StrengthSeries::compute(&stock, Some(&bench), Some(&ind), false);
        let expected = full.point(last);

        let full_ind = super::super::indicators::IndicatorSeries::compute(&stock);
        let ma20_last = Some(stock[last - 19..=last].iter().map(|b| b.close).sum::<f64>() / 20.0);
        let atr_pct_last = full_ind.atr14[last].map(|a| (a / stock[last].close) * 100.0);
        let vr5_last = Some(
            stock[last].volume as f64
                / (stock[last - 5..last].iter().map(|b| b.volume as f64).sum::<f64>() / 5.0),
        );
        let tail = StrengthLiveTail::from_prior(prior_s, Some(prior_b), Some(prior_i), false);
        let (actual, ctx) = tail.eval_live(
            "sh600519",
            &quote,
            ma20_last,
            atr_pct_last,
            vr5_last,
            None,
            Some(m1),
            None,
            Some(i1),
            None,
            None,
            RadarPhase::Closed,
            true,
            0,
            0,
            None,
        );

        assert_opt_close(actual.sigma_stock, expected.sigma_stock, "sigma_stock");
        assert_opt_close(actual.sigma_market, expected.sigma_market, "sigma_market");
        assert!((actual.beta - expected.beta).abs() < 1e-10, "beta");
        assert_opt_close(actual.sigma_alpha, expected.sigma_alpha, "sigma_alpha");
        assert_opt_close(actual.alpha_d1, expected.alpha_d1, "alpha_d1");
        assert_opt_close(actual.rs5, expected.rs5, "rs5");
        assert_opt_close(actual.rs20, expected.rs20, "rs20");
        assert_opt_close(actual.rs5_pct120, expected.rs5_pct120, "rs5_pct120");
        assert_opt_close(actual.rs20_pct120, expected.rs20_pct120, "rs20_pct120");
        assert_opt_close(actual.ind_corr, expected.ind_corr, "ind_corr");
        assert_opt_close(actual.ind_d1, expected.ind_d1, "ind_d1");
        assert_opt_close(actual.ind_ex1, expected.ind_ex1, "ind_ex1");
        assert_opt_close(actual.ind_ex5, expected.ind_ex5, "ind_ex5");
        assert_opt_close(actual.ind_ex20, expected.ind_ex20, "ind_ex20");
        assert_eq!(actual.tag, expected.tag, "tag");
        assert_eq!(ctx.tag, expected.tag, "ctx.tag");
    }

    #[test]
    fn classifies_all_four_objective_states_with_metadata() {
        let base_pt = StrengthPoint {
            sigma_stock: Some(2.0),
            sigma_market: Some(1.0),
            beta: 1.0,
            sigma_alpha: Some(1.2),
            alpha_d1: Some(2.2),
            rs5: Some(2.0),
            rs20: Some(4.0),
            rs5_pct120: Some(0.8),
            rs20_pct120: Some(0.8),
            ind_corr: Some(0.7),
            ind_d1: Some(0.2),
            ind_ex1: Some(0.6),
            ind_ex5: Some(1.0),
            ind_ex20: Some(2.0),
            sigma_industry: Some(1.4),
            sigma_ex_industry: Some(1.3),
            tag: None,
        };
        let mk_input = |s1, m1, phase, allow_lag, close| StrengthClassifyInput {
            code: "sh600519",
            is_etf: false,
            stock_d1: Some(s1),
            market_d1: Some(m1),
            close,
            ma20: Some(100.0),
            atr_pct: Some(2.5),
            industry_name: Some("白酒"),
            phase,
            allow_sector_lag: allow_lag,
            market_up: 2000,
            market_down: 2000,
            bar_pos: Some(0.75),
            above_vwap: Some(true),
            eff_vr: Some(1.4),
            previous_tag: None,
        };

        // CounterStrong
        let cs = classify_strength_context_inner(&base_pt, &mk_input(0.8, -1.4, RadarPhase::Closed, true, 102.0));
        assert_eq!(cs.tag, Some(StrengthTag::CounterStrong));
        assert_eq!(cs.label, "逆势抗跌");
        assert_eq!(cs.short_tag, "逆势");
        assert_eq!(cs.tone, "up");
        assert_eq!(StrengthTag::CounterStrong.priority(), 4);

        // SectorLead
        let lead_pt = StrengthPoint {
            alpha_d1: Some(3.0),
            ind_d1: Some(2.4),
            ind_ex1: Some(1.6),
            ..base_pt
        };
        let lead = classify_strength_context_inner(&lead_pt, &mk_input(4.0, 0.8, RadarPhase::Closed, true, 104.0));
        assert_eq!(lead.tag, Some(StrengthTag::SectorLead));
        assert_eq!(lead.label, "主线共振");
        assert_eq!(lead.short_tag, "共振");
        assert_eq!(StrengthTag::SectorLead.priority(), 3);

        // SectorLag
        let lag_pt = StrengthPoint {
            alpha_d1: Some(-1.0),
            ind_d1: Some(3.0),
            ind_ex1: Some(-3.5),
            ..base_pt
        };
        let lag = classify_strength_context_inner(
            &lag_pt,
            &StrengthClassifyInput {
                above_vwap: Some(false),
                ..mk_input(-0.5, 0.5, RadarPhase::Intraday, true, 99.0)
            },
        );
        assert_eq!(lag.tag, Some(StrengthTag::SectorLag));
        assert_eq!(lag.label, "强板掉队");
        assert_eq!(lag.short_tag, "掉队");
        assert_eq!(lag.tone, "down");
        assert_eq!(StrengthTag::SectorLag.priority(), 2);

        // SustainedWeak
        let weak_pt = StrengthPoint {
            alpha_d1: Some(-1.0),
            rs5: Some(-4.0),
            rs20: Some(-8.0),
            rs20_pct120: Some(0.10),
            ind_d1: Some(0.2),
            ind_ex1: Some(-0.8),
            ind_ex5: Some(-2.5),
            ind_ex20: Some(-5.0),
            ..base_pt
        };
        let weak = classify_strength_context_inner(&weak_pt, &mk_input(-0.8, 0.2, RadarPhase::Closed, true, 92.0));
        assert_eq!(weak.tag, Some(StrengthTag::SustainedWeak));
        assert_eq!(weak.label, "持续偏弱");
        assert_eq!(weak.short_tag, "偏弱");
        assert_eq!(weak.tone, "weak");
        assert_eq!(StrengthTag::SustainedWeak.priority(), 1);
    }

    #[test]
    fn event_stats_enforces_five_bar_cooldown() {
        let mut bars = Vec::new();
        for i in 0..25 {
            bars.push(mk_bar(&format!("2026-01-{:02}", i + 1), 100.0 + i as f64, 1_000_000));
        }
        let mut series = StrengthSeries::empty(25);
        // Streak of 6 consecutive CounterStrong bars at indices 5..=10
        // Cooldown of 5 bars -> counts index 5 (exit 10) and index 10 (exit 15) only!
        for i in 5..=10 {
            series.points[i].tag = Some(StrengthTag::CounterStrong);
        }
        let stats = compute_strength_event_stats(&bars, &series, 0);
        let cs = stats.iter().find(|s| s.tag == StrengthTag::CounterStrong).unwrap();
        assert_eq!(cs.count, 2);
        assert!((cs.win_rate_5d - 100.0).abs() < 1e-9);
        assert!(cs.avg_return_5d > 0.0);
    }
}
