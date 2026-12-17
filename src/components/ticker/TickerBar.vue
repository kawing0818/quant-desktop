<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { ArrowUpDown, X, Zap } from '@lucide/vue';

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
  calcPositionPnlPct,
  formatSignalAlertBanner,
  formatSignedPct,
  formatTickerSignal,
  isEligibleAShare,
  sortItemsByPosition,
  sortItemsBySignal,
  summarizeGroupSignals,
  supportsPosition,
  type GroupSignalSummary,
  type TickerSignalDisplay,
} from '@/utils/strategyFormat';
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
import { SPARKLINE_CANVAS_HEIGHT, SPARKLINE_CANVAS_WIDTH } from '@/utils/tickerSparkline';
import TickerSparkline from './TickerSparkline.vue';
import TickerOverviewStrip from './TickerOverviewStrip.vue';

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

/** 悬浮详情窗是否处于打开状态：已开时缩短切换标的重绘防抖。 */
const detailVisible = ref(false);
/** 首次建窗请求在途标记：建窗尚未广播 visible=true 前移出或拖拽也能正确取消弹出。 */
let detailRequested = false;
let hoverTimer: ReturnType<typeof setTimeout> | null = null;
let unlistenDatasource: UnlistenFn | null = null;
let unlistenWatchlist: UnlistenFn | null = null;
let unlistenSettings: UnlistenFn | null = null;
let unlistenDetailVis: UnlistenFn | null = null;
let unlistenSortSelected: UnlistenFn | null = null;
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

// ── 分组选择（独立于主界面，记住上次选中的实体分组；-1 为「买卖点」，-2 为自动聚合的「持仓」虚拟视图） ──

const SIGNALS_GROUP_ID = -1;
const POSITIONS_GROUP_ID = -2;
const activeGroupId = ref(0);
const groupTabsEl = ref<HTMLElement | null>(null);
const isSignalsView = computed(() => activeGroupId.value === SIGNALS_GROUP_ID);
const isPositionsView = computed(() => activeGroupId.value === POSITIONS_GROUP_ID);

function resolveInitialGroupId(): number {
  const saved = settings.tickerActiveGroupId;
  if (saved !== null && watchlist.groups.some((g) => g.id === saved)) {
    return saved;
  }
  if (watchlist.groups.some((g) => g.id === watchlist.defaultGroupId)) {
    return watchlist.defaultGroupId;
  }
  return watchlist.groups[0]?.id ?? 0;
}

const alertMode = computed(() => settings.tickerSignalAlertMode);
const unreadAlertKeys = computed(() => strategyStore.getUnreadAlertKeys(alertMode.value));
const recentAlertKeys = computed(() => strategyStore.getRecentAlertKeys(alertMode.value));

const orderedWatchItems = computed<WatchItem[]>(() => [
  ...watchlist.groups.flatMap((g) => watchlist.itemsOfGroup(g.id)),
  ...watchlist.items,
]);

const positionItems = computed<WatchItem[]>(() =>
  sortItemsByPosition(
    orderedWatchItems.value,
    (code, market) => {
      const pos = strategyStore.getPosition(code, market);
      return Boolean(pos && pos.cost_price > 0);
    },
    (code, market) => strategyStore.getSignal(code, market),
    recentAlertKeys.value,
  ),
);

const hasPositions = computed(() => positionItems.value.length > 0);

const positionSignalSummary = computed<GroupSignalSummary>(() =>
  summarizeGroupSignals(
    positionItems.value,
    (code, market) => strategyStore.getSignal(code, market),
  ),
);

watch(
  [() => watchlist.groups.map((g) => g.id).join(','), () => settings.tickerActiveGroupId, hasPositions],
  () => {
    if (activeGroupId.value === SIGNALS_GROUP_ID && watchlist.groups.length > 0) {
      return;
    }
    if (activeGroupId.value === POSITIONS_GROUP_ID && hasPositions.value && watchlist.groups.length > 0) {
      return;
    }
    if (
      activeGroupId.value <= 0 ||
      !watchlist.groups.some((g) => g.id === activeGroupId.value)
    ) {
      activeGroupId.value = resolveInitialGroupId();
    }
    void nextTick(scrollActiveGroupTabIntoView);
  },
  { immediate: true },
);

function scrollActiveGroupTabIntoView() {
  const container = groupTabsEl.value;
  if (!container) return;
  const active = container.querySelector<HTMLElement>('.ticker-group-tab.active');
  if (!active) return;
  const cRect = container.getBoundingClientRect();
  const tRect = active.getBoundingClientRect();
  if (tRect.left < cRect.left) {
    container.scrollLeft += tRect.left - cRect.left - 4;
  } else if (tRect.right > cRect.right) {
    container.scrollLeft += tRect.right - cRect.right + 4;
  }
}

