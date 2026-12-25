<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { NPopover, useMessage } from 'naive-ui';
import type { WatchGroup } from '@/types';
import { GROUP_NAME_MAX_LEN } from '@/utils/prefs';
import { Check, ChevronDown, FolderMinus, Minus, Plus } from '@lucide/vue';

const props = withDefaults(defineProps<{
  selectedCount: number;
  totalCount: number;
  isVirtualView: boolean;
  activeGroupId: number;
  activeGroupName: string;
  groups: WatchGroup[];
  removableCount: number;
  protectedOnlyGroupCount: number;
  selectedPositionCount?: number;
  busy?: boolean;
  compact?: boolean;
  inline?: boolean;
}>(), {
  selectedPositionCount: 0,
  busy: false,
  compact: false,
  inline: false,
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
  clearPositions: [];
  requestDelete: [];
  popoverOpenChange: [open: boolean];
}>();

const message = useMessage();

const groupMenuOpen = ref(false);
const creating = ref(false);
const draftName = ref('');
const createInput = ref<HTMLInputElement | null>(null);

watch(groupMenuOpen, (open) => {
  emit('popoverOpenChange', open);
  if (!open) {
    creating.value = false;
    draftName.value = '';
  }
});

const allSelected = computed(() => props.totalCount > 0 && props.selectedCount === props.totalCount);
const someSelected = computed(() => props.selectedCount > 0 && !allSelected.value);
const actionsDisabled = computed(() => props.busy || props.selectedCount === 0);
const removeDisabled = computed(
  () => props.busy || props.selectedCount === 0 || props.removableCount === 0,
);
const targetGroups = computed(() =>
  props.isVirtualView ? props.groups : props.groups.filter((g) => g.id !== props.activeGroupId),
);

function toggleAll() {
  if (allSelected.value) emit('clearSelection');
  else emit('selectAll');
}

function pickGroup(groupId: number) {
  groupMenuOpen.value = false;
  if (props.isVirtualView) {
    emit('addToGroups', [groupId]);
  } else {
    emit('moveToGroup', groupId);
  }
}

function pickAddOnly(groupId: number) {
  groupMenuOpen.value = false;
  emit('addToGroups', [groupId]);
}

function pickRemoveFromGroup() {
  if (removeDisabled.value) return;
  groupMenuOpen.value = false;
  emit('removeFromGroup');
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
  groupMenuOpen.value = false;
  creating.value = false;
  emit('createGroupAndMove', name);
}
</script>

<template>
  <div class="batch-bar" :class="{ compact: props.compact, inline: props.inline }" role="toolbar" aria-label="批量调整自选">
    <button
      type="button"
      class="batch-select-toggle"
      :disabled="busy || totalCount === 0"
      title="点击全选或取消全选（支持按住 Shift 连选，或直接拖拽到分组标签）"
      @click="toggleAll"
    >
      <span class="batch-chk-box" :class="{ checked: allSelected || someSelected }">
        <Check v-if="allSelected" :size="11" aria-hidden="true" />
        <Minus v-else-if="someSelected" :size="11" aria-hidden="true" />
      </span>
      <span class="batch-count tabular-nums">已选 {{ selectedCount }}</span>
    </button>

    <div class="batch-bar-acts">
      <NPopover
        v-model:show="groupMenuOpen"
        trigger="click"
        placement="bottom-end"
        :show-arrow="false"
        :disabled="actionsDisabled"
        style="padding: 0;"
      >
        <template #trigger>
          <button type="button" class="batch-btn" :disabled="actionsDisabled">
            <span>分组</span>
            <ChevronDown :size="11" aria-hidden="true" />
          </button>
        </template>
        <div class="batch-pop">
          <div v-if="targetGroups.length > 0" class="batch-pop-title">
            {{ isVirtualView ? '加入分组' : '移动到分组' }}
          </div>
          <button
            v-for="g in targetGroups"
            :key="g.id"
            type="button"
            class="batch-pop-item"
            @click="pickGroup(g.id)"
          >
            <span class="batch-pop-name">{{ isVirtualView ? `加入「${g.name}」` : `移至「${g.name}」` }}</span>
            <span class="batch-pop-cnt tabular-nums">{{ g.watch_ids.length }}</span>
          </button>

          <template v-if="!isVirtualView && targetGroups.length > 0">
            <div class="batch-pop-sep" />
            <div class="batch-pop-title">同时保留在本组并加入</div>
            <button
              v-for="g in targetGroups"
              :key="`add-${g.id}`"
              type="button"
              class="batch-pop-item"
              @click="pickAddOnly(g.id)"
            >
              <span class="batch-pop-name">加入「{{ g.name }}」</span>
            </button>
          </template>

          <template v-if="!isVirtualView">
            <div class="batch-pop-sep" />
            <button
              type="button"
              class="batch-pop-item"
              :disabled="removeDisabled"
              @click="pickRemoveFromGroup"
            >
              <span class="batch-pop-name">
                <FolderMinus :size="12" aria-hidden="true" />
                从「{{ activeGroupName }}」移除
              </span>
            </button>
          </template>

          <div class="batch-pop-sep" />
          <button v-if="!creating" type="button" class="batch-pop-item create" @click="startCreate">
            <span class="batch-pop-name">
              <Plus :size="12" aria-hidden="true" />
              新建分组并移入
            </span>
          </button>
          <div v-else class="batch-create-row">
            <input
              ref="createInput"
              v-model="draftName"
              class="batch-create-input"
              spellcheck="false"
              :maxlength="GROUP_NAME_MAX_LEN"
              placeholder="输入新分组名"
              @keydown.enter.prevent="submitCreate"
              @keydown.esc.prevent.stop="cancelCreate"
            />
            <button type="button" class="batch-create-ok" aria-label="确定新建并移入" @click="submitCreate">
              <Check :size="12" aria-hidden="true" />
            </button>
          </div>
        </div>
      </NPopover>

      <button
        type="button"
        class="batch-btn"
        :disabled="actionsDisabled || selectedPositionCount === 0"
        :title="selectedPositionCount > 0 ? `清除已选 ${selectedPositionCount} 只标的的持仓记录` : '所选标的中无持仓记录'"
        @click="emit('clearPositions')"
      >
        清持仓
      </button>

      <button
        type="button"
        class="batch-btn danger"
        :disabled="actionsDisabled"
        @click="emit('requestDelete')"
      >
        删除
      </button>

      <button
        v-if="props.inline"
        type="button"
        class="batch-btn done"
        :disabled="busy"
        title="退出批量模式 (Esc)"
        @click="emit('exit')"
      >
        完成
      </button>
    </div>
  </div>
</template>

<style scoped>
.batch-bar {
  margin: 6px 16px 2px;
  padding: 6px 10px;
  border-radius: 8px;
  background: var(--color-accent-dim);
  border: 1px solid color-mix(in srgb, var(--color-accent) 28%, transparent);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
  flex-shrink: 0;
}

.batch-bar.compact {
  margin: 6px 8px 2px;
  padding: 6px 8px;
  gap: 6px;
}

.batch-bar.inline {
  width: 100%;
  height: 28px;
  margin: 0;
  padding: 0 6px;
  border-radius: 7px;
  gap: 4px;
  flex-wrap: nowrap;
}

.batch-bar.inline .batch-select-toggle {
  gap: 5px;
  font-size: 11.5px;
}

.batch-bar.inline .batch-chk-box {
  width: 14px;
  height: 14px;
}

.batch-bar.inline .batch-bar-acts {
  gap: 3px;
  flex-wrap: nowrap;
}

.batch-bar.inline .batch-btn {
  height: 22px;
  padding: 0 6px;
  font-size: 11px;
  border-radius: 5px;
}

.batch-btn.done {
  border-color: transparent;
  background: transparent;
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.batch-btn.done:hover:not(:disabled) {
  background: color-mix(in srgb, var(--color-accent) 14%, transparent);
  border-color: transparent;
}

.batch-select-toggle {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--color-accent);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
  cursor: pointer;
  white-space: nowrap;
}

.batch-select-toggle:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.batch-chk-box {
  width: 15px;
  height: 15px;
  border-radius: 4px;
  border: 1.5px solid color-mix(in srgb, var(--color-accent) 65%, transparent);
  background: var(--color-surface-1);
  color: #ffffff;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  transition: background var(--transition-fast), border-color var(--transition-fast);
}

.batch-chk-box.checked {
  background: var(--color-accent);
  border-color: var(--color-accent);
}

.batch-count {
  font-size: 11.5px;
}

.batch-bar-acts {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex-wrap: wrap;
}

.batch-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 3px;
  height: 24px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  color: var(--color-text-primary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-medium);
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), border-color var(--transition-fast), color var(--transition-fast);
}

