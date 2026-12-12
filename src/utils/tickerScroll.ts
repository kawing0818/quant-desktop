// src/utils/tickerScroll.ts — 行情条自选滚动区的高度封顶计算
//
// 行情条每行高度不是固定常量：紧凑态、迷你分时线、均线警示副行（仅靠近时部分行展开）
// 都会改变单行高度。这里按前 `maxRows` 个已渲染子项的底边位置动态算封顶高度：
// - 分组内标的数 <= maxRows 时返回 null（不设 max-height，窗口紧贴内容、无滚动条）
// - 超出 maxRows 时返回第 maxRows 项底边的向上取整像素值，超出部分滚轮滚动查看。

/**
 * 计算自选滚动区的 `max-height`（CSS 像素）。
 *
 * @param itemBottoms 各 `.ticker-item` 相对列表内容顶部的底边偏移（`offsetTop + offsetHeight`）
 * @param maxRows     允许一屏最多展示的条数（>= 1）
 * @returns 需要封顶时返回像素值；未超出或无有效度量时返回 `null`
 */
export function computeCappedListHeight(
  itemBottoms: readonly number[],
  maxRows: number,
): number | null {
  const limit = Math.floor(maxRows);
  if (limit < 1 || itemBottoms.length <= limit) return null;
  const bottom = itemBottoms[limit - 1];
  if (!Number.isFinite(bottom) || bottom <= 0) return null;
  return Math.ceil(bottom);
}
