//! Strictly causal 1-minute intraday microstructure radar for the unified
//! 「趋势分时回调」 strategy.
//!
//! Every detector operates exclusively on today's bars (`day_key(&b.time) == today_date`)
//! up to the latest received minute bar — zero future bars are ever inspected.

use serde::{Deserialize, Serialize};
use crate::domain::MinuteData;
use super::regime::day_key;

/// Strictly causal intraday pattern snapshot derived from today's 1-minute bars.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntradayPatternSnapshot {
    pub latest_hhmm: Option<u32>,
    pub day_open: Option<f64>,
    pub day_high: Option<f64>,
    pub day_low: Option<f64>,
    pub pos_in_day_range: Option<f64>,
    pub above_vwap_streak_mins: u16,
    pub below_vwap_streak_mins: u16,
    pub max_surge_above_vwap_pct: f64,
    pub vwap_fade_trim_ready: bool,
    /// Running cumulative VWAP for today's session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vwap: Option<f64>,
    /// Number of valid today 1-minute bars analyzed.
    #[serde(default)]
    pub bar_count: usize,
    /// Latest 60-minute window holds strongly above rising VWAP without chasing near limit-up.
    #[serde(default)]
    pub vwap_1h_uptrend: bool,
    /// Whether a qualifying 1-hour VWAP uptrend already occurred earlier today.
    #[serde(default)]
    pub vwap_1h_triggered_today: bool,
    /// Trailing consecutive bars holding at/above `vwap * 0.9985`.
    #[serde(default)]
    pub vwap_1h_minutes: u16,
    /// After an earlier 1-hour VWAP uptrend, pulled back to VWAP and held >= 10 bars.
    #[serde(default)]
    pub vwap_1h_retest_held: bool,
    /// Distinct same-day tests of `support_ma` (separated by >= 25 bars) that held and recovered.
    #[serde(default)]
    pub support_hold_count: u8,
    /// Whether `support_hold_count >= 2` and the latest test low >= prior test low * 0.995.
    #[serde(default)]
    pub support_higher_lows: bool,
    /// Heavy-volume spike that reversed sharply from intraday peak (overhead supply trap).
    #[serde(default)]
    pub rally_vol_trap: bool,
    /// Heavy-volume late-session breakdown hitting intraday lows without stabilizing.
    #[serde(default)]
    pub late_new_low_dump: bool,
    /// Sustained ~60-minute downward drift below live MA5 and VWAP (trim signal).
    #[serde(default)]
    pub sustained_drop_1h_below_ma5: bool,
    /// Sustained ~60-minute downward drift below live MA10 and VWAP (exit signal).
    #[serde(default)]
    pub sustained_drop_1h_below_ma10: bool,
    /// Current trailing consecutive minutes below live MA5 & VWAP.
    #[serde(default)]
    pub weak_below_ma5_mins: u16,
    /// Current trailing consecutive minutes below live MA10 & VWAP.
    #[serde(default)]
    pub weak_below_ma10_mins: u16,
    /// Intraday surge >= +3% and >= +1.2% above VWAP that later broke below VWAP.
    #[serde(default)]
    pub reverse_t_high_sell: bool,
}

/// Compute volume-weighted average price (VWAP) strictly for bars matching `today_date` (`YYYY-MM-DD`).
///
/// Intraday minute APIs return a multi-day rolling window; filtering by `day_key(&b.time) == today_date`
/// prevents yesterday's session from polluting today's VWAP.
pub fn compute_intraday_vwap(bars: &[MinuteData], today_date: &str) -> Option<f64> {
    let mut sum_pv = 0.0_f64;
    let mut sum_v = 0.0_f64;
    for b in bars {
        if day_key(&b.time) != today_date {
            continue;
        }
        if b.price.is_finite() && b.price > 0.0 && b.volume > 0 {
            let v = b.volume as f64;
            sum_pv += b.price * v;
            sum_v += v;
        }
    }
    (sum_v > 0.0).then_some(sum_pv / sum_v)
}

