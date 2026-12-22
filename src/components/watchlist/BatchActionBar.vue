<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { NPopover, useMessage } from 'naive-ui';
import type { WatchGroup } from '@/types';
import { GROUP_NAME_MAX_LEN } from '@/utils/prefs';
import { Check, FolderInput, FolderMinus, FolderPlus, Plus, Trash2, X } from '@lucide/vue';
import GroupPicker from './GroupPicker.vue';

const props = withDefaults(defineProps<{
  selectedCount: number;
  totalCount: number;
  isVirtualView: boolean;
  activeGroupId: number;
  activeGroupName: string;
  groups: WatchGroup[];
  removableCount: number;
  protectedOnlyGroupCount: number;
  busy?: boolean;
}>(), {
  busy: false,
});

const emit = defineEmits<{
  selectAll: [];
  invertSelection: [];
  clearSelection: [];
  exit: [];
  moveToGroup: [groupId: number];
  createGroupAndMove: [name: string];
  setGroups: [groupIds: number[]];
  addToGroups: [groupIds: number[]];
  removeFromGroup: [];
  requestDelete: [];
  popoverOpenChange: [open: boolean];
}>();

const message = useMessage();

const otherGroups = computed(() =>
  props.groups.filter((g) => g.id !== props.activeGroupId),
);

const showMoveBtn = computed(() => props.groups.length > 0);
const showAddBtn = computed(() => props.isVirtualView || otherGroups.value.length > 0);
const addCandidates = computed(() => (props.isVirtualView ? props.groups : otherGroups.value));

const moveOpen = ref(false);
const setOpen = ref(false);
const addOpen = ref(false);
const creating = ref(false);
const draftName = ref('');
const createInput = ref<HTMLInputElement | null>(null);
const setGroupIds = ref<number[]>([]);
const addGroupIds = ref<number[]>([]);

const anyPopoverOpen = computed(() => moveOpen.value || setOpen.value || addOpen.value);
watch(anyPopoverOpen, (open) => emit('popoverOpenChange', open));

watch(moveOpen, (open) => {
  if (!open) {
    creating.value = false;
    draftName.value = '';
  }
});
watch(setOpen, (open) => {
  if (open) setGroupIds.value = [];
});
watch(addOpen, (open) => {
  if (open) addGroupIds.value = [];
});

const allSelected = computed(() => props.totalCount > 0 && props.selectedCount === props.totalCount);
const actionsDisabled = computed(() => props.busy || props.selectedCount === 0);

const removeDisabled = computed(
  () => props.busy || props.selectedCount === 0 || props.removableCount === 0,
);
const removeTitle = computed(() => {
  if (props.protectedOnlyGroupCount <= 0) return '从当前分组移除所选，仍属于其它分组的自选会留下';
  if (props.removableCount === 0) {
    return `所选自选均仅属于「${props.activeGroupName}」，如需删除请点击「删除自选」`;
  }
  return `其中 ${props.protectedOnlyGroupCount} 只仅属于「${props.activeGroupName}」，移出时将自动保留`;
});

function pickMove(groupId: number) {
  moveOpen.value = false;
  emit('moveToGroup', groupId);
}

async function startCreate() {
  creating.value = true;
  draftName.value = '';
  await nextTick();
  createInput.value?.focus();
}

function cancelCreate() {
  creating.value = false;
  draftName.value = '';
}

function submitCreate() {
  const name = draftName.value.trim();
  if (!name) {
    message.warning('分组名不能为空');
    return;
  }
  if (name.length > GROUP_NAME_MAX_LEN) {
    message.warning(`不能超过 ${GROUP_NAME_MAX_LEN} 个字符`);
    return;
  }
  if (props.groups.some((g) => g.name === name)) {
    message.warning(`已存在名为「${name}」的分组`);
    return;
  }
  moveOpen.value = false;
  creating.value = false;
  emit('createGroupAndMove', name);
}

