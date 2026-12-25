import { describe, expect, it } from 'vitest';
import { TICKER_ITEMS_PRESETS } from './prefs';
import { computeFixedStockListHeight } from './tickerScroll';

describe('computeFixedStockListHeight', () => {
  it.each([
    // widthMode, hasMeta, showChart, [1, 2, 8, 12, 20]
    ['comfort', false, false, [93, 186, 248, 372, 620]],
    ['comfort', false, true,  [93, 186, 248, 372, 620]],
    ['narrow',  false, false, [93, 186, 248, 372, 620]],
    ['narrow',  false, true,  [93, 186, 248, 372, 620]],
    ['comfort', true,  false, [93, 186, 368, 552, 920]],
    ['comfort', true,  true,  [93, 186, 368, 552, 920]],
    ['narrow',  true,  false, [93, 186, 368, 552, 920]],
    ['narrow',  true,  true,  [93, 186, 384, 576, 960]],
  ] as const)(
    '宽度 %s、副行 %s、图表 %s：预设档位互异且随条数单调不降',
    (widthMode, hasMeta, showChart, expected) => {
      const height = (rows: number) => computeFixedStockListHeight({
        rows,
        showChart,
        nearbyMaMode: hasMeta ? 'always' : 'off',
        widthMode,
        hasMeta,
      })!;
      expect([1, 2, 8, 12, 20].map(height)).toEqual(expected);
      const presets = TICKER_ITEMS_PRESETS.map(height);
      expect(new Set(presets).size).toBe(presets.length);
      for (let n = 2; n <= 20; n++) {
        expect(height(n)).toBeGreaterThanOrEqual(height(n - 1));
      }
    },
  );

  it('舒适模式有副行时切换迷你分时线零高度跳动', () => {
    for (const rows of [1, 2, 6, 8, 12, 20]) {
      const withoutChart = computeFixedStockListHeight({
        rows,
        showChart: false,
        nearbyMaMode: 'always',
        widthMode: 'comfort',
        hasMeta: true,
      });
      const withChart = computeFixedStockListHeight({
        rows,
        showChart: true,
        nearbyMaMode: 'always',
        widthMode: 'comfort',
        hasMeta: true,
      });
      expect(withChart).toBe(withoutChart);
    }
  });

  it('未传 hasMeta 时按 nearbyMaMode !== off 兼容推导', () => {
    expect(computeFixedStockListHeight({ rows: 8, showChart: false, nearbyMaMode: 'off' })).toBe(248);
    expect(computeFixedStockListHeight({ rows: 8, showChart: false, nearbyMaMode: 'nearby' })).toBe(368);
    expect(computeFixedStockListHeight({ rows: 8, showChart: true, nearbyMaMode: 'always' })).toBe(368);
  });

  it('收起指数时回收展开指数行与折叠条的高度差，总窗口高度不变', () => {
    const options = { rows: 8, showChart: false, nearbyMaMode: 'off', widthMode: 'comfort', hasMeta: false } as const;
    const expanded = computeFixedStockListHeight(options)!;
    const folded3 = computeFixedStockListHeight({ ...options, foldedIndices: 3 })!;
    const folded1 = computeFixedStockListHeight({ ...options, foldedIndices: 1 })!;
    expect(folded3 - expanded).toBe(3 * 29 - 22);
    expect(folded3 + 22).toBe(expanded + 3 * 29);
    expect(folded1 - expanded).toBe(1 * 29 - 22);
  });

  it.each([0, -2, NaN, Infinity])('非法或非正条数 %s 返回 null', (rows) => {
    expect(computeFixedStockListHeight({ rows, showChart: false, nearbyMaMode: 'off' })).toBeNull();
  });
});
