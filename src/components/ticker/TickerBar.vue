<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { ArrowUpDown, Check } from '@lucide/vue';

import { useQuoteStore } from '@/stores/quote';
import { useWatchlistStore } from '@/stores/watchlist';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import { useTickerWindowHeight } from '@/composables/useTickerWindowHeight';
import { useTickerOverview } from '@/composables/useTickerOverview';
import { useTickerTurnoverDelta } from '@/composables/useTickerTurnoverDelta';
import { useTickerNearbyMa } from '@/composables/useTickerNearbyMa';
import { useScrollEdgeFade } from '@/composables/useScrollEdgeFade';
import { formatPrice, getQuotePrecision } from '@/utils/format';
import type { WatchItem } from '@/types';
import {
  calcPositionPnlPct,
  formatV14StockBadge,
  formatV14Thermometer,
  formatV14TickerAction,
  formatTickerPositionDisplay,
  isStrategyEligible,
  supportsPosition,
  type CompactTickerBadge,
  type TickerPositionDisplay,
  type WatchSignalSubrow,
} from '@/utils/strategyFormat';
import { formatMaDistance } from '@/utils/nearbyMa';
import {
  buildTickerIndexEntries,
  buildTickerStockEntries,
  type TickerEntry,
} from '@/utils/tickerItems';
import {
  applyFrozenOrder,
  cycleTickerFieldSort,
  effectiveTickerSortMode,
  sortTickerItems,
  TICKER_SORT_LABELS,
  type TickerQuickSortField,
  type TickerSortMode,
} from '@/utils/tickerSort';
import { selectWatchFocusItems } from '@/utils/watchFocus';
import { useTickerStockList } from '@/composables/useTickerStockList';
import {
  TICKER_SIGNALS_GROUP_ID,
  resolveTickerGroupIdForMode,
} from '@/utils/tickerActiveGroup';
import MarketOverviewStrip from '@/components/market/MarketOverviewStrip.vue';
import TickerIndices from './TickerIndices.vue';
import TickerItemRow from './TickerItemRow.vue';
import type { TickerMaRowData } from '@/utils/nearbyMa';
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
useTickerWindowHeight(tickerContent, {
  ready: heightReady,
  widthMode: computed(() => settings.tickerWidthMode),
});

const showOverview = computed(
  () => heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value && settings.tickerShowOverview,
);
const { summary: marketSummary } = useTickerOverview(showOverview);

watch(showOverview, (visible) => {
  if (visible && !strategyStore.dashboard && !strategyStore.loading) {
    void strategyStore.fetchDashboard();
  }
}, { immediate: true });

const marketThermometer = computed(() => {
  const th = strategyStore.thermometer;
  if (!th) return null;
  return formatV14Thermometer(th);
});

const tickerV14Action = computed(() => {
  if (!heightReady.value || initFailed.value || retryHintVisible.value || openError.value) {
    return null;
  }
  return formatV14TickerAction(strategyStore.actionPlan);
});

function openStrategyInMain() {
  clearHoverTimer();
  void invoke('open_strategy_in_main', { code: null, market: null }).catch((e) => {
    console.warn('[TickerBar] open_strategy_in_main failed:', e);
  });
}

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

const indexSparklineSize = computed(() =>
  settings.tickerWidthMode === 'narrow'
    ? { width: 36, height: 16 }
    : { width: 42, height: 18 },
);

function stockSparklineSize(hasMeta: boolean) {
  if (settings.tickerWidthMode === 'comfort') {
    return { width: 40, height: 22 };
  }
  return hasMeta ? { width: 48, height: 18 } : { width: 38, height: 18 };
}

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

// ── 分组选择（独立于主界面，记住上次选中的实体分组或盯盘虚拟视图） ──

const SIGNALS_GROUP_ID = TICKER_SIGNALS_GROUP_ID;
const activeGroupId = ref(0);
const groupTabsEl = ref<HTMLElement | null>(null);
const {
  canScrollLeft: canScrollTabsLeft,
  canScrollRight: canScrollTabsRight,
  update: updateGroupTabsFade,
  scrollActiveIntoView: scrollActiveGroupTabIntoView,
} = useScrollEdgeFade(groupTabsEl, { activeSelector: '.ticker-group-tab.active', pad: 14 });
const positionsReady = ref(false);
const isWatchView = computed(() => activeGroupId.value === SIGNALS_GROUP_ID);
function groupIds(): number[] {
  return watchlist.groups.map((g) => g.id);
}

