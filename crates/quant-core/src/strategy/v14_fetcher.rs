use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate};
use futures_util_compat::join_bounded;
use reqwest::Client;
use rusqlite::params;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::datasource::market_clock::{beijing_now, beijing_today_dash};
use crate::datasource::shared_client;

use super::v14_db::V14MarketDb;
use super::v14_engine::{compute_v14_snapshot, Intraday30mFeatures, POOL_G10};
use super::v14_types::{V14MarketSnapshot, V14SyncProgress};

const EM_DATACENTER_URL: &str = "https://datacenter-web.eastmoney.com/api/data/v1/get";
const EM_CLIST_URL: &str = "https://push2.eastmoney.com/api/qt/clist/get";
const EM_KLINE_URL: &str = "https://push2his.eastmoney.com/api/qt/stock/kline/get";
const TENCENT_NEWFQKLINE_URL: &str =
    "https://proxy.finance.qq.com/ifzqgtimg/appstock/app/newfqkline/get";
const TENCENT_FQKLINE_URL: &str = "https://ifzq.gtimg.cn/appstock/app/fqkline/get";
const TENCENT_MKLINE_URL: &str = "https://ifzq.gtimg.cn/appstock/app/kline/mkline";
const SINA_HQ_NODE_URL: &str =
    "https://vip.stock.finance.sina.com.cn/quotes_service/api/json_v2.php/Market_Center.getHQNodeData";
const SINA_HQ_COUNT_URL: &str =
    "https://vip.stock.finance.sina.com.cn/quotes_service/api/json_v2.php/Market_Center.getHQNodeStockCount";
const SINA_30M_URL: &str =
    "https://money.finance.sina.com.cn/quotes_service/api/json_v2.php/CN_MarketData.getKLineData";

/// Lightweight internal concurrency runner without pulling extra `futures` crate.
mod futures_util_compat {
    use std::future::Future;
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    pub async fn join_bounded<T, I, F, Fut>(items: I, max_conc: usize, f: F) -> Vec<T>
    where
        T: Send + 'static,
        I: IntoIterator,
        I::Item: Send + 'static,
        F: Fn(I::Item) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let sem = Arc::new(Semaphore::new(max_conc.max(1)));
        let f = Arc::new(f);
        let mut handles = Vec::new();
        for item in items {
            let sem_c = Arc::clone(&sem);
            let f_c = Arc::clone(&f);
            handles.push(tokio::spawn(async move {
                let _permit = sem_c.acquire().await;
                f_c(item).await
            }));
        }
        let mut out = Vec::with_capacity(handles.len());
        for h in handles {
            if let Ok(v) = h.await {
                out.push(v);
            }
        }
        out
    }
}

fn norm_em_code(digits: &str, mkt_hint: Option<&str>) -> Option<(String, String)> {
    let d = digits.trim();
    if d.len() != 6 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let is_sh = match mkt_hint {
        Some("SH") | Some("1") => true,
        Some("SZ") | Some("0") => false,
        _ => d.starts_with('6') || d.starts_with('9'),
    };
    let code = if is_sh {
        format!("sh{d}")
    } else {
        format!("sz{d}")
    };
    let board = if code.starts_with("sh68") {
        "STAR"
    } else if code.starts_with("sz30") {
        "ChiNext"
    } else if code.starts_with("sh60") || code.starts_with("sz00") {
        "Main"
    } else {
        return None;
    };
    Some((code, board.to_string()))
}

fn parse_secucode(secucode: &str) -> Option<(String, String)> {
    let (d, m) = secucode.split_once('.')?;
    norm_em_code(d, Some(m))
}

fn em_secid(code: &str) -> Option<String> {
    if code.len() != 8 {
        return None;
    }
    let pfx = &code[..2];
    let digits = &code[2..];
    match pfx {
        "sh" => Some(format!("1.{digits}")),
        "sz" => Some(format!("0.{digits}")),
        _ => None,
    }
}

fn f_val(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok().filter(|x| x.is_finite()),
        _ => None,
    }
}

fn s_val(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

async fn get_json_attempts(client: &Client, url: &str, referer: &str, attempts: u32) -> Option<Value> {
    for att in 0..attempts.max(1) {
        let res = client
            .get(url)
            .header("Referer", referer)
            .send()
            .await;
        if let Ok(resp) = res {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<Value>().await {
                    return Some(v);
                }
            }
        }
        if att + 1 < attempts {
            tokio::time::sleep(std::time::Duration::from_millis(250 * (att as u64 + 1))).await;
        }
    }
    None
}

async fn get_json_retry(client: &Client, url: &str, referer: &str) -> Option<Value> {
    get_json_attempts(client, url, referer, 3).await
}

fn is_star_share_volume_code(code: &str) -> bool {
    let digits = code
        .strip_prefix("sh")
        .or_else(|| code.strip_prefix("sz"))
        .or_else(|| code.strip_prefix("bj"))
        .unwrap_or(code);
    digits.starts_with("688") || digits.starts_with("689")
}

/// Parse Tencent `newfqkline` / `fqkline` daily JSON into
/// `(date, open, close, volume_hands, turnover_yuan, turnover_rate_pct)`.
///
/// Matches `v14_engine.rs` units:
/// - `volume`: 手 (Tencent returns 股 for STAR 688/689, so divide by 100)
/// - `turnover`: 元 (Tencent `newfqkline` index 8 is 万元 -> ×10,000)
/// - `turnover_rate`: % (Tencent `newfqkline` index 7)
fn parse_tencent_daily_bars(
    code: &str,
    j: &Value,
) -> Vec<(String, f64, f64, f64, f64, f64)> {
    let Some(stock_obj) = j
        .pointer("/data")
        .and_then(|d| d.as_object())
        .and_then(|m| m.get(code).or_else(|| m.values().next()))
    else {
        return Vec::new();
    };
    let Some(klines) = stock_obj
        .get("qfqday")
        .or_else(|| stock_obj.get("day"))
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    let star_in_shares = is_star_share_volume_code(code);
    let mut out = Vec::with_capacity(klines.len());
    for item in klines {
        let Some(arr) = item.as_array() else { continue };
        if arr.len() < 6 {
            continue;
        }
        let date = s_val(arr.first());
        if date.len() < 10 {
            continue;
        }
        let Some(open) = f_val(arr.get(1)) else { continue };
        let Some(close) = f_val(arr.get(2)) else { continue };
        if !close.is_finite() || close <= 0.0 {
            continue;
        }
        let raw_vol = f_val(arr.get(5)).unwrap_or(0.0);
        let vol_hands = if star_in_shares { raw_vol / 100.0 } else { raw_vol };
        let tr = f_val(arr.get(7)).unwrap_or(0.0);
        let turnover = if let Some(wan) = f_val(arr.get(8)) {
            wan * 10_000.0
        } else if let Some(v) = f_val(arr.get(6)) {
            v
        } else {
            0.0
        };
        out.push((
            date[..10].to_string(),
            if open > 0.0 { open } else { close },
            close,
            vol_hands,
            turnover,
            tr,
        ));
    }
    out
}

