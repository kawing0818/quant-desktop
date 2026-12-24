//! A-share index intraday leading indicator (领先指标 / 不含加权黄线) fetcher.
//!
//! Mainstream CN quote terminals draw an unweighted leading line (yellow) alongside
//! the weighted index line (white/colored) on index intraday charts to reveal the
//! divergence between heavyweight constituents and small/mid-cap stocks.
//!
//! Primary source: Eastmoney `push2delay.eastmoney.com/api/qt/stock/trends2/get` (`f58`),
//! which covers all wide-base CN indices (SH/SZ/BJ).
//! Fallback source: 10jqka `d.10jqka.com.cn/v6/time/{code}/last.js` for the 4 core
//! indices where 10jqka provides a genuine unweighted leading curve.

use std::collections::HashMap;
use std::time::Duration;

use crate::domain::{AppError, BenchmarkIntradayCurve, MinuteData};
use super::headers::{self, EASTMONEY_REFERER, THS_REFERER};
use super::market_clock::{beijing_today_dash, format_yyyymmdd_dash, MarketSession};
use super::{cn_category, split_cn_code, TtlCache};

const EASTMONEY_TRENDS2_BASE: &str =
    "https://push2delay.eastmoney.com/api/qt/stock/trends2/get";
const EASTMONEY_HIS_TRENDS2_BASE: &str =
    "https://push2his.eastmoney.com/api/qt/stock/trends2/get";
const THS_TIME_BASE: &str = "https://d.10jqka.com.cn/v6/time";

/// Short per-request timeout so leading-indicator fetches never stall `get_intraday`.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);

/// Per-symbol cooldown after an upstream failure to avoid burst-hammering Eastmoney WAF.
const ERROR_COOLDOWN: Duration = Duration::from_secs(15);

/// Maximum number of cached index curves in memory.
const CACHE_MAX_ENTRIES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexTarget {
    canonical: String,
    eastmoney_secid: String,
    ths_code: Option<&'static str>,
}

/// Single-session leading indicator curve sorted ascending by `"YYYY-MM-DD HH:mm"`.
#[derive(Debug, Clone, PartialEq)]
pub struct LeadingCurve {
    /// Trading date `"YYYY-MM-DD"`.
    pub date: String,
    /// Previous trading day close used to compute intraday percentage changes.
    pub pre_close: Option<f64>,
    /// Sorted `(timestamp "YYYY-MM-DD HH:mm", leading_price)` pairs.
    pub points: Vec<(String, f64)>,
    /// Sorted `(timestamp "YYYY-MM-DD HH:mm", weighted_close)` pairs from the same response.
    pub weighted_points: Vec<(String, f64)>,
}

impl LeadingCurve {
    pub fn latest_leading_pct(&self) -> Option<f64> {
        let pc = self.pre_close.filter(|v| v.is_finite() && *v > 0.0)?;
        let last = self.points.last()?.1;
        last.is_finite().then(|| ((last - pc) / pc) * 100.0)
    }

    pub fn latest_weighted_pct(&self) -> Option<f64> {
        let pc = self.pre_close.filter(|v| v.is_finite() && *v > 0.0)?;
        let last = self.weighted_points.last()?.1;
        last.is_finite().then(|| ((last - pc) / pc) * 100.0)
    }

    pub fn to_intraday_pct_curve(&self, weighted: bool) -> Option<BenchmarkIntradayCurve> {
        let pc = self.pre_close.filter(|v| v.is_finite() && *v > 0.0)?;
        let src = if weighted { &self.weighted_points } else { &self.points };
        let points: Vec<(String, f64)> = src
            .iter()
            .filter(|(_, v)| v.is_finite())
            .map(|(t, v)| (t.clone(), ((v - pc) / pc) * 100.0))
            .collect();
        if points.is_empty() {
            return None;
        }
        Some(BenchmarkIntradayCurve {
            id: if weighted {
                "sh000001_weighted".to_string()
            } else {
                "sh000001_leading".to_string()
            },
            name: if weighted {
                "上证指数".to_string()
            } else {
                "上证领先".to_string()
            },
            date: self.date.clone(),
            pre_close: pc,
            points,
        })
    }
}

