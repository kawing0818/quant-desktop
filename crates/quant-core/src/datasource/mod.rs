use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use reqwest::Client;
use crate::domain::*;
use crate::domain::AppError;

// ── Shared HTTP Client ──
// A single reqwest::Client shared across all data source adapters.
// Client::clone() is a shallow copy — the connection pool, TLS config,
// and timeout are all shared by every clone.

static SHARED_CLIENT: OnceLock<Client> = OnceLock::new();

/// Get or initialize the shared reqwest::Client.
/// All adapters should call this and clone the handle.
///
/// `.no_proxy()` 是刻意的：这个 client 只访问境内行情接口，它们全在
/// `detect_and_set_proxy` 的 `NO_PROXY` 名单里。关掉代理自动探测后，
/// client 何时构造就不再影响它读到什么代理环境变量 —— 启动顺序可以自由调整。
/// 需要走代理的请求（更新检查）由 updater 插件自己的 client 负责。
pub fn shared_client() -> &'static Client {
    SHARED_CLIENT.get_or_init(|| {
        Client::builder()
            .no_proxy()
            // 东财板块域名的 IPv6 会在 TLS 阶段被掐断，见 `dns`。
            .dns_resolver(std::sync::Arc::new(dns::Ipv4FirstResolver))
            .timeout(Duration::from_secs(10))
            .user_agent(concat!(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) ",
                "AppleWebKit/537.36 (KHTML, like Gecko) ",
                "Chrome/131.0.0.0 Safari/537.36"
            ))
            .pool_max_idle_per_host(10)
            .build()
            .expect("Failed to build shared reqwest Client — TLS backend may be missing")
    })
}

// ── Shared constants across data source adapters ──

/// 指数候选池 —— 顶部指数区里用户可以勾选的**全集**(顺序即设置页「可添加」区的展示顺序)。
///
/// 两个适配器都按这个串批量请求(单次 HTTP),前端再按 `index_codes` 设置过滤排序。
/// 为什么不做成「后端只拉用户选中的那几个」:
/// - 请求本来就是一次批量调用,多带 7 个代码只是响应里多几行文本,开销可忽略;
/// - 全量数据常驻缓存后,用户在设置页勾一个指数**当场**就能看到它出现在顶栏,
///   不必等下一轮轮询(盘中 2 秒、休市可达 30 秒)。
///
/// 新增代码必须在**腾讯与新浪两套接口上都实测有数据**再往里加 —— 两边的指数格式
/// 不同(腾讯 `s_` 简版 11 字段 / 新浪剥掉 `s_` 走股票格式 30+ 字段),一个能取到
/// 不代表另一个也能。已实测(2026-11):下列 16 个双源均可用(中证A500 与 深证100
/// 为本轮新增,代码 `sh000510` / `sz399330`,两源名称与量额一致)。
pub const INDEX_CODES: &str = concat!(
    "s_sh000001,s_sz399001,s_sz399006,s_sh000688,s_sh000698,s_sh000905,s_sh000680,",
    "s_sh000016,s_sh000300,s_sh000852,s_sh000906,s_bj899050,s_sz399106,s_sz399005,",
    "s_sh000510,s_sz399330"
);

/// 指数候选池的代码与中文名，供设置页的候选列表展示。
///
/// 为什么名字要在后端写死一份:指数名来自行情响应而不是代码本身，设置页在用户
/// 尚未选中该指数时拿不到它的名字。若前端再抄一份字面量，就会出现「改了候选池
/// 但设置页还显示旧列表」的漂移 —— 放在这里由 `index_pool_names_match_codes`
/// 测试与 `INDEX_CODES` 对齐差异。
///
/// 顺序即设置页「可添加」区的展示顺序。
pub const INDEX_POOL_NAMES: &[(&str, &str)] = &[
    ("s_sh000001", "上证指数"),
    ("s_sz399001", "深证成指"),
    ("s_sz399006", "创业板指"),
    ("s_sh000688", "科创50"),
    ("s_sh000698", "科创100"),
    ("s_sh000905", "中证500"),
    ("s_sh000680", "科创综指"),
    ("s_sh000016", "上证50"),
    ("s_sh000300", "沪深300"),
    ("s_sh000852", "中证1000"),
    ("s_sh000906", "中证800"),
    ("s_bj899050", "北证50"),
    ("s_sz399106", "深证综指"),
    ("s_sz399005", "中小100"),
    ("s_sh000510", "中证A500"),
    ("s_sz399330", "深证100"),
];

