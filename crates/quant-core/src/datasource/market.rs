use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Timelike;
use crate::domain::{MarketOverview, MarketSummary, SectorItem, AppError};
use super::headers::{self, EASTMONEY_REFERER, SINA_REFERER, TENCENT_REFERER};
use super::market_clock::beijing_now;
use super::split_js_assignment;
use super::volume_compare::{
    parse_day_query, parse_minute_query, DayCurve, TENCENT_DAY_QUERY, TENCENT_MINUTE_QUERY,
};

/// 市场概览聚合客户端 —— 专门负责「全市场聚合数据」,与报价数据源(腾讯/新浪)解耦。
///
/// 注意:它**不实现 `DataSource` trait** —— 它不提供个股/指数报价,只提供
/// 成交额 + 涨跌家数 + 板块排名。
///
/// 数据源实测依据(2026-08-26,本机验证):
/// - 成交额:新浪 `hq.sinajs.cn/list=sh000001,sz399106`,第 9 字段=成交额(元)。
///   注意用深证综指 `sz399106`(覆盖深市全市场),不用成指 `sz399001`。
/// - 涨跌家数:东财 `push2ex.eastmoney.com/getTopicZDFenBu`,返回涨跌分布自算。
/// - 板块排名:东财 `push2delay.eastmoney.com/api/qt/clist/get`,
///   行业 `m:90+t:2`、概念 `m:90+t:3`。
/// - 较昨日同期的成交额增量与盘中预计全天成交额:腾讯分时 `ifzq.gtimg.cn/appstock/app/{minute,day}/query`
///   —— 每行是「时间 点位 累计成交量 累计成交额」,五日那份直接给出近 4 个历史交易日的完整曲线。
///
/// ⚠️ 域名坑:`push2` / `push2delay` 的 AAAA 能连上 443，TLS 却被掐断（表现就是
/// HTTP 000）。共享 client 对这两个域名只保留 IPv4，见 `datasource::dns`。
/// 涨跌家数走 `push2ex`，它的 IPv6 是通的，不在这条例外里。
pub struct MarketOverviewClient {
    /// 严格早于当日的最近最多 4 个历史交易日分时曲线。历史数据在当日内是**静态**的,
    /// 每天只值得拉一次;当日曲线每次轮询走 `MINUTE_QUERY` 的小响应。
    history_days: Mutex<Option<Arc<HistoryDayCurves>>>,
    /// 轻量汇总缓存(两市成交额 + 较昨同期 + 预计成交额 + 涨跌平家数)。主窗口拉完
    /// `get_market_overview` 后写入，行情条短时间内读 `get_market_summary`
    /// 直接命中，避免两个窗口重复打同一组 HTTP 接口。
    summary_cache: Mutex<Option<(Instant, MarketSummary)>>,
}

/// 基于腾讯分时曲线推算的量能对比指标（与 `fetch_total_turnover` 独立，同源同时刻）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct TurnoverMetrics {
    /// 较上一交易日同一时点的成交额增量(元)：正=放量，负=缩量。
    delta: Option<f64>,
    /// 盘中预计全天成交额(元)：仅在交易中（含午休、不含盘前与 15:00 收盘后）返回 Some。
    estimated: Option<f64>,
}

/// 计算预计全天成交额所需的最低历史同分钟占比阈值（防止极端异常分母引发失真放大）。
/// 正常交易日 09:30 集合竞价两市占比约 0.8%–1.5%，09:31 已达 ~4%，0.002 留足余量同时挡住坏数据。
const MIN_ESTIMATE_PROGRESS_RATIO: f64 = 0.002;
/// 参与占比统计的历史交易日须为完整收盘日（末条分钟 >= 14:55），避免残缺日拉偏分母。
const COMPLETE_DAY_MIN_HHMM: u32 = 1455;
/// 参与日内进度占比平均的历史交易日上限（与盘中五日分时给出的 4 个历史日一致）。
const HISTORY_DAYS_MAX: usize = 4;

/// 新浪指数接口(GBK) —— 成交额用（部分云服务器 IP 会返回 403，失败时回落腾讯接口）
const SINA_INDEX_URL: &str = "https://hq.sinajs.cn/list=sh000001,sz399106";
/// 腾讯指数实时接口(GBK) —— 两市成交额备用（与新浪同取 sh000001 + sz399106）
const TENCENT_INDEX_URL: &str = "http://qt.gtimg.cn/q=sh000001,sz399106";

/// 东财涨跌分布接口
const EASTMONEY_PUSH2EX: &str = "https://push2ex.eastmoney.com";
/// 东财板块列表接口(可用的延迟域名)
const EASTMONEY_PUSH2DELAY: &str = "https://push2delay.eastmoney.com";

/// 两市成交额口径的两个指数 —— 与 `SINA_INDEX_URL` 一致,增量和上面那个数才可比。
const TURNOVER_CODES: [&str; 2] = ["sh000001", "sz399106"];

/// getTopicZDFenBu 的 ut token
const BREADTH_UT: &str = "7eea3edcaed734bea9cbfc24409ed989";

const SECTOR_TOP_N_MIN: usize = 1;
const SECTOR_TOP_N_MAX: usize = 50;

/// 把请求的榜单条数夹到合法区间。上限 50 同时是概念板块预拉量(200 条)的约束来源。
pub fn clamp_top_n(n: usize) -> usize {
    n.clamp(SECTOR_TOP_N_MIN, SECTOR_TOP_N_MAX)
}

fn concept_prefetch_size(top_n: usize) -> usize {
    (clamp_top_n(top_n) * 10).clamp(50, 200)
}

fn industry_prefetch_size(top_n: usize) -> usize {
    (clamp_top_n(top_n) * 2 + 10).clamp(20, 100)
}

impl MarketOverviewClient {
    pub fn new() -> Self {
        Self {
            history_days: Mutex::new(None),
            summary_cache: Mutex::new(None),
        }
    }

    pub fn cached_summary(&self, max_age: Duration) -> Option<MarketSummary> {
        let guard = self.summary_cache.lock().unwrap_or_else(|e| e.into_inner());
        let (ts, summary) = guard.as_ref()?;
        (ts.elapsed() < max_age).then(|| summary.clone())
    }

    pub fn store_summary(&self, summary: MarketSummary) {
        let mut guard = self.summary_cache.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some((Instant::now(), summary));
    }

    fn build_summary(
        &self,
        turnover_res: Result<f64, AppError>,
        breadth_res: Result<(u32, u32, u32), AppError>,
        metrics: TurnoverMetrics,
        on_err: &mut impl FnMut(&str, &AppError),
    ) -> MarketSummary {
        let turnover = turnover_res.unwrap_or_else(|e| { on_err("turnover", &e); 0.0 });
        let (up, down, flat) = breadth_res.unwrap_or_else(|e| { on_err("breadth", &e); (0, 0, 0) });
        let summary = MarketSummary {
            turnover,
            turnover_delta: metrics.delta,
            estimated_turnover: reconcile_estimated_turnover(metrics.estimated, turnover),
            up,
            down,
            flat,
        };
        self.store_summary(summary.clone());
        summary
    }

