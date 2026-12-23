<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { ChevronLeft, ChevronRight, X } from '@lucide/vue';
import type {
  DailyBarSelection,
  HistoricalMinuteTradeContext,
  StrategyTradeRecord,
  LiveSignal,
  MainOverlayType,
  PeriodType,
  StockPosition,
  StockStrategyProfile,
  SubIndicatorType,
} from '@/types';
import {
  cnCategory,
  formatCode,
  formatIndexCode,
  formatPrice,
  getQuotePrecision,
  marketTag,
} from '@/utils/format';
import {
  bestStrategyTrades as selectBestStrategyTrades,
  calcPositionPnlPct,
  formatHistorySummaryChip,
  isStrategyEligible,
  pctToneClass,
  supportsPosition,
} from '@/utils/strategyFormat';
import { formatVolumeCompareBadge } from '@/utils/volumeCompare';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import DetailChartPane from '@/components/detail/DetailChartPane.vue';
import { fetchDailyKlineFresh, readFreshDailyKlineCache } from '@/utils/dailyKlineCache';
import { selectHistoryDay } from '@/utils/intradayReplay';
import { useTickerHistory } from '@/composables/useTickerHistory';
import StockBacktestPanel from '@/components/detail/StockBacktestPanel.vue';
import DetailSignalStrip from '@/components/detail/DetailSignalStrip.vue';
import PositionPillButton from '@/components/detail/PositionPillButton.vue';
import HistoricalMinuteDialog from '@/components/detail/HistoricalMinuteDialog.vue';
import { mobileApi } from './api';
import MobileSheet from './MobileSheet.vue';
import MobilePositionSheet, { type MobilePositionTarget } from './MobilePositionSheet.vue';
import {
  createHorizontalSwipeTracker,
  resolveSwipeNeighbors,
  type SwipeDirection,
} from './detailSwipe';
import type { MobileStockStrategyDetail, MobileTickerItem } from './types';

const props = defineProps<{
  item: MobileTickerItem | null;
  items?: MobileTickerItem[];
  initialPeriod?: PeriodType;
}>();

const emit = defineEmits<{
  close: [];
  select: [key: string];
  positionUpdated: [];
}>();

const activePeriod = ref<PeriodType>('minute');
const activeMainOverlay = ref<MainOverlayType>('MA');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const historicalSelection = ref<DailyBarSelection | null>(null);
const {
  historyOpen, markers: showStrategyMarkers, dailyCount,
  onSymbolChange, setHistoryOpen, toggleHistory, setHistoryMarkers,
  jumpTrade: locateTrade, pendingTradeContext: historicalTradeContext,
} = useTickerHistory(activePeriod, { scope: 'mobile', persistOpen: true });

const minuteError = ref('');
let minuteRequest = 0;
function backToChart() {
  minuteRequest++;
  minuteError.value = '';
  setHistoryOpen(false);
}
function jumpTrade(trade: StrategyTradeRecord) {
  backToChart();
  void locateTrade(trade);
}

async function viewMinute({ date, tradeContext }: { date: string; tradeContext?: HistoricalMinuteTradeContext }) {
  const item = props.item;
  if (!item) return;
  const request = ++minuteRequest;
  minuteError.value = '';
  try {
    const cached = readFreshDailyKlineCache('tencent', item.market, item.code);
    const day = (cached && selectHistoryDay(cached, date))
      ?? selectHistoryDay(await fetchDailyKlineFresh('tencent', item.code, item.market, 750), date);
    if (request !== minuteRequest || !historyOpen.value) return;
    if (!day) {
      minuteError.value = date + ' 暂无对应日线数据';
      return;
    }
    historicalTradeContext.value = tradeContext ?? null;
    historicalSelection.value = day;
  } catch {
    if (request === minuteRequest) minuteError.value = '日线加载失败，请重试';
  }
}

const posTarget = ref<MobilePositionTarget | null>(null);

const isMarketOverlayEligible = computed(() =>
  Boolean(
    props.item &&
    props.item.kind === 'stock' &&
    props.item.market.toUpperCase() === 'CN' &&
    cnCategory(props.item.code) !== 'ZS',
  ),
);

const { canOverlayMarket, intradayBenchmarks } = useMarketRhythmOverlay({
  code: computed(() => props.item?.code ?? ''),
  market: computed(() => props.item?.market ?? 'CN'),
  enabled: isMarketOverlayEligible,
  isMinute: computed(() => activePeriod.value === 'minute'),
});

