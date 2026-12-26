use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate, NaiveTime, Weekday};
use futures_util_compat::join_bounded;
use reqwest::Client;
use rusqlite::params;
use serde_json::Value;
use tokio::sync::Semaphore;

use crate::datasource::market_clock::beijing_now;
use crate::datasource::shared_client;

use super::v14_db::V14MarketDb;
use super::v14_engine::{compute_v14_snapshot, Intraday30mFeatures, POOL_G10};
use super::v14_types::{V14MarketSnapshot, V14SyncProgress};

const EM_DATACENTER_URL: &str = "https://datacenter-web.eastmoney.com/api/data/v1/get";
const EM_REPORT_LIST_URL: &str = "https://reportapi.eastmoney.com/report/list";
const EM_CLIST_URL: &str = "https://push2.eastmoney.com/api/qt/clist/get";
const PIT_FETCHER_VERSION: &str = "2";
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
    prev_close: Option<f64>,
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
        let prev_close = f_val(it.get("settlement")).filter(|&v| v > 0.0);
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
            prev_close,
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
        "{EM_CLIST_URL}?pz=100&po=1&np=1&fltt=2&invt=2&fid=f12&fs=m:0+t:6,m:0+t:80,m:1+t:2,m:1+t:23&fields=f12,f13,f14,f2,f17,f18,f5,f6,f8,f100"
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
            let prev_close = f_val(it.get("f18")).filter(|&v| v > 0.0);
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
                prev_close,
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

async fn fetch_datacenter_sorted_pages(
    client: &Client,
    report_name: &str,
    columns: &str,
    filter: &str,
    sort_col: Option<(&str, i32)>,
    max_pages: usize,
) -> Vec<Value> {
    let mut base = format!("{EM_DATACENTER_URL}?reportName={report_name}&columns={columns}&pageSize=500");
    if !filter.is_empty() {
        let encoded_filter = filter
            .replace('\'', "%27")
            .replace('=', "%3D")
            .replace('>', "%3E")
            .replace('<', "%3C");
        base.push_str(&format!("&filter={encoded_filter}"));
    }
    if let Some((col, dir)) = sort_col {
        base.push_str(&format!("&sortColumns={col}&sortTypes={dir}"));
    }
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

async fn fetch_datacenter_all_pages(
    client: &Client,
    report_name: &str,
    columns: &str,
    filter: &str,
    max_pages: usize,
) -> Vec<Value> {
    fetch_datacenter_sorted_pages(client, report_name, columns, filter, None, max_pages).await
}

/// Fetch recent 185 days of broker analyst reports from `reportapi.eastmoney.com/report/list`
/// (matching research `fetch_m1.py`: EPS revision + rare rating downgrade shield).
async fn fetch_analyst_reports_window(
    client: &Client,
    begin_date: &str,
    end_date: &str,
) -> Vec<(String, String, i32, Option<f64>)> {
    let base = format!(
        "{EM_REPORT_LIST_URL}?industryCode=*&pageSize=100&industry=*&rating=*&ratingChange=*&beginTime={begin_date}&endTime={end_date}&fields=&qType=0"
    );
    let parse_items = |j: &Value| -> Vec<(String, String, i32, Option<f64>)> {
        let Some(arr) = j.get("data").and_then(|v| v.as_array()) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(arr.len());
        for it in arr {
            let Some((code, _)) = norm_em_code(&s_val(it.get("stockCode")), None) else {
                continue;
            };
            let pd = s_val(it.get("publishDate"));
            if pd.len() < 10 {
                continue;
            }
            let rc = f_val(it.get("ratingChange")).map(|v| v as i32).unwrap_or(2);
            let eps_next = f_val(it.get("predictNextYearEps"));
            out.push((code, pd[..10].to_string(), rc, eps_next));
        }
        out
    };
    let Some(first) =
        get_json_retry(client, &format!("{base}&pageNo=1"), "https://data.eastmoney.com/").await
    else {
        return Vec::new();
    };
    let total_pages = first
        .get("TotalPage")
        .and_then(|v| v.as_u64())
        .unwrap_or(1)
        .min(120) as usize;
    let mut all = parse_items(&first);
    if total_pages > 1 {
        let cli = client.clone();
        let base_c = base.clone();
        let rest = join_bounded(2..=total_pages, 10, move |p| {
            let c = cli.clone();
            let u = format!("{base_c}&pageNo={p}");
            async move { get_json_retry(&c, &u, "https://data.eastmoney.com/").await }
        })
        .await;
        for j in rest.into_iter().flatten() {
            all.extend(parse_items(&j));
        }
    }
    all
}

/// Recent 5 standard financial quarter end dates (`YYYY-MM-DD`) relative to today.
/// Taking 5 quarters guarantees that EVERY month of the year includes at least one
/// filed `12-31` annual report (for `ZXGXL` dividend yield) plus 2 consecutive quarters
/// (for profit acceleration & gross margin change) even right after a quarter closes.
fn recent_quarter_dates(today: NaiveDate) -> Vec<String> {
    let y = today.year();
    let mut cands = Vec::new();
    for yr in (y - 2)..=y {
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
        .take(5)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .collect()
}

fn statutory_notice_fallback(report_date: &str) -> String {
    let yr: i32 = report_date.get(0..4).and_then(|s| s.parse().ok()).unwrap_or(2025);
    if report_date.ends_with("03-31") {
        format!("{yr}-05-01")
    } else if report_date.ends_with("06-30") {
        format!("{yr}-09-01")
    } else if report_date.ends_with("09-30") {
        format!("{yr}-11-01")
    } else {
        format!("{}-05-01", yr + 1)
    }
}

/// Parse 30m K-line bars grouped by trading day `(dt, (hhmm, open, high, low, close, volume))`
/// from either Sina `CN_MarketData.getKLineData` or Tencent `mkline?param=...,m30`.
fn parse_30m_bars_by_day(
    code: &str,
    j: &Value,
) -> HashMap<String, Vec<(String, f64, f64, f64, f64, f64)>> {
    let mut by_day: HashMap<String, Vec<(String, f64, f64, f64, f64, f64)>> = HashMap::new();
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
            let hi = f_val(b.get("high")).unwrap_or_else(|| op.max(cl));
            let lo = f_val(b.get("low")).unwrap_or_else(|| op.min(cl));
            let vol = f_val(b.get("volume")).unwrap_or(0.0);
            if cl > 0.0 && op > 0.0 {
                by_day
                    .entry(dt)
                    .or_default()
                    .push((hhmm, op, hi, lo, cl, vol));
            }
        }
        for v in by_day.values_mut() {
            v.sort_by(|a, b| a.0.cmp(&b.0));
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
            let hi = f_val(cols.get(3)).unwrap_or_else(|| op.max(cl));
            let lo = f_val(cols.get(4)).unwrap_or_else(|| op.min(cl));
            let vol = f_val(cols.get(5)).unwrap_or(0.0);
            if cl > 0.0 && op > 0.0 {
                by_day
                    .entry(dt)
                    .or_default()
                    .push((hhmm, op, hi, lo, cl, vol));
            }
        }
        for v in by_day.values_mut() {
            v.sort_by(|a, b| a.0.cmp(&b.0));
        }
    }
    by_day
}

