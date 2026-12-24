import { expect, it } from 'vitest';
import { isTickerActiveGroupIdWritable, parseTickerActiveGroupId, resolveTickerGroupIdForMode } from './tickerActiveGroup';

it('旧持仓与分队只读迁移至盯盘，拒写无效值', () => {
  for (const id of [-2, -11, -12, -13, -14]) {
    expect(parseTickerActiveGroupId(String(id))).toBe(-1);
    expect(isTickerActiveGroupIdWritable(id)).toBe(false);
  }
  for (const raw of ['', '0', '2abc', '1.1', '-3']) expect(parseTickerActiveGroupId(raw)).toBeNull();
  for (const id of [-1, 3]) expect(parseTickerActiveGroupId(String(id))).toBe(id);
});

it('启动迁移旧模式，保留有效手动选择，持仓加载状态不影响迁移', () => {
  const opts = { mode: 'group', current: 0, saved: 2, groupIds: [1, 2], hasPositions: false, positionsReady: true } as const;
  expect(resolveTickerGroupIdForMode(opts)).toBe(2);
  expect(resolveTickerGroupIdForMode({ ...opts, mode: 'stage' })).toBe(-1);
  expect(resolveTickerGroupIdForMode({ ...opts, current: 1, mode: 'stage' })).toBe(1);
  expect(resolveTickerGroupIdForMode({ ...opts, saved: 3 })).toBe(-1);
  expect(resolveTickerGroupIdForMode({ ...opts, saved: -2 })).toBe(-1);
  expect(resolveTickerGroupIdForMode({ ...opts, saved: -2, positionsReady: false })).toBe(-1);
  expect(resolveTickerGroupIdForMode({ ...opts, saved: -2, hasPositions: true })).toBe(-1);
});
