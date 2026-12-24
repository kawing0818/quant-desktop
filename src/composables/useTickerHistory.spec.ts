// @vitest-environment happy-dom
import { effectScope, ref } from 'vue';
import { expect, it } from 'vitest';
import type { PeriodType } from '@/types';
import { useTickerHistory } from './useTickerHistory';

it.each(['desktop', 'mobile', 'popover'] as const)('%s 忽略旧的回测面板状态，并保留行情图的买卖点偏好', scope => {
  const period = ref<PeriodType>('weekly');
  const effects = effectScope();
  localStorage.setItem('quant.history.' + scope, JSON.stringify({ historyOpen: true }));
  try {
    const view = effects.run(() => useTickerHistory(period, { scope }))!;
    expect(view.dailyCount.value).toBeUndefined();
    expect(period.value).toBe('weekly');
    view.setHistoryMarkers(true);
    expect(period.value).toBe('daily');
    expect(view.dailyCount.value).toBe(750);
    expect(effects.run(() => useTickerHistory(period, { scope }))!.markers.value).toBe(true);
    view.setHistoryMarkers(false);
    view.onSymbolChange();
    expect(view.dailyCount.value).toBeUndefined();
  } finally {
    effects.stop();
    localStorage.removeItem('quant.history.' + scope);
  }
});
