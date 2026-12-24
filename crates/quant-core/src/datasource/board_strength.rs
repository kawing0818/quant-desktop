//! Swing Strength Radar (波段强弱雷达) & market benchmark intraday curve client
//! via Eastmoney delayed APIs (`spt=1` primary industry + batched `ulist.np/get` +
//! `push2his` industry daily klines) and `IndexLeadingClient` (per-board leading /
//! weighted index curves), calibrated causally from historical daily bars.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::Semaphore;

use crate::domain::{
    sym_key, AppError, BenchmarkIntradayCurve, KLineData, RadarBaseline, RadarLiveContext,
    RadarPhase, StockStrengthRadar, StrengthRadarKind,
};
use crate::strategy::universe::benchmark_index_for;
use super::headers::{self, EASTMONEY_REFERER};
use super::leading::IndexLeadingClient;
use super::market::split_board_level;
use super::hist_minute;
use super::market_clock::{beijing_today_dash, MarketSession};
use super::{cn_category, normalize_cn_code, split_cn_code, TtlCache};

const EASTMONEY_SLIST_BASE: &str = "https://push2delay.eastmoney.com/api/qt/slist/get";
const EASTMONEY_ULIST_BASE: &str = "https://push2delay.eastmoney.com/api/qt/ulist.np/get";
const EASTMONEY_KLINE_BASE: &str = "https://push2his.eastmoney.com/api/qt/stock/kline/get";

const HOST_PUSH2DELAY: &str = "push2delay.eastmoney.com";
const HOST_PUSH2HIS: &str = "push2his.eastmoney.com";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const SPT1_WATCHLIST_TIMEOUT: Duration = Duration::from_secs(4);
const INDUSTRY_DAILY_TIMEOUT: Duration = Duration::from_secs(3);
const ERROR_COOLDOWN: Duration = Duration::from_secs(120);
const INDUSTRY_MAP_TTL: Duration = Duration::from_secs(86_400);
const INDUSTRY_DAILY_TTL: Duration = Duration::from_secs(12 * 3600);

const ULIST_CHUNK_SIZE: usize = 80;
const WATCHLIST_SPT1_CONCURRENCY: usize = 4;

const INDUSTRY_MAP_CACHE_MAX: usize = 512;
const INDUSTRY_DAILY_CACHE_MAX: usize = 128;
const INTRADAY_CACHE_MAX: usize = 48;
const ULIST_CACHE_MAX: usize = 512;

const MIN_BASELINE_DAYS: usize = 40;
const MAX_BASELINE_SAMPLE_DAYS: usize = 120;
const RETURN_WINDOW_DAYS: usize = 60;
const RS_PERCENTILE_WINDOW: usize = 120;
const MIN_RS_OBS: usize = 10;
const MIN_IND_RETURN_OBS: usize = 15;
const EARLY_PHASE_MULT: f64 = 1.35;
const HYSTERESIS_FACTOR: f64 = 0.78;

#[derive(Debug, Clone)]
struct UlistQuote {
    secid: String,
    d1: Option<f64>,
    d5: Option<f64>,
    d20: Option<f64>,
}

/// Per-symbol live input for `StockBoardClient::fetch_strength_radars`.
#[derive(Debug, Clone, Default)]
pub struct RadarSymbolInput {
    pub code: String,
    pub market: String,
    pub live_pct: Option<f64>,
    pub price: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub volume: Option<f64>,
    pub volume_ratio: Option<f64>,
    pub vwap: Option<f64>,
    pub previous_kind: Option<StrengthRadarKind>,
}

/// Market-wide session timing and breadth context for radar evaluation.
#[derive(Debug, Clone)]
pub struct RadarMarketContext {
    pub phase: RadarPhase,
    pub allow_sector_lag: bool,
    pub vol_progress: f64,
    pub today_bj: String,
    pub market_up: u32,
    pub market_down: u32,
}

impl Default for RadarMarketContext {
    fn default() -> Self {
        Self {
            phase: RadarPhase::Closed,
            allow_sector_lag: true,
            vol_progress: 1.0,
            today_bj: "9999-12-31".to_string(),
            market_up: 0,
            market_down: 0,
        }
    }
}

/// Preloaded completed daily bar histories used for strictly causal baseline calibration.
#[derive(Debug, Clone, Default)]
pub struct RadarHistoryInputs {
    /// Keyed by `sym_key("CN", canonical_code)` or `canonical_code`.
    pub stocks: HashMap<String, Vec<KLineData>>,
    /// Keyed by canonical index code (e.g. `"sh000001"`, `"sz399006"`) or `sym_key("CN", code)`.
    pub benchmarks: HashMap<String, Vec<KLineData>>,
}

/// Live benchmark & primary industry snapshot for the unified live signal pipeline.
#[derive(Debug, Clone)]
pub struct LiveStrengthQuote {
    pub benchmark_code: String,
    pub benchmark_d1: Option<f64>,
    pub used_leading: bool,
    pub industry_code: Option<String>,
    pub industry_name: Option<String>,
    pub industry_d1: Option<f64>,
    pub industry_d5: Option<f64>,
    pub industry_d20: Option<f64>,
}

/// Convert a CN symbol into `(canonical_code, eastmoney_secid)`.
/// `"sh"` maps to `"1.{digits}"`; `"sz"` and `"bj"` map to `"0.{digits}"`.
pub fn to_eastmoney_secid(code: &str, market: &str) -> Option<(String, String)> {
    let canonical = normalize_cn_code(code, market)?;
    let (prefix, digits) = split_cn_code(&canonical)?;
    let em_market = if prefix == "sh" { "1" } else { "0" };
    let secid = format!("{em_market}.{digits}");
    Some((canonical, secid))
}

/// Map a canonical CN symbol to its aligned benchmark `(canonical_index, eastmoney_secid, short_label)`.
/// Reuses `crate::strategy::universe::benchmark_index_for` (covering STAR & ChiNext ETFs).
pub fn benchmark_for_radar(canonical_code: &str) -> (&'static str, &'static str, &'static str) {
    match benchmark_index_for(canonical_code) {
        "sz399006" => ("sz399006", "0.399006", "创业板"),
        "sh000688" => ("sh000688", "1.000688", "科创50"),
        "bj899050" => ("bj899050", "0.899050", "北证50"),
        _ => ("sh000001", "1.000001", "上证"),
    }
}

fn benchmark_display_name(bench_code: &str, used_leading: bool) -> (&'static str, &'static str) {
    match (bench_code, used_leading) {
        ("sz399006", true) => ("创业板领先", "创领先"),
        ("sz399006", false) => ("创业板指", "创业板"),
        ("sh000688", true) => ("科创50领先", "科领先"),
        ("sh000688", false) => ("科创50", "科创50"),
        ("bj899050", true) => ("北证50领先", "北领先"),
        ("bj899050", false) => ("北证50", "北证50"),
        (_, true) => ("上证领先", "领先"),
        (_, false) => ("上证加权", "加权"),
    }
}

fn board_fallback_scale(canonical_code: &str) -> f64 {
    if canonical_code.starts_with("bj") {
        1.75
    } else if canonical_code.starts_with("sz30") || canonical_code.starts_with("sh68") {
        1.45
    } else if cn_category(canonical_code) != "GP-A" {
        0.75
    } else {
        1.0
    }
}

fn validate_bk_code(id: &str) -> bool {
    let Some(digits) = id.strip_prefix("BK") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn clean_pct(v: Option<f64>) -> Option<f64> {
    v.filter(|f| f.is_finite())
}

fn clean_pos(v: Option<f64>) -> Option<f64> {
    v.filter(|f| f.is_finite() && *f > 0.0)
}

fn intraday_ttl(session: MarketSession) -> Duration {
    if session.is_trading() {
        Duration::from_secs(15)
    } else {
        Duration::from_secs(300)
    }
}

fn ulist_ttl(session: MarketSession) -> Duration {
    if session.is_trading() {
        Duration::from_secs(12)
    } else {
        Duration::from_secs(60)
    }
}

fn parse_opt_f64(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    if let Some(f) = val.as_f64() {
        return f.is_finite().then_some(f);
    }
    let s = val.as_str()?.trim();
    if s.is_empty() || s == "-" {
        return None;
    }
    s.parse::<f64>().ok().filter(|f| f.is_finite())
}

fn parse_opt_str(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    (!s.is_empty() && s != "-").then(|| s.to_string())
}

fn parse_opt_i64(v: Option<&Value>) -> Option<i64> {
    let val = v?;
    if let Some(n) = val.as_i64() {
        return Some(n);
    }
    val.as_str()?.trim().parse::<i64>().ok()
}

/// Extract `data.diff` rows whether Eastmoney returned a JSON array `[...]`
/// or an index-keyed object `{"0": {...}, "1": {...}}` (sorted numerically by key).
fn extract_diff_items(body: &Value) -> Vec<&Value> {
    let Some(diff) = body.pointer("/data/diff") else {
        return Vec::new();
    };
    if let Some(arr) = diff.as_array() {
        return arr.iter().collect();
    }
    if let Some(map) = diff.as_object() {
        let mut keyed: Vec<(usize, &str, &Value)> = map
            .iter()
            .map(|(k, v)| (k.parse::<usize>().unwrap_or(usize::MAX), k.as_str(), v))
            .collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        return keyed.into_iter().map(|(_, _, v)| v).collect();
    }
    Vec::new()
}

/// Parse `slist?spt=1` returning the primary industry `(bk_code, merged_name)` if present.
fn parse_spt1_primary(body: &Value) -> Option<(String, String)> {
    for item in extract_diff_items(body) {
        let Some(code) = parse_opt_str(item.get("f12")) else {
            continue;
        };
        if !validate_bk_code(&code) {
            continue;
        }
        let raw_name = parse_opt_str(item.get("f14")).unwrap_or_else(|| code.clone());
        let (_, base) = split_board_level(&raw_name);
        let merged_name = base.trim();
        let name = if merged_name.is_empty() {
            raw_name
        } else {
            merged_name.to_string()
        };
        return Some((code, name));
    }
    None
}

fn parse_ulist_quotes(body: &Value) -> Vec<UlistQuote> {
    extract_diff_items(body)
        .into_iter()
        .filter_map(|item| {
            let code = parse_opt_str(item.get("f12"))?;
            let mkt = parse_opt_i64(item.get("f13"))?;
            Some(UlistQuote {
                secid: format!("{mkt}.{code}"),
                d1: parse_opt_f64(item.get("f3")),
                d5: parse_opt_f64(item.get("f109")),
                d20: parse_opt_f64(item.get("f110")),
            })
        })
        .collect()
}

fn parse_eastmoney_daily_klines(body: &Value) -> Vec<KLineData> {
    let Some(klines) = body.pointer("/data/klines").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(klines.len());
    for entry in klines {
        let Some(raw) = entry.as_str() else {
            continue;
        };
        let parts: Vec<&str> = raw.split(',').collect();
        if parts.len() < 7 {
            continue;
        }
        let date = parts[0].trim();
        if date.len() < 10 {
            continue;
        }
        let (Ok(open), Ok(close), Ok(high), Ok(low)) = (
            parts[1].trim().parse::<f64>(),
            parts[2].trim().parse::<f64>(),
            parts[3].trim().parse::<f64>(),
            parts[4].trim().parse::<f64>(),
        ) else {
            continue;
        };
        if !close.is_finite() || close <= 0.0 {
            continue;
        }
        let volume = parts[5].trim().parse::<f64>().unwrap_or(0.0).max(0.0) as u64;
        let turnover = parts[6].trim().parse::<f64>().unwrap_or(0.0).max(0.0);
        out.push(KLineData {
            date: date[..10].to_string(),
            open,
            high,
            low,
            close,
            volume,
            turnover,
        });
    }
    out
}

fn resolve_market_d1(
    market_mode: &str,
    leading_d1: Option<f64>,
    weighted_d1: Option<f64>,
) -> (Option<f64>, bool) {
    if market_mode == "weighted" {
        return (clean_pct(weighted_d1), false);
    }
    if let Some(l) = clean_pct(leading_d1) {
        (Some(l), true)
    } else if let Some(w) = clean_pct(weighted_d1) {
        (Some(w), false)
    } else {
        (None, false)
    }
}

// ── Strictly Causal Statistical Baseline Helpers ──

fn filter_completed_sorted<'a>(bars: &'a [KLineData], today_bj: &str) -> Vec<(&'a str, &'a KLineData)> {
    let mut by_day: HashMap<&'a str, &'a KLineData> = HashMap::with_capacity(bars.len());
    for b in bars {
        let Some(day) = b.date.get(..10) else {
            continue;
        };
        if day >= today_bj || !b.close.is_finite() || b.close <= 0.0 {
            continue;
        }
        by_day.insert(day, b);
    }
    let mut sorted: Vec<(&'a str, &'a KLineData)> = by_day.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    sorted
}