function selectGroup(groupId: number) {
  if (activeGroupId.value === groupId) {
    if (groupId === SIGNALS_GROUP_ID) {
      strategyStore.markAlertsRead();
      if (stockListEl.value) stockListEl.value.scrollTop = 0;
    } else if (groupId === POSITIONS_GROUP_ID) {
      if (stockListEl.value) stockListEl.value.scrollTop = 0;
    }
    return;
  }
  clearHoverTimer();
  const wasSignals = activeGroupId.value === SIGNALS_GROUP_ID;
  activeGroupId.value = groupId;
  if (stockListEl.value) {
    stockListEl.value.scrollTop = 0;
  }
  if (groupId === SIGNALS_GROUP_ID) {
    strategyStore.markAlertsRead();
  } else {
    if (wasSignals) {
      strategyStore.clearRecentAlerts();
    }
    if (groupId > 0) {
      void settings.setTickerActiveGroupId(groupId);
    }
  }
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

// ── 跨分组买卖点汇总 & 盘中动态提醒 ──

const allSignalSummary = computed<GroupSignalSummary>(() =>
  summarizeGroupSignals(watchlist.items, (code, market) => strategyStore.getSignal(code, market)),
);

const groupSignalMap = computed<Map<number, GroupSignalSummary>>(() => {
  const map = new Map<number, GroupSignalSummary>();
  for (const g of watchlist.groups) {
    map.set(
      g.id,
      summarizeGroupSignals(
        watchlist.itemsOfGroup(g.id),
        (code, market) => strategyStore.getSignal(code, market),
      ),
    );
  }
  return map;
});

const alertBanner = computed(() => {
  if (!heightReady.value || initFailed.value || retryHintVisible.value || openError.value) {
    return null;
  }
  return formatSignalAlertBanner(strategyStore.getVisibleAlerts(alertMode.value));
});

const ALERT_AUTO_HIDE_MS = 18000;
const ALERT_RESUME_HIDE_MS = 5000;
let alertAutoHideTimer: ReturnType<typeof setTimeout> | null = null;
let alertBannerHovering = false;

function clearAlertAutoHide() {
  if (alertAutoHideTimer) {
    clearTimeout(alertAutoHideTimer);
    alertAutoHideTimer = null;
  }
}

function scheduleAlertAutoHide(delayMs: number) {
  clearAlertAutoHide();
  if (!alertBanner.value || alertBannerHovering) return;
  alertAutoHideTimer = setTimeout(() => {
    alertAutoHideTimer = null;
    if (!alertBannerHovering) {
      strategyStore.dismissAlerts();
    }
  }, delayMs);
}

watch(
  [() => strategyStore.lastAlertAt, () => alertBanner.value !== null],
  ([, visible]) => {
    if (visible) {
      scheduleAlertAutoHide(ALERT_AUTO_HIDE_MS);
    } else {
      clearAlertAutoHide();
    }
  },
);

function onAlertBannerEnter() {
  alertBannerHovering = true;
  clearAlertAutoHide();
  const primary = alertBanner.value?.primary;
  if (!primary) return;
  const q = quoteStore.getQuote(primary.code, primary.market);
  onRowEnter({
    key: `stock:${primary.market}:${primary.code}`,
    kind: 'stock',
    code: primary.code,
    market: primary.market,
    name: primary.name,
    price: q?.price ?? primary.current_price,
    change: q?.change ?? null,
    changePct: q?.change_pct ?? null,
    quoteTime: q?.timestamp,
    prevClose: q ? q.price - q.change : undefined,
  });
}

function onAlertBannerLeave() {
  alertBannerHovering = false;
  scheduleAlertAutoHide(ALERT_RESUME_HIDE_MS);
}

function openSignalsFromAlert() {
  clearAlertAutoHide();
  alertBannerHovering = false;
  selectGroup(SIGNALS_GROUP_ID);
}

function dismissAlertBanner() {
  clearAlertAutoHide();
  alertBannerHovering = false;
  strategyStore.dismissAlerts();
}

function isRecentAlertItem(item: TickerEntry): boolean {
  return item.kind === 'stock' && recentAlertKeys.value.has(`${item.market}:${item.code}`);
}

function stockGroupsTitle(item: TickerEntry): string | undefined {
  if ((!isSignalsView.value && !isPositionsView.value) || item.kind !== 'stock') return undefined;
  const found = watchlist.items.find((w) => w.code === item.code && w.market === item.market);
  if (!found) return undefined;
  const names = watchlist.groupsOf(found.id).map((g) => g.name);
  return names.length > 0 ? `所属分组：${names.join('、')}` : undefined;
}

// ── 顶部固定指数 + 当前分组（或跨分组买卖点 / 自动聚合持仓）自选 ──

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
  if (isSignalsView.value) return '买卖点视图固定按信号优先排序';
  if (sortMode.value !== 'default') {
    return `当前排序：${TICKER_SORT_LABELS[sortMode.value].menu}（点击切换）`;
  }
  return '排序方式：默认顺序（点击切换）';
});

const baseStockEntries = computed<TickerEntry[]>(() => {
  const sourceItems = isSignalsView.value
    ? sortItemsBySignal(
        watchlist.items,
        (code, market) => strategyStore.getSignal(code, market),
        recentAlertKeys.value,
      )
    : isPositionsView.value
      ? positionItems.value
      : watchlist.itemsOfGroup(activeGroupId.value);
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
    signalMode: settings.tickerSignalMode,
  });
});

const stockListStyle = computed(() =>
  stockListFixedHeight.value !== null
    ? { height: `${stockListFixedHeight.value}px` }
    : undefined,
);

