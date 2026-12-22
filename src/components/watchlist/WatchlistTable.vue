<script setup lang="ts">
import {
  computed,
  defineAsyncComponent,
  defineComponent,
  h,
  inject,
  onMounted,
  onUnmounted,
  ref,
  watch,
  type Component,
} from 'vue';
import { NButton, NDataTable, NDropdown, useMessage } from 'naive-ui';
import type { DataTableColumns, DataTableSortState, DropdownOption } from 'naive-ui';
import { useWatchlistStore } from '@/stores/watchlist';
import { useQuoteStore } from '@/stores/quote';
import { useMarketStore } from '@/stores/market';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import type { BatchGroupAction, BatchGroupResult, WatchItem } from '@/types';
import {
  ArrowDown,
  ArrowUp,
  ArrowUpToLine,
  Check,
  FolderInput,
  FolderMinus,
  FolderPlus,
  Inbox,
  LineChart,
  ListChecks,
  Minus,
  Plus,
  Trash2,
  Upload,
  Wallet,
  Zap,
} from '@lucide/vue';
import { formatAmount, formatPrice, formatVolume, formatCode, cnCategory, getQuotePrecision } from '@/utils/format';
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
import {
  calcPositionPnlPct,
  formatSignedPct,
  isActionableSignal,
  isStrategyEligible,
  signalTone,
  sortItemsByPosition,
  sortItemsBySignal,
  stageLabel,
  summarizeGroupSignals,
  supportsPosition,
  unifiedSignalSortScore,
} from '@/utils/strategyFormat';
import ConfirmDialog from '@/components/common/ConfirmDialog.vue';
import AddStockDialog from './AddStockDialog.vue';
import ImportWatchlistDialog from './ImportWatchlistDialog.vue';
import PositionDialog, { type PositionDialogTarget } from './PositionDialog.vue';
import GroupTabs from './GroupTabs.vue';
import MarketTag from './MarketTag.vue';
import BatchActionBar from './BatchActionBar.vue';
import BatchDeleteDialog from './BatchDeleteDialog.vue';
import DetailLoading from '@/components/detail/DetailLoading.vue';
import { prefetchWhenIdle } from '@/utils/prefetch';
import { CLEAR_INDEX_DETAIL_KEY, OPEN_STRATEGY_PAGE_KEY, type OpenStrategyTarget } from '@/utils/keys';

/**
 * 详情面板懒加载：它（经 KLineChart）把 klinecharts 整包带进来，约 235KB，
 * 只在点开某一行时才用得上。空闲时预取，避免首次点击等 chunk。
 */
const loadStockDetail = () => import('@/components/detail/StockDetail.vue');

const StockDetail = defineAsyncComponent({
  loader: loadStockDetail,
  loadingComponent: defineComponent({
    render: () => h(DetailLoading, { variant: 'stock' }),
  }),
  delay: 120,
});

const watchlist = useWatchlistStore();
const quoteStore = useQuoteStore();
const market = useMarketStore();
const settings = useSettingsStore();
const strategyStore = useStrategyStore();
const message = useMessage();
const showAddDialog = ref(false);
const showImportDialog = ref(false);
const showPositionDialog = ref(false);
const positionTarget = ref<PositionDialogTarget | null>(null);

const indexDetailCoord = inject<{
  clearIndexDetail: () => void;
  registerClearStockFn?: (fn: () => void) => void;
} | undefined>(CLEAR_INDEX_DETAIL_KEY);

const openStrategyPage = inject<((target?: OpenStrategyTarget) => void) | undefined>(OPEN_STRATEGY_PAGE_KEY);

function openPositionFor(row: WatchItem) {
  positionTarget.value = { code: row.code, market: row.market, name: row.name };
  showPositionDialog.value = true;
}

function openPositionByCode(code: string, market: string, name: string) {
  const found = watchlist.items.find((w) => w.code === code && w.market === market);
  positionTarget.value = { code, market, name: found?.name || name };
  showPositionDialog.value = true;
}

onMounted(() => {
  indexDetailCoord?.registerClearStockFn?.(() => {
    selectedRow.value = null;
  });
  prefetchWhenIdle(loadStockDetail);
  window.addEventListener('keydown', onBatchKeydown);
});

onUnmounted(() => {
  window.removeEventListener('keydown', onBatchKeydown);
});

const selectedRow = ref<WatchItem | null>(null);
const virtualView = ref<'none' | 'signals' | 'positions'>('none');
const showSignalsOnly = computed(() => virtualView.value === 'signals');
const showPositionsOnly = computed(() => virtualView.value === 'positions');
const isVirtualView = computed(() => virtualView.value !== 'none');

const allSignalSummary = computed(() =>
  summarizeGroupSignals(watchlist.items, (code, market) => strategyStore.getSignal(code, market)),
);
const unreadAlertKeys = computed(() =>
  strategyStore.getUnreadAlertKeys(settings.tickerSignalAlertMode),
);
const recentAlertKeys = computed(() =>
  strategyStore.getRecentAlertKeys(settings.tickerSignalAlertMode),
);

const orderedWatchItems = computed<WatchItem[]>(() => [
  ...watchlist.groups.flatMap((g) => watchlist.itemsOfGroup(g.id)),
  ...watchlist.items,
]);

const allSignalItems = computed<WatchItem[]>(() =>
  sortItemsBySignal(
    watchlist.items,
    (code, market) => strategyStore.getSignal(code, market),
    recentAlertKeys.value,
  ),
);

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

const positionSignalSummary = computed(() =>
  summarizeGroupSignals(
    positionItems.value,
    (code, market) => strategyStore.getSignal(code, market),
  ),
);

