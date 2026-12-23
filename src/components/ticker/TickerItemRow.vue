<script setup lang="ts">
// 桌面 220px 行情条与设置页预览共用的单行标的组件（指数 / 个股统一模板）：
// 纯 props/emits，零 Pinia / naive-ui / Tauri 依赖，分时图通过 #chart 插槽注入。
import type { TickerPositionDisplay, CompactTickerBadge } from '@/utils/strategyFormat';
import TickerSubRows, { type TickerMaRowData } from './TickerSubRows.vue';

withDefaults(
  defineProps<{
    name: string;
    nameTitle?: string;
    priceText: string;
    hasPrice?: boolean;
    changePctText: string;
    hasChangePct?: boolean;
    tone: 'up' | 'down' | 'flat';
    deltaText?: string;
    deltaTone?: 'up' | 'down' | 'flat' | '';
    showChart?: boolean;
    showTurnoverDelta?: boolean;
    transparent?: boolean;
    tickerKey?: string;
    ma?: TickerMaRowData | null;
    focusBadge?: CompactTickerBadge | null;
    position?: TickerPositionDisplay | null;
    positionTitle?: string;
    positionTrigger?: 'click' | 'mousedown';
  }>(),
  {
    nameTitle: undefined,
    hasPrice: true,
    hasChangePct: true,
    deltaText: '',
    deltaTone: '',
    showChart: false,
    showTurnoverDelta: false,
    transparent: false,
    tickerKey: undefined,
    ma: null,
    focusBadge: null,
    position: null,
    positionTitle: undefined,
    positionTrigger: 'mousedown',
  },
);

const emit = defineEmits<{
  mouseenter: [event: MouseEvent];
  contextmenu: [event: MouseEvent];
  editPosition: [];
}>();
</script>

<template>
  <div
    :data-ticker-key="tickerKey"
    class="ticker-item"
    :class="{
      'with-chart': showChart,
      'with-ma': Boolean(ma || position),
      'is-transparent': transparent,
    }"
    @mouseenter="emit('mouseenter', $event)"
    @contextmenu="emit('contextmenu', $event)"
  >
    <div
      class="ticker-row"
      :data-focus="focusBadge?.tone"
      :class="{ 'with-chart': showChart, 'with-delta': showTurnoverDelta }"
    >
      <div class="ticker-text">
        <div class="ticker-name-row">
          <span class="ticker-name" :title="nameTitle ?? name">{{ name }}</span>
          <span v-if="focusBadge" class="focus-badge" :title="focusBadge.title">{{ focusBadge.text }}</span>
          <span
            v-if="showChart && showTurnoverDelta && deltaText"
            class="ticker-delta tabular-nums"
            :class="deltaTone"
          >{{ deltaText }}</span>
        </div>
        <span class="ticker-figures">
          <span
            v-if="hasPrice"
            class="ticker-price tabular-nums"
            :class="tone"
          >{{ priceText }}</span>
          <span v-else class="ticker-na">--</span>
          <span
            v-if="hasChangePct"
            class="ticker-change tabular-nums"
            :class="tone"
          >{{ changePctText }}</span>
          <span
            v-if="!showChart && showTurnoverDelta && deltaText"
            class="ticker-delta compact-delta tabular-nums"
            :class="deltaTone"
          >{{ deltaText }}</span>
        </span>
      </div>
      <slot v-if="showChart" name="chart" />
    </div>

    <TickerSubRows
      :ma="ma"
      :position="position"
      :position-title="positionTitle"
      :position-trigger="positionTrigger"
      @edit-position="emit('editPosition')"
    />
  </div>
</template>

