//! Multi-tier historical single-day intraday fetcher:
//!   1. Tencent 5-day (`day/query`, 1-min)
//!   2. TDX TCP (`GetHistoryMinuteTimeData` / 1-min bars, ~90 trading days)
//!   3. Optional Paid HTTP provider (`mairui` | `tushare`, full history 1-min)
//!   4. TDX TCP 5-min fallback (~488 trading days, `interval_minutes: 5`, `source: "tdx_5m"`)

use crate::domain::{AppError, HistoricalMinuteData, MinuteData};
use super::{cn_category, tdx, volume_compare};

/// Optional paid historical minute provider configuration.
#[derive(Debug, Clone, Default)]
pub struct PaidHistConfig {
    /// `"mairui"` or `"tushare"`
    pub provider: Option<String>,
    pub api_key: Option<String>,
}

impl PaidHistConfig {
    pub fn is_configured(&self) -> bool {
        self.provider
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false)
            && self
                .api_key
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
    }
}

/// Normalize `(code, market)` into `(code6, exchange_upper, is_index)` for paid APIs.
fn normalize_cn_for_paid(code: &str, market: &str) -> Option<(String, &'static str, bool)> {
    if market != "CN" {
        return None;
    }
    let stripped = code.trim().strip_prefix("s_").unwrap_or(code.trim());
    let (full, ex, code6) = if let Some(c) = stripped.strip_prefix("sh") {
        (format!("sh{}", c), "SH", c.to_string())
    } else if let Some(c) = stripped.strip_prefix("sz") {
        (format!("sz{}", c), "SZ", c.to_string())
    } else if let Some(c) = stripped.strip_prefix("bj") {
        (format!("bj{}", c), "BJ", c.to_string())
    } else if stripped.len() == 6 && stripped.bytes().all(|b| b.is_ascii_digit()) {
        let ex = if stripped.starts_with('6') || stripped.starts_with('5') || stripped.starts_with('9') {
            "SH"
        } else {
            "SZ"
        };
        let prefix = ex.to_ascii_lowercase();
        (format!("{}{}", prefix, stripped), ex, stripped.to_string())
    } else {
        return None;
    };

    if code6.len() != 6 || !code6.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let is_index = cn_category(&full) == "ZS";
    Some((code6, ex, is_index))
}

/// Normalize date string to `"YYYY-MM-DD"`.
fn normalize_ymd_dash(date: &str) -> Option<String> {
    let digits: String = date.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 8 {
        return None;
    }
    Some(format!("{}-{}-{}", &digits[0..4], &digits[4..6], &digits[6..8]))
}

/// Fetch 1-minute historical intraday bars from Mairui Quant Pro.
/// Endpoint: `https://api.mairuiapi.com/{hsstock|hsindex}/pro/history/{code}.{EX}/1/n/{licence}?st={YYYYMMDD}&et={YYYYMMDD}`
pub async fn fetch_mairui_minute(
    code: &str,
    market: &str,
    date_ymd: &str,
    licence: &str,
) -> Result<Option<HistoricalMinuteData>, AppError> {
    let Some((code6, ex, is_index)) = normalize_cn_for_paid(code, market) else {
        return Ok(None);
    };
    let Some(formatted_date) = normalize_ymd_dash(date_ymd) else {
        return Ok(None);
    };
    let compact = formatted_date.replace('-', "");
    let kind = if is_index { "hsindex" } else { "hsstock" };
    let url = format!(
        "https://api.mairuiapi.com/{}/pro/history/{}.{}/1/n/{}?st={}&et={}",
        kind, code6, ex, licence, compact, compact
    );

    let resp = super::shared_client()
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::network("mairui", format!("请求失败: {:#}", e)))?;

    if !resp.status().is_success() {
        return Err(AppError::network(
            "mairui",
            format!("HTTP {}", resp.status()),
        ));
    }

    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| AppError::parse("mairui", format!("JSON 解析失败: {}", e)))?;

    let Some(arr) = body.as_array() else {
        return Ok(None);
    };

    let mut bars = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(t) = item.get("t").and_then(|v| v.as_str()) else {
            continue;
        };
        if !t.starts_with(&formatted_date) {
            continue;
        }
        let time = if t.len() >= 16 {
            t[..16].to_string()
        } else {
            t.to_string()
        };
        let parse_f = |k: &str| -> Option<f64> {
            item.get(k).and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
            })
        };
        let Some(close) = parse_f("c").filter(|v| v.is_finite() && *v > 0.0) else {
            continue;
        };
        let open = parse_f("o").unwrap_or(close);
        let high = parse_f("h").unwrap_or(close);
        let low = parse_f("l").unwrap_or(close);
        let vol = parse_f("v").unwrap_or(0.0).max(0.0).round() as u64;
        bars.push(MinuteData {
            time,
            price: close,
            open,
            high,
            low,
            volume: vol,
            avg_price: close,
            leading_price: None,
        });
    }

    if bars.is_empty() {
        return Ok(None);
    }

    bars.sort_by(|a, b| a.time.cmp(&b.time));
    Ok(Some(HistoricalMinuteData {
        code: code.to_string(),
        market: market.to_string(),
        date: formatted_date,
        prev_close: None,
        interval_minutes: 1,
        source: "mairui".to_string(),
        bars,
        volume_compare: None,
    }))
}

