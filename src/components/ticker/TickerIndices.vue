<script setup lang="ts">
import { computed } from 'vue';
import { ChevronDown } from '@lucide/vue';
import { shortIndexName } from '@/utils/tickerItems';

const props = defineProps<{
  rows: { name: string; changePct: number | null }[];
}>();
const emit = defineEmits<{
  summaryEnter: [index: number];
  summaryLeave: [];
}>();
const expanded = defineModel<boolean>('expanded', { required: true });

const summaries = computed(() => props.rows.map(({ name, changePct }) => ({
  name,
  short: shortIndexName(name),
  text: changePct == null ? '--' : `${changePct >= 0 ? '+' : ''}${changePct.toFixed(2)}%`,
  tone: changePct == null ? '' : changePct >= 0 ? 'up' : 'down',
})));
</script>

<template>
  <div class="indices" :class="{ expanded }">
    <div v-if="expanded" class="expanded-rows"><slot /></div>
    <button
      type="button"
      :aria-expanded="expanded"
      :aria-label="expanded ? '收起指数' : '展开全部指数'"
      :aria-description="expanded ? undefined : summaries.map(s => s.name + ' ' + s.text).join('，')"
      @mousedown.stop
      @click.stop="expanded = !expanded"
    >
      <template v-if="!expanded">
        <span
          v-for="(s, index) in summaries.slice(0, 3)"
          :key="s.name"
          class="summary"
          :class="{ dense: s.short.length > 1 }"
          @mouseenter="emit('summaryEnter', index)"
          @mouseleave="emit('summaryLeave')"
        >
          {{ s.short }} <b class="tabular-nums" :class="s.tone">{{ s.text }}</b>
        </span>
      </template>
      <span v-else class="collapse-label">收起指数</span>
      <ChevronDown :size="12" aria-hidden="true" />
    </button>
  </div>
</template>

<style scoped>
.indices {
  display: flex;
  flex-direction: column;
  margin-bottom: 4px;
  padding-bottom: 4px;
  border-bottom: 1px solid color-mix(in srgb, var(--color-border-0) 72%, transparent);
}
.expanded-rows {
  display: flex;
  flex-direction: column;
  width: 100%;
  min-width: 0;
}
button {
  display: flex;
  width: 100%;
  height: 24px;
  align-items: center;
  justify-content: space-between;
  color: var(--color-text-secondary);
  background: transparent;
  border: none;
  border-radius: var(--radius-sm);
  padding: 0 2px;
  font: 11px var(--font-sans);
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--transition-fast), color var(--transition-fast);
}
.expanded button:hover, .summary:hover { background: var(--color-accent-dim); color: var(--color-accent); }
.expanded button {
  width: 100%;
  height: 21px;
  margin-top: 2px;
  justify-content: center;
  gap: 3px;
  padding: 0 6px;
  color: var(--color-text-tertiary);
}
.expanded svg { transform: rotate(180deg); transition: transform var(--transition-fast); }
.collapse-label {
  font-size: 10.5px;
  font-weight: var(--font-weight-medium);
}
.summary {
  display: inline-flex;
  flex: 1 1 auto;
  height: 100%;
  align-items: center;
  justify-content: center;
  gap: 3px;
  border-radius: var(--radius-sm);
}
.summary.dense { font-size: 9.5px; letter-spacing: -0.2px; }
b { font-family: var(--font-mono); font-weight: var(--font-weight-semibold); }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
</style>
