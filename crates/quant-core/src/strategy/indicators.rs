use chrono::{Datelike, NaiveDate};
use crate::domain::KLineData;
use super::regime::day_key;

/// 严格无未来函数的日线技术指标序列：所有索引 `i` 仅依赖 `bars[0..=i]`。
#[derive(Debug, Clone)]
pub struct IndicatorSeries {
    pub ma5: Vec<Option<f64>>,
    pub ma10: Vec<Option<f64>>,
    pub ma20: Vec<Option<f64>>,
    pub ma30: Vec<Option<f64>>,
    pub ma60: Vec<Option<f64>>,
    /// 滚动周线 MA5（严格无未来函数：由截至当日的已收盘周 + 当周在途收盘合成）
    pub weekly_ma5: Vec<Option<f64>>,
    /// 滚动周线 MA10（严格无未来函数）
    pub weekly_ma10: Vec<Option<f64>>,
    pub atr14: Vec<Option<f64>>,
    pub rsi6: Vec<Option<f64>>,
    pub rsi14: Vec<Option<f64>>,
    pub macd_dif: Vec<Option<f64>>,
    pub macd_dea: Vec<Option<f64>>,
    pub macd_hist: Vec<Option<f64>>,
    pub boll_mid: Vec<Option<f64>>,
    pub boll_upper: Vec<Option<f64>>,
    pub boll_lower: Vec<Option<f64>>,
    pub boll_bw: Vec<Option<f64>>,
    /// 当前布林带宽在过去 60 日（含当日）中的百分位 `[0.0, 1.0]`，越小代表越收敛。
    pub boll_bw_pct60: Vec<Option<f64>>,
    pub vol_ma5_prev: Vec<Option<f64>>,
    pub vol_ma20_prev: Vec<Option<f64>>,
    /// 过去 20 日（严格不含当日：`i-20..i`）最高收盘价，用于突破判定。
    pub prev_high20_close: Vec<Option<f64>>,
    /// 过去 5 日（严格不含当日：`i-5..i`）最高价，用于回调确认。
    pub prev_high5: Vec<Option<f64>>,
    /// 相对 MA20 的乖离率（百分比，如 `+5.2` 表示高于 MA20 5.2%）。
    pub bias20: Vec<Option<f64>>,
}

impl IndicatorSeries {
    pub fn compute(bars: &[KLineData]) -> Self {
        let n = bars.len();
        let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
        let volumes: Vec<f64> = bars.iter().map(|b| b.volume as f64).collect();

        let ma5 = sma(&closes, 5);
        let ma10 = sma(&closes, 10);
        let ma20 = sma(&closes, 20);
        let ma30 = sma(&closes, 30);
        let ma60 = sma(&closes, 60);
        let (weekly_ma5, weekly_ma10) = causal_weekly_mas(bars);
        let atr14 = atr(bars, 14);
        let rsi6 = rsi(&closes, 6);
        let rsi14 = rsi(&closes, 14);
        let (macd_dif, macd_dea, macd_hist) = macd(&closes, 12, 26, 9);
        let (boll_mid, boll_upper, boll_lower, boll_bw) = bollinger(&closes, 20, 2.0);
        let boll_bw_pct60 = rolling_percentile(&boll_bw, 60);

        let vol_ma5_prev = prev_sma(&volumes, 5);
        let vol_ma20_prev = prev_sma(&volumes, 20);
        let prev_high20_close = prev_max(&closes, 20);
        let highs: Vec<f64> = bars.iter().map(|b| b.high).collect();
        let prev_high5 = prev_max(&highs, 5);

        let mut bias20 = vec![None; n];
        for i in 0..n {
            if let Some(m) = ma20[i] {
                if m > 0.0 && closes[i].is_finite() {
                    bias20[i] = Some(((closes[i] - m) / m) * 100.0);
                }
            }
        }

        Self {
            ma5,
            ma10,
            ma20,
            ma30,
            ma60,
            weekly_ma5,
            weekly_ma10,
            atr14,
            rsi6,
            rsi14,
            macd_dif,
            macd_dea,
            macd_hist,
            boll_mid,
            boll_upper,
            boll_lower,
            boll_bw,
            boll_bw_pct60,
            vol_ma5_prev,
            vol_ma20_prev,
            prev_high20_close,
            prev_high5,
            bias20,
        }
    }

