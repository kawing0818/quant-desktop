<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { ArrowUpDown } from '@lucide/vue';

import { useQuoteStore } from '@/stores/quote';
import { useWatchlistStore } from '@/stores/watchlist';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import { useTickerWindowHeight } from '@/composables/useTickerWindowHeight';
import { useTickerOverview } from '@/composables/useTickerOverview';
import { useTickerTurnoverDelta } from '@/composables/useTickerTurnoverDelta';
import { useTickerNearbyMa } from '@/composables/useTickerNearbyMa';
import { formatPrice, getQuotePrecision } from '@/utils/format';
import type { WatchItem } from '@/types';
import {
  focusSortScore, isFocusSignal, formatCompactTickerBadge, type CompactTickerBadge,
  formatMarketThermometer,
  formatTickerPositionDisplay,
  isStrategyEligible,
  sortItemsByPosition,
  supportsPosition,
  type TickerPositionDisplay,
} from '@/utils/strategyFormat';
import { formatMaDistance } from '@/utils/nearbyMa';
import {
  buildTickerIndexEntries,
  buildTickerStockEntries,
  type TickerEntry,
} from '@/utils/tickerItems';
import {
  applyFrozenOrder,
  effectiveTickerSortMode,
  parseTickerSortMode,
  sortTickerItems,
  TICKER_SORT_LABELS,
} from '@/utils/tickerSort';
import { computeFixedStockListHeight } from '@/utils/tickerScroll';
import {
  TICKER_POSITIONS_GROUP_ID,
  TICKER_SIGNALS_GROUP_ID,
  resolveTickerGroupIdForMode,
} from '@/utils/tickerActiveGroup';
import { SPARKLINE_CANVAS_HEIGHT, SPARKLINE_CANVAS_WIDTH } from '@/utils/tickerSparkline';
import MarketOverviewStrip from '@/components/market/MarketOverviewStrip.vue';
import TickerItemRow from './TickerItemRow.vue';
import type { TickerMaRowData } from './TickerSubRows.vue';
import TickerSparkline from './TickerSparkline.vue';

const quoteStore = useQuoteStore();
const watchlist = useWatchlistStore();
const settings = useSettingsStore();
const strategyStore = useStrategyStore();

// 行情条窗口高度跟着内容走（见 composable 注释），避免系统缩放切换后高度不匹配。
// 初始加载完成（或失败）前内容是「暂无自选」占位行，量它会把窗口先压扁再
// 弹回（启动时 40→24→39 的跳变）；ready 之前 composable 不动窗口。
const tickerContent = ref<HTMLElement | null>(null);
const heightReady = ref(false);
useTickerWindowHeight(tickerContent, { ready: heightReady });

const showOverview = computed(
  () => heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value && settings.tickerShowOverview,
);
const { summary: marketSummary } = useTickerOverview(showOverview);

watch(showOverview, (visible) => {
  if (visible && !strategyStore.overview && !strategyStore.loading) {
    void strategyStore.fetchOverview();
  }
}, { immediate: true });

const marketThermometer = computed(() => {
  const regimes = strategyStore.overview?.benchmark_regimes;
  const r = regimes?.composite ?? regimes?.sh000852;
  if (!r) return null;
  return formatMarketThermometer(r);
});

/** 悬浮详情窗是否处于打开状态：已开时缩短切换标的重绘防抖。 */
const detailVisible = ref(false);
/** 首次建窗请求在途标记：建窗尚未广播 visible=true 前移出或拖拽也能正确取消弹出。 */
let detailRequested = false;
let disposed = false;
let hoverTimer: ReturnType<typeof setTimeout> | null = null;
let eventUnlisteners: UnlistenFn[] = [];
/** 当前手势挂出去的监听清理函数，见 onMouseDown。 */
let stopMouseTracking: (() => void) | null = null;
let openErrorTimer: ReturnType<typeof setTimeout> | null = null;

const initFailed = ref(false);

/** 浮窗未开时的悬停防抖（避免划过误触）；已开时快速切换标的。 */
const HOVER_OPEN_DELAY_MS = 280;
const HOVER_SWITCH_DELAY_MS = 80;
const HOVER_CLOSE_DELAY_MS = 280;

/**
 * 关掉「点击唤醒主界面」后，行情条不再是一个按钮 —— 不能让读屏继续把它念成
 * 「显示主界面」。初始化失败时的「点击重试」是另一回事，仍然可操作。
 */
const tickerActionable = computed(() => settings.tickerClickWakes || initFailed.value);
const tickerAriaLabel = computed(() => {
  if (initFailed.value) return '点击重试';
  return settings.tickerClickWakes ? '显示主界面' : '行情条';
});

/**
 * 「打开主窗口」失败。行情条会短暂变成错误行，几秒后自动退回行情显示 ——
 * 常驻不清的话，一次偶发的 IPC 失败会把行情条永久占成错误页。
 */
const openError = ref(false);
const OPEN_ERROR_MS = 5000;

/** 自选区一屏最多展示几只，超出后可滚动。设置页可配，默认 2。 */
const maxVisibleStocks = computed(() => settings.tickerItemsPerPage);

const sparklinePlaceholderStyle = {
  width: `${SPARKLINE_CANVAS_WIDTH}px`,
  height: `${SPARKLINE_CANVAS_HEIGHT}px`,
};

/**
 * 底板画在 #app 上（见 ticker.html），不在 Vue 组件里。
 * 全透明去掉底板、圆角和阴影；半透明只换背景色，圆角和阴影留在样式表里。
 */
watch(
  [() => settings.tickerPlateMode, () => settings.tickerPlateOpacity],
  ([mode, opacity]) => {
    document.body.classList.toggle('ticker-transparent', mode === 'clear');
    document.body.classList.toggle('ticker-translucent', mode === 'translucent');
    document.documentElement.style.setProperty(
      '--ticker-plate-bg',
      `color-mix(in srgb, var(--color-surface-1) ${opacity}%, transparent)`,
    );
  },
  { immediate: true },
);

watch(
  () => settings.colorScheme,
  (v) => {
    settings.applyColorScheme(v);
  },
  { immediate: true },
);

