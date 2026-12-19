// src/utils/strategyFormat.ts — 短线波段策略与实时买卖点信号的纯格式化工具
//
// 行情条（220px）、自选表、悬停浮窗与策略工作台共用同一套口径，避免文案、优先级与配色语义漂移。
import type {
  ConfidenceLevel,
  ExitReason,
  LiveSignal,
  MarketRegime,
  SignalAlertEvent,
  SignalKind,
  StockPosition,
  StockStrategyProfile,
  StrategyId,
  StrategyTradeRecord,
  TrendContextSummary,
} from '@/types';
import type { TickerSignalAlertMode, TickerSignalMode } from './prefs';
import { cnCategory, formatIndexCode } from './format';

/** 提取首选策略的历史模拟逐笔交易记录（供日 K 标注与策略工作台共用）。 */
export function bestStrategyTrades(profile: StockStrategyProfile | null | undefined): StrategyTradeRecord[] {
  if (!profile) return [];
  const best = profile.all_strategies.find((s) => s.strategy === profile.best_strategy)
    ?? profile.all_strategies[0];
  return best?.trades ?? [];
}

/** 是否纳入策略分析与买卖点系统的 A 股个股（排除 ETF/LOF/指数/B股/港美股）。 */
export function isEligibleAShare(code: string, market: string): boolean {
  return market.toUpperCase() === 'CN' && cnCategory(code) === 'GP-A';
}

/** 是否支持录入持仓成本与展示图表成本线（A 股个股、ETF、LOF、B 股及港美股均支持；仅排除指数）。 */
export function supportsPosition(
  code: string,
  market: string,
  kind?: 'index' | 'stock',
): boolean {
  if (kind === 'index') return false;
  const trimmed = code.trim();
  if (!trimmed) return false;
  if (market.toUpperCase() === 'CN' && cnCategory(formatIndexCode(trimmed)) === 'ZS') {
    return false;
  }
  return true;
}

/** 计算持仓实时浮盈亏百分比；任一价格无效时返回 null。 */
export function calcPositionPnlPct(
  price: number | null | undefined,
  costPrice: number | null | undefined,
): number | null {
  if (
    price == null ||
    costPrice == null ||
    !Number.isFinite(price) ||
    !Number.isFinite(costPrice) ||
    price <= 0 ||
    costPrice <= 0
  ) {
    return null;
  }
  return ((price - costPrice) / costPrice) * 100;
}

export interface TickerPositionDisplay {
  costText: string;
  pnlText: string;
  tone: 'up' | 'down' | 'flat';
}

/** 格式化行情条 / 手机端紧凑持仓副行数据（桌面 TickerBar 与手机 MobileTickerRow 共用）。 */
export function formatTickerPositionDisplay(
  costPrice: number | null | undefined,
  currentPrice: number | null | undefined,
  precision: number,
): TickerPositionDisplay | null {
  if (costPrice == null || !Number.isFinite(costPrice) || !(costPrice > 0)) {
    return null;
  }
  const pnl = calcPositionPnlPct(currentPrice, costPrice);
  const tone: 'up' | 'down' | 'flat' =
    pnl === null || Math.abs(pnl) < 1e-6 ? 'flat' : pnl > 0 ? 'up' : 'down';
  return {
    costText: costPrice.toFixed(precision),
    pnlText: pnl !== null ? formatSignedPct(pnl, 1) : '--',
    tone,
  };
}

export function isActionableSignal(kind: SignalKind): boolean {
  return kind === 'buy' || kind === 'watch_buy' || kind === 'sell' || kind === 'stop_loss';
}

export function isStrongSignal(kind: SignalKind): boolean {
  return kind === 'buy' || kind === 'sell' || kind === 'stop_loss';
}

export function matchesSignalAlertMode(kind: SignalKind, mode: TickerSignalAlertMode): boolean {
  if (mode === 'off') return false;
  if (mode === 'strong') return isStrongSignal(kind);
  return isActionableSignal(kind);
}

/** 排序权重（数值越大越靠前）：止损 > 买点 > 卖点 > 临近买点 > 持仓 > 观望。 */
export function signalSortRank(kind: SignalKind | undefined | null): number {
  switch (kind) {
    case 'stop_loss':
      return 60;
    case 'buy':
      return 50;
    case 'sell':
      return 40;
    case 'watch_buy':
      return 30;
    case 'hold':
      return 20;
    case 'neutral':
      return 10;
    default:
      return 0;
  }
}

export type SignalVisualTone = 'buy' | 'watch' | 'sell' | 'stop' | 'hold' | 'neutral';

export function signalTone(kind: SignalKind): SignalVisualTone {
  switch (kind) {
    case 'buy':
      return 'buy';
    case 'watch_buy':
      return 'watch';
    case 'sell':
      return 'sell';
    case 'stop_loss':
      return 'stop';
    case 'hold':
      return 'hold';
    default:
      return 'neutral';
  }
}

export function signalKindLabel(kind: SignalKind): string {
  switch (kind) {
    case 'buy':
      return '推荐买点';
    case 'watch_buy':
      return '临近买点';
    case 'sell':
      return '推荐卖点';
    case 'stop_loss':
      return '破位止损';
    case 'hold':
      return '持仓跟踪';
    default:
      return '观望';
  }
}

export function confidenceLabel(level: ConfidenceLevel): string {
  switch (level) {
    case 'high':
      return '高置信';
    case 'medium':
      return '中置信';
    default:
      return '弱/不适用';
  }
}

export function regimeLabel(regime: MarketRegime): string {
  switch (regime) {
    case 'bullish':
      return '多头';
    case 'bearish':
      return '弱势';
    default:
      return '震荡';
  }
}

