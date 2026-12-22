// src/utils/strategyFormat.ts — 统一「趋势分时回调」策略与实时买卖点信号格式化工具
//
// 桌面行情条（220px）、自选表、悬停浮窗、主策略工作台与手机端共用同一套口径，
// 确保文案、阶段分队、优先级与配色语义完全一致。
import type {
  ConfidenceLevel,
  ExitReason,
  LiveSignal,
  MarketRegime,
  SignalAlertEvent,
  SignalKind,
  StockPosition,
  StockStage,
  StockStrategyProfile,
  StrategyId,
  StrategyTradeRecord,
  StrengthTag,
  TrendContextSummary,
} from '@/types';
import type { TickerSignalAlertMode, TickerSignalMode } from './prefs';
import { cnCategory, formatIndexCode } from './format';

/** 提取统一策略的历史模拟逐笔交易记录（供日 K 标注与策略工作台共用）。 */
export function bestStrategyTrades(profile: StockStrategyProfile | null | undefined): StrategyTradeRecord[] {
  if (!profile) return [];
  const best = profile.all_strategies.find((s) => s.strategy === profile.best_strategy)
    ?? profile.all_strategies[0];
  return best?.trades ?? [];
}

/** 是否仅 A 股个股（GP-A；保留供行业属性/兼容参考）。 */
export function isEligibleAShare(code: string, market: string): boolean {
  return market.toUpperCase() === 'CN' && cnCategory(code) === 'GP-A';
}

/** 是否纳入统一量化信号与策略分析系统（CN A 股个股 GP-A + 场内 ETF，排除指数/LOF/B股/港美股）。 */
export function isStrategyEligible(code: string, market: string): boolean {
  if (market.toUpperCase() !== 'CN') return false;
  const cat = cnCategory(code);
  return cat === 'GP-A' || cat === 'ETF';
}

/** 客观强弱标签排序优先级（仅作同级/中性态排位）。 */
export function strengthTagPriority(tag: StrengthTag | null | undefined): number {
  switch (tag) {
    case 'counter_strong':
      return 4;
    case 'sector_lead':
      return 3;
    case 'sector_lag':
      return 2;
    case 'sustained_weak':
      return 1;
    default:
      return 0;
  }
}

/** 阶段分队显示名称。 */
export function stageLabel(stage: StockStage | null | undefined): string {
  switch (stage) {
    case 'pullback_ready':
      return '回调到位';
    case 'wait_b_wave':
      return '等B浪';
    case 'wait_pullback':
      return '等回调';
    default:
      return '趋势破';
  }
}

/** 阶段排序权重（今日盯买 > 等B浪 > 等回调 > 趋势破）。 */
export function stageSortRank(stage: StockStage | null | undefined): number {
  switch (stage) {
    case 'pullback_ready':
      return 4;
    case 'wait_b_wave':
      return 3;
    case 'wait_pullback':
      return 2;
    default:
      return 1;
  }
}

export interface MarketThermometerDisplay {
  label: string;
  guidance: string;
  compact: string;
  tone: 'bull' | 'neutral' | 'bear';
}

/** 中证1000 大盘温度计文案与仓位指引（双端行情条与工作台共用）。 */
export function formatMarketThermometer(
  regime: MarketRegime | null | undefined,
): MarketThermometerDisplay {
  switch (regime) {
    case 'bullish':
      return {
        label: '多头顺风',
        guidance: '正常仓',
        compact: '多头顺风 · 正常仓',
        tone: 'bull',
      };
    case 'bearish':
      return {
        label: '弱势期',
        guidance: '仅逆势双多头',
        compact: '弱势期 · 仅逆势双多头',
        tone: 'bear',
      };
    default:
      return {
        label: '震荡模糊',
        guidance: '减半仓/仅1h均价',
        compact: '震荡模糊 · 减半仓/仅1h均价',
        tone: 'neutral',
      };
  }
}

