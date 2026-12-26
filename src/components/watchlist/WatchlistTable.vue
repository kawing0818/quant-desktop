<script setup lang="ts">
import {
  computed,
  defineAsyncComponent,
  defineComponent,
  h,
  inject,
  nextTick,
  onMounted,
  onUnmounted,
  ref,
  watch,
  type Component,
} from 'vue';
import { NButton, NDropdown, useMessage } from 'naive-ui';
import type { DropdownOption } from 'naive-ui';
import { useWatchlistStore } from '@/stores/watchlist';
import { useQuoteStore } from '@/stores/quote';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import type { BatchGroupAction, BatchGroupResult, WatchItem } from '@/types';
import {
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  ArrowUpToLine,
  Check,
  ChevronDown,
  Columns2,
  FolderInput,
  FolderMinus,
  FolderPlus,
  Inbox,
  ListChecks,
  Maximize2,
  Minus,
  Plus,
  Trash2,
  Upload,
  Wallet,
  X,
} from '@lucide/vue';
import {
  formatAmount,
  formatPrice,
  formatCode,
  cnCategory,
  getQuotePrecision,
} from '@/utils/format';
import { columnLabel, type ColumnKey } from '@/utils/prefs';
import {
  computeBatchRemoveFromGroupPreview,
  formatBatchGroupFeedback,
  pruneSelectionToVisible,
  resolveDragWatchIds,
  toggleBatchSelection,
  WATCH_DRAG_MIME,
} from '@/utils/watchGroups';
import { reorderByDrop, useDragReorder } from '@/composables/useDragReorder';
import { useTickerTurnoverDelta } from '@/composables/useTickerTurnoverDelta';
import { useTickerNearbyMa } from '@/composables/useTickerNearbyMa';
import { buildTickerStockEntries, type TickerEntry } from '@/utils/tickerItems';
import { formatMaDistance } from '@/utils/nearbyMa';
import {
  cycleTickerFieldSort,
  effectiveTickerSortMode,
  sortTickerItems,
  TICKER_SORT_LABELS,
  type TickerQuickSortField,
  type TickerSortMode,
} from '@/utils/tickerSort';
import { selectWatchFocusItems } from '@/utils/watchFocus';
import {
  calcPositionPnlPct,
  formatSignedPct,
  formatV14StockBadge,
  sortItemsByPosition,
  supportsPosition,
} from '@/utils/strategyFormat';
import ConfirmDialog from '@/components/common/ConfirmDialog.vue';
import TickerSparkline from '@/components/ticker/TickerSparkline.vue';
import AddStockDialog from './AddStockDialog.vue';
import ImportWatchlistDialog from './ImportWatchlistDialog.vue';
import PositionDialog, { type PositionDialogTarget } from './PositionDialog.vue';
import GroupTabs from './GroupTabs.vue';
import MarketTag from './MarketTag.vue';
import BatchActionBar from './BatchActionBar.vue';
import BatchDeleteDialog from './BatchDeleteDialog.vue';
import DetailLoading from '@/components/detail/DetailLoading.vue';
import { prefetchWhenIdle } from '@/utils/prefetch';
import { CLEAR_INDEX_DETAIL_KEY } from '@/utils/keys';

/**
 * 详情面板懒加载：它（经 KLineChart）把 klinecharts 整包带进来，约 235KB，
 * 只在点开某一行或分栏右区挂载时才加载。空闲时预取，避免首次切换等 chunk。
 */
const loadStockDetail = () => import('@/components/detail/StockDetail.vue');

const StockDetail = defineAsyncComponent({
  loader: loadStockDetail,
  loadingComponent: defineComponent({
    render: () => h(DetailLoading, { variant: 'stock' }),
  }),
  delay: 120,
});

const emit = defineEmits<{
  'open-strategy': [];
}>();

const watchlist = useWatchlistStore();
const quoteStore = useQuoteStore();
const settings = useSettingsStore();
const strategyStore = useStrategyStore();
const message = useMessage();

const rootEl = ref<HTMLElement | null>(null);
const streamEl = ref<HTMLElement | null>(null);
const fullTableWrapEl = ref<HTMLElement | null>(null);
const showAddDialog = ref(false);
const showImportDialog = ref(false);
const showPositionDialog = ref(false);
const positionTarget = ref<PositionDialogTarget | null>(null);

/** 默认左右分栏（Master-Detail），支持一键切换全宽表格视图 */
const masterDetail = ref(true);

const WATCHLIST_COLLAPSED_KEY = 'qd_desktop_watchlist_collapsed';
function loadWatchlistCollapsed(): boolean {
  try {
    return localStorage.getItem(WATCHLIST_COLLAPSED_KEY) === '1';
  } catch {
    return false;
  }
}
const listCollapsed = ref<boolean>(loadWatchlistCollapsed());
function toggleListCollapsed() {
  listCollapsed.value = !listCollapsed.value;
  try {
    localStorage.setItem(WATCHLIST_COLLAPSED_KEY, listCollapsed.value ? '1' : '0');
  } catch {
    // ignore storage errors
  }
}

const indexDetailCoord = inject<{
  clearIndexDetail: () => void;
  registerClearStockFn?: (fn: () => void) => void;
} | undefined>(CLEAR_INDEX_DETAIL_KEY);

function openPositionFor(row: WatchItem) {
  positionTarget.value = { code: row.code, market: row.market, name: row.name };
  showPositionDialog.value = true;
}

function openPositionByCode(code: string, marketStr: string, name: string) {
  const found = watchlist.items.find((w) => w.code === code && w.market === marketStr);
  positionTarget.value = { code, market: marketStr, name: found?.name || name };
  showPositionDialog.value = true;
}

const selectedRow = ref<WatchItem | null>(null);
const effectiveListCollapsed = computed(
  () => masterDetail.value && listCollapsed.value && selectedRow.value !== null,
);
const isWatchView = ref(false);
const isVirtualView = computed(() => isWatchView.value);

const orderedWatchItems = computed<WatchItem[]>(() => [
  ...watchlist.groups.flatMap((g) => watchlist.itemsOfGroup(g.id)),
  ...watchlist.items,
]);

function v14ItemBadge(row: WatchItem) {
  return formatV14StockBadge(
    strategyStore.getV14Tranche(row.code, row.market),
    strategyStore.getV14Alerts(row.code, row.market),
  );
}

function v14PriorityScore(row: WatchItem): number {
  const alerts = strategyStore.getV14Alerts(row.code, row.market);
  if (alerts.length > 0) return 1000;
  const tranche = strategyStore.getV14Tranche(row.code, row.market);
  if (tranche) return 500;
  const pos = strategyStore.getPosition(row.code, row.market);
  if (pos && pos.cost_price > 0) return 100;
  return 0;
}

