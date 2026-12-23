use std::collections::VecDeque;
use crate::domain::KLineData;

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
    /// 上一已完成周的周线 MA10（严格无未来函数，用于周线趋势斜率）
    pub weekly_ma10_prev: Vec<Option<f64>>,
    /// 过去 25 日（不含当日：`i-25..i`）最高价，用于回调天数与幅度判定
    pub high25: Vec<Option<f64>>,
    /// 距过去 25 日最高点的回调交易日数（创新高时为 0）
    pub pullback_days: Vec<u16>,
    /// 相对过去 25 日最高点（含当日高点）的回撤幅度百分比 `[0, 100]`
    pub pullback_depth_pct: Vec<f64>,
    /// 本段高点之后至当日的最低价，创新高时暂无回调低点
    pub n_low: Vec<Option<f64>>,
    pub atr14: Vec<Option<f64>>,
    pub rsi6: Vec<Option<f64>>,
    pub rsi14: Vec<Option<f64>>,
    pub macd_dif: Vec<Option<f64>>,
    pub macd_dea: Vec<Option<f64>>,
    pub macd_hist: Vec<Option<f64>>,
    pub boll_mid: Vec<Option<f64>>,
    pub boll_upper: Vec<Option<f64>>,
    pub boll_lower: Vec<Option<f64>>,
    /// 当前布林带宽在过去 60 日（含当日）中的百分位 `[0.0, 1.0]`，越小代表越收敛。
    pub boll_bw_pct60: Vec<Option<f64>>,
    pub vol_ma5_prev: Vec<Option<f64>>,
    pub vol_ma20_prev: Vec<Option<f64>>,
    /// 过去 20 日（严格不含当日：`i-20..i`）最高收盘价，用于突破判定。
    pub prev_high20_close: Vec<Option<f64>>,
    /// 相对 MA20 的乖离率（百分比，如 `+5.2` 表示高于 MA20 5.2%）。
    pub bias20: Vec<Option<f64>>,
    /// ATR14 占收盘价百分比（`(atr14 / close) * 100.0`）。
    pub atr_pct: Vec<Option<f64>>,
    /// 波动率归一化乖离（`(close - ma20) / atr14`）。
    pub z_bias20: Vec<Option<f64>>,
    /// 20 日累计涨跌幅（`((close / close_20_ago) - 1.0) * 100.0`）。
    pub ret20_pct: Vec<Option<f64>>,
    /// 成交量在过去 60 日（含当日）中的百分位 `[0.0, 1.0]`。
    pub vol_pct60: Vec<Option<f64>>,
    /// 严格无未来函数的当前有效支撑均线 `(period, ma_value)`（从 MA10/MA20/MA30 中选出）。
    pub active_support_ma: Vec<Option<(u8, f64)>>,
}