/// 指数区默认勾选的指数,即 1.5.x 版本硬编码的那 7 个。
/// 与 `db::DEFAULT_INDEX_CODES_JSON` 是同一份数据的两种写法,由
/// `default_index_codes_match_datasource` 测试保证不会漂移。
pub const DEFAULT_INDEX_CODES: &[&str] = &[
    "s_sh000001", // 上证指数
    "s_sz399001", // 深证成指
    "s_sz399006", // 创业板指
    "s_sh000688", // 科创50
    "s_sh000698", // 科创100
    "s_sh000905", // 中证500
    "s_sh000680", // 科创综指
];

// ── Data Normalization ──

/// 成交量归一化: 手 → 股 (×100)
pub const VOLUME_HANDS_TO_SHARES: u64 = 100;

/// 成交额归一化: 万元 → 元 (×10000)
pub const TURNOVER_WAN_TO_YUAN: f64 = 10000.0;

/// 将成交量从手转换为股
#[inline]
pub fn normalize_volume(volume_hands: u64) -> u64 {
    volume_hands * VOLUME_HANDS_TO_SHARES
}

/// 将成交额从万元转换为元
#[inline]
pub fn normalize_turnover(turnover_wan: f64) -> f64 {
    turnover_wan * TURNOVER_WAN_TO_YUAN
}

/// Derive a display category from a full CN symbol (sh/sz/bj + 6-digit code),
/// following the A-share code-assignment convention:
///   sh 0xxxxx → 指数 (上证/中证);  sh 5xxxxx → ETF;  sh 6xxxxx → A股;  sh 9xxxxx → B股
///   sz 399xxx → 指数 (深证);      sz 159xxx → ETF; sz 16xxxx → LOF;  sz 2xxxxx → B股;  其余 → A股
///   bj 899xxx → 指数 (北证50 等);  其余 bj → 北交所 A股
/// Returns "" for symbols without a CN exchange prefix (HK/US etc.).
pub fn cn_category(full_code: &str) -> &'static str {
    if full_code.starts_with("sh") {
        let code = &full_code[2..];
        if code.starts_with('0') {
            return "ZS";
        }
        if code.starts_with('5') {
            return "ETF";
        }
        if code.starts_with('9') {
            return "GP-B";
        }
        return "GP-A";
    }
    if full_code.starts_with("sz") {
        let code = &full_code[2..];
        if code.starts_with("39") {
            return "ZS";
        }
        if code.starts_with("159") {
            return "ETF";
        }
        if code.starts_with("16") {
            return "LOF";
        }
        if code.starts_with('2') {
            return "GP-B";
        }
        return "GP-A";
    }
    if full_code.starts_with("bj") {
        let code = &full_code[2..];
        if code.starts_with("899") {
            return "ZS";
        }
        return "GP-A";
    }
    ""
}

/// Normalize a CN symbol: trims whitespace, strips `s_`, preserves `sh`/`sz`/`bj`,
/// and prefixes 6-digit bare codes with `sh` (`6`/`5`/`9`) or `sz`.
pub(super) fn normalize_cn_code(code: &str, market: &str) -> Option<String> {
    let s = code.trim();
    if market != "CN" || s.is_empty() {
        return None;
    }
    let s = s.strip_prefix("s_").unwrap_or(s);
    if s.starts_with("sh") || s.starts_with("sz") || s.starts_with("bj") {
        return Some(s.to_string());
    }
    if s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()) {
        let pfx = if matches!(s.as_bytes()[0], b'6' | b'5' | b'9') { "sh" } else { "sz" };
        return Some(format!("{pfx}{s}"));
    }
    None
}

/// Normalize a CN symbol, falling back to `code` verbatim for non-CN/unrecognized inputs.
pub(super) fn resolve_cn_symbol(code: &str, market: &str) -> String {
    normalize_cn_code(code, market).unwrap_or_else(|| code.to_string())
}

