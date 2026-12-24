<script setup lang="ts">
import type { CompactTickerBadge, TickerPositionDisplay, WatchSignalSubrow } from '@/utils/strategyFormat';
import type { TickerMaRowData } from './TickerSubRows.vue';

defineProps<{
  name: string;
  row: {
    position?: TickerPositionDisplay | null;
    watchSignal?: WatchSignalSubrow | null;
    positionAlert?: CompactTickerBadge | null;
    ma?: TickerMaRowData | null;
    deltaText?: string;
    deltaTone?: string;
  };
}>();
</script>

<template>
  <div class="watch-detail">
    <div>
      <strong>{{ name }}</strong>
      <span v-if="row.position" :class="row.position.tone">
        {{ row.positionAlert?.text ?? '持仓' }} · 盈亏 {{ row.position.pnlText }}
      </span>
      <span v-else>{{ row.watchSignal?.label }}</span>
    </div>
    <div class="tabular-nums">
      <span v-if="row.position">成本 {{ row.position.costText }}</span>
      <span v-else>{{ row.watchSignal?.rightText }}</span>
      <span v-if="row.ma">{{ row.ma.label }} {{ row.ma.priceText }} · {{ row.ma.distanceText }}</span>
      <span v-else-if="row.deltaText">增缩量 <b :class="row.deltaTone">{{ row.deltaText }}</b></span>
    </div>
  </div>
</template>

<style scoped>
.watch-detail {
  position: absolute;
  inset: 0 0 4px;
  padding: 0 4px;
  border-left: 2px solid var(--color-accent);
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-text-primary);
  font: 10px/1.35 var(--font-sans);
  display: flex;
  flex-direction: column;
  justify-content: center;
  pointer-events: none;
}
.watch-detail > div { display: flex; justify-content: space-between; gap: 4px; }
.watch-detail > div:last-child { color: var(--color-text-secondary); font-size: 9.5px; }
.watch-detail span, strong { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
</style>
