<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import type { MinuteData } from '@/types';
import {
  cnCategory,
  formatCapitalDelta,
  formatIndexCode,
  formatPrice,
  getQuotePrecision,
} from '@/utils/format';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import {
  mapMinuteBars,
  sessionPrevClose,
} from '@/utils/minuteBars';
import {
  readSparklinePalette,
  renderSparklineCanvas,
} from '@/utils/tickerSparkline';
import type { TickerChartStyle, TickerSignalMode } from '@/utils/prefs';
import { DAILY_MA_PERIODS, isIndexSymbol } from '@/utils/nearbyMa';
import {
  formatTickerPositionDisplay,
  formatCompactTickerBadge,
  pctToneClass,
} from '@/utils/strategyFormat';
import { getCachedSparkline, loadSparkline } from './sparklineCache';
import type { MarketSession, MobileTickerItem } from './types';

const MOBILE_SPARKLINE_WIDTH = 56;
const MOBILE_SPARKLINE_HEIGHT = 24;

const props = defineProps<{
  item: MobileTickerItem;
  session: MarketSession;
  showSparkline: boolean;
  sparklineStyle: TickerChartStyle;
  showTurnoverDelta: boolean;
  nearbyMaMode: 'off' | 'nearby' | 'always';
  signalMode?: TickerSignalMode;
  showPositionSignal?: boolean;
  showMarketTag?: boolean;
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

const precision = computed(() =>
  getQuotePrecision(normalizedCode.value, props.item.price ?? undefined),
);

const priceText = computed(() =>
  formatPrice(props.item.price, '--', precision.value),
);

const pctClass = computed(() => pctToneClass(props.item.change_pct));

const pctText = computed(() => {
  const pct = props.item.change_pct;
  if (pct == null || !Number.isFinite(pct)) return '--';
  const sign = pct > 0 ? '+' : '';
  return `${sign}${pct.toFixed(2)}%`;
});

const effectiveShowPosSig = computed(() =>
  props.showPositionSignal !== undefined
    ? props.showPositionSignal
    : props.signalMode !== 'off',
);

const turnoverDeltaText = computed(() => {
  if (!props.showTurnoverDelta || props.item.turnover_delta == null) return '';
  return formatCapitalDelta(props.item.turnover_delta, { compact: true });
});

const turnoverDeltaClass = computed(() => {
  const d = props.item.turnover_delta;
  if (d == null || Math.abs(d) < 1e4) return 'flat';
  return d > 0 ? 'up' : 'down';
});

const focusBadge = computed(() =>
  props.item.kind === 'stock' && effectiveShowPosSig.value
    ? formatCompactTickerBadge(props.item.signal)
    : null,
);

const positionDisplay = computed(() => {
  if (!effectiveShowPosSig.value || props.item.kind !== 'stock' || !props.item.position) {
    return null;
  }
  const cost = props.item.position.cost_price;
  const posPrecision = getQuotePrecision(normalizedCode.value, props.item.price ?? cost);
  return formatTickerPositionDisplay(cost, props.item.price, posPrecision);
});

function formatCompactMaDist(pct: number): string {
  if (Math.abs(pct) < 0.05) return '0.0%';
  const sign = pct > 0 ? '+' : '';
  return `${sign}${pct.toFixed(1)}%`;
}

const nearbyMa = computed(() => {
  if (
    props.nearbyMaMode === 'off' ||
    isIndexSymbol(props.item.code, props.item.kind) ||
    !props.item.nearby_ma
  ) {
    return null;
  }
  const ma = props.item.nearby_ma;
  if (
    props.nearbyMaMode === 'nearby' &&
    ma.alert_level < 2 &&
    Math.abs(ma.distance_pct) > 2.0 + 1e-9
  ) {
    return null;
  }
  const level: 1 | 2 = ma.alert_level >= 2 ? 2 : 1;
  const colorIndex = Math.max(0, Math.min(DAILY_MA_PERIODS.length - 1, ma.color_index ?? 0));
  return {
    label: ma.label,
    distanceText: formatCompactMaDist(ma.distance_pct),
    level,
    colorIndex,
  };
});

const hasMeta = computed(() =>
  Boolean(positionDisplay.value || nearbyMa.value || turnoverDeltaText.value),
);

// ── 长按 / 右键快捷菜单（支持触控与鼠标指针；滑动超过 10px 立即取消，不干扰滚动与左右切组） ──
const LONG_PRESS_MS = 420;
const LONG_PRESS_MOVE_PX = 10;
let longPressTimer: ReturnType<typeof setTimeout> | null = null;
let pressPointerId: number | null = null;
let touchStartX = 0;
let touchStartY = 0;
let suppressNextClick = false;
let pressListenersAttached = false;

function detachPressListeners() {
  if (!pressListenersAttached || typeof window === 'undefined') return;
  window.removeEventListener('pointermove', onWindowPointerMove);
  window.removeEventListener('pointerup', onWindowPointerEnd);
  window.removeEventListener('pointercancel', onWindowPointerEnd);
  pressListenersAttached = false;
}

function clearLongPress() {
  if (longPressTimer !== null) {
    clearTimeout(longPressTimer);
    longPressTimer = null;
  }
  pressPointerId = null;
  detachPressListeners();
}

function canQuickAction(): boolean {
  return props.item.kind === 'stock';
}

function onRowPointerDown(e: PointerEvent) {
  clearLongPress();
  if (!canQuickAction()) return;
  if (e.pointerType === 'mouse' && e.button !== 0) return;
  const target = e.target as Element | null;
  if (target?.closest('.meta-pos')) return;
  pressPointerId = e.pointerId;
  touchStartX = e.clientX;
  touchStartY = e.clientY;
  if (!pressListenersAttached && typeof window !== 'undefined') {
    window.addEventListener('pointermove', onWindowPointerMove);
    window.addEventListener('pointerup', onWindowPointerEnd);
    window.addEventListener('pointercancel', onWindowPointerEnd);
    pressListenersAttached = true;
  }
  longPressTimer = setTimeout(() => {
    clearLongPress();
    suppressNextClick = true;
    emit('quickAction', props.item);
  }, LONG_PRESS_MS);
}

function onWindowPointerMove(e: PointerEvent) {
  if (longPressTimer === null || pressPointerId !== e.pointerId) return;
  if (
    Math.abs(e.clientX - touchStartX) > LONG_PRESS_MOVE_PX ||
    Math.abs(e.clientY - touchStartY) > LONG_PRESS_MOVE_PX
  ) {
    clearLongPress();
  }
}

function onWindowPointerEnd(e: PointerEvent) {
  if (pressPointerId !== e.pointerId) return;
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

function drawSparkline(): void {
  const canvas = canvasRef.value;
  if (!canvas || !props.showSparkline) return;
  const raw = minuteData.value;
  const dpr = Math.min(window.devicePixelRatio || 1, 3);
  renderSparklineCanvas(canvas, {
    bars: raw && raw.length > 0 ? mapMinuteBars(raw) : [],
    dataPrevClose: raw && raw.length > 0 ? sessionPrevClose(raw) : 0,
    fallbackPrevClose: props.item.prev_close,
    price: props.item.price,
    quoteTime: props.item.quote_time,
    fallbackRising: (props.item.change_pct ?? 0) >= 0,
    dotWithoutPrevClose: true,
    style: props.sparklineStyle,
    width: MOBILE_SPARKLINE_WIDTH,
    height: MOBILE_SPARKLINE_HEIGHT,
    dpr,
    palette: readSparklinePalette(),
  });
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
  { flush: 'post' },
);
</script>

<template>
  <div
    role="button"
    tabindex="0"
    class="ticker-row"
    :class="{ 'is-single-line': !hasMeta, 'no-spark': !showSparkline }"
    @click="onRowClick"
    @keydown.enter="emit('select', item)"
    @keydown.space.prevent="emit('select', item)"
    @pointerdown="onRowPointerDown"
    @contextmenu.prevent="onRowContextMenu"
    @dragstart.prevent
  >
    <!-- Left Column: Name + Signal Badge, optional Line 2 Metadata -->
    <div class="row-left">
      <div class="name-line">
        <MarketTag
          v-if="showMarketTag && item.kind === 'stock'"
          :code="item.code"
          :category="cnCategory(item.code)"
        />
        <span class="stock-name">{{ item.name }}</span>
        <span
          v-if="focusBadge"
          class="focus-badge row-signal-badge"
          :data-focus="focusBadge.tone"
          :title="focusBadge.title"
        >
          {{ focusBadge.text }}
        </span>
      </div>

      <div v-if="hasMeta" class="meta-line tabular-nums">
        <button
          v-if="positionDisplay"
          type="button"
          class="meta-pos"
          :class="positionDisplay.tone"
          :aria-label="`编辑 ${item.name} 持仓成本 ${positionDisplay.costText}`"
          @click.stop="emit('editPosition', item)"
        >
          持{{ positionDisplay.pnlText }}
        </button>

        <span
          v-if="nearbyMa"
          class="meta-ma"
          :class="[`ma-c-${nearbyMa.colorIndex}`, { 'is-touch': nearbyMa.level === 2 }]"
        >
          {{ nearbyMa.label }} {{ nearbyMa.distanceText }}
        </span>

        <span
          v-if="turnoverDeltaText"
          class="meta-delta"
          :class="turnoverDeltaClass"
        >
          {{ turnoverDeltaText }}
        </span>
      </div>
    </div>

    <!-- Center: Optional 56x24 Single-Source Sparkline -->
    <div v-if="showSparkline" class="row-sparkline" aria-hidden="true">
      <canvas
        ref="canvasRef"
        class="sparkline-canvas"
        :style="{
          width: `${MOBILE_SPARKLINE_WIDTH}px`,
          height: `${MOBILE_SPARKLINE_HEIGHT}px`,
        }"
      />
    </div>

    <!-- Right Column: Primary-Ink Bold Price + Fixed-Width Soft-Tinted % Pill -->
    <div class="row-right tabular-nums">
      <span class="stock-price">{{ priceText }}</span>
      <span class="stock-pct-pill" :class="pctClass">{{ pctText }}</span>
    </div>
  </div>
</template>

<style scoped src="../components/ticker/focusBadge.css"></style>
<style scoped>
.ticker-row {
  width: 100%;
  min-height: 54px;
  display: grid;
  grid-template-columns: minmax(0, 1fr) 54px 126px;
  align-items: center;
  gap: 5px;
  text-align: left;
  background: var(--color-surface-1);
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  padding: 9px 12px;
  cursor: pointer;
  color: inherit;
  user-select: none;
  -webkit-user-select: none;
  -webkit-touch-callout: none;
  transition: background-color var(--transition-fast);
}

.ticker-row.no-spark {
  grid-template-columns: minmax(0, 1fr) 126px;
}

.ticker-row.is-single-line {
  min-height: 44px;
  padding: 8px 12px;
}

.ticker-row:active {
  background: var(--color-surface-2);
}

/* ── Left Column ── */
.row-left {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.name-line {
  display: flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
}

.stock-name {
  font-size: 14px;
  font-weight: 600;
  line-height: 1.25;
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.row-signal-badge {
  font-size: 10px;
  line-height: 16px;
  padding: 0 4px;
  border-radius: 4px;
}

.meta-line {
  display: flex;
  align-items: center;
  gap: 5px;
  font-size: 10.5px;
  line-height: 1.25;
  font-family: var(--font-mono);
  white-space: nowrap;
  overflow: hidden;
}

.meta-pos {
  flex: 0 0 auto;
  padding: 0;
  margin: 0;
  border: none;
  background: transparent;
  font-family: inherit;
  font-size: inherit;
  line-height: inherit;
  font-weight: 600;
  cursor: pointer;
}

.meta-ma {
  flex: 0 0 auto;
  color: var(--ma-color, var(--color-text-secondary));
}

.meta-ma.is-touch {
  font-weight: 600;
}

.meta-ma.ma-c-0 { --ma-color: var(--color-ma-5); }
.meta-ma.ma-c-1 { --ma-color: var(--color-ma-10); }
.meta-ma.ma-c-2 { --ma-color: var(--color-ma-20); }
.meta-ma.ma-c-3 { --ma-color: var(--color-ma-30); }
.meta-ma.ma-c-4 { --ma-color: var(--color-ma-60); }
.meta-ma.ma-c-5 { --ma-color: var(--color-ma-120); }

.meta-delta {
  flex: 0 1 auto;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* ── Center Sparkline ── */
.row-sparkline {
  display: flex;
  align-items: center;
  justify-content: center;
}

.sparkline-canvas {
  display: block;
}

/* ── Right Column ── */
.row-right {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 7px;
  font-family: var(--font-mono);
}

.stock-price {
  font-size: 14px;
  font-weight: 700;
  color: var(--color-text-primary);
  text-align: right;
  white-space: nowrap;
}

.stock-pct-pill {
  min-width: 64px;
  height: 26px;
  padding: 0 6px;
  border-radius: 6px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 12.5px;
  font-weight: 700;
  white-space: nowrap;
}

.stock-pct-pill.up {
  color: var(--color-up);
  background: var(--color-up-bg);
}

.stock-pct-pill.down {
  color: var(--color-down);
  background: var(--color-down-bg);
}

.stock-pct-pill.flat {
  color: var(--color-text-secondary);
  background: var(--color-surface-2);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
</style>
