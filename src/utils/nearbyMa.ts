// src/utils/nearbyMa.ts — 分时图「上下最近日线均线」纯逻辑计算
//
// 候选均线与 K 线主图保持完全一致（MA5 / MA10 / MA20 / MA60 / MA120）。
// 盘中实时的日线均线 = (最近 N-1 个已完成交易日收盘价之和 + 当前最新价) / N，
// 与前复权日 K 线在当前时刻算出的均线完全同口径，且只需拉一次历史日 K，
// 5 秒分时轮询时零网络开销重算。

/** 日线均线周期集合，与 K 线主图 `MA` 指标及 `lineColors` 色槽一一对应。 */
export const DAILY_MA_PERIODS = [5, 10, 20, 60, 120] as const;

/**
 * 纵轴因容纳最近均线所允许的最大额外扩展幅度（占昨收比例）。
 *
 * 正常交易日内距离当前价位较近的支撑/压力均线（落在当日波动上下 8% 以内）会
 * 直接纳入分时纵轴画出水平虚线；距离极远的均线（如长期下跌股的 MA120 高出 30%）
 * 不强行撑爆纵轴，以免把当日分时曲线压成一条直线，而是改由画布顶/底边缘标签提示。
 */
export const MAX_MA_AXIS_EXPAND_RATE = 0.08;

export interface DailyMaLevel {
  /** 均线周期（5 / 10 / 20 / 60 / 120） */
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
      levels.push({
        period,
        label: `MA${period}`,
        value,
        colorIndex: i,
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

/**
 * 在基础分时纵轴区间上，适度扩展以容纳附近的上下均线。
 * 偏离超出 `baseRange` 之外 `prevClose * maxExpandRate` 的远端均线不参与撑轴。
 */
export function expandRangeWithNearbyMAs(
  baseRange: PriceRange,
  prevClose: number,
  nearby: NearbyMaPair,
  maxExpandRate = MAX_MA_AXIS_EXPAND_RATE,
): PriceRange {
  if (!(prevClose > 0) || !Number.isFinite(prevClose)) return baseRange;
  const margin = Math.abs(prevClose) * maxExpandRate;
  let from = baseRange.from;
  let to = baseRange.to;

  if (
    nearby.upper &&
    Number.isFinite(nearby.upper.value) &&
    nearby.upper.value > to &&
    nearby.upper.value <= baseRange.to + margin
  ) {
    to = nearby.upper.value;
  }

  if (
    nearby.lower &&
    Number.isFinite(nearby.lower.value) &&
    nearby.lower.value < from &&
    nearby.lower.value >= baseRange.from - margin
  ) {
    from = nearby.lower.value;
  }

  return { from, to };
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