watch(
  () => settings.tickerHoverDetail,
  (enabled) => {
    if (!enabled) {
      clearHoverTimer();
      void invoke('hide_ticker_detail_now').catch(() => {});
    }
  },
);

// ── 分组选择（独立于主界面，记住上次选中的实体分组或重点 / 持仓虚拟视图） ──

const SIGNALS_GROUP_ID = TICKER_SIGNALS_GROUP_ID;
const POSITIONS_GROUP_ID = TICKER_POSITIONS_GROUP_ID;
const activeGroupId = ref(0);
const groupTabsEl = ref<HTMLElement | null>(null);
const canScrollTabsLeft = ref(false);
const canScrollTabsRight = ref(false);
let groupTabsObserver: ResizeObserver | null = null;
const positionsReady = ref(false);
const isSignalsView = computed(() => activeGroupId.value === SIGNALS_GROUP_ID);
const isPositionsView = computed(() => activeGroupId.value === POSITIONS_GROUP_ID);
function groupIds(): number[] {
  return watchlist.groups.map((g) => g.id);
}

function resolveGroupIdForCurrentMode(current = activeGroupId.value): number {
  return resolveTickerGroupIdForMode({
    mode: settings.tickerGroupMode,
    saved: settings.tickerActiveGroupId,
    current,
    groupIds: groupIds(),
    hasPositions: hasPositions.value,
    positionsReady: positionsReady.value,
  });
}

const orderedWatchItems = computed<WatchItem[]>(() => [
  ...watchlist.groups.flatMap((g) => watchlist.itemsOfGroup(g.id)),
  ...watchlist.items,
]);

const focusItems = computed(() => watchlist.items
  .map(item => ({ item, signal: strategyStore.getSignal(item.code, item.market) }))
  .filter(({ signal }) => isFocusSignal(signal))
  .sort((a, b) => focusSortScore(b.signal) - focusSortScore(a.signal))
  .map(({ item }) => item));

const positionItems = computed<WatchItem[]>(() =>
  sortItemsByPosition(
    orderedWatchItems.value,
    (code, market) => {
      const pos = strategyStore.getPosition(code, market);
      return Boolean(pos && pos.cost_price > 0);
    },
    (code, market) => strategyStore.getSignal(code, market),
  ),
);

const hasPositions = computed(() => positionItems.value.length > 0);

function updateGroupTabsFade() {
  const el = groupTabsEl.value;
  if (!el) {
    canScrollTabsLeft.value = false;
    canScrollTabsRight.value = false;
    return;
  }
  canScrollTabsLeft.value = el.scrollLeft > 1;
  canScrollTabsRight.value = el.scrollLeft + el.clientWidth < el.scrollWidth - 1;
}

watch(groupTabsEl, (el) => {
  groupTabsObserver?.disconnect();
  groupTabsObserver = null;
  if (el && typeof ResizeObserver !== 'undefined') {
    groupTabsObserver = new ResizeObserver(() => updateGroupTabsFade());
    groupTabsObserver.observe(el);
  }
  void nextTick(updateGroupTabsFade);
});

watch(
  [
    () => watchlist.groups.map((g) => g.id).join(','),
    () => settings.tickerActiveGroupId,
    hasPositions,
    positionsReady,
  ],
  () => {
    if (watchlist.groups.length === 0) return;
    if (!positionsReady.value && activeGroupId.value === 0) return;
    const next = resolveGroupIdForCurrentMode(activeGroupId.value);
    if (next !== activeGroupId.value) {
      activeGroupId.value = next;
    }
    void nextTick(() => {
      updateGroupTabsFade();
      scrollActiveGroupTabIntoView();
    });
  },
  { immediate: true },
);

function scrollActiveGroupTabIntoView() {
  const container = groupTabsEl.value;
  if (!container) return;
  const active = container.querySelector<HTMLElement>(
    '.ticker-group-tab.active, .ticker-pos-tab.active',
  );
  if (!active) return;
  const pad = 14;
  const cRect = container.getBoundingClientRect();
  const tRect = active.getBoundingClientRect();
  if (tRect.left < cRect.left + pad) {
    container.scrollLeft += tRect.left - cRect.left - pad;
  } else if (tRect.right > cRect.right - pad) {
    container.scrollLeft += tRect.right - cRect.right + pad;
  }
  updateGroupTabsFade();
}

function selectGroup(groupId: number) {
  clearHoverTimer();
  activeGroupId.value = groupId;
  if (stockListEl.value) {
    stockListEl.value.scrollTop = 0;
  }
  // 首次手动选择后，重启时恢复该分组。
  if (settings.tickerGroupMode === 'stage') void settings.setTickerGroupMode('group');
  void settings.setTickerActiveGroupId(groupId);
  void nextTick(() => {
    scrollActiveGroupTabIntoView();
    updateStockOverflow();
    rebuildVisibilityObserver();
  });
}

function onGroupTabsWheel(e: WheelEvent) {
  const el = groupTabsEl.value;
  if (!el || el.scrollWidth <= el.clientWidth) return;
  const delta = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
  if (delta === 0) return;
  const next = Math.max(0, Math.min(el.scrollWidth - el.clientWidth, el.scrollLeft + delta));
  if (next === el.scrollLeft) return;
  e.preventDefault();
  el.scrollLeft = next;
}

// ── 跨分组视图中的所属分组提示 ──
function stockGroupsTitle(item: TickerEntry): string | undefined {
  if (
    (!isSignalsView.value && !isPositionsView.value) ||
    item.kind !== 'stock'
  ) {
    return undefined;
  }
  const found = watchlist.items.find((w) => w.code === item.code && w.market === item.market);
  if (!found) return undefined;
  const names = watchlist.groupsOf(found.id).map((g) => g.name);
  return names.length > 0 ? `所属分组：${names.join('、')}` : undefined;
}

// ── 顶部固定指数 + 当前分组（或重点 / 持仓）自选 ──