const watchFocusItems = computed<WatchItem[]>(() =>
  selectWatchFocusItems(
    orderedWatchItems.value,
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

const hasUrgentFocusAlert = computed(() =>
  strategyStore.hasPendingAction
  || watchlist.items.some((item) => strategyStore.getV14Alerts(item.code, item.market).length > 0),
);

const positionItems = computed<WatchItem[]>(() =>
  sortItemsByPosition(
    orderedWatchItems.value,
    (code, mkt) => {
      const pos = strategyStore.getPosition(code, mkt);
      return Boolean(pos && pos.cost_price > 0);
    },
  ),
);

const hasPositions = computed(() => positionItems.value.length > 0);

const portfolioStats = computed(() => {
  let gainCount = 0;
  let lossCount = 0;
  let alertCount = 0;
  let pnlSum = 0;
  let pnlCount = 0;
  let totalCost = 0;
  let totalVal = 0;
  for (const item of positionItems.value) {
    const pos = strategyStore.getPosition(item.code, item.market);
    const q = quoteStore.getQuote(item.code, item.market);
    if (strategyStore.getV14Alerts(item.code, item.market).length > 0) alertCount += 1;
    const pnl = calcPositionPnlPct(q?.price, pos?.cost_price);
    if (pnl !== null) {
      pnlSum += pnl;
      pnlCount += 1;
      if (pnl > 0) gainCount += 1;
      else if (pnl < 0) lossCount += 1;
      if (q?.price && pos?.cost_price && pos.quantity && pos.quantity > 0) {
        totalCost += pos.cost_price * pos.quantity;
        totalVal += q.price * pos.quantity;
      }
    }
  }
  const weightedPnl = totalCost > 0 ? ((totalVal - totalCost) / totalCost) * 100 : null;
  const avgPnl = weightedPnl ?? (pnlCount > 0 ? pnlSum / pnlCount : null);
  return {
    total: positionItems.value.length,
    gainCount,
    lossCount,
    alertCount,
    avgPnl,
    isWeighted: totalCost > 0,
  };
});

const displayedItems = computed<WatchItem[]>(() =>
  isWatchView.value ? watchFocusItems.value : watchlist.visibleItems,
);

function selectWatchView() {
  isWatchView.value = true;
}

function exitVirtualView() {
  if (!isWatchView.value) return;
  isWatchView.value = false;
}

// ── 排序比较器 ──
type NumericColumnKey = 'price' | 'change_pct' | 'change' | 'volume' | 'turnover' | 'turnover_rate';

function numericValue(row: WatchItem, key: NumericColumnKey): number {
  return quoteStore.getQuote(row.code, row.market)?.[key] ?? 0;
}

function positionPnlOf(row: WatchItem): number {
  const pos = strategyStore.getPosition(row.code, row.market);
  const q = quoteStore.getQuote(row.code, row.market);
  return calcPositionPnlPct(q?.price, pos?.cost_price) ?? -9999;
}

function signalScoreOf(row: WatchItem): number {
  return v14PriorityScore(row);
}

function compareByColumn(a: WatchItem, b: WatchItem, key: ColumnKey): number {
  switch (key) {
    case 'code':
      return a.code.localeCompare(b.code);
    case 'name':
      return a.name.localeCompare(b.name, 'zh-CN');
    case 'price':
    case 'change_pct':
    case 'change':
    case 'volume':
    case 'turnover':
    case 'turnover_rate':
      return numericValue(a, key) - numericValue(b, key);
    case 'signal':
      return signalScoreOf(a) - signalScoreOf(b);
    case 'position':
      return positionPnlOf(a) - positionPnlOf(b);
  }
}

const batchMode = ref(false);
const selectedWatchIds = ref<Set<number>>(new Set());
const selectionAnchorId = ref<number | null>(null);
const batchBusy = ref(false);
const showBatchDeleteConfirm = ref(false);
const batchPopoverOpen = ref(false);
const draggingWatchIds = ref<number[]>([]);

type StreamSortKey = ColumnKey | 'vol_ratio' | 'delta_amt' | 'ma_period';

const baseStreamEntries = computed<TickerEntry[]>(() =>
  buildTickerStockEntries({
    watchlistItems: displayedItems.value,
    getQuote: (c, m) => quoteStore.getQuote(c, m),
    excludeIndexCodes: [],
  }),
);

const streamEntryByKey = computed(() => {
  const map = new Map<string, TickerEntry>();
  for (const entry of baseStreamEntries.value) {
    map.set(`${entry.market}:${entry.code}`, entry);
  }
  return map;
});

function streamEntryOf(row: WatchItem): TickerEntry | undefined {
  return streamEntryByKey.value.get(`${row.market}:${row.code}`);
}

// ── 三端统一列表显示配置（桌面主界面分栏列表、桌面行情条、移动端共用） ──
const showStreamSparkline = computed(() => masterDetail.value && settings.tickerChartEnabled);
const showStreamTurnoverDelta = computed(() => settings.tickerShowTurnoverDelta);
const streamNearbyMaMode = computed(() =>
  masterDetail.value ? settings.tickerNearbyMaMode : 'off',
);
const showStreamPositionSignal = computed(() => settings.tickerSignalMode !== 'off');

// 全表保留独立「较昨同期 / 量比」列；分栏模式严格按统一开关控制拉取与显示
const turnoverDeltaApi = useTickerTurnoverDelta(
  computed(() => displayedItems.value.length > 0 && (!masterDetail.value || showStreamTurnoverDelta.value)),
  baseStreamEntries,
);

const nearbyMaApi = useTickerNearbyMa({
  mode: streamNearbyMaMode,
  threshold: computed(() => settings.tickerNearbyMaThreshold),
  datasource: computed(() => settings.activeDatasource),
  visibleItems: baseStreamEntries,
});

function initialStreamSortMode(): TickerSortMode {
  const def = settings.watchlistDefaultSort;
  if (!def) return 'default';
  if (def.key === 'change_pct') return def.order === 'ascend' ? 'change_asc' : 'change_desc';
  if (def.key === 'price') return def.order === 'ascend' ? 'price_asc' : 'price_desc';
  if (def.key === 'position') return def.order === 'ascend' ? 'position_asc' : 'position_desc';
  return 'default';
}

const streamSortMode = ref<TickerSortMode>(initialStreamSortMode());
const streamSortAvailability = computed(() => ({
  ma: settings.tickerNearbyMaMode !== 'off',
  volume: showStreamTurnoverDelta.value,
  position: showStreamPositionSignal.value,
}));
const effectiveStreamSortMode = computed<TickerSortMode>(() =>
  effectiveTickerSortMode(streamSortMode.value, streamSortAvailability.value),
);

const activeSort = ref<{ key: StreamSortKey; order: 'ascend' | 'descend' } | null>(
  settings.watchlistDefaultSort ? { ...settings.watchlistDefaultSort } : null,
);

const sortMenuOpen = ref(false);
const sortAnchorRef = ref<HTMLElement | null>(null);

interface UnifiedStreamSortOption {
  mode: TickerSortMode;
  label: string;
  disabled: boolean;
  hint?: string;
  dividerBefore?: boolean;
}

const streamSortMenuOptions = computed<UnifiedStreamSortOption[]>(() => [
  { mode: 'default', label: '默认顺序', disabled: false },
  { mode: 'change_desc', label: '涨幅 ↓', disabled: false, dividerBefore: true },
  { mode: 'change_asc', label: '跌幅 ↓', disabled: false },
  { mode: 'price_desc', label: '现价 ↓', disabled: false, dividerBefore: true },
  { mode: 'price_asc', label: '现价 ↑', disabled: false },
  {
    mode: 'volume_desc',
    label: '放量 ↓',
    disabled: !streamSortAvailability.value.volume,
    hint: !streamSortAvailability.value.volume ? '未开启增缩量' : undefined,
    dividerBefore: true,
  },
  {
    mode: 'volume_asc',
    label: '缩量 ↑',
    disabled: !streamSortAvailability.value.volume,
    hint: !streamSortAvailability.value.volume ? '未开启增缩量' : undefined,
  },
  {
    mode: 'ma_desc',
    label: '均线 ↓',
    disabled: !streamSortAvailability.value.ma,
    hint: !streamSortAvailability.value.ma ? '未开启均线' : undefined,
    dividerBefore: true,
  },
  {
    mode: 'ma_asc',
    label: '均线 ↑',
    disabled: !streamSortAvailability.value.ma,
    hint: !streamSortAvailability.value.ma ? '未开启均线' : undefined,
  },
  {
    mode: 'position_desc',
    label: '持仓浮盈 ↓',
    disabled: !streamSortAvailability.value.position,
    hint: !streamSortAvailability.value.position ? '未开启持仓显示' : undefined,
    dividerBefore: true,
  },
  {
    mode: 'position_asc',
    label: '持仓浮亏 ↓',
    disabled: !streamSortAvailability.value.position,
    hint: !streamSortAvailability.value.position ? '未开启持仓显示' : undefined,
  },
]);

const FULL_TABLE_SORT_PRESETS: ReadonlyArray<{
  key: string;
  label: string;
  shortLabel: string;
  sort: { key: StreamSortKey; order: 'ascend' | 'descend' } | null;
}> = [
  { key: 'default', label: '默认顺序', shortLabel: '排序', sort: null },
  { key: 'change_pct:descend', label: '涨幅 ↓', shortLabel: '涨幅 ↓', sort: { key: 'change_pct', order: 'descend' } },
  { key: 'change_pct:ascend', label: '跌幅 ↓', shortLabel: '跌幅 ↓', sort: { key: 'change_pct', order: 'ascend' } },
  { key: 'price:descend', label: '现价 ↓', shortLabel: '现价 ↓', sort: { key: 'price', order: 'descend' } },
  { key: 'price:ascend', label: '现价 ↑', shortLabel: '现价 ↑', sort: { key: 'price', order: 'ascend' } },
  { key: 'delta_amt:descend', label: '放量 ↓（较昨增）', shortLabel: '放量 ↓', sort: { key: 'delta_amt', order: 'descend' } },
  { key: 'delta_amt:ascend', label: '缩量 ↓（较昨缩）', shortLabel: '缩量 ↓', sort: { key: 'delta_amt', order: 'ascend' } },
  { key: 'vol_ratio:descend', label: '量比 ↓', shortLabel: '量比 ↓', sort: { key: 'vol_ratio', order: 'descend' } },
  { key: 'position:descend', label: '持仓浮盈 ↓', shortLabel: '浮盈 ↓', sort: { key: 'position', order: 'descend' } },
  { key: 'signal:descend', label: '信号优先', shortLabel: '信号', sort: { key: 'signal', order: 'descend' } },
];

const activeSortKey = computed(() =>
  activeSort.value ? `${activeSort.value.key}:${activeSort.value.order}` : 'default',
);

const isSortActive = computed(() =>
  masterDetail.value ? effectiveStreamSortMode.value !== 'default' : activeSort.value !== null,
);

const activeSortLabel = computed(() => {
  if (masterDetail.value) {
    return effectiveStreamSortMode.value === 'default'
      ? '排序'
      : TICKER_SORT_LABELS[effectiveStreamSortMode.value].short;
  }
  if (!activeSort.value) return '排序';
  const preset = FULL_TABLE_SORT_PRESETS.find((p) => p.key === activeSortKey.value);
  if (preset) return preset.shortLabel;
  if (activeSort.value.key === 'vol_ratio') {
    return activeSort.value.order === 'descend' ? '量比 ↓' : '量比 ↑';
  }
  if (activeSort.value.key === 'delta_amt') {
    return activeSort.value.order === 'descend' ? '放量 ↓' : '缩量 ↓';
  }
  if (activeSort.value.key === 'ma_period') {
    return activeSort.value.order === 'descend' ? 'MA ↓' : 'MA ↑';
  }
  return `${columnLabel(activeSort.value.key)} ${activeSort.value.order === 'descend' ? '↓' : '↑'}`;
});

function handleStreamSortSelect(opt: UnifiedStreamSortOption) {
  if (opt.disabled) return;
  sortMenuOpen.value = false;
  streamSortMode.value = opt.mode;
}

function handleFullTableSortDropdownSelect(key: string) {
  sortMenuOpen.value = false;
  const preset = FULL_TABLE_SORT_PRESETS.find((p) => p.key === key);
  if (!preset) return;
  activeSort.value = preset.sort ? { ...preset.sort } : null;
}

function toggleFullTableSort(key: StreamSortKey, cycleAsc = true) {
  if (activeSort.value?.key === key) {
    if (cycleAsc && activeSort.value.order === 'descend') {
      activeSort.value = { key, order: 'ascend' };
    } else {
      activeSort.value = null;
    }
  } else {
    activeSort.value = { key, order: 'descend' };
  }
}

function fullTableSortArrow(key: StreamSortKey): string {
  if (activeSort.value?.key !== key) return '↕';
  return activeSort.value.order === 'descend' ? '↓' : '↑';
}

function onSortMenuDocPointerDown(e: PointerEvent) {
  if (!sortMenuOpen.value) return;
  if (sortAnchorRef.value?.contains(e.target as Node | null)) return;
  sortMenuOpen.value = false;
}

function compareNullableMetric(a: number | null, b: number | null, dir: 1 | -1): number {
  if (a === null && b === null) return 0;
  if (a === null) return 1;
  if (b === null) return -1;
  return dir * (a - b);
}

const visualDisplayedItems = computed<WatchItem[]>(() => {
  if (masterDetail.value) {
    const mode = effectiveStreamSortMode.value;
    return sortTickerItems(displayedItems.value, mode, (row) => {
      const q = quoteStore.getQuote(row.code, row.market);
      const entry = streamEntryOf(row);
      const pos = showStreamPositionSignal.value ? strategyStore.getPosition(row.code, row.market) : undefined;
      return {
        changePct: q?.change_pct ?? null,
        price: q?.price ?? null,
        volumeRatio: mode.startsWith('volume') && entry ? turnoverDeltaApi.getVolumeRatio(entry) : null,
        maPeriod: mode.startsWith('ma_') && entry ? (nearbyMaApi.getNearbyMa(entry)?.ma.period ?? null) : null,
        positionPnlPct:
          mode.startsWith('position') && pos && pos.cost_price > 0
            ? calcPositionPnlPct(q?.price, pos.cost_price)
            : null,
      };
    });
  }
  const items = displayedItems.value.slice();
  const sort = activeSort.value;
  if (!sort) return items;
  const dir: 1 | -1 = sort.order === 'descend' ? -1 : 1;
  if (sort.key === 'vol_ratio') {
    items.sort((a, b) => {
      const ea = streamEntryOf(a);
      const eb = streamEntryOf(b);
      return compareNullableMetric(
        ea ? turnoverDeltaApi.getVolumeRatio(ea) : null,
        eb ? turnoverDeltaApi.getVolumeRatio(eb) : null,
        dir,
      );
    });
    return items;
  }
  if (sort.key === 'delta_amt') {
    items.sort((a, b) => {
      const ea = streamEntryOf(a);
      const eb = streamEntryOf(b);
      const da = ea ? (turnoverDeltaApi.getDelta(ea)?.turnoverDelta ?? turnoverDeltaApi.getVolumeRatio(ea)) : null;
      const db = eb ? (turnoverDeltaApi.getDelta(eb)?.turnoverDelta ?? turnoverDeltaApi.getVolumeRatio(eb)) : null;
      return compareNullableMetric(da, db, dir);
    });
    return items;
  }
  if (sort.key === 'ma_period') {
    items.sort((a, b) => {
      const ea = streamEntryOf(a);
      const eb = streamEntryOf(b);
      return compareNullableMetric(
        ea ? (nearbyMaApi.getNearbyMa(ea)?.ma.period ?? null) : null,
        eb ? (nearbyMaApi.getNearbyMa(eb)?.ma.period ?? null) : null,
        dir,
      );
    });
    return items;
  }
  const colKey = sort.key;
  items.sort((a, b) => dir * compareByColumn(a, b, colKey));
  return items;
});

const visualDisplayedIds = computed<number[]>(() => visualDisplayedItems.value.map((i) => i.id));

// 在左右分栏模式下，自动选中首条可见标的，确保右侧图表区不出现空白
watch(
  [masterDetail, visualDisplayedItems, batchMode],
  ([isMd, list, isBatch]) => {
    if (!isMd || isBatch) return;
    if (list.length === 0) {
      selectedRow.value = null;
      return;
    }
    const cur = selectedRow.value;
    if (cur && cur.id < 0) return;
    if (!cur || !list.some((item) => item.id === cur.id)) {
      selectedRow.value = list[0];
    }
  },
  { immediate: true },
);

const selectedWatchItems = computed(() =>
  visualDisplayedItems.value.filter((item) => selectedWatchIds.value.has(item.id)),
);

const selectedPositionItems = computed(() =>
  selectedWatchItems.value.filter((item) =>
    Boolean(strategyStore.getPosition(item.code, item.market)),
  ),
);

const selectedPositionCount = computed(() => selectedPositionItems.value.length);

const removePreview = computed(() =>
  computeBatchRemoveFromGroupPreview(
    watchlist.groups,
    watchlist.activeGroupId,
    [...selectedWatchIds.value],
  ),
);

function enterBatchMode(preselectId?: number) {
  batchMode.value = true;
  if (!masterDetail.value) selectedRow.value = null;
  if (preselectId != null) {
    selectedWatchIds.value = new Set([preselectId]);
    selectionAnchorId.value = preselectId;
  }
}

function exitBatchMode() {
  batchMode.value = false;
  selectedWatchIds.value = new Set();
  selectionAnchorId.value = null;
  batchPopoverOpen.value = false;
}

function toggleBatchMode() {
  if (batchMode.value) exitBatchMode();
  else enterBatchMode();
}

function applyBatchToggle(rowId: number, shiftKey: boolean) {
  const { nextSelected, nextAnchorId } = toggleBatchSelection(
    selectedWatchIds.value,
    visualDisplayedIds.value,
    rowId,
    { shiftKey, anchorId: selectionAnchorId.value },
  );
  selectedWatchIds.value = nextSelected;
  selectionAnchorId.value = nextAnchorId;
}

function selectAllVisible() {
  selectedWatchIds.value = new Set(visualDisplayedIds.value);
  selectionAnchorId.value = visualDisplayedIds.value[0] ?? null;
}

function invertVisibleSelection() {
  const next = new Set<number>();
  for (const id of visualDisplayedIds.value) {
    if (!selectedWatchIds.value.has(id)) next.add(id);
  }
  selectedWatchIds.value = next;
}

function clearBatchSelection() {
  selectedWatchIds.value = new Set();
  selectionAnchorId.value = null;
}

function isParkedOrInert(): boolean {
  const el = rootEl.value;
  if (!el) return true;
  return Boolean(el.closest('[inert], .parked'));
}

function scrollSelectedStreamRowIntoView() {
  void nextTick(() => {
    const container = streamEl.value;
    const activeEl = container?.querySelector<HTMLElement>('.stream-row.selected');
    if (!container || !activeEl) return;
    const cRect = container.getBoundingClientRect();
    const rRect = activeEl.getBoundingClientRect();
    if (rRect.top < cRect.top) container.scrollTop += rRect.top - cRect.top - 4;
    else if (rRect.bottom > cRect.bottom) container.scrollTop += rRect.bottom - cRect.bottom + 4;
  });
}

function onWatchlistKeydown(e: KeyboardEvent) {
  if (isParkedOrInert()) return;
  const target = e.target;
  if (
    target instanceof HTMLInputElement
    || target instanceof HTMLTextAreaElement
    || (target instanceof HTMLElement && target.isContentEditable)
    || (target instanceof Element && target.closest('input, textarea, select'))
  ) {
    return;
  }
  if (
    showAddDialog.value
    || showImportDialog.value
    || showPositionDialog.value
    || pendingDelete.value
    || showBatchDeleteConfirm.value
    || showCtxMenu.value
    || batchPopoverOpen.value
    || document.querySelector('[role="dialog"], .n-modal')
  ) {
    return;
  }

  if (e.key === 'Escape' && sortMenuOpen.value) {
    sortMenuOpen.value = false;
    return;
  }

  if (e.key === 'Escape' && batchMode.value) {
    exitBatchMode();
    return;
  }

  // 分栏模式支持 ↑ / ↓ 快速翻股
  if (
    masterDetail.value
    && !batchMode.value
    && !e.ctrlKey
    && !e.metaKey
    && !e.altKey
    && (e.key === 'ArrowUp' || e.key === 'ArrowDown')
  ) {
    const list = visualDisplayedItems.value;
    if (list.length === 0) return;
    e.preventDefault();
    const curIdx = selectedRow.value ? list.findIndex((i) => i.id === selectedRow.value!.id) : -1;
    const delta = e.key === 'ArrowUp' ? -1 : 1;
    const nextIdx = curIdx < 0 ? 0 : Math.max(0, Math.min(list.length - 1, curIdx + delta));
    if (list[nextIdx] && list[nextIdx].id !== selectedRow.value?.id) {
      indexDetailCoord?.clearIndexDetail();
      selectedRow.value = list[nextIdx];
      scrollSelectedStreamRowIntoView();
    }
  }
}

// ── 分栏 & 全表视口懒加载迷你分时线（防长分组并发请求风暴） ──
const observedStreamKeys = ref<Set<string>>(new Set());
let streamSparkObserver: IntersectionObserver | null = null;

function rebuildStreamSparkObserver() {
  streamSparkObserver?.disconnect();
  streamSparkObserver = null;

  const isFullTable = !masterDetail.value;
  const sparkEnabled = isFullTable || showStreamSparkline.value;
  const root = isFullTable ? fullTableWrapEl.value : streamEl.value;
  if (!sparkEnabled || !root || typeof IntersectionObserver === 'undefined') {
    observedStreamKeys.value = new Set(visualDisplayedItems.value.map((i) => `${i.market}:${i.code}`));
    return;
  }

  const nextVisible = new Set<string>();
  const initialCount = Math.min(visualDisplayedItems.value.length, isFullTable ? 24 : 16);
  for (let i = 0; i < initialCount; i++) {
    const it = visualDisplayedItems.value[i];
    nextVisible.add(`${it.market}:${it.code}`);
  }
  observedStreamKeys.value = nextVisible;

  streamSparkObserver = new IntersectionObserver(
    (entries) => {
      const updated = new Set(observedStreamKeys.value);
      let changed = false;
      for (const entry of entries) {
        const key = (entry.target as HTMLElement).dataset.streamKey;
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
      if (changed) observedStreamKeys.value = updated;
    },
    { root, rootMargin: '80px 0px', threshold: 0 },
  );

  const selector = isFullTable ? 'tr[data-stream-key]' : '.stream-row[data-stream-key]';
  root.querySelectorAll<HTMLElement>(selector).forEach((el) => {
    streamSparkObserver?.observe(el);
  });
}

function isStreamSparkActive(key: string): boolean {
  if (observedStreamKeys.value.size === 0) return true;
  return observedStreamKeys.value.has(key);
}

watch(
  [showStreamSparkline, masterDetail, () => visualDisplayedIds.value.join(',')],
  async () => {
    await nextTick();
    rebuildStreamSparkObserver();
  },
  { immediate: true },
);

onMounted(() => {
  indexDetailCoord?.registerClearStockFn?.(() => {
    if (!masterDetail.value) selectedRow.value = null;
  });
  prefetchWhenIdle(loadStockDetail);
  window.addEventListener('keydown', onWatchlistKeydown);
  document.addEventListener('pointerdown', onSortMenuDocPointerDown, true);
});

onUnmounted(() => {
  streamSparkObserver?.disconnect();
  streamSparkObserver = null;
  window.removeEventListener('keydown', onWatchlistKeydown);
  document.removeEventListener('pointerdown', onSortMenuDocPointerDown, true);
});

watch(
  [() => watchlist.activeGroupId, isWatchView],
  () => {
    selectedWatchIds.value = new Set();
    selectionAnchorId.value = null;
  },
);

watch(visualDisplayedIds, (ids) => {
  selectedWatchIds.value = pruneSelectionToVisible(selectedWatchIds.value, ids);
});

function showBatchFeedback(
  action: BatchGroupAction,
  result: BatchGroupResult,
  extra?: { targetGroupIds?: number[]; fromGroupId?: number; singleItemName?: string },
) {
  const fb = formatBatchGroupFeedback({
    action,
    result,
    targetGroupNames: extra?.targetGroupIds?.map((id) => watchlist.groupName(id)).filter(Boolean),
    fromGroupName: extra?.fromGroupId != null ? watchlist.groupName(extra.fromGroupId) : undefined,
    singleItemName: extra?.singleItemName,
  });
  if (fb.level === 'success') message.success(fb.text);
  else if (fb.level === 'warning') message.warning(fb.text);
  else message.info(fb.text);
}

async function runBatchGroupAction(
  action: BatchGroupAction,
  watchIds: number[],
  options?: { fromGroupId?: number | null; targetGroupIds?: number[]; singleItemName?: string },
) {
  if (watchIds.length === 0) return null;
  batchBusy.value = true;
  try {
    const res = await watchlist.batchUpdateGroups(watchIds, action, {
      fromGroupId: options?.fromGroupId,
      targetGroupIds: options?.targetGroupIds,
    });
    if (!res) {
      if (watchlist.error) message.error(watchlist.error);
      return null;
    }
    showBatchFeedback(action, res, {
      targetGroupIds: options?.targetGroupIds,
      fromGroupId: options?.fromGroupId ?? undefined,
      singleItemName: options?.singleItemName,
    });
    if (batchMode.value && res.affected > 0) {
      clearBatchSelection();
    }
    return res;
  } finally {
    batchBusy.value = false;
  }
}

async function handleMoveToGroup(groupId: number) {
  await runBatchGroupAction('move', [...selectedWatchIds.value], {
    fromGroupId: watchlist.activeGroupId,
    targetGroupIds: [groupId],
  });
}

async function handleSetGroups(groupIds: number[]) {
  await runBatchGroupAction('set', [...selectedWatchIds.value], { targetGroupIds: groupIds });
}

async function handleAddToGroups(groupIds: number[]) {
  await runBatchGroupAction('add', [...selectedWatchIds.value], { targetGroupIds: groupIds });
}

async function handleRemoveFromGroup() {
  await runBatchGroupAction('remove_from_group', [...selectedWatchIds.value], {
    fromGroupId: watchlist.activeGroupId,
  });
}

async function handleCreateGroupAndMove(name: string) {
  const ids = [...selectedWatchIds.value];
  const fromId = watchlist.activeGroupId;
  if (ids.length === 0) return;
  batchBusy.value = true;
  try {
    const newId = await watchlist.addGroup(name, { switchTo: false });
    if (newId === null) {
      if (watchlist.error) message.error(watchlist.error);
      return;
    }
    const res = isVirtualView.value
      ? await watchlist.batchSetGroups(ids, [newId])
      : await watchlist.batchMoveToGroups(ids, [newId], fromId);
    if (!res) {
      if (watchlist.error) message.error(watchlist.error);
      return;
    }
    showBatchFeedback(isVirtualView.value ? 'set' : 'move', res, {
      targetGroupIds: [newId],
      fromGroupId: fromId,
    });
    if (res.affected > 0) clearBatchSelection();
  } finally {
    batchBusy.value = false;
  }
}

async function handleQuickClearPosition(row: WatchItem) {
  try {
    await strategyStore.removePosition(row.code, row.market);
    message.success(`已清除 ${row.name} 的持仓记录`);
  } catch (e) {
    console.error('[WatchlistTable] quick clear position failed:', row.code, e);
    message.error('清除持仓失败');
  }
}

async function handleBatchClearPositions() {
  const targets = selectedPositionItems.value.slice();
  if (targets.length === 0) return;
  batchBusy.value = true;
  let cleared = 0;
  try {
    for (const item of targets) {
      try {
        await strategyStore.removePosition(item.code, item.market);
        cleared += 1;
      } catch (e) {
        console.error('[WatchlistTable] batch removePosition failed:', item.code, e);
      }
    }
    if (cleared > 0) {
      message.success(`已清除 ${cleared} 只标的的持仓记录`);
      clearBatchSelection();
    } else {
      message.warning('清除持仓失败，请稍后重试');
    }
  } finally {
    batchBusy.value = false;
  }
}

async function confirmBatchDelete() {
  const ids = selectedWatchItems.value.map((i) => i.id);
  showBatchDeleteConfirm.value = false;
  if (ids.length === 0) return;
  batchBusy.value = true;
  try {
    const deleted = await watchlist.batchRemoveStocks(ids);
    if (deleted == null) {
      if (watchlist.error) message.error(watchlist.error);
      return;
    }
    if (deleted > 0) {
      message.success(`已删除 ${deleted} 只自选`);
      clearBatchSelection();
    }
  } finally {
    batchBusy.value = false;
  }
}

const allVisibleSelected = computed(() =>
  visualDisplayedIds.value.length > 0 && visualDisplayedIds.value.every((id) => selectedWatchIds.value.has(id)),
);
const someVisibleSelected = computed(() =>
  selectedWatchIds.value.size > 0 && !allVisibleSelected.value,
);

function toggleAllVisibleSelection() {
  if (allVisibleSelected.value) clearBatchSelection();
  else selectAllVisible();
}

const fullTableRows = computed(() => {
  const list = visualDisplayedItems.value;
  let maxTurnover = 0;
  let maxTurnoverRate = 15;
  for (const row of list) {
    const q = quoteStore.getQuote(row.code, row.market);
    if (q?.turnover != null && q.turnover > maxTurnover) maxTurnover = q.turnover;
    if (q?.turnover_rate != null && q.turnover_rate > maxTurnoverRate) maxTurnoverRate = q.turnover_rate;
  }

  return list.map((row) => {
    const q = quoteStore.getQuote(row.code, row.market);
    const prec = q ? getQuotePrecision(row.code, q.price) : 2;
    const priceText = q ? formatPrice(q.price, '--', prec) : '--';
    const pctText = q ? `${q.change_pct >= 0 ? '+' : ''}${q.change_pct.toFixed(2)}%` : '--';
    const pctTone = !q || Math.abs(q.change_pct) < 1e-6 ? 'flat' : q.change_pct > 0 ? 'up' : 'down';
    const isExtremePct = Boolean(q && Math.abs(q.change_pct) >= 9.5);

    const v14Badge = v14ItemBadge(row);
    const hasFocusSig = Boolean(v14Badge);
    const sigTone = v14Badge?.tone ?? '';
    const sigText = v14Badge?.text ?? '--';
    const sigTitleText = v14Badge?.title ?? '';

    const canPos = supportsPosition(row.code, row.market);
    const pos = canPos ? strategyStore.getPosition(row.code, row.market) : undefined;
    const posPnl = pos ? calcPositionPnlPct(q?.price, pos.cost_price) : null;
    const posPrec = getQuotePrecision(row.code, q?.price ?? pos?.cost_price);

    const entry = streamEntryOf(row);
    const delta = entry ? turnoverDeltaApi.getDelta(entry) : null;
    const volRatio = entry ? turnoverDeltaApi.getVolumeRatio(entry) : null;
    const deltaStrong = Boolean(delta?.turnoverDelta != null && Math.abs(delta.turnoverDelta) >= 1e8);

    const volRatioTone =
      volRatio == null || !Number.isFinite(volRatio)
        ? 'muted'
        : volRatio >= 2.0
          ? 'hot'
          : volRatio >= 1.5
            ? 'warm'
            : volRatio < 0.8
              ? 'cool'
              : '';

    const turnoverVal = q?.turnover ?? null;
    const turnoverBarPct =
      turnoverVal != null && turnoverVal > 0 && maxTurnover > 0
        ? Math.round(Math.max(6, Math.min(100, Math.pow(turnoverVal / maxTurnover, 0.55) * 100)))
        : 0;
    const turnoverHot = turnoverVal != null && turnoverVal >= 1e9;

    const rateVal = q?.turnover_rate ?? null;
    const turnoverRateBarPct =
      rateVal != null && rateVal > 0
        ? Math.round(Math.max(5, Math.min(100, Math.pow(rateVal / maxTurnoverRate, 0.65) * 100)))
        : 0;
    const turnoverRateTone =
      rateVal == null
        ? 'muted'
        : rateVal >= 15
          ? 'hot'
          : rateVal >= 8
            ? 'warm'
            : '';

    return {
      row,
      streamKey: `${row.market}:${row.code}`,
      entry,
      codeText: formatCode(row.code),
      category: cnCategory(row.code),
      priceText,
      pctText,
      pctTone,
      isExtremePct,
      hasFocusSig,
      sigTone,
      sigText,
      sigTitleText,
      canPos,
      pos,
      posPnl,
      posPnlText: posPnl !== null ? formatSignedPct(posPnl, 1) : '--',
      posPnlTone: posPnl === null || Math.abs(posPnl) < 1e-6 ? 'flat' : posPnl > 0 ? 'up' : 'down',
      posCostText: pos ? pos.cost_price.toFixed(posPrec) : '',
      deltaText: delta?.text ?? '--',
      deltaTone: delta?.tone || 'flat',
      deltaStrong,
      volRatioText: volRatio != null && Number.isFinite(volRatio) ? `${volRatio.toFixed(2)}x` : '--',
      volRatioTone,
      turnoverText: turnoverVal != null ? formatAmount(turnoverVal, '0') : '--',
      turnoverBarPct,
      turnoverHot,
      turnoverRateText: rateVal != null ? `${rateVal.toFixed(2)}%` : '--',
      turnoverRateBarPct,
      turnoverRateTone,
    };
  });
});

const showFullTableSignalCol = computed(
  () => isWatchView.value || fullTableRows.value.some((r) => r.hasFocusSig),
);

// ── 右键菜单 ──
const ctxX = ref(0);
const ctxY = ref(0);
const ctxItem = ref<WatchItem | null>(null);
const showCtxMenu = ref(false);

function handleContextMenu(e: MouseEvent, row: WatchItem) {
  e.preventDefault();
  const menuW = 188;
  const menuH = 280;
  ctxX.value = Math.min(e.clientX, window.innerWidth - menuW);
  ctxY.value = Math.min(e.clientY, window.innerHeight - menuH);
  ctxItem.value = row;
  showCtxMenu.value = true;
}

const ctxIndex = computed(() =>
  ctxItem.value ? watchlist.visibleItems.findIndex((i) => i.id === ctxItem.value!.id) : -1,
);

const isOnlyGroup = computed(() => {
  if (!ctxItem.value) return false;
  return watchlist.groupsOf(ctxItem.value.id).length <= 1;
});

const renderMenuIcon = (icon: Component, color?: string) => () =>
  h(icon, {
    size: 14,
    color,
    'aria-hidden': true,
    style: 'vertical-align:middle;margin-right:6px',
  });

const iconTop = renderMenuIcon(ArrowUpToLine);
const iconUp = renderMenuIcon(ArrowUp);
const iconDown = renderMenuIcon(ArrowDown);
const iconFolder = renderMenuIcon(FolderPlus);
const iconMove = renderMenuIcon(FolderInput);
const iconBatch = renderMenuIcon(ListChecks);
const iconRemove = renderMenuIcon(FolderMinus);
const iconDelete = renderMenuIcon(Trash2, '#f85149');
const checkMark = renderMenuIcon(Check);

const groupOptions = computed<DropdownOption[]>(() => {
  const item = ctxItem.value;
  if (!item) return [];
  const memberOf = new Set(watchlist.groupsOf(item.id).map((g) => g.id));
  return watchlist.groups.map((g) => ({
    key: `grp:${g.id}`,
    label: g.name,
    icon: memberOf.has(g.id) ? checkMark : undefined,
  }));
});

const moveGroupOptions = computed<DropdownOption[]>(() => {
  if (isVirtualView.value) {
    return watchlist.groups.map((g) => ({
      key: `set:${g.id}`,
      label: g.name,
      icon: iconMove,
    }));
  }
  return watchlist.groups
    .filter((g) => g.id !== watchlist.activeGroupId)
    .map((g) => ({
      key: `move:${g.id}`,
      label: g.name,
      icon: iconMove,
    }));
});

const ctxSupportsPosition = computed(() =>
  ctxItem.value ? supportsPosition(ctxItem.value.code, ctxItem.value.market) : false,
);
const ctxHasPosition = computed(() =>
  ctxItem.value ? Boolean(strategyStore.getPosition(ctxItem.value.code, ctxItem.value.market)) : false,
);

const iconPosition = renderMenuIcon(Wallet);

const ctxOptions = computed<DropdownOption[]>(() => [
  ...(isVirtualView.value
    ? []
    : [
        { label: '置顶', key: 'top', icon: iconTop, disabled: ctxIndex.value <= 0 },
        { label: '上移', key: 'up', icon: iconUp, disabled: ctxIndex.value <= 0 },
        { label: '下移', key: 'down', icon: iconDown, disabled: ctxIndex.value >= watchlist.visibleItems.length - 1 },
        { type: 'divider' as const, key: 'd1' },
      ]),
  ...(ctxSupportsPosition.value
    ? [
        { label: ctxHasPosition.value ? '编辑持仓成本…' : '设置持仓成本…', key: 'position', icon: iconPosition },
        { type: 'divider' as const, key: 'd_strat' },
      ]
    : []),
  ...(watchlist.groups.length > 1
    ? [{
        label: isVirtualView.value ? '仅归入分组' : '移动到分组',
        key: 'move-or-set',
        icon: iconMove,
        children: moveGroupOptions.value,
      }]
    : []),
  { label: '添加到分组', key: 'groups', icon: iconFolder, children: groupOptions.value },
  { label: '批量调整分组…', key: 'batch', icon: iconBatch },
  { type: 'divider' as const, key: 'd2' },
  ...(isVirtualView.value || isOnlyGroup.value
    ? []
    : [{ label: '从本组移除', key: 'remove', icon: iconRemove }]),
  { label: '删除自选', key: 'delete', icon: iconDelete },
]);

function toggleMembership(groupId: number, checked: boolean) {
  const item = ctxItem.value;
  if (!item) return;
  const current = watchlist.groupsOf(item.id).map((g) => g.id);
  const next = checked
    ? [...current, groupId]
    : current.filter((id) => id !== groupId);
  if (next.length === 0) {
    message.warning('至少要属于一个分组。如果确实不需要了，请用「删除自选」。');
    return;
  }
  void watchlist.setWatchGroups(item.id, next);
}

const pendingDelete = ref<WatchItem | null>(null);

const pendingGroups = computed(() =>
  pendingDelete.value ? watchlist.groupsOf(pendingDelete.value.id) : [],
);

const pendingDeleteDescription = computed(() => {
  const names = pendingGroups.value.map((g) => `「${g.name}」`).join('、');
  if (!names) return '删除后不可撤销。';
  if (pendingGroups.value.length === 1) {
    return `删除后不可撤销。它只属于 ${names}，删除后将不再出现在自选里。`;
  }
  return `删除后不可撤销。它同时属于 ${names}，这些分组里都会被移除。`;
});

async function confirmDelete() {
  const item = pendingDelete.value;
  pendingDelete.value = null;
  if (item) await watchlist.removeStock(item.code, item.market);
}

async function handleCtxSelect(key: string) {
  const item = ctxItem.value;
  showCtxMenu.value = false;
  if (!item) return;

  if (key.startsWith('grp:')) {
    const gid = Number(key.slice(4));
    const wasMember = watchlist.groupsOf(item.id).some((g) => g.id === gid);
    toggleMembership(gid, !wasMember);
    return;
  }

  if (key.startsWith('move:')) {
    const gid = Number(key.slice(5));
    const res = await watchlist.batchMoveToGroups([item.id], [gid], watchlist.activeGroupId);
    if (res) {
      showBatchFeedback('move', res, {
        targetGroupIds: [gid],
        fromGroupId: watchlist.activeGroupId,
        singleItemName: item.name,
      });
    } else if (watchlist.error) {
      message.error(watchlist.error);
    }
    return;
  }

  if (key.startsWith('set:')) {
    const gid = Number(key.slice(4));
    const res = await watchlist.batchSetGroups([item.id], [gid]);
    if (res) {
      showBatchFeedback('set', res, {
        targetGroupIds: [gid],
        singleItemName: item.name,
      });
    } else if (watchlist.error) {
      message.error(watchlist.error);
    }
    return;
  }

  switch (key) {
    case 'top': await watchlist.moveTop(item.id); break;
    case 'up': await watchlist.moveUp(item.id); break;
    case 'down': await watchlist.moveDown(item.id); break;
    case 'position':
      openPositionFor(item);
      break;
    case 'batch':
      enterBatchMode(item.id);
      break;
    case 'remove':
      await watchlist.removeFromActiveGroup(item.id);
      break;
    case 'delete':
      pendingDelete.value = item;
      break;
  }
}

const emptyGroupName = computed(() => watchlist.groupName(watchlist.activeGroupId));

// ── 行拖拽排序与跨分组拖拽 ──
const isColumnSorted = computed(() => isSortActive.value);

const canReorderRows = computed(
  () => !isVirtualView.value && !isColumnSorted.value && !batchMode.value && watchlist.visibleItems.length > 1,
);
const canDragToGroup = computed(() =>
  isVirtualView.value ? watchlist.groups.length > 0 : watchlist.groups.length > 1,
);
const rowDraggable = computed(() => canReorderRows.value || canDragToGroup.value);
const {
  dragKey: dragRowId,
  overKey: overRowId,
  dropAfter,
  onDragStart: onRowDragStart,
  onDragOver: onRowDragOver,
  onDrop: onRowDrop,
  onDragEnd: onRowDragEnd,
} = useDragReorder<number>({
  enabled: canReorderRows,
  axis: 'y',
  onDrop: (dragId, overId, after) => {
    const ids = watchlist.visibleItems.map((i) => i.id);
    const next = reorderByDrop(ids, ids.indexOf(dragId), ids.indexOf(overId), after);
    if (next) void watchlist.reorderGroupMembers(next);
  },
});

function handleRowDragStart(row: WatchItem, e: DragEvent) {
  if (!rowDraggable.value) return;
  const ids = resolveDragWatchIds(
    row.id,
    batchMode.value,
    selectedWatchIds.value,
    visualDisplayedIds.value,
  );
  draggingWatchIds.value = ids;
  if (canReorderRows.value) {
    onRowDragStart(row.id, e);
  }
  e.dataTransfer?.setData(WATCH_DRAG_MIME, JSON.stringify(ids));
  e.dataTransfer?.setData('text/plain', ids.join(','));
  if (e.dataTransfer) e.dataTransfer.effectAllowed = 'copyMove';
  if (ids.length > 1 && e.dataTransfer?.setDragImage) {
    const pill = document.createElement('div');
    pill.textContent = `${ids.length} 只自选`;
    pill.style.cssText = [
      'position:fixed',
      'top:-1000px',
      'left:-1000px',
      'padding:4px 10px',
      'border-radius:999px',
      'background:var(--color-accent)',
      'color:#fff',
      'font-size:12px',
      'font-family:var(--font-sans)',
      'white-space:nowrap',
    ].join(';');
    document.body.appendChild(pill);
    e.dataTransfer.setDragImage(pill, 12, 12);
    requestAnimationFrame(() => pill.remove());
  }
}

function handleRowDragEnd() {
  draggingWatchIds.value = [];
  onRowDragEnd();
}

async function handleDropWatchesToGroup(payload: {
  targetGroupId: number;
  watchIds: number[];
  mode: 'move' | 'add';
}) {
  draggingWatchIds.value = [];
  const action: BatchGroupAction = payload.mode === 'move' ? 'move' : 'add';
  await runBatchGroupAction(action, payload.watchIds, {
    fromGroupId: payload.mode === 'move' ? watchlist.activeGroupId : undefined,
    targetGroupIds: [payload.targetGroupId],
    singleItemName: payload.watchIds.length === 1
      ? watchlist.itemsById.get(payload.watchIds[0])?.name
      : undefined,
  });
}

// ── Stream 行数据助手 ──
const STREAM_SPARK_2LINE_WIDTH = 48;
const STREAM_SPARK_1LINE_WIDTH = 38;
const STREAM_SPARK_HEIGHT = 18;

function streamPositionPnl(row: WatchItem) {
  if (!supportsPosition(row.code, row.market)) return null;
  const pos = strategyStore.getPosition(row.code, row.market);
  if (!pos || !(pos.cost_price > 0)) return null;
  const q = quoteStore.getQuote(row.code, row.market);
  const pnl = calcPositionPnlPct(q?.price, pos.cost_price);
  const prec = getQuotePrecision(row.code, q?.price ?? pos.cost_price);
  return {
    cost: pos.cost_price,
    pnl,
    text: pnl !== null ? `持${formatSignedPct(pnl, 1)}` : '持仓',
    title: `持仓成本 ${pos.cost_price.toFixed(prec)}`,
    tone: pnl === null || Math.abs(pnl) < 1e-6 ? 'flat' : pnl > 0 ? 'up' : 'down',
  };
}

function handleStreamPosClick(row: WatchItem, e: MouseEvent) {
  if (batchMode.value) return;
  if (!supportsPosition(row.code, row.market)) return;
  e.stopPropagation();
  openPositionFor(row);
}

function streamNearbyMa(row: WatchItem) {
  const entry = streamEntryOf(row);
  if (!entry) return null;
  const info = nearbyMaApi.getNearbyMa(entry);
  if (!info) return null;
  const prec = getQuotePrecision(row.code, entry.price ?? info.ma.value);
  const compactDist = `${info.distancePct >= 0 ? '+' : ''}${info.distancePct.toFixed(1)}%`;
  return {
    text: `${info.ma.label} ${compactDist}`,
    colorIndex: info.ma.colorIndex,
    isTouch: info.level === 2,
    title: `${info.ma.label} ${info.ma.value.toFixed(prec)} (${formatMaDistance(info.distancePct)})`,
  };
}

function cycleStreamColSort(field: TickerQuickSortField) {
  if (field === 'volume' && !streamSortAvailability.value.volume) return;
  streamSortMode.value = cycleTickerFieldSort(effectiveStreamSortMode.value, field);
}

function streamTurnoverDelta(row: WatchItem) {
  const entry = streamEntryOf(row);
  if (!entry) return null;
  return turnoverDeltaApi.getDelta(entry);
}

const streamRows = computed(() =>
  visualDisplayedItems.value.map((row) => {
    const q = quoteStore.getQuote(row.code, row.market);
    const entry = streamEntryOf(row);
    const sigBadge = showStreamPositionSignal.value ? v14ItemBadge(row) : null;
    const pos = showStreamPositionSignal.value ? streamPositionPnl(row) : null;
    const ma = streamNearbyMaMode.value !== 'off' ? streamNearbyMa(row) : null;
    const delta = showStreamTurnoverDelta.value ? streamTurnoverDelta(row) : null;
    const hasMeta = Boolean(pos || ma || delta);
    const prec = q ? getQuotePrecision(row.code, q.price) : 2;
    const priceText = q ? formatPrice(q.price, '--', prec) : '--';
    const pctText = q
      ? `${q.change_pct >= 0 ? '+' : ''}${q.change_pct.toFixed(2)}%`
      : '--';
    const pctTone = !q || Math.abs(q.change_pct) < 1e-6
      ? 'flat'
      : q.change_pct > 0
        ? 'up'
        : 'down';
    return {
      row,
      streamKey: `${row.market}:${row.code}`,
      entry,
      q,
      sigBadge,
      pos,
      ma,
      delta,
      hasMeta,
      priceText,
      pctText,
      pctTone,
    };
  }),
);

// 与行情条紧凑模式一致：仅当全部可见行都是无徽标单行且开启分时时，列头才显式保留「分时」列
const isStreamSingleSpark = computed(() =>
  showStreamSparkline.value
  && streamRows.value.length > 0
  && streamRows.value.every((r) => !r.hasMeta && !r.sigBadge),
);

function handleStreamRowClick(row: WatchItem, e: MouseEvent) {
  if (batchMode.value) {
    applyBatchToggle(row.id, e.shiftKey);
    return;
  }
  if (e.ctrlKey || e.metaKey) {
    enterBatchMode(row.id);
    return;
  }
  indexDetailCoord?.clearIndexDetail();
  selectedRow.value = row;
}

function handleFullTableRowClick(row: WatchItem, e: MouseEvent) {
  if (batchMode.value) {
    applyBatchToggle(row.id, e.shiftKey);
    return;
  }
  if (e.ctrlKey || e.metaKey) {
    enterBatchMode(row.id);
    return;
  }
  indexDetailCoord?.clearIndexDetail();
  selectedRow.value = row;
  masterDetail.value = true;
}

function selectByCode(code: string, marketStr: string, fallbackName?: string) {
  const found = watchlist.items.find((w) => w.code === code && w.market === marketStr);
  indexDetailCoord?.clearIndexDetail?.();
  masterDetail.value = true;
  if (!found) {
    // 支持从「策略 / 历史回测」点击任意尚未加入自选的标的，直接预览 K 线与分时图
    selectedRow.value = {
      id: -1,
      code,
      market: marketStr,
      name: fallbackName || code,
      added_at: '',
    };
    return;
  }
  isWatchView.value = false;
  const groups = watchlist.groupsOf(found.id);
  if (groups.length > 0 && !groups.some((g) => g.id === watchlist.activeGroupId)) {
    watchlist.activeGroupId = groups[0].id;
  }
  selectedRow.value = found;
  scrollSelectedStreamRowIntoView();
}

defineExpose({
  clearSelection: () => { selectedRow.value = null; },
  selectByCode,
  openPositionByCode,
  openAddDialog: () => { showAddDialog.value = true; },
  getSelectedId: () => selectedRow.value?.id ?? -1,
});
</script>

<template>
  <div
    ref="rootEl"
    class="watchlist-shell"
    :class="{ 'is-full-table': !masterDetail, 'list-collapsed': effectiveListCollapsed }"
  >
    <!-- ── LEFT PANEL (Master-Detail) / FULL TABLE WRAP ── -->
    <section
      v-show="!effectiveListCollapsed"
      class="watch-left"
      :aria-label="masterDetail ? '自选列表' : '全表自选视图'"
    >
      <!-- Header / Group Tabs Strip -->
      <div class="wl-top">
        <div class="wl-group-strip">
          <button
            type="button"
            class="pinned-pill signals-pill"
            :class="{
              active: isWatchView,
              'is-unread': hasUrgentFocusAlert,
            }"
            :aria-pressed="isWatchView"
            title="跨分组汇总已录持仓、V14 策略持仓与突发排雷预警"
            @click="selectWatchView"
          >
            <span v-if="!isWatchView && hasUrgentFocusAlert" class="pill-pip" aria-hidden="true" />
            <span>盯盘</span>
            <span class="pill-cnt tabular-nums">{{ watchFocusItems.length }}</span>
          </button>

          <GroupTabs
            :compact="masterDetail"
            :signals-filter-active="isVirtualView"
            :dragging-watch-ids="draggingWatchIds"
            @select-group="exitVirtualView"
            @drop-watches="handleDropWatchesToGroup"
          />
        </div>

        <!-- Fixed-Height Action / Inline Batch Toolbar Slot (0px vertical shift) -->
        <div class="wl-toolbar-slot">
          <BatchActionBar
            v-if="batchMode"
            inline
            :compact="masterDetail"
            :selected-count="selectedWatchIds.size"
            :total-count="visualDisplayedIds.length"
            :is-virtual-view="isVirtualView"
            :active-group-id="watchlist.activeGroupId"
            :active-group-name="watchlist.groupName(watchlist.activeGroupId)"
            :groups="watchlist.groups"
            :removable-count="removePreview.removableIds.length"
            :protected-only-group-count="removePreview.protectedOnlyGroupIds.length"
            :selected-position-count="selectedPositionCount"
            :busy="batchBusy"
            @select-all="selectAllVisible"
            @invert-selection="invertVisibleSelection"
            @clear-selection="clearBatchSelection"
            @exit="exitBatchMode"
            @move-to-group="handleMoveToGroup"
            @create-group-and-move="handleCreateGroupAndMove"
            @set-groups="handleSetGroups"
            @add-to-groups="handleAddToGroups"
            @remove-from-group="handleRemoveFromGroup"
            @clear-positions="handleBatchClearPositions"
            @request-delete="showBatchDeleteConfirm = true"
            @popover-open-change="batchPopoverOpen = $event"
          />

          <div v-else class="wl-action-bar">
            <div ref="sortAnchorRef" class="wl-sort-anchor">
              <button
                type="button"
                class="wl-tool-btn sort-btn"
                :class="{ active: isSortActive || sortMenuOpen }"
                :aria-expanded="sortMenuOpen"
                title="切换列表排序方式"
                @click.stop="sortMenuOpen = !sortMenuOpen"
              >
                <ArrowUpDown :size="12" class="tool-ico" aria-hidden="true" />
                <span>{{ activeSortLabel }}</span>
                <ChevronDown :size="11" aria-hidden="true" />
              </button>

              <div v-if="sortMenuOpen" class="wl-sort-menu" role="menu">
                <template v-if="masterDetail">
                  <template v-for="opt in streamSortMenuOptions" :key="opt.mode">
                    <div v-if="opt.dividerBefore" class="wl-sort-sep" />
                    <button
                      type="button"
                      role="menuitemradio"
                      class="wl-sort-item"
                      :class="{ active: effectiveStreamSortMode === opt.mode, disabled: opt.disabled }"
                      :aria-checked="effectiveStreamSortMode === opt.mode"
                      :disabled="opt.disabled"
                      :title="opt.hint || opt.label"
                      @click="handleStreamSortSelect(opt)"
                    >
                      <span>{{ opt.label }}</span>
                      <span v-if="opt.hint" class="wl-sort-hint">{{ opt.hint }}</span>
                      <Check v-else-if="effectiveStreamSortMode === opt.mode" :size="12" aria-hidden="true" />
                    </button>
                  </template>
                </template>
                <template v-else>
                  <button
                    v-for="preset in FULL_TABLE_SORT_PRESETS"
                    :key="preset.key"
                    type="button"
                    role="menuitemradio"
                    class="wl-sort-item"
                    :class="{ active: activeSortKey === preset.key }"
                    :aria-checked="activeSortKey === preset.key"
                    @click="handleFullTableSortDropdownSelect(preset.key)"
                  >
                    <span>{{ preset.label }}</span>
                    <Check v-if="activeSortKey === preset.key" :size="12" aria-hidden="true" />
                  </button>
                </template>
              </div>
            </div>

            <div class="wl-btns">
              <button
                v-if="watchlist.items.length > 0"
                type="button"
                class="wl-tool-btn"
                title="批量移动分组、清持仓、删除"
                @click="toggleBatchMode"
              >
                <ListChecks :size="12" class="tool-ico" aria-hidden="true" />
                <span>批量</span>
              </button>

              <button
                type="button"
                class="wl-tool-btn"
                :class="{ active: !masterDetail }"
                :title="masterDetail ? '切换到全宽多列数据表' : '返回左右分栏看盘视图'"
                @click="masterDetail = !masterDetail"
              >
                <Maximize2 v-if="masterDetail" :size="12" class="tool-ico" aria-hidden="true" />
                <Columns2 v-else :size="12" class="tool-ico" aria-hidden="true" />
                <span>{{ masterDetail ? '全表' : '返回分栏' }}</span>
              </button>

              <button
                type="button"
                class="wl-tool-btn icon-only"
                title="导入自选股"
                aria-label="导入自选"
                @click="showImportDialog = true"
              >
                <Upload :size="12" aria-hidden="true" />
              </button>

              <button
                type="button"
                class="wl-add-btn"
                title="添加自选股票 (Ctrl+K)"
                aria-label="添加自选股票"
                @click="showAddDialog = true"
              >
                <Plus :size="12" aria-hidden="true" />
                <span>自选</span>
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- Portfolio Summary Banner (in 盯盘 view when positions exist & position display is on) -->
      <div
        v-if="isWatchView && hasPositions && (!masterDetail || showStreamPositionSignal)"
        class="portfolio-banner tabular-nums"
      >
        <div class="pf-stat">
          <span>持仓标的</span>
          <b>{{ portfolioStats.total }} 只</b>
          <small v-if="!masterDetail" class="pf-sub">
            <span class="up">盈 {{ portfolioStats.gainCount }}</span>
            <span class="pf-dot">·</span>
            <span class="down">亏 {{ portfolioStats.lossCount }}</span>
          </small>
        </div>
        <div
          class="pf-stat"
          :class="
            portfolioStats.avgPnl == null
              ? ''
              : portfolioStats.avgPnl >= 0
                ? 'is-up'
                : 'is-down'
          "
        >
          <span>综合浮盈亏</span>
          <b
            :class="
              portfolioStats.avgPnl == null
                ? ''
                : portfolioStats.avgPnl >= 0
                  ? 'up'
                  : 'down'
            "
          >
            {{ formatSignedPct(portfolioStats.avgPnl, 2) }}
          </b>
          <small v-if="!masterDetail" class="pf-sub">
            {{ portfolioStats.isWeighted ? '按持仓市值加权' : '持仓等权均值' }}
          </small>
        </div>
        <div class="pf-stat" :class="{ 'is-warn': portfolioStats.alertCount > 0 }">
          <span>风控预警</span>
          <b :class="portfolioStats.alertCount > 0 ? 'warn' : 'muted'">
            {{ portfolioStats.alertCount }} 只
          </b>
          <small v-if="!masterDetail" class="pf-sub">
            {{ portfolioStats.alertCount > 0 ? '存在 V14 排雷/触发信号' : '当前持仓风控正常' }}
          </small>
        </div>
      </div>

      <!-- Error / Empty States -->
      <div v-if="watchlist.error" class="error-state" role="alert">
        <p class="error-text">{{ watchlist.error }}</p>
        <NButton size="tiny" @click="watchlist.fetchWatchlist()">重试</NButton>
      </div>

      <div v-else-if="displayedItems.length === 0" class="empty-state">
        <Inbox class="empty-icon" :size="28" aria-hidden="true" />
        <template v-if="isWatchView">
          <p class="empty-text">当前暂无持仓或 V14 策略标的</p>
          <p class="empty-hint">录入持仓成本或在「策略」驾驶舱打卡成交后会自动汇总到这里</p>
          <NButton size="tiny" @click="exitVirtualView">返回当前分组</NButton>
        </template>
        <template v-else-if="watchlist.items.length === 0">
          <p class="empty-text">暂无自选股票</p>
          <p class="empty-hint">点击「+ 自选」或按 Ctrl+K 搜索添加</p>
        </template>
        <template v-else>
          <p class="empty-text">「{{ emptyGroupName }}」分组暂无自选</p>
          <p class="empty-hint">切换到其它分组，或点击上方「+ 自选」加入本组</p>
        </template>
      </div>

      <!-- ── MASTER-DETAIL MODE: Unified Ticker-Style Stream ── -->
      <template v-else-if="masterDetail">
        <div
          class="wl-stream-head tabular-nums"
          :class="{ 'batch-mode': batchMode, 'with-single-spark': isStreamSingleSpark }"
        >
          <span class="col-h-group">
            <span>标的</span>
            <template v-if="showStreamTurnoverDelta">
              <span class="col-sep">/</span>
              <button
                type="button"
                class="col-sort-btn"
                :class="{
                  active: effectiveStreamSortMode === 'volume_desc' || effectiveStreamSortMode === 'volume_asc',
                }"
                title="点击按增缩量/量比排序"
                @click="cycleStreamColSort('volume')"
              >
                增缩量<span class="col-sort-arrow">{{
                  effectiveStreamSortMode === 'volume_desc'
                    ? '↓'
                    : effectiveStreamSortMode === 'volume_asc'
                      ? '↑'
                      : '↕'
                }}</span>
              </button>
            </template>
          </span>
          <span v-if="isStreamSingleSpark" class="col-h-spark">分时</span>
          <span class="col-h-group right">
            <button
              type="button"
              class="col-sort-btn"
              :class="{
                active: effectiveStreamSortMode === 'price_desc' || effectiveStreamSortMode === 'price_asc',
              }"
              title="点击按现价排序"
              @click="cycleStreamColSort('price')"
            >
              现价<span class="col-sort-arrow">{{
                effectiveStreamSortMode === 'price_desc'
                  ? '↓'
                  : effectiveStreamSortMode === 'price_asc'
                    ? '↑'
                    : '↕'
              }}</span>
            </button>
            <span class="col-sep">/</span>
            <button
              type="button"
              class="col-sort-btn"
              :class="{
                active: effectiveStreamSortMode === 'change_desc' || effectiveStreamSortMode === 'change_asc',
              }"
              title="点击按涨跌幅排序"
              @click="cycleStreamColSort('change')"
            >
              涨跌幅<span class="col-sort-arrow">{{
                effectiveStreamSortMode === 'change_desc'
                  ? '↓'
                  : effectiveStreamSortMode === 'change_asc'
                    ? '↑'
                    : '↕'
              }}</span>
            </button>
          </span>
        </div>
        <div ref="streamEl" class="wl-stream" role="listbox" aria-label="自选股列表">
          <div
            v-for="item in streamRows"
            :key="item.row.id"
            :data-stream-key="item.streamKey"
            class="stream-row"
            role="option"
            :aria-selected="!batchMode && selectedRow?.id === item.row.id"
            :draggable="rowDraggable"
            :class="{
              selected: !batchMode && selectedRow?.id === item.row.id,
              'batch-mode': batchMode,
              'batch-selected': batchMode && selectedWatchIds.has(item.row.id),
              'has-meta': item.hasMeta,
              'is-single-line': !item.hasMeta,
              'with-sparkline': showStreamSparkline,
              dragging: dragRowId === item.row.id,
              'drag-over-top': overRowId === item.row.id && !dropAfter,
              'drag-over-bottom': overRowId === item.row.id && dropAfter,
            }"
            @click="handleStreamRowClick(item.row, $event)"
            @contextmenu="handleContextMenu($event, item.row)"
            @dragstart="handleRowDragStart(item.row, $event)"
            @dragover="onRowDragOver(item.row.id, $event)"
            @drop="onRowDrop($event)"
            @dragend="handleRowDragEnd"
          >
            <!-- Direct child positioned absolutely in left gutter so Line 1 & Line 2 share exact left edge -->
            <span v-if="rowDraggable && !batchMode" class="drag-grip" aria-hidden="true">⋮⋮</span>

            <span class="batch-check-slot" :class="{ open: batchMode }" :aria-hidden="!batchMode">
              <button
                type="button"
                class="batch-check"
                :class="{ 'is-checked': selectedWatchIds.has(item.row.id) }"
                role="checkbox"
                :tabindex="batchMode ? 0 : -1"
                :aria-checked="selectedWatchIds.has(item.row.id) ? 'true' : 'false'"
                :aria-label="`选择 ${item.row.name}`"
                @click.stop="applyBatchToggle(item.row.id, $event.shiftKey)"
              >
                <Check v-if="selectedWatchIds.has(item.row.id)" :size="11" aria-hidden="true" />
              </button>
            </span>

            <div class="stream-row-main">
              <!-- 有副行元数据：参考行情条窄屏两行布局（第 1 行标的+报价，第 2 行元数据+右下角迷你分时） -->
              <div v-if="item.hasMeta" class="stream-narrow-2line">
                <div class="stream-row-top">
                  <div class="stream-name-line">
                    <span class="stream-name" :title="item.row.name">{{ item.row.name }}</span>
                    <span
                      v-if="item.sigBadge"
                      class="stream-sig-pill"
                      :class="`sig-${item.sigBadge.tone}`"
                      :title="item.sigBadge.title"
                    >
                      {{ item.sigBadge.text }}
                    </span>
                  </div>

                  <div class="stream-row-r tabular-nums">
                    <span class="stream-price" :class="{ muted: !item.q }">{{ item.priceText }}</span>
                    <span class="stream-pct-pill qd-pct-pill" :class="item.pctTone">{{ item.pctText }}</span>
                  </div>
                </div>

                <div class="stream-row-bottom">
                  <div class="stream-meta tabular-nums">
                    <button
                      v-if="item.pos"
                      type="button"
                      class="stream-pos"
                      :class="item.pos.tone"
                      :title="batchMode ? item.pos.title : `${item.pos.title}，点击修改`"
                      :aria-label="`编辑 ${item.row.name} ${item.pos.title}`"
                      :tabindex="batchMode ? -1 : 0"
                      @click="handleStreamPosClick(item.row, $event)"
                    >
                      {{ item.pos.text }}
                    </button>
                    <span
                      v-if="item.ma"
                      class="stream-ma"
                      :class="[`ma-c-${item.ma.colorIndex}`, { 'is-touch': item.ma.isTouch }]"
                      :title="item.ma.title"
                    >
                      {{ item.ma.text }}
                    </span>
                    <span
                      v-if="item.delta"
                      class="stream-delta"
                      :class="item.delta.tone || 'flat'"
                      title="较昨同期增缩量"
                    >
                      {{ item.delta.text }}
                    </span>
                  </div>

                  <div v-if="showStreamSparkline" class="stream-spark stream-spark-bottom" aria-hidden="true">
                    <TickerSparkline
                      v-if="isStreamSparkActive(item.streamKey)"
                      :code="item.row.code"
                      :market="item.row.market"
                      :chart-style="settings.tickerChartStyle"
                      :prev-close="item.entry?.prevClose"
                      :price="item.entry?.price ?? null"
                      :quote-time="item.entry?.quoteTime"
                      :width="STREAM_SPARK_2LINE_WIDTH"
                      :height="STREAM_SPARK_HEIGHT"
                    />
                    <span v-else class="stream-spark-placeholder is-2line" />
                  </div>
                </div>
              </div>

              <!-- 无副行元数据：高密度单行折叠（无徽标时行内嵌迷你分时） -->
              <div
                v-else
                class="stream-narrow-1line"
                :class="{ 'has-inline-spark': showStreamSparkline && !item.sigBadge }"
              >
                <div class="stream-name-line">
                  <span class="stream-name" :title="item.row.name">{{ item.row.name }}</span>
                  <span
                    v-if="item.sigBadge"
                    class="stream-sig-pill"
                    :class="`sig-${item.sigBadge.tone}`"
                    :title="item.sigBadge.title"
                  >
                    {{ item.sigBadge.text }}
                  </span>
                </div>

                <div
                  v-if="showStreamSparkline && !item.sigBadge"
                  class="stream-spark stream-spark-inline"
                  aria-hidden="true"
                >
                  <TickerSparkline
                    v-if="isStreamSparkActive(item.streamKey)"
                    :code="item.row.code"
                    :market="item.row.market"
                    :chart-style="settings.tickerChartStyle"
                    :prev-close="item.entry?.prevClose"
                    :price="item.entry?.price ?? null"
                    :quote-time="item.entry?.quoteTime"
                    :width="STREAM_SPARK_1LINE_WIDTH"
                    :height="STREAM_SPARK_HEIGHT"
                  />
                  <span v-else class="stream-spark-placeholder is-1line" />
                </div>

                <div class="stream-row-r tabular-nums">
                  <span class="stream-price" :class="{ muted: !item.q }">{{ item.priceText }}</span>
                  <span class="stream-pct-pill qd-pct-pill" :class="item.pctTone">{{ item.pctText }}</span>
                </div>
              </div>
            </div>
          </div>
        </div>
      </template>

      <!-- ── FULL-TABLE MODE: Pro Quote Table ── -->
      <div v-else ref="fullTableWrapEl" class="full-table-wrap">
        <table class="q-table tabular-nums" aria-label="自选全表数据">
          <thead>
            <tr>
              <th v-if="batchMode" class="col-chk">
                <button
                  type="button"
                  class="batch-check"
                  :class="{ 'is-checked': allVisibleSelected || someVisibleSelected }"
                  role="checkbox"
                  :aria-checked="allVisibleSelected ? 'true' : someVisibleSelected ? 'mixed' : 'false'"
                  :aria-label="allVisibleSelected ? '取消全选' : '全选当前列表'"
                  @click.stop="toggleAllVisibleSelection"
                >
                  <Check v-if="allVisibleSelected" :size="11" aria-hidden="true" />
                  <Minus v-else-if="someVisibleSelected" :size="11" aria-hidden="true" />
                </button>
              </th>
              <th class="col-left">代码</th>
              <th class="col-left">名称</th>
              <th class="col-spark">分时</th>
              <th class="sortable" :class="{ sorted: activeSort?.key === 'price' }" @click="toggleFullTableSort('price')">
                最新价
              </th>
              <th class="sortable" :class="{ sorted: activeSort?.key === 'change_pct' }" @click="toggleFullTableSort('change_pct')">
                涨跌幅 <span class="sort-ind">{{ fullTableSortArrow('change_pct') }}</span>
              </th>
              <th
                v-if="showFullTableSignalCol"
                class="sortable col-sig"
                :class="{ sorted: activeSort?.key === 'signal' }"
                @click="toggleFullTableSort('signal', false)"
              >
                V14 标记
              </th>
              <th class="sortable" :class="{ sorted: activeSort?.key === 'position' }" @click="toggleFullTableSort('position', false)">
                持仓盈亏
              </th>
              <th class="sortable" :class="{ sorted: activeSort?.key === 'delta_amt' }" @click="toggleFullTableSort('delta_amt')">
                较昨同期 <span class="sort-ind">{{ fullTableSortArrow('delta_amt') }}</span>
              </th>
              <th class="sortable" :class="{ sorted: activeSort?.key === 'vol_ratio' }" @click="toggleFullTableSort('vol_ratio', false)">
                量比
              </th>
              <th class="sortable" :class="{ sorted: activeSort?.key === 'turnover' }" @click="toggleFullTableSort('turnover')">
                成交额
              </th>
              <th class="sortable" :class="{ sorted: activeSort?.key === 'turnover_rate' }" @click="toggleFullTableSort('turnover_rate')">
                换手率
              </th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="item in fullTableRows"
              :key="item.row.id"
              :data-stream-key="item.streamKey"
              :draggable="rowDraggable"
              :class="{
                selected: !batchMode && selectedRow?.id === item.row.id,
                'row-batch-selected': batchMode && selectedWatchIds.has(item.row.id),
                'row-dragging': dragRowId === item.row.id,
                'row-drop-before': overRowId === item.row.id && !dropAfter,
                'row-drop-after': overRowId === item.row.id && dropAfter,
              }"
              @click="handleFullTableRowClick(item.row, $event)"
              @contextmenu="handleContextMenu($event, item.row)"
              @dragstart="handleRowDragStart(item.row, $event)"
              @dragover="onRowDragOver(item.row.id, $event)"
              @drop="onRowDrop($event)"
              @dragend="handleRowDragEnd"
            >
              <td v-if="batchMode" class="col-chk" @click.stop="applyBatchToggle(item.row.id, $event.shiftKey)">
                <button
                  type="button"
                  class="batch-check"
                  :class="{ 'is-checked': selectedWatchIds.has(item.row.id) }"
                  role="checkbox"
                  :aria-checked="selectedWatchIds.has(item.row.id) ? 'true' : 'false'"
                  :aria-label="`选择 ${item.row.name}`"
                >
                  <Check v-if="selectedWatchIds.has(item.row.id)" :size="11" aria-hidden="true" />
                </button>
              </td>
              <td class="col-left code-cell">{{ item.codeText }}</td>
              <td class="col-left name-td">
                <div class="name-cell">
                  <MarketTag :code="item.row.code" :category="item.category" />
                  <span class="name-text">{{ item.row.name }}</span>
                </div>
              </td>
              <td class="col-spark">
                <div class="table-spark-wrap" aria-hidden="true">
                  <TickerSparkline
                    v-if="isStreamSparkActive(item.streamKey)"
                    :code="item.row.code"
                    :market="item.row.market"
                    :chart-style="settings.tickerChartStyle"
                    :prev-close="item.entry?.prevClose"
                    :price="item.entry?.price ?? null"
                    :quote-time="item.entry?.quoteTime"
                    :width="64"
                    :height="24"
                  />
                  <span v-else class="table-spark-placeholder" />
                </div>
              </td>
              <td class="num-bold" :class="item.pctTone">{{ item.priceText }}</td>
              <td>
                <span
                  class="qd-pct-pill qd-tbl-pct"
                  :class="[item.pctTone, { 'is-extreme': item.isExtremePct }]"
                >
                  {{ item.pctText }}
                </span>
              </td>
              <td v-if="showFullTableSignalCol" class="col-sig" :title="item.sigTitleText">
                <span v-if="item.hasFocusSig" class="sig-pill" :class="`sig-${item.sigTone}`">{{ item.sigText }}</span>
                <span v-else class="sig-muted">{{ item.sigText }}</span>
              </td>
              <td>
                <span v-if="!item.canPos" class="sig-muted">--</span>
                <span v-else-if="item.pos" class="pos-cell-split" @click.stop>
                  <button
                    type="button"
                    class="pos-cell-btn"
                    :title="`成本 ${item.posCostText}，点击修改`"
                    @click.stop="openPositionFor(item.row)"
                  >
                    <span class="pos-pnl" :class="item.posPnlTone">{{ item.posPnlText }}</span>
                    <span class="pos-cost">{{ item.posCostText }}</span>
                  </button>
                  <button
                    type="button"
                    class="pos-cell-clear"
                    title="快速清持仓"
                    :aria-label="`快速清除 ${item.row.name} 持仓`"
                    @click.stop="handleQuickClearPosition(item.row)"
                  >
                    <X :size="11" aria-hidden="true" />
                  </button>
                </span>
                <button v-else type="button" class="pos-set-link" @click.stop="openPositionFor(item.row)">
                  + 记持仓
                </button>
              </td>
              <td
                :class="[item.deltaTone, item.deltaStrong ? 'num-bold' : 'num-semi']"
              >
                {{ item.deltaText }}
              </td>
              <td class="num-sec">
                <span class="vol-ratio-tag" :class="item.volRatioTone">{{ item.volRatioText }}</span>
              </td>
              <td class="num-sec">
                <span class="cell-meter" :class="{ 'is-hot': item.turnoverHot }">
                  <span
                    v-if="item.turnoverBarPct > 0"
                    class="cell-meter-bar tone-accent"
                    :style="{ width: `${item.turnoverBarPct}%` }"
                    aria-hidden="true"
                  />
                  <span class="cell-meter-val">{{ item.turnoverText }}</span>
                </span>
              </td>
              <td class="num-sec">
                <span class="cell-meter" :class="`rate-${item.turnoverRateTone}`">
                  <span
                    v-if="item.turnoverRateBarPct > 0"
                    class="cell-meter-bar"
                    :class="item.turnoverRateTone === 'hot' ? 'tone-warn' : 'tone-accent'"
                    :style="{ width: `${item.turnoverRateBarPct}%` }"
                    aria-hidden="true"
                  />
                  <span class="cell-meter-val">{{ item.turnoverRateText }}</span>
                </span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <!-- ── RIGHT PANEL (Master-Detail Chart Canvas) ── -->
    <section v-if="masterDetail" class="watch-right" aria-label="标的详情与图表">
      <StockDetail
        v-if="selectedRow"
        :item="selectedRow"
        :items="visualDisplayedItems"
        embedded
        show-list-toggle
        :list-collapsed="effectiveListCollapsed"
        @toggle-list="toggleListCollapsed"
        @select="selectedRow = $event"
        @open-strategy="emit('open-strategy')"
        @close="selectedRow = null"
      />
      <div v-else class="detail-empty">
        <Inbox class="empty-icon" :size="36" aria-hidden="true" />
        <p class="empty-text">选择左侧自选标的查看实时图表与盘口</p>
        <p class="empty-hint">支持 ↑ / ↓ 方向键快速切换标的，Ctrl+K 快速添加自选</p>
      </div>
    </section>

    <AddStockDialog v-model:show="showAddDialog" />
    <ImportWatchlistDialog v-model:show="showImportDialog" />
    <PositionDialog v-model:show="showPositionDialog" :target="positionTarget" />
    <ConfirmDialog
      :show="pendingDelete !== null"
      :title="`删除自选「${pendingDelete?.name ?? ''}」？`"
      :description="pendingDeleteDescription"
      confirm-text="删除自选"
      @close="pendingDelete = null"
      @confirm="confirmDelete"
    />
    <BatchDeleteDialog
      :show="showBatchDeleteConfirm"
      :items="selectedWatchItems"
      :groups-of="watchlist.groupsOf"
      @close="showBatchDeleteConfirm = false"
      @confirm="confirmBatchDelete"
    />

    <NDropdown
      :show="showCtxMenu"
      :x="ctxX"
      :y="ctxY"
      :options="ctxOptions"
      placement="bottom-start"
      trigger="manual"
      @select="handleCtxSelect"
      @clickoutside="showCtxMenu = false"
    />
  </div>