    /// Fetch cached lightweight market summary (turnover, delta, estimated, breadth),
    /// refreshing upstream on cache miss or expiration.
    pub async fn fetch_summary_cached(
        &self,
        ttl: Duration,
        mut on_err: impl FnMut(&str, &AppError),
    ) -> MarketSummary {
        if let Some(cached) = self.cached_summary(ttl) {
            return cached;
        }
        let (turnover_res, breadth_res, metrics) = tokio::join!(
            self.fetch_total_turnover(),
            self.fetch_market_breadth(),
            self.fetch_turnover_metrics(),
        );
        self.build_summary(turnover_res, breadth_res, metrics, &mut on_err)
    }

    /// Fetch full market overview (turnover, delta, estimated, breadth, industry & concept rankings)
    /// concurrently and populate `summary_cache` with the lightweight summary slice.
    pub async fn fetch_overview(
        &self,
        direction: &str,
        top_n: usize,
        mut on_err: impl FnMut(&str, &AppError),
    ) -> MarketOverview {
        let n = clamp_top_n(top_n);
        let (turnover_res, breadth_res, industry_res, concept_res, metrics) = tokio::join!(
            self.fetch_total_turnover(),
            self.fetch_market_breadth(),
            self.fetch_sector_ranking("m:90+t:2", direction, n),
            self.fetch_concept_ranking(direction, n),
            self.fetch_turnover_metrics(),
        );
        let s = self.build_summary(turnover_res, breadth_res, metrics, &mut on_err);
        let industry = industry_res.unwrap_or_else(|e| { on_err("industry", &e); Vec::new() });
        let concept = concept_res.unwrap_or_else(|e| { on_err("concept", &e); Vec::new() });
        MarketOverview {
            turnover: s.turnover,
            turnover_delta: s.turnover_delta,
            estimated_turnover: s.estimated_turnover,
            up: s.up,
            down: s.down,
            flat: s.flat,
            industry,
            concept,
        }
    }

    /// 沪深两市总成交额(元)。
    /// 取 上证指数(sh000001) + 深证综指(sz399106) 的成交额相加。
    /// 新浪在部分云服务器 IP 上会返回 403 Forbidden，失败或返回 0 时自动回落到腾讯实时接口。
    pub async fn fetch_total_turnover(&self) -> Result<f64, AppError> {
        match self.fetch_total_turnover_sina().await {
            Ok(v) if v.is_finite() && v > 0.0 => return Ok(v),
            Ok(_) => {
                log::debug!("[market] sina total turnover returned 0, falling back to tencent");
            }
            Err(e) => {
                log::debug!("[market] sina total turnover failed ({}), falling back to tencent", e);
            }
        }
        self.fetch_total_turnover_tencent().await
    }

    async fn fetch_total_turnover_sina(&self) -> Result<f64, AppError> {
        let body = headers::http_get_gbk(SINA_INDEX_URL, SINA_REFERER, "sina", "成交额").await?;
        Ok(parse_sina_turnover(&body))
    }

    async fn fetch_total_turnover_tencent(&self) -> Result<f64, AppError> {
        let body = headers::http_get_gbk(TENCENT_INDEX_URL, TENCENT_REFERER, "tencent", "成交额").await?;
        Ok(parse_tencent_turnover(&body))
    }

    /// 基于腾讯分时曲线一次性算出 `delta`（较昨同期增量）与 `estimated`（盘中预计全天成交额）。
    /// 盘前、非交易日、接口异常返回 `None`；收盘后（15:00 及以后）`estimated` 返回 `None`。
    async fn fetch_turnover_metrics(&self) -> TurnoverMetrics {
        let now = beijing_now();
        let today = now.format("%Y%m%d").to_string();
        let hhmm = now.hour() * 100 + now.minute();

        let (today_curves, history) = tokio::join!(
            async {
                tokio::join!(
                    self.fetch_today_curve(TURNOVER_CODES[0], &today),
                    self.fetch_today_curve(TURNOVER_CODES[1], &today),
                )
            },
            self.history_day_curves(&today),
        );

        let ((Some(sh_today), Some(sz_today)), Some(history)) = (today_curves, history) else {
            return TurnoverMetrics::default();
        };
        compute_turnover_metrics(&sh_today, &sz_today, &history.days, hhmm)
    }

    async fn fetch_today_curve(&self, code: &str, today: &str) -> Option<AmountCurve> {
        let url = format!("{TENCENT_MINUTE_QUERY}{code}");
        let body: serde_json::Value = headers::http_get_json(&url, TENCENT_REFERER, "tencent", "分时", None)
            .await
            .map_err(|e| log::debug!("[market] 分时: {e}"))
            .ok()?;
        let day = parse_minute_query(&body, code)?;
        (day.date == today).then(|| amount_points(&day))
    }

    async fn history_day_curves(&self, today: &str) -> Option<Arc<HistoryDayCurves>> {
        if let Some(cached) = self.history_days.lock().ok().and_then(|g| g.clone()) {
            if cached.for_date == today {
                return Some(cached);
            }
        }
        let (sh_days, sz_days) = tokio::join!(
            self.fetch_five_day_curves(TURNOVER_CODES[0]),
            self.fetch_five_day_curves(TURNOVER_CODES[1]),
        );
        let days = pair_history_days(&sh_days?, &sz_days?, today);
        if days.is_empty() {
            return None;
        }
        let curves = Arc::new(HistoryDayCurves { for_date: today.to_string(), days });
        if let Ok(mut guard) = self.history_days.lock() {
            *guard = Some(curves.clone());
        }
        Some(curves)
    }

    async fn fetch_five_day_curves(&self, code: &str) -> Option<Vec<DayCurve>> {
        let url = format!("{TENCENT_DAY_QUERY}{code}");
        let body: serde_json::Value = headers::http_get_json(&url, TENCENT_REFERER, "tencent", "五日分时", None)
            .await
            .map_err(|e| log::debug!("[market] 五日分时: {e}"))
            .ok()?;
        Some(parse_day_query(&body, code))
    }

    /// 涨跌家数(全市场)。返回 (上涨, 下跌, 平盘)。
    pub async fn fetch_market_breadth(&self) -> Result<(u32, u32, u32), AppError> {
        let url = format!("{EASTMONEY_PUSH2EX}/getTopicZDFenBu?ut={BREADTH_UT}&dpt=wz.ztzt");
        let body: serde_json::Value =
            headers::http_get_json(&url, EASTMONEY_REFERER, "eastmoney", "涨跌家数", None).await?;
        parse_breadth(&body)
            .ok_or_else(|| AppError::parse("eastmoney", "涨跌家数响应缺少 data.fenbu"))
    }