const indexEntries = computed<TickerEntry[]>(() =>
  buildTickerIndexEntries({
    showIndices: settings.tickerShowIndices,
    indexCodes: settings.indexCodes,
    indices: quoteStore.indices,
    indicesQuoteTime: quoteStore.lastIndicesUpdate,
  }),
);

const sortAvailability = computed(() => ({
  ma: settings.tickerNearbyMaMode !== 'off',
  volume: settings.tickerShowTurnoverDelta,
}));

const sortMode = computed(() =>
  isSignalsView.value
    ? 'default'
    : effectiveTickerSortMode(settings.tickerSortMode, sortAvailability.value),
);

const sortButtonTitle = computed(() => {
  if (isSignalsView.value) return '重点固定按关注优先级排序';
  if (sortMode.value !== 'default') {
    return `当前排序：${TICKER_SORT_LABELS[sortMode.value].menu}（点击切换）`;
  }
  return '排序方式：默认顺序（点击切换）';
});

const baseStockEntries = computed<TickerEntry[]>(() => {
  const sourceItems = isSignalsView.value
    ? focusItems.value
    : isPositionsView.value ? positionItems.value : watchlist.itemsOfGroup(activeGroupId.value);
  return buildTickerStockEntries({
    watchlistItems: sourceItems,
    getQuote: (code, market) => quoteStore.getQuote(code, market),
    excludeIndexCodes: indexEntries.value.map((e) => e.code),
  });
});

// 悬停列表时冻结排序顺序，避免实时刷新重排导致误点。
// 两个 composable 在下面才创建，而且创建时的 immediate watch 会立刻读到 stockEntries。
// 用 ref 接住它们：赋值会让这次排序重算并订上缓存，否则休市时报价不跳，均线/量比到了也不会重排。
const frozenOrder = ref<string[] | null>(null);
const turnoverDeltaApi = shallowRef<ReturnType<typeof useTickerTurnoverDelta> | null>(null);
const nearbyMaApi = shallowRef<ReturnType<typeof useTickerNearbyMa> | null>(null);

const stockEntries = computed<TickerEntry[]>(() => {
  const mode = sortMode.value;
  const deltaApi = turnoverDeltaApi.value;
  const maApi = nearbyMaApi.value;
  const sorted = sortTickerItems(baseStockEntries.value, mode, (e) => ({
    changePct: e.changePct,
    volumeRatio: mode.startsWith('volume') ? (deltaApi?.getVolumeRatio(e) ?? null) : null,
    maPeriod: mode.startsWith('ma_') ? (maApi?.getNearbyMa(e)?.ma.period ?? null) : null,
  }));
  return frozenOrder.value ? applyFrozenOrder(sorted, frozenOrder.value) : sorted;
});

watch([activeGroupId, sortMode], () => {
  frozenOrder.value = null;
});

function onStockListEnter() {
  if (sortMode.value !== 'default') {
    frozenOrder.value = stockEntries.value.map((e) => e.key);
  }
}

function onStockListLeave() {
  frozenOrder.value = null;
}

function openSortMenu() {
  if (isSignalsView.value || initFailed.value) return;
  clearHoverTimer();
  void invoke('show_ticker_sort_menu', {
    current: settings.tickerSortMode,
    maAvailable: sortAvailability.value.ma,
    volumeAvailable: sortAvailability.value.volume,
  }).catch((e) => {
    console.warn('[TickerBar] show_ticker_sort_menu failed:', e);
  });
}

// ── 自选滚动区固定高度（按设定条数 + 显示档位锁死，切换分组零跳动） ──

const stockListEl = ref<HTMLElement | null>(null);
const stockInnerEl = ref<HTMLElement | null>(null);
const isStockOverflowing = ref(false);
let stockInnerObserver: ResizeObserver | null = null;

const stockListFixedHeight = computed<number | null>(() => {
  if (watchlist.items.length === 0) return null;
  return computeFixedStockListHeight({
    rows: maxVisibleStocks.value,
    showChart: settings.tickerChartEnabled,
    nearbyMaMode: settings.tickerNearbyMaMode,
    signalMode: 'off',
  });
});

const stockListStyle = computed(() =>
  stockListFixedHeight.value !== null
    ? { height: `${stockListFixedHeight.value}px` }
    : undefined,
);

const emptyStockListText = computed(() => {
  if (isSignalsView.value) return '当前暂无重点关注标的';
  if (isPositionsView.value) return '当前暂无持仓';
  return '当前分组暂无自选';
});

function updateStockOverflow() {
  const list = stockListEl.value;
  if (!list || stockEntries.value.length === 0) {
    isStockOverflowing.value = false;
    return;
  }
  isStockOverflowing.value = list.scrollHeight > list.clientHeight + 1;
}

// ── 视口按需拉取（防长分组并发风暴） ──

const observedStockKeys = ref<Set<string>>(new Set());
let visibilityObserver: IntersectionObserver | null = null;

function rebuildVisibilityObserver() {
  visibilityObserver?.disconnect();
  visibilityObserver = null;

  const root = stockListEl.value;
  const inner = stockInnerEl.value;
  if (!root || !inner || typeof IntersectionObserver === 'undefined') {
    observedStockKeys.value = new Set(stockEntries.value.map((e) => e.key));
    return;
  }

  const nextVisible = new Set<string>();
  const initialCount = Math.min(stockEntries.value.length, maxVisibleStocks.value + 2);
  for (let i = 0; i < initialCount; i++) {
    nextVisible.add(stockEntries.value[i].key);
  }
  observedStockKeys.value = nextVisible;

  visibilityObserver = new IntersectionObserver(
    (entries) => {
      const updated = new Set(observedStockKeys.value);
      let changed = false;
      for (const entry of entries) {
        const key = (entry.target as HTMLElement).dataset.tickerKey;
        if (!key) continue;
        if (entry.isIntersecting) {
          if (!updated.has(key)) {
            updated.add(key);
            changed = true;
          }
        } else if (updated.has(key)) {
          updated.delete(key);
          changed = true;
        }
      }
      if (changed) {
        observedStockKeys.value = updated;
      }
    },
    { root, rootMargin: '60px 0px', threshold: 0 },
  );

  inner.querySelectorAll<HTMLElement>(':scope > .ticker-item[data-ticker-key]').forEach((el) => {
    visibilityObserver?.observe(el);
  });
}

