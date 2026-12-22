<script lang="ts">
export type { TickerRadarRowData } from '@/utils/boardStrength';

export interface TickerMaRowData {
  label: string;
  priceText: string;
  distanceText: string;
  side: 'support' | 'resistance';
  level: 1 | 2;
  colorIndex: number;
}
</script>

<script setup lang="ts">
// 三端共用行情副行（最近均线警示 + 波段买卖点信号 + 波段强弱状态雷达 + 持仓成本与盈亏）：
// 单一模板与样式来源，纯 props/emits，零 Pinia / naive-ui / Tauri 依赖。
import type { TickerRadarRowData } from '@/utils/boardStrength';
import type { TickerPositionDisplay, TickerSignalDisplay } from '@/utils/strategyFormat';

const props = withDefaults(
  defineProps<{
    ma?: TickerMaRowData | null;
    signal?: TickerSignalDisplay | null;
    radar?: TickerRadarRowData | null;
    position?: TickerPositionDisplay | null;
    isNew?: boolean;
    density?: 'ticker' | 'mobile';
    positionTitle?: string;
    positionAriaLabel?: string;
    positionTrigger?: 'click' | 'mousedown';
  }>(),
  {
    ma: null,
    signal: null,
    radar: null,
    position: null,
    isNew: false,
    density: 'ticker',
    positionTitle: undefined,
    positionAriaLabel: undefined,
    positionTrigger: 'click',
  },
);

const emit = defineEmits<{
  editPosition: [];
}>();

function onPositionMouseDown(e: MouseEvent) {
  if (props.positionTrigger !== 'mousedown') return;
  e.stopPropagation();
  emit('editPosition');
}

function onPositionClick() {
  if (props.positionTrigger === 'mousedown') return;
  emit('editPosition');
}
</script>

<template>
  <div
    v-if="ma || signal || position || radar"
    class="ticker-sub-rows"
    :class="{ 'is-mobile': density === 'mobile' }"
  >
    <div
      v-if="ma"
      class="ticker-ma-row tabular-nums"
      :class="[`ma-lv-${ma.level}`, `ma-${ma.side}`, `ma-c-${ma.colorIndex}`]"
    >
      <span class="ma-left">
        <span class="ma-bar" aria-hidden="true" />
        <span class="ma-name">{{ ma.label }}</span>
        <span class="ma-price">{{ ma.priceText }}</span>
      </span>
      <span class="ma-pill">
        <span class="ma-dist">{{ ma.distanceText }}</span>
      </span>
    </div>

    <div
      v-if="signal"
      class="ticker-signal-row tabular-nums"
      :class="[`sig-${signal.tone}`, { 'sig-strong': signal.strong }]"
      :title="signal.title"
    >
      <span class="sig-left">
        <span class="sig-dot" aria-hidden="true" />
        <span v-if="isNew" class="sig-new">新</span>
        <span class="sig-badge">{{ signal.badge }}</span>
        <span v-if="signal.meta" class="sig-meta">{{ signal.meta }}</span>
      </span>
      <span v-if="signal.rightText" class="sig-right">{{ signal.rightText }}</span>
    </div>

    <div
      v-if="radar"
      class="ticker-radar-row tabular-nums"
      :class="[`radar-${radar.tone}`, { 'is-tentative': radar.tentative }]"
      :title="radar.title"
    >
      <span class="radar-left">
        <span class="radar-dot" aria-hidden="true" />
        <span class="radar-label">{{ radar.label }}</span>
        <span v-if="radar.shortTag" class="radar-tag">{{ radar.shortTag }}</span>
      </span>
      <span v-if="radar.metricText" class="radar-metric">{{ radar.metricText }}</span>
    </div>

    <button
      v-if="position"
      type="button"
      class="ticker-pos-row tabular-nums"
      :title="positionTitle"
      :aria-label="positionAriaLabel"
      @mousedown.left="onPositionMouseDown"
      @click.stop="onPositionClick"
    >
      <span class="pos-left">
        <span class="pos-bar" aria-hidden="true" />
        <span class="pos-tag">持仓</span>
        <span class="pos-cost">{{ position.costText }}</span>
      </span>
      <span class="pos-pnl" :class="position.tone">{{ position.pnlText }}</span>
    </button>
  </div>
</template>

<style scoped>
.ticker-sub-rows {
  --sub-row-gap: 0px;
  --sub-font: 9.5px;
  --sub-gap: 6px;
  --sub-left-gap: 4px;
  --sub-mark-w: 5px;
  --sub-mark-h: 9px;
  --sub-dot: 5px;
  --sub-meta-font: 9px;
  --sub-right-font: 9px;
  --sub-new-font: 8.5px;
  --sub-new-lh: 12px;
  --sub-new-px: 2.5px;
  --sub-mt: 1px;
  --sub-ma-pt: 2px;
  --sub-pill-lh: 13px;

  display: flex;
  flex-direction: column;
  gap: var(--sub-row-gap);
}