fn winsorized_std(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();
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

fn linear_percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if sorted.len() == 1 {
        return Some(sorted[0]);
    }
    let pos = p.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - lo as f64;
    Some(sorted[lo] + (sorted[hi] - sorted[lo]) * frac)
}

fn sma_tail(bars: &[(&str, &KLineData)], period: usize) -> Option<f64> {
    if bars.len() < period || period == 0 {
        return None;
    }
    let slice = &bars[bars.len() - period..];
    let sum: f64 = slice.iter().map(|(_, b)| b.close).sum();
    let mean = sum / period as f64;
    (mean.is_finite() && mean > 0.0).then_some(mean)
}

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

/// Strictly causal baseline calibration computed strictly from completed daily bars
/// with `date[..10] < today_bj`. Returns `None` if fewer than 40 aligned trading days exist.
pub fn compute_radar_baseline(
    stock_bars: &[KLineData],
    bench_bars: &[KLineData],
    industry_bars: Option<&[KLineData]>,
    today_bj: &str,
) -> Option<RadarBaseline> {
    let stock_sorted = filter_completed_sorted(stock_bars, today_bj);
    let bench_sorted = filter_completed_sorted(bench_bars, today_bj);

    let bench_map: HashMap<&str, f64> = bench_sorted.iter().map(|&(d, b)| (d, b.close)).collect();
    let aligned: Vec<(&str, f64, f64)> = stock_sorted
        .iter()
        .filter_map(|&(d, sb)| bench_map.get(d).map(|&mc| (d, sb.close, mc)))
        .collect();

    if aligned.len() < MIN_BASELINE_DAYS {
        return None;
    }

    let sample_days = aligned.len().min(MAX_BASELINE_SAMPLE_DAYS) as u16;

    // 60d daily returns for sigma_stock, sigma_market, beta, sigma_alpha
    let ret_start = aligned.len().saturating_sub(RETURN_WINDOW_DAYS + 1);
    let mut r_s = Vec::with_capacity(RETURN_WINDOW_DAYS);
    let mut r_m = Vec::with_capacity(RETURN_WINDOW_DAYS);
    for w in aligned[ret_start..].windows(2) {
        let (_, s0, m0) = w[0];
        let (_, s1, m1) = w[1];
        if s0 > 0.0 && m0 > 0.0 {
            let rs = ((s1 / s0) - 1.0) * 100.0;
            let rm = ((m1 / m0) - 1.0) * 100.0;
            if rs.is_finite() && rm.is_finite() {
                r_s.push(rs);
                r_m.push(rm);
            }
        }
    }
    if r_s.len() < 10 {
        return None;
    }

    let sigma_stock = winsorized_std(&r_s).unwrap_or(0.6).max(0.6);
    let sigma_market = winsorized_std(&r_m).unwrap_or(0.4).max(0.4);
    let beta = ols_beta_clamped(&r_s, &r_m);
    let residuals: Vec<f64> = r_s
        .iter()
        .zip(r_m.iter())
        .map(|(&rs, &rm)| rs - beta * rm)
        .collect();
    let sigma_alpha = winsorized_std(&residuals).unwrap_or(0.6).max(0.6);

    // 14d SMA true range / prev_close in %
    let atr_start = stock_sorted.len().saturating_sub(15);
    let mut tr_pcts = Vec::with_capacity(14);
    for w in stock_sorted[atr_start..].windows(2) {
        let prev_c = w[0].1.close;
        let cur = w[1].1;
        if prev_c <= 0.0 {
            continue;
        }
        let tr = if cur.high.is_finite()
            && cur.low.is_finite()
            && cur.high > 0.0
            && cur.low > 0.0
            && cur.high >= cur.low
        {
            (cur.high - cur.low)
                .max((cur.high - prev_c).abs())
                .max((cur.low - prev_c).abs())
        } else {
            (cur.close - prev_c).abs()
        };
        let pct = (tr / prev_c) * 100.0;
        if pct.is_finite() && pct >= 0.0 {
            tr_pcts.push(pct);
        }
    }
    let atr_pct = if tr_pcts.is_empty() {
        (sigma_stock * 1.4).max(0.8)
    } else {
        (tr_pcts.iter().sum::<f64>() / tr_pcts.len() as f64).max(0.8)
    };

    let prev_close = stock_sorted.last().map(|(_, b)| b.close);
    let ma5 = sma_tail(&stock_sorted, 5);
    let ma10 = sma_tail(&stock_sorted, 10);
    let ma20 = sma_tail(&stock_sorted, 20);
    let ma20_slope_pct = if stock_sorted.len() >= 25 {
        let prev_slice = &stock_sorted[..stock_sorted.len() - 5];
        match (ma20, sma_tail(prev_slice, 20)) {
            (Some(cur_ma), Some(prev_ma)) if prev_ma > 0.0 => {
                let s = ((cur_ma / prev_ma) - 1.0) * 100.0;
                s.is_finite().then_some(s)
            }
            _ => None,
        }
    } else {
        None
    };

    let vol_ma5 = if stock_sorted.len() >= 5 {
        let slice = &stock_sorted[stock_sorted.len() - 5..];
        let all_pos = slice.iter().all(|(_, b)| b.volume > 0);
        if all_pos {
            let avg = slice.iter().map(|(_, b)| b.volume as f64).sum::<f64>() / 5.0;
            (avg.is_finite() && avg > 0.0).then_some(avg)
        } else {
            None
        }
    } else {
        None
    };

    // Up to 120d historical 20d and 5d excess returns (s - m)
    let mut rs20_obs = Vec::new();
    if aligned.len() > 20 {
        let start = aligned.len().saturating_sub(RS_PERCENTILE_WINDOW + 20);
        for i in (start + 20)..aligned.len() {
            let (_, s0, m0) = aligned[i - 20];
            let (_, s1, m1) = aligned[i];
            if s0 > 0.0 && m0 > 0.0 {
                let ex = ((s1 / s0) - 1.0) * 100.0 - ((m1 / m0) - 1.0) * 100.0;
                if ex.is_finite() {
                    rs20_obs.push(ex);
                }
            }
        }
    }
    let (rs20_p75, rs20_p20) = if rs20_obs.len() >= MIN_RS_OBS {
        (linear_percentile(&rs20_obs, 0.75), linear_percentile(&rs20_obs, 0.20))
    } else {
        (None, None)
    };

    let mut rs5_obs = Vec::new();
    if aligned.len() > 5 {
        let start = aligned.len().saturating_sub(RS_PERCENTILE_WINDOW + 5);
        for i in (start + 5)..aligned.len() {
            let (_, s0, m0) = aligned[i - 5];
            let (_, s1, m1) = aligned[i];
            if s0 > 0.0 && m0 > 0.0 {
                let ex = ((s1 / s0) - 1.0) * 100.0 - ((m1 / m0) - 1.0) * 100.0;
                if ex.is_finite() {
                    rs5_obs.push(ex);
                }
            }
        }
    }
    let rs5_p78 = if rs5_obs.len() >= MIN_RS_OBS {
        linear_percentile(&rs5_obs, 0.78)
    } else {
        None
    };

    // Optional 60d industry correlation and volatility stats
    let (ind_corr, sigma_industry, sigma_ex_industry) = match industry_bars {
        Some(ind_raw) if !ind_raw.is_empty() => {
            let ind_sorted = filter_completed_sorted(ind_raw, today_bj);
            let ind_map: HashMap<&str, f64> = ind_sorted.iter().map(|&(d, b)| (d, b.close)).collect();
            let ind_aligned: Vec<(f64, f64)> = stock_sorted
                .iter()
                .filter_map(|&(d, sb)| ind_map.get(d).map(|&ic| (sb.close, ic)))
                .collect();
            let i_start = ind_aligned.len().saturating_sub(RETURN_WINDOW_DAYS + 1);
            let mut ir_s = Vec::with_capacity(RETURN_WINDOW_DAYS);
            let mut ir_i = Vec::with_capacity(RETURN_WINDOW_DAYS);
            let mut ex_i = Vec::with_capacity(RETURN_WINDOW_DAYS);
            for w in ind_aligned[i_start..].windows(2) {
                let (s0, i0) = w[0];
                let (s1, i1) = w[1];
                if s0 > 0.0 && i0 > 0.0 {
                    let rs = ((s1 / s0) - 1.0) * 100.0;
                    let ri = ((i1 / i0) - 1.0) * 100.0;
                    if rs.is_finite() && ri.is_finite() {
                        ir_s.push(rs);
                        ir_i.push(ri);
                        ex_i.push(rs - ri);
                    }
                }
            }
            if ir_s.len() >= MIN_IND_RETURN_OBS {
                (
                    pearson_corr(&ir_s, &ir_i),
                    winsorized_std(&ir_i).map(|v| v.max(0.5)),
                    winsorized_std(&ex_i).map(|v| v.max(0.6)),
                )
            } else {
                (None, None, None)
            }
        }
        _ => (None, None, None),
    };

    Some(RadarBaseline {
        sample_days,
        sigma_stock,
        sigma_market,
        beta,
        sigma_alpha,
        atr_pct,
        prev_close,
        ma5,
        ma10,
        ma20,
        ma20_slope_pct,
        vol_ma5,
        rs20_p75,
        rs20_p20,
        rs5_p78,
        ind_corr,
        sigma_industry,
        sigma_ex_industry,
    })
}

fn phase_prefix(phase: RadarPhase) -> &'static str {
    match phase {
        RadarPhase::Early => "[盘初观察·待确认] ",
        RadarPhase::Intraday => "[盘中实时] ",
        RadarPhase::Late => "[尾盘确认] ",
        RadarPhase::Closed => "[收盘确认] ",
    }
}

