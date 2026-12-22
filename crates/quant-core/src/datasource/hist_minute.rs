//! Multi-tier historical single-day intraday fetcher:
//!   1. Tencent 5-day (`day/query`, 1-min)
//!   2. TDX TCP (`GetHistoryMinuteTimeData` / 1-min bars, ~90 trading days)
//!   3. Optional Paid HTTP provider (`mairui` | `tushare`, full history 1-min)
//!   4. TDX TCP 5-min fallback (~488 trading days, `interval_minutes: 5`, `source: "tdx_5m"`)

use chrono::Timelike;

use crate::domain::{AppError, HistoricalMinuteData, MinuteData};
use super::market_clock::{format_yyyymmdd_dash, normalize_yyyymmdd};
use super::{cn_category, headers, normalize_cn_code, split_cn_code, tdx, volume_compare};

/// 完整交易日末根分钟下限：覆盖通达信 1 分钟收到 14:59、腾讯/5 分钟/付费源收到 15:00。
const COMPLETE_BAR_MIN_HHMM: u32 = 1455;
/// A 股 15:00 收盘后再等 5 分钟，才把当日分时视为可归档。
const CLOSE_ARCHIVE_READY_HHMM: u32 = 1505;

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
    let full = normalize_cn_code(code, market)?;
    let (pfx, digits) = split_cn_code(&full)?;
    let ex = match pfx {
        "sh" => "SH",
        "sz" => "SZ",
        _ => "BJ",
    };
    Some((digits.to_string(), ex, cn_category(&full) == "ZS"))
}

fn normalize_ymd_dash(date: &str) -> Option<String> {
    normalize_yyyymmdd(date).map(|d| format_yyyymmdd_dash(&d))
}

/// 分时 bars 中最晚一根的 `HHMM`。无法解析的时间戳会被跳过。
pub fn last_bar_hhmm(bars: &[MinuteData]) -> Option<u32> {
    bars.iter()
        .filter_map(|b| volume_compare::parse_bar_hhmm(&b.time))
        .max()
}

/// 是否覆盖到完整交易日收盘附近（末根 >= 14:55）。
pub fn is_hist_minute_complete(bars: &[MinuteData]) -> bool {
    !bars.is_empty() && last_bar_hhmm(bars).is_some_and(|hhmm| hhmm >= COMPLETE_BAR_MIN_HHMM)
}

/// 该交易日是否已经收盘并可归档。非法日期视为未收盘。
pub fn is_trade_date_closed(trade_date: &str, now: chrono::DateTime<chrono::FixedOffset>) -> bool {
    let Some(date) = normalize_ymd_dash(trade_date) else {
        return false;
    };
    let today = now.format("%Y-%m-%d").to_string();
    if date.as_str() < today.as_str() {
        return true;
    }
    if date.as_str() > today.as_str() {
        return false;
    }
    now.hour() * 100 + now.minute() >= CLOSE_ARCHIVE_READY_HHMM
}

/// 仅在交易日已收盘且 bars 完整时才允许写入归档，避免盘中残缺数据污染库。
pub fn should_archive_hist_minute(
    data: &HistoricalMinuteData,
    now: chrono::DateTime<chrono::FixedOffset>,
) -> bool {
    is_trade_date_closed(&data.date, now) && is_hist_minute_complete(&data.bars)
}

/// 重新拉取的分时是否明显优于已有归档/云端结果。
pub fn should_prefer_refetched_hist_minute(
    existing: &HistoricalMinuteData,
    fresh: &HistoricalMinuteData,
) -> bool {
    if fresh.bars.is_empty() {
        return false;
    }
    if is_hist_minute_complete(&fresh.bars) && !is_hist_minute_complete(&existing.bars) {
        return true;
    }
    if last_bar_hhmm(&fresh.bars) > last_bar_hhmm(&existing.bars)
        && fresh.bars.len() >= existing.bars.len()
    {
        return true;
    }
    fresh.bars.len() > existing.bars.len() && fresh.interval_minutes <= existing.interval_minutes
}

