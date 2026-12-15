<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { ChevronLeft, ChevronRight, History, Wallet, X } from '@lucide/vue';
import type {
  DailyBarItem,
  DailyBarSelection,
  LiveSignal,
  MainOverlayType,
  PeriodType,
  StockPosition,
  StockStrategyProfile,
  StrategyTradeRecord,
  SubIndicatorType,
} from '@/types';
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
  calcPositionPnlPct,
  formatDetailSignalStrip,
  formatSignedPct,
  isEligibleAShare,
  supportsPosition,
} from '@/utils/strategyFormat';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import MinuteChart, { type MinuteRefState } from '@/components/detail/MinuteChart.vue';
import MinuteRefChips from '@/components/detail/MinuteRefChips.vue';
import KLineChart from '@/components/detail/KLineChart.vue';
import HistoricalMinuteDialog from '@/components/detail/HistoricalMinuteDialog.vue';
import MainOverlaySwitcher from '@/components/detail/MainOverlaySwitcher.vue';
import MinuteMaToggle from '@/components/detail/MinuteMaToggle.vue';
import CompareAvg5Toggle from '@/components/detail/CompareAvg5Toggle.vue';
import { mobileApi } from './api';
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

const PERIOD_TABS: { key: PeriodType; label: string }[] = [
  { key: 'minute', label: '分时' },
  { key: 'daily', label: '日K' },
  { key: 'weekly', label: '周K' },
  { key: 'monthly', label: '月K' },
  { key: '5min', label: '5分' },
  { key: '15min', label: '15分' },
  { key: '30min', label: '30分' },
  { key: '60min', label: '60分' },
  { key: '1min', label: '1分' },
];

const SUB_INDICATORS: { key: SubIndicatorType; label: string }[] = [
  { key: 'VOL', label: '量' },
  { key: 'MACD', label: 'MACD' },
  { key: 'KDJ', label: 'KDJ' },
  { key: 'RSI', label: 'RSI' },
];

const activePeriod = ref<PeriodType>('minute');
const activeMainOverlay = ref<MainOverlayType>('MA');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const hoveredDailyBar = ref<DailyBarItem | null>(null);
const historicalSelection = ref<DailyBarSelection | null>(null);
const klineChartRef = ref<InstanceType<typeof KLineChart> | null>(null);
const minuteChartRef = ref<InstanceType<typeof MinuteChart> | null>(null);
const minuteRefState = ref<MinuteRefState>({ nearbyMaItems: [], costDisplay: null });
const showStrategyMarkers = ref(true);
const signalExpanded = ref(false);
const posTarget = ref<MobilePositionTarget | null>(null);

// ── A 股波段策略详情拉取与轻缓存 ──
const strategyDetailCache = new Map<string, MobileStockStrategyDetail>();
const strategyProfile = ref<StockStrategyProfile | null>(null);
const strategySignalOverride = ref<LiveSignal | null>(null);
const strategyPositionOverride = ref<StockPosition | null | undefined>(undefined);
let strategyAbort: AbortController | null = null;

const isEligibleStock = computed(() =>
  Boolean(
    props.item &&
      props.item.kind === 'stock' &&
      isEligibleAShare(props.item.code, props.item.market),
  ),
);

const canPosition = computed(() =>
  Boolean(
    props.item &&
      props.item.kind === 'stock' &&
      supportsPosition(props.item.code, props.item.market),
  ),
);

const effectiveSignal = computed<LiveSignal | null>(() => {
  if (!isEligibleStock.value) return null;
  return strategySignalOverride.value ?? props.item?.signal ?? null;
});

const effectivePosition = computed<StockPosition | null>(() => {
  if (!canPosition.value) return null;
  if (strategyPositionOverride.value !== undefined) return strategyPositionOverride.value;
  return props.item?.position ?? null;
});

const positionPnlPct = computed(() =>
  calcPositionPnlPct(props.item?.price, effectivePosition.value?.cost_price),
);