// ── A 股波段策略详情拉取与轻缓存 ──
const strategyDetailCache = new Map<string, MobileStockStrategyDetail>();
const strategyProfile = ref<StockStrategyProfile | null>(null);
const strategySignalOverride = ref<LiveSignal | null>(null);
const strategyPositionOverride = ref<StockPosition | null | undefined>(undefined);
let strategyAbort: AbortController | null = null;

const isEligibleStock = computed(() =>
  Boolean(props.item && props.item.kind === 'stock' && isStrategyEligible(props.item.code, props.item.market)),
);

const canPosition = computed(() =>
  Boolean(props.item && props.item.kind === 'stock' && supportsPosition(props.item.code, props.item.market)),
);

const effectiveSignal = computed<LiveSignal | null>(() =>
  isEligibleStock.value ? (strategySignalOverride.value ?? props.item?.signal ?? null) : null,
);

const effectivePosition = computed<StockPosition | null>(() => {
  if (!canPosition.value) return null;
  return strategyPositionOverride.value !== undefined
    ? strategyPositionOverride.value
    : (props.item?.position ?? null);
});

const positionPnlPct = computed(() =>
  calcPositionPnlPct(props.item?.price, effectivePosition.value?.cost_price),
);

async function loadStrategyDetail(item: MobileTickerItem) {
  strategyAbort?.abort();
  if (item.kind !== 'stock' || !isStrategyEligible(item.code, item.market)) {
    strategyProfile.value = null;
    strategySignalOverride.value = null;
    strategyPositionOverride.value = undefined;
    return;
  }
  const cacheKey = `${item.market}:${item.code}`;
  const cached = strategyDetailCache.get(cacheKey);
  strategyProfile.value = cached?.profile ?? null;
  strategySignalOverride.value = cached?.signal ?? null;
  strategyPositionOverride.value = cached ? cached.position : undefined;

  const controller = new AbortController();
  strategyAbort = controller;
  try {
    const res = await mobileApi.fetchStockStrategyDetail(item.code, item.market, item.name, controller.signal);
    if (controller.signal.aborted) return;
    strategyDetailCache.set(cacheKey, res);
    strategyProfile.value = res.profile;
    strategySignalOverride.value = res.signal;
    strategyPositionOverride.value = res.position;
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') return;
  }
}

function openPositionSheet() {
  if (!props.item || !canPosition.value) return;
  posTarget.value = {
    code: props.item.code,
    market: props.item.market,
    name: props.item.name,
    price: props.item.price,
    position: effectivePosition.value,
    signal: effectiveSignal.value,
  };
}

function handlePositionSaved(ev: {
  code: string;
  market: string;
  position: StockPosition | null;
  signal: LiveSignal | null;
}) {
  const key = `${ev.market}:${ev.code}`;
  strategyPositionOverride.value = ev.position;
  if (ev.signal) strategySignalOverride.value = ev.signal;
  const cached = strategyDetailCache.get(key);
  if (cached) {
    strategyDetailCache.set(key, { ...cached, position: ev.position, signal: ev.signal ?? cached.signal });
  }
  emit('positionUpdated');
}

// ── 左右滑动 / 按钮切换上一个、下一个标的 ──
const neighbors = computed(() => resolveSwipeNeighbors(props.items ?? [], props.item?.key ?? null));

const swipeTracker = createHorizontalSwipeTracker();
const swipeOffsetX = ref(0);
const swipeDragging = ref(false);
const swipeDirection = ref<SwipeDirection | null>(null);
const swipeReady = ref(false);
const switchAnim = ref<'from-left' | 'from-right' | ''>('');
let switchAnimTimer: ReturnType<typeof setTimeout> | null = null;

function resetSwipeVisual() {
  swipeOffsetX.value = 0;
  swipeDragging.value = false;
  swipeDirection.value = null;
  swipeReady.value = false;
}

function triggerSwitchAnim(dir: SwipeDirection) {
  if (switchAnimTimer !== null) clearTimeout(switchAnimTimer);
  switchAnim.value = dir === 'next' ? 'from-right' : 'from-left';
  switchAnimTimer = setTimeout(() => {
    switchAnim.value = '';
    switchAnimTimer = null;
  }, 190);
}

