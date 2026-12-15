<script setup lang="ts">
import { ref, computed, onMounted, watch, nextTick } from 'vue';
import type { KLineData, MinuteData, VolumeCompareData } from '@/types';
import { useMinuteChart, type NearbyMaDisplayItem } from '@/composables/useMinuteChart';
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
  /**
   * 历史只读模式：传入指定交易日的分钟 bar 列表（`null` 表示历史模式下暂无数据）。
   * 未传（`undefined`）时走正常实时分时逻辑。
   */
  historicalBars?: MinuteData[] | null;
  /** 历史模式下的日 K 线列表（用于还原该历史交易日当时的 MA5/10/20/30/60/120 最近均线） */
  historicalDailyBars?: KLineData[] | null;
  /** 持仓成本价（> 0 时展示分时持仓成本虚线与顶部盈亏提示） */
  positionCost?: number | null;
}>();

const chartRef = ref<HTMLElement | null>(null);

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
  code: computed(() => props.code),
  market: computed(() => props.market),
  name: computed(() => props.name ?? ''),
  prevClose: computed(() => props.prevClose),
  volumeCompare: resolvedCompare,
  historicalBars: computed(() => props.historicalBars),
  historicalDailyBars: computed(() => props.historicalDailyBars),
  positionCost: computed(() => props.positionCost ?? null),
});

const nearbyMaItems = computed<NearbyMaDisplayItem[]>(() => {
  const list: NearbyMaDisplayItem[] = [];
  if (nearbyMaDisplay.value.upper) list.push(nearbyMaDisplay.value.upper);
  if (nearbyMaDisplay.value.lower) list.push(nearbyMaDisplay.value.lower);
  return list;
});

function maChipTitle(ma: NearbyMaDisplayItem): string {
  const role = ma.side === 'upper' ? '上方最近均线' : '下方最近均线';
  if (!ma.inRange) {
    return `${role} ${ma.label}（${ma.priceText}），已超出当前分时纵轴可视范围`;
  }
  return `${role} ${ma.label}（${ma.priceText}），悬停可高亮图内参考线`;
}

function costChipTitle(): string {
  const c = costDisplay.value;
  if (!c) return '';
  if (!c.inRange) {
    const dir = c.direction === 'above' ? '高于当前分时纵轴上界' : '低于当前分时纵轴下界';
    return `持仓成本 ${c.priceText}${c.pnlText ? `（当前 ${c.pnlText}）` : ''}，${dir}`;
  }
  return `持仓成本 ${c.priceText}${c.pnlText ? `（当前 ${c.pnlText}）` : ''}，悬停可高亮图内成本线`;
}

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
      v-if="costDisplay !== null || nearbyMaItems.length > 0"
      class="nearby-ma-bar tabular-nums"
      role="group"
      aria-label="分时参考线"
    >
      <span
        v-if="costDisplay !== null"
        class="nearby-ma-chip cost-chip"
        :class="{ 'is-out-of-range': !costDisplay.inRange }"
        :title="costChipTitle()"
        @mouseenter="costDisplay.inRange && setHoveredPositionCost(true)"
        @mouseleave="setHoveredPositionCost(false)"
      >
        <span v-if="!costDisplay.inRange" class="ma-dir" aria-hidden="true">{{ costDisplay.direction === 'above' ? '↑' : '↓' }}</span>
        <span v-else class="ma-dash" aria-hidden="true" />
        <span class="ma-label">成本</span>
        <span class="ma-price">{{ costDisplay.priceText }}</span>
        <span
          v-if="costDisplay.pnlText"
          class="cost-pnl"
          :class="costDisplay.tone"
        >({{ costDisplay.pnlText }})</span>
      </span>
      <span
        v-for="ma in nearbyMaItems"
        :key="`${ma.side}-${ma.period}`"
        class="nearby-ma-chip"
        :class="[
          `ma-c-${Math.max(0, Math.min(5, ma.colorIndex))}`,
          { 'is-out-of-range': !ma.inRange },
        ]"
        :title="maChipTitle(ma)"
        @mouseenter="ma.inRange && setHoveredNearbyMa(ma.side)"
        @mouseleave="setHoveredNearbyMa(null)"
      >
        <span v-if="!ma.inRange" class="ma-dir" aria-hidden="true">{{ ma.side === 'upper' ? '↑' : '↓' }}</span>
        <span v-else class="ma-dash" aria-hidden="true" />
        <span class="ma-label">{{ ma.label }}</span>
        <span class="ma-price">{{ ma.priceText }}</span>
        <span v-if="ma.pctText" class="ma-pct">({{ ma.pctText }})</span>
      </span>
    </div>

    <div class="minute-chart-stage">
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
  flex-wrap: wrap;
  gap: 4px 10px;
  padding: 2px 4px 4px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
  font-family: var(--font-mono);
  font-size: 11px;
  line-height: 1.3;
  user-select: none;
}

.nearby-ma-chip {
  --ma-color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 1px 5px;
  border-radius: var(--radius-sm);
  border: 1px solid transparent;
  transition: background var(--transition-fast), border-color var(--transition-fast);
  white-space: nowrap;
}

.nearby-ma-chip:not(.is-out-of-range):hover {
  background: var(--color-surface-2);
}

.nearby-ma-chip.is-out-of-range {
  border-style: dashed;
  border-color: var(--color-border-1);
}

.nearby-ma-chip.ma-c-0 { --ma-color: var(--color-ma-5); }
.nearby-ma-chip.ma-c-1 { --ma-color: var(--color-ma-10); }
.nearby-ma-chip.ma-c-2 { --ma-color: var(--color-ma-20); }
.nearby-ma-chip.ma-c-3 { --ma-color: var(--color-ma-30); }
.nearby-ma-chip.ma-c-4 { --ma-color: var(--color-ma-60); }
.nearby-ma-chip.ma-c-5 { --ma-color: var(--color-ma-120); }

.cost-chip {
  --ma-color: var(--color-cost-line);
  background: color-mix(in srgb, var(--color-cost-line) 10%, transparent);
  border-color: color-mix(in srgb, var(--color-cost-line) 28%, transparent);
}

.cost-chip:not(.is-out-of-range):hover {
  background: color-mix(in srgb, var(--color-cost-line) 18%, transparent);
  border-color: color-mix(in srgb, var(--color-cost-line) 50%, transparent);
}

.cost-chip.is-out-of-range {
  border-style: dashed;
  border-color: color-mix(in srgb, var(--color-cost-line) 55%, transparent);
}

.cost-pnl {
  font-weight: var(--font-weight-semibold);
}
.cost-pnl.up { color: var(--color-up); }
.cost-pnl.down { color: var(--color-down); }
.cost-pnl.flat { color: var(--color-text-secondary); }

.ma-dash {
  width: 11px;
  height: 0;
  border-top: 1.5px dashed var(--ma-color);
  flex-shrink: 0;
}

.ma-dir {
  color: var(--ma-color);
  font-weight: var(--font-weight-semibold);
  line-height: 1;
}

.ma-label {
  color: var(--ma-color);
  font-weight: var(--font-weight-semibold);
}

.ma-price {
  color: var(--color-text-primary);
}

.ma-pct {
  color: var(--color-text-secondary);
}

.minute-chart-stage {
  flex: 1;
  min-height: 0;
  position: relative;
}
</style>
