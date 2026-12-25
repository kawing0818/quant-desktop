<script setup lang="ts">
import { computed } from 'vue';
import type { NearbyMaDisplayItem } from '@/composables/useMinuteChart';
import type { CostLineDisplay } from '@/utils/costLine';

const props = defineProps<{
  nearbyMaItems: NearbyMaDisplayItem[];
  costDisplay: CostLineDisplay | null;
  marketLabel?: string;
  /** 外层顶栏已展示持仓成本且画布内已画橙色成本线时，仅在成本超出纵轴可视范围时提示 ↑/↓ */
  hideInRangeCost?: boolean;
  compact?: boolean;
}>();

const emit = defineEmits<{
  hoverMa: [side: 'upper' | 'lower' | null];
  hoverCost: [active: boolean];
}>();

const showCostChip = computed(() => {
  const c = props.costDisplay;
  if (!c) return false;
  if (props.hideInRangeCost && c.inRange) return false;
  return true;
});

const hasAny = computed(() => showCostChip.value || props.nearbyMaItems.length > 0 || Boolean(props.marketLabel));

function maChipTitle(ma: NearbyMaDisplayItem): string {
  const role = ma.side === 'upper' ? '上方最近均线' : '下方最近均线';
  if (!ma.inRange) {
    return `${role} ${ma.label}（${ma.priceText}），已超出当前分时纵轴可视范围`;
  }
  return `${role} ${ma.label}（${ma.priceText}），悬停可高亮图内参考线`;
}

function costChipTitle(): string {
  const c = props.costDisplay;
  if (!c) return '';
  if (!c.inRange) {
    const dir = c.direction === 'above' ? '高于当前分时纵轴上界' : '低于当前分时纵轴下界';
    return `持仓成本 ${c.priceText}${c.pnlText ? `（当前 ${c.pnlText}）` : ''}，${dir}`;
  }
  return `持仓成本 ${c.priceText}${c.pnlText ? `（当前 ${c.pnlText}）` : ''}，悬停可高亮图内成本线`;
}
</script>

<template>
  <div
    v-if="hasAny"
    class="minute-ref-chips tabular-nums"
    :class="{ compact }"
    data-swipe-ignore
    role="group"
    aria-label="分时参考线"
  >
    <span
      v-if="showCostChip && costDisplay"
      class="nearby-ma-chip cost-chip"
      :class="{ 'is-out-of-range': !costDisplay.inRange }"
      :title="costChipTitle()"
      @mouseenter="costDisplay.inRange && emit('hoverCost', true)"
      @mouseleave="emit('hoverCost', false)"
    >
      <span v-if="!costDisplay.inRange" class="ma-dir" aria-hidden="true">{{ costDisplay.direction === 'above' ? '↑' : '↓' }}</span>
      <span v-else class="ma-dash" aria-hidden="true" />
      <span class="ma-label">成本</span>
      <span class="ma-price">{{ costDisplay.priceText }}</span>
      <span
        v-if="costDisplay.pnlText"
        class="cost-pnl"
        :class="costDisplay.tone"
      >({{ costDisplay.pnlText }})</span>
    </span>
    <span
      v-for="ma in nearbyMaItems"
      :key="`${ma.side}-${ma.period}`"
      class="nearby-ma-chip"
      :class="[
        `ma-c-${Math.max(0, Math.min(5, ma.colorIndex))}`,
        { 'is-out-of-range': !ma.inRange },
      ]"
      :title="maChipTitle(ma)"
      @mouseenter="ma.inRange && emit('hoverMa', ma.side)"
      @mouseleave="emit('hoverMa', null)"
    >
      <span v-if="!ma.inRange" class="ma-dir" aria-hidden="true">{{ ma.side === 'upper' ? '↑' : '↓' }}</span>
      <span v-else class="ma-dash" aria-hidden="true" />
      <span class="ma-label">{{ ma.label }}</span>
      <span class="ma-price">{{ ma.priceText }}</span>
      <span v-if="ma.pctText && !compact" class="ma-pct">({{ ma.pctText }})</span>
    </span>
    <span v-if="marketLabel" class="nearby-ma-chip market-chip" title="已叠加当日大盘对照线（独立比例）">
      <span class="ma-label">{{ marketLabel }}</span>
    </span>
  </div>
</template>

<style scoped>
.minute-ref-chips {
  display: inline-flex;
  align-items: center;
  flex-wrap: nowrap;
  gap: 6px;
  min-width: 0;
  max-width: 100%;
  overflow-x: auto;
  scrollbar-width: none;
  font-family: var(--font-mono);
  font-size: 11px;
  line-height: 1.3;
  user-select: none;
}

.minute-ref-chips::-webkit-scrollbar {
  display: none;
}

.minute-ref-chips.compact {
  flex-wrap: wrap;
  row-gap: 1px;
  column-gap: 5px;
  font-size: 10.5px;
}

.nearby-ma-chip {
  --ma-color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px 5px;
  border-radius: var(--radius-sm);
  border: 1px solid transparent;
  transition: background var(--transition-fast), border-color var(--transition-fast);
  white-space: nowrap;
  flex-shrink: 0;
}

.nearby-ma-chip:not(.is-out-of-range):hover {
  background: var(--color-surface-2);
}

.nearby-ma-chip.is-out-of-range {
  border-style: dashed;
  border-color: var(--color-border-1);
}

.nearby-ma-chip.ma-c-0 { --ma-color: var(--color-ma-5); }
.nearby-ma-chip.ma-c-1 { --ma-color: var(--color-ma-10); }
.nearby-ma-chip.ma-c-2 { --ma-color: var(--color-ma-20); }
.nearby-ma-chip.ma-c-3 { --ma-color: var(--color-ma-30); }
.nearby-ma-chip.ma-c-4 { --ma-color: var(--color-ma-60); }
.nearby-ma-chip.ma-c-5 { --ma-color: var(--color-ma-120); }

.cost-chip {
  --ma-color: var(--color-cost-line);
  background: transparent;
  border-color: transparent;
}

.market-chip {
  --ma-color: var(--color-warning);
  background: transparent;
  border-color: transparent;
}

.cost-chip:not(.is-out-of-range):hover {
  background: color-mix(in srgb, var(--color-cost-line) 18%, transparent);
  border-color: color-mix(in srgb, var(--color-cost-line) 50%, transparent);
}

.cost-chip.is-out-of-range {
  border-style: dashed;
  border-color: color-mix(in srgb, var(--color-cost-line) 55%, transparent);
}

.cost-pnl {
  font-weight: var(--font-weight-semibold);
}
.cost-pnl.up { color: var(--color-up); }
.cost-pnl.down { color: var(--color-down); }
.cost-pnl.flat { color: var(--color-text-secondary); }

.ma-dash {
  width: 10px;
  height: 0;
  border-top: 1.5px dashed var(--ma-color);
  flex-shrink: 0;
}

.ma-dir {
  color: var(--ma-color);
  font-weight: var(--font-weight-semibold);
  line-height: 1;
}

.ma-label {
  color: var(--ma-color);
  font-weight: var(--font-weight-semibold);
}

.ma-price {
  color: var(--color-text-primary);
}

.ma-pct {
  color: var(--color-text-secondary);
}
</style>