</template>

<style scoped>
.watchlist-shell {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  overflow: hidden;
  background: var(--color-surface-0);
}

/* ── Left Panel ── */
.watch-left {
  container-type: inline-size;
  width: 276px;
  flex-shrink: 0;
  min-height: 0;
  background: var(--color-surface-1);
  border-right: 1px solid var(--color-border-0);
  display: flex;
  flex-direction: column;
  overflow: hidden;
  transition: width 200ms ease;
}

.watchlist-shell.is-full-table .watch-left {
  width: 100%;
  flex: 1;
  border-right: none;
  background: var(--color-surface-1);
}

.wl-top {
  padding: 10px 12px 8px;
  border-bottom: 1px solid var(--color-border-0);
  display: flex;
  flex-direction: column;
  gap: 8px;
  flex-shrink: 0;
}

.watchlist-shell.is-full-table .wl-top {
  padding: 10px 16px 8px;
  flex-direction: column;
  align-items: stretch;
  gap: 8px;
}

.wl-group-strip {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  flex: 1;
}

.pinned-pill {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 9px;
  border-radius: 7px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: var(--font-weight-medium);
  white-space: nowrap;
  flex-shrink: 0;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.pinned-pill:hover {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}

.pinned-pill.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.pill-cnt {
  font-family: var(--font-mono);
  font-size: 10.5px;
  opacity: 0.75;
}

.pill-pip {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: var(--color-up);
  flex-shrink: 0;
}

/* ── Fixed-Height Toolbar Slot (0px Vertical Shift Between Normal & Batch) ── */
.wl-toolbar-slot {
  height: 28px;
  display: flex;
  align-items: center;
  min-width: 0;
  flex-shrink: 0;
}

.wl-action-bar {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 4px;
  min-width: 0;
  flex-shrink: 0;
}

.wl-sort-anchor {
  position: relative;
  flex-shrink: 0;
}

.wl-sort-menu {
  position: absolute;
  top: calc(100% + 5px);
  left: 0;
  width: 174px;
  max-height: 320px;
  overflow-y: auto;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-1);
  border-radius: 10px;
  box-shadow: var(--shadow-md);
  padding: 5px;
  z-index: 50;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.wl-sort-sep {
  height: 1px;
  background: var(--color-border-0);
  margin: 3px 5px;
}

.wl-sort-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  padding: 6px 8px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  line-height: 1.3;
  text-align: left;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.wl-sort-item:hover:not(:disabled) {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}

.wl-sort-item.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.wl-sort-item.disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.wl-sort-hint {
  font-size: 10px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
}

.wl-btns {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
}

.wl-tool-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  height: 24px;
  padding: 0 8px;
  border: 1px solid transparent;
  border-radius: 6px;
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-medium);
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast);
}