/** 统一策略信号列排序分：可操作信号优先（止损 > 买 > 卖 > 临买 > 持仓），中性态按阶段与强弱排位。 */
export function unifiedSignalSortScore(signal: LiveSignal | null | undefined): number {
  if (!signal) return 0;
  const base = signalSortRank(signal.kind) * 100;
  if (signal.kind === 'neutral') {
    return base + stageSortRank(signal.stage) * 10 + strengthTagPriority(signal.strength_context?.tag);
  }
  return base + strengthTagPriority(signal.strength_context?.tag);
}

/** 是否支持录入持仓成本与展示图表成本线（仅排除指数）。 */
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

/** 格式化行情条 / 手机端紧凑持仓副行数据。 */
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
      return '试错观察';
    case 'sell':
      return '卖出减仓';
    case 'stop_loss':
      return '破N止损';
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
      return '参考';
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

/** 格式化日周趋势 + 回调天数/幅度 + 支撑均线 + N字止损摘要（双端共用）。 */
export function formatTrendSummaryBadge(
  summary: TrendContextSummary | null | undefined,
): string {
  if (!summary) return '';
  if (summary.stage_note) return summary.stage_note;
  const parts: string[] = [];
  parts.push(summary.weekly_bullish ? '周线多头' : '周线未共振');
  if (summary.validated_ma) {
    parts.push(`${summary.validated_ma}验证${summary.ma_bounce_count}次`);
  }
  if (summary.in_uptrend && summary.trend_start_date) {
    const sign = summary.trend_return_pct >= 0 ? '+' : '';
    parts.push(`趋势${summary.trend_days}天(${sign}${summary.trend_return_pct.toFixed(1)}%)`);
  }
  return parts.join(' · ');
}

export function formatPullbackShort(days?: number, depthPct?: number): string {
  if (!days || days <= 0 || depthPct == null || !Number.isFinite(depthPct) || depthPct <= 0) {
    return '';
  }
  return `${days}天-${Math.round(depthPct)}%`;
}

export function exitReasonLabel(reason: ExitReason): string {
  switch (reason) {
    case 'stop_loss':
      return '破N止损';
    case 'take_profit':
      return '达标止盈';
    case 'trailing_stop':
      return '破MA10止盈';
    case 'volume_stall':
      return '放量滞涨';
    case 'time_stop':
      return '时间退出';
  }
}

export type TickerSignalVisualTone =
  | SignalVisualTone
  | 'strength-up'
  | 'strength-down'
  | 'strength-weak';

export interface TickerSignalDisplay {
  badge: string;
  meta: string;
  contextTag?: string;
  rightText: string;
  tone: TickerSignalVisualTone;
  strong: boolean;
  isStrengthOnly?: boolean;
  tentative?: boolean;
  title: string;
}

export interface FormatTickerSignalOptions {
  showStrengthWhenNeutral?: boolean;
}

/**
 * 将 `LiveSignal` 格式化为行情条 220px 宽与手机行紧凑副行数据。
 * 去除杂乱胜率百分比，聚焦「动作标签 + 分时状态/回调进度 + 关键价位（止/盈/距）」。
 */
