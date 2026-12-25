<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { ChevronLeft, ChevronRight, Minus, Plus, X } from '@lucide/vue';
import type {
  DailyBarItem,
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
  isStrategyEligible,
  pctToneClass,
  supportsPosition,
} from '@/utils/strategyFormat';
import { formatVolumeCompareBadge } from '@/utils/volumeCompare';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import BoardOverview from '@/components/market/BoardOverview.vue';
import { mobileBoards } from './api';
import { provideBoardAxis } from '@/composables/boardAxis';
import { stockForBoards } from '@/utils/boardTrends';
import DetailChartPane from '@/components/detail/DetailChartPane.vue';
import { useTickerHistory } from '@/composables/useTickerHistory';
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

type DrawerTab = 'minute' | 'daily' | 'weekly' | '60min' | 'board';

const activeTab = ref<DrawerTab>('minute');
const activePeriod = ref<PeriodType>('minute');
const activeMainOverlay = ref<MainOverlayType>('MA');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const chartPaneRef = ref<InstanceType<typeof DetailChartPane> | null>(null);
const hoveredDailyBar = ref<DailyBarItem | null>(null);
const {
  markers: showStrategyMarkers, dailyCount,
  onSymbolChange, setHistoryMarkers,
  historicalSelection, openMinute, closeMinute,
} = useTickerHistory(activePeriod, { scope: 'mobile' });

const boardStock = computed(() => stockForBoards(props.item));
provideBoardAxis(() => boardStock.value);

const drawerTabs = computed<Array<{ key: DrawerTab; label: string }>>(() =>
  boardStock.value
    ? [
        { key: 'minute', label: '分时' },
        { key: 'daily', label: '日K' },
        { key: 'weekly', label: '周K' },
        { key: '60min', label: '60m' },
        { key: 'board', label: '板块' },
      ]
    : [
        { key: 'minute', label: '分时' },
        { key: 'daily', label: '日K' },
        { key: 'weekly', label: '周K' },
      ],
);

const isKlineTab = computed(
  () => activeTab.value === 'daily' || activeTab.value === 'weekly' || activeTab.value === '60min',
);

function toDrawerPeriod(period?: PeriodType): 'minute' | 'daily' | 'weekly' | '60min' {
  if (period === 'minute' || period === 'daily' || period === 'weekly' || period === '60min') {
    return period;
  }
  return 'minute';
}

function selectDrawerTab(tab: DrawerTab) {
  activeTab.value = tab;
  hoveredDailyBar.value = null;
  if (tab !== 'board') {
    activePeriod.value = tab;
  }
}

function zoomKline(scale: number) {
  chartPaneRef.value?.zoomBy(scale);
}

watch(boardStock, (stock) => {
  if (!stock && activeTab.value === 'board') {
    activeTab.value = 'minute';
    activePeriod.value = 'minute';
  }
});

watch(activePeriod, (period) => {
  if (
    activeTab.value !== 'board' &&
    (period === 'minute' || period === 'daily' || period === 'weekly' || period === '60min')
  ) {
    activeTab.value = period;
  }
});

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
  isMinute: computed(() => activeTab.value === 'minute'),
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

// ── Quick-Clear Position + 4s Inline Undo Toast ──
interface ClearedPosUndo {
  code: string;
  market: string;
  name: string;
  prevPos: StockPosition;
}
const clearedUndo = ref<ClearedPosUndo | null>(null);
const positionMutating = ref(false);
let undoTimer: ReturnType<typeof setTimeout> | null = null;

function dismissUndoToast() {
  if (undoTimer !== null) {
    clearTimeout(undoTimer);
    undoTimer = null;
  }
  clearedUndo.value = null;
}

async function handleQuickClearPosition() {
  const item = props.item;
  const prevPos = effectivePosition.value;
  if (!item || !prevPos || positionMutating.value) return;
  positionMutating.value = true;
  try {
    const res = await mobileApi.deletePosition(item.code, item.market);
    const cacheKey = `${item.market}:${item.code}`;
    strategyPositionOverride.value = null;
    if (res.signal) strategySignalOverride.value = res.signal;
    const cached = strategyDetailCache.get(cacheKey);
    if (cached) {
      strategyDetailCache.set(cacheKey, {
        ...cached,
        position: null,
        signal: res.signal ?? cached.signal,
      });
    }
    emit('positionUpdated');
    dismissUndoToast();
    clearedUndo.value = {
      code: item.code,
      market: item.market,
      name: item.name,
      prevPos: { ...prevPos },
    };
    undoTimer = setTimeout(() => {
      undoTimer = null;
      clearedUndo.value = null;
    }, 4000);
  } catch {
    // Keep existing state on error
  } finally {
    positionMutating.value = false;
  }
}

