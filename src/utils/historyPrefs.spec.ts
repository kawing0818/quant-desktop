import { expect, it } from 'vitest';
import { loadHistoryPrefs, saveHistoryPrefs } from './historyPrefs';

it('isolates scopes, merges patches and respects explicit opt-out', () => {
  const map = new Map<string, string>();
  const store = { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => map.set(k, v) };
  saveHistoryPrefs('desktop', { showSignals: true, lastPeriod: 'weekly' }, store);
  saveHistoryPrefs('desktop', { showSignals: false }, store);
  expect(loadHistoryPrefs('desktop', store)).toEqual({ showSignals: false, lastPeriod: 'weekly' });
  expect(loadHistoryPrefs('mobile', store).lastPeriod).toBeUndefined();
});

it('ignores corrupt values and blocked storage', () => {
  const store = { getItem: () => '{', setItem: () => { throw Error(); } };
  expect(loadHistoryPrefs('popover', store).showSignals).toBe(false);
  saveHistoryPrefs('popover', { showSignals: true }, store);
});
