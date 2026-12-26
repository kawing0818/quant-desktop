<script setup lang="ts">
import { computed } from 'vue';
import { useSettingsStore } from '@/stores/settings';

withDefaults(
  defineProps<{
    visible?: boolean;
    variant?: 'toolbar' | 'surface';
  }>(),
  {
    visible: true,
    variant: 'toolbar',
  },
);

const settings = useSettingsStore();

const marketModeShortLabel = computed(() =>
  settings.chartCompareMarketMode === 'weighted' ? '加权' : '领先',
);

function toggleOverlayMarket() {
  void settings.setChartOverlayMarket(!settings.chartOverlayMarket);
}

function toggleOverlayMarketMode() {
  const next = settings.chartCompareMarketMode === 'leading' ? 'weighted' : 'leading';
  void settings.setChartCompareMarketMode(next);
}
</script>

<template>
  <div v-if="visible" class="mot-pair" :class="`mot-${variant}`">
    <button
      type="button"
      class="mot-btn"
      :class="{ active: settings.chartOverlayMarket }"
      :aria-pressed="settings.chartOverlayMarket"
      title="按独立振幅比例叠加当日大盘走势（0% 中轴对齐），用于观察盘中节奏与抗跌承接"
      @click="toggleOverlayMarket"
    >
      大盘线
    </button>
    <button
      v-if="settings.chartOverlayMarket"
      type="button"
      class="mot-mode"
      title="点击切换上证领先（黄线）/ 上证加权（白线）"
      @click="toggleOverlayMarketMode"
    >
      {{ marketModeShortLabel }}
    </button>
  </div>
</template>

<style scoped>
.mot-pair {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-shrink: 0;
}

.mot-btn,
.mot-mode {
  height: 22px;
  border-radius: var(--radius-sm);
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}

.mot-btn {
  padding: 0 var(--dcp-btn-px, 7px);
  border: 1px solid var(--color-border-1);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 11px;
}

.mot-surface .mot-btn {
  border-color: var(--color-border-0);
  background: var(--color-surface-2);
}

.mot-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
}

.mot-btn.active {
  border-color: rgba(251, 146, 60, 0.45);
  color: #fb923c;
  background: rgba(251, 146, 60, 0.14);
  font-weight: var(--font-weight-medium);
}

.mot-mode {
  padding: 0 5px;
  border: 1px solid rgba(251, 146, 60, 0.45);
  background: rgba(251, 146, 60, 0.1);
  color: #fb923c;
  font-size: 10px;
  font-weight: var(--font-weight-medium);
}

.mot-mode:hover {
  border-color: #fb923c;
  background: rgba(251, 146, 60, 0.2);
}

:global([data-theme="light"]) .mot-btn.active,
:global([data-theme="light"]) .mot-mode {
  border-color: #ea580c;
  color: #ea580c;
  background: rgba(234, 88, 12, 0.1);
}
</style>