async function handleUndoClearPosition() {
  const pending = clearedUndo.value;
  if (!pending || positionMutating.value) return;
  positionMutating.value = true;
  dismissUndoToast();
  try {
    const p = pending.prevPos;
    const res = await mobileApi.upsertPosition({
      code: pending.code,
      market: pending.market,
      costPrice: p.cost_price,
      quantity: p.quantity ?? null,
      stopLossPct: p.stop_loss_pct ?? null,
      takeProfitPct: p.take_profit_pct ?? null,
      stopLossPrice: p.stop_loss_price ?? null,
      entryDate: p.entry_date ?? null,
      autoStopPrice: p.auto_stop_price ?? null,
      partialTpDone: p.partial_tp_done ?? false,
    });
    const cacheKey = `${pending.market}:${pending.code}`;
    const restoredPos = res.position ?? p;
    if (props.item && props.item.code === pending.code && props.item.market === pending.market) {
      strategyPositionOverride.value = restoredPos;
      if (res.signal) strategySignalOverride.value = res.signal;
    }
    const cached = strategyDetailCache.get(cacheKey);
    if (cached) {
      strategyDetailCache.set(cacheKey, {
        ...cached,
        position: restoredPos,
        signal: res.signal ?? cached.signal,
      });
    }
    emit('positionUpdated');
  } catch {
    // Ignore undo error
  } finally {
    positionMutating.value = false;
  }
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
let swipePointerId: number | null = null;
let swipeSuppressClickUntil = 0;
let swipeListenersAttached = false;

function detachSwipeListeners() {
  if (!swipeListenersAttached || typeof window === 'undefined') return;
  window.removeEventListener('pointermove', onWindowPointerMove);
  window.removeEventListener('pointerup', onWindowPointerEnd);
  window.removeEventListener('pointercancel', onWindowPointerCancel);
  window.removeEventListener('touchmove', onWindowTouchMove);
  swipeListenersAttached = false;
}

function resetSwipeVisual() {
  detachSwipeListeners();
  swipePointerId = null;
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
  if (target.closest('.boards')) return true;
  if (target.closest('[data-chart-pan]')) return true;
  if (target.closest('input, select, textarea')) return true;
  const scrollStrip = target.closest('[data-swipe-ignore]');
  if (scrollStrip && scrollStrip.scrollWidth > scrollStrip.clientWidth + 1) return true;
  return false;
}

function onPointerDown(e: PointerEvent) {
  resetSwipeVisual();
  if (e.pointerType === 'mouse' && e.button !== 0) {
    swipeTracker.cancel();
    return;
  }
  if (!props.item || historicalSelection.value !== null || neighbors.value.total <= 1 || shouldIgnoreSwipeTarget(e.target)) {
    swipeTracker.cancel();
    return;
  }
  swipePointerId = e.pointerId;
  swipeTracker.start(e.clientX, e.clientY, Date.now());
  if (!swipeListenersAttached && typeof window !== 'undefined') {
    window.addEventListener('pointermove', onWindowPointerMove);
    window.addEventListener('pointerup', onWindowPointerEnd);
    window.addEventListener('pointercancel', onWindowPointerCancel);
    window.addEventListener('touchmove', onWindowTouchMove, { passive: false });
    swipeListenersAttached = true;
  }
}

function onWindowTouchMove(e: TouchEvent) {
  if (swipeDragging.value && e.cancelable) {
    e.preventDefault();
  }
}

function onWindowPointerMove(e: PointerEvent) {
  if (swipePointerId !== e.pointerId) return;
  const res = swipeTracker.move(e.clientX, e.clientY, Date.now(), {
    hasPrev: Boolean(neighbors.value.prev),
    hasNext: Boolean(neighbors.value.next),
  });
  if (res.locked) {
    swipeDragging.value = true;
    swipeOffsetX.value = res.offsetX;
    swipeDirection.value = res.direction;
    swipeReady.value = res.ready;
  }
}

function onWindowPointerEnd(e: PointerEvent) {
  if (swipePointerId !== e.pointerId) return;
  const wasDragging = swipeDragging.value;
  const dir = swipeTracker.end(e.clientX, e.clientY, Date.now(), {
    hasPrev: Boolean(neighbors.value.prev),
    hasNext: Boolean(neighbors.value.next),
  });
  resetSwipeVisual();
  if (wasDragging) {
    swipeSuppressClickUntil = Date.now() + 180;
  }
  if (dir === 'prev') goPrev();
  else if (dir === 'next') goNext();
}

function onWindowPointerCancel(e: PointerEvent) {
  if (swipePointerId !== e.pointerId) return;
  swipeTracker.cancel();
  resetSwipeVisual();
}

function onHostClickCapture(e: MouseEvent) {
  if (Date.now() < swipeSuppressClickUntil) {
    e.preventDefault();
    e.stopPropagation();
    swipeSuppressClickUntil = 0;
  }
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
  resetSwipeVisual();
  strategyAbort?.abort();
  dismissUndoToast();
  if (switchAnimTimer !== null) {
    clearTimeout(switchAnimTimer);
    switchAnimTimer = null;
  }
});