function resolveGroupIdForCurrentMode(current = activeGroupId.value): number {
  return resolveTickerGroupIdForMode({
    mode: settings.tickerGroupMode,
    saved: settings.tickerActiveGroupId,
    current,
    groupIds: groupIds(),
  });
}

const orderedGroupItems = computed(() => watchlist.groups.flatMap((g) => watchlist.itemsOfGroup(g.id)));
const watchFocusItems = computed<WatchItem[]>(() =>
  selectWatchFocusItems(
    [...orderedGroupItems.value, ...watchlist.items],
    (item) => `${item.market}:${item.code}`,
    (item) => {
      const pos = strategyStore.getPosition(item.code, item.market);
      return {
        hasAlert: strategyStore.getV14Alerts(item.code, item.market).length > 0,
        hasV14Tranche: Boolean(strategyStore.getV14Tranche(item.code, item.market)),
        hasPosition: Boolean(pos && pos.cost_price > 0),
      };
    },
  ),
);

watch(
  [
    () => watchlist.groups.map((g) => g.id).join(','),
    () => settings.tickerActiveGroupId,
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
    !isWatchView.value ||
    item.kind !== 'stock'
  ) {
    return undefined;
  }
  const found = watchlist.items.find((w) => w.code === item.code && w.market === item.market);
  if (!found) return undefined;
  const names = watchlist.groupsOf(found.id).map((g) => g.name);
  return names.length > 0 ? `所属分组：${names.join('、')}` : undefined;
}

// ── 顶部固定指数 + 当前分组（或盯盘）自选 ──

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
  position: settings.tickerSignalMode !== 'off',
}));

const sortMode = computed(() =>
  effectiveTickerSortMode(settings.tickerSortMode, sortAvailability.value),
);

const sortButtonTitle = computed(() => {
  if (sortMode.value !== 'default') {
    return `当前排序：${TICKER_SORT_LABELS[sortMode.value].menu}（点击切换）`;
  }
  return '排序方式：默认顺序（点击切换）';
});

function stockEntriesFor(items: WatchItem[]) {
  return buildTickerStockEntries({
    watchlistItems: items,
    getQuote: (code, market) => quoteStore.getQuote(code, market),
    excludeIndexCodes: indexEntries.value.map((e) => e.code),
  });
}

const watchEntries = computed(() => stockEntriesFor(watchFocusItems.value));
const watchTotalCount = computed(() => watchEntries.value.length);
const hasUrgentAlert = computed(() =>
  strategyStore.hasPendingAction
  || watchEntries.value.some((item) => strategyStore.getV14Alerts(item.code, item.market).length > 0),
);
const baseStockEntries = computed(() => (isWatchView.value
  ? watchEntries.value
  : stockEntriesFor(watchlist.itemsOfGroup(activeGroupId.value))));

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
  const sorted = sortTickerItems(baseStockEntries.value, mode, (e) => {
    const pos = settings.tickerSignalMode !== 'off' ? strategyStore.getPosition(e.code, e.market) : undefined;
    return {
      changePct: e.changePct,
      price: e.price,
      volumeRatio: mode.startsWith('volume') ? (deltaApi?.getVolumeRatio(e) ?? null) : null,
      maPeriod: mode.startsWith('ma_') ? (maApi?.getNearbyMa(e)?.ma.period ?? null) : null,
      positionPnlPct:
        mode.startsWith('position') && pos && pos.cost_price > 0
          ? calcPositionPnlPct(e.price, pos.cost_price)
          : null,
    };
  });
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

const sortMenuOpen = ref(false);
const sortAnchorRef = ref<HTMLElement | null>(null);

interface TickerSortOption {
  mode: TickerSortMode;
  label: string;
  disabled: boolean;
  hint?: string;
  dividerBefore?: boolean;
}

