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
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::domain::{AppError, MinuteData};
use super::{cn_category, headers};
use super::market_clock::MarketSession;

const EASTMONEY_TRENDS2_BASE: &str =
    "https://push2delay.eastmoney.com/api/qt/stock/trends2/get";
const THS_TIME_BASE: &str = "https://d.10jqka.com.cn/v6/time";

/// Short per-request timeout so leading-indicator fetches never stall `get_intraday`.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);

/// Per-symbol cooldown after an upstream failure to avoid burst-hammering Eastmoney WAF.
const ERROR_COOLDOWN: Duration = Duration::from_secs(15);

/// Maximum number of cached index curves in memory.
const CACHE_MAX_ENTRIES: usize = 64;

/// Normalized CN index descriptor for leading-indicator lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexTarget {
    /// Canonical lowercase symbol without `s_` prefix, e.g. `"sh000001"`, `"sz399006"`, `"bj899050"`.
    pub canonical: String,
    /// Eastmoney `secid`, e.g. `"1.000001"`, `"0.399006"`, `"0.899050"`.
    pub eastmoney_secid: String,
    /// Optional 10jqka fallback code (only for indices verified to carry real leading values).
    pub ths_code: Option<&'static str>,
}

/// Single-session leading indicator curve sorted ascending by `"YYYY-MM-DD HH:mm"`.
#[derive(Debug, Clone, PartialEq)]
pub struct LeadingCurve {
    /// Trading date `"YYYY-MM-DD"`.
    pub date: String,
    /// Sorted `(timestamp "YYYY-MM-DD HH:mm", leading_price)` pairs.
    pub points: Vec<(String, f64)>,
}

struct CachedLeading {
    fetched_at: Instant,
    curve: LeadingCurve,
}

/// Normalize `(code, market)` into an `IndexTarget` when it refers to a CN index (`ZS`).
/// Returns `None` for non-CN markets, stocks, ETFs, LOFs, or malformed codes.
pub fn normalize_cn_index(code: &str, market: &str) -> Option<IndexTarget> {
    if market != "CN" {
        return None;
    }
    let stripped = code.trim().strip_prefix("s_").unwrap_or(code.trim());
    let (prefix, digits) = if let Some(d) = stripped.strip_prefix("sh") {
        ("sh", d)
    } else if let Some(d) = stripped.strip_prefix("sz") {
        ("sz", d)
    } else if let Some(d) = stripped.strip_prefix("bj") {
        ("bj", d)
    } else {
        return None;
    };

    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let canonical = format!("{}{}", prefix, digits);
    if cn_category(&canonical) != "ZS" {
        return None;
    }

    let em_market = if prefix == "sh" { "1" } else { "0" };
    let eastmoney_secid = format!("{}.{}", em_market, digits);
    let ths_code = match canonical.as_str() {
        "sh000001" => Some("zs_1A0001"),
        "sz399001" => Some("zs_399001"),
        "sz399006" => Some("zs_399006"),
        "sz399005" => Some("zs_399005"),
        _ => None,
    };

    Some(IndexTarget {
        canonical,
        eastmoney_secid,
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

fn finalize_curve(mut points: Vec<(String, f64)>, closes: &[f64], pre_close: Option<f64>) -> Option<LeadingCurve> {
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

    Some(LeadingCurve {
        date,
        points: sorted,
    })
}

/// Parse Eastmoney `trends2/get` JSON payload into a `LeadingCurve` using field `f58` (index 7).
pub fn parse_eastmoney_trends(body: &serde_json::Value) -> Option<LeadingCurve> {
    let pre_close = body.pointer("/data/preClose").and_then(|v| v.as_f64());
    let trends = body.pointer("/data/trends")?.as_array()?;
    if trends.is_empty() {
        return None;
    }

    let mut points = Vec::with_capacity(trends.len());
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
        }
        let Ok(leading) = parts[7].trim().parse::<f64>() else {
            continue;
        };
        if leading.is_finite() && leading > 0.0 {
            points.push((time, leading));
        }
    }

    finalize_curve(points, &closes, pre_close)
}

/// Parse 10jqka JSONP `quotebridge_v6_time_{code}_last({...})` response into a `LeadingCurve`.
pub fn parse_ths_jsonp(raw: &str, ths_code: &str) -> Option<LeadingCurve> {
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
    let formatted_date = format!("{}-{}-{}", &date_raw[0..4], &date_raw[4..6], &date_raw[6..8]);
    let pre_close = obj
        .get("pre")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok());
    let data_str = obj.get("data")?.as_str()?;

    let mut points = Vec::new();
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
        }
        let Ok(leading) = parts[3].trim().parse::<f64>() else {
            continue;
        };
        if leading.is_finite() && leading > 0.0 {
            points.push((time, leading));
        }
    }

    finalize_curve(points, &closes, pre_close)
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
    match session {
        MarketSession::MorningTrade | MarketSession::AfternoonTrade => Duration::from_secs(8),
        MarketSession::LunchBreak | MarketSession::PreOpen => Duration::from_secs(30),
        MarketSession::Closed => Duration::from_secs(300),
    }
}