.wl-tool-btn:hover:not(:disabled) {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}

.wl-tool-btn.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.wl-tool-btn:disabled {
  opacity: 0.5;
  cursor: default;
}

.wl-tool-btn.icon-only {
  width: 24px;
  padding: 0;
}

.sort-btn {
  max-width: 118px;
}

.sort-btn span {
  overflow: hidden;
  text-overflow: ellipsis;
}

.wl-add-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 8px;
  border: none;
  border-radius: 6px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-semibold);
  white-space: nowrap;
  cursor: pointer;
  transition: filter var(--transition-fast), background var(--transition-fast);
}

.wl-add-btn:hover {
  background: color-mix(in srgb, var(--color-accent) 22%, transparent);
}

/* ── Portfolio Banner ── */
.portfolio-banner {
  margin: 8px 10px 4px;
  padding: 10px 12px;
  border-radius: 9px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 8px;
  flex-shrink: 0;
}

.pf-stat {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.pf-stat span {
  font-size: 10.5px;
  color: var(--color-text-tertiary);
}

.pf-stat b {
  font-family: var(--font-mono);
  font-size: 14px;
  font-weight: var(--font-weight-bold);
  color: var(--color-text-primary);
}

.pf-stat b.up { color: var(--color-up); }
.pf-stat b.down { color: var(--color-down); }
.pf-stat b.warn { color: var(--color-warning); }
.pf-stat b.muted { color: var(--color-text-tertiary); }

.pf-sub {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-family: var(--font-sans);
  font-size: 11px;
  color: var(--color-text-tertiary);
}
.pf-dot { opacity: 0.5; }

/* Full-Table Mode: promote Portfolio Banner into compact KPI cards */
.watchlist-shell.is-full-table .portfolio-banner {
  margin: 12px 16px 6px;
  padding: 0;
  border: none;
  border-radius: 0;
  background: transparent;
  grid-template-columns: repeat(3, minmax(0, 260px));
  gap: 10px;
}

.watchlist-shell.is-full-table .pf-stat {
  padding: 11px 14px;
  border-radius: 10px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  gap: 3px;
}

.watchlist-shell.is-full-table .pf-stat.is-up {
  border-color: color-mix(in srgb, var(--color-up) 26%, var(--color-border-0));
  background: linear-gradient(
    135deg,
    color-mix(in srgb, var(--color-up) 7%, var(--color-surface-2)),
    var(--color-surface-2)
  );
}

.watchlist-shell.is-full-table .pf-stat.is-down {
  border-color: color-mix(in srgb, var(--color-down) 26%, var(--color-border-0));
  background: linear-gradient(
    135deg,
    color-mix(in srgb, var(--color-down) 7%, var(--color-surface-2)),
    var(--color-surface-2)
  );
}

.watchlist-shell.is-full-table .pf-stat.is-warn {
  border-color: color-mix(in srgb, var(--color-warning) 30%, var(--color-border-0));
  background: linear-gradient(
    135deg,
    color-mix(in srgb, var(--color-warning) 8%, var(--color-surface-2)),
    var(--color-surface-2)
  );
}

.watchlist-shell.is-full-table .pf-stat > span {
  font-size: 11px;
  color: var(--color-text-secondary);
}

.watchlist-shell.is-full-table .pf-stat > b {
  font-size: 18px;
  line-height: 1.25;
}

/* ── Subtle Column Header Strip (Grid-Aligned with .stream-row-top / .stream-narrow-1line) ── */
.wl-stream-head {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 110px;
  align-items: center;
  gap: 5px;
  padding: 5px 13px 5px 16px;
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--color-text-tertiary);
  border-bottom: 1px solid var(--color-border-0);
  background: color-mix(in srgb, var(--color-surface-2) 60%, var(--color-surface-1));
  flex-shrink: 0;
  transition: padding-left 140ms cubic-bezier(0.2, 0.8, 0.2, 1);
}
.wl-stream-head.with-single-spark {
  grid-template-columns: minmax(0, 1fr) 38px 110px;
  gap: 4px;
}
.wl-stream-head.batch-mode {
  padding-left: 38px;
}
.col-h-group {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  white-space: nowrap;
}
.col-h-group.right { justify-content: flex-end; }
.col-h-spark {
  text-align: center;
  white-space: nowrap;
}
.col-sep { opacity: 0.45; font-size: 9.5px; }
.col-sort-btn {
  border: none;
  background: transparent;
  padding: 1px 4px;
  margin: -1px -4px;
  border-radius: 4px;
  font-family: inherit;
  font-size: inherit;
  line-height: 1.35;
  color: inherit;
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  gap: 1px;
  transition: color var(--transition-fast), background var(--transition-fast);
}
.col-sort-arrow {
  font-size: 9px;
  opacity: 0.5;
}
.col-sort-btn:hover:not(:disabled) {
  color: var(--color-text-primary);
  background: var(--color-bg-elevated);
}
.col-sort-btn:hover:not(:disabled) .col-sort-arrow {
  opacity: 0.9;
}
.col-sort-btn.active {
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
  background: var(--color-accent-dim);
}
.col-sort-btn.active .col-sort-arrow {
  opacity: 1;
}
.col-sort-btn:disabled {
  cursor: default;
}

