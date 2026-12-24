<script setup lang="ts">
import { computed } from 'vue';
import { ChevronDown } from '@lucide/vue';
import { shortIndexName } from '@/utils/tickerItems';

const props = defineProps<{
  rows: { name: string; changePct: number | null }[];
  hoverDetail?: boolean;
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
      :title="expanded ? '收起指数' : summaries.map(s => s.name + ' ' + s.text).join('\n')"
      @mousedown.stop
      @click.stop="expanded = !expanded"
    >
      <template v-if="!expanded">
        <span
          v-for="(s, index) in summaries.slice(0, 3)"
          :key="s.name"
          class="summary"
          :class="{ dense: s.short.length > 1 }"
          :title="hoverDetail ? '' : undefined"
          @mouseenter="emit('summaryEnter', index)"
          @mouseleave="emit('summaryLeave')"
        >
          {{ s.short }} <b class="tabular-nums" :class="s.tone">{{ s.text }}</b>
        </span>
      </template>
      <ChevronDown :size="11" aria-hidden="true" />
    </button>
  </div>
</template>

<style scoped>
.indices {
  display: flex;
  margin-bottom: 4px;
  padding-bottom: 3px;
  border-bottom: 1px solid var(--color-border-0);
}
.expanded-rows { flex: 1; min-width: 0; --stock-row-height: 18px; --stock-chart-height: 34px; }
button {
  display: flex;
  width: 100%;
  height: 18px;
  align-items: center;
  justify-content: space-between;
  color: var(--color-text-secondary);
  background: transparent;
  border: none;
  border-radius: var(--radius-sm);
  padding: 0;
  font: 10px var(--font-sans);
  white-space: nowrap;
  cursor: pointer;
}
.expanded button:hover, .summary:hover { background: var(--color-accent-dim); color: var(--color-accent); }
.expanded button { width: 12px; height: auto; justify-content: center; }
.expanded svg { transform: rotate(180deg); }
.summary {
  display: inline-flex;
  flex: 1 1 auto;
  height: 100%;
  align-items: center;
  justify-content: center;
  gap: 2px;
  border-radius: var(--radius-sm);
}
.summary.dense { font-size: 9px; letter-spacing: -0.25px; }
b { font-family: var(--font-mono); font-weight: var(--font-weight-medium); }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
</style>
