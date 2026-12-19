<script setup lang="ts">
import type { MainOverlayType } from '@/types';
import TabOverflowSwitcher, { type SwitcherOption } from './TabOverflowSwitcher.vue';

defineProps<{
  modelValue: MainOverlayType;
  compact?: boolean;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: MainOverlayType];
}>();

const OVERLAYS: readonly SwitcherOption[] = [
  { key: 'MA', label: '均线' },
  { key: 'BOLL', label: 'BOLL' },
];
</script>

<template>
  <TabOverflowSwitcher
    :model-value="modelValue"
    :tabs="OVERLAYS"
    :compact="compact"
    label="主图叠加指标切换"
    @update:model-value="emit('update:modelValue', $event as MainOverlayType)"
  />
</template>
