<script setup lang="ts">
import { ref, computed, onMounted, watch, nextTick } from 'vue';
import { useChart, type DailyBarItem, type DailyBarSelection, type LiveKlineQuote } from '@/composables/useChart';
import type { LiveSignal, PeriodType, StrategyTradeRecord, SubIndicatorType, MainOverlayType } from '@/types';
import { CircleAlert } from '@lucide/vue';

const props = defineProps<{
  code: string;
  market: string;
  name?: string;
  period: PeriodType;
  subIndicator: SubIndicatorType;
  mainOverlay: MainOverlayType;
  liveQuote?: LiveKlineQuote | null;
  strategyTrades?: StrategyTradeRecord[];
  liveSignal?: LiveSignal | null;
  positionCost?: number | null;
  showSignals?: boolean;
  dailyCount?: number;
  review?: boolean;
}>();

const emit = defineEmits<{
  ready: [];
  selectDay: [selection: DailyBarSelection];
  hoverDay: [day: DailyBarItem | null];
}>();

const chartRef = ref<HTMLElement | null>(null);

const { loading, error, hoveredDay, getDailyBar, selectDailyBar, scrollToDate, scrollToLatest, initChart, loadData } = useChart({
  chartRef,
  review: props.review,
  code: computed(() => props.code),
  market: computed(() => props.market),
  name: computed(() => props.name ?? ''),
  subIndicator: computed(() => props.subIndicator),
  mainOverlay: computed(() => props.mainOverlay),
  liveQuote: computed(() => props.liveQuote ?? null),
  strategyTrades: computed(() => props.strategyTrades ?? []),
  liveSignal: computed(() => props.liveSignal ?? null),
  positionCost: computed(() => props.positionCost ?? null),
  showSignals: computed(() => Boolean(props.showSignals)),
  dailyCount: computed(() => props.dailyCount),
  onDataLoaded: () => emit('ready'),
  onSelectDailyBar: (sel) => {
    if (props.period === 'daily') {
      emit('selectDay', sel);
    }
  },
});

watch(hoveredDay, (day) => {
  emit('hoverDay', props.period === 'daily' ? day : null);
}, { immediate: true });

let readyPromise: Promise<void> = Promise.resolve();

function scheduleInitAndLoad() {
  readyPromise = (async () => {
    await nextTick();
    initChart(props.period);
    await loadData(props.period);
  })();
}

async function selectDailyBarReady(date?: string): Promise<boolean> {
  await readyPromise;
  return selectDailyBar(date);
}

async function scrollToDateReady(date: string, endDate?: string): Promise<boolean> {
  await readyPromise;
  return scrollToDate(date, endDate);
}

defineExpose({
  async getDailyBar(date: string) {
    await readyPromise;
    return getDailyBar(date);
  },
  selectDailyBar: selectDailyBarReady,
  scrollToDate: scrollToDateReady,
  scrollToLatest,
});

onMounted(() => {
  scheduleInitAndLoad();
});

watch(() => [props.code, props.market, props.period], () => {
  scheduleInitAndLoad();
});
</script>

<template>
  <div class="kline-chart">
    <div v-if="loading" class="chart-overlay">
      <span class="chart-status-text">加载K线数据...</span>
    </div>
    <div v-else-if="error" class="chart-overlay chart-error-overlay" role="alert">
      <CircleAlert class="chart-error-icon" :size="14" aria-hidden="true" />
      <span class="chart-error-text">{{ error }}</span>
      <button class="chart-retry-btn" @click="loadData(period)" aria-label="重新加载K线数据">重试</button>
    </div>
    <div ref="chartRef" class="chart-container"></div>
  </div>
</template>

<style scoped>
@import '@/assets/chart.css';

.kline-chart {
  /* 高度由详情面板分配；120px 兜底极短视口，主图与副图各自保底 30px+ */
  flex: 1;
  min-height: 120px;
  position: relative;
}
</style>
