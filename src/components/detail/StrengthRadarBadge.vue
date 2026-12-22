<script setup lang="ts">
// 详情头零额外行高波段强弱状态徽章（桌面 / 悬停浮窗 / 移动端共用）：
// 纯 props/emits，零 Pinia / naive-ui / Tauri 依赖；未触发异动时不占任何空间。
import type { StockStrengthRadar } from '@/types';

withDefaults(
  defineProps<{
    radar: StockStrengthRadar | null;
    density?: 'desktop' | 'compact' | 'mobile';
  }>(),
  {
    density: 'desktop',
  },
);

const emit = defineEmits<{
  click: [];
}>();
</script>

<template>
  <button
    v-if="radar && radar.kind && density === 'mobile'"
    type="button"
    class="strength-radar-badge is-mobile tabular-nums"
    :class="[`tone-${radar.tone}`, { 'is-tentative': radar.phase === 'early' }]"
    :title="radar.reason"
    @click.stop="emit('click')"
  >
    <span class="srb-dot" aria-hidden="true" />
    <span class="srb-label">{{ radar.label }}</span>
  </button>
  <span
    v-else-if="radar && radar.kind"
    class="strength-radar-badge tabular-nums"
    :class="[
      `tone-${radar.tone}`,
      { 'is-compact': density === 'compact', 'is-tentative': radar.phase === 'early' },
    ]"
    :title="radar.reason"
  >
    <span class="srb-dot" aria-hidden="true" />
    <span class="srb-label">{{ radar.label }}</span>
    <span v-if="radar.metric_text" class="srb-metric">{{ radar.metric_text }}</span>
  </span>
</template>

<style scoped>
.strength-radar-badge {
  --srb-color: var(--color-text-secondary);
  --srb-bg: var(--color-surface-2);
  --srb-border: transparent;

  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 20px;
  padding: 0 7px;
  border: 1px solid var(--srb-border);
  border-radius: var(--radius-full);
  background: var(--srb-bg);
  color: var(--srb-color);
  font-family: var(--font-sans);
  font-size: 11px;
  line-height: 1;
  white-space: nowrap;
  flex-shrink: 0;
}

.strength-radar-badge.is-compact {
  height: 18px;
  padding: 0 6px;
  font-size: 10.5px;
  gap: 3px;
}

.strength-radar-badge.is-mobile {
  height: 19px;
  padding: 0 6px;
  font-size: 10.5px;
  gap: 3px;
  cursor: pointer;
}

.strength-radar-badge.tone-up {
  --srb-color: var(--color-up);
  --srb-bg: var(--color-up-bg);
}

.strength-radar-badge.tone-opportunity {
  --srb-color: var(--color-warning);
  --srb-bg: var(--color-warning-bg);
}

.strength-radar-badge.tone-down {
  --srb-color: var(--color-down);
  --srb-bg: var(--color-down-bg);
}

.strength-radar-badge.tone-neutral {
  --srb-color: var(--color-text-secondary);
  --srb-bg: var(--color-surface-2);
  --srb-border: var(--color-border-1);
}

.strength-radar-badge.tone-weak {
  --srb-color: var(--color-down);
  --srb-bg: var(--color-surface-2);
  --srb-border: var(--color-border-0);
  opacity: 0.85;
}

.strength-radar-badge.is-tentative {
  border-style: dashed;
  border-color: color-mix(in srgb, var(--srb-color) 45%, transparent);
  opacity: 0.82;
}

.srb-dot {
  width: 5px;
  height: 5px;
  border-radius: 9999px;
  background: var(--srb-color);
  flex-shrink: 0;
}

.srb-label {
  font-weight: var(--font-weight-semibold);
}

.srb-metric {
  font-family: var(--font-mono);
  font-size: 10px;
  opacity: 0.86;
}
</style>