function goPrev() {
  const target = neighbors.value.prev;
  if (!target) return;
  triggerSwitchAnim('prev');
  emit('select', target.key);
}

function goNext() {
  const target = neighbors.value.next;
  if (!target) return;
  triggerSwitchAnim('next');
  emit('select', target.key);
}

function shouldIgnoreSwipeTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  const scrollStrip = target.closest('[data-swipe-ignore]');
  if (scrollStrip && scrollStrip.scrollWidth > scrollStrip.clientWidth + 1) return true;
  if (activePeriod.value !== 'minute' && target.closest('[data-chart-pan]')) return true;
  return false;
}

function onTouchStart(e: TouchEvent) {
  resetSwipeVisual();
  if (!props.item || historicalSelection.value !== null || neighbors.value.total <= 1 || e.touches.length !== 1 || shouldIgnoreSwipeTarget(e.target)) {
    swipeTracker.cancel();
    return;
  }
  const t = e.touches[0];
  swipeTracker.start(t.clientX, t.clientY, Date.now());
}

function onTouchMove(e: TouchEvent) {
  if (e.touches.length !== 1) {
    swipeTracker.cancel();
    resetSwipeVisual();
    return;
  }
  const t = e.touches[0];
  const res = swipeTracker.move(t.clientX, t.clientY, Date.now(), {
    hasPrev: Boolean(neighbors.value.prev),
    hasNext: Boolean(neighbors.value.next),
  });
  if (res.locked) {
    if (e.cancelable) e.preventDefault();
    swipeDragging.value = true;
    swipeOffsetX.value = res.offsetX;
    swipeDirection.value = res.direction;
    swipeReady.value = res.ready;
  }
}

function onTouchEnd(e: TouchEvent) {
  const t = e.changedTouches[0];
  const dir = t
    ? swipeTracker.end(t.clientX, t.clientY, Date.now(), {
        hasPrev: Boolean(neighbors.value.prev),
        hasNext: Boolean(neighbors.value.next),
      })
    : (swipeTracker.cancel(), null);
  resetSwipeVisual();
  if (dir === 'prev') goPrev();
  else if (dir === 'next') goNext();
}

function onTouchCancel() {
  swipeTracker.cancel();
  resetSwipeVisual();
}

const swipeBodyStyle = computed(() =>
  !swipeDragging.value && swipeOffsetX.value === 0
    ? undefined
    : {
        transform: `translate3d(${Math.round(swipeOffsetX.value * 0.45)}px, 0, 0)`,
        transition: swipeDragging.value ? 'none' : 'transform 160ms ease-out',
      },
);

const swipeHint = computed<{ label: string; edge: boolean; ready: boolean; side: 'left' | 'right' } | null>(() => {
  if (!swipeDragging.value || !swipeDirection.value || Math.abs(swipeOffsetX.value) < 18) return null;
  if (swipeDirection.value === 'prev') {
    const prev = neighbors.value.prev;
    return prev
      ? { label: `上一只 · ${prev.name}`, edge: false, ready: swipeReady.value, side: 'left' }
      : { label: '已是第一只', edge: true, ready: false, side: 'left' };
  }
  const next = neighbors.value.next;
  return next
    ? { label: `下一只 · ${next.name}`, edge: false, ready: swipeReady.value, side: 'right' }
    : { label: '已是最后一只', edge: true, ready: false, side: 'right' };
});

function onArrowKey(e: KeyboardEvent) {
  if (!props.item || historicalSelection.value !== null || posTarget.value !== null) return;
  if (e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === 'ArrowLeft' && neighbors.value.prev) {
    e.preventDefault();
    goPrev();
  } else if (e.key === 'ArrowRight' && neighbors.value.next) {
    e.preventDefault();
    goNext();
  }
}

let keyListenerAttached = false;
function setKeyListener(active: boolean) {
  if (typeof window === 'undefined') return;
  if (active && !keyListenerAttached) {
    window.addEventListener('keydown', onArrowKey);
    keyListenerAttached = true;
  } else if (!active && keyListenerAttached) {
    window.removeEventListener('keydown', onArrowKey);
    keyListenerAttached = false;
  }
}

watch(() => Boolean(props.item), setKeyListener, { immediate: true });

