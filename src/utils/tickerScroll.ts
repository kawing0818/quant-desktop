import type { TickerNearbyMaMode, TickerWidthMode } from './prefs';

export interface FixedStockListHeightOptions {
  rows: number;
  showChart: boolean;
  nearbyMaMode: TickerNearbyMaMode;
  foldedIndices?: number;
  widthMode?: TickerWidthMode;
  hasMeta?: boolean;
}

// 与新版统一 TickerItemRow（单行 31px / 舒适两行 46px / 紧凑带图两行 48px）与 TickerIndices（29px 展开 / 22px 折叠）对齐。
const SINGLE_ROW_HEIGHT = 31;
const COMFORT_META_ROW_HEIGHT = 46;
const NARROW_META_ROW_HEIGHT = 46;
const NARROW_META_CHART_ROW_HEIGHT = 48;
const INDEX_ROW_HEIGHT = 29;
const INDEX_FOLDED_HEIGHT = 22;

/** 切换分组时固定窗口高度。收起指数时把省下的空间全部交给股票列表。 */
export function computeFixedStockListHeight({
  rows,
  showChart,
  nearbyMaMode,
  foldedIndices = 0,
  widthMode = 'comfort',
  hasMeta,
}: FixedStockListHeightOptions): number | null {
  const count = Math.floor(rows);
  if (!Number.isFinite(count) || count < 1) return null;

  const resolvedHasMeta = hasMeta ?? nearbyMaMode !== 'off';
  const rowHeight = !resolvedHasMeta
    ? SINGLE_ROW_HEIGHT
    : widthMode === 'narrow'
      ? (showChart ? NARROW_META_CHART_ROW_HEIGHT : NARROW_META_ROW_HEIGHT)
      : COMFORT_META_ROW_HEIGHT;

  // 最小档至少 3 个单行高度，标准档及以上至少 6 个单行高度，保证全部预设档位严格递增且互不重叠。
  const minHeight = (count === 1 ? 3 : 6) * SINGLE_ROW_HEIGHT;
  const base = Math.max(count * rowHeight, minHeight);
  const freed = foldedIndices > 0
    ? foldedIndices * INDEX_ROW_HEIGHT - INDEX_FOLDED_HEIGHT
    : 0;
  return base + freed;
}
