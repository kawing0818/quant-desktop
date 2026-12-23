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

// ── 统一趋势分时回调策略与实时买卖点 ──

export type StrategyId = 'trend_pullback';

export type StockStage = 'pullback_ready' | 'wait_pullback' | 'wait_b_wave' | 'trend_broken';

export type ConfidenceLevel = 'high' | 'medium' | 'low';

export type MarketRegime = 'bullish' | 'neutral' | 'bearish';

export type StrengthTag = 'counter_strong' | 'sector_lead' | 'sector_lag' | 'sustained_weak';

export interface StrengthContext {
  tag: StrengthTag | null;
  label: string;
  short_tag: string;
  tone: 'up' | 'down' | 'weak' | '';
  metric_text: string;
  industry_name: string | null;
  alpha_d1: number | null;
  rs5: number | null;
  rs20: number | null;
  rs20_pct: number | null;
  phase: RadarPhase;
  note: string;
}

export interface StrengthEventStat {
  tag: StrengthTag;
  label: string;
  count: number;
  win_rate_5d: number;
  avg_return_5d: number;
}

export interface FactorScore {
  label: string;
  score: number;
  max_score: number;
}

export type SignalKind = 'buy' | 'watch_buy' | 'sell' | 'stop_loss' | 'hold' | 'neutral';

export type ExitReason =
  | 'stop_loss'
  | 'take_profit'
  | 'trailing_stop'
  | 'volume_stall'
  | 'time_stop';

export type AttentionTier =
  | 'position_alert'
  | 'buy_triggered'
  | 'buy_approaching'
  | 'quiet';
export type RadarSetup =
  | 'breakout_a2'
  | 'pullback_ma20_a1'
  | 'deep_rebound_b1';
export type RadarStatus =
  | 'stop_loss_hit'
  | 'near_stop_loss'
  | 'intraday_fade_trim'
  | 'trailing_take_profit'
  | 'holding_safe'
  | 'buy_breakout'
  | 'buy_pullback_ma20'
  | 'buy_deep_rebound'
  | 'early_watch'
  | 'afternoon_caution'
  | 'near_ma20'
  | 'near_breakout'
  | 'deep_watch'
  | 'watch_quiet'
  | 'overheated'
  | 'weak_excluded'
  | 'defense_blocked';

export interface HistoricalMinuteTradeContext {
  trade: StrategyTradeRecord;
  focusSide: 'entry' | 'exit';
}

export interface StrategyTradeRecord {
  initial_stop_price?: number | null;
  peak_return_pct?: number | null;
  entry_rules?: string[];
  exit_rules?: string[];
  setup?: RadarSetup;
  regime?: MarketRegime;
  strategy: StrategyId;
  entry_date: string;
  entry_price: number;
  exit_date: string;
  exit_price: number;
  holding_days: number;
  return_pct: number;
  exit_reason: ExitReason;
  entry_reason: string;
  exit_note: string;
  is_oos: boolean;
}

export interface ActiveOpenTradeSnapshot {
  strategy: StrategyId;
  entry_date: string;
  entry_price: number;
  stop_loss: number;
  target_price: number;
  breakout_level: number | null;
  peak_high: number;
  entry_atr: number;
  holding_days: number;
  unrealized_pnl_pct?: number;
  is_oos?: boolean;
  armed_ma10?: boolean;
  ma10_warn?: boolean;
  partial_tp_done?: boolean;
  partial_tp_price?: number | null;
}

export interface TrendContextSummary {
  in_uptrend: boolean;
  trend_start_date?: string | null;
  trend_days: number;
  trend_return_pct: number;
  weekly_bullish: boolean;
  validated_ma?: string | null;
  ma_above_pct: number;
  ma_bounce_count: number;
  trend_regime_trade_count: number;
  trend_regime_return_pct: number;
  stage?: StockStage;
  daily_bullish?: boolean;
  pullback_days?: number;
  pullback_depth_pct?: number;
  support_ma_period?: number | null;
  support_ma_price?: number | null;
  n_stop_price?: number | null;
  b_wave_ready?: boolean;
  stage_note?: string;
}