/// Index return and VWAP position, using only today’s valid prices.
pub fn compute_index_intraday_status(
    bars: &[MinuteData],
    today_date: &str,
    prev_close: f64,
) -> Option<(f64, bool)> {
    if !prev_close.is_finite() || prev_close <= 0.0 {
        return None;
    }
    let latest = bars
        .iter()
        .rev()
        .find(|b| day_key(&b.time) == today_date && b.price.is_finite() && b.price > 0.0)?;
    let vwap = compute_intraday_vwap(bars, today_date).or_else(|| {
        (latest.avg_price.is_finite() && latest.avg_price > 0.0).then_some(latest.avg_price)
    })?;
    Some((
        (latest.price / prev_close - 1.0) * 100.0,
        latest.price >= vwap,
    ))
}

#[inline]
fn parse_hhmm(time: &str) -> Option<u32> {
    let bytes = time.as_bytes();
    // Expect "... HH:mm"
    if bytes.len() < 5 {
        return None;
    }
    let tail = &bytes[bytes.len() - 5..];
    if tail[2] != b':' {
        return None;
    }
    if !(tail[0].is_ascii_digit()
        && tail[1].is_ascii_digit()
        && tail[3].is_ascii_digit()
        && tail[4].is_ascii_digit())
    {
        return None;
    }
    let hh = ((tail[0] - b'0') as u32) * 10 + (tail[1] - b'0') as u32;
    let mm = ((tail[3] - b'0') as u32) * 10 + (tail[4] - b'0') as u32;
    Some(hh * 100 + mm)
}

#[inline]
fn bar_low_px(b: &MinuteData) -> f64 {
    if b.low.is_finite() && b.low > 0.0 {
        b.low.min(b.price)
    } else {
        b.price
    }
}

#[inline]
fn bar_high_px(b: &MinuteData) -> f64 {
    if b.high.is_finite() && b.high > 0.0 {
        b.high.max(b.price)
    } else {
        b.price
    }
}

#[inline]
fn trailing_sum(closes: &[f64], need: usize) -> Option<f64> {
    if closes.len() < need {
        return None;
    }
    let slice = &closes[closes.len() - need..];
    if slice.iter().all(|v| v.is_finite() && *v > 0.0) {
        Some(slice.iter().sum())
    } else {
        None
    }
}

fn eval_sustained_drop_below_ma(
    prices: &[f64],
    vwaps: &[f64],
    prev_sum: Option<f64>,
    period: usize,
) -> (bool, u16) {
    let Some(sum_prev) = prev_sum else {
        return (false, 0);
    };
    let n = prices.len();
    if n == 0 {
        return (false, 0);
    }
    let pf = period as f64;
    let live_ma = |px: f64| (sum_prev + px) / pf;

    // Trailing consecutive weak minutes below live MA & VWAP
    let mut weak_mins = 0u16;
    for k in (0..n).rev() {
        let px = prices[k];
        if px < live_ma(px) && px <= vwaps[k] * 1.001 {
            weak_mins = weak_mins.saturating_add(1);
        } else {
            break;
        }
    }

    // Only flag sustained drop while latest price remains below live MA
    let latest_px = prices[n - 1];
    if n < 60 || latest_px >= live_ma(latest_px) {
        return (false, weak_mins);
    }

    // Only the latest hour can confirm an exit. A recovered morning selloff
    // cannot authorize a fresh exit on one weak tick in the afternoon.
    let start = n - 60;
    let early_max = prices[start..start + 10].iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let avg1 = prices[start..start + 30].iter().sum::<f64>() / 30.0;
    let avg2 = prices[start + 30..].iter().sum::<f64>() / 30.0;
    let below_vwap_count = (start..n).filter(|&k| prices[k] <= vwaps[k] * 1.002).count();
    let triggered = latest_px <= vwaps[n - 1] * 1.001
        && latest_px <= early_max * 0.990
        && avg2 < avg1 * 0.997
        && below_vwap_count >= 42
        && prices[n - 30..].iter().all(|&p| p < live_ma(p));

    (triggered, weak_mins)
}

