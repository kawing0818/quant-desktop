// src/utils/tickerScroll.ts — 行情条自选区的固定视口高度计算
//
// 行情条贴在屏幕右下角并以底边为锚伸缩；若按当前分组内容动态改高，每次切换分组
// （甚至盘中某只股票触碰均线展开副行）都会把顶部的分组标签栏从鼠标底下顶走或拉低。
// 这里完全按设置项（设定条数 + 当前开启的显示档位）给出确定的固定像素高度：
// - 切换任意分组（含少数标的的「持仓」组、空分组、0 信号的「买卖点」）高度 0 跳动；
// - 内容实际超出固定视口时由自选区内部滚轮滚动查看。

import type { TickerNearbyMaMode, TickerSignalMode } from './prefs';

/** 无迷你分时图时的单条主行参考高度（11px × 1.4 ≈ 15.4px，留 ~2px 字体度量余量） */
const COMPACT_ROW_HEIGHT = 18;
/** 开启迷你分时图时的单条主行参考高度（30px 画布 / ~32px 双行文字，留 ~2px 余量） */
const CHART_ROW_HEIGHT = 34;
/** 迷你分时图模式、无副行时的项间间距（对应 `.ticker-item.with-chart + .ticker-item.with-chart`） */
const CHART_ROW_GAP = 4;
/** 条件展开副行模式（nearby / active）下的均摊项间间距 */
const CONDITIONAL_ROW_GAP = 4;
/** 始终展开副行时的项间分隔间距（margin-top 3px + padding-top 3px + border-top 1px） */
const SUBROW_DIVIDER_GAP = 7;
/** 最近均线始终显示时的副行高度（margin-top 1 + padding 2 + ma-pill 16 = 19px） */
const MA_ALWAYS_HEIGHT = 19;
/** 仅靠近均线模式下的均摊余量 */
const MA_NEARBY_EXTRA = 10;
/** 买卖点信号始终显示时的副行高度（margin-top 1 + padding 2 + text ~13 = 16px） */
const SIGNAL_ALWAYS_HEIGHT = 16;
/** 仅买卖点模式下的均摊余量（覆盖部分标的展开信号/持仓副行的典型高度） */
const SIGNAL_ACTIVE_EXTRA = 10;

export interface FixedStockListHeightOptions {
  /** 设定的一屏显示条数（>= 1） */
  rows: number;
  /** 是否开启迷你分时线 */
  showChart: boolean;
  /** 最近均线警示模式 */
  nearbyMaMode: TickerNearbyMaMode;
  /** 实时买卖点信号模式 */
  signalMode: TickerSignalMode;
}

/**
 * 按设置项计算行情条自选滚动区的固定 `height`（CSS 像素）。
 * 结果只依赖设置，不依赖当前分组标的数或实时副行展开态，保证切换分组窗口高度纹丝不动。
 */
export function computeFixedStockListHeight(
  options: FixedStockListHeightOptions,
): number | null {
  const count = Math.floor(options.rows);
  if (!Number.isFinite(count) || count < 1) return null;

  const maExtra =
    options.nearbyMaMode === 'always'
      ? MA_ALWAYS_HEIGHT
      : options.nearbyMaMode === 'nearby'
        ? MA_NEARBY_EXTRA
        : 0;
  const signalExtra =
    options.signalMode === 'always'
      ? SIGNAL_ALWAYS_HEIGHT
      : options.signalMode === 'active'
        ? SIGNAL_ACTIVE_EXTRA
        : 0;

  const rowHeight =
    (options.showChart ? CHART_ROW_HEIGHT : COMPACT_ROW_HEIGHT) +
    maExtra +
    signalExtra;

  const hasAlwaysSubrow =
    options.nearbyMaMode === 'always' || options.signalMode === 'always';
  const hasConditionalSubrow =
    options.nearbyMaMode === 'nearby' || options.signalMode === 'active';

  const gap = hasAlwaysSubrow
    ? SUBROW_DIVIDER_GAP
    : hasConditionalSubrow
      ? CONDITIONAL_ROW_GAP
      : options.showChart
        ? CHART_ROW_GAP
        : 0;

  return Math.ceil(count * rowHeight + (count - 1) * gap);
}
