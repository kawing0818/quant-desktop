<script setup lang="ts">
// 行情条顶部固定展示的精简市场概览条（220px 宽内紧凑两到三行）：
// 第一行：两市成交额 + 较昨同期（有值时显示）
// 第二行（仅盘中有值时）：预计成交额
// 末行：涨 / 平 / 跌 家数
import { computed } from 'vue';
import type { MarketSummary } from '@/types';
import { formatAmount, formatTurnoverDelta } from '@/utils/format';

const props = defineProps<{
  summary: MarketSummary | null;
  transparent?: boolean;
}>();

const turnoverText = computed(() => formatAmount(props.summary?.turnover));
const delta = computed(() => props.summary?.turnover_delta ?? null);
const deltaText = computed(() => formatTurnoverDelta(delta.value));
const estimatedText = computed(() => {
  const est = props.summary?.estimated_turnover;
  return est != null && est > 0 ? formatAmount(est, '') : '';
});
const up = computed(() => props.summary?.up ?? 0);
const flat = computed(() => props.summary?.flat ?? 0);
const down = computed(() => props.summary?.down ?? 0);
const breadthAvailable = computed(() => up.value + flat.value + down.value > 0);
</script>

<template>
  <div class="overview-strip" :class="{ 'is-transparent': transparent }">
    <div class="ov-line">
      <span class="ov-turnover">
        <span class="ov-label">两市</span>
        <span class="ov-val tabular-nums">{{ turnoverText }}</span>
      </span>
      <span v-if="delta !== null" class="ov-delta">
        <span class="ov-label">较昨</span>
        <span
          class="ov-delta-val tabular-nums"
          :class="{ up: delta > 0, down: delta < 0 }"
        >{{ deltaText }}</span>
      </span>
    </div>
    <div v-if="estimatedText" class="ov-line">
      <span class="ov-label">预计成交额</span>
      <span class="ov-est-val tabular-nums">{{ estimatedText }}</span>
    </div>
    <div class="ov-line ov-breadth tabular-nums">
      <template v-if="breadthAvailable">
        <span class="up">涨 {{ up }}</span>
        <span class="flat">平 {{ flat }}</span>
        <span class="down">跌 {{ down }}</span>
      </template>
      <span v-else class="flat">涨 --  平 --  跌 --</span>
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
.ov-turnover,
.ov-delta {
  display: inline-flex;
  align-items: baseline;
  gap: 3px;
  min-width: 0;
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
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