.batch-btn:hover:not(:disabled) {
  background: var(--color-bg-elevated);
  border-color: var(--color-accent);
}

.batch-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.batch-btn.danger {
  color: var(--color-up);
  border-color: color-mix(in srgb, var(--color-up) 32%, transparent);
}

.batch-btn.danger:hover:not(:disabled) {
  background: var(--color-up-bg);
  border-color: var(--color-up);
}

.batch-pop {
  min-width: 172px;
  max-width: 220px;
  padding: 5px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  background: var(--color-surface-1);
}

.batch-pop-title {
  padding: 3px 8px 2px;
  font-size: 10.5px;
  font-weight: 600;
  color: var(--color-text-tertiary);
}

.batch-pop-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  padding: 6px 8px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.batch-pop-item:hover:not(:disabled) {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}

.batch-pop-item:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.batch-pop-item.create {
  color: var(--color-accent);
}

.batch-pop-name {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.batch-pop-cnt {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}

.batch-pop-sep {
  height: 1px;
  background: var(--color-border-0);
  margin: 3px 4px;
}

.batch-create-row {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 3px 4px;
}

.batch-create-input {
  flex: 1;
  min-width: 0;
  height: 26px;
  padding: 0 7px;
  border: 1px solid var(--color-border-1);
  border-radius: 6px;
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-size: 12px;
  outline: none;
}

.batch-create-input:focus {
  border-color: var(--color-accent);
}

.batch-create-ok {
  width: 26px;
  height: 26px;
  border: none;
  border-radius: 6px;
  background: var(--color-accent);
  color: #ffffff;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  flex-shrink: 0;
}
</style>