watch(
  () => props.item?.key,
  (next, prev) => {
    if (next !== prev) {
      onSymbolChange();
      hoveredDailyBar.value = null;
      strategyPositionOverride.value = undefined;
      swipeTracker.cancel();
      resetSwipeVisual();
    }
    if (!next) {
      strategyAbort?.abort();
      dismissUndoToast();
      activeTab.value = 'minute';
      activePeriod.value = 'minute';
      hoveredDailyBar.value = null;
    } else {
      if (!prev && props.initialPeriod) {
        const mapped = toDrawerPeriod(props.initialPeriod);
        activeTab.value = mapped;
        activePeriod.value = mapped;
      } else if (!boardStock.value && activeTab.value === 'board') {
        activeTab.value = 'minute';
        activePeriod.value = 'minute';
      }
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
const bestStrategyTrades = computed(() => selectBestStrategyTrades(strategyProfile.value));
</script>

<template>
  <MobileSheet
    :open="Boolean(item)"
    :label="item?.name ?? '标的详情'"
    :z-index="300"
    height="92%"
    max-height="92%"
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
      @pointerdown="onPointerDown"
      @click.capture="onHostClickCapture"
      @dragstart.prevent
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
                clearable
                pnl-only
                :cost-price="effectivePosition?.cost_price"
                :pnl-pct="positionPnlPct"
                :precision="precision"
                :title="effectivePosition ? '编辑持仓成本' : '设置持仓成本'"
                @click="openPositionSheet"
                @clear="handleQuickClearPosition"
              />
              <button type="button" class="drawer-close" aria-label="关闭详情" @click="emit('close')">
                <X :size="18" />
              </button>
            </div>
          </div>
          <div data-swipe-ignore class="drawer-quote-row tabular-nums">
            <div class="drawer-quote-main">
              <span class="drawer-price" :class="pctClass">{{ priceText }}</span>
              <span class="drawer-change" :class="pctClass">{{ changeText }}</span>
            </div>
            <span
              v-if="compareBadge"
              class="compare-badge"
              :class="compareBadge.direction"
            >
              {{ compareBadge.compactText }}
            </span>
            <span v-else-if="item.kind === 'index'" class="drawer-index-hint">全天走势</span>
          </div>
        </header>

        <div v-if="clearedUndo" class="drawer-undo-toast" role="status" aria-live="polite">
          <span>已清除持仓</span>
          <button
            type="button"
            class="drawer-undo-btn"
            :disabled="positionMutating"
            @click="handleUndoClearPosition"
          >
            撤销
          </button>
        </div>

        <div v-if="isEligibleStock && effectiveSignal" class="drawer-signal-slot">
          <DetailSignalStrip
            single-line
            :signal="effectiveSignal"
            :precision="precision"
          />
        </div>

        <div class="drawer-tab-row">
          <div class="drawer-tab-seg" role="tablist" aria-label="图表周期">
            <button
              v-for="t in drawerTabs"
              :key="t.key"
              type="button"
              role="tab"
              class="drawer-tab-btn"
              :class="{ active: activeTab === t.key }"
              :aria-selected="activeTab === t.key"
              @click="selectDrawerTab(t.key)"
            >
              {{ t.label }}
            </button>
          </div>
          <div v-if="isKlineTab" class="drawer-tab-tools">
            <button
              type="button"
              class="drawer-zoom-btn"
              aria-label="缩小K线"
              title="缩小K线"
              @click="zoomKline(0.8)"
            >
              <Minus :size="12" aria-hidden="true" />
            </button>
            <button
              type="button"
              class="drawer-zoom-btn"
              aria-label="放大K线"
              title="放大K线"
              @click="zoomKline(1.25)"
            >
              <Plus :size="12" aria-hidden="true" />
            </button>
            <button
              v-if="activeTab === 'daily'"
              type="button"
              class="drawer-hist-btn tabular-nums"
              title="查看历史分时图"
              @click="chartPaneRef?.selectDailyBar(hoveredDailyBar?.date)"
            >
              <span>{{ hoveredDailyBar ? `查 ${hoveredDailyBar.date.slice(5)} 分时` : '查分时' }}</span>
            </button>
          </div>
        </div>

        <div class="drawer-chart-stage">
          <BoardOverview
            v-if="activeTab === 'board' && boardStock"
            mobile
            trend-only
            full-height
            :stock="boardStock"
            :source="mobileBoards"
          />
          <DetailChartPane
            v-else
            ref="chartPaneRef"
            hide-toolbar
            :pane-subtitle="activeTab === 'minute' ? '当日分时 · 均价线' : undefined"
            v-model:period="activePeriod"
            v-model:sub-indicator="activeSubIndicator"
            v-model:main-overlay="activeMainOverlay"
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
            hide-in-range-cost
            swipe-safe
            framed
            @hover-day="hoveredDailyBar = $event"
            @select-day="openMinute"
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

        <span class="drawer-nav-pos tabular-nums">{{ neighbors.index + 1 }}/{{ neighbors.total }} · 滑切</span>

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
    @close="closeMinute"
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
  touch-action: pan-y;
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
.drawer-quote-row { display: flex; align-items: baseline; justify-content: space-between; flex-wrap: nowrap; gap: 8px; width: 100%; overflow-x: auto; scrollbar-width: none; }
.drawer-quote-main { display: inline-flex; align-items: baseline; gap: 6px; min-width: 0; flex-shrink: 0; }
.drawer-price, .drawer-change, .compare-badge, .drawer-index-hint { white-space: nowrap; flex-shrink: 0; }
.drawer-price { font-size: 22px; font-weight: 700; font-family: var(--font-mono); line-height: 1.15; }
.drawer-change { font-size: 12px; font-weight: 600; font-family: var(--font-mono); }
.drawer-index-hint { font-size: 11px; color: var(--color-text-tertiary); }
.compare-badge { font-size: 11.5px; font-weight: 600; font-family: var(--font-mono); color: var(--color-text-secondary); padding: 0; background: transparent; }
.compare-badge.up { color: var(--color-up); background: transparent; }
.compare-badge.down { color: var(--color-down); background: transparent; }
.drawer-header-actions { flex: 0 0 auto; display: inline-flex; align-items: center; gap: 6px; }
.drawer-close {
  flex: 0 0 auto;
  width: 28px;
  height: 28px;
  border-radius: var(--radius-sm);
  border: none;
  background: transparent;
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}
.drawer-close:active {
  background: var(--color-surface-2);
}
.drawer-undo-toast {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 5px 10px;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-1);
  color: var(--color-text-secondary);
  font-size: 12px;
}
.drawer-undo-btn {
  border: none;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  border-radius: var(--radius-sm);
  padding: 2px 9px;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.drawer-undo-btn:disabled {
  opacity: 0.5;
}
.drawer-signal-slot {
  flex-shrink: 0;
  min-height: 26px;
  padding: 2px 8px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  display: flex;
  flex-direction: column;
  justify-content: center;
}
.drawer-tab-row {
  height: 28px;
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}
.drawer-tab-seg {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  border-radius: 7px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  min-width: 0;
}
.drawer-tab-btn {
  border: none;
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11.5px;
  font-weight: 500;
  padding: 3px 8px;
  border-radius: 5px;
  line-height: 1.25;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--transition-fast), color var(--transition-fast);
}
.drawer-tab-btn.active {
  background: var(--color-surface-1);
  color: var(--color-accent);
  box-shadow: var(--shadow-sm);
  font-weight: 600;
}
.drawer-tab-tools {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
}
.drawer-zoom-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border-radius: 6px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  cursor: pointer;
}
.drawer-zoom-btn:active {
  background: var(--color-surface-3, var(--color-border-0));
  color: var(--color-text-primary);
}
.drawer-hist-btn {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 24px;
  padding: 0 8px;
  border-radius: 6px;
  border: none;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 10.5px;
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
}
.drawer-chart-stage {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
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
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
</style>
