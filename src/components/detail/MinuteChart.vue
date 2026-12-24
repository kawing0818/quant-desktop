<script lang="ts">
import type { NearbyMaDisplayItem } from '@/composables/useMinuteChart';
import type { CostLineDisplay } from '@/utils/costLine';

export interface MinuteRefState {
  nearbyMaItems: NearbyMaDisplayItem[];
  costDisplay: CostLineDisplay | null;
}
</script>

<script setup lang="ts">
import { inject, ref, computed, onMounted, watch, nextTick } from 'vue';
import type { BenchmarkIntradayOverlay, KLineData, MinuteData, VolumeCompareData } from '@/types';
import { boardAxisKey, minuteX } from '@/composables/boardAxis';
import { useMinuteChart } from '@/composables/useMinuteChart';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { CircleAlert } from '@lucide/vue';
import MinuteRefChips from './MinuteRefChips.vue';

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
  /**
   * 历史只读模式：传入指定交易日的分钟 bar 列表（`null` 表示历史模式下暂无数据）。
   * 未传（`undefined`）时走正常实时分时逻辑。
   */
  historicalBars?: MinuteData[] | null;
  /** 历史模式下的日 K 线列表（用于还原该历史交易日当时的 MA5/10/20/30/60/120 最近均线） */
  historicalDailyBars?: KLineData[] | null;
  /** 持仓成本价（> 0 时展示分时持仓成本虚线与顶部盈亏提示） */
  positionCost?: number | null;
  /** 外层工具栏已内联展示分时参考线芯片时隐藏内部独立行，避免挤压图高或造成双图不齐 */
  hideRefBar?: boolean;
  /** 外层顶栏已常驻展示持仓成本与浮盈时，仅在成本超界时提示 ↑/↓，隐藏可视区间内重复成本芯片 */
  hideInRangeCost?: boolean;
  /** 叠加的大盘/板块分时涨跌幅对照曲线 */
  overlayBenchmarks?: BenchmarkIntradayOverlay[];
}>();

const emit = defineEmits<{
  refState: [state: MinuteRefState];
}>();

const chartRef = ref<HTMLElement | null>(null);

const boardLink = props.historicalBars === undefined ? inject(boardAxisKey, null) : null;
const guide = computed(() => {
  const axis = boardLink?.axis.value;
  const cursor = boardLink?.cursor.value;
  if (!axis || cursor?.source !== 'board' || !chartRef.value) return;
  const left = axis.main?.getBoundingClientRect().left ?? axis.left;
  return minuteX({ ...axis, left }, cursor.minute) - chartRef.value.getBoundingClientRect().left;
});

const isHistorical = computed(() => props.historicalBars !== undefined);

// 外层未传 volumeCompare 且非历史模式时才由内部自拉（传入 null 表示外层正在加载/暂无数据，仍走外层）
const fallbackCompare = !isHistorical.value && props.volumeCompare === undefined
  ? useVolumeCompare({
      code: computed(() => props.code),
      market: computed(() => props.market),
    }).data
  : null;

const resolvedCompare = computed<VolumeCompareData | null>(() => {
  if (props.volumeCompare !== undefined) return props.volumeCompare;
  return isHistorical.value ? null : (fallbackCompare?.value ?? null);
});

const {
  loading,
  error,
  nearbyMaDisplay,
  setHoveredNearbyMa,
  costDisplay,
  setHoveredPositionCost,
  initChart,
  loadData,
} = useMinuteChart({
  chartRef,
  boardLink: boardLink ?? undefined,
  code: computed(() => props.code),
  market: computed(() => props.market),
  name: computed(() => props.name ?? ''),
  prevClose: computed(() => props.prevClose),
  volumeCompare: resolvedCompare,
  historicalBars: computed(() => props.historicalBars),
  historicalDailyBars: computed(() => props.historicalDailyBars),
  positionCost: computed(() => props.positionCost ?? null),
  overlayBenchmarks: computed(() => props.overlayBenchmarks ?? []),
});

const nearbyMaItems = computed<NearbyMaDisplayItem[]>(() => {
  const list: NearbyMaDisplayItem[] = [];
  if (nearbyMaDisplay.value.upper) list.push(nearbyMaDisplay.value.upper);
  if (nearbyMaDisplay.value.lower) list.push(nearbyMaDisplay.value.lower);
  return list;
});

const hasVisibleRefChips = computed(() => {
  if (nearbyMaItems.value.length > 0) return true;
  const c = costDisplay.value;
  if (!c) return false;
  return props.hideInRangeCost ? !c.inRange : true;
});

watch(
  [nearbyMaItems, costDisplay],
  ([items, cost]) => {
    emit('refState', { nearbyMaItems: items, costDisplay: cost });
  },
  { immediate: true },
);

defineExpose({ setHoveredNearbyMa, setHoveredPositionCost });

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
    <div
      v-if="!hideRefBar && hasVisibleRefChips"
      class="nearby-ma-bar"
    >
      <MinuteRefChips
        :nearby-ma-items="nearbyMaItems"
        :cost-display="costDisplay"
        :hide-in-range-cost="hideInRangeCost"
        @hover-ma="setHoveredNearbyMa($event)"
        @hover-cost="setHoveredPositionCost($event)"
      />
    </div>

    <div class="minute-chart-stage" @pointerleave="boardLink?.clear('minute')" @pointercancel="boardLink?.clear('minute')">
      <div v-if="loading" class="chart-overlay">
        <span class="chart-status-text">加载分时图...</span>
      </div>
      <div v-else-if="error" class="chart-overlay chart-error-overlay" role="alert">
        <CircleAlert class="chart-error-icon" :size="14" aria-hidden="true" />
        <span class="chart-error-text">{{ error }}</span>
        <button class="chart-retry-btn" @click="loadData()" aria-label="重新加载分时图">重试</button>
      </div>
      <div ref="chartRef" class="chart-container"></div>
      <div v-if="guide !== undefined" class="board-guide" :style="{ left: guide + 'px' }" />
    </div>
  </div>
</template>

<style scoped>
@import '@/assets/chart.css';

.minute-chart {
  /* 高度由详情面板分配；120px 是极短视口（1366×768 @150%）的兜底，
     此时详情面板会被压到容器剩余高度，不能让图区把面板撑爆 */
  flex: 1;
  min-height: 120px;
  display: flex;
  flex-direction: column;
  position: relative;
}

.nearby-ma-bar {
  display: flex;
  align-items: center;
  padding: 1px 4px 3px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
}

.board-guide { position: absolute; inset-block: 0; border-left: 1px dashed var(--color-text-secondary); pointer-events: none; z-index: 1; }
.minute-chart-stage {
  flex: 1;
  min-height: 0;
  position: relative;
}
</style>
