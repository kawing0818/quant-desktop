<script setup lang="ts">
import { X } from '@lucide/vue';
import StrategyGuideContent from '@/components/strategy/StrategyGuideContent.vue';
import MobileSheet from './MobileSheet.vue';

defineProps<{
  open: boolean;
}>();

const emit = defineEmits<{
  close: [];
}>();
</script>

<template>
  <MobileSheet
    :open="open"
    label="趋势分时回调说明与风控"
    :z-index="430"
    height="86dvh"
    max-height="86dvh"
    surface="0"
    padding="0"
    gap="0"
    handle-margin="7px auto 2px"
    overflow-hidden
    @close="emit('close')"
  >
    <template #header>
      <header class="guide-head">
        <h3 class="guide-title">趋势分时回调说明与风控</h3>
        <button type="button" class="guide-close" aria-label="关闭" @click="emit('close')">
          <X :size="16" />
        </button>
      </header>
    </template>

    <StrategyGuideContent :open="open" density="mobile" />

    <template #footer>
      <footer class="guide-foot">
        <span class="guide-note">模型仅供纪律化辅助参考，不构成投资建议。</span>
        <button type="button" class="guide-ok" @click="emit('close')">我知道了</button>
      </footer>
    </template>
  </MobileSheet>
</template>

<style scoped>
.guide-head {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 4px 14px 8px;
}

.guide-title {
  margin: 0;
  font-size: 15px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.guide-close {
  width: 28px;
  height: 28px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}

.guide-foot {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 14px calc(12px + env(safe-area-inset-bottom, 0px));
  border-top: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
}

.guide-note {
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.guide-ok {
  flex-shrink: 0;
  height: 32px;
  padding: 0 14px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-accent);
  color: #ffffff;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
}
</style>
