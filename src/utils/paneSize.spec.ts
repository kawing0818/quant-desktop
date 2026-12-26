import { describe, expect, it } from 'vitest';
import {
  DEFAULT_DUAL_SPLIT_RATIO,
  clampDualSplitRatio,
  dualGridTemplateColumns,
  minuteSubPaneHeights,
  parseDualSplitRatio,
  subPaneHeight,
} from './paneSize';

describe('subPaneHeight', () => {
  it('按图区高度的 25% 取，夹在 48–156px，兼顾小浮窗与桌面大图', () => {
    expect(subPaneHeight(200)).toBe(50);
    expect(subPaneHeight(340)).toBe(85);
    expect(subPaneHeight(560)).toBe(140);
    expect(subPaneHeight(1000)).toBe(156);
    expect(subPaneHeight(100)).toBe(48);
  });

  it('图区高度未知时给兜底值，不产生 NaN', () => {
    expect(subPaneHeight(0)).toBe(76);
    expect(subPaneHeight(NaN)).toBe(76);
  });
});

describe('minuteSubPaneHeights', () => {
  it('双副图高度各自夹取，矮视口下不挤爆主图、桌面大图下按比例舒展', () => {
    expect(minuteSubPaneHeights(320)).toEqual({ volHeight: 61, compareHeight: 77 });
    expect(minuteSubPaneHeights(180)).toEqual({ volHeight: 40, compareHeight: 56 });
    expect(minuteSubPaneHeights(560)).toEqual({ volHeight: 106, compareHeight: 134 });
    expect(minuteSubPaneHeights(1000)).toEqual({ volHeight: 116, compareHeight: 144 });
  });

  it('图区高度未知时返回兜底值', () => {
    expect(minuteSubPaneHeights(0)).toEqual({ volHeight: 52, compareHeight: 68 });
    expect(minuteSubPaneHeights(NaN)).toEqual({ volHeight: 52, compareHeight: 68 });
  });
});

describe('dual split helpers', () => {
  it('clamps and parses dual split ratios safely', () => {
    expect(clampDualSplitRatio(0.56)).toBe(0.56);
    expect(clampDualSplitRatio(0.1)).toBe(0.38);
    expect(clampDualSplitRatio(0.95)).toBe(0.72);
    expect(clampDualSplitRatio(NaN)).toBe(DEFAULT_DUAL_SPLIT_RATIO);

    expect(parseDualSplitRatio(null)).toBe(DEFAULT_DUAL_SPLIT_RATIO);
    expect(parseDualSplitRatio('bad')).toBe(DEFAULT_DUAL_SPLIT_RATIO);
    expect(parseDualSplitRatio('0.62')).toBe(0.62);
    expect(parseDualSplitRatio('0.2')).toBe(0.38);
  });

  it('builds balanced fr grid columns with handle track', () => {
    expect(dualGridTemplateColumns(0.56)).toBe('minmax(0, 56.0fr) 10px minmax(0, 44.0fr)');
    expect(dualGridTemplateColumns(0.8)).toBe('minmax(0, 72.0fr) 10px minmax(0, 28.0fr)');
  });
});
