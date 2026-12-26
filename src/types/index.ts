// src/types/index.ts
export interface Quote {
  code: string;
  market: string;
  name: string;
  price: number;
  change: number;
  change_pct: number;
  open: number;
  high: number;
  low: number;
  volume: number;
  turnover: number;
  turnover_rate: number | null;
  timestamp: number;
}

export interface IndexQuote {
  code: string;
  name: string;
  price: number;
  change: number;
  change_pct: number;
  volume: number;
  turnover: number;
}

export interface StockBrief {
  code: string;
  market: string;
  name: string;
  category: string;
}

export interface SectorItem {
  code: string;
  name: string;
  change_pct: number;
  /** 板块内涨幅最高的成分股(涨幅榜用) */
  leader_name: string | null;
  leader_pct: number | null;
  /** 板块内跌幅最深的成分股(跌幅榜用) */
  laggard_name: string | null;
  laggard_pct: number | null;
}

export interface MarketOverview {
  turnover: number;
  /** 较上一交易日同一时点的成交额增量(元):正=放量,负=缩量;盘前/休市时为 null */
  turnover_delta: number | null;
  /** 盘中预计全天成交额(元)：基于近多个交易日同分钟累计占比推算；盘前/收盘后/休市时为 null */
  estimated_turnover: number | null;
  up: number;
  down: number;
  flat: number;
  industry: SectorItem[];
  concept: SectorItem[];
}

export type MarketDirection = 'up' | 'down';

export interface MarketSummaryLike {
  turnover: number;
  turnover_delta: number | null;
  estimated_turnover?: number | null;
  up: number;
  down: number;
  flat: number;
}

export interface MarketSummary extends MarketSummaryLike {
  estimated_turnover: number | null;
}

export interface WatchItem {
  id: number;
  code: string;
  market: string;
  name: string;
  added_at: string;
}

export interface WatchGroup {
  id: number;
  name: string;
  sort_order: number;
  created_at: string;
  /** 组内成员的自选 id，按组内顺序。 */
  watch_ids: number[];
}

/** 导入时提交的一行。两列都可以为空 —— 填一个就够，后端按代码或名称匹配。 */
export interface ImportEntry {
  code: string;
  name: string;
}

/** 导入的逐行结果，顺序与提交的行一致。 */
export interface ImportRowResult {
  /** 提交时的行号（1 起），用来对回 CSV 里的那一行 */
  line: number;
  /** added = 已加入；exists = 已在所选分组；failed = 失败 */
  status: 'added' | 'exists' | 'failed';
  /** 原始输入，失败时回显 */
  input: string;
  code: string | null;
  name: string | null;
  market: string | null;
  /** 失败原因或补充说明 */
  message: string | null;
}

/**
 * 自选表的一次性全量状态。分组标签栏切换是纯本地过滤 —— 若分组与成员分两次
 * 拉取，切换时必然出现「分组已到、成员还没到」的中间态。
 *
 * 多归属模型：`items` 是全局股票池（一只股票只入池一次），`groups[].watch_ids`
 * 是 (分组, 股票) 多对多关联，同一只股票可以出现在多个分组里。
 */
export interface WatchlistSnapshot {
  items: WatchItem[];
  groups: WatchGroup[];
  /** 展示顺序最靠前的分组。新建自选在未指定分组时落进这里。 */
  default_group_id: number;
}

/** 批量调整分组归属。取值与后端 `BatchGroupAction` 的 snake_case 一致。 */
export type BatchGroupAction = 'move' | 'add' | 'set' | 'remove_from_group';

/** 批量分组调整的影响面。字段名与后端序列化结果一致。 */
export interface BatchGroupResult {
  affected: number;
  unchanged: number;
  skipped_only_group: number;
}

export interface Level {
  price: number;
  volume: number;
}

export interface Depth {
  code: string;
  bids: Level[];
  asks: Level[];
}

