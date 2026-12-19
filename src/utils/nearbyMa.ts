// src/utils/nearbyMa.ts — 分时图「上下最近日线均线」纯逻辑计算
//
// 候选均线与 K 线主图保持完全一致（MA5 / MA10 / MA20 / MA30 / MA60 / MA120）。
// 盘中实时的日线均线 = (最近 N-1 个已完成交易日收盘价之和 + 当前最新价) / N，
// 与前复权日 K 线在当前时刻算出的均线完全同口径，且只需拉一次历史日 K，
// 5 秒分时轮询时零网络开销重算。

import { cnCategory, formatIndexCode } from './format';

/** 日线均线周期集合，与 K 线主图 `MA` 指标及 `lineColors` 色槽一一对应。 */
export const DAILY_MA_PERIODS = [5, 10, 20, 30, 60, 120] as const;

/** 指数在分时/行情条「最近均线」中的候选周期：指数日常频繁贴着 MA5，剔除 MA5 减少无效提醒。 */
export const INDEX_NEARBY_MA_PERIODS = [10, 20, 30, 60, 120] as const;

export function isIndexSymbol(code: string, kind?: 'index' | 'stock'): boolean {
  if (kind === 'index') return true;
  return cnCategory(formatIndexCode(code)) === 'ZS';
}

export function nearbyMaPeriodsFor(code: string, kind?: 'index' | 'stock'): readonly number[] {
  return isIndexSymbol(code, kind) ? INDEX_NEARBY_MA_PERIODS : DAILY_MA_PERIODS;
}

/**
 * 纵轴因容纳最近均线所允许的最大额外扩展幅度（占昨收比例）。
 *
 * 正常交易日内距离当前价位较近的支撑/压力均线（落在当日波动上下 8% 以内）会
 * 直接纳入分时纵轴画出水平虚线；距离极远的均线（如长期下跌股的 MA120 高出 30%）
 * 不强行撑爆纵轴，以免把当日分时曲线压成一条直线，而是改由画布顶/底边缘标签提示。
 */
export const MAX_MA_AXIS_EXPAND_RATE = 0.08;

export interface DailyMaLevel {
  /** 均线周期（5 / 10 / 20 / 30 / 60 / 120） */
  period: number;
  /** 标签文案，如 `MA5` */
  label: string;
  /** 均线价格 */
  value: number;
  /** 在 `themeColors().lineColors` 中的色槽索引 */
  colorIndex: number;
}

export interface NearbyMaPair {
  /** 当前价格上方（含等于）最近的一条均线；所有均线都在下方时为 null */
  upper: DailyMaLevel | null;
  /** 当前价格下方最近的一条均线；所有均线都在上方时为 null */
  lower: DailyMaLevel | null;
}

export interface PriceRange {
  from: number;
  to: number;
}

/**
 * 从日 K 线序列中提取严格早于 `sessionDate`（`YYYY-MM-DD`）的收盘价，按日期升序排列。
 *
 * 严格取 `< sessionDate` 有两个好处：
 * 1. 盘中 `fqkline` 若已带当日未收盘 bar，不会把陈旧快照混入均线；
 * 2. 盘前/周末展示上一交易日分时时，也能准确算出那一天的日线均线。
 */
export function extractPriorDailyCloses(
  dailyBars: readonly { date: string; close: number }[],
  sessionDate: string,
): number[] {
  if (!sessionDate || dailyBars.length === 0) return [];
  const byDay = new Map<string, number>();
  for (const bar of dailyBars) {
    if (typeof bar.date !== 'string' || bar.date.length < 10) continue;
    const day = bar.date.slice(0, 10);
    if (day >= sessionDate) continue;
    if (!Number.isFinite(bar.close) || bar.close <= 0) continue;
    byDay.set(day, bar.close);
  }
  return [...byDay.entries()]
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
    .map(([, close]) => close);
}

