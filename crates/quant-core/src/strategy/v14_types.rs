use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

/// V14 策略档位（6 个经过完整 6 年回测封板的实盘配置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V14Tier {
    /// D5 纯国内超稳双核：60% V14(国债避险) + 40% 纯国内 6 只商品全天候（零海外 QDII，推荐默认）
    D5Dom60,
    /// D0d 纯国内进攻单核：100% V14(国债避险)，冲高复利、零海外 QDII
    D0dBond,
    /// D2 偏攻全球双核：70% V14(国债避险) + 30% 全球+商品 10 只全天候
    D2G70,
    /// D3 平衡全球双核：60% V14(国债避险) + 40% 全球+商品 10 只全天候
    D3G60,
    /// D4 极稳全球双核：50% V14(国债避险) + 50% 全球+商品 10 只全天候
    D4G50,
    /// D6 极稳纯国内双核：50% V14(国债避险) + 50% 纯国内 6 只商品全天候（零海外 QDII）
    D6Dom50,
}

impl Default for V14Tier {
    fn default() -> Self {
        Self::D5Dom60
    }
}

impl V14Tier {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::D5Dom60 => "d5_dom60",
            Self::D0dBond => "d0d_bond",
            Self::D2G70 => "d2_g70",
            Self::D3G60 => "d3_g60",
            Self::D4G50 => "d4_g50",
            Self::D6Dom50 => "d6_dom50",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::D5Dom60 => "纯国内双核 D5（推荐）",
            Self::D0dBond => "进攻单核 D0d",
            Self::D2G70 => "偏攻全球双核 D2",
            Self::D3G60 => "平衡全球双核 D3",
            Self::D4G50 => "极稳全球双核 D4",
            Self::D6Dom50 => "极稳纯国内 D6",
        }
    }

    /// 引擎 1（A 股 V14）目标权重（0.5 ~ 1.0）。
    pub fn stock_engine_weight(self) -> f64 {
        match self {
            Self::D0dBond => 1.00,
            Self::D2G70 => 0.70,
            Self::D5Dom60 | Self::D3G60 => 0.60,
            Self::D4G50 | Self::D6Dom50 => 0.50,
        }
    }

    /// 引擎 2（全天候 ETF）目标权重（0.0 ~ 0.5）。
    pub fn etf_engine_weight(self) -> f64 {
        1.0 - self.stock_engine_weight()
    }

    /// 是否使用全球+商品 10 只 ETF 池（否则使用纯国内 6 只商品+红利+国债池，零海外 QDII）。
    pub fn uses_global_etf(self) -> bool {
        matches!(self, Self::D2G70 | Self::D3G60 | Self::D4G50)
    }
}

fn default_true() -> bool {
    true
}

fn default_capital() -> f64 {
    100_000.0
}

/// 用户 V14 策略偏好配置（接入云同步）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14Config {
    #[serde(default)]
    pub tier: V14Tier,
    #[serde(default = "default_capital")]
    pub total_capital: f64,
    #[serde(default = "default_true")]
    pub exclude_star_688: bool,
    #[serde(default = "default_true")]
    pub exclude_bj: bool,
    #[serde(default = "default_true")]
    pub enable_intraday_30m: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<String>,
}

impl Default for V14Config {
    fn default() -> Self {
        Self {
            tier: V14Tier::D5Dom60,
            total_capital: default_capital(),
            exclude_star_688: true,
            exclude_bj: true,
            enable_intraday_30m: true,
            start_date: None,
        }
    }
}

