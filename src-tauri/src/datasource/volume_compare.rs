use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{FixedOffset, Utc};
use tokio::sync::Semaphore;

use crate::domain::{AppError, SymbolTurnoverDelta, VolumeCompareData, VolumeComparePoint};
use super::headers;
use super::market_clock::MarketSession;
use super::tencent;

/// 腾讯当日分时（~12KB）：`data.<code>.data = { date, data: [...] }`
const TENCENT_MINUTE_QUERY: &str = "http://ifzq.gtimg.cn/appstock/app/minute/query?code=";
/// 腾讯五日分时（~50KB）：`data.<code>.data = [{ date, data: [...] }, ...]`
const TENCENT_DAY_QUERY: &str = "http://ifzq.gtimg.cn/appstock/app/day/query?code=";

/// 缓存容量上限（按标的数量）。覆盖用户常规自选 + 宽基指数池，同时限制常驻内存。
const CACHE_MAX_ENTRIES: usize = 128;

/// 详情页请求当日分时的短缓存 TTL：StockSummary 与 MinuteChart 并发拉取时共享同一份结果，
/// 5s 轮询也能每次拿到新鲜数据。
const DETAIL_TODAY_TTL: Duration = Duration::from_secs(4);

/// 行情条批量拉取的并发上限，避免单屏 10 条同时刷新时对上游形成突发拥塞。
const BATCH_MAX_CONCURRENCY: usize = 6;

/// 单分钟累计快照：`(hhmm, cum_volume_shares, cum_amount_yuan)`。
#[derive(Debug, Clone, PartialEq)]
struct CurvePoint {
    hhmm: u32,
    volume: u64,
    amount: Option<f64>,
}

/// 单个交易日的完整分时累计曲线。
#[derive(Debug, Clone, PartialEq)]
struct DayCurve {
    /// `YYYYMMDD`
    date: String,
    points: Vec<CurvePoint>,
}

struct CachedPriorDays {
    /// 缓存时的 UTC+8 日期 `YYYYMMDD`，跨日即失效
    for_date: String,
    /// 严格早于 `target_date` 的最近最多 4 个交易日曲线（按日期倒序，`[0]` 为上一交易日）
    days: Vec<DayCurve>,
}

struct CachedToday {
    fetched_at: Instant,
    day: DayCurve,
}

/// 单标的今昨成交对比客户端（支持沪深 A 股、科创板、ETF/LOF、宽基指数及北交所）。
///
/// 与 `MarketOverviewClient` 采用同一组腾讯分时/五日分时接口：
/// - 历史前 4 个交易日曲线（`day/query` ~50KB）在整天内静态不变，按 `(tc_code, UTC+8 日期)` 缓存；
/// - 当日分时曲线（`minute/query` ~12KB）按调用场景做短/中 TTL 缓存，详情与行情条共享。
pub struct VolumeCompareClient {
    prior_cache: Mutex<HashMap<String, CachedPriorDays>>,
    today_cache: Mutex<HashMap<String, CachedToday>>,
}

impl VolumeCompareClient {
    pub fn new() -> Self {
        Self {
            prior_cache: Mutex::new(HashMap::new()),
            today_cache: Mutex::new(HashMap::new()),
        }
    }

    /// 拉取单只标的的完整今昨对比分时曲线（供分时副图与详情摘要展示）。
    pub async fn fetch_volume_compare(
        &self,
        code: &str,
        market: &str,
    ) -> Result<Option<VolumeCompareData>, AppError> {
        let Some(tc_code) = normalize_tencent_symbol(code, market) else {
            return Ok(None);
        };
        let today_str = beijing_today();
        self.fetch_compare_inner(&tc_code, &today_str, DETAIL_TODAY_TTL)
            .await
    }

