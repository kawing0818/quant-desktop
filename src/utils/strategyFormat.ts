// src/utils/strategyFormat.ts — 统一「趋势分时回调」策略与实时买卖点信号格式化工具
//
// 桌面行情条（220px）、自选表、悬停浮窗、个股详情与手机端共用同一套口径，
// 确保文案、阶段分队、优先级与配色语义完全一致。
import type {
  AttentionTier,
  RadarStatus,
  RadarSetup,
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

/** 提取统一策略的历史模拟逐笔交易记录（供日 K 标注与个股回测共用）。 */
export function bestStrategyTrades(profile: StockStrategyProfile | null | undefined): StrategyTradeRecord[] {
  if (!profile) return [];
  const best = profile.all_strategies.find((s) => s.strategy === profile.best_strategy)
    ?? profile.all_strategies[0];
  return best?.trades ?? [];
}

type Signal = LiveSignal | null | undefined;

export function resolveAttentionTier(sig: Signal): AttentionTier {
  if (sig?.attention_tier) return sig.attention_tier;
  switch (sig?.kind) {
    case 'stop_loss':
    case 'sell': return 'position_alert';
    case 'buy': return 'buy_triggered';
    case 'watch_buy': return 'buy_approaching';
    default: return 'quiet';
  }
}

export function isFocusSignal(sig: Signal): boolean {
  return resolveAttentionTier(sig) !== 'quiet';
}

const tiers = { position_alert: 3, buy_triggered: 2, buy_approaching: 1, quiet: 0 };
type BadgeTone = 'risk' | 'buy' | 'alt' | 'near' | 'quiet';
const radarStyles: Record<RadarStatus, [BadgeTone, number]> = {
  stop_loss_hit: ['risk', 4], near_stop_loss: ['risk', 3],
  intraday_fade_trim: ['alt', 2], trailing_take_profit: ['alt', 1],
  buy_breakout: ['buy', 3], buy_pullback_ma20: ['buy', 2], buy_deep_rebound: ['alt', 1],
  near_breakout: ['near', 3], near_ma20: ['near', 3],
  early_watch: ['near', 2], afternoon_caution: ['near', 2], deep_watch: ['near', 1],
  holding_safe: ['quiet', 5], watch_quiet: ['quiet', 4], overheated: ['quiet', 3],
  defense_blocked: ['quiet', 2], weak_excluded: ['quiet', 1],
};

export function radarBadgeTone(sig: Signal): BadgeTone {
  if (sig?.radar_status) return radarStyles[sig.radar_status][0];
  switch (resolveAttentionTier(sig)) {
    case 'position_alert': return sig?.kind === 'sell' ? 'alt' : 'risk';
    case 'buy_triggered': return 'buy';
    case 'buy_approaching': return 'near';
    default: return 'quiet';
  }
}

export function focusSortScore(sig: Signal): number {
  return tiers[resolveAttentionTier(sig)] * 10 + (sig?.radar_status ? radarStyles[sig.radar_status][1] : 0);
}

export interface CompactTickerBadge {
  text: string;
  tone: Exclude<BadgeTone, 'quiet'>;
  title?: string;
}

const compactLabels: Partial<Record<RadarStatus, string>> = {
  stop_loss_hit: '破位', near_stop_loss: '破位近', intraday_fade_trim: '减仓',
  trailing_take_profit: '止盈', buy_breakout: '突破', buy_pullback_ma20: '回踩',
  buy_deep_rebound: '反包', near_ma20: '近MA20', near_breakout: '近突破',
  deep_watch: '深调', early_watch: '早盘', afternoon_caution: '午后',
};

export function formatCompactTickerBadge(sig: Signal): Required<CompactTickerBadge> | null {
  if (!sig || !isFocusSignal(sig)) return null;
  const tone = radarBadgeTone(sig);
  const text = sig.radar_status && compactLabels[sig.radar_status];
  const limit = sig.invalidation_price == null ? ''
    : ` · ${sig.has_position ? '止损' : '失效'} ${sig.invalidation_price}`;
  return {
    text: text || sig.badge_text.slice(0, 4),
    tone: tone === 'quiet' ? 'near' : tone,
    title: `${sig.badge_text} · ${sig.reason}${limit}`,
  };
}

export interface WatchSignalSubrow {
  label: string;
  tone: Exclude<BadgeTone, 'quiet'>;
  rightText: string;
  shortTag: string;
  title: string;
}

const watchLabels: Partial<Record<RadarStatus, string>> = {
  stop_loss_hit: '破位止损', near_stop_loss: '逼近止损', intraday_fade_trim: '冲高减仓',
  trailing_take_profit: '移动止盈', buy_breakout: '平台突破', buy_pullback_ma20: '回踩MA20',
  buy_deep_rebound: '深调反包', near_ma20: '临近MA20', near_breakout: '临近突破',
  deep_watch: '深调观察', early_watch: '早盘观察', afternoon_caution: '午后观察',
};

export function formatWatchSignalSubrow(sig: Signal, precision = 2): WatchSignalSubrow | null {
  if (!sig || !isFocusSignal(sig)) return null;
  const badge = formatCompactTickerBadge(sig);
  const label = (sig.radar_status && watchLabels[sig.radar_status]) || sig.badge_text || '重点关注';
  const invalidation = sig.invalidation_price;
  const key = sig.key_level_price;
  const stop = sig.stop_loss_price ?? sig.n_stop_price;
  let rightText = sig.resonance_tag ?? '';
  let title = `${sig.badge_text} · ${sig.reason}`;
  if (invalidation != null && Number.isFinite(invalidation) && invalidation > 0) {
    rightText = `${sig.has_position ? '止损' : '失效'} ${invalidation.toFixed(precision)}`;
    title += ` · ${rightText}`;
  } else if (key != null && Number.isFinite(key) && key > 0) {
    rightText = `${sig.key_level_label || '参考'} ${key.toFixed(precision)}`;
  } else if (stop != null && Number.isFinite(stop) && stop > 0) {
    rightText = `止损 ${stop.toFixed(precision)}`;
  }
  return { label, tone: badge?.tone ?? 'near', shortTag: badge?.text ?? label, rightText, title };
}

export function formatCompositeRegime(regime: MarketRegime | null | undefined) {
  switch (regime) {
    case 'bullish': return { label: '大盘顺风', shortLabel: '顺风', guidance: '容许趋势持有', tone: 'bull' } as const;
    case 'bearish': return { label: '逆风防守', shortLabel: '防守', guidance: '暂停新开仓', tone: 'bear' } as const;
    default: return { label: '震荡分化', shortLabel: '震荡', guidance: '短线快打为主', tone: 'neutral' } as const;
  }
}

export function radarSetupLabel(setup: RadarSetup | null | undefined): string {
  switch (setup) {
    case 'breakout_a2': return '平台突破';
    case 'pullback_ma20_a1': return '回踩MA20';
    case 'deep_rebound_b1': return '深调反包';
    default: return '';
  }
}

export function formatBacktestPanelData(profile: StockStrategyProfile | null | undefined, precision: number) {
  const tradeCount = profile?.trade_count ?? 0;
  const avg = profile?.expectancy_pct ?? 0;
  return {
    tradeCount,
    sampleLow: tradeCount < 4,
    winRateText: profile && tradeCount ? `${profile.win_rate.toFixed(1)}%` : '--',
    profitFactorText: profile && tradeCount ? profile.profit_factor.toFixed(2) : '--',
    avgReturnText: tradeCount ? formatSignedPct(avg) : '--',
    avgReturnTone: avg > 0 ? 'up' : avg < 0 ? 'down' : 'neutral',
    rows: [...bestStrategyTrades(profile)]
      .sort((a, b) => b.entry_date.localeCompare(a.entry_date))
      .map(trade => ({
        trade,
        entryDate: trade.entry_date,
        entryReason: trade.entry_reason || radarSetupLabel(trade.setup) || '日线买点',
        initialStopText: trade.initial_stop_price?.toFixed(precision) ?? '--',
        peakReturnText: trade.peak_return_pct == null ? '--' : formatSignedPct(trade.peak_return_pct, 1),
        entryRules: trade.entry_rules?.length ? trade.entry_rules : [
          trade.entry_reason || radarSetupLabel(trade.setup) || '日线买点',
          `收盘入场 ${trade.entry_price.toFixed(precision)}`,
        ],
        exitRules: trade.exit_rules?.length ? trade.exit_rules : [
          `持有 ${trade.holding_days} 个交易日，${trade.exit_note || exitReasonLabel(trade.exit_reason)}`,
          `退出价 ${trade.exit_price.toFixed(precision)} · 净收益 ${formatSignedPct(trade.return_pct)}`,
        ],
        exitDate: trade.exit_date,
        setupLabel: radarSetupLabel(trade.setup),
        regimeLabel: trade.regime === 'bearish' ? '逆风' : formatCompositeRegime(trade.regime).shortLabel,
        entryPriceText: trade.entry_price.toFixed(precision),
        exitPriceText: trade.exit_price.toFixed(precision),
        returnPct: trade.return_pct,
        returnText: formatSignedPct(trade.return_pct),
        holdingDays: trade.holding_days,
        exitNote: trade.exit_note || exitReasonLabel(trade.exit_reason),
      })),
  };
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

export function formatMarketThermometer(
  regime: MarketRegime | null | undefined,
): MarketThermometerDisplay {
  switch (regime) {
    case 'bullish': return { label: '顺风', guidance: '容许趋势持有', compact: '顺风 · 趋势持有', tone: 'bull' };
    case 'bearish': return { label: '防守', guidance: '暂停新开仓', compact: '防守 · 暂停开仓', tone: 'bear' };
    default: return { label: '震荡', guidance: '短线快打', compact: '震荡 · 短线快打', tone: 'neutral' };
  }
}

/** 新版按盯盘层级排序，旧数据沿用阶段与强弱排位。 */
export function unifiedSignalSortScore(signal: LiveSignal | null | undefined): number {
  if (!signal) return 0;
  if (signal.attention_tier || signal.radar_status) return focusSortScore(signal);
  const base = signalSortRank(signal.kind) * 10_000;
  const stage = signal.kind === 'neutral' ? stageSortRank(signal.stage) * 1_000 : 0;
  const setup = signal.stage === 'pullback_ready' && !signal.has_position ? signal.score * 5 : 0;
  return base + stage + setup + strengthTagPriority(signal.strength_context?.tag);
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
      return '企稳观察';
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

/** Holdings never inherit today's moving structure from a watchlist profile. */
export function resolveStopPrice(
  position: StockPosition | null | undefined,
  signal: LiveSignal | null | undefined,
  summary: TrendContextSummary | null | undefined,
): number | null {
  if (position) {
    const manual = position.stop_loss_price ?? (position.stop_loss_pct
      ? position.cost_price * (1 - position.stop_loss_pct / 100) : null);
    const stop = manual ?? position.auto_stop_price ?? (signal?.has_position
      ? signal.stop_loss_price ?? signal.n_stop_price : null);
    return position.partial_tp_done ? Math.max(stop ?? 0, position.cost_price * 0.985) : stop ?? null;
  }
  return signal ? signal.stop_loss_price ?? signal.n_stop_price ?? null : summary?.n_stop_price ?? null;
}

export function exitReasonLabel(reason: ExitReason): string {
  switch (reason) {
    case 'stop_loss':
      return '破N止损';
    case 'take_profit':
      return '达标止盈';
    case 'trailing_stop':
      return '破MA10退出';
    case 'volume_stall':
      return '放量滞涨';
    case 'time_stop':
      return '未启动退出';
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
    const riskWatch = signal.kind === 'hold' && ['破5预警', '触止·T+1', '待确认减仓'].includes(signal.badge_text);
    if (mode === 'active' && !riskWatch) return null;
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

  const stopVal = resolveStopPrice(null, signal, ts);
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
    summary: '日周双多头回调至支撑区后先观察。收复 MA5 并通过分时确认才提示买入。N 字低点按入场时的结构固定。',
    scene: '适用于 A 股和场内 ETF。中证1000 温度计仅辅助观察市场环境。',
    premise: '日线 MA20 ≥ MA60×0.99，价格 ≥ MA60×0.97，周均线保持多头，距 MA60 不超过 +30%。1~4 天回撤 ≥10% 或总回撤 ≥16% 时等 B 浪。反弹后再回落，守住前低且收复 MA5 才算企稳。',
    entry: '距支撑均线不超过 3%，昨日低于 MA5，今日收阳并收复 MA5，涨幅不超过 5%。分时约 1 小时站稳上升的均价线，提示「买·1h均」。量比超过 1.3 倍时等回踩企稳至少 10 分钟，超过 2.2 倍不追。',
    near: '分时两次回踩稳住、低点持平或抬高时提示「观·稳2次」，只供观察。缺少分时确认时不发正式买点。',
    stopLoss: '手动 N字止损价优先，其次为百分比止损。自动止损采用本段高点后至入场的最低价，B 浪采用二探低点。持满 5 个交易日后，若最高收盘浮盈未达 2% 且收盘低于成本和 MA10，提示未启动退出。',
    takeProfit: '首个目标为 2.2×ATR（个股 +5%~+12%，ETF +3.5%~+8%），提示「止盈减4成」。实际减仓后在持仓中勾选确认，余仓增加成本下方 1.5% 的收盘保护。启动后破 MA5 只预警，昨收低于 MA10 且今日分时持续走弱约 1 小时才提示趋势退出。',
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
  if (watchCount > 0) parts.push(`${watchCount} 观察/等踩`);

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

/** 桌面盯盘：持仓按退出紧急程度、组内顺序排列，剩余信号同分时保留股票池顺序。 */
export function buildTickerWatchSections<T extends { code: string; market: string }>(
  groupItems: readonly T[],
  pool: readonly T[],
  hasPosition: (code: string, market?: string) => boolean,
  getSignal: (code: string, market?: string) => Signal,
) {
  const positions = sortItemsByPosition([...groupItems, ...pool], hasPosition, getSignal);
  const seen = new Set(positions.map(item => `${item.market}:${item.code}`));
  const signals: { item: T; score: number }[] = [];
  for (const item of pool) {
    const key = `${item.market}:${item.code}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const signal = getSignal(item.code, item.market);
    if (isFocusSignal(signal)) signals.push({ item, score: focusSortScore(signal) });
  }
  signals.sort((a, b) => b.score - a.score);
  return { positions, signals: signals.map(({ item }) => item) };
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
      return '观察';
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
  setupScore?: number;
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
      const setup = cmpOptional(a.setupScore ?? 0, b.setupScore ?? 0, dir);
      if (setup) return setup;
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
      { lead: '回调到位仅供观察', body: '普通回调 4~20 天、深度至少 4%，价格距支撑均线不超过 3%。同类优先看 5~10 天、缩量或低点抬高。止损距离超过第一目标空间时降低排序。急跌或深调需先反弹至少 6% 站上 MA5，再从反弹高点回落至少 5%，后续守住低点并收复 MA5。反弹创新高重新等二探。' },
      { lead: '正式买点', body: STRATEGY_LOGIC_DOCS[0].entry },
      { lead: '双端后台自动扫描', leadTone: 'up', body: '桌面端与云端在交易时段每 30 秒自动为「持仓 + 回调到位」标的抓取 1 分钟分时，计算 1h 均价线、回踩企稳、套牢陷阱、尾盘新低与反T状态。' },
    ],
  },
  {
    title: '3. 结构止损与持仓阶段',
    items: [
      { lead: '入场低点与未启动退出', body: STRATEGY_LOGIC_DOCS[0].stopLoss },
      { lead: '止盈减4成与余仓保护', leadTone: 'up', body: STRATEGY_LOGIC_DOCS[0].takeProfit },
    ],
  },
  {
    title: '4. 近 2.5 年日线模拟',
    items: [
      { lead: '成交假设', body: '最多读取 750 根前复权日 K，最近最多 625 根用于回测。按 T+1，日内触及 N 字低点按止损价模拟，跳空低开取开盘价，一字跌停顺延。往返成本按个股 0.30%、ETF 0.15% 估算。' },
      { lead: '日线与实盘的区别', body: '日线模拟用收复 MA5 代替分时确认，连续两日收在 MA10 下方模拟已启动后的趋势退出。除结构止损外按收盘价模拟，含首次止盈的 40% 仓位。历史胜率不代表真实分时成交结果。' },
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
