import { expect, it } from 'vitest';
import { applyHistoryToggle, loadHistoryPrefs, saveHistoryPrefs } from './historyPrefs';

it('isolates scopes, merges patches and respects explicit opt-out', () => {
  const map = new Map<string, string>();
  const store = { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => map.set(k, v) };
  const first = applyHistoryToggle(loadHistoryPrefs('desktop', store), true);
  expect(first.showSignals).toBe(true);
  saveHistoryPrefs('desktop', { ...first, lastPeriod: 'weekly' }, store);
  saveHistoryPrefs('desktop', { signalsTouched: true, showSignals: false }, store);
  expect(applyHistoryToggle(loadHistoryPrefs('desktop', store), true)).toMatchObject({
    showSignals: false, historyOpen: true, lastPeriod: 'weekly',
  });
  expect(loadHistoryPrefs('mobile', store).historyOpen).toBe(false);
  expect(applyHistoryToggle(first, false).showSignals).toBe(true);
});

it('ignores corrupt values and blocked storage', () => {
  const store = { getItem: () => '{', setItem: () => { throw Error(); } };
  expect(loadHistoryPrefs('popover', store).showSignals).toBe(false);
  saveHistoryPrefs('popover', { historyOpen: true }, store);
});