export interface MinuteData {
  /** 分钟时间戳 `YYYY-MM-DD HH:mm`（后端保证带日期，分时图据此切出当前交易日） */
  time: string;
  price: number;
  open: number;
  high: number;
  low: number;
  volume: number;
  avg_price: number;
  /** 指数领先指标（不含加权等权黄线）；仅 A 股指数实时分时在数据源可用时填充 */
  leading_price?: number | null;
}

/** 历史单日分时图数据（由 `get_historical_intraday` 返回） */
export interface HistoricalMinuteData {
  code: string;
  market: string;
  date: string;            // "YYYY-MM-DD"
  prev_close: number | null;
  interval_minutes: number; // 1 or 5
  source: string;          // "archive" | "tencent" | "tdx" | "tdx_5m" | "mairui" | "tushare"
  bars: MinuteData[];
  volume_compare?: VolumeCompareData | null;
}

/** 日 K 线单日摘要（用于历史分时弹窗及前/后交易日切换） */
export interface DailyBarItem {
  date: string;        // "YYYY-MM-DD"
  prevClose?: number;  // previous daily bar's close
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
}

/** 双击日 K 柱选中的交易日载荷 */
export interface DailyBarSelection extends DailyBarItem {
  /** Sorted list of available daily bars for prev/next trading day navigation */
  historyDays: DailyBarItem[];
}

/** 单分钟的今昨累计成交对比点 */
export interface VolumeComparePoint {
  hhmm: number;
  today_volume: number;
  prev_volume: number;
  /** 近 5 日（含今日）截至同一分钟的平均累计成交量（股）；历史不足 5 个交易日时为 null */
  avg5_volume?: number | null;
  today_turnover: number | null;
  prev_turnover: number | null;
}

/** 单只股票/指数的「今昨成交比」完整分时对比数据 */
export interface VolumeCompareData {
  date: string;
  prev_date: string;
  is_today: boolean;
  points: VolumeComparePoint[];
  latest_turnover_delta: number | null;
  latest_volume_ratio: number | null;
  latest_today_turnover: number | null;
  latest_prev_turnover: number | null;
}

/** 单只标的的轻量放量/缩量资金摘要（行情条批量接口返回） */
export interface SymbolTurnoverDelta {
  turnover_delta: number | null;
  volume_ratio: number | null;
  has_turnover: boolean;
}

export interface KLineData {
  date: string;
  open: number;
  high: number;
  low: number;
  close: number;
  volume: number;
  turnover: number;
}

export type PeriodType =
  | 'minute'
  | '1min'
  | '5min'
  | '15min'
  | '30min'
  | '60min'
  | 'daily'
  | 'weekly'
  | 'monthly';

export type SubIndicatorType = 'VOL' | 'MACD' | 'KDJ' | 'RSI';

/** 主图叠加指标 — 均线 / 布林通道，叠加在蜡烛 pane 上（区别于副图指标） */
export type MainOverlayType = 'MA' | 'BOLL';

export interface UpdateInfo {
  current_version: string;
  latest_version: string;
  release_date: string;
  notes: string;
  release_url: string;
  download_size: number | null;
}

// ── V14 全天候双核策略系统与通用持仓成本 ──

export type V14Tier =
  | 'd5_dom60'
  | 'd0d_bond'
  | 'd2_g70'
  | 'd3_g60'
  | 'd4_g50'
  | 'd6_dom50';

export interface V14Config {
  tier: V14Tier;
  total_capital: number;
  exclude_star_688: boolean;
  exclude_bj: boolean;
  enable_intraday_30m: boolean;
  start_date?: string | null;
}

export interface V14Thermometer {
  score: number;
  regime_label: string;
  tone: 'bull' | 'warm' | 'neutral' | 'defense' | 'ice' | string;
  target_equity_pct: number;
  attack_mode: boolean;
  small_cap_ok: boolean;
  breadth_ma20_pct: number;
  breadth_up_pct: number;
  zz1000_above_ma20: boolean;
  zz1000_above_ma60: boolean;
  sh_above_ma60: boolean;
  cap_mode_desc: string;
  parking_etf_code: string;
  parking_etf_name: string;
  guidance: string;
}

