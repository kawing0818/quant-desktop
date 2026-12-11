import { describe, expect, it } from 'vitest';
import { minuteSubPaneHeights, subPaneHeight } from './paneSize';

describe('subPaneHeight', () => {
  it('按图区高度的 28% 取，夹在 48–80px', () => {
    expect(subPaneHeight(200)).toBe(56);
    expect(subPaneHeight(1000)).toBe(80);
    expect(subPaneHeight(100)).toBe(48);
  });

  it('图区高度未知时给兜底值，不产生 NaN', () => {
    expect(subPaneHeight(0)).toBe(72);
    expect(subPaneHeight(NaN)).toBe(72);
  });
});

describe('minuteSubPaneHeights', () => {
  it('双副图高度各自夹取，矮视口下不挤爆主图', () => {
    expect(minuteSubPaneHeights(320)).toEqual({ volHeight: 61, compareHeight: 77 });
    expect(minuteSubPaneHeights(180)).toEqual({ volHeight: 40, compareHeight: 56 });
    expect(minuteSubPaneHeights(1000)).toEqual({ volHeight: 72, compareHeight: 92 });
  });

  it('图区高度未知时返回兜底值', () => {
    expect(minuteSubPaneHeights(0)).toEqual({ volHeight: 52, compareHeight: 68 });
    expect(minuteSubPaneHeights(NaN)).toEqual({ volHeight: 52, compareHeight: 68 });
  });
});
