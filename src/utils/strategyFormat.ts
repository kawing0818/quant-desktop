// src/utils/strategyFormat.ts — 短线波段策略与实时买卖点信号的纯格式化工具
//
// 行情条（220px）、自选表、悬停浮窗与策略工作台共用同一套口径，避免文案、优先级与配色语义漂移。
import type {
  ConfidenceLevel,
  ExitReason,
  FactorScore,
  LiveSignal,
  MarketRegime,
  SignalAlertEvent,
  SignalKind,
  StockPosition,
  StockStrategyProfile,
  StrategyId,
  StrategyPreference,
  StrategyTradeRecord,
  StrengthTag,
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

/** 策略风格偏好选项（均衡 / 偏高胜率 / 偏高盈亏比）。 */
export const STRATEGY_PREFERENCE_OPTIONS: ReadonlyArray<{
  value: StrategyPreference;
  label: string;
}> = [
  { value: 'balanced', label: '均衡' },
  { value: 'win_rate', label: '偏高胜率' },
  { value: 'payoff', label: '偏高盈亏比' },
];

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

/** 统一策略信号列排序分：可操作信号优先（止损 > 买 > 卖 > 临买 > 持仓），中性态按强弱异动排序。 */
export function unifiedSignalSortScore(signal: LiveSignal | null | undefined): number {
  if (!signal) return 0;
  const base = signalSortRank(signal.kind) * 10;
  if (signal.kind === 'neutral') {
    return base + strengthTagPriority(signal.strength_context?.tag) * 10;
  }
  return base + strengthTagPriority(signal.strength_context?.tag);
}

/** 优先展示经验贝叶斯收缩胜率，缺失或为 0 时回退至原始胜率。 */
export function effectiveWinRate(signal: LiveSignal): number {
  return signal.shrunk_win_rate != null && signal.shrunk_win_rate > 0
    ? signal.shrunk_win_rate
    : signal.win_rate;
}

/** 紧凑格式化因子归因明细。 */
export function formatFactorsText(factors: readonly FactorScore[] | null | undefined): string {
  if (!factors || factors.length === 0) return '';
  return factors.map((f) => `${f.label} ${f.score}/${f.max_score}`).join(' · ');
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

export type TickerSignalVisualTone =
  | SignalVisualTone
  | 'strength-up'
  | 'strength-down'
  | 'strength-weak';

export interface TickerSignalDisplay {
  /** 左侧主标签，如 `买·回踩` / `临买` / `卖·止盈` / `止损`，或中性强弱态 `逆势抗跌` */
  badge: string;
  /** 附带胜率简标，如 `68%`；中性强弱态时放行业名；弱置信/止损时为空 */
  meta: string;
  /** 可操作信号附带的客观强弱短标签，如 `共振` / `逆势` / `掉队` */
  contextTag?: string;
  /** 右侧关键参考数值，如 `止18.20` / `盈+4.2%` / `距+0.5%` 或强弱指标文本 */
  rightText: string;
  tone: TickerSignalVisualTone;
  /** 是否高优先级强调（实心/加粗边框） */
  strong: boolean;
  /** 当买卖点为 neutral 且在同一副行兜底展示客观强弱异动时为 true */
  isStrengthOnly?: boolean;
  /** 盘初观察时段（09:30–10:00）待确认标记 */
  tentative?: boolean;
  /** 鼠标提示完整一句理由 */
  title: string;
}

export interface FormatTickerSignalOptions {
  /** 无买卖点（neutral）时是否在同一副行槽位提示客观强弱异动 */
  showStrengthWhenNeutral?: boolean;
}

/**
 * 将 `LiveSignal` 格式化为行情条 220px 宽紧凑副行数据（统一承载买卖点与强弱上下文）。
 * - `mode === 'off'`：始终返回 null；
 * - 可操作信号（`buy` / `watch_buy` / `sell` / `stop_loss`）：输出统一信号行，并可选附带 `contextTag`；
 * - `neutral` 且开启 `showStrengthWhenNeutral` 且存在 `strength_context.tag`：在同一槽位柔和展示客观强弱异动；
 * - `mode === 'active'`：其余情形返回 null；
 * - `mode === 'always'`：全部支持标的（A 股 + 场内 ETF）均返回（含 `hold` / `neutral`）。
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
    if (signal.kind === 'neutral' && options?.showStrengthWhenNeutral && hasStrengthTag && sc) {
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
  const displayWr = effectiveWinRate(signal);

  const meta =
    (signal.kind === 'buy' || signal.kind === 'watch_buy') && displayWr > 0
      ? `${Math.round(displayWr)}%`
      : '';

  const contextTag = hasStrengthTag && sc?.short_tag ? sc.short_tag : undefined;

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
    rightText = signal.confidence === 'low' ? '弱模型' : `${Math.round(displayWr)}%`;
  }

  const baseTitle = `${signal.strategy_name}（胜率 ${displayWr.toFixed(0)}%）· ${signal.reason}`;
  const title = hasStrengthTag && sc?.note ? `${baseTitle}\n强弱：${sc.note}` : baseTitle;

  return {
    badge: signal.badge_text || signalKindLabel(signal.kind),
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
  /** 桌面端紧凑元信息，如 `顺势回踩 · 胜率 62%(外60%) · 大盘多` */
  meta: string;
  /** 移动端极简元信息，如 `顺势回踩 62%` */
  compactMeta: string;
  /** 去重后的信号理由：持仓跟踪态不再复读顶栏浮盈与右侧止损/目标 */
  reason: string;
  /** 嵌入统一信号条的客观强弱/行业共振芯片 */
  strengthChip?: DetailStrengthChip | null;
  /** 连续评分因子归因摘要，如 `回踩MA20 22/25 · 缩量 13/15 · 主线共振 18/20` */
  factorsText: string;
  /** 完整悬停/展开说明（保留原始理由、置信度、收缩胜率、样本外胜率、强弱说明与因子拆解） */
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
 * 格式化详情面板/浮窗/手机抽屉的统一策略信号条：
 * - 统一收口去重：顶栏已有持仓成本与浮盈时，隐藏信号条里重复的 `持仓 +x.x%`；
 * - 融合 `strength_context` 芯片与 `factors` 因子归因到同一信号条及其展开详情。
 */
export function formatDetailSignalStrip(
  signal: LiveSignal,
  profile?: StockStrategyProfile | null,
  options?: { hasHeaderPosition?: boolean; precision?: number },
): DetailSignalStripDisplay {
  const hasHeaderPosition = Boolean(options?.hasHeaderPosition);
  const precision = options?.precision ?? 2;
  const rawReason = (signal.reason ?? '').trim();
  const displayWr = effectiveWinRate(signal);

  const metaParts: string[] = [signal.strategy_name];
  if (displayWr > 0) {
    let winPart = `胜率 ${displayWr.toFixed(0)}%`;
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
    displayWr > 0
      ? `${signal.strategy_name} ${Math.round(displayWr)}%`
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

  const factorsText = formatFactorsText(signal.factors);

  let winRateFull = '';
  if (signal.win_rate > 0 || (signal.shrunk_win_rate != null && signal.shrunk_win_rate > 0)) {
    const span = profile?.eval_days && profile.eval_days > 0 ? `近${profile.eval_days}日` : '2.5年';
    winRateFull = `${span}胜率 ${signal.win_rate.toFixed(0)}%`;
    if (signal.shrunk_win_rate != null && signal.shrunk_win_rate > 0) {
      winRateFull += ` (收缩 ${signal.shrunk_win_rate.toFixed(0)}%)`;
    }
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
    strengthChip?.note ? `强弱：${strengthChip.note}` : '',
    factorsText ? `因子：${factorsText}` : '',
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
    strengthChip,
    factorsText,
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
    summary: '站稳 MA60 下由 MA10 上穿 MA20 启动波段；结合 ATR/σ 自适应阈值与主线共振/逆势抗跌加分，以 MA10 下穿 MA20 或宽幅止损离场，大涨后启用宽幅移动止盈。',
    scene: '适合沿日/周线均线走主升波段的强势标的（含宽基/主题 ETF），靠高盈亏比博取主升浪，不追求高频短打胜率。',
    premise: '收盘站稳 MA60，且按 ATR/σ 归一化后的 BIAS(20) 不过热以防加速段追高；遇到「强板掉队」自动降级为观察，主线共振或逆势抗跌获得连续评分加分。',
    entry: '硬门控通过（MA10 上穿 MA20、收盘站上 MA10、非涨停封死）后，按趋势结构、量价、强弱共振等因子进行 0–100 连续打分达标触发。',
    near: '站稳 MA60 且 MA10 逼近 MA20、当日收阳站上 MA20 或评分位于观察区间，等待金叉与共振确认。',
    stopLoss: '宽幅自适应硬止损（min(买价×0.90, 买价 - 2.2×ATR14)，底线 -12%），盘中破位零延迟提醒，避免正常均线洗盘被甩下车。',
    takeProfit: '不设收益封顶：趋势延续则一路持有，仅在 MA10 下穿 MA20、或大涨超 +28% 后回撤 2.5×ATR14 时止盈退出；满 45 日仍未走出主升段按纪律退出。',
  },
  {
    id: 'trend_pullback',
    name: '顺势回踩',
    tag: '多头深回踩 · 自适应支撑',
    holding: '最长 15 交易日',
    summary: '多头底盘下优先锚定近 45 日因果验证支撑均线（validated_ma），结合波动率归一化回踩阈值与缩量承接低吸；叠加行业共振加分与强板掉队降级过滤。',
    scene: '中期上升趋势中的洗盘低吸，自动适应高/低波标的与场内 ETF 波动尺度，避开过浅接盘吃二次回踩的假信号。',
    premise: 'MA60 走平/向上或 MA20 ≥ MA60，且现价未深破 MA60；优先锚定严格无未来函数的 `validated_ma`（历史回踩验证支撑位），处于「持续偏弱」时收紧入场。',
    entry: '满足硬门控（有效回踩支撑带、缩量承接且出现止跌/长下影确认）后，综合回踩深度、超卖度、承接量能与强弱共振（0–100 分）达标触发。',
    near: '多头底盘完好，价格逼近支撑均线带或因子评分处于观察区，等待企稳确认或盘初观察期结束。',
    stopLoss: 'max(买价 - 2.2×ATR14, 买价×0.91)，持仓期间有效跌破 MA60×0.94 立即零延迟止损。',
    takeProfit: '到达买价 + 2.6×ATR14（至少 +6%）或反抽至 MA10 上方达标止盈；浮盈超 1.8×ATR 后回撤 1.5×ATR 移动止盈；满 15 交易日退出。',
  },
  {
    id: 'volume_breakout',
    name: '放量突破',
    tag: '低波蓄势 · 动量启动',
    holding: '最长 10 交易日',
    summary: '低波蓄势（布林带宽低分位）后实体阳线放量突破 20 日高点；盘中按 A 股经验累计成交进度曲线校正量比，并融合主线共振/逆势抗跌连续评分。',
    scene: '平台横盘收敛后的首次放量突破，捕捉主升段启动点；A 股个股与场内 ETF 分别按 0.30% / 0.15% 双边成本评估。',
    premise: '大盘非弱势；前期布林带处于低波收敛区、收盘站上 MA20 且归一化乖离不过热；强板掉队自动降级，避免假突破追高。',
    entry: '硬门控通过（饱满阳线有效突破 20 日高点且显著放量）后，综合突破强度、蓄势收敛度、经验曲线校正量比与主线共振得分（0–100）达标触发。',
    near: '蓄势形态完好，价格逼近 20 日突破位且量能温和放大，或处于盘初 09:30–10:00 观察降级时段。',
    stopLoss: 'max(突破位×0.97, 买价 - 1.5×ATR14)，单笔底线 -7.5%；持仓期跌回突破位下方 2.5% 防假突破零延迟止损。',
    takeProfit: '到达买价 + 3.0×ATR14（至少 +6%）止盈；盈利后沿 MA5 / 1.5×ATR 移动止盈；高位放量滞涨阴线退出；满 10 交易日时间退出。',
  },
  {
    id: 'oversold_rebound',
    name: '超跌反弹',
    tag: '震荡回归 · 快进快出',
    holding: '最长 7 交易日',
    summary: '排除单边崩盘股，按个股/ETF 自身 ATR/σ 尺度识别布林下轨/负乖离超卖止跌；若逆势抗跌承接明显则连续评分加分，反抽均线快进快出。',
    scene: '非崩盘标的的急跌情绪修复，允许在大盘震荡/弱势中捕捉均值回归机会。',
    premise: '严格排雷单边崩盘股：近 20 日跌幅及相对 MA60 偏离均未击穿风险底线；持续偏弱趋势下提高确认要求。',
    entry: '硬门控通过（触及布林下轨或负乖离超跌区并伴随 RSI 超卖、止跌反包/长下影/MACD 绿柱收敛）后，按因子连续打分（0–100）达标触发。',
    near: '已进入超跌区但尚缺止跌 K 线确认，或盘初时段待承接确认。',
    stopLoss: 'min(买入日最低×0.985, 买价 - 1.5×ATR14)，单笔底线 -7.5%，破位零延迟止损。',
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
    title: '1. 标的池、基准匹配与强弱行业共振',
    items: [
      { lead: 'A 股 + 场内 ETF 全覆盖', body: '统一纳入 CN A 股个股（GP-A）与场内 ETF（自动排除指数、LOF、B 股及港美股）；ETF 自动跳过行业维度，仅参考大盘基准相对强弱。' },
      { lead: '分板块基准匹配', body: '沪深主板与宽基 ETF → 上证指数，创业板与创业板 ETF（159915/159949/159977/159952）→ 创业板指，科创板与科创 ETF（588xxx）→ 科创50，北交所 → 北证50。' },
      { lead: '强弱上下文融合', body: '每条信号实时附带客观强弱与行业共振状态：「主线共振 / 逆势抗跌」提升连续评分，「强板掉队」自动降级买点为观察，「持续偏弱」强化趋势过滤。' },
    ],
  },
  {
    title: '2. 2.5–3 年跨周期 T+1 回测与自适应阈值',
    items: [
      { lead: '长周期样本区间', body: '拉取近 750 根前复权日 K（约 2.5–3 年，前 65 根预热 MA60/波动率基线），完整覆盖多空与震荡周期。' },
      { lead: 'ATR/σ 自适应与因果支撑', body: '阈值按标的自身 ATR/σ 归一化自适应，并基于严格无未来函数的近 45 日因果 `validated_ma` 定位有效支撑均线。' },
      { lead: '差异化真实摩擦成本', body: '严格遵守 T+1、涨停不可买、跌停顺延卖出；每笔平仓扣除双边成本：A 股个股 0.30%（含印花税与滑点），场内 ETF 0.15%。' },
    ],
  },
  {
    title: '3. 连续评分、贝叶斯收缩与风格偏好',
    items: [
      { lead: '硬门控 + 0–100 连续评分', body: '先过风控与形态硬门控，再按趋势、回踩/突破强度、量能与强弱共振等多因子连续打分，实时信号附带因子归因拆解。' },
      { lead: '65%/35% Walk-Forward 与收缩胜率', body: '前 65% 样本内、后 35% 样本外验证；引入经验贝叶斯胜率收缩（先验 45%，强度 6 笔）与样本量调整期望，防止小样本过拟合。' },
      { lead: '三档风格偏好秒级切换', leadTone: 'accent', body: '支持在「均衡 / 偏高胜率 / 偏高盈亏比」间 O(1) 瞬时重选首选策略（同步桌面、云端与手机端），无需重跑回测。' },
    ],
  },
  {
    title: '4. 盘中四时段门控与经验成交量曲线',
    items: [
      { lead: '经验成交量进度校正', body: '盘中按 A 股历史分时累计成交占比曲线归一化量比，避免早盘误判放量或缩量。' },
      { lead: '四时段门控与零延迟止损', leadTone: 'up', body: '09:30–10:00 盘初观察时段自动降级新开仓买点为待确认观察，避免追高假突破；但已触发的破位止损与风控卖出始终零延迟提示。' },
      { lead: '防闪烁与持仓风控融合', body: '大盘冰点与分时 VWAP 过热自动降级；强信号切换带确认防闪烁；录入持仓成本后自定义止损/止盈与策略 ATR 风控共同生效。' },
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
