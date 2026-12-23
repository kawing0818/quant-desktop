<script setup lang="ts">
import { ChevronDown } from '@lucide/vue';
import type { LiveSignal } from '@/types';
import { radarBadgeTone, formatSignedPct } from '@/utils/strategyFormat';

defineProps<{
  signal?: LiveSignal | null;
  precision?: number;
  historyChipText?: string;
  historyOpen?: boolean;
}>();

const emit = defineEmits<{
  toggleHistory: [];
}>();
</script>

<template>
  <div v-if="signal || historyChipText" class="radar-strip tabular-nums">
    <template v-if="signal">
      <strong :class="radarBadgeTone(signal)">{{ signal.badge_text }}</strong>
      <span class="reason" :title="signal.reason">{{ signal.reason }}</span>
      <span v-if="signal.invalidation_price" class="limit">
        {{ signal.has_position ? '止损' : '失效' }} {{ signal.invalidation_price.toFixed(precision ?? 2) }}
        <template v-if="signal.invalidation_pct != null">({{ formatSignedPct(signal.invalidation_pct, 1) }})</template>
      </span>
    </template>
    <button v-if="historyChipText" :aria-expanded="historyOpen" @click="emit('toggleHistory')">
      {{ historyChipText }} <ChevronDown :size="13" aria-hidden="true" />
    </button>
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
.radar-strip strong, .radar-strip button {
  padding: 3px 7px;
  border-radius: 6px;
  background: var(--color-surface-2);
}
.radar-strip .risk { color: var(--color-down); background: var(--color-down-bg); }
.radar-strip .buy { color: var(--color-up); background: var(--color-up-bg); }
.radar-strip .alt { color: var(--color-warning); background: var(--color-warning-bg); }
.radar-strip .near { color: var(--color-accent); background: var(--color-accent-dim); }
.radar-strip .reason { flex: 1; overflow: hidden; text-overflow: ellipsis; color: var(--color-text-primary); }
.radar-strip .limit { color: var(--color-down); }
.radar-strip button {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  margin-left: auto;
  border: 0;
  color: inherit;
  cursor: pointer;
}
.radar-strip button:hover, .radar-strip button[aria-expanded="true"] { color: var(--color-accent); }
.radar-strip button[aria-expanded="true"] svg { transform: rotate(180deg); }
@media (max-width: 520px) {
  .radar-strip { flex-wrap: wrap; align-items: center; gap: 4px 6px; font-size: 11px; white-space: normal; }
  .radar-strip strong, .radar-strip .limit, .radar-strip button { order: 1; white-space: nowrap; flex-shrink: 0; }
  .radar-strip .reason {
    order: 2; flex: 0 0 100%; min-width: 0; white-space: normal; display: -webkit-box;
    -webkit-line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; line-height: 1.4;
  }
}
</style>