export interface V14ShieldStatus {
  non_st: boolean;
  profit_positive: boolean;
  ocf_healthy: boolean;
  no_bad_forecast: boolean;
  no_major_unlock_30d: boolean;
  no_heavy_insider_sell: boolean;
  warnings: string[];
}

export interface V14FactorBreakdown {
  amihud_cold_pct: number;
  overnight_smart_pct: number;
  industry_anti_crowd_pct: number;
  industry_overnight_pct: number;
  chain_working_cap_pct: number | null;
  commodity_boost: number;
  unlock_pre_ratio_pct: number;
  buyback_pct: number;
  holder_chg_pct: number | null;
  eps_rev_pct: number | null;
  intraday_30m_boost: number | null;
}

export interface V14StockCandidate {
  rank: number;
  code: string;
  name: string;
  industry: string;
  price: number;
  fmc_yi: number;
  score: number;
  pb: number | null;
  div_yield: number | null;
  amt20_wan: number;
  r5_pct: number;
  r20_pct: number;
  tags: string[];
  shields: V14ShieldStatus;
  factors: V14FactorBreakdown;
}

export interface V14EtfItem {
  code: string;
  name: string;
  category: string;
  price: number;
  r20_pct: number;
  r60_pct: number;
  above_ma20: boolean;
  trending: boolean;
  r2_trend_score: number;
  vol20_pct: number;
  target_weight: number;
}

export interface V14MarketSnapshot {
  as_of_date: string;
  updated_at: string;
  source: string;
  universe_count: number;
  eligible_all_count: number;
  eligible_no688_count: number;
  intraday_30m_applied: boolean;
  thermometer: V14Thermometer;
  top_all: V14StockCandidate[];
  top_no688: V14StockCandidate[];
  etf_dom6: V14EtfItem[];
  etf_g10: V14EtfItem[];
  bond_etf: V14EtfItem;
  market_alerts: Record<string, string[]>;
  keep_ranks_all: Record<string, number>;
  keep_ranks_no688: Record<string, number>;
  ref_prices: Record<string, number>;
  index_closes?: Record<string, number>;
}

export interface V14Holding {
  code: string;
  name: string;
  shares: number;
  cost_price: number;
  entry_date: string;
}

export interface V14Tranche {
  id: string;
  offset_days: number;
  last_rotate_date?: string | null;
  next_rotate_date?: string | null;
  holdings: V14Holding[];
}

export type V14OrderAction = 'buy' | 'sell';
export type V14EngineKind = 'stock' | 'parking_bond' | 'all_weather_etf';

export interface V14LedgerEntry {
  id: string;
  date: string;
  action: V14OrderAction;
  engine: V14EngineKind;
  tranche_id?: string | null;
  code: string;
  name: string;
  shares: number;
  price: number;
  amount: number;
  fee: number;
  note: string;
}

export interface V14NavPoint {
  date: string;
  total_value: number;
  nav: number;
  stock_value: number;
  etf_value: number;
  cash_value: number;
}

export interface V14UserState {
  config: V14Config;
  tranches: V14Tranche[];
  parking_holdings: V14Holding[];
  etf_holdings: V14Holding[];
  last_etf_rebalance_date?: string | null;
  last_brake_date?: string | null;
  cash_balance: number;
  ledger: V14LedgerEntry[];
  nav_history: V14NavPoint[];
  skipped_today_date?: string | null;
  skipped_today_codes: string[];
  updated_at: string;
}

export type V14PlanStatus =
  | 'initial_build'
  | 'rest'
  | 'routine_rotate'
  | 'etf_rebalance'
  | 'brake_defense'
  | 'risk_alert';

export interface V14TradeOrder {
  order_id: string;
  action: V14OrderAction;
  engine: V14EngineKind;
  tranche_id?: string | null;
  code: string;
  name: string;
  shares: number;
  ref_price: number;
  est_amount: number;
  reason: string;
  tags: string[];
  rank?: number | null;
  can_substitute: boolean;
}

