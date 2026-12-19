<script setup lang="ts">
import { NModal } from 'naive-ui';
import { X } from '@lucide/vue';
import type { StrategyId } from '@/types';
import StrategyGuideContent from './StrategyGuideContent.vue';

defineProps<{
  show: boolean;
  focusStrategy?: StrategyId | null;
}>();

const emit = defineEmits<{
  'update:show': [val: boolean];
}>();

function close() {
  emit('update:show', false);
}
</script>

<template>
  <NModal :show="show" :mask-closable="true" @update:show="emit('update:show', $event)">
    <div
      class="guide-dialog"
      role="dialog"
      aria-modal="true"
      aria-label="A 股波段策略逻辑与风控说明"
    >
      <header class="guide-header">
        <h2 class="guide-title">A 股波段策略逻辑与风控说明</h2>
        <button
          type="button"
          class="guide-close-btn"
          aria-label="关闭说明"
          title="关闭 (Esc)"
          @click="close"
        >
          <X :size="15" aria-hidden="true" />
        </button>
      </header>

      <StrategyGuideContent :focus-strategy="focusStrategy" :open="show" density="desktop" />

      <footer class="guide-footer">
        <span class="guide-disclaimer">提示：量化模型基于历史统计与纪律化风控，不构成投资建议，请结合仓位控制理性决策。</span>
        <button type="button" class="btn btn-primary" @click="close">我知道了</button>
      </footer>
    </div>
  </NModal>
</template>

<style scoped>
.guide-dialog {
  display: flex;
  flex-direction: column;
  width: 780px;
  max-width: calc(100vw - 48px);
  max-height: calc(100vh - 64px);
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-md);
  font-family: var(--font-sans);
  overflow: hidden;
}

.guide-header {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 14px 20px 10px;
}

.guide-title {
  margin: 0;
  font-size: 14.5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

.guide-close-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
}

.guide-close-btn:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.guide-footer {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 12px 20px;
  border-top: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
}

.guide-disclaimer {
  font-size: 11.5px;
  line-height: 1.4;
  color: var(--color-text-tertiary);
}

.btn-primary {
  flex-shrink: 0;
  white-space: nowrap;
  border: 1px solid transparent;
  background: var(--color-accent);
  color: #fff;
}

.btn-primary:hover {
  filter: brightness(1.1);
}
</style>
