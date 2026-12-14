import type { MobileTickerItem } from './types';

export type SwipeDirection = 'prev' | 'next';

export interface SwipeNeighbors {
  index: number;
  total: number;
  prev: MobileTickerItem | null;
  next: MobileTickerItem | null;
}

export interface SwipeBounds {
  hasPrev: boolean;
  hasNext: boolean;
}

export interface SwipeMoveResult {
  /** 是否已锁定为水平切股手势 */
  locked: boolean;
  /** 视觉跟手位移（px，负值向左、正值向右） */
  offsetX: number;
  /** 当前拖拽指向的切换方向（左滑 -> next，右滑 -> prev） */
  direction: SwipeDirection | null;
  /** 是否已跨过松手即切换的阈值（且该方向存在邻近标的） */
  ready: boolean;
}

export interface HorizontalSwipeOptions {
  /** 开始判定方向前的最小移动距离（px） */
  lockDistance?: number;
  /** 水平位移需超过垂直位移的倍数，防止纵向滚动误触 */
  horizontalRatio?: number;
  /** 落指后原地停留超过该时长才开始移动，视为长按十字线查价，让位给图表 */
  longPressMs?: number;
  /** 松手即切换的水平位移阈值（px） */
  commitDistance?: number;
  /** 快速轻扫的最小位移（px） */
  flickDistance?: number;
  /** 快速轻扫的最小速度（px/ms） */
  flickVelocity?: number;
  /** 存在邻近标的时的最大跟手位移（px） */
  maxFollowOffset?: number;
  /** 到达首尾边界时的阻尼系数 */
  boundaryDamping?: number;
  /** 到达首尾边界时的最大橡皮筋位移（px） */
  maxBoundaryOffset?: number;
}

/**
 * 决定移动端详情抽屉内左右切换所遍历的标的列表：
 * - 点开指数 → 在顶部固定指数序列中切换；
 * - 点开自选股 → 在当前选中分组的可见股票序列中切换（兜底回落全部自选股）。
 */
export function resolveNavigableItems(
  selectedItem: MobileTickerItem | null,
  indexItems: readonly MobileTickerItem[],
  activeGroupStocks: readonly MobileTickerItem[],
  allItems: readonly MobileTickerItem[],
): MobileTickerItem[] {
  if (!selectedItem) return [];
  if (selectedItem.kind === 'index') {
    if (indexItems.some((it) => it.key === selectedItem.key)) {
      return [...indexItems];
    }
    return [selectedItem];
  }
  if (activeGroupStocks.some((it) => it.key === selectedItem.key)) {
    return [...activeGroupStocks];
  }
  const allStocks = allItems.filter((it) => it.kind === 'stock');
  if (allStocks.some((it) => it.key === selectedItem.key)) {
    return allStocks;
  }
  return [selectedItem];
}

export function resolveSwipeNeighbors(
  items: readonly MobileTickerItem[],
  currentKey: string | null | undefined,
): SwipeNeighbors {
  if (!currentKey || items.length === 0) {
    return { index: -1, total: items.length, prev: null, next: null };
  }
  const index = items.findIndex((it) => it.key === currentKey);
  if (index < 0) {
    return { index: -1, total: items.length, prev: null, next: null };
  }
  return {
    index,
    total: items.length,
    prev: index > 0 ? items[index - 1] : null,
    next: index < items.length - 1 ? items[index + 1] : null,
  };
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.min(Math.max(v, lo), hi);
}

/**
 * 移动端详情抽屉左右滑动切股手势状态机（纯逻辑，便于单测）。
 *
 * 约定：
 * - 左滑（手指从右向左，dx < 0）→ 切换下一个标的（`next`）；
 * - 右滑（手指从左向右，dx > 0）→ 切换上一个标的（`prev`）；
 * - 长按停留后再拖动 → 让位给 klinecharts 十字线查价，不切股；
 * - 纵向主导滑动 → 立刻放弃水平锁定，不干扰滚动。
 */
export function createHorizontalSwipeTracker(options: HorizontalSwipeOptions = {}) {
  const lockDistance = options.lockDistance ?? 10;
  const horizontalRatio = options.horizontalRatio ?? 1.35;
  const longPressMs = options.longPressMs ?? 320;
  const commitDistance = options.commitDistance ?? 56;
  const flickDistance = options.flickDistance ?? 32;
  const flickVelocity = options.flickVelocity ?? 0.35;
  const maxFollowOffset = options.maxFollowOffset ?? 120;
  const boundaryDamping = options.boundaryDamping ?? 0.25;
  const maxBoundaryOffset = options.maxBoundaryOffset ?? 36;

  let active = false;
  let axis: 'pending' | 'horizontal' | 'vertical' | 'cancelled' = 'pending';
  let startX = 0;
  let startY = 0;
  let startTime = 0;

  function reset() {
    active = false;
    axis = 'pending';
    startX = 0;
    startY = 0;
    startTime = 0;
  }

  function start(x: number, y: number, now: number) {
    active = true;
    axis = 'pending';
    startX = x;
    startY = y;
    startTime = now;
  }

  function move(x: number, y: number, now: number, bounds: SwipeBounds): SwipeMoveResult {
    if (!active || axis === 'vertical' || axis === 'cancelled') {
      return { locked: false, offsetX: 0, direction: null, ready: false };
    }

    const dx = x - startX;
    const dy = y - startY;
    const absX = Math.abs(dx);
    const absY = Math.abs(dy);

    if (axis === 'pending') {
      const dist = Math.hypot(dx, dy);
      if (dist < lockDistance) {
        return { locked: false, offsetX: 0, direction: null, ready: false };
      }
      // 原地按住超过长按阈值后再滑动：属于分时图长按查价十字线，取消切股
      if (now - startTime >= longPressMs) {
        axis = 'cancelled';
        return { locked: false, offsetX: 0, direction: null, ready: false };
      }
      if (absX >= lockDistance && absX > absY * horizontalRatio) {
        axis = 'horizontal';
      } else {
        axis = 'vertical';
        return { locked: false, offsetX: 0, direction: null, ready: false };
      }
    }

    const direction: SwipeDirection | null = dx < 0 ? 'next' : dx > 0 ? 'prev' : null;
    const canSwitch =
      direction === 'next' ? bounds.hasNext : direction === 'prev' ? bounds.hasPrev : false;

    const offsetX = canSwitch
      ? clamp(dx, -maxFollowOffset, maxFollowOffset)
      : clamp(dx * boundaryDamping, -maxBoundaryOffset, maxBoundaryOffset);

    const ready = canSwitch && absX >= commitDistance;
    return { locked: true, offsetX, direction, ready };
  }

  function end(x: number, _y: number, now: number, bounds: SwipeBounds): SwipeDirection | null {
    if (!active || axis !== 'horizontal') {
      reset();
      return null;
    }

    const dx = x - startX;
    const absX = Math.abs(dx);
    const elapsed = Math.max(1, now - startTime);
    const velocity = absX / elapsed;
    const direction: SwipeDirection | null = dx < 0 ? 'next' : dx > 0 ? 'prev' : null;

    reset();

    if (!direction) return null;
    const canSwitch = direction === 'next' ? bounds.hasNext : bounds.hasPrev;
    if (!canSwitch) return null;

    if (absX >= commitDistance || (absX >= flickDistance && velocity >= flickVelocity)) {
      return direction;
    }
    return null;
  }

  function cancel() {
    reset();
  }

  return { start, move, end, cancel };
}
