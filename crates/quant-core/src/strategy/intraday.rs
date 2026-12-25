//! Strictly causal 1-minute intraday microstructure radar for the V8 radar strategy.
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

/// Index return and VWAP position, using only today's valid prices.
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

/// Analyze today's 1-minute `MinuteData` bars strictly causally.
pub fn analyze_intraday_patterns(bars: &[MinuteData], today_date: &str) -> IntradayPatternSnapshot {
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
    let mut vwaps = Vec::with_capacity(n);

    let mut sum_pv = 0.0_f64;
    let mut sum_v = 0.0_f64;

    for b in &today_bars {
        prices.push(b.price);
        highs.push(bar_high_px(b));
        lows.push(bar_low_px(b));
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

    let mut peak_px = highs[0];
    let mut low_px = lows[0];
    for k in 1..n {
        if highs[k] > peak_px {
            peak_px = highs[k];
        }
        if lows[k] < low_px {
            low_px = lows[k];
        }
    }

    let latest_hhmm = parse_hhmm(&today_bars[n - 1].time);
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
        let snap = |v: &[MinuteData]| analyze_intraday_patterns(v, "2026-12-22");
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
    fn snapshot_tracks_day_range_position_and_vwap() {
        let bars = vec![
            mk_bar_hl(0, 10.0, 10.2, 9.8, 1_000),
            mk_bar_hl(1, 10.4, 10.8, 10.0, 1_000),
            mk_bar_hl(2, 10.6, 10.6, 10.4, 2_000),
        ];
        let snap = analyze_intraday_patterns(&bars, "2026-12-22");
        assert_eq!(snap.bar_count, 3);
        assert_eq!(snap.day_open, Some(10.0));
        assert_eq!(snap.day_high, Some(10.8));
        assert_eq!(snap.day_low, Some(9.8));
        assert!((snap.pos_in_day_range.unwrap() - 0.8).abs() < 1e-9);
        assert!((snap.vwap.unwrap() - 10.4).abs() < 1e-9);
        assert_eq!(snap.above_vwap_streak_mins, 3);
    }
}