/// Normalize `(code, market)` into an `IndexTarget` when it refers to a CN index (`ZS`).
/// Requires an exchange prefix (`sh`/`sz`/`bj`, optional `s_`); rejects bare 6-digit codes.
fn normalize_cn_index(code: &str, market: &str) -> Option<IndexTarget> {
    if market != "CN" {
        return None;
    }
    let stripped = code.trim().strip_prefix("s_").unwrap_or(code.trim());
    let (prefix, digits) = split_cn_code(stripped)?;
    if cn_category(stripped) != "ZS" {
        return None;
    }
    let em_market = if prefix == "sh" { "1" } else { "0" };
    let ths_code = match stripped {
        "sh000001" => Some("zs_1A0001"),
        "sz399001" => Some("zs_399001"),
        "sz399006" => Some("zs_399006"),
        "sz399005" => Some("zs_399005"),
        _ => None,
    };
    Some(IndexTarget {
        canonical: stripped.to_string(),
        eastmoney_secid: format!("{em_market}.{digits}"),
        ths_code,
    })
}

/// Returns `true` if `(code, market)` is a CN index eligible for leading-indicator enrichment.
pub fn is_cn_index(code: &str, market: &str) -> bool {
    normalize_cn_index(code, market).is_some()
}

/// Guard against flat dummy series where the upstream repeats `pre_close` on every minute
/// while the actual index `close` is moving (observed on some 10jqka indices like `sz399106`).
fn is_flat_dummy(points: &[(String, f64)], closes: &[f64], pre_close: Option<f64>) -> bool {
    if points.len() < 2 {
        return false;
    }
    let Some(pc) = pre_close.filter(|v| v.is_finite() && *v > 0.0) else {
        return false;
    };
    let all_equal_pre = points.iter().all(|(_, v)| (*v - pc).abs() <= 1e-6);
    if !all_equal_pre {
        return false;
    }
    let mut min_c = f64::INFINITY;
    let mut max_c = f64::NEG_INFINITY;
    for &c in closes {
        if c.is_finite() && c > 0.0 {
            if c < min_c {
                min_c = c;
            }
            if c > max_c {
                max_c = c;
            }
        }
    }
    max_c.is_finite() && min_c.is_finite() && (max_c - min_c) > 1e-4
}

fn dedup_sort_for_date(mut points: Vec<(String, f64)>, date: &str) -> Vec<(String, f64)> {
    let mut by_time: HashMap<String, f64> = HashMap::with_capacity(points.len());
    for (t, v) in points.drain(..) {
        if t.starts_with(date) {
            by_time.insert(t, v);
        }
    }
    let mut sorted: Vec<(String, f64)> = by_time.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted
}

fn finalize_curve(
    mut points: Vec<(String, f64)>,
    weighted_points: Vec<(String, f64)>,
    closes: &[f64],
    pre_close: Option<f64>,
) -> Option<LeadingCurve> {
    if points.is_empty() {
        return None;
    }
    if is_flat_dummy(&points, closes, pre_close) {
        return None;
    }

    // Keep last occurrence per timestamp and sort chronologically.
    let mut by_time: HashMap<String, f64> = HashMap::with_capacity(points.len());
    for (t, v) in points.drain(..) {
        by_time.insert(t, v);
    }
    let mut sorted: Vec<(String, f64)> = by_time.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let date = sorted.last()?.0.get(..10)?.to_string();
    // Keep only points belonging to the latest trading date.
    sorted.retain(|(t, _)| t.starts_with(&date));
    if sorted.is_empty() {
        return None;
    }

    let sorted_weighted = dedup_sort_for_date(weighted_points, &date);
    let clean_pre_close = pre_close.filter(|v| v.is_finite() && *v > 0.0);

    Some(LeadingCurve {
        date,
        pre_close: clean_pre_close,
        points: sorted,
        weighted_points: sorted_weighted,
    })
}

