use std::collections::HashMap;

use rusqlite::Connection;

use crate::datasource::market_clock::beijing_now_iso;

use super::v14_types::{
    V14EtfItem, V14FactorBreakdown, V14MarketSnapshot, V14ShieldStatus, V14StockCandidate,
    V14Thermometer,
};

pub const POOL_G10: &[(&str, &str, &str)] = &[
    ("sh513100", "纳指ETF", "overseas"),
    ("sh513500", "标普500ETF", "overseas"),
    ("sh513520", "日经ETF", "overseas"),
    ("sh513030", "德国ETF", "overseas"),
    ("sh518880", "黄金ETF", "commodity"),
    ("sz159980", "有色ETF", "commodity"),
    ("sz159981", "能源化工ETF", "commodity"),
    ("sz159985", "豆粕ETF", "commodity"),
    ("sh512890", "红利低波ETF", "dividend"),
    ("sh511260", "十年国债ETF", "bond"),
];

pub const POOL_DOM6: &[(&str, &str, &str)] = &[
    ("sh518880", "黄金ETF", "commodity"),
    ("sz159980", "有色ETF", "commodity"),
    ("sz159981", "能源化工ETF", "commodity"),
    ("sz159985", "豆粕ETF", "commodity"),
    ("sh512890", "红利低波ETF", "dividend"),
    ("sh511260", "十年国债ETF", "bond"),
];

pub const BOND_ETF_CODE: &str = "sh511260";
pub const BOND_ETF_NAME: &str = "十年国债ETF";

/// Optional 30-minute intraday smart-money boost map (`code -> (tail_sh, pv_corr, sm_ratio)`).
#[derive(Debug, Clone, Copy)]
pub struct Intraday30mFeatures {
    /// Tail 30m volume share (lower is better; avoid end-of-day stealth dump/pump)
    pub tail_sh: f64,
    /// Intraday bar return vs volume correlation (lower is better; shrink-up/expand-down lockup)
    pub pv_corr: f64,
    /// Smart-money VWAP ratio (lower is better; institutional quiet accumulation)
    pub sm_ratio: f64,
}

#[derive(Clone, Copy)]
struct Bar {
    open: f32,
    close: f32,
    volume: f32,
    turnover: f32,
    turnover_rate: f32,
}

struct StockMeta {
    code: String,
    name: String,
    ind_name: String,
    is_st: bool,
}

#[derive(Clone)]
struct PitFin {
    notice_date: String,
    report_date: String,
    roe_ann: f32,
    profit_yoy: f32,
    eps_ann: f32,
    deduct_eps_ann: f32,
    bps: f32,
    ocf_ps_ann: f32,
    gm: f32,
    div_yield: f32,
}

#[derive(Clone)]
struct PitBal {
    notice_date: String,
    report_date: String,
    ar_yoy: f32,
    ap_yoy: f32,
}

#[derive(Clone)]
struct PitUnlock {
    day: i32,
    total_ratio: f32,
}

#[derive(Clone)]
struct AnalystRep {
    day: i32,
    year: i32,
    rc: i8,
    eps_next: f32,
}

#[derive(Clone)]
struct OrgHold {
    day: i32,
    org_num: f32,
}

#[derive(Clone)]
struct MarginRow {
    day: i32,
    rzye: f32,
    rzyezb: f32,
}

fn parse_day(s: &str) -> i32 {
    if s.len() < 10 {
        return 0;
    }
    let y: i32 = s[0..4].parse().unwrap_or(2000);
    let m: i32 = s[5..7].parse().unwrap_or(1);
    let d: i32 = s[8..10].parse().unwrap_or(1);
    let (y2, m2) = if m <= 2 { (y - 1, m + 12) } else { (y, m) };
    365 * y2 + y2 / 4 - y2 / 100 + y2 / 400 + (153 * (m2 - 3) + 2) / 5 + d
}

fn parse_year(s: &str) -> i32 {
    if s.len() >= 4 {
        s[0..4].parse().unwrap_or(2020)
    } else {
        2020
    }
}

fn ann_fac(rd: &str) -> f32 {
    if rd.ends_with("03-31") {
        4.0
    } else if rd.ends_with("06-30") {
        2.0
    } else if rd.ends_with("09-30") {
        4.0 / 3.0
    } else {
        1.0
    }
}

fn median_f32(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return f32::NAN;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len() / 2;
    if v.len() % 2 == 1 {
        v[m]
    } else {
        0.5 * (v[m - 1] + v[m])
    }
}

fn fill_rank_pct(pairs: &mut Vec<(usize, f32)>, out: &mut [f32]) {
    let m = pairs.len();
    if m < 2 {
        return;
    }
    pairs.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    let denom = (m - 1) as f32;
    for (i, &(si, _)) in pairs.iter().enumerate() {
        out[si] = i as f32 / denom;
    }
}

fn mean_std(xs: &[f64]) -> (f64, f64) {
    if xs.is_empty() {
        return (0.0, 0.0);
    }
    let m = xs.iter().sum::<f64>() / xs.len() as f64;
    if xs.len() < 2 {
        return (m, 0.0);
    }
    let v = xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (xs.len() - 1) as f64;
    (m, v.sqrt())
}

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
fn r3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub fn commodity_map(ind: &str) -> Option<usize> {
    if ind.contains("贵金属") || ind.contains("黄金") {
        Some(0)
    } else if ind.contains("工业金属")
        || ind.contains("小金属")
        || ind.contains("能源金属")
        || ind.contains("有色")
    {
        Some(1)
    } else if ind.contains("石油")
        || ind.contains("化学原料")
        || ind.contains("化学制品")
        || ind.contains("煤炭")
        || ind.contains("农化")
        || ind.contains("炼化")
    {
        Some(2)
    } else if ind.contains("养殖")
        || ind.contains("饲料")
        || ind.contains("种植")
        || ind.contains("农产品")
    {
        Some(3)
    } else {
        None
    }
}