/// Fetch 1-minute historical intraday bars from Tushare Pro (`stk_mins`).
pub async fn fetch_tushare_minute(
    code: &str,
    market: &str,
    date_ymd: &str,
    token: &str,
) -> Result<Option<HistoricalMinuteData>, AppError> {
    let Some((code6, ex, _)) = normalize_cn_for_paid(code, market) else {
        return Ok(None);
    };
    let Some(formatted_date) = normalize_ymd_dash(date_ymd) else {
        return Ok(None);
    };
    let ts_code = format!("{}.{}", code6, ex);
    let payload = serde_json::json!({
        "api_name": "stk_mins",
        "token": token,
        "params": {
            "ts_code": ts_code,
            "freq": "1min",
            "start_date": format!("{} 09:00:00", formatted_date),
            "end_date": format!("{} 15:30:00", formatted_date),
        },
        "fields": "trade_time,open,close,high,low,vol"
    });

    let resp = super::shared_client()
        .post("http://api.tushare.pro")
        .json(&payload)
        .send()
        .await
        .map_err(|e| AppError::network("tushare", format!("请求失败: {:#}", e)))?;

    if !resp.status().is_success() {
        return Err(AppError::network(
            "tushare",
            format!("HTTP {}", resp.status()),
        ));
    }

    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| AppError::parse("tushare", format!("JSON 解析失败: {}", e)))?;

    let fields = body
        .pointer("/data/fields")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .map(|f| f.as_str().unwrap_or(""))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let Some(items) = body.pointer("/data/items").and_then(|v| v.as_array()) else {
        return Ok(None);
    };

    let idx_of = |name: &str| fields.iter().position(|&f| f == name);
    let (Some(i_time), Some(i_open), Some(i_close), Some(i_high), Some(i_low), Some(i_vol)) = (
        idx_of("trade_time"),
        idx_of("open"),
        idx_of("close"),
        idx_of("high"),
        idx_of("low"),
        idx_of("vol"),
    ) else {
        return Ok(None);
    };

    let mut bars = Vec::with_capacity(items.len());
    for row in items {
        let Some(cols) = row.as_array() else {
            continue;
        };
        let Some(t) = cols.get(i_time).and_then(|v| v.as_str()) else {
            continue;
        };
        if !t.starts_with(&formatted_date) {
            continue;
        }
        let time = if t.len() >= 16 {
            t[..16].to_string()
        } else {
            t.to_string()
        };
        let get_f = |i: usize| cols.get(i).and_then(|v| v.as_f64());
        let Some(close) = get_f(i_close).filter(|v| v.is_finite() && *v > 0.0) else {
            continue;
        };
        let open = get_f(i_open).unwrap_or(close);
        let high = get_f(i_high).unwrap_or(close);
        let low = get_f(i_low).unwrap_or(close);
        let vol = get_f(i_vol).unwrap_or(0.0).max(0.0).round() as u64;
        bars.push(MinuteData {
            time,
            price: close,
            open,
            high,
            low,
            volume: vol,
            avg_price: close,
            leading_price: None,
        });
    }

    if bars.is_empty() {
        return Ok(None);
    }

    bars.sort_by(|a, b| a.time.cmp(&b.time));
    Ok(Some(HistoricalMinuteData {
        code: code.to_string(),
        market: market.to_string(),
        date: formatted_date,
        prev_close: None,
        interval_minutes: 1,
        source: "tushare".to_string(),
        bars,
        volume_compare: None,
    }))
}

