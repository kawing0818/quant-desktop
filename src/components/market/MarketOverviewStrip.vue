<script setup lang="ts">
// 三端共用精简市场概览条（桌面行情条 / 手机端首页 / 设置页预览）：
// 统一使用 formatMarketSummaryMetrics / formatTurnoverDelta 口径，纯 props/emits，零 Pinia / naive-ui。
import { computed } from 'vue';
import type { MarketSummaryLike } from '@/types';
import { formatMarketSummaryMetrics } from '@/utils/format';
import type { MarketThermometerDisplay } from '@/utils/strategyFormat';

const props = withDefaults(
  defineProps<{
    summary: MarketSummaryLike | null;
    thermometer?: MarketThermometerDisplay | null;
    variant?: 'desktop' | 'mobile' | 'preview';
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

const isMobile = computed(() => props.variant === 'mobile');
const isInteractive = computed(() => props.clickable || isMobile.value);

const metrics = computed(() =>
  formatMarketSummaryMetrics(props.summary, { compact: !isMobile.value }),
);

const hasDelta = computed(() => metrics.value.delta !== null && Boolean(metrics.value.deltaText));
const hasSubMetrics = computed(() => hasDelta.value || Boolean(metrics.value.estimatedText));

const turnoverLineTitle = computed(() => {
  if (isMobile.value) return undefined;
  const m = metrics.value;
  const parts = [`两市成交 ${m.fullTurnoverText}`];
  if (hasDelta.value) parts.push(`较昨同期 ${m.deltaText}`);
  if (m.estimatedText) parts.push(`预计全天 ${m.estimatedText}`);
  return parts.join(' · ');
});
</script>

<template>
  <component
    :is="isInteractive ? 'button' : 'div'"
    :type="isInteractive ? 'button' : undefined"
    class="overview-strip"
    :class="{
      'is-mobile': isMobile,
      'is-preview': variant === 'preview',
      'is-transparent': transparent,
    }"
    :aria-label="isInteractive ? '查看市场概览详情' : undefined"
    @click="emit('click', $event)"
    @mouseenter="emit('mouseenter', $event)"
    @mouseleave="emit('mouseleave', $event)"
  >
    <div class="ov-line" :title="turnoverLineTitle">
      <template v-if="isMobile">
        <span class="ov-turnover">
          <span class="ov-label">两市</span>
          <span class="ov-val tabular-nums">{{ metrics.turnoverText }}</span>
        </span>
        <span v-if="hasSubMetrics" class="ov-metrics">
          <span v-if="hasDelta" class="ov-delta">
            <span class="ov-label">较昨</span>
            <span class="ov-delta-val tabular-nums" :class="metrics.deltaClass">{{ metrics.deltaText }}</span>
          </span>
          <span v-if="metrics.estimatedText" class="ov-est">
            <span class="ov-label">预计</span>
            <span class="ov-est-val tabular-nums">{{ metrics.estimatedText }}</span>
          </span>
        </span>
        <span v-else class="ov-breadth tabular-nums">
          <template v-if="metrics.breadthAvailable">
            <span class="up">涨 {{ metrics.up }}</span>
            <span class="flat">平 {{ metrics.flat }}</span>
            <span class="down">跌 {{ metrics.down }}</span>
          </template>
          <span v-else class="flat">{{ loadingText }}</span>
        </span>
      </template>

      <template v-else-if="metrics.estimatedText">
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

    <div
      v-if="!isMobile || hasSubMetrics"
      class="ov-line ov-breadth tabular-nums"
      :class="{ 'is-row': isMobile }"
    >
      <template v-if="metrics.breadthAvailable">
        <span class="up">涨 {{ metrics.up }}</span>
        <span class="flat">平 {{ metrics.flat }}</span>
        <span class="down">跌 {{ metrics.down }}</span>
      </template>
      <span v-else class="flat">{{ loadingText }}</span>
    </div>

    <div v-if="metrics.breadthAvailable" class="ov-breadth-bar" aria-hidden="true">
      <span class="bar-up" :style="{ width: metrics.upPct }" />
      <span class="bar-flat" :style="{ width: metrics.flatPct }" />
      <span class="bar-down" :style="{ width: metrics.downPct }" />
    </div>

    <div
      v-if="!isMobile && thermometer"
      class="ov-thermo"
      :title="`中证1000 温度计：${thermometer.compact}`"
    >
      <span class="ov-label">中证1000</span>
      <span class="ov-thermo-val" :class="`thermo-${thermometer.tone}`">
        <span class="ov-thermo-dot" aria-hidden="true" />
        <span class="ov-thermo-state">{{ thermometer.label }}</span>
        <span class="ov-thermo-sep" aria-hidden="true">·</span>
        <span class="ov-thermo-guide">{{ thermometer.guidance }}</span>
      </span>
    </div>
  </component>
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
.overview-strip.is-preview {
  min-width: 196px;
}
.overview-strip.is-transparent {
  border-bottom-color: rgba(128, 128, 128, 0.28);
}
.overview-strip.is-mobile {
  width: 100%;
  margin-bottom: 0;
  padding: 8px 12px 7px;
  gap: 5px;
  text-align: left;
  background: var(--color-surface-1);
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  color: inherit;
  cursor: pointer;
  transition: background-color var(--transition-fast);
}
.overview-strip.is-mobile:active {
  background: var(--color-surface-2);
}

.ov-line {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 4px;
  white-space: nowrap;
}
.is-mobile .ov-line {
  gap: 8px;
}
.ov-left {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  min-width: 0;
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
  gap: 2px;
  min-width: 0;
  flex-shrink: 0;
}
.is-mobile .ov-turnover,
.is-mobile .ov-delta,
.is-mobile .ov-est {
  gap: 4px;
}
.ov-label {
  color: var(--color-text-tertiary);
}
.is-mobile .ov-label {
  font-size: 11px;
}
.ov-val {
  color: var(--color-text-primary);
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-mono);
}
.is-mobile .ov-val {
  font-size: 13px;
}
.ov-delta-val,
.ov-est-val {
  color: var(--color-text-secondary);
  font-family: var(--font-mono);
}
.is-mobile .ov-delta-val,
.is-mobile .ov-est-val {
  font-size: 12px;
  font-weight: var(--font-weight-medium);
}
.ov-breadth {
  font-family: var(--font-mono);
}
.is-mobile .ov-breadth {
  display: inline-flex;
  align-items: baseline;
  gap: 10px;
  font-size: 11px;
  font-weight: var(--font-weight-medium);
}
.is-mobile .ov-breadth.is-row {
  justify-content: space-between;
  width: 100%;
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
.is-mobile .ov-breadth-bar {
  height: 2.5px;
  margin-top: 0;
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
.ov-thermo {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  margin-top: 3px;
  font-size: 9.5px;
  line-height: 1.3;
  white-space: nowrap;
}
.ov-thermo-val {
  --th-color: var(--color-text-tertiary);
  display: inline-flex;
  align-items: center;
  gap: 3px;
  min-width: 0;
  overflow: hidden;
}
.ov-thermo-val.thermo-bull { --th-color: var(--color-up); }
.ov-thermo-val.thermo-bear { --th-color: var(--color-down); }
.ov-thermo-dot {
  width: 4px;
  height: 4px;
  border-radius: 9999px;
  background: color-mix(in srgb, var(--th-color) 82%, transparent);
  flex-shrink: 0;
}
.ov-thermo-state {
  color: color-mix(in srgb, var(--th-color) 76%, var(--color-text-secondary));
  font-weight: var(--font-weight-medium);
  flex-shrink: 0;
}
.ov-thermo-sep {
  color: var(--color-text-tertiary);
  opacity: 0.7;
  flex-shrink: 0;
}
.ov-thermo-guide {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  color: var(--color-text-tertiary);
}
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