/// Pure, deterministic, history-calibrated classifier for the Swing Strength Radar.
///
/// Priority hierarchy (mutually exclusive, highest wins):
/// 6 = `CounterStrong` (逆势抗跌, tone `"up"`)
/// 5 = `StrongPullback` confirmed support (回踩企稳, tone `"opportunity"`)
/// 4 = `SectorLag` (强板掉队, tone `"down"`)
/// 3 = `SectorLead` (主线共振, tone `"up"`)
/// 2 = `StrongPullback` unconfirmed intraday watch (回调观察, tone `"neutral"`)
/// 1 = `SustainedWeak` (持续偏弱, tone `"weak"`)
/// 0 = `None` (安静/无明显异动)
#[allow(clippy::too_many_arguments)]
pub fn evaluate_strength_radar(
    code: &str,
    market: &str,
    benchmark_code: &str,
    industry_name: Option<String>,
    used_leading: bool,
    stock: (Option<f64>, Option<f64>, Option<f64>),
    market_pct: (Option<f64>, Option<f64>, Option<f64>),
    industry: (Option<f64>, Option<f64>, Option<f64>),
    baseline: Option<&RadarBaseline>,
    live_ctx: &RadarLiveContext,
    previous_kind: Option<StrengthRadarKind>,
) -> StockStrengthRadar {
    let canonical = normalize_cn_code(code, market).unwrap_or_else(|| code.to_string());
    let ind_name = industry_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let (s1, s5, s20) = (clean_pct(stock.0), clean_pct(stock.1), clean_pct(stock.2));
    let (m1, m5, m20) = (
        clean_pct(market_pct.0),
        clean_pct(market_pct.1),
        clean_pct(market_pct.2),
    );
    let (i1, i5, i20) = (
        clean_pct(industry.0),
        clean_pct(industry.1),
        clean_pct(industry.2),
    );

    let (bench_name, bench_short_tag) = benchmark_display_name(benchmark_code, used_leading);
    let phase = live_ctx.phase;
    let phase_mult = if phase == RadarPhase::Early {
        EARLY_PHASE_MULT
    } else {
        1.0
    };
    let h_for = |cand: StrengthRadarKind| -> f64 {
        if matches!(phase, RadarPhase::Intraday | RadarPhase::Late)
            && previous_kind == Some(cand)
        {
            HYSTERESIS_FACTOR
        } else {
            1.0
        }
    };
    let scale = board_fallback_scale(&canonical);
    let prefix = phase_prefix(phase);

    let live_price = clean_pos(live_ctx.price);
    let live_high = clean_pos(live_ctx.high);
    let live_low = clean_pos(live_ctx.low);
    let live_vwap = clean_pos(live_ctx.vwap);
    let live_vol = clean_pos(live_ctx.volume);
    let vol_progress = if live_ctx.vol_progress.is_finite() && live_ctx.vol_progress > 0.0 {
        live_ctx.vol_progress.clamp(0.01, 1.0)
    } else {
        1.0
    };

    let bar_pos = live_ctx
        .bar_pos
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0))
        .or_else(|| match (live_price, live_high, live_low) {
            (Some(p), Some(h), Some(l)) if h > l => Some(((p - l) / (h - l)).clamp(0.0, 1.0)),
            _ => None,
        });

    let above_vwap = match (live_price, live_vwap) {
        (Some(p), Some(vwap)) => Some(p >= vwap),
        _ => None,
    };

    let eff_vr = clean_pos(live_ctx.volume_ratio).or_else(|| {
        let b = baseline?;
        let vol_ma5 = clean_pos(b.vol_ma5)?;
        let vol = live_vol?;
        let denom = vol_ma5 * vol_progress;
        (denom > 0.0).then(|| vol / denom).filter(|v| v.is_finite() && *v > 0.0)
    });

    let beta_for_alpha = baseline.map(|b| b.beta).unwrap_or(1.0);
    let alpha_d1 = match (s1, m1) {
        (Some(sv1), Some(mv1)) => Some(sv1 - beta_for_alpha * mv1),
        _ => None,
    };

    let breadth_total = live_ctx.market_up.saturating_add(live_ctx.market_down);
    let breadth_weak = breadth_total >= 500
        && (live_ctx.market_down as f64) / (breadth_total as f64) >= 0.70;

    let stored_ctx = RadarLiveContext {
        bar_pos,
        price: live_price,
        high: live_high,
        low: live_low,
        vwap: live_vwap,
        volume: live_vol,
        volume_ratio: clean_pos(live_ctx.volume_ratio),
        vol_progress,
        ..live_ctx.clone()
    };

    let make = |kind: Option<StrengthRadarKind>,
                label: &str,
                tone: &str,
                short_tag: String,
                metric_text: String,
                reason: String,
                priority: u8| StockStrengthRadar {
        code: code.to_string(),
        market: market.to_string(),
        kind,
        label: label.to_string(),
        tone: tone.to_string(),
        short_tag,
        metric_text,
        reason,
        priority,
        industry_name: ind_name.clone(),
        used_leading,
        market_d1: m1,
        market_d5: m5,
        market_d20: m20,
        industry_d1: i1,
        industry_d5: i5,
        industry_d20: i20,
        stock_d1: s1,
        stock_d5: s5,
        stock_d20: s20,
        phase,
        benchmark_code: benchmark_code.to_string(),
        benchmark_name: bench_name.to_string(),
        baseline: baseline.cloned(),
        live_ctx: Some(stored_ctx.clone()),
        volume_ratio: eff_vr,
        alpha_d1,
    };

    // 1. CounterStrong (逆势抗跌, priority 6, tone "up")
    if let (Some(sv1), Some(mv1)) = (s1, m1) {
        let h = h_for(StrengthRadarKind::CounterStrong);
        let candle_ok = bar_pos.map(|p| p >= 0.35 * h).unwrap_or(true)
            && !(phase != RadarPhase::Closed
                && above_vwap == Some(false)
                && bar_pos.unwrap_or(0.5) < 0.50);

        let hit = if let Some(b) = baseline {
            let m_weak = mv1 <= -0.8_f64.max(0.9 * b.sigma_market) * phase_mult * h
                || (breadth_weak && mv1 <= -0.3 * h);
            let alpha1 = sv1 - b.beta * mv1;
            let alpha_ok = alpha1 >= 1.0_f64.max(1.1 * b.sigma_alpha) * phase_mult * h;
            let hold_ok = sv1 >= -0.4_f64.max(0.25 * b.atr_pct);
            let ind_ok = i1
                .map(|iv1| sv1 - iv1 >= -0.5_f64.max(0.5 * b.sigma_ex_industry.unwrap_or(1.0)))
                .unwrap_or(true);
            (m_weak && alpha_ok && hold_ok && ind_ok && candle_ok).then_some((alpha1, true))
        } else {
            let m_weak = mv1 <= -0.8 * phase_mult * h || (breadth_weak && mv1 <= -0.3);
            let hold_ok = sv1 >= -0.3 * scale;
            let ex_m1 = sv1 - mv1;
            let ex_ok = ex_m1 >= 1.2 * scale * phase_mult * h;
            let ind_ok = i1.map(|iv1| sv1 - iv1 >= -0.5 * scale).unwrap_or(true);
            (m_weak && hold_ok && ex_ok && ind_ok && candle_ok).then_some((ex_m1, false))
        };

        if let Some((metric_val, is_alpha)) = hit {
            let ind_note = match (&ind_name, i1) {
                (Some(name), Some(iv1)) => format!("，{name} {iv1:+.2}%"),
                _ => String::new(),
            };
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
            return make(
                Some(StrengthRadarKind::CounterStrong),
                "逆势抗跌",
                "up",
                bench_short_tag.to_string(),
                metric_text,
                format!(
                    "{prefix}{bench_name} {mv1:+.2}%，个股 {sv1:+.2}%（{diff_note}）{ind_note}"
                ),
                6,
            );
        }
    }

    // 2. StrongPullback (1A split: Confirmed priority 5 "回踩企稳" vs Watch priority 2 "回调观察")
    // Disabled during Early opening auction window.
    let mut pullback_watch: Option<(String, String, String)> = None;
    if phase != RadarPhase::Early {
        if let Some(sv1) = s1 {
            let h = h_for(StrengthRadarKind::StrongPullback);
            let dist_reject = eff_vr.map(|v| v >= 1.5).unwrap_or(false)
                && bar_pos.map(|p| p < 0.35).unwrap_or(false)
                && sv1 <= -1.0;

            let prereq = if dist_reject {
                None
            } else if let Some(b) = baseline {
                let eff_price = live_price.or_else(|| {
                    b.prev_close.map(|pc| pc * (1.0 + sv1 / 100.0))
                });
                let trend_ok = match (b.ma20, eff_price) {
                    (Some(ma20), Some(ep)) => {
                        ep >= ma20 * 0.995 && b.ma20_slope_pct.unwrap_or(0.0) >= -0.8
                    }
                    _ => true,
                };
                let band_lo = -(1.1 * b.atr_pct).max(1.5).min(5.5);
                let band_hi = (0.35 * b.atr_pct).max(0.3).min(0.8);
                if trend_ok && sv1 >= band_lo && sv1 <= band_hi {
                    let hit_20 = match (s20, m20) {
                        (Some(sv20), Some(mv20)) => {
                            let ex_m20 = sv20 - mv20;
                            let ex_i20 = i20.map(|iv20| sv20 - iv20);
                            let thr_ex = 3.5_f64.max(b.rs20_p75.unwrap_or(5.0)) * h;
                            let thr_s = 2.0_f64.max(b.sigma_stock) * h;
                            let ind_ok = ex_i20.map(|e| e >= 2.0 * h).unwrap_or(true);
                            (ex_m20 >= thr_ex && sv20 >= thr_s && ind_ok)
                                .then_some((20u8, ex_m20, ex_i20))
                        }
                        _ => None,
                    };
                    let hit_5 = match (s5, m5) {
                        (Some(sv5), Some(mv5)) => {
                            let ex_m5 = sv5 - mv5;
                            let ex_i5 = i5.map(|iv5| sv5 - iv5);
                            let thr_ex = 2.5_f64.max(b.rs5_p78.unwrap_or(3.5)) * h;
                            let thr_s = 1.5_f64.max(0.8 * b.sigma_stock) * h;
                            let ind_ok = ex_i5.map(|e| e >= 1.5 * h).unwrap_or(true);
                            (ex_m5 >= thr_ex && sv5 >= thr_s && ind_ok)
                                .then_some((5u8, ex_m5, ex_i5))
                        }
                        _ => None,
                    };
                    hit_20.or(hit_5)
                } else {
                    None
                }
            } else if sv1 >= -4.5 * scale && sv1 <= 0.4 * scale {
                let hit_20 = match (s20, m20) {
                    (Some(sv20), Some(mv20)) => {
                        let ex_m20 = sv20 - mv20;
                        let ex_i20 = i20.map(|iv20| sv20 - iv20);
                        let ex_i20_or_m20 = ex_i20.unwrap_or(ex_m20);
                        (ex_m20 >= 5.0 * scale * h
                            && ex_i20_or_m20 >= 2.5 * scale * h
                            && sv20 >= 3.0 * scale * h)
                            .then_some((20u8, ex_m20, ex_i20))
                    }
                    _ => None,
                };
                let hit_5 = match (s5, m5) {
                    (Some(sv5), Some(mv5)) => {
                        let ex_m5 = sv5 - mv5;
                        let ex_i5 = i5.map(|iv5| sv5 - iv5);
                        let ex_i5_or_m5 = ex_i5.unwrap_or(ex_m5);
                        (ex_m5 >= 3.5 * scale * h
                            && ex_i5_or_m5 >= 2.0 * scale * h
                            && sv5 >= 2.0 * scale * h)
                            .then_some((5u8, ex_m5, ex_i5))
                    }
                    _ => None,
                };
                hit_20.or(hit_5)
            } else {
                None
            };

            if let Some((win, ex_m, ex_i)) = prereq {
                let short_tag = ind_name.clone().unwrap_or_else(|| "波段".to_string());
                let metric_text = format!("{win}日{ex_m:+.1}%");
                let ind_part = match (&ind_name, ex_i) {
                    (Some(name), Some(exi)) => format!("、跑赢{name} {exi:+.1}%"),
                    _ => String::new(),
                };
                let atr_or_2 = baseline.map(|b| b.atr_pct).unwrap_or(2.0);
                let vol_healthy = eff_vr.map(|v| v <= 1.35).unwrap_or(true);
                let has_intraday_confirm = (above_vwap == Some(true)
                    && bar_pos.unwrap_or(0.55) >= 0.45)
                    || (bar_pos.map(|p| p >= 0.55).unwrap_or(false) && sv1 >= -0.5 * atr_or_2);

                if vol_healthy && has_intraday_confirm {
                    let confirm_note = if above_vwap == Some(true) {
                        "站上均价承接确认"
                    } else {
                        "下影收复承接确认"
                    };
                    let vr_note = eff_vr
                        .map(|v| format!("，量比{v:.2}"))
                        .unwrap_or_default();
                    return make(
                        Some(StrengthRadarKind::StrongPullback),
                        "回踩企稳",
                        "opportunity",
                        short_tag,
                        metric_text,
                        format!(
                            "{prefix}近{win}日跑赢{bench_name} {ex_m:+.1}%{ind_part}，今日 {sv1:+.1}%（{confirm_note}{vr_note}）"
                        ),
                        5,
                    );
                } else if eff_vr.map(|v| v <= 1.45).unwrap_or(true) {
                    let vr_note = eff_vr
                        .map(|v| format!("，量比{v:.2}"))
                        .unwrap_or_default();
                    pullback_watch = Some((
                        short_tag,
                        metric_text,
                        format!(
                            "{prefix}近{win}日跑赢{bench_name} {ex_m:+.1}%{ind_part}，今日回落 {sv1:+.1}%（暂未企稳确认{vr_note}）"
                        ),
                    ));
                }
            }
        }
    }

    // 3. SectorLag (强板掉队, priority 4, tone "down")
    if live_ctx.allow_sector_lag {
        if let (Some(name), Some(iv1), Some(sv1)) = (&ind_name, i1, s1) {
            let h = h_for(StrengthRadarKind::SectorLag);
            let ex_i1 = sv1 - iv1;
            let hit = if let Some(b) = baseline {
                let corr_ok = b.ind_corr.map(|c| c >= 0.35).unwrap_or(true);
                let i_strong = iv1 >= 1.8_f64.max(1.2 * b.sigma_industry.unwrap_or(1.0)) * h;
                let lag_deep = ex_i1 <= -1.8_f64.max(1.1 * b.sigma_ex_industry.unwrap_or(1.0)) * h;
                let s_weak = sv1 <= 0.5_f64.min(0.3 * b.atr_pct)
                    && (above_vwap != Some(true) || sv1 <= 0.0);
                corr_ok && i_strong && lag_deep && s_weak
            } else {
                iv1 >= 2.0 * h && ex_i1 <= -2.0 * scale * h && sv1 <= 0.5 * scale
            };
            if hit {
                return make(
                    Some(StrengthRadarKind::SectorLag),
                    "强板掉队",
                    "down",
                    name.clone(),
                    format!("板{iv1:+.1}%"),
                    format!(
                        "{prefix}主行业 {name} 大涨 {iv1:+.2}%，个股 {sv1:+.2}%（跑输 {ex_i1:+.2}%），注意掉队风险"
                    ),
                    4,
                );
            }
        }
    }

    // 4. SectorLead (主线共振, priority 3, tone "up")
    if let (Some(name), Some(iv1), Some(sv1), Some(mv1)) = (&ind_name, i1, s1, m1) {
        let h = h_for(StrengthRadarKind::SectorLead);
        let ex_i1 = sv1 - iv1;
        let hit = if let Some(b) = baseline {
            let i_ok = iv1 >= 1.3_f64.max(0.9 * b.sigma_industry.unwrap_or(1.0)) * phase_mult * h;
            let s_ok = sv1 >= 2.0_f64.max(0.8 * b.atr_pct) * phase_mult * h;
            let ex_i_ok = ex_i1 >= 1.0_f64.max(0.8 * b.sigma_ex_industry.unwrap_or(1.0)) * h;
            let alpha1 = sv1 - b.beta * mv1;
            let alpha_ok = alpha1 >= 1.5_f64.max(1.1 * b.sigma_alpha) * phase_mult * h;
            let vol_ok = eff_vr.map(|v| v >= 1.15 * h).unwrap_or(true);
            let candle_ok = bar_pos.map(|p| p >= 0.55 * h).unwrap_or(true)
                && !(phase != RadarPhase::Closed && above_vwap == Some(false));
            i_ok && s_ok && ex_i_ok && alpha_ok && vol_ok && candle_ok
        } else {
            let ex_m1 = sv1 - mv1;
            iv1 >= 1.5 * phase_mult * h
                && sv1 >= 2.5 * scale * phase_mult * h
                && ex_i1 >= 1.0 * scale * h
                && ex_m1 >= 1.5 * scale * phase_mult * h
        };
        if hit {
            let vr_note = eff_vr
                .map(|v| format!("，量比{v:.2}"))
                .unwrap_or_default();
            return make(
                Some(StrengthRadarKind::SectorLead),
                "主线共振",
                "up",
                name.clone(),
                format!("板{iv1:+.1}%"),
                format!(
                    "{prefix}主行业 {name} 走强 {iv1:+.2}%，个股领涨 {sv1:+.2}%（超额 {ex_i1:+.2}%{vr_note}），板块共振走强"
                ),
                3,
            );
        }
    }

    // 2b. StrongPullback unconfirmed intraday watch (回调观察, priority 2, tone "neutral")
    if let Some((short_tag, metric_text, reason)) = pullback_watch {
        return make(
            Some(StrengthRadarKind::StrongPullback),
            "回调观察",
            "neutral",
            short_tag,
            metric_text,
            reason,
            2,
        );
    }

    // 5. SustainedWeak (持续偏弱, priority 1, tone "weak")
    if let (Some(sv1), Some(sv5), Some(sv20), Some(mv5), Some(mv20)) = (s1, s5, s20, m5, m20) {
        let h = h_for(StrengthRadarKind::SustainedWeak);
        let ex_m5 = sv5 - mv5;
        let ex_m20 = sv20 - mv20;
        let hit = if let Some(b) = baseline {
            let eff_price = live_price.or_else(|| {
                b.prev_close.map(|pc| pc * (1.0 + sv1 / 100.0))
            });
            let below_ma20 = match (b.ma20, eff_price) {
                (Some(ma20), Some(ep)) => ep < ma20,
                _ => true,
            };
            let thr_20 = -4.0_f64.min(b.rs20_p20.unwrap_or(-5.0)) * h;
            let ex20_ok = ex_m20 <= thr_20 && ex_m20 <= -1.6 * b.sigma_stock * h;
            let ex5_ok = ex_m5 <= -2.0_f64.max(0.9 * b.sigma_stock) * h;
            let s1_ok = sv1 <= 1.0_f64.min(0.4 * b.atr_pct);
            let ind_weak = if b.ind_corr.unwrap_or(1.0) >= 0.35 {
                i5.map(|iv5| sv5 - iv5 <= -1.5 * h).unwrap_or(true)
                    && i20.map(|iv20| sv20 - iv20 <= -3.0 * h).unwrap_or(true)
            } else {
                true
            };
            below_ma20 && ex20_ok && ex5_ok && s1_ok && ind_weak
        } else {
            let ind_weak = i5.map(|iv5| sv5 - iv5 <= -1.5 * scale * h).unwrap_or(true)
                && i20.map(|iv20| sv20 - iv20 <= -3.0 * scale * h).unwrap_or(true);
            ex_m5 <= -2.5 * scale * h
                && ex_m20 <= -5.0 * scale * h
                && sv1 <= 1.0 * scale
                && ind_weak
        };
        if hit {
            let short_tag = ind_name.clone().unwrap_or_else(|| "弱势".to_string());
            let tail = if eff_vr.map(|v| v >= 1.3).unwrap_or(false) {
                "放量走弱/超跌，防盲目追空、等右侧企稳"
            } else {
                "缩量持续跑输，弱势格局暂观望"
            };
            let reason = match (&ind_name, i5, i20) {
                (Some(name), Some(iv5), Some(iv20)) => format!(
                    "{prefix}近5日跑输{bench_name} {ex_m5:+.1}%（跑输{name} {:+.1}%），近20日跑输{bench_name} {ex_m20:+.1}%（跑输{name} {:+.1}%），{tail}",
                    sv5 - iv5,
                    sv20 - iv20
                ),
                _ => format!(
                    "{prefix}近5日跑输{bench_name} {ex_m5:+.1}%，近20日跑输{bench_name} {ex_m20:+.1}%，{tail}"
                ),
            };
            return make(
                Some(StrengthRadarKind::SustainedWeak),
                "持续偏弱",
                "weak",
                short_tag,
                format!("20日{ex_m20:+.1}%"),
                reason,
                1,
            );
        }
    }

    // 6. Quiet / no standout signal
    make(None, "", "", String::new(), String::new(), String::new(), 0)
}