const emptyStockListText = computed(() => {
  if (isSignalsView.value) return '当前暂无买卖点信号';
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

const effectiveSignalMode = computed(() =>
  isSignalsView.value && signalMode.value === 'off' ? 'active' : signalMode.value,
);

function getTickerSignal(item: TickerEntry): TickerSignalDisplay | null {
  if (item.kind !== 'stock' || effectiveSignalMode.value === 'off') return null;
  const sig = strategyStore.getSignal(item.code, item.market);
  return formatTickerSignal(sig, effectiveSignalMode.value);
}

interface TickerPositionDisplay {
  costText: string;
  pnlText: string;
  tone: 'up' | 'down' | 'flat';
}

function getTickerPosition(item: TickerEntry): TickerPositionDisplay | null {
  if (item.kind !== 'stock') return null;
  const pos = strategyStore.getPosition(item.code, item.market);
  if (!pos || !(pos.cost_price > 0)) return null;
  const precision = getQuotePrecision(item.code, item.price ?? pos.cost_price);
  const pnl = calcPositionPnlPct(item.price, pos.cost_price);
  const tone: 'up' | 'down' | 'flat' =
    pnl === null || Math.abs(pnl) < 1e-6 ? 'flat' : pnl > 0 ? 'up' : 'down';
  return {
    costText: pos.cost_price.toFixed(precision),
    pnlText: pnl !== null ? formatSignedPct(pnl, 1) : '--',
    tone,
  };
}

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

function onRowContextMenu(item: TickerEntry) {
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
      isEligibleAShare: isEligibleAShare(item.code, item.market),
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
    effectiveSignalMode,
    isSignalsView,
    isPositionsView,
    () => alertBanner.value !== null,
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

function formatMaDistance(pct: number): string {
  if (Math.abs(pct) < 0.005) return '0.00%';
  const sign = pct > 0 ? '+' : '';
  return `${sign}${pct.toFixed(2)}%`;
}

// ── 生命周期与事件监听 ──

onMounted(async () => {
  try {
    await settings.fetchSettings();
    // 主题不在这里应用：fetchSettings 填好设置表之后，store 里的解析链会把
    // `<html data-theme>` 与本窗口的原生同步一起带过去（见 stores/settings.ts）。
    settings.applyColorScheme(settings.colorScheme);
    await watchlist.fetchWatchlist();
    activeGroupId.value = resolveInitialGroupId();
    await quoteStore.startListening();
    await strategyStore.startListening({ full: false });
    startDatasourceListen();
    startWatchlistListener();
    startSettingsListen();
    startDetailVisListen();
    startSortSelectedListen();
    await nextTick();
    updateStockOverflow();
    rebuildVisibilityObserver();
    heightReady.value = true;
  } catch (e) {
    initFailed.value = true;
    // 失败态（错误行）也是终态，按它设窗口高度没问题
    heightReady.value = true;
    console.error('[TickerBar] init failed:', e);
  }
});

onUnmounted(() => {
  clearHoverTimer();
  clearAlertAutoHide();
  stopMouseTracking?.();
  clearOpenError();
  stockInnerObserver?.disconnect();
  stockInnerObserver = null;
  visibilityObserver?.disconnect();
  visibilityObserver = null;
  quoteStore.stopListening();
  strategyStore.stopListening();
  if (unlistenDatasource) unlistenDatasource();
  if (unlistenWatchlist) unlistenWatchlist();
  if (unlistenSettings) unlistenSettings();
  if (unlistenDetailVis) unlistenDetailVis();
  if (unlistenSortSelected) unlistenSortSelected();
});

function startWatchlistListener() {
  listen('watchlist-changed', () => {
    watchlist.fetchWatchlist().catch((e) => {
      console.error('[TickerBar] watchlist-changed refresh failed:', e);
    });
  }).then((unlisten) => {
    unlistenWatchlist = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen watchlist-changed:', e);
  });
}

function startSettingsListen() {
  listen<{ key: string; value: string }>('settings-changed', (event) => {
    settings.applyRemoteSetting(event.payload.key, event.payload.value);
  }).then((unlisten) => {
    unlistenSettings = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen settings-changed:', e);
  });
}

function startDatasourceListen() {
  listen<{ datasource: string }>('datasource-changed', (event) => {
    settings.activeDatasource = event.payload.datasource;
  }).then((unlisten) => {
    unlistenDatasource = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen datasource-changed:', e);
  });
}

function startDetailVisListen() {
  listen<boolean>('ticker-detail-visibility', (event) => {
    detailVisible.value = event.payload;
    if (!event.payload) detailRequested = false;
  }).then((unlisten) => {
    unlistenDetailVis = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen ticker-detail-visibility:', e);
  });
}

function startSortSelectedListen() {
  listen<string>('ticker-sort-selected', (event) => {
    const mode = parseTickerSortMode(event.payload);
    void settings.setTickerSortMode(mode);
  }).then((unlisten) => {
    unlistenSortSelected = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen ticker-sort-selected:', e);
  });
}

// ── 悬停详情浮窗 ──

function clearHoverTimer() {
  if (hoverTimer) {
    clearTimeout(hoverTimer);
    hoverTimer = null;
  }
}

function onRowEnter(item: TickerEntry) {
  if (!settings.tickerHoverDetail || isDragging || initFailed.value) return;
  clearHoverTimer();
  const delay = detailVisible.value ? HOVER_SWITCH_DELAY_MS : HOVER_OPEN_DELAY_MS;
  hoverTimer = setTimeout(() => {
    hoverTimer = null;
    if (isDragging || !settings.tickerHoverDetail) return;
    detailRequested = true;
    void invoke('show_ticker_detail', {
      target: {
        kind: item.kind,
        code: item.code,
        market: item.market,
        name: item.name,
      },
    }).catch((e) => {
      detailRequested = false;
      console.warn('[TickerBar] show_ticker_detail failed:', e);
    });
  }, delay);
}

function onOverviewEnter() {
  if (!settings.tickerHoverDetail || isDragging || initFailed.value) return;
  clearHoverTimer();
  const delay = detailVisible.value ? HOVER_SWITCH_DELAY_MS : HOVER_OPEN_DELAY_MS;
  hoverTimer = setTimeout(() => {
    hoverTimer = null;
    if (isDragging || !settings.tickerHoverDetail) return;
    detailRequested = true;
    void invoke('show_ticker_detail', {
      target: {
        kind: 'overview',
        code: 'overview',
        market: 'CN',
        name: '市场概览',
      },
    }).catch((e) => {
      detailRequested = false;
      console.warn('[TickerBar] show_ticker_detail(overview) failed:', e);
    });
  }, delay);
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
    if (unlistenDatasource) { unlistenDatasource(); unlistenDatasource = null; }
    if (unlistenWatchlist) { unlistenWatchlist(); unlistenWatchlist = null; }
    if (unlistenSettings) { unlistenSettings(); unlistenSettings = null; }
    if (unlistenDetailVis) { unlistenDetailVis(); unlistenDetailVis = null; }
    if (unlistenSortSelected) { unlistenSortSelected(); unlistenSortSelected = null; }
    quoteStore.stopListening();
    strategyStore.stopListening();

    initFailed.value = false;
    retryHintVisible.value = true;
    heightReady.value = false;
    try {
      await settings.fetchSettings();
      settings.applyColorScheme(settings.colorScheme);
      await watchlist.fetchWatchlist();
      activeGroupId.value = resolveInitialGroupId();
      await quoteStore.startListening();
      await strategyStore.startListening({ full: false });
      startDatasourceListen();
      startWatchlistListener();
      startSettingsListen();
      startDetailVisListen();
      startSortSelectedListen();
      retryHintVisible.value = false;
      await nextTick();
      updateStockOverflow();
      rebuildVisibilityObserver();
      heightReady.value = true;
    } catch (e) {
      initFailed.value = true;
      retryHintVisible.value = false;
      heightReady.value = true;
      console.error('[TickerBar] retry failed:', e);
    }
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
        <!-- 盘中新信号内联提醒条（悬停看双图、点击切入买卖点汇总、× 忽略） -->
        <div
          v-if="alertBanner"
          class="ticker-alert-banner tabular-nums"
          :class="[
            `sig-${alertBanner.tone}`,
            { 'is-transparent': settings.tickerTransparent },
          ]"
          role="status"
          aria-live="polite"
          :title="`${alertBanner.title}\n点击切入买卖点汇总，悬停预览双图`"
          @mousedown.stop
          @mouseenter="onAlertBannerEnter"
          @mouseleave="onAlertBannerLeave"
          @click.stop="openSignalsFromAlert"
        >
          <span class="alert-left">
            <Zap class="alert-icon" :size="10" aria-hidden="true" />
            <span class="alert-badge">{{ alertBanner.badge }}</span>
            <span class="alert-text">{{ alertBanner.text }}</span>
          </span>
          <span class="alert-actions">
            <span v-if="alertBanner.rightText" class="alert-right">{{ alertBanner.rightText }}</span>
            <button
              type="button"
              class="alert-close"
              aria-label="关闭提醒"
              title="关闭提醒"
              @mousedown.stop
              @click.stop="dismissAlertBanner"
            >
              <X :size="10" />
            </button>
          </span>
        </div>

        <TickerOverviewStrip
          v-if="showOverview"
          :summary="marketSummary"
          :transparent="settings.tickerTransparent"
          @mouseenter="onOverviewEnter"
        />

        <!-- 顶部固定指数区（指数不显示均线警示，保持紧凑单行） -->
        <div
          v-if="indexEntries.length > 0"
          class="ticker-indices"
          :class="{
            'is-transparent': settings.tickerTransparent,
            'has-following': watchlist.groups.length > 0,
          }"
        >
          <div
            v-for="item in indexEntries"
            :key="item.key"
            class="ticker-item"
            :class="{
              'with-chart': showChart,
              'is-transparent': settings.tickerTransparent,
            }"
            @mouseenter="onRowEnter(item)"
          >
            <div
              class="ticker-row"
              :class="{ 'with-chart': showChart, 'with-delta': showTurnoverDelta }"
            >
              <div class="ticker-text">
                <div class="ticker-name-row">
                  <span class="ticker-name">{{ item.name }}</span>
                  <span
                    v-if="showChart && showTurnoverDelta && getDelta(item)"
                    class="ticker-delta tabular-nums"
                    :class="getDelta(item)!.tone"
                  >{{ getDelta(item)!.text }}</span>
                </div>
                <span class="ticker-figures">
                  <span
                    v-if="item.price !== null"
                    class="ticker-price tabular-nums"
                    :class="item.changePct !== null && item.changePct >= 0 ? 'up' : 'down'"
                  >{{ formatItemPrice(item) }}</span>
                  <span v-else class="ticker-na">--</span>
                  <span
                    v-if="item.changePct !== null"
                    class="ticker-change tabular-nums"
                    :class="item.changePct >= 0 ? 'up' : 'down'"
                  >{{ item.changePct >= 0 ? '+' : '' }}{{ item.changePct.toFixed(2) }}%</span>
                  <span
                    v-if="!showChart && showTurnoverDelta && getDelta(item)"
                    class="ticker-delta compact-delta tabular-nums"
                    :class="getDelta(item)!.tone"
                  >{{ getDelta(item)!.text }}</span>
                </span>
              </div>
              <TickerSparkline
                v-if="showChart"
                :code="item.code"
                :market="item.market"
                :chart-style="settings.tickerChartStyle"
                :prev-close="item.prevClose"
                :price="item.price"
                :quote-time="item.quoteTime"
              />
            </div>
          </div>
        </div>

        <!-- 自选分组切换栏（左侧固定「⚡买卖点」与有持仓时自动出现的「持仓」聚合 Tab） -->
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
            :class="[
              `tone-${allSignalSummary.topTone}`,
              {
                active: isSignalsView,
                'has-signals': allSignalSummary.actionableCount > 0,
                'is-unread': unreadAlertKeys.size > 0,
              },
            ]"
            :aria-selected="isSignalsView"
            :title="
              allSignalSummary.actionableCount > 0
                ? `跨分组买卖点汇总：${allSignalSummary.tooltip}`
                : '跨分组买卖点汇总（当前暂无信号）'
            "
            @mousedown.stop
            @click.stop="selectGroup(SIGNALS_GROUP_ID)"
          >
            <Zap :size="10" class="signal-tab-icon" aria-hidden="true" />
            <span v-if="allSignalSummary.actionableCount > 0" class="tabular-nums">{{
              allSignalSummary.actionableCount
            }}</span>
          </button>
          <button
            v-if="hasPositions"
            type="button"
            role="tab"
            class="ticker-pos-tab"
            :class="{ active: isPositionsView }"
            :aria-selected="isPositionsView"
            :title="
              positionSignalSummary.actionableCount > 0
                ? `全部持仓（共 ${positionItems.length} 只，自动跨分组聚合）· ${positionSignalSummary.tooltip}`
                : `全部持仓（共 ${positionItems.length} 只，自动跨分组聚合）`
            "
            @mousedown.stop
            @click.stop="selectGroup(POSITIONS_GROUP_ID)"
          >
            <span>持仓</span>
            <span
              v-if="positionSignalSummary.actionableCount > 0"
              class="group-sig-dot"
              :class="`tone-${positionSignalSummary.topTone}`"
              aria-hidden="true"
            />
          </button>
          <div
            ref="groupTabsEl"
            class="ticker-group-tabs"
            role="tablist"
            aria-label="切换自选分组"
            @wheel="onGroupTabsWheel"
          >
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
              <span
                v-if="(groupSignalMap.get(g.id)?.actionableCount ?? 0) > 0"
                class="group-sig-dot"
                :class="`tone-${groupSignalMap.get(g.id)!.topTone}`"
                aria-hidden="true"
              />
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
            <ArrowUpDown :size="12" aria-hidden="true" />
            <span v-if="sortMode !== 'default'" class="sort-short">{{ TICKER_SORT_LABELS[sortMode].short }}</span>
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
          <div v-if="stockEntries.length > 0" ref="stockInnerEl" class="ticker-stock-inner">
            <div
              v-for="item in stockEntries"
              :key="item.key"
              :data-ticker-key="item.key"
              class="ticker-item"
              :class="{
                'with-chart': showChart,
                'with-ma': Boolean(getNearbyMa(item) || getTickerSignal(item) || getTickerPosition(item)),
                'is-transparent': settings.tickerTransparent,
              }"
              @mouseenter="onRowEnter(item)"
              @contextmenu.prevent.stop="onRowContextMenu(item)"
            >
              <div
                class="ticker-row"
                :class="{ 'with-chart': showChart, 'with-delta': showTurnoverDelta }"
              >
                <div class="ticker-text">
                  <div class="ticker-name-row">
                    <span class="ticker-name" :title="stockGroupsTitle(item)">{{ item.name }}</span>
                    <span
                      v-if="showChart && showTurnoverDelta && getDelta(item)"
                      class="ticker-delta tabular-nums"
                      :class="getDelta(item)!.tone"
                    >{{ getDelta(item)!.text }}</span>
                  </div>
                  <span class="ticker-figures">
                    <span
                      v-if="item.price !== null"
                      class="ticker-price tabular-nums"
                      :class="item.changePct !== null && item.changePct >= 0 ? 'up' : 'down'"
                    >{{ formatItemPrice(item) }}</span>
                    <span v-else class="ticker-na">--</span>
                    <span
                      v-if="item.changePct !== null"
                      class="ticker-change tabular-nums"
                      :class="item.changePct >= 0 ? 'up' : 'down'"
                    >{{ item.changePct >= 0 ? '+' : '' }}{{ item.changePct.toFixed(2) }}%</span>
                    <span
                      v-if="!showChart && showTurnoverDelta && getDelta(item)"
                      class="ticker-delta compact-delta tabular-nums"
                      :class="getDelta(item)!.tone"
                    >{{ getDelta(item)!.text }}</span>
                  </span>
                </div>
                <TickerSparkline
                  v-if="showChart && isStockActive(item.key)"
                  :code="item.code"
                  :market="item.market"
                  :chart-style="settings.tickerChartStyle"
                  :prev-close="item.prevClose"
                  :price="item.price"
                  :quote-time="item.quoteTime"
                />
                <span
                  v-else-if="showChart"
                  class="sparkline-placeholder"
                  :style="sparklinePlaceholderStyle"
                  aria-hidden="true"
                />
              </div>

              <div
                v-if="getNearbyMa(item)"
                class="ticker-ma-row tabular-nums"
                :class="[
                  `ma-lv-${getNearbyMa(item)!.level}`,
                  `ma-${getNearbyMa(item)!.side}`,
                  `ma-c-${getNearbyMa(item)!.ma.colorIndex}`,
                ]"
              >
                <span class="ma-left">
                  <span class="ma-bar" aria-hidden="true" />
                  <span class="ma-name">{{ getNearbyMa(item)!.ma.label }}</span>
                  <span class="ma-price">{{ formatMaPrice(item, getNearbyMa(item)!.ma.value) }}</span>
                </span>
                <span class="ma-pill">
                  <span class="ma-dist">{{ formatMaDistance(getNearbyMa(item)!.distancePct) }}</span>
                </span>
              </div>

              <div
                v-if="getTickerSignal(item)"
                class="ticker-signal-row tabular-nums"
                :class="[
                  `sig-${getTickerSignal(item)!.tone}`,
                  { 'sig-strong': getTickerSignal(item)!.strong },
                ]"
                :title="getTickerSignal(item)!.title"
              >
                <span class="sig-left">
                  <span class="sig-dot" aria-hidden="true" />
                  <span v-if="isRecentAlertItem(item)" class="sig-new">新</span>
                  <span class="sig-badge">{{ getTickerSignal(item)!.badge }}</span>
                  <span v-if="getTickerSignal(item)!.meta" class="sig-meta">{{ getTickerSignal(item)!.meta }}</span>
                </span>
                <span v-if="getTickerSignal(item)!.rightText" class="sig-right">
                  {{ getTickerSignal(item)!.rightText }}
                </span>
              </div>

              <button
                v-if="getTickerPosition(item)"
                type="button"
                class="ticker-pos-row tabular-nums"
                :title="`持仓成本 ${getTickerPosition(item)!.costText} · 点击编辑成本，右键更多操作`"
                @mousedown.left.stop="openQuickPosition(item)"
                @click.stop
              >
                <span class="pos-left">
                  <span class="pos-bar" aria-hidden="true" />
                  <span class="pos-tag">持仓</span>
                  <span class="pos-cost">{{ getTickerPosition(item)!.costText }}</span>
                </span>
                <span class="pos-pnl" :class="getTickerPosition(item)!.tone">
                  {{ getTickerPosition(item)!.pnlText }}
                </span>
              </button>
            </div>
          </div>
          <div v-else class="ticker-empty ticker-empty-centered">
            {{ emptyStockListText }}
          </div>
        </div>
        <div v-else-if="isSignalsView" class="ticker-empty">
          当前暂无买卖点信号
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