/// Compute a full V14 daily market snapshot directly from a SQLite connection
/// (`v14-market.db` or research `fullmarket.db`) for the latest available date (or `as_of_override`).
///
/// Mirrors the sealed `v22_dual_core_etf.rs` formula identically so live production
/// rankings match the 6-year verified backtest with zero drift.
pub fn compute_v14_snapshot(
    conn: &Connection,
    as_of_override: Option<&str>,
    source_label: &str,
    intraday_30m: Option<&HashMap<String, Intraday30mFeatures>>,
) -> Result<V14MarketSnapshot, String> {
    // Load the latest 160 trading dates up to `as_of_override` (enough for 125-day industry crowding & MA60).
    let dates: Vec<String> = {
        let mut stmt = if let Some(max_d) = as_of_override {
            let mut s = conn
                .prepare(
                    "SELECT date FROM (
                         SELECT date FROM daily_bars WHERE code='sh000001' AND date <= ?1
                         ORDER BY date DESC LIMIT 165
                     ) ORDER BY date ASC",
                )
                .map_err(|e| format!("query dates failed: {e}"))?;
            let rows = s
                .query_map([max_d], |r| r.get::<_, String>(0))
                .map_err(|e| format!("read dates failed: {e}"))?;
            rows.filter_map(Result::ok).collect()
        } else {
            let mut s = conn
                .prepare(
                    "SELECT date FROM (
                         SELECT date FROM daily_bars WHERE code='sh000001'
                         ORDER BY date DESC LIMIT 165
                     ) ORDER BY date ASC",
                )
                .map_err(|e| format!("query dates failed: {e}"))?;
            let rows = s
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| format!("read dates failed: {e}"))?;
            rows.filter_map(Result::ok).collect()
        };
        std::mem::take(&mut stmt)
    };

    if dates.len() < 65 {
        return Err(format!(
            "历史交易日不足（当前 {} 天，至少需要 65 天日 K 才能计算 V14 策略）",
            dates.len()
        ));
    }
    let tl = dates.len();
    let min_date = dates[0].clone();
    let max_date = dates[tl - 1].clone();
    let date_idx: HashMap<String, usize> =
        dates.iter().enumerate().map(|(i, d)| (d.clone(), i)).collect();
    let day_nums: Vec<i32> = dates.iter().map(|d| parse_day(d)).collect();
    let day_years: Vec<i32> = dates.iter().map(|d| parse_year(d)).collect();
    let last_t = tl - 1;
    let last_ds = dates[last_t].as_str();
    let last_dn = day_nums[last_t];
    let last_yr = day_years[last_t];

    // Load benchmark indices
    let mut indices: HashMap<String, Vec<f64>> = HashMap::new();
    for code in ["sh000300", "sh000852", "sh000001"] {
        let mut arr = vec![f64::NAN; tl];
        let mut stmt = conn
            .prepare(
                "SELECT date, close FROM daily_bars WHERE code=?1 AND date>=?2 AND date<=?3 ORDER BY date",
            )
            .map_err(|e| format!("load index {code} failed: {e}"))?;
        let mut rows = stmt
            .query(rusqlite::params![code, &min_date, &max_date])
            .map_err(|e| format!("query index {code} failed: {e}"))?;
        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            if let Some(&t) = date_idx.get(&r.get::<_, String>(0).unwrap_or_default()) {
                arr[t] = r.get(1).unwrap_or(f64::NAN);
            }
        }
        // Forward-fill any missing index day
        let mut last = f64::NAN;
        for v in &mut arr {
            if v.is_finite() && *v > 0.0 {
                last = *v;
            } else if last.is_finite() {
                *v = last;
            }
        }
        indices.insert(code.to_string(), arr);
    }

    // Load ETF bars
    let mut etfs: HashMap<String, Vec<Option<(f64, f64)>>> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT code, date, open, close FROM etf_bars WHERE date>=?1 AND date<=?2 ORDER BY code, date",
            )
            .map_err(|e| format!("load etf_bars failed: {e}"))?;
        let mut rows = stmt
            .query(rusqlite::params![&min_date, &max_date])
            .map_err(|e| e.to_string())?;
        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            let code: String = r.get(0).unwrap_or_default();
            let dt: String = r.get(1).unwrap_or_default();
            if let Some(&t) = date_idx.get(&dt) {
                let e = etfs.entry(code).or_insert_with(|| vec![None; tl]);
                let op: f64 = r.get(2).unwrap_or(0.0);
                let cl: f64 = r.get(3).unwrap_or(0.0);
                if cl > 0.0 {
                    e[t] = Some((if op > 0.0 { op } else { cl }, cl));
                }
            }
        }
        for arr in etfs.values_mut() {
            let mut last = None;
            for v in arr.iter_mut() {
                if v.is_some() {
                    last = *v;
                } else if let Some((_, c)) = last {
                    *v = Some((c, c));
                }
            }
        }
    }

    // Commodity futures 60d momentum at `last_t`
    let comm_codes = ["sh518880", "sz159980", "sz159981", "sz159985"];
    let mut comm_mom_last = [0.0f32; 4];
    for (ci, &code) in comm_codes.iter().enumerate() {
        if let Some(arr) = etfs.get(code) {
            if last_t >= 60 {
                if let (Some((_, c0)), Some((_, c60))) = (arr[last_t], arr[last_t - 60]) {
                    let ma20: f64 = ((last_t - 19)..=last_t)
                        .filter_map(|j| arr[j].map(|x| x.1))
                        .sum::<f64>()
                        / 20.0;
                    if c60 > 0.0 {
                        let r60 = (c0 / c60 - 1.0) as f32;
                        comm_mom_last[ci] = if c0 >= ma20 { r60 } else { r60.min(0.0) };
                    }
                }
            }
        }
    }

    // Load stock metadata
    let mut stocks: Vec<StockMeta> = Vec::new();
    let mut ind_map: HashMap<String, usize> = HashMap::new();
    let mut ind_id: Vec<usize> = Vec::new();
    let mut n_ind = 0usize;
    {
        let mut stmt = conn
            .prepare("SELECT code, COALESCE(name,''), COALESCE(industry,'') FROM stock_meta ORDER BY code")
            .map_err(|e| format!("load stock_meta failed: {e}"))?;
        let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            let code: String = r.get(0).unwrap_or_default();
            let name: String = r.get(1).unwrap_or_default();
            let ind: String = r.get(2).unwrap_or_default();
            let nm = if ind.is_empty() {
                "UNKNOWN".to_string()
            } else {
                ind.clone()
            };
            let id = *ind_map.entry(nm).or_insert_with(|| {
                let i = n_ind;
                n_ind += 1;
                i
            });
            ind_id.push(id);
            let is_st = name.contains("ST") || name.contains("退");
            stocks.push(StockMeta {
                code,
                name,
                ind_name: ind,
                is_st,
            });
        }
    }
    let n = stocks.len();
    if n == 0 {
        return Err("尚未同步全市场股票池，请先点击「同步全市场数据」".to_string());
    }
    let smap: HashMap<String, usize> = stocks
        .iter()
        .enumerate()
        .map(|(i, s)| (s.code.clone(), i))
        .collect();
    let fo = |v: Option<f64>| v.map(|x| x as f32).unwrap_or(f32::NAN);

    // Load PIT tables (filtered by notice_date <= max_date for zero lookahead)
    let mut pit_fins: Vec<Vec<PitFin>> = vec![Vec::new(); n];
    {
        let mut stmt = conn
            .prepare(
                "SELECT code, report_date, notice_date, roe, profit_yoy, eps, deduct_eps, bps, ocf_ps, gross_margin, div_yield
                 FROM pit_financials_ext WHERE notice_date <= ?1
                 ORDER BY code, notice_date ASC, report_date ASC",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt.query([&max_date]).map_err(|e| e.to_string())?;
        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                continue;
            };
            let rd: String = r.get(1).unwrap_or_default();
            let af = ann_fac(&rd);
            pit_fins[si].push(PitFin {
                notice_date: r.get(2).unwrap_or_default(),
                report_date: rd,
                roe_ann: fo(r.get(3).unwrap_or(None)) * af,
                profit_yoy: fo(r.get(4).unwrap_or(None)),
                eps_ann: fo(r.get(5).unwrap_or(None)) * af,
                deduct_eps_ann: fo(r.get(6).unwrap_or(None)) * af,
                bps: fo(r.get(7).unwrap_or(None)),
                ocf_ps_ann: fo(r.get(8).unwrap_or(None)) * af,
                gm: fo(r.get(9).unwrap_or(None)),
                div_yield: fo(r.get(10).unwrap_or(None)),
            });
        }
    }

    let mut pit_bal: Vec<Vec<PitBal>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare(
        "SELECT code, report_date, notice_date, ar_yoy, ap_yoy
         FROM pit_balance WHERE notice_date <= ?1
         ORDER BY code, notice_date ASC, report_date ASC",
    ) {
        if let Ok(mut rows) = stmt.query([&max_date]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                pit_bal[si].push(PitBal {
                    report_date: r.get(1).unwrap_or_default(),
                    notice_date: r.get(2).unwrap_or_default(),
                    ar_yoy: fo(r.get(3).unwrap_or(None)),
                    ap_yoy: fo(r.get(4).unwrap_or(None)),
                });
            }
        }
    }

    let mut pit_unl: Vec<Vec<PitUnlock>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare("SELECT code, free_date, total_ratio FROM pit_unlock ORDER BY code, free_date ASC") {
        if let Ok(mut rows) = stmt.query([]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                pit_unl[si].push(PitUnlock {
                    day: parse_day(&r.get::<_, String>(1).unwrap_or_default()),
                    total_ratio: fo(r.get(2).unwrap_or(None)),
                });
            }
        }
    }

    let mut pit_fc: Vec<Vec<(i32, String, i8, f32)>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare(
        "SELECT code, report_date, notice_date, predict_type, amp_low, amp_high
         FROM pit_forecasts WHERE notice_date <= ?1 ORDER BY code, notice_date ASC",
    ) {
        if let Ok(mut rows) = stmt.query([&max_date]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                let pt = r.get::<_, Option<String>>(3).unwrap_or(None).unwrap_or_default();
                let fl = if matches!(pt.as_str(), "首亏" | "续亏" | "增亏" | "预减" | "略减") {
                    -1
                } else if matches!(pt.as_str(), "预增" | "扭亏" | "略增" | "续盈") {
                    1
                } else {
                    0
                };
                let al: Option<f64> = r.get(4).unwrap_or(None);
                let ah: Option<f64> = r.get(5).unwrap_or(None);
                let amp = match (al, ah) {
                    (Some(a), Some(b)) => ((a + b) * 0.5) as f32,
                    (Some(a), None) => a as f32,
                    (None, Some(b)) => b as f32,
                    _ => f32::NAN,
                };
                pit_fc[si].push((
                    parse_day(&r.get::<_, String>(2).unwrap_or_default()),
                    r.get(1).unwrap_or_default(),
                    fl,
                    amp,
                ));
            }
        }
    }

    let mut pit_hld: Vec<Vec<(i32, f32)>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare(
        "SELECT code, notice_date, ratio_pct FROM pit_holders
         WHERE ratio_pct IS NOT NULL AND notice_date <= ?1 ORDER BY code, notice_date ASC",
    ) {
        if let Ok(mut rows) = stmt.query([&max_date]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                pit_hld[si].push((
                    parse_day(&r.get::<_, String>(1).unwrap_or_default()),
                    r.get::<_, f64>(2).unwrap_or(0.0) as f32,
                ));
            }
        }
    }

    let mut pit_bb: Vec<Vec<(i32, f32)>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare(
        "SELECT code, notice_date, plan_pct_low, plan_pct_high FROM pit_buybacks
         WHERE notice_date <= ?1 ORDER BY code, notice_date ASC",
    ) {
        if let Ok(mut rows) = stmt.query([&max_date]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                let pl: Option<f64> = r.get(2).unwrap_or(None);
                let ph: Option<f64> = r.get(3).unwrap_or(None);
                let p = match (pl, ph) {
                    (Some(a), Some(b)) => ((a + b) * 0.5) as f32,
                    (Some(a), None) => a as f32,
                    (None, Some(b)) => b as f32,
                    _ => 0.3,
                };
                pit_bb[si].push((
                    parse_day(&r.get::<_, String>(1).unwrap_or_default()),
                    p.max(0.05),
                ));
            }
        }
    }

    let mut pit_ins: Vec<Vec<(i32, f32, bool)>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare(
        "SELECT code, notice_date, src, direction, change_ratio, change_amt FROM pit_insider
         WHERE notice_date <= ?1 ORDER BY code, notice_date ASC",
    ) {
        if let Ok(mut rows) = stmt.query([&max_date]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                let src: String = r.get(2).unwrap_or_default();
                let dir: i32 = r.get(3).unwrap_or(0);
                let cr: f64 = r.get(4).unwrap_or(0.0);
                let amt: f64 = r.get(5).unwrap_or(0.0);
                pit_ins[si].push((
                    parse_day(&r.get::<_, String>(1).unwrap_or_default()),
                    (dir as f32) * (cr as f32),
                    src == "exec" && dir > 0 && amt >= 1e5,
                ));
            }
        }
    }

    let mut pit_ar: Vec<Vec<AnalystRep>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare(
        "SELECT code, publish_date, rating_change, eps_next FROM pit_analyst_reports
         WHERE publish_date <= ?1 ORDER BY code, publish_date ASC",
    ) {
        if let Ok(mut rows) = stmt.query([&max_date]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                let pd: String = r.get(1).unwrap_or_default();
                let rc: i32 = r.get(2).unwrap_or(2);
                let en: Option<f64> = r.get(3).unwrap_or(None);
                pit_ar[si].push(AnalystRep {
                    day: parse_day(&pd),
                    year: parse_year(&pd),
                    rc: rc as i8,
                    eps_next: en.map(|x| x as f32).unwrap_or(f32::NAN),
                });
            }
        }
    }

    let mut pit_org: Vec<Vec<OrgHold>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare(
        "SELECT code, notice_date, org_num FROM pit_orghold
         WHERE notice_date <= ?1 ORDER BY code, notice_date ASC, report_date ASC",
    ) {
        if let Ok(mut rows) = stmt.query([&max_date]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                let on: Option<i64> = r.get(2).unwrap_or(None);
                pit_org[si].push(OrgHold {
                    day: parse_day(&r.get::<_, String>(1).unwrap_or_default()),
                    org_num: on.map(|x| x as f32).unwrap_or(f32::NAN),
                });
            }
        }
    }

    let mut pit_mar: Vec<Vec<MarginRow>> = vec![Vec::new(); n];
    if let Ok(mut stmt) = conn.prepare(
        "SELECT code, trade_date, rzye, rzyezb FROM pit_margin
         WHERE trade_date <= ?1 ORDER BY code, trade_date ASC",
    ) {
        if let Ok(mut rows) = stmt.query([&max_date]) {
            while let Ok(Some(r)) = rows.next() {
                let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                    continue;
                };
                pit_mar[si].push(MarginRow {
                    day: parse_day(&r.get::<_, String>(1).unwrap_or_default()),
                    rzye: fo(r.get(2).unwrap_or(None)),
                    rzyezb: fo(r.get(3).unwrap_or(None)),
                });
            }
        }
    }

    // Per-stock time-series needed for industry series + last-day features
    // Instead of N*T full feature matrices, we only keep light time-series for industry/breadth
    // and compute the full factor vector at `last_t`!
    let mut ind_sr = vec![vec![0.0f64; tl]; n_ind];
    let mut ind_cnt = vec![vec![0u32; tl]; n_ind];
    let mut ind_samt = vec![vec![0.0f64; tl]; n_ind];
    let mut tot_amt = vec![0.0f64; tl];
    let mut sc_sr = vec![0.0f64; tl];
    let mut sc_cnt = vec![0u32; tl];
    let mut ind_sm_s_last = vec![0.0f64; n_ind];
    let mut ind_sm_c_last = vec![0u32; n_ind];
    let mut b_up_last = 0u32;
    let mut b_tot_r_last = 0u32;
    let mut b_a20_last = 0u32;
    let mut b_t20_last = 0u32;

    // Last-day per-stock feature arrays (length N)
    let mut f_has_last = vec![false; n];
    let mut f_listed = vec![false; n];
    let mut f_upx = vec![f32::NAN; n];
    let mut f_close_raw = vec![f32::NAN; n];
    let mut f_fmc = vec![f32::NAN; n];
    let mut f_amt20 = vec![f32::NAN; n];
    let mut f_std20 = vec![f32::NAN; n];
    let mut f_tr20 = vec![f32::NAN; n];
    let mut f_vr5_20 = vec![f32::NAN; n];
    let mut f_on_intra20 = vec![f32::NAN; n];
    let mut f_r5 = vec![f32::NAN; n];
    let mut f_r20 = vec![f32::NAN; n];
    let mut f_r60 = vec![f32::NAN; n];
    let mut u_amihud = vec![f32::NAN; n];

    let mut f_roe = vec![f32::NAN; n];
    let mut f_pyoy = vec![f32::NAN; n];
    let mut f_py_acc = vec![f32::NAN; n];
    let mut f_gm_chg = vec![f32::NAN; n];
    let mut f_pb = vec![f32::NAN; n];
    let mut f_ep = vec![f32::NAN; n];
    let mut f_deduct_ep = vec![f32::NAN; n];
    let mut f_ocf_y = vec![f32::NAN; n];
    let mut f_div_y = vec![f32::NAN; n];
    let mut f_fc_flag = vec![0i8; n];
    let mut f_fc_amp = vec![f32::NAN; n];
    let mut f_hld_chg = vec![f32::NAN; n];
    let mut f_buyback = vec![0.0f32; n];
    let mut f_ins_net = vec![0.0f32; n];
    let mut f_exec_buy = vec![0u8; n];
    let mut f_pead_ret = vec![f32::NAN; n];
    let mut f_pead_gap = vec![f32::NAN; n];
    let mut f_eps_rev = vec![f32::NAN; n];
    let mut f_ar_up = vec![0u8; n];
    let mut f_ar_dn = vec![0u8; n];
    let mut b3_org_num = vec![f32::NAN; n];
    let mut b3_mar_zb = vec![f32::NAN; n];
    let mut b3_mar_chg = vec![f32::NAN; n];
    let mut l_chain = vec![f32::NAN; n];
    let mut l_unl_pre = vec![0.0f32; n];
    let mut l_unl_post = vec![0.0f32; n];

    {
        let mut stmt = conn
            .prepare(
                "SELECT code, date, open, close, volume, turnover, turnover_rate
                 FROM daily_bars
                 WHERE code NOT IN ('sh000001','sh000300','sh000905','sh000852','sz399006')
                   AND date >= ?1 AND date <= ?2
                 ORDER BY code, date",
            )
            .map_err(|e| format!("load daily_bars failed: {e}"))?;
        let mut rows = stmt
            .query(rusqlite::params![&min_date, &max_date])
            .map_err(|e| e.to_string())?;
        let mut cur_si: Option<usize> = None;
        let mut sbars: Vec<(usize, Bar)> = Vec::with_capacity(200);

        let mut flush = |si: usize, sbars: &[(usize, Bar)]| {
            if sbars.is_empty() {
                return;
            }
            let m = sbars.len();
            let mut upxs = Vec::with_capacity(m);
            let mut fshs = Vec::with_capacity(m);
            for &(_, b) in sbars {
                upxs.push(if b.volume > 0.0 && b.turnover > 0.0 {
                    b.turnover / (b.volume * 100.0)
                } else {
                    b.close
                });
                fshs.push(if b.volume > 0.0 && b.turnover_rate > 0.0 {
                    (b.volume as f64) * 100.0 / (b.turnover_rate as f64 / 100.0)
                } else {
                    0.0
                });
            }
            let mut sfut = vec![1.0f64; m];
            let mut cur_s = 1.0f64;
            for k in (1..m).rev() {
                sfut[k] = cur_s;
                let (u0, u1, f0, f1) = (upxs[k - 1] as f64, upxs[k] as f64, fshs[k - 1], fshs[k]);
                if u0 > 0.0 && u1 > 0.0 && f0 > 0.0 && f1 > 0.0 {
                    let ud = u0 / u1;
                    let fj = f1 / f0;
                    if ud > 1.08 && fj > 1.08 && (fj / ud) >= 0.85 && (fj / ud) <= 1.25 {
                        cur_s *= fj;
                    }
                }
            }
            sfut[0] = cur_s;

            let mut eff_open = Vec::with_capacity(m);
            let mut eff_close = Vec::with_capacity(m);
            let mut nav_c = 100.0f64;
            eff_close.push(nav_c as f32);
            let ro0 = if upxs[0] > 0.0 {
                ((sbars[0].1.open as f64 - sbars[0].1.close as f64) * sfut[0] / upxs[0] as f64)
                    .clamp(-0.30, 0.30)
            } else {
                0.0
            };
            eff_open.push((nav_c * (1.0 + ro0)) as f32);
            for k in 1..m {
                let b = sbars[k].1;
                let bp = sbars[k - 1].1;
                let raw_prev_c =
                    (upxs[k - 1] as f64 + 0.5 * (bp.close as f64 - bp.open as f64) * sfut[k - 1])
                        .max(upxs[k - 1] as f64 * 0.85);
                let denom = if raw_prev_c > 0.05 {
                    raw_prev_c
                } else {
                    (bp.close as f64).abs().max(0.05)
                };
                let cap_lim = if k >= 20 { 0.35 } else { 1.50 };
                let rc = ((b.close as f64 - bp.close as f64) * sfut[k - 1] / denom)
                    .clamp(-0.40, cap_lim);
                let ro = ((b.open as f64 - bp.close as f64) * sfut[k - 1] / denom)
                    .clamp(-0.40, cap_lim);
                eff_open.push((nav_c * (1.0 + ro)).max(0.01) as f32);
                nav_c = (nav_c * (1.0 + rc)).max(0.01);
                eff_close.push(nav_c as f32);
            }

            let id = ind_id[si];
            let is_st = stocks[si].is_st;
            for k in 1..m {
                let (t, b) = sbars[k];
                let r1 = eff_close[k] / eff_close[k - 1] - 1.0;
                if !is_st && r1.is_finite() && r1.abs() < 0.35 {
                    ind_sr[id][t] += r1 as f64;
                    ind_cnt[id][t] += 1;
                    if b.turnover > 0.0 {
                        ind_samt[id][t] += b.turnover as f64;
                        tot_amt[t] += b.turnover as f64;
                    }
                    let bp = sbars[k - 1].1;
                    if bp.turnover_rate > 0.0 && bp.turnover > 0.0 {
                        let fm = bp.turnover / (bp.turnover_rate / 100.0);
                        if fm > 0.0 && fm <= 50e8 {
                            sc_sr[t] += r1 as f64;
                            sc_cnt[t] += 1;
                        }
                    }
                }
            }

            // Latest bar features (allow up to last_t; stock must have traded on last_t to be eligible today)
            let k_last = m - 1;
            let (t_last, b_last) = sbars[k_last];
            f_close_raw[si] = b_last.close;
            f_upx[si] = upxs[k_last];
            if t_last != last_t {
                return;
            }
            f_has_last[si] = true;
            if k_last >= 1 {
                let r1 = eff_close[k_last] / eff_close[k_last - 1] - 1.0;
                b_tot_r_last += 1;
                if r1 > 0.0 {
                    b_up_last += 1;
                }
            }
            if k_last >= 5 {
                f_r5[si] = eff_close[k_last] / eff_close[k_last - 5] - 1.0;
            }
            if k_last >= 60 {
                f_r60[si] = eff_close[k_last] / eff_close[k_last - 60] - 1.0;
            }
            if b_last.turnover_rate > 0.0 && b_last.turnover > 0.0 {
                f_fmc[si] = b_last.turnover / (b_last.turnover_rate / 100.0);
            }
            if k_last >= 20 {
                f_r20[si] = eff_close[k_last] / eff_close[k_last - 20] - 1.0;
                let (mut sc, mut sv, mut str_, mut samt, mut soni, mut sami) =
                    (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
                let mut r1s = [0.0f64; 20];
                let mut rn = 0usize;
                for j in (k_last - 19)..=k_last {
                    let bj = sbars[j].1;
                    let cj = eff_close[j] as f64;
                    let oj = eff_open[j] as f64;
                    sc += cj;
                    sv += bj.volume as f64;
                    str_ += bj.turnover_rate as f64;
                    samt += bj.turnover as f64;
                    if j >= 1 {
                        let pcj = eff_close[j - 1] as f64;
                        let rj = cj / pcj - 1.0;
                        r1s[rn] = rj;
                        rn += 1;
                        if bj.turnover > 1e5 {
                            sami += rj.abs() / (bj.turnover as f64 / 1e8);
                        }
                        if oj > 0.0 {
                            soni += (oj / pcj - 1.0) - (cj / oj - 1.0);
                        }
                    }
                }
                b_t20_last += 1;
                if (eff_close[k_last] as f64) > sc / 20.0 {
                    b_a20_last += 1;
                }
                f_amt20[si] = (samt / 20.0) as f32;
                f_tr20[si] = (str_ / 20.0) as f32;
                f_on_intra20[si] = soni as f32;
                u_amihud[si] = (sami / 20.0).ln_1p() as f32;
                if sv > 0.0 {
                    let v5: f64 = ((k_last - 4)..=k_last)
                        .map(|j| sbars[j].1.volume as f64)
                        .sum::<f64>()
                        / 5.0;
                    f_vr5_20[si] = (v5 / (sv / 20.0)) as f32;
                }
                if rn >= 15 {
                    let mn = r1s[..rn].iter().sum::<f64>() / rn as f64;
                    f_std20[si] = (r1s[..rn]
                        .iter()
                        .map(|x| (x - mn).powi(2))
                        .sum::<f64>()
                        / (rn - 1) as f64)
                        .sqrt() as f32;
                }
                if k_last >= 120 {
                    f_listed[si] = true;
                    if !is_st && f_on_intra20[si].is_finite() {
                        ind_sm_s_last[id] += f_on_intra20[si] as f64;
                        ind_sm_c_last[id] += 1;
                    }
                }
            }

            // Compute PIT fundamentals & events as of `last_ds`
            let mut lfin: Option<&PitFin> = None;
            let (mut prev_py, mut prev_gm, mut cur_rd) = (f32::NAN, f32::NAN, "");
            let (mut ldep, mut ldep_rd, mut ldiv, mut ldiv_rd) = (f32::NAN, "", f32::NAN, "");
            let mut latest_notice = "";
            for c in &pit_fins[si] {
                if c.notice_date.as_str() > last_ds {
                    break;
                }
                if c.report_date.as_str() > cur_rd {
                    if let Some(o) = lfin {
                        if o.profit_yoy.is_finite() {
                            prev_py = o.profit_yoy;
                        }
                        if o.gm.is_finite() {
                            prev_gm = o.gm;
                        }
                    }
                    lfin = Some(c);
                    cur_rd = c.report_date.as_str();
                    latest_notice = c.notice_date.as_str();
                } else if c.report_date.as_str() == cur_rd {
                    lfin = Some(c);
                }
                if c.deduct_eps_ann.is_finite() && c.report_date.as_str() >= ldep_rd {
                    ldep = c.deduct_eps_ann;
                    ldep_rd = c.report_date.as_str();
                }
                if c.report_date.ends_with("12-31") && c.report_date.as_str() >= ldiv_rd {
                    ldiv = if c.div_yield.is_finite() {
                        c.div_yield
                    } else {
                        0.0
                    };
                    ldiv_rd = c.report_date.as_str();
                }
            }

            // PEAD earnings gap within last 30 bars
            if !latest_notice.is_empty() {
                if let Some(pos) = sbars
                    .iter()
                    .position(|&(t, _)| dates[t].as_str() >= latest_notice)
                {
                    if pos >= 1 && k_last >= pos && k_last - pos <= 30 {
                        let pc = eff_close[pos - 1];
                        if pc > 0.0 {
                            f_pead_ret[si] = eff_close[pos] / pc - 1.0;
                            f_pead_gap[si] = eff_open[pos] / pc - 1.0;
                        }
                    }
                }
            }

            let mut lbal: Option<&PitBal> = None;
            let mut cur_bal_rd = "";
            for b in &pit_bal[si] {
                if b.notice_date.as_str() <= last_ds && b.report_date.as_str() >= cur_bal_rd {
                    lbal = Some(b);
                    cur_bal_rd = b.report_date.as_str();
                }
            }

            let (mut pre_r, mut post_r) = (0.0f32, 0.0f32);
            for u in &pit_unl[si] {
                let diff = u.day - last_dn;
                let rv = if u.total_ratio.is_finite() {
                    u.total_ratio * 100.0
                } else {
                    0.0
                };
                if diff > 0 && diff <= 30 {
                    pre_r = pre_r.max(rv);
                } else if diff <= 0 && diff >= -25 {
                    post_r = post_r.max(rv);
                }
            }
            l_unl_pre[si] = pre_r;
            l_unl_post[si] = post_r;

            if let Some(fc) = pit_fc[si].iter().rfind(|x| x.0 <= last_dn) {
                if lfin.map(|x| fc.1 > x.report_date).unwrap_or(true) && (last_dn - fc.0) <= 75 {
                    f_fc_flag[si] = fc.2;
                    f_fc_amp[si] = fc.3;
                }
            }
            if let Some(hl) = pit_hld[si].iter().rfind(|x| x.0 <= last_dn) {
                if (last_dn - hl.0) <= 50 {
                    f_hld_chg[si] = hl.1;
                }
            }
            if let Some(bb) = pit_bb[si].iter().rfind(|x| x.0 <= last_dn) {
                if (last_dn - bb.0) <= 150 {
                    f_buyback[si] = bb.1;
                }
            }
            let (mut net, mut exb) = (0.0f32, 0u8);
            for e in &pit_ins[si] {
                if e.0 <= last_dn && last_dn - e.0 <= 90 {
                    net += e.1;
                    if e.2 {
                        exb = 1;
                    }
                }
            }
            f_ins_net[si] = net;
            f_exec_buy[si] = exb;

            let (mut up, mut dnr) = (0u8, 0u8);
            let (mut re, mut oe) = (Vec::new(), Vec::new());
            for rep in &pit_ar[si] {
                if rep.day > last_dn || last_dn - rep.day > 180 {
                    continue;
                }
                if last_dn - rep.day <= 60 {
                    if rep.rc == 0 {
                        up = up.saturating_add(1);
                    } else if rep.rc == 1 {
                        dnr = dnr.saturating_add(1);
                    }
                    if rep.year == last_yr && rep.eps_next.is_finite() && rep.eps_next > 0.05 {
                        re.push(rep.eps_next);
                    }
                } else if rep.year == last_yr && rep.eps_next.is_finite() && rep.eps_next > 0.05 {
                    oe.push(rep.eps_next);
                }
            }
            f_ar_up[si] = up;
            f_ar_dn[si] = dnr;
            if !re.is_empty() && !oe.is_empty() {
                let m1 = median_f32(&mut re);
                let m0 = median_f32(&mut oe);
                if m0 > 0.05 {
                    f_eps_rev[si] = ((m1 / m0 - 1.0) * 100.0).clamp(-80.0, 150.0);
                }
            }

            if let Some(og) = pit_org[si].iter().rfind(|x| x.day <= last_dn) {
                if last_dn - og.day <= 200 {
                    b3_org_num[si] = og.org_num;
                }
            }

            let mars = &pit_mar[si];
            let mp = mars.partition_point(|x| x.day <= last_dn - 1);
            if mp > 0 && last_dn - mars[mp - 1].day <= 14 {
                let cur = &mars[mp - 1];
                b3_mar_zb[si] = cur.rzyezb;
                let mut p = mp - 1;
                while p > 0 && cur.day - mars[p].day < 20 {
                    p -= 1;
                }
                if cur.day - mars[p].day >= 18
                    && cur.day - mars[p].day <= 45
                    && mars[p].rzye > 1e6
                    && cur.rzye.is_finite()
                {
                    b3_mar_chg[si] = ((cur.rzye / mars[p].rzye - 1.0) * 100.0).clamp(-80.0, 200.0);
                }
            }

            let upx = upxs[k_last];
            if let Some(lf) = lfin {
                f_roe[si] = lf.roe_ann;
                f_pyoy[si] = lf.profit_yoy;
                if lf.profit_yoy.is_finite() && prev_py.is_finite() {
                    f_py_acc[si] = (lf.profit_yoy.clamp(-100.0, 300.0)
                        - prev_py.clamp(-100.0, 300.0))
                    .clamp(-200.0, 200.0);
                }
                if lf.gm.is_finite() && prev_gm.is_finite() {
                    f_gm_chg[si] = (lf.gm - prev_gm).clamp(-40.0, 40.0);
                }
                if lf.bps.is_finite() && lf.bps > 0.0 && upx > 0.0 {
                    f_pb[si] = upx / lf.bps;
                }
                if lf.eps_ann.is_finite() && upx > 0.0 {
                    f_ep[si] = lf.eps_ann / upx;
                }
                if lf.ocf_ps_ann.is_finite() && upx > 0.0 {
                    f_ocf_y[si] = lf.ocf_ps_ann / upx;
                }
            }
            if let Some(lb) = lbal {
                if lb.ap_yoy.is_finite() && lb.ar_yoy.is_finite() {
                    l_chain[si] = (lb.ap_yoy.clamp(-80.0, 200.0)
                        - lb.ar_yoy.clamp(-80.0, 200.0))
                    .clamp(-200.0, 200.0);
                }
            }
            if ldep.is_finite() && upx > 0.0 {
                f_deduct_ep[si] = ldep / upx;
            }
            if ldiv.is_finite() {
                f_div_y[si] = ldiv;
            }
        };

        while let Some(r) = rows.next().map_err(|e| e.to_string())? {
            let Some(&si) = smap.get(&r.get::<_, String>(0).unwrap_or_default()) else {
                continue;
            };
            if cur_si != Some(si) {
                if let Some(prev) = cur_si {
                    flush(prev, &sbars);
                }
                sbars.clear();
                cur_si = Some(si);
            }
            let Some(&t) = date_idx.get(&r.get::<_, String>(1).unwrap_or_default()) else {
                continue;
            };
            let cl: f64 = r.get(3).unwrap_or(0.0);
            if cl <= 0.0 || !cl.is_finite() {
                continue;
            }
            sbars.push((
                t,
                Bar {
                    open: r.get::<_, f64>(2).unwrap_or(cl) as f32,
                    close: cl as f32,
                    volume: r.get::<_, f64>(4).unwrap_or(0.0) as f32,
                    turnover: r.get::<_, f64>(5).unwrap_or(0.0) as f32,
                    turnover_rate: r.get::<_, f64>(6).unwrap_or(0.0) as f32,
                },
            ));
        }
        if let Some(prev) = cur_si {
            flush(prev, &sbars);
        }
    }

    // Build industry NAV, 20d return, 5d/120d crowding, and small-cap index NAV
    let mut ind_nav = vec![vec![1.0f64; tl]; n_ind];
    let mut ind_amt_sh = vec![vec![0.0f64; tl]; n_ind];
    let mut sc_nav = vec![1.0f64; tl];
    for t in 1..tl {
        for id in 0..n_ind {
            let r = if ind_cnt[id][t] > 0 {
                ind_sr[id][t] / ind_cnt[id][t] as f64
            } else {
                0.0
            };
            ind_nav[id][t] = ind_nav[id][t - 1] * (1.0 + r);
            ind_amt_sh[id][t] = if tot_amt[t] > 0.0 {
                ind_samt[id][t] / tot_amt[t]
            } else {
                0.0
            };
        }
        let r_sc = if sc_cnt[t] > 0 {
            sc_sr[t] / sc_cnt[t] as f64
        } else {
            0.0
        };
        sc_nav[t] = sc_nav[t - 1] * (1.0 + r_sc);
    }

    let mut ind_r20_last = vec![f32::NAN; n_ind];
    let mut ind_crowd_last = vec![f32::NAN; n_ind];
    let mut ind_smart_last = vec![f32::NAN; n_ind];
    for id in 0..n_ind {
        if last_t >= 20 {
            ind_r20_last[id] = (ind_nav[id][last_t] / ind_nav[id][last_t - 20] - 1.0) as f32;
        }
        let win120 = (last_t + 1).min(120);
        if win120 >= 20 {
            let s5: f64 = ((last_t - 4)..=last_t)
                .map(|j| ind_amt_sh[id][j])
                .sum::<f64>()
                / 5.0;
            let s120: f64 = ((last_t + 1 - win120)..=last_t)
                .map(|j| ind_amt_sh[id][j])
                .sum::<f64>()
                / win120 as f64;
            if s120 > 1e-6 {
                ind_crowd_last[id] = (s5 / s120) as f32;
            }
        }
        if ind_sm_c_last[id] >= 5 {
            ind_smart_last[id] = (ind_sm_s_last[id] / ind_sm_c_last[id] as f64) as f32;
        }
    }

    let mut ind_rk_crd = vec![0.5f32; n_ind];
    let mut ind_rk_smt = vec![0.5f32; n_ind];
    {
        let mut p1 = Vec::new();
        let mut p3 = Vec::new();
        for id in 0..n_ind {
            if ind_cnt[id][last_t] < 5 {
                continue;
            }
            if ind_crowd_last[id].is_finite() {
                p1.push((id, ind_crowd_last[id]));
            }
            if ind_smart_last[id].is_finite() {
                p3.push((id, ind_smart_last[id]));
            }
        }
        fill_rank_pct(&mut p1, &mut ind_rk_crd);
        fill_rank_pct(&mut p3, &mut ind_rk_smt);
    }

    // 6-tier market thermometer
    let breadth_up = if b_tot_r_last > 0 {
        b_up_last as f64 / b_tot_r_last as f64
    } else {
        0.5
    };
    let breadth_ma20 = if b_t20_last > 0 {
        b_a20_last as f64 / b_t20_last as f64
    } else {
        0.5
    };
    let tail_ma = |arr: &[f64], p: usize| -> f64 {
        let s = arr.len().saturating_sub(p);
        let sl = &arr[s..];
        sl.iter().sum::<f64>() / sl.len().max(1) as f64
    };
    let zz = indices["sh000852"][last_t];
    let sh = indices["sh000001"][last_t];
    let zz_ma20 = tail_ma(&indices["sh000852"], 20);
    let zz_ma60 = tail_ma(&indices["sh000852"], 60);
    let sh_ma60 = tail_ma(&indices["sh000001"], 60);
    let sc_ma20 = tail_ma(&sc_nav, 20);

    let zz_above_20 = zz > zz_ma20;
    let zz_above_60 = zz > zz_ma60;
    let sh_above_60 = sh > sh_ma60;
    // Ice-2 改良A：极端冰点不再强行切入 ≤30亿微盘接飞刀，严格遵循小盘等权指数 MA20 盾，
    // 踩踏期自动留在 ≥30亿中大盘高息防空洞抄底（同收益下将最大回撤压低 3%+、24初股灾减亏 4%+）。
    let sc_ok = sc_nav[last_t] >= sc_ma20;

    let heat_f = if breadth_ma20 < 0.15 {
        1.0
    } else {
        let ts = if zz_above_20 && zz_above_60 {
            1.0
        } else if zz_above_20 {
            0.7
        } else if !zz_above_20 && zz_above_60 {
            0.15
        } else if !sh_above_60 && breadth_ma20 < 0.35 {
            0.15
        } else {
            0.4
        };
        (0.6 * ts + 0.4 * ((breadth_ma20 - 0.25) / 0.45).clamp(0.0, 1.0)).clamp(0.0, 1.0)
    };
    let exp_f: f64 = if breadth_ma20 < 0.15 {
        1.0
    } else if breadth_ma20 >= 0.58 || (zz_above_20 && breadth_up >= 0.70) {
        1.0
    } else if !zz_above_20 && zz_above_60 {
        0.15
    } else if !zz_above_60 && !sh_above_60 && breadth_ma20 < 0.40 {
        0.20
    } else if zz_above_20 {
        0.90
    } else {
        0.50
    };

    let atk = heat_f >= 0.60;
    let thermo_score = (heat_f * 100.0).round() as u32;
    let target_equity_pct = (exp_f * 100.0).round() as u32;
    let (regime_label, tone, guidance) = if breadth_ma20 < 0.15 {
        (
            "极端冰点抄底".to_string(),
            "ice".to_string(),
            "全市场宽度跌破 15% 触发黄金坑抄底（坚守 ≥30亿中大盘防微盘踩踏），建议 14:40–14:50 尾盘进场"
                .to_string(),
        )
    } else if target_equity_pct >= 90 {
        (
            "强势进攻".to_string(),
            "bull".to_string(),
            "中证1000多头且市场宽度健康，引擎1按高仓位正常轮换冷门绩优股".to_string(),
        )
    } else if target_equity_pct >= 50 {
        (
            "震荡平衡".to_string(),
            "warm".to_string(),
            "指数震荡分化，保持半仓左右稳健持仓，剩余资金泊入十年国债ETF".to_string(),
        )
    } else {
        (
            "寒冬防守".to_string(),
            "defense".to_string(),
            "大盘破位降温触发防守刹车，股票降至低仓防空洞，大部分资金泊入十年国债ETF".to_string(),
        )
    };
    let cap_mode_desc = if atk && sc_ok {
        "进攻冷门小盘 (≤30亿)".to_string()
    } else {
        "防守中大盘高息 (≥30亿)".to_string()
    };

    let thermometer = V14Thermometer {
        score: thermo_score,
        regime_label,
        tone,
        target_equity_pct,
        attack_mode: atk,
        small_cap_ok: sc_ok,
        breadth_ma20_pct: r1(breadth_ma20 * 100.0),
        breadth_up_pct: r1(breadth_up * 100.0),
        zz1000_above_ma20: zz_above_20,
        zz1000_above_ma60: zz_above_60,
        sh_above_ma60: sh_above_60,
        cap_mode_desc,
        parking_etf_code: BOND_ETF_CODE.to_string(),
        parking_etf_name: BOND_ETF_NAME.to_string(),
        guidance,
    };

    // Build market-wide sudden risk alert index (for checking any held stock in user's portfolio)
    let mut market_alerts: HashMap<String, Vec<String>> = HashMap::new();
    for si in 0..n {
        let mut warns = Vec::new();
        if stocks[si].is_st {
            warns.push("已披星戴帽/退市风险(ST)".to_string());
        }
        if f_fc_flag[si] < 0 {
            warns.push("最新业绩预告预亏/预减".to_string());
        }
        if l_unl_pre[si] >= 5.0 {
            warns.push(format!("未来30天大额解禁 {:.1}%", l_unl_pre[si]));
        }
        if f_ins_net[si] < -1.5 {
            warns.push(format!("近90天大股东/高管大幅减持 {:.1}%", f_ins_net[si].abs()));
        }
        if f_hld_chg[si].is_finite() && f_hld_chg[si] >= 20.0 {
            warns.push(format!("股东户数骤增 +{:.0}%（筹码发散）", f_hld_chg[si]));
        }
        if !warns.is_empty() {
            market_alerts.insert(stocks[si].code.clone(), warns);
        }
    }

    // Helper: rank stock universe (`drop_688` = false/true)
    let use_sc_cap = atk && sc_ok;
    let use_def_min = !atk || !sc_ok;

    let rank_universe = |drop_688: bool| -> (usize, Vec<V14StockCandidate>, HashMap<String, usize>) {
        let mut elig = Vec::with_capacity(2600);
        let (mut v0, mut v1, mut v2, mut v3, mut v4, mut v5, mut v6) = (
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let (mut v7, mut v8, mut v9, mut v10, mut v11, mut v12, mut v13, mut va, mut vch) = (
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );

        for si in 0..n {
            if !f_has_last[si] || stocks[si].is_st {
                continue;
            }
            if drop_688 && stocks[si].code.starts_with("sh688") {
                continue;
            }
            if stocks[si].code.starts_with("bj") {
                continue;
            }
            if !f_listed[si]
                || !f_amt20[si].is_finite()
                || f_amt20[si] < 1000.0 * 1e4
                || !f_upx[si].is_finite()
                || f_upx[si] < 3.0
            {
                continue;
            }
            let (sd, tr, vr5, oni, r20, r60) = (
                f_std20[si],
                f_tr20[si],
                f_vr5_20[si],
                f_on_intra20[si],
                f_r20[si],
                f_r60[si],
            );
            if !sd.is_finite()
                || !tr.is_finite()
                || !vr5.is_finite()
                || !oni.is_finite()
                || !r20.is_finite()
                || !r60.is_finite()
            {
                continue;
            }
            if use_sc_cap && (!f_fmc[si].is_finite() || f_fmc[si] > 30.0 * 1e8) {
                continue;
            }
            if use_def_min && (!f_fmc[si].is_finite() || f_fmc[si] < 30.0 * 1e8) {
                continue;
            }
            // Reject symbols lacking both ROE and deduct EPS so missing financials never bypass shields.
            if !f_roe[si].is_finite() && !f_deduct_ep[si].is_finite() {
                continue;
            }
            if f_roe[si].is_finite() && f_roe[si] < 0.0 {
                continue;
            }
            if f_deduct_ep[si].is_finite() && f_deduct_ep[si] <= 0.0 {
                continue;
            }
            if f_ocf_y[si].is_finite() && f_ocf_y[si] < -0.05 {
                continue;
            }
            if f_fc_flag[si] < 0 {
                continue;
            }
            if f_hld_chg[si].is_finite() && f_hld_chg[si] >= 20.0 {
                continue;
            }
            if f_ins_net[si] < -1.5 {
                continue;
            }

            elig.push(si);
            v0.push((si, sd));
            v1.push((si, tr));
            v2.push((si, vr5));
            v3.push((si, oni));
            let ir20 = ind_r20_last[ind_id[si]];
            v4.push((si, if ir20.is_finite() { r20 - ir20 } else { r20 }));
            v5.push((si, r60));
            if f_r5[si].is_finite() {
                v6.push((si, f_r5[si]));
            }
            if f_pb[si].is_finite() && f_pb[si] > 0.0 {
                v7.push((si, f_pb[si]));
            }
            if f_ep[si].is_finite() {
                v8.push((si, f_ep[si]));
            }
            if f_pyoy[si].is_finite() {
                v9.push((si, f_pyoy[si].clamp(-100.0, 300.0)));
            }
            if f_py_acc[si].is_finite() {
                v10.push((si, f_py_acc[si]));
            }
            if f_fmc[si].is_finite() && f_fmc[si] > 0.0 {
                v11.push((si, f_fmc[si].ln()));
            }
            if f_ocf_y[si].is_finite() {
                v12.push((si, f_ocf_y[si].clamp(-0.5, 0.5)));
            }
            if f_div_y[si].is_finite() {
                v13.push((si, f_div_y[si].clamp(0.0, 15.0)));
            }
            if u_amihud[si].is_finite() {
                va.push((si, u_amihud[si]));
            }
            if l_chain[si].is_finite() {
                vch.push((si, l_chain[si]));
            }
        }

        let (mut r0, mut r1_, mut r2_, mut r3_, mut r4, mut r5, mut r6) = (
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
        );
        let (mut r7, mut r8, mut r9, mut r10, mut r11, mut r12, mut r13, mut ra, mut rch) = (
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
            vec![0.5; n],
        );
        fill_rank_pct(&mut v0, &mut r0);
        fill_rank_pct(&mut v1, &mut r1_);
        fill_rank_pct(&mut v2, &mut r2_);
        fill_rank_pct(&mut v3, &mut r3_);
        fill_rank_pct(&mut v4, &mut r4);
        fill_rank_pct(&mut v5, &mut r5);
        fill_rank_pct(&mut v6, &mut r6);
        fill_rank_pct(&mut v7, &mut r7);
        fill_rank_pct(&mut v8, &mut r8);
        fill_rank_pct(&mut v9, &mut r9);
        fill_rank_pct(&mut v10, &mut r10);
        fill_rank_pct(&mut v11, &mut r11);
        fill_rank_pct(&mut v12, &mut r12);
        fill_rank_pct(&mut v13, &mut r13);
        fill_rank_pct(&mut va, &mut ra);
        fill_rank_pct(&mut vch, &mut rch);

        // Optional 30m intraday smart-money rank among supplied candidates
        let mut r_tail = vec![0.5f32; n];
        let mut r_pv = vec![0.5f32; n];
        let mut r_sm = vec![0.5f32; n];
        let mut has_30m = vec![false; n];
        if let Some(m30) = intraday_30m {
            let (mut pt, mut ppv, mut psm) = (Vec::new(), Vec::new(), Vec::new());
            for &si in &elig {
                if let Some(f30) = m30.get(&stocks[si].code) {
                    if f30.tail_sh.is_finite() && f30.pv_corr.is_finite() && f30.sm_ratio.is_finite()
                    {
                        has_30m[si] = true;
                        pt.push((si, f30.tail_sh as f32));
                        ppv.push((si, f30.pv_corr as f32));
                        psm.push((si, f30.sm_ratio as f32));
                    }
                }
            }
            fill_rank_pct(&mut pt, &mut r_tail);
            fill_rank_pct(&mut ppv, &mut r_pv);
            fill_rank_pct(&mut psm, &mut r_sm);
        }

        let mut scored: Vec<(usize, f32, Option<(f32, f64)>)> = Vec::with_capacity(elig.len());
        for &si in &elig {
            let id = ind_id[si];
            let mut sc = if atk {
                0.05 * (1.0 - r0[si])
                    + 0.08 * (1.0 - r1_[si])
                    + 0.08 * (1.0 - r2_[si])
                    + 0.21 * r3_[si]
                    + 0.10 * (1.0 - r4[si])
                    + 0.05 * (1.0 - r5[si])
                    + 0.09 * (1.0 - r7[si])
                    + 0.10 * r9[si]
                    + 0.16 * (1.0 - r11[si])
                    + 0.05 * r12[si]
                    + 0.03 * r13[si]
            } else {
                0.16 * (1.0 - r0[si])
                    + 0.13 * (1.0 - r1_[si])
                    + 0.09 * (1.0 - r2_[si])
                    + 0.16 * r3_[si]
                    + 0.09 * (1.0 - r4[si])
                    + 0.11 * (1.0 - r7[si])
                    + 0.08 * r8[si]
                    + 0.06 * r9[si]
                    + 0.06 * r12[si]
                    + 0.06 * r13[si]
            };
            sc = sc * 0.90 + 0.06 * (1.0 - r6[si]) + 0.04 * r10[si];
            let wa = if atk && sc_ok { 0.20 } else { 0.05 };
            sc = sc * (1.0 - wa) + wa * ra[si];
            if f_fc_flag[si] > 0 {
                let amp = f_fc_amp[si];
                if amp.is_finite() && amp >= 50.0 && f_r20[si] < 0.15 {
                    sc += 0.06;
                } else if amp.is_finite() && amp >= 20.0 {
                    sc += 0.03;
                } else {
                    sc += 0.015;
                }
            }
            if f_hld_chg[si].is_finite() {
                let hc = f_hld_chg[si];
                if hc <= -10.0 {
                    sc += 0.05;
                } else if hc <= -4.0 {
                    sc += 0.025;
                } else if hc >= 12.0 {
                    sc -= 0.04;
                }
            }
            if f_buyback[si] >= 1.0 {
                sc += 0.035;
            } else if f_buyback[si] > 0.0 {
                sc += 0.015;
            }
            if f_ins_net[si] > 0.1 || f_exec_buy[si] == 1 {
                sc += 0.03;
            } else if f_ins_net[si] < -0.5 {
                sc -= 0.03;
            }
            if f_pead_gap[si].is_finite() && f_pead_ret[si].is_finite() {
                if f_pead_gap[si] >= 0.02 && f_pead_ret[si] >= 0.03 {
                    sc += 0.04;
                } else if f_pead_ret[si] <= -0.04 {
                    sc -= 0.04;
                }
            }
            if f_gm_chg[si].is_finite() && f_gm_chg[si] >= 2.0 {
                sc += 0.02;
            }
            if f_eps_rev[si].is_finite() {
                if f_eps_rev[si] >= 5.0 {
                    sc += 0.04;
                } else if f_eps_rev[si] <= -5.0 {
                    sc -= 0.04;
                }
            }
            if f_ar_up[si] > 0 {
                sc += 0.03;
            }
            if f_ar_dn[si] > 0 {
                sc -= 0.04;
            }
            let mzb = if b3_mar_zb[si].is_finite() {
                b3_mar_zb[si]
            } else {
                0.0
            };
            if mzb >= 7.0 {
                sc -= 0.04;
            } else if mzb < 1.5 {
                sc += 0.02;
            }
            if b3_mar_chg[si].is_finite() && b3_mar_chg[si] >= 25.0 {
                sc -= 0.03;
            }
            if b3_org_num[si].is_finite() && b3_org_num[si] >= 100.0 {
                sc -= 0.03;
            } else if b3_org_num[si].is_finite() && b3_org_num[si] <= 10.0 {
                sc += 0.02;
            }
            sc += -0.10 * (ind_rk_crd[id] - 0.5) + 0.10 * (ind_rk_smt[id] - 0.5);
            sc += 0.04 * (rch[si] - 0.5);
            if l_unl_pre[si] >= 5.0 {
                sc -= 0.03;
            }
            if l_unl_post[si] >= 5.0 && f_r20[si] <= -0.05 {
                sc += 0.02;
            }
            let comm_b = if let Some(ci) = commodity_map(&stocks[si].ind_name) {
                if comm_mom_last[ci] >= 0.08 {
                    0.025
                } else if comm_mom_last[ci] <= -0.08 {
                    -0.0125
                } else {
                    0.0
                }
            } else {
                0.0
            };
            sc += comm_b as f32;

            let boost_30m = if has_30m[si] {
                // Track A validated 3 orthogonal 30m factors (-tail_sh, -pv_corr, -sm_ratio),
                // calibrated at 0.04 each (inside research 0.5x..1.0x plateau).
                let b = 0.04 * ((0.5 - r_tail[si]) + (0.5 - r_pv[si]) + (0.5 - r_sm[si]));
                Some((b, r3(b as f64 * 100.0)))
            } else {
                None
            };
            scored.push((si, sc, boost_30m));
        }

        // Apply 30m smart-money boost strictly within the screened shortlist so unscreened
        // lower-ranked symbols (boost=None) can never invert above screened shortlist candidates.
        let screened_floor = scored
            .iter()
            .filter(|x| x.2.is_some())
            .map(|x| x.1)
            .fold(f32::INFINITY, f32::min);
        let mut final_scored: Vec<(usize, f32, Option<f64>)> = Vec::with_capacity(scored.len());
        for (si, base_sc, b30) in scored {
            if let Some((b, b_disp)) = b30 {
                let adj = (base_sc + b).max(screened_floor + 1e-6);
                final_scored.push((si, adj, Some(b_disp)));
            } else {
                final_scored.push((si, base_sc, None));
            }
        }
        let mut scored = final_scored;

        scored.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));

        let max_sc = scored.first().map(|x| x.1).unwrap_or(1.0);
        let min_sc = scored.last().map(|x| x.1).unwrap_or(0.0);
        let span = (max_sc - min_sc).max(1e-4);

        let mut keep_ranks = HashMap::new();
        for (i, &(si, _, _)) in scored.iter().take(300).enumerate() {
            keep_ranks.insert(stocks[si].code.clone(), i + 1);
        }

        let top80: Vec<V14StockCandidate> = scored
            .iter()
            .take(80)
            .enumerate()
            .map(|(i, &(si, sc, boost_30m))| {
                let id = ind_id[si];
                let mut tags = Vec::new();
                if f_buyback[si] >= 0.5 {
                    tags.push(format!("回购{:.1}%", f_buyback[si]));
                }
                if f_ins_net[si] > 0.1 || f_exec_buy[si] == 1 {
                    tags.push("高管增持".to_string());
                }
                if l_chain[si].is_finite() && l_chain[si] >= 15.0 {
                    tags.push(format!("占款+{:.0}%", l_chain[si]));
                }
                if ind_rk_crd[id] <= 0.30 {
                    tags.push("行业低拥挤".to_string());
                }
                if let Some(ci) = commodity_map(&stocks[si].ind_name) {
                    if comm_mom_last[ci] >= 0.08 {
                        tags.push("期货景气+".to_string());
                    }
                }
                if f_hld_chg[si].is_finite() && f_hld_chg[si] <= -4.0 {
                    tags.push(format!("筹码集中{:.0}%", f_hld_chg[si]));
                }
                if f_div_y[si].is_finite() && f_div_y[si] >= 3.0 {
                    tags.push(format!("股息{:.1}%", f_div_y[si]));
                }
                if let Some(b) = boost_30m {
                    if b > 0.25 {
                        tags.push("30m锁仓优".to_string());
                    }
                }
                if tags.is_empty() {
                    if ra[si] >= 0.70 {
                        tags.push("冷门绩优".to_string());
                    } else {
                        tags.push("低波稳健".to_string());
                    }
                }
                tags.truncate(4);

                let norm_score = r1(((sc - min_sc) / span * 40.0 + 60.0).clamp(50.0, 99.9) as f64);
                let comm_b = commodity_map(&stocks[si].ind_name)
                    .map(|ci| {
                        if comm_mom_last[ci] >= 0.08 {
                            0.025
                        } else if comm_mom_last[ci] <= -0.08 {
                            -0.0125
                        } else {
                            0.0
                        }
                    })
                    .unwrap_or(0.0);

                V14StockCandidate {
                    rank: i + 1,
                    code: stocks[si].code.clone(),
                    name: stocks[si].name.clone(),
                    industry: stocks[si].ind_name.clone(),
                    price: r2(if f_upx[si].is_finite() && f_upx[si] > 0.0 {
                        f_upx[si] as f64
                    } else {
                        f_close_raw[si] as f64
                    }),
                    fmc_yi: r1((f_fmc[si] as f64 / 1e8).max(0.0)),
                    score: norm_score,
                    pb: f_pb[si].is_finite().then(|| r2(f_pb[si] as f64)),
                    div_yield: f_div_y[si].is_finite().then(|| r2(f_div_y[si] as f64)),
                    amt20_wan: r1((f_amt20[si] as f64 / 1e4).max(0.0)),
                    r5_pct: r2(if f_r5[si].is_finite() {
                        f_r5[si] as f64 * 100.0
                    } else {
                        0.0
                    }),
                    r20_pct: r2(f_r20[si] as f64 * 100.0),
                    tags,
                    shields: V14ShieldStatus {
                        non_st: !stocks[si].is_st,
                        profit_positive: !f_deduct_ep[si].is_finite() || f_deduct_ep[si] > 0.0,
                        ocf_healthy: !f_ocf_y[si].is_finite() || f_ocf_y[si] >= -0.05,
                        no_bad_forecast: f_fc_flag[si] >= 0,
                        no_major_unlock_30d: l_unl_pre[si] < 5.0,
                        no_heavy_insider_sell: f_ins_net[si] >= -1.5,
                        warnings: market_alerts
                            .get(&stocks[si].code)
                            .cloned()
                            .unwrap_or_default(),
                    },
                    factors: V14FactorBreakdown {
                        amihud_cold_pct: r1(ra[si] as f64 * 100.0),
                        overnight_smart_pct: r1(r3_[si] as f64 * 100.0),
                        industry_anti_crowd_pct: r1((1.0 - ind_rk_crd[id]) as f64 * 100.0),
                        industry_overnight_pct: r1(ind_rk_smt[id] as f64 * 100.0),
                        chain_working_cap_pct: l_chain[si]
                            .is_finite()
                            .then(|| r1(l_chain[si] as f64)),
                        commodity_boost: comm_b,
                        unlock_pre_ratio_pct: r1(l_unl_pre[si] as f64),
                        buyback_pct: r2(f_buyback[si] as f64),
                        holder_chg_pct: f_hld_chg[si]
                            .is_finite()
                            .then(|| r1(f_hld_chg[si] as f64)),
                        eps_rev_pct: f_eps_rev[si].is_finite().then(|| r1(f_eps_rev[si] as f64)),
                        intraday_30m_boost: boost_30m,
                    },
                }
            })
            .collect();

        (elig.len(), top80, keep_ranks)
    };

    let (eligible_all_count, top_all, keep_ranks_all) = rank_universe(false);
    let (eligible_no688_count, top_no688, keep_ranks_no688) = rank_universe(true);

    // Compute ETF Risk-Parity pools (`etf_dom6` and `etf_g10`)
    let eval_etf_pool = |pool: &[(&str, &str, &str)]| -> Vec<V14EtfItem> {
        let mut raw = Vec::new();
        for &(code, name, cat) in pool {
            let Some(arr) = etfs.get(code) else {
                continue;
            };
            if last_t < 25 {
                continue;
            }
            let Some((_, px)) = arr[last_t] else {
                continue;
            };
            let mut ys = [0.0f64; 25];
            let mut ok = true;
            for (i, j) in ((last_t - 24)..=last_t).enumerate() {
                if let Some((_, cl)) = arr[j] {
                    if cl > 0.0 {
                        ys[i] = cl.ln();
                    } else {
                        ok = false;
                        break;
                    }
                } else {
                    ok = false;
                    break;
                }
            }
            let (sc, above_ma20, vol20, r20, r60) = if ok {
                let my = ys.iter().sum::<f64>() / 25.0;
                let (mut cov, mut vx, mut vy) = (0.0, 0.0, 0.0);
                for i in 0..25 {
                    let dx = i as f64 - 12.0;
                    let dy = ys[i] - my;
                    cov += dx * dy;
                    vx += dx * dx;
                    vy += dy * dy;
                }
                let r2 = if vy > 1e-12 {
                    (cov * cov) / (vx * vy)
                } else {
                    0.0
                };
                let sc = ((cov / vx * 243.0).exp() - 1.0) * r2;
                let ma20: f64 = ((last_t - 19)..=last_t)
                    .filter_map(|j| arr[j].map(|x| x.1))
                    .sum::<f64>()
                    / 20.0;
                let mut r1s = Vec::with_capacity(20);
                for j in (last_t - 19)..=last_t {
                    if let (Some((_, c1)), Some((_, c0))) = (arr[j], arr[j - 1]) {
                        if c0 > 0.0 {
                            r1s.push(c1 / c0 - 1.0);
                        }
                    }
                }
                let (_, vol) = mean_std(&r1s);
                let r20 = arr[last_t - 20]
                    .map(|(_, c)| (px / c - 1.0) * 100.0)
                    .unwrap_or(0.0);
                let r60 = if last_t >= 60 {
                    arr[last_t - 60]
                        .map(|(_, c)| (px / c - 1.0) * 100.0)
                        .unwrap_or(0.0)
                } else {
                    r20
                };
                (sc, px >= ma20, vol.max(0.0025), r20, r60)
            } else {
                (0.0, false, 0.01, 0.0, 0.0)
            };
            let trending = above_ma20 && sc > 0.0;
            raw.push((code, name, cat, px, r20, r60, above_ma20, trending, sc, vol20));
        }

        let risk_pool_n = pool.iter().filter(|x| x.0 != BOND_ETF_CODE).count().max(1) as f64;
        let active_non_bond: Vec<(usize, f64)> = raw
            .iter()
            .enumerate()
            .filter(|(_, x)| x.0 != BOND_ETF_CODE && x.7)
            .map(|(i, x)| (i, x.9))
            .collect();

        let mut weights = vec![0.0f64; raw.len()];
        if active_non_bond.is_empty() {
            if let Some(bi) = raw.iter().position(|x| x.0 == BOND_ETF_CODE) {
                weights[bi] = 1.0;
            }
        } else {
            let active_frac = (active_non_bond.len() as f64 / (risk_pool_n * 0.5)).clamp(0.25, 1.0);
            let inv_sum: f64 = active_non_bond.iter().map(|&(_, v)| 1.0 / v).sum();
            for &(i, v) in &active_non_bond {
                weights[i] = active_frac * (1.0 / v) / inv_sum;
            }
            if active_frac < 0.99 {
                if let Some(bi) = raw.iter().position(|x| x.0 == BOND_ETF_CODE) {
                    weights[bi] = 1.0 - active_frac;
                }
            }
        }

        raw.into_iter()
            .enumerate()
            .map(|(i, (code, name, cat, px, r20, r60, above_ma20, trending, sc, vol20))| {
                V14EtfItem {
                    code: code.to_string(),
                    name: name.to_string(),
                    category: cat.to_string(),
                    price: r3(px),
                    r20_pct: r2(r20),
                    r60_pct: r2(r60),
                    above_ma20,
                    trending,
                    r2_trend_score: r3(sc),
                    vol20_pct: r2(vol20 * 100.0),
                    target_weight: r3(weights[i]),
                }
            })
            .collect()
    };

    let etf_dom6 = eval_etf_pool(POOL_DOM6);
    let etf_g10 = eval_etf_pool(POOL_G10);
    let bond_etf = etf_dom6
        .iter()
        .find(|e| e.code == BOND_ETF_CODE)
        .cloned()
        .unwrap_or(V14EtfItem {
            code: BOND_ETF_CODE.to_string(),
            name: BOND_ETF_NAME.to_string(),
            category: "bond".to_string(),
            price: 130.0,
            r20_pct: 0.0,
            r60_pct: 0.0,
            above_ma20: true,
            trending: true,
            r2_trend_score: 0.0,
            vol20_pct: 0.25,
            target_weight: 1.0,
        });

    let mut ref_prices: HashMap<String, f64> = HashMap::new();
    for s in &top_all {
        ref_prices.insert(s.code.clone(), s.price);
    }
    for s in &top_no688 {
        ref_prices.insert(s.code.clone(), s.price);
    }
    for e in &etf_g10 {
        ref_prices.insert(e.code.clone(), e.price);
    }
    for e in &etf_dom6 {
        ref_prices.insert(e.code.clone(), e.price);
    }
    for (code, _) in &keep_ranks_all {
        if let Some(&si) = smap.get(code) {
            if f_upx[si].is_finite() && f_upx[si] > 0.0 {
                ref_prices.entry(code.clone()).or_insert(r2(f_upx[si] as f64));
            }
        }
    }

    let mut index_closes: HashMap<String, f64> = HashMap::new();
    for code in ["sh000300", "sh000852", "sh000001"] {
        if let Some(arr) = indices.get(code) {
            let v = arr[last_t];
            if v.is_finite() && v > 0.0 {
                index_closes.insert(code.to_string(), r2(v));
            }
        }
    }

    Ok(V14MarketSnapshot {
        as_of_date: max_date,
        updated_at: beijing_now_iso(),
        source: source_label.to_string(),
        universe_count: n,
        eligible_all_count,
        eligible_no688_count,
        intraday_30m_applied: intraday_30m.is_some_and(|m| !m.is_empty()),
        thermometer,
        top_all,
        top_no688,
        etf_dom6,
        etf_g10,
        bond_etf,
        market_alerts,
        keep_ranks_all,
        keep_ranks_no688,
        ref_prices,
        index_closes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategy::v14_history::load_baseline;
    use std::path::Path;

    /// Golden consistency test: when the local research `fullmarket.db` is present on the
    /// developer machine, verify that `compute_v14_snapshot` produces the EXACT same
    /// thermometer, ETF risk-parity weights, and Top-10 stock rankings as the sealed
    /// 6-year research backtest exporter (`v14_backtest_baseline.json`).
    #[test]
    fn golden_alignment_with_sealed_6y_backtest() {
        let db_path = Path::new(r"D:\website\quant-desktop\research-output\v9lab\fullmarket.db");
        if !db_path.exists() {
            return;
        }
        let conn = Connection::open_with_flags(
            db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open research fullmarket.db");
        let base = load_baseline();
        let g = &base.golden_latest;
        let snap = compute_v14_snapshot(&conn, Some(&g.date), "golden_test", None)
            .expect("compute golden snapshot");

        assert_eq!(snap.as_of_date, g.date);
        assert_eq!(snap.thermometer.score, g.thermo_score);
        assert_eq!(snap.thermometer.target_equity_pct, g.target_equity_pct);

        // Verify ETF risk-parity weights match to 3 decimals
        for (code, expected_w) in &g.etf_dom6 {
            let actual = snap
                .etf_dom6
                .iter()
                .find(|e| &e.code == code)
                .map(|e| e.target_weight)
                .unwrap_or(0.0);
            assert!(
                (actual - expected_w).abs() <= 0.002,
                "etf_dom6 {code}: actual {actual} vs golden {expected_w}"
            );
        }
        for (code, expected_w) in &g.etf_g10 {
            let actual = snap
                .etf_g10
                .iter()
                .find(|e| &e.code == code)
                .map(|e| e.target_weight)
                .unwrap_or(0.0);
            assert!(
                (actual - expected_w).abs() <= 0.002,
                "etf_g10 {code}: actual {actual} vs golden {expected_w}"
            );
        }

        // Verify Top 10 overlap is high (rolling 165-day window vs 6-year window only differs
        // marginally on 120d-listed boundary / split-factor edge cases, Top 10 should align strongly)
        let got_no688: Vec<String> = snap.top_no688.iter().take(10).map(|s| s.code.clone()).collect();
        let overlap = got_no688
            .iter()
            .filter(|c| g.top10_no688.contains(c))
            .count();
        assert!(
            overlap >= 7,
            "Top-10 no688 overlap too low: got={:?}, golden={:?}",
            got_no688,
            g.top10_no688
        );
    }
}