/// V14 6 档全市场温度计（覆盖宽度 + 中证 1000 / 上证趋势 + 小盘趋势盾）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14Thermometer {
    /// 0..=100 综合温度得分
    pub score: u32,
    /// 人话状态标题（如：极端冰点抄底 / 强势进攻 / 震荡偏暖 / 弱势防守 / 寒冬避险）
    pub regime_label: String,
    /// 市场色彩语义：`"bull"` | `"warm"` | `"neutral"` | `"defense"` | `"ice"`
    pub tone: String,
    /// 引擎 1（A 股部分）的目标股票仓位百分比（15..=100）
    pub target_equity_pct: u32,
    /// 是否处于进攻档（heat >= 0.60）
    pub attack_mode: bool,
    /// 全市场 ≤50 亿小盘等权指数是否站稳 MA20（或处于冰点抄底）
    pub small_cap_ok: bool,
    /// 全市场站上 20 日均线个股占比（0..100）
    pub breadth_ma20_pct: f64,
    /// 当日上涨个股占比（0..100）
    pub breadth_up_pct: f64,
    pub zz1000_above_ma20: bool,
    pub zz1000_above_ma60: bool,
    pub sh_above_ma60: bool,
    /// 当前选股市值区间人话说明（如：`进攻小盘 ≤30亿` 或 `防守中大盘 ≥30亿`）
    pub cap_mode_desc: String,
    /// 闲置股票仓位泊车标的（纯国内统一为 511260 十年国债 ETF）
    pub parking_etf_code: String,
    pub parking_etf_name: String,
    /// 一句话操作指引
    pub guidance: String,
}

/// 单只股票 6 道硬核排雷盾状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14ShieldStatus {
    pub non_st: bool,
    pub profit_positive: bool,
    pub ocf_healthy: bool,
    pub no_bad_forecast: bool,
    pub no_major_unlock_30d: bool,
    pub no_heavy_insider_sell: bool,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// 单只候选股白盒因子归因明细。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14FactorBreakdown {
    pub amihud_cold_pct: f64,
    pub overnight_smart_pct: f64,
    pub industry_anti_crowd_pct: f64,
    pub industry_overnight_pct: f64,
    pub chain_working_cap_pct: Option<f64>,
    pub commodity_boost: f64,
    pub unlock_pre_ratio_pct: f64,
    pub buyback_pct: f64,
    pub holder_chg_pct: Option<f64>,
    pub eps_rev_pct: Option<f64>,
    pub intraday_30m_boost: Option<f64>,
}

/// V14 全市场选股候选条目（Top 60 进快照）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14StockCandidate {
    pub rank: usize,
    pub code: String,
    pub name: String,
    pub industry: String,
    pub price: f64,
    /// 流通市值（亿元）
    pub fmc_yi: f64,
    /// 归一化展示分（0..100）
    pub score: f64,
    pub pb: Option<f64>,
    pub div_yield: Option<f64>,
    /// 20 日日均成交额（万元）
    pub amt20_wan: f64,
    pub r5_pct: f64,
    pub r20_pct: f64,
    /// 白盒人话亮点标签（如 `回购1.5%` / `占款+28%` / `行业低拥挤` / `30m锁仓优`）
    pub tags: Vec<String>,
    pub shields: V14ShieldStatus,
    pub factors: V14FactorBreakdown,
}

/// 引擎 2：全天候大类 ETF 单只状态与风险平价权重。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14EtfItem {
    pub code: String,
    pub name: String,
    /// `"commodity"` | `"overseas"` | `"dividend"` | `"bond"`
    pub category: String,
    pub price: f64,
    pub r20_pct: f64,
    pub r60_pct: f64,
    pub above_ma20: bool,
    pub trending: bool,
    pub r2_trend_score: f64,
    pub vol20_pct: f64,
    /// 目标权重（0.0..=1.0）
    pub target_weight: f64,
}

/// 单个标的的轻量全市场检查摘要（用于检查用户当前持仓是否跌出 Top 200 或突发暴雷）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14HeldCheck {
    pub code: String,
    pub name: String,
    pub price: f64,
    pub rank_all: Option<usize>,
    pub rank_no688: Option<usize>,
    pub alerts: Vec<String>,
}

