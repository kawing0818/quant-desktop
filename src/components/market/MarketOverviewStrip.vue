<script setup lang="ts">
// 桌面行情条与设置页预览共用的精简市场概览条：纯 props/emits，零 Pinia / naive-ui。
import { computed } from 'vue';
import type { MarketSummaryLike } from '@/types';
import { formatMarketSummaryMetrics } from '@/utils/format';
import type { MarketThermometerDisplay } from '@/utils/strategyFormat';

const props = withDefaults(
  defineProps<{
    summary: MarketSummaryLike | null;
    thermometer?: MarketThermometerDisplay | null;
    variant?: 'desktop' | 'preview';
    transparent?: boolean;
    clickable?: boolean;
    loadingText?: string;
  }>(),
  {
    thermometer: null,
    variant: 'desktop',
    transparent: false,
    clickable: false,
    loadingText: '涨 --  平 --  跌 --',
  },
);

const emit = defineEmits<{
  click: [event: MouseEvent];
  mouseenter: [event: MouseEvent];
  mouseleave: [event: MouseEvent];
}>();

const metrics = computed(() => formatMarketSummaryMetrics(props.summary, { compact: true }));
const hasDelta = computed(() => metrics.value.delta !== null && Boolean(metrics.value.deltaText));

const turnoverLineTitle = computed(() => {
  const m = metrics.value;
  const parts = [`两市成交 ${m.fullTurnoverText}`];
  if (hasDelta.value) parts.push(`较昨同期 ${m.deltaText}`);
  if (m.estimatedText) parts.push(`预计全天 ${m.estimatedText}`);
  return parts.join(' · ');
});
</script>

<template>
  <component
    :is="clickable ? 'button' : 'div'"
    :type="clickable ? 'button' : undefined"
    class="overview-strip"
    :class="{ 'is-preview': variant === 'preview', 'is-transparent': transparent }"
    :aria-label="clickable ? '查看市场概览详情' : undefined"
    @click="emit('click', $event)"
    @mouseenter="emit('mouseenter', $event)"
    @mouseleave="emit('mouseleave', $event)"
  >
    <div class="ov-line" :aria-description="turnoverLineTitle">
      <template v-if="metrics.estimatedText">
        <span class="ov-left">
          <span class="ov-turnover">
            <span class="ov-label">两市</span>
            <span class="ov-val tabular-nums">{{ metrics.turnoverText }}</span>
          </span>
          <span
            v-if="hasDelta"
            class="ov-delta-val tabular-nums"
            :class="metrics.deltaClass"
          >{{ metrics.deltaText }}</span>
        </span>
        <span class="ov-est">
          <span class="ov-label">预</span>
          <span class="ov-est-val tabular-nums">{{ metrics.estimatedText }}</span>
        </span>
      </template>

      <template v-else>
        <span class="ov-turnover">
          <span class="ov-label">两市</span>
          <span class="ov-val tabular-nums">{{ metrics.turnoverText }}</span>
        </span>
        <span v-if="hasDelta" class="ov-delta">
          <span class="ov-label">较昨</span>
          <span class="ov-delta-val tabular-nums" :class="metrics.deltaClass">{{ metrics.deltaText }}</span>
        </span>
      </template>
    </div>

    <div class="ov-line ov-breadth tabular-nums">
      <span v-if="metrics.breadthAvailable" class="ov-breadth-counts">
        <span class="up">涨 {{ metrics.up }}</span>
        <span class="flat">平 {{ metrics.flat }}</span>
        <span class="down">跌 {{ metrics.down }}</span>
      </span>
      <span v-else class="flat">{{ loadingText }}</span>
      <span v-if="thermometer" class="ov-thermo-inline" :class="`thermo-${thermometer.tone}`">
        <span class="ov-thermo-dot" aria-hidden="true" />
        <span class="ov-thermo-state">{{ thermometer.label }}</span>
      </span>
    </div>

    <div v-if="metrics.breadthAvailable" class="ov-breadth-bar" aria-hidden="true">
      <span class="bar-up" :style="{ width: metrics.upPct }" />
      <span class="bar-flat" :style="{ width: metrics.flatPct }" />
      <span class="bar-down" :style="{ width: metrics.downPct }" />
    </div>
  </component>
</template>

<style scoped>
.overview-strip {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 2px 2px 7px;
  margin-bottom: 4px;
  border-bottom: 1px solid var(--color-border-0);
  font-size: 11px;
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
.ov-label { color: var(--color-text-tertiary); }
.ov-val {
  color: var(--color-text-primary);
  font-weight: 700;
  font-family: var(--font-mono);
}
.ov-delta-val,
.ov-est-val {
  color: var(--color-text-secondary);
  font-family: var(--font-mono);
}
.ov-breadth { font-family: var(--font-mono); }
.ov-breadth-bar {
  display: flex;
  height: 3px;
  margin-top: 2px;
  border-radius: 99px;
  overflow: hidden;
  background: var(--color-surface-2);
  gap: 1px;
}
.overview-strip.is-transparent .ov-breadth-bar { background: rgba(128, 128, 128, 0.2); }
.bar-up { background: var(--color-up); transition: width var(--transition-normal); }
.bar-flat { background: var(--color-text-tertiary); transition: width var(--transition-normal); }
.bar-down { background: var(--color-down); transition: width var(--transition-normal); }
.ov-breadth-counts { display: inline-flex; align-items: baseline; gap: 5px; }
.ov-thermo-inline {
  --th-color: var(--color-text-tertiary);
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
  font-size: 11px;
  line-height: 1.25;
}
.ov-thermo-inline.thermo-bull { --th-color: var(--color-up); }
.ov-thermo-inline.thermo-bear { --th-color: var(--color-down); }
.ov-thermo-dot {
  width: 5px;
  height: 5px;
  border-radius: 9999px;
  background: var(--th-color);
  flex-shrink: 0;
}
.ov-thermo-state { color: var(--th-color); font-weight: 600; flex-shrink: 0; }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
