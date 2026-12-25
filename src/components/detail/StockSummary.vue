<script setup lang="ts">
import { computed } from 'vue';
import type { Quote, VolumeCompareData } from '@/types';
import { formatAmount, formatPrice, formatVolume, getQuotePrecision } from '@/utils/format';
import { formatVolumeCompareBadge } from '@/utils/volumeCompare';

const props = defineProps<{
  quote: Quote;
  volumeCompare?: VolumeCompareData | null;
}>();

const precision = computed(() => getQuotePrecision(props.quote.code, props.quote.price));
const prevClose = computed(() => props.quote.price - props.quote.change);

function priceTone(val?: number | null): 'up' | 'down' | '' {
  if (val == null || !Number.isFinite(val) || !Number.isFinite(prevClose.value)) return '';
  const diff = val - prevClose.value;
  if (Math.abs(diff) < 1e-6) return '';
  return diff > 0 ? 'up' : 'down';
}

const items = computed(() => [
  { label: '今开', value: formatPrice(props.quote.open, '--', precision.value), tone: priceTone(props.quote.open) },
  {
    label: '换手率',
    value: props.quote.turnover_rate != null ? props.quote.turnover_rate.toFixed(2) + '%' : '--',
    tone: '' as const,
  },
  { label: '最高', value: formatPrice(props.quote.high, '--', precision.value), tone: priceTone(props.quote.high) },
  { label: '成交额', value: formatAmount(props.quote.turnover), tone: '' as const },
  { label: '最低', value: formatPrice(props.quote.low, '--', precision.value), tone: priceTone(props.quote.low) },
  { label: '成交量', value: formatVolume(props.quote.volume), tone: '' as const },
]);

const compareInfo = computed(() =>
  formatVolumeCompareBadge(props.volumeCompare, { includeArrow: true }),
);
</script>

<template>
  <div class="stock-summary tabular-nums">
    <div class="summary-row" v-for="item in items" :key="item.label">
      <span class="summary-label">{{ item.label }}</span>
      <span class="summary-value" :class="item.tone">{{ item.value }}</span>
    </div>
    <div v-if="compareInfo" class="summary-compare-row" :title="compareInfo.tooltip">
      <span class="summary-label">较昨同期</span>
      <span class="compare-metrics tabular-nums">
        <span v-if="compareInfo.deltaText" class="compare-delta" :class="compareInfo.direction">
          {{ compareInfo.deltaText }}
        </span>
        <span
          v-if="compareInfo.ratioLabel"
          class="compare-ratio"
          :class="!compareInfo.deltaText ? compareInfo.direction : ''"
        >
          {{ compareInfo.ratioLabel }}
        </span>
      </span>
    </div>
  </div>
</template>

<style scoped>
.stock-summary {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 8px 10px;
  padding: 11px 12px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 10px;
  box-shadow: var(--shadow-sm);
}
.summary-row {
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.summary-label {
  font-size: 10.5px;
  color: var(--color-text-tertiary);
}
.summary-value {
  font-family: var(--font-mono);
  font-size: 13px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}
.summary-value.up {
  color: var(--color-up);
}
.summary-value.down {
  color: var(--color-down);
}
.summary-compare-row {
  grid-column: 1 / -1;
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  padding-top: 8px;
  margin-top: 2px;
  border-top: 1px solid var(--color-border-0);
}
.compare-metrics {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  font-family: var(--font-mono);
}
.compare-delta {
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}
.compare-ratio {
  font-size: 11px;
  color: var(--color-text-secondary);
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
    padding-top: 5px;
    margin-top: 0;
  }
}
</style>