/** 将当前趋势段与有效验证均线格式化为紧凑单行摘要，供桌面端与手机端共用。 */
export function formatTrendSummaryBadge(
  summary: TrendContextSummary | null | undefined,
): string {
  if (!summary) return '';
  const parts: string[] = [];
  parts.push(summary.weekly_bullish ? '周线多头' : '周线未共振');
  if (summary.validated_ma) {
    parts.push(
      `${summary.validated_ma}验证${summary.ma_bounce_count}次(线上${summary.ma_above_pct}%)`,
    );
  }
  if (summary.in_uptrend && summary.trend_start_date) {
    const sign = summary.trend_return_pct >= 0 ? '+' : '';
    parts.push(
      `趋势${summary.trend_days}天(${sign}${summary.trend_return_pct.toFixed(1)}%)`,
    );
  } else {
    parts.push('非连续多头段');
  }
  return parts.join(' · ');
}

export function exitReasonLabel(reason: ExitReason): string {
  switch (reason) {
    case 'stop_loss':
      return '破位止损';
    case 'take_profit':
      return '达标止盈';
    case 'trailing_stop':
      return '移动止盈';
    case 'volume_stall':
      return '放量滞涨';
    case 'time_stop':
      return '时间退出';
  }
}

export interface TickerSignalDisplay {
  /** 左侧主标签，如 `买·回踩` / `临买` / `卖·止盈` / `止损` */
  badge: string;
  /** 附带胜率简标，如 `68%`；弱置信/止损时为空 */
  meta: string;
  /** 右侧关键参考数值，如 `止18.20` / `盈+4.2%` / `距+0.5%` */
  rightText: string;
  tone: SignalVisualTone;
  /** 是否高优先级强调（实心/加粗边框） */
  strong: boolean;
  /** 鼠标提示完整一句理由 */
  title: string;
}

/**
 * 将 `LiveSignal` 格式化为行情条 220px 宽紧凑副行数据。
 * - `mode === 'off'`：始终返回 null；
 * - `mode === 'active'`：仅 `buy` / `watch_buy` / `sell` / `stop_loss` 返回；
 * - `mode === 'always'`：全部纳入分析的 A 股均返回（含 `hold` / `neutral`）。
 */
export function formatTickerSignal(
  signal: LiveSignal | null | undefined,
  mode: TickerSignalMode,
): TickerSignalDisplay | null {
  if (!signal || mode === 'off') return null;
  if (!isEligibleAShare(signal.code, signal.market)) return null;
  if (mode === 'active' && !isActionableSignal(signal.kind)) return null;

  const tone = signalTone(signal.kind);
  const strong =
    signal.kind === 'buy' || signal.kind === 'sell' || signal.kind === 'stop_loss';

  const meta =
    (signal.kind === 'buy' || signal.kind === 'watch_buy') && signal.win_rate > 0
      ? `${Math.round(signal.win_rate)}%`
      : '';

  let rightText = '';
  if (signal.has_position && signal.position_pnl_pct != null) {
    const sign = signal.position_pnl_pct >= 0 ? '+' : '';
    rightText = `盈${sign}${signal.position_pnl_pct.toFixed(1)}%`;
  } else if (signal.kind === 'buy' && signal.stop_loss_price != null) {
    rightText = `止${signal.stop_loss_price.toFixed(2)}`;
  } else if (
    signal.kind === 'watch_buy' &&
    signal.reference_price != null &&
    signal.reference_price > 0
  ) {
    const dist = ((signal.current_price - signal.reference_price) / signal.reference_price) * 100;
    const sign = dist >= 0 ? '+' : '';
    rightText = `距${sign}${dist.toFixed(1)}%`;
  } else if (
    (signal.kind === 'sell' || signal.kind === 'stop_loss') &&
    signal.stop_loss_price != null
  ) {
    rightText =
      signal.kind === 'stop_loss'
        ? `破${signal.stop_loss_price.toFixed(2)}`
        : signal.target_price != null
          ? `目${signal.target_price.toFixed(2)}`
          : '';
  } else if (signal.kind === 'neutral') {
    rightText = signal.confidence === 'low' ? '弱模型' : `${Math.round(signal.win_rate)}%`;
  }

  return {
    badge: signal.badge_text || signalKindLabel(signal.kind),
    meta,
    rightText,
    tone,
    strong,
    title: `${signal.strategy_name}（胜率 ${signal.win_rate.toFixed(0)}%）· ${signal.reason}`,
  };
}

export function formatSignedPct(v: number | null | undefined, digits = 2): string {
  if (v == null || !Number.isFinite(v)) return '--';
  const sign = v > 0 ? '+' : '';
  return `${sign}${v.toFixed(digits)}%`;
}

export interface DetailSignalStripDisplay {
  badge: string;
  tone: SignalVisualTone;
  /** 桌面端紧凑元信息，如 `放量突破 · 胜率 33% · 弱模型 · 大盘多` */
  meta: string;
  /** 移动端极简元信息，如 `放量突破 33%` */
  compactMeta: string;
  /** 去重后的信号理由：持仓跟踪态不再复读顶栏浮盈与右侧止损/目标 */
  reason: string;
  /** 完整悬停/展开说明（保留原始理由、置信度、样本外胜率与大盘环境） */
  fullTitle: string;
  /** 仅当外层顶栏未展示持仓浮盈时才输出，避免与顶栏成本胶囊重复 */
  positionPnlText: string;
  positionPnlTone: 'up' | 'down' | '';
  stopLossText: string;
  targetText: string;
}