fn eastmoney_trend_row(item: &serde_json::Value) -> Option<(String, Option<f64>, Option<f64>)> {
    let row = item.as_str()?;
    let parts: Vec<&str> = row.split(',').collect();
    if parts.len() < 8 {
        return None;
    }
    let time_raw = parts[0].trim();
    if time_raw.len() < 16 {
        return None;
    }
    let time = time_raw[..16].to_string();
    let close = parts[2]
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0);
    let leading = parts[7]
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0);
    Some((time, close, leading))
}

/// Parse Eastmoney `trends2/get` JSON payload into a `LeadingCurve` using field `f58` (index 7).
fn parse_eastmoney_trends(body: &serde_json::Value) -> Option<LeadingCurve> {
    let pre_close = body.pointer("/data/preClose").and_then(|v| v.as_f64());
    let trends = body.pointer("/data/trends")?.as_array()?;
    if trends.is_empty() {
        return None;
    }

    let mut points = Vec::with_capacity(trends.len());
    let mut weighted_points = Vec::with_capacity(trends.len());
    let mut closes = Vec::with_capacity(trends.len());

    for item in trends {
        let Some(row) = item.as_str() else {
            continue;
        };
        let parts: Vec<&str> = row.split(',').collect();
        if parts.len() < 8 {
            continue;
        }
        let time_raw = parts[0].trim();
        if time_raw.len() < 16 {
            continue;
        }
        let time = time_raw[..16].to_string();
        if let Ok(c) = parts[2].trim().parse::<f64>() {
            closes.push(c);
            if c.is_finite() && c > 0.0 {
                weighted_points.push((time.clone(), c));
            }
        }
        let Ok(leading) = parts[7].trim().parse::<f64>() else {
            continue;
        };
        if leading.is_finite() && leading > 0.0 {
            points.push((time, leading));
        }
    }

    finalize_curve(points, weighted_points, &closes, pre_close)
}

/// Extract one trading day's leading/weighted curve from a multi-day Eastmoney `trends2` payload.
///
/// `ndays=5` on `push2his` is the public source that still carries `f58` leading prices.
/// Previous-day last weighted close is preferred as that day's `pre_close`.
fn parse_eastmoney_trends_on_date(body: &serde_json::Value, date: &str) -> Option<LeadingCurve> {
    let trends = body.pointer("/data/trends")?.as_array()?;
    if trends.is_empty() || date.len() < 10 {
        return None;
    }

    let mut points = Vec::new();
    let mut weighted_points = Vec::new();
    let mut closes = Vec::new();
    let mut prev_day_last_close: Option<f64> = None;

    for item in trends {
        let Some((time, close, leading)) = eastmoney_trend_row(item) else {
            continue;
        };
        let row_date = &time[..10];
        if row_date < date {
            if let Some(c) = close {
                prev_day_last_close = Some(c);
            }
            continue;
        }
        if row_date != date {
            continue;
        }
        if let Some(c) = close {
            closes.push(c);
            weighted_points.push((time.clone(), c));
        }
        if let Some(leading) = leading {
            points.push((time, leading));
        }
    }

    if points.is_empty() && weighted_points.is_empty() {
        return None;
    }

    let api_pre_close = body.pointer("/data/preClose").and_then(|v| v.as_f64());
    let only_requested_day = trends.iter().all(|item| {
        eastmoney_trend_row(item)
            .map(|(time, _, _)| time.starts_with(date))
            .unwrap_or(true)
    });
    let pre_close = prev_day_last_close.or_else(|| only_requested_day.then_some(api_pre_close).flatten());

    if points.is_empty() {
        return Some(LeadingCurve {
            date: date.to_string(),
            pre_close: pre_close.filter(|v| v.is_finite() && *v > 0.0),
            points,
            weighted_points,
        });
    }

    finalize_curve(points, weighted_points, &closes, pre_close).map(|mut curve| {
        curve.date = date.to_string();
        curve
    })
}