function isStockActive(key: string): boolean {
  if (observedStockKeys.value.size === 0) return true;
  return observedStockKeys.value.has(key);
}

const activeEntries = computed<TickerEntry[]>(() => [
  ...indexEntries.value,
  ...stockEntries.value.filter((item) => isStockActive(item.key)),
]);

const showChart = computed(
  () => heightReady.value && settings.tickerChartEnabled,
);

const showTurnoverDelta = computed(
  () => heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value && settings.tickerShowTurnoverDelta,
);
const deltaFetchEntries = computed<TickerEntry[]>(() =>
  sortMode.value.startsWith('volume')
    ? [...indexEntries.value, ...baseStockEntries.value]
    : activeEntries.value,
);
const turnoverDelta = useTickerTurnoverDelta(showTurnoverDelta, deltaFetchEntries);
turnoverDeltaApi.value = turnoverDelta;
const { getDelta } = turnoverDelta;

const nearbyMaMode = computed(() =>
  heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value
    ? settings.tickerNearbyMaMode
    : 'off',
);
const nearbyMaThreshold = computed(() => settings.tickerNearbyMaThreshold);
const activeDatasource = computed(() => settings.activeDatasource);
const maFetchEntries = computed<TickerEntry[]>(() =>
  sortMode.value.startsWith('ma_')
    ? [...indexEntries.value, ...baseStockEntries.value]
    : activeEntries.value,
);
const nearbyMa = useTickerNearbyMa({
  mode: nearbyMaMode,
  threshold: nearbyMaThreshold,
  datasource: activeDatasource,
  visibleItems: maFetchEntries,
});
nearbyMaApi.value = nearbyMa;
const { getNearbyMa } = nearbyMa;

const signalMode = computed(() =>
  heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value
    ? settings.tickerSignalMode
    : 'off',
);


function getTickerPosition(item: TickerEntry): TickerPositionDisplay | null {
  if (item.kind !== 'stock') return null;
  const pos = strategyStore.getPosition(item.code, item.market);
  if (!pos) return null;
  const precision = getQuotePrecision(item.code, item.price ?? pos.cost_price);
  return formatTickerPositionDisplay(pos.cost_price, item.price, precision);
}

interface TickerRowViewModel {
  item: TickerEntry;
  priceText: string;
  changePctText: string;
  tone: 'up' | 'down';
  deltaText: string;
  deltaTone: 'up' | 'down' | 'flat' | '';
  ma: TickerMaRowData | null;
  focusBadge: CompactTickerBadge | null;
  position: TickerPositionDisplay | null;
  groupsTitle?: string;
}

function buildRowViewModel(item: TickerEntry, isStockRow: boolean): TickerRowViewModel {
  const delta = showTurnoverDelta.value ? getDelta(item) : null;
  const maInfo = isStockRow ? getNearbyMa(item) : null;
  const focusBadge = isStockRow && signalMode.value !== 'off'
    ? formatCompactTickerBadge(strategyStore.getSignal(item.code, item.market)) : null;
  const position = isStockRow ? getTickerPosition(item) : null;
  const pct = item.changePct;
  return {
    item,
    priceText: formatItemPrice(item),
    changePctText: pct !== null ? `${pct >= 0 ? '+' : ''}${pct.toFixed(2)}%` : '',
    tone: pct !== null && pct >= 0 ? 'up' : 'down',
    deltaText: delta?.text ?? '',
    deltaTone: delta?.tone ?? '',
    ma: maInfo
      ? {
          label: maInfo.ma.label,
          priceText: formatMaPrice(item, maInfo.ma.value),
          distanceText: formatMaDistance(maInfo.distancePct),
          side: maInfo.side,
          level: maInfo.level,
          colorIndex: maInfo.ma.colorIndex,
        }
      : null,
    focusBadge,
    position,
    groupsTitle: isStockRow ? stockGroupsTitle(item) : undefined,
  };
}

const indexViewRows = computed<TickerRowViewModel[]>(() =>
  indexEntries.value.map((item) => buildRowViewModel(item, false)),
);

const stockViewRows = computed<TickerRowViewModel[]>(() =>
  stockEntries.value.map((item) => buildRowViewModel(item, true)),
);

function openQuickPosition(item: TickerEntry) {
  if (item.kind !== 'stock' || !supportsPosition(item.code, item.market)) return;
  clearHoverTimer();
  // 走主窗口的编辑框。悬浮图表跟悬停绑定，点开后会被 mouseleave 收掉。
  void invoke('open_position_in_main', {
    code: item.code,
    market: item.market,
    name: item.name,
  }).catch((e) => {
    console.warn('[TickerBar] openQuickPosition failed:', e);
  });
}

function onRowContextMenu(item: TickerEntry, event?: MouseEvent) {
  event?.preventDefault();
  event?.stopPropagation();
  if (item.kind !== 'stock' || initFailed.value) return;
  clearHoverTimer();
  const watch = watchlist.items.find((w) => w.code === item.code && w.market === item.market);
  const groupId = !isSignalsView.value && activeGroupId.value > 0 ? activeGroupId.value : null;
  const groupMembers = groupId !== null ? watchlist.itemsOfGroup(groupId) : [];
  const memberIdx = watch ? groupMembers.findIndex((w) => w.id === watch.id) : -1;
  const belongGroups = watch ? watchlist.groupsOf(watch.id) : [];
  const hasPosition = Boolean(strategyStore.getPosition(item.code, item.market));

  void invoke('show_ticker_context_menu', {
    target: {
      code: item.code,
      market: item.market,
      name: item.name,
      watchId: watch?.id ?? null,
      groupId,
      hasPosition,
      supportsPosition: supportsPosition(item.code, item.market),
      isEligibleAShare: isStrategyEligible(item.code, item.market),
      canMoveTop: groupId !== null && memberIdx > 0 && sortMode.value === 'default',
      canRemoveFromGroup: groupId !== null && memberIdx >= 0,
      isOnlyGroup: belongGroups.length <= 1,
    },
  }).catch((e) => {
    console.warn('[TickerBar] show_ticker_context_menu failed:', e);
  });
}