const HOLD_DUPLICATE_REASON_RE = /^持仓跟踪(?:[（(].*[）)])?$/;
const TRAILING_POSITION_PNL_RE = /[（(]持仓浮[盈亏][^）)]*[）)]\s*$/;

function compactRegimeLabel(regime: MarketRegime): string {
  switch (regime) {
    case 'bullish':
      return '大盘多';
    case 'bearish':
      return '大盘弱';
    default:
      return '大盘震荡';
  }
}

/**
 * 格式化详情面板/浮窗/手机抽屉的实时策略信号条：
 * - 统一收口去重：顶栏已有持仓成本与浮盈时，隐藏信号条里重复的 `持仓 +x.x%`，
 *   并清洗 `hold` 态复读的 `持仓跟踪（浮盈...，止损... / 目标...）` 与卖点末尾重复的浮盈括号；
 * - 精简策略元信息，将完整置信度、样本外胜率与原始理由收敛到 `fullTitle` 供悬停或点击展开。
 */
export function formatDetailSignalStrip(
  signal: LiveSignal,
  profile?: StockStrategyProfile | null,
  options?: { hasHeaderPosition?: boolean; precision?: number },
): DetailSignalStripDisplay {
  const hasHeaderPosition = Boolean(options?.hasHeaderPosition);
  const precision = options?.precision ?? 2;
  const rawReason = (signal.reason ?? '').trim();

  const metaParts: string[] = [signal.strategy_name];
  if (signal.win_rate > 0) {
    let winPart = `胜率 ${signal.win_rate.toFixed(0)}%`;
    if (profile && profile.oos_trade_count > 0) {
      winPart += `(外${signal.oos_win_rate.toFixed(0)}%)`;
    }
    metaParts.push(winPart);
  }
  if (signal.confidence === 'low') {
    metaParts.push('弱模型');
  }
  metaParts.push(compactRegimeLabel(signal.market_regime));

  const compactMeta =
    signal.win_rate > 0
      ? `${signal.strategy_name} ${Math.round(signal.win_rate)}%`
      : signal.strategy_name;

  let reason = rawReason;
  if (signal.kind === 'hold' && HOLD_DUPLICATE_REASON_RE.test(rawReason)) {
    reason = '';
  } else if (
    hasHeaderPosition &&
    (signal.kind === 'sell' || signal.kind === 'stop_loss')
  ) {
    reason = rawReason.replace(TRAILING_POSITION_PNL_RE, '').trim();
  }

  let winRateFull = '';
  if (signal.win_rate > 0) {
    winRateFull = `1年胜率 ${signal.win_rate.toFixed(0)}%`;
    if (profile && profile.oos_trade_count > 0) {
      winRateFull += ` (样本外 ${signal.oos_win_rate.toFixed(0)}%)`;
    }
  }
  const fullTitle = [
    signal.strategy_name,
    confidenceLabel(signal.confidence),
    winRateFull,
    `大盘${regimeLabel(signal.market_regime)}`,
    rawReason,
  ]
    .filter(Boolean)
    .join(' · ');

  let positionPnlText = '';
  let positionPnlTone: 'up' | 'down' | '' = '';
  if (!hasHeaderPosition && signal.has_position && signal.position_pnl_pct != null) {
    positionPnlText = formatSignedPct(signal.position_pnl_pct, 1);
    positionPnlTone = signal.position_pnl_pct >= 0 ? 'up' : 'down';
  }

  return {
    badge: signal.badge_text || signalKindLabel(signal.kind),
    tone: signalTone(signal.kind),
    meta: metaParts.join(' · '),
    compactMeta,
    reason,
    fullTitle,
    positionPnlText,
    positionPnlTone,
    stopLossText: signal.stop_loss_price != null ? signal.stop_loss_price.toFixed(precision) : '',
    targetText: signal.target_price != null ? signal.target_price.toFixed(precision) : '',
  };
}

export interface StrategyLogicDoc {
  id: StrategyId;
  name: string;
  tag: string;
  holding: string;
  summary: string;
  scene: string;
  premise: string;
  entry: string;
  near: string;
  stopLoss: string;
  takeProfit: string;
}

/**
 * 4 套低自由度波段策略的完整规则说明，与 `crates/quant-core/src/strategy/templates.rs`
 * 保持逐项对齐，供策略工作台内联摘要与规则弹窗共用。
 */