/// Fetch 30m K-lines (Sina primary, Tencent `mkline` fallback) for Top shortlisted candidates
/// and compute Track A's 3 orthogonal smart-money features (`-tail_sh`, `-pv_corr`, `-sm_ratio`)
/// aligned with research `fetch_intraday_sina.py` (20-day pooled bars: top-20% smart VWAP & corr(r, ln(1+v))).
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
            let sina_url = format!("{SINA_30M_URL}?symbol={code_c}&scale=30&ma=no&datalen=180");
            let mut by_day = get_json_attempts(&cli, &sina_url, "https://finance.sina.com.cn/", 2)
                .await
                .map(|j| parse_30m_bars_by_day(&code_c, &j))
                .unwrap_or_default();
            if by_day.len() < 8 {
                let tc_url = format!("{TENCENT_MKLINE_URL}?param={code_c},m30,,180");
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
            let mut tail_s = 0.0;
            let mut tail_n = 0usize;
            // Pooled 20-day intraday bars: `(ret, vol, mid_price)`
            let mut win: Vec<(f64, f64, f64)> = Vec::with_capacity(180);

            for dt in take_days {
                let bars = &by_day[dt];
                if bars.len() < 4 {
                    continue;
                }
                let tot_v: f64 = bars.iter().map(|x| x.5).sum();
                if tot_v > 0.0 {
                    if let Some(last_b) = bars.last() {
                        tail_s += last_b.5 / tot_v;
                        tail_n += 1;
                    }
                }
                for &(_, op, hi, lo, cl, vol) in bars {
                    let r = cl / op - 1.0;
                    if r.is_finite() && r.abs() <= 0.25 && vol >= 0.0 {
                        let mp = (op + hi + lo + cl) * 0.25;
                        win.push((r, vol, mp));
                    }
                }
            }
            if tail_n < 5 || win.len() < 32 {
                return None;
            }
            // 1. Pooled Smart Money Factor: top 20% volume bars by |r|/sqrt(v)
            let mut scored: Vec<(f64, f64, f64)> = Vec::with_capacity(win.len());
            let (mut tot_v_all, mut tot_pv_all) = (0.0, 0.0);
            for &(r, v, mp) in &win {
                if v > 0.0 {
                    scored.push((r.abs() / v.sqrt(), v, mp));
                    tot_v_all += v;
                    tot_pv_all += v * mp;
                }
            }
            if tot_v_all <= 0.0 || scored.len() < 20 {
                return None;
            }
            let all_vwap = tot_pv_all / tot_v_all;
            scored.sort_by(|a, b| b.0.total_cmp(&a.0));
            let target_v = tot_v_all * 0.20;
            let (mut sv, mut spv) = (0.0, 0.0);
            for &(_, v, mp) in &scored {
                let take = (target_v - sv).min(v).max(0.0);
                if take <= 0.0 {
                    break;
                }
                sv += take;
                spv += take * mp;
            }
            let sm_ratio = if sv > 0.0 && all_vwap > 0.0 {
                (spv / sv) / all_vwap - 1.0
            } else {
                return None;
            };

            // 2. Pooled Intraday PV Correlation: corr(r, ln(1 + v))
            let mx = win.iter().map(|x| x.0).sum::<f64>() / win.len() as f64;
            let my = win.iter().map(|x| x.1.ln_1p()).sum::<f64>() / win.len() as f64;
            let (mut cov, mut vx, mut vy) = (0.0, 0.0, 0.0);
            for &(r, v, _) in &win {
                let dx = r - mx;
                let dy = v.ln_1p() - my;
                cov += dx * dy;
                vx += dx * dx;
                vy += dy * dy;
            }
            let pv_corr = if vx > 1e-12 && vy > 1e-12 {
                cov / (vx * vy).sqrt()
            } else {
                0.0
            };

            Some((
                code_c,
                Intraday30mFeatures {
                    tail_sh: tail_s / tail_n as f64,
                    pv_corr,
                    sm_ratio,
                },
            ))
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
    let now_bj = beijing_now();
    let today_bj = now_bj.format("%Y-%m-%d").to_string();
    let today_naive = now_bj.date_naive();
    let is_weekday = !matches!(now_bj.weekday(), Weekday::Sat | Weekday::Sun);
    let t_bj = now_bj.time();
    let is_intraday = is_weekday
        && t_bj >= NaiveTime::from_hms_opt(9, 15, 0).unwrap()
        && t_bj < NaiveTime::from_hms_opt(15, 2, 0).unwrap();

    on_progress(V14SyncProgress {
        syncing: true,
        stage: "indices_etfs".into(),
        done: 0,
        total: 6,
        message: "正在同步大盘基准与 10 只全天候 ETF 日线…".into(),
    });

    // 1. Fetch 3 benchmark indices + 10 ETFs (175 bars).
    // During weekday trading hours (09:15..15:02), drop today's incomplete partial bar
    // so daily closes, turnover, and breadth are always anchored to the latest closed day.
    let mut index_latest_date = String::new();
    let mut sh_closed_dates: Vec<String> = Vec::new();
    for code in ["sh000001", "sh000300", "sh000852"] {
        let mut bars = fetch_daily_kline_bars(&client, code, 175).await;
        if is_intraday {
            bars.retain(|b| b.0 != today_bj);
        }
        if code == "sh000001" {
            sh_closed_dates = bars.iter().map(|b| b.0.clone()).collect();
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
    let effective_as_of = index_latest_date.clone();
    let as_of_naive = NaiveDate::parse_from_str(&effective_as_of, "%Y-%m-%d").unwrap_or(today_naive);
    let prior_trading_date: Option<String> = sh_closed_dates
        .iter()
        .rev()
        .find(|d| d.as_str() < effective_as_of.as_str())
        .cloned();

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
                if is_intraday && dt == &today_bj {
                    continue;
                }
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

    // Load stored prior-day closes before writing today's clist bars so we can detect
    // ex-dividend / split adjustments (`prev_close` diverges from stored prior close).
    let stored_prior_closes: HashMap<String, f64> = if !is_intraday {
        if let Some(ref pdate) = prior_trading_date {
            db.with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT code, close FROM daily_bars WHERE date = ?1",
                )?;
                let rows = stmt.query_map([pdate], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
                })?;
                let mut out = HashMap::new();
                for r in rows.flatten() {
                    out.insert(r.0, r.1);
                }
                Ok(out)
            })
            .unwrap_or_default()
        } else {
            HashMap::new()
        }
    } else {
        HashMap::new()
    };

    let mut exdiv_codes: HashSet<String> = HashSet::new();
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
            // During intraday hours (09:15..15:02), never overwrite closed daily_bars with partial live prices.
            if !is_intraday && row.close > 0.0 && row.turnover > 0.0 {
                if let (Some(pc), Some(&db_prev)) = (row.prev_close, stored_prior_closes.get(&row.code)) {
                    if db_prev > 0.05
                        && (pc - db_prev).abs() > 0.015
                        && (pc / db_prev - 1.0).abs() > 0.004
                    {
                        exdiv_codes.insert(row.code.clone());
                    }
                }
                tx.execute(
                    "INSERT OR REPLACE INTO daily_bars (code, date, open, close, volume, turnover, turnover_rate)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        row.code,
                        &effective_as_of,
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

    // 3. Backfill 170-day QFQ daily bars for symbols lacking history (<130 bars) or ex-dividend adjusted,
    //    or short gap-fill when app was closed for multiple trading days.
    let counts = db.stock_bar_counts().unwrap_or_default();
    let prev_sync_date = db.get_meta("last_bar_sync_date").ok().flatten().unwrap_or_default();
    let need_gap_days = if prev_sync_date.is_empty() {
        175
    } else {
        let d_prev = NaiveDate::parse_from_str(&prev_sync_date, "%Y-%m-%d").ok();
        let d_now = NaiveDate::parse_from_str(&effective_as_of, "%Y-%m-%d").ok();
        match (d_prev, d_now) {
            (Some(a), Some(b)) if b > a => ((b - a).num_days() as usize).min(175),
            _ => 0,
        }
    };

    let need_backfill: Vec<(String, usize)> = clist
        .iter()
        .filter_map(|r| {
            let have = counts.get(&r.code).copied().unwrap_or(0);
            if have < 130 || exdiv_codes.contains(&r.code) {
                Some((r.code.clone(), 170))
            } else if need_gap_days >= 3 || (is_intraday && need_gap_days >= 1) {
                // Missed trading days while app was closed -> fetch short QFQ gap + overlap!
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
            message: format!("正在补齐 {} 只个股的滚动日线（首次或除权刷新稍慢，后续秒级增量）…", total_bf),
        });

        let mut gap_exdiv_refresh: HashSet<String> = HashSet::new();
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
                    (code, lim, bars)
                }
            })
            .await;

            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                for (code, lim, bars) in &fetched {
                    // For short gap-fills, detect if QFQ shifted on an overlapping prior date
                    if *lim < 170 && !prev_sync_date.is_empty() {
                        if let Some((ov_dt, _, ov_cl, _, _, _)) =
                            bars.iter().find(|b| b.0.as_str() <= prev_sync_date.as_str())
                        {
                            if let Ok(old_cl) = tx.query_row(
                                "SELECT close FROM daily_bars WHERE code = ?1 AND date = ?2",
                                params![code, ov_dt],
                                |r| r.get::<_, f64>(0),
                            ) {
                                if old_cl > 0.05
                                    && (*ov_cl - old_cl).abs() > 0.015
                                    && (*ov_cl / old_cl - 1.0).abs() > 0.004
                                {
                                    gap_exdiv_refresh.insert(code.clone());
                                }
                            }
                        }
                    }
                    for (dt, op, cl, vol, to, tr) in bars {
                        if is_intraday && dt == &today_bj {
                            continue;
                        }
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

        // If any gap-filled symbols had an ex-dividend shift during the gap, refresh their full 170-bar QFQ history
        if !gap_exdiv_refresh.is_empty() {
            let cli_ex = client.clone();
            let codes_ex: Vec<String> = gap_exdiv_refresh.into_iter().collect();
            let refreshed = join_bounded(codes_ex, 16, move |code| {
                let c = cli_ex.clone();
                async move {
                    let bars = fetch_daily_kline_bars(&c, &code, 170).await;
                    (code, bars)
                }
            })
            .await;
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                for (code, bars) in &refreshed {
                    for (dt, op, cl, vol, to, tr) in bars {
                        if is_intraday && dt == &today_bj {
                            continue;
                        }
                        tx.execute(
                            "INSERT OR REPLACE INTO daily_bars (code, date, open, close, volume, turnover, turnover_rate)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                            params![code, dt, op, cl, vol, to, tr],
                        )?;
                    }
                }
                tx.commit()
            });
        }
    }
    let _ = db.set_meta("last_bar_sync_date", &effective_as_of);

    // 4. Bulk Eastmoney DataCenter PIT Fundamentals & Events (refresh at most once per trading day,
    //    or immediately when PIT_FETCHER_VERSION bumps so buggy historical tables get cleanly rebuilt)
    let pit_day = db.get_meta("last_pit_sync_day").ok().flatten().unwrap_or_default();
    let pit_ver = db.get_meta("pit_fetcher_version").ok().flatten().unwrap_or_default();
    let populated_ind_count: usize = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM stock_meta WHERE industry != ''",
                [],
                |r| r.get::<_, i64>(0),
            )
        })
        .unwrap_or(0) as usize;
    if pit_day != effective_as_of || pit_ver != PIT_FETCHER_VERSION || populated_ind_count < 1000 {
        on_progress(V14SyncProgress {
            syncing: true,
            stage: "fundamentals".into(),
            done: 3,
            total: 6,
            message: "正在同步全市场 5 季财报、占款、研报、融资与事件排雷数据…".into(),
        });

        // 4.1 Financials + Balance sheet across recent 5 quarters (guarantees a 12-31 annual report for dividend yield)
        let quarters = recent_quarter_dates(as_of_naive);
        for qd in &quarters {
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
                    if !ind.is_empty() {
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

        // 4.2 Future 45d + past 35d restricted share unlocks (`RPT_LIFT_STAGE`)
        let d_from = (as_of_naive - Duration::days(35)).format("%Y-%m-%d").to_string();
        let d_to = (as_of_naive + Duration::days(45)).format("%Y-%m-%d").to_string();
        let unl_rows = fetch_datacenter_all_pages(
            &client,
            "RPT_LIFT_STAGE",
            "SECURITY_CODE,SECUCODE,FREE_DATE,TOTAL_RATIO",
            &format!("(FREE_DATE>='{d_from}')(FREE_DATE<='{d_to}')"),
            10,
        )
        .await;
        if !unl_rows.is_empty() {
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "DELETE FROM pit_unlock WHERE free_date >= ?1 AND free_date <= ?2",
                    params![&d_from, &d_to],
                )?;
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
        }

        // 4.3 Recent 95d forecasts (`RPT_PUBLIC_OP_NEWPREDICT`), filtered strictly to
        //     `PREDICT_FINANCE_CODE in ("004", "005")` (preferring "004" 归母净利润 over "005" 扣非净利润)
        let d95 = (as_of_naive - Duration::days(95)).format("%Y-%m-%d").to_string();
        let fc_rows = fetch_datacenter_sorted_pages(
            &client,
            "RPT_PUBLIC_OP_NEWPREDICT",
            "SECUCODE,REPORT_DATE,NOTICE_DATE,PREDICT_FINANCE_CODE,PREDICT_TYPE,ADD_AMP_LOWER,ADD_AMP_UPPER",
            &format!("(NOTICE_DATE>='{d95}')"),
            Some(("NOTICE_DATE", -1)),
            25,
        )
        .await;
        let mut fc_dedup: HashMap<(String, String, String), (u8, String, Option<f64>, Option<f64>)> =
            HashMap::new();
        for it in &fc_rows {
            let fin_code = s_val(it.get("PREDICT_FINANCE_CODE"));
            let prio = match fin_code.as_str() {
                "004" => 2u8,
                "005" => 1u8,
                _ => continue,
            };
            let Some((code, _)) = parse_secucode(&s_val(it.get("SECUCODE"))) else {
                continue;
            };
            let rd = s_val(it.get("REPORT_DATE"));
            let nd = s_val(it.get("NOTICE_DATE"));
            if rd.len() < 10 || nd.len() < 10 {
                continue;
            }
            let key = (code, rd[..10].to_string(), nd[..10].to_string());
            let entry = (
                prio,
                s_val(it.get("PREDICT_TYPE")),
                f_val(it.get("ADD_AMP_LOWER")),
                f_val(it.get("ADD_AMP_UPPER")),
            );
            fc_dedup
                .entry(key)
                .and_modify(|cur| {
                    if prio >= cur.0 {
                        *cur = entry.clone();
                    }
                })
                .or_insert(entry);
        }
        if !fc_dedup.is_empty() {
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                tx.execute("DELETE FROM pit_forecasts WHERE notice_date >= ?1", params![&d95])?;
                for ((code, rd, nd), (_, pt, al, ah)) in &fc_dedup {
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_forecasts VALUES (?1,?2,?3,?4,?5,?6)",
                        params![code, rd, nd, pt, al, ah],
                    )?;
                }
                tx.commit()
            });
        }

        // 4.4 Recent 65d holder count notices (`RPT_HOLDERNUM_DET` strictly by `HOLD_NOTICE_DATE`)
        let d65 = (as_of_naive - Duration::days(65)).format("%Y-%m-%d").to_string();
        let hld_rows = fetch_datacenter_sorted_pages(
            &client,
            "RPT_HOLDERNUM_DET",
            "SECUCODE,SECURITY_CODE,END_DATE,HOLD_NOTICE_DATE,HOLDER_NUM_RATIO",
            &format!("(HOLD_NOTICE_DATE>='{d65}')"),
            Some(("HOLD_NOTICE_DATE", -1)),
            30,
        )
        .await;
        if !hld_rows.is_empty() {
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                // Purge legacy END_DATE-keyed rows from older fetcher versions
                tx.execute("DELETE FROM pit_holders", [])?;
                for it in &hld_rows {
                    let code = parse_secucode(&s_val(it.get("SECUCODE")))
                        .or_else(|| norm_em_code(&s_val(it.get("SECURITY_CODE")), None));
                    let Some((code, _)) = code else { continue };
                    let nd = s_val(it.get("HOLD_NOTICE_DATE"));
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
        }

        // 4.5 Recent 165d share buybacks (`RPTA_WEB_GETHGLIST_NEW`, matching research `fetch_track12.py`)
        let d165 = (as_of_naive - Duration::days(165)).format("%Y-%m-%d").to_string();
        let bb_rows = fetch_datacenter_sorted_pages(
            &client,
            "RPTA_WEB_GETHGLIST_NEW",
            "SECUCODE,DIM_SCODE,NOTICEDATE,DIM_DATE,ZSZXX,ZSZSX",
            "",
            Some(("DIM_DATE", -1)),
            8,
        )
        .await;
        if !bb_rows.is_empty() {
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                tx.execute("DELETE FROM pit_buybacks", [])?;
                for it in &bb_rows {
                    let code = parse_secucode(&s_val(it.get("SECUCODE")))
                        .or_else(|| norm_em_code(&s_val(it.get("DIM_SCODE")), None));
                    let Some((code, _)) = code else { continue };
                    let nd_raw = s_val(it.get("NOTICEDATE"));
                    let dd_raw = s_val(it.get("DIM_DATE"));
                    let nd = if nd_raw.len() >= 10 {
                        &nd_raw[..10]
                    } else if dd_raw.len() >= 10 {
                        &dd_raw[..10]
                    } else {
                        continue;
                    };
                    if nd < d165.as_str() {
                        continue;
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_buybacks VALUES (?1,?2,?3,?4)",
                        params![
                            code,
                            nd,
                            f_val(it.get("ZSZXX")),
                            f_val(it.get("ZSZSX")),
                        ],
                    )?;
                }
                tx.commit()
            });
        }

        // 4.6 Recent 105d insider trades: BOTH major shareholders (`RPT_SHARE_HOLDER_INCREASE`)
        //     AND open-market executive trades (`RPT_EXECUTIVE_HOLD_DETAILS` filtered to 竞价/二级市场 + 3d lag)
        let d105 = (as_of_naive - Duration::days(105)).format("%Y-%m-%d").to_string();
        let d108 = (as_of_naive - Duration::days(108)).format("%Y-%m-%d").to_string();
        let major_rows = fetch_datacenter_sorted_pages(
            &client,
            "RPT_SHARE_HOLDER_INCREASE",
            "SECURITY_CODE,NOTICE_DATE,DIRECTION,CHANGE_RATE,CHANGE_NUM,CLOSE_PRICE",
            &format!("(NOTICE_DATE>='{d105}')"),
            Some(("NOTICE_DATE", -1)),
            15,
        )
        .await;
        let exec_rows = fetch_datacenter_sorted_pages(
            &client,
            "RPT_EXECUTIVE_HOLD_DETAILS",
            "DERIVE_SECURITY_CODE,SECURITY_CODE,CHANGE_DATE,CHANGE_SHARES,CHANGE_RATIO,CHANGE_AMOUNT,CHANGE_REASON",
            &format!("(CHANGE_DATE>='{d108}')"),
            Some(("CHANGE_DATE", -1)),
            15,
        )
        .await;
        if !major_rows.is_empty() || !exec_rows.is_empty() {
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                tx.execute("DELETE FROM pit_insider", [])?;
                for it in &major_rows {
                    let Some((code, _)) = norm_em_code(&s_val(it.get("SECURITY_CODE")), None) else {
                        continue;
                    };
                    let nd = s_val(it.get("NOTICE_DATE"));
                    if nd.len() < 10 {
                        continue;
                    }
                    let dir_str = s_val(it.get("DIRECTION"));
                    let dir: i32 = if dir_str == "增持" {
                        1
                    } else if dir_str == "减持" {
                        -1
                    } else {
                        continue;
                    };
                    let ratio = f_val(it.get("CHANGE_RATE")).unwrap_or(0.0).abs();
                    let cn = f_val(it.get("CHANGE_NUM")).unwrap_or(0.0);
                    let px = f_val(it.get("CLOSE_PRICE")).unwrap_or(0.0);
                    let amt = (cn * 10_000.0 * px).abs();
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_insider VALUES (?1,?2,'major',?3,?4,?5)",
                        params![code, &nd[..10], dir, ratio, amt],
                    )?;
                }
                for it in &exec_rows {
                    let rsn = s_val(it.get("CHANGE_REASON"));
                    if !rsn.contains("竞价") && !rsn.contains("二级市场") {
                        continue;
                    }
                    let code = parse_secucode(&s_val(it.get("DERIVE_SECURITY_CODE")))
                        .or_else(|| norm_em_code(&s_val(it.get("SECURITY_CODE")), None));
                    let Some((code, _)) = code else { continue };
                    let cd_str = s_val(it.get("CHANGE_DATE"));
                    if cd_str.len() < 10 {
                        continue;
                    }
                    let Ok(cd_naive) = NaiveDate::parse_from_str(&cd_str[..10], "%Y-%m-%d") else {
                        continue;
                    };
                    // +3 calendar days conservative disclosure lag (matches research `fetch_track12.py`)
                    let nd = (cd_naive + Duration::days(3)).format("%Y-%m-%d").to_string();
                    let chg_sh = f_val(it.get("CHANGE_SHARES")).unwrap_or(0.0);
                    if chg_sh == 0.0 {
                        continue;
                    }
                    let dir: i32 = if chg_sh > 0.0 { 1 } else { -1 };
                    let ratio = f_val(it.get("CHANGE_RATIO")).unwrap_or(0.0).abs();
                    let amt = f_val(it.get("CHANGE_AMOUNT")).unwrap_or(0.0).abs();
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_insider VALUES (?1,?2,'exec',?3,?4,?5)",
                        params![code, nd, dir, ratio, amt],
                    )?;
                }
                tx.commit()
            });
        }

        // 4.7 Recent 185d broker analyst reports (`reportapi.eastmoney.com/report/list`)
        let d185 = (as_of_naive - Duration::days(185)).format("%Y-%m-%d").to_string();
        let ar_rows = fetch_analyst_reports_window(&client, &d185, &effective_as_of).await;
        if !ar_rows.is_empty() {
            let _ = db.with_conn_mut(|conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "DELETE FROM pit_analyst_reports WHERE publish_date >= ?1",
                    params![&d185],
                )?;
                for (code, pd, rc, eps_next) in &ar_rows {
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_analyst_reports VALUES (?1,?2,?3,?4)",
                        params![code, pd, rc, eps_next],
                    )?;
                }
                tx.commit()
            });
        }

        // 4.8 Institutional holding crowding (`RPT_F10_MAIN_ORGHOLD`) across latest 3 quarters
        //     so early Jan/Apr/Jul/Oct still has the prior filed quarter available.
        for qd in quarters.iter().take(3) {
            let org_rows = fetch_datacenter_all_pages(
                &client,
                "RPT_F10_MAIN_ORGHOLD",
                "SECURITY_CODE,REPORT_DATE,NOTICE_DATE,TOTAL_ORG_NUM",
                &format!("(REPORT_DATE='{qd}')"),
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
                    if rd.len() < 10 {
                        continue;
                    }
                    let rd10 = &rd[..10];
                    let nd_raw = s_val(it.get("NOTICE_DATE"));
                    let nd = if nd_raw.len() >= 10 {
                        nd_raw[..10].to_string()
                    } else {
                        statutory_notice_fallback(rd10)
                    };
                    let on = f_val(it.get("TOTAL_ORG_NUM")).map(|v| v as i64);
                    tx.execute(
                        "INSERT OR REPLACE INTO pit_orghold VALUES (?1,?2,?3,?4)",
                        params![code, rd10, nd, on],
                    )?;
                }
                tx.commit()
            });
        }

        // 4.9 Margin balance (`RPTA_WEB_RZRQ_GGMX`) on real `sh000001` trading dates:
        //     T-1 (fallback T-2 if T-1 not yet published) AND baseline ~20-35 calendar days prior.
        let prev_trading_dates: Vec<String> = sh_closed_dates
            .iter()
            .filter(|d| d.as_str() < effective_as_of.as_str())
            .cloned()
            .collect();
        let mut cur_margin_date: Option<String> = None;
        for cand_dt in prev_trading_dates.iter().rev().take(3) {
            let existing_cnt: i64 = db
                .with_conn(|conn| {
                    conn.query_row(
                        "SELECT COUNT(*) FROM pit_margin WHERE trade_date = ?1",
                        params![cand_dt],
                        |r| r.get(0),
                    )
                })
                .unwrap_or(0);
            if existing_cnt >= 2500 {
                cur_margin_date = Some(cand_dt.clone());
                break;
            }
            let mar_rows = fetch_datacenter_all_pages(
                &client,
                "RPTA_WEB_RZRQ_GGMX",
                "SCODE,DATE,RZYE,RZYEZB",
                &format!("(DATE='{cand_dt}')"),
                15,
            )
            .await;
            if mar_rows.len() >= 1500 {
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
                cur_margin_date = Some(cand_dt.clone());
                break;
            }
        }
        if let Some(ref cur_md) = cur_margin_date {
            if let Ok(cur_md_naive) = NaiveDate::parse_from_str(cur_md, "%Y-%m-%d") {
                let target_base_max = (cur_md_naive - Duration::days(20))
                    .format("%Y-%m-%d")
                    .to_string();
                let target_base_min = (cur_md_naive - Duration::days(42))
                    .format("%Y-%m-%d")
                    .to_string();
                if let Some(base_dt) = prev_trading_dates
                    .iter()
                    .rev()
                    .find(|d| d.as_str() <= target_base_max.as_str() && d.as_str() >= target_base_min.as_str())
                {
                    let existing_base: i64 = db
                        .with_conn(|conn| {
                            conn.query_row(
                                "SELECT COUNT(*) FROM pit_margin WHERE trade_date = ?1",
                                params![base_dt],
                                |r| r.get(0),
                            )
                        })
                        .unwrap_or(0);
                    if existing_base < 2500 {
                        let mar_rows = fetch_datacenter_all_pages(
                            &client,
                            "RPTA_WEB_RZRQ_GGMX",
                            "SCODE,DATE,RZYE,RZYEZB",
                            &format!("(DATE='{base_dt}')"),
                            15,
                        )
                        .await;
                        if !mar_rows.is_empty() {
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
                    }
                }
            }
        }

        let _ = db.set_meta("last_pit_sync_day", &effective_as_of);
        let _ = db.set_meta("pit_fetcher_version", PIT_FETCHER_VERSION);
    }

    // 5. Pass 1 V14 calculation anchored to `effective_as_of`
    on_progress(V14SyncProgress {
        syncing: true,
        stage: "compute".into(),
        done: 4,
        total: 6,
        message: "正在计算 V14 全市场截面打分、6 档温度计与 ETF 风险平价…".into(),
    });
    let pass1 = db
        .with_conn(|conn| {
            Ok(compute_v14_snapshot(
                conn,
                Some(effective_as_of.as_str()),
                source_label,
                None,
            ))
        })
        .map_err(|e| e.to_string())??;

    // 6. Optional Pass 2: 30m intraday smart-money refinement on Top 80 candidates (both pools)
    let final_snap = if enable_30m {
        let mut shortlist_set: HashSet<String> = HashSet::new();
        for s in pass1.top_no688.iter().take(80).chain(pass1.top_all.iter().take(80)) {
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
            db.with_conn(|conn| {
                Ok(compute_v14_snapshot(
                    conn,
                    Some(effective_as_of.as_str()),
                    source_label,
                    Some(&f30),
                ))
            })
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
            {"symbol":"sh600519","name":"贵州茅台","trade":"1480.00","open":"1470.00","settlement":"1468.50","volume":2500000,"amount":3700000000.0,"turnoverratio":0.20},
            {"symbol":"sh688001","name":"华兴源创","trade":"30.67","open":"32.11","settlement":"31.90","volume":4059792,"amount":126942685.0,"turnoverratio":0.86092},
            {"symbol":"bj920000","name":"安徽凤凰","trade":"8.99","open":"9.36","volume":307391,"amount":2793235.0,"turnoverratio":0.53}
        ]);
        let rows = parse_sina_hq_node_rows(&payload);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].code, "sh600519");
        assert_eq!(rows[0].board, "Main");
        assert!((rows[0].volume - 25000.0).abs() < 1e-3);
        assert!((rows[0].prev_close.unwrap() - 1468.50).abs() < 1e-6);
        assert_eq!(rows[1].code, "sh688001");
        assert_eq!(rows[1].board, "STAR");
        assert!((rows[1].volume - 40597.92).abs() < 1e-3);
        assert!((rows[1].prev_close.unwrap() - 31.90).abs() < 1e-6);
    }

    #[test]
    fn parses_30m_bars_from_sina_and_tencent() {
        let sina = json!([
            {"day":"2026-12-25 14:30:00","open":"7.490","high":"7.560","low":"7.480","close":"7.550","volume":"1959804"},
            {"day":"2026-12-25 15:00:00","open":"7.540","high":"7.600","low":"7.510","close":"7.580","volume":"2854191"}
        ]);
        let m1 = parse_30m_bars_by_day("sz002687", &sina);
        assert_eq!(m1["2026-12-25"].len(), 2);
        assert_eq!(m1["2026-12-25"][0].0, "14:30");
        assert!((m1["2026-12-25"][1].4 - 7.58).abs() < 1e-6);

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
        assert!((m2["2026-12-25"][1].4 - 7.58).abs() < 1e-6);
        assert!((m2["2026-12-25"][1].2 - 7.61).abs() < 1e-6);
        assert!((m2["2026-12-25"][1].3 - 7.50).abs() < 1e-6);
    }

    #[test]
    fn recent_quarter_dates_always_includes_annual_report() {
        for month in 1..=12 {
            let dt = NaiveDate::from_ymd_opt(2026, month, 15).unwrap();
            let qs = recent_quarter_dates(dt);
            assert_eq!(qs.len(), 5);
            assert!(
                qs.iter().any(|q| q.ends_with("12-31")),
                "month {month} missing 12-31 in {qs:?}"
            );
        }
        assert_eq!(statutory_notice_fallback("2025-12-31"), "2026-05-01");
        assert_eq!(statutory_notice_fallback("2026-09-30"), "2026-11-01");
    }

    #[tokio::test]
    #[ignore = "手动端到端同步实盘 v14-market.db 并核对 PIT 覆盖率与黄金基准对齐"]
    async fn live_sync_local_v14_db_alignment() {
        let appdata = std::env::var("APPDATA").expect("APPDATA env");
        let db_path = std::path::PathBuf::from(appdata)
            .join("quant-desktop")
            .join("v14-market.db");
        let db = V14MarketDb::open(&db_path).expect("open v14-market.db");
        let snap = sync_and_compute_v14(&db, true, "local", |p| {
            eprintln!("[sync] {} {}/{}: {}", p.stage, p.done, p.total, p.message);
        })
        .await
        .expect("live sync_and_compute_v14");

        // Compute pass-1 (without 30m) on same date for direct comparison against research golden_latest
        let pass1 = db
            .with_conn(|conn| {
                Ok(compute_v14_snapshot(
                    conn,
                    Some(snap.as_of_date.as_str()),
                    "local-p1",
                    None,
                ))
            })
            .unwrap()
            .unwrap();

        let _ = db.with_conn(|conn| {
            let cnt = |sql: &str| -> i64 {
                conn.query_row(sql, [], |r| r.get(0)).unwrap_or(-1)
            };
            eprintln!("=== LIVE DB PIT AUDIT ({}) ===", snap.as_of_date);
            eprintln!("pit_financials_ext total={} div_1231={}",
                cnt("SELECT COUNT(*) FROM pit_financials_ext"),
                cnt("SELECT COUNT(*) FROM pit_financials_ext WHERE report_date LIKE '%12-31' AND div_yield IS NOT NULL"));
            eprintln!("pit_balance={} pit_unlock={} pit_forecasts={}",
                cnt("SELECT COUNT(*) FROM pit_balance"),
                cnt("SELECT COUNT(*) FROM pit_unlock"),
                cnt("SELECT COUNT(*) FROM pit_forecasts"));
            eprintln!("pit_holders={} pit_buybacks={} pit_analyst_reports={}",
                cnt("SELECT COUNT(*) FROM pit_holders"),
                cnt("SELECT COUNT(*) FROM pit_buybacks"),
                cnt("SELECT COUNT(*) FROM pit_analyst_reports"));
            eprintln!("pit_insider major={} exec={} pit_orghold={}",
                cnt("SELECT COUNT(*) FROM pit_insider WHERE src='major'"),
                cnt("SELECT COUNT(*) FROM pit_insider WHERE src='exec'"),
                cnt("SELECT COUNT(*) FROM pit_orghold"));
            let mut stmt = conn.prepare("SELECT trade_date, COUNT(*) FROM pit_margin GROUP BY trade_date ORDER BY trade_date DESC LIMIT 5")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            let mar_dates: Vec<_> = rows.flatten().collect();
            eprintln!("pit_margin dates={:?}", mar_dates);
            Ok(())
        });

        eprintln!("=== THERMO: score={} regime={} eq={}% sc_ok={} index_closes={:?} ===",
            snap.thermometer.score, snap.thermometer.regime_label, snap.thermometer.target_equity_pct,
            snap.thermometer.small_cap_ok, snap.index_closes);
        eprintln!("=== PASS1 (no 30m) TOP 10 no688 ===");
        for c in pass1.top_no688.iter().take(10) {
            eprintln!("  #{:2} {} {} score={:.2} ind={} tags={:?}", c.rank, c.code, c.name, c.score, c.industry, c.tags);
        }
        eprintln!("=== PASS2 (with 30m) TOP 10 no688 ===");
        for c in snap.top_no688.iter().take(10) {
            eprintln!("  #{:2} {} {} score={:.2} 30m={:?} tags={:?}", c.rank, c.code, c.name, c.score, c.factors.intraday_30m_boost, c.tags);
        }
    }
}
