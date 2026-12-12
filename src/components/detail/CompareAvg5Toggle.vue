<script setup lang="ts">
// 分时图工具栏上的「5日均量」快捷开关 —— 与设置页里的 `minute_show_compare_avg5`
// 是同一个持久化配置，切换后所有窗口的分时图同步生效。
import { useSettingsStore } from '@/stores/settings';

const settings = useSettingsStore();

defineProps<{
  compact?: boolean;
}>();

function toggle() {
  void settings.setMinuteShowCompareAvg5(!settings.minuteShowCompareAvg5);
}
</script>

<template>
  <button
    type="button"
    role="switch"
    class="compare-avg5-toggle"
    :class="{ active: settings.minuteShowCompareAvg5, compact }"
    :aria-checked="settings.minuteShowCompareAvg5"
    title="在分时图「今昨成交比」副图中显示或隐藏近 5 日累计成交量均线"
    @click="toggle"
  >
    {{ compact ? '5日均' : '5日均量' }}
  </button>
</template>

<style scoped>
.compare-avg5-toggle {
  padding: 5px 10px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
  transition: all var(--transition-fast);
  line-height: 1.4;
  white-space: nowrap;
}

.compare-avg5-toggle.compact {
  padding: 4px 8px;
  font-size: 11px;
}

.compare-avg5-toggle:hover {
  color: var(--color-text-secondary);
}

.compare-avg5-toggle.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.compare-avg5-toggle:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: 1px;
}
</style>