/// 每日收盘后的全市场 V14 策略快照（桌面本地计算或云端 `15:25` 预计算后下发，~200-300 KB）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14MarketSnapshot {
    pub as_of_date: String,
    pub updated_at: String,
    pub source: String,
    pub universe_count: usize,
    pub eligible_all_count: usize,
    pub eligible_no688_count: usize,
    pub intraday_30m_applied: bool,
    pub thermometer: V14Thermometer,
    /// 全市场 Top 60（含 688）
    pub top_all: Vec<V14StockCandidate>,
    /// 免科创 688 Top 60（普通 A 股账户默认）
    pub top_no688: Vec<V14StockCandidate>,
    /// 纯国内 6 只商品+红利+国债 ETF 风险平价配比
    pub etf_dom6: Vec<V14EtfItem>,
    /// 全球+商品 10 只 ETF 风险平价配比
    pub etf_g10: Vec<V14EtfItem>,
    /// 十年国债单一泊车标的行情
    pub bond_etf: V14EtfItem,
    /// 全市场突发雷告警索引（仅存触发 ST/预亏/大解禁/大减持 的股票代码，体积极小）
    #[serde(default)]
    pub market_alerts: HashMap<String, Vec<String>>,
    /// 全市场前 250 名排名索引（含 688 与免 688），用于判断老持仓是否仍稳居保留缓冲区
    #[serde(default)]
    pub keep_ranks_all: HashMap<String, usize>,
    #[serde(default)]
    pub keep_ranks_no688: HashMap<String, usize>,
    /// 最近收盘价查找表（仅涵盖 Top 250 + 全部 ETF + 历史交易标的，实时价格由行情源补充）
    #[serde(default)]
    pub ref_prices: HashMap<String, f64>,
    /// 基准指数收盘点位（`sh000300` / `sh000852` / `sh000001`），用于服务端每日样本外真实基准净值计算
    #[serde(default)]
    pub index_closes: HashMap<String, f64>,
}

impl V14MarketSnapshot {
    /// 判断当前快照是否比 `other` 更新（交易日优先，同日优先带 30m 精筛，其次按更新时间比较）。
    pub fn is_newer_than(&self, other: &Self) -> bool {
        if self.as_of_date != other.as_of_date {
            return self.as_of_date > other.as_of_date;
        }
        if self.intraday_30m_applied != other.intraday_30m_applied {
            return self.intraday_30m_applied;
        }
        self.updated_at > other.updated_at
    }
}

/// A / B / C / D 分仓中的单只持仓记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14Holding {
    pub code: String,
    pub name: String,
    pub shares: u64,
    pub cost_price: f64,
    pub entry_date: String,
}

/// 4 份跨周几错峰分仓之一（A=0, B=6, C=12, D=18 交易日错峰）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14Tranche {
    /// `"A"` | `"B"` | `"C"` | `"D"`
    pub id: String,
    pub offset_days: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_rotate_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_rotate_date: Option<String>,
    #[serde(default)]
    pub holdings: Vec<V14Holding>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V14OrderAction {
    Buy,
    Sell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V14EngineKind {
    Stock,
    ParkingBond,
    AllWeatherEtf,
}

/// 单笔实盘成交打卡流水。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14LedgerEntry {
    pub id: String,
    pub date: String,
    pub action: V14OrderAction,
    pub engine: V14EngineKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tranche_id: Option<String>,
    pub code: String,
    pub name: String,
    pub shares: u64,
    pub price: f64,
    pub amount: f64,
    pub fee: f64,
    #[serde(default)]
    pub note: String,
}

/// 用户真实实盘账本每日净值记录点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14NavPoint {
    pub date: String,
    pub total_value: f64,
    pub nav: f64,
    pub stock_value: f64,
    pub etf_value: f64,
    pub cash_value: f64,
}