export function formatTickerSignal(
  signal: LiveSignal | null | undefined,
  mode: TickerSignalMode,
  options?: FormatTickerSignalOptions,
): TickerSignalDisplay | null {
  if (!signal || mode === 'off') return null;
  if (!isStrategyEligible(signal.code, signal.market)) return null;

  const sc = signal.strength_context ?? null;
  const hasStrengthTag = Boolean(sc && sc.tag);

  if (!isActionableSignal(signal.kind)) {
    if (
      signal.kind === 'neutral' &&
      mode === 'active' &&
      options?.showStrengthWhenNeutral &&
      hasStrengthTag &&
      sc
    ) {
      const sTone: TickerSignalVisualTone =
        sc.tone === 'up'
          ? 'strength-up'
          : sc.tone === 'down'
            ? 'strength-down'
            : 'strength-weak';
      return {
        badge: sc.label,
        meta: sc.industry_name ?? '',
        rightText: sc.metric_text,
        tone: sTone,
        strong: false,
        isStrengthOnly: true,
        ...(sc.phase === 'early' ? { tentative: true } : {}),
        title: sc.note || signal.reason,
      };
    }
    if (mode === 'active') return null;
  }

  const tone = signalTone(signal.kind);
  const strong =
    signal.kind === 'buy' || signal.kind === 'sell' || signal.kind === 'stop_loss';
  const contextTag = hasStrengthTag && sc?.short_tag ? sc.short_tag : undefined;
  const badge = signal.badge_text || signalKindLabel(signal.kind);

  let meta = '';
  let rightText = '';

  if (signal.has_position && signal.position_pnl_pct != null) {
    const sign = signal.position_pnl_pct >= 0 ? '+' : '';
    rightText = `盈${sign}${signal.position_pnl_pct.toFixed(1)}%`;
    if (signal.intraday_tag && signal.intraday_tag !== badge) {
      meta = signal.intraday_tag;
    }
  } else if (signal.kind === 'buy') {
    const stopRef = signal.stop_loss_price ?? signal.n_stop_price;
    if (stopRef != null && stopRef > 0) {
      rightText = `止${stopRef.toFixed(2)}`;
    }
    if (signal.intraday_tag && signal.intraday_tag !== badge && !signal.intraday_tag.includes('放量回踩')) {
      meta = signal.intraday_tag;
    }
  } else if (signal.kind === 'watch_buy') {
    if (signal.reference_price != null && signal.reference_price > 0) {
      const dist = ((signal.current_price - signal.reference_price) / signal.reference_price) * 100;
      const sign = dist >= 0 ? '+' : '';
      rightText = `距${sign}${dist.toFixed(1)}%`;
    } else if (signal.n_stop_price != null && signal.n_stop_price > 0) {
      rightText = `止${signal.n_stop_price.toFixed(2)}`;
    }
  } else if (signal.kind === 'stop_loss') {
    const stopRef = signal.stop_loss_price ?? signal.n_stop_price;
    rightText = stopRef != null && stopRef > 0 ? `破${stopRef.toFixed(2)}` : '';
  } else if (signal.kind === 'sell') {
    rightText =
      signal.target_price != null && signal.target_price > 0
        ? `目${signal.target_price.toFixed(2)}`
        : signal.stop_loss_price != null && signal.stop_loss_price > 0
          ? `止${signal.stop_loss_price.toFixed(2)}`
          : '';
  } else if (signal.kind === 'neutral') {
    // Show concise pullback info instead of legacy "弱模型"
    const pbText = formatPullbackShort(signal.pullback_days, signal.pullback_depth_pct);
    rightText = pbText || (signal.n_stop_price != null && signal.n_stop_price > 0 ? `止${signal.n_stop_price.toFixed(2)}` : '');
  }

  const baseTitle = `${signal.strategy_name} · ${signal.reason}`;
  const title = hasStrengthTag && sc?.note ? `${baseTitle}\n强弱：${sc.note}` : baseTitle;

  return {
    badge,
    meta,
    ...(contextTag ? { contextTag } : {}),
    rightText,
    tone,
    strong,
    title,
  };
}

export function formatSignedPct(v: number | null | undefined, digits = 2): string {
  if (v == null || !Number.isFinite(v)) return '--';
  const sign = v > 0 ? '+' : '';
  return `${sign}${v.toFixed(digits)}%`;
}

export interface DetailStrengthChip {
  label: string;
  metric: string;
  tone: 'up' | 'down' | 'weak';
  note: string;
  tentative?: boolean;
}

export interface DetailSignalStripDisplay {
  badge: string;
  tone: SignalVisualTone;
  meta: string;
  compactMeta: string;
  reason: string;
  strengthChip?: DetailStrengthChip | null;
  factorsText: string;
  fullTitle: string;
  positionPnlText: string;
  positionPnlTone: 'up' | 'down' | '';
  stopLossText: string;
  targetText: string;
  intradayTag?: string;
}

const HOLD_DUPLICATE_REASON_RE = /^持仓跟踪(?:[（(].*[）)])?$/;
const TRAILING_POSITION_PNL_RE = /[（(]持仓浮[盈亏][^）)]*[）)]\s*$/;