/// Lean cached Eastmoney client for the Swing Strength Radar and SSE intraday curves.
///
/// Constructor is strictly pure and never touches `shared_client()`.
pub struct StockBoardClient {
    industry_map_cache: TtlCache<(String, String)>,
    industry_daily_cache: TtlCache<(usize, Vec<KLineData>)>,
    intraday_cache: TtlCache<BenchmarkIntradayCurve>,
    ulist_cache: TtlCache<UlistQuote>,
    host_cooldowns: Mutex<HashMap<String, Instant>>,
}

impl Default for StockBoardClient {
    fn default() -> Self {
        Self::new()
    }
}

impl StockBoardClient {
    pub fn new() -> Self {
        Self {
            industry_map_cache: TtlCache::new(INDUSTRY_MAP_CACHE_MAX),
            industry_daily_cache: TtlCache::new(INDUSTRY_DAILY_CACHE_MAX),
            intraday_cache: TtlCache::new(INTRADAY_CACHE_MAX),
            ulist_cache: TtlCache::new(ULIST_CACHE_MAX),
            host_cooldowns: Mutex::new(HashMap::new()),
        }
    }

    fn host_in_cooldown(&self, host: &str) -> bool {
        let g = self.host_cooldowns.lock().unwrap_or_else(|e| e.into_inner());
        g.get(host)
            .map(|started| started.elapsed() < ERROR_COOLDOWN)
            .unwrap_or(false)
    }

    fn mark_host_failed(&self, host: &str) {
        let mut g = self.host_cooldowns.lock().unwrap_or_else(|e| e.into_inner());
        g.insert(host.to_string(), Instant::now());
    }

    fn clear_host_failed(&self, host: &str) {
        let mut g = self.host_cooldowns.lock().unwrap_or_else(|e| e.into_inner());
        g.remove(host);
    }

    async fn fetch_ulist_batched(&self, secids: &[String]) -> HashMap<String, UlistQuote> {
        let ttl = ulist_ttl(MarketSession::current());
        let mut out: HashMap<String, UlistQuote> = HashMap::with_capacity(secids.len());
        let mut missing: Vec<String> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();

        for secid in secids {
            if !seen.insert(secid.as_str()) {
                continue;
            }
            let (fresh, stale) = self.ulist_cache.get_with_stale(secid, ttl);
            if let Some(q) = fresh {
                out.insert(secid.clone(), q);
            } else {
                if let Some(q) = stale {
                    out.insert(secid.clone(), q);
                }
                missing.push(secid.clone());
            }
        }

        if missing.is_empty() || self.host_in_cooldown(HOST_PUSH2DELAY) {
            return out;
        }

        let mut failed = false;
        for chunk in missing.chunks(ULIST_CHUNK_SIZE) {
            let csv = chunk.join(",");
            let url = format!(
                "{EASTMONEY_ULIST_BASE}?fltt=2&invt=2&secids={csv}&fields=f12,f13,f14,f3,f109,f110"
            );
            match headers::http_get_json::<Value>(
                &url,
                EASTMONEY_REFERER,
                "eastmoney",
                "波段强弱行情",
                Some(REQUEST_TIMEOUT),
            )
            .await
            {
                Ok(body) => {
                    for q in parse_ulist_quotes(&body) {
                        self.ulist_cache.insert(q.secid.clone(), q.clone());
                        out.insert(q.secid.clone(), q);
                    }
                }
                Err(e) => {
                    log::debug!("[board_strength] ulist.np batch failed: {e}");
                    failed = true;
                    break;
                }
            }
        }

        if failed {
            self.mark_host_failed(HOST_PUSH2DELAY);
        } else {
            self.clear_host_failed(HOST_PUSH2DELAY);
        }
        out
    }