onBeforeUnmount(() => {
  setKeyListener(false);
  strategyAbort?.abort();
  if (switchAnimTimer !== null) {
    clearTimeout(switchAnimTimer);
    switchAnimTimer = null;
  }
});

watch(
  () => props.item?.key,
  (next, prev) => {
    if (next !== prev) {
      minuteRequest++;
      minuteError.value = '';
      onSymbolChange();
      historicalSelection.value = null;
      strategyPositionOverride.value = undefined;
      swipeTracker.cancel();
      resetSwipeVisual();
    }
    if (!next) {
      strategyAbort?.abort();
      activePeriod.value = 'minute';
    } else {
      if (!prev && props.initialPeriod) activePeriod.value = props.initialPeriod;
      if (props.item) void loadStrategyDetail(props.item);
    }
  },
  { immediate: true },
);

const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => props.item?.code ?? ''),
  market: computed(() => props.item?.market ?? ''),
  pollMs: 15_000,
});

const normalizedCode = computed(() => (props.item ? formatIndexCode(props.item.code) : ''));
const displayCode = computed(() => (props.item ? formatCode(props.item.code) : ''));
const badgeText = computed(() => {
  if (!props.item) return '';
  if (props.item.kind === 'index') return '指';
  return marketTag(props.item.code, cnCategory(props.item.code)) || props.item.market;
});
const precision = computed(() =>
  props.item ? getQuotePrecision(normalizedCode.value, props.item.price ?? undefined) : 2,
);
const priceText = computed(() => (props.item ? formatPrice(props.item.price, '--', precision.value) : '--'));
const changeText = computed(() => {
  if (!props.item || props.item.change == null || props.item.change_pct == null) return '--';
  const sign = props.item.change > 0 ? '+' : '';
  const pctSign = props.item.change_pct > 0 ? '+' : '';
  return `${sign}${props.item.change.toFixed(precision.value)} (${pctSign}${props.item.change_pct.toFixed(2)}%)`;
});
const pctClass = computed(() => pctToneClass(props.item?.change_pct));
const liveKlineQuote = computed(() => {
  const price = props.item?.price;
  return price != null && Number.isFinite(price) && price > 0 ? { price } : null;
});
const compareBadge = computed(() =>
  formatVolumeCompareBadge(volumeCompare.value, { compact: true, ratioPrefix: '比' }),
);
const historyChip = computed(() => formatHistorySummaryChip(effectiveSignal.value, strategyProfile.value));
const bestStrategyTrades = computed(() => selectBestStrategyTrades(strategyProfile.value));
</script>

