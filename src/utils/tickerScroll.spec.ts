import { describe, expect, it } from 'vitest';
import { TICKER_ITEMS_PRESETS } from './prefs';
import { computeFixedStockListHeight } from './tickerScroll';

describe('computeFixedStockListHeight', () => {
  it.each([
    // 图表、均线、1 档、2 档、10 条、20 条。
    [false, 'off',     54, 108, 180, 360],
    [true,  'off',     72, 110, 376, 756],
    [false, 'nearby',  54, 108, 316, 636],
    [true,  'nearby',  54, 108, 476, 956],
    [false, 'always',  54, 108, 433, 873],
    [true,  'always',  54, 113, 593, 1193],
  ] as const)('图表 %s、均线 %s：紧凑档位保留最小高度，自选仍按行计', (showChart, nearbyMaMode, one, two, ten, twenty) => {
    const height = (rows: number) => computeFixedStockListHeight({ rows, showChart, nearbyMaMode })!;
    expect([1, 2, 10, 20].map(height)).toEqual([one, two, ten, twenty]);
    const presets = TICKER_ITEMS_PRESETS.map(height);
    expect(new Set(presets).size).toBe(presets.length);
    for (let n = 2; n <= 20; n++) {
      expect(height(n)).toBeGreaterThanOrEqual(height(n - 1));
    }
  });

  it('收起 3 个指数时 8 行变 10 行，展开前后总高度一致', () => {
    const options = { rows: 8, showChart: false, nearbyMaMode: 'off' } as const;
    const expanded = computeFixedStockListHeight(options)!;
    const folded = computeFixedStockListHeight({ ...options, foldedIndices: 3 })!;
    expect(folded).toBe(10 * 18);
    expect(folded + 18).toBe(expanded + 3 * 18);
    expect(computeFixedStockListHeight({ ...options, foldedIndices: 1 })).toBe(expanded);
  });

  it('带图指数收起时计入每行间距', () => {
    const options = { rows: 8, showChart: true, nearbyMaMode: 'always' } as const;
    const expanded = computeFixedStockListHeight(options)!;
    const folded = computeFixedStockListHeight({ ...options, foldedIndices: 3 })!;
    expect(folded + 18).toBe(expanded + 3 * 34 + 2 * 4);
  });

  it.each([0, -2, NaN, Infinity])('非法或非正条数 %s 返回 null', (rows) => {
    expect(computeFixedStockListHeight({ rows, showChart: false, nearbyMaMode: 'off' })).toBeNull();
  });
});
