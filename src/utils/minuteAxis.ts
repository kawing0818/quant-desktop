// src/utils/minuteAxis.ts

import { cnCategory, formatIndexCode } from './format';

/**
 * 分时图横轴 —— 固定一个交易日。
 *
 * 分时图回答的是「今天走了多少」：横轴永远是 09:30–15:00，曲线自左端向右生长，还没走到的
 * 时段留白。klinecharts 默认按「最近若干根」排版（数据不够铺满时贴右边），所以 bar 宽度和
 * 右侧留白得自己算：整天 240 个格子铺满图宽，数据占前 N 个格子。
 *
 * 格子数按 bar 的分钟跨度换算：腾讯分时是 1 分钟线（240 格），新浪分时是 5 分钟线（48 格），
 * 两者曲线占的横向比例才会一致。
 */

/** 一个交易日的分钟数：09:30–11:30 + 13:00–15:00 = 240 */
export const SESSION_MINUTES = 240;

/**
 * 首尾刻度内缩的像素。x 轴刻度文字在 klinecharts 里是居中对齐、不做贴边避让的
 * （十字光标文字才有避让），不内缩的话 09:30 / 15:00 会被画布裁掉半个字。
 */
const EDGE_INSET = 16;

interface LocalDayEntry {
  startMs: number;
  endMs: number;
}

const DAY_MS = 86_400_000;
const LOCAL_DAY_CACHE_MAX = 64;
const localDayCache: LocalDayEntry[] = [];

function tradingMinutesFromMinuteOfDay(minutes: number): number {
  const open = 9 * 60 + 30;
  const morningMinutes = 120; // 09:30–11:30
  if (minutes <= open) return 0;
  if (minutes <= open + morningMinutes) return minutes - open;
  if (minutes <= 13 * 60) return morningMinutes;
  if (minutes <= 15 * 60) return morningMinutes + (minutes - 13 * 60);
  return SESSION_MINUTES;
}

/** 交易时刻 → 当日已开盘分钟数（午休 11:30–13:00 不计），钳到 [0, 240]。 */
export function tradingMinutesOfDay(date: Date): number {
  return tradingMinutesFromMinuteOfDay(date.getHours() * 60 + date.getMinutes());
}

/** 快速将时间戳换算为当日已开盘分钟数：对无夏令时切换日走 64 项本地午夜缓存，免去逐根 `new Date(ts)`。 */
function tradingMinutesOfTimestamp(ts: number): number {
  if (!Number.isFinite(ts)) return 0;
  for (let i = localDayCache.length - 1; i >= 0; i--) {
    const entry = localDayCache[i];
    if (ts >= entry.startMs && ts < entry.endMs) {
      return tradingMinutesFromMinuteOfDay(Math.floor((ts - entry.startMs) / 60_000));
    }
  }
  const date = new Date(ts);
  const y = date.getFullYear();
  const m = date.getMonth();
  const d = date.getDate();
  const start = new Date(y, m, d, 0, 0);
  const end = new Date(y, m, d, 23, 59);
  const startMs = start.getTime();
  const nextStartMs = new Date(y, m, d + 1, 0, 0).getTime();
  if (
    start.getTimezoneOffset() === end.getTimezoneOffset() &&
    nextStartMs - startMs === DAY_MS
  ) {
    const endMs = startMs + DAY_MS;
    if (ts >= startMs && ts < endMs) {
      if (localDayCache.length >= LOCAL_DAY_CACHE_MAX) {
        localDayCache.shift();
      }
      localDayCache.push({ startMs, endMs });
      return tradingMinutesFromMinuteOfDay(Math.floor((ts - startMs) / 60_000));
    }
  }
  return tradingMinutesFromMinuteOfDay(date.getHours() * 60 + date.getMinutes());
}

/**
 * 单根 bar 的分钟跨度。
 * 取相邻 bar 交易日分钟差的中位数，而不是首尾均值：停牌、缺数据造成的空洞不该把整条横轴拉宽。
 * 交易日分钟差里午休本来就被抹平，正常的 11:30→13:01 相邻差仍是 1 分钟。
 */