/// Split an exchange-prefixed CN symbol into `(prefix, 6_digit_code)`.
pub(super) fn split_cn_code(full: &str) -> Option<(&str, &str)> {
    let (pfx, digits) = full.get(..2).zip(full.get(2..))?;
    (matches!(pfx, "sh" | "sz" | "bj")
        && digits.len() == 6
        && digits.bytes().all(|b| b.is_ascii_digit()))
    .then_some((pfx, digits))
}

/// Extract `(var_name, quoted_payload)` from a `prefix<var>="payload"` line.
pub(super) fn split_js_assignment<'a>(line: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    let eq = line.find('=')?;
    let name = line[..eq].strip_prefix(prefix)?;
    let start = line[eq + 1..].find('"')? + eq + 2;
    let end = line[start..].find('"')?;
    Some((name, &line[start..start + end]))
}

/// Extract the quoted string immediately following `marker` (e.g. `"v_hint=\""`).
pub(super) fn extract_js_quoted<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    let after = text.find(marker)? + marker.len();
    let end = text[after..].find('"')?;
    Some(&text[after..after + end])
}

/// Bounded in-memory TTL cache with poison-safe locking and oldest-entry eviction.
pub(super) struct TtlCache<V> {
    max: usize,
    inner: Mutex<HashMap<String, (Instant, V)>>,
}

impl<V: Clone> TtlCache<V> {
    pub(super) fn new(max: usize) -> Self {
        Self { max, inner: Mutex::new(HashMap::new()) }
    }

    pub(super) fn get(&self, key: &str, ttl: Duration) -> Option<V> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.get(key).filter(|(ts, _)| ts.elapsed() < ttl).map(|(_, v)| v.clone())
    }

    pub(super) fn get_with_stale(&self, key: &str, ttl: Duration) -> (Option<V>, Option<V>) {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match g.get(key) {
            Some((ts, v)) if ts.elapsed() < ttl => (Some(v.clone()), Some(v.clone())),
            Some((_, v)) => (None, Some(v.clone())),
            None => (None, None),
        }
    }

    pub(super) fn insert(&self, key: String, value: V) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.len() >= self.max && !g.contains_key(&key) {
            if let Some(old) = g.iter().min_by_key(|(_, (ts, _))| *ts).map(|(k, _)| k.clone()) {
                g.remove(&old);
            }
        }
        g.insert(key, (Instant::now(), value));
    }

    pub(super) fn remove(&self, key: &str) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
    }
}

/// 将图表周期字符串映射为分钟跨度（仅分钟周期返回 Some）。
/// 用于区分分钟 K 线与日/周/月 K 线。
pub fn minute_span(period: &str) -> Option<u32> {
    match period {
        "1min" => Some(1),
        "5min" => Some(5),
        "15min" => Some(15),
        "30min" => Some(30),
        "60min" => Some(60),
        _ => None,
    }
}

/// Abstract data source trait — all market data adapters implement this
#[async_trait]
pub trait DataSource: Send + Sync {
    /// Unique identifier for this data source
    fn name(&self) -> &str;

    /// Human-readable display name
    fn display_name(&self) -> &str;

    /// Fetch real-time quotes (batch)
    async fn fetch_realtime(
        &self,
        codes: &[String],
        market: &str,
    ) -> Result<Vec<Quote>, AppError>;

    /// Fetch major indices
    async fn fetch_indices(&self) -> Result<Vec<IndexQuote>, AppError>;