/* ── 盘中新信号内联提醒条 ── */
.ticker-alert-banner {
  --alert-color: var(--color-up);
  --alert-bg: var(--color-up-bg);
  --alert-border: color-mix(in srgb, var(--color-up) 36%, transparent);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 4px;
  margin-bottom: 4px;
  padding: 3px 4px 3px 5px;
  border-radius: 4px;
  border: 1px solid var(--alert-border);
  background: var(--alert-bg);
  color: var(--color-text-primary);
  font-size: 10px;
  line-height: 1.3;
  cursor: pointer;
  animation: ticker-alert-in 0.22s ease-out;
  transition: filter var(--transition-fast), border-color var(--transition-fast);
}
.ticker-alert-banner:hover {
  filter: brightness(1.06);
}
.ticker-alert-banner.is-transparent {
  background: color-mix(in srgb, var(--color-bg-surface) 78%, var(--alert-bg));
  backdrop-filter: blur(4px);
}
.ticker-alert-banner.sig-buy {
  --alert-color: var(--color-up);
  --alert-bg: var(--color-up-bg);
  --alert-border: color-mix(in srgb, var(--color-up) 42%, transparent);
}
.ticker-alert-banner.sig-sell,
.ticker-alert-banner.sig-stop {
  --alert-color: var(--color-down);
  --alert-bg: var(--color-down-bg);
  --alert-border: color-mix(in srgb, var(--color-down) 42%, transparent);
}
.ticker-alert-banner.sig-watch {
  --alert-color: var(--color-warning);
  --alert-bg: color-mix(in srgb, var(--color-warning) 16%, transparent);
  --alert-border: color-mix(in srgb, var(--color-warning) 42%, transparent);
}
.alert-left {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  min-width: 0;
  flex: 1;
}
.alert-icon {
  flex-shrink: 0;
  color: var(--alert-color);
}
.alert-badge {
  flex-shrink: 0;
  padding: 0 3px;
  border-radius: 2px;
  background: var(--alert-color);
  color: #ffffff;
  font-family: var(--font-sans);
  font-size: 9px;
  font-weight: var(--font-weight-semibold);
  line-height: 14px;
}
.alert-text {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  color: var(--color-text-primary);
}
.alert-actions {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-shrink: 0;
}
.alert-right {
  font-family: var(--font-mono);
  font-size: 9px;
  font-weight: var(--font-weight-semibold);
  color: var(--alert-color);
  white-space: nowrap;
}
.alert-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 14px;
  height: 14px;
  padding: 0;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast);
}
.alert-close:hover {
  color: var(--color-text-primary);
  background: rgba(128, 128, 128, 0.2);
}