/// Multi-tier historical single-day intraday fetcher:
/// 1. Tencent 5-day (`day/query`, 1-min)
/// 2. TDX 1-min (`GetHistoryMinuteTimeData` / 1-min bars, ~90 trading days)
/// 3. Optional Paid provider (`mairui` | `tushare`, full history 1-min)
/// 4. TDX 5-min fallback (~488 trading days, `interval_minutes: 5`, `source: "tdx_5m"`)
pub async fn fetch_historical_minute(
    code: &str,
    market: &str,
    date: &str,
    prev_close_hint: Option<f64>,
    paid_cfg: Option<&PaidHistConfig>,
) -> Result<Option<HistoricalMinuteData>, AppError> {
    let apply_hint = |mut data: HistoricalMinuteData| -> HistoricalMinuteData {
        if data.prev_close.is_none() {
            data.prev_close = prev_close_hint.filter(|v| v.is_finite() && *v > 0.0);
        }
        data
    };

    // Tier 1: Tencent 5-day (`day/query`)
    match volume_compare::fetch_tencent_day_minute(code, market, date).await {
        Ok(Some(data)) => return Ok(Some(apply_hint(data))),
        Ok(None) => {}
        Err(e) => log::debug!("[hist-minute] tencent day/query failed for {}:{} {}: {}", market, code, date, e),
    }

    // Tier 2: TDX 1-min
    match tdx::fetch_tdx_history_minute(code, market, date).await {
        Ok(Some(data)) => return Ok(Some(apply_hint(data))),
        Ok(None) => {}
        Err(e) => log::debug!("[hist-minute] tdx 1m failed for {}:{} {}: {}", market, code, date, e),
    }

    // Tier 3: Optional paid provider
    if let Some(cfg) = paid_cfg.filter(|c| c.is_configured()) {
        let provider = cfg.provider.as_deref().unwrap_or("").trim().to_ascii_lowercase();
        let key = cfg.api_key.as_deref().unwrap_or("").trim();
        let paid_res = match provider.as_str() {
            "mairui" => fetch_mairui_minute(code, market, date, key).await,
            "tushare" => fetch_tushare_minute(code, market, date, key).await,
            other => {
                log::warn!("[hist-minute] unknown paid provider '{}'", other);
                Ok(None)
            }
        };
        match paid_res {
            Ok(Some(data)) => return Ok(Some(apply_hint(data))),
            Ok(None) => {}
            Err(e) => log::warn!("[hist-minute] paid provider '{}' failed for {}:{} {}: {}", provider, market, code, date, e),
        }
    }

    // Tier 4: TDX 5-min fallback
    match tdx::fetch_tdx_5m_history_minute(code, market, date).await {
        Ok(Some(data)) => return Ok(Some(apply_hint(data))),
        Ok(None) => {}
        Err(e) => log::debug!("[hist-minute] tdx 5m failed for {}:{} {}: {}", market, code, date, e),
    }

    Ok(None)
}

/// Returns true if `vc` already covers 5-day average when enough prior dates exist.
pub fn volume_compare_is_complete(
    vc: &Option<crate::domain::VolumeCompareData>,
    prior_dates_len: usize,
) -> bool {
    let Some(c) = vc.as_ref() else {
        return false;
    };
    if c.points.is_empty() {
        return false;
    }
    if prior_dates_len >= 4 {
        return c.points.last().and_then(|p| p.avg5_volume).is_some();
    }
    true
}