watch(hasPositions, (has) => {
  if (!has && virtualView.value === 'positions') {
    virtualView.value = 'none';
  }
});

const displayedItems = computed<WatchItem[]>(() => {
  if (showSignalsOnly.value) return allSignalItems.value;
  if (showPositionsOnly.value) return positionItems.value;
  return watchlist.visibleItems;
});

function toggleSignalsOnly() {
  const next = virtualView.value !== 'signals';
  virtualView.value = next ? 'signals' : 'none';
  if (next) {
    strategyStore.markAlertsRead();
  } else {
    strategyStore.clearRecentAlerts();
  }
}

function togglePositionsOnly() {
  const wasSignals = virtualView.value === 'signals';
  virtualView.value = virtualView.value === 'positions' ? 'none' : 'positions';
  if (wasSignals) {
    strategyStore.clearRecentAlerts();
  }
}

function exitVirtualView() {
  if (virtualView.value === 'none') return;
  const wasSignals = virtualView.value === 'signals';
  virtualView.value = 'none';
  if (wasSignals) {
    strategyStore.clearRecentAlerts();
  }
}

// ── 列定义 ──
// 表格列按设置里的 key 顺序动态拼装。宽度写死而不是自适应：金融数据列需要
// 数字成列对齐（tabular-nums），自适应宽度会让每次行情跳动都重排列宽。

const COLUMN_WIDTHS: Record<ColumnKey, number> = {
  code: 76,
  name: 190,
  price: 100,
  change_pct: 100,
  change: 90,
  volume: 90,
  turnover: 100,
  turnover_rate: 80,
  signal: 168,
  position: 118,
};

/** 涨跌色列。统一走 .pct-col 的 up/down 类，配色方案切换时无需改这里。 */
function coloredPct(row: WatchItem, text: string) {
  const q = quoteStore.getQuote(row.code, row.market);
  if (!q) return '--';
  return h('span', { class: `pct-col ${q.change_pct >= 0 ? 'up' : 'down'}` }, text);
}

/** 可排序的数值列。排除 code/name —— 它们是字符串，做减法没有意义。 */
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
  const sig = isStrategyEligible(row.code, row.market)
    ? strategyStore.getSignal(row.code, row.market)
    : undefined;
  return unifiedSignalSortScore(sig);
}

/** 列比较：表头 sorter 与 Shift 连选用的视觉顺序必须走同一套，否则连选会对错行。 */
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

