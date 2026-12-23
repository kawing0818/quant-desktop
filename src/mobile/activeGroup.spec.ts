import { expect, it } from 'vitest';
import { MOBILE_POSITIONS_GROUP, normalizeSavedMobileGroupName, resolveMobileActiveGroupName } from './activeGroup';

it('旧分队和信号页回到首组，保留有效的上次分组', () => {
  const opts = { groupNames: ['自选股', '科技'], current: '', saved: ' 科技 ', hasPositions: false };
  expect(resolveMobileActiveGroupName(opts)).toBe('科技');
  for (const saved of ['__stage:wait_b_wave__', '__signals__']) {
    expect(normalizeSavedMobileGroupName(saved)).toBe('');
    expect(resolveMobileActiveGroupName({ ...opts, saved })).toBe('自选股');
  }
  const current = resolveMobileActiveGroupName({ ...opts, groupNames: ['自选股'] });
  expect(current).toBe('自选股');
  expect(resolveMobileActiveGroupName({ ...opts, current })).toBe('科技');
});

it('仅在有持仓时恢复持仓页', () => {
  const opts = { groupNames: ['自选股'], current: '', saved: MOBILE_POSITIONS_GROUP, hasPositions: true };
  expect(resolveMobileActiveGroupName(opts)).toBe(MOBILE_POSITIONS_GROUP);
  expect(resolveMobileActiveGroupName({ ...opts, hasPositions: false })).toBe('自选股');
});