@keyframes ticker-alert-in {
  from {
    opacity: 0;
    transform: translateY(-3px);
  }
  to {
    opacity: 1;
    transform: translateY(0);
  }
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
.ticker-signal-tab.has-signals.tone-buy {
  --tab-sig-color: var(--color-up);
  --tab-sig-bg: var(--color-up-bg);
}
.ticker-signal-tab.has-signals.tone-sell,
.ticker-signal-tab.has-signals.tone-stop {
  --tab-sig-color: var(--color-down);
  --tab-sig-bg: var(--color-down-bg);
}
.ticker-signal-tab.has-signals.tone-watch {
  --tab-sig-color: var(--color-warning);
  --tab-sig-bg: color-mix(in srgb, var(--color-warning) 14%, transparent);
}
.ticker-signal-tab.active {
  border-color: var(--tab-sig-color);
  color: var(--tab-sig-color);
  background: var(--tab-sig-bg);
}
.ticker-signal-tab.active:not(.has-signals) {
  --tab-sig-color: var(--color-accent);
  --tab-sig-bg: var(--color-accent-dim);
  border-color: transparent;
}
.ticker-signal-tab.is-unread {
  animation: signal-tab-pulse 1.6s ease-in-out infinite;
}
.signal-tab-icon {
  flex-shrink: 0;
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
@keyframes signal-tab-pulse {
  0%, 100% {
    box-shadow: 0 0 0 0 color-mix(in srgb, var(--tab-sig-color) 45%, transparent);
  }
  50% {
    box-shadow: 0 0 0 2.5px color-mix(in srgb, var(--tab-sig-color) 0%, transparent);
  }
}
@media (prefers-reduced-motion: reduce) {
  .ticker-alert-banner,
  .ticker-signal-tab.is-unread {
    animation: none;
  }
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
  transition: color var(--transition-fast), background var(--transition-fast);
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
.group-sig-dot {
  width: 4.5px;
  height: 4.5px;
  border-radius: 9999px;
  flex-shrink: 0;
}
.group-sig-dot.tone-buy {
  background: var(--color-up);
}
.group-sig-dot.tone-sell,
.group-sig-dot.tone-stop {
  background: var(--color-down);
}
.group-sig-dot.tone-watch {
  background: var(--color-warning);
}
.ticker-sort-btn {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 2px;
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

.ticker-item {
  display: flex;
  flex-direction: column;
}
.ticker-item.with-chart + .ticker-item.with-chart {
  margin-top: var(--space-1);
}
/* 带均线副行时，标与标之间补一条极淡分隔线，让均线明确归属到上方那只股票 */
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
.ticker-row {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  line-height: 1.4;
}
.ticker-row.with-chart {
  gap: var(--space-2);
}

/* ── 最近日线均线副行：左侧均线本色，右侧正红负绿 + 上/下边框（无底纹），两级分层 ── */
.ticker-ma-row {
  --ma-color: var(--color-text-secondary);
  --ma-dist-color: var(--color-text-tertiary);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  margin-top: 1px;
  padding: 2px 0 0;
  font-size: 9.5px;
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}

/* 左侧均线本色槽（与 K 线主图 / 分时图 lineColors 顺序一致：MA5/10/20/30/60/120） */
.ticker-ma-row.ma-c-0 { --ma-color: var(--color-ma-5); }
.ticker-ma-row.ma-c-1 { --ma-color: var(--color-ma-10); }
.ticker-ma-row.ma-c-2 { --ma-color: var(--color-ma-20); }
.ticker-ma-row.ma-c-3 { --ma-color: var(--color-ma-30); }
.ticker-ma-row.ma-c-4 { --ma-color: var(--color-ma-60); }
.ticker-ma-row.ma-c-5 { --ma-color: var(--color-ma-120); }

/* 右侧乖离率沿用股票涨跌语义色：线上为正（--color-up）、线下为负（--color-down） */
.ticker-ma-row.ma-resistance {
  --ma-dist-color: var(--color-down);
}
.ticker-ma-row.ma-support {
  --ma-dist-color: var(--color-up);
}

.ma-left {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  color: var(--color-text-secondary);
}
/* 与信号圆点共用 5px 槽、竖条贴左：三行文字起点才能对齐 */
.ma-bar {
  --mark: var(--ma-color);
  width: 5px;
  height: 9px;
  flex-shrink: 0;
  position: relative;
}
.ma-bar::before {
  content: "";
  position: absolute;
  left: 0;
  top: 0;
  width: 2.5px;
  height: 9px;
  border-radius: 1px;
  background: var(--mark);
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
  line-height: 13px;
  transition: color var(--transition-fast), border-color var(--transition-fast), opacity var(--transition-fast);
}

/* L1（常规，未触线）：柔和均线色 + 常规字重 + 1px 虚线上/下边框（线下上边、线上底边） */
.ticker-ma-row.ma-lv-1 .ma-bar {
  opacity: 0.52;
}
.ticker-ma-row.ma-lv-1 .ma-name {
  opacity: 0.78;
}
.ticker-ma-row.ma-lv-1 .ma-price {
  color: var(--color-text-secondary);
}
.ticker-ma-row.ma-lv-1 .ma-pill {
  opacity: 0.78;
}
.ticker-ma-row.ma-lv-1.ma-resistance .ma-pill {
  border-top: 1px dashed var(--ma-dist-color);
}
.ticker-ma-row.ma-lv-1.ma-support .ma-pill {
  border-bottom: 1px dashed var(--ma-dist-color);
}

/* L2（触线，阈值半值内）：满饱和均线本色 + 主色半粗均线价 + 2px 实线上/下边框加粗数字（无底纹） */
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
  padding: 1px 0 0;
  border-top: 2px solid var(--ma-dist-color);
}
.ticker-ma-row.ma-lv-2.ma-support .ma-pill {
  padding: 0 0 1px;
  border-bottom: 2px solid var(--ma-dist-color);
}

/* ── 实时买卖点信号副行（仅 A 股个股，220px 宽紧凑排版） ── */
/* 水平 padding 与均线行、持仓行同为 0。3px 是底色圆角的内边距，临买没有底色时会把圆点单独缩进。 */
.ticker-signal-row {
  --sig-color: var(--color-text-tertiary);
  --sig-bg: transparent;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  margin-top: 1px;
  padding: 1px 0;
  border-radius: 3px;
  background: var(--sig-bg);
  font-size: 9.5px;
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}
.ticker-signal-row.sig-buy {
  --sig-color: var(--color-up);
}
.ticker-signal-row.sig-buy.sig-strong {
  --sig-bg: var(--color-up-bg);
}
.ticker-signal-row.sig-watch {
  --sig-color: var(--color-warning);
}
.ticker-signal-row.sig-sell,
.ticker-signal-row.sig-stop {
  --sig-color: var(--color-down);
}
.ticker-signal-row.sig-sell.sig-strong,
.ticker-signal-row.sig-stop.sig-strong {
  --sig-bg: var(--color-down-bg);
}
.ticker-signal-row.sig-hold {
  --sig-color: var(--color-accent);
}
.ticker-signal-row.sig-neutral {
  --sig-color: var(--color-text-tertiary);
}
.sig-left {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
}
.sig-dot {
  width: 5px;
  height: 5px;
  border-radius: 9999px;
  background: var(--sig-color);
  flex-shrink: 0;
}
.sig-badge {
  color: var(--sig-color);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-semibold);
}
.sig-new {
  flex-shrink: 0;
  padding: 0 2.5px;
  border-radius: 2px;
  background: var(--sig-color);
  color: #ffffff;
  font-family: var(--font-sans);
  font-size: 8.5px;
  font-weight: var(--font-weight-semibold);
  line-height: 12px;
}
.sig-meta {
  color: var(--color-text-secondary);
  font-size: 9px;
}
.sig-right {
  flex-shrink: 0;
  color: var(--color-text-secondary);
  font-size: 9px;
}
.ticker-signal-row.sig-strong .sig-right {
  color: var(--sig-color);
  font-weight: var(--font-weight-semibold);
}

/* ── 持仓成本与实时盈亏副行（支持个股与 ETF/LOF，点击直达快捷编辑） ── */
.ticker-pos-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  width: 100%;
  margin-top: 1px;
  padding: 1px 0;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 9.5px;
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
  cursor: pointer;
  text-align: left;
  transition: background var(--transition-fast);
}
.ticker-pos-row:hover {
  background: var(--color-bg-elevated);
}
.pos-left {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
}
.pos-bar {
  --mark: var(--color-cost-line);
  width: 5px;
  height: 9px;
  flex-shrink: 0;
  position: relative;
}
.pos-bar::before {
  content: "";
  position: absolute;
  left: 0;
  top: 0;
  width: 2.5px;
  height: 9px;
  border-radius: 1px;
  background: var(--mark);
}
.pos-tag {
  color: var(--color-cost-line);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-semibold);
}
.pos-cost {
  color: var(--color-text-primary);
}
.pos-pnl {
  flex-shrink: 0;
  font-weight: var(--font-weight-semibold);
}
.pos-pnl.up { color: var(--color-up); }
.pos-pnl.down { color: var(--color-down); }
.pos-pnl.flat { color: var(--color-text-secondary); }
.ticker-text {
  display: contents;
}
.ticker-name-row {
  display: contents;
}
.ticker-row.with-chart .ticker-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  flex: 1;
  min-width: 0;
}
.ticker-row.with-chart .ticker-name-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 4px;
  width: 100%;
  min-width: 0;
}
.ticker-delta {
  flex-shrink: 0;
  font-size: 10px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
  text-align: right;
  white-space: nowrap;
}
.ticker-delta.compact-delta {
  min-width: 36px;
}
.ticker-row.with-delta:not(.with-chart) .ticker-change {
  width: 42px;
}
.ticker-figures {
  display: flex;
  align-items: baseline;
  gap: var(--space-1);
  flex-shrink: 0;
}
.ticker-name {
  flex: 1;
  min-width: 0;
  color: var(--color-text-primary);
  font-size: var(--text-xs);
  font-weight: var(--font-weight-medium);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.ticker-row.with-chart .ticker-name {
  flex: 0 1 auto;
  line-height: 1.3;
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
  width: 48px;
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
  justify-content: center;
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