function compactRegimeLabel(regime: MarketRegime): string {
  switch (regime) {
    case 'bullish':
      return '中证多头';
    case 'bearish':
      return '弱势期';
    default:
      return '震荡期';
  }
}

/**
 * 格式化详情面板/浮窗/手机抽屉的统一信号条：
 * 展示「阶段与日周状态 + 分时微观标签 + N字止损价」，去除旧版评分因子噪音。
 */
export function formatDetailSignalStrip(
  signal: LiveSignal,
  profile?: StockStrategyProfile | null,
  options?: { hasHeaderPosition?: boolean; precision?: number },
): DetailSignalStripDisplay {
  const hasHeaderPosition = Boolean(options?.hasHeaderPosition);
  const precision = options?.precision ?? 2;
  const rawReason = (signal.reason ?? '').trim();
  const ts = profile?.trend_summary ?? null;

  const metaParts: string[] = [];
  if (ts?.daily_bullish && ts?.weekly_bullish) {
    metaParts.push('日周双多头');
  } else if (signal.stage) {
    metaParts.push(stageLabel(signal.stage));
  }
  const pbDays = signal.pullback_days ?? ts?.pullback_days ?? 0;
  const pbDepth = signal.pullback_depth_pct ?? ts?.pullback_depth_pct ?? 0;
  if (pbDays > 0 && pbDepth > 0) {
    metaParts.push(`回调${pbDays}天(-${pbDepth.toFixed(1)}%)`);
  }
  if (signal.intraday_tag) {
    metaParts.push(signal.intraday_tag);
  }
  metaParts.push(compactRegimeLabel(signal.market_regime));

  const compactMetaParts: string[] = [];
  if (signal.stage) compactMetaParts.push(stageLabel(signal.stage));
  if (signal.intraday_tag && signal.intraday_tag !== signal.badge_text) {
    compactMetaParts.push(signal.intraday_tag);
  }

  let reason = rawReason;
  if (signal.kind === 'hold' && HOLD_DUPLICATE_REASON_RE.test(rawReason)) {
    reason = '';
  } else if (
    hasHeaderPosition &&
    (signal.kind === 'sell' || signal.kind === 'stop_loss')
  ) {
    reason = rawReason.replace(TRAILING_POSITION_PNL_RE, '').trim();
  }

  const sc = signal.strength_context ?? null;
  const strengthChip: DetailStrengthChip | null =
    sc && sc.tag && (sc.tone === 'up' || sc.tone === 'down' || sc.tone === 'weak')
      ? {
          label: sc.label,
          metric: sc.metric_text,
          tone: sc.tone,
          note: sc.note,
          ...(sc.phase === 'early' ? { tentative: true } : {}),
        }
      : null;

  const stopVal = signal.stop_loss_price ?? signal.n_stop_price ?? ts?.n_stop_price ?? null;
  const stopLossText = stopVal != null && stopVal > 0 ? stopVal.toFixed(precision) : '';
  const targetText =
    signal.target_price != null && signal.target_price > 0
      ? signal.target_price.toFixed(precision)
      : '';

  const fullTitle = [
    signal.strategy_name,
    signal.stage ? stageLabel(signal.stage) : '',
    pbDays > 0 && pbDepth > 0 ? `回调${pbDays}天(-${pbDepth.toFixed(1)}%)` : '',
    stopLossText ? `N字止损 ${stopLossText}` : '',
    `大盘${regimeLabel(signal.market_regime)}`,
    rawReason,
    strengthChip?.note ? `强弱：${strengthChip.note}` : '',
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
    compactMeta: compactMetaParts.join(' · ') || signal.strategy_name,
    reason,
    strengthChip,
    factorsText: '',
    fullTitle,
    positionPnlText,
    positionPnlTone,
    stopLossText,
    targetText,
    ...(signal.intraday_tag ? { intradayTag: signal.intraday_tag } : {}),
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

/** 统一策略「趋势分时回调」规则文档（桌面端与手机端说明共用）。 */
export const STRATEGY_LOGIC_DOCS: readonly StrategyLogicDoc[] = [
  {
    id: 'trend_pullback',
    name: '趋势分时回调',
    tag: '日周双多头 · 分时微观雷达',
    holding: '波段持有（分批止盈 / 破N止损 / 破MA10退出）',
    summary: '只做日K+周K双多头标的，按「时间×幅度」过滤急杀接飞刀与高位超涨；4~20 天黄金回调到位后用 1 分钟分时微观形态择时买入，以 10 日 N 字低点止损，达一目标先「止盈减4成」锁利，余仓「持·守10」骑主升。',
    scene: '适用于趋势明确、波段回调的 A 股个股与场内 ETF；用中证1000大盘温度计控制整体仓位风险。',
    premise: '日线 MA20 ≥ MA60×0.99 且收盘 ≥ MA60×0.97；滚动周线 MA5 ≥ MA10×0.995 且周 MA10 走平向上；过滤距 MA60 乖离 >30% 的高位派发，当日涨幅须 ≤5%；急杀(1~4天跌≥10%)或深调(≥16%)必须等待 A 浪反弹与 B 浪二探完成。',
    entry: '主买点「买·1h均」：4~20 天黄金回调窗口内、分时连续 60 分钟站稳上涨均价线且不追高（当日涨幅≤5%、盘中涨幅≤5%）；若放量(>1.3x)，等回踩均价线企稳 10 分钟以上触发「买·放量踩」。',
    near: '左侧试错「试·稳2次」：回踩支撑均线分时两次稳住(间隔≥25分钟)且低点抬高、大盘未跌超1%，可轻仓试错；「等踩均价」提示放量拉升不追高。',
    stopLoss: '10 日 N 字结构止损：跌破手动填写的「N字止损价」（未填时按止损百分比或近 10 日低点×0.99），止损幅度隔离在 -2.5%~-10% 以防毛刺扫损，全时段零延迟警示。',
    takeProfit: '分批止盈锁利：达一目标 2.2×ATR（个股 +5%~+12% / ETF +3.5%~+8%）提示「止盈减4成」，余仓防守上移至成本附近；余仓 6 成「持·守10」用 MA10 持续 1h 走弱骑主升。昨破 MA5 且持续 1h 走弱提示「破5减」；盈利且双多头时冲高偏离均价线跌破触发「反T高抛」。',
  },
] as const;

// ── 跨分组买卖点汇总、分组圆点与盘中提醒格式化 ──

export type GroupSignalTopTone = 'stop' | 'buy' | 'sell' | 'watch' | null;

export interface GroupSignalSummary {
  strongCount: number;
  actionableCount: number;
  stopCount: number;
  buyCount: number;
  sellCount: number;
  watchCount: number;
  topTone: GroupSignalTopTone;
  tooltip: string;
}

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
    if (!isStrategyEligible(s.code, s.market)) continue;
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
  if (stopCount > 0) parts.push(`${stopCount} 破N止损`);
  if (buyCount > 0) parts.push(`${buyCount} 买点`);
  if (sellCount > 0) parts.push(`${sellCount} 卖出/反T`);
  if (watchCount > 0) parts.push(`${watchCount} 试错/等踩`);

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

export function sortItemsBySignal<T extends { code: string; market: string }>(
  items: readonly T[],
  getSignal: (code: string, market?: string) => LiveSignal | null | undefined,
  recentKeys?: ReadonlySet<string>,
): T[] {
  const seen = new Set<string>();
  const matched: { item: T; sig: LiveSignal; recent: boolean }[] = [];

  for (const item of items) {
    if (!isStrategyEligible(item.code, item.market)) continue;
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
    return b.sig.score - a.sig.score;
  });

  return matched.map((m) => m.item);
}

function positionExitUrgency(kind: SignalKind | undefined | null): number {
  if (kind === 'stop_loss') return 2;
  if (kind === 'sell') return 1;
  return 0;
}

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
    const sig = isStrategyEligible(item.code, item.market)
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
  badge: string;
  text: string;
  rightText: string;
  tone: SignalVisualTone;
  title: string;
  primary: LiveSignal;
  count: number;
}