.ticker-sub-rows.is-mobile {
  --sub-row-gap: 5px;
  --sub-font: 11px;
  --sub-gap: 8px;
  --sub-left-gap: 5px;
  --sub-mark-w: 6px;
  --sub-mark-h: 10px;
  --sub-dot: 6px;
  --sub-meta-font: 10.5px;
  --sub-right-font: 11px;
  --sub-new-font: 9.5px;
  --sub-new-lh: 14px;
  --sub-new-px: 3px;
  --sub-mt: 0px;
  --sub-ma-pt: 1px;
  --sub-pill-lh: 14px;
}

/* ── 最近日线均线副行：左侧均线本色，右侧正红负绿 + 上/下边框（无底纹），两级分层 ── */
.ticker-ma-row {
  --ma-color: var(--color-text-secondary);
  --ma-dist-color: var(--color-text-tertiary);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--sub-gap);
  margin-top: var(--sub-mt);
  padding: var(--sub-ma-pt) 0 0;
  font-size: var(--sub-font);
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}

.ticker-ma-row.ma-c-0 { --ma-color: var(--color-ma-5); }
.ticker-ma-row.ma-c-1 { --ma-color: var(--color-ma-10); }
.ticker-ma-row.ma-c-2 { --ma-color: var(--color-ma-20); }
.ticker-ma-row.ma-c-3 { --ma-color: var(--color-ma-30); }
.ticker-ma-row.ma-c-4 { --ma-color: var(--color-ma-60); }
.ticker-ma-row.ma-c-5 { --ma-color: var(--color-ma-120); }

.ticker-ma-row.ma-resistance {
  --ma-dist-color: var(--color-down);
}
.ticker-ma-row.ma-support {
  --ma-dist-color: var(--color-up);
}

.ma-left {
  display: inline-flex;
  align-items: center;
  gap: var(--sub-left-gap);
  min-width: 0;
  color: var(--color-text-secondary);
}

.ma-bar,
.pos-bar {
  width: var(--sub-mark-w);
  height: var(--sub-mark-h);
  flex-shrink: 0;
  position: relative;
}

.ma-bar::before,
.pos-bar::before {
  content: "";
  position: absolute;
  left: 0;
  top: 0;
  width: 2.5px;
  height: var(--sub-mark-h);
  border-radius: 1px;
  background: var(--mark);
}

.ma-bar {
  --mark: var(--ma-color);
}
.pos-bar {
  --mark: var(--color-cost-line);
}

.ma-name {
  color: var(--ma-color);
  font-weight: var(--font-weight-medium);
}

.ma-pill {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  flex-shrink: 0;
  padding: 1px 0;
  background: transparent;
  color: var(--ma-dist-color);
  line-height: var(--sub-pill-lh);
  transition: color var(--transition-fast), border-color var(--transition-fast), opacity var(--transition-fast);
}

.ticker-ma-row.ma-lv-1 .ma-bar { opacity: 0.52; }
.ticker-ma-row.ma-lv-1 .ma-name { opacity: 0.78; }
.ticker-ma-row.ma-lv-1 .ma-price { color: var(--color-text-secondary); }
.ticker-ma-row.ma-lv-1 .ma-pill { opacity: 0.78; }
.ticker-ma-row.ma-lv-1.ma-resistance .ma-pill { border-top: 1px dashed var(--ma-dist-color); }
.ticker-ma-row.ma-lv-1.ma-support .ma-pill { border-bottom: 1px dashed var(--ma-dist-color); }

.ticker-ma-row.ma-lv-2 .ma-name,
.ticker-ma-row.ma-lv-2 .ma-price { font-weight: var(--font-weight-semibold); }
.ticker-ma-row.ma-lv-2 .ma-price { color: var(--color-text-primary); }
.ticker-ma-row.ma-lv-2 .ma-pill { font-weight: var(--font-weight-bold); }
.ticker-ma-row.ma-lv-2.ma-resistance .ma-pill {
  padding: 1px 0 0;
  border-top: 2px solid var(--ma-dist-color);
}
.ticker-ma-row.ma-lv-2.ma-support .ma-pill {
  padding: 0 0 1px;
  border-bottom: 2px solid var(--ma-dist-color);
}

