import { describe, expect, it } from 'vitest';
import {
  applyFrozenOrder,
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
      volumeRatio: partial.volumeRatio ?? null,
      ma: partial.ma ?? null,
    },
  };
}

describe('parseTickerSortMode', () => {
  it('recognizes all valid modes and falls back to default for invalid inputs', () => {
    for (const mode of TICKER_SORT_MODES) {
      expect(parseTickerSortMode(mode)).toBe(mode);
      expect(TICKER_SORT_LABELS[mode].menu.length).toBeGreaterThan(0);
    }
    expect(parseTickerSortMode(undefined)).toBe('default');
    expect(parseTickerSortMode(null)).toBe('default');
    expect(parseTickerSortMode('')).toBe('default');
    expect(parseTickerSortMode('bogus')).toBe('default');
    expect(parseTickerSortMode('CHANGE_DESC')).toBe('default');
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
    expect(isTickerSortAvailable('ma', bothOff)).toBe(false);

    expect(effectiveTickerSortMode('ma', bothOff)).toBe('default');
    expect(effectiveTickerSortMode('volume_desc', bothOff)).toBe('default');
    expect(effectiveTickerSortMode('volume_asc', bothOff)).toBe('default');
    expect(effectiveTickerSortMode('change_desc', bothOff)).toBe('change_desc');

    const maOnly = { ma: true, volume: false };
    expect(effectiveTickerSortMode('ma', maOnly)).toBe('ma');
    expect(effectiveTickerSortMode('volume_desc', maOnly)).toBe('default');

    const volOnly = { ma: false, volume: true };
    expect(effectiveTickerSortMode('volume_desc', volOnly)).toBe('volume_desc');
    expect(effectiveTickerSortMode('volume_asc', volOnly)).toBe('volume_asc');
    expect(effectiveTickerSortMode('ma', volOnly)).toBe('default');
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

  it('sorts ma mode with level 2 before level 1, smaller absDistancePct first, nulls last, ties stable', () => {
    const items = [
      row('none1', { ma: null }),
      row('l1_close', { ma: { level: 1, absDistancePct: 0.2 } }),
      row('l2_far', { ma: { level: 2, absDistancePct: 0.9 } }),
      row('l1_tie1', { ma: { level: 1, absDistancePct: 1.5 } }),
      row('l2_near', { ma: { level: 2, absDistancePct: 0.1 } }),
      row('l1_tie2', { ma: { level: 1, absDistancePct: 1.5 } }),
      row('l2_tie1', { ma: { level: 2, absDistancePct: 0.1 } }),
      row('none2', { ma: null }),
    ];

    const sorted = sortTickerItems(items, 'ma', (r) => r.metrics);
    expect(sorted.map((r) => r.key)).toEqual([
      'l2_near',
      'l2_tie1',
      'l2_far',
      'l1_close',
      'l1_tie1',
      'l1_tie2',
      'none1',
      'none2',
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
