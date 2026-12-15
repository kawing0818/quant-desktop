<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import type { MinuteData } from '@/types';
import {
  cnCategory,
  formatCapitalDelta,
  formatCode,
  formatIndexCode,
  formatPrice,
  getQuotePrecision,
  marketTag,
} from '@/utils/format';
import {
  beijingNow,
  mapMinuteBars,
  sessionPrevClose,
  visibleMinuteBars,
} from '@/utils/minuteBars';
import {
  paintTickerSparkline,
  resolveSparklineRange,
  SPARKLINE_CANVAS_HEIGHT,
  SPARKLINE_CANVAS_WIDTH,
  sparklineBaselineY,
  sparklineCanvasPoints,
  sparklineSpanMinutes,
  withLiveTail,
  type SparklinePalette,
} from '@/utils/tickerSparkline';
import type { TickerChartStyle, TickerSignalMode } from '@/utils/prefs';
import { DAILY_MA_PERIODS, isIndexSymbol } from '@/utils/nearbyMa';
import {
  calcPositionPnlPct,
  formatSignedPct,
  formatTickerSignal,
  supportsPosition,
} from '@/utils/strategyFormat';
import { Wallet } from '@lucide/vue';
import { getCachedSparkline, loadSparkline } from './sparklineCache';
import type { MarketSession, MobileTickerItem } from './types';

const props = defineProps<{
  item: MobileTickerItem;
  session: MarketSession;
  showSparkline: boolean;
  sparklineStyle: TickerChartStyle;
  showTurnoverDelta: boolean;
  nearbyMaMode: 'off' | 'nearby' | 'always';
  signalMode?: TickerSignalMode;
  isNew?: boolean;
  themeKey: string;
}>();

const emit = defineEmits<{
  select: [item: MobileTickerItem];
  editPosition: [item: MobileTickerItem];
  quickAction: [item: MobileTickerItem];
}>();

const canvasRef = ref<HTMLCanvasElement | null>(null);
const minuteData = ref<MinuteData[] | null>(
  getCachedSparkline(props.item.code, props.item.market),
);
let disposed = false;

const normalizedCode = computed(() => formatIndexCode(props.item.code));

// 股票与指数统一剥离 s_/sh/sz/bj 前缀，显示干净 6 位代码（与桌面行情条/自选表口径一致）
const displayCode = computed(() => formatCode(props.item.code));

const badgeText = computed(() => {
  if (props.item.kind === 'index') {
    return '指';
  }
  const cat = cnCategory(props.item.code);
  return marketTag(props.item.code, cat) || props.item.market;
});

const precision = computed(() =>
  getQuotePrecision(normalizedCode.value, props.item.price ?? undefined),
);

const priceText = computed(() =>
  formatPrice(props.item.price, '--', precision.value),
);

const pctClass = computed(() => {
  const pct = props.item.change_pct;
  if (pct == null || Math.abs(pct) < 1e-6) return 'flat';
  return pct > 0 ? 'up' : 'down';
});

const pctText = computed(() => {
  const pct = props.item.change_pct;
  if (pct == null || !Number.isFinite(pct)) return '--';
  const sign = pct > 0 ? '+' : '';
  return `${sign}${pct.toFixed(2)}%`;
});

const turnoverDeltaText = computed(() => {
  if (!props.showTurnoverDelta || props.item.turnover_delta == null) return '';
  return formatCapitalDelta(props.item.turnover_delta, { compact: true });
});

const turnoverDeltaClass = computed(() => {
  const d = props.item.turnover_delta;
  if (d == null || Math.abs(d) < 1e4) return 'flat';
  return d > 0 ? 'up' : 'down';
});

const signalDisplay = computed(() => {
  if (props.item.kind !== 'stock') return null;
  return formatTickerSignal(props.item.signal, props.signalMode ?? 'active');
});

const positionDisplay = computed(() => {
  if (props.item.kind !== 'stock' || !props.item.position) return null;
  const cost = props.item.position.cost_price;
  if (!(cost > 0) || !Number.isFinite(cost)) return null;
  const pnl = calcPositionPnlPct(props.item.price, cost);
  const tone: 'up' | 'down' | 'flat' =
    pnl === null || Math.abs(pnl) < 1e-6 ? 'flat' : pnl > 0 ? 'up' : 'down';
  return {
    costText: cost.toFixed(precision.value),
    pnlText: pnl !== null ? formatSignedPct(pnl, 1) : '--',
    tone,
  };
});