export interface V14RiskAlert {
  code: string;
  name: string;
  tranche_id: string;
  reasons: string[];
}

export interface V14TrancheStatus {
  id: string;
  is_due: boolean;
  days_remaining: number;
  next_rotate_date?: string | null;
  holding_count: number;
  market_value: number;
}

export interface V14EtfTargetView {
  code: string;
  name: string;
  category: string;
  price: number;
  trending: boolean;
  above_ma20: boolean;
  r20_pct: number;
  vol20_pct: number;
  target_weight: number;
  target_amount: number;
  target_shares: number;
  current_shares: number;
  current_amount: number;
}

export interface V14ActionPlan {
  as_of_date: string;
  status: V14PlanStatus;
  headline: string;
  subline: string;
  execution_window: string;
  due_tranches: string[];
  etf_rebalance_due: boolean;
  tranche_statuses: V14TrancheStatus[];
  orders: V14TradeOrder[];
  risk_alerts: V14RiskAlert[];
  current_equity_pct: number;
  target_equity_pct: number;
  total_market_value: number;
  stock_market_value: number;
  etf_market_value: number;
  parking_market_value: number;
  cash_balance: number;
  next_action_hint: string;
  etf_allocations: V14EtfTargetView[];
}

export interface V14SyncProgress {
  syncing: boolean;
  stage: string;
  done: number;
  total: number;
  message: string;
}

export interface V14LiveTrackPoint {
  date: string;
  thermo_score: number;
  target_equity_pct: number;
  nav_by_series: Record<string, number>;
  hs300_nav: number;
  zz1000_nav: number;
}

export interface V14BacktestSeries {
  tier: string;
  exclude_688: boolean;
  label: string;
  final_wan: number;
  cagr_pct: number;
  max_dd_pct: number;
  sharpe: number;
  calmar: number;
  crash24_dd_pct: number;
  oos_cagr_pct: number;
  annual_returns: [string, number][];
  nav: number[];
  drawdown: number[];
}

export interface V14HistoricalTrade {
  date: string;
  tranche: string;
  action: 'BUY' | 'SELL' | string;
  code: string;
  name: string;
  price: number;
  ret_pct?: number | null;
  thermo_score: number;
  reason: string;
}

export interface V14SeriesSummary {
  key: string;
  tier: string;
  exclude_688: boolean;
  label: string;
  final_wan: number;
  cagr_pct: number;
  max_dd_pct: number;
  sharpe: number;
  calmar: number;
  crash24_dd_pct: number;
}

export interface V14HistoryResponse {
  period_start: string;
  period_end: string;
  universe_desc: string;
  cost_desc: string;
  dates: string[];
  benchmarks: Record<string, number[]>;
  selected: V14BacktestSeries;
  all_summaries: V14SeriesSummary[];
  recent_trades: V14HistoricalTrade[];
  live_track: V14LiveTrackPoint[];
}

export interface V14DashboardResponse {
  snapshot: V14MarketSnapshot | null;
  user_state: V14UserState;
  action_plan: V14ActionPlan | null;
  syncing: boolean;
  progress: V14SyncProgress | null;
}

export interface StockPosition {
  code: string;
  market: string;
  cost_price: number;
  quantity?: number | null;
  stop_loss_pct?: number | null;
  take_profit_pct?: number | null;
  stop_loss_price?: number | null;
  entry_date?: string | null;
  auto_stop_price?: number | null;
  partial_tp_done?: boolean;
  updated_at: string;
}

// ── 大盘分时节奏对照 ──

export type MarketCompareMode = 'leading' | 'weighted';

export interface BenchmarkIntradayCurve {
  id: string;
  name: string;
  date: string;
  pre_close: number;
  points: [string, number][];
}

export interface BenchmarkIntradayOverlay {
  id: string;
  label: string;
  kind: 'market' | 'board';
  curve: BenchmarkIntradayCurve;
}
