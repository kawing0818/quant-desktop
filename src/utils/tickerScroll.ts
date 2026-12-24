import type { TickerNearbyMaMode } from './prefs';

export interface FixedStockListHeightOptions {
  rows: number;
  showChart: boolean;
  nearbyMaMode: TickerNearbyMaMode;
  foldedIndices?: number;
}

// 与 TickerItemRow、TickerSubRows 和 TickerIndices 的桌面尺寸保持一致。
const MA_HEIGHT = 19;
const ROW_HEIGHT = 18;

/** 切换分组时固定窗口高度。收起指数时把省下的空间全部交给股票列表。 */
export function computeFixedStockListHeight({
  rows, showChart, nearbyMaMode, foldedIndices = 0,
}: FixedStockListHeightOptions): number | null {
  const count = Math.floor(rows);
  if (!Number.isFinite(count) || count < 1) return null;

  const always = nearbyMaMode === 'always';
  const nearby = nearbyMaMode === 'nearby';
  const row = (showChart ? 34 : ROW_HEIGHT) + (always ? MA_HEIGHT : nearby ? 10 : 0);
  const gap = always ? 7 : nearby || showChart ? 4 : 0;
  // 沿用最小、标准两档的紧凑窗口高度。仅靠近时也要放得下一条完整均线。
  const minimum = count === 1 ? 3 : 6;
  const compact = count * row + (count - 1) * gap;
  const minHeight = minimum * ROW_HEIGHT;
  // 不带均线时可精确对齐自选整行，避免底部被裁掉。
  const base = nearbyMaMode === 'off'
    ? Math.max(count, Math.ceil((minHeight + gap) / (row + gap))) * (row + gap) - gap
    : Math.max(compact, minHeight);
  const freed = foldedIndices > 0
    ? foldedIndices * (showChart ? 38 : ROW_HEIGHT) - (showChart ? 4 : 0) - ROW_HEIGHT
    : 0;
  return base + freed;
}