    /// Search stocks (exact 6-digit CN lookup via `fetch_realtime` by default).
    async fn search(
        &self,
        keyword: &str,
        market: &str,
    ) -> Result<Vec<StockBrief>, AppError> {
        let trimmed = keyword.trim();
        if trimmed.len() == 6 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
            if let Some(q) = self
                .fetch_realtime(&[trimmed.to_string()], market)
                .await?
                .into_iter()
                .find(|q| !q.name.is_empty())
            {
                let category = cn_category(&q.code).to_string();
                return Ok(vec![StockBrief {
                    code: q.code,
                    market: q.market,
                    name: q.name,
                    category,
                }]);
            }
        }
        Ok(vec![])
    }

    /// Fetch 5-level depth (bid/ask order book)
    async fn fetch_depth(
        &self,
        code: &str,
        market: &str,
    ) -> Result<crate::domain::Depth, AppError>;

    /// Fetch intraday minute data for charting
    async fn fetch_minute_data(
        &self,
        code: &str,
        market: &str,
    ) -> Result<Vec<crate::domain::MinuteData>, AppError>;

    /// Fetch K-line data for charting (daily/weekly/monthly)
    /// - `end_date`: None → latest data; Some("YYYY-MM-DD") → data up to and including this date
    /// - `count`: None → default 200; Some(n) → return at most n bars
    async fn fetch_kline(
        &self,
        code: &str,
        market: &str,
        period: &str,
        end_date: Option<&str>,
        count: Option<u32>,
    ) -> Result<Vec<crate::domain::KLineData>, AppError>;
}

/// Data source manager — registration, switching, unified dispatch
pub struct DataSourceManager {
    /// Registered sources in insertion order (deterministic for UI dropdowns & fallback order).
    sources: Vec<Box<dyn DataSource>>,
    active: RwLock<String>,
    pub wakeup: Notify,
}

impl DataSourceManager {
    pub fn new() -> Self {
        Self {
            sources: Vec::new(),
            active: RwLock::new(String::new()),
            wakeup: Notify::new(),
        }
    }

    /// Register a data source. First registered source becomes active automatically.
    /// Re-registering an existing name replaces it in place without changing order.
    pub fn register(&mut self, source: Box<dyn DataSource>) {
        let name = source.name().to_string();
        if self.sources.is_empty() {
            *self.active.write().unwrap_or_else(|e| e.into_inner()) = name.clone();
        }
        if let Some(existing) = self.sources.iter_mut().find(|s| s.name() == name) {
            *existing = source;
        } else {
            self.sources.push(source);
        }
    }

    fn contains(&self, name: &str) -> bool {
        self.sources.iter().any(|s| s.name() == name)
    }

    /// Switch the active data source (notifies the scheduler to refresh immediately).
    pub fn set_active(&self, name: &str) -> Result<(), String> {
        if self.contains(name) {
            *self.active.write().unwrap_or_else(|e| e.into_inner()) = name.to_string();
            log::info!("Data source switched to: {}", name);
            self.wakeup.notify_one();
            Ok(())
        } else {
            log::warn!("Attempted to switch to unregistered data source: {}", name);
            Err(format!("Data source '{}' is not registered", name))
        }
    }

    /// Set the active data source WITHOUT notifying the scheduler.
    /// Used during initial setup — the scheduler's main loop will pick up
    /// the correct source on its first tick without a duplicate wakeup fetch.
    pub fn set_active_initial(&self, name: &str) -> Result<(), String> {
        if self.contains(name) {
            *self.active.write().unwrap_or_else(|e| e.into_inner()) = name.to_string();
            log::info!("Data source set (initial): {}", name);
            Ok(())
        } else {
            log::warn!("Attempted to set unregistered data source: {}", name);
            Err(format!("Data source '{}' is not registered", name))
        }
    }

