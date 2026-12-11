<script setup lang="ts">
import { ref, computed, onMounted, watch, nextTick } from 'vue';
import type { VolumeCompareData } from '@/types';
import { useMinuteChart } from '@/composables/useMinuteChart';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { CircleAlert } from '@lucide/vue';

const props = defineProps<{
  code: string;
  market: string;
  name?: string;
  /** 兜底昨收（`price - change`）：正常从分时数据里算，只在窗口里没有上一交易日时用到 */
  prevClose?: number;
  /**
   * 外层详情页共享的今昨成交比数据。
   * 未传入（`undefined`）时组件内部兜底自拉一份，传入时直接复用避免重复 IPC。
   */
  volumeCompare?: VolumeCompareData | null;
}>();

const chartRef = ref<HTMLElement | null>(null);

// 外层未传 volumeCompare 时才由内部自拉（传入 null 表示外层正在加载/暂无数据，仍走外层）
const fallbackCompare = props.volumeCompare === undefined
  ? useVolumeCompare({
      code: computed(() => props.code),
      market: computed(() => props.market),
    }).data
  : null;

const resolvedCompare = computed<VolumeCompareData | null>(() =>
  props.volumeCompare !== undefined ? props.volumeCompare : (fallbackCompare?.value ?? null),
);

const { loading, error, initChart, loadData } = useMinuteChart({
  chartRef,
  code: computed(() => props.code),
  market: computed(() => props.market),
  name: computed(() => props.name ?? ''),
  prevClose: computed(() => props.prevClose),
  volumeCompare: resolvedCompare,
});

onMounted(async () => {
  await nextTick();
  initChart();
  await loadData();
});

// Reload when code/market changes
watch(() => [props.code, props.market], async () => {
  await nextTick();
  initChart();
  await loadData();
});
</script>

<template>
  <div class="minute-chart">
    <div v-if="loading" class="chart-overlay">
      <span class="chart-status-text">加载分时图...</span>
    </div>
    <div v-else-if="error" class="chart-overlay chart-error-overlay" role="alert">
      <CircleAlert class="chart-error-icon" :size="14" aria-hidden="true" />
      <span class="chart-error-text">{{ error }}</span>
      <button class="chart-retry-btn" @click="loadData()" aria-label="重新加载分时图">重试</button>
    </div>
    <div ref="chartRef" class="chart-container"></div>
  </div>
</template>

<style scoped>
@import '@/assets/chart.css';

.minute-chart {
  /* 高度由详情面板分配；120px 是极短视口（1366×768 @150%）的兜底，
     此时详情面板会被压到容器剩余高度，不能让图区把面板撑爆 */
  flex: 1;
  min-height: 120px;
  position: relative;
}
</style>