export function inferBarMinutes(bars: readonly { timestamp: number }[]): number {
  if (bars.length < 2) return 1;
  let prevMin = tradingMinutesOfTimestamp(bars[0].timestamp);
  let firstDiff = 0;
  let firstCount = 0;
  let diffs: number[] | null = null;

  for (let i = 1; i < bars.length; i++) {
    const curMin = tradingMinutesOfTimestamp(bars[i].timestamp);
    const diff = curMin - prevMin;
    prevMin = curMin;
    if (diff > 0) {
      if (diffs !== null) {
        diffs.push(diff);
      } else if (firstCount === 0) {
        firstDiff = diff;
        firstCount = 1;
      } else if (diff === firstDiff) {
        firstCount++;
      } else {
        diffs = new Array<number>(firstCount + 1);
        diffs.fill(firstDiff, 0, firstCount);
        diffs[firstCount] = diff;
      }
    }
  }

  if (diffs === null) return firstCount === 0 ? 1 : firstDiff;
  diffs.sort((a, b) => a - b);
  return diffs[diffs.length >> 1];
}

export interface MinuteAxisLayout {
  /** 一个交易日的格子数（240 / barMinutes） */
  slots: number;
  /** 单根 bar 的分钟跨度 */
  barMinutes: number;
  /** 每根 bar 的像素宽 —— 让一整天恰好铺满图宽 */
  barSpace: number;
  /** 曲线左侧对齐后，右侧该留的空白（像素）。为 0 说明当天已走完 */
  offsetRightDistance: number;
}

/**
 * 分时图横轴排版。第 i 根 bar 的中心落在 (i + 0.5) 个 bar 宽处 —— 与 klinecharts
 * `dataIndexToCoordinate` 在这组参数下的结果一致（`barSpace * (i + 0.5)`），
 * 刻度才能和柱子对齐。
 */
export function minuteAxisLayout(
  plotWidth: number,
  bars: readonly { timestamp: number }[],
): MinuteAxisLayout {
  const barMinutes = inferBarMinutes(bars);
  const slots = Math.max(1, Math.round(SESSION_MINUTES / barMinutes));
  const barSpace = plotWidth > 0 ? plotWidth / slots : 0;
  return {
    slots,
    barMinutes,
    barSpace,
    offsetRightDistance: Math.max(0, plotWidth - bars.length * barSpace),
  };
}

/** 刻度：`value` 是交易日分钟数（klinecharts 只画 coord/text，value 仅作标记） */
export interface MinuteTick {
  coord: number;
  value: number;
  text: string;
}

/**
 * klinecharts 的 `barSpaceLimit.min`（v10 默认 1）：柱宽小于它时 `setBarSpace` 会被**静默丢掉**，
 * 图表沿用原柱宽 —— 自算的留白和刻度就全对不上真实柱宽了。
 */
export const MIN_BAR_SPACE = 1;

/**
 * 一整天能不能按这个柱宽铺进图宽。铺不下时（图区窄于 240 × MIN_BAR_SPACE，窗口被拖得很窄）
 * 整条横轴都得让给 klinecharts 自己排：先把柱宽缩到 MIN_BAR_SPACE 以下是不可能的，
 * 硬按 `图宽 / 格子数` 算刻度只会得到一串被钳在右缘、叠在一起的时间。
 */
export function sessionFits(plotWidth: number, barMinutes: number): boolean {
  if (!(plotWidth > 0) || !(barMinutes > 0)) return false;
  return plotWidth / (SESSION_MINUTES / barMinutes) >= MIN_BAR_SPACE;
}

/** 分时图横轴的固定刻度，与常见行情软件一致 */
export const SESSION_TICKS: readonly { minute: number; text: string }[] = [
  { minute: 0, text: '09:30' },
  { minute: 60, text: '10:30' },
  { minute: 120, text: '11:30/13:00' },
  { minute: 180, text: '14:00' },
  { minute: SESSION_MINUTES, text: '15:00' },
];

/**
 * 把固定刻度映射成像素坐标。用图表**当前**的 bar 宽而非理论值 —— setBarSpace 可能被
 * barSpaceLimit 夹住，那时刻度得跟着实际柱宽走。
 */
