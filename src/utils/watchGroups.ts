// src/utils/watchGroups.ts — 分组删除的影响面计算，以及批量选择 / 拖拽落点

import type { BatchGroupAction, BatchGroupResult } from '@/types';

/** 计算所需的最小分组形状。WatchGroup 结构上满足它。 */
export interface GroupLike {
  id: number;
  name: string;
  watch_ids: number[];
}

/** 表格行拖到分组标签时写入 dataTransfer 的 MIME。 */
export const WATCH_DRAG_MIME = 'application/x-quant-watch-ids';

export interface GroupRemovalImpact {
  /**
   * 只属于这个分组的自选 id，按组内顺序 —— 删组后会被并入兜底分组。
   * 给出 id 而不只是数量：确认框要把「哪几只」列出来，一个光秃秃的数字
   * 对「删了会不会丢东西」这个判断帮不上忙。
   */
  orphanIds: number[];
  /** 还留在其它分组里的自选 id，按组内顺序 —— 不受影响 */
  keptIds: number[];
}

/**
 * 算删掉某个分组会影响到哪些自选。
 *
 * 结果直接决定确认框里列出的名单，而用户对「删分组」的默认预期往往是
 * 「数据没了」—— 分错一只就会让人以为要丢东西。名单全部来自快照里已有的
 * `groups[].watch_ids`，不需要额外的预览 IPC。
 *
 * 两处按 `Set` 去重：同组内重复的 watch_id，以及同一只股票在多个分组里重复出现。
 * 分组归属表的 `PRIMARY KEY (group_id, watch_id)` 保证这两者都不会发生，但这段
 * 逻辑要经得起坏数据 —— 靠它得出的名单是要展示给用户做删除决策的。
 */
export function computeGroupRemovalImpact(
  groups: GroupLike[],
  targetGroupId: number,
): GroupRemovalImpact {
  const target = groups.find((g) => g.id === targetGroupId);
  if (!target) return { orphanIds: [], keptIds: [] };

  const membership = new Map<number, number>();
  for (const g of groups) {
    for (const id of new Set(g.watch_ids)) {
      membership.set(id, (membership.get(id) ?? 0) + 1);
    }
  }

  const orphanIds: number[] = [];
  const keptIds: number[] = [];
  const seen = new Set<number>();
  for (const id of target.watch_ids) {
    if (seen.has(id)) continue;
    seen.add(id);
    if ((membership.get(id) ?? 0) <= 1) orphanIds.push(id);
    else keptIds.push(id);
  }
  return { orphanIds, keptIds };
}

function isPositiveIntId(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && Number.isFinite(value) && value > 0;
}

/** 解析拖拽载荷。非法输入一律当成空数组，避免把脏数据写进分组。 */
export function parseWatchDragPayload(raw: string): number[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const ids: number[] = [];
    const seen = new Set<number>();
    for (const item of parsed) {
      if (!isPositiveIntId(item) || seen.has(item)) continue;
      seen.add(item);
      ids.push(item);
    }
    return ids;
  } catch {
    return [];
  }
}

/**
 * Shift 连选的闭区间。锚点或目标不在当前可见顺序里时，只返回仍可见的那一端。
 */
export function computeBatchSelectionRange(
  orderedIds: readonly number[],
  anchorId: number | null,
  targetId: number,
): number[] {
  const targetIndex = orderedIds.indexOf(targetId);
  if (targetIndex < 0) return [];
  const anchorIndex = anchorId == null ? -1 : orderedIds.indexOf(anchorId);
  if (anchorIndex < 0) return [targetId];
  const from = Math.min(anchorIndex, targetIndex);
  const to = Math.max(anchorIndex, targetIndex);
  return orderedIds.slice(from, to + 1);
}

/**
 * 批量模式里点一行：普通点击切换勾选并改锚点；Shift 点击把区间并进当前选择，
 * 锚点保持不动（锚点已不在可见列表里时才改成当前行）。
 */
export function toggleBatchSelection(
  selectedIds: ReadonlySet<number>,
  orderedIds: readonly number[],
  targetId: number,
  options?: { shiftKey?: boolean; anchorId?: number | null },
): { nextSelected: Set<number>; nextAnchorId: number | null } {
  const nextSelected = new Set(selectedIds);
  if (options?.shiftKey) {
    for (const id of computeBatchSelectionRange(orderedIds, options.anchorId ?? null, targetId)) {
      nextSelected.add(id);
    }
    const anchorId = options.anchorId ?? null;
    const nextAnchorId =
      anchorId != null && orderedIds.includes(anchorId) ? anchorId : targetId;
    return { nextSelected, nextAnchorId };
  }
  if (nextSelected.has(targetId)) nextSelected.delete(targetId);
  else nextSelected.add(targetId);
  return { nextSelected, nextAnchorId: targetId };
}

/** 切分组、筛选或外部删除后，丢掉已经不在当前列表里的勾选。 */
export function pruneSelectionToVisible(
  selectedIds: ReadonlySet<number>,
  visibleIds: readonly number[],
): Set<number> {
  const visible = new Set(visibleIds);
  const next = new Set<number>();
  for (const id of selectedIds) {
    if (visible.has(id)) next.add(id);
  }
  return next;
}

/**
 * 拖一行时实际带走哪些自选。批量模式且拖的是已勾选行，就带走当前可见顺序里
 * 全部已选项；否则只带被拖的那一只。
 */