/**
 * 计算当前价格下的各周期日线均线值。
 * 历史交易日不足 `period - 1` 根（如次新股）时自动跳过该周期。
 */
export function computeDailyMAs(
  priorCloses: readonly number[],
  currentPrice: number,
  periods: readonly number[] = DAILY_MA_PERIODS,
): DailyMaLevel[] {
  if (!Number.isFinite(currentPrice) || currentPrice <= 0) return [];
  const levels: DailyMaLevel[] = [];
  for (let i = 0; i < periods.length; i++) {
    const period = periods[i];
    if (!Number.isInteger(period) || period <= 0) continue;
    const need = period - 1;
    if (priorCloses.length < need) continue;
    let sum = currentPrice;
    for (let j = priorCloses.length - need; j < priorCloses.length; j++) {
      sum += priorCloses[j];
    }
    const value = sum / period;
    if (Number.isFinite(value) && value > 0) {
      const paletteIdx = (DAILY_MA_PERIODS as readonly number[]).indexOf(period);
      levels.push({
        period,
        label: `MA${period}`,
        value,
        colorIndex: paletteIdx >= 0 ? paletteIdx : i,
      });
    }
  }
  return levels;
}

/**
 * 从候选均线中选出离 `currentPrice` 最近的上方与下方两条均线。
 * - `upper`：`value >= currentPrice` 中值最小的（同价时优先短周期，如 MA5 先于 MA10）；
 * - `lower`：`value < currentPrice` 中值最大的（同价时优先短周期）。
 *
 * 把「刚好等于现价」归到 `upper`，避免现价贴着某条均线时把它漏掉，也避免同一价位重复画两条。
 */
export function selectNearbyMAs(
  levels: readonly DailyMaLevel[],
  currentPrice: number,
): NearbyMaPair {
  if (!Number.isFinite(currentPrice) || currentPrice <= 0) {
    return { upper: null, lower: null };
  }

  let upper: DailyMaLevel | null = null;
  let lower: DailyMaLevel | null = null;

  for (const level of levels) {
    if (!Number.isFinite(level.value) || level.value <= 0) continue;
    if (level.value >= currentPrice) {
      if (
        !upper ||
        level.value < upper.value ||
        (level.value === upper.value && level.period < upper.period)
      ) {
        upper = level;
      }
    } else {
      if (
        !lower ||
        level.value > lower.value ||
        (level.value === lower.value && level.period < lower.period)
      ) {
        lower = level;
      }
    }
  }

  return { upper, lower };
}

/** 均线撑轴时在均线偏离外预留的呼吸余量倍数，避免均线虚线与最顶/最底刻度线重合 */
export const MA_AXIS_HEADROOM_FACTOR = 1.06;

export interface ExpandNearbyMaOptions {
  /** 单侧最大允许额外扩展幅度（占昨收比例），默认 `MAX_MA_AXIS_EXPAND_RATE`（8%） */
  maxExpandRate?: number;
  /**
   * 证券当日涨跌停比例（如 0.1 / 0.2 / 0.3 / 0.05）。
   * 当基础区间本身未超过涨跌停时，均线扩展也不撑破 ±涨跌停，超界均线由顶部信息条提示。
   */
  limitRate?: number | null;
  /** 纳入均线后预留的呼吸余量倍数，默认 `MA_AXIS_HEADROOM_FACTOR`（1.06） */
  headroomFactor?: number;
}

/**
 * 在基础分时对称纵轴区间上，适度对称扩展以容纳附近的上下均线。
 *
 * - 始终保持以 `prevClose`（0.00%）为中心对称，不破坏分时对称刻度；
 * - 偏离超出 `baseHalf + prevClose * maxExpandRate` 的远端均线不参与撑轴；
 * - 传入 `limitRate` 且基础区间未超过涨跌停时，扩展封顶在 ±涨跌停（当日不可能触及板外均线）。
 */
