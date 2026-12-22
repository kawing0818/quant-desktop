//! Swing Strength Radar (波段强弱雷达) & market benchmark intraday curve client
//! via Eastmoney delayed APIs (`spt=1` primary industry + batched `ulist.np/get`)
//! and `IndexLeadingClient` (SSE leading yellow line / weighted white line).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::Semaphore;

use crate::domain::{
    sym_key, AppError, BenchmarkIntradayCurve, StockStrengthRadar, StrengthRadarKind,
};
use super::headers::{self, EASTMONEY_REFERER};
use super::leading::IndexLeadingClient;
use super::market::split_board_level;
use super::market_clock::MarketSession;
use super::{cn_category, normalize_cn_code, split_cn_code, TtlCache};

const EASTMONEY_SLIST_BASE: &str = "https://push2delay.eastmoney.com/api/qt/slist/get";
const EASTMONEY_ULIST_BASE: &str = "https://push2delay.eastmoney.com/api/qt/ulist.np/get";

const HOST_PUSH2DELAY: &str = "push2delay.eastmoney.com";
const SSE_SECID: &str = "1.000001";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const SPT1_WATCHLIST_TIMEOUT: Duration = Duration::from_secs(4);
const ERROR_COOLDOWN: Duration = Duration::from_secs(120);
const INDUSTRY_MAP_TTL: Duration = Duration::from_secs(86_400);

const ULIST_CHUNK_SIZE: usize = 80;
const WATCHLIST_SPT1_CONCURRENCY: usize = 4;

const INDUSTRY_MAP_CACHE_MAX: usize = 512;
const INTRADAY_CACHE_MAX: usize = 16;
const ULIST_CACHE_MAX: usize = 512;