const sortMenuOptions = computed<TickerSortOption[]>(() => [
  { mode: 'default', label: '默认顺序', disabled: false },
  { mode: 'change_desc', label: '涨幅 ↓', disabled: false, dividerBefore: true },
  { mode: 'change_asc', label: '跌幅 ↓', disabled: false },
  { mode: 'price_desc', label: '现价 ↓', disabled: false, dividerBefore: true },
  { mode: 'price_asc', label: '现价 ↑', disabled: false },
  {
    mode: 'volume_desc',
    label: '放量 ↓',
    disabled: !sortAvailability.value.volume,
    hint: !sortAvailability.value.volume ? '未开启增缩量' : undefined,
    dividerBefore: true,
  },
  {
    mode: 'volume_asc',
    label: '缩量 ↑',
    disabled: !sortAvailability.value.volume,
    hint: !sortAvailability.value.volume ? '未开启增缩量' : undefined,
  },
  {
    mode: 'ma_desc',
    label: '均线 ↓',
    disabled: !sortAvailability.value.ma,
    hint: !sortAvailability.value.ma ? '未开启均线' : undefined,
    dividerBefore: true,
  },
  {
    mode: 'ma_asc',
    label: '均线 ↑',
    disabled: !sortAvailability.value.ma,
    hint: !sortAvailability.value.ma ? '未开启均线' : undefined,
  },
  {
    mode: 'position_desc',
    label: '持仓浮盈 ↓',
    disabled: !sortAvailability.value.position,
    hint: !sortAvailability.value.position ? '未开启持仓显示' : undefined,
    dividerBefore: true,
  },
  {
    mode: 'position_asc',
    label: '持仓浮亏 ↓',
    disabled: !sortAvailability.value.position,
    hint: !sortAvailability.value.position ? '未开启持仓显示' : undefined,
  },
]);

function toggleSortMenu() {
  if (initFailed.value) return;
  clearHoverTimer();
  if (!sortMenuOpen.value && (detailVisible.value || detailRequested)) {
    detailRequested = false;
    void invoke('hide_ticker_detail_now').catch(() => {});
  }
  sortMenuOpen.value = !sortMenuOpen.value;
}

function selectSortOption(opt: TickerSortOption) {
  if (opt.disabled) return;
  sortMenuOpen.value = false;
  void settings.setTickerSortMode(opt.mode);
}

function onSortDocPointerDown(e: PointerEvent) {
  if (!sortMenuOpen.value) return;
  if (sortAnchorRef.value?.contains(e.target as Node | null)) return;
  sortMenuOpen.value = false;
}

function onSortKeyDown(e: KeyboardEvent) {
  if (e.key === 'Escape' && sortMenuOpen.value) {
    e.preventDefault();
    sortMenuOpen.value = false;
  }
}

function toggleColumnSort(field: TickerQuickSortField) {
  if (initFailed.value) return;
  if (field === 'volume' && !sortAvailability.value.volume) return;
  clearHoverTimer();
  void settings.setTickerSortMode(cycleTickerFieldSort(sortMode.value, field));
}

// ── 自选滚动区固定高度（按设定条数 + 显示档位锁死，切换分组零跳动） ──

const {
  stockListEl, stockInnerEl, stockListFixedHeight, stockListStyle,
  indicesExpanded,
} = useTickerStockList(computed(() => indexEntries.value.length));

const emptyStockListText = computed(() => {
  if (isWatchView.value) return '当前暂无持仓或策略关注';
  return '当前分组暂无自选';
});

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
  const initialCount = Math.min(stockEntries.value.length, Math.ceil((stockListFixedHeight.value ?? 0) / 30) + 2);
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

  inner.querySelectorAll<HTMLElement>('.ticker-item[data-ticker-key]').forEach((el) => {
    visibilityObserver?.observe(el);
  });
}

function isStockActive(key: string): boolean {
  if (observedStockKeys.value.size === 0) return true;
  return observedStockKeys.value.has(key);
}

const activeStocks = computed(() => stockEntries.value.filter(item => isStockActive(item.key)));

const showChart = computed(
  () => heightReady.value && settings.tickerChartEnabled,
);

const showTurnoverDelta = computed(
  () => heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value && settings.tickerShowTurnoverDelta,
);
const deltaFetchEntries = computed(() => {
  const stocks = sortMode.value.startsWith('volume') ? baseStockEntries.value : activeStocks.value;
  return indicesExpanded.value && showTurnoverDelta.value ? [...indexEntries.value, ...stocks] : stocks;
});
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
  sortMode.value.startsWith('ma_') ? baseStockEntries.value : activeStocks.value,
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
  watchMode: boolean;
  watchSignal: WatchSignalSubrow | null;
  positionAlert: CompactTickerBadge | null;
  position: TickerPositionDisplay | null;
  focusBadge: CompactTickerBadge | null;
  hasMeta: boolean;
  groupsTitle?: string;
}

