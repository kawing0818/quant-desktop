<script setup lang="ts">
import { computed } from 'vue';
import { Wallet, X } from '@lucide/vue';
import { formatSignedPct } from '@/utils/strategyFormat';

const props = withDefaults(
  defineProps<{
    costPrice?: number | null;
    pnlPct?: number | null;
    precision: number;
    density?: 'desktop' | 'compact' | 'mobile';
    showCostPrefix?: boolean;
    pnlOnly?: boolean;
    title?: string;
    clearable?: boolean;
  }>(),
  {
    costPrice: null,
    pnlPct: null,
    density: 'desktop',
    showCostPrefix: true,
    pnlOnly: false,
    title: undefined,
    clearable: false,
  },
);

const emit = defineEmits<{
  click: [];
  clear: [];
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
  <span
    v-if="hasPosition && clearable"
    class="pos-split-pill tabular-nums"
    :class="[`density-${density}`]"
  >
    <button
      type="button"
      class="pos-split-main"
      :title="resolvedTitle"
      @click="emit('click')"
    >
      <template v-if="pnlOnly">
        <span class="pos-pill-pnl" :class="pnlClass">
          {{ pnlPct != null ? `持 ${formatSignedPct(pnlPct, 1)}` : `持 ${costPrice!.toFixed(precision)}` }}
        </span>
      </template>
      <template v-else>
        <span>{{ showCostPrefix ? `持仓 ${costPrice!.toFixed(precision)}` : `成本 ${costPrice!.toFixed(precision)}` }}</span>
        <span v-if="pnlPct != null" class="pos-pill-pnl" :class="pnlClass">
          ({{ formatSignedPct(pnlPct, 1) }})
        </span>
      </template>
    </button>
    <button
      type="button"
      class="pos-split-clear"
      title="快速清除持仓"
      aria-label="快速清除持仓"
      @click.stop="emit('clear')"
    >
      <X :size="11" aria-hidden="true" />
    </button>
  </span>

  <button
    v-else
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
.pos-pill-btn,
.pos-split-pill {
  --pill-h: 24px;
  --pill-px: 8px;
  --pill-gap: 4px;
  --pill-radius: 7px;
  --pill-bg: transparent;
  --pill-fs: 11.5px;
  --pill-fw: var(--font-weight-semibold);
  --pill-active-alpha: 13%;
  --pill-active-border: 30%;
}

.pos-pill-btn.density-compact,
.pos-split-pill.density-compact {
  --pill-h: 24px;
  --pill-px: 7px;
  --pill-gap: 4px;
  --pill-fs: 11.5px;
}

.pos-pill-btn.density-mobile,
.pos-split-pill.density-mobile {
  --pill-h: 24px;
  --pill-px: 8px;
  --pill-gap: 4px;
  --pill-radius: 7px;
  --pill-bg: color-mix(in srgb, var(--color-cost-line) 13%, transparent);
  --pill-fs: 11.5px;
  --pill-fw: 600;
  --pill-active-alpha: 13%;
  --pill-active-border: 30%;
}

.pos-pill-btn {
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

/* ── Split pill (hasPosition && clearable) ── */
.pos-split-pill {
  display: inline-flex;
  align-items: stretch;
  height: var(--pill-h);
  border: 1px solid color-mix(in srgb, var(--color-cost-line) var(--pill-active-border), transparent);
  border-radius: var(--pill-radius);
  background: color-mix(in srgb, var(--color-cost-line) var(--pill-active-alpha), transparent);
  overflow: hidden;
  white-space: nowrap;
  flex-shrink: 0;
}

.pos-split-main {
  display: inline-flex;
  align-items: center;
  gap: var(--pill-gap);
  padding: 0 var(--pill-px);
  border: none;
  background: transparent;
  color: var(--color-cost-line);
  font-family: var(--font-mono);
  font-size: var(--pill-fs);
  font-weight: var(--font-weight-semibold);
  cursor: pointer;
  transition: background var(--transition-fast);
}

.pos-split-main svg {
  color: var(--color-cost-line);
  flex-shrink: 0;
}

.pos-split-main:hover {
  background: color-mix(in srgb, var(--color-cost-line) 14%, transparent);
}

.pos-split-clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  padding: 0;
  border: none;
  border-left: 1px solid color-mix(in srgb, var(--color-cost-line) 28%, transparent);
  background: transparent;
  color: var(--color-cost-line);
  opacity: 0.8;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), opacity var(--transition-fast);
}

.pos-split-clear:hover {
  background: var(--color-error-bg);
  color: var(--color-error);
  opacity: 1;
}

.pos-pill-pnl {
  font-weight: var(--font-weight-semibold);
}
.pos-pill-pnl.up { color: var(--color-up); }
.pos-pill-pnl.down { color: var(--color-down); }
.pos-pill-pnl.flat { color: var(--color-text-secondary); }
</style>
