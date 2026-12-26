import { getCurrentInstance, nextTick, onUnmounted, ref, watch, type Ref } from 'vue';

export interface ScrollEdgeFadeOptions {
  /** Edge threshold in px to prevent fractional-pixel flicker (default 1). */
  tolerance?: number;
  /** CSS selector for the active child element used by `scrollActiveIntoView`. */
  activeSelector?: string;
  /** Horizontal edge padding in px kept clear of edge-fade masks (default 16). */
  pad?: number;
}

/**
 * Tracks horizontal scroll overflow (`canScrollLeft` / `canScrollRight`) for
 * `.qd-scroll-x` strips via ResizeObserver + scroll events, and exposes
 * `scrollActiveIntoView` to keep the active tab clear of edge-fade masks.
 */
export function useScrollEdgeFade(
  el: Ref<HTMLElement | null>,
  options: ScrollEdgeFadeOptions = {},
) {
  const tolerance = options.tolerance ?? 1;
  const pad = options.pad ?? 16;

  const canScrollLeft = ref(false);
  const canScrollRight = ref(false);
  let observer: ResizeObserver | null = null;

  function update() {
    const node = el.value;
    if (!node) {
      canScrollLeft.value = false;
      canScrollRight.value = false;
      return;
    }
    canScrollLeft.value = node.scrollLeft > tolerance;
    canScrollRight.value = node.scrollLeft + node.clientWidth < node.scrollWidth - tolerance;
  }

  function scrollActiveIntoView(behavior: ScrollBehavior = 'auto') {
    const container = el.value;
    if (!container || !options.activeSelector) return;
    const active = container.querySelector<HTMLElement>(options.activeSelector);
    if (!active) return;

    const cRect = container.getBoundingClientRect();
    const tRect = active.getBoundingClientRect();
    let delta = 0;
    if (tRect.left < cRect.left + pad) {
      delta = tRect.left - cRect.left - pad;
    } else if (tRect.right > cRect.right - pad) {
      delta = tRect.right - cRect.right + pad;
    }
    if (delta !== 0) {
      if (behavior === 'smooth' && typeof container.scrollBy === 'function') {
        container.scrollBy({ left: delta, behavior: 'smooth' });
      } else {
        container.scrollLeft += delta;
      }
    }
    update();
  }

  function disconnect() {
    observer?.disconnect();
    observer = null;
  }

  watch(
    el,
    (node) => {
      disconnect();
      if (node && typeof ResizeObserver !== 'undefined') {
        observer = new ResizeObserver(() => update());
        observer.observe(node);
      }
      void nextTick(update);
    },
    { immediate: true },
  );

  if (getCurrentInstance()) onUnmounted(disconnect);

  return {
    canScrollLeft,
    canScrollRight,
    update,
    scrollActiveIntoView,
  };
}
