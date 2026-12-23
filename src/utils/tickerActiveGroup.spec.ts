import { expect, it } from 'vitest';
import { isTickerActiveGroupIdWritable, parseTickerActiveGroupId, resolveTickerGroupIdForMode } from './tickerActiveGroup';

it('旧分队只读迁移至重点，拒写无效值', () => {
  for (const id of [-11, -12, -13, -14]) {
    expect(parseTickerActiveGroupId(String(id))).toBe(-1);
    expect(isTickerActiveGroupIdWritable(id)).toBe(false);
  }
  for (const raw of ['', '0', '2abc', '1.1', '-3']) expect(parseTickerActiveGroupId(raw)).toBeNull();
  for (const id of [-1, -2, 3]) expect(parseTickerActiveGroupId(String(id))).toBe(id);
});

it('启动迁移旧模式，保留有效手动选择，等待持仓就绪', () => {
  const opts = { mode: 'group', current: 0, saved: 2, groupIds: [1, 2], hasPositions: false, positionsReady: true } as const;
  expect(resolveTickerGroupIdForMode(opts)).toBe(2);
  expect(resolveTickerGroupIdForMode({ ...opts, mode: 'stage' })).toBe(-1);
  expect(resolveTickerGroupIdForMode({ ...opts, current: 1, mode: 'stage' })).toBe(1);
  expect(resolveTickerGroupIdForMode({ ...opts, saved: 3 })).toBe(-1);
  expect(resolveTickerGroupIdForMode({ ...opts, saved: -2 })).toBe(-1);
  expect(resolveTickerGroupIdForMode({ ...opts, saved: -2, positionsReady: false })).toBe(-2);
  expect(resolveTickerGroupIdForMode({ ...opts, saved: -2, hasPositions: true })).toBe(-2);
});