function buildRowViewModel(item: TickerEntry, isStockRow: boolean): TickerRowViewModel {
  const delta = showTurnoverDelta.value ? getDelta(item) : null;
  const maInfo = isStockRow ? getNearbyMa(item) : null;
  const watchMode = isStockRow && isWatchView.value;
  const showSignal = isStockRow && signalMode.value !== 'off';
  const position = showSignal ? getTickerPosition(item) : null;
  const compactBadge = showSignal
    ? formatV14StockBadge(
        strategyStore.getV14Tranche(item.code, item.market),
        strategyStore.getV14Alerts(item.code, item.market),
      )
    : null;
  const pct = item.changePct;
  const deltaText = delta?.text ?? '';
  const ma: TickerMaRowData | null = maInfo
    ? {
        label: maInfo.ma.label,
        priceText: formatMaPrice(item, maInfo.ma.value),
        distanceText: formatMaDistance(maInfo.distancePct, 1),
        side: maInfo.side,
        level: maInfo.level,
        colorIndex: maInfo.ma.colorIndex,
      }
    : null;
  return {
    item,
    priceText: formatItemPrice(item),
    changePctText: pct !== null ? `${pct >= 0 ? '+' : ''}${pct.toFixed(2)}%` : '',
    tone: pct !== null && pct >= 0 ? 'up' : 'down',
    deltaText,
    deltaTone: delta?.tone ?? '',
    ma,
    watchMode,
    position,
    positionAlert: watchMode && position && compactBadge?.tone === 'risk' ? compactBadge : null,
    watchSignal: null,
    focusBadge: compactBadge,
    hasMeta: Boolean(isStockRow && (position || ma || (showTurnoverDelta.value && deltaText))),
    groupsTitle: isStockRow ? stockGroupsTitle(item) : undefined,
  };
}

const indexViewRows = computed<TickerRowViewModel[]>(() =>
  indexEntries.value.map((item) => buildRowViewModel(item, false)),
);

const stockViewRows = computed<TickerRowViewModel[]>(() =>
  stockEntries.value.map((item) => buildRowViewModel(item, true)),
);

const isNarrowSingleSpark = computed(() =>
  settings.tickerWidthMode === 'narrow'
  && showChart.value
  && stockViewRows.value.length > 0
  && stockViewRows.value.every((r) => !r.hasMeta && !r.focusBadge && !r.positionAlert && !r.watchSignal),
);

const showColChart = computed(() =>
  (showChart.value && settings.tickerWidthMode === 'comfort') || isNarrowSingleSpark.value,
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
  const groupId = !isWatchView.value && activeGroupId.value > 0 ? activeGroupId.value : null;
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
    isWatchView,
    () => watchEntries.value.length,
    () => marketThermometer.value !== null,
    () => strategyStore.dashboard,
    () => strategyStore.positions,
    showTurnoverDelta,
    heightReady,
  ],
  async () => {
    await nextTick();
    rebuildVisibilityObserver();
  },
);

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
  registerListener('v14-updated', () => {
    void strategyStore.fetchDashboard();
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
    positionsReady.value = true;
    activeGroupId.value = resolveGroupIdForCurrentMode(0);
    startEventListeners();
    retryHintVisible.value = false;
    await nextTick();
    updateGroupTabsFade();
    scrollActiveGroupTabIntoView();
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
  document.addEventListener('pointerdown', onSortDocPointerDown, true);
  window.addEventListener('keydown', onSortKeyDown);
  void bootstrap(false);
});