<style scoped src="./focusBadge.css"></style>
<style scoped>
.ticker-row[data-focus] { padding-left: 5px; }
.ticker-row[data-focus] .ticker-name-row {
  display: flex;
  align-items: center;
  gap: 2px;
  min-width: 0;
  overflow: hidden;
}
.ticker-row[data-focus]:not(.with-chart) .ticker-name-row { flex: 1; }
.ticker-row[data-focus] .ticker-name { flex: 0 1 auto; }
/* 给价格留足固有宽度，极窄时仅压缩分时图和名称。 */
.ticker-row.with-chart[data-focus] .ticker-text { min-width: max-content; }
.ticker-row.with-chart[data-focus] .ticker-name-row { contain: inline-size; }
.ticker-row.with-chart[data-focus] :slotted(canvas),
.ticker-row.with-chart[data-focus] :slotted(.sparkline-placeholder) {
  flex-shrink: 1;
  min-width: 0;
  max-width: 42%;
}
.ticker-row.with-chart.with-delta[data-focus] :slotted(canvas),
.ticker-row.with-chart.with-delta[data-focus] :slotted(.sparkline-placeholder) { max-width: 34%; }
.ticker-row.with-chart[data-focus] .ticker-figures { justify-content: space-between; gap: 2px; }
.ticker-row[data-focus].with-delta:not(.with-chart) .ticker-figures { gap: 2px; }
.ticker-row[data-focus].with-delta:not(.with-chart) .ticker-change { width: auto; }
.ticker-item {
  display: flex;
  flex-direction: column;
}
.ticker-item.with-chart + .ticker-item.with-chart {
  margin-top: var(--space-1);
}
.ticker-item.with-ma + .ticker-item,
.ticker-item + .ticker-item.with-ma {
  margin-top: 3px;
  padding-top: 3px;
  border-top: 1px solid var(--color-border-0);
}
.ticker-item.is-transparent.with-ma + .ticker-item,
.ticker-item.is-transparent + .ticker-item.with-ma {
  border-top-color: rgba(128, 128, 128, 0.22);
}

.ticker-row {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  line-height: 1.4;
}
.ticker-row.with-chart {
  gap: var(--space-2);
}
.ticker-text {
  display: contents;
}
.ticker-name-row {
  display: contents;
}
.ticker-row.with-chart .ticker-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  flex: 1;
  min-width: 0;
}
.ticker-row.with-chart .ticker-name-row {
  display: flex;
  align-items: baseline;
  justify-content: flex-start;
  gap: 4px;
  width: 100%;
  min-width: 0;
}
.ticker-name {
  flex: 1;
  min-width: 0;
  color: var(--color-text-primary);
  font-size: var(--text-xs);
  font-weight: var(--font-weight-medium);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.ticker-row.with-chart .ticker-name {
  flex: 0 1 auto;
  line-height: 1.3;
}
.ticker-delta {
  flex-shrink: 0;
  font-size: 10px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
  margin-left: auto;
  text-align: right;
  white-space: nowrap;
}
.ticker-delta.compact-delta {
  min-width: 36px;
}
.ticker-row.with-delta:not(.with-chart) .ticker-change {
  width: 42px;
}
.ticker-figures {
  display: flex;
  align-items: baseline;
  gap: var(--space-1);
  flex-shrink: 0;
}
.ticker-price {
  flex-shrink: 0;
  font-weight: var(--font-weight-semibold);
  font-size: var(--text-xs);
  font-family: var(--font-mono);
  text-align: right;
  color: var(--color-text-primary);
}
.ticker-na {
  flex-shrink: 0;
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  font-family: var(--font-mono);
  text-align: right;
}
.ticker-change {
  flex-shrink: 0;
  font-size: var(--text-xs);
  font-family: var(--font-mono);
  width: 48px;
  text-align: right;
}
.ticker-row.with-chart .ticker-figures {
  width: 100%;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-1);
}
.ticker-row.with-chart .ticker-price {
  width: auto;
  font-size: var(--text-sm);
  line-height: 1.3;
}
.ticker-row.with-chart .ticker-change {
  width: auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0 3px;
  border-radius: var(--radius-sm);
  font-size: 10px;
  line-height: 14px;
  font-weight: var(--font-weight-semibold);
}
.ticker-row.with-chart .ticker-change.up {
  background: var(--color-up-bg);
}
.ticker-row.with-chart .ticker-change.down {
  background: var(--color-down-bg);
}
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
</style>