fn finalize_paid_bars(
    code: &str,
    market: &str,
    formatted_date: String,
    source_tag: &str,
    raw: Vec<(String, f64, f64, f64, f64, f64)>,
) -> Option<HistoricalMinuteData> {
    let mut bars: Vec<MinuteData> = raw
        .into_iter()
        .filter(|(t, _, close, _, _, _)| t.starts_with(&formatted_date) && close.is_finite() && *close > 0.0)
        .map(|(t, open, close, high, low, vol)| MinuteData {
            time: if t.len() >= 16 { t[..16].to_string() } else { t },
            price: close,
            open,
            high,
            low,
            volume: vol.max(0.0).round() as u64,
            avg_price: close,
            leading_price: None,
        })
        .collect();
    if bars.is_empty() {
        return None;
    }
    bars.sort_by(|a, b| a.time.cmp(&b.time));
    Some(HistoricalMinuteData {
        code: code.to_string(),
        market: market.to_string(),
        date: formatted_date,
        prev_close: None,
        interval_minutes: 1,
        source: source_tag.to_string(),
        bars,
        volume_compare: None,
    })
}

/// Fetch 1-minute historical intraday bars from Mairui Quant Pro.
async fn fetch_mairui_minute(
    code: &str,
    market: &str,
    date_ymd: &str,
    licence: &str,
) -> Result<Option<HistoricalMinuteData>, AppError> {
    let (Some((code6, ex, is_index)), Some(formatted_date)) =
        (normalize_cn_for_paid(code, market), normalize_ymd_dash(date_ymd))
    else {
        return Ok(None);
    };
    let compact = formatted_date.replace('-', "");
    let kind = if is_index { "hsindex" } else { "hsstock" };
    let url = format!(
        "https://api.mairuiapi.com/{kind}/pro/history/{code6}.{ex}/1/n/{licence}?st={compact}&et={compact}"
    );
    let body: serde_json::Value = headers::http_get_json(&url, "", "mairui", "", None).await?;
    let Some(arr) = body.as_array() else { return Ok(None); };
    let raw = arr
        .iter()
        .filter_map(|item| {
            let t = item.get("t")?.as_str()?.to_string();
            let pf = |k: &str| {
                item.get(k)
                    .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            };
            let close = pf("c")?;
            Some((t, pf("o").unwrap_or(close), close, pf("h").unwrap_or(close), pf("l").unwrap_or(close), pf("v").unwrap_or(0.0)))
        })
        .collect();
    Ok(finalize_paid_bars(code, market, formatted_date, "mairui", raw))
}