watch(
  [
    () => stockEntries.value.map((e) => e.key).join(','),
    stockListFixedHeight,
    showChart,
    nearbyMaMode,
    signalMode,
    isSignalsView,
    isPositionsView,
    () => marketThermometer.value !== null,
    () => strategyStore.liveSignals,
    () => strategyStore.positions,
    showTurnoverDelta,
    heightReady,
  ],
  async () => {
    await nextTick();
    updateStockOverflow();
    rebuildVisibilityObserver();
  },
);

watch(stockInnerEl, (el) => {
  stockInnerObserver?.disconnect();
  stockInnerObserver = null;
  if (el && typeof ResizeObserver !== 'undefined') {
    stockInnerObserver = new ResizeObserver(() => updateStockOverflow());
    stockInnerObserver.observe(el);
    void nextTick(updateStockOverflow);
  }
});

function formatItemPrice(item: TickerEntry): string {
  const precision = item.kind === 'index' ? 2 : getQuotePrecision(item.code, item.price ?? undefined);
  return formatPrice(item.price, '--', precision);
}

function formatMaPrice(item: TickerEntry, value: number): string {
  const precision = item.kind === 'index' ? 2 : getQuotePrecision(item.code, item.price ?? undefined);
  return value.toFixed(precision);
}

// ── 生命周期与事件监听 ──

function cleanupListeners() {
  for (const unlisten of eventUnlisteners) unlisten();
  eventUnlisteners = [];
  quoteStore.stopListening();
  strategyStore.stopListening();
}

function registerListener<T>(event: string, handler: (payload: T) => void) {
  listen<T>(event, (ev) => handler(ev.payload))
    .then((unlisten) => {
      if (disposed) {
        unlisten();
        return;
      }
      eventUnlisteners.push(unlisten);
    })
    .catch((e) => {
      console.error(`[TickerBar] Failed to listen ${event}:`, e);
    });
}

function startEventListeners() {
  registerListener<{ datasource: string }>('datasource-changed', (payload) => {
    settings.activeDatasource = payload.datasource;
  });
  registerListener('watchlist-changed', () => {
    watchlist.fetchWatchlist().catch((e) => {
      console.error('[TickerBar] watchlist-changed refresh failed:', e);
    });
  });
  registerListener<{ key: string; value: string }>('settings-changed', (payload) => {
    settings.applyRemoteSetting(payload.key, payload.value);
  });
  registerListener<boolean>('ticker-detail-visibility', (payload) => {
    detailVisible.value = payload;
    if (!payload) detailRequested = false;
  });
  registerListener<string>('ticker-sort-selected', (payload) => {
    void settings.setTickerSortMode(parseTickerSortMode(payload));
  });
  registerListener('strategy-profiles-updated', () => {
    if (showOverview.value) {
      void strategyStore.fetchOverview();
    }
  });
}

async function bootstrap(isRetry = false) {
  if (isRetry) {
    cleanupListeners();
    initFailed.value = false;
    retryHintVisible.value = true;
    heightReady.value = false;
  }
  try {
    await settings.fetchSettings();
    // 主题不在这里应用：fetchSettings 填好设置表之后，store 里的解析链会把
    // `<html data-theme>` 与本窗口的原生同步一起带过去（见 stores/settings.ts）。
    settings.applyColorScheme(settings.colorScheme);
    await watchlist.fetchWatchlist();
    await quoteStore.startListening();
    await strategyStore.startListening({ full: false });
    if (settings.tickerShowOverview && !strategyStore.overview && !strategyStore.loading) {
      await strategyStore.fetchOverview();
    }
    positionsReady.value = true;
    activeGroupId.value = resolveGroupIdForCurrentMode(0);
    startEventListeners();
    retryHintVisible.value = false;
    await nextTick();
    updateGroupTabsFade();
    scrollActiveGroupTabIntoView();
    updateStockOverflow();
    rebuildVisibilityObserver();
    heightReady.value = true;
  } catch (e) {
    initFailed.value = true;
    positionsReady.value = true;
    retryHintVisible.value = false;
    // 失败态（错误行）也是终态，按它设窗口高度没问题
    heightReady.value = true;
    console.error(`[TickerBar] ${isRetry ? 'retry' : 'init'} failed:`, e);
  }
}

onMounted(() => {
  void bootstrap(false);
});

onUnmounted(() => {
  disposed = true;
  clearHoverTimer();
  stopMouseTracking?.();
  clearOpenError();
  stockInnerObserver?.disconnect();
  stockInnerObserver = null;
  groupTabsObserver?.disconnect();
  groupTabsObserver = null;
  visibilityObserver?.disconnect();
  visibilityObserver = null;
  cleanupListeners();
});

// ── 悬停详情浮窗 ──

function clearHoverTimer() {
  if (hoverTimer) {
    clearTimeout(hoverTimer);
    hoverTimer = null;
  }
}

function scheduleHoverDetail(target: {
  kind: 'index' | 'stock' | 'overview';
  code: string;
  market: string;
  name: string;
}) {
  if (!settings.tickerHoverDetail || isDragging || initFailed.value) return;
  clearHoverTimer();
  const delay = detailVisible.value ? HOVER_SWITCH_DELAY_MS : HOVER_OPEN_DELAY_MS;
  hoverTimer = setTimeout(() => {
    hoverTimer = null;
    if (isDragging || !settings.tickerHoverDetail) return;
    detailRequested = true;
    void invoke('show_ticker_detail', { target }).catch((e) => {
      detailRequested = false;
      console.warn(`[TickerBar] show_ticker_detail(${target.kind}) failed:`, e);
    });
  }, delay);
}

function onRowEnter(item: TickerEntry) {
  scheduleHoverDetail({
    kind: item.kind,
    code: item.code,
    market: item.market,
    name: item.name,
  });
}