    /// 板块排名(行业或概念)。`fs` 为东财筛选串(`m:90+t:2` 行业 / `m:90+t:3` 概念)。
    /// 按 `direction` 排序取前 `top_n` 条返回(条数由设置页配置)。
    ///
    /// 先按 `industry_prefetch_size` 多拉一批,再合并同名板块(见 `merge_duplicate_boards`)
    /// 才截取 —— 直接按 `top_n` 拉,榜首那对「白酒Ⅱ / 白酒Ⅲ」就会吃掉两个名额。
    pub async fn fetch_sector_ranking(
        &self,
        fs: &str,
        direction: &str,
        top_n: usize,
    ) -> Result<Vec<SectorItem>, AppError> {
        let n = clamp_top_n(top_n);
        let items = self
            .fetch_sector_ranking_paged(fs, direction, industry_prefetch_size(n))
            .await?;
        let mut merged = merge_duplicate_boards(items, direction);
        merged.truncate(n);
        Ok(merged)
    }

    /// 概念板块排名 —— 与 `fetch_sector_ranking` 相同,但先多拉一些再剔除
    /// 风格/指数/资金/业绩等「非主题概念」板块,最后截取前 `top_n`。
    ///
    /// 为什么不能 `pz=top_n` 直接过滤:东财 `m:90+t:3` 的「概念」实为主题概念 +
    /// 风格因子(历史新高、微盘股…) + 指数成分(中证500、茅指数…) + 资金持仓的
    /// 大杂烩,若榜首就是这类板块,直接过滤会导致列数不足。
    ///
    /// 预拉倍率的取值理由见 `concept_prefetch_size`。
    pub async fn fetch_concept_ranking(
        &self,
        direction: &str,
        top_n: usize,
    ) -> Result<Vec<SectorItem>, AppError> {
        let n = clamp_top_n(top_n);
        let mut items = self
            .fetch_sector_ranking_paged("m:90+t:3", direction, concept_prefetch_size(n))
            .await?;
        items.retain(|s| !is_non_concept_board(&s.code, &s.name));
        // 概念榜没有申万那套 Ⅱ/Ⅲ 同名板块,但接口偶尔会把同一个板块吐两遍
        // (实测行业榜里 `BK1032 风电设备` 连出两条),合并一下省得榜上出现两行一样的。
        let mut merged = merge_duplicate_boards(items, direction);
        merged.truncate(n);
        Ok(merged)
    }

    async fn fetch_sector_ranking_paged(
        &self,
        fs: &str,
        direction: &str,
        pz: usize,
    ) -> Result<Vec<SectorItem>, AppError> {
        let po = if direction == "down" { "0" } else { "1" };
        let url = format!(
            "{EASTMONEY_PUSH2DELAY}/api/qt/clist/get?pn=1&pz={pz}&po={po}&np=1&fltt=2&invt=2&fid=f3&fs={fs}&fields=f12,f14,f3,f128,f136,f207,f222"
        );
        let body: serde_json::Value =
            headers::http_get_json(&url, EASTMONEY_REFERER, "eastmoney", "板块排名", None).await?;
        Ok(parse_clist(&body))
    }
}

/// 东财 `m:90+t:3` 非主题概念代码黑名单（宽基/指数/股份类别、风格因子、资金持仓、历史业绩预披露）。
/// 周期性新开板块（如 `2026中报预增` 等年份+报、昨日系列、持仓后缀、风格后缀）由 `is_recurring_non_concept` 拦截。
const CONCEPT_BLACKLIST: &[&str] = &[
    // 指数 / 股份类别 / 交易机制
    "BK0498", "BK0499", "BK0500", "BK0568", "BK0610", "BK0611", "BK0612", "BK0636", "BK0638", "BK0701",
    "BK0705", "BK0742", "BK0743", "BK0821", "BK0867", "BK0868", "BK0879", "BK0999", "BK1000", "BK1107", "BK1108",
    // 风格 / 因子
    "BK0501", "BK0505", "BK0511", "BK0815", "BK0816", "BK0817", "BK1050", "BK1051", "BK1053", "BK1059",
    "BK1112", "BK1158", "BK1630", "BK1631", "BK1632", "BK1633", "BK1635", "BK1636", "BK1637", "BK1638",
    "BK1639", "BK1640", "BK1641", "BK1642", "BK1643", "BK1644", "BK1645", "BK1661", "BK1662", "BK1663",
    "BK1664", "BK1665", "BK1666", "BK1667", "BK1668", "BK1669", "BK1670", "BK1671", "BK1672", "BK1673",
    "BK1674", "BK1675", "BK1676", "BK1693", "BK1698", "BK1699", "BK1700", "BK1710", "BK1711", "BK1712",
    "BK1713", "BK1714", "BK1715", "BK1716", "BK1717", "BK1721", "BK1722", "BK1723", "BK1743",
    // 资金 / 持仓 / 互联互通
    "BK0520", "BK0528", "BK0535", "BK0536", "BK0552", "BK0596", "BK0707", "BK0718", "BK0804", "BK0823",
    // 历史业绩预披露（BK1749 "2026中报预增" 已由 is_recurring_non_concept 拦截）
    "BK1198", "BK1199", "BK1628", "BK1680", "BK1681", "BK1682", "BK1750", "BK1751", "BK1752",
];

fn is_non_concept_board(code: &str, name: &str) -> bool {
    CONCEPT_BLACKLIST.contains(&code) || is_recurring_non_concept(name)
}

/// 「每期新开一批」的非主题板块 —— 代码表跟不住,按名字认。
///
/// 东财给每一期业绩预告、每一类持仓变化、每一种市场风格都单开板块,代码随增量发放:
/// 2026 年内的 `一季报预增 → 中报预增 → 三季报预增` 就是三批不同的 `BK` 号,
/// 而三季报那四个(实测 2026-10:`2026三季报预增/预减/首亏/扭亏`)当时都不在黑名单里,
/// 业绩预告季恰好是它们最可能冲上榜首的时候。这几类名字的构词是稳定的:
///
/// - 业绩:四位年份开头 + 含「报」(`2026三季报预增`、`2025年报预减` …)
/// - 持仓:以 重仓 / 新进 / 增仓 / 减仓 / 持股 结尾(`保险重仓`、`社保新进`、`大基金持股` …)
/// - 风格:以「风格」结尾(`消费风格`、`科技风格` …)
/// - 昨日系列:以「昨日」开头(`昨日涨停`、`昨日高换手`、`昨日炸板` …),东财隔一阵就补一种
///
/// 主题概念里没有以这些构词开头/结尾的(`参股券商`、`超级品牌` 之类都不沾),所以按名字剔不会误伤。
fn is_recurring_non_concept(name: &str) -> bool {
    const POSITION_SUFFIXES: &[&str] = &["重仓", "新进", "增仓", "减仓", "持股"];
    const STYLE_SUFFIXES: &[&str] = &["风格"];

    is_earnings_series(name)
        || name.starts_with("昨日")
        || POSITION_SUFFIXES.iter().any(|s| name.ends_with(s))
        || STYLE_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// 「2026三季报预增」这类业绩预告板块:四位年份 + 含「报」。
fn is_earnings_series(name: &str) -> bool {
    // `get(..4)` 在第四个字节不是字符边界时返回 None(中文名几乎都如此),正好直接排除。
    let Some(year) = name.get(..4) else {
        return false;
    };
    year.bytes().all(|b| b.is_ascii_digit()) && name[4..].contains('报')
}

fn parse_sina_turnover(body: &str) -> f64 {
    body.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = split_js_assignment(line, "")?.1.split(',').collect();
            (fields.len() >= 10).then(|| fields[9].parse::<f64>().ok())?
        })
        .sum()
}