    /// Resolve Eastmoney primary industry `(bk_code, merged_name)` for CN `GP-A` items.
    ///
    /// Returns `(resolved_by_sym_key, newly_discovered)` where each newly discovered entry is
    /// `(code, market, bk_code, merged_name)`.
    pub async fn resolve_primary_industries(
        &self,
        items: &[(String, String)],
        known_industries: &HashMap<String, (String, String)>,
    ) -> (
        HashMap<String, (String, String)>,
        Vec<(String, String, String, String)>,
    ) {
        let mut resolved: HashMap<String, (String, String)> = HashMap::new();
        let mut missing: Vec<(String, String, String, String)> = Vec::new();
        let mut seen_missing: HashSet<String> = HashSet::new();

        for (code, market) in items {
            let Some((canonical, secid)) = to_eastmoney_secid(code, market) else {
                continue;
            };
            if cn_category(&canonical) != "GP-A" {
                continue;
            }
            let key = sym_key(market, code);
            let canon_key = sym_key(market, &canonical);
            if let Some(pair) = known_industries
                .get(&key)
                .or_else(|| known_industries.get(&canon_key))
                .cloned()
                .or_else(|| self.industry_map_cache.get(&canonical, INDUSTRY_MAP_TTL))
            {
                resolved.insert(key, pair);
            } else if seen_missing.insert(canonical.clone()) {
                missing.push((code.clone(), market.clone(), canonical, secid));
            }
        }

        let mut newly_discovered: Vec<(String, String, String, String)> = Vec::new();
        if !missing.is_empty() && !self.host_in_cooldown(HOST_PUSH2DELAY) {
            let sem = Arc::new(Semaphore::new(WATCHLIST_SPT1_CONCURRENCY));
            let mut handles = Vec::with_capacity(missing.len());
            for (code, market, canonical, secid) in missing {
                let sem = Arc::clone(&sem);
                handles.push(tokio::spawn(async move {
                    let _permit = sem.acquire().await.ok()?;
                    let url = format!(
                        "{EASTMONEY_SLIST_BASE}?fltt=2&invt=2&spt=1&secid={secid}&fields=f12,f14,f19&pn=1&pz=5&po=1&fid=f3"
                    );
                    match headers::http_get_json::<Value>(
                        &url,
                        EASTMONEY_REFERER,
                        "eastmoney",
                        "所属行业",
                        Some(SPT1_WATCHLIST_TIMEOUT),
                    )
                    .await
                    {
                        Ok(body) => Some((code, market, canonical, Ok(parse_spt1_primary(&body)))),
                        Err(e) => Some((code, market, canonical, Err(e))),
                    }
                }));
            }

            let mut any_err = false;
            let mut any_ok = false;
            for handle in handles {
                let Ok(Some((code, market, canonical, res))) = handle.await else {
                    continue;
                };
                match res {
                    Ok(Some(pair)) => {
                        any_ok = true;
                        self.industry_map_cache
                            .insert(canonical, pair.clone());
                        let key = sym_key(&market, &code);
                        resolved.insert(key, pair.clone());
                        newly_discovered.push((code, market, pair.0, pair.1));
                    }
                    Ok(None) => {
                        any_ok = true;
                    }
                    Err(e) => {
                        any_err = true;
                        log::debug!("[board_strength] spt=1 failed for {canonical}: {e}");
                    }
                }
            }
            if any_err && !any_ok {
                self.mark_host_failed(HOST_PUSH2DELAY);
            }
        }

        (resolved, newly_discovered)
    }

    /// Fetch daily klines for Eastmoney industry boards (`90.{bk_code}`), up to `limit` bars
    /// (typically 750 for 2.5y backtests). Cached entries with a smaller requested limit are
    /// transparently refreshed.
    pub async fn fetch_industry_daily_history(
        &self,
        bk_codes: &[String],
        limit: usize,
    ) -> HashMap<String, Vec<KLineData>> {
        let req_limit = limit.clamp(80, 1000);
        let mut out: HashMap<String, Vec<KLineData>> = HashMap::new();
        let mut missing: Vec<String> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();

        for bk in bk_codes {
            if !validate_bk_code(bk) || !seen.insert(bk.as_str()) {
                continue;
            }
            let (fresh, stale) = self.industry_daily_cache.get_with_stale(bk, INDUSTRY_DAILY_TTL);
            if let Some((cached_limit, bars)) = fresh {
                if cached_limit >= req_limit {
                    out.insert(bk.clone(), bars);
                    continue;
                }
                out.insert(bk.clone(), bars);
                missing.push(bk.clone());
            } else {
                if let Some((_, bars)) = stale {
                    out.insert(bk.clone(), bars);
                }
                missing.push(bk.clone());
            }
        }

        if missing.is_empty() || self.host_in_cooldown(HOST_PUSH2HIS) {
            return out;
        }

        let sem = Arc::new(Semaphore::new(WATCHLIST_SPT1_CONCURRENCY));
        let mut handles = Vec::with_capacity(missing.len());
        for bk in missing {
            let sem = Arc::clone(&sem);
            handles.push(tokio::spawn(async move {
                let _permit = sem.acquire().await.ok()?;
                let url = format!(
                    "{EASTMONEY_KLINE_BASE}?secid=90.{bk}&fields1=f1,f2,f3,f4,f5,f6&fields2=f51,f52,f53,f54,f55,f56,f57,f58&klt=101&fqt=1&end=20500101&lmt={req_limit}"
                );
                let res = headers::http_get_json::<Value>(
                    &url,
                    EASTMONEY_REFERER,
                    "eastmoney",
                    "行业日K",
                    Some(INDUSTRY_DAILY_TIMEOUT),
                )
                .await
                .map(|body| parse_eastmoney_daily_klines(&body));
                Some((bk, res))
            }));
        }

        let mut any_ok = false;
        let mut any_err = false;
        for handle in handles {
            let Ok(Some((bk, res))) = handle.await else {
                continue;
            };
            match res {
                Ok(bars) if !bars.is_empty() => {
                    any_ok = true;
                    self.industry_daily_cache
                        .insert(bk.clone(), (req_limit, bars.clone()));
                    out.insert(bk, bars);
                }
                Ok(_) => {
                    any_ok = true;
                }
                Err(e) => {
                    any_err = true;
                    log::debug!("[board_strength] industry daily failed for {bk}: {e}");
                }
            }
        }

        if any_err && !any_ok {
            self.mark_host_failed(HOST_PUSH2HIS);
        } else if any_ok {
            self.clear_host_failed(HOST_PUSH2HIS);
        }
        out
    }

    async fn fetch_industry_daily_batched(
        &self,
        bk_codes: &[String],
    ) -> HashMap<String, Vec<KLineData>> {
        self.fetch_industry_daily_history(bk_codes, 80).await
    }

    /// Lightweight live benchmark & primary industry quote fetcher for the unified live signal
    /// engine (skips fetching individual stock quotes since callers already hold 2s live `Quote`s).
    pub async fn fetch_live_strength_quotes(
        &self,
        items: &[(String, String)],
        known_industries: &HashMap<String, (String, String)>,
        leading_client: &IndexLeadingClient,
        market_mode: &str,
    ) -> (
        HashMap<String, LiveStrengthQuote>,
        Vec<(String, String, String, String)>,
    ) {
        struct Entry {
            key: String,
            bench_code: &'static str,
            industry: Option<(String, String)>,
        }

        let (resolved_ind, newly_discovered) = self
            .resolve_primary_industries(items, known_industries)
            .await;

        let mut entries: Vec<Entry> = Vec::with_capacity(items.len());
        let mut secid_set: HashSet<String> = HashSet::new();
        let mut needed_benchmarks: Vec<(&'static str, &'static str)> = Vec::new();
        let mut seen_benches: HashSet<&'static str> = HashSet::new();

        for (code, market) in items {
            let Some((canonical, _)) = to_eastmoney_secid(code, market) else {
                continue;
            };
            let cat = cn_category(&canonical);
            if cat == "ZS" {
                continue;
            }
            let (bench_code, bench_secid, _) = benchmark_for_radar(&canonical);
            if seen_benches.insert(bench_code) {
                needed_benchmarks.push((bench_code, bench_secid));
                secid_set.insert(bench_secid.to_string());
            }
            let key = sym_key(market, code);
            let industry = if cat == "GP-A" {
                resolved_ind.get(&key).cloned()
            } else {
                None
            };
            if let Some((ref bk, _)) = industry {
                if validate_bk_code(bk) {
                    secid_set.insert(format!("90.{bk}"));
                }
            }
            entries.push(Entry {
                key,
                bench_code,
                industry,
            });
        }

        if entries.is_empty() {
            return (HashMap::new(), newly_discovered);
        }

        let secids: Vec<String> = secid_set.into_iter().collect();
        let leading_fut = async {
            let mut map: HashMap<&'static str, super::leading::LeadingCurve> = HashMap::new();
            if market_mode == "weighted" {
                return map;
            }
            let mut handles = Vec::with_capacity(needed_benchmarks.len());
            for &(bench_code, _) in &needed_benchmarks {
                handles.push(async move {
                    let res = leading_client.fetch_leading(bench_code, "CN").await;
                    (bench_code, res.ok().flatten())
                });
            }
            for (bench_code, opt) in futures_join_all(handles).await {
                if let Some(curve) = opt {
                    map.insert(bench_code, curve);
                }
            }
            map
        };

        let (quotes, leading_curves) =
            tokio::join!(self.fetch_ulist_batched(&secids), leading_fut);

        let mut bench_live: HashMap<&'static str, (Option<f64>, bool)> =
            HashMap::with_capacity(needed_benchmarks.len());
        for &(bench_code, bench_secid) in &needed_benchmarks {
            let bq = quotes.get(bench_secid);
            let lc = leading_curves.get(bench_code);
            let leading_d1 = lc.and_then(|c| c.latest_leading_pct());
            let weighted_d1 = bq
                .and_then(|q| q.d1)
                .or_else(|| lc.and_then(|c| c.latest_weighted_pct()));
            bench_live.insert(
                bench_code,
                resolve_market_d1(market_mode, leading_d1, weighted_d1),
            );
        }

        let mut out = HashMap::with_capacity(entries.len());
        for e in entries {
            let (benchmark_d1, used_leading) = bench_live
                .get(e.bench_code)
                .copied()
                .unwrap_or((None, false));
            let (industry_code, industry_name, industry_d1, industry_d5, industry_d20) =
                match e.industry {
                    Some((bk, name)) => {
                        let iq = quotes.get(&format!("90.{bk}"));
                        (
                            Some(bk),
                            Some(name),
                            iq.and_then(|q| q.d1),
                            iq.and_then(|q| q.d5),
                            iq.and_then(|q| q.d20),
                        )
                    }
                    None => (None, None, None, None, None),
                };
            out.insert(
                e.key,
                LiveStrengthQuote {
                    benchmark_code: e.bench_code.to_string(),
                    benchmark_d1,
                    used_leading,
                    industry_code,
                    industry_name,
                    industry_d1,
                    industry_d5,
                    industry_d20,
                },
            );
        }

        (out, newly_discovered)
    }

    /// Batch-compute Swing Strength Radars for CN stocks/ETFs/LOFs (skipping non-CN and indices).
    ///
    /// Returns `(radars_by_sym_key, newly_discovered_industries)` where each newly discovered
    /// entry is `(code, market, bk_code, merged_name)`.
    pub async fn fetch_strength_radars(
        &self,
        items: &[RadarSymbolInput],
        known_industries: &HashMap<String, (String, String)>,
        history: &RadarHistoryInputs,
        market_ctx: &RadarMarketContext,
        leading_client: &IndexLeadingClient,
        market_mode: &str,
    ) -> (
        HashMap<String, StockStrengthRadar>,
        Vec<(String, String, String, String)>,
    ) {
        struct PreparedItem<'a> {
            input: &'a RadarSymbolInput,
            canonical: String,
            em_secid: String,
            sym_key: String,
            bench_code: &'static str,
            bench_secid: &'static str,
            industry: Option<(String, String)>,
        }

