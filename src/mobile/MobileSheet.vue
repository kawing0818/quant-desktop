<script lang="ts">
// Tracks mounted open sheets so Escape closes only the topmost layer.
const openSheetStack: symbol[] = [];
</script>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';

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
const panelRef = ref<HTMLElement | null>(null);

// ── Pull-Down-to-Dismiss Gesture (Top Handle & Header Region, Touch + Mouse) ──
const PULL_ZONE_PX = 90;
const PULL_LOCK_PX = 10;
const PULL_CLOSE_PX = 52;
const PULL_FLICK_PX = 30;
const PULL_FLICK_VELOCITY = 0.35;

const pullOffsetY = ref(0);
const pullDragging = ref(false);
let activePointerId: number | null = null;
let pullStartX = 0;
let pullStartY = 0;
let pullStartTime = 0;
let pullState: 'idle' | 'pending' | 'down' | 'cancelled' = 'idle';
let suppressClickUntil = 0;
let windowListenersAttached = false;

function detachPullWindowListeners() {
  if (!windowListenersAttached || typeof window === 'undefined') return;
  window.removeEventListener('pointermove', onWindowPointerMove);
  window.removeEventListener('pointerup', onWindowPointerEnd);
  window.removeEventListener('pointercancel', onWindowPointerCancel);
  window.removeEventListener('touchmove', onWindowTouchMove);
  windowListenersAttached = false;
}

function resetPull() {
  detachPullWindowListeners();
  activePointerId = null;
  pullState = 'idle';
  pullDragging.value = false;
  pullOffsetY.value = 0;
}

function shouldIgnorePullTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return true;
  if (target.closest('input, textarea, select, canvas, [data-chart-pan]')) return true;
  return false;
}

function onPanelPointerDown(e: PointerEvent) {
  if (!props.closable || !props.open) return;
  if (e.pointerType === 'mouse' && e.button !== 0) return;
  if (shouldIgnorePullTarget(e.target)) return;
  const panel = panelRef.value;
  if (!panel) return;
  const rect = panel.getBoundingClientRect();
  const inHandle = e.target instanceof Element && Boolean(e.target.closest('.m-sheet-handle-hit'));
  if (!inHandle && e.clientY - rect.top > PULL_ZONE_PX) return;

  activePointerId = e.pointerId;
  pullStartX = e.clientX;
  pullStartY = e.clientY;
  pullStartTime = Date.now();
  pullState = 'pending';
  pullDragging.value = false;
  pullOffsetY.value = 0;

  if (!windowListenersAttached && typeof window !== 'undefined') {
    window.addEventListener('pointermove', onWindowPointerMove);
    window.addEventListener('pointerup', onWindowPointerEnd);
    window.addEventListener('pointercancel', onWindowPointerCancel);
    window.addEventListener('touchmove', onWindowTouchMove, { passive: false });
    windowListenersAttached = true;
  }
}

function onWindowTouchMove(e: TouchEvent) {
  if (pullState === 'down' && e.cancelable) {
    e.preventDefault();
  }
}

function onWindowPointerMove(e: PointerEvent) {
  if (activePointerId !== e.pointerId || pullState === 'idle' || pullState === 'cancelled') return;
  const dx = e.clientX - pullStartX;
  const dy = e.clientY - pullStartY;
  if (pullState === 'pending') {
    if (Math.hypot(dx, dy) < PULL_LOCK_PX) return;
    if (dy > PULL_LOCK_PX && Math.abs(dy) > Math.abs(dx) * 1.15) {
      pullState = 'down';
      pullDragging.value = true;
    } else {
      pullState = 'cancelled';
      detachPullWindowListeners();
      return;
    }
  }
  if (pullState === 'down') {
    pullOffsetY.value = Math.max(0, Math.min(300, dy));
  }
}

function onWindowPointerEnd(e: PointerEvent) {
  if (activePointerId !== e.pointerId) return;
  const wasDown = pullState === 'down';
  const dy = e.clientY - pullStartY;
  const elapsed = Math.max(1, Date.now() - pullStartTime);
  const velocity = dy / elapsed;
  resetPull();
  if (!wasDown) return;
  suppressClickUntil = Date.now() + 200;
  if (dy > PULL_CLOSE_PX || (dy > PULL_FLICK_PX && velocity >= PULL_FLICK_VELOCITY)) {
    tryClose();
  }
}

function onWindowPointerCancel(e: PointerEvent) {
  if (activePointerId !== e.pointerId) return;
  resetPull();
}

function onPanelClickCapture(e: MouseEvent) {
  if (Date.now() < suppressClickUntil) {
    e.preventDefault();
    e.stopPropagation();
    suppressClickUntil = 0;
  }
}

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
  resetPull();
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
  ...(pullDragging.value
    ? {
        transform: `translate3d(0, ${Math.round(pullOffsetY.value)}px, 0)`,
        transition: 'none',
      }
    : {}),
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
          ref="panelRef"
          class="m-sheet-panel"
          :class="[`surface-${surface}`, { 'is-clip': overflowHidden, 'is-pulling': pullDragging }]"
          :style="panelStyle"
          role="dialog"
          aria-modal="true"
          :aria-label="label"
          @pointerdown="onPanelPointerDown"
          @click.capture="onPanelClickCapture"
          @dragstart.prevent
        >
          <div class="m-sheet-handle-hit" aria-hidden="true">
            <div class="m-sheet-handle" />
          </div>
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

@media (display-mode: standalone), (display-mode: fullscreen) {
  .m-sheet-backdrop {
    height: 100vh;
    height: 100lvh;
    min-height: 100vh;
  }
}

:global(html.is-standalone) .m-sheet-backdrop {
  height: 100vh;
  height: 100lvh;
  min-height: 100vh;
}

.m-sheet-panel {
  --sheet-h: auto;
  --sheet-max-h: 92%;
  --sheet-bg: var(--color-surface-1);
  --sheet-pad: 10px 14px var(--m-safe-sheet-bottom, max(14px, calc(env(safe-area-inset-bottom, 0px) - 8px)));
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

.m-sheet-panel.is-pulling {
  will-change: transform;
}

.m-sheet-handle-hit {
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 4px 0 6px;
  margin: -4px 0 -4px;
  touch-action: none;
  cursor: grab;
  flex-shrink: 0;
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