impl IndicatorSeries {
    pub fn compute(bars: &[KLineData]) -> Self {
        let n = bars.len();
        let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
        let lows: Vec<f64> = bars.iter().map(|b| b.low).collect();
        let volumes: Vec<f64> = bars.iter().map(|b| b.volume as f64).collect();

        let ma5 = sma(&closes, 5);
        let ma10 = sma(&closes, 10);
        let ma20 = sma(&closes, 20);
        let ma30 = sma(&closes, 30);
        let ma60 = sma(&closes, 60);
        let (weekly_ma5, weekly_ma10, weekly_ma10_prev) = causal_weekly_mas_ext(bars);
        let (high25, pullback_days, pullback_depth_pct, n_low) = compute_pullback_metrics(bars);
        let atr14 = atr(bars, 14);
        let rsi6 = rsi(&closes, 6);
        let rsi14 = rsi(&closes, 14);
        let (macd_dif, macd_dea, macd_hist) = macd(&closes, 12, 26, 9);
        let (boll_mid, boll_upper, boll_lower, boll_bw) = bollinger(&closes, 20, 2.0);
        let boll_bw_pct60 = rolling_percentile(&boll_bw, 60);

        let vol_ma5_prev = prev_sma(&volumes, 5);
        let vol_ma20_prev = prev_sma(&volumes, 20);
        let prev_high20_close = prev_max(&closes, 20);
        let vol_opts: Vec<Option<f64>> = volumes.iter().copied().map(Some).collect();
        let vol_pct60 = rolling_percentile(&vol_opts, 60);

        let mut bias20 = vec![None; n];
        let mut atr_pct = vec![None; n];
        let mut z_bias20 = vec![None; n];
        let mut ret20_pct = vec![None; n];
        let mut active_support_ma = vec![None; n];
        for i in 0..n {
            let c = closes[i];
            if let Some(m) = ma20[i] {
                if m > 0.0 && c.is_finite() {
                    bias20[i] = Some(((c - m) / m) * 100.0);
                }
            }
            if let Some(a) = atr14[i] {
                if c.is_finite() && c > 0.0 && a.is_finite() {
                    atr_pct[i] = Some((a / c) * 100.0);
                }
                if a > 0.0 && a.is_finite() && c.is_finite() {
                    if let Some(m) = ma20[i] {
                        z_bias20[i] = Some((c - m) / a);
                    }
                }
            }
            if i >= 20 {
                let c20 = closes[i - 20];
                if c20 > 0.0 && c20.is_finite() && c.is_finite() {
                    ret20_pct[i] = Some(((c / c20) - 1.0) * 100.0);
                }
            }
            active_support_ma[i] =
                eval_active_support_ma_at(i, &closes, &lows, &ma10, &ma20, &ma30, &ma60);
        }

        Self {
            ma5,
            ma10,
            ma20,
            ma30,
            ma60,
            weekly_ma5,
            weekly_ma10,
            weekly_ma10_prev,
            high25,
            pullback_days,
            pullback_depth_pct,
            n_low,
            atr14,
            rsi6,
            rsi14,
            macd_dif,
            macd_dea,
            macd_hist,
            boll_mid,
            boll_upper,
            boll_lower,
            boll_bw_pct60,
            vol_ma5_prev,
            vol_ma20_prev,
            prev_high20_close,
            bias20,
            atr_pct,
            z_bias20,
            ret20_pct,
            vol_pct60,
            active_support_ma,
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

#[inline]
fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

#[inline]
fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Howard Hinnant `days_from_civil`: days since Unix epoch `1970-01-01` (proleptic Gregorian).
#[inline]
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = y as i64 - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

#[inline]
fn parse_digits_2(b0: u8, b1: u8) -> Option<u32> {
    if b0.is_ascii_digit() && b1.is_ascii_digit() {
        Some(((b0 - b'0') as u32) * 10 + (b1 - b'0') as u32)
    } else {
        None
    }
}

#[inline]
fn parse_digits_4(b0: u8, b1: u8, b2: u8, b3: u8) -> Option<i32> {
    let hi = parse_digits_2(b0, b1)? as i32;
    let lo = parse_digits_2(b2, b3)? as i32;
    Some(hi * 100 + lo)
}

/// Fast ASCII parser for ISO-8601 `(iso_year, iso_week)` from the first 10 bytes (`YYYY-MM-DD`).
#[inline]
pub(crate) fn parse_iso_week(date: &str) -> Option<(i32, u32)> {
    let b = date.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y = parse_digits_4(b[0], b[1], b[2], b[3])?;
    let m = parse_digits_2(b[5], b[6])?;
    let d = parse_digits_2(b[8], b[9])?;
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }

    let days = days_from_civil(y, m, d);
    // 1970-01-01 was Thursday (ISO weekday index 3 when Mon=0..Sun=6).
    let dow = (days + 3).rem_euclid(7);
    let thu = days - dow + 3;

    let jan1_cur = days_from_civil(y, 1, 1);
    let jan1_next = jan1_cur + 365 + i64::from(is_leap_year(y));
    let (iso_year, jan1_iso) = if thu < jan1_cur {
        let prev_y = y - 1;
        (prev_y, jan1_cur - (365 + i64::from(is_leap_year(prev_y))))
    } else if thu >= jan1_next {
        (y + 1, jan1_next)
    } else {
        (y, jan1_cur)
    };
    let iso_week = ((thu - jan1_iso) / 7 + 1) as u32;
    Some((iso_year, iso_week))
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

/// Computes `prev_sma(values, period)[values.len()]` matching `prev_sma()`'s running-sum order.
#[allow(dead_code)]
pub(crate) fn prev_sma_next(values: &[f64], period: usize) -> Option<f64> {
    let m = values.len();
    if period == 0 || m < period {
        return None;
    }
    let mut sum = 0.0;
    for i in 0..m {
        if i >= period {
            sum -= values[i - period];
        }
        sum += values[i];
    }
    Some(sum / period as f64)
}

/// 严格早于索引 `i` 的前 `period` 根最大值（`i-period..i`）。
pub fn prev_max(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let n = values.len();
    let mut out = vec![None; n];
    if period == 0 || n <= period {
        return out;
    }
    if period <= 64 {
        let mut buf = [0usize; 64];
        let mut head = 0usize;
        let mut len = 0usize;
        for i in 0..n {
            if i >= period && len > 0 {
                let max_v = values[buf[head]];
                if max_v.is_finite() {
                    out[i] = Some(max_v);
                }
                if buf[head] <= i - period {
                    head = (head + 1) & 63;
                    len -= 1;
                }
            }
            let v = values[i];
            if v > f64::NEG_INFINITY {
                while len > 0 && values[buf[(head + len - 1) & 63]] <= v {
                    len -= 1;
                }
                buf[(head + len) & 63] = i;
                len += 1;
            }
        }
        return out;
    }

    let mut deque: VecDeque<usize> = VecDeque::with_capacity(period.min(n));
    for i in 0..n {
        if i >= period {
            if let Some(&front) = deque.front() {
                let max_v = values[front];
                if max_v.is_finite() {
                    out[i] = Some(max_v);
                }
                if front <= i - period {
                    deque.pop_front();
                }
            }
        }
        let v = values[i];
        if v > f64::NEG_INFINITY {
            while let Some(&back) = deque.back() {
                if values[back] <= v {
                    deque.pop_back();
                } else {
                    break;
                }
            }
            deque.push_back(i);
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
/// When `bars.len() > period`, `prev_atr` is `Some(atr[bars.len() - 1])`.
/// When `bars.len() == period`, `partial_tr_sum` holds `sum(tr[1..period])`.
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

/// Returns Wilder `(avg_gain, avg_loss)` after processing all bars in `closes`,
/// or `None` if `closes.len() <= period`.
#[allow(dead_code)]
pub(crate) fn rsi_tail_avgs(closes: &[f64], period: usize) -> Option<(f64, f64)> {
    let m = closes.len();
    if period == 0 || m <= period {
        return None;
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
    for i in (period + 1)..m {
        let delta = closes[i] - closes[i - 1];
        let gain = delta.max(0.0);
        let loss = (-delta).max(0.0);
        avg_gain = (avg_gain * (period as f64 - 1.0) + gain) / period as f64;
        avg_loss = (avg_loss * (period as f64 - 1.0) + loss) / period as f64;
    }
    Some((avg_gain, avg_loss))
}

#[inline]
pub(crate) fn rsi_from_avgs(avg_gain: f64, avg_loss: f64) -> f64 {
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

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MacdTailState {
    pub ema_fast: Option<f64>,
    pub ema_slow: Option<f64>,
    pub dea: Option<f64>,
    pub prev_hist: Option<f64>,
    pub fast_sum: f64,
    pub slow_sum: f64,
    pub sig_sum: f64,
    pub valid_dif_count: usize,
}

#[allow(dead_code)]
impl MacdTailState {
    #[inline]
    pub fn next_hist(&self, close: f64, fast: usize, slow: usize, signal: usize, prior_len: usize) -> Option<f64> {
        if fast == 0 || slow == 0 || signal == 0 {
            return None;
        }
        let k_fast = 2.0 / (fast as f64 + 1.0);
        let k_slow = 2.0 / (slow as f64 + 1.0);
        let ef = match self.ema_fast {
            Some(prev) => close * k_fast + prev * (1.0 - k_fast),
            None if prior_len + 1 == fast => (self.fast_sum + close) / fast as f64,
            None => return None,
        };
        let es = match self.ema_slow {
            Some(prev) => close * k_slow + prev * (1.0 - k_slow),
            None if prior_len + 1 == slow => (self.slow_sum + close) / slow as f64,
            None => return None,
        };
        let d = ef - es;
        let k_sig = 2.0 / (signal as f64 + 1.0);
        let dea = match self.dea {
            Some(prev) => d * k_sig + prev * (1.0 - k_sig),
            None if self.valid_dif_count + 1 == signal => (self.sig_sum + d) / signal as f64,
            None => return None,
        };
        Some((d - dea) * 2.0)
    }
}

#[allow(dead_code)]
pub(crate) fn macd_tail_state(closes: &[f64], fast: usize, slow: usize, signal: usize) -> MacdTailState {
    let mut st = MacdTailState::default();
    if fast == 0 || slow == 0 {
        return st;
    }
    let k_fast = 2.0 / (fast as f64 + 1.0);
    let k_slow = 2.0 / (slow as f64 + 1.0);
    let k_sig = 2.0 / (signal as f64 + 1.0);
    for (i, &c) in closes.iter().enumerate() {
        if i + 1 < fast {
            st.fast_sum += c;
        } else if i + 1 == fast {
            st.fast_sum += c;
            st.ema_fast = Some(st.fast_sum / fast as f64);
        } else if let Some(prev) = st.ema_fast {
            st.ema_fast = Some(c * k_fast + prev * (1.0 - k_fast));
        }

        if i + 1 < slow {
            st.slow_sum += c;
        } else if i + 1 == slow {
            st.slow_sum += c;
            st.ema_slow = Some(st.slow_sum / slow as f64);
        } else if let Some(prev) = st.ema_slow {
            st.ema_slow = Some(c * k_slow + prev * (1.0 - k_slow));
        }

        if let (Some(f), Some(s)) = (st.ema_fast, st.ema_slow) {
            let d = f - s;
            if signal > 0 {
                st.valid_dif_count += 1;
                if st.valid_dif_count < signal {
                    st.sig_sum += d;
                } else if st.valid_dif_count == signal {
                    st.sig_sum += d;
                    let p = st.sig_sum / signal as f64;
                    st.dea = Some(p);
                    st.prev_hist = Some((d - p) * 2.0);
                } else if let Some(prev) = st.dea {
                    let p = d * k_sig + prev * (1.0 - k_sig);
                    st.dea = Some(p);
                    st.prev_hist = Some((d - p) * 2.0);
                }
            }
        }
    }
    st
}

pub fn macd(
    closes: &[f64],
    fast: usize,
    slow: usize,
    signal: usize,
) -> (Vec<Option<f64>>, Vec<Option<f64>>, Vec<Option<f64>>) {
    let n = closes.len();
    let mut dif = vec![None; n];
    let mut dea = vec![None; n];
    let mut hist = vec![None; n];
    if fast == 0 || slow == 0 || n == 0 {
        return (dif, dea, hist);
    }

    let k_fast = 2.0 / (fast as f64 + 1.0);
    let k_slow = 2.0 / (slow as f64 + 1.0);
    let k_sig = 2.0 / (signal as f64 + 1.0);

    let mut fast_sum = 0.0;
    let mut slow_sum = 0.0;
    let mut ema_fast: Option<f64> = None;
    let mut ema_slow: Option<f64> = None;
    let mut sig_sum = 0.0;
    let mut dea_val: Option<f64> = None;
    let mut valid_dif_count = 0usize;

    for (i, &c) in closes.iter().enumerate() {
        if i + 1 < fast {
            fast_sum += c;
        } else if i + 1 == fast {
            fast_sum += c;
            ema_fast = Some(fast_sum / fast as f64);
        } else if let Some(prev) = ema_fast {
            ema_fast = Some(c * k_fast + prev * (1.0 - k_fast));
        }

        if i + 1 < slow {
            slow_sum += c;
        } else if i + 1 == slow {
            slow_sum += c;
            ema_slow = Some(slow_sum / slow as f64);
        } else if let Some(prev) = ema_slow {
            ema_slow = Some(c * k_slow + prev * (1.0 - k_slow));
        }

        if let (Some(f), Some(s)) = (ema_fast, ema_slow) {
            let d = f - s;
            dif[i] = Some(d);
            if signal > 0 {
                valid_dif_count += 1;
                if valid_dif_count < signal {
                    sig_sum += d;
                } else if valid_dif_count == signal {
                    sig_sum += d;
                    let p = sig_sum / signal as f64;
                    dea_val = Some(p);
                    dea[i] = Some(p);
                    hist[i] = Some((d - p) * 2.0);
                } else if let Some(prev) = dea_val {
                    let p = d * k_sig + prev * (1.0 - k_sig);
                    dea_val = Some(p);
                    dea[i] = Some(p);
                    hist[i] = Some((d - p) * 2.0);
                }
            }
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

#[inline]
fn rolling_percentile_linear(values: &[Option<f64>], start: usize, i: usize, cur: f64) -> (usize, usize) {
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
    (le, total)
}

pub(crate) fn rolling_percentile(values: &[Option<f64>], window: usize) -> Vec<Option<f64>> {
    let n = values.len();
    let mut out = vec![None; n];
    if window == 0 {
        return out;
    }
    let min_total = (window / 3).max(10);

    if window <= 64 {
        let mut buf = [0.0f64; 64];
        let mut len = 0usize;
        let mut non_finite = 0usize;

        for i in 0..n {
            if i >= window {
                if let Some(old) = values[i - window] {
                    if old.is_finite() {
                        let pos = buf[..len].partition_point(|&x| x < old);
                        buf.copy_within(pos + 1..len, pos);
                        len -= 1;
                    } else {
                        non_finite -= 1;
                    }
                }
            }
            if let Some(cur) = values[i] {
                if cur.is_finite() {
                    let pos = buf[..len].partition_point(|&x| x <= cur);
                    buf.copy_within(pos..len, pos + 1);
                    buf[pos] = cur;
                    len += 1;
                    let (le, total) = if non_finite == 0 {
                        (pos + 1, len)
                    } else {
                        rolling_percentile_linear(values, i.saturating_sub(window - 1), i, cur)
                    };
                    if total >= min_total {
                        out[i] = Some(le as f64 / total as f64);
                    }
                } else {
                    non_finite += 1;
                    let (le, total) =
                        rolling_percentile_linear(values, i.saturating_sub(window - 1), i, cur);
                    if total >= min_total {
                        out[i] = Some(le as f64 / total as f64);
                    }
                }
            }
        }
        return out;
    }

    let mut buf: Vec<f64> = Vec::with_capacity(window);
    let mut non_finite = 0usize;
    for i in 0..n {
        if i >= window {
            if let Some(old) = values[i - window] {
                if old.is_finite() {
                    let pos = buf.partition_point(|&x| x < old);
                    buf.remove(pos);
                } else {
                    non_finite -= 1;
                }
            }
        }
        if let Some(cur) = values[i] {
            if cur.is_finite() {
                let pos = buf.partition_point(|&x| x <= cur);
                buf.insert(pos, cur);
                let (le, total) = if non_finite == 0 {
                    (pos + 1, buf.len())
                } else {
                    rolling_percentile_linear(values, i.saturating_sub(window - 1), i, cur)
                };
                if total >= min_total {
                    out[i] = Some(le as f64 / total as f64);
                }
            } else {
                non_finite += 1;
                let (le, total) =
                    rolling_percentile_linear(values, i.saturating_sub(window - 1), i, cur);
                if total >= min_total {
                    out[i] = Some(le as f64 / total as f64);
                }
            }
        }
    }
    out
}

/// 按 ISO 周严格无未来函数地计算每个交易日的滚动周线 MA5 与 MA10。
///
/// 对于任意索引 `i`，仅使用 `bars[0..=i]` 中已完成的周收盘价 + 当周截至 `i` 的最新收盘价；
/// 若日期无法解析为 `YYYY-MM-DD`（如测试合成数据），自动按每 5 个交易日一周兜底。
pub fn causal_weekly_mas(bars: &[KLineData]) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
    let (w5, w10, _) = causal_weekly_mas_ext(bars);
    (w5, w10)
}

/// Strictly causal rolling weekly MA5, MA10, and previous completed week's MA10.
pub fn causal_weekly_mas_ext(
    bars: &[KLineData],
) -> (Vec<Option<f64>>, Vec<Option<f64>>, Vec<Option<f64>>) {
    let n = bars.len();
    let mut w5 = vec![None; n];
    let mut w10 = vec![None; n];
    let mut w10_prev = vec![None; n];
    let mut completed: Vec<f64> = Vec::with_capacity(n / 5 + 2);
    let mut cur_week: Option<(i32, u32)> = None;
    let mut cur_close: Option<f64> = None;

    for (i, bar) in bars.iter().enumerate() {
        let wk = parse_iso_week(&bar.date).unwrap_or((0, (i / 5) as u32));

        if let Some(prev_wk) = cur_week {
            if prev_wk != wk {
                if let Some(c) = cur_close {
                    completed.push(c);
                }
            }
        }
        cur_week = Some(wk);
        cur_close = Some(bar.close);

        let cl = completed.len();
        let total_weeks = cl + 1;
        if total_weeks >= 5 {
            let tail_sum: f64 = completed[cl - 4..].iter().sum::<f64>() + bar.close;
            w5[i] = Some(tail_sum / 5.0);
        }
        if total_weeks >= 10 {
            let tail_sum: f64 = completed[cl - 9..].iter().sum::<f64>() + bar.close;
            w10[i] = Some(tail_sum / 10.0);
        }
        if cl >= 10 {
            let prev_sum: f64 = completed[cl - 10..].iter().sum();
            w10_prev[i] = Some(prev_sum / 10.0);
        }
    }
    (w5, w10, w10_prev)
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

    for i in 0..n {
        if i == 0 {
            continue;
        }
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

/// Strictly causal per-bar selection of the highest-scoring active support MA (`MA10`/`MA20`/`MA30`).
///
/// Only reads indices in `[i + 1 - lookback ..= i]` (with `lookback <= 45`) and requires every
/// bounce confirmation `k + 2 <= i` to be strictly realized by bar `i`.
#[inline]
pub(crate) fn eval_active_support_ma_at(
    i: usize,
    closes: &[f64],
    lows: &[f64],
    ma10: &[Option<f64>],
    ma20: &[Option<f64>],
    ma30: &[Option<f64>],
    ma60: &[Option<f64>],
) -> Option<(u8, f64)> {
    let lookback = 45usize.min(i.saturating_sub(10));
    if lookback < 20 {
        return None;
    }
    let m60_cur = ma60.get(i).copied().flatten()?;
    let candidates: [(u8, &[Option<f64>]); 3] = [(10, ma10), (20, ma20), (30, ma30)];
    let win_start = i + 1 - lookback;
    let mut best: Option<(f64, u8, f64)> = None;

    for (period, series) in candidates {
        let (Some(ma_cur), Some(ma_prev10)) = (series[i], series[i.saturating_sub(10)]) else {
            continue;
        };
        if ma_cur <= ma_prev10 || ma_cur < m60_cur * 0.995 {
            continue;
        }
        let mut above = 0usize;
        let mut bounces = 0usize;
        let mut last_bounce: Option<usize> = None;
        for k in win_start..=i {
            let Some(mk) = series[k] else { continue };
            if closes[k] >= mk * 0.985 {
                above += 1;
            }
            let spaced = last_bounce.map(|lb| k >= lb + 4).unwrap_or(true);
            if spaced && lows[k] <= mk * 1.02 && closes[k] >= mk * 0.985 && k + 2 <= i {
                if let Some(mk2) = series[k + 2] {
                    if closes[k + 2] >= mk2 * 0.99 {
                        bounces += 1;
                        last_bounce = Some(k);
                    }
                }
            }
        }
        let ratio = above as f64 / lookback as f64;
        if ratio >= 0.70 && bounces >= 1 {
            let score = ratio * 60.0 + (bounces.min(4) as f64) * 10.0;
            if best.map(|b| score > b.0).unwrap_or(true) {
                best = Some((score, period, ma_cur));
            }
        }
    }
    best.map(|(_, period, ma_cur)| (period, ma_cur))
}

/// Fixed-size stack tail (last 44 prior bars) enabling O(1), zero-allocation live computation
/// of `active_support_ma` bit-exact with `eval_active_support_ma_at`.
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(crate) struct ActiveSupportTail {
    len: u8,
    prior_total: usize,
    closes: [f64; 44],
    lows: [f64; 44],
    ma10: [Option<f64>; 44],
    ma20: [Option<f64>; 44],
    ma30: [Option<f64>; 44],
}

impl Default for ActiveSupportTail {
    fn default() -> Self {
        Self {
            len: 0,
            prior_total: 0,
            closes: [0.0; 44],
            lows: [0.0; 44],
            ma10: [None; 44],
            ma20: [None; 44],
            ma30: [None; 44],
        }
    }
}

#[allow(dead_code)]
impl ActiveSupportTail {
    pub(crate) fn from_prior(
        prior: &[KLineData],
        ma10_all: &[Option<f64>],
        ma20_all: &[Option<f64>],
        ma30_all: &[Option<f64>],
    ) -> Self {
        let m = prior.len();
        let take = m.min(44);
        let start = m - take;
        let mut st = Self {
            len: take as u8,
            prior_total: m,
            ..Self::default()
        };
        for j in 0..take {
            let src = start + j;
            st.closes[j] = prior[src].close;
            st.lows[j] = prior[src].low;
            st.ma10[j] = ma10_all[src];
            st.ma20[j] = ma20_all[src];
            st.ma30[j] = ma30_all[src];
        }
        st
    }

    #[inline]
    pub(crate) fn eval_live(
        &self,
        close: f64,
        low: f64,
        ma10_cur: Option<f64>,
        ma20_cur: Option<f64>,
        ma30_cur: Option<f64>,
        ma60_cur: Option<f64>,
    ) -> Option<(u8, f64)> {
        let lookback = 45usize.min(self.prior_total.saturating_sub(10));
        if lookback < 20 {
            return None;
        }
        let m60 = ma60_cur?;
        let n = self.len as usize;
        if n < 10 {
            return None;
        }
        let total = n + 1;
        let last = n;
        let win_start = total - lookback;

        let mut closes = [0.0f64; 45];
        let mut lows = [0.0f64; 45];
        let mut s10 = [None; 45];
        let mut s20 = [None; 45];
        let mut s30 = [None; 45];
        closes[..n].copy_from_slice(&self.closes[..n]);
        lows[..n].copy_from_slice(&self.lows[..n]);
        s10[..n].copy_from_slice(&self.ma10[..n]);
        s20[..n].copy_from_slice(&self.ma20[..n]);
        s30[..n].copy_from_slice(&self.ma30[..n]);
        closes[last] = close;
        lows[last] = low;
        s10[last] = ma10_cur;
        s20[last] = ma20_cur;
        s30[last] = ma30_cur;

        let candidates: [(u8, &[Option<f64>]); 3] = [
            (10, &s10[..total]),
            (20, &s20[..total]),
            (30, &s30[..total]),
        ];
        let mut best: Option<(f64, u8, f64)> = None;
        for (period, series) in candidates {
            let (Some(ma_cur), Some(ma_prev10)) = (series[last], series[last.saturating_sub(10)])
            else {
                continue;
            };
            if ma_cur <= ma_prev10 || ma_cur < m60 * 0.995 {
                continue;
            }
            let mut above = 0usize;
            let mut bounces = 0usize;
            let mut last_bounce: Option<usize> = None;
            for k in win_start..=last {
                let Some(mk) = series[k] else { continue };
                if closes[k] >= mk * 0.985 {
                    above += 1;
                }
                let spaced = last_bounce.map(|lb| k >= lb + 4).unwrap_or(true);
                if spaced && lows[k] <= mk * 1.02 && closes[k] >= mk * 0.985 && k + 2 <= last {
                    if let Some(mk2) = series[k + 2] {
                        if closes[k + 2] >= mk2 * 0.99 {
                            bounces += 1;
                            last_bounce = Some(k);
                        }
                    }
                }
            }
            let ratio = above as f64 / lookback as f64;
            if ratio >= 0.70 && bounces >= 1 {
                let score = ratio * 60.0 + (bounces.min(4) as f64) * 10.0;
                if best.map(|b| score > b.0).unwrap_or(true) {
                    best = Some((score, period, ma_cur));
                }
            }
        }
        best.map(|(_, period, ma_cur)| (period, ma_cur))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, Duration, NaiveDate};
    use super::super::regime::day_key;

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

    fn naive_rolling_percentile(values: &[Option<f64>], window: usize) -> Vec<Option<f64>> {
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

    fn naive_prev_max(values: &[f64], period: usize) -> Vec<Option<f64>> {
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

    fn assert_opt_f64_bit_eq(a: &[Option<f64>], b: &[Option<f64>], label: &str) {
        assert_eq!(a.len(), b.len(), "{} length mismatch", label);
        for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
            match (x, y) {
                (Some(vx), Some(vy)) => {
                    assert_eq!(
                        vx.to_bits(),
                        vy.to_bits(),
                        "{} mismatch at {}: {:?} vs {:?}",
                        label,
                        i,
                        vx,
                        vy
                    );
                }
                (None, None) => {}
                _ => panic!("{} None/Some mismatch at {}: {:?} vs {:?}", label, i, x, y),
            }
        }
    }

    #[test]
    fn parse_iso_week_matches_chrono_2000_to_2035_and_edges() {
        let mut d = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
        let end = NaiveDate::from_ymd_opt(2035, 12, 31).unwrap();
        while d <= end {
            let s = d.format("%Y-%m-%d").to_string();
            let expected = NaiveDate::parse_from_str(day_key(&s), "%Y-%m-%d")
                .ok()
                .map(|nd| {
                    let w = nd.iso_week();
                    (w.year(), w.week())
                });
            assert_eq!(parse_iso_week(&s), expected, "mismatch for {}", s);
            d += Duration::days(1);
        }

        for edge in [
            "",
            "2025-02-29",
            "2024-02-29",
            "2025-13-01",
            "2025-01-01 09:30",
            "abc",
        ] {
            let expected = NaiveDate::parse_from_str(day_key(edge), "%Y-%m-%d")
                .ok()
                .map(|nd| {
                    let w = nd.iso_week();
                    (w.year(), w.week())
                });
            assert_eq!(parse_iso_week(edge), expected, "edge mismatch for {:?}", edge);
        }
    }

    #[test]
    fn optimized_indicators_are_bit_exact() {
        let values = vec![
            None,
            Some(0.1),
            Some(0.2),
            Some(0.2),
            Some(-0.0),
            Some(0.0),
            Some(0.3),
            None,
            Some(0.15),
            Some(0.25),
            Some(0.25),
            Some(0.05),
            Some(0.1),
            Some(0.4),
            Some(0.35),
            Some(0.2),
            Some(f64::NAN),
            Some(0.18),
            Some(f64::INFINITY),
            Some(0.22),
            Some(0.12),
            Some(0.19),
            Some(0.31),
            Some(0.08),
            Some(0.17),
            Some(0.29),
            Some(0.11),
            Some(0.14),
            Some(0.23),
            Some(0.27),
        ];
        for w in [0, 10, 15, 60, 64, 70] {
            assert_opt_f64_bit_eq(
                &rolling_percentile(&values, w),
                &naive_rolling_percentile(&values, w),
                &format!("rolling_percentile({})", w),
            );
        }

        let max_vals = vec![
            f64::NEG_INFINITY,
            10.0,
            f64::NAN,
            12.0,
            12.0,
            9.0,
            8.0,
            15.0,
            f64::INFINITY,
            11.0,
            10.0,
            10.5,
            14.0,
            13.0,
            12.0,
        ];
        for p in [0, 3, 5, 20, 64, 70] {
            assert_opt_f64_bit_eq(
                &prev_max(&max_vals, p),
                &naive_prev_max(&max_vals, p),
                &format!("prev_max({})", p),
            );
        }

        let bars = synthetic_bars(150);
        let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
        let (dif, dea, hist) = macd(&closes, 12, 26, 9);
        let ema_fast = ema(&closes, 12);
        let ema_slow = ema(&closes, 26);
        let mut ref_dif = vec![None; closes.len()];
        let mut valid = Vec::new();
        for i in 0..closes.len() {
            if let (Some(f), Some(s)) = (ema_fast[i], ema_slow[i]) {
                let d = f - s;
                ref_dif[i] = Some(d);
                valid.push((i, d));
            }
        }
        let mut ref_dea = vec![None; closes.len()];
        let mut ref_hist = vec![None; closes.len()];
        let k = 2.0 / 10.0;
        let mut prev = valid[..9].iter().map(|(_, v)| *v).sum::<f64>() / 9.0;
        ref_dea[valid[8].0] = Some(prev);
        ref_hist[valid[8].0] = Some((valid[8].1 - prev) * 2.0);
        for &(idx, d) in &valid[9..] {
            prev = d * k + prev * (1.0 - k);
            ref_dea[idx] = Some(prev);
            ref_hist[idx] = Some((d - prev) * 2.0);
        }
        assert_opt_f64_bit_eq(&dif, &ref_dif, "macd_dif");
        assert_opt_f64_bit_eq(&dea, &ref_dea, "macd_dea");
        assert_opt_f64_bit_eq(&hist, &ref_hist, "macd_hist");

        let atr_fast = atr(&bars, 14);
        let mut tr = vec![0.0; bars.len()];
        for i in 0..bars.len() {
            let hl = (bars[i].high - bars[i].low).abs();
            tr[i] = if i == 0 {
                hl
            } else {
                let pc = bars[i - 1].close;
                hl.max((bars[i].high - pc).abs()).max((bars[i].low - pc).abs())
            };
        }
        let mut atr_ref = vec![None; bars.len()];
        let mut cur = tr[1..=14].iter().sum::<f64>() / 14.0;
        atr_ref[14] = Some(cur);
        for i in 15..bars.len() {
            cur = (cur * 13.0 + tr[i]) / 14.0;
            atr_ref[i] = Some(cur);
        }
        assert_opt_f64_bit_eq(&atr_fast, &atr_ref, "atr14");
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
        assert!(eq(full_ind.weekly_ma10_prev[cut], trunc_ind.weekly_ma10_prev[cut]));
        assert!(eq(full_ind.high25[cut], trunc_ind.high25[cut]));
        assert_eq!(full_ind.pullback_days[cut], trunc_ind.pullback_days[cut]);
        assert!((full_ind.pullback_depth_pct[cut] - trunc_ind.pullback_depth_pct[cut]).abs() < 1e-10);
        assert!(eq(full_ind.n_low[cut], trunc_ind.n_low[cut]));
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
        assert!(eq(full_ind.atr_pct[cut], trunc_ind.atr_pct[cut]));
        assert!(eq(full_ind.z_bias20[cut], trunc_ind.z_bias20[cut]));
        assert!(eq(full_ind.ret20_pct[cut], trunc_ind.ret20_pct[cut]));
        assert!(eq(full_ind.vol_pct60[cut], trunc_ind.vol_pct60[cut]));
        assert_eq!(full_ind.active_support_ma[cut], trunc_ind.active_support_ma[cut]);
    }

    #[test]
    fn active_support_ma_is_strictly_causal_and_tail_matches() {
        let mut full = synthetic_bars(160);
        let cut = 110;
        let trunc_ind = IndicatorSeries::compute(&full[..=cut]);

        // Mutate future bars strongly after `cut` (including `cut + 1` and `cut + 2`).
        for b in &mut full[cut + 1..] {
            b.open *= 0.5;
            b.high *= 0.5;
            b.low *= 0.5;
            b.close *= 0.5;
            b.volume *= 5;
        }
        let full_ind = IndicatorSeries::compute(&full);
        assert_eq!(full_ind.active_support_ma[cut], trunc_ind.active_support_ma[cut]);
        assert!(full_ind.z_bias20[cut].is_some());
        assert!(full_ind.vol_pct60[cut].is_some());
        let vp = full_ind.vol_pct60[cut].unwrap();
        assert!((0.0..=1.0).contains(&vp));

        // Tail parity check
        let prior = &full[..cut];
        let ma10 = sma(&prior.iter().map(|b| b.close).collect::<Vec<_>>(), 10);
        let ma20 = sma(&prior.iter().map(|b| b.close).collect::<Vec<_>>(), 20);
        let ma30 = sma(&prior.iter().map(|b| b.close).collect::<Vec<_>>(), 30);
        let tail = ActiveSupportTail::from_prior(prior, &ma10, &ma20, &ma30);
        let live_res = tail.eval_live(
            full[cut].close,
            full[cut].low,
            full_ind.ma10[cut],
            full_ind.ma20[cut],
            full_ind.ma30[cut],
            full_ind.ma60[cut],
        );
        assert_eq!(live_res, full_ind.active_support_ma[cut]);
    }

    #[test]
    fn prev_high_excludes_current_bar() {
        let vals = vec![10.0, 11.0, 12.0, 15.0];
        let ph = prev_max(&vals, 3);
        assert_eq!(ph[2], None);
        assert_eq!(ph[3], Some(12.0));
    }
}
