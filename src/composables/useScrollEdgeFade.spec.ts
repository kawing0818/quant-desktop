// @vitest-environment happy-dom
import { describe, expect, it } from 'vitest';
import { ref } from 'vue';
import { useScrollEdgeFade } from './useScrollEdgeFade';

function makeScrollContainer(scrollLeft: number, clientWidth: number, scrollWidth: number) {
  const el = document.createElement('div');
  Object.defineProperties(el, {
    scrollLeft: { value: scrollLeft, writable: true, configurable: true },
    clientWidth: { value: clientWidth, configurable: true },
    scrollWidth: { value: scrollWidth, configurable: true },
  });
  return el;
}

describe('useScrollEdgeFade', () => {
  it('computes left/right edge fade flags with tolerance', () => {
    const el = ref<HTMLElement | null>(makeScrollContainer(0, 100, 200));
    const { canScrollLeft, canScrollRight, update } = useScrollEdgeFade(el);

    update();
    expect(canScrollLeft.value).toBe(false);
    expect(canScrollRight.value).toBe(true);

    el.value!.scrollLeft = 50;
    update();
    expect(canScrollLeft.value).toBe(true);
    expect(canScrollRight.value).toBe(true);

    el.value!.scrollLeft = 100;
    update();
    expect(canScrollLeft.value).toBe(true);
    expect(canScrollRight.value).toBe(false);

    el.value = null;
    update();
    expect(canScrollLeft.value).toBe(false);
    expect(canScrollRight.value).toBe(false);
  });
});
