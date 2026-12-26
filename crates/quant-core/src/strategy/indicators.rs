use chrono::{Datelike, NaiveDate};

use crate::domain::KLineData;
use super::regime::day_key;

/// Strictly causal daily indicator series: every index `i` depends only on `bars[0..=i]`.
#[derive(Debug, Clone)]
pub struct IndicatorSeries {
    pub ma5: Vec<Option<f64>>,
    pub ma10: Vec<Option<f64>>,
    pub atr14: Vec<Option<f64>>,
}

impl IndicatorSeries {
    pub fn compute(bars: &[KLineData]) -> Self {
        let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
        Self {
            ma5: sma(&closes, 5),
            ma10: sma(&closes, 10),
            atr14: atr(bars, 14),
        }
    }
}

/// Parse ISO-8601 `(iso_year, iso_week)` from the first 10 bytes (`YYYY-MM-DD`).
#[inline]
pub(crate) fn parse_iso_week(date: &str) -> Option<(i32, u32)> {
    let d = NaiveDate::parse_from_str(day_key(date), "%Y-%m-%d").ok()?;
    let w = d.iso_week();
    Some((w.year(), w.week()))
}

pub fn sma(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let n = values.len();
    let mut out = vec![None; n];
    if period == 0 || n < period {
        return out;
    }
    let mut sum = 0.0;
    for i in 0..n {
        sum += values[i];
        if i >= period {
            sum -= values[i - period];
        }
        if i + 1 >= period {
            out[i] = Some(sum / period as f64);
        }
    }
    out
}

#[inline]
pub(crate) fn true_range(high: f64, low: f64, prev_close: f64) -> f64 {
    let hl = (high - low).abs();
    let hc = (high - prev_close).abs();
    let lc = (low - prev_close).abs();
    hl.max(hc).max(lc)
}

pub fn atr(bars: &[KLineData], period: usize) -> Vec<Option<f64>> {
    let n = bars.len();
    let mut out = vec![None; n];
    if period == 0 || n <= period {
        return out;
    }
    let mut first_sum = 0.0;
    for i in 1..=period {
        first_sum += true_range(bars[i].high, bars[i].low, bars[i - 1].close);
    }
    let mut cur = first_sum / period as f64;
    out[period] = Some(cur);
    for i in (period + 1)..n {
        let tr = true_range(bars[i].high, bars[i].low, bars[i - 1].close);
        cur = (cur * (period as f64 - 1.0) + tr) / period as f64;
        out[i] = Some(cur);
    }
    out
}

/// Returns `(prev_atr, partial_tr_sum)` for advancing Wilder ATR by one live bar.
pub(crate) fn atr_tail_state(bars: &[KLineData], period: usize) -> (Option<f64>, Option<f64>) {
    let m = bars.len();
    if period == 0 || m < period {
        return (None, None);
    }
    if m == period {
        let mut s = 0.0;
        for i in 1..period {
            s += true_range(bars[i].high, bars[i].low, bars[i - 1].close);
        }
        return (None, Some(s));
    }
    let mut first_sum = 0.0;
    for i in 1..=period {
        first_sum += true_range(bars[i].high, bars[i].low, bars[i - 1].close);
    }
    let mut cur = first_sum / period as f64;
    for i in (period + 1)..m {
        let tr = true_range(bars[i].high, bars[i].low, bars[i - 1].close);
        cur = (cur * (period as f64 - 1.0) + tr) / period as f64;
    }
    (Some(cur), None)
}

