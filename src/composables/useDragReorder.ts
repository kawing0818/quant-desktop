// src/composables/useDragReorder.ts — 通用 HTML5 拖拽重排状态机
//
// 统一管理 dragKey / overKey / dropAfter 与 dragstart / dragover / drop / dragend，
// 供自选表行拖拽、分组标签横向拖拽与设置页 DragSortList 共用。
import { ref, toValue, type MaybeRefOrGetter } from 'vue';
import { computeDropTarget, moveItem } from '@/utils/dragSort';

export interface DragReorderOptions<K> {
  /** 是否允许拖拽（可传 boolean / ref / getter） */
  enabled: MaybeRefOrGetter<boolean>;
  /** 判定前后半区的轴向：列表/表格行用 `'y'`，横向标签栏用 `'x'` */
  axis?: 'x' | 'y';
  /** 放下时回调（源键、悬停键、是否插在目标之后） */
  onDrop: (dragKey: K, overKey: K, dropAfter: boolean) => void;
  /** 可选：写入 `dataTransfer.setData('text/plain', ...)` 的文本 */
  transferText?: (key: K) => string;
}

export function useDragReorder<K extends string | number>(options: DragReorderOptions<K>) {
  const axis = options.axis ?? 'y';
  const dragKey = ref<K | null>(null);
  const overKey = ref<K | null>(null);
  const dropAfter = ref(false);

  function onDragStart(key: K, e: DragEvent) {
    if (!toValue(options.enabled)) return;
    dragKey.value = key;
    // 不设 dataTransfer 的话 Firefox/部分 webview 不会启动拖拽
    const text = options.transferText ? options.transferText(key) : String(key);
    e.dataTransfer?.setData('text/plain', text);
    if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
  }

  function onDragOver(key: K, e: DragEvent) {
    if (!toValue(options.enabled) || dragKey.value === null) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'move';
    if (key === dragKey.value) {
      overKey.value = null;
      return;
    }
    overKey.value = key;
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    // 落在目标下半/右半部分 → 插到它后面，才能表达「移到末尾」。
    dropAfter.value =
      axis === 'x'
        ? e.clientX > rect.left + rect.width / 2
        : e.clientY > rect.top + rect.height / 2;
  }

  function onDrop(e?: DragEvent) {
    e?.preventDefault();
    if (dragKey.value !== null && overKey.value !== null) {
      options.onDrop(dragKey.value, overKey.value, dropAfter.value);
    }
    onDragEnd();
  }

  function onDragEnd() {
    dragKey.value = null;
    overKey.value = null;
    dropAfter.value = false;
  }

  return {
    dragKey,
    overKey,
    dropAfter,
    onDragStart,
    onDragOver,
    onDrop,
    onDragEnd,
  };
}

/** 基于 `computeDropTarget` + `moveItem` 计算重排后的数组；无变化或下标非法时返回 `null`。 */
export function reorderByDrop<T>(
  items: readonly T[],
  from: number,
  over: number,
  after: boolean,
): T[] | null {
  if (from < 0 || over < 0 || from === over) return null;
  const to = computeDropTarget(from, over, after);
  if (from === to) return null;
  return moveItem(items.slice(), from, to);
}