/// Analyze today's 1-minute `MinuteData` bars strictly causally.
///
/// - `prev_close`: previous completed daily close (for % gain checks).
/// - `support_ma`: daily support MA price (MA10/MA20/MA30) for intraday test counting.
/// - `prev_closes_for_ma5`: last 4 completed daily closes (for dynamic live MA5).
/// - `prev_closes_for_ma10`: last 9 completed daily closes (for dynamic live MA10).
/// - `vol_ratio`: current intraday volume ratio (same-minute compare or progress-adjusted).
pub fn analyze_intraday_patterns(
    bars: &[MinuteData],
    today_date: &str,
    prev_close: f64,
    support_ma: Option<f64>,
    prev_closes_for_ma5: &[f64],
    prev_closes_for_ma10: &[f64],
    vol_ratio: Option<f64>,
) -> IntradayPatternSnapshot {
    let today_bars: Vec<&MinuteData> = bars
        .iter()
        .filter(|b| day_key(&b.time) == today_date && b.price.is_finite() && b.price > 0.0)
        .collect();
    let n = today_bars.len();
    if n == 0 {
        return IntradayPatternSnapshot::default();
    }

    let mut prices = Vec::with_capacity(n);
    let mut highs = Vec::with_capacity(n);
    let mut lows = Vec::with_capacity(n);
    let mut vols = Vec::with_capacity(n);
    let mut vwaps = Vec::with_capacity(n);

    let mut sum_pv = 0.0_f64;
    let mut sum_v = 0.0_f64;
    let mut total_vol: u64 = 0;

    for b in &today_bars {
        prices.push(b.price);
        highs.push(bar_high_px(b));
        lows.push(bar_low_px(b));
        vols.push(b.volume);
        total_vol = total_vol.saturating_add(b.volume);
        if b.volume > 0 {
            let vf = b.volume as f64;
            sum_pv += b.price * vf;
            sum_v += vf;
        }
        let running_vwap = if sum_v > 0.0 {
            sum_pv / sum_v
        } else if b.avg_price.is_finite() && b.avg_price > 0.0 {
            b.avg_price
        } else {
            b.price
        };
        vwaps.push(running_vwap);
    }

    let latest_px = prices[n - 1];
    let latest_vwap = vwaps[n - 1];
    let vwap_opt = (sum_v > 0.0).then_some(latest_vwap);
    let valid_prev_close = prev_close.is_finite() && prev_close > 0.0;

    // 1. Trailing streak holding above VWAP
    let mut vwap_streak = 0u16;
    for k in (0..n).rev() {
        if prices[k] >= vwaps[k] * 0.9985 {
            vwap_streak = vwap_streak.saturating_add(1);
        } else {
            break;
        }
    }

    // 2. Rolling 60-min VWAP uptrend detector + retest detector
    let mut vwap_1h_uptrend = false;
    let mut first_vwap_trig: Option<usize> = None;
    if n >= 60 && valid_prev_close {
        for end in 59..n {
            let start = end - 59;
            let above_cnt = (start..=end)
                .filter(|&k| prices[k] >= vwaps[k] * 0.9985)
                .count();
            if above_cnt < 56 {
                continue;
            }
            if prices[end] < prices[start] * 1.005 {
                continue;
            }
            if vwaps[end] <= vwaps[start] {
                continue;
            }
            let avg1: f64 = prices[start..start + 30].iter().sum::<f64>() / 30.0;
            let avg2: f64 = prices[start + 30..=end].iter().sum::<f64>() / 30.0;
            if avg2 <= avg1 {
                continue;
            }
            if (prices[end] / prev_close - 1.0) > 0.050 {
                continue;
            }
            if first_vwap_trig.is_none() {
                first_vwap_trig = Some(end);
            }
            if end == n - 1 {
                vwap_1h_uptrend = true;
            }
        }
    }

    let mut vwap_1h_retest_held = false;
    if let Some(trig_m) = first_vwap_trig {
        if trig_m + 1 < n {
            let mut pb_idx: Option<usize> = None;
            for k in (trig_m + 1)..n {
                let p = prices[k];
                let v = vwaps[k];
                let l = lows[k];
                if (p >= v * 0.992 && p <= v * 1.004) || (l >= v * 0.992 && l <= v * 1.004) {
                    pb_idx = Some(k);
                    break;
                }
            }
            if let Some(start_pb) = pb_idx {
                if n - start_pb >= 10 && latest_px >= latest_vwap * 0.999 {
                    let held = (start_pb..n).all(|k| prices[k] >= vwaps[k] * 0.990);
                    if held {
                        vwap_1h_retest_held = true;
                    }
                }
            }
        }
    }

    // 3. Support MA intraday hold tests (separated by >= 25 bars, hold >= 15 bars)
    let mut support_hold_count: u8 = 0;
    let mut test_lows: Vec<f64> = Vec::new();
    if let Some(sma) = support_ma.filter(|&v| v.is_finite() && v > 0.0) {
        let mut last_test_idx: Option<usize> = None;
        let mut i = 0usize;
        while i + 15 < n {
            if last_test_idx.is_some_and(|lt| i < lt + 25) {
                i += 1;
                continue;
            }
            let l = lows[i];
            let p = prices[i];
            let touched = (l >= sma * 0.982 && l <= sma * 1.012)
                || (p >= sma * 0.982 && p <= sma * 1.012);
            if touched {
                let end = (i + 18).min(n - 1);
                let mut min_low = f64::INFINITY;
                let mut max_px = f64::NEG_INFINITY;
                let mut held = true;
                for k in i..=end {
                    let lk = lows[k];
                    if lk < sma * 0.980 {
                        held = false;
                        break;
                    }
                    if lk < min_low {
                        min_low = lk;
                    }
                    if prices[k] > max_px {
                        max_px = prices[k];
                    }
                }
                if held && (max_px >= p * 1.004 || prices[end] >= p * 0.999) {
                    support_hold_count = support_hold_count.saturating_add(1);
                    test_lows.push(min_low);
                    last_test_idx = Some(i);
                    i += 25;
                    continue;
                }
            }
            i += 1;
        }
    }
    let support_higher_lows = test_lows.len() >= 2
        && test_lows[test_lows.len() - 1] >= test_lows[test_lows.len() - 2] * 0.995;

    // Locate intraday high & low
    let mut peak_idx = 0usize;
    let mut peak_px = highs[0];
    let mut low_idx = 0usize;
    let mut low_px = lows[0];
    for k in 1..n {
        if highs[k] > peak_px {
            peak_px = highs[k];
            peak_idx = k;
        }
        if lows[k] < low_px {
            low_px = lows[k];
            low_idx = k;
        }
    }

    let vr = vol_ratio.unwrap_or(0.0);

    // 4. Rally volume trap
    let rally_vol_trap = if vr >= 1.25 && valid_prev_close && total_vol > 0 {
        let surged = (peak_px / prev_close - 1.0) >= 0.02;
        let pulled_back = (latest_px / peak_px - 1.0) <= -0.02;
        if surged && pulled_back {
            let win_start = peak_idx.saturating_sub(15);
            let win_end = (peak_idx + 15).min(n - 1);
            let peak_vol: u64 = vols[win_start..=win_end].iter().sum();
            (peak_vol as f64 / total_vol as f64) >= 0.16
        } else {
            false
        }
    } else {
        false
    };

    // 5. Late-session new-low dump
    let latest_hhmm = parse_hhmm(&today_bars[n - 1].time);
    let in_late_session = latest_hhmm.is_some_and(|t| t >= 1415) || n >= 195;
    let late_new_low_dump = vr >= 1.15
        && in_late_session
        && low_idx >= n.saturating_sub(45)
        && latest_px <= low_px * 1.003;

    // 6. Dynamic ~60-min downward drift below live MA5 / MA10
    let sum_ma5 = trailing_sum(prev_closes_for_ma5, 4);
    let sum_ma10 = trailing_sum(prev_closes_for_ma10, 9);
    let (sustained_drop_1h_below_ma5, weak_below_ma5_mins) =
        eval_sustained_drop_below_ma(&prices, &vwaps, sum_ma5, 5);
    let (sustained_drop_1h_below_ma10, weak_below_ma10_mins) =
        eval_sustained_drop_below_ma(&prices, &vwaps, sum_ma10, 10);

    // 7. Reverse-T high-sell alert
    let reverse_t_high_sell = valid_prev_close
        && (peak_px / prev_close - 1.0) >= 0.03
        && peak_px >= vwaps[peak_idx] * 1.012
        && latest_px < latest_vwap * 0.998;

    let above_vwap_streak_mins = (0..n)
        .rev()
        .take_while(|&k| prices[k] >= vwaps[k] * 0.999)
        .count() as u16;
    let below_vwap_streak_mins = (0..n)
        .rev()
        .take_while(|&k| prices[k] < vwaps[k] * 0.998)
        .count() as u16;
    let max_surge_above_vwap_pct = (0..n - 1)
        .map(|k| (highs[k] - vwaps[k]) * 100.0 / vwaps[k])
        .fold(0.0, f64::max);
    IntradayPatternSnapshot {
        latest_hhmm,
        day_open: Some(if today_bars[0].open > 0.0 {
            today_bars[0].open
        } else {
            prices[0]
        }),
        day_high: Some(peak_px),
        day_low: Some(low_px),
        pos_in_day_range: (peak_px > low_px).then(|| (latest_px - low_px) / (peak_px - low_px)),
        above_vwap_streak_mins,
        below_vwap_streak_mins,
        max_surge_above_vwap_pct,
        vwap_fade_trim_ready: max_surge_above_vwap_pct >= 3.0
            && below_vwap_streak_mins >= 5
            && latest_hhmm >= Some(950),
        vwap: vwap_opt,
        bar_count: n,
        vwap_1h_uptrend,
        vwap_1h_triggered_today: first_vwap_trig.is_some(),
        vwap_1h_minutes: vwap_streak,
        vwap_1h_retest_held,
        support_hold_count,
        support_higher_lows,
        rally_vol_trap,
        late_new_low_dump,
        sustained_drop_1h_below_ma5,
        sustained_drop_1h_below_ma10,
        weak_below_ma5_mins,
        weak_below_ma10_mins,
        reverse_t_high_sell,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_bar(idx: usize, price: f64, volume: u64) -> MinuteData {
        mk_bar_hl(idx, price, price * 1.001, price * 0.999, volume)
    }

    fn mk_bar_hl(idx: usize, price: f64, high: f64, low: f64, volume: u64) -> MinuteData {
        let (h, m) = if idx < 121 {
            let total = 9 * 60 + 30 + idx;
            (total / 60, total % 60)
        } else {
            let total = 13 * 60 + (idx - 121);
            (total / 60, total % 60)
        };
        MinuteData {
            time: format!("2026-12-22 {:02}:{:02}", h, m),
            price,
            open: price,
            high,
            low,
            volume,
            avg_price: price,
            leading_price: None,
        }
    }

    #[test]
    fn surge_requires_five_minutes_and_0950() {
        let mut bars: Vec<_> = (0..16).map(|i| mk_bar(i, 100.0, 100)).collect();
        bars[8].high = 103.0;
        let snap = |v: &[MinuteData]| {
            analyze_intraday_patterns(v, "2026-12-22", 100.0, None, &[], &[], None)
        };
        assert_eq!(snap(&bars).above_vwap_streak_mins, 16);
        bars.extend((16..21).map(|i| mk_bar(i, 99.0, 100)));
        assert!(!snap(&bars[..20]).vwap_fade_trim_ready);
        assert_eq!(snap(&bars).below_vwap_streak_mins, 5);
        assert!(snap(&bars).vwap_fade_trim_ready);
        let (pct, above) = compute_index_intraday_status(&bars, "2026-12-22", 100.0).unwrap();
        assert!(!above && (pct + 1.0).abs() < 1e-8);
        let mut early = bars.clone();
        early.remove(0);
        for (i, bar) in early.iter_mut().enumerate() {
            bar.time = mk_bar(i, 100.0, 100).time;
        }
        assert_eq!(snap(&early).latest_hhmm, Some(949));
        assert_eq!(snap(&early).below_vwap_streak_mins, 5);
        assert!(!snap(&early).vwap_fade_trim_ready);
        bars[8].high = 102.9;
        assert!(!snap(&bars).vwap_fade_trim_ready);
    }
    #[test]
    fn intraday_vwap_excludes_previous_day_bars() {
        let bars = vec![
            MinuteData {
                time: "2026-12-18 14:59".to_string(),
                price: 100.0,
                open: 100.0,
                high: 100.0,
                low: 100.0,
                volume: 10_000,
                avg_price: 100.0,
                leading_price: None,
            },
            MinuteData {
                time: "2026-12-19 09:30".to_string(),
                price: 10.0,
                open: 10.0,
                high: 10.0,
                low: 10.0,
                volume: 100,
                avg_price: 10.0,
                leading_price: None,
            },
            MinuteData {
                time: "2026-12-19 09:31".to_string(),
                price: 20.0,
                open: 20.0,
                high: 20.0,
                low: 20.0,
                volume: 300,
                avg_price: 20.0,
                leading_price: None,
            },
        ];
        let vwap = compute_intraday_vwap(&bars, "2026-12-19").expect("today has bars");
        assert!((vwap - 17.5).abs() < 1e-9, "got {}", vwap);
        assert_eq!(compute_intraday_vwap(&bars, "2026-12-20"), None);
    }

    #[test]
    fn detects_vwap_1h_uptrend_and_blocks_limit_up_chase() {
        let bars: Vec<MinuteData> = (0..65)
            .map(|i| mk_bar(i, 10.0 + (i as f64) * 0.005, 1_000 + (i as u64) * 20))
            .collect();
        let snap = analyze_intraday_patterns(&bars, "2026-12-22", 10.0, None, &[], &[], Some(1.1));
        assert!(snap.vwap_1h_uptrend);
        assert!(snap.vwap_1h_triggered_today);
        assert!(snap.vwap_1h_minutes >= 60);

        // +5.5% chase (end ~10.32 vs prev_close 9.75) must NOT fire vwap_1h_uptrend
        let chase = analyze_intraday_patterns(&bars, "2026-12-22", 9.75, None, &[], &[], Some(1.1));
        assert!(!chase.vwap_1h_uptrend);
    }

    #[test]
    fn detects_vwap_1h_retest_held() {
        let mut bars: Vec<MinuteData> = (0..65)
            .map(|i| mk_bar(i, 10.0 + (i as f64) * 0.006, 1_000))
            .collect();
        // Pull back toward running VWAP (~10.2) and hold >= 10 bars above VWAP
        let approx_vwap = compute_intraday_vwap(&bars, "2026-12-22").unwrap();
        for i in 65..78 {
            let p = if i <= 66 {
                approx_vwap * 1.001
            } else {
                approx_vwap * (1.001 + (i - 66) as f64 * 0.0005)
            };
            bars.push(mk_bar_hl(i, p, p * 1.001, approx_vwap * 0.999, 800));
        }
        let snap = analyze_intraday_patterns(&bars, "2026-12-22", 10.0, None, &[], &[], Some(1.5));
        assert!(snap.vwap_1h_triggered_today);
        assert!(snap.vwap_1h_retest_held);
    }

    #[test]
    fn detects_support_hold_count_and_higher_lows() {
        let support = 10.0;
        let mut bars = Vec::new();
        for i in 0..80 {
            let (p, l) = match i {
                // First test near 10.0 with low 9.90, holds & recovers
                10 => (9.98, 9.90),
                11..=28 => (10.05 + (i - 10) as f64 * 0.004, 9.95),
                // Second test >= 25 bars later with higher low 9.96, holds & recovers
                40 => (10.02, 9.96),
                41..=60 => (10.08 + (i - 40) as f64 * 0.004, 9.99),
                _ => (10.20, 10.15),
            };
            bars.push(mk_bar_hl(i, p, p + 0.05, l, 1_000));
        }
        let snap = analyze_intraday_patterns(&bars, "2026-12-22", 10.1, Some(support), &[], &[], Some(0.9));
        assert_eq!(snap.support_hold_count, 2);
        assert!(snap.support_higher_lows);
    }

    #[test]
    fn detects_rally_vol_trap() {
        let mut bars = Vec::new();
        for i in 0..70 {
            let (p, h, v) = if (25..=35).contains(&i) {
                (10.30, if i == 30 { 10.42 } else { 10.35 }, 4_000)
            } else if i > 35 {
                let px = 10.30 - (i - 35) as f64 * 0.01;
                (px, px + 0.01, 700)
            } else {
                (10.05, 10.08, 700)
            };
            bars.push(mk_bar_hl(i, p, h, p - 0.02, v));
        }
        let snap = analyze_intraday_patterns(&bars, "2026-12-22", 10.0, None, &[], &[], Some(1.4));
        assert!(snap.rally_vol_trap);
    }

    #[test]
    fn detects_late_new_low_dump() {
        let mut bars = Vec::new();
        for i in 0..215 {
            let p = if i < 180 {
                10.0 - (i as f64) * 0.0002
            } else {
                9.96 - (i - 180) as f64 * 0.006
            };
            bars.push(mk_bar_hl(i, p, p + 0.01, p - 0.005, 1_000));
        }
        let snap = analyze_intraday_patterns(&bars, "2026-12-22", 10.0, None, &[], &[], Some(1.25));
        assert!(snap.late_new_low_dump);
    }

    #[test]
    fn detects_sustained_drop_1h_below_ma5_and_ma10() {
        let prev_ma5 = [10.2, 10.2, 10.2, 10.2];
        let prev_ma10 = [10.2; 9];
        // Continuous downward drift below VWAP and live MA5/MA10
        let bars: Vec<MinuteData> = (0..70)
            .map(|i| mk_bar(i, 10.15 - (i as f64) * 0.006, 1_000 + (i as u64) * 10))
            .collect();
        let snap = analyze_intraday_patterns(
            &bars,
            "2026-12-22",
            10.2,
            None,
            &prev_ma5,
            &prev_ma10,
            Some(1.0),
        );
        assert!(snap.sustained_drop_1h_below_ma5);
        assert!(snap.sustained_drop_1h_below_ma10);
        assert!(snap.weak_below_ma5_mins >= 60);
        assert!(snap.weak_below_ma10_mins >= 60);

        let mut recovered = bars;
        recovered.extend((70..130).map(|i| mk_bar(i, 10.3, 1_000)));
        recovered.push(mk_bar(130, 9.9, 1_000));
        let snap =
            analyze_intraday_patterns(&recovered, "2026-12-22", 10.2, None, &prev_ma5, &prev_ma10, Some(1.0));
        assert!(!snap.sustained_drop_1h_below_ma5);
        assert!(!snap.sustained_drop_1h_below_ma10);
    }

    #[test]
    fn detects_reverse_t_high_sell() {
        let mut bars = Vec::new();
        for i in 0..80 {
            let (p, h) = if i < 20 {
                (10.0 + (i as f64) * 0.003, 10.01 + (i as f64) * 0.003)
            } else if i == 25 {
                (10.42, 10.45)
            } else if i < 35 {
                (10.30, 10.35)
            } else {
                (9.95, 9.97)
            };
            bars.push(mk_bar_hl(i, p, h, p - 0.01, 1_000));
        }
        let snap = analyze_intraday_patterns(&bars, "2026-12-22", 10.0, None, &[], &[], Some(1.1));
        assert!(snap.reverse_t_high_sell);
    }
}
