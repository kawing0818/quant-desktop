import { expect, it } from 'vitest';
import {
  MOBILE_WATCH_GROUP_KEY,
  normalizeSavedMobileGroupName,
  resolveMobileActiveGroupName,
} from './activeGroup';

it('旧分队、信号页和持仓页迁移至盯盘，保留有效的当前/上次分组', () => {
  const opts = { groupNames: ['自选股', '科技'], current: '', saved: ' 科技 ' };
  expect(resolveMobileActiveGroupName(opts)).toBe('科技');
  for (const saved of ['__watch__', '__stage:wait_b_wave__', '__signals__', '__positions__']) {
    expect(normalizeSavedMobileGroupName(saved)).toBe(MOBILE_WATCH_GROUP_KEY);
    expect(resolveMobileActiveGroupName({ ...opts, saved })).toBe(MOBILE_WATCH_GROUP_KEY);
  }
  expect(resolveMobileActiveGroupName({ groupNames: ['自选股'], current: '', saved: '' })).toBe(
    MOBILE_WATCH_GROUP_KEY,
  );
  // 当前手动切换到的有效分组优先于历史 saved
  expect(
    resolveMobileActiveGroupName({
      groupNames: ['自选股', '科技'],
      current: '科技',
      saved: '自选股',
    }),
  ).toBe('科技');
  // 当前分组被删后，若 saved 仍有效则回退 saved，否则回到盯盘
  expect(
    resolveMobileActiveGroupName({
      groupNames: ['自选股'],
      current: '科技',
      saved: '自选股',
    }),
  ).toBe('自选股');
  expect(
    resolveMobileActiveGroupName({
      groupNames: ['自选股'],
      current: '科技',
      saved: '已删分组',
    }),
  ).toBe(MOBILE_WATCH_GROUP_KEY);
});