async fn fetch_em_kline_bars_once(
    client: &Client,
    code: &str,
    limit: usize,
) -> Vec<(String, f64, f64, f64, f64, f64)> {
    let Some(secid) = em_secid(code) else {
        return Vec::new();
    };
    let url = format!(
        "{EM_KLINE_URL}?secid={secid}&fields1=f1,f2,f3,f4,f5,f6&fields2=f51,f52,f53,f54,f55,f56,f57,f58,f59,f60,f61&klt=101&fqt=1&end=20500101&lmt={limit}"
    );
    let Some(j) = get_json_attempts(client, &url, "https://quote.eastmoney.com/", 1).await else {
        return Vec::new();
    };
    let Some(klines) = j.pointer("/data/klines").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(klines.len());
    for item in klines {
        let Some(line) = item.as_str() else { continue };
        let parts: Vec<&str> = line.split(',').collect();
        if parts.len() < 11 {
            continue;
        }
        let date = parts[0].trim();
        if date.len() < 10 {
            continue;
        }
        let Ok(open) = parts[1].parse::<f64>() else { continue };
        let Ok(close) = parts[2].parse::<f64>() else { continue };
        let vol = parts[5].parse::<f64>().unwrap_or(0.0);
        let turnover = parts[6].parse::<f64>().unwrap_or(0.0);
        let tr = parts[10].parse::<f64>().unwrap_or(0.0);
        if close.is_finite() && close > 0.0 {
            out.push((
                date[..10].to_string(),
                if open > 0.0 { open } else { close },
                close,
                vol,
                turnover,
                tr,
            ));
        }
    }
    out
}

/// Fetch daily qfq K-line bars `(date, open, close, vol_hands, turnover_yuan, turnover_rate)`.
/// Uses Tencent `newfqkline` as primary (immune to Eastmoney `push2his` TLS WAF), falling back
/// to Tencent `fqkline` and Eastmoney `push2his`.
async fn fetch_daily_kline_bars(
    client: &Client,
    code: &str,
    limit: usize,
) -> Vec<(String, f64, f64, f64, f64, f64)> {
    let primary_url = format!("{TENCENT_NEWFQKLINE_URL}?param={code},day,,,{limit},qfq");
    if let Some(j) = get_json_attempts(client, &primary_url, "https://gu.qq.com", 2).await {
        let bars = parse_tencent_daily_bars(code, &j);
        if !bars.is_empty() {
            return bars;
        }
    }
    let backup_url = format!("{TENCENT_FQKLINE_URL}?param={code},day,,,{limit},qfq");
    if let Some(j) = get_json_attempts(client, &backup_url, "https://gu.qq.com", 1).await {
        let bars = parse_tencent_daily_bars(code, &j);
        if !bars.is_empty() {
            return bars;
        }
    }
    fetch_em_kline_bars_once(client, code, limit).await
}

struct ClistRow {
    code: String,
    name: String,
    industry: String,
    board: String,
    open: f64,
    close: f64,
    volume: f64,
    turnover: f64,
    turnover_rate: f64,
}

fn parse_sina_hq_node_rows(j: &Value) -> Vec<ClistRow> {
    let Some(arr) = j.as_array() else {
        return Vec::new();
    };
    let mut rows = Vec::with_capacity(arr.len());
    for it in arr {
        let sym = s_val(it.get("symbol")).to_ascii_lowercase();
        let (mkt_hint, digits) = if let Some(d) = sym.strip_prefix("sh") {
            (Some("SH"), d)
        } else if let Some(d) = sym.strip_prefix("sz") {
            (Some("SZ"), d)
        } else {
            continue;
        };
        let Some((code, board)) = norm_em_code(digits, mkt_hint) else {
            continue;
        };
        let name = s_val(it.get("name"));
        let close = f_val(it.get("trade")).unwrap_or(0.0);
        let open = f_val(it.get("open")).unwrap_or(close);
        // Sina `getHQNodeData` reports volume in shares across SH/SZ/STAR -> convert to hands (手).
        let volume = f_val(it.get("volume")).unwrap_or(0.0) / 100.0;
        let turnover = f_val(it.get("amount")).unwrap_or(0.0);
        let turnover_rate = f_val(it.get("turnoverratio")).unwrap_or(0.0);
        rows.push(ClistRow {
            code,
            name,
            industry: String::new(),
            board,
            open: if open > 0.0 { open } else { close },
            close,
            volume,
            turnover,
            turnover_rate,
        });
    }
    rows
}

async fn fetch_sina_market_snapshot(client: &Client) -> Vec<ClistRow> {
    let mut page_tasks: Vec<(&'static str, usize)> = Vec::new();
    for node in ["sh_a", "sz_a"] {
        let count_url = format!("{SINA_HQ_COUNT_URL}?node={node}");
        let total = get_json_attempts(client, &count_url, "https://finance.sina.com.cn/", 2)
            .await
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
            })
            .unwrap_or(3000) as usize;
        let pages = total.div_ceil(100).clamp(1, 50);
        for p in 1..=pages {
            page_tasks.push((node, p));
        }
    }

    let cli = client.clone();
    let chunks = join_bounded(page_tasks, 4, move |(node, p)| {
        let c = cli.clone();
        let url = format!(
            "{SINA_HQ_NODE_URL}?page={p}&num=100&sort=symbol&asc=1&node={node}&symbol=&_s_r_a=init"
        );
        async move { get_json_attempts(&c, &url, "https://finance.sina.com.cn/", 3).await }
    })
    .await;

    let mut seen = HashSet::new();
    let mut all = Vec::with_capacity(5500);
    for chunk in chunks.into_iter().flatten() {
        for row in parse_sina_hq_node_rows(&chunk) {
            if seen.insert(row.code.clone()) {
                all.push(row);
            }
        }
    }
    all
}