export const STRATEGY_LOGIC_DOCS: readonly StrategyLogicDoc[] = [
  {
    id: 'ma_trend_swing',
    name: '均线波段',
    tag: '中线趋势 · 高盈亏比',
    holding: '中线持仓（最长 45 交易日）',
    summary: '站稳 MA60 下由 MA10 上穿 MA20 启动波段；不设 10 天短线退出与 +2.5×ATR 封顶，以 MA10 下穿 MA20 或 -10% 硬止损离场，大涨 +28% 后启用宽幅移动止盈。',
    scene: '适合沿日/周线均线走主升波段的强势标的，靠 2–4 倍高盈亏比博取主升浪，不追求高频短打胜率。',
    premise: '收盘站稳 MA60，且 BIAS(20) ≤ 12% 防止极端加速段追高；个股自身走强时不被大盘轻度回调锁死（周线多头额外加分）。',
    entry: 'MA10 上穿 MA20 形成趋势金叉，且当日收盘站上 MA10、非涨停封死。',
    near: '站稳 MA60 且 MA10 逼近 MA20（差距在 -1.5% 内）、当日收阳站上 MA20，等待金叉确认。',
    stopLoss: '宽幅灾难硬止损约 -10%（min(买价×0.90, 买价 - 2.2×ATR14)，底线 -12%），避免正常均线洗盘被甩下车。',
    takeProfit: '不设收益封顶：趋势延续则一路持有，仅在 MA10 下穿 MA20、或大涨超 +28% 后回撤 2.5×ATR14 时止盈退出；满 45 日仍未走出 +15% 主升段按纪律退出。',
  },
  {
    id: 'trend_pullback',
    name: '顺势回踩',
    tag: '多头深回踩 · 洗盘低吸',
    holding: '最长 15 交易日',
    summary: '多头底盘下等待深回踩（跌破 MA20 下沿或触及 MA30 且 RSI6 ≤ 42）缩量企稳低吸；破 MA60×0.94 或 -2.2×ATR 止损，反抽 MA10+2% 或 +2.6×ATR 止盈。',
    scene: '中期上升趋势中的深度洗盘低吸，避开刚碰 MA10/MA20 就接盘吃二次回踩的假信号。',
    premise: 'MA60 走平/向上或 MA20 ≥ MA60，且现价未深破 MA60（≥ MA60×0.955）；个股自身处于 MA20 ≥ MA60 强势结构时不被大盘轻度回调锁死。',
    entry: '价格深回踩至 MA20 下方（BIAS(20) ≤ -3.5%）或触及 MA30（BIAS(20) ≤ -1.5%），同时 RSI(6) ≤ 42、量比 ≤ 1.35 且收阳/止跌或长下影线 ≥ 35%。',
    near: '多头底盘完好，价格已回落至 MA20 下方 2%+ 或逼近 MA30 且 RSI(6) ≤ 46，等待止跌确认。',
    stopLoss: 'max(买价 - 2.2×ATR14, 买价×0.91)，持仓期间有效跌破 MA60×0.94 立即止损（不再因单日轻破 MA20 误止损）。',
    takeProfit: '到达买价 + 2.6×ATR14（至少 +6%）或反抽至 MA10×1.02（浮盈 ≥ 3.5%）止盈；浮盈超 1.8×ATR 后回撤 1.5×ATR（且浮盈 ≥ 2%）移动止盈；满 15 交易日退出。',
  },
  {
    id: 'volume_breakout',
    name: '放量突破',
    tag: '低波蓄势 · 动量启动',
    holding: '最长 10 交易日',
    summary: '低波蓄势（布林带宽分位 ≤ 55%）后实体阳线放量（≥1.5x）突破 20 日高点；回落突破位 -2.5% 止损，+3×ATR 止盈。',
    scene: '平台横盘收敛后的首次放量突破，捕捉主升段启动点。',
    premise: '大盘非弱势；前一日布林带 60 日带宽分位 ≤ 55%（前期低波蓄势）、收盘站上 MA20，且 BIAS(20) ≤ 12% 防止高位追涨。',
    entry: '饱满阳线（上影线 ≤ 45%）收盘有效突破前 20 个交易日收盘高点，同时显著放量（5 日量比 ≥ 1.50x 且 20 日量比 ≥ 1.30x）。',
    near: '蓄势形态完好，价格逼近 20 日突破位（-2.2% ~ +0.8%）、收阳且量比 ≥ 1.15x。',
    stopLoss: 'max(突破位×0.97, 买价 - 1.5×ATR14)，单笔底线 -7.5%；持仓期跌回突破位下方 2.5% 防假突破止损。',
    takeProfit: '到达买价 + 3.0×ATR14（至少 +6%）止盈；盈利后沿 MA5 / 1.5×ATR 移动止盈；高位放量滞涨阴线退出；满 10 交易日时间退出。',
  },
  {
    id: 'oversold_rebound',
    name: '超跌反弹',
    tag: '震荡回归 · 快进快出',
    holding: '最长 7 交易日',
    summary: '排除单边崩盘股，触及布林下轨/BIAS ≤ -6.5% 且 RSI 超卖止跌时介入；反抽至 MA10/布林中轨快进快出。',
    scene: '非崩盘个股的急跌情绪修复，允许在大盘震荡/弱势中捕捉均值回归。',
    premise: '严格排雷单边崩盘股：近 20 日跌幅不能超过 -28%，且现价不能深跌至 MA60×0.78 下方。',
    entry: '触及布林下轨（低点 ≤ 下轨×1.012）或 BIAS(20) ≤ -6.5%，同时 RSI(6) ≤ 28 或 RSI(14) ≤ 34，且出现止跌反包 / 长下影线（≥ 40%）/ MACD 绿柱缩短配合温和量能。',
    near: '已进入布林下轨或负乖离超跌区（RSI(6) ≤ 34 或 BIAS(20) ≤ -5.5%），等待止跌 K 线确认。',
    stopLoss: 'min(买入日最低×0.985, 买价 - 1.5×ATR14)，单笔底线 -7.5%。',
    takeProfit: '反抽至 MA10 或布林中轨附近（且浮盈 ≥ 1.5%）即止盈落袋；满 7 交易日快进快出不恋战。',
  },
] as const;

// ── 跨分组买卖点汇总、分组圆点与盘中提醒格式化（桌面行情条 / 主界面 / 手机端共用） ──

export type GroupSignalTopTone = 'stop' | 'buy' | 'sell' | 'watch' | null;

export interface GroupSignalSummary {
  strongCount: number;
  actionableCount: number;
  stopCount: number;
  buyCount: number;
  sellCount: number;
  watchCount: number;
  /** 组内最高优先级信号的视觉色调；无任何可操作信号时为 null。 */
  topTone: GroupSignalTopTone;
  /** 悬停提示摘要，如 `1 破位止损 · 2 推荐买点`。 */
  tooltip: string;
}