async function loadStrategyDetail(item: MobileTickerItem) {
  strategyAbort?.abort();
  if (item.kind !== 'stock' || !isEligibleAShare(item.code, item.market)) {
    strategyProfile.value = null;
    strategySignalOverride.value = null;
    strategyPositionOverride.value = undefined;
    return;
  }
  const cacheKey = `${item.market}:${item.code}`;
  const cached = strategyDetailCache.get(cacheKey);
  if (cached) {
    strategyProfile.value = cached.profile;
    strategySignalOverride.value = cached.signal;
    strategyPositionOverride.value = cached.position;
  } else {
    strategyProfile.value = null;
    strategySignalOverride.value = null;
    strategyPositionOverride.value = undefined;
  }
  const controller = new AbortController();
  strategyAbort = controller;
  try {
    const res = await mobileApi.fetchStockStrategyDetail(
      item.code,
      item.market,
      item.name,
      controller.signal,
    );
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
    strategyDetailCache.set(key, {
      ...cached,
      position: ev.position,
      signal: ev.signal ?? cached.signal,
    });
  }
  emit('positionUpdated');
}

// ── 左右滑动 / 按钮切换上一个、下一个标的 ──
const neighbors = computed(() =>
  resolveSwipeNeighbors(props.items ?? [], props.item?.key ?? null),
);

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
  // 横向可滚动的周期栏本身处于溢出态时，优先让用户滑动周期 tab
  const scrollStrip = target.closest('[data-swipe-ignore]');
  if (scrollStrip && scrollStrip.scrollWidth > scrollStrip.clientWidth + 1) {
    return true;
  }
  // K 线周期下，图区内部保留给 klinecharts 横向拖动浏览历史 K 线；
  // 标题栏、工具栏与底部切股栏始终支持左右滑动；分时图无横向滚动，全屏均可左右滑切股。
  if (activePeriod.value !== 'minute' && target.closest('[data-chart-pan]')) {
    return true;
  }
  return false;
}

