<script setup lang="ts">
// 桌面 220px 行情条与设置页预览共用的单行标的组件（指数 / 个股统一模板）：
// 纯 props/emits，零 Pinia / naive-ui / Tauri 依赖，分时图通过 #chart 插槽注入。
import { computed } from 'vue';
import type { TickerPositionDisplay, CompactTickerBadge, WatchSignalSubrow } from '@/utils/strategyFormat';
import TickerSubRows, { type TickerMaRowData } from './TickerSubRows.vue';

export interface TickerStatusDot {
  tone: 'position' | CompactTickerBadge['tone'];
  title?: string;
}

const props = withDefaults(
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
    statusDots?: TickerStatusDot[];
    watchSignal?: WatchSignalSubrow | null;
    positionAlert?: CompactTickerBadge | null;
    watchMode?: boolean;
    position?: TickerPositionDisplay | null;
    positionTitle?: string;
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
    statusDots: () => [],
    watchSignal: null,
    positionAlert: null,
    watchMode: false,
    position: null,
    positionTitle: undefined,
  },
);

const detailTitle = computed(() => [
  props.name, props.nameTitle, ...props.statusDots.map(dot => dot.title),
  props.position && `持仓 · 成本 ${props.position.costText} · 盈亏 ${props.position.pnlText}`,
  props.positionAlert?.title, props.watchSignal?.title,
  props.watchMode && props.ma && `${props.ma.label} ${props.ma.priceText} · ${props.ma.distanceText}`,
  props.watchMode && props.deltaText && `增缩量 ${props.deltaText}`,
].filter(Boolean).join('\n'));

const pnl = computed(() => {
  const p = props.position;
  if (!p || p.tone === 'flat') return p?.pnlText ?? '--';
  return (p.tone === 'up' ? '盈 ' : '亏 ') + p.pnlText.replace(/^[+-]/, '');
});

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
      'with-ma': Boolean(ma && !watchMode),
      'is-watch-row': watchMode,
      'is-holding': Boolean(position),
      'is-transparent': transparent,
    }"
    :title="watchMode ? detailTitle : undefined"
    @mouseenter="emit('mouseenter', $event)"
    @contextmenu="emit('contextmenu', $event)"
  >
    <div
      class="ticker-row"
      :class="{ 'with-chart': showChart, 'with-delta': showTurnoverDelta }"
    >
      <div class="ticker-text">
        <div class="ticker-name-row">
          <span v-if="watchMode" class="holding-dot" aria-hidden="true" />
          <span class="ticker-name" :title="detailTitle">{{ name }}</span>
          <span v-if="positionAlert && showTurnoverDelta" class="focus-badge" :data-focus="positionAlert.tone">{{ positionAlert.text }}</span>
          <span v-if="statusDots.length" class="status-dots">
            <span v-for="dot in statusDots" :key="dot.tone" class="status-dot" :class="`tone-${dot.tone}`" :title="dot.title" />
          </span>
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
            v-if="hasChangePct || !showChart"
            class="ticker-change tabular-nums"
            :class="tone"
          >{{ hasChangePct ? changePctText : '' }}</span>
          <span
            v-if="!showChart && showTurnoverDelta"
            class="ticker-delta compact-delta tabular-nums"
            :class="deltaTone"
          >{{ deltaText || (watchMode ? '--' : '') }}</span>
          <span v-else-if="watchMode" class="watch-value">
            <button
              v-if="position"
              type="button"
              :title="positionTitle"
              :class="position.tone"
              :aria-label="`编辑 ${name} 持仓成本 ${position.costText}，盈亏 ${position.pnlText}`"
              @mousedown.left.stop="emit('editPosition')"
              @click.stop="!$event.detail && emit('editPosition')"
            >
              <span v-if="positionAlert" class="focus-badge" :data-focus="positionAlert.tone">{{ positionAlert.text }}</span>
              <template v-else>{{ pnl }}</template>
            </button>
            <span v-else-if="watchSignal" class="focus-badge" :data-focus="watchSignal.tone">{{ watchSignal.shortTag }}</span>
            <span v-else>--</span>
          </span>
        </span>
      </div>
      <slot v-if="showChart" name="chart" />
    </div>

    <TickerSubRows v-if="!watchMode && ma" :ma="ma" />
  </div>
</template>

<style scoped src="./focusBadge.css"></style>
<style scoped>
.status-dots { display: inline-flex; align-items: center; gap: 2.5px; flex-shrink: 0; }
.status-dot { width: 4.5px; height: 4.5px; border-radius: 50%; background: currentColor; }
.tone-position { color: var(--color-cost-line); }
.tone-risk { color: var(--color-down); }
.tone-buy { color: var(--color-up); }
.tone-alt { color: var(--color-warning); }
.tone-near { color: var(--color-accent); }
.is-watch-row {
  height: var(--watch-row-height, 18px);
  justify-content: center;
  scroll-snap-align: start;
}
.ticker-stock-list .ticker-item:hover { background: var(--color-accent-dim); }
.is-holding + .is-watch-row:not(.is-holding) {
  box-shadow: inset 0 1px 0 var(--color-border-0);
}
.holding-dot { width: 4px; height: 4px; border-radius: 50%; flex: none; }
.is-holding .holding-dot { background: var(--color-cost-line); }
.watch-value {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  min-width: calc(5ch + 1em);
  font: 10px var(--font-mono);
  white-space: nowrap;
}
.watch-value button {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  min-width: 100%;
  height: 17px;
  border: none;
  background: transparent;
  font: inherit;
  padding: 0;
  cursor: pointer;
}
.focus-badge { font-family: var(--font-sans); padding: 0 3px; }
.ticker-item {
  display: flex;
  flex-direction: column;
}
.ticker-item.with-chart:not(.with-ma) + .ticker-item.with-chart:not(.with-ma) {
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

/* 自选主行和展开的指数行与 tickerScroll.ts 的预算保持一致。 */
.ticker-row {
  min-height: var(--stock-row-height, auto);
  display: flex;
  align-items: center;
  gap: var(--space-1);
  line-height: 1.45;
}
.ticker-row.with-chart {
  min-height: var(--stock-chart-height, auto);
  gap: var(--space-2);
}
.ticker-text {
  display: contents;
}
.ticker-name-row {
  display: flex;
  align-items: center;
  gap: 4px;
  flex: 1;
  min-width: 0;
}
.ticker-row.with-chart .ticker-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  flex: 1;
  min-width: 0;
}
.ticker-row.with-chart .ticker-name-row { flex: auto; }
.ticker-name {
  flex: 0 1 auto;
  min-width: 0;
  color: var(--color-text-primary);
  font-size: var(--text-xs);
  font-weight: var(--font-weight-medium);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.ticker-row.with-chart .ticker-name {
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
/* 为 +10.10% 和 +2236万 预留固定列，价格自然贴齐涨跌幅列左侧。 */
.ticker-delta.compact-delta {
  width: calc(5ch + 1em);
}
.ticker-figures {
  display: flex;
  align-items: baseline;
  gap: 5px;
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
  width: 7ch;
  white-space: nowrap;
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