    /// 当日量比（相对于前 5 日均量，严格不含当日避免自稀释）。
    pub fn vol_ratio5(&self, bars: &[KLineData], i: usize) -> Option<f64> {
        let base = self.vol_ma5_prev.get(i).copied().flatten()?;
        if base <= 0.0 {
            return None;
        }
        Some(bars[i].volume as f64 / base)
    }

    /// 当日量比（相对于前 20 日均量）。
    pub fn vol_ratio20(&self, bars: &[KLineData], i: usize) -> Option<f64> {
        let base = self.vol_ma20_prev.get(i).copied().flatten()?;
        if base <= 0.0 {
            return None;
        }
        Some(bars[i].volume as f64 / base)
    }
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

/// 严格早于索引 `i` 的前 `period` 根均值（`i-period..i`），常用于量比基线。
pub fn prev_sma(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let n = values.len();
    let mut out = vec![None; n];
    if period == 0 || n <= period {
        return out;
    }
    let mut sum = 0.0;
    for i in 0..n {
        if i >= period {
            out[i] = Some(sum / period as f64);
            sum -= values[i - period];
        }
        sum += values[i];
    }
    out
}

/// 严格早于索引 `i` 的前 `period` 根最大值（`i-period..i`）。
pub fn prev_max(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let n = values.len();
    let mut out = vec![None; n];
    if period == 0 || n <= period {
        return out;
    }
    for i in period..n {
        let mut max_v = f64::NEG_INFINITY;
        for &v in &values[i - period..i] {
            if v > max_v {
                max_v = v;
            }
        }
        if max_v.is_finite() {
            out[i] = Some(max_v);
        }
    }
    out
}

pub fn ema(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let n = values.len();
    let mut out = vec![None; n];
    if period == 0 || n < period {
        return out;
    }
    let k = 2.0 / (period as f64 + 1.0);
    let init: f64 = values[..period].iter().sum::<f64>() / period as f64;
    let mut prev = init;
    out[period - 1] = Some(prev);
    for i in period..n {
        prev = values[i] * k + prev * (1.0 - k);
        out[i] = Some(prev);
    }
    out
}

pub fn atr(bars: &[KLineData], period: usize) -> Vec<Option<f64>> {
    let n = bars.len();
    let mut out = vec![None; n];
    if period == 0 || n <= period {
        return out;
    }
    let mut tr = vec![0.0; n];
    for i in 0..n {
        let hl = (bars[i].high - bars[i].low).abs();
        if i == 0 {
            tr[i] = hl;
        } else {
            let pc = bars[i - 1].close;
            let hc = (bars[i].high - pc).abs();
            let lc = (bars[i].low - pc).abs();
            tr[i] = hl.max(hc).max(lc);
        }
    }
    let first: f64 = tr[1..=period].iter().sum::<f64>() / period as f64;
    let mut cur = first;
    out[period] = Some(cur);
    for i in (period + 1)..n {
        cur = (cur * (period as f64 - 1.0) + tr[i]) / period as f64;
        out[i] = Some(cur);
    }
    out
}

pub fn rsi(closes: &[f64], period: usize) -> Vec<Option<f64>> {
    let n = closes.len();
    let mut out = vec![None; n];
    if period == 0 || n <= period {
        return out;
    }
    let mut avg_gain = 0.0;
    let mut avg_loss = 0.0;
    for i in 1..=period {
        let delta = closes[i] - closes[i - 1];
        if delta > 0.0 {
            avg_gain += delta;
        } else {
            avg_loss += -delta;
        }
    }
    avg_gain /= period as f64;
    avg_loss /= period as f64;
    out[period] = Some(rsi_from_avgs(avg_gain, avg_loss));

    for i in (period + 1)..n {
        let delta = closes[i] - closes[i - 1];
        let gain = delta.max(0.0);
        let loss = (-delta).max(0.0);
        avg_gain = (avg_gain * (period as f64 - 1.0) + gain) / period as f64;
        avg_loss = (avg_loss * (period as f64 - 1.0) + loss) / period as f64;
        out[i] = Some(rsi_from_avgs(avg_gain, avg_loss));
    }
    out
}

#[inline]
fn rsi_from_avgs(avg_gain: f64, avg_loss: f64) -> f64 {
    if avg_loss <= 1e-12 {
        if avg_gain <= 1e-12 {
            50.0
        } else {
            100.0
        }
    } else {
        let rs = avg_gain / avg_loss;
        100.0 - (100.0 / (1.0 + rs))
    }
}

pub fn macd(
    closes: &[f64],
    fast: usize,
    slow: usize,
    signal: usize,
) -> (Vec<Option<f64>>, Vec<Option<f64>>, Vec<Option<f64>>) {
    let n = closes.len();
    let ema_fast = ema(closes, fast);
    let ema_slow = ema(closes, slow);
    let mut dif = vec![None; n];
    let mut valid_difs: Vec<(usize, f64)> = Vec::new();
    for i in 0..n {
        if let (Some(f), Some(s)) = (ema_fast[i], ema_slow[i]) {
            let d = f - s;
            dif[i] = Some(d);
            valid_difs.push((i, d));
        }
    }
    let mut dea = vec![None; n];
    let mut hist = vec![None; n];
    if valid_difs.len() >= signal && signal > 0 {
        let k = 2.0 / (signal as f64 + 1.0);
        let mut prev: f64 =
            valid_difs[..signal].iter().map(|(_, v)| *v).sum::<f64>() / signal as f64;
        let idx0 = valid_difs[signal - 1].0;
        dea[idx0] = Some(prev);
        hist[idx0] = Some((valid_difs[signal - 1].1 - prev) * 2.0);
        for &(idx, d) in &valid_difs[signal..] {
            prev = d * k + prev * (1.0 - k);
            dea[idx] = Some(prev);
            hist[idx] = Some((d - prev) * 2.0);
        }
    }
    (dif, dea, hist)
}

pub fn bollinger(
    closes: &[f64],
    period: usize,
    std_mult: f64,
) -> (
    Vec<Option<f64>>,
    Vec<Option<f64>>,
    Vec<Option<f64>>,
    Vec<Option<f64>>,
) {
    let n = closes.len();
    let mut mid = vec![None; n];
    let mut upper = vec![None; n];
    let mut lower = vec![None; n];
    let mut bw = vec![None; n];
    if period == 0 || n < period {
        return (mid, upper, lower, bw);
    }
    for i in (period - 1)..n {
        let slice = &closes[i + 1 - period..=i];
        let mean: f64 = slice.iter().sum::<f64>() / period as f64;
        let var: f64 = slice
            .iter()
            .map(|&x| {
                let d = x - mean;
                d * d
            })
            .sum::<f64>()
            / period as f64;
        let sd = var.sqrt();
        let u = mean + std_mult * sd;
        let l = mean - std_mult * sd;
        mid[i] = Some(mean);
        upper[i] = Some(u);
        lower[i] = Some(l);
        if mean > 0.0 {
            bw[i] = Some((u - l) / mean);
        }
    }
    (mid, upper, lower, bw)
}

fn rolling_percentile(values: &[Option<f64>], window: usize) -> Vec<Option<f64>> {
    let n = values.len();
    let mut out = vec![None; n];
    if window == 0 {
        return out;
    }
    for i in 0..n {
        let Some(cur) = values[i] else { continue };
        let start = i.saturating_sub(window - 1);
        let mut total = 0usize;
        let mut le = 0usize;
        for &v in &values[start..=i] {
            if let Some(x) = v {
                total += 1;
                if x <= cur {
                    le += 1;
                }
            }
        }
        if total >= (window / 3).max(10) {
            out[i] = Some(le as f64 / total as f64);
        }
    }
    out
}

/// 按 ISO 周严格无未来函数地计算每个交易日的滚动周线 MA5 与 MA10。
///
/// 对于任意索引 `i`，仅使用 `bars[0..=i]` 中已完成的周收盘价 + 当周截至 `i` 的最新收盘价；
/// 若日期无法解析为 `YYYY-MM-DD`（如测试合成数据），自动按每 5 个交易日一周兜底。
pub fn causal_weekly_mas(bars: &[KLineData]) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
    let n = bars.len();
    let mut w5 = vec![None; n];
    let mut w10 = vec![None; n];
    let mut completed: Vec<f64> = Vec::with_capacity(n / 5 + 2);
    let mut cur_week: Option<(i32, u32)> = None;
    let mut cur_close: Option<f64> = None;

