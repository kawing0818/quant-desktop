<script setup lang="ts">
// 批量删除自选的确认框：名单里带上每只股票当前所属分组，
// 多归属下用户往往正看着某一个分组，需要知道删除会连带清掉其它组里的同一只。
import { formatCode } from '@/utils/format';
import ConfirmDialog from '@/components/common/ConfirmDialog.vue';
import type { WatchGroup, WatchItem } from '@/types';

defineProps<{
  show: boolean;
  items: WatchItem[];
  groupsOf: (watchId: number) => WatchGroup[];
}>();

const emit = defineEmits<{
  (e: 'close'): void;
  (e: 'confirm'): void;
}>();

function groupLabel(groups: WatchGroup[]): string {
  return groups.map((g) => g.name).join(' · ');
}
</script>

<template>
  <ConfirmDialog
    :show="show"
    :title="`删除选中的 ${items.length} 只自选？`"
    description="删除后不可撤销。以下自选将从全部所属分组中永久移除。"
    confirm-text="删除自选"
    @close="emit('close')"
    @confirm="emit('confirm')"
  >
    <div v-if="items.length > 0" class="impact">
      <div class="impact-head">
        <span class="impact-label">即将删除</span>
        <span class="impact-total tabular-nums">{{ items.length }} 只自选</span>
      </div>
      <ul class="stock-list">
        <li v-for="s in items" :key="s.id" class="stock-row">
          <span class="stock-main">
            <span class="stock-name">{{ s.name }}</span>
            <span class="stock-code tabular-nums">{{ formatCode(s.code) }}</span>
          </span>
          <span v-if="groupsOf(s.id).length > 0" class="stock-groups">
            {{ groupLabel(groupsOf(s.id)) }}
          </span>
        </li>
      </ul>
    </div>
  </ConfirmDialog>
</template>

<style scoped>
.impact {
  margin-top: var(--space-4);
  padding: 10px var(--space-3);
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
}
.impact-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: var(--space-3);
  padding-bottom: 8px;
  border-bottom: 1px solid var(--color-border-0);
}
.impact-label {
  font-size: var(--text-xs);
  color: var(--color-text-secondary);
}
.impact-total {
  font-family: var(--font-mono);
  font-size: var(--text-xs);
  color: var(--color-text-secondary);
}
.stock-list {
  list-style: none;
  margin: 8px 0 0;
  padding: 0;
  max-height: 132px;
  overflow-y: auto;
}
.stock-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  padding: 2px 0;
  font-size: var(--text-sm);
  line-height: 1.5;
}
.stock-main {
  display: flex;
  align-items: baseline;
  gap: var(--space-2);
  min-width: 0;
}
.stock-name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--color-text-primary);
}
.stock-code {
  flex-shrink: 0;
  font-family: var(--font-mono);
  font-size: var(--text-xs);
  color: var(--color-text-secondary);
}
.stock-groups {
  flex-shrink: 0;
  max-width: 46%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
</style>
