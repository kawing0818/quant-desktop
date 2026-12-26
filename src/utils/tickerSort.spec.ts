import { describe, expect, it } from 'vitest';
import {
  applyFrozenOrder,
  cycleTickerFieldSort,
  effectiveTickerSortMode,
  isTickerSortAvailable,
  parseTickerSortMode,
  sortTickerItems,
  TICKER_SORT_LABELS,
  TICKER_SORT_MODES,
  type TickerSortMetrics,
} from './tickerSort';

interface TestRow {
  key: string;
  metrics: TickerSortMetrics;
}

function row(key: string, partial: Partial<TickerSortMetrics> = {}): TestRow {
  return {
    key,
    metrics: {
      changePct: partial.changePct ?? null,
      price: partial.price ?? null,
      volumeRatio: partial.volumeRatio ?? null,
      maPeriod: partial.maPeriod ?? null,
      positionPnlPct: partial.positionPnlPct ?? null,
    },
  };
}

describe('parseTickerSortMode', () => {
  it('recognizes all valid modes and falls back to default for invalid inputs', () => {
    for (const mode of TICKER_SORT_MODES) {
      expect(parseTickerSortMode(mode)).toBe(mode);
      expect(TICKER_SORT_LABELS[mode].menu.length).toBeGreaterThan(0);
      expect(typeof TICKER_SORT_LABELS[mode].compact).toBe('string');
      if (mode !== 'default') {
        expect(TICKER_SORT_LABELS[mode].compact.length).toBeGreaterThan(0);
      }
    }
    expect(TICKER_SORT_LABELS.volume_desc.compact).toBe('量↓');
    expect(TICKER_SORT_LABELS.volume_asc.compact).toBe('量↑');
    expect(TICKER_SORT_LABELS.volume_desc.short).toBe('放量');
    expect(TICKER_SORT_LABELS.volume_asc.short).toBe('缩量');
    expect(TICKER_SORT_LABELS.default.compact).toBe('');
    expect(parseTickerSortMode(undefined)).toBe('default');
    expect(parseTickerSortMode(null)).toBe('default');
    expect(parseTickerSortMode('')).toBe('default');
    expect(parseTickerSortMode('bogus')).toBe('default');
    expect(parseTickerSortMode('CHANGE_DESC')).toBe('default');
    expect(parseTickerSortMode('ma')).toBe('ma_desc');
  });
});

describe('isTickerSortAvailable / effectiveTickerSortMode', () => {
  it('gates ma and volume modes on availability and falls back to default', () => {
    const bothOff = { ma: false, volume: false };
    expect(isTickerSortAvailable('default', bothOff)).toBe(true);
    expect(isTickerSortAvailable('change_desc', bothOff)).toBe(true);
    expect(isTickerSortAvailable('change_asc', bothOff)).toBe(true);
    expect(isTickerSortAvailable('volume_desc', bothOff)).toBe(false);
    expect(isTickerSortAvailable('volume_asc', bothOff)).toBe(false);
    expect(isTickerSortAvailable('ma_desc', bothOff)).toBe(false);
    expect(isTickerSortAvailable('ma_asc', bothOff)).toBe(false);

    expect(effectiveTickerSortMode('ma_desc', bothOff)).toBe('default');
    expect(effectiveTickerSortMode('ma_asc', bothOff)).toBe('default');
    expect(effectiveTickerSortMode('volume_desc', bothOff)).toBe('default');
    expect(effectiveTickerSortMode('volume_asc', bothOff)).toBe('default');
    expect(effectiveTickerSortMode('change_desc', bothOff)).toBe('change_desc');

    const maOnly = { ma: true, volume: false };
    expect(effectiveTickerSortMode('ma_desc', maOnly)).toBe('ma_desc');
    expect(effectiveTickerSortMode('ma_asc', maOnly)).toBe('ma_asc');
    expect(effectiveTickerSortMode('volume_desc', maOnly)).toBe('default');

    const volOnly = { ma: false, volume: true };
    expect(effectiveTickerSortMode('volume_desc', volOnly)).toBe('volume_desc');
    expect(effectiveTickerSortMode('volume_asc', volOnly)).toBe('volume_asc');
    expect(effectiveTickerSortMode('ma_desc', volOnly)).toBe('default');
    expect(effectiveTickerSortMode('ma_asc', volOnly)).toBe('default');

    expect(isTickerSortAvailable('price_desc', bothOff)).toBe(true);
    expect(isTickerSortAvailable('price_asc', bothOff)).toBe(true);
    expect(isTickerSortAvailable('position_desc', { ma: false, volume: false, position: false })).toBe(false);
    expect(isTickerSortAvailable('position_asc', { ma: false, volume: false, position: false })).toBe(false);
    expect(effectiveTickerSortMode('position_desc', { ma: false, volume: false, position: false })).toBe('default');
    expect(effectiveTickerSortMode('position_desc', { ma: false, volume: false, position: true })).toBe('position_desc');
  });
});

describe('cycleTickerFieldSort', () => {
  it('cycles desc -> asc -> default for change, price, and volume', () => {
    expect(cycleTickerFieldSort('default', 'change')).toBe('change_desc');
    expect(cycleTickerFieldSort('change_desc', 'change')).toBe('change_asc');
    expect(cycleTickerFieldSort('change_asc', 'change')).toBe('default');
    expect(cycleTickerFieldSort('price_desc', 'change')).toBe('change_desc');

    expect(cycleTickerFieldSort('default', 'price')).toBe('price_desc');
    expect(cycleTickerFieldSort('price_desc', 'price')).toBe('price_asc');
    expect(cycleTickerFieldSort('price_asc', 'price')).toBe('default');

    expect(cycleTickerFieldSort('default', 'volume')).toBe('volume_desc');
    expect(cycleTickerFieldSort('volume_desc', 'volume')).toBe('volume_asc');
    expect(cycleTickerFieldSort('volume_asc', 'volume')).toBe('default');
  });
});