/// 优先取字段 35 中的精确元数 (`price/vol/amount`)，缺失时回落字段 37 (`万元 × 10000`)。
fn parse_tencent_turnover(body: &str) -> f64 {
    body.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = split_js_assignment(line, "")?.1.split('~').collect();
            if let Some(amount) = fields
                .get(35)
                .and_then(|s| s.split('/').nth(2))
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
            {
                return Some(amount);
            }
            fields
                .get(37)
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
                .map(|wan| wan * 10_000.0)
        })
        .sum()
}

/// 分时累计成交额曲线:`(HHMM, 当日累计成交额(元))`,按时间升序。
type AmountCurve = Vec<(u32, f64)>;

fn amount_points(day: &DayCurve) -> AmountCurve {
    day.points.iter().filter_map(|p| Some((p.hhmm, p.amount?))).collect()
}

/// 兜底保证「预计全天成交额 >= 当前实际成交额」，避免实时快照领先分时导致倒挂。
fn reconcile_estimated_turnover(estimated: Option<f64>, realtime_turnover: f64) -> Option<f64> {
    let est = estimated.filter(|v| v.is_finite() && *v > 0.0)?;
    Some(if realtime_turnover.is_finite() { est.max(realtime_turnover) } else { est })
}

#[derive(Debug, Clone)]
struct PairedDayCurve {
    date: String,
    sh: AmountCurve,
    sz: AmountCurve,
}

struct HistoryDayCurves {
    for_date: String,
    days: Vec<PairedDayCurve>,
}

/// 取 `<= hhmm`（且常规交易时段 `<= 1500`）的最后一条 `(HHMM, 当日累计成交额)`。
fn cumulative_point_at(curve: &[(u32, f64)], hhmm: u32) -> Option<(u32, f64)> {
    let cap = hhmm.min(1500);
    curve.iter().rev().find(|(t, _)| *t <= cap).copied()
}

fn cumulative_at(curve: &[(u32, f64)], hhmm: u32) -> Option<f64> {
    cumulative_point_at(curve, hhmm).map(|(_, amount)| amount)
}

fn pair_history_days(sh_days: &[DayCurve], sz_days: &[DayCurve], today: &str) -> Vec<PairedDayCurve> {
    let sz_map: HashMap<&str, &DayCurve> = sz_days
        .iter()
        .filter(|d| d.date.as_str() < today && !d.points.is_empty())
        .map(|d| (d.date.as_str(), d))
        .collect();

    let mut paired: Vec<PairedDayCurve> = sh_days
        .iter()
        .filter(|d| d.date.as_str() < today && !d.points.is_empty())
        .filter_map(|sh| {
            let sz = sz_map.get(sh.date.as_str())?;
            let (sh_pts, sz_pts) = (amount_points(sh), amount_points(sz));
            (!sh_pts.is_empty() && !sz_pts.is_empty()).then_some(PairedDayCurve {
                date: sh.date.clone(),
                sh: sh_pts,
                sz: sz_pts,
            })
        })
        .collect();

    paired.sort_by(|a, b| b.date.cmp(&a.date));
    paired.dedup_by(|a, b| a.date == b.date);
    paired.truncate(HISTORY_DAYS_MAX);
    paired
}

/// 根据今日沪深分时曲线与历史交易日曲线，在 `hhmm` 时点同时计算：
/// - `delta`：较上一交易日同一分钟的两市累计成交额差值；
/// - `estimated`：盘中预计全天成交额（基于近多个完整历史交易日同分钟累计占比均值推算；
///   盘前 `< 09:30` 与收盘后 `>= 15:00` 返回 `None`）。
fn compute_turnover_metrics(
    sh_today: &[(u32, f64)],
    sz_today: &[(u32, f64)],
    history: &[PairedDayCurve],
    hhmm: u32,
) -> TurnoverMetrics {
    let Some(prev) = history.first() else {
        return TurnoverMetrics::default();
    };
    let (Some((t_sh, sh_now)), Some((t_sz, sz_now))) = (
        cumulative_point_at(sh_today, hhmm),
        cumulative_point_at(sz_today, hhmm),
    ) else {
        return TurnoverMetrics::default();
    };
    let today_total = sh_now + sz_now;

    // 较昨同期：按今日实际命中的分钟刻度 (t_sh, t_sz) 查昨日同分钟，
    // 避免整分刚过、今日分时尚未推新点时多算昨天 1 分钟。
    let delta = match (cumulative_at(&prev.sh, t_sh), cumulative_at(&prev.sz, t_sz)) {
        (Some(p_sh), Some(p_sz)) => Some(today_total - (p_sh + p_sz)),
        _ => None,
    };

    // 预计全天成交额：只在盘中（09:30–14:59，含午休 11:30–13:00）产出；
    // 盘前未开盘、15:00 收盘后（或曲线已达 15:00）均已是终值，无需再预测。
    let estimated = if hhmm < 930
        || hhmm >= 1500
        || (t_sh >= 1500 && t_sz >= 1500)
        || !today_total.is_finite()
        || today_total <= 0.0
    {
        None
    } else {
        let mut ratio_sum = 0.0f64;
        let mut ratio_count = 0usize;

        for day in history {
            let (Some((sh_end_t, sh_full)), Some((sz_end_t, sz_full))) = (
                cumulative_point_at(&day.sh, 1500),
                cumulative_point_at(&day.sz, 1500),
            ) else {
                continue;
            };
            if sh_end_t < COMPLETE_DAY_MIN_HHMM
                || sz_end_t < COMPLETE_DAY_MIN_HHMM
                || !sh_full.is_finite()
                || !sz_full.is_finite()
                || sh_full <= 0.0
                || sz_full <= 0.0
            {
                continue;
            }
            let (Some(d_sh), Some(d_sz)) =
                (cumulative_at(&day.sh, t_sh), cumulative_at(&day.sz, t_sz))
            else {
                continue;
            };
            let full = sh_full + sz_full;
            let at_t = d_sh + d_sz;
            if !at_t.is_finite() || at_t <= 0.0 || at_t > full * 1.001 {
                continue;
            }
            ratio_sum += (at_t / full).clamp(0.0, 1.0);
            ratio_count += 1;
        }

        if ratio_count > 0 {
            let avg_ratio = ratio_sum / ratio_count as f64;
            if avg_ratio.is_finite() && avg_ratio >= MIN_ESTIMATE_PROGRESS_RATIO {
                let est = (today_total / avg_ratio).max(today_total);
                est.is_finite().then_some(est)
            } else {
                None
            }
        } else {
            None
        }
    };

    TurnoverMetrics { delta, estimated }
}

