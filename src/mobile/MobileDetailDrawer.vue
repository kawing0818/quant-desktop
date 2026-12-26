<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { ChevronLeft, ChevronRight, Minus, Plus, X } from '@lucide/vue';
import type {
  DailyBarItem,
  MainOverlayType,
  PeriodType,
  StockPosition,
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
  calcPositionPnlPct,
  formatV14StockBadge,
  pctToneClass,
  positionToUpsertPayload,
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
import TabOverflowSwitcher, { type SwitcherOption } from '@/components/detail/TabOverflowSwitcher.vue';
import MainOverlaySwitcher from '@/components/detail/MainOverlaySwitcher.vue';
import SubIndicatorSwitcher from '@/components/detail/SubIndicatorSwitcher.vue';
import ChartLayersMenu from '@/components/detail/ChartLayersMenu.vue';
import { useTickerHistory } from '@/composables/useTickerHistory';
import PositionPillButton from '@/components/detail/PositionPillButton.vue';
import HistoricalMinuteDialog from '@/components/detail/HistoricalMinuteDialog.vue';
import { mobileApi } from './api';
import MobileSheet from './MobileSheet.vue';
import MobilePositionSheet, { type MobilePositionTarget } from './MobilePositionSheet.vue';
import {
  resolveSwipeNeighbors,
  type SwipeDirection,
} from './detailSwipe';
import { useHorizontalSwipe } from '@/composables/useHorizontalSwipe';
import type { MobileTickerItem } from './types';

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

type DrawerTab = PeriodType | 'board';

const MOBILE_COST_LINE_KEY = 'qd_mobile_show_cost_line';
const PRIMARY_PERIOD_TABS: readonly SwitcherOption[] = [
  { key: 'minute', label: '分时' },
  { key: 'daily', label: '日K' },
  { key: 'weekly', label: '周K' },
  { key: '60min', label: '60分' },
];
const MORE_PERIOD_OPTIONS: readonly SwitcherOption[] = [
  { key: '15min', label: '15分' },
  { key: 'monthly', label: '月K' },
  { key: '30min', label: '30分' },
  { key: '5min', label: '5分' },
  { key: '1min', label: '1分' },
];
const VALID_PERIODS: ReadonlySet<string> = new Set([
  'minute', 'daily', 'weekly', 'monthly', '1min', '5min', '15min', '30min', '60min',
]);

function loadShowCostLine(): boolean {
  try {
    return localStorage.getItem(MOBILE_COST_LINE_KEY) !== '0';
  } catch {
    return true;
  }
}

const activeTab = ref<DrawerTab>('minute');
const activePeriod = ref<PeriodType>('minute');
const activeMainOverlay = ref<MainOverlayType>('MA');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const showCostLine = ref<boolean>(loadShowCostLine());
const chartPaneRef = ref<InstanceType<typeof DetailChartPane> | null>(null);
const layersMenuRef = ref<InstanceType<typeof ChartLayersMenu> | null>(null);
const hoveredDailyBar = ref<DailyBarItem | null>(null);
const {
  markers: showStrategyMarkers, dailyCount,
  onSymbolChange, setHistoryMarkers,
  historicalSelection, openMinute, closeMinute,
} = useTickerHistory(activePeriod, { scope: 'mobile' });

function setShowCostLine(val: boolean) {
  showCostLine.value = val;
  try {
    localStorage.setItem(MOBILE_COST_LINE_KEY, val ? '1' : '0');
  } catch {
    // Ignore storage errors
  }
}

const boardStock = computed(() => stockForBoards(props.item));
provideBoardAxis(() => boardStock.value);

const isKlineTab = computed(
  () => activeTab.value !== 'minute' && activeTab.value !== 'board',
);

const periodSwitcherValue = computed(() =>
  activeTab.value === 'board' ? '' : activeTab.value,
);

function toDrawerPeriod(period?: PeriodType): PeriodType {
  if (period && VALID_PERIODS.has(period)) {
    return period;
  }
  return 'minute';
}

function selectDrawerTab(tab: DrawerTab) {
  activeTab.value = tab;
  hoveredDailyBar.value = null;
  if (tab !== 'board') {
    activePeriod.value = tab;
  } else {
    layersMenuRef.value?.close();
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
  if (activeTab.value !== 'board' && VALID_PERIODS.has(period)) {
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

// ── 持仓成本与 V14 标签状态 ──
const strategyPositionOverride = ref<StockPosition | null | undefined>(undefined);

const canPosition = computed(() =>
  Boolean(props.item && props.item.kind === 'stock' && supportsPosition(props.item.code, props.item.market)),
);

const v14Badge = computed(() =>
  props.item && props.item.kind === 'stock'
    ? formatV14StockBadge(props.item.v14_tranche, props.item.v14_alerts)
    : null,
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

function openPositionSheet() {
  if (!props.item || !canPosition.value) return;
  posTarget.value = {
    code: props.item.code,
    market: props.item.market,
    name: props.item.name,
    price: props.item.price,
    position: effectivePosition.value,
  };
}

function handlePositionSaved(ev: {
  code: string;
  market: string;
  position: StockPosition | null;
}) {
  strategyPositionOverride.value = ev.position;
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
    await mobileApi.deletePosition(item.code, item.market);
    strategyPositionOverride.value = null;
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
    const res = await mobileApi.upsertPosition(
      positionToUpsertPayload(p, { code: pending.code, market: pending.market }),
    );
    const restoredPos = res.position ?? p;
    if (props.item && props.item.code === pending.code && props.item.market === pending.market) {
      strategyPositionOverride.value = restoredPos;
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

const switchAnim = ref<'from-left' | 'from-right' | ''>('');
let switchAnimTimer: ReturnType<typeof setTimeout> | null = null;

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

const {
  offsetX: swipeOffsetX,
  dragging: swipeDragging,
  direction: swipeDirection,
  ready: swipeReady,
  style: swipeBodyStyle,
  onPointerDown,
  onClickCapture: onHostClickCapture,
  reset: resetSwipeVisual,
} = useHorizontalSwipe({
  scale: 0.45,
  bounds: () => ({
    hasPrev: Boolean(neighbors.value.prev),
    hasNext: Boolean(neighbors.value.next),
  }),
  canStart: (e) =>
    Boolean(props.item) &&
    historicalSelection.value === null &&
    neighbors.value.total > 1 &&
    !shouldIgnoreSwipeTarget(e.target),
  onCommit: (dir) => (dir === 'prev' ? goPrev() : goNext()),
});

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
      resetSwipeVisual();
    }
    if (!next) {
      dismissUndoToast();
      layersMenuRef.value?.close();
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
  if (props.item.kind === 'index') return '指数';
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
</script>

<template>
  <MobileSheet
    :open="Boolean(item)"
    :label="item?.name ?? '标的详情'"
    :z-index="300"
    height="92%"
    max-height="92%"
    padding="6px 12px max(10px, calc(env(safe-area-inset-bottom, 0px) - 12px))"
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
                :show-cost-prefix="false"
                :cost-price="effectivePosition?.cost_price"
                :pnl-pct="positionPnlPct"
                :precision="precision"
                :title="effectivePosition ? '点击编辑持仓成本' : '设置持仓成本（分时与K线将显示成本线）'"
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

        <div v-if="v14Badge" class="drawer-v14-strip">
          <span class="drawer-v14-pill" :class="`tone-${v14Badge.tone}`">{{ v14Badge.text }}</span>
          <span class="drawer-v14-desc">{{ v14Badge.title }}</span>
        </div>

        <div class="drawer-tab-row">
          <div data-swipe-ignore class="drawer-tab-left">
            <TabOverflowSwitcher
              :model-value="periodSwitcherValue"
              :tabs="PRIMARY_PERIOD_TABS"
              :more-options="MORE_PERIOD_OPTIONS"
              compact
              label="图表周期"
              @update:model-value="selectDrawerTab($event as PeriodType)"
            />
            <button
              v-if="boardStock"
              type="button"
              role="tab"
              class="drawer-board-tab"
              :class="{ active: activeTab === 'board' }"
              :aria-selected="activeTab === 'board'"
              @click="selectDrawerTab('board')"
            >
              板块
            </button>
          </div>
          <ChartLayersMenu
            v-if="activeTab !== 'board'"
            ref="layersMenuRef"
            :can-overlay-market="canOverlayMarket"
            :can-position="canPosition"
            :show-cost-line="showCostLine"
            compact
            sync-note="默认同步桌面端，本机切换即时生效"
            @update:show-cost-line="setShowCostLine"
          />
        </div>

        <div v-if="isKlineTab" data-swipe-ignore class="drawer-kline-bar">
          <div class="drawer-kline-indicators">
            <MainOverlaySwitcher v-model="activeMainOverlay" compact />
            <SubIndicatorSwitcher v-model="activeSubIndicator" compact />
          </div>
          <div class="drawer-tab-tools">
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
            :position-cost="showCostLine ? (effectivePosition?.cost_price ?? null) : null"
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
                class="qd-swipe-pill"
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
.drawer-header { display: flex; flex-direction: column; gap: 5px; padding: 0 2px; flex-shrink: 0; }
.drawer-header-top { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.drawer-name-row { display: flex; align-items: center; gap: 6px; min-width: 0; flex: 1; }
.drawer-badge { font-size: 11px; font-weight: 600; padding: 2px 5px; border-radius: 4px; background: var(--color-surface-2); color: var(--color-text-secondary); border: 1px solid var(--color-border-0); flex-shrink: 0; }
.drawer-badge.is-index { background: var(--color-accent-dim); color: var(--color-accent); border-color: transparent; }
.drawer-name { margin: 0; font-size: 18px; font-weight: 700; color: var(--color-text-primary); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.drawer-code { font-size: 13px; color: var(--color-text-tertiary); font-family: var(--font-mono); flex-shrink: 0; }
.drawer-quote-row { display: flex; align-items: baseline; justify-content: space-between; flex-wrap: nowrap; gap: 8px; width: 100%; overflow-x: auto; scrollbar-width: none; }
.drawer-quote-main { display: inline-flex; align-items: baseline; gap: 8px; min-width: 0; flex-shrink: 0; }
.drawer-price, .drawer-change, .compare-badge, .drawer-index-hint { white-space: nowrap; flex-shrink: 0; }
.drawer-price { font-size: 25px; font-weight: 700; font-family: var(--font-mono); line-height: 1.15; }
.drawer-change { font-size: 14px; font-weight: 600; font-family: var(--font-mono); }
.drawer-index-hint { font-size: 12.5px; color: var(--color-text-tertiary); }
.compare-badge { font-size: 13px; font-weight: 600; font-family: var(--font-mono); color: var(--color-text-secondary); padding: 0; background: transparent; }
.compare-badge.up { color: var(--color-up); background: transparent; }
.compare-badge.down { color: var(--color-down); background: transparent; }
.drawer-header-actions { flex: 0 0 auto; display: inline-flex; align-items: center; gap: 6px; }
.drawer-close {
  flex: 0 0 auto;
  width: 34px;
  height: 34px;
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
  padding: 6px 11px;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-1);
  color: var(--color-text-secondary);
  font-size: 13px;
}
.drawer-undo-btn {
  border: none;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  border-radius: var(--radius-sm);
  padding: 3px 10px;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
}
.drawer-undo-btn:disabled {
  opacity: 0.5;
}
.drawer-v14-strip {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 10px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  font-size: 13px;
  color: var(--color-text-secondary);
}
.drawer-v14-pill {
  flex-shrink: 0;
  padding: 2px 7px;
  border-radius: 5px;
  font-weight: 700;
  font-size: 12px;
}
.drawer-v14-pill.tone-risk { background: var(--color-error-bg); color: var(--color-error); }
.drawer-v14-pill.tone-near { background: var(--color-accent-dim); color: var(--color-accent); }
.drawer-v14-desc { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--color-text-primary); }
.drawer-tab-row {
  min-height: 32px;
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}
.drawer-tab-left {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 1 1 0;
  min-width: 0;
  overflow-x: auto;
  scrollbar-width: none;
}
.drawer-tab-left::-webkit-scrollbar {
  display: none;
}
.drawer-tab-left :deep(.tab-switcher.compact) {
  --sw-pad: 4px 9px;
  --sw-fs: 12.5px;
}
.drawer-board-tab {
  height: 28px;
  padding: 0 10px;
  border-radius: 7px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
  font-size: 12.5px;
  font-weight: var(--font-weight-medium);
  white-space: nowrap;
  flex-shrink: 0;
  cursor: pointer;
}
.drawer-board-tab.active {
  background: var(--color-surface-1);
  border-color: color-mix(in srgb, var(--color-accent) 40%, transparent);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
  box-shadow: var(--shadow-sm);
}
.drawer-kline-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  flex-shrink: 0;
  overflow-x: auto;
  scrollbar-width: none;
}
.drawer-kline-bar::-webkit-scrollbar {
  display: none;
}
.drawer-kline-indicators {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  flex-shrink: 0;
}
.drawer-tab-tools {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  flex-shrink: 0;
}
.drawer-zoom-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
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
  height: 28px;
  padding: 0 10px;
  border-radius: 6px;
  border: none;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 12px;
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
.drawer-nav-bar { flex-shrink: 0; display: grid; grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr); align-items: center; gap: 8px; padding-top: 2px; }
.drawer-nav-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 36px;
  padding: 0 10px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 13.5px;
  font-weight: 500;
  min-width: 0;
  cursor: pointer;
}
.drawer-nav-btn.is-prev { justify-content: flex-start; }
.drawer-nav-btn.is-next { justify-content: flex-end; }
.drawer-nav-btn:active:not(:disabled) { background: var(--color-surface-3, var(--color-border-0)); }
.drawer-nav-btn:disabled { opacity: 0.36; cursor: not-allowed; }
.nav-stock-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.drawer-nav-pos { font-size: 12.5px; font-family: var(--font-mono); color: var(--color-text-tertiary); white-space: nowrap; padding: 0 4px; }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
</style>