describe('sortTickerItems', () => {
  it('preserves original order in default mode without mutating input', () => {
    const items = [
      row('a', { changePct: -2 }),
      row('b', { changePct: 5 }),
      row('c', { changePct: 1 }),
    ];
    const sorted = sortTickerItems(items, 'default', (r) => r.metrics);
    expect(sorted.map((r) => r.key)).toEqual(['a', 'b', 'c']);
    expect(sorted).not.toBe(items);
  });

  it('sorts change_desc and change_asc with nulls always last and ties stable', () => {
    const items = [
      row('n1', { changePct: null }),
      row('a', { changePct: 2.5 }),
      row('b', { changePct: -3.1 }),
      row('c', { changePct: 2.5 }),
      row('nan', { changePct: Number.NaN }),
      row('d', { changePct: 0 }),
      row('n2', { changePct: null }),
    ];

    const desc = sortTickerItems(items, 'change_desc', (r) => r.metrics);
    expect(desc.map((r) => r.key)).toEqual(['a', 'c', 'd', 'b', 'n1', 'nan', 'n2']);

    const asc = sortTickerItems(items, 'change_asc', (r) => r.metrics);
    expect(asc.map((r) => r.key)).toEqual(['b', 'd', 'a', 'c', 'n1', 'nan', 'n2']);
  });

  it('sorts volume_desc and volume_asc with nulls always last and ties stable', () => {
    const items = [
      row('n1', { volumeRatio: null }),
      row('v1', { volumeRatio: 1.5 }),
      row('v2', { volumeRatio: 0.6 }),
      row('v3', { volumeRatio: 1.5 }),
      row('v4', { volumeRatio: 3.2 }),
      row('n2', { volumeRatio: null }),
    ];

    const desc = sortTickerItems(items, 'volume_desc', (r) => r.metrics);
    expect(desc.map((r) => r.key)).toEqual(['v4', 'v1', 'v3', 'v2', 'n1', 'n2']);

    const asc = sortTickerItems(items, 'volume_asc', (r) => r.metrics);
    expect(asc.map((r) => r.key)).toEqual(['v2', 'v1', 'v3', 'v4', 'n1', 'n2']);
  });

  it('sorts alerting MA period high-to-low and low-to-high, nulls last, ties stable', () => {
    const items = [
      row('none1', { maPeriod: null }),
      row('ma20a', { maPeriod: 20 }),
      row('ma120', { maPeriod: 120 }),
      row('ma5', { maPeriod: 5 }),
      row('ma20b', { maPeriod: 20 }),
      row('nan', { maPeriod: Number.NaN }),
      row('ma60', { maPeriod: 60 }),
      row('none2', { maPeriod: null }),
    ];

    const desc = sortTickerItems(items, 'ma_desc', (r) => r.metrics);
    expect(desc.map((r) => r.key)).toEqual([
      'ma120',
      'ma60',
      'ma20a',
      'ma20b',
      'ma5',
      'none1',
      'nan',
      'none2',
    ]);

    const asc = sortTickerItems(items, 'ma_asc', (r) => r.metrics);
    expect(asc.map((r) => r.key)).toEqual([
      'ma5',
      'ma20a',
      'ma20b',
      'ma60',
      'ma120',
      'none1',
      'nan',
      'none2',
    ]);
  });

  it('sorts price_desc / price_asc and position_desc / position_asc with nulls last', () => {
    const items = [
      row('n1', { price: null, positionPnlPct: null }),
      row('a', { price: 12.5, positionPnlPct: 4.2 }),
      row('b', { price: 108.0, positionPnlPct: -2.1 }),
      row('c', { price: 12.5, positionPnlPct: 4.2 }),
    ];

    expect(sortTickerItems(items, 'price_desc', (r) => r.metrics).map((r) => r.key)).toEqual([
      'b',
      'a',
      'c',
      'n1',
    ]);
    expect(sortTickerItems(items, 'price_asc', (r) => r.metrics).map((r) => r.key)).toEqual([
      'a',
      'c',
      'b',
      'n1',
    ]);
    expect(sortTickerItems(items, 'position_desc', (r) => r.metrics).map((r) => r.key)).toEqual([
      'a',
      'c',
      'b',
      'n1',
    ]);
    expect(sortTickerItems(items, 'position_asc', (r) => r.metrics).map((r) => r.key)).toEqual([
      'b',
      'a',
      'c',
      'n1',
    ]);
  });
});

describe('applyFrozenOrder', () => {
  it('keeps frozen key order, drops missing keys, and appends new keys in their sorted order', () => {
    const sorted = [row('c'), row('new1'), row('a'), row('new2')];
    const frozenKeys = ['a', 'removed', 'c', 'a'];

    const frozen = applyFrozenOrder(sorted, frozenKeys);
    expect(frozen.map((r) => r.key)).toEqual(['a', 'c', 'new1', 'new2']);
  });

  it('handles empty inputs gracefully', () => {
    expect(applyFrozenOrder([], ['a', 'b'])).toEqual([]);
    expect(applyFrozenOrder([row('b'), row('a')], []).map((r) => r.key)).toEqual(['b', 'a']);
  });
});