/// 用户 V14 完整状态（配置 + A/B/C/D 分仓 + 泊车国债 + 引擎 2 ETF 持仓 + 现金 + 实盘流水与净值）。
/// 持久化至本地 `quant-desktop.db` 并接入 `SyncPayload.v14_state` 实现桌面/手机双向同步。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14UserState {
    #[serde(default)]
    pub config: V14Config,
    #[serde(default = "default_tranches")]
    pub tranches: Vec<V14Tranche>,
    /// 引擎 1 股票空仓时的十年国债泊车持仓（511260）
    #[serde(default)]
    pub parking_holdings: Vec<V14Holding>,
    /// 引擎 2 全天候 ETF 实盘持仓
    #[serde(default)]
    pub etf_holdings: Vec<V14Holding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_etf_rebalance_date: Option<String>,
    /// 最近一次触发大盘周频仓位刹车/升温加仓的日期（用于严格 5 交易日冷却，杜绝每日均线假破位损耗）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_brake_date: Option<String>,
    #[serde(default = "default_capital")]
    pub cash_balance: f64,
    #[serde(default)]
    pub ledger: Vec<V14LedgerEntry>,
    #[serde(default)]
    pub nav_history: Vec<V14NavPoint>,
    /// 被用户在今日指令中跳过或换备选的标的集合（仅按日生效：`as_of_date -> codes`）
    #[serde(default)]
    pub skipped_today_date: Option<String>,
    #[serde(default)]
    pub skipped_today_codes: Vec<String>,
    #[serde(default)]
    pub updated_at: String,
}

pub fn default_tranches() -> Vec<V14Tranche> {
    vec![
        V14Tranche { id: "A".into(), offset_days: 0, last_rotate_date: None, next_rotate_date: None, holdings: vec![] },
        V14Tranche { id: "B".into(), offset_days: 6, last_rotate_date: None, next_rotate_date: None, holdings: vec![] },
        V14Tranche { id: "C".into(), offset_days: 12, last_rotate_date: None, next_rotate_date: None, holdings: vec![] },
        V14Tranche { id: "D".into(), offset_days: 18, last_rotate_date: None, next_rotate_date: None, holdings: vec![] },
    ]
}

impl Default for V14UserState {
    fn default() -> Self {
        Self {
            config: V14Config::default(),
            tranches: default_tranches(),
            parking_holdings: Vec::new(),
            etf_holdings: Vec::new(),
            last_etf_rebalance_date: None,
            last_brake_date: None,
            cash_balance: default_capital(),
            ledger: Vec::new(),
            nav_history: Vec::new(),
            skipped_today_date: None,
            skipped_today_codes: Vec::new(),
            updated_at: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V14PlanStatus {
    /// 尚未建仓（首次一键建仓引导）
    InitialBuild,
    /// 今日无需操作，安心躺平
    Rest,
    /// 例行轮换分仓
    RoutineRotate,
    /// 月度 ETF 平衡日
    EtfRebalance,
    /// 大盘降温触发防守刹车
    BrakeDefense,
    /// 持仓突发排雷告警（ST/预亏/大解禁/大减持）
    RiskAlert,
}

/// 单笔建议买卖指令（已自动按 100 股/100 份整手取整）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14TradeOrder {
    pub order_id: String,
    pub action: V14OrderAction,
    pub engine: V14EngineKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tranche_id: Option<String>,
    pub code: String,
    pub name: String,
    pub shares: u64,
    pub ref_price: f64,
    pub est_amount: f64,
    pub reason: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<usize>,
    /// 是否允许用户点「换备选下一名」（买入股票单支持）
    pub can_substitute: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14RiskAlert {
    pub code: String,
    pub name: String,
    pub tranche_id: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14TrancheStatus {
    pub id: String,
    pub is_due: bool,
    pub days_remaining: i32,
    pub next_rotate_date: Option<String>,
    pub holding_count: usize,
    pub market_value: f64,
}

/// 面向 UI 首屏的「今日行动指挥台」完整计划。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14ActionPlan {
    pub as_of_date: String,
    pub status: V14PlanStatus,
    pub headline: String,
    pub subline: String,
    pub execution_window: String,
    pub due_tranches: Vec<String>,
    pub etf_rebalance_due: bool,
    pub tranche_statuses: Vec<V14TrancheStatus>,
    pub orders: Vec<V14TradeOrder>,
    pub risk_alerts: Vec<V14RiskAlert>,
    pub current_equity_pct: f64,
    pub target_equity_pct: f64,
    pub total_market_value: f64,
    pub stock_market_value: f64,
    pub etf_market_value: f64,
    pub parking_market_value: f64,
    pub cash_balance: f64,
    pub next_action_hint: String,
    pub etf_allocations: Vec<V14EtfTargetView>,
}

/// 引擎 2 ETF 面板展示条目（融合目标权重与用户当前实际持仓）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14EtfTargetView {
    pub code: String,
    pub name: String,
    pub category: String,
    pub price: f64,
    pub trending: bool,
    pub above_ma20: bool,
    pub r20_pct: f64,
    pub vol20_pct: f64,
    pub target_weight: f64,
    pub target_amount: f64,
    pub target_shares: u64,
    pub current_shares: u64,
    pub current_amount: f64,
}

/// 同步进度事件（本地首次冷启动 / 每日增量刷新时推送给前端进度条）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14SyncProgress {
    pub syncing: bool,
    pub stage: String,
    pub done: usize,
    pub total: usize,
    pub message: String,
}

/// 服务端从上线日起每日自动记录的永久样本外标准净值点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct V14LiveTrackPoint {
    pub date: String,
    pub thermo_score: u32,
    pub target_equity_pct: u32,
    pub nav_by_series: BTreeMap<String, f64>,
    #[serde(default)]
    pub hs300_nav: f64,
    #[serde(default)]
    pub zz1000_nav: f64,
}