onUnmounted(() => {
  disposed = true;
  document.removeEventListener('pointerdown', onSortDocPointerDown, true);
  window.removeEventListener('keydown', onSortKeyDown);
  clearHoverTimer();
  stopMouseTracking?.();
  clearOpenError();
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

function onBarEnter() {
  if (detailVisible.value || detailRequested) {
    void invoke('cancel_hide_ticker_detail').catch(() => {});
  }
}

function onBarLeave() {
  clearHoverTimer();
  frozenOrder.value = null;
  sortMenuOpen.value = false;
  if (detailVisible.value || detailRequested) {
    void invoke('schedule_hide_ticker_detail', { delayMs: HOVER_CLOSE_DELAY_MS }).catch(() => {});
  }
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
    @keydown.enter.self="handleClick"
    @keydown.space.self.prevent="handleClick"
    @mousedown="onMouseDown"
    @mouseenter="onBarEnter"
    @mouseleave="onBarLeave"
    @click="handleClick"
  >
    <div ref="tickerContent" class="ticker-content">
      <template v-if="initFailed">
        <div class="ticker-row ticker-error-row">
          <span class="ticker-error-text">QuantDesktop</span>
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
          @mouseleave="clearHoverTimer"
        />

        <!-- 仅在今日存在 V14 待执行指令或持仓突发排雷时出现，平时 0px 零打扰 -->
        <button
          v-if="tickerV14Action"
          type="button"
          class="ticker-v14-banner tabular-nums"
          :class="[`tone-${tickerV14Action.tone}`, { 'is-transparent': settings.tickerTransparent }]"
          aria-label="打开 V14 策略查看今日指令"
          @mousedown.stop
          @mouseenter="clearHoverTimer"
          @click.stop="openStrategyInMain"
        >
          <span class="tv14-badge">{{ tickerV14Action.badge }}</span>
          <span class="tv14-text">{{ tickerV14Action.text }}</span>
          <span class="tv14-count">{{ tickerV14Action.countText }} ›</span>
        </button>

        <TickerIndices
          v-if="indexEntries.length"
          v-model:expanded="indicesExpanded"
          :rows="indexEntries"
          @summary-enter="onRowEnter(indexEntries[$event])"
          @summary-leave="clearHoverTimer"
          @update:expanded="clearHoverTimer"
          @mouseenter="clearHoverTimer"
        >
          <TickerItemRow
            v-for="row in indexViewRows"
            :key="row.item.key"
            :width-mode="settings.tickerWidthMode"
            :is-index="true"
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
            @mouseleave="clearHoverTimer"
          >
            <template #chart>
              <TickerSparkline
                :code="row.item.code"
                :market="row.item.market"
                :chart-style="settings.tickerChartStyle"
                :prev-close="row.item.prevClose"
                :price="row.item.price"
                :quote-time="row.item.quoteTime"
                :width="indexSparklineSize.width"
                :height="indexSparklineSize.height"
              />
            </template>
          </TickerItemRow>
        </TickerIndices>

        <div
          v-if="watchlist.groups.length > 0"
          class="ticker-group-bar"
          :class="{ 'is-transparent': settings.tickerTransparent }"
          role="group"
          aria-label="行情分组与排序"
          @mouseenter="clearHoverTimer"
        >
          <button
            type="button"
            class="ticker-group-tab"
            :class="{ active: isWatchView }"
            :aria-pressed="isWatchView"
            @mousedown.stop
            @click.stop="selectGroup(SIGNALS_GROUP_ID)"
          >
            盯盘<span v-if="watchTotalCount" class="tab-count tabular-nums">{{ watchTotalCount }}</span>
            <span v-if="!isWatchView && hasUrgentAlert" class="urgent-dot" role="img" aria-label="持仓预警" />
          </button>
          <div
            ref="groupTabsEl"
            class="ticker-group-tabs qd-scroll-x"
            :class="{ 'fade-left': canScrollTabsLeft, 'fade-right': canScrollTabsRight }"
            @scroll.passive="updateGroupTabsFade"
            @wheel="onGroupTabsWheel"
          >
            <button
              v-for="g in watchlist.groups"
              :key="g.id"
              type="button"
              class="ticker-group-tab"
              :class="{ active: activeGroupId === g.id }"
              :aria-pressed="activeGroupId === g.id"
              @mousedown.stop
              @click.stop="selectGroup(g.id)"
            >
              <span class="group-tab-label">{{ g.name }}</span>
              <span class="tab-count tabular-nums">{{ g.watch_ids.length }}</span>
            </button>
          </div>
          <div ref="sortAnchorRef" class="ticker-sort-anchor">
            <button
              type="button"
              class="ticker-sort-btn"
              :class="{ active: sortMode !== 'default' || sortMenuOpen }"
              :aria-label="sortButtonTitle"
              :aria-expanded="sortMenuOpen"
              @mousedown.stop
              @click.stop="toggleSortMenu"
            >
              <ArrowUpDown v-if="settings.tickerWidthMode === 'narrow' || sortMode !== 'default'" :size="11" aria-hidden="true" />
              <span
                v-if="sortMode !== 'default' || settings.tickerWidthMode === 'comfort'"
                class="sort-short"
              >{{
                sortMode !== 'default'
                  ? (settings.tickerWidthMode === 'comfort' ? TICKER_SORT_LABELS[sortMode].short : TICKER_SORT_LABELS[sortMode].compact)
                  : '排序 ▾'
              }}</span>
            </button>

            <div
              v-if="sortMenuOpen"
              class="ticker-sort-menu"
              role="menu"
              @mousedown.stop
              @click.stop
              @mouseenter="clearHoverTimer"
            >
              <template v-for="opt in sortMenuOptions" :key="opt.mode">
                <div v-if="opt.dividerBefore" class="ticker-sort-sep" />
                <button
                  type="button"
                  role="menuitemradio"
                  class="ticker-sort-item"
                  :class="{ active: sortMode === opt.mode, disabled: opt.disabled }"
                  :aria-checked="sortMode === opt.mode"
                  :disabled="opt.disabled"
                  :title="opt.hint || opt.label"
                  @click.stop="selectSortOption(opt)"
                >
                  <span class="tsi-label">{{ opt.label }}</span>
                  <span v-if="opt.hint" class="tsi-hint">{{ opt.hint }}</span>
                  <Check v-else-if="sortMode === opt.mode" :size="11" class="tsi-check" aria-hidden="true" />
                </button>
              </template>
            </div>
          </div>
        </div>

        <div
          v-if="watchlist.items.length > 0 && watchlist.groups.length > 0 && stockViewRows.length > 0"
          class="ticker-col-header"
          :class="{
            'is-transparent': settings.tickerTransparent,
            'with-chart': showChart && settings.tickerWidthMode === 'comfort',
            'is-narrow': settings.tickerWidthMode === 'narrow',
            'with-narrow-spark': isNarrowSingleSpark,
          }"
        >
          <span class="ticker-col-left">
            <span>标的</span>
            <template v-if="showTurnoverDelta">
              <span class="col-sep">/</span>
              <button
                type="button"
                class="col-sort-btn"
                :class="{ active: sortMode === 'volume_desc' || sortMode === 'volume_asc' }"
                aria-label="按增缩量排序"
                @mousedown.stop
                @click.stop="toggleColumnSort('volume')"
              >增缩量<span class="col-sort-arrow">{{ sortMode === 'volume_desc' ? '↓' : sortMode === 'volume_asc' ? '↑' : '↕' }}</span></button>
            </template>
          </span>
          <span v-if="showColChart" class="ticker-col-chart">分时</span>
          <span class="ticker-col-right">
            <button
              type="button"
              class="col-sort-btn"
              :class="{ active: sortMode === 'price_desc' || sortMode === 'price_asc' }"
              aria-label="按现价排序"
              @mousedown.stop
              @click.stop="toggleColumnSort('price')"
            >现价<span class="col-sort-arrow">{{ sortMode === 'price_desc' ? '↓' : sortMode === 'price_asc' ? '↑' : '↕' }}</span></button>
            <span class="col-sep">/</span>
            <button
              type="button"
              class="col-sort-btn"
              :class="{ active: sortMode === 'change_desc' || sortMode === 'change_asc' }"
              aria-label="按涨跌幅排序"
              @mousedown.stop
              @click.stop="toggleColumnSort('change')"
            >涨跌幅<span class="col-sort-arrow">{{ sortMode === 'change_desc' ? '↓' : sortMode === 'change_asc' ? '↑' : '↕' }}</span></button>
          </span>
        </div>

        <!-- 自选列表区（按设定条数固定高度，切换分组窗口不跳动；内容超出时滚轮滚动） -->
        <div
          v-if="watchlist.items.length > 0 && watchlist.groups.length > 0"
          ref="stockListEl"
          class="ticker-stock-list"
          :class="{
            'is-transparent': settings.tickerTransparent,
          }"
          :style="stockListStyle"
          @mouseenter="onStockListEnter"
          @mouseleave="onStockListLeave"
          @scroll.passive="clearHoverTimer"
        >
          <div v-if="stockViewRows.length > 0" ref="stockInnerEl" class="ticker-stock-inner">
            <TickerItemRow
              v-for="row in stockViewRows"
              :key="row.item.key"
              :width-mode="settings.tickerWidthMode"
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
              :watch-mode="row.watchMode"
              :watch-signal="row.watchSignal"
              :position-alert="row.positionAlert"
              :position="row.position"
              :focus-badge="row.focusBadge"
              @mouseenter="onRowEnter(row.item)"
              @mouseleave="clearHoverTimer"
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
                  :width="stockSparklineSize(row.hasMeta).width"
                  :height="stockSparklineSize(row.hasMeta).height"
                />
                <span
                  v-else
                  class="sparkline-placeholder"
                  :style="{
                    width: `${stockSparklineSize(row.hasMeta).width}px`,
                    height: `${stockSparklineSize(row.hasMeta).height}px`,
                  }"
                  aria-hidden="true"
                />
              </template>
            </TickerItemRow>
          </div>
          <div v-else class="ticker-empty ticker-empty-centered">
            {{ emptyStockListText }}
          </div>
        </div>
        <div v-else-if="isWatchView" class="ticker-empty">
          当前暂无持仓或策略关注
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