// ── 长按 / 右键快捷菜单（滑动超过 10px 立即取消，不干扰正常上下滚动） ──
const LONG_PRESS_MS = 420;
const LONG_PRESS_MOVE_PX = 10;
let longPressTimer: ReturnType<typeof setTimeout> | null = null;
let touchStartX = 0;
let touchStartY = 0;
let suppressNextClick = false;

function clearLongPress() {
  if (longPressTimer !== null) {
    clearTimeout(longPressTimer);
    longPressTimer = null;
  }
}

function canQuickAction(): boolean {
  return props.item.kind === 'stock' && supportsPosition(props.item.code, props.item.market);
}

function onRowTouchStart(e: TouchEvent) {
  clearLongPress();
  if (!canQuickAction() || e.touches.length !== 1) return;
  const target = e.target as Element | null;
  if (target?.closest('.ticker-pos-row')) return;
  const t = e.touches[0];
  touchStartX = t.clientX;
  touchStartY = t.clientY;
  longPressTimer = setTimeout(() => {
    longPressTimer = null;
    suppressNextClick = true;
    emit('quickAction', props.item);
  }, LONG_PRESS_MS);
}

function onRowTouchMove(e: TouchEvent) {
  if (longPressTimer === null || e.touches.length !== 1) return;
  const t = e.touches[0];
  if (
    Math.abs(t.clientX - touchStartX) > LONG_PRESS_MOVE_PX ||
    Math.abs(t.clientY - touchStartY) > LONG_PRESS_MOVE_PX
  ) {
    clearLongPress();
  }
}

function onRowTouchEnd() {
  clearLongPress();
}

function onRowClick() {
  if (suppressNextClick) {
    suppressNextClick = false;
    return;
  }
  emit('select', props.item);
}

function onRowContextMenu() {
  if (!canQuickAction()) return;
  clearLongPress();
  emit('quickAction', props.item);
}

/**
 * 与桌面 TickerBar.vue 完全同源的最近日线均线副行数据：
 * - 左侧：均线本色竖条 + MA 名称 + 均线具体价位
 * - 右侧：乖离率，线上（>=0，支撑）红字+底边，线下（<0，阻力）绿字+上边；
 *   L1 虚线常规，L2 实线加粗（无底纹胶囊）。
 */
const nearbyMa = computed(() => {
  if (
    props.nearbyMaMode === 'off' ||
    isIndexSymbol(props.item.code, props.item.kind) ||
    !props.item.nearby_ma
  ) {
    return null;
  }
  const ma = props.item.nearby_ma;
  const side: 'support' | 'resistance' = ma.distance_pct >= 0 ? 'support' : 'resistance';
  const level = ma.alert_level >= 2 ? 2 : 1;
  const sign = ma.distance_pct > 0 ? '+' : '';
  const colorIdx = Math.max(0, Math.min(DAILY_MA_PERIODS.length - 1, ma.color_index ?? 0));
  return {
    label: ma.label,
    priceText: formatPrice(ma.value, '--', precision.value),
    distText: `${sign}${ma.distance_pct.toFixed(2)}%`,
    side,
    level,
    colorIdx,
  };
});

function readPalette(): SparklinePalette {
  const style = getComputedStyle(document.documentElement);
  return {
    accent: style.getPropertyValue('--color-accent').trim() || '#58a6ff',
    baseline: style.getPropertyValue('--color-text-tertiary').trim() || '#6e7681',
    up: style.getPropertyValue('--color-up').trim() || '#f85149',
    down: style.getPropertyValue('--color-down').trim() || '#3fb950',
  };
}