    /// 批量拉取行情条可见标的的放量/缩量资金摘要。
    ///
    /// 返回 map 的键为 `"{market}:{code}"`（与前端 `TickerEntry` 的 `market`/`code` 一致）。
    /// 盘前时段（`MarketSession::PreOpen`）且上游尚未产出今日数据时返回空值（不写入 map），
    /// 避免把昨日全天的放量/缩量误显示为今日开盘前数据。
    pub async fn fetch_ticker_deltas(
        self: &Arc<Self>,
        symbols: Vec<(String, String)>,
    ) -> HashMap<String, SymbolTurnoverDelta> {
        let session = MarketSession::current();
        let ttl = match session {
            MarketSession::MorningTrade | MarketSession::AfternoonTrade => Duration::from_secs(30),
            MarketSession::LunchBreak | MarketSession::PreOpen => Duration::from_secs(60),
            MarketSession::Closed => Duration::from_secs(300),
        };
        let suppress_stale_preopen = session == MarketSession::PreOpen;
        let today_str = beijing_today();
        let sem = Arc::new(Semaphore::new(BATCH_MAX_CONCURRENCY));

        let mut handles = Vec::with_capacity(symbols.len());
        for (code, market) in symbols {
            let client = self.clone();
            let sem = sem.clone();
            let today_str = today_str.clone();
            handles.push(tokio::spawn(async move {
                let _permit = sem.acquire().await.ok()?;
                let key = format!("{}:{}", market, code);
                let tc_code = normalize_tencent_symbol(&code, &market)?;
                let data = client
                    .fetch_compare_inner(&tc_code, &today_str, ttl)
                    .await
                    .ok()??;
                if suppress_stale_preopen && !data.is_today {
                    return None;
                }
                let has_turnover = data.latest_turnover_delta.is_some();
                Some((
                    key,
                    SymbolTurnoverDelta {
                        turnover_delta: data.latest_turnover_delta,
                        volume_ratio: data.latest_volume_ratio,
                        has_turnover,
                    },
                ))
            }));
        }

        let mut out = HashMap::new();
        for handle in handles {
            if let Ok(Some((k, v))) = handle.await {
                out.insert(k, v);
            }
        }
        out
    }

    async fn fetch_compare_inner(
        &self,
        tc_code: &str,
        today_str: &str,
        today_ttl: Duration,
    ) -> Result<Option<VolumeCompareData>, AppError> {
        let today_day = match self.get_today_curve(tc_code, today_ttl).await? {
            Some(d) if !d.points.is_empty() => d,
            _ => return Ok(None),
        };

        let prior_days = self
            .get_prior_curves(tc_code, today_str, &today_day.date)
            .await?;
        if prior_days.is_empty() {
            return Ok(None);
        }

        Ok(build_compare_data(&today_day, &prior_days, today_str))
    }

    async fn get_today_curve(
        &self,
        tc_code: &str,
        ttl: Duration,
    ) -> Result<Option<DayCurve>, AppError> {
        if let Ok(guard) = self.today_cache.lock() {
            if let Some(cached) = guard.get(tc_code) {
                if cached.fetched_at.elapsed() < ttl {
                    return Ok(Some(cached.day.clone()));
                }
            }
        }

        let url = format!("{}{}", TENCENT_MINUTE_QUERY, tc_code);
        let body = self.get_json(&url, "分时").await?;
        let Some(day) = parse_minute_query(&body, tc_code) else {
            return Ok(None);
        };

        if let Ok(mut guard) = self.today_cache.lock() {
            if guard.len() >= CACHE_MAX_ENTRIES && !guard.contains_key(tc_code) {
                // 淘汰最旧一条
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, v)| v.fetched_at)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
            guard.insert(
                tc_code.to_string(),
                CachedToday {
                    fetched_at: Instant::now(),
                    day: day.clone(),
                },
            );
        }