export function sessionTicks(plotWidth: number, barSpace: number, barMinutes: number): MinuteTick[] {
  if (!(plotWidth > 0) || !(barSpace > 0) || !(barMinutes > 0)) return [];
  const inset = Math.min(EDGE_INSET, plotWidth / 4);
  return SESSION_TICKS.map(({ minute, text }) => ({
    coord: Math.min(Math.max(barSpace * (minute / barMinutes + 0.5), inset), plotWidth - inset),
    value: minute,
    text,
  }));
}

// ---- 纵轴：0% 居中对称 + 逼近涨跌停吸附 + 0% 锚定刻度 ----

/**
 * 0% 两侧的保底半幅（昨收的 1%）。开盘头一分钟涨跌往往不到 0.05%，
 * 不兜底的话纵轴会被放大到看不出任何幅度。行情条迷你分时共用此常量。
 */
export const MIN_RANGE_RATE = 0.01;

/** 常规波动（未吸附到涨跌停）时在最大偏离之外预留的呼吸余量倍数，避免曲线贴边 */
export const RANGE_HEADROOM_FACTOR = 1.15;

/** 当日波动达到涨跌停幅度的该比例时，纵轴直接吸附到 ±涨跌停（如 10% 票 ≥ 6%、20% 票 ≥ 12%） */
export const LIMIT_SNAP_RATIO = 0.6;

/**
 * 分时图主图纵轴留白（像素，klinecharts 对 >= 1 的 gap 自动按 px / height 折算）：
 * - top 34px：避开顶部约 20px 的蜡烛 tooltip 栏 + 顶刻度半字高（5px），矮浮窗也不压字；
 * - bottom 12px：给最底刻度留出半字高（5px）与底边余量。
 */
export const MINUTE_Y_AXIS_GAP = { top: 34, bottom: 12 } as const;

/** A 股首日/注册制前 5 日无涨跌幅限制的新股名称前缀（如 `N影石`、`C强邦`） */
const IPO_NO_LIMIT_PREFIX = /^[NC]\s*[\u4e00-\u9fa5]/;
/** A 股风险警示股票名称前缀（`ST` / `*ST` / `SST` / `S*ST`） */
const ST_NAME_PREFIX = /^(?:\*?S?ST)/i;
/** 深市/沪市跟踪双创或北证的 20% 涨跌幅 ETF/LOF 名称特征 */
const WIDE_FUND_NAME = /科创|创业板|双创|北证/;

/**
 * 根据证券代码、市场与名称推断当日涨跌停幅度（相对昨收比例）。
 * 无涨跌停限制（指数、港美股、N/C 无涨跌幅新股）或无法识别时返回 `null`。
 *
 * 规则：
 * - 北交所 A 股（`bj`）：±30%
 * - 科创板（`sh688` / `sh689`）、创业板（`sz300` / `sz301`），含双创 ST：±20%
 * - 科创/创业/双创 ETF（`sh588` 或名称含科创/创业板/双创/北证）：±20%
 * - 主板 / B 股 ST：±5%
 * - 主板普通 A 股 / 其余 ETF / LOF / B 股：±10%
 */
export function cnPriceLimitRate(
  code: string,
  market = 'CN',
  name = '',
): number | null {
  if (market && market.toUpperCase() !== 'CN') return null;
  const normalized = formatIndexCode(code.trim()).toLowerCase();
  if (!normalized) return null;

  const category = cnCategory(normalized);
  if (!category || category === 'ZS') return null;

  const trimmedName = name.trim();
  if (trimmedName && IPO_NO_LIMIT_PREFIX.test(trimmedName)) return null;

  if (normalized.startsWith('bj')) return 0.3;

  if (
    normalized.startsWith('sh688') ||
    normalized.startsWith('sh689') ||
    normalized.startsWith('sz300') ||
    normalized.startsWith('sz301')
  ) {
    return 0.2;
  }

  if (category === 'ETF' || category === 'LOF') {
    if (normalized.startsWith('sh588') || (trimmedName && WIDE_FUND_NAME.test(trimmedName))) {
      return 0.2;
    }
    return 0.1;
  }

  if (trimmedName && ST_NAME_PREFIX.test(trimmedName)) return 0.05;

  return 0.1;
}