function drawSparkline(): void {
  const canvas = canvasRef.value;
  if (!canvas || !props.showSparkline) return;
  const ctx = canvas.getContext('2d');
  if (!ctx) return;

  const dpr = Math.min(window.devicePixelRatio || 1, 3);
  const w = SPARKLINE_CANVAS_WIDTH;
  const h = SPARKLINE_CANVAS_HEIGHT;
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
  }

  const raw = minuteData.value;
  if (!raw || raw.length === 0) {
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    return;
  }

  const now = beijingNow();
  const baseBars = visibleMinuteBars(mapMinuteBars(raw), now);
  if (baseBars.length === 0) {
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    return;
  }

  const bars = withLiveTail(baseBars, props.item.price, now, props.item.quote_time);
  const prevClose =
    sessionPrevClose(raw)
    ?? (props.item.prev_close && props.item.prev_close > 0 ? props.item.prev_close : 0);
  const range = resolveSparklineRange(bars, prevClose);
  const xSpan = sparklineSpanMinutes(bars, now);
  const points = sparklineCanvasPoints(bars, range, w, xSpan);
  const lastPoint = points[points.length - 1];
  const lastClose = bars[bars.length - 1]?.close ?? props.item.price ?? 0;
  const rising = prevClose > 0 ? lastClose >= prevClose : (props.item.change_pct ?? 0) >= 0;

  paintTickerSparkline(
    ctx,
    {
      style: props.sparklineStyle,
      baselineY: prevClose > 0 ? sparklineBaselineY() : null,
      points,
      dot: lastPoint ? { x: lastPoint.x, y: lastPoint.y, rising } : null,
      width: w,
      height: h,
      xSpanMinutes: xSpan,
    },
    readPalette(),
    dpr,
  );
}

async function ensureSparkline(): Promise<void> {
  if (!props.showSparkline) return;
  const bars = await loadSparkline(props.item.code, props.item.market, props.session);
  if (disposed) return;
  if (bars) {
    minuteData.value = bars;
    drawSparkline();
  }
}

onMounted(() => {
  if (props.showSparkline) {
    drawSparkline();
    void ensureSparkline();
  }
});

onBeforeUnmount(() => {
  disposed = true;
  clearLongPress();
});

watch(
  () => [props.item.code, props.item.market],
  () => {
    minuteData.value = getCachedSparkline(props.item.code, props.item.market);
    drawSparkline();
    void ensureSparkline();
  },
);

watch(
  () => [
    props.showSparkline,
    props.sparklineStyle,
    props.item.price,
    props.item.quote_time,
    props.themeKey,
    props.session,
  ],
  () => {
    if (props.showSparkline) {
      drawSparkline();
      void ensureSparkline();
    }
  },
);
</script>

