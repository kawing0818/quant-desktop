// src-tauri/src/domain/mod.rs
use serde::{Deserialize, Serialize};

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

// ── Structured Error Type ──

/// Unified application error type replacing ad-hoc String errors.
/// Implements `Display` via `thiserror` so `.to_string()` produces
/// user-facing messages suitable for the Tauri IPC boundary.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("数据库错误: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("网络请求失败 ({origin}): {message}")]
    Network {
        origin: String,
        message: String,
    },

    #[error("数据源不可用: {0}")]
    DataSourceUnavailable(String),

    #[error("不支持的操作: {0}")]
    Unsupported(String),

    #[error("未找到: {0}")]
    NotFound(String),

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
    /// 是否参与行情条（ticker 窗口）滚动播报。新行默认 true。
    pub ticker_enabled: bool,
    /// 行情条轮播位次。与分组无关 —— 播报范围是跨分组的扁平列表。
    pub ticker_order: i32,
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
