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
  up: number;
  down: number;
  flat: number;
  industry: SectorItem[];
  concept: SectorItem[];
}

export interface MarketSummary {
  turnover: number;
  turnover_delta: number | null;
  up: number;
  down: number;
  flat: number;
}

export interface WatchItem {
  id: number;
  code: string;
  market: string;
  name: string;
  added_at: string;
  /** 是否参与行情条滚动播报。新增自选默认 true。 */
  ticker_enabled: boolean;
  /** 行情条轮播位次。与分组无关 —— 播报范围是跨分组的扁平列表。 */
  ticker_order: number;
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