<template>
  <MobileSheet
    :open="Boolean(item)"
    :label="item?.name ?? '标的详情'"
    :z-index="300"
    height="92dvh"
    max-height="92dvh"
    padding="6px 10px calc(10px + env(safe-area-inset-bottom, 0px))"
    gap="6px"
    handle-margin="0 auto"
    overflow-hidden
    :closable="historicalSelection === null && posTarget === null"
    @close="emit('close')"
  >
    <div
      v-if="item"
      class="drawer-touch-host"
      @touchstart.passive="onTouchStart"
      @touchmove="onTouchMove"
      @touchend="onTouchEnd"
      @touchcancel="onTouchCancel"
    >
      <div
        class="drawer-swipe-body"
        :class="switchAnim ? `switch-${switchAnim}` : ''"
        :style="swipeBodyStyle"
      >
        <header class="drawer-header">
          <div class="drawer-header-top">
            <div class="drawer-name-row">
              <span class="drawer-badge" :class="{ 'is-index': item.kind === 'index' }">{{ badgeText }}</span>
              <h2 class="drawer-name">{{ item.name }}</h2>
              <span class="drawer-code tabular-nums">{{ displayCode }}</span>
            </div>
            <div class="drawer-header-actions">
              <PositionPillButton
                v-if="canPosition"
                density="mobile"
                :show-cost-prefix="false"
                :cost-price="effectivePosition?.cost_price"
                :pnl-pct="positionPnlPct"
                :precision="precision"
                :title="effectivePosition ? '编辑持仓成本' : '设置持仓成本'"
                @click="openPositionSheet"
              />
              <button type="button" class="drawer-close" aria-label="关闭详情" @click="emit('close')">
                <X :size="18" />
              </button>
            </div>
          </div>
          <div data-swipe-ignore class="drawer-quote-row tabular-nums">
            <span class="drawer-price" :class="pctClass">{{ priceText }}</span>
            <span class="drawer-change" :class="pctClass">{{ changeText }}</span>
            <span
              v-if="compareBadge && activePeriod !== 'minute'"
              class="compare-badge"
              :class="compareBadge.direction"
            >
              {{ compareBadge.compactText }}
            </span>
          </div>
        </header>

        <DetailSignalStrip
          v-if="effectiveSignal || historyChip"
          :signal="effectiveSignal"
          :precision="precision"
          :history-chip-text="historyChip?.text"
          :history-open="historyOpen"
          @toggle-history="historyOpen ? backToChart() : toggleHistory()"
        />
        <span v-if="minuteError" class="minute-error" role="alert">{{ minuteError }}</span>
        <StockBacktestPanel
          v-if="historyOpen && isEligibleStock"
          layout="mobile"
          show-close-to-chart
          @back-to-chart="backToChart"
          :profile="strategyProfile"
          :precision="precision"
          :show-signals="showStrategyMarkers"
          @update:show-signals="setHistoryMarkers"
          @jump-trade="jumpTrade"
          @view-minute="viewMinute"
        />

        <DetailChartPane
          v-else
          v-model:period="activePeriod"
          v-model:sub-indicator="activeSubIndicator"
          v-model:main-overlay="activeMainOverlay"
          ref="dailyChart"
          :daily-count="dailyCount"
          :show-signals="showStrategyMarkers"
          @update:show-signals="setHistoryMarkers"
          :code="item.code"
          :market="item.market"
          :name="item.name"
          :prev-close="item.prev_close ?? undefined"
          :volume-compare="volumeCompare"
          :live-quote="liveKlineQuote"
          :strategy-trades="bestStrategyTrades"
          :live-signal="effectiveSignal"
          :position-cost="effectivePosition?.cost_price ?? null"
          :can-overlay-market="canOverlayMarket"
          :intraday-benchmarks="intradayBenchmarks"
          compact
          :signal-button="isEligibleStock ? 'compact' : 'none'"
          signal-toggle-title="在日K上叠加历史模拟 B/S 买卖点"
          show-history-btn
          hide-in-range-cost
          swipe-safe
          framed
          @select-day="historicalSelection = $event"
        >
          <template #chart-overlay>
            <div
              v-if="swipeHint"
              class="swipe-hint-pill"
              :class="[`side-${swipeHint.side}`, { 'is-ready': swipeHint.ready, 'is-edge': swipeHint.edge }]"
              aria-live="polite"
            >
              <ChevronLeft v-if="swipeHint.side === 'left' && !swipeHint.edge" :size="13" aria-hidden="true" />
              <span>{{ swipeHint.label }}</span>
              <ChevronRight v-if="swipeHint.side === 'right' && !swipeHint.edge" :size="13" aria-hidden="true" />
            </div>
          </template>
        </DetailChartPane>
      </div>

      <nav v-if="neighbors.total > 1" class="drawer-nav-bar" aria-label="切换上一个或下一个标的">
        <button
          type="button"
          class="drawer-nav-btn is-prev"
          :disabled="!neighbors.prev"
          :aria-label="neighbors.prev ? `上一个：${neighbors.prev.name}` : '已是第一只'"
          @click="goPrev"
        >
          <ChevronLeft :size="15" aria-hidden="true" />
          <span class="nav-stock-name">{{ neighbors.prev ? neighbors.prev.name : '已是首只' }}</span>
        </button>

        <span class="drawer-nav-pos tabular-nums">{{ neighbors.index + 1 }} / {{ neighbors.total }}</span>

        <button
          type="button"
          class="drawer-nav-btn is-next"
          :disabled="!neighbors.next"
          :aria-label="neighbors.next ? `下一个：${neighbors.next.name}` : '已是最后一只'"
          @click="goNext"
        >
          <span class="nav-stock-name">{{ neighbors.next ? neighbors.next.name : '已是末只' }}</span>
          <ChevronRight :size="15" aria-hidden="true" />
        </button>
      </nav>
    </div>
  </MobileSheet>

  <HistoricalMinuteDialog
    v-if="item"
    :visible="historicalSelection !== null"
    :code="item.code"
    :market="item.market"
    :name="item.name"
    :selection="historicalSelection"
    :trade-context="historicalTradeContext"
    @close="historicalSelection = null; historicalTradeContext = null"
  />

  <MobilePositionSheet
    :open="Boolean(posTarget)"
    :target="posTarget"
    @close="posTarget = null"
    @saved="handlePositionSaved"
  />
