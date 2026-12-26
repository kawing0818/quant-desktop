import { computed, getCurrentInstance, onUnmounted, ref, type CSSProperties } from 'vue';
import {
  createHorizontalSwipeTracker,
  type SwipeBounds,
  type SwipeDirection,
} from '@/mobile/detailSwipe';

export interface UseHorizontalSwipeOptions {
  longPressMs?: number;
  /** Visual follow multiplier applied to offsetX in translate3d (default 0.42). */
  scale?: number;
  /** Transition string when not actively dragging (default 'transform 160ms ease-out'). */
  releaseTransition?: string;
  bounds: () => SwipeBounds;
  /** Return false to ignore pointerdown and cancel tracking. */
  canStart?: (e: PointerEvent) => boolean;
  onCommit: (dir: SwipeDirection) => void;
  /** Optional hook invoked the first time a horizontal drag locks. */
  onLock?: () => void;
  onPointerDownExtra?: (e: PointerEvent) => void;
  onPointerEndExtra?: (e: PointerEvent) => void;
  /** Optional vertical pull-down-to-dismiss mode (e.g. mobile bottom-sheet dialog). */
  pullDown?: {
    isNearTop: (e: PointerEvent) => boolean;
    onDismiss: () => void;
  };
}

/**
 * Reusable pointer + touch horizontal swipe controller built on `createHorizontalSwipeTracker`.
 * Centralizes window listener lifecycle, touchmove scroll-lock prevention, post-drag click
 * suppression, translate3d follow transform, and optional top pull-down dismissal.
 */
export function useHorizontalSwipe(options: UseHorizontalSwipeOptions) {
  const tracker = createHorizontalSwipeTracker(
    options.longPressMs !== undefined ? { longPressMs: options.longPressMs } : undefined,
  );
  const scale = options.scale ?? 0.42;
  const releaseTransition = options.releaseTransition ?? 'transform 160ms ease-out';

  const offsetX = ref(0);
  const offsetY = ref(0);
  const mode = ref<'none' | 'x' | 'down'>('none');
  const dragging = computed(() => mode.value === 'x');
  const direction = ref<SwipeDirection | null>(null);
  const ready = ref(false);

  let pointerId: number | null = null;
  let startX = 0;
  let startY = 0;
  let startTime = 0;
  let nearTop = false;
  let suppressClickUntil = 0;
  let listenersAttached = false;

  function detachListeners() {
    if (!listenersAttached || typeof window === 'undefined') return;
    window.removeEventListener('pointermove', onWindowPointerMove);
    window.removeEventListener('pointerup', onWindowPointerEnd);
    window.removeEventListener('pointercancel', onWindowPointerCancel);
    window.removeEventListener('touchmove', onWindowTouchMove);
    listenersAttached = false;
  }

  function reset() {
    detachListeners();
    tracker.cancel();
    pointerId = null;
    mode.value = 'none';
    offsetX.value = 0;
    offsetY.value = 0;
    direction.value = null;
    ready.value = false;
    nearTop = false;
  }

  function onPointerDown(e: PointerEvent) {
    options.onPointerDownExtra?.(e);
    reset();
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    if (options.canStart && !options.canStart(e)) return;

    pointerId = e.pointerId;
    startX = e.clientX;
    startY = e.clientY;
    startTime = Date.now();
    nearTop = options.pullDown ? options.pullDown.isNearTop(e) : false;
    tracker.start(e.clientX, e.clientY, startTime);

    if (!listenersAttached && typeof window !== 'undefined') {
      window.addEventListener('pointermove', onWindowPointerMove);
      window.addEventListener('pointerup', onWindowPointerEnd);
      window.addEventListener('pointercancel', onWindowPointerCancel);
      window.addEventListener('touchmove', onWindowTouchMove, { passive: false });
      listenersAttached = true;
    }
  }

  function onWindowTouchMove(e: TouchEvent) {
    if (mode.value !== 'none' && e.cancelable) {
      e.preventDefault();
    }
  }

  function onWindowPointerMove(e: PointerEvent) {
    if (pointerId !== e.pointerId) return;
    const dx = e.clientX - startX;
    const dy = e.clientY - startY;

    if (mode.value === 'none' && nearTop && dy > 10 && Math.abs(dy) > Math.abs(dx) * 1.15) {
      mode.value = 'down';
      tracker.cancel();
      offsetY.value = Math.max(0, Math.min(280, dy));
      return;
    }

    if (mode.value === 'down') {
      offsetY.value = Math.max(0, Math.min(280, dy));
      return;
    }

    const res = tracker.move(e.clientX, e.clientY, Date.now(), options.bounds());
    if (res.locked) {
      if (mode.value !== 'x') options.onLock?.();
      mode.value = 'x';
      offsetX.value = res.offsetX;
      direction.value = res.direction;
      ready.value = res.ready;
    }
  }

  function onWindowPointerEnd(e: PointerEvent) {
    if (pointerId !== e.pointerId) return;
    options.onPointerEndExtra?.(e);
    const prevMode = mode.value;
    const dy = e.clientY - startY;
    const elapsed = Math.max(1, Date.now() - startTime);
    const dir =
      prevMode === 'x'
        ? tracker.end(e.clientX, e.clientY, Date.now(), options.bounds())
        : null;
    reset();

    if (prevMode !== 'none') {
      suppressClickUntil = Date.now() + 180;
    }
    if (prevMode === 'down') {
      if (dy > 52 || (dy > 30 && dy / elapsed >= 0.35)) {
        options.pullDown?.onDismiss();
      }
      return;
    }
    if (dir) options.onCommit(dir);
  }

  function onWindowPointerCancel(e: PointerEvent) {
    if (pointerId !== e.pointerId) return;
    options.onPointerEndExtra?.(e);
    reset();
  }

  function onClickCapture(e: MouseEvent) {
    if (Date.now() < suppressClickUntil) {
      e.preventDefault();
      e.stopPropagation();
      suppressClickUntil = 0;
    }
  }

  const style = computed<CSSProperties | undefined>(() => {
    if (mode.value === 'down') {
      return {
        transform: `translate3d(0, ${Math.round(offsetY.value)}px, 0)`,
        transition: 'none',
      };
    }
    if (mode.value === 'x' || offsetX.value !== 0) {
      return {
        transform: `translate3d(${Math.round(offsetX.value * scale)}px, 0, 0)`,
        transition: mode.value === 'x' ? 'none' : releaseTransition,
      };
    }
    return undefined;
  });

  if (getCurrentInstance()) onUnmounted(reset);

  return {
    offsetX,
    offsetY,
    mode,
    dragging,
    direction,
    ready,
    style,
    onPointerDown,
    onClickCapture,
    reset,
  };
}