export function expandRangeWithNearbyMAs(
  baseRange: PriceRange,
  prevClose: number,
  nearby: NearbyMaPair,
  options?: ExpandNearbyMaOptions,
): PriceRange {
  if (!(prevClose > 0) || !Number.isFinite(prevClose)) return baseRange;

  const maxExpandRate = options?.maxExpandRate ?? MAX_MA_AXIS_EXPAND_RATE;
  const headroomFactor = options?.headroomFactor ?? MA_AXIS_HEADROOM_FACTOR;
  const validLimit =
    typeof options?.limitRate === 'number' &&
    Number.isFinite(options.limitRate) &&
    options.limitRate > 0
      ? options.limitRate
      : null;

  const baseHalf = Math.max(baseRange.to - prevClose, prevClose - baseRange.from, 0);
  const margin = Math.abs(prevClose) * maxExpandRate;
  const eps = 1e-9 * Math.abs(prevClose);

  const limitHalf = validLimit !== null ? Math.abs(prevClose) * validLimit : null;
  const capByLimit = limitHalf !== null && baseHalf <= limitHalf + eps;
  const maxAllowedHalf = capByLimit
    ? Math.min(baseHalf + margin, limitHalf)
    : baseHalf + margin;

  let targetDev = 0;
  for (const level of [nearby.upper, nearby.lower]) {
    if (!level || !Number.isFinite(level.value) || level.value <= 0) continue;
    const dev = Math.abs(level.value - prevClose);
    if (dev > baseHalf + eps && dev <= maxAllowedHalf + eps && dev > targetDev) {
      targetDev = dev;
    }
  }

  if (targetDev === 0) return baseRange;

  const expanded = targetDev * headroomFactor;
  const half = Math.max(baseHalf, capByLimit ? Math.min(expanded, limitHalf) : expanded);
  return { from: prevClose - half, to: prevClose + half };
}

/**
 * 判断某条均线是否落在分时图扩展后的纵轴可视区间内。
 * 容忍极小浮点误差，与 `expandRangeWithNearbyMAs` 保持严格一致。
 */
export function isMaInPriceRange(level: DailyMaLevel, range: PriceRange): boolean {
  if (!Number.isFinite(level.value) || !Number.isFinite(range.from) || !Number.isFinite(range.to)) {
    return false;
  }
  const eps = 1e-9;
  return level.value >= range.from - eps && level.value <= range.to + eps;
}

export interface MiniTagRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface MiniTagPlacementInput {
  /** 均线水平虚线的像素纵坐标 */
  lineY: number;
  /** 默认优先摆放侧：upper 优先上方、lower 优先下方（尽量把两线之间的现价活动区让出来） */
  preferredSide: 'above' | 'below';
  /** 短标高度（像素） */
  tagHeight: number;
  /** 短标与水平虚线的垂直间距（像素），默认 2 */
  lineGap?: number;
  /** 安全区顶边（避开顶部图例） */
  minY: number;
  /** 安全区底边（避开底部坐标轴） */
  maxBottomY: number;
  /** 短标水平覆盖区间内，所有曲线（价格线 + 均价/领先线）采样点的像素纵坐标 */
  curveYs: readonly number[];
}

interface SideScore {
  top: number;
  fits: boolean;
  hits: number;
  minDist: number;
}

function scoreMiniTagSide(
  top: number,
  tagHeight: number,
  minY: number,
  maxBottomY: number,
  curveYs: readonly number[],
): SideScore {
  const bottom = top + tagHeight;
  const fits = top >= minY && bottom <= maxBottomY;
  const hitPad = 2;
  let hits = 0;
  let minDist = Number.POSITIVE_INFINITY;
  for (const y of curveYs) {
    if (!Number.isFinite(y)) continue;
    if (y >= top - hitPad && y <= bottom + hitPad) {
      hits += 1;
    }
    const dist = y < top ? top - y : y > bottom ? y - bottom : 0;
    if (dist < minDist) minDist = dist;
  }
  return { top, fits, hits, minDist };
}

