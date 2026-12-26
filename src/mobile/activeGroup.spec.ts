import { expect, it } from 'vitest';
import { normalizeSavedMobileGroupName, resolveMobileActiveGroupName } from './activeGroup';

it('旧分队、信号页和持仓页回到首组，保留有效的上次分组', () => {
  const opts = { groupNames: ['自选股', '科技'], current: '', saved: ' 科技 ' };
  expect(resolveMobileActiveGroupName(opts)).toBe('科技');
  for (const saved of ['__stage:wait_b_wave__', '__signals__', '__positions__']) {
    expect(normalizeSavedMobileGroupName(saved)).toBe('');
    expect(resolveMobileActiveGroupName({ ...opts, saved })).toBe('自选股');
  }
  const current = resolveMobileActiveGroupName({ ...opts, groupNames: ['自选股'] });
  expect(current).toBe('自选股');
  expect(resolveMobileActiveGroupName({ ...opts, current })).toBe('科技');
});
