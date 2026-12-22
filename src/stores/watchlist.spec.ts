// src/stores/watchlist.spec.ts
//
// 自选 store 的派生状态与 IPC 边界。
//
// 只 mock 掉 Tauri 的 invoke —— pinia 与 store 本体都是真的。要验的是两件在界面上
// 看不出来的事：
// 1. 派生顺序的来源（组内顺序在关联表上，不在股票池的返回顺序里）；
// 2. IPC 参数名的拼写。Rust 端参数是 snake_case、JS 端要传 camelCase，
//    拼错了 Tauri 只会返回一个反序列化错误，而这类错误在界面上表现为"点了没反应"。
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import type { WatchGroup, WatchItem, WatchlistSnapshot } from '@/types';

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));

import { useWatchlistStore } from './watchlist';

function item(id: number, code: string, over: Partial<WatchItem> = {}): WatchItem {
  return {
    id,
    code,
    market: 'CN',
    name: `名${code}`,
    added_at: '2026-01-01T00:00:00',
    ...over,
  };
}

function group(id: number, name: string, watch_ids: number[]): WatchGroup {
  return { id, name, sort_order: id, created_at: '2026-01-01T00:00:00', watch_ids };
}

function snapshot(items: WatchItem[], groups: WatchGroup[]): WatchlistSnapshot {
  return { items, groups, default_group_id: groups[0]?.id ?? 0 };
}

/** 让 get_watchlist 返回给定快照，并完成一次加载。 */
async function load(snap: WatchlistSnapshot) {
  invokeMock.mockResolvedValueOnce(snap);
  const store = useWatchlistStore();
  await store.fetchWatchlist();
  return store;
}

beforeEach(() => {
  setActivePinia(createPinia());
  invokeMock.mockReset();
});

describe('派生状态', () => {
  it('visibleItems 按组内顺序排，不是按股票池的返回顺序', async () => {
    // 池子按 id 升序返回：a(1) b(2) c(3)；组内顺序却是 c, a
    const store = await load(
      snapshot(
        [item(1, 'a'), item(2, 'b'), item(3, 'c')],
        [group(1, '自选股', [3, 1])],
      ),
    );
    expect(store.visibleItems.map((i) => i.code)).toEqual(['c', 'a']);
    // b 在池子里、不在此分组 → 不该出现
    expect(store.visibleItems.some((i) => i.code === 'b')).toBe(false);
  });

  it('visibleItems 丢掉关联表里残留的悬空 id，不渲染空洞', async () => {
    const store = await load(
      snapshot([item(1, 'a')], [group(1, '自选股', [1, 999])]),
    );
    expect(store.visibleItems.map((i) => i.id)).toEqual([1]);
  });

  it('activeGroupId 在当前分组消失后回落到默认分组', async () => {
    const store = await load(
      snapshot([item(1, 'a')], [group(1, '自选股', [1]), group(2, '科技', [])]),
    );
    store.activeGroupId = 2;

    // 科技被删了：快照里只剩默认分组
    invokeMock.mockResolvedValueOnce(snapshot([item(1, 'a')], [group(1, '自选股', [1])]));
    await store.fetchWatchlist();

    expect(store.activeGroupId).toBe(1);
    expect(store.activeGroup?.name).toBe('自选股');
  });

  it('activeGroup 在没有分组时为 null', async () => {
    const store = await load(snapshot([], []));
    expect(store.activeGroup).toBeNull();
    expect(store.visibleItems).toEqual([]);
  });

  it('groupsOf 返回一只股票所属的全部分组', async () => {
    const store = await load(
      snapshot(
        [item(7, 'x')],
        [group(1, '自选股', [7]), group(2, '科技', [7]), group(3, '银行', [])],
      ),
    );
    expect(store.groupsOf(7).map((g) => g.name)).toEqual(['自选股', '科技']);
    expect(store.groupsOf(99)).toEqual([]);
    expect(store.groupName(2)).toBe('科技');
  });

  it('itemsOfGroup 按指定分组的组内顺序返回标的，并过滤悬空 id', async () => {
    const store = await load(
      snapshot(
        [item(1, 'a'), item(2, 'b'), item(3, 'c')],
        [group(1, '自选股', [1, 2]), group(2, '科技', [3, 999, 1])],
      ),
    );
    expect(store.itemsOfGroup(2).map((i) => i.code)).toEqual(['c', 'a']);
    expect(store.itemsOfGroup(99)).toEqual([]);
  });
});

