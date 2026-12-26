// src/utils/paneSize.ts

/**
 * 图表副图窗格（pane）的目标高度。
 *
 * klinecharts 的 pane 高度是**固定像素**，主图吃掉剩余空间。小视口（浮窗/移动端）
 * 下需避免副图过大挤爆主图；桌面端高图区（500–700px+）下若上限过死（旧 80px），
 * 会让 K 线主图独占 84% 高度拉成瘦高竖条、成交量被压成窄缝。
 * 按图区高度的 25% 计算并夹在 48–156px：浮窗约 75–85px 与此前一致，桌面大图下
 * 副图按比例舒展，同时把主图纵横比拉回舒适横屏区间。
 */
const SUB_PANE_RATIO = 0.25;
const SUB_PANE_MIN = 48;
const SUB_PANE_MAX = 156;
/** 图区还没量到高度时的兜底值（约等于中等窗口下的一档） */
const SUB_PANE_FALLBACK = 76;

export function subPaneHeight(totalHeight: number): number {
  if (!(totalHeight > 0)) return SUB_PANE_FALLBACK;
  return Math.round(Math.min(SUB_PANE_MAX, Math.max(SUB_PANE_MIN, totalHeight * SUB_PANE_RATIO)));
}

/**
 * 分时图双副图（成交量 + 今昨成交比）的组合高度。
 *
 * 两块副图同时出现时，合计占图区约 43% 并带上下界夹取：
 * - 1080p @150% 与行情条浮窗（300–360px）与原口径一致，主图保住 55%+ 高度；
 * - 桌面大窗口（500–700px）同步放宽上限至 116 / 144px，避免主图过高发瘦且
 *   让成交量/成交比曲线保持清晰呼吸感。
 */
export function minuteSubPaneHeights(totalHeight: number): {
  volHeight: number;
  compareHeight: number;
} {
  if (!(totalHeight > 0)) {
    return { volHeight: 52, compareHeight: 68 };
  }
  const volHeight = Math.round(Math.min(116, Math.max(40, totalHeight * 0.19)));
  const compareHeight = Math.round(Math.min(144, Math.max(56, totalHeight * 0.24)));
  return { volHeight, compareHeight };
}

/** 桌面端双图并排默认左右占比（左日K 56% : 右分时 44%，补偿日K右侧 62px 外置 Y 轴） */
export const DEFAULT_DUAL_SPLIT_RATIO = 0.56;
export const DUAL_SPLIT_MIN_RATIO = 0.38;
export const DUAL_SPLIT_MAX_RATIO = 0.72;

export function clampDualSplitRatio(ratio: number): number {
  if (!Number.isFinite(ratio)) return DEFAULT_DUAL_SPLIT_RATIO;
  return Math.min(DUAL_SPLIT_MAX_RATIO, Math.max(DUAL_SPLIT_MIN_RATIO, ratio));
}

export function parseDualSplitRatio(raw: string | null | undefined): number {
  if (raw == null || raw.trim() === '') return DEFAULT_DUAL_SPLIT_RATIO;
  const parsed = Number(raw);
  if (!Number.isFinite(parsed)) return DEFAULT_DUAL_SPLIT_RATIO;
  return clampDualSplitRatio(parsed);
}

export function dualGridTemplateColumns(ratio: number, handlePx = 10): string {
  const clamped = clampDualSplitRatio(ratio);
  const left = (clamped * 100).toFixed(1);
  const right = ((1 - clamped) * 100).toFixed(1);
  return `minmax(0, ${left}fr) ${handlePx}px minmax(0, ${right}fr)`;
}
