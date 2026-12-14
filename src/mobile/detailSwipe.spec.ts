import { describe, expect, it } from 'vitest';
import {
  createHorizontalSwipeTracker,
  resolveNavigableItems,
  resolveSwipeNeighbors,
} from './detailSwipe';
import type { MobileTickerItem } from './types';

function makeItem(kind: 'index' | 'stock', code: string, name: string): MobileTickerItem {
  return {
    key: `${kind}:CN:${code}`,
    kind,
    code,
    market: 'CN',
    name,
    price: 10,
    change: 0.1,
    change_pct: 1,
    prev_close: 9.9,
    quote_time: null,
  };
}

describe('detailSwipe 导航列表与邻近标的解析', () => {
  const idx1 = makeItem('index', 'sh000001', '上证指数');
  const idx2 = makeItem('index', 'sz399006', '创业板指');
  const s1 = makeItem('stock', 'sz002164', '宁波东力');
  const s2 = makeItem('stock', 'sh600519', '贵州茅台');
  const s3 = makeItem('stock', 'sz300750', '宁德时代');
  const otherGroupStock = makeItem('stock', 'sz000001', '平安银行');

  it('点开指数时仅在指数序列中切换；点开自选股时在当前分组股票中切换', () => {
    expect(
      resolveNavigableItems(idx1, [idx1, idx2], [s1, s2, s3], [idx1, idx2, s1, s2, s3, otherGroupStock]),
    ).toEqual([idx1, idx2]);

    expect(
      resolveNavigableItems(s2, [idx1, idx2], [s1, s2, s3], [idx1, idx2, s1, s2, s3, otherGroupStock]),
    ).toEqual([s1, s2, s3]);

    // 标的被同步移出当前分组时回落到全部自选股，不丢失抽屉状态
    expect(
      resolveNavigableItems(
        otherGroupStock,
        [idx1, idx2],
        [s1, s2],
        [idx1, idx2, s1, s2, otherGroupStock],
      ),
    ).toEqual([s1, s2, otherGroupStock]);
  });

  it('resolveSwipeNeighbors 准确返回首/中/尾位置的上一个与下一个', () => {
    expect(resolveSwipeNeighbors([s1, s2, s3], s1.key)).toEqual({
      index: 0,
      total: 3,
      prev: null,
      next: s2,
    });
    expect(resolveSwipeNeighbors([s1, s2, s3], s2.key)).toEqual({
      index: 1,
      total: 3,
      prev: s1,
      next: s3,
    });
    expect(resolveSwipeNeighbors([s1, s2, s3], s3.key)).toEqual({
      index: 2,
      total: 3,
      prev: s2,
      next: null,
    });
  });
});

describe('createHorizontalSwipeTracker 左右滑手势状态机', () => {
  it('左滑超过阈值切下一个，右滑超过阈值切上一个', () => {
    const tracker = createHorizontalSwipeTracker();
    const bounds = { hasPrev: true, hasNext: true };

    tracker.start(200, 300, 1000);
    const m1 = tracker.move(130, 308, 1120, bounds);
    expect(m1).toMatchObject({ locked: true, direction: 'next', ready: true, offsetX: -70 });
    expect(tracker.end(130, 308, 1150, bounds)).toBe('next');

    tracker.start(100, 300, 2000);
    const m2 = tracker.move(175, 295, 2120, bounds);
    expect(m2).toMatchObject({ locked: true, direction: 'prev', ready: true, offsetX: 75 });
    expect(tracker.end(175, 295, 2150, bounds)).toBe('prev');
  });

  it('快速短距轻扫同样能触发切换，慢速未达阈值则回弹', () => {
    const tracker = createHorizontalSwipeTracker();
    const bounds = { hasPrev: true, hasNext: true };

    // 40px / 80ms = 0.5 px/ms >= 0.35 -> 触发
    tracker.start(200, 300, 1000);
    tracker.move(160, 302, 1070, bounds);
    expect(tracker.end(160, 302, 1080, bounds)).toBe('next');

    // 40px / 300ms = 0.13 px/ms < 0.35 且 < 56px -> 不触发
    tracker.start(200, 300, 2000);
    tracker.move(160, 302, 2250, bounds);
    expect(tracker.end(160, 302, 2300, bounds)).toBeNull();
  });

  it('首尾边界只给轻阻尼反馈，不触发越界切换', () => {
    const tracker = createHorizontalSwipeTracker();
    const firstBounds = { hasPrev: false, hasNext: true };

    tracker.start(100, 300, 1000);
    const m = tracker.move(220, 304, 1100, firstBounds);
    expect(m.locked).toBe(true);
    expect(m.direction).toBe('prev');
    expect(m.ready).toBe(false);
    expect(m.offsetX).toBe(30); // 120 * 0.25
    expect(tracker.end(220, 304, 1120, firstBounds)).toBeNull();
  });

  it('纵向滑动优先与长按十字线查价均不触发切股', () => {
    const tracker = createHorizontalSwipeTracker();
    const bounds = { hasPrev: true, hasNext: true };

    // 纵向拖动后即使横向拐出也不应切股
    tracker.start(200, 300, 1000);
    expect(tracker.move(204, 330, 1050, bounds).locked).toBe(false);
    expect(tracker.move(100, 335, 1100, bounds).locked).toBe(false);
    expect(tracker.end(100, 335, 1120, bounds)).toBeNull();

    // 长按 400ms 后再水平拖动（分时图查价十字线）
    tracker.start(200, 300, 2000);
    expect(tracker.move(202, 301, 2300, bounds).locked).toBe(false);
    expect(tracker.move(110, 302, 2400, bounds).locked).toBe(false);
    expect(tracker.end(110, 302, 2450, bounds)).toBeNull();
  });
});