function onOverviewEnter() {
  scheduleHoverDetail({
    kind: 'overview',
    code: 'overview',
    market: 'CN',
    name: '市场概览',
  });
}

function onBarLeave() {
  clearHoverTimer();
  frozenOrder.value = null;
  if (detailVisible.value || detailRequested) {
    void invoke('schedule_hide_ticker_detail', { delayMs: HOVER_CLOSE_DELAY_MS }).catch(() => {});
  }
}

function onStockListScroll() {
  clearHoverTimer();
}

const retryHintVisible = ref(false);

// ── Dragging ──
const DRAG_THRESHOLD_PX = 6;
let isDragging = false;
let isScrollbarInteraction = false;

function isPointerOnStockScrollbar(e: MouseEvent): boolean {
  const el = stockListEl.value;
  if (!el || el.scrollHeight <= el.clientHeight) return false;
  const rect = el.getBoundingClientRect();
  return (
    e.clientY >= rect.top &&
    e.clientY <= rect.bottom &&
    e.clientX >= rect.left + el.clientWidth &&
    e.clientX <= rect.right
  );
}

function onMouseDown(e: MouseEvent) {
  if (e.button !== 0) return;
  // 持仓行自己处理按下：这里若 preventDefault，按钮的 click 不会再发出。
  if ((e.target as HTMLElement | null)?.closest?.('.ticker-pos-row')) return;
  clearHoverTimer();
  if (detailVisible.value || detailRequested) {
    detailRequested = false;
    void invoke('hide_ticker_detail_now').catch(() => {});
  }
  if (isPointerOnStockScrollbar(e)) {
    isScrollbarInteraction = true;
    const clearScrollbar = () => {
      // click 事件在 mouseup 后同步派发，留到下一帧清理以拦住误唤醒主界面
      setTimeout(() => { isScrollbarInteraction = false; }, 0);
      document.removeEventListener('mouseup', clearScrollbar);
      window.removeEventListener('blur', clearScrollbar);
    };
    document.addEventListener('mouseup', clearScrollbar);
    window.addEventListener('blur', clearScrollbar);
    return;
  }
  e.preventDefault();
  (e.currentTarget as HTMLElement | null)?.blur();
  stopMouseTracking?.();
  isDragging = false;
  if (initFailed.value) {
    return;
  }
  const startX = e.clientX;
  const startY = e.clientY;

  function cleanup() {
    document.removeEventListener('mousemove', onMouseMove);
    document.removeEventListener('mouseup', cleanup);
    window.removeEventListener('blur', cleanup);
    stopMouseTracking = null;
  }

  function onMouseMove(ev: MouseEvent) {
    if (!(ev.buttons & 1)) { cleanup(); return; }
    if (isDragging) return;
    if (
      Math.abs(ev.clientX - startX) > DRAG_THRESHOLD_PX ||
      Math.abs(ev.clientY - startY) > DRAG_THRESHOLD_PX
    ) {
      isDragging = true;
      clearHoverTimer();
      void invoke('hide_ticker_detail_now').catch(() => {});
      cleanup();
      getCurrentWindow().startDragging().catch((err) => {
        isDragging = false;
        console.error('[TickerBar] startDragging failed:', err);
      });
    }
  }

  stopMouseTracking = cleanup;
  document.addEventListener('mousemove', onMouseMove);
  document.addEventListener('mouseup', cleanup);
  window.addEventListener('blur', cleanup);
}

function clearOpenError() {
  if (openErrorTimer) {
    clearTimeout(openErrorTimer);
    openErrorTimer = null;
  }
  openError.value = false;
}

async function handleClick(event: MouseEvent | KeyboardEvent) {
  if (event instanceof MouseEvent && (event.button !== 0 || isDragging || isScrollbarInteraction)) return;
  if (initFailed.value) {
    await bootstrap(true);
    return;
  }
  clearOpenError();
  if (!settings.tickerClickWakes) return;
  try {
    await invoke('show_main_window');
  } catch (e) {
    console.error('[TickerBar] show_main_window failed:', e);
    openError.value = true;
    openErrorTimer = setTimeout(clearOpenError, OPEN_ERROR_MS);
  }
}
</script>

