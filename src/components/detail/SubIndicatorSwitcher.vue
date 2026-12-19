<script setup lang="ts">
import type { SubIndicatorType } from '@/types';
import TabOverflowSwitcher, { type SwitcherOption } from './TabOverflowSwitcher.vue';

defineProps<{
  modelValue: SubIndicatorType;
  compact?: boolean;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: SubIndicatorType];
}>();

const TABS: readonly SwitcherOption[] = [
  { key: 'VOL', label: '成交量' },
  { key: 'MACD', label: 'MACD' },
];

const MORE_OPTIONS: readonly SwitcherOption[] = [
  { key: 'KDJ', label: 'KDJ' },
  { key: 'RSI', label: 'RSI' },
];
</script>

<template>
  <TabOverflowSwitcher
    :model-value="modelValue"
    :tabs="TABS"
    :more-options="MORE_OPTIONS"
    :compact="compact"
    menu-align="right"
    label="副图指标切换"
    @update:model-value="emit('update:modelValue', $event as SubIndicatorType)"
  />
</template>