        Ok(Some(day))
    }

    async fn get_prior_curves(
        &self,
        tc_code: &str,
        today_str: &str,
        target_date: &str,
    ) -> Result<Vec<DayCurve>, AppError> {
        // 缓存键包含 target_date，保证跨日或 target_date 变化时不会错用历史曲线
        let cache_key = format!("{}|{}", tc_code, target_date);
        if let Ok(guard) = self.prior_cache.lock() {
            if let Some(cached) = guard.get(&cache_key) {
                if cached.for_date == today_str {
                    return Ok(cached.days.clone());
                }
            }
        }

        let url = format!("{}{}", TENCENT_DAY_QUERY, tc_code);
        let body = self.get_json(&url, "五日分时").await?;
        let days = parse_day_query(&body, tc_code);
        let prior_days = pick_prior_days_before(&days, target_date, 4);
        if prior_days.is_empty() {
            return Ok(Vec::new());
        }

        if let Ok(mut guard) = self.prior_cache.lock() {
            if guard.len() >= CACHE_MAX_ENTRIES && !guard.contains_key(&cache_key) {
                // 优先清掉过期日期的条目，不够再任删一条
                guard.retain(|_, v| v.for_date == today_str);
                if guard.len() >= CACHE_MAX_ENTRIES {
                    if let Some(first_key) = guard.keys().next().cloned() {
                        guard.remove(&first_key);
                    }
                }
            }
            guard.insert(
                cache_key,
                CachedPriorDays {
                    for_date: today_str.to_string(),
                    days: prior_days.clone(),
                },
            );
        }

        Ok(prior_days)
    }

    async fn get_json(&self, url: &str, what: &str) -> Result<serde_json::Value, AppError> {
        let resp = headers::with_browser_headers(super::shared_client().get(url), "https://gu.qq.com")
            .send()
            .await
            .map_err(|e| AppError::network("tencent", format!("{}请求失败: {:#}", what, e)))?;

        if !resp.status().is_success() {
            return Err(AppError::network(
                "tencent",
                format!("{} HTTP {}", what, resp.status()),
            ));
        }

        resp.json()
            .await
            .map_err(|e| AppError::parse("tencent", format!("{}解析失败: {}", what, e)))
    }
}

/// 将前端传入的 `(code, market)` 规范化为腾讯分时接口代码（如 `sh603236`、`sz399006`、`bj899050`）。
/// 非 CN 市场或空代码返回 None。
pub(crate) fn normalize_tencent_symbol(code: &str, market: &str) -> Option<String> {
    let trimmed = code.trim();
    if trimmed.is_empty() || market != "CN" {
        return None;
    }
    let stripped = trimmed.strip_prefix("s_").unwrap_or(trimmed);
    if stripped.starts_with("sh") || stripped.starts_with("sz") || stripped.starts_with("bj") {
        return Some(stripped.to_string());
    }
    if stripped.len() == 6 && stripped.chars().all(|c| c.is_ascii_digit()) {
        if stripped.starts_with('6') || stripped.starts_with('5') || stripped.starts_with('9') {
            return Some(format!("sh{}", stripped));
        }
        return Some(format!("sz{}", stripped));
    }
    None
}

fn beijing_today() -> String {
    let offset = FixedOffset::east_opt(8 * 3600).expect("UTC+8 is a valid offset");
    Utc::now().with_timezone(&offset).format("%Y%m%d").to_string()
}

/// 将 `YYYYMMDD` 转为 `YYYY-MM-DD`（与前端 `MinuteChart` 的交易日键一致）。
fn format_ymd(raw: &str) -> String {
    if raw.len() == 8 && raw.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}-{}-{}", &raw[0..4], &raw[4..6], &raw[6..8])
    } else {
        raw.to_string()
    }
}

/// 解析腾讯分时单行：
/// - 沪深个股/ETF/指数：`0930 81.04 2699 21872696.00`（4 列：时间 价格 累计量 累计额）
/// - 北交所：`0930 821.20 43206`（3 列：无累计额）
///
/// 盘后固定价格交易（15:05–15:30）超出常规 09:30–15:00 分时横轴，过滤掉避免尾部失真。
fn parse_curve_line(line: &str, vol_in_shares: bool) -> Option<CurvePoint> {
    let mut fields = line.split_whitespace();
    let hhmm = fields.next()?.parse::<u32>().ok()?;
    if hhmm > 1500 {
        return None;
    }
    let _price = fields.next()?;
    let raw_vol = fields.next()?.parse::<f64>().ok()?;
    let volume = if raw_vol.is_finite() && raw_vol >= 0.0 {
        if vol_in_shares {
            raw_vol.round() as u64
        } else {
            (raw_vol * super::VOLUME_HANDS_TO_SHARES as f64).round() as u64
        }
    } else {
        return None;
    };
    let amount = fields
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0);

    Some(CurvePoint {
        hhmm,
        volume,
        amount,
    })
}