<template>
  <div
    class="ticker-bar"
    :class="{ 'is-transparent': settings.tickerTransparent }"
    :role="tickerActionable ? 'button' : undefined"
    :tabindex="tickerActionable ? 0 : undefined"
    :aria-label="tickerAriaLabel"
    @keydown.enter="handleClick"
    @keydown.space.prevent="handleClick"
    @mousedown="onMouseDown"
    @mouseleave="onBarLeave"
    @click="handleClick"
  >
    <div ref="tickerContent" class="ticker-content">
      <template v-if="initFailed">
        <div class="ticker-row ticker-error-row">
          <span class="ticker-error-text" :title="'点击重试'">QuantDesktop</span>
          <span class="ticker-retry-hint">· 点击重试</span>
        </div>
      </template>
      <template v-else-if="retryHintVisible">
        <div class="ticker-row ticker-error-row">
          <span class="ticker-error-text">重连中...</span>
        </div>
      </template>
      <template v-else-if="openError">
        <div class="ticker-row ticker-error-row">
          <span class="ticker-error-text">打开失败</span>
          <span class="ticker-retry-hint">· 点击重试</span>
        </div>
      </template>
      <template v-else>
        <MarketOverviewStrip
          v-if="showOverview"
          :summary="marketSummary"
          :thermometer="marketThermometer"
          :transparent="settings.tickerTransparent"
          @mouseenter="onOverviewEnter"
        />

        <!-- 顶部固定指数区（指数不显示均线警示，保持紧凑单行） -->
        <div
          v-if="indexViewRows.length > 0"
          class="ticker-indices"
          :class="{
            'is-transparent': settings.tickerTransparent,
            'has-following': watchlist.groups.length > 0,
          }"
        >
          <TickerItemRow
            v-for="row in indexViewRows"
            :key="row.item.key"
            :name="row.item.name"
            :price-text="row.priceText"
            :has-price="row.item.price !== null"
            :change-pct-text="row.changePctText"
            :has-change-pct="row.item.changePct !== null"
            :tone="row.tone"
            :delta-text="row.deltaText"
            :delta-tone="row.deltaTone"
            :show-chart="showChart"
            :show-turnover-delta="showTurnoverDelta"
            :transparent="settings.tickerTransparent"
            @mouseenter="onRowEnter(row.item)"
          >
            <template #chart>
              <TickerSparkline
                :code="row.item.code"
                :market="row.item.market"
                :chart-style="settings.tickerChartStyle"
                :prev-close="row.item.prevClose"
                :price="row.item.price"
                :quote-time="row.item.quoteTime"
              />
            </template>
          </TickerItemRow>
        </div>

        <div
          v-if="watchlist.groups.length > 0"
          class="ticker-group-bar"
          :class="{ 'is-transparent': settings.tickerTransparent }"
          @mouseenter="clearHoverTimer"
        >
          <button
            type="button"
            role="tab"
            class="ticker-signal-tab"
            :class="{ active: isSignalsView }"
            :aria-selected="isSignalsView"
            @mousedown.stop
            @click.stop="selectGroup(SIGNALS_GROUP_ID)"
          >
            重点<span v-if="focusItems.length" class="tabular-nums">({{ focusItems.length }})</span>
          </button>
          <div
            ref="groupTabsEl"
            class="ticker-group-tabs"
            :class="{ 'fade-left': canScrollTabsLeft, 'fade-right': canScrollTabsRight }"
            role="tablist"
            aria-label="切换自选分组"
            @scroll.passive="updateGroupTabsFade"
            @wheel="onGroupTabsWheel"
          >
            <button
              v-if="hasPositions"
              type="button"
              role="tab"
              class="ticker-pos-tab"
              :class="{ active: isPositionsView }"
              :aria-selected="isPositionsView"
              @mousedown.stop
              @click.stop="selectGroup(POSITIONS_GROUP_ID)"
            >
              <span>持仓</span>
            </button>
            <button
              v-for="g in watchlist.groups"
              :key="g.id"
              type="button"
              role="tab"
              class="ticker-group-tab"
              :class="{ active: activeGroupId === g.id }"
              :aria-selected="activeGroupId === g.id"
              @mousedown.stop
              @click.stop="selectGroup(g.id)"
            >
              <span class="group-tab-label">{{ g.name }}</span>
            </button>
          </div>
          <button
            type="button"
            class="ticker-sort-btn"
            :class="{ active: sortMode !== 'default', 'is-disabled': isSignalsView }"
            :title="sortButtonTitle"
            aria-label="排序方式"
            @mousedown.stop
            @click.stop="openSortMenu"
          >
            <ArrowUpDown :size="10" aria-hidden="true" />
            <span v-if="sortMode !== 'default'" class="sort-short">{{ TICKER_SORT_LABELS[sortMode].compact }}</span>
          </button>
          <span
            v-if="stockEntries.length > 0"
            class="ticker-group-count tabular-nums"
            :title="isStockOverflowing ? `共 ${stockEntries.length} 只，可上下滚动` : `共 ${stockEntries.length} 只`"
          >{{ stockEntries.length }}</span>
        </div>

        <!-- 自选列表区（按设定条数固定高度，切换分组窗口不跳动；内容超出时滚轮滚动） -->
        <div
          v-if="watchlist.items.length > 0 && watchlist.groups.length > 0"
          ref="stockListEl"
          class="ticker-stock-list"
          :class="{
            'is-scrollable': isStockOverflowing,
            'is-transparent': settings.tickerTransparent,
          }"
          :style="stockListStyle"
          @mouseenter="onStockListEnter"
          @mouseleave="onStockListLeave"
          @scroll.passive="onStockListScroll"
        >
          <div v-if="stockViewRows.length > 0" ref="stockInnerEl" class="ticker-stock-inner">
            <TickerItemRow
              v-for="row in stockViewRows"
              :key="row.item.key"
              :ticker-key="row.item.key"
              :name="row.item.name"
              :name-title="row.groupsTitle"
              :price-text="row.priceText"
              :has-price="row.item.price !== null"
              :change-pct-text="row.changePctText"
              :has-change-pct="row.item.changePct !== null"
              :tone="row.tone"
              :delta-text="row.deltaText"
              :delta-tone="row.deltaTone"
              :show-chart="showChart"
              :show-turnover-delta="showTurnoverDelta"
              :transparent="settings.tickerTransparent"
              :ma="row.ma"
              :focus-badge="row.focusBadge"
              :position="row.position"
              :position-title="row.position ? `持仓成本 ${row.position.costText} · 点击编辑成本，右键更多操作` : undefined"
              @mouseenter="onRowEnter(row.item)"
              @contextmenu="onRowContextMenu(row.item, $event)"
              @edit-position="openQuickPosition(row.item)"
            >
              <template #chart>
                <TickerSparkline
                  v-if="isStockActive(row.item.key)"
                  :code="row.item.code"
                  :market="row.item.market"
                  :chart-style="settings.tickerChartStyle"
                  :prev-close="row.item.prevClose"
                  :price="row.item.price"
                  :quote-time="row.item.quoteTime"
                />
                <span
                  v-else
                  class="sparkline-placeholder"
                  :style="sparklinePlaceholderStyle"
                  aria-hidden="true"
                />
              </template>
            </TickerItemRow>
          </div>
          <div v-else class="ticker-empty ticker-empty-centered">
            {{ emptyStockListText }}
          </div>
        </div>
        <div v-else-if="isSignalsView" class="ticker-empty">
          当前暂无重点关注标的
        </div>
        <div v-else-if="!showOverview && indexEntries.length === 0" class="ticker-empty">
          暂无自选
        </div>
        <div v-else-if="watchlist.groups.length > 0" class="ticker-empty">
          暂无自选
        </div>
      </template>
    </div>
  </div>
</template>