/** 统计一组标的（自动按 `market:code` 去重并过滤非 A 股）的买卖点分布与最高优先级色调。 */
export function summarizeGroupSignals(
  stocks: readonly { code: string; market: string }[],
  getSignal: (code: string, market?: string) => LiveSignal | null | undefined,
): GroupSignalSummary {
  const seen = new Set<string>();
  let stopCount = 0;
  let buyCount = 0;
  let sellCount = 0;
  let watchCount = 0;

  for (const s of stocks) {
    if (!isEligibleAShare(s.code, s.market)) continue;
    const key = `${s.market}:${s.code}`;
    if (seen.has(key)) continue;
    seen.add(key);

    const sig = getSignal(s.code, s.market);
    if (!sig) continue;
    switch (sig.kind) {
      case 'stop_loss':
        stopCount += 1;
        break;
      case 'buy':
        buyCount += 1;
        break;
      case 'sell':
        sellCount += 1;
        break;
      case 'watch_buy':
        watchCount += 1;
        break;
    }
  }

  const strongCount = stopCount + buyCount + sellCount;
  const actionableCount = strongCount + watchCount;
  const topTone: GroupSignalTopTone =
    stopCount > 0
      ? 'stop'
      : buyCount > 0
        ? 'buy'
        : sellCount > 0
          ? 'sell'
          : watchCount > 0
            ? 'watch'
            : null;

  const parts: string[] = [];
  if (stopCount > 0) parts.push(`${stopCount} 破位止损`);
  if (buyCount > 0) parts.push(`${buyCount} 推荐买点`);
  if (sellCount > 0) parts.push(`${sellCount} 推荐卖点`);
  if (watchCount > 0) parts.push(`${watchCount} 临近买点`);

  return {
    strongCount,
    actionableCount,
    stopCount,
    buyCount,
    sellCount,
    watchCount,
    topTone,
    tooltip: parts.join(' · '),
  };
}

/**
 * 筛选并排序全部出现可操作买卖点的标的（跨分组按 `market:code` 去重）。
 *
 * 排序优先级：
 * 1. `recentKeys` 中刚刚触发的新信号置顶（同为新信号时仍按风控等级排序）；
 * 2. 风控/信号等级：止损 > 推荐买点 > 推荐卖点 > 临近买点；
 * 3. 1 年回测胜率降序 → 综合评分降序。
 */
export function sortItemsBySignal<T extends { code: string; market: string }>(
  items: readonly T[],
  getSignal: (code: string, market?: string) => LiveSignal | null | undefined,
  recentKeys?: ReadonlySet<string>,
): T[] {
  const seen = new Set<string>();
  const matched: { item: T; sig: LiveSignal; recent: boolean }[] = [];

  for (const item of items) {
    if (!isEligibleAShare(item.code, item.market)) continue;
    const key = `${item.market}:${item.code}`;
    if (seen.has(key)) continue;
    seen.add(key);

    const sig = getSignal(item.code, item.market);
    if (!sig || !isActionableSignal(sig.kind)) continue;
    matched.push({
      item,
      sig,
      recent: Boolean(recentKeys?.has(key)),
    });
  }

  matched.sort((a, b) => {
    if (a.recent !== b.recent) return a.recent ? -1 : 1;
    const rankDiff = signalSortRank(b.sig.kind) - signalSortRank(a.sig.kind);
    if (rankDiff !== 0) return rankDiff;
    if (b.sig.win_rate !== a.sig.win_rate) return b.sig.win_rate - a.sig.win_rate;
    return b.sig.score - a.sig.score;
  });

  return matched.map((m) => m.item);
}

/** 持仓聚合视图的风控置顶权重：破位止损 > 推荐卖点 > 其余保持自选稳定顺位。 */
function positionExitUrgency(kind: SignalKind | undefined | null): number {
  if (kind === 'stop_loss') return 2;
  if (kind === 'sell') return 1;
  return 0;
}

/**
 * 跨分组自动汇总全部已录入持仓成本的标的（含 A 股、ETF/LOF、港美股，自动按 `market:code` 去重并排除指数）。
 *
 * 排序规则：触发「破位止损 / 推荐卖点」的强风控信号置顶（止损优先于卖点，刚触发的新提醒排在同级最前）；
 * 其余持仓严格保留原列表稳定顺位，避免盘中 2 秒刷新时行位来回跳动。
 */
export function sortItemsByPosition<T extends { code: string; market: string; kind?: 'index' | 'stock' }>(
  items: readonly T[],
  hasPosition: (code: string, market?: string) => boolean,
  getSignal?: (code: string, market?: string) => LiveSignal | null | undefined,
  recentKeys?: ReadonlySet<string>,
): T[] {
  const seen = new Set<string>();
  const matched: { item: T; urgency: number; recent: boolean; order: number }[] = [];

  for (let i = 0; i < items.length; i++) {
    const item = items[i];
    if (!supportsPosition(item.code, item.market, item.kind)) continue;
    const key = `${item.market}:${item.code}`;
    if (seen.has(key)) continue;
    seen.add(key);

    if (!hasPosition(item.code, item.market)) continue;
    const sig = isEligibleAShare(item.code, item.market)
      ? getSignal?.(item.code, item.market)
      : undefined;
    const urgency = positionExitUrgency(sig?.kind);
    matched.push({
      item,
      urgency,
      recent: urgency > 0 && Boolean(recentKeys?.has(key)),
      order: i,
    });
  }

  matched.sort((a, b) => {
    if (a.urgency !== b.urgency) return b.urgency - a.urgency;
    if (a.recent !== b.recent) return a.recent ? -1 : 1;
    return a.order - b.order;
  });

  return matched.map((m) => m.item);
}

