<script setup lang="ts">
import type { LiveSignal } from '@/types';
import { radarBadgeTone, formatSignedPct } from '@/utils/strategyFormat';

defineProps<{
  signal?: LiveSignal | null;
  precision?: number;
  singleLine?: boolean;
}>();
</script>

<template>
  <div v-if="signal" class="radar-strip tabular-nums" :class="{ 'single-line': singleLine }">
    <strong :class="radarBadgeTone(signal)">{{ signal.badge_text }}</strong>
    <span class="reason" :title="signal.reason">{{ signal.reason }}</span>
    <span v-if="signal.invalidation_price && !singleLine" class="limit">
      {{ signal.has_position ? '止损' : '失效' }} {{ signal.invalidation_price.toFixed(precision ?? 2) }}
      <template v-if="signal.invalidation_pct != null">
        ({{ formatSignedPct(signal.invalidation_pct, 1) }})
      </template>
    </span>
  </div>
</template>

<style scoped>
.radar-strip {
  display: flex;
  align-items: center;
  flex: none;
  gap: 10px;
  white-space: nowrap;
  padding: 4px 0;
  font-size: 12px;
  color: var(--color-text-secondary);
}
.radar-strip strong {
  padding: 3px 7px;
  border-radius: 6px;
  background: var(--color-surface-2);
}
.radar-strip .risk {
  color: var(--color-down);
  background: var(--color-down-bg);
}
.radar-strip .buy {
  color: var(--color-up);
  background: var(--color-up-bg);
}
.radar-strip .alt {
  color: var(--color-warning);
  background: var(--color-warning-bg);
}
.radar-strip .near {
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
.radar-strip .reason {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  color: var(--color-text-primary);
}
.radar-strip .limit {
  color: var(--color-down);
}
.radar-strip.single-line {
  gap: 8px;
  padding: 3px 0;
  font-size: 11.5px;
  white-space: nowrap;
  flex-wrap: nowrap;
}
.radar-strip.single-line strong {
  padding: 1px 6px;
  border-radius: 5px;
  font-size: 11px;
  flex-shrink: 0;
}
.radar-strip.single-line .reason {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
@media (max-width: 520px) {
  .radar-strip:not(.single-line) {
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 6px;
    font-size: 11px;
    white-space: normal;
  }
  .radar-strip:not(.single-line) strong,
  .radar-strip:not(.single-line) .limit {
    order: 1;
    white-space: nowrap;
    flex-shrink: 0;
  }
  .radar-strip:not(.single-line) .reason {
    order: 2;
    flex: 0 0 100%;
    min-width: 0;
    white-space: normal;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    line-height: 1.4;
  }
}
</style>