async fn fetch_em_clist_snapshot(client: &Client) -> Vec<ClistRow> {
    let base = format!(
        "{EM_CLIST_URL}?pz=100&po=1&np=1&fltt=2&invt=2&fid=f12&fs=m:0+t:6,m:0+t:80,m:1+t:2,m:1+t:23&fields=f12,f13,f14,f2,f17,f5,f6,f8,f100"
    );
    let Some(first) = get_json_attempts(client, &format!("{base}&pn=1"), "https://quote.eastmoney.com/", 1).await else {
        return Vec::new();
    };
    let total = first
        .pointer("/data/total")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let pages = total.div_ceil(100).clamp(1, 80);

    let parse_page = |j: &Value| -> Vec<ClistRow> {
        let Some(diff) = j.pointer("/data/diff").and_then(|v| v.as_array()) else {
            return Vec::new();
        };
        let mut rows = Vec::with_capacity(diff.len());
        for it in diff {
            let digits = s_val(it.get("f12"));
            let mkt = s_val(it.get("f13"));
            let Some((code, board)) = norm_em_code(&digits, Some(&mkt)) else {
                continue;
            };
            let name = s_val(it.get("f14"));
            let industry = s_val(it.get("f100"));
            let close = f_val(it.get("f2")).unwrap_or(0.0);
            let open = f_val(it.get("f17")).unwrap_or(close);
            let volume = f_val(it.get("f5")).unwrap_or(0.0);
            let turnover = f_val(it.get("f6")).unwrap_or(0.0);
            let turnover_rate = f_val(it.get("f8")).unwrap_or(0.0);
            rows.push(ClistRow {
                code,
                name,
                industry,
                board,
                open: if open > 0.0 { open } else { close },
                close,
                volume,
                turnover,
                turnover_rate,
            });
        }
        rows
    };

    let mut all = parse_page(&first);
    if pages > 1 {
        let client_c = client.clone();
        let base_c = base.clone();
        let chunks = join_bounded(2..=pages, 10, move |p| {
            let cli = client_c.clone();
            let url = format!("{base_c}&pn={p}");
            async move { get_json_retry(&cli, &url, "https://quote.eastmoney.com/").await }
        })
        .await;
        for chunk in chunks.into_iter().flatten() {
            all.extend(parse_page(&chunk));
        }
    }
    all
}

async fn fetch_all_clist_snapshot(client: &Client) -> Vec<ClistRow> {
    let sina = fetch_sina_market_snapshot(client).await;
    if sina.len() >= 1000 {
        return sina;
    }
    let em = fetch_em_clist_snapshot(client).await;
    if em.len() > sina.len() {
        em
    } else {
        sina
    }
}

async fn fetch_datacenter_all_pages(
    client: &Client,
    report_name: &str,
    columns: &str,
    filter: &str,
    max_pages: usize,
) -> Vec<Value> {
    let base = if filter.is_empty() {
        format!("{EM_DATACENTER_URL}?reportName={report_name}&columns={columns}&pageSize=500")
    } else {
        let encoded_filter = filter
            .replace('\'', "%27")
            .replace('=', "%3D")
            .replace('>', "%3E")
            .replace('<', "%3C");
        format!(
            "{EM_DATACENTER_URL}?reportName={report_name}&columns={columns}&pageSize=500&filter={encoded_filter}"
        )
    };
    let Some(first) = get_json_retry(client, &format!("{base}&pageNumber=1"), "https://data.eastmoney.com/").await else {
        return Vec::new();
    };
    let pages = first
        .pointer("/result/pages")
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as usize;
    let pages = pages.min(max_pages);
    let mut rows: Vec<Value> = first
        .pointer("/result/data")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if pages > 1 {
        let cli = client.clone();
        let base_c = base.clone();
        let rest = join_bounded(2..=pages, 8, move |p| {
            let c = cli.clone();
            let u = format!("{base_c}&pageNumber={p}");
            async move { get_json_retry(&c, &u, "https://data.eastmoney.com/").await }
        })
        .await;
        for j in rest.into_iter().flatten() {
            if let Some(arr) = j.pointer("/result/data").and_then(|v| v.as_array()) {
                rows.extend(arr.iter().cloned());
            }
        }
    }
    rows
}

/// Recent 2 standard financial quarter end dates (`YYYY-MM-DD`) relative to today.
fn recent_quarter_dates(today: NaiveDate) -> Vec<String> {
    let y = today.year();
    let mut cands = Vec::new();
    for yr in (y - 1)..=y {
        for (m, d) in [(3, 31), (6, 30), (9, 30), (12, 31)] {
            if let Some(dt) = NaiveDate::from_ymd_opt(yr, m, d) {
                if dt <= today {
                    cands.push(dt);
                }
            }
        }
    }
    cands.sort();
    cands
        .into_iter()
        .rev()
        .take(3)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .collect()
}

/// Parse 30m K-line bars grouped by trading day `(dt, (hhmm, open, close, volume))`
/// from either Sina `CN_MarketData.getKLineData` or Tencent `mkline?param=...,m30`.
fn parse_30m_bars_by_day(
    code: &str,
    j: &Value,
) -> HashMap<String, Vec<(String, f64, f64, f64)>> {
    let mut by_day: HashMap<String, Vec<(String, f64, f64, f64)>> = HashMap::new();
    if let Some(arr) = j.as_array() {
        for b in arr {
            let day_ts = s_val(b.get("day"));
            if day_ts.len() < 16 {
                continue;
            }
            let dt = day_ts[..10].to_string();
            let hhmm = day_ts[11..16].to_string();
            let op = f_val(b.get("open")).unwrap_or(0.0);
            let cl = f_val(b.get("close")).unwrap_or(0.0);
            let vol = f_val(b.get("volume")).unwrap_or(0.0);
            if cl > 0.0 && op > 0.0 {
                by_day.entry(dt).or_default().push((hhmm, op, cl, vol));
            }
        }
        return by_day;
    }
    if let Some(arr) = j
        .pointer("/data")
        .and_then(|d| d.as_object())
        .and_then(|m| m.get(code).or_else(|| m.values().next()))
        .and_then(|s| s.get("m30"))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            let Some(cols) = item.as_array() else { continue };
            if cols.len() < 6 {
                continue;
            }
            let ts = s_val(cols.first());
            if ts.len() < 12 || !ts.bytes().take(12).all(|b| b.is_ascii_digit()) {
                continue;
            }
            let dt = format!("{}-{}-{}", &ts[0..4], &ts[4..6], &ts[6..8]);
            let hhmm = format!("{}:{}", &ts[8..10], &ts[10..12]);
            let op = f_val(cols.get(1)).unwrap_or(0.0);
            let cl = f_val(cols.get(2)).unwrap_or(0.0);
            let vol = f_val(cols.get(5)).unwrap_or(0.0);
            if cl > 0.0 && op > 0.0 {
                by_day.entry(dt).or_default().push((hhmm, op, cl, vol));
            }
        }
    }
    by_day
}