export interface MinutePriceRange {
  from: number;
  to: number;
  /** 相对昨收的对称半幅（价格） */
  halfSpan: number;
  /** 本次区间是否已吸附到 ±涨跌停 */
  snappedToLimit: boolean;
  /** 参与计算的有效涨跌停比例（无涨跌停标的为 null） */
  limitRate: number | null;
}

export interface MinutePriceRangeOptions {
  /** 涨跌停比例（由 `cnPriceLimitRate` 推导）；null/undefined 表示无涨跌停限制 */
  limitRate?: number | null;
  /** 0% 两侧保底半幅比例，默认 `MIN_RANGE_RATE`（1%） */
  minRate?: number;
  /** 未吸附到涨跌停时的呼吸余量倍数，默认 `RANGE_HEADROOM_FACTOR`（1.15） */
  headroomFactor?: number;
  /** 触发吸附到涨跌停的偏离占涨跌停比例，默认 `LIMIT_SNAP_RATIO`（0.6） */
  snapRatio?: number;
}

/**
 * 分时图纵轴对称区间：以昨收（0.00%）为中心，小中幅波动带呼吸余量自适应，
 * 逼近涨跌停（默认达涨跌停幅度的 60%）时直接吸附到 ±涨跌停。
 *
 * - 价格与均价（或指数领先线）共同参与取最大偏离，确保两条曲线都不被裁切；
 * - 若实际成交突破推断的涨跌停（如特殊规则或未识别的 20% ETF 涨超 10%），
 *   按实际最大偏离外扩，绝不裁切曲线。
 */
export function symmetricMinuteRange(
  bars: readonly { close: number; avgPrice?: unknown }[],
  prevClose: number,
  options?: MinutePriceRangeOptions,
): MinutePriceRange {
  const validLimit =
    typeof options?.limitRate === 'number' &&
    Number.isFinite(options.limitRate) &&
    options.limitRate > 0
      ? options.limitRate
      : null;

  if (!(prevClose > 0) || !Number.isFinite(prevClose)) {
    return { from: 0, to: 0, halfSpan: 0, snappedToLimit: false, limitRate: validLimit };
  }

  const minRate = options?.minRate ?? MIN_RANGE_RATE;
  const headroomFactor = options?.headroomFactor ?? RANGE_HEADROOM_FACTOR;
  const snapRatio = options?.snapRatio ?? LIMIT_SNAP_RATIO;

  let maxDev = 0;
  const consider = (value: unknown) => {
    if (typeof value !== 'number' || !Number.isFinite(value)) return;
    const dev = Math.abs(value - prevClose);
    if (dev > maxDev) maxDev = dev;
  };
  for (const bar of bars) {
    consider(bar.close);
    consider(bar.avgPrice);
  }

  const floor = Math.abs(prevClose) * minRate;
  let halfSpan: number;
  let snappedToLimit = false;

  if (validLimit !== null) {
    const limitHalf = Math.abs(prevClose) * validLimit;
    const snapThreshold = limitHalf * snapRatio;
    const eps = 1e-9 * Math.abs(prevClose);

    if (maxDev > limitHalf + eps) {
      // 实际价格超出推断涨跌停：放宽跟随真实数据，绝不裁切
      halfSpan = Math.max(maxDev * headroomFactor, floor);
    } else if (maxDev >= snapThreshold - eps) {
      halfSpan = Math.max(limitHalf, floor);
      snappedToLimit = true;
    } else {
      halfSpan = Math.min(Math.max(maxDev * headroomFactor, floor), Math.max(limitHalf, floor));
    }
  } else {
    halfSpan = Math.max(maxDev * headroomFactor, floor);
  }

  return {
    from: prevClose - halfSpan,
    to: prevClose + halfSpan,
    halfSpan,
    snappedToLimit,
    limitRate: validLimit,
  };
}

export interface MinutePriceTicksParams {
  prevClose: number;
  halfSpan: number;
  /** klinecharts 应用 gap 之后的真实纵轴下界 */
  realFrom: number;
  /** klinecharts 应用 gap 之后的真实纵轴跨度 */
  realRange: number;
  /** 主图纵轴像素高度 */
  height: number;
  formatValue: (value: number) => string;
}