function onTouchStart(e: TouchEvent) {
  resetSwipeVisual();
  if (!props.item || historicalSelection.value !== null || neighbors.value.total <= 1) {
    swipeTracker.cancel();
    return;
  }
  if (e.touches.length !== 1) {
    swipeTracker.cancel();
    return;
  }
  if (shouldIgnoreSwipeTarget(e.target)) {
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

const swipeBodyStyle = computed(() => {
  if (!swipeDragging.value && swipeOffsetX.value === 0) return undefined;
  return {
    transform: `translate3d(${Math.round(swipeOffsetX.value * 0.45)}px, 0, 0)`,
    transition: swipeDragging.value ? 'none' : 'transform 160ms ease-out',
  };
});

const swipeHint = computed<{ label: string; edge: boolean; ready: boolean; side: 'left' | 'right' } | null>(() => {
  if (!swipeDragging.value || !swipeDirection.value || Math.abs(swipeOffsetX.value) < 18) {
    return null;
  }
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

// 键盘左右方向键 / Esc 辅助切换与关闭（历史分时弹窗打开时让位给它自身监听）
let keyListenerAttached = false;
function onKeydown(e: KeyboardEvent) {
  if (!props.item || historicalSelection.value !== null || posTarget.value !== null) return;
  if (e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    emit('close');
  } else if (e.key === 'ArrowLeft') {
    if (neighbors.value.prev) {
      e.preventDefault();
      goPrev();
    }
  } else if (e.key === 'ArrowRight') {
    if (neighbors.value.next) {
      e.preventDefault();
      goNext();
    }
  }
}

function setKeyListener(active: boolean) {
  if (typeof window === 'undefined') return;
  if (active && !keyListenerAttached) {
    window.addEventListener('keydown', onKeydown);
    keyListenerAttached = true;
  } else if (!active && keyListenerAttached) {
    window.removeEventListener('keydown', onKeydown);
    keyListenerAttached = false;
  }
}

watch(
  () => Boolean(props.item),
  (open) => setKeyListener(open),
  { immediate: true },
);

onBeforeUnmount(() => {
  setKeyListener(false);
  strategyAbort?.abort();
  if (switchAnimTimer !== null) {
    clearTimeout(switchAnimTimer);
    switchAnimTimer = null;
  }
});

// 切标的或关抽屉时重置历史分时弹窗与悬停日，并拉取 A 股策略详情
watch(
  () => props.item?.key,
  (next, prev) => {
    if (next !== prev) {
      historicalSelection.value = null;
      hoveredDailyBar.value = null;
      strategyPositionOverride.value = undefined;
      signalExpanded.value = false;
      minuteRefState.value = { nearbyMaItems: [], costDisplay: null };
      swipeTracker.cancel();
      resetSwipeVisual();
    }
    if (!next) {
      strategyAbort?.abort();
      activePeriod.value = 'minute';
    } else {
      if (!prev && props.initialPeriod) {
        activePeriod.value = props.initialPeriod;
      }
      if (props.item) {
        void loadStrategyDetail(props.item);
      }
    }
  },
  { immediate: true },
);

watch(activePeriod, (p) => {
  if (p !== 'daily') {
    hoveredDailyBar.value = null;
  }
});

// 与桌面端详情页完全一致：一份今昨成交比数据同时喂给标题「较昨」徽标与分时图双副图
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

const priceText = computed(() =>
  props.item ? formatPrice(props.item.price, '--', precision.value) : '--',
);

const changeText = computed(() => {
  if (!props.item || props.item.change == null || props.item.change_pct == null) return '--';
  const sign = props.item.change > 0 ? '+' : '';
  const pctSign = props.item.change_pct > 0 ? '+' : '';
  return `${sign}${props.item.change.toFixed(precision.value)} (${pctSign}${props.item.change_pct.toFixed(2)}%)`;
});

const pctClass = computed(() => {
  const pct = props.item?.change_pct;
  if (pct == null || Math.abs(pct) < 1e-6) return 'flat';
  return pct > 0 ? 'up' : 'down';
});

const liveKlineQuote = computed(() => {
  const price = props.item?.price;
  return price != null && Number.isFinite(price) && price > 0 ? { price } : null;
});

const compareBadge = computed<{ text: string; dir: 'up' | 'down' | '' } | null>(() => {
  const vc = volumeCompare.value;
  if (!vc) return null;
  const deltaText = formatCapitalDelta(vc.latest_turnover_delta, { compact: true });
  const ratio = vc.latest_volume_ratio;
  const text = deltaText
    ? `较昨 ${deltaText}`
    : ratio != null && Number.isFinite(ratio)
      ? `比 ${ratio.toFixed(2)}x`
      : '';
  if (!text) return null;
  const dir: 'up' | 'down' | '' =
    vc.latest_turnover_delta != null
      ? vc.latest_turnover_delta > 0
        ? 'up'
        : vc.latest_turnover_delta < 0
          ? 'down'
          : ''
      : ratio != null
        ? ratio > 1
          ? 'up'
          : ratio < 1
            ? 'down'
            : ''
        : '';
  return { text, dir };
});

const signalStrip = computed(() =>
  isEligibleStock.value && effectiveSignal.value
    ? formatDetailSignalStrip(effectiveSignal.value, strategyProfile.value, {
        hasHeaderPosition: Boolean(effectivePosition.value),
        precision: precision.value,
      })
    : null,
);

const hoveredShortDate = computed(() => {
  const d = hoveredDailyBar.value?.date;
  return d ? d.slice(5) : '';
});

function openHoveredDayMinute() {
  klineChartRef.value?.selectDailyBar(hoveredDailyBar.value?.date);
}

const bestStrategyTrades = computed<StrategyTradeRecord[]>(() => {
  const prof = strategyProfile.value;
  if (!prof) return [];
  const best =
    prof.all_strategies.find((s) => s.strategy === prof.best_strategy) ??
    prof.all_strategies[0];
  return best?.trades ?? [];
});
</script>

<template>
  <Teleport to="body">
    <Transition name="drawer-fade">
      <div v-if="item" class="drawer-backdrop" @click.self="emit('close')">
        <div
          class="drawer-sheet"
          role="dialog"
          aria-modal="true"
          :aria-label="item.name"
          @touchstart.passive="onTouchStart"
          @touchmove="onTouchMove"
          @touchend="onTouchEnd"
          @touchcancel="onTouchCancel"
        >
          <div class="drawer-handle" aria-hidden="true" />

          <div
            class="drawer-swipe-body"
            :class="switchAnim ? `switch-${switchAnim}` : ''"
            :style="swipeBodyStyle"
          >
            <header class="drawer-header">
              <div class="drawer-title-block">
                <div class="drawer-name-row">
                  <span class="drawer-badge" :class="{ 'is-index': item.kind === 'index' }">
                    {{ badgeText }}
                  </span>
                  <h2 class="drawer-name">{{ item.name }}</h2>
                  <span class="drawer-code tabular-nums">{{ displayCode }}</span>
                </div>
                <div class="drawer-quote-row tabular-nums">
                  <span class="drawer-price" :class="pctClass">{{ priceText }}</span>
                  <span class="drawer-change" :class="pctClass">{{ changeText }}</span>
                  <span
                    v-if="compareBadge && activePeriod !== 'minute'"
                    class="compare-badge"
                    :class="compareBadge.dir"
                  >
                    {{ compareBadge.text }}
                  </span>
                </div>
              </div>

              <div class="drawer-header-actions">
                <button
                  v-if="canPosition"
                  type="button"
                  class="drawer-pos-btn tabular-nums"
                  :class="{ active: Boolean(effectivePosition) }"
                  :title="effectivePosition ? '编辑持仓成本' : '设置持仓成本'"
                  @click="openPositionSheet"
                >
                  <Wallet :size="13" aria-hidden="true" />
                  <template v-if="effectivePosition">
                    <span>{{ effectivePosition.cost_price.toFixed(precision) }}</span>
                    <span
                      v-if="positionPnlPct != null"
                      class="drawer-pos-pnl"
                      :class="positionPnlPct >= 0 ? 'up' : 'down'"
                    >{{ formatSignedPct(positionPnlPct, 1) }}</span>
                  </template>
                  <span v-else>设持仓</span>
                </button>

                <button
                  type="button"
                  class="drawer-close"
                  aria-label="关闭详情"
                  @click="emit('close')"
                >
                  <X :size="18" />
                </button>
              </div>
            </header>

            <!-- A 股策略实时信号条（顶栏已有持仓成本，这里去重并固定露出止损/目标；点击展开完整依据） -->
            <div v-if="signalStrip" class="signal-strip-wrap">
              <button
                type="button"
                class="signal-strip tabular-nums"
                :aria-expanded="signalExpanded"
                @click="signalExpanded = !signalExpanded"
              >
                <span
                  class="strip-badge"
                  :class="`sig-${signalStrip.tone}`"
                >
                  {{ signalStrip.badge }}
                </span>
                <span class="strip-text">
                  {{ signalStrip.reason ? `${signalStrip.compactMeta} · ${signalStrip.reason}` : signalStrip.compactMeta }}
                </span>
                <span
                  v-if="signalStrip.stopLossText || signalStrip.targetText"
                  class="strip-levels"
                >
                  <span v-if="signalStrip.stopLossText">止 {{ signalStrip.stopLossText }}</span>
                  <span v-if="signalStrip.targetText">目 {{ signalStrip.targetText }}</span>
                </span>
              </button>
              <div v-if="signalExpanded" class="signal-detail-note tabular-nums">
                {{ signalStrip.fullTitle }}
              </div>
            </div>

            <!-- 周期切换栏：与桌面端完整一致（分时 + 日/周/月K + 1/5/15/30/60分K） -->
            <div class="period-bar" data-swipe-ignore role="tablist" aria-label="周期切换">
              <button
                v-for="tab in PERIOD_TABS"
                :key="tab.key"
                type="button"
                role="tab"
                class="period-tab"
                :class="{ active: activePeriod === tab.key }"
                :aria-selected="activePeriod === tab.key"
                @click="activePeriod = tab.key"
              >
                {{ tab.label }}
              </button>
            </div>

            <!-- 指标与功能工具栏：单行不折行；分时右侧内联参考线，K线紧凑单行 -->
            <div class="tool-bar" data-swipe-ignore>
              <template v-if="activePeriod === 'minute'">
                <div class="tool-group">
                  <MinuteMaToggle compact />
                  <CompareAvg5Toggle compact />
                </div>
                <MinuteRefChips
                  compact
                  hide-in-range-cost
                  :nearby-ma-items="minuteRefState.nearbyMaItems"
                  :cost-display="minuteRefState.costDisplay"
                  @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
                  @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
                />
              </template>
              <template v-else>
                <div class="tool-group">
                  <MainOverlaySwitcher v-model="activeMainOverlay" compact />
                  <div class="sub-switcher" role="tablist" aria-label="副图指标">
                    <button
                      v-for="sub in SUB_INDICATORS"
                      :key="sub.key"
                      type="button"
                      role="tab"
                      class="sub-tab"
                      :class="{ active: activeSubIndicator === sub.key }"
                      :aria-selected="activeSubIndicator === sub.key"
                      @click="activeSubIndicator = sub.key"
                    >
                      {{ sub.label }}
                    </button>
                  </div>
                </div>

                <div v-if="activePeriod === 'daily'" class="daily-right-tools">
                  <button
                    v-if="isEligibleStock"
                    type="button"
                    class="bs-toggle-btn"
                    :class="{ active: showStrategyMarkers }"
                    title="在日K上叠加历史模拟 B/S 买卖点及止损目标参考线"
                    @click="showStrategyMarkers = !showStrategyMarkers"
                  >
                    买卖点
                  </button>
                  <button
                    type="button"
                    class="hist-btn tabular-nums"
                    :disabled="!hoveredDailyBar"
                    title="查看该交易日历史分时图（也可双击K线）"
                    @click="openHoveredDayMinute"
                  >
                    <History :size="12" aria-hidden="true" />
                    <span>{{ hoveredShortDate ? `${hoveredShortDate}分时` : '查分时' }}</span>
                  </button>
                </div>
              </template>
            </div>

            <!-- 图表画布：直接挂载桌面端 MinuteChart / KLineChart，零功能阉割 -->
            <div class="drawer-chart-wrap" data-chart-pan>
              <MinuteChart
                v-if="activePeriod === 'minute'"
                ref="minuteChartRef"
                :code="item.code"
                :market="item.market"
                :name="item.name"
                :prev-close="item.prev_close ?? undefined"
                :volume-compare="volumeCompare"
                :position-cost="effectivePosition?.cost_price ?? null"
                hide-ref-bar
                hide-in-range-cost
                @ref-state="minuteRefState = $event"
              />
              <KLineChart
                v-else
                ref="klineChartRef"
                :code="item.code"
                :market="item.market"
                :name="item.name"
                :period="activePeriod"
                :sub-indicator="activeSubIndicator"
                :main-overlay="activeMainOverlay"
                :live-quote="liveKlineQuote"
                :strategy-trades="bestStrategyTrades"
                :live-signal="effectiveSignal"
                :position-cost="effectivePosition?.cost_price ?? null"
                :show-signals="showStrategyMarkers && activePeriod === 'daily' && isEligibleStock"
                @select-day="historicalSelection = $event"
                @hover-day="hoveredDailyBar = $event"
              />

              <div
                v-if="swipeHint"
                class="swipe-hint-pill"
                :class="[
                  `side-${swipeHint.side}`,
                  { 'is-ready': swipeHint.ready, 'is-edge': swipeHint.edge },
                ]"
                aria-live="polite"
              >
                <ChevronLeft v-if="swipeHint.side === 'left' && !swipeHint.edge" :size="13" aria-hidden="true" />
                <span>{{ swipeHint.label }}</span>
                <ChevronRight v-if="swipeHint.side === 'right' && !swipeHint.edge" :size="13" aria-hidden="true" />
              </div>
            </div>
          </div>

          <!-- 底部切股导航栏：单手拇指一键切上一只/下一只，同时本身也是全周期可用的左右滑区域 -->
          <nav
            v-if="neighbors.total > 1"
            class="drawer-nav-bar"
            aria-label="切换上一个或下一个标的"
          >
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

            <span class="drawer-nav-pos tabular-nums">
              {{ neighbors.index + 1 }} / {{ neighbors.total }}
            </span>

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
      </div>
    </Transition>
  </Teleport>

  <HistoricalMinuteDialog
    v-if="item"
    :visible="historicalSelection !== null"
    :code="item.code"
    :market="item.market"
    :name="item.name"
    :selection="historicalSelection"
    @close="historicalSelection = null"
  />

  <MobilePositionSheet
    :open="Boolean(posTarget)"
    :target="posTarget"
    @close="posTarget = null"
    @saved="handlePositionSaved"
  />
</template>

<style scoped>
.drawer-backdrop {
  position: fixed;
  inset: 0;
  z-index: var(--z-modal, 300);
  background: rgba(0, 0, 0, 0.58);
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
}

.drawer-sheet {
  background: var(--color-surface-1);
  border-top: 1px solid var(--color-border-1);
  border-radius: 16px 16px 0 0;
  padding: 6px 10px calc(10px + env(safe-area-inset-bottom, 0px));
  height: 92dvh;
  max-height: 92dvh;
  display: flex;
  flex-direction: column;
  gap: 6px;
  box-shadow: var(--shadow-md);
  overflow: hidden;
}

.drawer-swipe-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
  will-change: transform;
}

.drawer-swipe-body.switch-from-right {
  animation: slide-from-right 180ms ease-out;
}

.drawer-swipe-body.switch-from-left {
  animation: slide-from-left 180ms ease-out;
}

@keyframes slide-from-right {
  from {
    opacity: 0.72;
    transform: translate3d(24px, 0, 0);
  }
  to {
    opacity: 1;
    transform: translate3d(0, 0, 0);
  }
}

@keyframes slide-from-left {
  from {
    opacity: 0.72;
    transform: translate3d(-24px, 0, 0);
  }
  to {
    opacity: 1;
    transform: translate3d(0, 0, 0);
  }
}

.drawer-handle {
  width: 36px;
  height: 4px;
  border-radius: 2px;
  background: var(--color-border-1);
  margin: 0 auto;
  flex-shrink: 0;
}

.drawer-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
  padding: 0 2px;
  flex-shrink: 0;
}

.drawer-title-block {
  min-width: 0;
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.drawer-name-row {
  display: flex;
  align-items: center;
  gap: 6px;
}

.drawer-badge {
  font-size: 9.5px;
  font-weight: 600;
  padding: 2px 4px;
  border-radius: 3px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  border: 1px solid var(--color-border-0);
}

.drawer-badge.is-index {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  border-color: transparent;
}

.drawer-name {
  margin: 0;
  font-size: 16px;
  font-weight: 700;
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.drawer-code {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
}

.drawer-quote-row {
  display: flex;
  align-items: baseline;
  flex-wrap: nowrap;
  gap: 6px;
  overflow: hidden;
}

.drawer-price {
  font-size: 18px;
  font-weight: 700;
  font-family: var(--font-mono);
}

.drawer-change {
  font-size: 12px;
  font-weight: 600;
  font-family: var(--font-mono);
}

.compare-badge {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
}

.compare-badge.up {
  color: var(--color-up);
  background: var(--color-up-bg);
}

.compare-badge.down {
  color: var(--color-down);
  background: var(--color-down-bg);
}

.drawer-header-actions {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.drawer-pos-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 30px;
  padding: 0 9px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.drawer-pos-btn.active {
  border-color: color-mix(in srgb, var(--color-cost-line) 48%, transparent);
  background: color-mix(in srgb, var(--color-cost-line) 12%, transparent);
  color: var(--color-text-primary);
  font-family: var(--font-mono);
}

.drawer-pos-btn.active svg {
  color: var(--color-cost-line);
}

.drawer-pos-pnl {
  font-weight: 600;
}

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

/* ── 周期切换栏 ── */
.period-bar {
  display: flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  background: var(--color-surface-2);
  border-radius: var(--radius-md);
  overflow-x: auto;
  scrollbar-width: none;
  flex-shrink: 0;
}
.period-bar::-webkit-scrollbar {
  display: none;
}

.period-tab {
  flex: 1 0 auto;
  min-width: 40px;
  padding: 4px 8px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.period-tab.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

/* ── 指标与查分时工具栏（单行不折行，极窄屏可横向滑动） ── */
.tool-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  flex-wrap: nowrap;
  overflow-x: auto;
  scrollbar-width: none;
  flex-shrink: 0;
}
.tool-bar::-webkit-scrollbar {
  display: none;
}

.tool-group {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: nowrap;
  flex-shrink: 0;
}

.sub-switcher {
  display: inline-flex;
  gap: 2px;
  padding: 2px;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
}

.sub-tab {
  padding: 2px 7px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11px;
  line-height: 1.4;
  white-space: nowrap;
  cursor: pointer;
}

.sub-tab.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.hist-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 3px 8px;
  border: 1px solid var(--color-accent);
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 11px;
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
}

.hist-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.daily-right-tools {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.bs-toggle-btn {
  padding: 3px 7px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 11px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}
.bs-toggle-btn.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.signal-strip-wrap {
  display: flex;
  flex-direction: column;
  gap: 4px;
  flex-shrink: 0;
}
.signal-strip {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 5px 8px;
  border-radius: var(--radius-md);
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
  font-size: 11px;
  line-height: 1.35;
  text-align: left;
  cursor: pointer;
}
.strip-badge {
  flex-shrink: 0;
  padding: 1px 6px;
  border-radius: 3px;
  font-size: 10.5px;
  font-weight: 600;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}
.strip-badge.sig-buy {
  background: var(--color-up);
  color: #ffffff;
}
.strip-badge.sig-watch {
  background: var(--color-warning-bg);
  color: var(--color-warning);
}
.strip-badge.sig-sell,
.strip-badge.sig-stop {
  background: var(--color-down);
  color: #ffffff;
}
.strip-badge.sig-hold {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}
.strip-text {
  flex: 1;
  min-width: 0;
  color: var(--color-text-secondary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.strip-levels {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--color-text-primary);
  white-space: nowrap;
}
.signal-detail-note {
  padding: 5px 8px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
  line-height: 1.45;
  word-break: break-word;
}
.strip-pos-btn {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 22px;
  padding: 0 7px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 11px;
  cursor: pointer;
}
.strip-pos-btn.active {
  border-color: var(--color-warning);
  color: var(--color-warning);
}

/* ── 图表容器（由 flex 填满剩余空间，确保分时双副图/K线副图全部清晰可见） ── */
.drawer-chart-wrap {
  position: relative;
  flex: 1;
  min-height: 260px;
  width: 100%;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  overflow: hidden;
}

/* ── 滑动切换浮标反馈 ── */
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

.swipe-hint-pill.side-left {
  left: 10px;
}

.swipe-hint-pill.side-right {
  right: 10px;
}

.swipe-hint-pill.is-ready {
  background: var(--color-accent);
  border-color: var(--color-accent);
  color: #ffffff;
  opacity: 1;
}

.swipe-hint-pill.is-edge {
  color: var(--color-text-tertiary);
}

/* ── 底部上一个/下一个标的切换栏 ── */
.drawer-nav-bar {
  flex-shrink: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
  align-items: center;
  gap: 8px;
  padding-top: 2px;
}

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
  transition: background var(--transition-fast), opacity var(--transition-fast);
}

.drawer-nav-btn.is-prev {
  justify-content: flex-start;
}

.drawer-nav-btn.is-next {
  justify-content: flex-end;
}

.drawer-nav-btn:active:not(:disabled) {
  background: var(--color-surface-3, var(--color-border-0));
}

.drawer-nav-btn:disabled {
  opacity: 0.36;
  cursor: not-allowed;
}

.nav-stock-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.drawer-nav-pos {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  white-space: nowrap;
  padding: 0 4px;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }

.drawer-fade-enter-active,
.drawer-fade-leave-active {
  transition: opacity 180ms ease;
}

.drawer-fade-enter-active .drawer-sheet,
.drawer-fade-leave-active .drawer-sheet {
  transition: transform 200ms ease;
}

.drawer-fade-enter-from,
.drawer-fade-leave-to {
  opacity: 0;
}

.drawer-fade-enter-from .drawer-sheet,
.drawer-fade-leave-to .drawer-sheet {
  transform: translateY(100%);
}
</style>