/// Cached client for CN index intraday leading indicators.
pub struct IndexLeadingClient {
    cache: Mutex<HashMap<String, CachedLeading>>,
    last_error: Mutex<HashMap<String, Instant>>,
}

impl IndexLeadingClient {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
            last_error: Mutex::new(HashMap::new()),
        }
    }

    /// Fetch (or return cached) leading indicator curve for a CN index.
    /// Returns `Ok(None)` immediately for non-index symbols.
    pub async fn fetch_leading(
        &self,
        code: &str,
        market: &str,
    ) -> Result<Option<LeadingCurve>, AppError> {
        let Some(target) = normalize_cn_index(code, market) else {
            return Ok(None);
        };

        let ttl = cache_ttl(MarketSession::current());
        let stale_cached: Option<LeadingCurve> = {
            let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.get(&target.canonical) {
                if entry.fetched_at.elapsed() < ttl {
                    return Ok(Some(entry.curve.clone()));
                }
                Some(entry.curve.clone())
            } else {
                None
            }
        };

        // Respect short per-symbol error cooldown so 5s frontend polling doesn't hammer Eastmoney.
        {
            let guard = self.last_error.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(ts) = guard.get(&target.canonical) {
                if ts.elapsed() < ERROR_COOLDOWN {
                    return Ok(stale_cached);
                }
            }
        }

        let mut last_err: Option<AppError> = None;

        // 1. Primary: Eastmoney push2delay trends2
        match Self::fetch_eastmoney(&target.eastmoney_secid).await {
            Ok(Some(curve)) => {
                self.store_success(&target.canonical, &curve);
                return Ok(Some(curve));
            }
            Ok(None) => {
                log::debug!("[leading] eastmoney returned empty for {}", target.canonical);
            }
            Err(e) => {
                log::debug!("[leading] eastmoney failed for {}: {}", target.canonical, e);
                last_err = Some(e);
            }
        }

        // 2. Fallback: 10jqka for core indices
        if let Some(ths_code) = target.ths_code {
            match Self::fetch_ths(ths_code).await {
                Ok(Some(curve)) => {
                    self.store_success(&target.canonical, &curve);
                    return Ok(Some(curve));
                }
                Ok(None) => {
                    log::debug!("[leading] 10jqka returned empty for {}", target.canonical);
                }
                Err(e) => {
                    log::debug!("[leading] 10jqka failed for {}: {}", target.canonical, e);
                    last_err = Some(e);
                }
            }
        }

        // Record failure cooldown and fall back to same-session stale cache if available
        // (`attach_leading_prices` still checks date equality before attaching).
        {
            let mut guard = self.last_error.lock().unwrap_or_else(|e| e.into_inner());
            guard.insert(target.canonical.clone(), Instant::now());
        }

        if let Some(stale) = stale_cached {
            return Ok(Some(stale));
        }
        if let Some(err) = last_err {
            return Err(err);
        }
        Ok(None)
    }

    fn store_success(&self, key: &str, curve: &LeadingCurve) {
        if let Ok(mut guard) = self.last_error.lock() {
            guard.remove(key);
        }
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= CACHE_MAX_ENTRIES && !guard.contains_key(key) {
            if let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.fetched_at)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
        }
        guard.insert(
            key.to_string(),
            CachedLeading {
                fetched_at: Instant::now(),
                curve: curve.clone(),
            },
        );
    }

    async fn fetch_eastmoney(secid: &str) -> Result<Option<LeadingCurve>, AppError> {
        let url = format!(
            "{}?secid={}&fields1=f1,f2,f3,f4,f5,f6,f7,f8,f9,f10,f11,f12,f13&fields2=f51,f52,f53,f54,f55,f56,f57,f58&ndays=1&iscr=0",
            EASTMONEY_TRENDS2_BASE, secid
        );
        let resp = headers::with_browser_headers(
            super::shared_client().get(&url),
            "https://quote.eastmoney.com/",
        )
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| AppError::network("eastmoney", format!("领先指标请求失败: {:#}", e)))?;

        if !resp.status().is_success() {
            return Err(AppError::network(
                "eastmoney",
                format!("领先指标 HTTP {}", resp.status()),
            ));
        }

        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| AppError::parse("eastmoney", format!("领先指标解析失败: {}", e)))?;

        Ok(parse_eastmoney_trends(&body))
    }

    async fn fetch_ths(ths_code: &str) -> Result<Option<LeadingCurve>, AppError> {
        let url = format!("{}/{}/last.js", THS_TIME_BASE, ths_code);
        let resp = headers::with_browser_headers(
            super::shared_client().get(&url),
            "https://d.10jqka.com.cn/",
        )
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(|e| AppError::network("10jqka", format!("领先指标请求失败: {:#}", e)))?;

        if !resp.status().is_success() {
            return Err(AppError::network(
                "10jqka",
                format!("领先指标 HTTP {}", resp.status()),
            ));
        }

        let raw = resp
            .text()
            .await
            .map_err(|e| AppError::network("10jqka", format!("领先指标读取失败: {:#}", e)))?;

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
        assert_eq!(curve.points.len(), 2);
        assert_eq!(curve.points[0].0, "2026-12-14 09:30");
        assert!((curve.points[0].1 - 3649.122).abs() < 1e-6);
        assert_eq!(curve.points[1].0, "2026-12-14 09:31");
        assert!((curve.points[1].1 - 3660.679).abs() < 1e-6);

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
        assert_eq!(curve.points.len(), 2);
        assert_eq!(curve.points[0].0, "2026-12-14 09:30");
        assert!((curve.points[0].1 - 3649.423).abs() < 1e-6);
        assert_eq!(curve.points[1].0, "2026-12-14 09:31");
        assert!((curve.points[1].1 - 3661.7619).abs() < 1e-6);

        let dummy = r#"quotebridge_v6_time_zs_399106_last({"zs_399106":{"pre":"2037.67","date":"20261214","data":"0930,2050.63,100,2037.6700,10;0931,2065.17,100,2037.6700,10"}})"#;
        assert!(parse_ths_jsonp(dummy, "zs_399106").is_none());
    }

    #[test]
    fn attaches_leading_prices_with_exact_5m_lag_and_session_isolation() {
        let curve = LeadingCurve {
            date: "2026-12-14".to_string(),
            points: vec![
                ("2026-12-14 09:30".to_string(), 3649.12),
                ("2026-12-14 09:35".to_string(), 3664.54),
            ],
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
}