function alertBadgeText(signal: LiveSignal): string {
  if (signal.badge_text) return signal.badge_text;
  switch (signal.kind) {
    case 'stop_loss':
      return '破N止损';
    case 'buy':
      return '买点';
    case 'sell':
      return '卖出';
    case 'watch_buy':
      return '试错';
    default:
      return '信号';
  }
}

/** 格式化盘中提醒条展示信息（桌面 220px 行情条与手机横幅共用）。 */
export function formatSignalAlertBanner(
  alerts: readonly SignalAlertEvent[],
): SignalAlertBannerDisplay | null {
  if (alerts.length === 0) return null;

  const sorted = [...alerts].sort((a, b) => {
    const rankDiff = signalSortRank(b.signal.kind) - signalSortRank(a.signal.kind);
    if (rankDiff !== 0) return rankDiff;
    if (b.signal.score !== a.signal.score) return b.signal.score - a.signal.score;
    return b.triggered_at - a.triggered_at;
  });

  const primary = sorted[0].signal;
  const tone = signalTone(primary.kind);
  const badge = alertBadgeText(primary);
  const count = sorted.length;

  const text = count === 1 ? primary.name : `${primary.name} 等${count}只`;

  let rightText = '';
  if (count > 1) {
    rightText = `${count}条`;
  } else if (primary.has_position && primary.position_pnl_pct != null) {
    const sign = primary.position_pnl_pct >= 0 ? '+' : '';
    rightText = `盈${sign}${primary.position_pnl_pct.toFixed(1)}%`;
  } else if ((primary.kind === 'buy' || primary.kind === 'stop_loss') && (primary.stop_loss_price ?? primary.n_stop_price)) {
    const sp = primary.stop_loss_price ?? primary.n_stop_price!;
    rightText = primary.kind === 'stop_loss' ? `破${sp.toFixed(2)}` : `止${sp.toFixed(2)}`;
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

/** 手机端 HTTP 轮询的盘中提醒去重状态。 */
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
    if (!isStrategyEligible(it.code, it.market) || !it.signal) continue;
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
    return b.signal.score - a.signal.score;
  });

  return alerts;
}