#[derive(Debug, Clone)]
struct UlistQuote {
    secid: String,
    d1: Option<f64>,
    d5: Option<f64>,
    d20: Option<f64>,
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

fn validate_bk_code(id: &str) -> bool {
    let Some(digits) = id.strip_prefix("BK") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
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

/// Pure, deterministic classifier for the Swing Strength Radar (波段强弱雷达).
///
/// Priority order:
/// 5 = `CounterStrong` (逆势抗跌)
/// 4 = `StrongPullback` (强势回踩)
/// 3 = `SectorLag` (强板掉队)
/// 2 = `SectorLead` (主线共振)
/// 1 = `SustainedWeak` (持续偏弱)
/// 0 = `None` (随大流/无明显异动，界面保持安静)
#[allow(clippy::too_many_arguments)]
pub fn evaluate_strength_radar(
    code: &str,
    market: &str,
    industry_name: Option<String>,
    used_leading: bool,
    stock: (Option<f64>, Option<f64>, Option<f64>),
    market_pct: (Option<f64>, Option<f64>, Option<f64>),
    industry: (Option<f64>, Option<f64>, Option<f64>),
) -> StockStrengthRadar {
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
    };

    // 1. CounterStrong (逆势抗跌, priority 5)
    if let (Some(sv1), Some(mv1)) = (s1, m1) {
        let ind_ok = i1.map(|iv1| (sv1 - iv1) >= -0.5).unwrap_or(true);
        let ex_m1 = sv1 - mv1;
        if mv1 <= -0.8 && sv1 >= -0.3 && ex_m1 >= 1.2 && ind_ok {
            let (bench_name, short_tag) = if used_leading {
                ("上证领先", "领先")
            } else {
                ("上证加权", "加权")
            };
            let ind_note = match (&ind_name, i1) {
                (Some(name), Some(iv1)) => format!("，{name} {iv1:+.2}%"),
                _ => String::new(),
            };
            return make(
                Some(StrengthRadarKind::CounterStrong),
                "逆势抗跌",
                "up",
                short_tag.to_string(),
                format!("超额{ex_m1:+.1}%"),
                format!("{bench_name} {mv1:+.2}%，个股 {sv1:+.2}%（逆势跑赢 {ex_m1:+.2}%）{ind_note}"),
                5,
            );
        }
    }

    // 2. StrongPullback (强势回踩, priority 4)
    if let Some(sv1) = s1 {
        if (-4.5..=0.3).contains(&sv1) {
            let hit_20 = match (s20, m20) {
                (Some(sv20), Some(mv20)) => {
                    let ex_m20 = sv20 - mv20;
                    let ex_i20 = i20.map(|iv20| sv20 - iv20);
                    let ex_i20_or_m20 = ex_i20.unwrap_or(ex_m20);
                    (ex_m20 >= 5.0 && ex_i20_or_m20 >= 2.5 && sv20 >= 3.0)
                        .then_some((ex_m20, ex_i20))
                }
                _ => None,
            };
            let hit_5 = match (s5, m5) {
                (Some(sv5), Some(mv5)) => {
                    let ex_m5 = sv5 - mv5;
                    let ex_i5 = i5.map(|iv5| sv5 - iv5);
                    let ex_i5_or_m5 = ex_i5.unwrap_or(ex_m5);
                    (ex_m5 >= 3.5 && ex_i5_or_m5 >= 2.0 && sv5 >= 2.0)
                        .then_some((ex_m5, ex_i5))
                }
                _ => None,
            };

            if let Some((ex_m20, ex_i20)) = hit_20 {
                let short_tag = ind_name.clone().unwrap_or_else(|| "波段".to_string());
                let action = if sv1 <= 0.0 { "温和回踩" } else { "浅幅整理" };
                let reason = match (&ind_name, ex_i20) {
                    (Some(name), Some(exi)) => format!(
                        "近20日跑赢大盘 {ex_m20:+.1}%、跑赢{name} {exi:+.1}%，今日{action} {sv1:+.1}%"
                    ),
                    _ => format!("近20日跑赢大盘 {ex_m20:+.1}%，今日{action} {sv1:+.1}%"),
                };
                return make(
                    Some(StrengthRadarKind::StrongPullback),
                    "强势回踩",
                    "opportunity",
                    short_tag,
                    format!("20日{ex_m20:+.1}%"),
                    reason,
                    4,
                );
            }

            if let Some((ex_m5, ex_i5)) = hit_5 {
                let short_tag = ind_name.clone().unwrap_or_else(|| "波段".to_string());
                let action = if sv1 <= 0.0 { "温和回踩" } else { "浅幅整理" };
                let reason = match (&ind_name, ex_i5) {
                    (Some(name), Some(exi)) => format!(
                        "近5日跑赢大盘 {ex_m5:+.1}%、跑赢{name} {exi:+.1}%，今日{action} {sv1:+.1}%"
                    ),
                    _ => format!("近5日跑赢大盘 {ex_m5:+.1}%，今日{action} {sv1:+.1}%"),
                };
                return make(
                    Some(StrengthRadarKind::StrongPullback),
                    "强势回踩",
                    "opportunity",
                    short_tag,
                    format!("5日{ex_m5:+.1}%"),
                    reason,
                    4,
                );
            }
        }
    }

    // 3. SectorLag (强板掉队, priority 3)
    if let (Some(name), Some(iv1), Some(sv1)) = (&ind_name, i1, s1) {
        let ex_i1 = sv1 - iv1;
        if iv1 >= 2.0 && ex_i1 <= -2.0 && sv1 <= 0.5 {
            return make(
                Some(StrengthRadarKind::SectorLag),
                "强板掉队",
                "down",
                name.clone(),
                format!("板{iv1:+.1}%"),
                format!("主行业 {name} 大涨 {iv1:+.2}%，个股 {sv1:+.2}%（跑输 {ex_i1:+.2}%），注意杂毛掉队风险"),
                3,
            );
        }
    }

    // 4. SectorLead (主线共振, priority 2)
    if let (Some(name), Some(iv1), Some(sv1), Some(mv1)) = (&ind_name, i1, s1, m1) {
        let ex_i1 = sv1 - iv1;
        let ex_m1 = sv1 - mv1;
        if iv1 >= 1.5 && sv1 >= 2.5 && ex_i1 >= 1.0 && ex_m1 >= 1.5 {
            return make(
                Some(StrengthRadarKind::SectorLead),
                "主线共振",
                "up",
                name.clone(),
                format!("板{iv1:+.1}%"),
                format!("主行业 {name} 走强 {iv1:+.2}%，个股领涨 {sv1:+.2}%（超额 {ex_i1:+.2}%），板块共振走强"),
                2,
            );
        }
    }

    // 5. SustainedWeak (持续偏弱, priority 1)
    if let (Some(sv1), Some(sv5), Some(sv20), Some(mv5), Some(mv20)) = (s1, s5, s20, m5, m20) {
        let ex_m5 = sv5 - mv5;
        let ex_m20 = sv20 - mv20;
        let ind_weak = match (i5, i20) {
            (Some(iv5), Some(iv20)) => (sv5 - iv5) <= -1.5 && (sv20 - iv20) <= -3.0,
            (Some(iv5), None) => (sv5 - iv5) <= -1.5,
            (None, Some(iv20)) => (sv20 - iv20) <= -3.0,
            (None, None) => true,
        };
        if ex_m5 <= -2.5 && ex_m20 <= -5.0 && sv1 <= 1.0 && ind_weak {
            let short_tag = ind_name.clone().unwrap_or_else(|| "弱势".to_string());
            let reason = match (&ind_name, i5, i20) {
                (Some(name), Some(iv5), Some(iv20)) => format!(
                    "近5日跑输大盘 {ex_m5:+.1}%（跑输{name} {:+.1}%），近20日跑输大盘 {ex_m20:+.1}%（跑输{name} {:+.1}%），弱势格局慎盲目抄底",
                    sv5 - iv5,
                    sv20 - iv20
                ),
                _ => format!(
                    "近5日跑输大盘 {ex_m5:+.1}%，近20日跑输大盘 {ex_m20:+.1}%，弱势格局慎盲目抄底"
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
    intraday_cache: TtlCache<BenchmarkIntradayCurve>,
    ulist_cache: TtlCache<UlistQuote>,
    host_cooldowns: Mutex<HashMap<String, Instant>>,
}

impl StockBoardClient {
    pub fn new() -> Self {
        Self {
            industry_map_cache: TtlCache::new(INDUSTRY_MAP_CACHE_MAX),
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

    /// Batch-compute Swing Strength Radars for CN stocks/ETFs/LOFs (skipping non-CN and indices).
    ///
    /// Returns `(radars_by_sym_key, newly_discovered_industries)` where each newly discovered
    /// entry is `(code, market, bk_code, merged_name)`.
    pub async fn fetch_strength_radars(
        &self,
        items: &[(String, String, Option<f64>)],
        known_industries: &HashMap<String, (String, String)>,
        leading_client: &IndexLeadingClient,
        market_mode: &str,
    ) -> (
        HashMap<String, StockStrengthRadar>,
        Vec<(String, String, String, String)>,
    ) {
        struct PreparedItem {
            orig_code: String,
            market: String,
            canonical: String,
            em_secid: String,
            sym_key: String,
            live_pct: Option<f64>,
            industry: Option<(String, String)>,
        }

        let mut prepared: Vec<PreparedItem> = Vec::with_capacity(items.len());
        let mut missing_spt1: Vec<(usize, String)> = Vec::new();

        for (code, market, live_pct) in items {
            let Some((canonical, secid)) = to_eastmoney_secid(code, market) else {
                continue;
            };
            let cat = cn_category(&canonical);
            if cat == "ZS" {
                continue;
            }
            let key = sym_key(market, code);
            let canon_key = sym_key(market, &canonical);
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
                orig_code: code.clone(),
                market: market.clone(),
                canonical,
                em_secid: secid,
                sym_key: key,
                live_pct: clean_pct(*live_pct),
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
                            prepared[idx].orig_code.clone(),
                            prepared[idx].market.clone(),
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

        // Single deduplicated batch: SSE + every stock/ETF + every distinct primary industry.
        let mut secid_set: HashSet<String> = HashSet::new();
        secid_set.insert(SSE_SECID.to_string());
        for p in &prepared {
            secid_set.insert(p.em_secid.clone());
            if let Some((ref bk, _)) = p.industry {
                if validate_bk_code(bk) {
                    secid_set.insert(format!("90.{bk}"));
                }
            }
        }
        let secids: Vec<String> = secid_set.into_iter().collect();

        let (quotes, leading_res) = tokio::join!(
            self.fetch_ulist_batched(&secids),
            leading_client.fetch_leading("sh000001", "CN"),
        );

        let sse_quote = quotes.get(SSE_SECID);
        let leading_curve = leading_res.ok().flatten();
        let leading_d1 = leading_curve.as_ref().and_then(|c| c.latest_leading_pct());
        let weighted_d1 = sse_quote
            .and_then(|q| q.d1)
            .or_else(|| leading_curve.as_ref().and_then(|c| c.latest_weighted_pct()));

        let (market_d1, used_leading) = resolve_market_d1(market_mode, leading_d1, weighted_d1);
        let market_pct = (
            market_d1,
            sse_quote.and_then(|q| q.d5),
            sse_quote.and_then(|q| q.d20),
        );

        let mut radars = HashMap::with_capacity(prepared.len());
        for p in prepared {
            let stock_quote = quotes.get(&p.em_secid);
            let stock_pct = (
                p.live_pct.or_else(|| stock_quote.and_then(|q| q.d1)),
                stock_quote.and_then(|q| q.d5),
                stock_quote.and_then(|q| q.d20),
            );
            let (industry_name, industry_pct) = match p.industry {
                Some((bk, name)) => {
                    let iq = quotes.get(&format!("90.{bk}"));
                    (
                        Some(name),
                        (
                            iq.and_then(|q| q.d1),
                            iq.and_then(|q| q.d5),
                            iq.and_then(|q| q.d20),
                        ),
                    )
                }
                None => (None, (None, None, None)),
            };

            let radar = evaluate_strength_radar(
                &p.orig_code,
                &p.market,
                industry_name,
                used_leading,
                stock_pct,
                market_pct,
                industry_pct,
            );
            radars.insert(p.sym_key, radar);
        }

        (radars, newly_discovered)
    }

    /// Fetch intraday percentage curve ONLY for `"sh000001_leading"` and `"sh000001_weighted"`.
    pub async fn fetch_market_intraday(
        &self,
        id: &str,
        leading_client: &IndexLeadingClient,
    ) -> Result<Option<BenchmarkIntradayCurve>, AppError> {
        let trimmed = id.trim();
        let weighted = match trimmed {
            "sh000001_leading" => false,
            "sh000001_weighted" => true,
            _ => return Ok(None),
        };

        let ttl = intraday_ttl(MarketSession::current());
        let (fresh, stale) = self.intraday_cache.get_with_stale(trimmed, ttl);
        if fresh.is_some() {
            return Ok(fresh);
        }

        match leading_client.fetch_leading("sh000001", "CN").await {
            Ok(Some(curve)) => {
                let converted = curve.to_intraday_pct_curve(weighted);
                if let Some(ref c) = converted {
                    self.intraday_cache.insert(trimmed.to_string(), c.clone());
                }
                Ok(converted.or(stale))
            }
            Ok(None) => Ok(stale),
            Err(e) => {
                if stale.is_some() {
                    return Ok(stale);
                }
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn parses_spt1_primary_strips_level_suffix_and_supports_object_map() {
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

        let invalid = serde_json::json!({
            "data": {
                "diff": [
                    { "f12": "BKabc", "f14": "非法" },
                    { "f12": "600519", "f14": "贵州茅台" }
                ]
            }
        });
        assert_eq!(parse_spt1_primary(&invalid), None);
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
        assert_eq!(quotes.len(), 3);
        let by_id: HashMap<String, UlistQuote> =
            quotes.into_iter().map(|q| (q.secid.clone(), q)).collect();
        assert_eq!(by_id["1.000001"].d1, Some(0.8));
        assert_eq!(by_id["1.000001"].d5, Some(1.5));
        assert_eq!(by_id["1.000001"].d20, Some(4.1));
        assert_eq!(by_id["0.000001"].d1, Some(-0.5));
        assert_eq!(by_id["0.000001"].d5, None);
        assert_eq!(by_id["0.000001"].d20, Some(3.0));
        assert_eq!(by_id["90.BK1033"].d20, Some(9.5));
    }

    #[test]
    fn resolves_market_d1_mode_and_leading_fallback() {
        assert_eq!(resolve_market_d1("leading", Some(1.2), Some(0.4)), (Some(1.2), true));
        assert_eq!(resolve_market_d1("leading", None, Some(0.4)), (Some(0.4), false));
        assert_eq!(resolve_market_d1("leading", Some(f64::NAN), Some(0.4)), (Some(0.4), false));
        assert_eq!(resolve_market_d1("weighted", Some(1.2), Some(0.4)), (Some(0.4), false));
        assert_eq!(resolve_market_d1("weighted", Some(1.2), None), (None, false));
        assert_eq!(resolve_market_d1("leading", None, None), (None, false));
    }

    #[test]
    fn radar_triggers_counter_strong_and_handles_etf_without_industry() {
        let r = evaluate_strength_radar(
            "sz300750",
            "CN",
            Some("电池".to_string()),
            true,
            (Some(0.6), Some(1.0), Some(2.0)),
            (Some(-1.2), Some(-0.5), Some(0.0)),
            (Some(0.8), Some(0.5), Some(1.0)),
        );
        assert_eq!(r.kind, Some(StrengthRadarKind::CounterStrong));
        assert_eq!(r.label, "逆势抗跌");
        assert_eq!(r.tone, "up");
        assert_eq!(r.short_tag, "领先");
        assert_eq!(r.metric_text, "超额+1.8%");
        assert_eq!(r.priority, 5);
        assert!(r.reason.contains("电池 +0.80%"));

        // ETF without industry, using weighted fallback
        let etf = evaluate_strength_radar(
            "sh510300",
            "CN",
            None,
            false,
            (Some(0.2), None, None),
            (Some(-1.1), None, None),
            (None, None, None),
        );
        assert_eq!(etf.kind, Some(StrengthRadarKind::CounterStrong));
        assert_eq!(etf.short_tag, "加权");
        assert_eq!(etf.metric_text, "超额+1.3%");
        assert!(etf.reason.contains("上证加权"));
    }

    #[test]
    fn radar_triggers_strong_pullback_20d_and_5d_and_etf() {
        let r20 = evaluate_strength_radar(
            "sz300750",
            "CN",
            Some("电池".to_string()),
            true,
            (Some(-1.4), Some(1.0), Some(12.2)),
            (Some(-0.2), Some(0.0), Some(3.0)),
            (Some(-0.5), Some(0.5), Some(7.6)),
        );
        assert_eq!(r20.kind, Some(StrengthRadarKind::StrongPullback));
        assert_eq!(r20.label, "强势回踩");
        assert_eq!(r20.tone, "opportunity");
        assert_eq!(r20.short_tag, "电池");
        assert_eq!(r20.metric_text, "20日+9.2%");
        assert_eq!(r20.priority, 4);
        assert!(r20.reason.contains("近20日跑赢大盘 +9.2%"));
        assert!(r20.reason.contains("跑赢电池 +4.6%"));

        // 20D fails, 5D triggers
        let r5 = evaluate_strength_radar(
            "sh512880",
            "CN",
            None,
            true,
            (Some(-0.8), Some(4.5), Some(1.0)),
            (Some(0.0), Some(0.5), Some(0.0)),
            (None, None, None),
        );
        assert_eq!(r5.kind, Some(StrengthRadarKind::StrongPullback));
        assert_eq!(r5.short_tag, "波段");
        assert_eq!(r5.metric_text, "5日+4.0%");
    }

    #[test]
    fn radar_triggers_sector_lag_sector_lead_and_sustained_weak() {
        let lag = evaluate_strength_radar(
            "sz002001",
            "CN",
            Some("半导体".to_string()),
            true,
            (Some(-0.4), Some(0.0), Some(0.0)),
            (Some(0.5), Some(0.0), Some(0.0)),
            (Some(3.1), Some(2.0), Some(4.0)),
        );
        assert_eq!(lag.kind, Some(StrengthRadarKind::SectorLag));
        assert_eq!(lag.label, "强板掉队");
        assert_eq!(lag.tone, "down");
        assert_eq!(lag.short_tag, "半导体");
        assert_eq!(lag.metric_text, "板+3.1%");
        assert_eq!(lag.priority, 3);

        let lead = evaluate_strength_radar(
            "sz300308",
            "CN",
            Some("光模块".to_string()),
            true,
            (Some(4.2), Some(2.0), Some(3.0)),
            (Some(0.6), Some(0.0), Some(0.0)),
            (Some(2.1), Some(1.0), Some(1.0)),
        );
        assert_eq!(lead.kind, Some(StrengthRadarKind::SectorLead));
        assert_eq!(lead.label, "主线共振");
        assert_eq!(lead.tone, "up");
        assert_eq!(lead.short_tag, "光模块");
        assert_eq!(lead.metric_text, "板+2.1%");
        assert_eq!(lead.priority, 2);

        let weak = evaluate_strength_radar(
            "sh600000",
            "CN",
            Some("银行".to_string()),
            true,
            (Some(-0.6), Some(-4.0), Some(-6.8)),
            (Some(0.2), Some(-1.0), Some(0.0)),
            (Some(0.1), Some(-1.5), Some(-2.0)),
        );
        assert_eq!(weak.kind, Some(StrengthRadarKind::SustainedWeak));
        assert_eq!(weak.label, "持续偏弱");
        assert_eq!(weak.tone, "weak");
        assert_eq!(weak.short_tag, "银行");
        assert_eq!(weak.metric_text, "20日-6.8%");
        assert_eq!(weak.priority, 1);
    }

    #[test]
    fn radar_priority_and_quiet_none_and_non_finite_safety() {
        // Matches both CounterStrong and StrongPullback -> CounterStrong (5) wins over StrongPullback (4)
        let both = evaluate_strength_radar(
            "sz300750",
            "CN",
            Some("电池".to_string()),
            true,
            (Some(-0.1), Some(5.0), Some(12.0)),
            (Some(-1.5), Some(0.0), Some(2.0)),
            (Some(0.0), Some(1.0), Some(4.0)),
        );
        assert_eq!(both.kind, Some(StrengthRadarKind::CounterStrong));
        assert_eq!(both.priority, 5);

        // Quiet day-to-day movement -> None
        let quiet = evaluate_strength_radar(
            "sh600519",
            "CN",
            Some("白酒".to_string()),
            true,
            (Some(0.4), Some(1.2), Some(2.5)),
            (Some(0.3), Some(0.8), Some(1.5)),
            (Some(0.5), Some(1.0), Some(2.0)),
        );
        assert_eq!(quiet.kind, None);
        assert_eq!(quiet.label, "");
        assert_eq!(quiet.tone, "");
        assert_eq!(quiet.short_tag, "");
        assert_eq!(quiet.metric_text, "");
        assert_eq!(quiet.reason, "");
        assert_eq!(quiet.priority, 0);

        // Non-finite values are filtered cleanly and never trigger false positives
        let nan_case = evaluate_strength_radar(
            "sh600519",
            "CN",
            Some("白酒".to_string()),
            true,
            (Some(f64::NAN), Some(f64::INFINITY), Some(10.0)),
            (Some(-2.0), Some(0.0), Some(0.0)),
            (Some(f64::NEG_INFINITY), Some(0.0), Some(0.0)),
        );
        assert_eq!(nan_case.kind, None);
        assert_eq!(nan_case.stock_d1, None);
        assert_eq!(nan_case.stock_d5, None);
        assert_eq!(nan_case.industry_d1, None);
    }

    #[test]
    fn constructor_is_pure_and_bk_code_validation_works() {
        let _client = StockBoardClient::new();
        assert!(validate_bk_code("BK1033"));
        assert!(!validate_bk_code("BK"));
        assert!(!validate_bk_code("BK12ab"));
        assert!(!validate_bk_code("sh000001"));
    }
}