/// Parse 10jqka JSONP `quotebridge_v6_time_{code}_last({...})` response into a `LeadingCurve`.
fn parse_ths_jsonp(raw: &str, ths_code: &str) -> Option<LeadingCurve> {
    let open = raw.find('(')?;
    let close_paren = raw.rfind(')')?;
    if close_paren <= open + 1 {
        return None;
    }
    let json_slice = &raw[open + 1..close_paren];
    let root: serde_json::Value = serde_json::from_str(json_slice).ok()?;
    let obj = root
        .get(ths_code)
        .or_else(|| root.as_object().and_then(|m| m.values().next()))?;

    let date_raw = obj.get("date")?.as_str()?.trim();
    if date_raw.len() != 8 || !date_raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let formatted_date = format_yyyymmdd_dash(date_raw);
    let pre_close = obj
        .get("pre")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok());
    let data_str = obj.get("data")?.as_str()?;

    let mut points = Vec::new();
    let mut weighted_points = Vec::new();
    let mut closes = Vec::new();

    for entry in data_str.split(';') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let parts: Vec<&str> = entry.split(',').collect();
        if parts.len() < 4 {
            continue;
        }
        let hhmm = parts[0].trim();
        if hhmm.len() != 4 || !hhmm.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let time = format!("{} {}:{}", formatted_date, &hhmm[0..2], &hhmm[2..4]);
        if let Ok(c) = parts[1].trim().parse::<f64>() {
            closes.push(c);
            if c.is_finite() && c > 0.0 {
                weighted_points.push((time.clone(), c));
            }
        }
        let Ok(leading) = parts[3].trim().parse::<f64>() else {
            continue;
        };
        if leading.is_finite() && leading > 0.0 {
            points.push((time, leading));
        }
    }

    finalize_curve(points, weighted_points, &closes, pre_close)
}

/// Attach leading prices from `curve` onto the active (last) trading day of `bars`.
///
/// Rules:
/// - Only attaches when `curve.date` matches the last bar's date (`YYYY-MM-DD`).
/// - Previous-day bars in a rolling 242-bar window remain `leading_price: None`.
/// - Exact `"YYYY-MM-DD HH:mm"` match is preferred (works for both 1-min Tencent and 5-min Sina).
/// - If a same-day bar is slightly ahead of the latest Eastmoney point (e.g. 1-min lag) or
///   falls on an isolated gap, carries forward the nearest preceding same-day leading value.
pub fn attach_leading_prices(bars: &mut [MinuteData], curve: &LeadingCurve) -> bool {
    if bars.is_empty() || curve.points.is_empty() {
        return false;
    }
    let Some(session_date) = bars.last().and_then(|b| b.time.get(..10)) else {
        return false;
    };
    if session_date != curve.date {
        return false;
    }

    let mut attached = false;
    for bar in bars.iter_mut() {
        if !bar.time.starts_with(&curve.date) {
            bar.leading_price = None;
            continue;
        }
        let matched = match curve
            .points
            .binary_search_by(|(t, _)| t.as_str().cmp(bar.time.as_str()))
        {
            Ok(idx) => Some(curve.points[idx].1),
            Err(idx) if idx > 0 => Some(curve.points[idx - 1].1),
            Err(_) => None,
        };
        bar.leading_price = matched;
        if matched.is_some() {
            attached = true;
        }
    }
    attached
}

fn cache_ttl(session: MarketSession) -> Duration {
    if session.is_trading() {
        Duration::from_secs(8)
    } else if matches!(session, MarketSession::LunchBreak | MarketSession::PreOpen) {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(300)
    }
}

/// Cached client for CN index intraday leading indicators.
pub struct IndexLeadingClient {
    cache: TtlCache<LeadingCurve>,
    last_error: TtlCache<()>,
}

