<script setup lang="ts">
import { computed } from 'vue';
import type { PeriodType } from '@/types';
import { useSettingsStore } from '@/stores/settings';
import TabOverflowSwitcher, { type SwitcherOption } from './TabOverflowSwitcher.vue';

const props = defineProps<{
  modelValue: PeriodType;
  /** 双图模式右栏固定看 K 线时隐藏「分时」页签 */
  hideMinute?: boolean;
  /** 紧凑模式（用于 460px 双图浮窗与移动端单行工具栏） */
  compact?: boolean;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: PeriodType];
}>();

const settings = useSettingsStore();

const BASE_TABS: readonly SwitcherOption[] = [
  { key: 'minute', label: '分时' },
  { key: 'daily', label: '日K' },
  { key: 'weekly', label: '周K' },
  { key: '60min', label: '60分' },
  { key: '15min', label: '15分' },
];

const MINUTE_OPTIONS: readonly SwitcherOption[] = [
  { key: 'monthly', label: '月K' },
  { key: '30min', label: '30分' },
  { key: '5min', label: '5分' },
  { key: '1min', label: '1分' },
];

const visibleTabs = computed(() =>
  props.hideMinute ? BASE_TABS.filter((t) => t.key !== 'minute') : BASE_TABS,
);

// 新浪无 1 分钟：过滤掉 1min 档
const availableMinutes = computed(() =>
  settings.activeDatasource === 'sina'
    ? MINUTE_OPTIONS.filter((o) => o.key !== '1min')
    : MINUTE_OPTIONS,
);
</script>

<template>
  <TabOverflowSwitcher
    :model-value="modelValue"
    :tabs="visibleTabs"
    :more-options="availableMinutes"
    :compact="compact"
    label="图表类型切换"
    @update:model-value="emit('update:modelValue', $event as PeriodType)"
  />
</template>