/** 短标与曲线至少空出这么多像素，才算这一侧没有挡住分时线。 */
const MINI_TAG_CLEAR_DIST = 4;
/**
 * 已经为了躲价格而离开默认位置后，要更大的净空才回到原位。
 * 否则现价贴着成本线来回抖时，标签会在左右两侧之间来回跳。
 */
const MINI_TAG_RETURN_DIST = 10;

function resolveMiniTagPlacement(input: MiniTagPlacementInput): SideScore {
  const { lineY, preferredSide, tagHeight, lineGap = 2, minY, maxBottomY, curveYs } = input;
  const above = scoreMiniTagSide(lineY - tagHeight - lineGap, tagHeight, minY, maxBottomY, curveYs);
  const below = scoreMiniTagSide(lineY + lineGap, tagHeight, minY, maxBottomY, curveYs);

  if (above.fits && !below.fits) return above;
  if (below.fits && !above.fits) return below;

  const preferred = preferredSide === 'above' ? above : below;
  const opposite = preferredSide === 'above' ? below : above;

  if (curveYs.length === 0 || (preferred.hits === 0 && preferred.minDist >= MINI_TAG_CLEAR_DIST)) {
    return preferred;
  }
  if (opposite.hits < preferred.hits) return opposite;
  if (opposite.hits === preferred.hits && opposite.minDist > preferred.minDist + 2) return opposite;
  return preferred;
}

function isMiniTagClear(score: SideScore, minDist: number): boolean {
  return score.fits && score.hits === 0 && score.minDist >= minDist;
}

/**
 * 为画布内贴边极简短标（如 `MA10`）选择贴在水平虚线上方还是下方：
 * 1. 先保证不越出画布安全区；
 * 2. 若优先侧与当前区间内的分时价线/领先线重叠或紧贴，则自动切到更空旷的另一侧；
 * 3. 两侧都空旷时坚持优先侧，避免盘中 5 秒刷新时上下频繁跳动。
 */
export function chooseMiniTagDesiredY(input: MiniTagPlacementInput): number {
  return resolveMiniTagPlacement(input).top;
}

export interface MiniTagAnchorInput {
  /** 默认横坐标（成本胶囊靠左、躲开涨跌幅刻度的位置） */
  preferredX: number;
  /** 允许摆放的最左横坐标（含） */
  minX: number;
  /** 允许摆放的最右横坐标（含），调用方应已躲开右侧均线短标与价格刻度 */
  maxX: number;
  /** 上一帧实际使用的横坐标；仍让得开时保持不动 */
  lastAnchorX?: number | null;
  lineY: number;
  tagHeight: number;
  lineGap?: number;
  minY: number;
  maxBottomY: number;
  preferredSide: 'above' | 'below';
  /**
   * 给定标签左边缘，返回这段水平覆盖范围内分时价线与均价线的像素 Y。
   * 没有 K 线的空白时段应返回空数组——那就是可以让开的空隙。
   */
  curveYsAt: (tagX: number) => readonly number[];
  /** 候选位置步长（像素），默认 16。量化后盘中刷新不会逐像素爬行。 */
  step?: number;
}

/**
 * 沿水平参考线为胶囊选一个横坐标，躲开当前分时曲线：
 * 1. 默认位置上下都让得开时留在原地（成本标签平时靠左）；
 * 2. 默认位置被价线/均价线穿过时，向右找最近一段能放下的空隙
 *    （早盘往往就是当前价右侧还没走出的空白）；
 * 3. 已经让开后，默认位置要明显空出来才回去，避免贴着线来回跳。
 */