describe('IPC 参数拼写', () => {
  // Rust 端参数是 snake_case，Tauri 在 JS 侧按 camelCase 取名。
  // 拼错时 Tauri 抛的是反序列化错误，界面上只表现为"点了没反应"。
  it('moveUp 传 groupId + watchId', async () => {
    const store = await load(snapshot([item(1, 'a')], [group(1, '自选股', [1])]));
    invokeMock.mockResolvedValueOnce(undefined); // move_group_member_up
    invokeMock.mockResolvedValueOnce(snapshot([item(1, 'a')], [group(1, '自选股', [1])]));

    await store.moveUp(1);
    expect(invokeMock).toHaveBeenCalledWith('move_group_member_up', {
      groupId: 1,
      watchId: 1,
    });
  });

  it('addStock 默认带上当前分组 id', async () => {
    const store = await load(
      snapshot([], [group(1, '自选股', []), group(2, '科技', [])]),
    );
    store.activeGroupId = 2;
    invokeMock.mockResolvedValueOnce(undefined); // add_watch
    invokeMock.mockResolvedValueOnce(snapshot([], [group(1, '自选股', []), group(2, '科技', [])]));

    await store.addStock('sh600519', 'CN', '贵州茅台');
    expect(invokeMock).toHaveBeenCalledWith('add_watch', {
      code: 'sh600519',
      market: 'CN',
      name: '贵州茅台',
      groupIds: [2],
    });
  });

  it('addStock 可一次指定多个目标分组（添加对话框的勾选）', async () => {
    const store = await load(
      snapshot([], [group(1, '自选股', []), group(2, '科技', []), group(3, '长线', [])]),
    );
    // 当前标签页在 1，但对话框里勾了 2 和 3 —— 落库的必须是勾中的那几个
    store.activeGroupId = 1;
    invokeMock.mockResolvedValueOnce(undefined); // add_watch
    invokeMock.mockResolvedValueOnce(
      snapshot([], [group(1, '自选股', []), group(2, '科技', []), group(3, '长线', [])]),
    );

    await store.addStock('sh600519', 'CN', '贵州茅台', [2, 3]);
    expect(invokeMock).toHaveBeenCalledWith('add_watch', {
      code: 'sh600519',
      market: 'CN',
      name: '贵州茅台',
      groupIds: [2, 3],
    });
  });

  it('setWatchGroups 传 watchId + groupIds', async () => {
    const store = await load(snapshot([item(1, 'a')], [group(1, '自选股', [1])]));
    invokeMock.mockResolvedValueOnce(undefined);
    invokeMock.mockResolvedValueOnce(snapshot([item(1, 'a')], [group(1, '自选股', [1])]));

    await store.setWatchGroups(1, [1, 2]);
    expect(invokeMock).toHaveBeenCalledWith('set_watch_groups', {
      watchId: 1,
      groupIds: [1, 2],
    });
  });

  it('reorderGroupMembers 支持显式指定 groupId（设置页跨分组排序）', async () => {
    const store = await load(
      snapshot([item(1, 'a'), item(2, 'b')], [group(1, '自选股', [1]), group(2, '科技', [1, 2])]),
    );
    store.activeGroupId = 1;
    invokeMock.mockResolvedValueOnce(undefined);
    invokeMock.mockResolvedValueOnce(
      snapshot([item(1, 'a'), item(2, 'b')], [group(1, '自选股', [1]), group(2, '科技', [2, 1])]),
    );

    await store.reorderGroupMembers([2, 1], 2);
    expect(invokeMock).toHaveBeenCalledWith('reorder_group_members', {
      groupId: 2,
      watchIds: [2, 1],
    });
  });

  it('deleteGroup 返回后端救回的孤儿数', async () => {
    const store = await load(
      snapshot([item(1, 'a')], [group(1, '自选股', [1]), group(2, '科技', [])]),
    );
    invokeMock.mockResolvedValueOnce(3); // delete_watch_group
    invokeMock.mockResolvedValueOnce(snapshot([item(1, 'a')], [group(1, '自选股', [1])]));

    await expect(store.deleteGroup(2)).resolves.toBe(3);
  });

  it('batch_update_watch_groups 传 camelCase 参数', async () => {
    const store = await load(
      snapshot([item(1, 'a')], [group(1, '自选股', [1]), group(2, '科技', [])]),
    );
    invokeMock.mockResolvedValueOnce({ affected: 1, unchanged: 0, skipped_only_group: 0 });
    invokeMock.mockResolvedValueOnce(
      snapshot([item(1, 'a')], [group(1, '自选股', []), group(2, '科技', [1])]),
    );

    await store.batchUpdateGroups([1], 'move', { fromGroupId: 1, targetGroupIds: [2] });
    expect(invokeMock).toHaveBeenCalledWith('batch_update_watch_groups', {
      watchIds: [1],
      action: 'move',
      fromGroupId: 1,
      targetGroupIds: [2],
    });
  });

  it('batch_remove_watches 传 watchIds', async () => {
    const store = await load(snapshot([item(1, 'a')], [group(1, '自选股', [1])]));
    invokeMock.mockResolvedValueOnce(1);
    invokeMock.mockResolvedValueOnce(snapshot([], [group(1, '自选股', [])]));

    await expect(store.batchRemoveStocks([1, 2])).resolves.toBe(1);
    expect(invokeMock).toHaveBeenCalledWith('batch_remove_watches', {
      watchIds: [1, 2],
    });
  });

  it('addGroup 默认切到新分组；switchTo:false 时留在原分组', async () => {
    const store = await load(snapshot([], [group(1, '自选股', [])]));
    store.activeGroupId = 1;

    invokeMock.mockResolvedValueOnce(group(2, '科技', []));
    invokeMock.mockResolvedValueOnce(
      snapshot([], [group(1, '自选股', []), group(2, '科技', [])]),
    );
    await expect(store.addGroup('科技')).resolves.toBe(2);
    expect(store.activeGroupId).toBe(2);

    invokeMock.mockResolvedValueOnce(group(3, '长线', []));
    invokeMock.mockResolvedValueOnce(
      snapshot([], [group(1, '自选股', []), group(2, '科技', []), group(3, '长线', [])]),
    );
    await expect(store.addGroup('长线', { switchTo: false })).resolves.toBe(3);
    expect(invokeMock).toHaveBeenCalledWith('add_watch_group', { name: '长线' });
    expect(store.activeGroupId).toBe(2);
  });
});