export interface SignalAlertBannerDisplay {
  /** 极简触发标签：`止损` / `新买` / `新卖` / `临买` */
  badge: string;
  /** 主展示文案：单只显示标的名，多只显示 `标的名 等N只` */
  text: string;
  /** 右侧辅助短文：单只显示策略简标或盈亏，多只显示 `N条` */
  rightText: string;
  tone: SignalVisualTone;
  /** 完整悬停提示（列出全部新触发标的与理由） */
  title: string;
  /** 最高优先级的主标信号（用于悬停呼出双图浮窗或点击定位） */
  primary: LiveSignal;
  count: number;
}

function alertBadgeText(kind: SignalKind): string {
  switch (kind) {
    case 'stop_loss':
      return '止损';
    case 'buy':
      return '新买';
    case 'sell':
      return '新卖';
    case 'watch_buy':
      return '临买';
    default:
      return '信号';
  }
}

/** 格式化盘中提醒条展示信息（220px 桌面行情条与手机端横幅共用）。 */
export function formatSignalAlertBanner(
  alerts: readonly SignalAlertEvent[],
): SignalAlertBannerDisplay | null {
  if (alerts.length === 0) return null;

  const sorted = [...alerts].sort((a, b) => {
    const rankDiff = signalSortRank(b.signal.kind) - signalSortRank(a.signal.kind);
    if (rankDiff !== 0) return rankDiff;
    if (b.signal.win_rate !== a.signal.win_rate) return b.signal.win_rate - a.signal.win_rate;
    return b.triggered_at - a.triggered_at;
  });

  const primary = sorted[0].signal;
  const tone = signalTone(primary.kind);
  const badge = alertBadgeText(primary.kind);
  const count = sorted.length;

  const text = count === 1 ? primary.name : `${primary.name} 等${count}只`;

  let rightText = '';
  if (count > 1) {
    rightText = `${count}条`;
  } else if (primary.has_position && primary.position_pnl_pct != null) {
    const sign = primary.position_pnl_pct >= 0 ? '+' : '';
    rightText = `盈${sign}${primary.position_pnl_pct.toFixed(1)}%`;
  } else if (primary.kind === 'buy' && primary.win_rate > 0) {
    rightText = `${Math.round(primary.win_rate)}%`;
  } else if (primary.current_price > 0) {
    rightText = primary.current_price.toFixed(2);
  }

  const title = sorted
    .map(
      (ev) =>
        `${ev.signal.name} · ${ev.signal.badge_text || signalKindLabel(ev.signal.kind)}（${ev.signal.reason}）`,
    )
    .join('\n');

  return {
    badge,
    text,
    rightText,
    tone,
    title,
    primary,
    count,
  };
}

/** 手机端 HTTP 轮询的盘中提醒去重状态（与 Rust `IntradayAlertTracker` 同口径）。 */
export interface PolledAlertState {
  initialized: boolean;
  date: string;
  prevKinds: Map<string, SignalKind>;
  alerted: Set<string>;
}

export function createPolledAlertState(): PolledAlertState {
  return {
    initialized: false,
    date: '',
    prevKinds: new Map(),
    alerted: new Set(),
  };
}

export function consumePolledSignalAlerts(
  state: PolledAlertState,
  input: {
    session: string | undefined;
    today: string;
    items: readonly { code: string; market: string; signal?: LiveSignal | null }[];
    mode: TickerSignalAlertMode;
    nowSec: number;
  },
): SignalAlertEvent[] {
  if (state.date !== input.today) {
    state.date = input.today;
    state.alerted.clear();
  }

  const isTrading =
    input.session === 'MorningTrade' || input.session === 'AfternoonTrade';
  const nextKinds = new Map<string, SignalKind>();
  const alerts: SignalAlertEvent[] = [];

  for (const it of input.items) {
    if (!isEligibleAShare(it.code, it.market) || !it.signal) continue;
    const key = `${it.market}:${it.code}`;
    const sig = it.signal;
    nextKinds.set(key, sig.kind);

    const dedupeKey = `${key}|${sig.kind}`;
    const prevKind = state.prevKinds.get(key);

    if (!state.initialized || !isTrading || prevKind === undefined) {
      if (isActionableSignal(sig.kind)) {
        state.alerted.add(dedupeKey);
      }
      continue;
    }

    if (prevKind === sig.kind) continue;
    if (!matchesSignalAlertMode(sig.kind, input.mode)) continue;
    if (state.alerted.has(dedupeKey)) continue;

    state.alerted.add(dedupeKey);
    alerts.push({
      signal: sig,
      previous_kind: prevKind,
      triggered_at: input.nowSec,
    });
  }

  state.prevKinds = nextKinds;
  state.initialized = true;

  alerts.sort((a, b) => {
    const rankDiff = signalSortRank(b.signal.kind) - signalSortRank(a.signal.kind);
    if (rankDiff !== 0) return rankDiff;
    return b.signal.win_rate - a.signal.win_rate;
  });

  return alerts;
}

/** 策略工作台排行表可排序的列。`price` 与 `change_pct` 共用「最新价 / 涨跌」一列。 */
export type StrategyTableSortKey =
  | 'name'
  | 'price'
  | 'change_pct'
  | 'signal'
  | 'strategy'
  | 'confidence'
  | 'win_rate'
  | 'oos_win_rate'
  | 'profit_factor'
  | 'expectancy'
  | 'max_drawdown'
  | 'trade_count'
  | 'position_pnl';

export type StrategyTableSortDir = 'asc' | 'desc';

