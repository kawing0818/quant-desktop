//! Primary industry lookup, industry daily klines, live industry/benchmark quotes,
//! and market benchmark intraday curves (`sh000001_leading` / `sh000001_weighted` / `sh000852`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::Semaphore;

use crate::domain::{sym_key, AppError, BenchmarkIntradayCurve, KLineData};
use crate::strategy::universe::benchmark_index_for;
use super::headers::{self, EASTMONEY_REFERER};
use super::hist_minute;
use super::leading::IndexLeadingClient;
use super::market::split_board_level;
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

#[derive(Debug, Clone)]
struct UlistQuote {
    secid: String,
    d1: Option<f64>,
    d5: Option<f64>,
    d20: Option<f64>,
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
pub fn benchmark_for_radar(canonical_code: &str) -> (&'static str, &'static str, &'static str) {
    match benchmark_index_for(canonical_code) {
        "sz399006" => ("sz399006", "0.399006", "创业板"),
        "sh000688" => ("sh000688", "1.000688", "科创50"),
        "bj899050" => ("bj899050", "0.899050", "北证50"),
        _ => ("sh000001", "1.000001", "上证"),
    }
}

fn validate_bk_code(id: &str) -> bool {
    id.strip_prefix("BK")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn clean_pct(v: Option<f64>) -> Option<f64> {
    v.filter(|f| f.is_finite())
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

/// Lean cached Eastmoney client for industry lookups/klines and market benchmark intraday curves.
///
/// Constructor is strictly pure and never touches `shared_client()`.
pub struct StockBoardClient {
    industry_map_cache: TtlCache<(String, String)>,
    industry_daily_cache: TtlCache<(usize, Vec<KLineData>)>,
    intraday_cache: TtlCache<BenchmarkIntradayCurve>,
    ulist_cache: TtlCache<UlistQuote>,
    host_cooldowns: TtlCache<()>,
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
            host_cooldowns: TtlCache::new(16),
        }
    }

    fn host_in_cooldown(&self, host: &str) -> bool {
        self.host_cooldowns.get(host, ERROR_COOLDOWN).is_some()
    }

    fn mark_host_failed(&self, host: &str) {
        self.host_cooldowns.insert(host.to_string(), ());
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
                "板块实时行情",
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
                        self.industry_map_cache.insert(canonical, pair.clone());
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

    /// Fetch daily klines for Eastmoney industry boards (`90.{bk_code}`), up to `limit` bars.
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
        }
        out
    }

    /// Lightweight live benchmark & primary industry quote fetcher for the live signal engine.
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
            if let Some(curve) =
                index_pct_curve_from_hist_minute("sh000852", session_date, "sh000852", "中证1000")
                    .await
            {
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
            out.extend([ra, rb, rc, rd]);
        }
        (Some(a), Some(b), Some(c), None) => {
            let (ra, rb, rc) = tokio::join!(a, b, c);
            out.extend([ra, rb, rc]);
        }
        (Some(a), Some(b), None, None) => {
            let (ra, rb) = tokio::join!(a, b);
            out.extend([ra, rb]);
        }
        (Some(a), None, None, None) => out.push(a.await),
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

    #[test]
    fn eastmoney_secid_and_benchmark_alignment() {
        assert_eq!(
            to_eastmoney_secid("600519", "CN"),
            Some(("sh600519".into(), "1.600519".into()))
        );
        assert_eq!(
            to_eastmoney_secid("sz300750", "CN"),
            Some(("sz300750".into(), "0.300750".into()))
        );
        assert_eq!(
            to_eastmoney_secid("bj920185", "CN"),
            Some(("bj920185".into(), "0.920185".into()))
        );
        assert_eq!(benchmark_for_radar("sz300750").0, "sz399006");
        assert_eq!(benchmark_for_radar("sh688256").0, "sh000688");
        assert_eq!(benchmark_for_radar("bj920185").0, "bj899050");
        assert_eq!(benchmark_for_radar("sh600519").0, "sh000001");
    }

    #[test]
    fn parses_spt1_ulist_and_industry_klines() {
        let spt = serde_json::json!({
            "data": { "diff": { "0": { "f12": "BK1033", "f14": "电池Ⅱ" } } }
        });
        assert_eq!(
            parse_spt1_primary(&spt),
            Some(("BK1033".into(), "电池".into()))
        );

        let ulist = serde_json::json!({
            "data": { "diff": [{ "f12": "BK1033", "f13": 90, "f3": 2.35, "f109": 5.1, "f110": "-" }] }
        });
        let q = parse_ulist_quotes(&ulist);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].secid, "90.BK1033");
        assert_eq!(q[0].d1, Some(2.35));
        assert_eq!(q[0].d20, None);

        let kl = serde_json::json!({
            "data": { "klines": ["2026-01-05,100.0,102.5,103.0,99.5,12345,67890.0"] }
        });
        let bars = parse_eastmoney_daily_klines(&kl);
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].date, "2026-01-05");
        assert_eq!(bars[0].close, 102.5);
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