/// 内置 6 年封板回测基线资产结构（与 `v14_backtest_baseline.json` 对齐）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V14BacktestBaseline {
    pub period_start: String,
    pub period_end: String,
    pub universe_desc: String,
    pub cost_desc: String,
    pub dates: Vec<String>,
    pub benchmarks: BTreeMap<String, Vec<f64>>,
    pub series: BTreeMap<String, V14BacktestSeries>,
    pub recent_trades_all: Vec<V14HistoricalTrade>,
    pub recent_trades_no688: Vec<V14HistoricalTrade>,
    pub golden_latest: V14GoldenCheck,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V14BacktestSeries {
    pub tier: String,
    pub exclude_688: bool,
    pub label: String,
    pub final_wan: f64,
    pub cagr_pct: f64,
    pub max_dd_pct: f64,
    pub sharpe: f64,
    pub calmar: f64,
    pub crash24_dd_pct: f64,
    pub oos_cagr_pct: f64,
    pub annual_returns: Vec<(String, f64)>,
    pub nav: Vec<f64>,
    pub drawdown: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V14HistoricalTrade {
    pub date: String,
    pub tranche: String,
    pub action: String,
    pub code: String,
    pub name: String,
    pub price: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ret_pct: Option<f64>,
    pub thermo_score: u32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V14GoldenCheck {
    pub date: String,
    pub thermo_score: u32,
    pub target_equity_pct: u32,
    pub top10_all: Vec<String>,
    pub top10_no688: Vec<String>,
    pub etf_dom6: Vec<(String, f64)>,
    pub etf_g10: Vec<(String, f64)>,
}

/// 前端「历史回测」页完整响应（封板 6 年回测 + 上线后每日样本外持续跟踪）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V14HistoryResponse {
    pub period_start: String,
    pub period_end: String,
    pub universe_desc: String,
    pub cost_desc: String,
    pub dates: Vec<String>,
    pub benchmarks: BTreeMap<String, Vec<f64>>,
    pub selected: V14BacktestSeries,
    pub all_summaries: Vec<V14SeriesSummary>,
    pub recent_trades: Vec<V14HistoricalTrade>,
    pub live_track: Vec<V14LiveTrackPoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V14SeriesSummary {
    pub key: String,
    pub tier: String,
    pub exclude_688: bool,
    pub label: String,
    pub final_wan: f64,
    pub cagr_pct: f64,
    pub max_dd_pct: f64,
    pub sharpe: f64,
    pub calmar: f64,
    pub crash24_dd_pct: f64,
}

/// 前端一次拉全的「策略驾驶舱」聚合载荷（桌面端 IPC 与服务端 REST 共用）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V14DashboardResponse {
    pub snapshot: Option<V14MarketSnapshot>,
    pub user_state: V14UserState,
    pub action_plan: Option<V14ActionPlan>,
    pub syncing: bool,
    pub progress: Option<V14SyncProgress>,
}
