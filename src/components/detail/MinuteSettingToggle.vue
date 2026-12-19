<script setup lang="ts">
// 分时图工具栏快捷开关（最近均线 / 5日均量）—— 与设置页共享同一持久化配置，
// 仅访问 mobileSettingsStore 暴露的 4 个字段/方法，确保手机端零 Pinia / naive-ui。
import { computed } from 'vue';
import { useSettingsStore } from '@/stores/settings';

const props = defineProps<{
  kind: 'nearby-ma' | 'compare-avg5';
  compact?: boolean;
}>();

const settings = useSettingsStore();

const isNearbyMa = computed(() => props.kind === 'nearby-ma');
const checked = computed(() =>
  isNearbyMa.value ? settings.minuteShowNearbyMa : settings.minuteShowCompareAvg5,
);
const label = computed(() => {
  if (isNearbyMa.value) return '最近均线';
  return props.compact ? '5日均' : '5日均量';
});
const tooltip = computed(() =>
  isNearbyMa.value
    ? '在分时图上标出离当前价格最近的上下两条日线均线（MA5/10/20/30/60/120）'
    : '在分时图「今昨成交比」副图中显示或隐藏近 5 日累计成交量均线',
);

function toggle() {
  if (isNearbyMa.value) {
    void settings.setMinuteShowNearbyMa(!settings.minuteShowNearbyMa);
  } else {
    void settings.setMinuteShowCompareAvg5(!settings.minuteShowCompareAvg5);
  }
}
</script>

<template>
  <button
    type="button"
    role="switch"
    class="minute-setting-toggle"
    :class="{ active: checked, compact }"
    :aria-checked="checked"
    :title="tooltip"
    @click="toggle"
  >
    {{ label }}
  </button>
</template>

<style scoped>
.minute-setting-toggle {
  padding: 5px 10px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
  line-height: 1.4;
  white-space: nowrap;
}

.minute-setting-toggle.compact {
  padding: 4px 8px;
  font-size: 11px;
}

.minute-setting-toggle:hover {
  color: var(--color-text-secondary);
}

.minute-setting-toggle.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.minute-setting-toggle:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: 1px;
}
</style>