    /// Get the name of the currently active data source
    pub fn active_name(&self) -> String {
        self.active.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Get a reference to the currently active data source.
    /// Returns None if no source is registered (shouldn't happen after setup).
    pub fn active_source(&self) -> Option<&dyn DataSource> {
        let name = self.active.read().unwrap_or_else(|e| e.into_inner());
        self.sources
            .iter()
            .find(|s| s.name() == *name)
            .map(|s| s.as_ref())
    }

    /// Return all registered sources with the active source first, followed by remaining sources
    /// in registration order.
    pub fn sources_ordered(&self) -> Vec<(&str, &dyn DataSource)> {
        let active = self.active_name();
        let mut out = Vec::with_capacity(self.sources.len());
        if let Some(src) = self.sources.iter().find(|s| s.name() == active) {
            out.push((src.name(), src.as_ref()));
        }
        for src in &self.sources {
            if src.name() != active {
                out.push((src.name(), src.as_ref()));
            }
        }
        out
    }

    /// Fetch K-lines trying the active source first, then fallbacks in registration order.
    ///
    /// Keeps the longest result across sources and returns early as soon as a source yields
    /// at least `min_bars` bars. `on_error` receives `(source_name, is_active, error)`.
    #[allow(clippy::too_many_arguments)]
    pub async fn fetch_kline_with_fallback(
        &self,
        code: &str,
        market: &str,
        period: &str,
        end_date: Option<&str>,
        count: Option<u32>,
        min_bars: usize,
        mut on_error: impl FnMut(&str, bool, &AppError),
    ) -> Vec<KLineData> {
        let active = self.active_name();
        let mut best = Vec::new();
        for (name, source) in self.sources_ordered() {
            let is_active = name == active;
            match source
                .fetch_kline(code, market, period, end_date, count)
                .await
            {
                Ok(bars) => {
                    if bars.len() >= min_bars {
                        return bars;
                    }
                    if bars.len() > best.len() {
                        best = bars;
                    }
                }
                Err(e) => on_error(name, is_active, &e),
            }
        }
        best
    }

    /// Fetch intraday minute bars trying the active source first, then fallbacks in
    /// registration order. Returns the first non-empty response.
    pub async fn fetch_minute_with_fallback(
        &self,
        code: &str,
        market: &str,
        mut on_error: impl FnMut(&str, bool, &AppError),
    ) -> Vec<MinuteData> {
        let active = self.active_name();
        for (name, source) in self.sources_ordered() {
            let is_active = name == active;
            match source.fetch_minute_data(code, market).await {
                Ok(bars) if !bars.is_empty() => return bars,
                Ok(_) => {}
                Err(e) => on_error(name, is_active, &e),
            }
        }
        Vec::new()
    }

    /// Fetch intraday minute bars and (when `include_leading` & CN index) attach index leading
    /// prices concurrently.
    pub async fn fetch_intraday_with_leading(
        &self,
        code: &str,
        market: &str,
        leading_client: &leading::IndexLeadingClient,
        include_leading: bool,
        on_bar_error: impl FnMut(&str, bool, &AppError),
        mut on_leading_error: impl FnMut(&AppError),
    ) -> Vec<MinuteData> {
        let want_leading = include_leading && leading::is_cn_index(code, market);
        let fetch_bars = self.fetch_minute_with_fallback(code, market, on_bar_error);
        let fetch_leading = async {
            if !want_leading {
                return None;
            }
            match leading_client.fetch_leading(code, market).await {
                Ok(curve) => curve,
                Err(e) => {
                    on_leading_error(&e);
                    None
                }
            }
        };
        let (mut data, leading_curve) = tokio::join!(fetch_bars, fetch_leading);
        if let Some(curve) = leading_curve {
            leading::attach_leading_prices(&mut data, &curve);
        }
        data
    }

    /// List all registered data sources (id, display_name), in registration order
    pub fn list_sources(&self) -> Vec<(&str, &str)> {
        self.sources
            .iter()
            .map(|source| (source.name(), source.display_name()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minute_span_maps_known_periods() {
        assert_eq!(minute_span("1min"), Some(1));
        assert_eq!(minute_span("5min"), Some(5));
        assert_eq!(minute_span("15min"), Some(15));
        assert_eq!(minute_span("30min"), Some(30));
        assert_eq!(minute_span("60min"), Some(60));
        assert_eq!(minute_span("daily"), None);
        assert_eq!(minute_span("weekly"), None);
    }

    /// 候选池的代码表与名字表必须一一对应、且顺序一致 —— 设置页直接按下标
    /// 对应展示，错位会让「上证50」显示成别的指数。
    #[test]
    fn index_pool_names_match_codes() {
        let codes: Vec<&str> = INDEX_CODES.split(',').collect();
        let names: Vec<&str> = INDEX_POOL_NAMES.iter().map(|(c, _)| *c).collect();
        assert_eq!(codes, names, "INDEX_POOL_NAMES 的顺序与内容必须与 INDEX_CODES 一致");
        assert_eq!(codes.len(), 16);

        // 默认勾选的 7 个必须是候选池的子集，且保持原有先后
        for code in DEFAULT_INDEX_CODES {
            assert!(codes.contains(code), "默认指数 {} 不在候选池中", code);
        }
    }

    #[test]
    fn cn_category_classifies_cn_symbols() {        assert_eq!(cn_category("sh600519"), "GP-A");
        assert_eq!(cn_category("sz000001"), "GP-A");
        assert_eq!(cn_category("sz300750"), "GP-A");
        assert_eq!(cn_category("sh000852"), "ZS");
        assert_eq!(cn_category("sz399006"), "ZS");
        assert_eq!(cn_category("sh510050"), "ETF");
        assert_eq!(cn_category("sz159915"), "ETF");
        assert_eq!(cn_category("sz161725"), "LOF");
        assert_eq!(cn_category("sh900901"), "GP-B");
        assert_eq!(cn_category("bj920185"), "GP-A");
        assert_eq!(cn_category("bj899050"), "ZS");
        assert_eq!(cn_category(""), "");
    }

    /// 下拉框按注册顺序展示。`HashMap` 迭代顺序每个进程随机，曾经会让
    /// 「备用源」排到「主数据源」前面，且每次启动都可能换位置。
    #[test]
    fn list_sources_keeps_registration_order() {
        struct Dummy(&'static str, &'static str);

        #[async_trait]
        impl DataSource for Dummy {
            fn name(&self) -> &str {
                self.0
            }

            fn display_name(&self) -> &str {
                self.1
            }

            async fn fetch_realtime(
                &self,
                _codes: &[String],
                _market: &str,
            ) -> Result<Vec<Quote>, AppError> {
                Ok(vec![])
            }

            async fn fetch_indices(&self) -> Result<Vec<IndexQuote>, AppError> {
                Ok(vec![])
            }

            async fn search(
                &self,
                _keyword: &str,
                _market: &str,
            ) -> Result<Vec<StockBrief>, AppError> {
                Ok(vec![])
            }

            async fn fetch_depth(
                &self,
                code: &str,
                _market: &str,
            ) -> Result<crate::domain::Depth, AppError> {
                Ok(crate::domain::Depth {
                    code: code.to_string(),
                    bids: vec![],
                    asks: vec![],
                })
            }

            async fn fetch_minute_data(
                &self,
                _code: &str,
                _market: &str,
            ) -> Result<Vec<crate::domain::MinuteData>, AppError> {
                Ok(vec![])
            }

            async fn fetch_kline(
                &self,
                _code: &str,
                _market: &str,
                _period: &str,
                _end_date: Option<&str>,
                _count: Option<u32>,
            ) -> Result<Vec<crate::domain::KLineData>, AppError> {
                Ok(vec![])
            }
        }

        let mut manager = DataSourceManager::new();
        manager.register(Box::new(Dummy("tencent", "主数据源")));
        manager.register(Box::new(Dummy("sina", "备用源")));

        let names: Vec<&str> = manager
            .list_sources()
            .into_iter()
            .map(|(_, name)| name)
            .collect();
        assert_eq!(names, vec!["主数据源", "备用源"]);
    }

    #[tokio::test]
    async fn sources_ordered_and_fallback_helpers_work() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };

        struct StubSource {
            id: &'static str,
            kline_len: Option<usize>,
            minute_len: Option<usize>,
            calls: Arc<AtomicUsize>,
        }

        #[async_trait]
        impl DataSource for StubSource {
            fn name(&self) -> &str {
                self.id
            }
            fn display_name(&self) -> &str {
                self.id
            }
            async fn fetch_realtime(&self, _: &[String], _: &str) -> Result<Vec<Quote>, AppError> {
                Ok(vec![])
            }
            async fn fetch_indices(&self) -> Result<Vec<IndexQuote>, AppError> {
                Ok(vec![])
            }
            async fn search(&self, _: &str, _: &str) -> Result<Vec<StockBrief>, AppError> {
                Ok(vec![])
            }
            async fn fetch_depth(&self, code: &str, _: &str) -> Result<Depth, AppError> {
                Ok(Depth {
                    code: code.to_string(),
                    bids: vec![],
                    asks: vec![],
                })
            }
            async fn fetch_minute_data(&self, _: &str, _: &str) -> Result<Vec<MinuteData>, AppError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                match self.minute_len {
                    Some(n) => Ok((0..n)
                        .map(|i| MinuteData {
                            time: format!("2026-12-19 09:{:02}", 30 + i),
                            price: 10.0,
                            open: 10.0,
                            high: 10.0,
                            low: 10.0,
                            volume: 100,
                            avg_price: 10.0,
                            leading_price: None,
                        })
                        .collect()),
                    None => Err(AppError::network(self.id, "minute boom")),
                }
            }
            async fn fetch_kline(
                &self,
                _: &str,
                _: &str,
                _: &str,
                _: Option<&str>,
                _: Option<u32>,
            ) -> Result<Vec<KLineData>, AppError> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                match self.kline_len {
                    Some(n) => Ok((0..n)
                        .map(|i| KLineData {
                            date: format!("2026-01-{:02}", (i % 28) + 1),
                            open: 10.0,
                            high: 10.5,
                            low: 9.5,
                            close: 10.0,
                            volume: 100,
                            turnover: 1000.0,
                        })
                        .collect()),
                    None => Err(AppError::network(self.id, "kline boom")),
                }
            }
        }

        // 1. Active-first ordering after switching active source
        let c1 = Arc::new(AtomicUsize::new(0));
        let c2 = Arc::new(AtomicUsize::new(0));
        let c3 = Arc::new(AtomicUsize::new(0));
        let mut manager = DataSourceManager::new();
        manager.register(Box::new(StubSource { id: "s1", kline_len: Some(10), minute_len: None, calls: c1.clone() }));
        manager.register(Box::new(StubSource { id: "s2", kline_len: None, minute_len: Some(0), calls: c2.clone() }));
        manager.register(Box::new(StubSource { id: "s3", kline_len: Some(50), minute_len: Some(3), calls: c3.clone() }));
        manager.set_active_initial("s2").unwrap();

        let order: Vec<&str> = manager.sources_ordered().into_iter().map(|(n, _)| n).collect();
        assert_eq!(order, vec!["s2", "s1", "s3"]);

        // 2. Fallback keeps longest result when none hits min_bars (120)
        let mut errs = Vec::new();
        let bars = manager
            .fetch_kline_with_fallback("sh600519", "CN", "daily", None, Some(200), 120, |name, is_active, _| {
                errs.push((name.to_string(), is_active));
            })
            .await;
        assert_eq!(bars.len(), 50);
        assert_eq!(errs, vec![("s2".to_string(), true)]);
        assert_eq!(c1.load(Ordering::SeqCst), 1);
        assert_eq!(c2.load(Ordering::SeqCst), 1);
        assert_eq!(c3.load(Ordering::SeqCst), 1);

        // 3. Early exit once >= min_bars (s1 returns 10 >= 10, so s3 is NOT called)
        c1.store(0, Ordering::SeqCst);
        c2.store(0, Ordering::SeqCst);
        c3.store(0, Ordering::SeqCst);
        let bars_early = manager
            .fetch_kline_with_fallback("sh600519", "CN", "daily", None, Some(200), 10, |_, _, _| {})
            .await;
        assert_eq!(bars_early.len(), 10);
        assert_eq!(c2.load(Ordering::SeqCst), 1);
        assert_eq!(c1.load(Ordering::SeqCst), 1);
        assert_eq!(c3.load(Ordering::SeqCst), 0);

        // 4. Minute fallback skips empty active and returns first non-empty
        let mut min_errs = Vec::new();
        let mins = manager
            .fetch_minute_with_fallback("sh600519", "CN", |name, is_active, _| {
                min_errs.push((name.to_string(), is_active));
            })
            .await;
        assert_eq!(mins.len(), 3);
        assert_eq!(min_errs, vec![("s1".to_string(), false)]);
    }
}

mod dns;
mod headers;
mod tdx;

pub mod sina;
pub mod tencent;
pub mod market;
pub mod market_clock;
pub mod search;
pub mod volume_compare;
pub mod hist_minute;
pub mod leading;
pub mod board_strength;
pub mod board_trends;