/**
 * 生成以昨收（0.00%）为锚点的对称等分纵轴刻度。
 *
 * - 常规/矮主图（可用高 96–239px）出 5 档（`+100% / +50% / 0% / -50% / -100%` 半幅），
 *   吸附到 ±10% 涨跌停时即为 `+10.00% / +5.00% / 0.00% / -5.00% / -10.00%`；
 * - 高主图（可用高 ≥ 240px）出 9 档（四等分半幅）；极矮视口退到 3 档；
 * - 像素坐标采用与 klinecharts `YAxisImp.convertToPixel` 一致的公式，保证左右双轴、
 *   水平网格线与 0.00% 昨收虚线逐像素对齐。
 */
export function symmetricPriceTicks(params: MinutePriceTicksParams): MinuteTick[] {
  const { prevClose, halfSpan, realFrom, realRange, height, formatValue } = params;
  if (
    !(prevClose > 0) ||
    !Number.isFinite(prevClose) ||
    !(halfSpan > 0) ||
    !Number.isFinite(halfSpan) ||
    !(realRange > 0) ||
    !Number.isFinite(realRange) ||
    !(height > 0) ||
    !Number.isFinite(height)
  ) {
    return [];
  }

  const toCoord = (value: number) =>
    Math.round((1 - (value - realFrom) / realRange) * height);

  const usableHeight = toCoord(prevClose - halfSpan) - toCoord(prevClose + halfSpan);
  const halfSteps = usableHeight >= 240 ? 4 : usableHeight >= 96 ? 2 : 1;

  const ticks: MinuteTick[] = [];
  for (let k = -halfSteps; k <= halfSteps; k++) {
    const value = k === 0 ? prevClose : prevClose + (halfSpan * k) / halfSteps;
    ticks.push({
      coord: toCoord(value),
      value,
      text: formatValue(value),
    });
  }
  return ticks;
}

/** 价格相对昨收的涨跌幅文本，如 `+1.23%` / `-0.45%` / `0.00%` */
export function percentText(price: number, prevClose: number, digits = 2): string {
  if (!(prevClose > 0)) return '';
  const raw = (((price - prevClose) / prevClose) * 100).toFixed(digits);
  const num = Number(raw);
  if (num === 0) return `${(0).toFixed(digits)}%`;
  return `${num > 0 ? '+' : ''}${raw}%`;
}

export interface PriceRange {
  from: number;
  to: number;
}

/**
 * 在基础分时对称纵轴区间上，适度对称扩展以容纳目标参考价（最近均线 / 持仓成本线等）。
 *
 * - 始终保持以 `prevClose`（0.00%）为中心对称；
 * - 偏离超出 `baseHalf + prevClose * maxExpandRate` 的远端价格不参与撑轴；
 * - 传入 `limitRate` 且基础区间未超过涨跌停时，扩展封顶在 ±涨跌停。
 */
export function expandSymmetricPriceRange(
  baseRange: PriceRange,
  targetPrices: readonly (number | null | undefined)[],
  prevClose: number,
  limitRate: number | null | undefined,
  maxExpandRate: number,
  headroomFactor: number,
): PriceRange {
  if (!(prevClose > 0) || !Number.isFinite(prevClose)) return baseRange;

  const validLimit =
    typeof limitRate === 'number' && Number.isFinite(limitRate) && limitRate > 0
      ? limitRate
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
  for (const price of targetPrices) {
    if (price == null || !Number.isFinite(price) || price <= 0) continue;
    const dev = Math.abs(price - prevClose);
    if (dev > baseHalf + eps && dev <= maxAllowedHalf + eps && dev > targetDev) {
      targetDev = dev;
    }
  }

  if (targetDev === 0) return baseRange;

  const expanded = targetDev * headroomFactor;
  const half = Math.max(baseHalf, capByLimit ? Math.min(expanded, limitHalf) : expanded);
  return { from: prevClose - half, to: prevClose + half };
}

/** 判断价格是否落在当前区间内（容忍浮点尾差）。 */
export function isPriceInRange(
  price: number | null | undefined,
  range: PriceRange | null,
): boolean {
  if (
    price == null ||
    !Number.isFinite(price) ||
    !range ||
    !Number.isFinite(range.from) ||
    !Number.isFinite(range.to)
  ) {
    return false;
  }
  const eps = 1e-9;
  return price >= range.from - eps && price <= range.to + eps;
}
