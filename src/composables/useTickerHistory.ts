import { nextTick, ref, useTemplateRef, watch, type Ref } from 'vue';
import type { PeriodType, StrategyTradeRecord } from '@/types';
import type DetailChartPane from '@/components/detail/DetailChartPane.vue';

export function useTickerHistory(period: Ref<PeriodType>) {
  const historyOpen = ref(false);
  const markers = ref(false);
  const dailyCount = ref<number>();
  const dailyChart = useTemplateRef<InstanceType<typeof DetailChartPane>>('dailyChart');

  watch([historyOpen, markers], ([open, enabled]) => {
    if (open || enabled) dailyCount.value = 750;
  });

  function resetHistory() {
    historyOpen.value = false;
    markers.value = false;
    dailyCount.value = undefined;
  }

  function setHistoryMarkers(enabled: boolean) {
    markers.value = enabled;
    if (enabled) period.value = 'daily';
  }

  async function jumpTrade(trade: StrategyTradeRecord) {
    setHistoryMarkers(true);
    await nextTick();
    await dailyChart.value?.scrollToDate(trade.entry_date, trade.exit_date);
  }

  async function viewMinute(date: string) {
    period.value = 'daily';
    await nextTick();
    await dailyChart.value?.selectDailyBar(date);
  }

  return { historyOpen, markers, dailyCount, resetHistory, setHistoryMarkers, jumpTrade, viewMinute };
}