export function chooseMiniTagAnchorX(input: MiniTagAnchorInput): number {
  const lo = Math.round(Math.min(input.minX, input.maxX));
  const hi = Math.round(Math.max(input.minX, input.maxX));
  const preferred = clamp(Math.round(input.preferredX), lo, hi);
  const step = Math.max(8, Math.round(input.step ?? 16));
  const place = (x: number): SideScore =>
    resolveMiniTagPlacement({
      lineY: input.lineY,
      preferredSide: input.preferredSide,
      tagHeight: input.tagHeight,
      lineGap: input.lineGap,
      minY: input.minY,
      maxBottomY: input.maxBottomY,
      curveYs: input.curveYsAt(x) ?? [],
    });

  const last = input.lastAnchorX;
  const hasLast = typeof last === 'number' && Number.isFinite(last);
  const parkedAway = hasLast && Math.abs(last - preferred) > 1;
  const home = place(preferred);
  if (isMiniTagClear(home, parkedAway ? MINI_TAG_RETURN_DIST : MINI_TAG_CLEAR_DIST)) {
    return preferred;
  }

  if (parkedAway) {
    const kept = clamp(Math.round(last), lo, hi);
    if (isMiniTagClear(place(kept), MINI_TAG_CLEAR_DIST)) return kept;
  }

  const xs: number[] = [];
  for (let x = lo; x <= hi; x += step) xs.push(x);
  if (xs.length === 0 || xs[xs.length - 1] !== hi) xs.push(hi);

  const scored = xs.map((x) => ({ x, score: place(x) }));
  const clear = scored.filter((item) => isMiniTagClear(item.score, MINI_TAG_CLEAR_DIST));
  if (clear.length > 0) {
    // 刚从让开的位置被挤走时，不要立刻回到「只是勉强空出」的默认位，否则会左右抖。
    const away = parkedAway ? clear.filter((item) => Math.abs(item.x - preferred) > 1) : clear;
    const pool = away.length > 0 ? away : clear;
    pool.sort((a, b) => Math.abs(a.x - preferred) - Math.abs(b.x - preferred) || a.x - b.x);
    return pool[0].x;
  }

  scored.sort((a, b) => {
    if (a.score.fits !== b.score.fits) return a.score.fits ? -1 : 1;
    if (a.score.hits !== b.score.hits) return a.score.hits - b.score.hits;
    if (a.score.minDist !== b.score.minDist) return b.score.minDist - a.score.minDist;
    return Math.abs(a.x - preferred) - Math.abs(b.x - preferred) || a.x - b.x;
  });
  const best = scored[0];
  if (!best) return preferred;
  if (hasLast) {
    const kept = clamp(Math.round(last), lo, hi);
    const keptScore = place(kept);
    const hitsOk = keptScore.hits <= best.score.hits;
    const distOk = keptScore.minDist + 2 >= best.score.minDist;
    if (keptScore.fits === best.score.fits && hitsOk && distOk) return kept;
  }
  return best.x;
}

/**
 * 判断十字光标 / 指针是否靠近某个短标矩形（带外扩容差），用于触发自动淡出避让。
 */
export function isPointerNearRect(
  point: { x: number; y: number } | null,
  rect: MiniTagRect | null,
  marginX = 28,
  marginY = 18,
): boolean {
  if (!point || !rect) return false;
  if (
    !Number.isFinite(point.x) ||
    !Number.isFinite(point.y) ||
    !Number.isFinite(rect.x) ||
    !Number.isFinite(rect.y) ||
    !(rect.width > 0) ||
    !(rect.height > 0)
  ) {
    return false;
  }
  return (
    point.x >= rect.x - marginX &&
    point.x <= rect.x + rect.width + marginX &&
    point.y >= rect.y - marginY &&
    point.y <= rect.y + rect.height + marginY
  );
}