<style scoped src="./watchSections.css"></style>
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

/* ── Conditional V14 Action Banner (Zero-clutter when idle) ── */
.ticker-v14-banner {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 5px;
  height: 23px;
  padding: 0 7px;
  margin-bottom: 4px;
  border-radius: 6px;
  border: 1px solid color-mix(in srgb, var(--color-accent) 26%, transparent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-family: var(--font-sans);
  font-size: 10.5px;
  text-align: left;
  cursor: pointer;
  transition: filter var(--transition-fast);
}
.ticker-v14-banner:hover {
  filter: brightness(1.08);
}
.ticker-v14-banner.tone-warn {
  border-color: var(--color-warning-border);
  background: var(--color-warning-bg);
  color: var(--color-warning);
}
.ticker-v14-banner.tone-danger {
  border-color: var(--color-error-border);
  background: var(--color-error-bg);
  color: var(--color-error);
}
.ticker-v14-banner.is-transparent {
  backdrop-filter: blur(4px);
}
.tv14-badge {
  flex-shrink: 0;
  padding: 0 4px;
  border-radius: 3px;
  background: currentColor;
  font-size: 9.5px;
  font-weight: 700;
  line-height: 14px;
  color: #fff;
}
.ticker-v14-banner.tone-info .tv14-badge { background: var(--color-accent); color: #fff; }
.ticker-v14-banner.tone-warn .tv14-badge { background: var(--color-warning); color: #fff; }
.ticker-v14-banner.tone-danger .tv14-badge { background: var(--color-error); color: #fff; }
.tv14-text {
  flex: 1;
  min-width: 0;
  color: var(--color-text-primary);
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.tv14-count {
  flex-shrink: 0;
  font-family: var(--font-mono);
  font-weight: 700;
  color: currentColor;
}
/* ── 分组切换栏 ── */
.ticker-group-tabs {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 2px;
  --qd-fade: 12px;
}
.ticker-sort-anchor {
  position: relative;
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
}
.ticker-sort-menu {
  position: absolute;
  top: calc(100% + 4px);
  right: 0;
  width: 158px;
  max-height: calc(100vh - 82px);
  overflow-y: auto;
  padding: 4px;
  border-radius: 9px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-1);
  box-shadow: var(--shadow-md);
  z-index: 60;
  display: flex;
  flex-direction: column;
  gap: 1px;
}
.ticker-sort-sep {
  height: 1px;
  background: var(--color-border-0);
  margin: 2px 4px;
}
.ticker-sort-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  width: 100%;
  padding: 4px 7px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11px;
  line-height: 1.3;
  text-align: left;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}
.ticker-sort-item:hover:not(:disabled) {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}
.ticker-sort-item.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}
.ticker-sort-item.disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.tsi-label {
  white-space: nowrap;
}
.tsi-hint {
  font-size: 9.5px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
}
.tsi-check {
  flex-shrink: 0;
  color: var(--color-accent);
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
.ticker-sort-btn:hover {
  color: var(--color-text-primary);
  background: var(--color-bg-elevated);
}
.ticker-sort-btn.active {
  color: var(--color-accent);
  background: var(--color-accent-dim);
  font-weight: var(--font-weight-medium);
}
.sort-short {
  font-size: 10px;
  line-height: 15px;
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
