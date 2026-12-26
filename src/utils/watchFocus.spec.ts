import { describe, expect, it } from 'vitest';
import { selectWatchFocusItems, watchFocusPriorityScore } from './watchFocus';

interface MockStock {
  key: string;
  hasAlert?: boolean;
  hasV14Tranche?: boolean;
  hasPosition?: boolean;
}

describe('watchFocusPriorityScore', () => {
  it('orders alert > v14 tranche > position > none', () => {
    expect(watchFocusPriorityScore({ hasAlert: true, hasV14Tranche: false, hasPosition: false })).toBe(1000);
    expect(watchFocusPriorityScore({ hasAlert: false, hasV14Tranche: true, hasPosition: true })).toBe(500);
    expect(watchFocusPriorityScore({ hasAlert: false, hasV14Tranche: false, hasPosition: true })).toBe(100);
    expect(watchFocusPriorityScore({ hasAlert: false, hasV14Tranche: false, hasPosition: false })).toBe(0);
  });
});

describe('selectWatchFocusItems', () => {
  it('deduplicates, filters non-focus stocks, and stably sorts by priority', () => {
    const items: MockStock[] = [
      { key: 'CN:000001' },
      { key: 'CN:000002', hasPosition: true },
      { key: 'CN:000003', hasV14Tranche: true },
      { key: 'CN:000004', hasPosition: true },
      { key: 'CN:000002', hasAlert: true }, // duplicate key ignored (first occurrence kept)
      { key: 'CN:000005', hasAlert: true, hasPosition: true },
      { key: 'CN:000006', hasV14Tranche: true, hasPosition: true },
    ];

    const result = selectWatchFocusItems(
      items,
      (it) => it.key,
      (it) => ({
        hasAlert: Boolean(it.hasAlert),
        hasV14Tranche: Boolean(it.hasV14Tranche),
        hasPosition: Boolean(it.hasPosition),
      }),
    );

    expect(result.map((it) => it.key)).toEqual([
      'CN:000005',
      'CN:000003',
      'CN:000006',
      'CN:000002',
      'CN:000004',
    ]);
  });

  it('returns empty array when no items have focus signals', () => {
    const result = selectWatchFocusItems(
      [{ key: 'CN:000001' }, { key: 'CN:000002' }],
      (it) => it.key,
      () => ({ hasAlert: false, hasV14Tranche: false, hasPosition: false }),
    );
    expect(result).toEqual([]);
  });
});