/// Attach historical `volume_compare` (当日 vs 前一日 + 近5日均量) onto `data` using
/// `prior_dates` (strictly earlier trading days, up to 4) and any pre-loaded `archived_priors`.
///
/// Missing prior dates are fetched in a single TDX batch call and returned to the caller so
/// server-side callers can persist them into SQLite archive.
pub async fn attach_historical_volume_compare(
    data: &mut HistoricalMinuteData,
    code: &str,
    market: &str,
    prior_dates: &[String],
    archived_priors: Vec<(String, Vec<MinuteData>)>,
) -> Vec<(String, HistoricalMinuteData)> {
    let mut clean_prior: Vec<String> = prior_dates
        .iter()
        .filter_map(|d| normalize_ymd_dash(d))
        .filter(|d| d.as_str() < data.date.as_str())
        .collect();
    clean_prior.dedup();
    clean_prior.truncate(4);

    if clean_prior.is_empty() || volume_compare_is_complete(&data.volume_compare, clean_prior.len()) {
        return Vec::new();
    }

    let mut prior_pairs: Vec<(String, Vec<MinuteData>)> = archived_priors
        .into_iter()
        .filter_map(|(d, bars)| {
            let norm = normalize_ymd_dash(&d)?;
            (norm.as_str() < data.date.as_str() && !bars.is_empty()).then_some((norm, bars))
        })
        .collect();

    let missing_dates: Vec<String> = clean_prior
        .iter()
        .filter(|d| !prior_pairs.iter().any(|(have, _)| have == *d))
        .cloned()
        .collect();

    let mut newly_fetched = Vec::new();
    if !missing_dates.is_empty() {
        if let Ok(fetched) = tdx::fetch_tdx_history_minutes_batch(code, market, &missing_dates).await {
            for (d, item) in fetched {
                prior_pairs.push((d.clone(), item.bars.clone()));
                newly_fetched.push((d, item));
            }
        }
    }

    if let Some(built) = volume_compare::build_compare_from_minute_bars(
        code,
        &data.date,
        &data.bars,
        &prior_pairs,
    ) {
        // Keep Tencent's exact turnover_delta when prior count didn't grow, otherwise upgrade
        let upgrade = data.volume_compare.is_none()
            || built.points.last().and_then(|p| p.avg5_volume).is_some();
        if upgrade {
            data.volume_compare = Some(built);
        }
    }

    newly_fetched
}

/// Fetch historical single-day intraday AND compute that day's `volume_compare`
/// (当日 vs 前一日 + 近5日均量) using `prior_dates` (strictly earlier trading days, up to 4).
pub async fn fetch_historical_minute_with_compare(
    code: &str,
    market: &str,
    date: &str,
    prev_close_hint: Option<f64>,
    prior_dates: &[String],
    paid_cfg: Option<&PaidHistConfig>,
) -> Result<Option<HistoricalMinuteData>, AppError> {
    let Some(mut target) = fetch_historical_minute(code, market, date, prev_close_hint, paid_cfg).await? else {
        return Ok(None);
    };
    let _ = attach_historical_volume_compare(&mut target, code, market, prior_dates, Vec::new()).await;
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_cn_symbols_for_paid_apis() {
        assert_eq!(
            normalize_cn_for_paid("sh600519", "CN"),
            Some(("600519".to_string(), "SH", false))
        );
        assert_eq!(
            normalize_cn_for_paid("s_sh000001", "CN"),
            Some(("000001".to_string(), "SH", true))
        );
        assert_eq!(
            normalize_cn_for_paid("000001", "CN"),
            Some(("000001".to_string(), "SZ", false))
        );
        assert_eq!(
            normalize_cn_for_paid("bj899050", "CN"),
            Some(("899050".to_string(), "BJ", true))
        );
        assert_eq!(normalize_cn_for_paid("AAPL", "US"), None);
    }

    #[test]
    fn paid_config_checks_both_fields() {
        let empty = PaidHistConfig::default();
        assert!(!empty.is_configured());

        let half = PaidHistConfig {
            provider: Some("mairui".into()),
            api_key: Some("   ".into()),
        };
        assert!(!half.is_configured());

        let full = PaidHistConfig {
            provider: Some("tushare".into()),
            api_key: Some("secret".into()),
        };
        assert!(full.is_configured());
    }
}