function buildColumn(key: ColumnKey): DataTableColumns<WatchItem>[number] {
  const width = COLUMN_WIDTHS[key];
  const title = columnLabel(key);

  switch (key) {
    case 'code':
      return {
        title, key, width,
        render: (row) => h('span', { class: 'code-text' }, formatCode(row.code)),
      };
    case 'name':
      return {
        title, key, width,
        render: (row) => {
          const children = [
            h(MarketTag, { code: row.code, category: cnCategory(row.code) }),
            h('span', { class: 'name-text' }, row.name),
          ];
          if (isVirtualView.value) {
            const gNames = watchlist.groupsOf(row.id).map((g) => g.name);
            if (gNames.length > 0) {
              const label = gNames.length > 1 ? `${gNames[0]}+${gNames.length - 1}` : gNames[0];
              children.push(
                h(
                  'span',
                  {
                    class: 'row-group-tag',
                    title: `所属分组：${gNames.join('、')}`,
                  },
                  label,
                ),
              );
            }
          }
          // 老用户若在已保存列配置里未勾选「策略信号」列，仍对强信号在名称右侧附一颗紧凑徽章，避免漏看
          if (!settings.watchlistColumns.includes('signal') && isStrategyEligible(row.code, row.market)) {
            const sig = strategyStore.getSignal(row.code, row.market);
            if (sig && isActionableSignal(sig.kind)) {
              children.push(
                h(
                  'span',
                  {
                    class: `inline-sig-pill sig-${signalTone(sig.kind)}`,
                    title: `${sig.strategy_name} · ${sig.reason}`,
                  },
                  sig.badge_text,
                ),
              );
            }
          }
          return h('div', { class: 'name-cell' }, children);
        },
      };
    case 'price':
      return {
        title, key, width, sorter: (a, b) => compareByColumn(a, b, 'price'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q) return '--';
          return coloredPct(row, formatPrice(q.price, '--', getQuotePrecision(row.code, q.price)));
        },
      };
    case 'change_pct':
      return {
        title, key, width, sorter: (a, b) => compareByColumn(a, b, 'change_pct'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q) return '--';
          return coloredPct(row, `${q.change_pct >= 0 ? '+' : ''}${q.change_pct.toFixed(2)}%`);
        },
      };
    case 'change':
      return {
        title, key, width, sorter: (a, b) => compareByColumn(a, b, 'change'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q) return '--';
          // ETF/LOF 固定 3 位：涨跌额与价格同精度，整分变化也显示 +0.010 而不是 +0.01
          return coloredPct(row, `${q.change >= 0 ? '+' : ''}${formatPrice(q.change, '--', getQuotePrecision(row.code, q.change))}`);
        },
      };
    case 'volume':
      return {
        title, key, width, sorter: (a, b) => compareByColumn(a, b, 'volume'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q || q.volume == null) return '--';
          return h('span', formatVolume(q.volume));
        },
      };
    case 'turnover':
      return {
        title, key, width, sorter: (a, b) => compareByColumn(a, b, 'turnover'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q || q.turnover == null) return '--';
          return h('span', formatAmount(q.turnover, '0'));
        },
      };
    case 'turnover_rate':
      return {
        title, key, width, sorter: (a, b) => compareByColumn(a, b, 'turnover_rate'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q || q.turnover_rate == null) return '--';
          return h('span', `${q.turnover_rate.toFixed(2)}%`);
        },
      };
    case 'signal':
      return {
        title,
        key,
        width,
        sorter: (a: WatchItem, b: WatchItem) => compareByColumn(a, b, 'signal'),
        render: (row) => {
          if (!isStrategyEligible(row.code, row.market)) {
            return h('span', { class: 'sig-muted', title: '仅支持 A 股个股与场内 ETF' }, '--');
          }
          const sig = strategyStore.getSignal(row.code, row.market);
          if (!sig) {
            return h('span', { class: 'sig-muted' }, '分析中');
          }
          const sc = sig.strength_context ?? null;
          const hasStrength = Boolean(sc && sc.tag);
          const stopVal = sig.stop_loss_price ?? sig.n_stop_price;
          const tooltipParts = [
            `${sig.stage ? stageLabel(sig.stage) : sig.strategy_name} | ${sig.reason}`,
            stopVal ? `N字止损 ${stopVal.toFixed(2)}` : '',
            sig.intraday_tag ? `分时：${sig.intraday_tag}` : '',
            hasStrength && sc?.note ? `强弱：${sc.note}` : '',
          ].filter(Boolean);
          const tooltip = tooltipParts.join(' | ');

          if (sig.kind === 'neutral' && hasStrength && sc) {
            const sTone = sc.tone || 'weak';
            return h(
              'div',
              {
                class: [
                  'sig-cell',
                  `sig-strength-${sTone}`,
                  'is-strength-only',
                  { 'is-tentative': sc.phase === 'early' },
                ],
                title: tooltip,
              },
              [
                h('span', { class: 'sig-pill' }, sig.badge_text || sc.label),
                sc.metric_text ? h('span', { class: 'sig-wr tabular-nums' }, sc.metric_text) : null,
              ],
            );
          }

          const tone = signalTone(sig.kind);
          const pbMeta =
            sig.pullback_days && sig.pullback_depth_pct
              ? `${sig.pullback_days}d-${Math.round(sig.pullback_depth_pct)}%`
              : '';
          const isNew = recentAlertKeys.value.has(`${row.market}:${row.code}`);
          return h(
            'div',
            {
              class: `sig-cell sig-${tone}`,
              title: tooltip,
            },
            [
              isNew ? h('span', { class: 'sig-new-tag' }, '新') : null,
              h('span', { class: 'sig-pill' }, sig.badge_text),
              hasStrength && sc?.short_tag
                ? h(
                    'span',
                    {
                      class: ['sig-strength-chip', `sc-${sc.tone || 'weak'}`, { 'is-tentative': sc.phase === 'early' }],
                    },
                    sc.short_tag,
                  )
                : null,
              sig.kind === 'neutral' && pbMeta
                ? h('span', { class: 'sig-wr tabular-nums' }, pbMeta)
                : stopVal && (sig.kind === 'buy' || sig.kind === 'stop_loss')
                  ? h('span', { class: 'sig-wr tabular-nums' }, `止${stopVal.toFixed(2)}`)
                  : null,
            ],
          );
        },
      };
    case 'position':
      return {
        title,
        key,
        width,
        sorter: (a: WatchItem, b: WatchItem) => compareByColumn(a, b, 'position'),
        render: (row) => {
          if (!supportsPosition(row.code, row.market)) {
            return h('span', { class: 'sig-muted' }, '--');
          }
          const pos = strategyStore.getPosition(row.code, row.market);
          if (!pos) {
            return h(
              'button',
              {
                class: 'pos-set-link',
                title: '点击录入持仓成本与自定义止盈止损',
                onClick: (e: MouseEvent) => {
                  e.stopPropagation();
                  openPositionFor(row);
                },
              },
              '记持仓',
            );
          }
          const q = quoteStore.getQuote(row.code, row.market);
          const prec = getQuotePrecision(row.code, q?.price ?? pos.cost_price);
          const pnl = calcPositionPnlPct(q?.price, pos.cost_price);
          return h(
            'button',
            {
              class: 'pos-cell-btn tabular-nums',
              title: `成本 ${pos.cost_price.toFixed(prec)}${pos.quantity != null && pos.quantity > 0 ? ` · ${pos.quantity}股` : ''}，点击修改`,
              onClick: (e: MouseEvent) => {
                e.stopPropagation();
                openPositionFor(row);
              },
            },
            [
              pnl !== null
                ? h('span', { class: `pos-pnl ${pnl >= 0 ? 'up' : 'down'}` }, formatSignedPct(pnl, 1))
                : h('span', { class: 'sig-muted' }, '--'),
              h('span', { class: 'pos-cost' }, pos.cost_price.toFixed(prec)),
            ],
          );
        },
      };
  }
}

/**
 * 列配置 + 默认排序一起决定表格形态。
 *
 * `defaultSortOrder` 是 naive-ui 的**非受控**初值：只在表格挂载时生效一次。
 * 这正好符合「默认排序」的语义（点列头临时改排，不该被设置覆盖），但代价是
 * 改完设置必须重新挂载表格才生效 —— AppLayout 用 v-if 切换设置页与看盘界面，
 * 返回时表格本来就会重建，所以这点自动成立。
 */
const batchMode = ref(false);
const selectedWatchIds = ref<Set<number>>(new Set());
const selectionAnchorId = ref<number | null>(null);
const batchBusy = ref(false);
const showBatchDeleteConfirm = ref(false);
const batchPopoverOpen = ref(false);
const draggingWatchIds = ref<number[]>([]);

const activeSort = ref<{ key: ColumnKey; order: 'ascend' | 'descend' } | null>(
  settings.watchlistDefaultSort ? { ...settings.watchlistDefaultSort } : null,
);

