import { provide, shallowRef, watch, type InjectionKey } from 'vue';
import { SESSION_MINUTES } from '@/utils/minuteAxis';

export interface PlotAxis {
  left: number;
  width: number;
  bar: number;
  step: number;
  /** First bar timestamp and any extra slot (241 samples for 240 minutes). */
  first?: number;
  shift?: number;
  main?: HTMLElement;
}

export function minuteX(axis: PlotAxis, minute: number) {
  const x = ((minute - (axis.first ?? 0)) / axis.step + 0.5) * axis.bar - (axis.shift ?? 0);
  return axis.left + Math.min(axis.width, Math.max(0, x));
}

export function minuteAt(axis: PlotAxis, x: number) {
  if (x <= axis.left) return 0;
  if (x >= axis.left + axis.width) return SESSION_MINUTES;
  const slot = (x - axis.left + (axis.shift ?? 0)) / axis.bar - 0.5;
  return Math.max(0, Math.min(SESSION_MINUTES, Math.round(slot * axis.step) + (axis.first ?? 0)));
}

export function createBoardAxis() {
  const axis = shallowRef<PlotAxis>();
  const cursor = shallowRef<{ source: 'board' | 'minute'; minute: number }>();
  function clear(source?: 'board' | 'minute') {
    if (!source || cursor.value?.source === source) cursor.value = undefined;
  }
  return { axis, cursor, clear };
}

export const boardAxisKey: InjectionKey<ReturnType<typeof createBoardAxis>> = Symbol('boardAxis');

export function provideBoardAxis(stock: () => string) {
  const link = createBoardAxis();
  provide(boardAxisKey, link);
  watch(stock, () => {
    link.axis.value = undefined;
    link.clear();
  }, { flush: 'sync' });
}