/* ── 实时买卖点信号副行 ── */
.ticker-signal-row {
  --sig-color: var(--color-text-tertiary);
  --sig-bg: transparent;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--sub-gap);
  margin-top: var(--sub-mt);
  padding: 1px 0;
  border-radius: 3px;
  background: var(--sig-bg);
  font-size: var(--sub-font);
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}
.is-mobile .ticker-signal-row.sig-strong {
  margin: 0 -4px;
  padding: 2px 4px;
  border-radius: var(--radius-sm);
}
.ticker-signal-row.sig-buy { --sig-color: var(--color-up); }
.ticker-signal-row.sig-buy.sig-strong { --sig-bg: var(--color-up-bg); }
.ticker-signal-row.sig-watch { --sig-color: var(--color-warning); }
.ticker-signal-row.sig-sell,
.ticker-signal-row.sig-stop { --sig-color: var(--color-down); }
.ticker-signal-row.sig-sell.sig-strong,
.ticker-signal-row.sig-stop.sig-strong { --sig-bg: var(--color-down-bg); }
.ticker-signal-row.sig-hold { --sig-color: var(--color-accent); }
.ticker-signal-row.sig-neutral { --sig-color: var(--color-text-tertiary); }

.sig-left {
  display: inline-flex;
  align-items: center;
  gap: var(--sub-left-gap);
  min-width: 0;
}
.sig-dot {
  width: var(--sub-dot);
  height: var(--sub-dot);
  border-radius: 9999px;
  background: var(--sig-color);
  flex-shrink: 0;
}
.sig-new {
  flex-shrink: 0;
  padding: 0 var(--sub-new-px);
  border-radius: 2px;
  background: var(--sig-color);
  color: #ffffff;
  font-family: var(--font-sans);
  font-size: var(--sub-new-font);
  font-weight: var(--font-weight-semibold);
  line-height: var(--sub-new-lh);
}
.sig-badge {
  color: var(--sig-color);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-semibold);
}
.sig-meta {
  color: var(--color-text-secondary);
  font-size: var(--sub-meta-font);
}
.sig-right {
  flex-shrink: 0;
  color: var(--color-text-secondary);
  font-size: var(--sub-right-font);
}
.ticker-signal-row.sig-strong .sig-right {
  color: var(--sig-color);
  font-weight: var(--font-weight-semibold);
}

/* ── 波段强弱状态雷达副行（仅异动时展开，平时 0 高度隐身） ── */
.ticker-radar-row {
  --radar-color: var(--color-text-tertiary);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--sub-gap);
  margin-top: var(--sub-mt);
  padding: 1px 0;
  font-size: var(--sub-font);
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
  min-width: 0;
}
.ticker-radar-row.radar-up { --radar-color: var(--color-up); }
.ticker-radar-row.radar-opportunity { --radar-color: var(--color-warning); }
.ticker-radar-row.radar-neutral { --radar-color: var(--color-text-secondary); }
.ticker-radar-row.radar-down { --radar-color: var(--color-down); }
.ticker-radar-row.radar-weak { --radar-color: var(--color-text-tertiary); }
.ticker-radar-row.is-tentative {
  opacity: 0.8;
  border-bottom: 1px dashed color-mix(in srgb, var(--radar-color) 35%, transparent);
}

.radar-left {
  display: inline-flex;
  align-items: center;
  gap: var(--sub-left-gap);
  min-width: 0;
  overflow: hidden;
}
.radar-dot {
  width: var(--sub-dot);
  height: var(--sub-dot);
  border-radius: 9999px;
  background: var(--radar-color);
  flex-shrink: 0;
}
.ticker-radar-row.radar-weak .radar-dot {
  opacity: 0.72;
}
.radar-label {
  color: var(--radar-color);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-semibold);
  flex-shrink: 0;
}
.radar-tag {
  color: var(--color-text-secondary);
  font-size: var(--sub-meta-font);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}
.radar-metric {
  flex-shrink: 0;
  color: var(--color-text-secondary);
  font-size: var(--sub-right-font);
}

/* ── 持仓成本与实时盈亏副行 ── */
.ticker-pos-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--sub-gap);
  width: 100%;
  margin-top: var(--sub-mt);
  padding: 1px 0;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: var(--sub-font);
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
  cursor: pointer;
  text-align: left;
  transition: background-color var(--transition-fast);
}
.ticker-sub-rows:not(.is-mobile) .ticker-pos-row:hover {
  background: var(--color-bg-elevated);
}
.ticker-sub-rows.is-mobile .ticker-pos-row:active {
  background: var(--color-surface-2);
}

.pos-left {
  display: inline-flex;
  align-items: center;
  gap: var(--sub-left-gap);
  min-width: 0;
}
.pos-tag {
  color: var(--color-cost-line);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-semibold);
}
.pos-cost {
  color: var(--color-text-primary);
}
.is-mobile .pos-cost {
  font-weight: var(--font-weight-medium);
}
.pos-pnl {
  flex-shrink: 0;
  font-weight: var(--font-weight-semibold);
}
.pos-pnl.up { color: var(--color-up); }
.pos-pnl.down { color: var(--color-down); }
.pos-pnl.flat { color: var(--color-text-secondary); }
</style>