const visualDisplayedItems = computed<WatchItem[]>(() => {
  const items = displayedItems.value.slice();
  const sort = activeSort.value;
  if (!sort) return items;
  const dir = sort.order === 'descend' ? -1 : 1;
  items.sort((a, b) => dir * compareByColumn(a, b, sort.key));
  return items;
});

const visualDisplayedIds = computed<number[]>(() => visualDisplayedItems.value.map((i) => i.id));

const selectedWatchItems = computed(() =>
  visualDisplayedItems.value.filter((item) => selectedWatchIds.value.has(item.id)),
);

const removePreview = computed(() =>
  computeBatchRemoveFromGroupPreview(
    watchlist.groups,
    watchlist.activeGroupId,
    [...selectedWatchIds.value],
  ),
);

function enterBatchMode(preselectId?: number) {
  batchMode.value = true;
  selectedRow.value = null;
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

function onBatchKeydown(e: KeyboardEvent) {
  if (e.key !== 'Escape' || !batchMode.value) return;
  const target = e.target as HTMLElement | null;
  if (
    target instanceof HTMLInputElement
    || target instanceof HTMLTextAreaElement
    || target?.isContentEditable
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
  ) {
    return;
  }
  exitBatchMode();
}

watch(
  [() => watchlist.activeGroupId, virtualView],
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

const columns = computed<DataTableColumns<WatchItem>>(() => {
  const def = settings.watchlistDefaultSort;
  const dataCols = settings.watchlistColumns.map((key) => {
    const col = buildColumn(key);
    if (def && def.key === key) {
      return { ...col, defaultSortOrder: def.order };
    }
    return col;
  });
  if (!batchMode.value) return dataCols;

  const visibleIds = visualDisplayedIds.value;
  const selectedCount = visibleIds.filter((id) => selectedWatchIds.value.has(id)).length;
  const allSelected = visibleIds.length > 0 && selectedCount === visibleIds.length;
  const someSelected = selectedCount > 0 && !allSelected;
  return [
    {
      title: () => h(
        'button',
        {
          type: 'button',
          class: ['batch-check', allSelected || someSelected ? 'is-checked' : ''],
          role: 'checkbox',
          'aria-checked': allSelected ? 'true' : someSelected ? 'mixed' : 'false',
          'aria-label': allSelected ? '取消全选' : '全选当前列表',
          onClick: (e: MouseEvent) => {
            e.stopPropagation();
            if (allSelected) clearBatchSelection();
            else selectAllVisible();
          },
        },
        allSelected ? [h(Check, { size: 12 })] : someSelected ? [h(Minus, { size: 12 })] : [],
      ),
      key: '__batch_select',
      width: 38,
      align: 'center',
      render: (row) => {
        const checked = selectedWatchIds.value.has(row.id);
        return h(
          'button',
          {
            type: 'button',
            class: ['batch-check', checked ? 'is-checked' : ''],
            role: 'checkbox',
            'aria-checked': checked ? 'true' : 'false',
            'aria-label': checked ? `取消选择 ${row.name}` : `选择 ${row.name}`,
            onClick: (e: MouseEvent) => {
              e.stopPropagation();
              applyBatchToggle(row.id, e.shiftKey);
            },
          },
          checked ? [h(Check, { size: 12 })] : [],
        );
      },
    },
    ...dataCols,
  ];
});

// ── 右键菜单 ──

const ctxX = ref(0);
const ctxY = ref(0);
const ctxItem = ref<WatchItem | null>(null);
const showCtxMenu = ref(false);

function handleContextMenu(e: MouseEvent, row: WatchItem) {
  e.preventDefault();
  // 菜单大致尺寸，用来把位置夹进视口
  const menuW = 188;
  const menuH = 280;
  ctxX.value = Math.min(e.clientX, window.innerWidth - menuW);
  ctxY.value = Math.min(e.clientY, window.innerHeight - menuH);
  ctxItem.value = row;
  showCtxMenu.value = true;
}

/** 当前分组里的位置，用于禁用首/末行的上移/下移。 */
const ctxIndex = computed(() =>
  ctxItem.value ? watchlist.visibleItems.findIndex((i) => i.id === ctxItem.value!.id) : -1,
);

/**
 * 「从本组移除」在只剩这一个分组时与「删除自选」是同一件事（后端会连股票
 * 一起删掉），菜单里直接不出现这一项 —— 两条同名菜单项只会让人以为其中一个
 * 更轻。删除的确认交给「删除自选」那条统一做。
 */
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

/**
 * 「添加到分组」子菜单：多归属，所以是**勾选**而不是单选移动。
 * 勾选状态来自每只股票当前的分组集合。
 */
const groupOptions = computed<DropdownOption[]>(() => {
  const item = ctxItem.value;
  if (!item) return [];
  const memberOf = new Set(watchlist.groupsOf(item.id).map((g) => g.id));
  return watchlist.groups.map((g) => ({
    key: `grp:${g.id}`,
    label: g.name,
    // naive-ui 的 dropdown 没有 checkbox 类型，用 icon 位置画勾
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

const ctxEligible = computed(() =>
  ctxItem.value ? isStrategyEligible(ctxItem.value.code, ctxItem.value.market) : false,
);
const ctxSupportsPosition = computed(() =>
  ctxItem.value ? supportsPosition(ctxItem.value.code, ctxItem.value.market) : false,
);
const ctxHasPosition = computed(() =>
  ctxItem.value ? Boolean(strategyStore.getPosition(ctxItem.value.code, ctxItem.value.market)) : false,
);

const iconPosition = renderMenuIcon(Wallet);
const iconStrategy = renderMenuIcon(LineChart);

const ctxOptions = computed<DropdownOption[]>(() => [
  ...(isVirtualView.value
    ? []
    : [
        { label: '置顶', key: 'top', icon: iconTop, disabled: ctxIndex.value <= 0 },
        { label: '上移', key: 'up', icon: iconUp, disabled: ctxIndex.value <= 0 },
        { label: '下移', key: 'down', icon: iconDown, disabled: ctxIndex.value >= watchlist.visibleItems.length - 1 },
        { type: 'divider' as const, key: 'd1' },
      ]),
  ...(ctxSupportsPosition.value || ctxEligible.value
    ? [
        ...(ctxSupportsPosition.value
          ? [{ label: ctxHasPosition.value ? '编辑持仓成本…' : '设置持仓成本…', key: 'position', icon: iconPosition }]
          : []),
        ...(ctxEligible.value && openStrategyPage
          ? [{ label: '查看策略回测详情', key: 'strategy', icon: iconStrategy }]
          : []),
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
  { type: 'divider', key: 'd2' },
  // 跨分组聚合视图不对应单一分组，不提供「从本组移除」；只剩一个分组时也不重复列出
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
    // 后端也会拒绝空集合，但这里先给出可执行的解释，而不是把原始报错甩给用户
    message.warning('至少要属于一个分组。如果确实不需要了，请用「删除自选」。');
    return;
  }
  void watchlist.setWatchGroups(item.id, next);
}

/**
 * 右键菜单里的「删除自选」不可逆，先过一道确认框。
 *
 * 确认框里要说明它会从哪些分组里消失 —— 多归属下用户往往正看着某一个分组，
 * 「删除自选」删的是股票池里的整条记录，不只是当前分组里的那一行。
 */
const pendingDelete = ref<WatchItem | null>(null);

/** 待删自选当前所属的分组，确认框用它说明会从哪些分组里消失。 */
const pendingGroups = computed(() =>
  pendingDelete.value ? watchlist.groupsOf(pendingDelete.value.id) : [],
);

/**
 * 名称逐个列出，而不是只说「所有分组」：多归属下用户往往正看着某一个分组，
 * 需要知道删除会连带影响其它分组。
 */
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
    case 'strategy':
      openStrategyPage?.({ code: item.code, market: item.market });
      break;
    case 'batch':
      enterBatchMode(item.id);
      break;
    case 'remove':
      // 这一项只在「还有别的分组」时出现（见 isOnlyGroup），只是移除归属
      await watchlist.removeFromActiveGroup(item.id);
      break;
    case 'delete':
      pendingDelete.value = item;
      break;
  }
}

const emptyGroupName = computed(() => watchlist.groupName(watchlist.activeGroupId));

// ── 表格行拖拽排序（仅在未按列排序时启用） ──

const isColumnSorted = computed(() => activeSort.value !== null);

function handleSorterChange(sorter: DataTableSortState | DataTableSortState[] | null) {
  if (!sorter) {
    activeSort.value = null;
    return;
  }
  const list = Array.isArray(sorter) ? sorter : [sorter];
  const active = list.find((s) => s.order === 'ascend' || s.order === 'descend');
  if (!active || (active.order !== 'ascend' && active.order !== 'descend')) {
    activeSort.value = null;
    return;
  }
  activeSort.value = {
    key: String(active.columnKey) as ColumnKey,
    order: active.order,
  };
}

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

function selectByCode(code: string, market: string) {
  const found = watchlist.items.find((w) => w.code === code && w.market === market);
  if (!found) return;
  virtualView.value = 'none';
  const groups = watchlist.groupsOf(found.id);
  if (groups.length > 0 && !groups.some((g) => g.id === watchlist.activeGroupId)) {
    watchlist.activeGroupId = groups[0].id;
  }
  indexDetailCoord?.clearIndexDetail?.();
  selectedRow.value = found;
}

defineExpose({
  clearSelection: () => { selectedRow.value = null; },
  selectByCode,
  openPositionByCode,
});
</script>

<template>
  <div class="watchlist-container">
    <div class="watchlist-header">
      <GroupTabs
        :signals-filter-active="isVirtualView"
        :dragging-watch-ids="draggingWatchIds"
        @select-group="exitVirtualView"
        @drop-watches="handleDropWatchesToGroup"
      />
      <div class="header-actions">
        <button
          type="button"
          class="signals-toggle-btn"
          :class="[
            `tone-${allSignalSummary.topTone}`,
            {
              active: showSignalsOnly,
              'has-signals': allSignalSummary.actionableCount > 0,
              'is-unread': unreadAlertKeys.size > 0,
            },
          ]"
          :aria-pressed="showSignalsOnly"
          :title="
            allSignalSummary.actionableCount > 0
              ? `跨分组汇总全部有买卖点信号的自选：${allSignalSummary.tooltip}`
              : '跨分组汇总买卖点信号（当前暂无信号）'
          "
          @click="toggleSignalsOnly"
        >
          <Zap :size="13" aria-hidden="true" />
          <span>买卖点</span>
          <span v-if="allSignalSummary.actionableCount > 0" class="signals-cnt tabular-nums">{{
            allSignalSummary.actionableCount
          }}</span>
        </button>
        <button
          v-if="hasPositions"
          type="button"
          class="positions-toggle-btn"
          :class="{ active: showPositionsOnly }"
          :aria-pressed="showPositionsOnly"
          :title="
            positionSignalSummary.actionableCount > 0
              ? `跨分组汇总全部已录持仓（共 ${positionItems.length} 只）· ${positionSignalSummary.tooltip}`
              : `跨分组汇总全部已录持仓（共 ${positionItems.length} 只）`
          "
          @click="togglePositionsOnly"
        >
          <Wallet :size="13" aria-hidden="true" />
          <span>持仓</span>
          <span
            v-if="positionSignalSummary.actionableCount > 0"
            class="pos-sig-dot"
            :class="`tone-${positionSignalSummary.topTone}`"
            aria-hidden="true"
          />
          <span class="positions-cnt tabular-nums">{{ positionItems.length }}</span>
        </button>
        <button
          v-if="watchlist.items.length > 0"
          type="button"
          class="batch-toggle-btn"
          :class="{ active: batchMode }"
          :aria-pressed="batchMode"
          :title="batchMode ? '退出批量调整' : '批量调整分组'"
          @click="toggleBatchMode"
        >
          <ListChecks :size="13" aria-hidden="true" />
          <span>{{ batchMode ? '完成' : '批量' }}</span>
        </button>
        <button
          class="import-btn"
          @click="showImportDialog = true"
          aria-label="导入自选"
        >
          <Upload :size="14" aria-hidden="true" />
          导入自选
        </button>
        <button class="add-btn" @click="showAddDialog = true" aria-label="添加自选股票">
          <Plus :size="14" aria-hidden="true" />
          添加自选
        </button>
      </div>
    </div>

    <BatchActionBar
      v-if="batchMode"
      :selected-count="selectedWatchIds.size"
      :total-count="visualDisplayedIds.length"
      :is-virtual-view="isVirtualView"
      :active-group-id="watchlist.activeGroupId"
      :active-group-name="watchlist.groupName(watchlist.activeGroupId)"
      :groups="watchlist.groups"
      :removable-count="removePreview.removableIds.length"
      :protected-only-group-count="removePreview.protectedOnlyGroupIds.length"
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
      @request-delete="showBatchDeleteConfirm = true"
      @popover-open-change="batchPopoverOpen = $event"
    />

    <div v-if="watchlist.error" class="error-state" role="alert">
      <p class="error-text">{{ watchlist.error }}</p>
      <NButton size="tiny" @click="watchlist.fetchWatchlist()">重试</NButton>
    </div>
    <div v-else-if="displayedItems.length === 0" class="empty-state">
      <Inbox class="empty-icon" :size="32" aria-hidden="true" />
      <template v-if="showSignalsOnly">
        <p class="empty-text">当前全自选暂无买卖点信号</p>
        <p class="empty-hint">盘中 A 股触发推荐买点、临近买点、卖点或止损时会自动汇总到这里</p>
        <NButton size="tiny" @click="exitVirtualView">返回当前分组</NButton>
      </template>
      <template v-else-if="showPositionsOnly">
        <p class="empty-text">当前暂无已录持仓</p>
        <p class="empty-hint">录入持仓成本后会自动跨分组汇总到这里</p>
        <NButton size="tiny" @click="exitVirtualView">返回当前分组</NButton>
      </template>
      <!-- 区分「整个自选是空的」与「只是这个分组空」：后者用户会以为数据丢了 -->
      <template v-else-if="watchlist.items.length === 0">
        <p class="empty-text">暂无自选股票</p>
        <p class="empty-hint">点击「添加自选」搜索并添加股票</p>
      </template>
      <template v-else>
        <p class="empty-text">「{{ emptyGroupName }}」分组下暂无自选</p>
        <p class="empty-hint">切换到其它分组，或点上方「添加自选」加入本组</p>
      </template>
    </div>

    <NDataTable
      v-else
      :columns="columns"
      :data="displayedItems"
      :row-key="(row: WatchItem) => row.id"
      :bordered="false"
      :single-line="true"
      size="small"
      :row-props="(row: WatchItem) => ({
        draggable: rowDraggable,
        class: [
          dragRowId === row.id ? 'row-dragging' : '',
          overRowId === row.id && !dropAfter ? 'row-drop-before' : '',
          overRowId === row.id && dropAfter ? 'row-drop-after' : '',
          batchMode && selectedWatchIds.has(row.id) ? 'row-batch-selected' : '',
        ].filter(Boolean).join(' '),
        style: `height: 36px; cursor: pointer; ${
          !batchMode && selectedRow?.id === row.id
            ? 'background: var(--color-bg-elevated, rgba(255,255,255,0.04))'
            : ''
        }`,
        onContextmenu: (e: MouseEvent) => handleContextMenu(e, row),
        onDragstart: (e: DragEvent) => handleRowDragStart(row, e),
        onDragover: (e: DragEvent) => onRowDragOver(row.id, e),
        onDrop: (e: DragEvent) => onRowDrop(e),
        onDragend: handleRowDragEnd,
        onClick: (e: MouseEvent) => {
          if (batchMode) {
            applyBatchToggle(row.id, e.shiftKey);
            return;
          }
          if (e.ctrlKey || e.metaKey) {
            enterBatchMode(row.id);
            return;
          }
          if (selectedRow?.id === row.id) {
            selectedRow = null;
          } else {
            indexDetailCoord?.clearIndexDetail();
            // 详情面板要占竖向空间,先把同样吃高度的市场概览收起(已折叠时是 no-op)
            market.setExpanded(false);
            selectedRow = row;
          }
        }
      })"
      flex-height
      class="watchlist-table"
      @update:sorter="handleSorterChange"
    />

    <StockDetail
      v-if="selectedRow"
      :item="selectedRow"
      @close="selectedRow = null"
    />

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
.watchlist-container {
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  padding: 0 var(--space-4);
}
.watchlist-header {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: var(--space-3);
  /* 下留 8px：分组标签原本直接压在分隔线上，标签文字与线之间只剩标签自身
     的内边距，视觉上"触底"。8px 也符合 4/8 间距节奏。标签的选中下划线跟着
     标签一起上移 —— 它是标签自身的状态指示，不必贴在分隔线上。 */
  padding: var(--space-2) 0;
  flex-shrink: 0;
  border-bottom: 1px solid var(--color-border-0);
}
/* 导入是低频操作，做成描边按钮 —— 每个区域只留一个主按钮（添加自选） */
.header-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  margin-bottom: 2px;
  flex-shrink: 0;
}
.import-btn {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 0 10px;
  height: 28px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
  transition: border-color var(--transition-fast), color var(--transition-fast),
    background var(--transition-fast);
}
.signals-toggle-btn {
  --st-color: var(--color-text-secondary);
  --st-bg: transparent;
  --st-border: var(--color-border-1);
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 0 9px;
  height: 28px;
  border: 1px solid var(--st-border);
  border-radius: var(--radius-sm);
  background: var(--st-bg);
  color: var(--st-color);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}
.signals-toggle-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
}
.signals-toggle-btn.has-signals.tone-buy {
  --st-color: var(--color-up);
  --st-bg: var(--color-up-bg);
  --st-border: color-mix(in srgb, var(--color-up) 35%, transparent);
}
.signals-toggle-btn.has-signals.tone-sell,
.signals-toggle-btn.has-signals.tone-stop {
  --st-color: var(--color-down);
  --st-bg: var(--color-down-bg);
  --st-border: color-mix(in srgb, var(--color-down) 35%, transparent);
}
.signals-toggle-btn.has-signals.tone-watch {
  --st-color: var(--color-warning);
  --st-bg: var(--color-warning-bg);
  --st-border: color-mix(in srgb, var(--color-warning) 35%, transparent);
}
.signals-toggle-btn.active {
  border-color: var(--st-color);
  box-shadow: inset 0 0 0 1px var(--st-color);
}
.signals-toggle-btn.active:not(.has-signals) {
  --st-color: var(--color-accent);
  --st-bg: var(--color-accent-dim);
  --st-border: var(--color-accent);
}
.signals-toggle-btn.is-unread {
  animation: signals-btn-pulse 1.6s ease-in-out infinite;
}
.signals-cnt {
  padding: 0 4px;
  border-radius: 9999px;
  background: color-mix(in srgb, var(--st-color) 18%, transparent);
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: var(--font-weight-semibold);
  line-height: 15px;
}
.positions-toggle-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 0 9px;
  height: 28px;
  border: 1px solid color-mix(in srgb, var(--color-cost-line) 38%, transparent);
  border-radius: var(--radius-sm);
  background: color-mix(in srgb, var(--color-cost-line) 10%, transparent);
  color: var(--color-cost-line);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}
.positions-toggle-btn:hover {
  border-color: var(--color-cost-line);
  background: color-mix(in srgb, var(--color-cost-line) 16%, transparent);
}
.positions-toggle-btn.active {
  border-color: var(--color-cost-line);
  background: color-mix(in srgb, var(--color-cost-line) 18%, transparent);
  box-shadow: inset 0 0 0 1px var(--color-cost-line);
  font-weight: var(--font-weight-semibold);
}
.positions-cnt {
  padding: 0 4px;
  border-radius: 9999px;
  background: color-mix(in srgb, var(--color-cost-line) 18%, transparent);
  font-family: var(--font-mono);
  font-size: 10.5px;
  font-weight: var(--font-weight-semibold);
  line-height: 15px;
}
.pos-sig-dot {
  width: 5px;
  height: 5px;
  border-radius: 9999px;
  flex-shrink: 0;
}
.pos-sig-dot.tone-buy { background: var(--color-up); }
.pos-sig-dot.tone-sell,
.pos-sig-dot.tone-stop { background: var(--color-down); }
.pos-sig-dot.tone-watch { background: var(--color-warning); }
@keyframes signals-btn-pulse {
  0%, 100% {
    box-shadow: 0 0 0 0 color-mix(in srgb, var(--st-color) 45%, transparent);
  }
  50% {
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--st-color) 0%, transparent);
  }
}
@media (prefers-reduced-motion: reduce) {
  .signals-toggle-btn.is-unread {
    animation: none;
  }
}
.batch-toggle-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 0 9px;
  height: 28px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
}
.batch-toggle-btn:hover,
.batch-toggle-btn.active {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
.import-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
.import-btn:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: 1px;
}
.add-btn {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 0 12px;
  height: 28px;
  border: none;
  border-radius: var(--radius-sm);
  background: var(--color-accent);
  color: #fff;
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
  flex-shrink: 0;
  transition: filter var(--transition-fast);
}
.add-btn:hover {
  filter: brightness(1.15);
}
.add-btn:active {
  filter: brightness(0.9);
}