    for (i, bar) in bars.iter().enumerate() {
        let wk = NaiveDate::parse_from_str(day_key(&bar.date), "%Y-%m-%d")
            .map(|d| {
                let iso = d.iso_week();
                (iso.year(), iso.week())
            })
            .unwrap_or((0, (i / 5) as u32));

        if let Some(prev_wk) = cur_week {
            if prev_wk != wk {
                if let Some(c) = cur_close {
                    completed.push(c);
                }
            }
        }
        cur_week = Some(wk);
        cur_close = Some(bar.close);

        let total_weeks = completed.len() + 1;
        if total_weeks >= 5 {
            let tail_sum: f64 = completed[completed.len() - 4..].iter().sum::<f64>() + bar.close;
            w5[i] = Some(tail_sum / 5.0);
        }
        if total_weeks >= 10 {
            let tail_sum: f64 = completed[completed.len() - 9..].iter().sum::<f64>() + bar.close;
            w10[i] = Some(tail_sum / 10.0);
        }
    }
    (w5, w10)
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

    /// 严格无未来函数校验：在任意切点 `t` 截断序列，索引 `t` 处的全部指标值必须与全序列完全一致。
    #[test]
    fn indicators_have_zero_lookahead() {
        let full = synthetic_bars(150);
        let full_ind = IndicatorSeries::compute(&full);

        let cut = 100;
        let trunc = &full[..=cut];
        let trunc_ind = IndicatorSeries::compute(trunc);

        let eq = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(x), Some(y)) => (x - y).abs() < 1e-10,
            (None, None) => true,
            _ => false,
        };

        assert!(eq(full_ind.ma5[cut], trunc_ind.ma5[cut]));
        assert!(eq(full_ind.ma20[cut], trunc_ind.ma20[cut]));
        assert!(eq(full_ind.ma30[cut], trunc_ind.ma30[cut]));
        assert!(eq(full_ind.ma60[cut], trunc_ind.ma60[cut]));
        assert!(eq(full_ind.weekly_ma5[cut], trunc_ind.weekly_ma5[cut]));
        assert!(eq(full_ind.weekly_ma10[cut], trunc_ind.weekly_ma10[cut]));
        assert!(eq(full_ind.atr14[cut], trunc_ind.atr14[cut]));
        assert!(eq(full_ind.rsi6[cut], trunc_ind.rsi6[cut]));
        assert!(eq(full_ind.rsi14[cut], trunc_ind.rsi14[cut]));
        assert!(eq(full_ind.macd_dif[cut], trunc_ind.macd_dif[cut]));
        assert!(eq(full_ind.macd_dea[cut], trunc_ind.macd_dea[cut]));
        assert!(eq(full_ind.boll_upper[cut], trunc_ind.boll_upper[cut]));
        assert!(eq(full_ind.boll_bw_pct60[cut], trunc_ind.boll_bw_pct60[cut]));
        assert!(eq(full_ind.vol_ma5_prev[cut], trunc_ind.vol_ma5_prev[cut]));
        assert!(eq(
            full_ind.prev_high20_close[cut],
            trunc_ind.prev_high20_close[cut]
        ));
    }

    #[test]
    fn prev_high_excludes_current_bar() {
        let vals = vec![10.0, 11.0, 12.0, 15.0];
        let ph = prev_max(&vals, 3);
        assert_eq!(ph[2], None);
        assert_eq!(ph[3], Some(12.0));
    }
}
