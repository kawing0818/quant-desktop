<script lang="ts">
// Tracks mounted open sheets so Escape closes only the topmost layer.
const openSheetStack: symbol[] = [];
</script>

<script setup lang="ts">
import { computed, onBeforeUnmount, watch } from 'vue';

const props = withDefaults(
  defineProps<{
    open: boolean;
    label: string;
    zIndex?: number;
    height?: string;
    maxHeight?: string;
    surface?: '0' | '1';
    padding?: string;
    gap?: string;
    overflowHidden?: boolean;
    closable?: boolean;
    handleMargin?: string;
  }>(),
  {
    zIndex: 310,
    height: undefined,
    maxHeight: undefined,
    surface: '1',
    padding: undefined,
    gap: undefined,
    overflowHidden: false,
    closable: true,
    handleMargin: undefined,
  },
);

const emit = defineEmits<{
  close: [];
}>();

const sheetId = Symbol('MobileSheet');

function tryClose() {
  if (props.closable) emit('close');
}

function onKeydown(e: KeyboardEvent) {
  if (e.key !== 'Escape' || e.isComposing || !props.closable) return;
  if (openSheetStack[openSheetStack.length - 1] !== sheetId) return;
  e.preventDefault();
  e.stopImmediatePropagation();
  emit('close');
}

function registerSheet() {
  if (!openSheetStack.includes(sheetId)) openSheetStack.push(sheetId);
  if (typeof window !== 'undefined') {
    window.addEventListener('keydown', onKeydown, true);
  }
}

function unregisterSheet() {
  const idx = openSheetStack.indexOf(sheetId);
  if (idx >= 0) openSheetStack.splice(idx, 1);
  if (typeof window !== 'undefined') {
    window.removeEventListener('keydown', onKeydown, true);
  }
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) registerSheet();
    else unregisterSheet();
  },
  { immediate: true },
);

onBeforeUnmount(unregisterSheet);

const panelStyle = computed(() => ({
  ...(props.height ? { '--sheet-h': props.height } : {}),
  ...(props.maxHeight ? { '--sheet-max-h': props.maxHeight } : {}),
  ...(props.padding ? { '--sheet-pad': props.padding } : {}),
  ...(props.gap ? { '--sheet-gap': props.gap } : {}),
  ...(props.handleMargin ? { '--sheet-handle-m': props.handleMargin } : {}),
}));
</script>

<template>
  <Teleport to="body">
    <Transition name="sheet">
      <div
        v-if="open"
        class="m-sheet-backdrop"
        :style="{ zIndex }"
        @click.self="tryClose"
      >
        <div
          class="m-sheet-panel"
          :class="[`surface-${surface}`, { 'is-clip': overflowHidden }]"
          :style="panelStyle"
          role="dialog"
          aria-modal="true"
          :aria-label="label"
        >
          <div class="m-sheet-handle" aria-hidden="true" />
          <slot name="header" />
          <slot />
          <slot name="footer" />
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.m-sheet-backdrop {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.56);
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
}

.m-sheet-panel {
  --sheet-h: auto;
  --sheet-max-h: 92dvh;
  --sheet-bg: var(--color-surface-1);
  --sheet-pad: 8px 14px calc(14px + env(safe-area-inset-bottom, 0px));
  --sheet-gap: 10px;
  --sheet-handle-m: 0 auto 2px;
  background: var(--sheet-bg);
  border-top: 1px solid var(--color-border-1);
  border-radius: 16px 16px 0 0;
  height: var(--sheet-h);
  max-height: var(--sheet-max-h);
  padding: var(--sheet-pad);
  display: flex;
  flex-direction: column;
  gap: var(--sheet-gap);
  box-shadow: var(--shadow-md);
}

.m-sheet-panel.surface-0 {
  --sheet-bg: var(--color-surface-0);
}

.m-sheet-panel.is-clip {
  overflow: hidden;
}

.m-sheet-handle {
  width: 36px;
  height: 4px;
  border-radius: 2px;
  background: var(--color-border-1);
  margin: var(--sheet-handle-m);
  flex-shrink: 0;
}

.sheet-enter-active,
.sheet-leave-active {
  transition: opacity 170ms ease;
}

.sheet-enter-active .m-sheet-panel,
.sheet-leave-active .m-sheet-panel {
  transition: transform 190ms ease;
}

.sheet-enter-from,
.sheet-leave-to {
  opacity: 0;
}

.sheet-enter-from .m-sheet-panel,
.sheet-leave-to .m-sheet-panel {
  transform: translateY(100%);
}
</style>