        let mut prepared: Vec<PreparedItem<'_>> = Vec::with_capacity(items.len());
        let mut missing_spt1: Vec<(usize, String)> = Vec::new();

        for item in items {
            let Some((canonical, secid)) = to_eastmoney_secid(&item.code, &item.market) else {
                continue;
            };
            let cat = cn_category(&canonical);
            if cat == "ZS" {
                continue;
            }
            let (bench_code, bench_secid, _) = benchmark_for_radar(&canonical);
            let key = sym_key(&item.market, &item.code);
            let canon_key = sym_key(&item.market, &canonical);
            let is_gp_a = cat == "GP-A";

            let industry = if is_gp_a {
                known_industries
                    .get(&key)
                    .or_else(|| known_industries.get(&canon_key))
                    .cloned()
                    .or_else(|| self.industry_map_cache.get(&canonical, INDUSTRY_MAP_TTL))
            } else {
                None
            };

            let idx = prepared.len();
            if is_gp_a && industry.is_none() {
                missing_spt1.push((idx, secid.clone()));
            }
            prepared.push(PreparedItem {
                input: item,
                canonical,
                em_secid: secid,
                sym_key: key,
                bench_code,
                bench_secid,
                industry,
            });
        }

        if prepared.is_empty() {
            return (HashMap::new(), Vec::new());
        }

        let mut newly_discovered: Vec<(String, String, String, String)> = Vec::new();

        if !missing_spt1.is_empty() && !self.host_in_cooldown(HOST_PUSH2DELAY) {
            let sem = Arc::new(Semaphore::new(WATCHLIST_SPT1_CONCURRENCY));
            let mut handles = Vec::with_capacity(missing_spt1.len());
            for (idx, secid) in missing_spt1 {
                let sem = Arc::clone(&sem);
                handles.push(tokio::spawn(async move {
                    let _permit = sem.acquire().await.ok()?;
                    let url = format!(
                        "{EASTMONEY_SLIST_BASE}?fltt=2&invt=2&spt=1&secid={secid}&fields=f12,f14,f19&pn=1&pz=5&po=1&fid=f3"
                    );
                    match headers::http_get_json::<Value>(
                        &url,
                        EASTMONEY_REFERER,
                        "eastmoney",
                        "所属行业",
                        Some(SPT1_WATCHLIST_TIMEOUT),
                    )
                    .await
                    {
                        Ok(body) => Some((idx, Ok(parse_spt1_primary(&body)))),
                        Err(e) => Some((idx, Err(e))),
                    }
                }));
            }

            let mut any_err = false;
            let mut any_ok = false;
            for handle in handles {
                let Ok(Some((idx, res))) = handle.await else {
                    continue;
                };
                match res {
                    Ok(Some(pair)) => {
                        any_ok = true;
                        self.industry_map_cache
                            .insert(prepared[idx].canonical.clone(), pair.clone());
                        newly_discovered.push((
                            prepared[idx].input.code.clone(),
                            prepared[idx].input.market.clone(),
                            pair.0.clone(),
                            pair.1.clone(),
                        ));
                        prepared[idx].industry = Some(pair);
                    }
                    Ok(None) => {
                        any_ok = true;
                    }
                    Err(e) => {
                        any_err = true;
                        log::debug!(
                            "[board_strength] spt=1 failed for {}: {e}",
                            prepared[idx].canonical
                        );
                    }
                }
            }
            if any_err && !any_ok {
                self.mark_host_failed(HOST_PUSH2DELAY);
            }
        }

        // Single deduplicated batch: all needed benchmarks + every stock/ETF + every distinct primary industry.
        let mut secid_set: HashSet<String> = HashSet::new();
        let mut needed_benchmarks: Vec<(&'static str, &'static str)> = Vec::new();
        let mut seen_benches: HashSet<&'static str> = HashSet::new();
        let mut needed_ind_bks: Vec<String> = Vec::new();
        let mut seen_bks: HashSet<String> = HashSet::new();

        for p in &prepared {
            if seen_benches.insert(p.bench_code) {
                needed_benchmarks.push((p.bench_code, p.bench_secid));
                secid_set.insert(p.bench_secid.to_string());
            }
            secid_set.insert(p.em_secid.clone());
            if let Some((ref bk, _)) = p.industry {
                if validate_bk_code(bk) {
                    secid_set.insert(format!("90.{bk}"));
                    if seen_bks.insert(bk.clone()) {
                        needed_ind_bks.push(bk.clone());
                    }
                }
            }
        }
        let secids: Vec<String> = secid_set.into_iter().collect();

        // Concurrently fetch ulist quotes, industry daily klines, and per-benchmark leading curves.
        let leading_fut = async {
            let mut map: HashMap<&'static str, super::leading::LeadingCurve> = HashMap::new();
            if market_mode == "weighted" {
                return map;
            }
            let mut handles = Vec::with_capacity(needed_benchmarks.len());
            for &(bench_code, _) in &needed_benchmarks {
                handles.push(async move {
                    let res = leading_client.fetch_leading(bench_code, "CN").await;
                    (bench_code, res.ok().flatten())
                });
            }
            for (bench_code, opt) in futures_join_all(handles).await {
                if let Some(curve) = opt {
                    map.insert(bench_code, curve);
                }
            }
            map
        };

        let (quotes, industry_dailies, leading_curves) = tokio::join!(
            self.fetch_ulist_batched(&secids),
            self.fetch_industry_daily_batched(&needed_ind_bks),
            leading_fut,
        );

        let mut bench_market_pct: HashMap<&'static str, ((Option<f64>, Option<f64>, Option<f64>), bool)> =
            HashMap::with_capacity(needed_benchmarks.len());
        for &(bench_code, bench_secid) in &needed_benchmarks {
            let bq = quotes.get(bench_secid);
            let lc = leading_curves.get(bench_code);
            let leading_d1 = lc.and_then(|c| c.latest_leading_pct());
            let weighted_d1 = bq
                .and_then(|q| q.d1)
                .or_else(|| lc.and_then(|c| c.latest_weighted_pct()));
            let (m1, used_leading) = resolve_market_d1(market_mode, leading_d1, weighted_d1);
            bench_market_pct.insert(
                bench_code,
                ((m1, bq.and_then(|q| q.d5), bq.and_then(|q| q.d20)), used_leading),
            );
        }

        let mut radars = HashMap::with_capacity(prepared.len());
        for p in prepared {
            let stock_quote = quotes.get(&p.em_secid);
            let stock_pct = (
                clean_pct(p.input.live_pct).or_else(|| stock_quote.and_then(|q| q.d1)),
                stock_quote.and_then(|q| q.d5),
                stock_quote.and_then(|q| q.d20),
            );
            let (market_pct, used_leading) = bench_market_pct
                .get(p.bench_code)
                .copied()
                .unwrap_or(((None, None, None), false));

            let (industry_name, industry_pct, ind_bars) = match p.industry {
                Some((bk, name)) => {
                    let iq = quotes.get(&format!("90.{bk}"));
                    let bars = industry_dailies.get(&bk).map(|v| v.as_slice());
                    (
                        Some(name),
                        (
                            iq.and_then(|q| q.d1),
                            iq.and_then(|q| q.d5),
                            iq.and_then(|q| q.d20),
                        ),
                        bars,
                    )
                }
                None => (None, (None, None, None), None),
            };

            let stock_bars = history
                .stocks
                .get(&p.sym_key)
                .or_else(|| history.stocks.get(&sym_key(&p.input.market, &p.canonical)))
                .or_else(|| history.stocks.get(&p.canonical));
            let bench_bars = history
                .benchmarks
                .get(p.bench_code)
                .or_else(|| history.benchmarks.get(&sym_key("CN", p.bench_code)));

            let baseline = match (stock_bars, bench_bars) {
                (Some(sb), Some(bb)) => {
                    compute_radar_baseline(sb, bb, ind_bars, &market_ctx.today_bj)
                }
                _ => None,
            };

            let live_ctx = RadarLiveContext {
                phase: market_ctx.phase,
                allow_sector_lag: market_ctx.allow_sector_lag,
                vol_progress: market_ctx.vol_progress,
                volume_ratio: p.input.volume_ratio,
                vwap: p.input.vwap,
                bar_pos: None,
                price: p.input.price,
                high: p.input.high,
                low: p.input.low,
                volume: p.input.volume,
                market_up: market_ctx.market_up,
                market_down: market_ctx.market_down,
            };

            let radar = evaluate_strength_radar(
                &p.input.code,
                &p.input.market,
                p.bench_code,
                industry_name,
                used_leading,
                stock_pct,
                market_pct,
                industry_pct,
                baseline.as_ref(),
                &live_ctx,
                p.input.previous_kind,
            );
            radars.insert(p.sym_key, radar);
        }

        (radars, newly_discovered)
    }

    /// Fetch intraday percentage curve ONLY for `"sh000001_leading"` and `"sh000001_weighted"`.
    /// `date` selects a historical session (`YYYY-MM-DD`); omit it for the live trading day.
    /// When leading data is missing, the overlay falls back to CSI 1000 (`sh000852`).
    pub async fn fetch_market_intraday(
        &self,
        id: &str,
        leading_client: &IndexLeadingClient,
        date: Option<&str>,
    ) -> Result<Option<BenchmarkIntradayCurve>, AppError> {
        let trimmed = id.trim();
        let weighted = match trimmed {
            "sh000001_leading" => false,
            "sh000001_weighted" => true,
            _ => return Ok(None),
        };

        let today = beijing_today_dash();
        let hist_date = date
            .map(str::trim)
            .filter(|d| !d.is_empty() && *d != today);
        let cache_key = match hist_date {
            Some(d) => format!("{trimmed}:{d}"),
            None => trimmed.to_string(),
        };
        let ttl = if hist_date.is_some() {
            Duration::from_secs(3600)
        } else {
            intraday_ttl(MarketSession::current())
        };
        let (fresh, stale) = self.intraday_cache.get_with_stale(&cache_key, ttl);
        if fresh.is_some() {
            return Ok(fresh);
        }

        let leading_res = match hist_date {
            Some(d) => leading_client.fetch_leading_on_date("sh000001", "CN", d).await,
            None => leading_client.fetch_leading("sh000001", "CN").await,
        };

        match leading_res {
            Ok(Some(mut curve)) => {
                if curve.pre_close.filter(|v| v.is_finite() && *v > 0.0).is_none() {
                    if let Some(d) = hist_date {
                        curve.pre_close = index_prev_close(d).await;
                    }
                }
                let converted = curve.to_intraday_pct_curve(weighted);
                if let Some(ref c) = converted {
                    self.intraday_cache.insert(cache_key.clone(), c.clone());
                    return Ok(converted);
                }
            }
            Ok(None) => {}
            Err(e) => {
                if stale.is_some() {
                    return Ok(stale);
                }
                if hist_date.is_none() && weighted {
                    return Err(e);
                }
                log::debug!("[market] leading curve failed ({trimmed} {hist_date:?}): {e}");
            }
        }

        let session_date = hist_date.unwrap_or(today.as_str());
        if !weighted {
            if let Some(curve) = csi1000_curve_from_hist_minute(session_date).await {
                self.intraday_cache.insert(cache_key.clone(), curve.clone());
                return Ok(Some(curve));
            }
        } else if let Some(d) = hist_date {
            if let Some(curve) = index_pct_curve_from_hist_minute(
                "sh000001",
                d,
                "sh000001_weighted",
                "上证指数",
            )
            .await
            {
                self.intraday_cache.insert(cache_key.clone(), curve.clone());
                return Ok(Some(curve));
            }
        }
        Ok(stale)
    }
}

async fn index_prev_close(date: &str) -> Option<f64> {
    hist_minute::fetch_historical_minute("sh000001", "CN", date, None, None)
        .await
        .ok()
        .flatten()
        .and_then(|data| data.prev_close)
        .filter(|v| v.is_finite() && *v > 0.0)
}