<template>
  <div
    role="button"
    tabindex="0"
    class="ticker-row"
    :class="{
      'with-ma': Boolean(nearbyMa),
      'with-signal': Boolean(signalDisplay),
      'with-pos': Boolean(positionDisplay),
      'with-chart': showSparkline,
      'with-delta': showTurnoverDelta,
    }"
    @click="onRowClick"
    @keydown.enter="emit('select', item)"
    @keydown.space.prevent="emit('select', item)"
    @touchstart.passive="onRowTouchStart"
    @touchmove.passive="onRowTouchMove"
    @touchend="onRowTouchEnd"
    @touchcancel="onRowTouchEnd"
    @contextmenu.prevent="onRowContextMenu"
  >
    <div class="row-main">
      <!-- 有迷你分时线时，遵循桌面 TickerBar.vue 的左列双行 + 右侧 88×30 分时图布局 -->
      <template v-if="showSparkline">
        <div class="chart-left">
          <div class="name-line">
            <span class="market-badge" :class="{ 'is-index': item.kind === 'index' }">
              {{ badgeText }}
            </span>
            <span class="stock-name">{{ item.name }}</span>
            <span
              v-if="turnoverDeltaText"
              class="row-delta tabular-nums"
              :class="turnoverDeltaClass"
            >
              {{ turnoverDeltaText }}
            </span>
          </div>
          <div class="chart-figures tabular-nums">
            <span class="stock-price" :class="pctClass">{{ priceText }}</span>
            <span class="stock-pct is-pill" :class="pctClass">{{ pctText }}</span>
          </div>
        </div>
        <div class="row-sparkline" aria-hidden="true">
          <canvas
            ref="canvasRef"
            class="sparkline-canvas"
            :style="{
              width: `${SPARKLINE_CANVAS_WIDTH}px`,
              height: `${SPARKLINE_CANVAS_HEIGHT}px`,
            }"
          />
        </div>
      </template>

      <!-- 标准列表模式（与桌面 TickerBar.vue 一致）：左名+代码，右「现价 + 纯色涨跌幅 + 纯色较昨差额」单行平齐 -->
      <template v-else>
        <div class="row-left">
          <div class="name-line">
            <span class="market-badge" :class="{ 'is-index': item.kind === 'index' }">
              {{ badgeText }}
            </span>
            <span class="stock-name">{{ item.name }}</span>
            <span class="stock-code tabular-nums">{{ displayCode }}</span>
          </div>
        </div>

        <div class="row-figures tabular-nums">
          <span class="stock-price" :class="pctClass">{{ priceText }}</span>
          <span class="stock-pct" :class="pctClass">{{ pctText }}</span>
          <span
            v-if="showTurnoverDelta"
            class="row-delta"
            :class="turnoverDeltaText ? turnoverDeltaClass : 'flat'"
          >
            {{ turnoverDeltaText }}
          </span>
        </div>
      </template>
    </div>

    <!-- 桌面行情条同款「A 股波段实时买卖信号」副行 -->
    <div
      v-if="signalDisplay"
      class="ticker-signal-row tabular-nums"
      :class="[`sig-${signalDisplay.tone}`, { 'sig-strong': signalDisplay.strong }]"
      :title="signalDisplay.title"
    >
      <span class="sig-left">
        <span v-if="isNew" class="sig-new">新</span>
        <span class="sig-badge">{{ signalDisplay.badge }}</span>
        <span v-if="signalDisplay.meta" class="sig-meta">{{ signalDisplay.meta }}</span>
      </span>
      <span v-if="signalDisplay.rightText" class="sig-right">{{ signalDisplay.rightText }}</span>
    </div>

    <!-- 桌面行情条同款「最近日线均线」副行：左侧本色竖条+名称+均线价，右侧正红负绿+上/下边框 -->
    <div
      v-if="nearbyMa"
      class="ticker-ma-row tabular-nums"
      :class="[
        `ma-lv-${nearbyMa.level}`,
        `ma-${nearbyMa.side}`,
        `ma-c-${nearbyMa.colorIdx}`,
      ]"
    >
      <span class="ma-left">
        <span class="ma-bar" aria-hidden="true" />
        <span class="ma-name">{{ nearbyMa.label }}</span>
        <span class="ma-price">{{ nearbyMa.priceText }}</span>
      </span>
      <span class="ma-pill">
        <span class="ma-dist">{{ nearbyMa.distText }}</span>
      </span>
    </div>

    <!-- 已持仓紧凑盈亏行：单指点按直达持仓成本编辑，不绕详情抽屉 -->
    <button
      v-if="positionDisplay"
      type="button"
      class="ticker-pos-row tabular-nums"
      :aria-label="`编辑 ${item.name} 持仓成本 ${positionDisplay.costText}`"
      @click.stop="emit('editPosition', item)"
    >
      <span class="pos-left">
        <span class="pos-bar" aria-hidden="true" />
        <Wallet :size="11" class="pos-icon" aria-hidden="true" />
        <span class="pos-tag">持仓</span>
        <span class="pos-cost">{{ positionDisplay.costText }}</span>
      </span>
      <span class="pos-right">
        <span class="pos-pnl" :class="positionDisplay.tone">{{ positionDisplay.pnlText }}</span>
        <span class="pos-edit-hint">改成本</span>
      </span>
    </button>
  </div>
</template>

<style scoped>
.ticker-row {
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: 5px;
  text-align: left;
  background: transparent;
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  padding: 9px 12px 8px;
  cursor: pointer;
  color: inherit;
  user-select: none;
  -webkit-touch-callout: none;
  transition: background-color var(--transition-fast);
}

.ticker-row:active {
  background: var(--color-surface-2);
}

