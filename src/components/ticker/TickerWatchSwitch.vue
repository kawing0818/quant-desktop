<script setup lang="ts">
import { ArrowLeftRight } from '@lucide/vue';
const delta = defineModel<boolean>({ required: true });
</script>

<template>
  <button
    type="button"
    class="ticker-group-tab column-toggle"
    :aria-description="delta ? '切换到盈亏和策略信号' : '切换到较昨同期增缩量'"
    aria-label="显示增缩量"
    :aria-pressed="delta"
    @mousedown.stop
    @click.stop="delta = !delta"
  >
    {{ delta ? '增缩量' : '盈亏 / 信号' }}
    <ArrowLeftRight :size="10" aria-hidden="true" />
  </button>
</template>

<style scoped>
.column-toggle { margin-left: auto; padding: 0 2px; color: var(--color-text-secondary); }
</style>
