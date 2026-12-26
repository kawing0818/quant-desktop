<script setup lang="ts">
// 悬停浮窗市场概览摘要头：纯 props，零 Pinia / naive-ui / Tauri 依赖。
import { computed } from 'vue';
import type { MarketSummaryLike } from '@/types';
import { formatMarketSummaryMetrics } from '@/utils/format';

const props = withDefaults(
  defineProps<{
    summary: MarketSummaryLike | null;
    estimatedLabel?: string;
    showBreadthFallback?: boolean;
  }>(),
  {
    estimatedLabel: '预计成交额',
    showBreadthFallback: false,
  },
);

const metrics = computed(() => formatMarketSummaryMetrics(props.summary));
const hasDelta = computed(() => metrics.value.delta !== null && Boolean(metrics.value.deltaText));
</script>

<template>
  <span class="overview-summary">
    <span class="summary-turnover tabular-nums">
      <span class="summary-group">
        <span class="summary-label">两市</span>
        <span class="turnover-value">{{ metrics.turnoverText }}</span>
      </span>
      <span v-if="hasDelta" class="summary-group summary-delta">
        <span class="delta-value" :class="metrics.deltaClass">{{ metrics.deltaText }}</span>
      </span>
      <span
        v-if="metrics.estimatedText"
        class="summary-group summary-estimated"
        title="按近 4 个交易日同分钟累计成交占比推算的全天预计成交额"
      >
        <span class="summary-label">{{ estimatedLabel }}</span>
        <span class="estimated-value">{{ metrics.estimatedText }}</span>
      </span>
    </span>

    <span v-if="metrics.breadthAvailable" class="summary-breadth">
      <span class="breadth-counts tabular-nums">
        <span class="up">涨{{ metrics.up }}</span>
        <span class="flat">平{{ metrics.flat }}</span>
        <span class="down">跌{{ metrics.down }}</span>
      </span>
    </span>
    <span v-else-if="showBreadthFallback" class="breadth-missing tabular-nums">--</span>
  </span>
</template>

<style scoped>
.overview-summary {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  flex-shrink: 0;
}
.summary-turnover {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  white-space: nowrap;
}
.summary-group {
  display: inline-flex;
  align-items: baseline;
  gap: var(--space-1);
  white-space: nowrap;
}
.summary-group:first-child { gap: 6px; }
.summary-label { font-size: var(--text-xs); color: var(--color-text-tertiary); }
.turnover-value {
  font-size: var(--text-md);
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}
.delta-value,
.estimated-value {
  font-size: var(--text-xs);
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
}
.estimated-value { font-weight: var(--font-weight-medium); }
.summary-breadth { display: inline-flex; align-items: center; gap: 8px; }
.breadth-counts {
  display: inline-flex;
  gap: 6px;
  font-size: var(--text-xs);
  white-space: nowrap;
}
.breadth-missing { font-size: var(--text-xs); color: var(--color-text-tertiary); }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
