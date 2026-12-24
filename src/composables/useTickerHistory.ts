import { ref, shallowRef, watch, type Ref } from 'vue';
import type { DailyBarSelection, PeriodType } from '@/types';
import { loadHistoryPrefs, saveHistoryPrefs, type HistoryScope } from '@/utils/historyPrefs';

// 行情图本身的买卖点和历史分时，与桌面回测工作区相互独立。
export function useTickerHistory(period: Ref<PeriodType>, {
  scope, persistPeriod = false,
}: { scope: HistoryScope; persistPeriod?: boolean }) {
  const prefs = loadHistoryPrefs(scope);
  const markers = ref(prefs.showSignals);
  const historicalSelection = shallowRef<DailyBarSelection | null>(null);
  const dailyCount = ref(markers.value ? 750 : undefined);
  if (persistPeriod) {
    if (prefs.lastPeriod) period.value = prefs.lastPeriod;
    watch(period, lastPeriod => saveHistoryPrefs(scope, { lastPeriod }));
  }

  function onSymbolChange() {
    closeMinute();
    if (!markers.value) dailyCount.value = undefined;
  }

  function setHistoryMarkers(enabled: boolean) {
    markers.value = enabled;
    if (enabled) {
      dailyCount.value = 750;
      period.value = 'daily';
    }
    saveHistoryPrefs(scope, { showSignals: enabled });
  }

  function openMinute(day: DailyBarSelection) {
    historicalSelection.value = day;
  }

  function closeMinute() {
    historicalSelection.value = null;
  }

  return { markers, dailyCount, setHistoryMarkers, onSymbolChange, historicalSelection, openMinute, closeMinute };
}
