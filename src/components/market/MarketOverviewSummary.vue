<script setup lang="ts">
// 三端共用市场概览摘要块（主界面概览头 / 悬停浮窗头 / 手机端概览抽屉头）：
// 纯 props/emits，零 Pinia / naive-ui / Tauri 依赖。
import { computed } from 'vue';
import type { MarketSummaryLike } from '@/types';
import { formatMarketSummaryMetrics } from '@/utils/format';

const props = withDefaults(
  defineProps<{
    summary: MarketSummaryLike | null;
    variant?: 'desktop' | 'popover' | 'mobile';
    estimatedLabel?: string;
    showBreadthFallback?: boolean;
  }>(),
  {
    variant: 'desktop',
    estimatedLabel: '预计成交额',
    showBreadthFallback: false,
  },
);

const metrics = computed(() => formatMarketSummaryMetrics(props.summary));
const hasDelta = computed(() => metrics.value.delta !== null && Boolean(metrics.value.deltaText));
</script>

<template>
  <span class="overview-summary" :class="`is-${variant}`">
    <span class="summary-turnover tabular-nums">
      <span class="summary-group">
        <span class="summary-label">{{ variant === 'popover' ? '两市' : '两市成交额' }}</span>
        <span class="turnover-value">{{ metrics.turnoverText }}</span>
      </span>
      <span v-if="hasDelta" class="summary-group summary-delta">
        <span v-if="variant !== 'popover'" class="summary-label">较昨同期</span>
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
        <span class="up">涨{{ variant === 'popover' ? '' : ' ' }}{{ metrics.up }}</span>
        <span class="flat">平{{ variant === 'popover' ? '' : ' ' }}{{ metrics.flat }}</span>
        <span class="down">跌{{ variant === 'popover' ? '' : ' ' }}{{ metrics.down }}</span>
      </span>
      <span
        v-if="variant !== 'popover'"
        class="breadth-bar"
        role="img"
        :aria-label="`上涨${metrics.up}家，下跌${metrics.down}家，平盘${metrics.flat}家`"
      >
        <span class="bar-up" :style="{ flex: metrics.up }" />
        <span class="bar-flat" :style="{ flex: metrics.flat }" />
        <span class="bar-down" :style="{ flex: metrics.down }" />
      </span>
    </span>
    <span v-else-if="showBreadthFallback" class="breadth-missing tabular-nums">--</span>
  </span>
</template>

<style scoped>
.overview-summary {
  display: inline-flex;
  align-items: center;
  gap: var(--space-5);
  flex-shrink: 0;
}
.overview-summary.is-popover {
  gap: 10px;
}
.overview-summary.is-mobile {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 6px;
  width: 100%;
  flex-shrink: 1;
}

.summary-turnover {
  display: inline-flex;
  align-items: baseline;
  gap: var(--space-2);
  white-space: nowrap;
}
.is-popover .summary-turnover {
  gap: 6px;
}
.is-mobile .summary-turnover {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  white-space: normal;
}

.summary-group {
  display: inline-flex;
  align-items: baseline;
  gap: var(--space-1);
  white-space: nowrap;
}
.is-desktop .summary-group:first-child {
  gap: var(--space-2);
}
.is-popover .summary-group:first-child {
  gap: 6px;
}
.is-mobile .summary-group {
  gap: 5px;
}
.is-desktop .summary-estimated {
  margin-left: var(--space-1);
}

.summary-label {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.is-mobile .summary-label {
  font-size: 11px;
}

.turnover-value {
  font-size: var(--text-md);
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}
.is-mobile .turnover-value {
  font-size: 15px;
}

.delta-value,
.estimated-value {
  font-size: var(--text-xs);
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
}
.estimated-value {
  font-weight: var(--font-weight-medium);
}
.is-mobile .delta-value,
.is-mobile .estimated-value {
  font-size: 12px;
  font-weight: var(--font-weight-medium);
}

.summary-breadth {
  display: inline-flex;
  align-items: center;
  gap: var(--space-3);
}
.is-popover .summary-breadth {
  gap: 8px;
}
.is-mobile .summary-breadth {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
  width: 100%;
}

.breadth-counts {
  display: inline-flex;
  gap: var(--space-2);
  font-size: var(--text-xs);
  white-space: nowrap;
}
.is-popover .breadth-counts {
  gap: 6px;
}
.is-mobile .breadth-counts {
  gap: 12px;
  font-size: 11.5px;
  font-family: var(--font-mono);
  font-weight: var(--font-weight-medium);
}

.breadth-bar {
  display: flex;
  width: 150px;
  height: 6px;
  border-radius: var(--radius-full);
  overflow: hidden;
  background: var(--color-surface-2);
}
.is-popover .breadth-bar {
  width: 72px;
}
.is-mobile .breadth-bar {
  width: 100%;
  max-width: 240px;
  height: 5px;
}

.bar-up { background: var(--color-up); }
.bar-flat { background: var(--color-text-tertiary); }
.bar-down { background: var(--color-down); }

.breadth-missing {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
