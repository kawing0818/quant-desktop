// crates/quant-core/src/domain/mod.rs
use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::strategy::StockPosition;

/// Canonical symbol map key across desktop & server caches (`"{market}:{code}"`).
#[inline]
pub fn sym_key(market: &str, code: &str) -> String {
    format!("{}:{}", market, code)
}

// Note: market is stored as a String (e.g. "CN", "HK", "US") in Quote/IndexQuote
// rather than using a typed enum, to keep the IPC boundary simple.

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quote {
    pub code: String,
    pub market: String,
    pub name: String,
    pub price: f64,
    pub change: f64,
    pub change_pct: f64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub volume: u64,
    pub turnover: f64,
    pub turnover_rate: Option<f64>,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexQuote {
    pub code: String,
    pub name: String,
    pub price: f64,
    pub change: f64,
    pub change_pct: f64,
    pub volume: u64,
    pub turnover: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Depth {
    pub code: String,
    pub bids: Vec<Level>,
    pub asks: Vec<Level>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Level {
    pub price: f64,
    pub volume: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinuteData {
    /// 分钟时间戳 `YYYY-MM-DD HH:mm`。日期不可省：分时接口返回的是「最近 N 根」
    /// 滚动窗口，盘中必然跨交易日，前端据此切出当日分时（见 src/utils/minuteBars.ts）。
    pub time: String,
    pub price: f64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub volume: u64,
    pub avg_price: f64,
    /// 指数领先指标（不含加权等权黄线）；仅 A 股指数实时分时在数据源可用时填充。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leading_price: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KLineData {
    pub date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: u64,
    pub turnover: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockBrief {
    pub code: String,
    pub market: String,
    pub name: String,
    /// Security category: "GP-A" (A股), "GP-B" (B股), "ETF", "LOF", "ZS" (指数).
    pub category: String,
}

/// 单个板块(行业/概念)的涨跌排名条目
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SectorItem {
    /// 板块代码(新浪行业为 `hangye_ZA01` 之类,东财概念为 `BKxxxx`)
    pub code: String,
    /// 板块名称
    pub name: String,
    /// 板块涨跌幅(%)
    pub change_pct: f64,
    /// 领涨股名称(可选)—— 板块内涨幅最高的成分股
    pub leader_name: Option<String>,
    /// 领涨股涨跌幅(%)(可选)
    pub leader_pct: Option<f64>,
    /// 领跌股名称(可选)—— 板块内跌幅最深的成分股。跌幅榜用它,见 `parse_clist`
    pub laggard_name: Option<String>,
    /// 领跌股涨跌幅(%)(可选)
    pub laggard_pct: Option<f64>,
}

/// 市场概览聚合数据(总成交额 + 涨跌家数 + 板块排名)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketOverview {
    /// 沪深两市总成交额(元),来自 cache 指数 turnover 相加
    pub turnover: f64,
    /// 较上一交易日**同一时点**的两市成交额增量(元):正=放量,负=缩量。
    /// 盘前、休市、数据缺失时为 None —— 界面据此隐藏,而不是显示成 0(那会被读成持平)。
    pub turnover_delta: Option<f64>,
    /// 盘中预计全天成交额(元)：基于近多个交易日同分钟累计占比推算。
    /// 盘前、收盘后（15:00 及以后）、休市或数据缺失时为 None —— 界面据此隐藏。
    #[serde(default)]
    pub estimated_turnover: Option<f64>,
    /// 上涨家数(沪深京三市)
    pub up: u32,
    /// 下跌家数(沪深京三市)
    pub down: u32,
    /// 平盘家数(沪深京三市)
    pub flat: u32,
    /// 行业板块排名(按涨/跌方向排序后的前 N)
    pub industry: Vec<SectorItem>,
    /// 概念板块排名(按涨/跌方向排序后的前 N)
    pub concept: Vec<SectorItem>,
}

/// 市场概览轻量汇总(供行情条展示，不含行业/概念板块榜单)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketSummary {
    pub turnover: f64,
    pub turnover_delta: Option<f64>,
    #[serde(default)]
    pub estimated_turnover: Option<f64>,
    pub up: u32,
    pub down: u32,
    pub flat: u32,
}

/// 单分钟的今昨累计成交对比点（由腾讯分时/五日分时构造）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeComparePoint {
    /// 北京时间分钟刻度 `HHMM`（例如 `930`、`1130`、`1500`）
    pub hhmm: u32,
    /// 今日截至该分钟的累计成交量（股）
    pub today_volume: u64,
    /// 上一交易日截至同一分钟的累计成交量（股）
    pub prev_volume: u64,
    /// 近 5 个交易日（含今日，即今 + 前 4 日同期）截至该分钟的平均累计成交量（股）；历史不足 4 个交易日时为 None
    #[serde(default)]
    pub avg5_volume: Option<u64>,
    /// 今日截至该分钟的累计成交额（元）；北交所等无成交额字段的标的为 None
    pub today_turnover: Option<f64>,
    /// 上一交易日截至同一分钟的累计成交额（元）
    pub prev_turnover: Option<f64>,
}

/// 单只股票/指数的「今昨成交比」完整分时对比数据。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeCompareData {
    /// 当前对比日 `YYYY-MM-DD`（与分时图当前展示的交易日对应）
    pub date: String,
    /// 基准上一交易日 `YYYY-MM-DD`
    pub prev_date: String,
    /// `date` 是否为今日（UTC+8）
    pub is_today: bool,
    /// 按时间升序的同分钟对比序列（09:30–15:00）
    pub points: Vec<VolumeComparePoint>,
    /// 最新同分钟的成交额增量（元：正=放量，负=缩量）；无成交额数据时为 None
    pub latest_turnover_delta: Option<f64>,
    /// 最新同分钟的今/昨成交量比值；昨日同期为 0 时为 None
    pub latest_volume_ratio: Option<f64>,
    /// 最新同分钟的今日累计成交额（元）
    pub latest_today_turnover: Option<f64>,
    /// 最新同分钟的昨日同期累计成交额（元）
    pub latest_prev_turnover: Option<f64>,
}

/// 单只标的的轻量放量/缩量资金摘要（供行情条批量展示）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolTurnoverDelta {
    /// 较昨日同期的成交额增量（元：正=放量，负=缩量）；无成交额或盘前未开盘为 None
    pub turnover_delta: Option<f64>,
    /// 今/昨同期成交量比值；昨日为 0 或盘前未开盘为 None
    pub volume_ratio: Option<f64>,
    /// 是否包含有效成交额口径（北交所为 false，前端据此回退展示量比）
    pub has_turnover: bool,
}