export type StrategyTableSortKey =
  | 'name'
  | 'price'
  | 'change_pct'
  | 'signal'
  | 'stage'
  | 'pullback_depth'
  | 'n_stop'
  | 'profit_factor'
  | 'win_rate'
  | 'trade_count'
  | 'position_pnl';

export type StrategyTableSortDir = 'asc' | 'desc';

export interface StrategyTableSortInput {
  name: string;
  price: number | null;
  changePct: number | null;
  signalKind: SignalKind | null;
  recentAlert: boolean;
  stage: StockStage;
  pullbackDepthPct: number;
  nStopPrice: number | null;
  profitFactor: number;
  winRate: number;
  tradeCount: number;
  positionPnlPct: number | null;
}

export function defaultStrategyTableSortDir(key: StrategyTableSortKey): StrategyTableSortDir {
  return key === 'name' ? 'asc' : 'desc';
}

function finiteOrNull(v: number | null | undefined): number | null {
  return v != null && Number.isFinite(v) ? v : null;
}

function sampleOrNull(hasSample: boolean, value: number): number | null {
  return hasSample ? finiteOrNull(value) : null;
}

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
    case 'price':
      return numThenName(finiteOrNull(a.price), finiteOrNull(b.price));
    case 'change_pct':
      return numThenName(finiteOrNull(a.changePct), finiteOrNull(b.changePct));
    case 'signal': {
      const score = (row: StrategyTableSortInput) =>
        (row.recentAlert ? 1_000 : 0) + signalSortRank(row.signalKind) * 10 + stageSortRank(row.stage);
      const primary = cmpOptional(score(a), score(b), dir);
      if (primary) return primary;
      return numThenName(
        sampleOrNull(a.tradeCount > 0, a.profitFactor),
        sampleOrNull(b.tradeCount > 0, b.profitFactor),
        'desc',
      );
    }
    case 'stage':
      return numThenName(stageSortRank(a.stage), stageSortRank(b.stage));
    case 'pullback_depth':
      return numThenName(finiteOrNull(a.pullbackDepthPct), finiteOrNull(b.pullbackDepthPct));
    case 'n_stop':
      return numThenName(finiteOrNull(a.nStopPrice), finiteOrNull(b.nStopPrice));
    case 'profit_factor':
      return numThenName(
        sampleOrNull(a.tradeCount > 0, a.profitFactor),
        sampleOrNull(b.tradeCount > 0, b.profitFactor),
      );
    case 'win_rate':
      return numThenName(
        sampleOrNull(a.tradeCount > 0, a.winRate),
        sampleOrNull(b.tradeCount > 0, b.winRate),
      );
    case 'trade_count':
      return numThenName(a.tradeCount, b.tradeCount);
    case 'position_pnl':
      return numThenName(finiteOrNull(a.positionPnlPct), finiteOrNull(b.positionPnlPct));
  }
}

