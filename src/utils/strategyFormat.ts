// src/utils/strategyFormat.ts — V8 雷达策略与实时买卖点信号格式化工具
//
// 桌面行情条、自选表、悬停浮窗、个股详情、历史回测台与手机端共用同一套口径，
// 确保文案、注意力分层、排序优先级与配色语义完全一致。
import type {
  AttentionTier,
  ExitReason,
  LiveSignal,
  MarketRegime,
  RadarSetup,
  RadarStatus,
  SignalKind,
  StockStage,
  StockStrategyProfile,
  StrategyTradeRecord,
  StrengthTag,
} from '@/types';
import type { TickerSignalAlertMode } from './prefs';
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
    case 'sell':
      return 'position_alert';
    case 'buy':
      return 'buy_triggered';
    case 'watch_buy':
      return 'buy_approaching';
    default:
      return 'quiet';
  }
}

export function isFocusSignal(sig: Signal): boolean {
  return resolveAttentionTier(sig) !== 'quiet';
}

const tiers = { position_alert: 3, buy_triggered: 2, buy_approaching: 1, quiet: 0 };
type BadgeTone = 'risk' | 'buy' | 'alt' | 'near' | 'quiet';
const radarStyles: Record<RadarStatus, [BadgeTone, number]> = {
  stop_loss_hit: ['risk', 4],
  near_stop_loss: ['risk', 3],
  intraday_fade_trim: ['alt', 2],
  trailing_take_profit: ['alt', 1],
  buy_breakout: ['buy', 3],
  buy_pullback_ma20: ['buy', 2],
  buy_deep_rebound: ['alt', 1],
  near_breakout: ['near', 3],
  near_ma20: ['near', 3],
  early_watch: ['near', 2],
  afternoon_caution: ['near', 2],
  deep_watch: ['near', 1],
  holding_safe: ['quiet', 5],
  watch_quiet: ['quiet', 4],
  overheated: ['quiet', 3],
  defense_blocked: ['quiet', 2],
  weak_excluded: ['quiet', 1],
};

export function radarBadgeTone(sig: Signal): BadgeTone {
  if (sig?.radar_status) return radarStyles[sig.radar_status][0];
  switch (resolveAttentionTier(sig)) {
    case 'position_alert':
      return sig?.kind === 'sell' ? 'alt' : 'risk';
    case 'buy_triggered':
      return 'buy';
    case 'buy_approaching':
      return 'near';
    default:
      return 'quiet';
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
  stop_loss_hit: '破位',
  near_stop_loss: '破位近',
  intraday_fade_trim: '减仓',
  trailing_take_profit: '止盈',
  buy_breakout: '突破',
  buy_pullback_ma20: '回踩',
  buy_deep_rebound: '反包',
  near_ma20: '近MA20',
  near_breakout: '近突破',
  deep_watch: '深调',
  early_watch: '早盘',
  afternoon_caution: '午后',
};

export function formatCompactTickerBadge(sig: Signal): Required<CompactTickerBadge> | null {
  if (!sig || !isFocusSignal(sig)) return null;
  const tone = radarBadgeTone(sig);
  const text = sig.radar_status && compactLabels[sig.radar_status];
  const limit = sig.invalidation_price == null
    ? ''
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
  stop_loss_hit: '破位止损',
  near_stop_loss: '逼近止损',
  intraday_fade_trim: '冲高减仓',
  trailing_take_profit: '移动止盈',
  buy_breakout: '平台突破',
  buy_pullback_ma20: '回踩MA20',
  buy_deep_rebound: '深调反包',
  near_ma20: '临近MA20',
  near_breakout: '临近突破',
  deep_watch: '深调观察',
  early_watch: '早盘观察',
  afternoon_caution: '午后观察',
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
    case 'bullish':
      return { label: '大盘顺风', shortLabel: '顺风', guidance: '容许趋势持有', tone: 'bull' } as const;
    case 'bearish':
      return { label: '逆风防守', shortLabel: '防守', guidance: '暂停新开仓', tone: 'bear' } as const;
    default:
      return { label: '震荡分化', shortLabel: '震荡', guidance: '短线快打为主', tone: 'neutral' } as const;
  }
}

export function radarSetupLabel(setup: RadarSetup | null | undefined): string {
  switch (setup) {
    case 'breakout_a2':
      return '平台突破';
    case 'pullback_ma20_a1':
      return '回踩MA20';
    case 'deep_rebound_b1':
      return '深调反包';
    default:
      return '';
  }
}

export function exitReasonLabel(reason: ExitReason): string {
  switch (reason) {
    case 'stop_loss':
      return '触及止损';
    case 'take_profit':
      return '达标止盈';
    case 'trailing_stop':
      return '移动止盈';
    case 'volume_stall':
      return '放量滞涨';
    case 'time_stop':
      return '到期离场';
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
      .map((trade) => ({
        trade,
        entryDate: trade.entry_date,
        entryReason: trade.entry_reason || radarSetupLabel(trade.setup) || '日线买点',
        initialStopText: trade.initial_stop_price?.toFixed(precision) ?? '--',
        peakReturnText: trade.peak_return_pct == null ? '--' : formatSignedPct(trade.peak_return_pct, 1),
        entryRules: trade.entry_rules?.length
          ? trade.entry_rules
          : [
              trade.entry_reason || radarSetupLabel(trade.setup) || '日线买点',
              `收盘入场 ${trade.entry_price.toFixed(precision)}`,
            ],
        exitRules: trade.exit_rules?.length
          ? trade.exit_rules
          : [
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

function strengthTagPriority(tag: StrengthTag | null | undefined): number {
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

function stageSortRank(stage: StockStage | null | undefined): number {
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
    case 'bullish':
      return { label: '顺风', guidance: '容许趋势持有', compact: '顺风 · 趋势持有', tone: 'bull' };
    case 'bearish':
      return { label: '防守', guidance: '暂停新开仓', compact: '防守 · 暂停开仓', tone: 'bear' };
    default:
      return { label: '震荡', guidance: '短线快打', compact: '震荡 · 短线快打', tone: 'neutral' };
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

/** 排序权重（数值越大越靠前）：止损 > 买点 > 卖点 > 临近观察 > 持仓 > 观望。 */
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

export function formatSignedPct(v: number | null | undefined, digits = 2): string {
  if (v == null || !Number.isFinite(v)) return '--';
  const sign = v > 0 ? '+' : '';
  return `${sign}${v.toFixed(digits)}%`;
}

// ── 跨分组买卖点汇总与盯盘排序 ──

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
  if (stopCount > 0) parts.push(`${stopCount} 止损预警`);
  if (buyCount > 0) parts.push(`${buyCount} 买点`);
  if (sellCount > 0) parts.push(`${sellCount} 止盈减仓`);
  if (watchCount > 0) parts.push(`${watchCount} 临近观察`);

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
  const seen = new Set(positions.map((item) => `${item.market}:${item.code}`));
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

export function pctToneClass(v: number | null | undefined): 'up' | 'down' | 'flat' {
  if (v == null || !Number.isFinite(v) || Math.abs(v) < 1e-6) return 'flat';
  return v > 0 ? 'up' : 'down';
}