/// Fetch 1-minute historical intraday bars from Tushare Pro (`stk_mins`).
async fn fetch_tushare_minute(
    code: &str,
    market: &str,
    date_ymd: &str,
    token: &str,
) -> Result<Option<HistoricalMinuteData>, AppError> {
    let (Some((code6, ex, _)), Some(formatted_date)) =
        (normalize_cn_for_paid(code, market), normalize_ymd_dash(date_ymd))
    else {
        return Ok(None);
    };
    let payload = serde_json::json!({
        "api_name": "stk_mins",
        "token": token,
        "params": {
            "ts_code": format!("{code6}.{ex}"),
            "freq": "1min",
            "start_date": format!("{formatted_date} 09:00:00"),
            "end_date": format!("{formatted_date} 15:30:00"),
        },
        "fields": "trade_time,open,close,high,low,vol"
    });
    let body: serde_json::Value = headers::http_post_json("http://api.tushare.pro", &payload, "tushare", "").await?;
    let fields: Vec<&str> = body
        .pointer("/data/fields")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().map(|f| f.as_str().unwrap_or("")).collect())
        .unwrap_or_default();
    let Some(items) = body.pointer("/data/items").and_then(|v| v.as_array()) else { return Ok(None); };
    let idx = |name: &str| fields.iter().position(|&f| f == name);
    let (Some(i_t), Some(i_o), Some(i_c), Some(i_h), Some(i_l), Some(i_v)) =
        (idx("trade_time"), idx("open"), idx("close"), idx("high"), idx("low"), idx("vol"))
    else {
        return Ok(None);
    };
    let raw = items
        .iter()
        .filter_map(|row| {
            let cols = row.as_array()?;
            let t = cols.get(i_t)?.as_str()?.to_string();
            let gf = |i: usize| cols.get(i).and_then(|v| v.as_f64());
            let close = gf(i_c)?;
            Some((t, gf(i_o).unwrap_or(close), close, gf(i_h).unwrap_or(close), gf(i_l).unwrap_or(close), gf(i_v).unwrap_or(0.0)))
        })
        .collect();
    Ok(finalize_paid_bars(code, market, formatted_date, "tushare", raw))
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
    let apply_hint = |mut data: HistoricalMinuteData| {
        if data.prev_close.is_none() {
            data.prev_close = prev_close_hint.filter(|v| v.is_finite() && *v > 0.0);
        }
        data
    };

    // Tier 1: Tencent 5-day (`day/query`)
    match volume_compare::fetch_tencent_day_minute(code, market, date).await {
        Ok(Some(data)) => return Ok(Some(apply_hint(data))),
        Ok(None) => {}
        Err(e) => log::debug!("[hist-minute] tencent day/query failed for {market}:{code} {date}: {e}"),
    }

    // Tier 2: TDX 1-min (keep connection open to reuse in Tier 4 if needed)
    let mut tdx_conn = None;
    match tdx::fetch_tdx_1m(&mut tdx_conn, code, market, date).await {
        Ok(Some(data)) => return Ok(Some(apply_hint(data))),
        Ok(None) => {}
        Err(e) => log::debug!("[hist-minute] tdx 1m failed for {market}:{code} {date}: {e}"),
    }

    // Tier 3: Optional paid provider
    if let Some(cfg) = paid_cfg.filter(|c| c.is_configured()) {
        let provider = cfg.provider.as_deref().unwrap_or("").trim().to_ascii_lowercase();
        let key = cfg.api_key.as_deref().unwrap_or("").trim();
        let paid_res = match provider.as_str() {
            "mairui" => fetch_mairui_minute(code, market, date, key).await,
            "tushare" => fetch_tushare_minute(code, market, date, key).await,
            other => {
                log::warn!("[hist-minute] unknown paid provider '{other}'");
                Ok(None)
            }
        };
        match paid_res {
            Ok(Some(data)) => return Ok(Some(apply_hint(data))),
            Ok(None) => {}
            Err(e) => log::warn!("[hist-minute] paid provider '{provider}' failed for {market}:{code} {date}: {e}"),
        }
    }

    // Tier 4: TDX 5-min fallback (reusing Tier 2 connection when still alive)
    match tdx::fetch_tdx_5m(&mut tdx_conn, code, market, date).await {
        Ok(Some(data)) => return Ok(Some(apply_hint(data))),
        Ok(None) => {}
        Err(e) => log::debug!("[hist-minute] tdx 5m failed for {market}:{code} {date}: {e}"),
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

    fn bar(time: &str) -> MinuteData {
        MinuteData {
            time: time.to_string(),
            price: 10.0,
            open: 10.0,
            high: 10.0,
            low: 10.0,
            volume: 100,
            avg_price: 10.0,
            leading_price: None,
        }
    }

    fn hist(date: &str, interval: u32, times: &[&str]) -> HistoricalMinuteData {
        HistoricalMinuteData {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            date: date.to_string(),
            prev_close: Some(10.0),
            interval_minutes: interval,
            source: "tencent".to_string(),
            bars: times.iter().map(|t| bar(t)).collect(),
            volume_compare: None,
        }
    }

    fn bj(y: i32, m: u32, d: u32, hh: u32, mm: u32) -> chrono::DateTime<chrono::FixedOffset> {
        use chrono::TimeZone;
        chrono::FixedOffset::east_opt(8 * 3600)
            .unwrap()
            .with_ymd_and_hms(y, m, d, hh, mm, 0)
            .unwrap()
    }

    #[test]
    fn last_bar_and_completeness_cover_session_cutoffs() {
        assert_eq!(last_bar_hhmm(&[]), None);
        assert!(!is_hist_minute_complete(&[]));

        let morning = vec![bar("2026-12-01 09:30"), bar("2026-12-01 11:22")];
        assert_eq!(last_bar_hhmm(&morning), Some(1122));
        assert!(!is_hist_minute_complete(&morning));

        let early_afternoon = vec![bar("2026-12-01 09:30"), bar("2026-12-01 13:45")];
        assert!(!is_hist_minute_complete(&early_afternoon));

        let tdx_close = vec![bar("2026-12-01 09:30"), bar("2026-12-01 14:59")];
        assert!(is_hist_minute_complete(&tdx_close));

        let tencent_close = vec![bar("2026-12-01 09:30"), bar("2026-12-01 15:00")];
        assert!(is_hist_minute_complete(&tencent_close));
    }

    #[test]
    fn trade_date_closed_depends_on_calendar_and_post_close_buffer() {
        let morning = bj(2026, 12, 22, 11, 22);
        assert!(is_trade_date_closed("2026-12-21", morning));
        assert!(!is_trade_date_closed("2026-12-23", morning));
        assert!(!is_trade_date_closed("2026-12-22", morning));
        assert!(!is_trade_date_closed("not-a-date", morning));

        let at_close = bj(2026, 12, 22, 15, 0);
        assert!(!is_trade_date_closed("2026-12-22", at_close));

        let ready = bj(2026, 12, 22, 15, 5);
        assert!(is_trade_date_closed("2026-12-22", ready));
        assert!(is_trade_date_closed("20261222", ready));
    }

    #[test]
    fn archive_guard_requires_closed_day_and_complete_bars() {
        let complete = hist("2026-12-21", 1, &["2026-12-21 09:30", "2026-12-21 15:00"]);
        let incomplete = hist("2026-12-21", 1, &["2026-12-21 09:30", "2026-12-21 11:22"]);
        let today_complete = hist("2026-12-22", 1, &["2026-12-22 09:30", "2026-12-22 15:00"]);

        let morning = bj(2026, 12, 22, 11, 22);
        assert!(!should_archive_hist_minute(&today_complete, morning));
        assert!(!should_archive_hist_minute(&incomplete, morning));
        assert!(should_archive_hist_minute(&complete, morning));

        let ready = bj(2026, 12, 22, 15, 5);
        assert!(should_archive_hist_minute(&today_complete, ready));
        assert!(!should_archive_hist_minute(
            &hist("2026-12-22", 1, &["2026-12-22 09:30", "2026-12-22 14:30"]),
            ready
        ));
    }

    #[test]
    fn prefer_refetched_hist_minute_repairs_partial_days_only() {
        let partial_1m: Vec<String> = (0..113)
            .map(|i| format!("2026-12-01 {:02}:{:02}", 9 + (30 + i) / 60, (30 + i) % 60))
            .collect();
        let complete_1m: Vec<String> = (0..240)
            .map(|i| {
                let minute = if i < 120 { 9 * 60 + 30 + i } else { 13 * 60 + (i - 120) };
                format!("2026-12-01 {:02}:{:02}", minute / 60, minute % 60)
            })
            .collect();
        let partial_refs: Vec<&str> = partial_1m.iter().map(String::as_str).collect();
        let complete_refs: Vec<&str> = complete_1m.iter().map(String::as_str).collect();

        let existing_partial = hist("2026-12-01", 1, &partial_refs);
        let fresh_complete = hist("2026-12-01", 1, &complete_refs);
        assert!(should_prefer_refetched_hist_minute(
            &existing_partial,
            &fresh_complete
        ));

        let existing_partial_1m = hist(
            "2026-12-01",
            1,
            &["2026-12-01 09:30", "2026-12-01 11:22"],
        );
        let fresh_5m = hist(
            "2026-12-01",
            5,
            &["2026-12-01 09:30", "2026-12-01 15:00"],
        );
        assert!(should_prefer_refetched_hist_minute(
            &existing_partial_1m,
            &fresh_5m
        ));

        let existing_complete = hist(
            "2026-12-01",
            1,
            &["2026-12-01 09:30", "2026-12-01 15:00"],
        );
        let empty_fresh = hist("2026-12-01", 1, &[]);
        assert!(!should_prefer_refetched_hist_minute(
            &existing_complete,
            &empty_fresh
        ));
        let worse_fresh = hist("2026-12-01", 1, &["2026-12-01 09:30"]);
        assert!(!should_prefer_refetched_hist_minute(
            &existing_complete,
            &worse_fresh
        ));

        let halted = hist(
            "2026-12-01",
            1,
            &["2026-12-01 09:30", "2026-12-01 10:15"],
        );
        let halted_again = hist(
            "2026-12-01",
            1,
            &["2026-12-01 09:30", "2026-12-01 10:15"],
        );
        assert!(!should_prefer_refetched_hist_minute(&halted, &halted_again));
    }
}