function confirmSet() {
  if (setGroupIds.value.length === 0) return;
  setOpen.value = false;
  emit('setGroups', [...setGroupIds.value]);
}

function confirmAdd() {
  if (addGroupIds.value.length === 0) return;
  addOpen.value = false;
  emit('addToGroups', [...addGroupIds.value]);
}
</script>

<template>
  <div class="batch-bar" role="toolbar" aria-label="批量调整自选">
    <div class="batch-bar-left">
      <template v-if="selectedCount > 0">
        <span class="batch-count tabular-nums">已选 {{ selectedCount }} / {{ totalCount }} 只</span>
        <button
          v-if="!allSelected"
          type="button"
          class="batch-text-btn"
          :disabled="busy"
          @click="emit('selectAll')"
        >
          全选
        </button>
        <button type="button" class="batch-text-btn" :disabled="busy" @click="emit('invertSelection')">
          反选
        </button>
        <button type="button" class="batch-text-btn" :disabled="busy" @click="emit('clearSelection')">
          清空
        </button>
      </template>
      <template v-else>
        <span class="batch-hint">勾选行或按住 Shift 连选，也可直接拖到上方分组标签</span>
        <button
          v-if="totalCount > 0"
          type="button"
          class="batch-text-btn"
          :disabled="busy"
          @click="emit('selectAll')"
        >
          全选
        </button>
      </template>
    </div>

    <div class="batch-bar-right">
      <NPopover
        v-if="showMoveBtn && !isVirtualView"
        v-model:show="moveOpen"
        trigger="click"
        placement="bottom-end"
        :disabled="actionsDisabled"
      >
        <template #trigger>
          <button type="button" class="batch-action-btn" :disabled="actionsDisabled">
            <FolderInput :size="13" aria-hidden="true" />
            移动到
          </button>
        </template>
        <div class="batch-pop">
          <button
            v-for="g in otherGroups"
            :key="g.id"
            type="button"
            class="batch-pop-item"
            @click="pickMove(g.id)"
          >
            <span class="batch-pop-name">{{ g.name }}</span>
            <span class="batch-pop-cnt tabular-nums">{{ g.watch_ids.length }}</span>
          </button>
          <div v-if="otherGroups.length > 0" class="batch-pop-divider" />
          <button
            v-if="!creating"
            type="button"
            class="batch-pop-item create"
            @click="startCreate"
          >
            <Plus :size="12" aria-hidden="true" />
            新建分组并移入
          </button>
          <div v-else class="batch-create-row">
            <input
              ref="createInput"
              v-model="draftName"
              class="batch-create-input"
              spellcheck="false"
              :maxlength="GROUP_NAME_MAX_LEN"
              placeholder="新分组名称"
              @keydown.enter.prevent="submitCreate"
              @keydown.esc.prevent.stop="cancelCreate"
            />
            <button
              type="button"
              class="batch-create-ok"
              title="确定新建并移入"
              aria-label="确定新建并移入"
              @click="submitCreate"
            >
              <Check :size="12" aria-hidden="true" />
            </button>
          </div>
        </div>
      </NPopover>

      <NPopover
        v-if="isVirtualView"
        v-model:show="setOpen"
        trigger="click"
        placement="bottom-end"
        :disabled="actionsDisabled"
      >
        <template #trigger>
          <button type="button" class="batch-action-btn" :disabled="actionsDisabled">
            <FolderInput :size="13" aria-hidden="true" />
            设为分组
          </button>
        </template>
        <div class="batch-pop picker">
          <GroupPicker
            :groups="groups"
            v-model="setGroupIds"
            :allow-empty="true"
            hint="将覆盖所选自选的原有分组归属"
          />
          <button
            type="button"
            class="batch-confirm-btn"
            :disabled="setGroupIds.length === 0"
            @click="confirmSet"
          >
            应用分组
          </button>
        </div>
      </NPopover>

      <NPopover
        v-if="showAddBtn"
        v-model:show="addOpen"
        trigger="click"
        placement="bottom-end"
        :disabled="actionsDisabled"
      >
        <template #trigger>
          <button type="button" class="batch-action-btn" :disabled="actionsDisabled">
            <FolderPlus :size="13" aria-hidden="true" />
            添加到
          </button>
        </template>
        <div class="batch-pop picker">
          <GroupPicker
            :groups="addCandidates"
            v-model="addGroupIds"
            :allow-empty="true"
          />
          <button
            type="button"
            class="batch-confirm-btn"
            :disabled="addGroupIds.length === 0"
            @click="confirmAdd"
          >
            确认添加
          </button>
        </div>
      </NPopover>

      <button
        v-if="!isVirtualView"
        type="button"
        class="batch-action-btn"
        :disabled="removeDisabled"
        :title="removeTitle"
        @click="emit('removeFromGroup')"
      >
        <FolderMinus :size="13" aria-hidden="true" />
        从本组移除
      </button>

      <button
        type="button"
        class="batch-action-btn danger"
        :disabled="actionsDisabled"
        @click="emit('requestDelete')"
      >
        <Trash2 :size="13" aria-hidden="true" />
        删除自选
      </button>

      <button type="button" class="batch-action-btn done" :disabled="busy" @click="emit('exit')">
        <X :size="13" aria-hidden="true" />
        完成
      </button>
    </div>
  </div>
