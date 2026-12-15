// src/utils/costLine.ts — 分时图与 K 线图「持仓成本线」纯逻辑工具
//
// 颜色、纵轴温和扩展、超界方向判断、盈亏文案与标签避让全部收敛在这里：
// - 不依赖 canvas/DOM，单测直接钉行为；
// - 分时图与 K 线图共用同一色系与盈亏口径，双端视图保持一致。

import type { PriceRange } from './nearbyMa';
import { calcPositionPnlPct, formatSignedPct } from './strategyFormat';

/** 深/浅主题下的持仓成本线独立强调色（琥珀橙，与均线 6 色及红绿涨跌色明显区分）。 */
export const COST_LINE_COLOR_DARK = '#fb923c';
export const COST_LINE_COLOR_LIGHT = '#ea580c';

export function costLineColor(theme: 'dark' | 'light'): string {
  return theme === 'light' ? COST_LINE_COLOR_LIGHT : COST_LINE_COLOR_DARK;
}

/** 分时纵轴为容纳成本线所允许的最大额外扩展幅度（占昨收比例），与最近均线保持同一克制尺度。 */
export const MAX_COST_AXIS_EXPAND_RATE = 0.08;
export const COST_AXIS_HEADROOM_FACTOR = 1.06;

export interface ExpandCostRangeOptions {
  maxExpandRate?: number;
  limitRate?: number | null;
  headroomFactor?: number;
}

/**
 * 在分时对称纵轴区间上适度扩展以容纳持仓成本线：
 * - 成本价落在当日区间上下 `maxExpandRate`（默认 8%）内 → 对称扩展并留呼吸余量，画布内直接画虚线；
 * - 成本价远离当日价格（如深套 -25% 或大赚 +60%）→ 不撑爆纵轴，以免把当日分时曲线压成直线，
 *   改由顶部信息条以 `↑/↓` 提示。
 */
export function expandRangeWithCostLine(
  baseRange: PriceRange,
  prevClose: number,
  costPrice: number | null | undefined,
  options?: ExpandCostRangeOptions,
): PriceRange {
  if (
    costPrice == null ||
    !Number.isFinite(costPrice) ||
    costPrice <= 0 ||
    !(prevClose > 0) ||
    !Number.isFinite(prevClose)
  ) {
    return baseRange;
  }

  const maxExpandRate = options?.maxExpandRate ?? MAX_COST_AXIS_EXPAND_RATE;
  const headroomFactor = options?.headroomFactor ?? COST_AXIS_HEADROOM_FACTOR;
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

  const dev = Math.abs(costPrice - prevClose);
  if (dev <= baseHalf + eps || dev > maxAllowedHalf + eps) {
    return baseRange;
  }

  const expanded = dev * headroomFactor;
  const half = Math.max(baseHalf, capByLimit ? Math.min(expanded, limitHalf) : expanded);
  return { from: prevClose - half, to: prevClose + half };
}

/** 判断持仓成本价是否落在当前价格区间内（容忍浮点尾差）。 */
export function isCostInPriceRange(
  costPrice: number | null | undefined,
  range: PriceRange | null,
): boolean {
  if (
    costPrice == null ||
    !Number.isFinite(costPrice) ||
    costPrice <= 0 ||
    !range ||
    !Number.isFinite(range.from) ||
    !Number.isFinite(range.to)
  ) {
    return false;
  }
  const eps = 1e-9;
  return costPrice >= range.from - eps && costPrice <= range.to + eps;
}

export interface CostLineDisplay {
  value: number;
  priceText: string;
  pnlPct: number | null;
  pnlText: string;
  tone: 'up' | 'down' | 'flat';
  /** 是否在当前分时纵轴可视区间内；false 时画布内不画线，由顶部信息条以 ↑/↓ 提示 */
  inRange: boolean;
  direction: 'above' | 'below' | 'inside';
}

/** 构造分时图顶部信息条与画布短标共用的成本线展示状态。 */
export function buildCostLineDisplay(input: {
  costPrice: number | null | undefined;
  currentPrice: number | null | undefined;
  precision: number;
  range: PriceRange | null;
}): CostLineDisplay | null {
  const { costPrice, currentPrice, precision, range } = input;
  if (costPrice == null || !Number.isFinite(costPrice) || costPrice <= 0) {
    return null;
  }

  const pnlPct = calcPositionPnlPct(currentPrice, costPrice);
  const pnlText = pnlPct !== null ? formatSignedPct(pnlPct, 2) : '';
  const tone: 'up' | 'down' | 'flat' =
    pnlPct == null || Math.abs(pnlPct) < 1e-6 ? 'flat' : pnlPct > 0 ? 'up' : 'down';

  let inRange = true;
  let direction: 'above' | 'below' | 'inside' = 'inside';
  if (range && Number.isFinite(range.from) && Number.isFinite(range.to)) {
    inRange = isCostInPriceRange(costPrice, range);
    if (!inRange) {
      direction = costPrice > range.to ? 'above' : 'below';
    }
  }

  return {
    value: costPrice,
    priceText: costPrice.toFixed(precision),
    pnlPct,
    pnlText,
    tone,
    inRange,
    direction,
  };
}

/** 构造 K 线图水平成本线标签，例如 `成本 18.60 (+3.2%)`；无有效现价时仅显示 `成本 18.60`。 */
export function formatCostLevelLabel(
  costPrice: number,
  currentPrice: number | null | undefined,
  precision: number,
): string {
  const base = `成本 ${costPrice.toFixed(precision)}`;
  const pnl = calcPositionPnlPct(currentPrice, costPrice);
  if (pnl === null) return base;
  return `${base} (${formatSignedPct(pnl, 1)})`;
}

/**
 * 为 K 线左侧水平参考线标签（成本 / 止损 / 目标）计算水平避让偏移：
 * 若某条参考线与已占据左侧的参考线价格过于接近（相对差 < closeRatio），
 * 自动向右错开一格，防止 `成本` 与 `止损/目标` 胶囊直接叠成一团。
 */
export function resolvePriceLevelTagX(
  price: number,
  earlierPrices: readonly number[],
  options?: { baseX?: number; stepPx?: number; closeRatio?: number },
): number {
  const baseX = options?.baseX ?? 6;
  const stepPx = options?.stepPx ?? 108;
  const closeRatio = options?.closeRatio ?? 0.025;
  if (!Number.isFinite(price) || price <= 0) return baseX;

  let collisions = 0;
  for (const peer of earlierPrices) {
    if (!Number.isFinite(peer) || peer <= 0) continue;
    const rel = Math.abs(price - peer) / Math.max(price, peer);
    if (rel < closeRatio) {
      collisions += 1;
    }
  }
  return baseX + collisions * stepPx;
}