/// 解析东财涨跌分布响应,自算涨/跌/平家数。
/// 响应形如 `{"data":{"fenbu":[{"-1":1173},{"0":143},{"1":1364},...]}}`,
/// 每个元素的 key 是涨跌幅区间(负=跌, 0=平, 正=涨),value 是该区间家数。
fn parse_breadth(body: &serde_json::Value) -> Option<(u32, u32, u32)> {
    let fenbu = body.pointer("/data/fenbu")?.as_array()?;
    if fenbu.is_empty() {
        return None;
    }
    let mut up = 0u32;
    let mut down = 0u32;
    let mut flat = 0u32;
    for item in fenbu {
        let Some(obj) = item.as_object() else { continue };
        for (k, v) in obj {
            let count = parse_count(Some(v));
            match k.parse::<i64>() {
                Ok(n) if n < 0 => down = down.saturating_add(count),
                Ok(n) if n > 0 => up = up.saturating_add(count),
                Ok(_) => flat = flat.saturating_add(count),
                Err(_) => {}
            }
        }
    }
    Some((up, down, flat))
}

/// 解析东财 `clist` 板块列表响应。
/// 字段:f12=代码 f14=名称 f3=涨跌幅% f128=领涨股 f136=领涨股涨跌幅%
///       f207=领跌股 f222=领跌股涨跌幅%
///
/// 为什么两个都要:跌幅榜里 f128 返回的仍是该板块**涨得最好**的成分股
/// (实测 2026-09-15 种子板块 -6.93%,f128=ST荃银 -1.59%),直接把它标成
/// 「领跌」会张冠李戴;真正的领跌股在 f207(同板块 f207=国投丰乐 -9.99%)。
fn parse_clist(body: &serde_json::Value) -> Vec<SectorItem> {
    let Some(diff) = body.pointer("/data/diff").and_then(|d| d.as_array()) else {
        return Vec::new();
    };
    diff.iter()
        .filter_map(|item| {
            Some(SectorItem {
                code: item.get("f12")?.as_str()?.to_string(),
                name: item.get("f14")?.as_str()?.to_string(),
                change_pct: item.get("f3")?.as_f64().unwrap_or(0.0),
                leader_name: item.get("f128").and_then(|v| v.as_str()).map(|s| s.to_string()),
                leader_pct: item.get("f136").and_then(|v| v.as_f64()),
                laggard_name: item.get("f207").and_then(|v| v.as_str()).map(|s| s.to_string()),
                laggard_pct: item.get("f222").and_then(|v| v.as_f64()),
            })
        })
        .collect()
}

/// 板块名称末尾的申万层级罗马数字 —— 返回 (层级, 去掉后缀的本名)。
/// 无后缀记 0(申万一级,或该板块只出现过一层)。
fn split_board_level(name: &str) -> (u8, &str) {
    for (suffix, level) in [("Ⅳ", 4u8), ("Ⅲ", 3), ("Ⅱ", 2), ("Ⅰ", 1)] {
        if let Some(base) = name.strip_suffix(suffix) {
            return (level, base);
        }
    }
    (0, name)
}

/// 合并同名板块 —— 东财的「行业」榜(`m:90+t:2`)把申万一级/二级/三级行业混在同一张榜里,
/// 同一个板块在两级里各占一行,靠末尾的 Ⅱ/Ⅲ 区分:实测「白酒Ⅱ」与「白酒Ⅲ」的成分股
/// 完全一致(up/down/flat 与涨跌幅逐项相同),排名靠前时就是同一行内容重复两遍。
/// 这里按去掉后缀的本名合并,名称也还原成「白酒」—— 榜单是给人看排行,不是给人看分类层级。
///
/// 保留哪一只:层级更高(数字更小)的那只。二级是三级的上位集合,两者成分股偶尔并不相同
/// (`其他电源设备Ⅱ` 36 只 / `其他电源设备Ⅲ` 30 只),取上位的那只才不会漏掉成分股。
///
/// 合并后重排:替换代表项会让涨跌幅微调,不重排榜单就看起来失序。
fn merge_duplicate_boards(items: Vec<SectorItem>, direction: &str) -> Vec<SectorItem> {
    let mut kept: Vec<(SectorItem, u8)> = Vec::with_capacity(items.len());
    let mut index: HashMap<String, usize> = HashMap::new();

    for mut item in items {
        let (level, base) = split_board_level(&item.name);
        let base = base.to_string();
        item.name = base.clone();
        match index.get(&base) {
            Some(&pos) => {
                if level < kept[pos].1 {
                    kept[pos] = (item, level);
                }
            }
            None => {
                index.insert(base, kept.len());
                kept.push((item, level));
            }
        }
    }

    let mut merged: Vec<SectorItem> = kept.into_iter().map(|(item, _)| item).collect();
    sort_by_change(&mut merged, direction);
    merged
}

/// 按涨跌幅重排。`direction` 为 `"down"` 时升序(跌得最深在前),其余降序 ——
/// 与 `fetch_sector_ranking_paged` 里 `po` 的取值方向一致。
fn sort_by_change(items: &mut [SectorItem], direction: &str) {
    let descending = direction != "down";
    items.sort_by(|a, b| {
        let ord = a
            .change_pct
            .partial_cmp(&b.change_pct)
            .unwrap_or(std::cmp::Ordering::Equal);
        if descending { ord.reverse() } else { ord }
    });
}

