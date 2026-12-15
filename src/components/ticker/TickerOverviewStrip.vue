<script setup lang="ts">
// 行情条顶部固定展示的精简市场概览条（220px 宽内两行文字 + 2px 涨跌比例条）：
// 第 1 行：两市成交额 + 较昨同期（盘中同时有预计成交额时省略「较昨」二字、右侧接「预 X.XX万亿」）
// 第 2 行：涨 / 平 / 跌 家数，下方接三色涨跌家数比例条
import { computed } from 'vue';
import type { MarketSummary } from '@/types';
import { formatAmount, formatCompactAmount, formatTurnoverDelta } from '@/utils/format';

const props = defineProps<{
  summary: MarketSummary | null;
  transparent?: boolean;
}>();

const turnoverText = computed(() => formatCompactAmount(props.summary?.turnover));
const fullTurnoverText = computed(() => formatAmount(props.summary?.turnover));
const delta = computed(() => props.summary?.turnover_delta ?? null);
const deltaText = computed(() => formatTurnoverDelta(delta.value));
const deltaClass = computed(() => {
  const d = delta.value;
  if (d == null || deltaText.value === '持平') return '';
  return d > 0 ? 'up' : d < 0 ? 'down' : '';
});
const estimatedText = computed(() => {
  const est = props.summary?.estimated_turnover;
  return est != null && est > 0 ? formatCompactAmount(est, '') : '';
});
const turnoverLineTitle = computed(() => {
  const parts = [`两市成交 ${fullTurnoverText.value}`];
  if (delta.value !== null && deltaText.value) parts.push(`较昨同期 ${deltaText.value}`);
  if (estimatedText.value) parts.push(`预计全天 ${estimatedText.value}`);
  return parts.join(' · ');
});
const up = computed(() => props.summary?.up ?? 0);
const flat = computed(() => props.summary?.flat ?? 0);
const down = computed(() => props.summary?.down ?? 0);
const totalCount = computed(() => up.value + flat.value + down.value);
const breadthAvailable = computed(() => totalCount.value > 0);
const upPct = computed(() =>
  totalCount.value > 0 ? `${((up.value / totalCount.value) * 100).toFixed(1)}%` : '0%',
);
const flatPct = computed(() =>
  totalCount.value > 0 ? `${((flat.value / totalCount.value) * 100).toFixed(1)}%` : '0%',
);
const downPct = computed(() =>
  totalCount.value > 0 ? `${((down.value / totalCount.value) * 100).toFixed(1)}%` : '0%',
);
</script>

<template>
  <div class="overview-strip" :class="{ 'is-transparent': transparent }">
    <div class="ov-line" :title="turnoverLineTitle">
      <template v-if="estimatedText">
        <span class="ov-left">
          <span class="ov-turnover">
            <span class="ov-label">两市</span>
            <span class="ov-val tabular-nums">{{ turnoverText }}</span>
          </span>
          <span
            v-if="delta !== null && deltaText"
            class="ov-delta-val tabular-nums"
            :class="deltaClass"
          >{{ deltaText }}</span>
        </span>
        <span class="ov-est">
          <span class="ov-label">预</span>
          <span class="ov-est-val tabular-nums">{{ estimatedText }}</span>
        </span>
      </template>
      <template v-else>
        <span class="ov-turnover">
          <span class="ov-label">两市</span>
          <span class="ov-val tabular-nums">{{ turnoverText }}</span>
        </span>
        <span v-if="delta !== null && deltaText" class="ov-delta">
          <span class="ov-label">较昨</span>
          <span
            class="ov-delta-val tabular-nums"
            :class="deltaClass"
          >{{ deltaText }}</span>
        </span>
      </template>
    </div>
    <div class="ov-line ov-breadth tabular-nums">
      <template v-if="breadthAvailable">
        <span class="up">涨 {{ up }}</span>
        <span class="flat">平 {{ flat }}</span>
        <span class="down">跌 {{ down }}</span>
      </template>
      <span v-else class="flat">涨 --  平 --  跌 --</span>
    </div>
    <div v-if="breadthAvailable" class="ov-breadth-bar" aria-hidden="true">
      <span class="bar-up" :style="{ width: upPct }" />
      <span class="bar-flat" :style="{ width: flatPct }" />
      <span class="bar-down" :style="{ width: downPct }" />
    </div>
  </div>
</template>

<style scoped>
.overview-strip {
  display: flex;
  flex-direction: column;
  gap: 1px;
  padding-bottom: 4px;
  margin-bottom: 4px;
  border-bottom: 1px solid var(--color-border-0);
  font-size: 10px;
  line-height: 1.35;
}
.overview-strip.is-transparent {
  border-bottom-color: rgba(128, 128, 128, 0.28);
}
.ov-line {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 4px;
  white-space: nowrap;
}
.ov-left {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  min-width: 0;
}
.ov-turnover,
.ov-delta,
.ov-est {
  display: inline-flex;
  align-items: baseline;
  gap: 2px;
  min-width: 0;
  flex-shrink: 0;
}
.ov-label {
  color: var(--color-text-tertiary);
}
.ov-val {
  color: var(--color-text-primary);
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-mono);
}
.ov-delta-val {
  color: var(--color-text-secondary);
  font-family: var(--font-mono);
}
.ov-est-val {
  color: var(--color-text-secondary);
  font-family: var(--font-mono);
}
.ov-breadth {
  font-family: var(--font-mono);
}
.ov-breadth-bar {
  display: flex;
  height: 2px;
  margin-top: 2px;
  border-radius: 2px;
  overflow: hidden;
  background: var(--color-surface-2);
  gap: 1px;
}
.overview-strip.is-transparent .ov-breadth-bar {
  background: rgba(128, 128, 128, 0.2);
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
