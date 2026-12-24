import { afterEach, expect, it, vi } from 'vitest';
import { effectScope, nextTick, reactive, ref } from 'vue';
import type { DailyBarItem } from '@/types';
import { useHistoricalMinute } from './useHistoricalMinute';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

const dates = ['2026-08-19', '2026-08-20', '2026-08-21', '2026-08-24', '2026-08-25', '2026-08-26'];
const days = ref<DailyBarItem[]>(dates.map((date, i) => ({
  date, open: 10, high: 20, low: 9, close: 11 + i, prevClose: 10 + i, volume: 100,
})));
let scope = effectScope();
afterEach(() => {
  scope.stop();
  scope = effectScope();
  invoke.mockReset();
});

it('历史分时只使用截至当日的日线和之前四个实际交易日', async () => {
  const date = ref<string>();
  const view = scope.run(() => useHistoricalMinute({ code: 'sh603991', market: 'CN' }, date, days))!;
  expect(invoke).not.toHaveBeenCalled();
  invoke.mockResolvedValueOnce({ date: dates[4], prev_close: 14.5 });
  date.value = dates[4];
  await nextTick();
  expect(invoke).toHaveBeenCalledWith('get_historical_intraday', {
    code: 'sh603991', market: 'CN', date: dates[4], prevCloseHint: 14,
    priorDates: dates.slice(0, 4).reverse(),
  });
  expect(view.dailyBars.value.map(day => day.date)).toEqual(dates.slice(0, 5));
  expect(view.prevClose.value).toBe(14.5);
  date.value = undefined;
  await nextTick();
  expect(view.data.value).toBeNull();
  expect(view.loading.value).toBe(false);
});

it('同日切股时忽略较慢的旧响应，重试后不显示其他日期的分时', async () => {
  const symbol = reactive({ code: 'sh603991', market: 'CN' });
  const date = ref(dates[4]);
  let resolveOld!: (value: unknown) => void;
  invoke.mockReturnValueOnce(new Promise(resolve => { resolveOld = resolve; }));
  const view = scope.run(() => useHistoricalMinute(symbol, date, days))!;
  invoke.mockResolvedValueOnce({ date: date.value, prev_close: 80 });
  symbol.code = 'sh603236';
  await nextTick();
  resolveOld({ date: date.value, prev_close: 10 });
  await nextTick();
  expect(view.prevClose.value).toBe(80);
  invoke.mockRejectedValueOnce(new Error('网络错误'));
  date.value = dates[3];
  await nextTick();
  expect(view.data.value).toBeNull();
  expect(view.error.value).toContain('网络错误');
  invoke.mockResolvedValueOnce({ date: dates[4] });
  view.retry();
  await nextTick();
  expect(view.error.value).toBe('');
  expect(view.data.value).toBeNull();
  expect(view.prevClose.value).toBe(13);
});