/// Strictly causal per-bar pullback metrics:
/// - `high25[i]`: max high over prior 25 bars `[i.saturating_sub(25)..i]` (excludes `i`)
/// - `pullback_days[i]`: trading bars since that peak (`0` when bar `i` reaches/exceeds `high25`)
/// - `pullback_depth_pct[i]`: `max(0, (1 - close / max(high25, high[i])) * 100)`
/// - `n_low[i]`: lowest low strictly after the latest peak, absent on a new high
pub fn compute_pullback_metrics(
    bars: &[KLineData],
) -> (Vec<Option<f64>>, Vec<u16>, Vec<f64>, Vec<Option<f64>>) {
    let n = bars.len();
    let mut high25 = vec![None; n];
    let mut pb_days = vec![0u16; n];
    let mut pb_depth = vec![0.0f64; n];
    let mut n_low = vec![None; n];

    for i in 1..n {
        let win_start = i.saturating_sub(25);
        let mut peak_h = f64::NEG_INFINITY;
        let mut peak_idx = win_start;
        for k in win_start..i {
            let h = bars[k].high;
            if h.is_finite() && h >= peak_h {
                peak_h = h;
                peak_idx = k;
            }
        }
        if peak_h.is_finite() && peak_h > 0.0 {
            high25[i] = Some(peak_h);
            let cur_h = bars[i].high;
            if cur_h.is_finite() && cur_h >= peak_h {
                pb_days[i] = 0;
                let dd = (1.0 - bars[i].close / cur_h) * 100.0;
                pb_depth[i] = if dd.is_finite() && dd > 0.0 { dd } else { 0.0 };
            } else {
                pb_days[i] = (i - peak_idx) as u16;
                n_low[i] = bars[peak_idx + 1..=i]
                    .iter()
                    .map(|b| b.low)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .reduce(f64::min);
                let dd = (1.0 - bars[i].close / peak_h) * 100.0;
                pb_depth[i] = if dd.is_finite() && dd > 0.0 { dd } else { 0.0 };
            }
        }
    }

    (high25, pb_days, pb_depth, n_low)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_bars(n: usize) -> Vec<KLineData> {
        (0..n)
            .map(|i| {
                let base = 10.0 + (i as f64) * 0.05 + ((i as f64) * 0.3).sin() * 0.4;
                KLineData {
                    date: format!("2025-01-{:02}", (i % 28) + 1),
                    open: base - 0.1,
                    high: base + 0.25,
                    low: base - 0.25,
                    close: base,
                    volume: 100_000 + (i as u64 % 7) * 15_000,
                    turnover: base * 100_000.0,
                }
            })
            .collect()
    }

    #[test]
    fn structure_low_excludes_peak_bar_and_retains_early_pullback_low() {
        let mut bars = synthetic_bars(17);
        for b in &mut bars {
            b.high = 102.0;
            b.low = 98.0;
            b.close = 100.0;
        }
        bars[0].low = 70.0;
        bars[1].high = 110.0;
        bars[1].low = 80.0;
        bars[2].low = 90.0;
        bars[16].high = 110.0;
        let (_, days, _, lows) = compute_pullback_metrics(&bars);
        assert_eq!(lows[1], None);
        assert_eq!(days[15], 14);
        assert_eq!(lows[15], Some(90.0));
        assert_eq!(lows[16], None);
    }

    #[test]
    fn parse_iso_week_handles_valid_and_invalid_dates() {
        assert_eq!(parse_iso_week("2025-01-01"), Some((2025, 1)));
        assert_eq!(parse_iso_week("2024-02-29 09:30"), Some((2024, 9)));
        assert_eq!(parse_iso_week("2025-02-29"), None);
        assert_eq!(parse_iso_week(""), None);
    }

    #[test]
    fn indicators_have_zero_lookahead() {
        let full = synthetic_bars(150);
        let full_ind = IndicatorSeries::compute(&full);
        let cut = 100;
        let trunc_ind = IndicatorSeries::compute(&full[..=cut]);

        let eq = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(x), Some(y)) => (x - y).abs() < 1e-10,
            (None, None) => true,
            _ => false,
        };
        assert!(eq(full_ind.ma5[cut], trunc_ind.ma5[cut]));
        assert!(eq(full_ind.ma10[cut], trunc_ind.ma10[cut]));
        assert!(eq(full_ind.atr14[cut], trunc_ind.atr14[cut]));
    }
}