export function resolveDragWatchIds(
  draggedId: number,
  batchMode: boolean,
  selectedIds: ReadonlySet<number>,
  orderedIds: readonly number[],
): number[] {
  if (batchMode && selectedIds.has(draggedId)) {
    return orderedIds.filter((id) => selectedIds.has(id));
  }
  return [draggedId];
}

/**
 * 「从本组移除」的预览：多归属的可以移出，只属于这一组的必须留下，
 * 避免批量操作把股票变成无处可见的孤儿。
 */
export function computeBatchRemoveFromGroupPreview(
  groups: readonly GroupLike[],
  fromGroupId: number,
  selectedIds: readonly number[],
): { removableIds: number[]; protectedOnlyGroupIds: number[] } {
  const membership = new Map<number, number>();
  for (const g of groups) {
    for (const id of new Set(g.watch_ids)) {
      membership.set(id, (membership.get(id) ?? 0) + 1);
    }
  }
  const from = groups.find((g) => g.id === fromGroupId);
  const members = new Set(from?.watch_ids ?? []);
  const removableIds: number[] = [];
  const protectedOnlyGroupIds: number[] = [];
  const seen = new Set<number>();
  for (const id of selectedIds) {
    if (seen.has(id) || !members.has(id)) continue;
    seen.add(id);
    if ((membership.get(id) ?? 0) <= 1) protectedOnlyGroupIds.push(id);
    else removableIds.push(id);
  }
  return { removableIds, protectedOnlyGroupIds };
}

/**
 * 拖到分组标签时的默认动作：虚拟视图只能「添入」（没有单一来源分组可离开）；
 * 普通视图拖到当前分组是空操作，按住 Ctrl/Alt 则改成复制加入。
 */
export function resolveTabDropAction(options: {
  isVirtualView: boolean;
  activeGroupId: number;
  targetGroupId: number;
  copyModifier: boolean;
}): 'move' | 'add' | 'noop' {
  if (options.isVirtualView) return 'add';
  if (options.targetGroupId === options.activeGroupId) return 'noop';
  if (options.copyModifier) return 'add';
  return 'move';
}

function joinGroupNames(names: string[] | undefined): string {
  if (!names || names.length === 0) return '';
  return names.map((n) => `「${n}」`).join('、');
}

function itemLabel(singleItemName: string | undefined, count: number): string {
  if (singleItemName) return `「${singleItemName}」`;
  return `${count} 只自选`;
}

/**
 * 把批量分组结果收成一句能直接 toast 的中文。单只、批量、部分成功、
 * 全部被「仅一组」保护，都走这里，避免各入口各写一套措辞。
 */
export function formatBatchGroupFeedback(options: {
  action: BatchGroupAction;
  result: BatchGroupResult;
  targetGroupNames?: string[];
  fromGroupName?: string;
  singleItemName?: string;
}): { level: 'success' | 'info' | 'warning'; text: string } {
  const { action, result } = options;
  const targets = joinGroupNames(options.targetGroupNames);
  const from = options.fromGroupName ? `「${options.fromGroupName}」` : '当前分组';
  const total = result.affected + result.unchanged + result.skipped_only_group;
  const subject = itemLabel(options.singleItemName, Math.max(total, 1));

  if (action === 'remove_from_group') {
    if (result.affected === 0 && result.skipped_only_group > 0 && result.unchanged === 0) {
      return {
        level: 'warning',
        text: options.singleItemName
          ? `${subject}仅属于${from}，如需删除请用「删除自选」`
          : `所选自选均仅属于${from}，如需删除请点击「删除自选」`,
      };
    }
    if (result.affected === 0 && result.skipped_only_group > 0) {
      return {
        level: 'warning',
        text: `没有可移出的自选。其中 ${result.skipped_only_group} 只仅属于${from}，已自动保留`,
      };
    }
    if (result.affected === 0) {
      return { level: 'info', text: `所选自选都不在${from}中，无需移出` };
    }
    if (result.skipped_only_group > 0) {
      return {
        level: 'warning',
        text: `已从${from}移除 ${result.affected} 只；其中 ${result.skipped_only_group} 只仅属于该分组，已自动保留`,
      };
    }
    return {
      level: 'success',
      text: options.singleItemName
        ? `已将${subject}从${from}移除`
        : `已从${from}移除 ${result.affected} 只自选`,
    };
  }

  const verb = action === 'move' ? '移入' : action === 'add' ? '添加到' : '设为';
  const dest = targets || '目标分组';

  if (result.affected === 0 && result.unchanged > 0) {
    if (action === 'move') {
      return { level: 'info', text: `${subject}已在${dest}中，无需移动` };
    }
    if (action === 'add') {
      return { level: 'info', text: `${subject}已在${dest}中，无需重复添加` };
    }
    return { level: 'info', text: `${subject}的分组归属已是${dest}，无需调整` };
  }

  if (result.affected === 0) {
    return { level: 'info', text: '没有需要调整的自选' };
  }

  if (result.unchanged > 0) {
    return {
      level: 'success',
      text: `已将 ${result.affected} 只自选${verb}${dest}，另有 ${result.unchanged} 只无需调整`,
    };
  }

  if (action === 'set') {
    return {
      level: 'success',
      text: options.singleItemName
        ? `已将${subject}的分组设为${dest}`
        : `已更新 ${result.affected} 只自选的分组归属`,
    };
  }

  return {
    level: 'success',
    text: options.singleItemName
      ? `已将${subject}${verb}${dest}`
      : `已将 ${result.affected} 只自选${verb}${dest}`,
  };
}
