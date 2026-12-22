// src/stores/watchlist.ts
import { defineStore } from 'pinia';
import { ref, computed } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import type { BatchGroupAction, BatchGroupResult, WatchItem, WatchGroup, WatchlistSnapshot } from '@/types';
import { useSyncStore } from './sync';

export const useWatchlistStore = defineStore('watchlist', () => {
  /** 全局股票池。一只股票只出现一次，可同时属于多个分组。 */
  const items = ref<WatchItem[]>([]);
  const groups = ref<WatchGroup[]>([]);
  const defaultGroupId = ref(0);
  /** 当前选中的分组。首次加载后落到默认分组；该分组被删时回落到默认分组。 */
  const activeGroupId = ref(0);
  const loading = ref(false);
  const error = ref<string | null>(null);

  const itemsById = computed(() => {
    const m = new Map<number, WatchItem>();
    for (const it of items.value) m.set(it.id, it);
    return m;
  });

  const activeGroup = computed<WatchGroup | null>(() =>
    groups.value.find((g) => g.id === activeGroupId.value) ?? null);

  /** 指定分组下的自选，按组内顺序；过滤关联表中可能残留的悬空 id。 */
  function itemsOfGroup(groupId: number): WatchItem[] {
    const g = groups.value.find((grp) => grp.id === groupId);
    if (!g) return [];
    const byId = itemsById.value;
    return g.watch_ids
      .map((id) => byId.get(id))
      .filter((it): it is WatchItem => it !== undefined);
  }

  /**
   * 当前分组下要展示的自选，按组内顺序。
   *
   * 顺序取自 `groups[].watch_ids` 而不是股票池的返回顺序 —— 组内顺序存在关联表上，
   * 池表根本不携带它。同时按池表过滤一遍：关联表里若残留已删除的 watch_id
   * （异常中断等），不会渲染出空洞。
   */
  const visibleItems = computed<WatchItem[]>(() => itemsOfGroup(activeGroupId.value));

  /** 某只自选当前所属的全部分组。多归属下可能不止一个。 */
  function groupsOf(watchId: number): WatchGroup[] {
    return groups.value.filter((g) => g.watch_ids.includes(watchId));
  }

  function groupName(id: number): string {
    return groups.value.find((g) => g.id === id)?.name ?? '';
  }

  async function fetchWatchlist() {
    loading.value = true;
    error.value = null;
    try {
      const snap = await invoke<WatchlistSnapshot>('get_watchlist');
      items.value = snap.items;
      groups.value = snap.groups;
      defaultGroupId.value = snap.default_group_id;
      // 当前分组不存在了（被删、或被重排后 id 变了）就回落到默认分组
      if (!snap.groups.some((g) => g.id === activeGroupId.value)) {
        activeGroupId.value = snap.default_group_id;
      }
    } catch (e) {
      error.value = `获取自选列表失败: ${e}`;
      console.error('[watchlist] Failed to fetch watchlist:', e);
    } finally {
      loading.value = false;
    }
  }

  /**
   * 统一的写操作包装：跑一条 IPC，成功后重拉快照。
   *
   * 不做乐观更新 —— 分组归属、组内顺序、残留孤儿处理这类语义都在后端，
   * 本地推测一份状态很容易与库里不一致；自选表本身很小，重拉的代价是一次
   * 本地 SQLite 读。
   */
  async function mutate(action: () => Promise<unknown>, failureMessage: string) {
    error.value = null;
    try {
      await action();
      await fetchWatchlist();
      useSyncStore().scheduleAutoPush();
    } catch (e) {
      error.value = `${failureMessage}: ${e}`;
      console.error(`[watchlist] ${failureMessage} failed:`, e);
    }
  }

  /**
   * 加入自选。`groupIds` 缺省为当前分组（添加框打开时的上下文），
   * 但对话框里用户可以勾多个分组 —— 此时表格视图不跟着切换，
   * 所以调用方得自己把目标组名说出来。
   */
  function addStock(
    code: string,
    market: string,
    name: string,
    groupIds: number[] = [activeGroupId.value],
  ) {
    return mutate(
      () => invoke('add_watch', { code, market, name, groupIds }),
      '添加失败',
    );
  }

  /** 彻底删除：解除全部分组关联。 */
  function removeStock(code: string, market: string) {
    return mutate(() => invoke('remove_watch', { code, market }), '删除失败');
  }

  /**
   * 把自选移出当前分组。若它是最后所属的分组，后端会连股票一起删掉
   * —— 前端菜单文案随之切换为「删除自选」，所以这个行为对用户是可预期的。
   */
  function removeFromActiveGroup(watchId: number) {
    return mutate(
      () => invoke('remove_watch_from_group', { groupId: activeGroupId.value, watchId }),
      '移除失败',
    );
  }

  /** 全量覆盖分组归属（右键「添加到分组」多选提交）。空集合会被后端拒绝。 */
  function setWatchGroups(watchId: number, groupIds: number[]) {
    return mutate(
      () => invoke('set_watch_groups', { watchId, groupIds }),
      '修改分组失败',
    );
  }

  function moveTop(watchId: number) {
    return mutate(
      () => invoke('move_group_member_top', { groupId: activeGroupId.value, watchId }),
      '置顶失败',
    );
  }
  function moveUp(watchId: number) {
    return mutate(
      () => invoke('move_group_member_up', { groupId: activeGroupId.value, watchId }),
      '上移失败',
    );
  }
  function moveDown(watchId: number) {
    return mutate(
      () => invoke('move_group_member_down', { groupId: activeGroupId.value, watchId }),
      '下移失败',
    );
  }
  function reorderGroupMembers(watchIds: number[], groupId: number = activeGroupId.value) {
    return mutate(
      () => invoke('reorder_group_members', { groupId, watchIds }),
      '调整顺序失败',
    );
  }

  // ── 分组 CRUD ──

  /**
   * 新建分组。默认切到新分组；批量「新建并移入」时传 `{ switchTo: false }`，
   * 免得表格视图被带走。返回新分组 id；失败返回 null。
   */
  async function addGroup(name: string, options?: { switchTo?: boolean }): Promise<number | null> {
    error.value = null;
    try {
      const g = await invoke<WatchGroup>('add_watch_group', { name });
      await fetchWatchlist();
      if (options?.switchTo !== false) {
        activeGroupId.value = g.id;
      }
      useSyncStore().scheduleAutoPush();
      return g.id;
    } catch (e) {
      error.value = `新建分组失败: ${e}`;
      console.error('[watchlist] addGroup failed:', e);
      return null;
    }
  }

  /**
   * 批量调整分组归属。一次 IPC + 重拉快照；只有真正改到数据时才触发云同步。
   */
  async function batchUpdateGroups(
    watchIds: number[],
    action: BatchGroupAction,
    options?: { fromGroupId?: number | null; targetGroupIds?: number[] },
  ): Promise<BatchGroupResult | null> {
    error.value = null;
    try {
      const res = await invoke<BatchGroupResult>('batch_update_watch_groups', {
        watchIds,
        action,
        fromGroupId: options?.fromGroupId ?? null,
        targetGroupIds: options?.targetGroupIds ?? [],
      });
      await fetchWatchlist();
      if (res.affected > 0) {
        useSyncStore().scheduleAutoPush();
      }
      return res;
    } catch (e) {
      error.value = `调整分组失败: ${e}`;
      console.error('[watchlist] batchUpdateGroups failed:', e);
      return null;
    }
  }

  function batchMoveToGroups(
    watchIds: number[],
    targetGroupIds: number[],
    fromGroupId: number = activeGroupId.value,
  ) {
    return batchUpdateGroups(watchIds, 'move', { fromGroupId, targetGroupIds });
  }

  function batchAddToGroups(watchIds: number[], targetGroupIds: number[]) {
    return batchUpdateGroups(watchIds, 'add', { targetGroupIds });
  }

  function batchSetGroups(watchIds: number[], targetGroupIds: number[]) {
    return batchUpdateGroups(watchIds, 'set', { targetGroupIds });
  }

  function batchRemoveFromGroup(
    watchIds: number[],
    fromGroupId: number = activeGroupId.value,
  ) {
    return batchUpdateGroups(watchIds, 'remove_from_group', { fromGroupId });
  }

  /** 批量彻底删除自选。返回实际删除条数；失败返回 null。 */
  async function batchRemoveStocks(watchIds: number[]): Promise<number | null> {
    error.value = null;
    try {
      const deleted = await invoke<number>('batch_remove_watches', { watchIds });
      await fetchWatchlist();
      if (deleted > 0) {
        useSyncStore().scheduleAutoPush();
      }
      return deleted;
    } catch (e) {
      error.value = `删除失败: ${e}`;
      console.error('[watchlist] batchRemoveStocks failed:', e);
      return null;
    }
  }

  function renameGroup(id: number, name: string) {
    return mutate(() => invoke('rename_watch_group', { id, name }), '重命名失败');
  }

  /** 删除分组（不删自选）。返回被并入默认分组的孤儿数量。 */
  async function deleteGroup(id: number): Promise<number | null> {
    error.value = null;
    try {
      const rescued = await invoke<number>('delete_watch_group', { id });
      await fetchWatchlist();
      useSyncStore().scheduleAutoPush();
      return rescued;
    } catch (e) {
      error.value = `删除分组失败: ${e}`;
      console.error('[watchlist] deleteGroup failed:', e);
      return null;
    }
  }

  function reorderGroups(ids: number[]) {
    return mutate(() => invoke('reorder_watch_groups', { ids }), '调整分组顺序失败');
  }

  return {
    items, groups, defaultGroupId, activeGroupId, loading, error,
    itemsById, activeGroup, visibleItems,
    itemsOfGroup, groupsOf, groupName,
    fetchWatchlist,
    addStock, removeStock, removeFromActiveGroup, setWatchGroups,
    moveTop, moveUp, moveDown, reorderGroupMembers,
    addGroup, renameGroup, deleteGroup, reorderGroups,
    batchUpdateGroups, batchMoveToGroups, batchAddToGroups, batchSetGroups,
    batchRemoveFromGroup, batchRemoveStocks,
  };
});
