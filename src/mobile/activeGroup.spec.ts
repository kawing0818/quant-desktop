import { describe, expect, it } from 'vitest';
import {
  MOBILE_POSITIONS_GROUP,
  MOBILE_SIGNALS_GROUP,
  normalizeSavedMobileGroupName,
  resolveMobileActiveGroupName,
} from './activeGroup';

const GROUPS = ['自选股', '科技', '持仓观察'];

describe('normalizeSavedMobileGroupName', () => {
  it('保留实体分组名与买卖点 / 持仓虚拟视图', () => {
    expect(normalizeSavedMobileGroupName('科技')).toBe('科技');
    expect(normalizeSavedMobileGroupName('  科技  ')).toBe('科技');
    expect(normalizeSavedMobileGroupName(MOBILE_SIGNALS_GROUP)).toBe(MOBILE_SIGNALS_GROUP);
    expect(normalizeSavedMobileGroupName(MOBILE_POSITIONS_GROUP)).toBe(MOBILE_POSITIONS_GROUP);
    expect(normalizeSavedMobileGroupName('')).toBe('');
    expect(normalizeSavedMobileGroupName(null)).toBe('');
  });
});

describe('resolveMobileActiveGroupName', () => {
  it('重启后恢复上次保存的实体分组', () => {
    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: '科技',
        saved: '科技',
        hasPositions: false,
      }),
    ).toBe('科技');
  });

  it('重启后恢复上次停留的买卖点或持仓视图', () => {
    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: MOBILE_SIGNALS_GROUP,
        saved: MOBILE_SIGNALS_GROUP,
        hasPositions: false,
      }),
    ).toBe(MOBILE_SIGNALS_GROUP);

    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: '',
        saved: MOBILE_SIGNALS_GROUP,
        hasPositions: true,
      }),
    ).toBe(MOBILE_SIGNALS_GROUP);

    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: MOBILE_POSITIONS_GROUP,
        saved: MOBILE_POSITIONS_GROUP,
        hasPositions: true,
      }),
    ).toBe(MOBILE_POSITIONS_GROUP);
  });

  it('临时「自选股」兜底列表不得冲掉已保存分组，真实列表到达后仍回到上次分组', () => {
    const afterFallback = resolveMobileActiveGroupName({
      groupNames: ['自选股'],
      current: '科技',
      saved: '科技',
      hasPositions: false,
    });
    expect(afterFallback).toBe('自选股');

    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: afterFallback,
        saved: '科技',
        hasPositions: false,
      }),
    ).toBe('科技');
  });

  it('保存的分组已删除时回落到第一个实体分组', () => {
    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: '已删除',
        saved: '已删除',
        hasPositions: false,
      }),
    ).toBe('自选股');
  });

  it('买卖点视图在分组刷新时保持不动', () => {
    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: MOBILE_SIGNALS_GROUP,
        saved: '科技',
        hasPositions: true,
      }),
    ).toBe(MOBILE_SIGNALS_GROUP);
  });

  it('持仓视图在仍有持仓时保持，清空后回到上次实体分组或首个分组', () => {
    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: MOBILE_POSITIONS_GROUP,
        saved: '科技',
        hasPositions: true,
      }),
    ).toBe(MOBILE_POSITIONS_GROUP);

    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: MOBILE_POSITIONS_GROUP,
        saved: '科技',
        hasPositions: false,
      }),
    ).toBe('科技');

    expect(
      resolveMobileActiveGroupName({
        groupNames: GROUPS,
        current: MOBILE_POSITIONS_GROUP,
        saved: MOBILE_POSITIONS_GROUP,
        hasPositions: false,
      }),
    ).toBe('自选股');
  });
});