fn parse_curve(lines: &[serde_json::Value], vol_in_shares: bool) -> Vec<CurvePoint> {
    lines
        .iter()
        .filter_map(|v| parse_curve_line(v.as_str()?, vol_in_shares))
        .collect()
}

fn parse_minute_query(body: &serde_json::Value, tc_code: &str) -> Option<DayCurve> {
    let data = body.pointer(&format!("/data/{}/data", tc_code))?;
    let date = data.get("date")?.as_str()?.to_string();
    let lines = data.get("data")?.as_array()?;
    let vol_in_shares = tencent::volume_in_shares(tc_code);
    Some(DayCurve {
        date,
        points: parse_curve(lines, vol_in_shares),
    })
}

fn parse_day_query(body: &serde_json::Value, tc_code: &str) -> Vec<DayCurve> {
    let Some(days) = body
        .pointer(&format!("/data/{}/data", tc_code))
        .and_then(|d| d.as_array())
    else {
        return Vec::new();
    };
    let vol_in_shares = tencent::volume_in_shares(tc_code);
    days.iter()
        .filter_map(|d| {
            Some(DayCurve {
                date: d.get("date")?.as_str()?.to_string(),
                points: parse_curve(d.get("data")?.as_array()?, vol_in_shares),
            })
        })
        .collect()
}

/// 从五日分时中挑出严格早于 `target_date` 的最近最多 `max_days` 个有效交易日（按日期倒序，`[0]` 为上一交易日）。
fn pick_prior_days_before(days: &[DayCurve], target_date: &str, max_days: usize) -> Vec<DayCurve> {
    let mut prior: Vec<DayCurve> = days
        .iter()
        .filter(|d| d.date.as_str() < target_date && !d.points.is_empty())
        .cloned()
        .collect();
    prior.sort_by(|a, b| b.date.cmp(&a.date));
    prior.dedup_by(|a, b| a.date == b.date);
    prior.truncate(max_days);
    prior
}