/** 表头排序用的一行。缺行情、无样本、无持仓用 null，排序时沉底，不跟 0 混在一起。 */
export interface StrategyTableSortInput {
  name: string;
  price: number | null;
  changePct: number | null;
  signalKind: SignalKind | null;
  /** 刚刚触发的新信号。只在「实时信号」列里置顶。 */
  recentAlert: boolean;
  strategyName: string;
  confidence: ConfidenceLevel;
  winRate: number;
  tradeCount: number;
  oosWinRate: number;
  oosTradeCount: number;
  profitFactor: number;
  expectancyPct: number;
  /** 回撤幅度，正数。排序时换成界面上的负百分比。 */
  maxDrawdownPct: number;
  positionPnlPct: number | null;
}

const CONFIDENCE_RANK: Record<ConfidenceLevel, number> = {
  high: 3,
  medium: 2,
  low: 1,
};

/** 文字列首次点击按升序（名称、策略名）；数值列首次点击按降序（更大 / 更优在前）。 */
export function defaultStrategyTableSortDir(key: StrategyTableSortKey): StrategyTableSortDir {
  return key === 'name' || key === 'strategy' ? 'asc' : 'desc';
}

function finiteOrNull(v: number | null | undefined): number | null {
  return v != null && Number.isFinite(v) ? v : null;
}

/** 没有成交样本时界面显示「--」，不能拿库里的 0 去跟真实 0% 比。 */
function sampleOrNull(hasSample: boolean, value: number): number | null {
  return hasSample ? finiteOrNull(value) : null;
}

/**
 * 比较两个可选数值。
 * 返回 null：两边都缺，交给调用方做次级比较。
 * 返回 0：两边都有且相等。
 * 缺值永远排在有值之后，不受升降序影响。
 */
function cmpOptional(a: number | null, b: number | null, dir: StrategyTableSortDir): number | null {
  if (a == null && b == null) return null;
  if (a == null) return 1;
  if (b == null) return -1;
  if (a === b) return 0;
  return dir === 'asc' ? a - b : b - a;
}

function cmpText(a: string, b: string, dir: StrategyTableSortDir): number {
  const diff = a.localeCompare(b, 'zh-CN', { numeric: true });
  if (diff === 0) return 0;
  return dir === 'asc' ? diff : -diff;
}

/**
 * 策略工作台表头排序。
 * 同值时按名称升序垫底，避免升降序切换时同分组内部乱跳。
 * 「实时信号」降序与原先工具条一致：新信号置顶，再按止损 > 买点 > 卖点 > 临近 > 持仓 > 观望，同级比胜率。
 */
export function compareStrategyTableRows(
  a: StrategyTableSortInput,
  b: StrategyTableSortInput,
  key: StrategyTableSortKey,
  dir: StrategyTableSortDir,
): number {
  const byName = () => cmpText(a.name, b.name, 'asc') || 0;

  const numThenName = (av: number | null, bv: number | null, useDir: StrategyTableSortDir = dir) => {
    const diff = cmpOptional(av, bv, useDir);
    if (diff == null || diff === 0) return byName();
    return diff;
  };

  switch (key) {
    case 'name':
      return cmpText(a.name, b.name, dir);
    case 'strategy':
      return cmpText(a.strategyName, b.strategyName, dir) || byName();
    case 'price':
      return numThenName(finiteOrNull(a.price), finiteOrNull(b.price));
    case 'change_pct':
      return numThenName(finiteOrNull(a.changePct), finiteOrNull(b.changePct));
    case 'signal': {
      const score = (row: StrategyTableSortInput) =>
        (row.recentAlert ? 1_000 : 0) + signalSortRank(row.signalKind);
      const primary = cmpOptional(score(a), score(b), dir);
      if (primary) return primary;
      return numThenName(
        sampleOrNull(a.tradeCount > 0, a.winRate),
        sampleOrNull(b.tradeCount > 0, b.winRate),
        'desc',
      );
    }
    case 'confidence':
      return numThenName(CONFIDENCE_RANK[a.confidence], CONFIDENCE_RANK[b.confidence]);
    case 'win_rate':
      return numThenName(
        sampleOrNull(a.tradeCount > 0, a.winRate),
        sampleOrNull(b.tradeCount > 0, b.winRate),
      );
    case 'oos_win_rate':
      return numThenName(
        sampleOrNull(a.oosTradeCount > 0, a.oosWinRate),
        sampleOrNull(b.oosTradeCount > 0, b.oosWinRate),
      );
    case 'profit_factor':
      return numThenName(
        sampleOrNull(a.tradeCount > 0, a.profitFactor),
        sampleOrNull(b.tradeCount > 0, b.profitFactor),
      );
    case 'expectancy':
      return numThenName(
        sampleOrNull(a.tradeCount > 0, a.expectancyPct),
        sampleOrNull(b.tradeCount > 0, b.expectancyPct),
      );
    case 'max_drawdown':
      // 界面写成负百分比，降序时回撤更小（更接近 0）的在前，箭头方向和数字增减一致。
      return numThenName(
        finiteOrNull(a.maxDrawdownPct) == null ? null : -a.maxDrawdownPct,
        finiteOrNull(b.maxDrawdownPct) == null ? null : -b.maxDrawdownPct,
      );
    case 'trade_count':
      return numThenName(a.tradeCount, b.tradeCount);
    case 'position_pnl':
      return numThenName(finiteOrNull(a.positionPnlPct), finiteOrNull(b.positionPnlPct));
  }
}

// ── 策略规则文档、筛选与格式化共享常量/工具（桌面端与手机端共用） ──