<style scoped>
.ticker-bar {
  width: 100%;
  height: 100%;
  background: transparent;
  user-select: none;
  cursor: grab;
  overflow: hidden;
  transition: background var(--transition-fast);
}
.ticker-bar:hover {
  background: rgba(255, 255, 255, 0.03);
}
.ticker-bar:focus:not(:focus-visible) {
  outline: none;
}
.ticker-bar:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: -2px;
}
.ticker-bar.is-transparent:hover {
  background: transparent;
}
.ticker-content {
  display: flex;
  flex-direction: column;
  justify-content: center;
  padding: var(--space-1) var(--space-2);
}

/* ── 顶部固定指数区 ── */
.ticker-indices {
  display: flex;
  flex-direction: column;
}
.ticker-indices.has-following {
  padding-bottom: 4px;
  margin-bottom: 4px;
  border-bottom: 1px solid var(--color-border-0);
}
.ticker-indices.is-transparent.has-following {
  border-bottom-color: rgba(128, 128, 128, 0.28);
}

/* ── 分组切换栏 ── */
.ticker-group-bar {
  display: flex;
  align-items: center;
  gap: 3px;
  margin-bottom: 3px;
  padding-bottom: 3px;
  border-bottom: 1px solid var(--color-border-0);
}
.ticker-group-bar.is-transparent {
  border-bottom-color: rgba(128, 128, 128, 0.24);
}
.ticker-signal-tab {
  --tab-sig-color: var(--color-text-tertiary);
  --tab-sig-bg: transparent;
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 2px;
  height: 17px;
  padding: 0 4px;
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: var(--tab-sig-bg);
  color: var(--tab-sig-color);
  font-family: var(--font-mono);
  font-size: 9.5px;
  font-weight: var(--font-weight-semibold);
  line-height: 15px;
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast), border-color var(--transition-fast);
}
.ticker-signal-tab:hover {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}
.ticker-signal-tab.active {
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
.ticker-pos-tab {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 3px;
  height: 17px;
  padding: 0 4px;
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-cost-line);
  font-family: var(--font-sans);
  font-size: 9.5px;
  font-weight: var(--font-weight-medium);
  line-height: 15px;
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast), border-color var(--transition-fast);
}
.ticker-pos-tab:hover {
  background: var(--color-bg-elevated);
}
.ticker-pos-tab.active {
  border-color: var(--color-cost-line);
  background: transparent;
  font-weight: var(--font-weight-semibold);
}
.ticker-group-tabs {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 2px;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  overscroll-behavior-x: contain;
}
.ticker-group-tabs::-webkit-scrollbar {
  display: none;
}
.ticker-group-tabs.fade-left {
  -webkit-mask-image: linear-gradient(to right, transparent 0, #000 12px, #000 100%);
  mask-image: linear-gradient(to right, transparent 0, #000 12px, #000 100%);
}
.ticker-group-tabs.fade-right {
  -webkit-mask-image: linear-gradient(to right, #000 0, #000 calc(100% - 12px), transparent 100%);
  mask-image: linear-gradient(to right, #000 0, #000 calc(100% - 12px), transparent 100%);
}
.ticker-group-tabs.fade-left.fade-right {
  -webkit-mask-image: linear-gradient(
    to right,
    transparent 0,
    #000 12px,
    #000 calc(100% - 12px),
    transparent 100%
  );
  mask-image: linear-gradient(
    to right,
    transparent 0,
    #000 12px,
    #000 calc(100% - 12px),
    transparent 100%
  );
}
.ticker-group-tab {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 17px;
  padding: 0 5px;
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
  font-size: 10px;
  line-height: 15px;
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast), opacity var(--transition-fast);
}
.ticker-group-tab:hover {
  color: var(--color-text-primary);
  background: var(--color-bg-elevated);
}
.ticker-group-tab.active {
  color: var(--color-accent);
  background: var(--color-accent-dim);
  font-weight: var(--font-weight-medium);
}
.ticker-sort-btn {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 1.5px;
  height: 17px;
  padding: 0 3px;
  border: 1px solid transparent;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
  font-size: 9.5px;
  line-height: 15px;
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast);
}
.ticker-sort-btn:hover:not(.is-disabled) {
  color: var(--color-text-primary);
  background: var(--color-bg-elevated);
}
.ticker-sort-btn.active {
  color: var(--color-accent);
  background: var(--color-accent-dim);
  font-weight: var(--font-weight-medium);
}
.ticker-sort-btn.is-disabled {
  opacity: 0.4;
  cursor: default;
}
.sort-short {
  font-size: 9px;
  line-height: 14px;
}
.ticker-group-count {
  flex-shrink: 0;
  padding-right: 1px;
  font-size: 9.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  line-height: 15px;
}

/* ── 自选滚动区（固定视口高度，内容超出时内部滚动） ── */
.ticker-stock-list {
  overflow-x: hidden;
  overflow-y: auto;
  overscroll-behavior-y: contain;
}
.ticker-stock-list.is-scrollable {
  /* 将滚动条和间距放进外层右侧留白，保持指数与个股等宽。 */
  margin-right: -6px;
  padding-right: 2px;
}
.ticker-stock-list::-webkit-scrollbar {
  width: 4px;
}
.ticker-stock-list::-webkit-scrollbar-track {
  background: transparent;
}
.ticker-stock-list::-webkit-scrollbar-thumb {
  background: var(--color-border-1);
  border-radius: 9999px;
}
.ticker-stock-list::-webkit-scrollbar-thumb:hover {
  background: var(--color-text-tertiary);
}
.ticker-stock-list.is-transparent::-webkit-scrollbar-thumb {
  background: rgba(128, 128, 128, 0.38);
}
.ticker-stock-inner {
  position: relative;
  display: flex;
  flex-direction: column;
}

.sparkline-placeholder {
  display: block;
  flex: none;
  pointer-events: none;
}

.ticker-empty {
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  text-align: center;
  width: 100%;
  padding: 2px 0;
}
.ticker-empty-centered {
  height: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 0;
}
.ticker-error-row {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-1);
  line-height: 1.4;
}
.ticker-error-text {
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  font-weight: var(--font-weight-medium);
  letter-spacing: 0.05em;
}
.ticker-retry-hint {
  color: var(--color-warning);
  font-size: 9px;
  opacity: 0.7;
}
</style>