// ── Swing Strength Radar & Market Benchmark Curve ──

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RadarPhase {
    Early,
    Intraday,
    Late,
    #[default]
    Closed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadarBaseline {
    pub sample_days: u16,
    pub sigma_stock: f64,
    pub sigma_market: f64,
    pub beta: f64,
    pub sigma_alpha: f64,
    pub atr_pct: f64,
    #[serde(default)]
    pub prev_close: Option<f64>,
    #[serde(default)]
    pub ma5: Option<f64>,
    #[serde(default)]
    pub ma10: Option<f64>,
    #[serde(default)]
    pub ma20: Option<f64>,
    #[serde(default)]
    pub ma20_slope_pct: Option<f64>,
    #[serde(default)]
    pub vol_ma5: Option<f64>,
    #[serde(default)]
    pub rs20_p75: Option<f64>,
    #[serde(default)]
    pub rs20_p20: Option<f64>,
    #[serde(default)]
    pub rs5_p78: Option<f64>,
    #[serde(default)]
    pub ind_corr: Option<f64>,
    #[serde(default)]
    pub sigma_industry: Option<f64>,
    #[serde(default)]
    pub sigma_ex_industry: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadarLiveContext {
    #[serde(default)]
    pub phase: RadarPhase,
    #[serde(default)]
    pub allow_sector_lag: bool,
    #[serde(default)]
    pub vol_progress: f64,
    #[serde(default)]
    pub volume_ratio: Option<f64>,
    #[serde(default)]
    pub vwap: Option<f64>,
    #[serde(default)]
    pub bar_pos: Option<f64>,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub high: Option<f64>,
    #[serde(default)]
    pub low: Option<f64>,
    #[serde(default)]
    pub volume: Option<f64>,
    #[serde(default)]
    pub market_up: u32,
    #[serde(default)]
    pub market_down: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrengthRadarKind {
    CounterStrong,  // 逆势抗跌
    StrongPullback, // 回踩企稳 / 回调观察
    SectorLag,      // 强板掉队
    SectorLead,     // 主线共振
    SustainedWeak,  // 持续偏弱
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockStrengthRadar {
    pub code: String,
    pub market: String,
    /// `None` 表示当前随大流/无明显异动，界面保持安静不打扰
    pub kind: Option<StrengthRadarKind>,
    /// 状态文案：逆势抗跌 / 回踩企稳 / 回调观察 / 强板掉队 / 主线共振 / 持续偏弱 / ""
    pub label: String,
    /// 视觉语义色：up / opportunity / neutral / down / weak / ""
    pub tone: String,
    /// 副行左侧简短上下文标签（如 "领先" / "加权" / "创业板" / "电池"）
    pub short_tag: String,
    /// 副行右侧单一核心支撑指标（如 "α+1.8%" / "20日+9.2%" / "板+3.1%" / "20日-6.8%"）
    pub metric_text: String,
    /// 一句话交易依据（供悬浮或轻点查看）
    pub reason: String,
    /// 排序优先级：6=逆势抗跌, 5=回踩企稳, 4=强板掉队, 3=主线共振, 2=回调观察, 1=持续偏弱, 0=无
    pub priority: u8,
    /// 原始多周期与基准数值，供前端结合 2s 实时报价在本地重算今日状态与 tooltip
    pub industry_name: Option<String>,
    pub used_leading: bool,
    pub market_d1: Option<f64>,
    pub market_d5: Option<f64>,
    pub market_d20: Option<f64>,
    pub industry_d1: Option<f64>,
    pub industry_d5: Option<f64>,
    pub industry_d20: Option<f64>,
    pub stock_d1: Option<f64>,
    pub stock_d5: Option<f64>,
    pub stock_d20: Option<f64>,
    #[serde(default)]
    pub phase: RadarPhase,
    #[serde(default)]
    pub benchmark_code: String,
    #[serde(default)]
    pub benchmark_name: String,
    #[serde(default)]
    pub baseline: Option<RadarBaseline>,
    #[serde(default)]
    pub live_ctx: Option<RadarLiveContext>,
    #[serde(default)]
    pub volume_ratio: Option<f64>,
    #[serde(default)]
    pub alpha_d1: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkIntradayCurve {
    pub id: String,
    pub name: String,
    pub date: String,
    pub pre_close: f64,
    pub points: Vec<(String, f64)>,
}

// ── Structured Error Type ──

/// Unified application error type replacing ad-hoc String errors.
/// Implements `Display` via `thiserror` so `.to_string()` produces
/// user-facing messages suitable for the Tauri IPC boundary.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("网络请求失败 ({origin}): {message}")]
    Network {
        origin: String,
        message: String,
    },

    #[error("不支持的操作: {0}")]
    Unsupported(String),

    #[error("数据解析失败 ({origin}): {message}")]
    Parse {
        origin: String,
        message: String,
    },
}

impl AppError {
    /// Convenience: create a network error with origin label
    pub fn network(origin: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Network {
            origin: origin.into(),
            message: message.into(),
        }
    }

    /// Convenience: create a parse error with origin label
    pub fn parse(origin: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Parse {
            origin: origin.into(),
            message: message.into(),
        }
    }
}

/// Update check result returned to frontend
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub release_date: String,
    pub notes: String,
    pub release_url: String,
    pub download_size: Option<u64>,
}

/// Historical single-day intraday minute bars (1-min or 5-min fallback).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoricalMinuteData {
    pub code: String,
    pub market: String,
    pub date: String,           // "YYYY-MM-DD"
    pub prev_close: Option<f64>,
    pub interval_minutes: u32,  // 1 or 5
    pub source: String,         // "archive" | "tencent" | "tdx" | "tdx_5m" | "mairui" | "tushare"
    pub bars: Vec<MinuteData>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_compare: Option<VolumeCompareData>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchItem {
    pub id: i64,
    pub code: String,
    pub market: String,
    pub name: String,
    pub added_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchGroup {
    pub id: i64,
    pub name: String,
    pub sort_order: i32,
    pub created_at: String,
    /// 组内成员的自选 id,按组内顺序。由 `get_watchlist_snapshot` 填充;
    /// `get_watch_groups` 单独调用时为空数组。
    pub watch_ids: Vec<i64>,
}

/// 自选表一次拉全的状态。分组标签栏切换因此是纯本地过滤，无需再往返 IPC。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchlistSnapshot {
    pub items: Vec<WatchItem>,
    pub groups: Vec<WatchGroup>,
    pub default_group_id: i64,
}

// ── Cross-Device Cloud Sync Payload ──

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWatchItem {
    pub code: String,
    pub market: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWatchGroup {
    pub name: String,
    pub sort_order: i32,
    /// Ordered list of `(code, market)` pairs belonging to this group.
    pub members: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWatchlist {
    #[serde(default)]
    pub items: Vec<SyncWatchItem>,
    #[serde(default)]
    pub groups: Vec<SyncWatchGroup>,
}

/// Cloud sync snapshot payload shared between desktop client and self-hosted server.
///
/// JSON layout uses `/watchlist/items`, `/watchlist/groups`, `/settings`, and optional `/positions`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncPayload {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub watchlist: SyncWatchlist,
    #[serde(default)]
    pub settings: HashMap<String, String>,
    /// Stock cost-basis & stop-loss/take-profit overrides. `None` when omitted by legacy snapshots
    /// (desktop pull must not overwrite local positions in that case).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub positions: Option<Vec<StockPosition>>,
}

impl Default for SyncPayload {
    fn default() -> Self {
        Self {
            schema_version: default_schema_version(),
            watchlist: SyncWatchlist::default(),
            settings: HashMap::new(),
            positions: None,
        }
    }
}

impl SyncPayload {
    /// Parse a JSON snapshot flexibly, supporting both standard `/watchlist/{items,groups}`
    /// and legacy top-level `{items,groups}` layouts, as well as partial/missing fields.
    pub fn from_json_value_compat(val: &serde_json::Value) -> Self {
        let Some(obj) = val.as_object() else { return Self::default() };
        let non_empty_market = |v: Option<&serde_json::Value>| {
            v.and_then(|m| m.as_str()).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("CN").to_string()
        };

        let items = val.pointer("/watchlist/items").or_else(|| obj.get("items"))
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|v| {
                let code = v.get("code")?.as_str()?.trim();
                (!code.is_empty()).then(|| SyncWatchItem {
                    code: code.to_string(),
                    market: non_empty_market(v.get("market")),
                    name: v.get("name").and_then(|n| n.as_str()).unwrap_or(code).to_string(),
                })
            }).collect())
            .unwrap_or_default();

        let groups = val.pointer("/watchlist/groups").or_else(|| obj.get("groups"))
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().enumerate().filter_map(|(idx, g)| {
                let name = g.get("name")?.as_str()?.trim();
                if name.is_empty() { return None; }
                let sort_order = g.get("sort_order").and_then(|n| n.as_i64()).unwrap_or(idx as i64) as i32;
                let members = g.get("members").and_then(|m| m.as_array()).map(|m_arr| {
                    m_arr.iter().filter_map(|pair| {
                        let t = pair.as_array()?;
                        let code = t.first()?.as_str()?.trim();
                        (!code.is_empty()).then(|| (code.to_string(), non_empty_market(t.get(1))))
                    }).collect()
                }).unwrap_or_default();
                Some(SyncWatchGroup { name: name.to_string(), sort_order, members })
            }).collect())
            .unwrap_or_default();

        let settings = obj.get("settings").and_then(|s| s.as_object())
            .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect())
            .unwrap_or_default();

        let positions = obj.get("positions").and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|v| serde_json::from_value::<StockPosition>(v.clone()).ok())
                .filter(|p| !p.code.trim().is_empty() && p.cost_price.is_finite() && p.cost_price > 0.0)
                .collect()
        });

        Self {
            schema_version: obj.get("schema_version").and_then(|v| v.as_u64()).map(|v| v as u32).unwrap_or_else(default_schema_version),
            watchlist: SyncWatchlist { items, groups },
            settings,
            positions,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sym_key_uses_market_colon_code_order() {
        assert_eq!(sym_key("CN", "sh600519"), "CN:sh600519");
    }

    #[test]
    fn sync_payload_compat_parses_modern_layout() {
        let raw = serde_json::json!({
            "schema_version": 2,
            "watchlist": {
                "items": [
                    { "code": " sh600519 ", "market": "CN", "name": "贵州茅台" },
                    { "code": "", "market": "CN", "name": "invalid" }
                ],
                "groups": [
                    { "name": "核心", "sort_order": 3, "members": [["sh600519", "CN"]] }
                ]
            },
            "settings": { "theme": "dark", "ignored_num": 42 },
            "positions": [
                { "code": "sh600519", "market": "CN", "cost_price": 1500.0 },
                { "code": "sz000001", "market": "CN", "cost_price": -1.0 }
            ]
        });
        let p = SyncPayload::from_json_value_compat(&raw);
        assert_eq!(p.schema_version, 2);
        assert_eq!(p.watchlist.items.len(), 1);
        assert_eq!(p.watchlist.items[0].code, "sh600519");
        assert_eq!(p.watchlist.groups.len(), 1);
        assert_eq!(p.watchlist.groups[0].sort_order, 3);
        assert_eq!(p.settings.get("theme").map(String::as_str), Some("dark"));
        assert!(!p.settings.contains_key("ignored_num"));
        let pos = p.positions.expect("positions should be Some");
        assert_eq!(pos.len(), 1);
        assert_eq!(pos[0].code, "sh600519");
        assert_eq!(pos[0].updated_at, "");
    }

    #[test]
    fn sync_payload_compat_parses_legacy_top_level_and_missing_fields() {
        let legacy = serde_json::json!({
            "items": [{ "code": "sz300750", "name": "宁德时代" }],
            "groups": [{ "name": "新能源", "members": [["sz300750"]] }]
        });
        let p = SyncPayload::from_json_value_compat(&legacy);
        assert_eq!(p.schema_version, 1);
        assert_eq!(p.watchlist.items.len(), 1);
        assert_eq!(p.watchlist.items[0].market, "CN");
        assert_eq!(p.watchlist.groups[0].members, vec![("sz300750".to_string(), "CN".to_string())]);
        assert!(p.positions.is_none());

        let empty = SyncPayload::from_json_value_compat(&serde_json::json!(null));
        assert_eq!(empty, SyncPayload::default());
        assert!(empty.positions.is_none());
    }
}