impl IndexLeadingClient {
    pub fn new() -> Self {
        Self {
            cache: TtlCache::new(CACHE_MAX_ENTRIES),
            last_error: TtlCache::new(CACHE_MAX_ENTRIES),
        }
    }

    pub async fn fetch_leading(
        &self,
        code: &str,
        market: &str,
    ) -> Result<Option<LeadingCurve>, AppError> {
        let Some(target) = normalize_cn_index(code, market) else {
            return Ok(None);
        };
        let ttl = cache_ttl(MarketSession::current());
        let (fresh, stale_cached) = self.cache.get_with_stale(&target.canonical, ttl);
        if fresh.is_some() {
            return Ok(fresh);
        }
        // Respect short per-symbol error cooldown so polling doesn't hammer Eastmoney.
        if self.last_error.get(&target.canonical, ERROR_COOLDOWN).is_some() {
            return Ok(stale_cached);
        }

        let mut last_err = None;
        match Self::fetch_eastmoney(&target.eastmoney_secid).await {
            Ok(Some(curve)) => return Ok(Some(self.store_success(&target.canonical, curve))),
            Ok(None) => log::debug!("[leading] eastmoney returned empty for {}", target.canonical),
            Err(e) => {
                log::debug!("[leading] eastmoney failed for {}: {e}", target.canonical);
                last_err = Some(e);
            }
        }
        if let Some(ths_code) = target.ths_code {
            match Self::fetch_ths(ths_code).await {
                Ok(Some(curve)) => return Ok(Some(self.store_success(&target.canonical, curve))),
                Ok(None) => log::debug!("[leading] 10jqka returned empty for {}", target.canonical),
                Err(e) => {
                    log::debug!("[leading] 10jqka failed for {}: {e}", target.canonical);
                    last_err = Some(e);
                }
            }
        }

        self.last_error.insert(target.canonical, ());
        if stale_cached.is_some() {
            return Ok(stale_cached);
        }
        match last_err {
            Some(err) => Err(err),
            None => Ok(None),
        }
    }

    /// Fetch the leading/weighted curve for a specific trading day.
    /// Today still uses the live `ndays=1` path; earlier days use Eastmoney `push2his` `ndays=5`.
    pub async fn fetch_leading_on_date(
        &self,
        code: &str,
        market: &str,
        date: &str,
    ) -> Result<Option<LeadingCurve>, AppError> {
        let date = date.trim();
        if date.is_empty() || date == beijing_today_dash() {
            return self.fetch_leading(code, market).await;
        }
        let Some(target) = normalize_cn_index(code, market) else {
            return Ok(None);
        };
        let cache_key = format!("{}:{date}", target.canonical);
        let (fresh, stale_cached) = self.cache.get_with_stale(&cache_key, Duration::from_secs(3600));
        if fresh.is_some() {
            return Ok(fresh);
        }
        if self.last_error.get(&cache_key, ERROR_COOLDOWN).is_some() {
            return Ok(stale_cached);
        }

        match Self::fetch_eastmoney_history(&target.eastmoney_secid, date).await {
            Ok(Some(curve)) => Ok(Some(self.store_success(&cache_key, curve))),
            Ok(None) => Ok(stale_cached),
            Err(e) => {
                self.last_error.insert(cache_key, ());
                if stale_cached.is_some() {
                    Ok(stale_cached)
                } else {
                    Err(e)
                }
            }
        }
    }

    fn store_success(&self, key: &str, curve: LeadingCurve) -> LeadingCurve {
        self.last_error.remove(key);
        self.cache.insert(key.to_string(), curve.clone());
        curve
    }

    async fn fetch_eastmoney(secid: &str) -> Result<Option<LeadingCurve>, AppError> {
        let url = format!(
            "{EASTMONEY_TRENDS2_BASE}?secid={secid}&fields1=f1,f2,f3,f4,f5,f6,f7,f8,f9,f10,f11,f12,f13&fields2=f51,f52,f53,f54,f55,f56,f57,f58&ndays=1&iscr=0"
        );
        let body: serde_json::Value =
            headers::http_get_json(&url, EASTMONEY_REFERER, "eastmoney", "领先指标", Some(REQUEST_TIMEOUT)).await?;
        Ok(parse_eastmoney_trends(&body))
    }

