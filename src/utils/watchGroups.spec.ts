// src/utils/watchGroups.spec.ts
//
// 删分组确认框里的两个名单：会被挪到兜底分组的，和留在别的分组里不受影响的。
// 它们直接决定用户敢不敢按下删除 —— 名单是「删了会丢东西吗」的唯一依据，
// 分错一只就会让人误判。
import { describe, expect, it } from 'vitest';
import {
  computeBatchRemoveFromGroupPreview,
  computeBatchSelectionRange,
  computeGroupRemovalImpact,
  formatBatchGroupFeedback,
  parseWatchDragPayload,
  pruneSelectionToVisible,
  resolveDragWatchIds,
  resolveTabDropAction,
  toggleBatchSelection,
  type GroupLike,
} from './watchGroups';

function g(id: number, name: string, watch_ids: number[]): GroupLike {
  return { id, name, watch_ids };
}

describe('computeGroupRemovalImpact', () => {
  it('区分「只在此组（会被并入兜底分组）」与「还属于其它分组」', () => {
    const groups = [g(1, '自选股', [1, 2, 3]), g(2, '科技', [3, 4])];
    // 删「科技」：4 只仅在此组 → 孤儿；3 还在自选股里 → 不受影响
    expect(computeGroupRemovalImpact(groups, 2)).toEqual({
      orphanIds: [4],
      keptIds: [3],
    });
    // 删「自选股」：1、2 是孤儿；3 还在科技里
    expect(computeGroupRemovalImpact(groups, 1)).toEqual({
      orphanIds: [1, 2],
      keptIds: [3],
    });
  });

  it('一只股票属于三个分组时，删掉其中一个算「不受影响」', () => {
    const groups = [g(1, 'A', [7]), g(2, 'B', [7]), g(3, 'C', [7])];
    expect(computeGroupRemovalImpact(groups, 2)).toEqual({
      orphanIds: [],
      keptIds: [7],
    });
  });

  it('空分组', () => {
    expect(computeGroupRemovalImpact([g(1, 'A', []), g(2, 'B', [])], 1))
      .toEqual({ orphanIds: [], keptIds: [] });
  });

  it('目标分组不存在时返回空名单，而不是抛错', () => {
    // 菜单打开期间分组被删是可能的，这时确认框会立刻关掉，但计算不能炸
    expect(computeGroupRemovalImpact([g(1, 'A', [1])], 99))
      .toEqual({ orphanIds: [], keptIds: [] });
    expect(computeGroupRemovalImpact([], 1)).toEqual({ orphanIds: [], keptIds: [] });
  });

  it('对重复 id 去重，不把同一只股票列两次', () => {
    // 归属表的 PRIMARY KEY (group_id, watch_id) 保证不会出现重复，
    // 但这份名单是给用户做删除决策用的，得经得起坏数据
    expect(computeGroupRemovalImpact([g(1, 'A', [5, 5, 5, 6]), g(2, 'B', [5])], 1))
      .toEqual({ orphanIds: [6], keptIds: [5] });
  });

  it('名单按组内顺序排列，且每只股票只出现在一边', () => {
    const groups = [g(1, 'A', [1, 5, 2]), g(2, 'B', [2, 3]), g(3, 'C', [3, 4])];
    // 孤儿与保留各自保持组内相对顺序
    expect(computeGroupRemovalImpact(groups, 1)).toEqual({
      orphanIds: [1, 5],
      keptIds: [2],
    });

    for (const target of [1, 2, 3]) {
      const r = computeGroupRemovalImpact(groups, target);
      const all = [...r.orphanIds, ...r.keptIds];
      expect(new Set(all).size).toBe(all.length);
      expect(all.length).toBe(
        new Set(groups.find((x) => x.id === target)!.watch_ids).size,
      );
    }
  });
});

describe('parseWatchDragPayload', () => {
  it('解析正整数 id 并去重，保持首次出现的顺序', () => {
    expect(parseWatchDragPayload('[3, 1, 3, 2]')).toEqual([3, 1, 2]);
  });

  it('丢掉非正整数、非有限数和非数字', () => {
    expect(parseWatchDragPayload('[1, 0, -2, 1.5, null, "3", 4]')).toEqual([1, 4]);
  });

  it('非法 JSON 或非数组返回空数组', () => {
    expect(parseWatchDragPayload('')).toEqual([]);
    expect(parseWatchDragPayload('not-json')).toEqual([]);
    expect(parseWatchDragPayload('{"id":1}')).toEqual([]);
  });
});