/// Fetch 30m K-lines (Sina primary, Tencent `mkline` fallback) for Top shortlisted candidates
/// and compute Track A's 3 orthogonal smart-money features (`-tail_sh`, `-pv_corr`, `-sm_ratio`).
pub async fn fetch_intraday_30m_features(
    codes: &[String],
) -> HashMap<String, Intraday30mFeatures> {
    let client = shared_client().clone();
    let sem = Arc::new(Semaphore::new(10));
    let mut handles = Vec::with_capacity(codes.len());

    for code in codes {
        let cli = client.clone();
        let sm = Arc::clone(&sem);
        let code_c = code.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sm.acquire().await;
            let sina_url = format!("{SINA_30M_URL}?symbol={code_c}&scale=30&ma=no&datalen=160");
            let mut by_day = get_json_attempts(&cli, &sina_url, "https://finance.sina.com.cn/", 2)
                .await
                .map(|j| parse_30m_bars_by_day(&code_c, &j))
                .unwrap_or_default();
            if by_day.len() < 8 {
                let tc_url = format!("{TENCENT_MKLINE_URL}?param={code_c},m30,,160");
                if let Some(j) = get_json_attempts(&cli, &tc_url, "https://gu.qq.com", 2).await {
                    let alt = parse_30m_bars_by_day(&code_c, &j);
                    if alt.len() > by_day.len() {
                        by_day = alt;
                    }
                }
            }
            let mut days: Vec<String> = by_day.keys().cloned().collect();
            days.sort();
            if days.len() < 8 {
                return None;
            }
            let take_days = &days[days.len().saturating_sub(20)..];
            let (mut tail_s, mut pv_s, mut sm_s) = (0.0, 0.0, 0.0);
            let (mut tail_n, mut pv_n, mut sm_n) = (0usize, 0usize, 0usize);

            for dt in take_days {
                let bars = &by_day[dt];
                if bars.len() < 6 {
                    continue;
                }
                let tot_v: f64 = bars.iter().map(|x| x.3).sum();
                if tot_v <= 0.0 {
                    continue;
                }
                // 1. tail_sh: last 30m bar volume share
                if let Some(last_b) = bars.last() {
                    tail_s += last_b.3 / tot_v;
                    tail_n += 1;
                }
                // 2. pv_corr: intraday bar return vs volume correlation
                let rets: Vec<f64> = bars.iter().map(|x| x.2 / x.1 - 1.0).collect();
                let vols: Vec<f64> = bars.iter().map(|x| x.3).collect();
                let mr = rets.iter().sum::<f64>() / rets.len() as f64;
                let mv = vols.iter().sum::<f64>() / vols.len() as f64;
                let (mut cov, mut vr, mut vv) = (0.0, 0.0, 0.0);
                for (&r, &v) in rets.iter().zip(vols.iter()) {
                    let dr = r - mr;
                    let dv = v - mv;
                    cov += dr * dv;
                    vr += dr * dr;
                    vv += dv * dv;
                }
                if vr > 1e-12 && vv > 1e-12 {
                    pv_s += cov / (vr * vv).sqrt();
                    pv_n += 1;
                }
                // 3. sm_ratio: VWAP of top-25% |r|/sqrt(vol) smart bars / full-day VWAP
                let full_vwap = bars.iter().map(|x| x.2 * x.3).sum::<f64>() / tot_v;
                if full_vwap > 0.0 {
                    let mut ranked: Vec<(f64, f64, f64)> = bars
                        .iter()
                        .filter(|x| x.3 > 0.0)
                        .map(|x| ((x.2 / x.1 - 1.0).abs() / x.3.sqrt(), x.2, x.3))
                        .collect();
                    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
                    let mut acc_v = 0.0;
                    let mut acc_pv = 0.0;
                    let target_v = tot_v * 0.25;
                    for &(_, cl, vol) in &ranked {
                        let take = (target_v - acc_v).min(vol).max(0.0);
                        acc_pv += cl * take;
                        acc_v += take;
                        if acc_v >= target_v {
                            break;
                        }
                    }
                    if acc_v > 0.0 {
                        sm_s += (acc_pv / acc_v) / full_vwap - 1.0;
                        sm_n += 1;
                    }
                }
            }
            if tail_n >= 5 && pv_n >= 5 && sm_n >= 5 {
                Some((
                    code_c,
                    Intraday30mFeatures {
                        tail_sh: tail_s / tail_n as f64,
                        pv_corr: pv_s / pv_n as f64,
                        sm_ratio: sm_s / sm_n as f64,
                    },
                ))
            } else {
                None
            }
        }));
    }

    let mut out = HashMap::new();
    for h in handles {
        if let Ok(Some((c, f))) = h.await {
            out.insert(c, f);
        }
    }
    out
}

