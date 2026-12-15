<script setup lang="ts">
import { computed } from 'vue';
import { formatAmount, formatTurnoverDelta } from '@/utils/format';
import type { MobileOverview } from './types';

const props = defineProps<{
  overview: MobileOverview;
}>();

const emit = defineEmits<{
  select: [];
}>();

const turnoverText = computed(() => formatAmount(props.overview.turnover));
const delta = computed(() => props.overview.turnover_delta ?? null);
const deltaText = computed(() => formatTurnoverDelta(delta.value));
const estimatedText = computed(() => {
  const est = props.overview.estimated_turnover;
  return est != null && est > 0 ? formatAmount(est, '') : '';
});
const hasSubMetrics = computed(() => Boolean((delta.value !== null && deltaText.value) || estimatedText.value));
const deltaClass = computed(() => {
  const d = delta.value;
  if (d == null || Math.abs(d) < 0.5e8) return 'flat';
  return d > 0 ? 'up' : 'down';
});

const totalCount = computed(() => {
  const sum = props.overview.up + props.overview.down + props.overview.flat;
  return sum > 0 ? sum : 0;
});

const upPct = computed(() =>
  totalCount.value > 0 ? `${((props.overview.up / totalCount.value) * 100).toFixed(1)}%` : '0%',
);
const flatPct = computed(() =>
  totalCount.value > 0 ? `${((props.overview.flat / totalCount.value) * 100).toFixed(1)}%` : '0%',
);
const downPct = computed(() =>
  totalCount.value > 0 ? `${((props.overview.down / totalCount.value) * 100).toFixed(1)}%` : '0%',
);
</script>

<template>
  <button
    type="button"
    class="overview-strip"
    aria-label="查看市场概览详情"
    @click="emit('select')"
  >
    <div class="ov-line">
      <span class="ov-turnover">
        <span class="ov-label">两市</span>
        <span class="ov-val tabular-nums">{{ turnoverText }}</span>
      </span>
      <span v-if="hasSubMetrics" class="ov-metrics">
        <span v-if="delta !== null && deltaText" class="ov-delta">
          <span class="ov-label">较昨</span>
          <span class="ov-delta-val tabular-nums" :class="deltaClass">{{ deltaText }}</span>
        </span>
        <span v-if="estimatedText" class="ov-est">
          <span class="ov-label">预计</span>
          <span class="ov-est-val tabular-nums">{{ estimatedText }}</span>
        </span>
      </span>
      <span v-else class="ov-breadth tabular-nums">
        <template v-if="totalCount > 0">
          <span class="up">涨 {{ overview.up }}</span>
          <span class="flat">平 {{ overview.flat }}</span>
          <span class="down">跌 {{ overview.down }}</span>
        </template>
        <span v-else class="flat">涨 --  平 --  跌 --</span>
      </span>
    </div>

    <div v-if="hasSubMetrics" class="ov-line ov-breadth-row tabular-nums">
      <template v-if="totalCount > 0">
        <span class="up">涨 {{ overview.up }}</span>
        <span class="flat">平 {{ overview.flat }}</span>
        <span class="down">跌 {{ overview.down }}</span>
      </template>
      <span v-else class="flat">涨 --  平 --  跌 --</span>
    </div>

    <div v-if="totalCount > 0" class="breadth-bar" aria-hidden="true">
      <span class="bar-up" :style="{ width: upPct }" />
      <span class="bar-flat" :style="{ width: flatPct }" />
      <span class="bar-down" :style="{ width: downPct }" />
    </div>
  </button>
</template>

<style scoped>
.overview-strip {
  width: 100%;
  text-align: left;
  padding: 8px 12px 7px;
  background: var(--color-surface-1);
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  display: flex;
  flex-direction: column;
  gap: 5px;
  cursor: pointer;
  color: inherit;
  transition: background-color var(--transition-fast);
}

.overview-strip:active {
  background: var(--color-surface-2);
}

.ov-line {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  white-space: nowrap;
}

.ov-metrics {
  display: inline-flex;
  align-items: baseline;
  gap: 10px;
  min-width: 0;
}

.ov-turnover,
.ov-delta,
.ov-est {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  min-width: 0;
}

.ov-label {
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.ov-val {
  font-size: 13px;
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}

.ov-delta-val,
.ov-est-val {
  font-size: 12px;
  font-weight: var(--font-weight-medium);
  font-family: var(--font-mono);
}

.ov-est-val {
  color: var(--color-text-secondary);
}

.ov-breadth,
.ov-breadth-row {
  display: inline-flex;
  align-items: baseline;
  gap: 10px;
  font-size: 11px;
  font-family: var(--font-mono);
  font-weight: var(--font-weight-medium);
}

.ov-breadth-row {
  justify-content: space-between;
  width: 100%;
}

.breadth-bar {
  display: flex;
  height: 2.5px;
  border-radius: 2px;
  overflow: hidden;
  background: var(--color-surface-2);
  gap: 1px;
}

.bar-up {
  background: var(--color-up);
  transition: width var(--transition-normal);
}

.bar-flat {
  background: var(--color-text-tertiary);
  transition: width var(--transition-normal);
}

.bar-down {
  background: var(--color-down);
  transition: width var(--transition-normal);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