</template>

<style scoped>
.drawer-touch-host {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.drawer-swipe-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
  will-change: transform;
}
.drawer-swipe-body.switch-from-right { animation: slide-from-right 180ms ease-out; }
.drawer-swipe-body.switch-from-left { animation: slide-from-left 180ms ease-out; }
@keyframes slide-from-right {
  from { opacity: 0.72; transform: translate3d(24px, 0, 0); }
  to { opacity: 1; transform: translate3d(0, 0, 0); }
}
@keyframes slide-from-left {
  from { opacity: 0.72; transform: translate3d(-24px, 0, 0); }
  to { opacity: 1; transform: translate3d(0, 0, 0); }
}
.drawer-header { display: flex; flex-direction: column; gap: 4px; padding: 0 2px; flex-shrink: 0; }
.drawer-header-top { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.drawer-name-row { display: flex; align-items: center; gap: 6px; min-width: 0; flex: 1; }
.drawer-badge { font-size: 9.5px; font-weight: 600; padding: 2px 4px; border-radius: 3px; background: var(--color-surface-2); color: var(--color-text-secondary); border: 1px solid var(--color-border-0); flex-shrink: 0; }
.drawer-badge.is-index { background: var(--color-accent-dim); color: var(--color-accent); border-color: transparent; }
.drawer-name { margin: 0; font-size: 16px; font-weight: 700; color: var(--color-text-primary); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.drawer-code { font-size: 11.5px; color: var(--color-text-tertiary); font-family: var(--font-mono); flex-shrink: 0; }
.drawer-quote-row { display: flex; align-items: baseline; flex-wrap: nowrap; gap: 6px; width: 100%; overflow-x: auto; scrollbar-width: none; }
.drawer-price, .drawer-change, .compare-badge { white-space: nowrap; flex-shrink: 0; }
.drawer-price { font-size: 18px; font-weight: 700; font-family: var(--font-mono); }
.drawer-change { font-size: 12px; font-weight: 600; font-family: var(--font-mono); }
.compare-badge { font-size: 11px; font-family: var(--font-mono); color: var(--color-text-secondary); padding: 1px 6px; border-radius: var(--radius-sm); background: var(--color-surface-2); }
.compare-badge.up { color: var(--color-up); background: var(--color-up-bg); }
.compare-badge.down { color: var(--color-down); background: var(--color-down-bg); }
.drawer-header-actions { flex: 0 0 auto; display: inline-flex; align-items: center; gap: 6px; }
.drawer-close {
  flex: 0 0 auto;
  width: 30px;
  height: 30px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}
.swipe-hint-pill {
  position: absolute;
  top: 50%;
  transform: translateY(-50%);
  z-index: 6;
  pointer-events: none;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  max-width: 72%;
  padding: 6px 11px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-1);
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  box-shadow: var(--shadow-md);
  opacity: 0.92;
}
.swipe-hint-pill.side-left { left: 10px; }
.swipe-hint-pill.side-right { right: 10px; }
.swipe-hint-pill.is-ready { background: var(--color-accent); border-color: var(--color-accent); color: #ffffff; opacity: 1; }
.swipe-hint-pill.is-edge { color: var(--color-text-tertiary); }
.drawer-nav-bar { flex-shrink: 0; display: grid; grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr); align-items: center; gap: 8px; padding-top: 2px; }
.drawer-nav-btn {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 32px;
  padding: 0 8px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 12px;
  font-weight: 500;
  min-width: 0;
  cursor: pointer;
}
.drawer-nav-btn.is-prev { justify-content: flex-start; }
.drawer-nav-btn.is-next { justify-content: flex-end; }
.drawer-nav-btn:active:not(:disabled) { background: var(--color-surface-3, var(--color-border-0)); }
.drawer-nav-btn:disabled { opacity: 0.36; cursor: not-allowed; }
.nav-stock-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.drawer-nav-pos { font-size: 11px; font-family: var(--font-mono); color: var(--color-text-tertiary); white-space: nowrap; padding: 0 4px; }
.minute-error { font-size: 11px; color: var(--color-error); padding: 0 2px; flex-shrink: 0; }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
</style>
