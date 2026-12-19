<script setup lang="ts">
import { computed } from 'vue';
import { Wallet } from '@lucide/vue';
import { formatSignedPct } from '@/utils/strategyFormat';

const props = withDefaults(
  defineProps<{
    costPrice?: number | null;
    pnlPct?: number | null;
    precision: number;
    density?: 'desktop' | 'compact' | 'mobile';
    showCostPrefix?: boolean;
    title?: string;
  }>(),
  {
    costPrice: null,
    pnlPct: null,
    density: 'desktop',
    showCostPrefix: true,
    title: undefined,
  },
);

const emit = defineEmits<{
  click: [];
}>();

const hasPosition = computed(
  () => props.costPrice != null && Number.isFinite(props.costPrice) && props.costPrice > 0,
);
const iconSize = computed(() => (props.density === 'compact' ? 11 : props.density === 'mobile' ? 13 : 12));
const resolvedTitle = computed(
  () => props.title ?? (hasPosition.value ? '编辑持仓成本' : '设置持仓成本（分时与K线将显示成本线）'),
);
const pnlClass = computed(() => {
  const v = props.pnlPct;
  if (v == null || Math.abs(v) < 1e-6) return 'flat';
  return v > 0 ? 'up' : 'down';
});
</script>

<template>
  <button
    type="button"
    class="pos-pill-btn tabular-nums"
    :class="[`density-${density}`, { 'has-pos': hasPosition }]"
    :title="resolvedTitle"
    @click="emit('click')"
  >
    <Wallet :size="iconSize" aria-hidden="true" />
    <template v-if="hasPosition">
      <span>{{ showCostPrefix ? `成本 ${costPrice!.toFixed(precision)}` : costPrice!.toFixed(precision) }}</span>
      <span v-if="pnlPct != null" class="pos-pill-pnl" :class="pnlClass">
        {{ formatSignedPct(pnlPct, 1) }}
      </span>
    </template>
    <span v-else>设持仓</span>
  </button>
</template>

<style scoped>
.pos-pill-btn {
  --pill-h: 22px;
  --pill-px: 8px;
  --pill-gap: 5px;
  --pill-radius: var(--radius-sm);
  --pill-bg: transparent;
  --pill-fs: 11px;
  --pill-fw: var(--font-weight-normal);
  --pill-active-alpha: 10%;
  --pill-active-border: 42%;
  display: inline-flex;
  align-items: center;
  gap: var(--pill-gap);
  height: var(--pill-h);
  padding: 0 var(--pill-px);
  border: 1px solid var(--color-border-1);
  border-radius: var(--pill-radius);
  background: var(--pill-bg);
  color: var(--color-text-secondary);
  font-size: var(--pill-fs);
  font-weight: var(--pill-fw);
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}

.pos-pill-btn.density-compact {
  --pill-px: 7px;
  --pill-gap: 4px;
}

.pos-pill-btn.density-mobile {
  --pill-h: 30px;
  --pill-px: 9px;
  --pill-gap: 4px;
  --pill-radius: var(--radius-full);
  --pill-bg: var(--color-surface-2);
  --pill-fs: 11.5px;
  --pill-fw: 500;
  --pill-active-alpha: 12%;
  --pill-active-border: 48%;
}

.pos-pill-btn:hover {
  border-color: var(--color-cost-line);
  color: var(--color-cost-line);
  background: color-mix(in srgb, var(--color-cost-line) 12%, transparent);
}

.pos-pill-btn.has-pos {
  border-color: color-mix(in srgb, var(--color-cost-line) var(--pill-active-border), transparent);
  background: color-mix(in srgb, var(--color-cost-line) var(--pill-active-alpha), transparent);
  color: var(--color-text-primary);
  font-family: var(--font-mono);
}

.pos-pill-btn.has-pos svg {
  color: var(--color-cost-line);
}

.pos-pill-pnl {
  font-weight: var(--font-weight-semibold);
}
.pos-pill-pnl.up { color: var(--color-up); }
.pos-pill-pnl.down { color: var(--color-down); }
.pos-pill-pnl.flat { color: var(--color-text-secondary); }
</style>
