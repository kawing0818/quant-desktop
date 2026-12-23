import { nextTick, ref, shallowRef, useTemplateRef, watch, type Ref } from 'vue';
import type { HistoricalMinuteTradeContext, PeriodType, StrategyTradeRecord } from '@/types';
import type DetailChartPane from '@/components/detail/DetailChartPane.vue';
import { applyHistoryToggle, loadHistoryPrefs, saveHistoryPrefs, type HistoryScope } from '@/utils/historyPrefs';

export function useTickerHistory(period: Ref<PeriodType>, {
  scope = 'desktop', persistOpen = true, persistPeriod = false,
}: { scope?: HistoryScope; persistOpen?: boolean; persistPeriod?: boolean } = {}) {
  const prefs = loadHistoryPrefs(scope);
  const historyOpen = ref(persistOpen && prefs.historyOpen);
  const markers = ref(prefs.showSignals);
  const signalsTouched = ref(prefs.signalsTouched);
  const pendingTradeContext = shallowRef<HistoricalMinuteTradeContext | null>(null);
  const dailyChart = useTemplateRef<InstanceType<typeof DetailChartPane>>('dailyChart');
  const dailyCount = ref<number>();
  if (persistPeriod) {
    if (prefs.lastPeriod) period.value = prefs.lastPeriod;
    watch(period, lastPeriod => saveHistoryPrefs(scope, { lastPeriod }));
  }

  watch([historyOpen, markers], ([open, enabled]) => {
    if (open || enabled) dailyCount.value = 750;
  }, { immediate: true, flush: 'sync' });

  function setHistoryOpen(open: boolean) {
    const next = applyHistoryToggle({
      historyOpen: historyOpen.value, signalsTouched: signalsTouched.value, showSignals: markers.value,
    }, open);
    historyOpen.value = open;
    markers.value = next.showSignals;
    if (open && !signalsTouched.value) period.value = 'daily';
    saveHistoryPrefs(scope, { showSignals: next.showSignals, ...(persistOpen && { historyOpen: open }) });
  }

  function onSymbolChange() {
    pendingTradeContext.value = null;
    if (!historyOpen.value && !markers.value) dailyCount.value = undefined;
  }

  function resetHistory() {
    setHistoryOpen(false);
    onSymbolChange();
  }

  function setHistoryMarkers(enabled: boolean) {
    signalsTouched.value = true;
    markers.value = enabled;
    if (enabled) period.value = 'daily';
    saveHistoryPrefs(scope, { showSignals: enabled, signalsTouched: true });
  }

  async function jumpTrade(trade: StrategyTradeRecord) {
    setHistoryMarkers(true);
    await nextTick();
    await dailyChart.value?.scrollToDate(trade.entry_date, trade.exit_date);
  }

  async function viewMinute(date: string, ctx?: HistoricalMinuteTradeContext) {
    pendingTradeContext.value = ctx ?? null;
    period.value = 'daily';
    await nextTick();
    if (!await dailyChart.value?.selectDailyBar(date)) pendingTradeContext.value = null;
  }

  return { historyOpen, markers, dailyCount, resetHistory, setHistoryMarkers, jumpTrade, viewMinute,
    pendingTradeContext, onSymbolChange, setHistoryOpen, toggleHistory: () => setHistoryOpen(!historyOpen.value) };
}
