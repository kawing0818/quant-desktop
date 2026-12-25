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

const { loading, error, hoveredDay, visibleBarCount, viewModified, getDailyBar, selectDailyBar, scrollToDate, scrollToLatest, resetView, zoomBy, initChart, loadData } = useChart({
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
  resetView,
  zoomBy,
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
    <button
      v-if="viewModified && !review && !loading && !error"
      type="button"
      class="kline-reset-btn tabular-nums"
      title="复位到最新 K 线视图"
      @click="resetView"
    >
      ↺ 复位 ({{ visibleBarCount }}根)
    </button>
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

.kline-reset-btn {
  position: absolute;
  right: 68px;
  top: 62px;
  z-index: 4;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 22px;
  padding: 0 8px;
  border-radius: 99px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  color: var(--color-accent);
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: var(--font-weight-medium);
  box-shadow: var(--shadow-sm);
  cursor: pointer;
  transition: background var(--transition-fast), border-color var(--transition-fast);
}

.kline-reset-btn:hover {
  background: var(--color-accent-dim);
  border-color: var(--color-accent);
}
</style>