/// 将今日与历史交易日累计曲线按 `hhmm` 严格同分钟对齐，构造前端对比载荷。
///
/// - `prior_days[0]` 为上一交易日，用于计算 `prev_volume`、`prev_turnover` 及量比；
/// - 当 `prior_days.len() >= 4` 时，用 `today + prior_days[0..4]` 计算近 5 日同期平均累计量 `avg5_volume`；
/// - 某历史交易日在该分钟若缺行（停牌/极低流动性），取 `<= hhmm` 的最近一条累计值；
///   开盘晚于今日首条导致找不到 `<= hhmm` 时按 0 处理，保持序列完整。
fn build_compare_data(
    today: &DayCurve,
    prior_days: &[DayCurve],
    today_ymd: &str,
) -> Option<VolumeCompareData> {
    let prev = prior_days.first()?;
    if today.points.is_empty() || prev.points.is_empty() {
        return None;
    }

    let has_avg5 = prior_days.len() >= 4;
    let track_count = if has_avg5 { 4 } else { 1 };
    let mut prior_idxs = vec![0usize; track_count];
    let mut points = Vec::with_capacity(today.points.len());

    for tp in &today.points {
        for i in 0..track_count {
            let day_pts = &prior_days[i].points;
            while prior_idxs[i] + 1 < day_pts.len() && day_pts[prior_idxs[i] + 1].hhmm <= tp.hhmm {
                prior_idxs[i] += 1;
            }
        }

        let matched_prev = (prev.points[prior_idxs[0]].hhmm <= tp.hhmm).then_some(&prev.points[prior_idxs[0]]);
        let prev_volume = matched_prev.map(|p| p.volume).unwrap_or(0);
        let prev_turnover = matched_prev.and_then(|p| p.amount);

        let avg5_volume = if has_avg5 {
            let mut sum: u128 = tp.volume as u128;
            for i in 0..4 {
                let day_pts = &prior_days[i].points;
                let vol = if day_pts[prior_idxs[i]].hhmm <= tp.hhmm {
                    day_pts[prior_idxs[i]].volume
                } else {
                    0
                };
                sum += vol as u128;
            }
            Some(((sum + 2) / 5) as u64)
        } else {
            None
        };

        points.push(VolumeComparePoint {
            hhmm: tp.hhmm,
            today_volume: tp.volume,
            prev_volume,
            avg5_volume,
            today_turnover: tp.amount,
            prev_turnover,
        });
    }

    let last = points.last()?;
    let latest_turnover_delta = match (last.today_turnover, last.prev_turnover) {
        (Some(t), Some(p)) => Some(t - p),
        _ => None,
    };
    let latest_volume_ratio = if last.prev_volume > 0 {
        Some(last.today_volume as f64 / last.prev_volume as f64)
    } else {
        None
    };

    Some(VolumeCompareData {
        date: format_ymd(&today.date),
        prev_date: format_ymd(&prev.date),
        is_today: today.date == today_ymd,
        latest_turnover_delta,
        latest_volume_ratio,
        latest_today_turnover: last.today_turnover,
        latest_prev_turnover: last.prev_turnover,
        points,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_stock_index_and_bj_symbols() {
        assert_eq!(normalize_tencent_symbol("s_sh000001", "CN").as_deref(), Some("sh000001"));
        assert_eq!(normalize_tencent_symbol("s_sz399006", "CN").as_deref(), Some("sz399006"));
        assert_eq!(normalize_tencent_symbol("sh603236", "CN").as_deref(), Some("sh603236"));
        assert_eq!(normalize_tencent_symbol("bj899050", "CN").as_deref(), Some("bj899050"));
        assert_eq!(normalize_tencent_symbol("600519", "CN").as_deref(), Some("sh600519"));
        assert_eq!(normalize_tencent_symbol("000001", "CN").as_deref(), Some("sz000001"));
        assert_eq!(normalize_tencent_symbol("AAPL", "US"), None);
        assert_eq!(normalize_tencent_symbol("", "CN"), None);
    }

    #[test]
    fn parses_four_col_and_three_col_and_filters_after_hours() {
        // 主板：手 -> 股 (x100) + 元
        let p = parse_curve_line("0930 81.04 2699 21872696.00", false).unwrap();
        assert_eq!(p.hhmm, 930);
        assert_eq!(p.volume, 269_900);
        assert!((p.amount.unwrap() - 21_872_696.0).abs() < 0.01);

        // 科创板：原始已是股，不再乘 100
        let kcb = parse_curve_line("0930 5.13 14310 73410.00", true).unwrap();
        assert_eq!(kcb.volume, 14_310);
        assert!((kcb.amount.unwrap() - 73_410.0).abs() < 0.01);

        // 北交所：仅 3 列，无成交额
        let bj = parse_curve_line("0930 821.20 43206", false).unwrap();
        assert_eq!(bj.volume, 4_320_600);
        assert_eq!(bj.amount, None);

        // 盘后固定价格交易（15:05–15:30）应被过滤
        assert_eq!(parse_curve_line("1500 79.14 318560 2542827656.26", false).map(|x| x.hhmm), Some(1500));
        assert_eq!(parse_curve_line("1505 79.14 318600 2543100000.00", false), None);
        assert_eq!(parse_curve_line("1530 79.14 318729 2544165122.24", false), None);
    }

    #[test]
    fn picks_strictly_older_prior_days_sorted_desc() {
        let days = vec![
            DayCurve {
                date: "20261208".into(),
                points: vec![CurvePoint { hhmm: 930, volume: 300, amount: Some(3000.0) }],
            },
            DayCurve {
                date: "20261210".into(),
                points: vec![CurvePoint { hhmm: 930, volume: 100, amount: Some(1000.0) }],
            },
            DayCurve {
                date: "20261209".into(),
                points: vec![CurvePoint { hhmm: 930, volume: 200, amount: Some(2000.0) }],
            },
        ];
        let p1 = pick_prior_days_before(&days, "20261210", 4);
        assert_eq!(
            p1.iter().map(|d| d.date.as_str()).collect::<Vec<_>>(),
            vec!["20261209", "20261208"]
        );
        let p2 = pick_prior_days_before(&days, "20261209", 4);
        assert_eq!(p2.iter().map(|d| d.date.as_str()).collect::<Vec<_>>(), vec!["20261208"]);
        assert!(pick_prior_days_before(&days, "20261208", 4).is_empty());
    }

    #[test]
    fn aligns_same_minute_points_and_computes_latest_delta_and_ratio() {
        let today = DayCurve {
            date: "20261210".into(),
            points: vec![
                CurvePoint { hhmm: 930, volume: 1000, amount: Some(10_000.0) },
                CurvePoint { hhmm: 931, volume: 2500, amount: Some(25_000.0) },
                CurvePoint { hhmm: 932, volume: 4000, amount: Some(40_000.0) },
            ],
        };
        // 昨日缺 09:31，09:31 应沿用 09:30 的累计值；09:32 命中 09:32
        let prev = DayCurve {
            date: "20261209".into(),
            points: vec![
                CurvePoint { hhmm: 930, volume: 2000, amount: Some(20_000.0) },
                CurvePoint { hhmm: 932, volume: 5000, amount: Some(50_000.0) },
                CurvePoint { hhmm: 1500, volume: 90000, amount: Some(900_000.0) },
            ],
        };

        let out = build_compare_data(&today, &[prev], "20261210").unwrap();
        assert_eq!(out.date, "2026-12-10");
        assert_eq!(out.prev_date, "2026-12-09");
        assert!(out.is_today);
        assert_eq!(out.points.len(), 3);
        assert_eq!(out.points[1].prev_volume, 2000, "缺失分钟取 <= hhmm 最近值");
        assert_eq!(out.points[2].prev_volume, 5000);
        // 历史不足 4 日时 avg5_volume 为 None
        assert!(out.points.iter().all(|p| p.avg5_volume.is_none()));
        // 最新点 09:32：今 40000 - 昨 50000 = -10000，量比 4000/5000 = 0.8
        assert!((out.latest_turnover_delta.unwrap() - (-10_000.0)).abs() < 0.01);
        assert!((out.latest_volume_ratio.unwrap() - 0.8).abs() < 1e-6);
    }

    #[test]
    fn computes_avg5_volume_across_today_and_four_prior_days() {
        let today = DayCurve {
            date: "20261211".into(),
            points: vec![
                CurvePoint { hhmm: 930, volume: 1000, amount: None },
                CurvePoint { hhmm: 931, volume: 2003, amount: None },
            ],
        };
        let prior = vec![
            DayCurve {
                date: "20261210".into(),
                points: vec![
                    CurvePoint { hhmm: 930, volume: 2000, amount: None },
                    CurvePoint { hhmm: 931, volume: 3000, amount: None },
                ],
            },
            DayCurve {
                date: "20261209".into(),
                // 缺 09:31，应沿用 09:30 的 3000
                points: vec![CurvePoint { hhmm: 930, volume: 3000, amount: None }],
            },
            DayCurve {
                date: "20261208".into(),
                points: vec![
                    CurvePoint { hhmm: 930, volume: 4000, amount: None },
                    CurvePoint { hhmm: 931, volume: 5000, amount: None },
                ],
            },
            DayCurve {
                date: "20261207".into(),
                points: vec![
                    CurvePoint { hhmm: 930, volume: 5000, amount: None },
                    CurvePoint { hhmm: 931, volume: 7000, amount: None },
                ],
            },
        ];

        let out = build_compare_data(&today, &prior, "20261211").unwrap();
        // 09:30: (1000 + 2000 + 3000 + 4000 + 5000) / 5 = 3000
        assert_eq!(out.points[0].avg5_volume, Some(3000));
        // 09:31: (2003 + 3000 + 3000 + 5000 + 7000) = 20003 -> (20003 + 2) / 5 = 4001
        assert_eq!(out.points[1].avg5_volume, Some(4001));
    }

    #[test]
    fn handles_zero_prev_volume_and_missing_turnover_gracefully() {
        let today = DayCurve {
            date: "20261210".into(),
            points: vec![CurvePoint { hhmm: 930, volume: 500, amount: None }],
        };
        let prev = DayCurve {
            date: "20261209".into(),
            points: vec![CurvePoint { hhmm: 930, volume: 0, amount: None }],
        };

        let out = build_compare_data(&today, &[prev], "20261211").unwrap();
        assert!(!out.is_today);
        assert_eq!(out.latest_turnover_delta, None);
        assert_eq!(out.latest_volume_ratio, None, "昨日为 0 时不产生 inf/NaN");
    }
}