// ── 规则说明、温度计基准与今日待办分队筛选 ──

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
    title: '1. 中证1000 温度计与日周双多头过滤',
    items: [
      { lead: '中证1000 市场温度计', leadTone: 'accent', body: '以中证1000（sh000852）作为中小盘趋势股晴雨表：多头顺风正常仓、震荡模糊减半仓/仅1h均价线、弱势期仅盯逆势双多头。' },
      { lead: '日K + 周K 双多头', body: '统一纳入 CN A 股个股与场内 ETF，过滤掉指数、LOF 与非双多头标的，从根源减少弱势股逆势抄底损耗。' },
    ],
  },
  {
    title: '2. 时间×幅度回调分期与 1 分钟微观雷达',
    items: [
      { lead: '4~20 天黄金回调窗口', body: '回调到位要求 4~20 天消化，并过滤距 MA60 乖离 >30% 的高位超涨与当日涨幅 >5% 的追高；1~4 天急杀 ≥10% 或总回调 ≥16% 的标的自动归入「等B浪」，必须完成 A 浪反弹与 B 浪二探企稳后才开放买点雷达。' },
      { lead: '双端后台自动扫描', leadTone: 'up', body: '桌面端与云端在交易时段每 30 秒自动为「持仓 + 回调到位」标的抓取 1 分钟分时，计算 1h 均价线、回踩企稳、套牢陷阱、尾盘新低与反T状态。' },
    ],
  },
  {
    title: '3. 10 日 N 字止损与分批止盈锁利',
    items: [
      { lead: '10 日 N 字结构止损', body: '以近 10 日低点作为 N 字防守位，止损幅度隔离在 -2.5%~-10%；支持在持仓设置中直接填入「N字止损价」（可一键填入系统识别的低点），优先级高于百分比止损与自动低点×0.99。' },
      { lead: '达一目标止盈减4成', leadTone: 'up', body: '浮盈达到 2.2×ATR 一目标（个股 +5%~+12% / ETF +3.5%~+8%）时提示「止盈减4成」锁利，并将余仓防守上移至成本附近；余仓 6 成「持·守10」，结合 MA10 持续 1h 走弱骑主升，减少瞬间毛刺被洗出局。' },
    ],
  },
  {
    title: '4. 2.5 年 T+1 历史回测参考',
    items: [
      { lead: '真实摩擦成本', body: '回测窗口覆盖近 750 根前复权日 K（约 2.5 年），严格遵守 T+1、涨停不可买、跌停顺延卖出；个股双边成本 0.30%，ETF 0.15%。' },
      { lead: '盈亏比优先口径', body: '回测结果仅作历史结构参考，不再以黑盒评分或胜率百分比干扰盘中信号判断；交易决策以阶段、分时形态与 N 字风控为准。' },
    ],
  },
];

export const STRATEGY_BENCHMARKS: ReadonlyArray<{ code: string; label: string }> = [
  { code: 'sh000852', label: '中证1000' },
  { code: 'sh000001', label: '上证' },
  { code: 'sz399006', label: '创业板' },
  { code: 'sh000688', label: '科创50' },
];

export type StrategyFilterMode =
  | 'all'
  | 'actionable'
  | 'pullback_ready'
  | 'wait_b_wave'
  | 'wait_pullback'
  | 'trend_broken'
  | 'position';

