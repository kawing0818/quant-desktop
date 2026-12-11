<script setup lang="ts">
import { computed } from 'vue';
import type { Quote, VolumeCompareData } from '@/types';
import { formatCapitalDelta, formatPrice, formatVolume } from '@/utils/format';

const props = defineProps<{
  quote: Quote;
  volumeCompare?: VolumeCompareData | null;
}>();

const items = computed(() => [
  { label: '开盘', value: formatPrice(props.quote.open) },
  { label: '最高', value: formatPrice(props.quote.high) },
  { label: '最低', value: formatPrice(props.quote.low) },
  { label: '成交量', value: formatVolume(props.quote.volume) },
  { label: '成交额', value: (props.quote.turnover / 100000000).toFixed(2) + '亿' },
  {
    label: '换手率',
    value: props.quote.turnover_rate != null ? props.quote.turnover_rate.toFixed(2) + '%' : '--',
  },
]);

const compareInfo = computed(() => {
  const vc = props.volumeCompare;
  if (!vc) return null;
  const deltaText = formatCapitalDelta(vc.latest_turnover_delta);
  const ratio = vc.latest_volume_ratio;
  if (!deltaText && ratio == null) return null;
  const deltaDirection =
    vc.latest_turnover_delta != null
      ? vc.latest_turnover_delta > 0
        ? 'up'
        : vc.latest_turnover_delta < 0
          ? 'down'
          : ''
      : ratio != null
        ? ratio > 1
          ? 'up'
          : ratio < 1
            ? 'down'
            : ''
        : '';
  const ratioText =
    ratio != null && Number.isFinite(ratio)
      ? `比 ${ratio.toFixed(2)}${ratio > 1 ? ' ↑' : ratio < 1 ? ' ↓' : ''}`
      : '';
  return {
    deltaText,
    ratioText,
    direction: deltaDirection,
    tooltip: `对比上一交易日 (${vc.prev_date}) 同一分钟累计成交`,
  };
});
</script>

<template>
  <div class="stock-summary">
    <div class="summary-row" v-for="item in items" :key="item.label">
      <span class="summary-label">{{ item.label }}</span>
      <span class="summary-value">{{ item.value }}</span>
    </div>
    <div v-if="compareInfo" class="summary-compare-row" :title="compareInfo.tooltip">
      <span class="summary-label">较昨同期</span>
      <span class="compare-metrics tabular-nums">
        <span v-if="compareInfo.deltaText" class="compare-delta" :class="compareInfo.direction">
          {{ compareInfo.deltaText }}
        </span>
        <span
          v-if="compareInfo.ratioText"
          class="compare-ratio"
          :class="!compareInfo.deltaText ? compareInfo.direction : ''"
        >
          {{ compareInfo.ratioText }}
        </span>
      </span>
    </div>
  </div>
</template>

<style scoped>
.stock-summary {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 8px;
  padding: 12px;
  background: var(--color-surface-2);
  border-radius: 6px;
}
.summary-row {
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.summary-label {
  font-size: 11px;
  color: var(--color-text-tertiary, #888);
}
.summary-value {
  font-size: 13px;
  font-weight: 500;
  color: var(--color-text-primary, #e0e0e0);
}
.summary-compare-row {
  grid-column: 1 / -1;
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  padding-top: 6px;
  margin-top: 2px;
  border-top: 1px solid var(--color-border-0, rgba(255, 255, 255, 0.06));
}
.compare-metrics {
  display: inline-flex;
  align-items: baseline;
  gap: 8px;
  font-family: var(--font-mono);
}
.compare-delta {
  font-size: 12px;
  font-weight: 600;
  color: var(--color-text-primary, #e0e0e0);
}
.compare-ratio {
  font-size: 11px;
  color: var(--color-text-secondary, #aaa);
}
.compare-delta.up,
.compare-ratio.up {
  color: var(--color-up);
}
.compare-delta.down,
.compare-ratio.down {
  color: var(--color-down);
}

/* 矮视口（1080p @150% 全屏）收紧卡片内边距与行距 */
@media (max-height: 820px) {
  .stock-summary {
    padding: 8px 10px;
    gap: 6px 8px;
  }
  .summary-label {
    font-size: 10px;
  }
  .summary-value {
    font-size: 12px;
  }
  .summary-compare-row {
    padding-top: 4px;
    margin-top: 0;
  }
}
</style>