export interface StrategyEngineDocItem {
  lead?: string;
  leadTone?: 'up' | 'accent';
  body: string;
}

export interface StrategyEngineDocSection {
  title: string;
  items: readonly StrategyEngineDocItem[];
}

export const STRATEGY_ENGINE_DOCS: readonly StrategyEngineDocSection[] = [
  {
    title: '1. 标的池与大盘基准状态机',
    items: [
      { lead: '严格仅分析 A 股个股', body: '仅纳入 GP-A，自动排除 ETF、LOF、指数、B 股及港美股。' },
      { lead: '板块自动匹配大盘基准', body: '沪深主板 → 上证指数，创业板 → 创业板指，科创板 → 科创50，北交所 → 北证50。' },
      { lead: '三态环境', body: '指数站上 MA20 且 MA20 走平/向上为多头；跌破 MA20 且向下（或双破 MA20/MA60）为弱势；其余为震荡。' },
    ],
  },
  {
    title: '2. 严格 A 股 T+1 回测与摩擦成本',
    items: [
      { lead: '数据区间', body: '拉取近 360 根前复权日 K，前 65 根用于 MA60/布林带预热，近 1 年（最多 242 交易日）进入评估。' },
      { lead: '真实交易约束', body: '严格遵守 T+1（买入当日不可卖）；涨停封死不买入；一字跌停自动顺延至打开日卖出。' },
      { lead: '双边真实成本', body: '每笔平仓统一扣除 0.30% 综合成本（买/卖各万 2.5 佣金 + 卖出万 5 印花税 + 双边 0.20% 滑点）。' },
    ],
  },
  {
    title: '3. Walk-Forward 样本外验证与双轨置信度',
    items: [
      { lead: '样本切分', body: '保留完整 1 年（前 2/3 样本内、后 1/3 样本外）防幸存者偏差，并额外展示「当前趋势段 & 有效验证均线」作为趋势成色参考。' },
      { lead: '高置信（双轨任一达标）', leadTone: 'up', body: '① 短打高胜率轨：≥6 笔、胜率 ≥60%、盈亏比 ≥1.2、期望 >0 且样本外 ≥2 笔（胜率 ≥50%、期望 >0）；② 趋势高盈亏比轨（均线波段 / 放量突破）：有效 ≥3 笔、胜率 ≥35%、均盈/均亏 ≥2.0、PF ≥1.8、期望 ≥+2.0% 且样本外为正。' },
      { lead: '中置信（双轨任一达标）', leadTone: 'accent', body: '① 短打轨：≥4 笔、胜率 ≥55%、期望 >0 且样本外未恶化；② 趋势轨：有效 ≥2 笔、胜率 ≥28%、PF ≥1.35、期望 ≥+0.8% 且样本外 ≥0（在途大赚波段纳入样本外参考）。' },
      { lead: '弱/不适用', body: '未达门槛时拒绝硬推买点，但已录入持仓的标的仍保留止损/风控卖出提示。' },
    ],
  },
  {
    title: '4. 盘中 2 秒实时融合与防闪烁',
    items: [
      { lead: '在途 K 线合成', body: '每次实时报价更新时与历史日 K 内存合成今日在途 K 线，结合 30 秒级同分钟量比实时判定。' },
      { lead: '大盘冰点降级', body: '全市场上涨家数占比 <25% 时，买点自动降级为「临买观察」，避免逆大势硬买。' },
      { lead: '分时 VWAP 防追高', body: '对候选买点抽检当日分时均价，现价高于分时均价 +3.5% 以上时降级提示「等待回踩」。' },
      { lead: '防闪烁与持仓融合', body: '由观望切入强买/卖需连续 3 轮（约 6 秒）确认并带冷却期；录入持仓成本后，自定义止损/止盈与策略 ATR 风控共同生效（止损最高优先级）。' },
    ],
  },
];

export const STRATEGY_BENCHMARKS: ReadonlyArray<{ code: string; label: string }> = [
  { code: 'sh000001', label: '上证' },
  { code: 'sz399006', label: '创业板' },
  { code: 'sh000688', label: '科创50' },
  { code: 'bj899050', label: '北证50' },
];

export type StrategyFilterMode = 'all' | 'actionable' | 'buy' | 'high' | 'position';

export const STRATEGY_FILTER_OPTIONS: ReadonlyArray<{ value: StrategyFilterMode; label: string }> = [
  { value: 'all', label: '全部' },
  { value: 'actionable', label: '买卖信号' },
  { value: 'buy', label: '买点关注' },
  { value: 'high', label: '高置信' },
  { value: 'position', label: '持仓中' },
];

export function filterStrategyRows<
  T extends { profile: StockStrategyProfile; signal?: LiveSignal | null; position?: StockPosition | null },
>(rows: readonly T[], mode: StrategyFilterMode): T[] {
  switch (mode) {
    case 'actionable':
      return rows.filter((r) => r.signal && isActionableSignal(r.signal.kind));
    case 'buy':
      return rows.filter((r) => r.signal?.kind === 'buy' || r.signal?.kind === 'watch_buy');
    case 'high':
      return rows.filter((r) => r.profile.confidence === 'high');
    case 'position':
      return rows.filter((r) => Boolean(r.position));
    default:
      return [...rows];
  }
}

export function formatProfitFactor(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v) || v < 0) return '--';
  return v >= 99 ? '99+' : v.toFixed(2);
}

export function pctToneClass(v: number | null | undefined): 'up' | 'down' | 'flat' {
  if (v == null || !Number.isFinite(v) || Math.abs(v) < 1e-6) return 'flat';
  return v > 0 ? 'up' : 'down';
}