</template>

<style scoped>
.batch-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  min-height: 36px;
  margin-top: var(--space-2);
  padding: 5px var(--space-3);
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  flex-shrink: 0;
}
.batch-bar-left,
.batch-bar-right {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.batch-bar-right {
  flex-wrap: wrap;
  justify-content: flex-end;
}
.batch-count {
  font-size: var(--text-xs);
  font-weight: var(--font-weight-medium);
  color: var(--color-text-primary);
  white-space: nowrap;
}
.batch-hint {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.batch-text-btn {
  padding: 0 4px;
  border: none;
  background: transparent;
  color: var(--color-accent);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
}
.batch-text-btn:disabled {
  opacity: 0.45;
  cursor: default;
}
.batch-action-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 26px;
  padding: 0 8px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
}
.batch-action-btn:hover:not(:disabled) {
  border-color: var(--color-accent);
  color: var(--color-accent);
}
.batch-action-btn:disabled {
  opacity: 0.45;
  cursor: default;
}
.batch-action-btn.danger:hover:not(:disabled) {
  border-color: var(--color-error);
  background: var(--color-error-bg);
  color: var(--color-error);
}
.batch-action-btn.done {
  border-color: transparent;
}
.batch-pop {
  min-width: 168px;
  max-width: 260px;
  padding: 4px;
}
.batch-pop.picker {
  min-width: 220px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 8px;
}
.batch-pop-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  height: 28px;
  padding: 0 8px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-primary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
  text-align: left;
}
.batch-pop-item:hover {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}
.batch-pop-item.create {
  justify-content: flex-start;
  color: var(--color-text-secondary);
}
.batch-pop-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.batch-pop-cnt {
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
  font-size: 10px;
}
.batch-pop-divider {
  height: 1px;
  margin: 4px 0;
  background: var(--color-border-0);
}
.batch-create-row {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 4px;
}
.batch-create-input {
  flex: 1;
  min-width: 0;
  height: 26px;
  padding: 0 6px;
  border: 1px solid var(--color-accent);
  border-radius: var(--radius-sm);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  outline: none;
}
.batch-create-ok {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  width: 26px;
  height: 26px;
  padding: 0;
  border: none;
  border-radius: var(--radius-sm);
  background: var(--color-accent);
  color: #fff;
  cursor: pointer;
}
.batch-create-ok:hover {
  filter: brightness(1.1);
}
.batch-confirm-btn {
  align-self: flex-end;
  height: 26px;
  padding: 0 10px;
  border: none;
  border-radius: var(--radius-sm);
  background: var(--color-accent);
  color: #fff;
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
}
.batch-confirm-btn:disabled {
  opacity: 0.45;
  cursor: default;
}
</style>