/// 解析东财的计数/家数字段 —— 兼容整数(`1313`)与浮点(`1313.0`)两种返回。
fn parse_count(v: Option<&serde_json::Value>) -> u32 {
    match v {
        Some(v) => v
            .as_u64()
            .map(|n| n as u32)
            .or_else(|| v.as_f64().map(|f| f as u32))
            .unwrap_or(0),
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_top_n_bounds_the_configurable_sector_count() {
        assert_eq!(clamp_top_n(0), SECTOR_TOP_N_MIN, "0 条无意义，夹到下限");
        assert_eq!(clamp_top_n(5), 5);
        assert_eq!(clamp_top_n(50), 50);
        assert_eq!(clamp_top_n(999), SECTOR_TOP_N_MAX, "超限夹到上限");
    }

    /// 预拉量必须**严格大于**所需条数，否则概念榜过滤掉非主题板块后会缺列。
    /// 同时封顶 200：设置页允许填到 50，无上限的话 pz 会随配置线性放大，
    /// 东财那个接口的响应体也跟着涨。
    #[test]
    fn concept_prefetch_size_leaves_headroom_and_is_capped() {
        for n in SECTOR_TOP_N_MIN..=SECTOR_TOP_N_MAX {
            assert!(
                concept_prefetch_size(n) > n,
                "预拉 {} 条不足以在过滤后凑出 {} 条",
                concept_prefetch_size(n),
                n
            );
        }
        assert_eq!(concept_prefetch_size(1), 50, "小值走 50 下限");
        assert_eq!(concept_prefetch_size(5), 50);
        assert_eq!(concept_prefetch_size(10), 100);
        assert_eq!(concept_prefetch_size(50), 200, "大值封顶 200");
        assert_eq!(concept_prefetch_size(999), 200, "越界先夹到 50 再算");
    }

    #[test]
    fn parses_sina_turnover_two_lines() {
        let body = r#"var hq_str_sh000001="上证指数,1,2,3,4,5,0,0,489553021,857223487993,0";
var hq_str_sz399106="深证综指,1,2,3,4,5,0,0,57760736028,951499754726.529,0";"#;
        let t = parse_sina_turnover(body);
        assert!((t - 1808723242719.529).abs() < 0.001, "got {}", t);
    }

    #[test]
    fn parses_breadth_distribution() {
        let body = serde_json::json!({
            "data": { "fenbu": [
                {"-1": 1173}, {"-2": 690}, {"0": 143}, {"1": 1364}, {"2": 736}
            ]}
        });
        // 涨=1364+736=2100, 跌=1173+690=1863, 平=143
        assert_eq!(parse_breadth(&body), Some((2100, 1863, 143)));
    }

    #[test]
    fn breadth_empty_returns_none() {
        let body = serde_json::json!({ "data": { "fenbu": [] } });
        assert_eq!(parse_breadth(&body), None);
    }

    #[test]
    fn parses_clist_board() {
        let body = serde_json::json!({
            "data": { "diff": [
                {"f12": "BK1556", "f14": "教育运营及其他", "f3": 6.59, "f128": "ST豆神",
                 "f136": 12.92, "f207": "博瑞传播", "f222": 0.41}
            ]}
        });
        let items = parse_clist(&body);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "教育运营及其他");
        assert_eq!(items[0].change_pct, 6.59);
        assert_eq!(items[0].leader_name.as_deref(), Some("ST豆神"));
        assert_eq!(items[0].leader_pct, Some(12.92));
        assert_eq!(items[0].laggard_name.as_deref(), Some("博瑞传播"));
        assert_eq!(items[0].laggard_pct, Some(0.41));
    }

    /// 跌幅榜里 f128 仍是板块内**涨得最好**的股票,不能当领跌股用
    /// (实测 2026-09-15 种子板块 -6.93%:f128=ST荃银 -1.59%,f207=国投丰乐 -9.99%)。
    #[test]
    fn parses_clist_laggard_is_not_the_leader() {
        let body = serde_json::json!({
            "data": { "diff": [
                {"f12": "BK0433", "f14": "种子", "f3": -6.93, "f128": "ST荃银",
                 "f136": -1.59, "f207": "国投丰乐", "f222": -9.99}
            ]}
        });
        let items = parse_clist(&body);
        assert_eq!(items[0].leader_name.as_deref(), Some("ST荃银"));
        assert_eq!(items[0].laggard_name.as_deref(), Some("国投丰乐"));
        assert_ne!(items[0].leader_name, items[0].laggard_name);
    }

    #[test]
    fn concept_blacklist_flags_non_concept_boards() {
        // 风格因子、指数成分、资金持仓、业绩预披露 → 剔除
        assert!(is_non_concept_board("BK1675", "历史新高")); // 风格
        assert!(is_non_concept_board("BK1639", "周期股")); // 风格
        assert!(is_non_concept_board("BK0500", "HS300_")); // 指数
        assert!(is_non_concept_board("BK0999", "茅指数")); // 指数
        assert!(is_non_concept_board("BK0536", "基金重仓")); // 资金
        assert!(is_non_concept_board("BK0707", "沪股通")); // 资金
        assert!(is_non_concept_board("BK1749", "2026中报预增")); // 业绩
        // 股份类别 / 交易机制 → 与 AB股、B股 同类,同样剔除
        assert!(is_non_concept_board("BK0498", "AB股"));
        assert!(is_non_concept_board("BK0868", "GDR"));
        assert!(is_non_concept_board("BK1107", "科创板做市商"));
        assert!(is_non_concept_board("BK1108", "科创板做市股"));
        // 主题概念 → 保留
        assert!(!is_non_concept_board("BK0917", "半导体概念"));
        assert!(!is_non_concept_board("BK0800", "人工智能"));
        assert!(!is_non_concept_board("BK0900", "新能源车"));
        // 区域/参股主题是东财口径下的概念板块,不应误剔
        assert!(!is_non_concept_board("BK0813", "雄安新区"));
        assert!(!is_non_concept_board("BK0514", "参股券商"));
    }

    /// 代码表跟不住的那几类:东财每期新开一批板块、代码跟着变。
    /// 下面的代码都不在黑名单里(实测 2026-10),只能靠名字认。
    #[test]
    fn recurring_series_are_flagged_by_name_without_being_listed() {
        // 业绩预告:2026 三季报那四个当时一个都没在名单里
        assert!(is_non_concept_board("BK1755", "2026三季报预增"));
        assert!(is_non_concept_board("BK1756", "2026三季报预减"));
        assert!(is_non_concept_board("BK1757", "2026三季报扭亏"));
        assert!(is_non_concept_board("BK1754", "2026三季报首亏"));
        assert!(is_non_concept_board("BK9999", "2027年报预增"), "明年那批也认得出");
        // 持仓变化
        assert!(is_non_concept_board("BK1685", "保险重仓"));
        assert!(is_non_concept_board("BK1686", "保险新进"));
        assert!(is_non_concept_board("BK1689", "基金减仓"));
        assert!(is_non_concept_board("BK1690", "基金增仓"));
        assert!(is_non_concept_board("BK1694", "社保新进"));
        assert!(is_non_concept_board("BK1696", "私募新进"));
        assert!(is_non_concept_board("BK1697", "信托重仓"));
        assert!(is_non_concept_board("BK1688", "大基金持股"));
        // 风格
        assert!(is_non_concept_board("BK9998", "小盘风格"));
        // 昨日系列:名单里有 7 个变体,东财隔一阵还会补新的
        assert!(is_non_concept_board("BK9997", "昨日炸板"));
    }

    /// 按名字剔的口子不能开太大 —— 主题概念里没有以这些构词结尾的。
    #[test]
    fn name_rules_do_not_swallow_theme_boards() {
        for name in [
            "参股券商", "参股银行", "超级品牌", "稀缺资源", "中特估",
            "消费电子概念", "电池技术", "油气资源", "谷子经济", "首发经济",
            "北交所概念", "融资融券", "转债标的", "养老金", "券商金股",
        ] {
            assert!(!is_recurring_non_concept(name), "{} 被名字规则误剔", name);
        }
        // 四是四位年份开头的才认:3D 开头、少一位年份都不算业绩预告
        assert!(!is_recurring_non_concept("3D打印"));
        assert!(!is_recurring_non_concept("2026规划"));
    }

    fn board(code: &str, name: &str, pct: f64) -> SectorItem {
        SectorItem {
            code: code.to_string(),
            name: name.to_string(),
            change_pct: pct,
            leader_name: None,
            leader_pct: None,
            laggard_name: None,
            laggard_pct: None,
        }
    }

    /// 白酒Ⅱ / 白酒Ⅲ 是同一个板块在申万两级里的两次出现(成分股完全一致,
    /// 实测 2026-10),合并后只留一行,名称也不带后缀。
    #[test]
    fn merges_same_named_boards_across_levels() {
        let merged = merge_duplicate_boards(
            vec![
                board("BK1575", "白酒Ⅲ", 1.22),
                board("BK1277", "白酒Ⅱ", 1.22),
                board("BK1496", "洗护用品", 0.98),
            ],
            "up",
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].name, "白酒");
        assert_eq!(merged[0].code, "BK1277", "保留层级更高的那只(Ⅱ)");
        assert_eq!(merged[1].name, "洗护用品");
    }

    /// 只有一层分类的板块没有孪生项,后缀照样去掉 —— 榜单上没有层级信息的位置。
    #[test]
    fn strips_level_suffix_without_a_twin() {
        let merged = merge_duplicate_boards(vec![board("BK1612", "农商行Ⅲ", -0.46)], "down");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].name, "农商行");
    }

    /// 两个层级的成分股偶尔并不相同(其他电源设备Ⅱ 36 只 / Ⅲ 30 只),
    /// 取上位的那只,并按它的涨跌幅重排 —— 否则替换代表项后榜单会失序。
    #[test]
    fn keeps_the_upper_level_board_and_resorts() {
        let merged = merge_duplicate_boards(
            vec![
                board("BK0003", "风电设备", -2.09),
                board("BK0002", "其他电源设备Ⅲ", -3.44),
                board("BK0001", "其他电源设备Ⅱ", -3.23),
            ],
            "down",
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].name, "其他电源设备", "跌幅榜里深的一只排前面");
        assert_eq!(merged[0].code, "BK0001");
        assert_eq!(merged[0].change_pct, -3.23, "用的是上位板块自己的涨跌幅");
        assert_eq!(merged[1].name, "风电设备");
    }

    /// 预拉量必须大于所需条数,否则合并同名板块后会缺列;同时封顶 100 控制响应体。
    #[test]
    fn industry_prefetch_size_leaves_headroom_and_is_capped() {
        for n in SECTOR_TOP_N_MIN..=SECTOR_TOP_N_MAX {
            assert!(
                industry_prefetch_size(n) > n,
                "预拉 {} 条不足以在合并后凑出 {} 条",
                industry_prefetch_size(n),
                n
            );
        }
        assert_eq!(industry_prefetch_size(1), 20, "小值走 20 下限");
        assert_eq!(industry_prefetch_size(10), 30);
        assert_eq!(industry_prefetch_size(50), 100, "大值封顶 100");
        assert_eq!(industry_prefetch_size(999), 100, "越界先夹到 50 再算");
    }

    fn day(date: &str, curve: AmountCurve) -> DayCurve {
        DayCurve {
            date: date.to_string(),
            points: curve
                .into_iter()
                .map(|(hhmm, amount)| super::super::volume_compare::CurvePoint {
                    hhmm,
                    volume: 0,
                    amount: Some(amount),
                })
                .collect(),
        }
    }

    #[test]
    fn parses_minute_and_day_payloads() {
        let minute = serde_json::json!({
            "data": { "sh000001": { "data": {
                "date": "20261027",
                "data": ["0930 3671.00 4371035 7416126878.20", "0931 3674.25 20772190 35232785418.20"]
            }}}
        });
        let parsed = parse_minute_query(&minute, "sh000001").unwrap();
        assert_eq!(parsed.date, "20261027");
        assert_eq!(amount_points(&parsed).len(), 2);
        assert_eq!(parsed.points[0].hhmm, 930);
        assert!((parsed.points[0].amount.unwrap() - 7_416_126_878.20).abs() < 0.01);
        assert_eq!(parsed.points[1].hhmm, 931);

        let five = serde_json::json!({
            "data": { "sh000001": { "data": [
                { "date": "20261027", "data": ["0930 3671.00 4371035 7416126878.20"] },
                { "date": "20261026", "data": ["0930 3671.00 4371035 7416126878.20", "1500 3697.52 432794318 746528025716.40"] }
            ]}}
        });
        let days = parse_day_query(&five, "sh000001");
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].date, "20261027", "接口按时间倒序给");
        assert_eq!(days[1].points.len(), 2);

        // 码不对 / 结构不对都不该 panic,给空
        assert!(parse_day_query(&five, "sz399106").is_empty());
        assert!(parse_minute_query(&serde_json::json!({"data": {}}), "sh000001").is_none());
    }

    /// 午休与收盘后都要落在正确的那一行上 —— 这是「同时点」对比的全部依据。
    #[test]
    fn cumulative_at_uses_last_point_at_or_before_time() {
        let curve = vec![
            (930, 100.0),
            (935, 200.0),
            (1130, 900.0),
            (1300, 950.0),
            (1500, 1000.0),
        ];
        assert_eq!(cumulative_at(&curve, 930), Some(100.0));
        assert_eq!(cumulative_at(&curve, 940), Some(200.0), "取 <= t 的最后一条");
        assert_eq!(cumulative_at(&curve, 1200), Some(900.0), "午休停在 11:30");
        assert_eq!(cumulative_at(&curve, 1600), Some(1000.0), "收盘后是全天值");
        assert_eq!(cumulative_at(&curve, 925), None, "开盘前没有可比时点");
        assert_eq!(cumulative_at(&[], 1000), None);
    }

    /// 历史日配对：按日期交集保留严格早于今日的交易日，倒序排列并截到 4 天（`[0]` 为上一交易日）。
    #[test]
    fn pairs_history_days_strictly_before_today_in_descending_order() {
        let sh = vec![
            day("20261027", vec![(930, 1.0)]),
            day("20261026", vec![(930, 2.0)]),
            day("20261023", vec![(930, 3.0)]),
            day("20261022", vec![(930, 4.0)]),
            day("20261021", vec![(930, 5.0)]),
            day("20261020", vec![(930, 6.0)]),
        ];
        // 故意缺 20261023 以验证按日期交集配对、不发生沪深错位
        let sz = vec![
            day("20261027", vec![(930, 10.0)]),
            day("20261026", vec![(930, 20.0)]),
            day("20261022", vec![(930, 40.0)]),
            day("20261021", vec![(930, 50.0)]),
            day("20261020", vec![(930, 60.0)]),
        ];

        let paired = pair_history_days(&sh, &sz, "20261027");
        let dates: Vec<&str> = paired.iter().map(|d| d.date.as_str()).collect();
        assert_eq!(dates, vec!["20261026", "20261022", "20261021", "20261020"]);

        // 今天尚未出现（盘前）时最新那条就是昨天，并同样截断至 4 天
        let preopen = pair_history_days(&sh, &sz, "20261028");
        let pre_dates: Vec<&str> = preopen.iter().map(|d| d.date.as_str()).collect();
        assert_eq!(pre_dates, vec!["20261027", "20261026", "20261022", "20261021"]);

        // 只有今天一条时没有历史基准
        assert!(pair_history_days(&sh[..1], &sz[..1], "20261027").is_empty());
    }

    #[test]
    fn computes_delta_and_estimated_turnover_across_intraday_lunch_and_close() {
        // 历史 2 个完整交易日：
        // - 昨天 (20261026)：10:30 占 40% (8000亿 / 2万亿)，11:30 占 60% (1.2万亿 / 2万亿)
        // - 前天 (20261023)：10:30 占 50% (9000亿 / 1.8万亿)，11:30 占 60% (1.08万亿 / 1.8万亿)
        let history = vec![
            PairedDayCurve {
                date: "20261026".to_string(),
                sh: vec![(930, 100e8), (1030, 3500e8), (1130, 5500e8), (1500, 9000e8)],
                sz: vec![(930, 100e8), (1030, 4500e8), (1130, 6500e8), (1500, 11000e8)],
            },
            PairedDayCurve {
                date: "20261023".to_string(),
                sh: vec![(930, 90e8), (1030, 4000e8), (1130, 4800e8), (1500, 8000e8)],
                sz: vec![(930, 90e8), (1030, 5000e8), (1130, 6000e8), (1500, 10000e8)],
            },
        ];

        // 1) 早盘 10:30：今日累计 9000 亿（沪 4000 + 深 5000）
        //    - 较昨同期：9000 - 8000 = +1000 亿
        //    - 历史两日 10:30 平均占比：(0.40 + 0.50) / 2 = 0.45
        //    - 预计全天：9000 / 0.45 = 20000 亿 (2万亿)
        let sh_morning = vec![(930, 120e8), (1030, 4000e8)];
        let sz_morning = vec![(930, 120e8), (1030, 5000e8)];
        let m_1030 = compute_turnover_metrics(&sh_morning, &sz_morning, &history, 1030);
        assert!((m_1030.delta.unwrap() - 1000e8).abs() < 1.0);
        assert!((m_1030.estimated.unwrap() - 20000e8).abs() < 1.0);

        // 2) 整分刚过 (10:31)，今日分时尚停在 10:30，应严格对齐历史 10:30 而非多算昨天下一分钟
        let m_1031 = compute_turnover_metrics(&sh_morning, &sz_morning, &history, 1031);
        assert!((m_1031.delta.unwrap() - 1000e8).abs() < 1.0);
        assert!((m_1031.estimated.unwrap() - 20000e8).abs() < 1.0);

        // 3) 午休 12:00：停在 11:30，今日 1.26 万亿（沪 5600 + 深 7000），历史均占 60% -> 预计 2.1 万亿
        let sh_lunch = vec![(930, 120e8), (1130, 5600e8)];
        let sz_lunch = vec![(930, 120e8), (1130, 7000e8)];
        let m_lunch = compute_turnover_metrics(&sh_lunch, &sz_lunch, &history, 1200);
        assert!((m_lunch.delta.unwrap() - 600e8).abs() < 1.0);
        assert!((m_lunch.estimated.unwrap() - 21000e8).abs() < 1.0);

        // 4) 收盘 15:00 及之后：delta 保留（全天对比），estimated 隐藏（返回 None）
        let sh_close = vec![(930, 120e8), (1130, 5600e8), (1500, 9500e8)];
        let sz_close = vec![(930, 120e8), (1130, 7000e8), (1500, 11500e8)];
        let m_close = compute_turnover_metrics(&sh_close, &sz_close, &history, 1500);
        assert!((m_close.delta.unwrap() - 1000e8).abs() < 1.0);
        assert_eq!(m_close.estimated, None);
        let m_after = compute_turnover_metrics(&sh_close, &sz_close, &history, 1600);
        assert_eq!(m_after.estimated, None);

        // 5) 盘前 09:25：未开盘，两者都为 None
        let m_pre = compute_turnover_metrics(&sh_morning, &sz_morning, &history, 925);
        assert_eq!(m_pre, TurnoverMetrics::default());
    }

    #[test]
    fn skips_incomplete_history_days_and_prevents_inversion_with_realtime() {
        // 残缺历史日（仅到 11:30）应被剔除，避免分母过小导致预计值偏低
        let incomplete = PairedDayCurve {
            date: "20261026".to_string(),
            sh: vec![(1030, 4000e8), (1130, 5000e8)],
            sz: vec![(1030, 4000e8), (1130, 5000e8)],
        };
        let complete = PairedDayCurve {
            date: "20261023".to_string(),
            sh: vec![(1030, 4000e8), (1500, 10000e8)],
            sz: vec![(1030, 4000e8), (1500, 10000e8)],
        };
        let m = compute_turnover_metrics(
            &[(1030, 4500e8)],
            &[(1030, 4500e8)],
            &[incomplete, complete],
            1030,
        );
        // 仅 complete 生效（占比 8000/20000 = 0.40）-> 9000 / 0.40 = 22500 亿
        assert!((m.estimated.unwrap() - 22500e8).abs() < 1.0);

        // 实时快照领先于分时导致 realtime > estimated 时，兜底抬到 realtime 防止倒挂
        assert_eq!(reconcile_estimated_turnover(Some(18000e8), 18200e8), Some(18200e8));
        assert_eq!(reconcile_estimated_turnover(Some(21000e8), 18200e8), Some(21000e8));
        assert_eq!(reconcile_estimated_turnover(None, 18200e8), None);
    }

    #[test]
    fn count_parses_int_and_float() {
        assert_eq!(parse_count(Some(&serde_json::json!(1313))), 1313);
        assert_eq!(parse_count(Some(&serde_json::json!(1313.0))), 1313);
        assert_eq!(parse_count(Some(&serde_json::json!("x"))), 0);
        assert_eq!(parse_count(None), 0);
    }

    #[test]
    fn tencent_turnover_parses_exact_yuan_and_falls_back_to_wan() {
        let mut sh = vec!["0"; 38];
        sh[35] = "3629.10/558403534/851878483470";
        sh[37] = "85187848";
        let mut sz = vec!["0"; 38];
        sz[35] = "2037.67/613735966/";
        sz[37] = "86233479";
        let body = format!(
            "v_sh000001=\"{}\";\nv_sz399106=\"{}\";",
            sh.join("~"),
            sz.join("~"),
        );
        let total = parse_tencent_turnover(&body);
        assert!((total - (851_878_483_470.0 + 862_334_790_000.0)).abs() < 1.0);
    }
}
