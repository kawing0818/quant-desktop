<script setup lang="ts">
// 分时图工具栏上的「最近均线」快捷开关 —— 与设置页里的 `minute_show_nearby_ma`
// 是同一个持久化配置，切换后所有窗口的分时图同步生效。
import { useSettingsStore } from '@/stores/settings';

const settings = useSettingsStore();

defineProps<{
  compact?: boolean;
}>();

function toggle() {
  void settings.setMinuteShowNearbyMa(!settings.minuteShowNearbyMa);
}
</script>

<template>
  <button
    type="button"
    role="switch"
    class="minute-ma-toggle"
    :class="{ active: settings.minuteShowNearbyMa, compact }"
    :aria-checked="settings.minuteShowNearbyMa"
    title="在分时图上标出离当前价格最近的上下两条日线均线（MA5/10/20/30/60/120）"
    @click="toggle"
  >
    最近均线
  </button>
</template>

<style scoped>
.minute-ma-toggle {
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

.minute-ma-toggle.compact {
  padding: 4px 8px;
  font-size: 11px;
}

.minute-ma-toggle:hover {
  color: var(--color-text-secondary);
}

.minute-ma-toggle.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.minute-ma-toggle:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: 1px;
}
</style>