async fn csi1000_curve_from_hist_minute(date: &str) -> Option<BenchmarkIntradayCurve> {
    index_pct_curve_from_hist_minute("sh000852", date, "sh000852", "中证1000").await
}

async fn index_pct_curve_from_hist_minute(
    code: &str,
    date: &str,
    id: &str,
    name: &str,
) -> Option<BenchmarkIntradayCurve> {
    let data = hist_minute::fetch_historical_minute(code, "CN", date, None, None)
        .await
        .ok()
        .flatten()?;
    pct_curve_from_hist_minute(&data, id, name)
}

fn pct_curve_from_hist_minute(
    data: &crate::domain::HistoricalMinuteData,
    id: &str,
    name: &str,
) -> Option<BenchmarkIntradayCurve> {
    let pre_close = data.prev_close.filter(|v| v.is_finite() && *v > 0.0)?;
    let points: Vec<(String, f64)> = data
        .bars
        .iter()
        .filter(|bar| bar.price.is_finite() && bar.price > 0.0 && bar.time.len() >= 16)
        .map(|bar| {
            (
                bar.time[..16].to_string(),
                ((bar.price - pre_close) / pre_close) * 100.0,
            )
        })
        .collect();
    if points.is_empty() {
        return None;
    }
    Some(BenchmarkIntradayCurve {
        id: id.to_string(),
        name: name.to_string(),
        date: data.date.clone(),
        pre_close,
        points,
    })
}