describe('computeBatchSelectionRange / toggleBatchSelection', () => {
  const ordered = [10, 20, 30, 40];

  it('按可见顺序取出闭区间，方向无关', () => {
    expect(computeBatchSelectionRange(ordered, 20, 40)).toEqual([20, 30, 40]);
    expect(computeBatchSelectionRange(ordered, 40, 20)).toEqual([20, 30, 40]);
  });

  it('没有锚点或锚点已不可见时只返回目标行', () => {
    expect(computeBatchSelectionRange(ordered, null, 30)).toEqual([30]);
    expect(computeBatchSelectionRange(ordered, 99, 30)).toEqual([30]);
    expect(computeBatchSelectionRange(ordered, 20, 99)).toEqual([]);
  });

  it('普通点击切换勾选并把锚点改到当前行', () => {
    const first = toggleBatchSelection(new Set([10]), ordered, 30);
    expect([...first.nextSelected]).toEqual([10, 30]);
    expect(first.nextAnchorId).toBe(30);

    const second = toggleBatchSelection(first.nextSelected, ordered, 10);
    expect([...second.nextSelected]).toEqual([30]);
    expect(second.nextAnchorId).toBe(10);
  });

  it('Shift 点击把区间并进选择，并保留仍可见的锚点', () => {
    const result = toggleBatchSelection(new Set([10]), ordered, 40, {
      shiftKey: true,
      anchorId: 20,
    });
    expect([...result.nextSelected].sort((a, b) => a - b)).toEqual([10, 20, 30, 40]);
    expect(result.nextAnchorId).toBe(20);
  });

  it('Shift 点击时若锚点已不在列表里，把当前行当作新锚点', () => {
    const result = toggleBatchSelection(new Set(), ordered, 30, {
      shiftKey: true,
      anchorId: 99,
    });
    expect([...result.nextSelected]).toEqual([30]);
    expect(result.nextAnchorId).toBe(30);
  });
});

describe('pruneSelectionToVisible / resolveDragWatchIds', () => {
  it('丢掉已经不在可见列表里的勾选', () => {
    expect([...pruneSelectionToVisible(new Set([1, 2, 9]), [2, 3])]).toEqual([2]);
  });

  it('批量模式拖已勾选行时带走全部已选项，并保持可见顺序', () => {
    expect(resolveDragWatchIds(20, true, new Set([40, 20, 10]), [10, 20, 30, 40]))
      .toEqual([10, 20, 40]);
  });

  it('拖未勾选行、或非批量模式时只带当前这一只', () => {
    expect(resolveDragWatchIds(30, true, new Set([10, 20]), [10, 20, 30])).toEqual([30]);
    expect(resolveDragWatchIds(20, false, new Set([10, 20]), [10, 20, 30])).toEqual([20]);
  });
});

describe('computeBatchRemoveFromGroupPreview', () => {
  const groups = [g(1, '自选股', [1, 2, 3]), g(2, '科技', [3, 4])];

  it('多归属可移出，仅一组的列入保护名单', () => {
    expect(computeBatchRemoveFromGroupPreview(groups, 1, [1, 3, 4])).toEqual({
      removableIds: [3],
      protectedOnlyGroupIds: [1],
    });
  });

  it('不在来源分组里的勾选两边都不进', () => {
    expect(computeBatchRemoveFromGroupPreview(groups, 1, [4])).toEqual({
      removableIds: [],
      protectedOnlyGroupIds: [],
    });
  });
});

describe('resolveTabDropAction', () => {
  it('虚拟视图一律添入，包括拖回当前活动分组', () => {
    expect(resolveTabDropAction({
      isVirtualView: true, activeGroupId: 1, targetGroupId: 1, copyModifier: false,
    })).toBe('add');
  });

  it('普通视图拖到当前分组是空操作', () => {
    expect(resolveTabDropAction({
      isVirtualView: false, activeGroupId: 1, targetGroupId: 1, copyModifier: true,
    })).toBe('noop');
  });

  it('普通视图默认移动，按住复制修饰键则添入', () => {
    expect(resolveTabDropAction({
      isVirtualView: false, activeGroupId: 1, targetGroupId: 2, copyModifier: false,
    })).toBe('move');
    expect(resolveTabDropAction({
      isVirtualView: false, activeGroupId: 1, targetGroupId: 2, copyModifier: true,
    })).toBe('add');
  });
});

describe('formatBatchGroupFeedback', () => {
  it('单只移动成功', () => {
    expect(formatBatchGroupFeedback({
      action: 'move',
      result: { affected: 1, unchanged: 0, skipped_only_group: 0 },
      targetGroupNames: ['科技'],
      singleItemName: '贵州茅台',
    })).toEqual({ level: 'success', text: '已将「贵州茅台」移入「科技」' });
  });

  it('批量添加部分已在目标组', () => {
    expect(formatBatchGroupFeedback({
      action: 'add',
      result: { affected: 2, unchanged: 1, skipped_only_group: 0 },
      targetGroupNames: ['科技', '长线'],
    }).text).toContain('已将 2 只自选添加到「科技」、「长线」');
  });

  it('全部无需调整时给 info', () => {
    expect(formatBatchGroupFeedback({
      action: 'set',
      result: { affected: 0, unchanged: 3, skipped_only_group: 0 },
      targetGroupNames: ['科技'],
    }).level).toBe('info');
  });

  it('从本组移除时区分全部保护与部分保护', () => {
    expect(formatBatchGroupFeedback({
      action: 'remove_from_group',
      result: { affected: 0, unchanged: 0, skipped_only_group: 2 },
      fromGroupName: '自选股',
    })).toEqual({
      level: 'warning',
      text: '所选自选均仅属于「自选股」，如需删除请点击「删除自选」',
    });

    expect(formatBatchGroupFeedback({
      action: 'remove_from_group',
      result: { affected: 2, unchanged: 0, skipped_only_group: 1 },
      fromGroupName: '自选股',
    }).text).toContain('已自动保留');
  });
});