.row-main {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.row-left {
  min-width: 0;
  flex: 1 1 auto;
  display: flex;
  align-items: center;
}

.name-line {
  display: flex;
  align-items: baseline;
  gap: 5px;
  min-width: 0;
  width: 100%;
}

.market-badge {
  flex: 0 0 auto;
  align-self: center;
  font-size: 9.5px;
  font-weight: 600;
  line-height: 1;
  padding: 2px 4px;
  border-radius: 3px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  border: 1px solid var(--color-border-0);
}

.market-badge.is-index {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  border-color: transparent;
}

.stock-name {
  font-size: 14px;
  font-weight: 600;
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.stock-code {
  flex: 0 0 auto;
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
}

@media (max-width: 360px) {
  .stock-code {
    display: none;
  }
}

/* ── 迷你分时模式左侧两行（与桌面 .ticker-row.with-chart .ticker-text 一致） ── */
.chart-left {
  min-width: 0;
  flex: 1 1 auto;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.chart-left .name-line {
  justify-content: flex-start;
}

.chart-left .row-delta {
  margin-left: auto;
  min-width: auto;
}

.chart-figures {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.row-sparkline {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
}

.sparkline-canvas {
  display: block;
}

/* ── 标准列表模式右侧单行三段：现价 + 纯色涨跌幅 + 纯色较昨差额（与桌面 TickerBar.vue 完全同源） ── */
.row-figures {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: baseline;
  justify-content: flex-end;
  gap: 7px;
  white-space: nowrap;
}

.stock-price {
  font-size: 14px;
  font-weight: 600;
  font-family: var(--font-mono);
  line-height: 1.25;
  text-align: right;
}

.stock-pct {
  font-size: 13px;
  font-weight: 500;
  font-family: var(--font-mono);
  line-height: 1.25;
  min-width: 54px;
  text-align: right;
}

/* 仅迷你分时模式 / 桌面支架模式保留胶囊底色，与桌面 TickerBar.vue 规则一致 */
.stock-pct.is-pill {
  font-size: 11px;
  font-weight: 600;
  line-height: 1.3;
  padding: 1px 6px;
  min-width: auto;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
}

.stock-pct.is-pill.up {
  background: var(--color-up-bg);
}

.stock-pct.is-pill.down {
  background: var(--color-down-bg);
}

.row-delta {
  font-size: 12px;
  font-weight: 500;
  font-family: var(--font-mono);
  line-height: 1.25;
  min-width: 54px;
  text-align: right;
  white-space: nowrap;
}

/* ── A 股波段策略买卖信号副行（与桌面 TickerBar.vue 同口径） ── */
.ticker-signal-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 1px 0 0;
  font-size: 11px;
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}
.sig-left {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
}
.sig-badge {
  padding: 1px 5px;
  border-radius: 3px;
  font-size: 10.5px;
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-sans);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}
.sig-new {
  flex-shrink: 0;
  padding: 1px 4px;
  border-radius: 3px;
  font-size: 9.5px;
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-sans);
  background: var(--color-accent);
  color: #ffffff;
}
.ticker-signal-row.sig-buy .sig-new { background: var(--color-up); }
.ticker-signal-row.sig-watch .sig-new { background: var(--color-warning); }
.ticker-signal-row.sig-sell .sig-new,
.ticker-signal-row.sig-stop .sig-new { background: var(--color-down); }
.sig-meta {
  font-size: 10.5px;
  color: var(--color-text-tertiary);
}
.sig-right {
  flex-shrink: 0;
  font-size: 11px;
  color: var(--color-text-secondary);
}
.ticker-signal-row.sig-buy .sig-badge {
  background: var(--color-up-bg);
  color: var(--color-up);
}
.ticker-signal-row.sig-buy.sig-strong .sig-badge {
  background: var(--color-up);
  color: #ffffff;
}
.ticker-signal-row.sig-buy .sig-right {
  color: var(--color-up);
}
.ticker-signal-row.sig-watch .sig-badge {
  background: var(--color-warning-bg);
  color: var(--color-warning);
}
.ticker-signal-row.sig-sell .sig-badge,
.ticker-signal-row.sig-stop .sig-badge {
  background: var(--color-down-bg);
  color: var(--color-down);
}
.ticker-signal-row.sig-sell.sig-strong .sig-badge,
.ticker-signal-row.sig-stop.sig-strong .sig-badge {
  background: var(--color-down);
  color: #ffffff;
}
.ticker-signal-row.sig-sell .sig-right,
.ticker-signal-row.sig-stop .sig-right {
  color: var(--color-down);
}
.ticker-signal-row.sig-hold .sig-badge {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}

/* ── 最近日线均线副行（与桌面 TickerBar.vue 一致：左侧均线本色+价位，右侧正红负绿+上/下边框，无底纹） ── */
.ticker-ma-row {
  --ma-color: var(--color-text-secondary);
  --ma-dist-color: var(--color-text-tertiary);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 1px 0 0;
  font-size: 11px;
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
  gap: 5px;
  min-width: 0;
  color: var(--color-text-secondary);
}

.ma-bar {
  width: 2.5px;
  height: 10px;
  border-radius: 1px;
  background: var(--ma-color);
  flex-shrink: 0;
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
  padding: 1px 3px;
  background: transparent;
  color: var(--ma-dist-color);
  line-height: 14px;
}

/* L1（常规未触线）：柔和均线色 + 1px 虚线上/下边框（线下阻力上边、线上支撑底边） */
.ticker-ma-row.ma-lv-1 .ma-bar {
  opacity: 0.58;
}
.ticker-ma-row.ma-lv-1 .ma-name {
  opacity: 0.84;
}
.ticker-ma-row.ma-lv-1 .ma-price {
  color: var(--color-text-secondary);
}
.ticker-ma-row.ma-lv-1 .ma-pill {
  opacity: 0.84;
}
.ticker-ma-row.ma-lv-1.ma-resistance .ma-pill {
  border-top: 1px dashed var(--ma-dist-color);
}
.ticker-ma-row.ma-lv-1.ma-support .ma-pill {
  border-bottom: 1px dashed var(--ma-dist-color);
}

/* L2（触线强调）：满饱和均线本色 + 主色半粗均线价 + 2px 实线上/下边框加粗数字 */
.ticker-ma-row.ma-lv-2 .ma-name,
.ticker-ma-row.ma-lv-2 .ma-price {
  font-weight: var(--font-weight-semibold);
}
.ticker-ma-row.ma-lv-2 .ma-price {
  color: var(--color-text-primary);
}
.ticker-ma-row.ma-lv-2 .ma-pill {
  font-weight: var(--font-weight-bold);
}
.ticker-ma-row.ma-lv-2.ma-resistance .ma-pill {
  padding: 1px 3px 0;
  border-top: 2px solid var(--ma-dist-color);
}
.ticker-ma-row.ma-lv-2.ma-support .ma-pill {
  padding: 0 3px 1px;
  border-bottom: 2px solid var(--ma-dist-color);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }

/* ── 持仓成本与实时盈亏副行（一键直达编辑成本） ── */
.ticker-pos-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  padding: 3px 6px;
  border: 1px solid color-mix(in srgb, var(--color-cost-line) 28%, transparent);
  border-radius: var(--radius-sm);
  background: color-mix(in srgb, var(--color-cost-line) 8%, transparent);
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-mono);
  line-height: 1.3;
  cursor: pointer;
  text-align: left;
  transition: background-color var(--transition-fast), border-color var(--transition-fast);
}

.ticker-pos-row:active {
  background: color-mix(in srgb, var(--color-cost-line) 18%, transparent);
  border-color: color-mix(in srgb, var(--color-cost-line) 52%, transparent);
}

.pos-left {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
}

.pos-bar {
  width: 2.5px;
  height: 10px;
  border-radius: 1px;
  background: var(--color-cost-line);
  flex-shrink: 0;
}

.pos-icon {
  color: var(--color-cost-line);
  flex-shrink: 0;
}

.pos-tag {
  color: var(--color-cost-line);
  font-family: var(--font-sans);
  font-weight: 600;
}

.pos-cost {
  color: var(--color-text-primary);
  font-weight: 500;
}

.pos-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.pos-pnl {
  font-weight: 600;
}

.pos-edit-hint {
  font-family: var(--font-sans);
  font-size: 10px;
  color: var(--color-text-tertiary);
}
</style>
