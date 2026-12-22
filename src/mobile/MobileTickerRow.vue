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
  mapMinuteBars,
  sessionPrevClose,
} from '@/utils/minuteBars';
import {
  readSparklinePalette,
  renderSparklineCanvas,
  SPARKLINE_CANVAS_HEIGHT,
  SPARKLINE_CANVAS_WIDTH,
} from '@/utils/tickerSparkline';
import type { TickerChartStyle, TickerSignalMode } from '@/utils/prefs';
import { DAILY_MA_PERIODS, formatMaDistance, isIndexSymbol } from '@/utils/nearbyMa';
import {
  formatTickerPositionDisplay,
  formatTickerSignal,
  pctToneClass,
  supportsPosition,
} from '@/utils/strategyFormat';
import { formatTickerRadarRow } from '@/utils/boardStrength';
import TickerSubRows, { type TickerMaRowData } from '@/components/ticker/TickerSubRows.vue';
import { getCachedSparkline, loadSparkline } from './sparklineCache';
import type { MarketSession, MobileTickerItem } from './types';

const props = withDefaults(
  defineProps<{
    item: MobileTickerItem;
    session: MarketSession;
    showSparkline: boolean;
    sparklineStyle: TickerChartStyle;
    showTurnoverDelta: boolean;
    nearbyMaMode: 'off' | 'nearby' | 'always';
    signalMode?: TickerSignalMode;
    showStrengthRadar?: boolean;
    isNew?: boolean;
    themeKey: string;
  }>(),
  {
    showStrengthRadar: true,
  },
);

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

const pctClass = computed(() => pctToneClass(props.item.change_pct));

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

const radarRow = computed(() =>
  props.showStrengthRadar && props.item.kind === 'stock'
    ? formatTickerRadarRow(props.item.radar)
    : null,
);

const positionDisplay = computed(() => {
  if (props.item.kind !== 'stock' || !props.item.position) return null;
  const cost = props.item.position.cost_price;
  const posPrecision = getQuotePrecision(normalizedCode.value, props.item.price ?? cost);
  return formatTickerPositionDisplay(cost, props.item.price, posPrecision);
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
const nearbyMa = computed<TickerMaRowData | null>(() => {
  if (
    props.nearbyMaMode === 'off' ||
    isIndexSymbol(props.item.code, props.item.kind) ||
    !props.item.nearby_ma
  ) {
    return null;
  }
  const ma = props.item.nearby_ma;
  const side: 'support' | 'resistance' = ma.distance_pct >= 0 ? 'support' : 'resistance';
  const level: 1 | 2 = ma.alert_level >= 2 ? 2 : 1;
  const colorIndex = Math.max(0, Math.min(DAILY_MA_PERIODS.length - 1, ma.color_index ?? 0));
  return {
    label: ma.label,
    priceText: formatPrice(ma.value, '--', precision.value),
    distanceText: formatMaDistance(ma.distance_pct),
    side,
    level,
    colorIndex,
  };
});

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
    width: SPARKLINE_CANVAS_WIDTH,
    height: SPARKLINE_CANVAS_HEIGHT,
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
      'with-radar': Boolean(radarRow),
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

    <TickerSubRows
      density="mobile"
      :ma="nearbyMa"
      :signal="signalDisplay"
      :radar="radarRow"
      :position="positionDisplay"
      :is-new="isNew"
      :position-aria-label="positionDisplay ? `编辑 ${item.name} 持仓成本 ${positionDisplay.costText}` : undefined"
      @edit-position="emit('editPosition', item)"
    />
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

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