export interface PillLayoutInput {
  /** 上方均线标签的期望顶边 Y；无上方均线时为 null */
  upperDesiredY: number | null;
  /** 下方均线标签的期望顶边 Y；无下方均线时为 null */
  lowerDesiredY: number | null;
  /** 标签高度（像素） */
  pillHeight: number;
  /** 允许摆放的最小顶边 Y（避开顶部图例） */
  minY: number;
  /** 允许摆放的最大底边 Y（避开底部坐标轴） */
  maxBottomY: number;
  /** 两条标签之间的最小垂直间距 */
  gap?: number;
}

export interface PillLayoutResult {
  upperY: number | null;
  lowerY: number | null;
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.min(Math.max(v, lo), hi);
}

/**
 * 计算上下两条均线标签的纵坐标，保证：
 * 1. 各自不超出画布安全区域（顶部不压图例，底部不压横轴）；
 * 2. 当上下两条均线价位极近时，两个标签互不重叠（优先各自向外侧挪开）。
 */
export function layoutNearbyMaPills(input: PillLayoutInput): PillLayoutResult {
  const { upperDesiredY, lowerDesiredY, pillHeight, minY, maxBottomY, gap = 2 } = input;
  const maxY = Math.max(minY, maxBottomY - pillHeight);

  let upperY = upperDesiredY !== null ? clamp(upperDesiredY, minY, maxY) : null;
  let lowerY = lowerDesiredY !== null ? clamp(lowerDesiredY, minY, maxY) : null;

  if (upperY !== null && lowerY !== null) {
    const minLowerY = upperY + pillHeight + gap;
    if (lowerY < minLowerY) {
      const overlap = minLowerY - lowerY;
      // 尽量各退一半，贴边时由另一侧吃掉剩余位移
      const pushUp = Math.min(upperY - minY, Math.ceil(overlap / 2));
      upperY -= pushUp;
      const remain = overlap - pushUp;
      const pushDown = Math.min(maxY - lowerY, remain);
      lowerY += pushDown;
      const leftover = remain - pushDown;
      if (leftover > 0) {
        upperY = Math.max(minY, upperY - leftover);
      }
    }
  }

  return { upperY, lowerY };
}

// ---- 行情条：最近单条均线与两级警示 ----

export type MaSide = 'resistance' | 'support';

/** 1=常规（柔和着色+1px虚线边），2=触线（加粗+2px实线边+轮播延长停留） */
export type MaAlertLevel = 1 | 2;

export interface MaProximityInfo {
  ma: DailyMaLevel;
  /** 上方压力位（MA >= 现价）或下方支撑位（MA < 现价） */
  side: MaSide;
  /** 乖离率：现价相对均线的偏离百分比（如 +1.25 表示现价在均线上方 1.25%，-0.35 表示在均线下方 0.35%） */
  distancePct: number;
  /** 偏离百分比绝对值 */
  absDistancePct: number;
  /** 是否进入设定阈值范围内（供「仅靠近时」模式过滤显示） */
  withinThreshold: boolean;
  /** 两级警示强度：触线(2) 或 常规(1) */
  level: MaAlertLevel;
}

/**
 * 从日 K 线中提取「不含实时报价所属交易日」的历史收盘价序列（供行情条实时重算均线）。
 *
 * 与分时图不同，行情条没有分时序列的 `sessionDate`；周末/节假日时若直接按本机日历日
 * 过滤，会把周五收盘价保留进历史又叠加一次周五实时价导致重复计数。
 * 处理规则：
 * 1. 先按日期去重升序，剔除日期 >= `todayBeijing` 的 bar（即今日在途或已收盘 bar）；
 * 2. 若仍有至少 2 根历史 bar 且实时行情给出了有效 `prevClose`，比较最后两根与 `prevClose`
 *    的接近度：当倒数第二根明显更接近 `prevClose`（说明实时报价停留在最后一根日 K 那天，
 *    如周末/节假日/盘前展示上一交易日），则同样剔除最后一根。
 */