/// Full pure-Rust incremental sync pipeline:
/// 1. Indices + 10 ETFs 165-day daily bars (~1s)
/// 2. Eastmoney `clist` full-market cross-sectional snapshot (~3s)
/// 3. Concurrent 165-day backfill ONLY for symbols with < 130 bars in `v14-market.db`
/// 4. Bulk Eastmoney DataCenter PIT tables (financials, balance AP/AR, unlocks, forecasts, holders, buybacks, insider, orghold, margin)
/// 5. First-pass V14 ranking -> optional Sina 30m smart-money refinement on Top 80 candidates
/// 6. Save `V14MarketSnapshot` & prune bars older than 180 trading days.
pub async fn sync_and_compute_v14<F>(
    db: &V14MarketDb,
    enable_30m: bool,
    source_label: &str,
    mut on_progress: F,
) -> Result<V14MarketSnapshot, String>
where
    F: FnMut(V14SyncProgress) + Send,
{
    let client = shared_client().clone();
    let today_bj = beijing_today_dash();
    let today_naive = NaiveDate::parse_from_str(&today_bj, "%Y-%m-%d")
        .unwrap_or_else(|_| beijing_now().date_naive());

    on_progress(V14SyncProgress {
        syncing: true,
        stage: "indices_etfs".into(),
        done: 0,
        total: 6,
        message: "正在同步大盘基准与 10 只全天候 ETF 日线…".into(),
    });

    // 1. Fetch 3 benchmark indices + 10 ETFs (165 bars)
    let mut index_latest_date = String::new();
    for code in ["sh000001", "sh000300", "sh000852"] {
        let bars = fetch_daily_kline_bars(&client, code, 175).await;
        if code == "sh000001" {
            if let Some(last) = bars.last() {
                index_latest_date = last.0.clone();
            }
        }
        if !bars.is_empty() {
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                for (dt, op, cl, vol, to, tr) in &bars {
                    tx.execute(
                        "INSERT OR REPLACE INTO daily_bars (code, date, open, close, volume, turnover, turnover_rate)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![code, dt, op, cl, vol, to, tr],
                    )?;
                }
                tx.commit()
            });
        }
    }
    if index_latest_date.is_empty() {
        return Err("拉取上证指数日线失败，请检查网络连接".to_string());
    }

    let etf_codes: Vec<&str> = POOL_G10.iter().map(|x| x.0).collect();
    let cli_e = client.clone();
    let etf_results = join_bounded(etf_codes, 6, move |code| {
        let c = cli_e.clone();
        async move { (code.to_string(), fetch_daily_kline_bars(&c, code, 175).await) }
    })
    .await;
    let _ = db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        for (code, bars) in &etf_results {
            for (dt, op, cl, _, _, _) in bars {
                tx.execute(
                    "INSERT OR REPLACE INTO etf_bars (code, date, open, close) VALUES (?1, ?2, ?3, ?4)",
                    params![code, dt, op, cl],
                )?;
            }
        }
        tx.commit()
    });

    // 2. Full-market clist snapshot (~5,200 stocks in ~3s)
    on_progress(V14SyncProgress {
        syncing: true,
        stage: "clist".into(),
        done: 1,
        total: 6,
        message: "正在拉取全市场 A 股最新快照与行业分类…".into(),
    });
    let clist = fetch_all_clist_snapshot(&client).await;
    if clist.len() < 1000 {
        return Err(format!(
            "拉取全市场快照异常（仅返回 {} 只），请稍后重试",
            clist.len()
        ));
    }

    let _ = db.with_conn_mut(|conn| {
        let tx = conn.transaction()?;
        for row in &clist {
            tx.execute(
                "INSERT INTO stock_meta (code, name, industry, board) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(code) DO UPDATE SET
                   name = excluded.name,
                   board = excluded.board,
                   industry = CASE WHEN excluded.industry != '' THEN excluded.industry ELSE stock_meta.industry END",
                params![row.code, row.name, row.industry, row.board],
            )?;
            if row.close > 0.0 && row.turnover > 0.0 {
                tx.execute(
                    "INSERT OR REPLACE INTO daily_bars (code, date, open, close, volume, turnover, turnover_rate)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        row.code,
                        &index_latest_date,
                        row.open,
                        row.close,
                        row.volume,
                        row.turnover,
                        row.turnover_rate
                    ],
                )?;
            }
        }
        tx.commit()
    });

    // 3. Backfill 165-day daily bars ONLY for symbols lacking sufficient history (< 130 bars)
    let counts = db.stock_bar_counts().unwrap_or_default();
    let prev_sync_date = db.get_meta("last_bar_sync_date").ok().flatten().unwrap_or_default();
    let need_gap_days = if prev_sync_date.is_empty() {
        175
    } else {
        let d_prev = NaiveDate::parse_from_str(&prev_sync_date, "%Y-%m-%d").ok();
        let d_now = NaiveDate::parse_from_str(&index_latest_date, "%Y-%m-%d").ok();
        match (d_prev, d_now) {
            (Some(a), Some(b)) if b > a => ((b - a).num_days() as usize).min(175),
            _ => 0,
        }
    };

    let need_backfill: Vec<(String, usize)> = clist
        .iter()
        .filter_map(|r| {
            let have = counts.get(&r.code).copied().unwrap_or(0);
            if have < 130 {
                Some((r.code.clone(), 170))
            } else if need_gap_days >= 3 {
                // Missed multiple trading days while app was closed -> fetch only the short gap!
                Some((r.code.clone(), (need_gap_days + 5).min(60)))
            } else {
                None
            }
        })
        .collect();

    if !need_backfill.is_empty() {
        let total_bf = need_backfill.len();
        on_progress(V14SyncProgress {
            syncing: true,
            stage: "backfill".into(),
            done: 0,
            total: total_bf,
            message: format!("正在补齐 {} 只个股的 150 日滚动日线（首次较慢，后续仅需秒级增量）…", total_bf),
        });

        // Process in batches of 250 so we stream progress & commit incrementally
        let done_cnt = Arc::new(AtomicUsize::new(0));
        for chunk in need_backfill.chunks(250) {
            let cli_b = client.clone();
            let dc = Arc::clone(&done_cnt);
            let items: Vec<(String, usize)> = chunk.to_vec();
            let fetched = join_bounded(items, 16, move |(code, lim)| {
                let c = cli_b.clone();
                let d = Arc::clone(&dc);
                async move {
                    let bars = fetch_daily_kline_bars(&c, &code, lim).await;
                    d.fetch_add(1, Ordering::Relaxed);
                    (code, bars)
                }
            })
            .await;

            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                for (code, bars) in &fetched {
                    for (dt, op, cl, vol, to, tr) in bars {
                        tx.execute(
                            "INSERT OR REPLACE INTO daily_bars (code, date, open, close, volume, turnover, turnover_rate)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![code, dt, op, cl, vol, to, tr],
                        )?;
                    }
                }
                tx.commit()
            });

            let cur_done = done_cnt.load(Ordering::Relaxed);
            on_progress(V14SyncProgress {
                syncing: true,
                stage: "backfill".into(),
                done: cur_done,
                total: total_bf,
                message: format!("正在补齐滚动日线 {cur_done}/{total_bf}…"),
            });
        }
    }
    let _ = db.set_meta("last_bar_sync_date", &index_latest_date);

    // 4. Bulk Eastmoney DataCenter PIT Fundamentals & Events (refresh at most once per day)
    let pit_day = db.get_meta("last_pit_sync_day").ok().flatten().unwrap_or_default();
    let populated_ind_count: usize = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM stock_meta WHERE industry != ''",
                [],
                |r| r.get::<_, i64>(0),
            )
        })
        .unwrap_or(0) as usize;
    if pit_day != index_latest_date || populated_ind_count < 1000 {
        on_progress(V14SyncProgress {
            syncing: true,
            stage: "fundamentals".into(),
            done: 3,
            total: 6,
            message: "正在同步全市场财报、占款、未来30天解禁与事件排雷数据…".into(),
        });

        let quarters = recent_quarter_dates(today_naive);
        for (q_idx, qd) in quarters.iter().enumerate() {
            let fin_rows = fetch_datacenter_all_pages(
                &client,
                "RPT_LICO_FN_CPD",
                "SECUCODE,REPORTDATE,NOTICE_DATE,PUBLISHNAME,WEIGHTAVG_ROE,SJLTZ,YSTZ,BASIC_EPS,DEDUCT_BASIC_EPS,BPS,MGJYXJJE,XSMLL,ZXGXL",
                &format!("(REPORTDATE='{qd}')"),
                20,
            )
            .await;
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                for it in &fin_rows {
                    let Some((code, _)) = parse_secucode(&s_val(it.get("SECUCODE"))) else {
                        continue;
                    };
                    let ind = s_val(it.get("PUBLISHNAME"));
                    if !ind.is_empty() && q_idx == 0 {
                        let _ = tx.execute(
                            "UPDATE stock_meta SET industry = ?1 WHERE code = ?2 AND (industry = '' OR industry IS NULL)",
                            params![ind, code],
                        );
                    }
                    let rd = s_val(it.get("REPORTDATE"));
                    let nd = s_val(it.get("NOTICE_DATE"));
                    if rd.len() < 10 || nd.len() < 10 {
                        continue;
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_financials_ext
                         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                        params![
                            code,
                            &rd[..10],
                            &nd[..10],
                            f_val(it.get("WEIGHTAVG_ROE")),
                            f_val(it.get("SJLTZ")),
                            f_val(it.get("YSTZ")),
                            f_val(it.get("BASIC_EPS")),
                            f_val(it.get("DEDUCT_BASIC_EPS")),
                            f_val(it.get("BPS")),
                            f_val(it.get("MGJYXJJE")),
                            f_val(it.get("XSMLL")),
                            f_val(it.get("ZXGXL")),
                        ],
                    )?;
                }
                tx.commit()
            });

            // Balance sheet AP/AR YoY (产业链占款)
            let bal_rows = fetch_datacenter_all_pages(
                &client,
                "RPT_DMSK_FN_BALANCE",
                "SECUCODE,REPORT_DATE,NOTICE_DATE,ACCOUNTS_RECE_RATIO,ACCOUNTS_PAYABLE_RATIO",
                &format!("(REPORT_DATE='{qd}')"),
                20,
            )
            .await;
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                for it in &bal_rows {
                    let Some((code, _)) = parse_secucode(&s_val(it.get("SECUCODE"))) else {
                        continue;
                    };
                    let rd = s_val(it.get("REPORT_DATE"));
                    let nd = s_val(it.get("NOTICE_DATE"));
                    if rd.len() < 10 || nd.len() < 10 {
                        continue;
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_balance VALUES (?1,?2,?3,?4,?5)",
                        params![
                            code,
                            &rd[..10],
                            &nd[..10],
                            f_val(it.get("ACCOUNTS_RECE_RATIO")),
                            f_val(it.get("ACCOUNTS_PAYABLE_RATIO")),
                        ],
                    )?;
                }
                tx.commit()
            });
        }

        // Future 30d + past 30d restricted share unlocks (`RPT_LIFT_STAGE`)
        let d_from = (today_naive - Duration::days(35)).format("%Y-%m-%d").to_string();
        let d_to = (today_naive + Duration::days(45)).format("%Y-%m-%d").to_string();
        let unl_rows = fetch_datacenter_all_pages(
            &client,
            "RPT_LIFT_STAGE",
            "SECURITY_CODE,SECUCODE,FREE_DATE,TOTAL_RATIO",
            &format!("(FREE_DATE>='{d_from}')(FREE_DATE<='{d_to}')"),
            10,
        )
        .await;
        let _ = db.with_conn_mut(|conn| {
            let tx = conn.transaction()?;
            for it in &unl_rows {
                let code = parse_secucode(&s_val(it.get("SECUCODE")))
                    .or_else(|| norm_em_code(&s_val(it.get("SECURITY_CODE")), None));
                let Some((code, _)) = code else { continue };
                let fd = s_val(it.get("FREE_DATE"));
                if fd.len() < 10 {
                    continue;
                }
                tx.execute(
                    "INSERT OR REPLACE INTO pit_unlock VALUES (?1,?2,?3)",
                    params![code, &fd[..10], f_val(it.get("TOTAL_RATIO"))],
                )?;
            }
            tx.commit()
        });

        // Recent 90d forecasts (`RPT_PUBLIC_OP_NEWPREDICT`)
        let d90 = (today_naive - Duration::days(90)).format("%Y-%m-%d").to_string();
        let fc_rows = fetch_datacenter_all_pages(
            &client,
            "RPT_PUBLIC_OP_NEWPREDICT",
            "SECUCODE,REPORT_DATE,NOTICE_DATE,PREDICT_TYPE,PREDICT_AMT_LOWER,PREDICT_AMT_UPPER,ADD_AMP_LOWER,ADD_AMP_UPPER",
            &format!("(NOTICE_DATE>='{d90}')"),
            15,
        )
        .await;
        let _ = db.with_conn_mut(|conn| {
            let tx = conn.transaction()?;
            for it in &fc_rows {
                let Some((code, _)) = parse_secucode(&s_val(it.get("SECUCODE"))) else {
                    continue;
                };
                let rd = s_val(it.get("REPORT_DATE"));
                let nd = s_val(it.get("NOTICE_DATE"));
                if rd.len() < 10 || nd.len() < 10 {
                    continue;
                }
                tx.execute(
                    "INSERT OR REPLACE INTO pit_forecasts VALUES (?1,?2,?3,?4,?5,?6)",
                    params![
                        code,
                        &rd[..10],
                        &nd[..10],
                        s_val(it.get("PREDICT_TYPE")),
                        f_val(it.get("ADD_AMP_LOWER")),
                        f_val(it.get("ADD_AMP_UPPER")),
                    ],
                )?;
            }
            tx.commit()
        });

        // Latest holder count changes (`RPT_HOLDERNUMLATEST`, ~5.5k rows)
        let hld_rows = fetch_datacenter_all_pages(
            &client,
            "RPT_HOLDERNUMLATEST",
            "SECURITY_CODE,END_DATE,HOLDER_NUM_RATIO",
            "",
            15,
        )
        .await;
        let _ = db.with_conn_mut(|conn| {
            let tx = conn.transaction()?;
            for it in &hld_rows {
                let Some((code, _)) = norm_em_code(&s_val(it.get("SECURITY_CODE")), None) else {
                    continue;
                };
                let nd = s_val(it.get("END_DATE"));
                if nd.len() < 10 {
                    continue;
                }
                if let Some(ratio) = f_val(it.get("HOLDER_NUM_RATIO")) {
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_holders VALUES (?1,?2,?3)",
                        params![code, &nd[..10], ratio],
                    )?;
                }
            }
            tx.commit()
        });

        // Recent 160d buybacks (`RPT_SHAREBUY_DET`)
        let d160 = (today_naive - Duration::days(160)).format("%Y-%m-%d").to_string();
        let bb_rows = fetch_datacenter_all_pages(
            &client,
            "RPT_SHAREBUY_DET",
            "SCODE,DIM_TRADEDATE,REPURNUM_LOWER_RATIO,REPURNUM_UPPER_RATIO",
            &format!("(DIM_TRADEDATE>='{d160}')"),
            10,
        )
        .await;
        let _ = db.with_conn_mut(|conn| {
            let tx = conn.transaction()?;
            for it in &bb_rows {
                let Some((code, _)) = norm_em_code(&s_val(it.get("SCODE")), None) else {
                    continue;
                };
                let nd = s_val(it.get("DIM_TRADEDATE"));
                if nd.len() < 10 {
                    continue;
                }
                tx.execute(
                    "INSERT OR REPLACE INTO pit_buybacks VALUES (?1,?2,?3,?4)",
                    params![
                        code,
                        &nd[..10],
                        f_val(it.get("REPURNUM_LOWER_RATIO")),
                        f_val(it.get("REPURNUM_UPPER_RATIO")),
                    ],
                )?;
            }
            tx.commit()
        });

        // Recent 100d executive insider trades (`RPT_EXECUTIVE_HOLD_DETAILS`)
        let d100 = (today_naive - Duration::days(100)).format("%Y-%m-%d").to_string();
        let ins_rows = fetch_datacenter_all_pages(
            &client,
            "RPT_EXECUTIVE_HOLD_DETAILS",
            "SECURITY_CODE,CHANGE_DATE,CHANGE_SHARES,CHANGE_RATIO,CHANGE_AMOUNT",
            &format!("(CHANGE_DATE>='{d100}')"),
            15,
        )
        .await;
        let _ = db.with_conn_mut(|conn| {
            let tx = conn.transaction()?;
            for it in &ins_rows {
                let Some((code, _)) = norm_em_code(&s_val(it.get("SECURITY_CODE")), None) else {
                    continue;
                };
                let nd = s_val(it.get("CHANGE_DATE"));
                if nd.len() < 10 {
                    continue;
                }
                let chg_sh = f_val(it.get("CHANGE_SHARES")).unwrap_or(0.0);
                let dir: i32 = if chg_sh >= 0.0 { 1 } else { -1 };
                let ratio = f_val(it.get("CHANGE_RATIO")).unwrap_or(0.0).abs();
                let amt = f_val(it.get("CHANGE_AMOUNT")).unwrap_or(0.0).abs();
                tx.execute(
                    "INSERT OR REPLACE INTO pit_insider VALUES (?1,?2,'exec',?3,?4,?5)",
                    params![code, &nd[..10], dir, ratio, amt],
                )?;
            }
            tx.commit()
        });

        // Latest quarter institutional holding crowding (`RPT_F10_MAIN_ORGHOLD`)
        if let Some(latest_q) = quarters.first() {
            let org_rows = fetch_datacenter_all_pages(
                &client,
                "RPT_F10_MAIN_ORGHOLD",
                "SECURITY_CODE,REPORT_DATE,NOTICE_DATE,TOTAL_ORG_NUM",
                &format!("(REPORT_DATE='{latest_q}')"),
                15,
            )
            .await;
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                for it in &org_rows {
                    let Some((code, _)) = norm_em_code(&s_val(it.get("SECURITY_CODE")), None) else {
                        continue;
                    };
                    let rd = s_val(it.get("REPORT_DATE"));
                    let nd_raw = s_val(it.get("NOTICE_DATE"));
                    if rd.len() < 10 {
                        continue;
                    }
                    let nd = if nd_raw.len() >= 10 {
                        nd_raw[..10].to_string()
                    } else {
                        index_latest_date.clone()
                    };
                    let on = f_val(it.get("TOTAL_ORG_NUM")).map(|v| v as i64);
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_orghold VALUES (?1,?2,?3,?4)",
                        params![code, &rd[..10], nd, on],
                    )?;
                }
                tx.commit()
            });
        }

        // Latest margin balance (`RPTA_WEB_RZRQ_GGMX`)
        for dt_cand in [
            index_latest_date.clone(),
            (today_naive - Duration::days(28)).format("%Y-%m-%d").to_string(),
        ] {
            let mar_rows = fetch_datacenter_all_pages(
                &client,
                "RPTA_WEB_RZRQ_GGMX",
                "SCODE,DATE,RZYE,RZYEZB",
                &format!("(DATE='{dt_cand}')"),
                12,
            )
            .await;
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                for it in &mar_rows {
                    let Some((code, _)) = norm_em_code(&s_val(it.get("SCODE")), None) else {
                        continue;
                    };
                    let dt = s_val(it.get("DATE"));
                    if dt.len() < 10 {
                        continue;
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_margin VALUES (?1,?2,?3,?4)",
                        params![
                            code,
                            &dt[..10],
                            f_val(it.get("RZYE")),
                            f_val(it.get("RZYEZB")),
                        ],
                    )?;
                }
                tx.commit()
            });
        }

        let _ = db.set_meta("last_pit_sync_day", &index_latest_date);
    }

    // 5. Pass 1 V14 calculation
    on_progress(V14SyncProgress {
        syncing: true,
        stage: "compute".into(),
        done: 4,
        total: 6,
        message: "正在计算 V14 全市场截面打分、6 档温度计与 ETF 风险平价…".into(),
    });
    let pass1 = db
        .with_conn(|conn| Ok(compute_v14_snapshot(conn, None, source_label, None)))
        .map_err(|e| e.to_string())??;

    // 6. Optional Pass 2: 30m intraday smart-money refinement on Top 80 candidates (~2-3s!)
    let final_snap = if enable_30m {
        let mut shortlist_set: HashSet<String> = HashSet::new();
        for s in pass1.top_no688.iter().take(50).chain(pass1.top_all.iter().take(50)) {
            shortlist_set.insert(s.code.clone());
        }
        let shortlist: Vec<String> = shortlist_set.into_iter().collect();
        on_progress(V14SyncProgress {
            syncing: true,
            stage: "intraday_30m".into(),
            done: 5,
            total: 6,
            message: format!("正在拉取前 {} 只候选股 30 分钟线做聪明钱精排…", shortlist.len()),
        });
        let f30 = fetch_intraday_30m_features(&shortlist).await;
        if !f30.is_empty() {
            db.with_conn(|conn| Ok(compute_v14_snapshot(conn, None, source_label, Some(&f30))))
                .map_err(|e| e.to_string())??
        } else {
            pass1
        }
    } else {
        pass1
    };

    let _ = db.save_snapshot(&final_snap);
    let _ = db.prune_old_bars(185);

    on_progress(V14SyncProgress {
        syncing: false,
        stage: "done".into(),
        done: 6,
        total: 6,
        message: format!("同步完成（截至 {}）", final_snap.as_of_date),
    });

    Ok(final_snap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_tencent_daily_bars_for_index_stock_etf_and_star() {
        let idx = json!({
            "data": {
                "sh000001": {
                    "day": [
                        ["2026-12-25","3577.83","3557.74","3600.39","3555.59","386261986.00",{},"0.79","55638629.76","0.00","0.00"]
                    ]
                }
            }
        });
        let bars = parse_tencent_daily_bars("sh000001", &idx);
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].0, "2026-12-25");
        assert!((bars[0].1 - 3577.83).abs() < 1e-6);
        assert!((bars[0].2 - 3557.74).abs() < 1e-6);
        assert!((bars[0].3 - 386261986.0).abs() < 1e-3);
        assert!((bars[0].4 - 556386297600.0).abs() < 1.0);
        assert!((bars[0].5 - 0.79).abs() < 1e-6);

        // STAR 688 volume is in shares on Tencent -> converted to hands (/100) for v14_engine
        let star = json!({
            "data": {
                "sh688256": {
                    "qfqday": [
                        ["2026-12-25","880.06","854.00","894.00","844.00","7680837.00",{},"1.22","663155.74",""]
                    ]
                }
            }
        });
        let sbars = parse_tencent_daily_bars("sh688256", &star);
        assert_eq!(sbars.len(), 1);
        assert!((sbars[0].3 - 76808.37).abs() < 1e-3);
        assert!((sbars[0].4 - 6631557400.0).abs() < 1.0);
        assert!((sbars[0].5 - 1.22).abs() < 1e-6);
    }

    #[test]
    fn parses_sina_hq_node_rows_and_converts_shares_to_hands() {
        let payload = json!([
            {"symbol":"sh600519","name":"贵州茅台","trade":"1480.00","open":"1470.00","volume":2500000,"amount":3700000000.0,"turnoverratio":0.20},
            {"symbol":"sh688001","name":"华兴源创","trade":"30.67","open":"32.11","volume":4059792,"amount":126942685.0,"turnoverratio":0.86092},
            {"symbol":"bj920000","name":"安徽凤凰","trade":"8.99","open":"9.36","volume":307391,"amount":2793235.0,"turnoverratio":0.53}
        ]);
        let rows = parse_sina_hq_node_rows(&payload);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].code, "sh600519");
        assert_eq!(rows[0].board, "Main");
        assert!((rows[0].volume - 25000.0).abs() < 1e-3);
        assert_eq!(rows[1].code, "sh688001");
        assert_eq!(rows[1].board, "STAR");
        assert!((rows[1].volume - 40597.92).abs() < 1e-3);
    }

    #[test]
    fn parses_30m_bars_from_sina_and_tencent() {
        let sina = json!([
            {"day":"2026-12-25 14:30:00","open":"7.490","close":"7.550","volume":"1959804"},
            {"day":"2026-12-25 15:00:00","open":"7.540","close":"7.580","volume":"2854191"}
        ]);
        let m1 = parse_30m_bars_by_day("sz002687", &sina);
        assert_eq!(m1["2026-12-25"].len(), 2);
        assert_eq!(m1["2026-12-25"][0].0, "14:30");

        let tc = json!({
            "data": {
                "sz002687": {
                    "m30": [
                        ["202612251430","7.49","7.55","7.55","7.47","19632.00",{},"47.46"],
                        ["202612251500","7.54","7.58","7.61","7.50","28543.00",{},"69.01"]
                    ]
                }
            }
        });
        let m2 = parse_30m_bars_by_day("sz002687", &tc);
        assert_eq!(m2["2026-12-25"].len(), 2);
        assert_eq!(m2["2026-12-25"][1].0, "15:00");
        assert!((m2["2026-12-25"][1].2 - 7.58).abs() < 1e-6);
    }
}