export interface StrategyEvalResult {
  strategy: StrategyId;
  strategy_name: string;
  confidence: ConfidenceLevel;
  trade_count: number;
  win_count: number;
  win_rate: number;
  shrunk_win_rate?: number;
  avg_win_pct: number;
  avg_loss_pct: number;
  profit_factor: number;
  expectancy_pct: number;
  adj_expectancy_pct?: number;
  total_return_pct: number;
  max_drawdown_pct: number;
  avg_holding_days: number;
  eval_days?: number;
  oos_trade_count: number;
  oos_win_rate: number;
  oos_expectancy_pct: number;
  oos_total_return_pct: number;
  trades: StrategyTradeRecord[];
  active_open_trade?: ActiveOpenTradeSnapshot | null;
}

export interface StockStrategyProfile {
  code: string;
  market: string;
  name: string;
  benchmark_code: string;
  best_strategy: StrategyId;
  best_strategy_name: string;
  confidence: ConfidenceLevel;
  win_rate: number;
  shrunk_win_rate?: number;
  oos_win_rate: number;
  profit_factor: number;
  expectancy_pct: number;
  total_return_pct: number;
  max_drawdown_pct: number;
  trade_count: number;
  oos_trade_count: number;
  avg_holding_days: number;
  eval_days?: number;
  bar_count: number;
  last_bar_date: string;
  updated_at: string;
  engine_version?: number;
  is_etf?: boolean;
  industry_name?: string | null;
  strength_stats?: StrengthEventStat[];
  trend_summary?: TrendContextSummary | null;
  all_strategies: StrategyEvalResult[];
}

export interface StrategyOverviewResponse {
  profiles: StockStrategyProfile[];
  eligible_count: number;
  skipped_non_a_count: number;
  high_confidence_count: number;
  medium_confidence_count: number;
  benchmark_regimes: Record<string, MarketRegime>;
  analyzing: boolean;
  progress_done: number;
  progress_total: number;
  preference?: string;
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

export interface LiveSignal {
  attention_tier?: AttentionTier;
  radar_status?: RadarStatus;
  setup?: RadarSetup;
  key_level_price?: number;
  key_level_label?: string;
  invalidation_price?: number;
  invalidation_pct?: number;
  resonance_tag?: string;
  sample_low?: boolean;
  backtest_trade_count?: number;
  backtest_win_rate?: number;
  backtest_profit_factor?: number;
  backtest_avg_return_pct?: number;
  code: string;
  market: string;
  name: string;
  kind: SignalKind;
  strategy: StrategyId;
  strategy_name: string;
  confidence: ConfidenceLevel;
  win_rate: number;
  shrunk_win_rate?: number;
  oos_win_rate: number;
  is_etf?: boolean;
  score: number;
  current_price: number;
  reference_price?: number | null;
  stop_loss_price?: number | null;
  target_price?: number | null;
  volume_ratio?: number | null;
  vwap_diff_pct?: number | null;
  market_regime: MarketRegime;
  position_pnl_pct?: number | null;
  has_position: boolean;
  reason: string;
  badge_text: string;
  strength_context?: StrengthContext | null;
  factors?: FactorScore[];
  stage?: StockStage;
  intraday_tag?: string | null;
  pullback_days?: number;
  pullback_depth_pct?: number;
  n_stop_price?: number | null;
  updated_at: number;
}

export interface StrategyProgressEvent {
  analyzing: boolean;
  done: number;
  total: number;
}

/** 盘中实时触发的新买卖点提醒事件（由 Rust 侧 `StrategyEngine` 统一去重并合并推送）。 */
export interface SignalAlertEvent {
  signal: LiveSignal;
  previous_kind: SignalKind | null;
  triggered_at: number;
}

// ── 强弱上下文与大盘分时节奏对照 ──

export type MarketCompareMode = 'leading' | 'weighted';

export type RadarPhase = 'early' | 'intraday' | 'late' | 'closed';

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