/* ── Unified Ticker-Style Watchlist Stream ── */
.wl-stream {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 3px 6px 10px;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.stream-row {
  position: relative;
  display: flex;
  align-items: center;
  min-height: 50px;
  gap: 0;
  padding: 6px 9px 6px 13px;
  border-radius: 8px;
  border: none;
  border-bottom: 1px solid color-mix(in srgb, var(--color-border-0) 68%, transparent);
  cursor: pointer;
  user-select: none;
  transition: background var(--transition-fast), padding-left 140ms cubic-bezier(0.2, 0.8, 0.2, 1);
}

.stream-row.is-single-line {
  min-height: 38px;
  padding-top: 6px;
  padding-bottom: 6px;
}

.stream-row-main {
  flex: 1;
  min-width: 0;
}

.stream-narrow-2line {
  display: flex;
  flex-direction: column;
  gap: 3px;
  width: 100%;
  min-width: 0;
}

.stream-row-top {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 110px;
  align-items: center;
  gap: 5px;
  width: 100%;
  min-width: 0;
}

.stream-row-bottom {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  width: 100%;
  min-width: 0;
}

.stream-narrow-1line {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 110px;
  align-items: center;
  gap: 5px;
  width: 100%;
  min-width: 0;
}

.stream-narrow-1line.has-inline-spark {
  grid-template-columns: minmax(0, 1fr) 38px 110px;
  gap: 4px;
}

.stream-spark {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
}

.stream-spark-placeholder {
  display: block;
  height: 18px;
}
.stream-spark-placeholder.is-2line {
  width: 48px;
}
.stream-spark-placeholder.is-1line {
  width: 38px;
}

.stream-row:last-child,
.stream-row.selected,
.stream-row:hover {
  border-bottom-color: transparent;
}

.stream-row:has(+ .stream-row.selected),
.stream-row:has(+ .stream-row:hover) {
  border-bottom-color: transparent;
}

.stream-row.batch-mode {
  padding-left: 10px;
}

.batch-check-slot {
  display: inline-flex;
  align-items: center;
  justify-content: flex-start;
  width: 0;
  margin-right: 0;
  opacity: 0;
  overflow: hidden;
  pointer-events: none;
  flex-shrink: 0;
  transition:
    width 140ms cubic-bezier(0.2, 0.8, 0.2, 1),
    margin-right 140ms cubic-bezier(0.2, 0.8, 0.2, 1),
    opacity 110ms ease;
}

.batch-check-slot.open {
  width: 16px;
  margin-right: 7px;
  opacity: 1;
  pointer-events: auto;
}

.stream-row:hover:not(.selected) {
  background: var(--color-bg-elevated);
}

.stream-row.selected,
.stream-row.batch-selected {
  background: var(--color-accent-dim);
}

.stream-row.dragging {
  opacity: 0.35;
}

.stream-row.drag-over-top {
  box-shadow: inset 0 2px 0 var(--color-accent);
}

.stream-row.drag-over-bottom {
  box-shadow: inset 0 -2px 0 var(--color-accent);
}

/* Strictly positioned inside left padding gutter so Line 1 & Line 2 share exact left edge */
.drag-grip {
  position: absolute;
  left: 3px;
  top: 50%;
  transform: translateY(-50%);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 7px;
  font-size: 9.5px;
  line-height: 1;
  color: var(--color-text-tertiary);
  opacity: 0;
  pointer-events: none;
  transition: opacity var(--transition-fast);
}

.stream-row:hover .drag-grip {
  opacity: 0.65;
}

.stream-name-line {
  display: flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
  overflow: hidden;
}

.stream-name {
  flex: 0 1 auto;
  min-width: 0;
  font-size: 13px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  line-height: 1.3;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.stream-sig-pill {
  flex-shrink: 0;
  padding: 0 5px;
  border-radius: 4px;
  font-size: 10px;
  font-weight: var(--font-weight-semibold);
  line-height: 16px;
  white-space: nowrap;
}

.stream-meta {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 5px;
  font-size: 10px;
  line-height: 1.3;
  font-family: var(--font-mono);
  white-space: nowrap;
  overflow: hidden;
}

.stream-pos {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  padding: 0;
  margin: 0;
  border: none;
  border-radius: 2px;
  background: transparent;
  font: inherit;
  font-weight: var(--font-weight-semibold);
  line-height: inherit;
  white-space: nowrap;
  cursor: pointer;
}
.stream-pos:hover {
  text-decoration: underline;
}
.stream-pos.flat {
  color: var(--color-cost-line);
}
.stream-row.batch-mode .stream-pos {
  cursor: inherit;
}
.stream-row.batch-mode .stream-pos:hover {
  text-decoration: none;
}

.stream-ma {
  flex-shrink: 0;
}
.stream-ma.is-touch { font-weight: var(--font-weight-semibold); }

.stream-delta {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.stream-row-r {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 5px;
  min-width: 0;
  flex-shrink: 0;
  font-family: var(--font-mono);
}

.stream-price {
  font-size: 12.5px;
  font-weight: var(--font-weight-bold);
  line-height: 1.3;
  color: var(--color-text-primary);
  text-align: right;
  white-space: nowrap;
}

.stream-pct-pill {
  min-width: 54px;
  height: 22px;
  padding: 0 5px;
  border-radius: 6px;
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
.muted { color: var(--color-text-tertiary); }

/* ── Right Panel ── */
.watch-right {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--color-surface-0);
}

.detail-empty,
.empty-state,
.error-state {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  padding: 20px;
  text-align: center;
  color: var(--color-text-tertiary);
}

.empty-icon { color: var(--color-text-tertiary); opacity: 0.4; }
.empty-text { margin: 0; font-size: var(--text-sm); font-weight: var(--font-weight-medium); color: var(--color-text-secondary); }
.empty-hint { margin: 0; font-size: var(--text-xs); color: var(--color-text-tertiary); }
.error-text { margin: 0; font-size: var(--text-sm); color: var(--color-warning); max-width: 260px; }

/* ── Full Table Mode (Pro Quote Table) ── */
.full-table-wrap {
  flex: 1;
  min-height: 0;
  overflow: auto;
  padding: 6px 16px 16px;
}

.q-table {
  width: 100%;
  border-collapse: collapse;
  font-family: var(--font-mono);
  font-size: 12.5px;
  color: var(--color-text-primary);
}

.q-table th {
  position: sticky;
  top: 0;
  z-index: 2;
  background: var(--color-surface-2);
  border-top: 1px solid var(--color-border-0);
  border-bottom: 1px solid var(--color-border-1);
  padding: 8px 10px;
  text-align: right;
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-secondary);
  white-space: nowrap;
  user-select: none;
}

.q-table th.col-left,
.q-table td.col-left {
  text-align: left;
}

.q-table th.col-chk,
.q-table td.col-chk {
  width: 34px;
  text-align: center;
  padding-inline: 6px;
}

.q-table th.col-spark,
.q-table td.col-spark {
  width: 82px;
  text-align: center;
  padding-inline: 8px;
}

.q-table th.col-sig,
.q-table td.col-sig {
  text-align: right;
}

.q-table th.sortable {
  cursor: pointer;
  transition: color var(--transition-fast);
}

.q-table th.sortable:hover,
.q-table th.sorted {
  color: var(--color-text-primary);
}

.q-table th.sorted .sort-ind {
  color: var(--color-accent);
}

.sort-ind {
  font-size: 10px;
  opacity: 0.7;
}

.q-table td {
  padding: 8px 10px;
  border-bottom: 1px solid var(--color-border-0);
  text-align: right;
  white-space: nowrap;
  vertical-align: middle;
}

.q-table tbody tr {
  cursor: pointer;
  transition: background var(--transition-fast);
}

.q-table tbody tr:nth-child(even) {
  background: color-mix(in srgb, var(--color-surface-2) 52%, transparent);
}

.q-table tbody tr:hover {
  background: var(--color-bg-elevated);
}

.q-table tbody tr.selected,
.q-table tbody tr.row-batch-selected {
  background: var(--color-accent-dim);
}

.q-table tbody tr.row-dragging { opacity: 0.4; }
.q-table tbody tr.row-drop-before td { box-shadow: inset 0 2px 0 var(--color-accent); }
.q-table tbody tr.row-drop-after td { box-shadow: inset 0 -2px 0 var(--color-accent); }

.q-table td.code-cell {
  color: var(--color-text-tertiary);
  font-size: 12px;
}

.name-td {
  font-family: var(--font-sans);
  font-weight: var(--font-weight-semibold);
}

.name-cell {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.name-text {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.table-spark-wrap {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  vertical-align: middle;
}

.table-spark-placeholder {
  display: block;
  width: 64px;
  height: 24px;
}

.num-bold { font-weight: var(--font-weight-semibold); }
.num-semi { font-weight: var(--font-weight-medium); }
.q-table td.num-sec { color: var(--color-text-secondary); }
.q-table td.flat { color: var(--color-text-secondary); }
.q-table td.up { color: var(--color-up); }
.q-table td.down { color: var(--color-down); }
.q-table td.muted { color: var(--color-text-tertiary); }

.vol-ratio-tag {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  padding: 2px 6px;
  border-radius: 5px;
  font-weight: var(--font-weight-medium);
}
.vol-ratio-tag.hot {
  background: var(--color-warning-bg);
  color: var(--color-warning);
  font-weight: var(--font-weight-bold);
}
.vol-ratio-tag.warm {
  color: var(--color-warning);
  font-weight: var(--font-weight-semibold);
}
.vol-ratio-tag.cool,
.vol-ratio-tag.muted {
  color: var(--color-text-tertiary);
}

.cell-meter {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  min-width: 72px;
  height: 22px;
  padding: 0 6px;
  border-radius: 5px;
  overflow: hidden;
  vertical-align: middle;
}
.cell-meter-bar {
  position: absolute;
  right: 0;
  top: 0;
  bottom: 0;
  border-radius: 4px;
  pointer-events: none;
  z-index: 0;
}
.cell-meter-bar.tone-accent {
  background: linear-gradient(
    270deg,
    color-mix(in srgb, var(--color-accent) 16%, transparent),
    color-mix(in srgb, var(--color-accent) 3%, transparent)
  );
}
.cell-meter-bar.tone-warn {
  background: linear-gradient(
    270deg,
    color-mix(in srgb, var(--color-warning) 24%, transparent),
    color-mix(in srgb, var(--color-warning) 5%, transparent)
  );
}
.cell-meter-val {
  position: relative;
  z-index: 1;
}
.cell-meter.is-hot .cell-meter-val,
.cell-meter.rate-warm .cell-meter-val {
  color: var(--color-text-primary);
  font-weight: var(--font-weight-semibold);
}
.cell-meter.rate-hot .cell-meter-val {
  color: var(--color-warning);
  font-weight: var(--font-weight-bold);
}
.cell-meter.rate-muted .cell-meter-val {
  color: var(--color-text-tertiary);
}

.batch-check {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 15px;
  height: 15px;
  padding: 0;
  border: 1px solid var(--color-border-1);
  border-radius: 4px;
  background: var(--color-surface-0);
  color: #ffffff;
  cursor: pointer;
  flex-shrink: 0;
}
.batch-check.is-checked {
  border-color: var(--color-accent);
  background: var(--color-accent);
}

.sig-muted {
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
  font-size: 11.5px;
}
.sig-pill {
  display: inline-flex;
  align-items: center;
  padding: 2px 7px;
  border-radius: 5px;
  font-family: var(--font-sans);
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  line-height: 1.35;
}

.pos-set-link {
  padding: 2px 7px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11.5px;
  font-family: var(--font-sans);
  opacity: 0.38;
  cursor: pointer;
  transition: opacity var(--transition-fast), background var(--transition-fast), color var(--transition-fast);
}
.q-table tbody tr:hover .pos-set-link,
.pos-set-link:focus-visible {
  opacity: 0.92;
}
.pos-set-link:hover {
  opacity: 1;
  background: var(--color-bg-elevated);
  color: var(--color-accent);
}
.pos-cell-split {
  display: inline-flex;
  align-items: stretch;
  border: 1px solid color-mix(in srgb, var(--color-cost-line) 32%, transparent);
  border-radius: 6px;
  background: color-mix(in srgb, var(--color-cost-line) 9%, transparent);
  overflow: hidden;
  white-space: nowrap;
}
.pos-cell-btn {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  padding: 2px 7px;
  border: none;
  background: transparent;
  cursor: pointer;
  font-family: var(--font-mono);
  font-size: 11.5px;
  transition: background var(--transition-fast);
}
.pos-cell-btn:hover {
  background: color-mix(in srgb, var(--color-cost-line) 15%, transparent);
}
.pos-cell-clear {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  padding: 0;
  border: none;
  border-left: 1px solid color-mix(in srgb, var(--color-cost-line) 26%, transparent);
  background: transparent;
  color: var(--color-cost-line);
  opacity: 0.78;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), opacity var(--transition-fast);
}
.pos-cell-clear:hover {
  background: var(--color-up-bg);
  color: var(--color-up);
  opacity: 1;
}
.pos-pnl { font-weight: var(--font-weight-semibold); }
.pos-pnl.up { color: var(--color-up); }
.pos-pnl.down { color: var(--color-down); }
.pos-cost { font-size: 11px; color: var(--color-text-tertiary); }

/* Container query on .watch-left guarantees + 自选 NEVER clips at any panel width */
@container (max-width: 316px) {
  .wl-top { padding: 8px 9px 6px; gap: 6px; }
  .wl-action-bar, .wl-btns { gap: 2px; }
  .wl-tool-btn { padding: 0 5px; font-size: 11px; gap: 2px; }
  .wl-tool-btn .tool-ico { display: none; }
  .sort-btn { max-width: 78px; }
  .wl-add-btn { padding: 0 6px; font-size: 11px; gap: 2px; }
}

@container (max-width: 268px) {
  .wl-tool-btn.icon-only, .wl-tool-btn svg:first-child { display: none; }
  .sort-btn { max-width: 66px; }
  .portfolio-banner { margin: 6px 8px 4px; padding: 8px 9px; gap: 6px; }
  .pf-stat b { font-size: 13px; }
}

/* ── Responsive Left Panel Widths (toolbar compaction handled by @container above) ── */
@media (max-width: 1360px) {
  .watch-left { width: 252px; }
  .wl-stream-head,
  .stream-row-top,
  .stream-narrow-1line { grid-template-columns: minmax(0, 1fr) 104px; gap: 4px; }
  .wl-stream-head.with-single-spark,
  .stream-narrow-1line.has-inline-spark { grid-template-columns: minmax(0, 1fr) 38px 104px; gap: 4px; }
  .stream-price { font-size: 12px; }
  .stream-pct-pill { min-width: 50px; height: 21px; font-size: 10.5px; padding: 0 4px; }
  .stream-row-r { gap: 4px; }
  .stream-meta { font-size: 9.5px; gap: 4px; }
}

@media (max-width: 1180px) {
  .watch-left { width: 232px; }
  .wl-stream-head { padding: 4px 10px 4px 14px; font-size: 9.5px; }
  .wl-stream-head,
  .wl-stream-head.with-single-spark,
  .stream-row-top,
  .stream-narrow-1line,
  .stream-narrow-1line.has-inline-spark { grid-template-columns: minmax(0, 1fr) 96px; }
  .wl-stream-head .col-h-spark,
  .stream-spark-inline { display: none; }
  .stream-row { min-height: 46px; padding: 5px 8px 5px 12px; }
  .stream-row.is-single-line { min-height: 36px; }
  .stream-row-bottom { gap: 5px; }
  .stream-name { font-size: 12px; }
  .stream-row-r { gap: 4px; }
  .stream-price { font-size: 11.5px; }
  .stream-pct-pill { min-width: 48px; height: 20px; font-size: 10px; padding: 0 4px; }
}

@media (max-width: 960px) {
  .watch-left { width: 216px; }
  .stream-row-bottom { gap: 4px; }
}
</style>
