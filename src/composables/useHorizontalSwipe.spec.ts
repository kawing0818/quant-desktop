// @vitest-environment happy-dom
import { describe, expect, it, vi } from 'vitest';
import { useHorizontalSwipe } from './useHorizontalSwipe';

function makePointerEvent(
  type: string,
  init: { pointerId?: number; clientX?: number; clientY?: number; pointerType?: string; button?: number },
): PointerEvent {
  const evt = new Event(type, { bubbles: true, cancelable: true }) as PointerEvent;
  Object.defineProperties(evt, {
    pointerId: { value: init.pointerId ?? 1 },
    clientX: { value: init.clientX ?? 0 },
    clientY: { value: init.clientY ?? 0 },
    pointerType: { value: init.pointerType ?? 'touch' },
    button: { value: init.button ?? 0 },
  });
  return evt;
}

describe('useHorizontalSwipe', () => {
  it('commits horizontal swipe and suppresses immediate trailing click', () => {
    const onCommit = vi.fn();
    const swipe = useHorizontalSwipe({
      bounds: () => ({ hasPrev: true, hasNext: true }),
      onCommit,
    });

    swipe.onPointerDown(makePointerEvent('pointerdown', { pointerId: 1, clientX: 200, clientY: 100 }));
    window.dispatchEvent(makePointerEvent('pointermove', { pointerId: 1, clientX: 110, clientY: 102 }));
    expect(swipe.dragging.value).toBe(true);
    expect(swipe.direction.value).toBe('next');
    expect(swipe.ready.value).toBe(true);
    expect(swipe.style.value?.transform).toContain('translate3d(');

    window.dispatchEvent(makePointerEvent('pointerup', { pointerId: 1, clientX: 110, clientY: 102 }));
    expect(onCommit).toHaveBeenCalledWith('next');
    expect(swipe.dragging.value).toBe(false);

    const click = new MouseEvent('click', { bubbles: true, cancelable: true });
    const stopSpy = vi.spyOn(click, 'stopPropagation');
    swipe.onClickCapture(click);
    expect(click.defaultPrevented).toBe(true);
    expect(stopSpy).toHaveBeenCalledTimes(1);
  });

  it('ignores non-primary mouse button and honors canStart=false', () => {
    const onCommit = vi.fn();
    const swipe = useHorizontalSwipe({
      bounds: () => ({ hasPrev: true, hasNext: true }),
      canStart: () => false,
      onCommit,
    });

    swipe.onPointerDown(makePointerEvent('pointerdown', { pointerId: 2, pointerType: 'mouse', button: 2, clientX: 200, clientY: 100 }));
    swipe.onPointerDown(makePointerEvent('pointerdown', { pointerId: 3, pointerType: 'touch', clientX: 200, clientY: 100 }));
    window.dispatchEvent(makePointerEvent('pointermove', { pointerId: 3, clientX: 100, clientY: 100 }));
    window.dispatchEvent(makePointerEvent('pointerup', { pointerId: 3, clientX: 100, clientY: 100 }));

    expect(swipe.dragging.value).toBe(false);
    expect(onCommit).not.toHaveBeenCalled();
  });

  it('supports vertical pull-down dismiss when near top handle', () => {
    const onCommit = vi.fn();
    const onDismiss = vi.fn();
    const swipe = useHorizontalSwipe({
      bounds: () => ({ hasPrev: true, hasNext: true }),
      onCommit,
      pullDown: {
        isNearTop: () => true,
        onDismiss,
      },
    });

    swipe.onPointerDown(makePointerEvent('pointerdown', { pointerId: 4, clientX: 150, clientY: 20 }));
    window.dispatchEvent(makePointerEvent('pointermove', { pointerId: 4, clientX: 152, clientY: 95 }));
    expect(swipe.mode.value).toBe('down');
    expect(swipe.style.value?.transform).toBe('translate3d(0, 75px, 0)');

    window.dispatchEvent(makePointerEvent('pointerup', { pointerId: 4, clientX: 152, clientY: 95 }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
    expect(onCommit).not.toHaveBeenCalled();
    expect(swipe.mode.value).toBe('none');
  });
});