.empty-state {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  color: var(--color-text-tertiary);
}
.empty-icon { color: var(--color-text-tertiary); opacity: 0.4; }
.empty-text { font-size: var(--text-md); font-weight: var(--font-weight-medium); color: var(--color-text-secondary); }
.empty-hint { font-size: var(--text-xs); }
.error-state {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-3);
}
.error-text {
  font-size: var(--text-sm);
  color: var(--color-warning);
  text-align: center;
  max-width: 300px;
}

:deep(.watchlist-table) {
  flex: 1;
  /* 详情面板有固定高度，表格必须能缩到 0 而不是撑住 min-content，否则二者合力
     再次超出容器（详情底部被裁）。overflow:hidden 防止极短窗口下被压到 0 时
     表头（sticky 层）溢出到详情标题上方。 */
  min-height: 0;
  overflow: hidden;
  margin-top: var(--space-1);
}
/* P&L color classes (used via render functions) */
:deep(.pct-col) { font-weight: 500; }
:deep(.pct-col.up) { color: var(--color-up); }
:deep(.pct-col.down) { color: var(--color-down); }
/* 列渲染内容由 NDataTable 挂载，scoped 样式需用 :deep() 才能生效 */
:deep(.code-text) {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
:deep(.name-cell) {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
:deep(.name-text) {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
:deep(tr.row-dragging) {
  opacity: 0.4;
}
:deep(tr.row-drop-before td) {
  box-shadow: inset 0 2px 0 var(--color-accent);
}
:deep(tr.row-drop-after td) {
  box-shadow: inset 0 -2px 0 var(--color-accent);
}
:deep(tr.row-batch-selected td) {
  background: var(--color-accent-dim);
}
:deep(.batch-check) {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 16px;
  height: 16px;
  padding: 0;
  border: 1px solid var(--color-border-1);
  border-radius: 3px;
  background: var(--color-surface-0);
  color: var(--color-accent);
  cursor: pointer;
}
:deep(.batch-check.is-checked) {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
}
:deep(.sig-muted) {
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
}
:deep(.sig-cell) {
  --sig-color: var(--color-text-secondary);
  --sig-bg: var(--color-surface-2);
  display: inline-flex;
  align-items: center;
  gap: 5px;
  white-space: nowrap;
}
:deep(.sig-cell.sig-buy),
:deep(.inline-sig-pill.sig-buy) {
  --sig-color: var(--color-up);
  --sig-bg: var(--color-up-bg);
}
:deep(.sig-cell.sig-watch),
:deep(.inline-sig-pill.sig-watch) {
  --sig-color: var(--color-warning);
  --sig-bg: var(--color-warning-bg);
}
:deep(.sig-cell.sig-sell),
:deep(.sig-cell.sig-stop),
:deep(.inline-sig-pill.sig-sell),
:deep(.inline-sig-pill.sig-stop) {
  --sig-color: var(--color-down);
  --sig-bg: var(--color-down-bg);
}
:deep(.sig-cell.sig-hold) {
  --sig-color: var(--color-accent);
  --sig-bg: var(--color-accent-dim);
}
:deep(.sig-cell.sig-strength-up) {
  --sig-color: var(--color-up);
  --sig-bg: var(--color-up-bg);
}
:deep(.sig-cell.sig-strength-down) {
  --sig-color: var(--color-down);
  --sig-bg: var(--color-down-bg);
}
:deep(.sig-cell.sig-strength-weak) {
  --sig-color: var(--color-text-secondary);
  --sig-bg: var(--color-surface-2);
}
:deep(.sig-cell.is-strength-only .sig-pill) {
  font-weight: var(--font-weight-medium);
}
:deep(.sig-cell.is-tentative .sig-pill) {
  border: 1px dashed color-mix(in srgb, var(--sig-color) 45%, transparent);
  opacity: 0.82;
}
:deep(.sig-strength-chip) {
  --sc-color: var(--color-text-secondary);
  --sc-bg: var(--color-surface-2);
  flex-shrink: 0;
  padding: 0 4px;
  border-radius: 3px;
  background: var(--sc-bg);
  color: var(--sc-color);
  font-size: 9.5px;
  font-weight: var(--font-weight-medium);
  line-height: 15px;
}
:deep(.sig-strength-chip.sc-up) {
  --sc-color: var(--color-up);
  --sc-bg: var(--color-up-bg);
}
:deep(.sig-strength-chip.sc-down) {
  --sc-color: var(--color-down);
  --sc-bg: var(--color-down-bg);
}
:deep(.sig-strength-chip.sc-weak) {
  --sc-color: var(--color-text-secondary);
  --sc-bg: var(--color-surface-2);
}
:deep(.sig-strength-chip.is-tentative) {
  border: 1px dashed color-mix(in srgb, var(--sc-color) 45%, transparent);
  opacity: 0.82;
}
:deep(.sig-pill) {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--sig-bg);
  color: var(--sig-color);
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  line-height: 1.35;
}
:deep(.sig-new-tag) {
  flex-shrink: 0;
  padding: 0 3.5px;
  border-radius: 3px;
  background: var(--sig-color);
  color: #fff;
  font-size: 9.5px;
  font-weight: var(--font-weight-semibold);
  line-height: 14px;
}
:deep(.row-group-tag) {
  flex-shrink: 0;
  padding: 0 4px;
  border-radius: 3px;
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
  font-size: 10px;
  line-height: 15px;
}
:deep(.sig-wr) {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--color-text-tertiary);
}
:deep(.inline-sig-pill) {
  flex-shrink: 0;
  padding: 0 4px;
  border-radius: 3px;
  background: var(--sig-bg);
  color: var(--sig-color);
  font-size: 10px;
  font-weight: var(--font-weight-semibold);
  line-height: 1.4;
}
:deep(.pos-set-link) {
  padding: 1px 6px;
  border: 1px dashed var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
  transition: border-color var(--transition-fast), color var(--transition-fast);
}
:deep(.pos-set-link:hover) {
  border-color: var(--color-accent);
  color: var(--color-accent);
}
:deep(.pos-cell-btn) {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  padding: 1px 4px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  cursor: pointer;
  font-family: var(--font-mono);
  font-size: 11.5px;
}
:deep(.pos-cell-btn:hover) {
  background: var(--color-surface-2);
}
:deep(.pos-pnl) {
  font-weight: var(--font-weight-semibold);
}
:deep(.pos-pnl.up) { color: var(--color-up); }
:deep(.pos-pnl.down) { color: var(--color-down); }
:deep(.pos-cost) {
  font-size: 10.5px;
  color: var(--color-text-tertiary);
}
</style>