export const STRATEGY_FILTER_OPTIONS: ReadonlyArray<{ value: StrategyFilterMode; label: string }> = [
  { value: 'all', label: '全部' },
  { value: 'actionable', label: '有信号' },
  { value: 'pullback_ready', label: '今日盯买' },
  { value: 'wait_b_wave', label: '等B浪' },
  { value: 'wait_pullback', label: '等回调' },
  { value: 'trend_broken', label: '趋势破' },
  { value: 'position', label: '持仓' },
];

export interface TickerStageTabSpec {
  stage: StockStage;
  shortLabel: string;
  label: string;
  desc: string;
}

/** 双端行情条「策略分队」固定顺序（固定 4 档保证肌肉记忆）。 */
export const TICKER_STAGE_TABS: readonly TickerStageTabSpec[] = [
  { stage: 'pullback_ready', shortLabel: '盯买', label: '今日盯买', desc: '日周双多头回调到位，重点盯分时买点' },
  { stage: 'wait_b_wave', shortLabel: '等B浪', label: '等B浪', desc: '急杀或深调，等A浪反弹后B浪二探' },
  { stage: 'wait_pullback', shortLabel: '等回调', label: '等回调', desc: '日周双多头趋势中，等待回调机会' },
  { stage: 'trend_broken', shortLabel: '趋势破', label: '趋势破', desc: '日K或周K趋势暂未共振' },
] as const;

/** 解析行情条标的当前所属策略阶段：实时信号优先，其次回退画像趋势摘要。 */
export function resolveTickerItemStage(
  signal?: LiveSignal | null,
  profile?: StockStrategyProfile | null,
): StockStage | null {
  return signal?.stage ?? profile?.trend_summary?.stage ?? null;
}

/** 按策略阶段过滤、去重并排序（最近提醒置顶 → 统一信号排序分降序 → 原顺序）。 */
export function sortItemsByStage<T extends { code: string; market: string }>(
  items: readonly T[],
  stage: StockStage,
  getStage: (code: string, market?: string) => StockStage | null | undefined,
  getSignal?: (code: string, market?: string) => LiveSignal | null | undefined,
  recentKeys?: ReadonlySet<string>,
): T[] {
  const seen = new Set<string>();
  const matched: { item: T; recent: boolean; score: number; order: number }[] = [];

  for (let i = 0; i < items.length; i++) {
    const item = items[i];
    if (!isStrategyEligible(item.code, item.market)) continue;
    const key = `${item.market}:${item.code}`;
    if (seen.has(key)) continue;
    seen.add(key);

    if (getStage(item.code, item.market) !== stage) continue;
    const sig = getSignal?.(item.code, item.market);
    matched.push({
      item,
      recent: Boolean(recentKeys?.has(key)),
      score: unifiedSignalSortScore(sig),
      order: i,
    });
  }

  matched.sort((a, b) => {
    if (a.recent !== b.recent) return a.recent ? -1 : 1;
    if (a.score !== b.score) return b.score - a.score;
    return a.order - b.order;
  });

  return matched.map((m) => m.item);
}

export function resolveRowStage(
  profile: StockStrategyProfile,
  signal?: LiveSignal | null,
): StockStage {
  return signal?.stage ?? profile.trend_summary?.stage ?? 'trend_broken';
}

export function filterStrategyRows<
  T extends { profile: StockStrategyProfile; signal?: LiveSignal | null; position?: StockPosition | null },
>(rows: readonly T[], mode: StrategyFilterMode): T[] {
  switch (mode) {
    case 'actionable':
      return rows.filter((r) => r.signal && isActionableSignal(r.signal.kind));
    case 'pullback_ready':
      return rows.filter((r) => resolveRowStage(r.profile, r.signal) === 'pullback_ready');
    case 'wait_b_wave':
      return rows.filter((r) => resolveRowStage(r.profile, r.signal) === 'wait_b_wave');
    case 'wait_pullback':
      return rows.filter((r) => resolveRowStage(r.profile, r.signal) === 'wait_pullback');
    case 'trend_broken':
      return rows.filter((r) => resolveRowStage(r.profile, r.signal) === 'trend_broken');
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