    async fn fetch_eastmoney_history(secid: &str, date: &str) -> Result<Option<LeadingCurve>, AppError> {
        let url = format!(
            "{EASTMONEY_HIS_TRENDS2_BASE}?secid={secid}&fields1=f1,f2,f3,f4,f5,f6,f7,f8,f9,f10,f11,f12,f13&fields2=f51,f52,f53,f54,f55,f56,f57,f58&ndays=5&iscr=0"
        );
        let body: serde_json::Value =
            headers::http_get_json(&url, EASTMONEY_REFERER, "eastmoney", "历史领先指标", Some(REQUEST_TIMEOUT)).await?;
        Ok(parse_eastmoney_trends_on_date(&body, date))
    }

    async fn fetch_ths(ths_code: &str) -> Result<Option<LeadingCurve>, AppError> {
        let url = format!("{THS_TIME_BASE}/{ths_code}/last.js");
        let raw = headers::http_get_text(&url, THS_REFERER, "10jqka", "领先指标", Some(REQUEST_TIMEOUT)).await?;
        Ok(parse_ths_jsonp(&raw, ths_code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(time: &str, price: f64) -> MinuteData {
        MinuteData {
            time: time.to_string(),
            price,
            open: price,
            high: price,
            low: price,
            volume: 1000,
            avg_price: price,
            leading_price: None,
        }
    }

    #[test]
    fn normalizes_cn_indices_and_rejects_non_indices() {
        let sh = normalize_cn_index("s_sh000001", "CN").unwrap();
        assert_eq!(sh.canonical, "sh000001");
        assert_eq!(sh.eastmoney_secid, "1.000001");
        assert_eq!(sh.ths_code, Some("zs_1A0001"));

        let sh_no_s = normalize_cn_index("sh000688", "CN").unwrap();
        assert_eq!(sh_no_s.canonical, "sh000688");
        assert_eq!(sh_no_s.eastmoney_secid, "1.000688");
        assert_eq!(sh_no_s.ths_code, None);

        let sz = normalize_cn_index("sz399006", "CN").unwrap();
        assert_eq!(sz.eastmoney_secid, "0.399006");
        assert_eq!(sz.ths_code, Some("zs_399006"));

        let bj = normalize_cn_index("s_bj899050", "CN").unwrap();
        assert_eq!(bj.canonical, "bj899050");
        assert_eq!(bj.eastmoney_secid, "0.899050");
        assert_eq!(bj.ths_code, None);

        // Non-indices and non-CN symbols must be rejected
        assert!(normalize_cn_index("sh600519", "CN").is_none());
        assert!(normalize_cn_index("sz000001", "CN").is_none());
        assert!(normalize_cn_index("sh510300", "CN").is_none());
        assert!(normalize_cn_index("sz159915", "CN").is_none());
        assert!(normalize_cn_index("bj920001", "CN").is_none());
        assert!(normalize_cn_index("s_sh000001", "US").is_none());
        assert!(normalize_cn_index("000001", "CN").is_none());
    }

    #[test]
    fn parses_eastmoney_trends_and_rejects_flat_dummy() {
        let payload = serde_json::json!({
            "data": {
                "preClose": 3629.10,
                "trends": [
                    "2026-12-14 09:30,3630.06,3630.06,3630.06,3630.06,5018437,6626304768.00,3649.122",
                    "2026-12-14 09:31,3630.97,3634.56,3635.43,3630.45,20883043,28934790656.00,3660.679",
                    "bad-row",
                    "2026-12-14 09:32,3634.70,3633.92,3637.49,3633.61,13410923,17410651648.00,0"
                ]
            }
        });
        let curve = parse_eastmoney_trends(&payload).unwrap();
        assert_eq!(curve.date, "2026-12-14");
        assert_eq!(curve.pre_close, Some(3629.10));
        assert_eq!(curve.points.len(), 2);
        assert_eq!(curve.points[0].0, "2026-12-14 09:30");
        assert!((curve.points[0].1 - 3649.122).abs() < 1e-6);
        assert_eq!(curve.points[1].0, "2026-12-14 09:31");
        assert!((curve.points[1].1 - 3660.679).abs() < 1e-6);
        assert_eq!(curve.weighted_points.len(), 3);
        assert!((curve.weighted_points[0].1 - 3630.06).abs() < 1e-6);
        assert!((curve.weighted_points[2].1 - 3633.92).abs() < 1e-6);

        // Flat dummy where f58 stays pinned at preClose while close moves
        let dummy = serde_json::json!({
            "data": {
                "preClose": 2037.67,
                "trends": [
                    "2026-12-14 09:30,2050.0,2050.63,2051.0,2049.0,100,1000,2037.67",
                    "2026-12-14 09:31,2050.6,2065.17,2066.0,2050.0,100,1000,2037.67"
                ]
            }
        });
        assert!(parse_eastmoney_trends(&dummy).is_none());
    }

    #[test]
    fn parses_ths_jsonp_and_rejects_flat_dummy() {
        let raw = r#"quotebridge_v6_time_zs_1A0001_last({"zs_1A0001":{"name":"上证指数","pre":"3629.10","date":"20261214","data":"0930,3630.06,6626304700,3649.4230,501843700;0931,3634.56,28934790000,3661.7619,2088304300"}})"#;
        let curve = parse_ths_jsonp(raw, "zs_1A0001").unwrap();
        assert_eq!(curve.date, "2026-12-14");
        assert_eq!(curve.pre_close, Some(3629.10));
        assert_eq!(curve.points.len(), 2);
        assert_eq!(curve.points[0].0, "2026-12-14 09:30");
        assert!((curve.points[0].1 - 3649.423).abs() < 1e-6);
        assert_eq!(curve.points[1].0, "2026-12-14 09:31");
        assert!((curve.points[1].1 - 3661.7619).abs() < 1e-6);
        assert_eq!(curve.weighted_points.len(), 2);
        assert!((curve.weighted_points[1].1 - 3634.56).abs() < 1e-6);

        let dummy = r#"quotebridge_v6_time_zs_399106_last({"zs_399106":{"pre":"2037.67","date":"20261214","data":"0930,2050.63,100,2037.6700,10;0931,2065.17,100,2037.6700,10"}})"#;
        assert!(parse_ths_jsonp(dummy, "zs_399106").is_none());
    }

    #[test]
    fn attaches_leading_prices_with_exact_5m_lag_and_session_isolation() {
        let curve = LeadingCurve {
            date: "2026-12-14".to_string(),
            pre_close: None,
            points: vec![
                ("2026-12-14 09:30".to_string(), 3649.12),
                ("2026-12-14 09:35".to_string(), 3664.54),
            ],
            weighted_points: vec![],
        };

        // Rolling window containing previous day + current day + 1-min trailing lag
        let mut bars = vec![
            bar("2026-12-11 15:00", 3629.10),
            bar("2026-12-14 09:30", 3630.06),
            bar("2026-12-14 09:35", 3638.90),
            bar("2026-12-14 09:36", 3641.63), // ahead of latest curve point -> carry forward 09:35
        ];

        assert!(attach_leading_prices(&mut bars, &curve));
        assert_eq!(bars[0].leading_price, None, "前一日 bar 不可挂载当日领先线");
        assert_eq!(bars[1].leading_price, Some(3649.12));
        assert_eq!(bars[2].leading_price, Some(3664.54));
        assert_eq!(bars[3].leading_price, Some(3664.54));

        // Mismatched session date must not attach anything
        let mut other_day = vec![bar("2026-12-15 09:30", 3650.0)];
        assert!(!attach_leading_prices(&mut other_day, &curve));
        assert_eq!(other_day[0].leading_price, None);
    }

    #[test]
    fn computes_latest_pct_and_intraday_pct_curve() {
        let curve = LeadingCurve {
            date: "2026-12-14".to_string(),
            pre_close: Some(3000.0),
            points: vec![
                ("2026-12-14 09:30".to_string(), 3030.0),
                ("2026-12-14 09:31".to_string(), 3060.0),
            ],
            weighted_points: vec![
                ("2026-12-14 09:30".to_string(), 2970.0),
                ("2026-12-14 09:31".to_string(), 3015.0),
            ],
        };
        assert!((curve.latest_leading_pct().unwrap() - 2.0).abs() < 1e-9);
        assert!((curve.latest_weighted_pct().unwrap() - 0.5).abs() < 1e-9);

        let lead_pct = curve.to_intraday_pct_curve(false).unwrap();
        assert_eq!(lead_pct.id, "sh000001_leading");
        assert_eq!(lead_pct.name, "上证领先");
        assert_eq!(lead_pct.date, "2026-12-14");
        assert_eq!(lead_pct.pre_close, 3000.0);
        assert!((lead_pct.points[0].1 - 1.0).abs() < 1e-9);
        assert!((lead_pct.points[1].1 - 2.0).abs() < 1e-9);

        let wt_pct = curve.to_intraday_pct_curve(true).unwrap();
        assert_eq!(wt_pct.id, "sh000001_weighted");
        assert_eq!(wt_pct.name, "上证指数");
        assert!((wt_pct.points[0].1 + 1.0).abs() < 1e-9);
        assert!((wt_pct.points[1].1 - 0.5).abs() < 1e-9);

        // Missing/zero pre_close and empty points return None
        let no_pc = LeadingCurve { pre_close: None, ..curve.clone() };
        assert_eq!(no_pc.latest_leading_pct(), None);
        assert_eq!(no_pc.latest_weighted_pct(), None);
        assert_eq!(no_pc.to_intraday_pct_curve(false), None);

        let zero_pc = LeadingCurve { pre_close: Some(0.0), ..curve.clone() };
        assert_eq!(zero_pc.latest_leading_pct(), None);
        assert_eq!(zero_pc.to_intraday_pct_curve(true), None);

        let empty = LeadingCurve {
            date: "2026-12-14".to_string(),
            pre_close: Some(3000.0),
            points: vec![],
            weighted_points: vec![],
        };
        assert_eq!(empty.latest_leading_pct(), None);
        assert_eq!(empty.latest_weighted_pct(), None);
        assert_eq!(empty.to_intraday_pct_curve(false), None);
        assert_eq!(empty.to_intraday_pct_curve(true), None);
    }

    #[test]
    fn parses_eastmoney_history_for_one_day_using_previous_close() {
        let body = serde_json::json!({
            "data": {
                "preClose": 3500.0,
                "trends": [
                    "2026-12-18 09:30,0.00,3625.95,3625.95,3625.95,1,1.00,3641.54",
                    "2026-12-18 15:00,3620.00,3625.95,3626.00,3618.00,1,1.00,3640.10",
                    "2026-12-21 09:30,3630.00,3631.20,3632.00,3629.00,1,1.00,3644.00",
                    "2026-12-21 15:00,3631.20,3638.50,3640.00,3630.00,1,1.00,3650.20"
                ]
            }
        });
        let curve = parse_eastmoney_trends_on_date(&body, "2026-12-21").unwrap();
        assert_eq!(curve.date, "2026-12-21");
        assert_eq!(curve.pre_close, Some(3625.95));
        assert_eq!(curve.points, vec![
            ("2026-12-21 09:30".to_string(), 3644.00),
            ("2026-12-21 15:00".to_string(), 3650.20),
        ]);
        assert_eq!(curve.weighted_points[1].1, 3638.50);
        assert!(parse_eastmoney_trends_on_date(&body, "2026-12-22").is_none());
    }
}