/// Minimal dependency-free concurrent join over a small Vec of futures (<= 4 benchmarks).
async fn futures_join_all<F: std::future::Future>(futs: Vec<F>) -> Vec<F::Output> {
    let mut iter = futs.into_iter();
    let f0 = iter.next();
    let f1 = iter.next();
    let f2 = iter.next();
    let f3 = iter.next();
    let rest: Vec<F> = iter.collect();

    let mut out = Vec::new();
    match (f0, f1, f2, f3) {
        (Some(a), Some(b), Some(c), Some(d)) => {
            let (ra, rb, rc, rd) = tokio::join!(a, b, c, d);
            out.push(ra);
            out.push(rb);
            out.push(rc);
            out.push(rd);
        }
        (Some(a), Some(b), Some(c), None) => {
            let (ra, rb, rc) = tokio::join!(a, b, c);
            out.push(ra);
            out.push(rb);
            out.push(rc);
        }
        (Some(a), Some(b), None, None) => {
            let (ra, rb) = tokio::join!(a, b);
            out.push(ra);
            out.push(rb);
        }
        (Some(a), None, None, None) => {
            out.push(a.await);
        }
        _ => {}
    }
    for f in rest {
        out.push(f.await);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed_ctx() -> RadarLiveContext {
        RadarLiveContext {
            phase: RadarPhase::Closed,
            allow_sector_lag: true,
            vol_progress: 1.0,
            volume_ratio: None,
            vwap: None,
            bar_pos: None,
            price: None,
            high: None,
            low: None,
            volume: None,
            market_up: 2000,
            market_down: 2000,
        }
    }

    fn make_bar(date: &str, close: f64, volume: u64) -> KLineData {
        KLineData {
            date: date.to_string(),
            open: close * 0.995,
            high: close * 1.01,
            low: close * 0.99,
            close,
            volume,
            turnover: close * volume as f64,
        }
    }

    fn sample_baseline() -> RadarBaseline {
        RadarBaseline {
            sample_days: 100,
            sigma_stock: 2.0,
            sigma_market: 1.0,
            beta: 1.0,
            sigma_alpha: 1.2,
            atr_pct: 2.5,
            prev_close: Some(100.0),
            ma5: Some(99.0),
            ma10: Some(98.0),
            ma20: Some(95.0),
            ma20_slope_pct: Some(1.5),
            vol_ma5: Some(1_000_000.0),
            rs20_p75: Some(5.0),
            rs20_p20: Some(-5.0),
            rs5_p78: Some(3.5),
            ind_corr: Some(0.65),
            sigma_industry: Some(1.4),
            sigma_ex_industry: Some(1.3),
        }
    }

    #[test]
    fn converts_cn_symbols_to_eastmoney_secid() {
        assert_eq!(
            to_eastmoney_secid("sh600519", "CN"),
            Some(("sh600519".to_string(), "1.600519".to_string()))
        );
        assert_eq!(
            to_eastmoney_secid("600519", "CN"),
            Some(("sh600519".to_string(), "1.600519".to_string()))
        );
        assert_eq!(
            to_eastmoney_secid("s_sh000001", "CN"),
            Some(("sh000001".to_string(), "1.000001".to_string()))
        );
        assert_eq!(
            to_eastmoney_secid("sz300750", "CN"),
            Some(("sz300750".to_string(), "0.300750".to_string()))
        );
        assert_eq!(
            to_eastmoney_secid("bj920185", "CN"),
            Some(("bj920185".to_string(), "0.920185".to_string()))
        );
        assert_eq!(to_eastmoney_secid("AAPL", "US"), None);
        assert_eq!(to_eastmoney_secid("00700", "HK"), None);
        assert_eq!(to_eastmoney_secid("", "CN"), None);
    }

    #[test]
    fn maps_per_board_benchmarks_including_star_etf() {
        assert_eq!(benchmark_for_radar("sz300750"), ("sz399006", "0.399006", "创业板"));
        assert_eq!(benchmark_for_radar("sh688981"), ("sh000688", "1.000688", "科创50"));
        assert_eq!(benchmark_for_radar("sh588000"), ("sh000688", "1.000688", "科创50"));
        assert_eq!(benchmark_for_radar("bj920185"), ("bj899050", "0.899050", "北证50"));
        assert_eq!(benchmark_for_radar("sh600519"), ("sh000001", "1.000001", "上证"));
        assert_eq!(benchmark_for_radar("sz000001"), ("sh000001", "1.000001", "上证"));
        assert_eq!(benchmark_for_radar("sh510300"), ("sh000001", "1.000001", "上证"));
        assert_eq!(benchmark_display_name("sh000001", true), ("上证领先", "领先"));
        assert_eq!(benchmark_display_name("sh000001", false), ("上证加权", "加权"));
        assert_eq!(benchmark_display_name("sz399006", true), ("创业板领先", "创领先"));
        assert_eq!(benchmark_display_name("sz399006", false), ("创业板指", "创业板"));
        assert_eq!(benchmark_display_name("sh000688", true), ("科创50领先", "科领先"));
        assert_eq!(benchmark_display_name("bj899050", false), ("北证50", "北证50"));
    }

    #[test]
    fn parses_spt1_primary_and_eastmoney_daily_klines() {
        let arr_payload = serde_json::json!({
            "data": {
                "diff": [
                    { "f12": "300750", "f14": "宁德时代", "f19": 0 },
                    { "f12": "BK1033", "f14": "电池Ⅱ", "f19": 2 }
                ]
            }
        });
        assert_eq!(
            parse_spt1_primary(&arr_payload),
            Some(("BK1033".to_string(), "电池".to_string()))
        );

        let obj_payload = serde_json::json!({
            "data": {
                "diff": {
                    "1": { "f12": "BK1277", "f14": "白酒Ⅲ", "f19": 2 },
                    "0": { "f12": "600519", "f14": "贵州茅台", "f19": 0 }
                }
            }
        });
        assert_eq!(
            parse_spt1_primary(&obj_payload),
            Some(("BK1277".to_string(), "白酒".to_string()))
        );

        let kline_payload = serde_json::json!({
            "data": {
                "klines": [
                    "2026-12-18,1000.0,1015.0,1020.0,995.0,123456,56789000.0,2.5",
                    "bad-row",
                    "2026-12-19,1015.0,1005.0,1022.0,1001.0,100000,45000000.0,2.1"
                ]
            }
        });
        let parsed = parse_eastmoney_daily_klines(&kline_payload);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].date, "2026-12-18");
        assert!((parsed[0].close - 1015.0).abs() < 1e-9);
        assert_eq!(parsed[1].volume, 100000);
    }

    #[test]
    fn parses_ulist_np_preserving_market_prefix_against_code_collision() {
        let payload = serde_json::json!({
            "data": {
                "diff": [
                    { "f12": "000001", "f13": 1, "f14": "上证指数", "f3": 0.8, "f109": 1.5, "f110": 4.1 },
                    { "f12": "000001", "f13": 0, "f14": "平安银行", "f3": "-0.5", "f109": "-", "f110": 3.0 },
                    { "f12": "BK1033", "f13": 90, "f14": "电池", "f3": 2.1, "f109": 4.5, "f110": 9.5 }
                ]
            }
        });
        let quotes = parse_ulist_quotes(&payload);
        let by_id: HashMap<String, UlistQuote> =
            quotes.into_iter().map(|q| (q.secid.clone(), q)).collect();
        assert_eq!(by_id["1.000001"].d1, Some(0.8));
        assert_eq!(by_id["0.000001"].d1, Some(-0.5));
        assert_eq!(by_id["0.000001"].d5, None);
        assert_eq!(by_id["90.BK1033"].d20, Some(9.5));
    }

    #[test]
    fn computes_strictly_causal_baseline_and_excludes_today() {
        let mut stock = Vec::new();
        let mut bench = Vec::new();
        let mut ind = Vec::new();
        let mut s_price = 100.0;
        let mut m_price = 3000.0;
        let mut i_price = 1000.0;

        for i in 0..80 {
            let month = 1 + (i / 25);
            let day = 1 + (i % 25);
            let date = format!("2026-{month:02}-{day:02}");
            let r_m = if i % 2 == 0 { 0.008 } else { -0.006 };
            let r_i = r_m * 1.1 + if i % 3 == 0 { 0.004 } else { -0.002 };
            let r_s = r_m * 1.2 + if i % 5 == 0 { 0.015 } else { -0.003 };
            m_price *= 1.0 + r_m;
            i_price *= 1.0 + r_i;
            s_price *= 1.0 + r_s;
            stock.push(make_bar(&date, s_price, 1_000_000 + (i as u64 * 1000)));
            bench.push(make_bar(&date, m_price, 10_000_000));
            ind.push(make_bar(&date, i_price, 5_000_000));
        }

        // Append today's extreme spike — strictly causal baseline MUST ignore it.
        let last_date = "2026-04-10";
        stock.push(make_bar(last_date, s_price * 1.5, 99_000_000));
        bench.push(make_bar(last_date, m_price * 0.85, 99_000_000));
        ind.push(make_bar(last_date, i_price * 0.9, 99_000_000));

        let b_with = compute_radar_baseline(&stock, &bench, Some(&ind), last_date).unwrap();
        let b_without =
            compute_radar_baseline(&stock[..80], &bench[..80], Some(&ind[..80]), last_date).unwrap();
        assert_eq!(b_with, b_without);
        assert_eq!(b_with.sample_days, 80);
        assert!(b_with.sigma_stock >= 0.6);
        assert!(b_with.sigma_market >= 0.4);
        assert!(b_with.beta >= 0.2 && b_with.beta <= 2.0);
        assert!(b_with.atr_pct >= 0.8);
        assert!(b_with.ma20.is_some());
        assert!(b_with.ma20_slope_pct.is_some());
        assert!(b_with.vol_ma5.is_some());
        assert!(b_with.rs20_p75.is_some());
        assert!(b_with.rs20_p20.is_some());
        assert!(b_with.rs5_p78.is_some());
        assert!(b_with.ind_corr.is_some());
        assert!(b_with.sigma_industry.is_some());
        assert!(b_with.sigma_ex_industry.is_some());

        // Fewer than 40 aligned trading days -> None
        assert!(compute_radar_baseline(&stock[..39], &bench[..39], None, last_date).is_none());
    }

    #[test]
    fn counter_strong_uses_beta_alpha_and_priority_6() {
        let b = sample_baseline();
        let ctx = RadarLiveContext {
            price: Some(100.8),
            vwap: Some(100.2),
            high: Some(101.2),
            low: Some(99.8),
            bar_pos: Some(0.72),
            ..closed_ctx()
        };
        let r = evaluate_strength_radar(
            "sz300750",
            "CN",
            "sz399006",
            Some("电池".to_string()),
            true,
            (Some(0.8), Some(2.0), Some(4.0)),
            (Some(-1.4), Some(-0.5), Some(0.0)),
            (Some(0.5), Some(0.5), Some(1.0)),
            Some(&b),
            &ctx,
            None,
        );
        assert_eq!(r.kind, Some(StrengthRadarKind::CounterStrong));
        assert_eq!(r.priority, 6);
        assert_eq!(r.tone, "up");
        assert_eq!(r.benchmark_code, "sz399006");
        assert_eq!(r.benchmark_name, "创业板领先");
        assert_eq!(r.short_tag, "创领先");
        assert_eq!(r.metric_text, "α+2.2%");
        assert!(r.reason.contains("[收盘确认]"));
    }

    #[test]
    fn strong_pullback_splits_confirmed_vs_watch_and_rejects_distribution() {
        let b = sample_baseline();

        // Confirmed support (above VWAP + healthy volume + bar_pos >= 0.45) -> priority 5 "回踩企稳" / "opportunity"
        let confirmed_ctx = RadarLiveContext {
            phase: RadarPhase::Intraday,
            allow_sector_lag: true,
            vol_progress: 0.688,
            price: Some(99.0),
            vwap: Some(98.6),
            bar_pos: Some(0.60),
            volume_ratio: Some(0.9),
            ..closed_ctx()
        };
        let confirmed = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("白酒".to_string()),
            true,
            (Some(-1.0), Some(2.0), Some(10.0)),
            (Some(-0.2), Some(0.0), Some(2.0)),
            (Some(-0.5), Some(0.5), Some(5.0)),
            Some(&b),
            &confirmed_ctx,
            None,
        );
        assert_eq!(confirmed.kind, Some(StrengthRadarKind::StrongPullback));
        assert_eq!(confirmed.label, "回踩企稳");
        assert_eq!(confirmed.tone, "opportunity");
        assert_eq!(confirmed.priority, 5);

        // Unconfirmed watch (below VWAP, low bar_pos, mild volume) -> priority 2 "回调观察" / "neutral"
        let watch_ctx = RadarLiveContext {
            phase: RadarPhase::Intraday,
            allow_sector_lag: true,
            vol_progress: 0.688,
            price: Some(99.0),
            vwap: Some(99.5),
            bar_pos: Some(0.25),
            volume_ratio: Some(1.1),
            ..closed_ctx()
        };
        let watch = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("白酒".to_string()),
            true,
            (Some(-1.0), Some(2.0), Some(10.0)),
            (Some(-0.2), Some(0.0), Some(2.0)),
            (Some(-0.5), Some(0.5), Some(5.0)),
            Some(&b),
            &watch_ctx,
            None,
        );
        assert_eq!(watch.kind, Some(StrengthRadarKind::StrongPullback));
        assert_eq!(watch.label, "回调观察");
        assert_eq!(watch.tone, "neutral");
        assert_eq!(watch.priority, 2);

        // When SectorLag (4) also triggers, SectorLag beats unconfirmed watch (2)!
        let lag_over_watch = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("白酒".to_string()),
            true,
            (Some(-1.0), Some(2.0), Some(10.0)),
            (Some(0.3), Some(0.0), Some(2.0)),
            (Some(2.8), Some(0.5), Some(5.0)),
            Some(&b),
            &watch_ctx,
            None,
        );
        assert_eq!(lag_over_watch.kind, Some(StrengthRadarKind::SectorLag));
        assert_eq!(lag_over_watch.priority, 4);

        // Heavy distribution selloff (vr >= 1.5, bar_pos < 0.35, s1 <= -1.0) rejects both!
        let dist_ctx = RadarLiveContext {
            volume_ratio: Some(1.8),
            bar_pos: Some(0.2),
            ..watch_ctx
        };
        let rejected = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("白酒".to_string()),
            true,
            (Some(-1.5), Some(2.0), Some(10.0)),
            (Some(-0.2), Some(0.0), Some(2.0)),
            (Some(-0.5), Some(0.5), Some(5.0)),
            Some(&b),
            &dist_ctx,
            None,
        );
        assert_eq!(rejected.kind, None);
    }

    #[test]
    fn early_phase_suppresses_pullback_and_sector_lag_and_1030_gates_sector_lag() {
        let b = sample_baseline();
        let early_ctx = RadarLiveContext {
            phase: RadarPhase::Early,
            allow_sector_lag: false,
            vol_progress: 0.2,
            price: Some(99.0),
            vwap: Some(98.5),
            bar_pos: Some(0.7),
            volume_ratio: Some(0.9),
            ..closed_ctx()
        };
        let r_pull = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("白酒".to_string()),
            true,
            (Some(-1.0), Some(2.0), Some(10.0)),
            (Some(-0.2), Some(0.0), Some(2.0)),
            (Some(-0.5), Some(0.5), Some(5.0)),
            Some(&b),
            &early_ctx,
            None,
        );
        assert_eq!(r_pull.kind, None);
        assert_eq!(r_pull.phase, RadarPhase::Early);

        let before_1030 = RadarLiveContext {
            phase: RadarPhase::Intraday,
            allow_sector_lag: false,
            ..closed_ctx()
        };
        let r_lag_blocked = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("白酒".to_string()),
            true,
            (Some(-0.5), Some(0.0), Some(0.0)),
            (Some(0.3), Some(0.0), Some(0.0)),
            (Some(3.0), Some(1.0), Some(2.0)),
            Some(&b),
            &before_1030,
            None,
        );
        assert_eq!(r_lag_blocked.kind, None);

        let after_1030 = RadarLiveContext {
            allow_sector_lag: true,
            ..before_1030
        };
        let r_lag_ok = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("白酒".to_string()),
            true,
            (Some(-0.5), Some(0.0), Some(0.0)),
            (Some(0.3), Some(0.0), Some(0.0)),
            (Some(3.0), Some(1.0), Some(2.0)),
            Some(&b),
            &after_1030,
            None,
        );
        assert_eq!(r_lag_ok.kind, Some(StrengthRadarKind::SectorLag));
    }

    #[test]
    fn industry_correlation_gate_blocks_low_corr_sector_lag() {
        let mut b = sample_baseline();
        b.ind_corr = Some(0.20);
        let r = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("白酒".to_string()),
            true,
            (Some(-0.5), Some(0.0), Some(0.0)),
            (Some(0.3), Some(0.0), Some(0.0)),
            (Some(3.0), Some(1.0), Some(2.0)),
            Some(&b),
            &closed_ctx(),
            None,
        );
        assert_eq!(r.kind, None);
    }

    #[test]
    fn hysteresis_retains_borderline_state_during_intraday() {
        let b = sample_baseline();
        let ctx = RadarLiveContext {
            phase: RadarPhase::Intraday,
            allow_sector_lag: true,
            vol_progress: 0.688,
            price: Some(100.5),
            vwap: Some(100.1),
            bar_pos: Some(0.55),
            ..closed_ctx()
        };
        // Normal counter_strong threshold: m1 <= -0.9, alpha >= 1.32
        // At m1 = -0.8, alpha = 1.2: fresh entry rejects, previous=CounterStrong retains (0.78x)!
        let fresh = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            None,
            true,
            (Some(0.4), Some(0.0), Some(0.0)),
            (Some(-0.8), Some(0.0), Some(0.0)),
            (None, None, None),
            Some(&b),
            &ctx,
            None,
        );
        assert_eq!(fresh.kind, None);

        let held = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            None,
            true,
            (Some(0.4), Some(0.0), Some(0.0)),
            (Some(-0.8), Some(0.0), Some(0.0)),
            (None, None, None),
            Some(&b),
            &ctx,
            Some(StrengthRadarKind::CounterStrong),
        );
        assert_eq!(held.kind, Some(StrengthRadarKind::CounterStrong));
    }

    #[test]
    fn sector_lead_sustained_weak_and_fallback_scaling_work() {
        let b = sample_baseline();
        let lead_ctx = RadarLiveContext {
            price: Some(103.5),
            vwap: Some(102.0),
            bar_pos: Some(0.8),
            volume_ratio: Some(1.4),
            ..closed_ctx()
        };
        let lead = evaluate_strength_radar(
            "sh600519",
            "CN",
            "sh000001",
            Some("光模块".to_string()),
            true,
            (Some(3.5), Some(2.0), Some(3.0)),
            (Some(0.5), Some(0.0), Some(0.0)),
            (Some(2.0), Some(1.0), Some(1.0)),
            Some(&b),
            &lead_ctx,
            None,
        );
        assert_eq!(lead.kind, Some(StrengthRadarKind::SectorLead));
        assert_eq!(lead.priority, 3);
        assert_eq!(lead.metric_text, "板+2.0%");

        // Sustained weak with high volume -> objective oversold tooltip
        let weak_ctx = RadarLiveContext {
            price: Some(90.0),
            volume_ratio: Some(1.6),
            ..closed_ctx()
        };
        let weak = evaluate_strength_radar(
            "sh600000",
            "CN",
            "sh000001",
            Some("银行".to_string()),
            true,
            (Some(-0.6), Some(-4.0), Some(-6.8)),
            (Some(0.2), Some(-1.0), Some(0.0)),
            (Some(0.1), Some(-1.5), Some(-2.0)),
            Some(&b),
            &weak_ctx,
            None,
        );
        assert_eq!(weak.kind, Some(StrengthRadarKind::SustainedWeak));
        assert_eq!(weak.priority, 1);
        assert!(weak.reason.contains("放量走弱/超跌"));

        // Fallback without baseline uses board scaling (bj 1.75x vs ETF 0.75x)
        let bj_no_hit = evaluate_strength_radar(
            "bj920185",
            "CN",
            "bj899050",
            None,
            false,
            (Some(0.5), None, None),
            (Some(-1.0), None, None),
            (None, None, None),
            None,
            &closed_ctx(),
            None,
        );
        assert_eq!(bj_no_hit.kind, None); // requires ex_m1 >= 1.2 * 1.75 = 2.1

        let etf_hit = evaluate_strength_radar(
            "sh510300",
            "CN",
            "sh000001",
            None,
            false,
            (Some(0.2), None, None),
            (Some(-0.9), None, None),
            (None, None, None),
            None,
            &closed_ctx(),
            None,
        );
        assert_eq!(etf_hit.kind, Some(StrengthRadarKind::CounterStrong));
        assert_eq!(etf_hit.short_tag, "加权");
        assert_eq!(etf_hit.metric_text, "超额+1.1%");
    }

    #[test]
    fn constructor_is_pure_and_bk_code_validation_works() {
        let _client = StockBoardClient::new();
        assert!(validate_bk_code("BK1033"));
        assert!(!validate_bk_code("BK"));
        assert!(!validate_bk_code("BK12ab"));
        assert!(!validate_bk_code("sh000001"));
    }

    #[test]
    fn pct_curve_from_csi1000_hist_minutes_uses_prev_close() {
        let data = crate::domain::HistoricalMinuteData {
            code: "sh000852".into(),
            market: "CN".into(),
            date: "2026-12-18".into(),
            prev_close: Some(7000.0),
            interval_minutes: 1,
            source: "tdx".into(),
            bars: vec![crate::domain::MinuteData {
                time: "2026-12-18 09:31".into(),
                price: 7070.0,
                open: 7070.0,
                high: 7070.0,
                low: 7070.0,
                volume: 1,
                avg_price: 7070.0,
                leading_price: None,
            }],
            volume_compare: None,
        };
        let curve = pct_curve_from_hist_minute(&data, "sh000852", "中证1000").unwrap();
        assert_eq!(curve.id, "sh000852");
        assert_eq!(curve.name, "中证1000");
        assert_eq!(curve.date, "2026-12-18");
        assert!((curve.points[0].1 - 1.0).abs() < 1e-9);
    }
}