export function extractPriorClosesForQuote(
  dailyBars: readonly { date: string; close: number }[],
  todayBeijing: string,
  prevClose?: number,
): number[] {
  if (!todayBeijing || dailyBars.length === 0) return [];
  const prior = extractPriorDailyCloses(dailyBars, todayBeijing);
  if (prior.length >= 2 && typeof prevClose === 'number' && Number.isFinite(prevClose) && prevClose > 0) {
    const lastClose = prior[prior.length - 1];
    const secondLastClose = prior[prior.length - 2];
    const errLast = Math.abs(lastClose - prevClose);
    const errSecond = Math.abs(secondLastClose - prevClose);
    // 容忍 0.1% 以内的浮点/复权舍入误差：若倒数第二根贴合昨收而最后一根偏离昨收，
    // 说明最后一根正是当前报价所在交易日，剔除它避免重复计入。
    if (errSecond <= prevClose * 0.001 && errLast > errSecond) {
      return prior.slice(0, -1);
    }
  }
  return prior;
}

/**
 * 从候选日线均线中选出距离 `currentPrice` 最近的一条（同距离优先短周期）。
 */
export function selectClosestMa(
  levels: readonly DailyMaLevel[],
  currentPrice: number,
): DailyMaLevel | null {
  if (!Number.isFinite(currentPrice) || currentPrice <= 0) return null;
  let best: DailyMaLevel | null = null;
  let bestDist = Number.POSITIVE_INFINITY;

  for (const level of levels) {
    if (!Number.isFinite(level.value) || level.value <= 0) continue;
    const dist = Math.abs(level.value - currentPrice);
    if (
      dist < bestDist ||
      (dist === bestDist && best !== null && level.period < best.period)
    ) {
      best = level;
      bestDist = dist;
    }
  }
  return best;
}

function proximityThresholds(thresholdPct: number): { touch: number; near: number } {
  const near = Number.isFinite(thresholdPct) && thresholdPct > 0 ? thresholdPct : 2;
  return { touch: near / 2, near };
}

/**
 * 计算单条均线相对现价的偏离方向、百分比与两级警示等级。
 * 区分上方压力位（`resistance`）与下方支撑位（`support`）。
 * - `level = 2`（触线）：偏离 <= 阈值一半（1%/2%/3% 对应 0.5%/1.0%/1.5%）；
 * - `level = 1`（常规）：超出阈值一半；
 * - `withinThreshold`：偏离 <= 阈值（1%/2%/3%），供「仅靠近时」模式决定是否展示。
 */
export function evaluateMaProximity(
  ma: DailyMaLevel,
  currentPrice: number,
  thresholdPct = 2,
): MaProximityInfo {
  // 按经典乖离率（BIAS）口径：(现价 - 均线) / 均线 * 100
  // 现价在均线上方为正（如支撑位上方 +0.37%），在均线下方为负（如压力位下方 -0.35%）
  const distancePct = ((currentPrice - ma.value) / ma.value) * 100;
  const absDistancePct = Math.abs(distancePct);
  const side: MaSide = ma.value >= currentPrice ? 'resistance' : 'support';
  const { touch, near } = proximityThresholds(thresholdPct);

  // 容忍浮点尾差（例如 (10.05 - 10.0) / 10.0 * 100 === 0.5000000000000071），保证刚好踩在边界上能稳定命中
  const eps = 1e-9;
  const withinThreshold = absDistancePct <= near + eps;
  const level: MaAlertLevel = absDistancePct <= touch + eps ? 2 : 1;

  return {
    ma,
    side,
    distancePct,
    absDistancePct,
    withinThreshold,
    level,
  };
}

/** 格式化均线乖离率百分比（消除 `-0.00%` 显示抖动）。 */
export function formatMaDistance(pct: number): string {
  if (Math.abs(pct) < 0.005) return '0.00%';
  const sign = pct > 0 ? '+' : '';
  return `${sign}${pct.toFixed(2)}%`;
}
