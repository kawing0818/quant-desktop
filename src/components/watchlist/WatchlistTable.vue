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
import { invoke } from '@tauri-apps/api/core';
import { NButton, NDataTable, NDropdown, useMessage } from 'naive-ui';
import type { DataTableColumns, DataTableSortState, DropdownOption } from 'naive-ui';
import { useWatchlistStore } from '@/stores/watchlist';
import { useQuoteStore } from '@/stores/quote';
import { useMarketStore } from '@/stores/market';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import type { StockStrengthRadar, WatchItem } from '@/types';
import {
  ArrowDown,
  ArrowUp,
  ArrowUpToLine,
  Check,
  FolderMinus,
  FolderPlus,
  Inbox,
  LineChart,
  Plus,
  Trash2,
  Upload,
  Wallet,
  Zap,
} from '@lucide/vue';
import { formatAmount, formatPrice, formatVolume, formatCode, formatIndexCode, cnCategory, getQuotePrecision } from '@/utils/format';
import { columnLabel, type ColumnKey } from '@/utils/prefs';
import {
  evaluateLiveStrengthRadar,
  getCurrentRadarTiming,
  RadarDebounceTracker,
  radarSortScore,
} from '@/utils/boardStrength';
import { reorderByDrop, useDragReorder } from '@/composables/useDragReorder';
import {
  calcPositionPnlPct,
  formatSignedPct,
  isActionableSignal,
  isEligibleAShare,
  signalSortRank,
  signalTone,
  sortItemsByPosition,
  sortItemsBySignal,
  summarizeGroupSignals,
  supportsPosition,
} from '@/utils/strategyFormat';
import ConfirmDialog from '@/components/common/ConfirmDialog.vue';
import AddStockDialog from './AddStockDialog.vue';
import ImportWatchlistDialog from './ImportWatchlistDialog.vue';
import PositionDialog, { type PositionDialogTarget } from './PositionDialog.vue';
import GroupTabs from './GroupTabs.vue';
import MarketTag from './MarketTag.vue';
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
  strength_radar: 118,
  change: 90,
  volume: 90,
  turnover: 100,
  turnover_rate: 80,
  signal: 136,
  position: 118,
};

// ── 波段强弱状态雷达按需轮询（仅在展示 strength_radar 列时激活） ──
const radarMap = ref<Record<string, StockStrengthRadar>>({});
const hasRadarColumn = computed(() => settings.watchlistColumns.includes('strength_radar'));
const radarSymbols = computed(() =>
  watchlist.items
    .filter((w) => w.market.toUpperCase() === 'CN' && cnCategory(w.code) !== 'ZS')
    .map((w) => ({ code: w.code, market: w.market })),
);
const liveBenchmarkPctMap = computed<Record<string, number>>(() => {
  const map: Record<string, number> = {};
  for (const idx of quoteStore.indices) {
    if (Number.isFinite(idx.change_pct)) {
      map[formatIndexCode(idx.code)] = idx.change_pct;
    }
  }
  return map;
});
const radarDebouncer = new RadarDebounceTracker();

let radarTimer: ReturnType<typeof setInterval> | null = null;
let radarEpoch = 0;

function stopRadarPoll() {
  if (radarTimer !== null) {
    clearInterval(radarTimer);
    radarTimer = null;
  }
}

async function fetchStrengthRadars() {
  if (!hasRadarColumn.value || radarSymbols.value.length === 0) return;
  const epoch = ++radarEpoch;
  try {
    const res = await invoke<Record<string, StockStrengthRadar>>('get_strength_radars', {
      symbols: radarSymbols.value,
    });
    if (epoch !== radarEpoch) return;
    radarMap.value = res ?? {};
  } catch (e) {
    if (epoch !== radarEpoch) return;
    console.warn('[WatchlistTable] get_strength_radars failed:', e);
  }
}

function syncRadarPolling() {
  stopRadarPoll();
  if (!hasRadarColumn.value || radarSymbols.value.length === 0) return;
  void fetchStrengthRadars();
  radarTimer = setInterval(() => {
    void fetchStrengthRadars();
  }, 30_000);
}

watch(
  () => [
    hasRadarColumn.value,
    radarSymbols.value.map((s) => `${s.market}:${s.code}`).join(','),
    settings.chartCompareMarketMode,
  ] as const,
  (_next, prev) => {
    if (!hasRadarColumn.value || (prev && prev[2] !== settings.chartCompareMarketMode)) {
      radarDebouncer.clear();
    }
    syncRadarPolling();
  },
  { immediate: true },
);

onUnmounted(() => {
  radarEpoch += 1;
  stopRadarPoll();
});

function liveRadarOf(row: WatchItem): StockStrengthRadar | null {
  if (row.market.toUpperCase() !== 'CN' || cnCategory(row.code) === 'ZS') return null;
  const q = quoteStore.getQuote(row.code, row.market);
  const key = `${row.market.toUpperCase()}:${row.code}`;
  const base =
    radarMap.value[key] ??
    radarMap.value[`${row.market}:${row.code}`] ??
    radarMap.value[row.code];
  const candidate = evaluateLiveStrengthRadar(
    base,
    q?.change_pct,
    settings.chartCompareMarketMode,
    liveBenchmarkPctMap.value,
    {
      liveQuote: q ? { price: q.price, high: q.high, low: q.low, volume: q.volume } : null,
      previousKind: radarDebouncer.confirmedKind(key),
      timing: getCurrentRadarTiming(),
    },
  );
  return radarDebouncer.stabilize(key, candidate);
}

/** 涨跌色列。统一走 .pct-col 的 up/down 类，配色方案切换时无需改这里。 */
function coloredPct(row: WatchItem, text: string) {
  const q = quoteStore.getQuote(row.code, row.market);
  if (!q) return '--';
  return h('span', { class: `pct-col ${q.change_pct >= 0 ? 'up' : 'down'}` }, text);
}

/** 可排序的数值列。排除 code/name —— 它们是字符串，做减法没有意义。 */
type NumericColumnKey = 'price' | 'change_pct' | 'change' | 'volume' | 'turnover' | 'turnover_rate';

function sorterOf(key: NumericColumnKey) {
  return (a: WatchItem, b: WatchItem) => {
    const qa = quoteStore.getQuote(a.code, a.market);
    const qb = quoteStore.getQuote(b.code, b.market);
    return (qa?.[key] ?? 0) - (qb?.[key] ?? 0);
  };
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
          // 老用户若在已保存列配置里未勾选「买卖信号」列，仍对强信号在名称右侧附一颗紧凑徽章，避免漏看
          if (!settings.watchlistColumns.includes('signal') && isEligibleAShare(row.code, row.market)) {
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
        title, key, width, sorter: sorterOf('price'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q) return '--';
          return coloredPct(row, formatPrice(q.price, '--', getQuotePrecision(row.code, q.price)));
        },
      };
    case 'change_pct':
      return {
        title, key, width, sorter: sorterOf('change_pct'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q) return '--';
          return coloredPct(row, `${q.change_pct >= 0 ? '+' : ''}${q.change_pct.toFixed(2)}%`);
        },
      };
    case 'strength_radar':
      return {
        title,
        key,
        width,
        sorter: (a: WatchItem, b: WatchItem) =>
          radarSortScore(liveRadarOf(a)) - radarSortScore(liveRadarOf(b)),
        render: (row) => {
          const live = liveRadarOf(row);
          if (!live || !live.kind) {
            return h('span', { class: 'sig-muted' }, '--');
          }
          return h(
            'div',
            {
              class: [
                'radar-cell',
                `tone-${live.tone}`,
                { 'is-tentative': live.phase === 'early' },
              ],
              title: live.reason,
            },
            [
              h('span', { class: 'radar-pill' }, live.label),
              live.metric_text
                ? h('span', { class: 'radar-metric tabular-nums' }, live.metric_text)
                : null,
            ],
          );
        },
      };
    case 'change':
      return {
        title, key, width, sorter: sorterOf('change'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q) return '--';
          // ETF/LOF 固定 3 位：涨跌额与价格同精度，整分变化也显示 +0.010 而不是 +0.01
          return coloredPct(row, `${q.change >= 0 ? '+' : ''}${formatPrice(q.change, '--', getQuotePrecision(row.code, q.change))}`);
        },
      };
    case 'volume':
      return {
        title, key, width, sorter: sorterOf('volume'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q || q.volume == null) return '--';
          return h('span', formatVolume(q.volume));
        },
      };
    case 'turnover':
      return {
        title, key, width, sorter: sorterOf('turnover'),
        render: (row) => {
          const q = quoteStore.getQuote(row.code, row.market);
          if (!q || q.turnover == null) return '--';
          return h('span', formatAmount(q.turnover, '0'));
        },
      };
    case 'turnover_rate':
      return {
        title, key, width, sorter: sorterOf('turnover_rate'),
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
        sorter: (a: WatchItem, b: WatchItem) => {
          const sa = isEligibleAShare(a.code, a.market) ? strategyStore.getSignal(a.code, a.market) : undefined;
          const sb = isEligibleAShare(b.code, b.market) ? strategyStore.getSignal(b.code, b.market) : undefined;
          const ra = sa ? signalSortRank(sa.kind) : -1;
          const rb = sb ? signalSortRank(sb.kind) : -1;
          if (ra !== rb) return ra - rb;
          return (sa?.win_rate ?? 0) - (sb?.win_rate ?? 0);
        },
        render: (row) => {
          if (!isEligibleAShare(row.code, row.market)) {
            return h('span', { class: 'sig-muted', title: 'ETF/指数不纳入个股波段策略' }, '--');
          }
          const sig = strategyStore.getSignal(row.code, row.market);
          if (!sig) {
            return h('span', { class: 'sig-muted' }, '分析中');
          }
          const tone = signalTone(sig.kind);
          const winText = sig.win_rate > 0 ? `${sig.win_rate.toFixed(0)}%` : '';
          const isNew = recentAlertKeys.value.has(`${row.market}:${row.code}`);
          return h(
            'div',
            {
              class: `sig-cell sig-${tone}`,
              title: `${sig.strategy_name} | ${sig.reason}${sig.stop_loss_price ? ` | 止损 ${sig.stop_loss_price.toFixed(2)}` : ''}`,
            },
            [
              isNew ? h('span', { class: 'sig-new-tag' }, '新') : null,
              h('span', { class: 'sig-pill' }, sig.badge_text),
              winText ? h('span', { class: 'sig-wr tabular-nums' }, winText) : null,
            ],
          );
        },
      };
    case 'position':
      return {
        title,
        key,
        width,
        sorter: (a: WatchItem, b: WatchItem) => {
          const pnlOf = (row: WatchItem) => {
            const pos = strategyStore.getPosition(row.code, row.market);
            const q = quoteStore.getQuote(row.code, row.market);
            return calcPositionPnlPct(q?.price, pos?.cost_price) ?? -9999;
          };
          return pnlOf(a) - pnlOf(b);
        },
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
const columns = computed<DataTableColumns<WatchItem>>(() => {
  const def = settings.watchlistDefaultSort;
  return settings.watchlistColumns.map((key) => {
    const col = buildColumn(key);
    if (def && def.key === key) {
      return { ...col, defaultSortOrder: def.order };
    }
    return col;
  });
});

// ── 右键菜单 ──

const ctxX = ref(0);
const ctxY = ref(0);
const ctxItem = ref<WatchItem | null>(null);
const showCtxMenu = ref(false);

function handleContextMenu(e: MouseEvent, row: WatchItem) {
  e.preventDefault();
  // 菜单大致尺寸，用来把位置夹进视口
  const menuW = 176;
  const menuH = 230;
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

const ctxEligible = computed(() =>
  ctxItem.value ? isEligibleAShare(ctxItem.value.code, ctxItem.value.market) : false,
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
  { label: '添加到分组', key: 'groups', icon: iconFolder, children: groupOptions.value },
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

const isColumnSorted = ref(Boolean(settings.watchlistDefaultSort));

function handleSorterChange(sorter: DataTableSortState | DataTableSortState[] | null) {
  if (!sorter) {
    isColumnSorted.value = false;
    return;
  }
  const list = Array.isArray(sorter) ? sorter : [sorter];
  isColumnSorted.value = list.some((s) => s.order === 'ascend' || s.order === 'descend');
}

const canDragRows = computed(
  () => !isVirtualView.value && !isColumnSorted.value && watchlist.visibleItems.length > 1,
);
const {
  dragKey: dragRowId,
  overKey: overRowId,
  dropAfter,
  onDragStart: onRowDragStart,
  onDragOver: onRowDragOver,
  onDrop: onRowDrop,
  onDragEnd: onRowDragEnd,
} = useDragReorder<number>({
  enabled: canDragRows,
  axis: 'y',
  onDrop: (dragId, overId, after) => {
    const ids = watchlist.visibleItems.map((i) => i.id);
    const next = reorderByDrop(ids, ids.indexOf(dragId), ids.indexOf(overId), after);
    if (next) void watchlist.reorderGroupMembers(next);
  },
});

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
      <GroupTabs :signals-filter-active="isVirtualView" @select-group="exitVirtualView" />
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
      :bordered="false"
      :single-line="true"
      size="small"
      :row-props="(row: WatchItem) => ({
        draggable: canDragRows,
        class: [
          dragRowId === row.id ? 'row-dragging' : '',
          overRowId === row.id && !dropAfter ? 'row-drop-before' : '',
          overRowId === row.id && dropAfter ? 'row-drop-after' : '',
        ].filter(Boolean).join(' '),
        style: `height: 36px; cursor: pointer; ${selectedRow?.id === row.id ? 'background: var(--color-bg-elevated, rgba(255,255,255,0.04))' : ''}`,
        onContextmenu: (e: MouseEvent) => handleContextMenu(e, row),
        onDragstart: (e: DragEvent) => onRowDragStart(row.id, e),
        onDragover: (e: DragEvent) => onRowDragOver(row.id, e),
        onDrop: (e: DragEvent) => onRowDrop(e),
        onDragend: onRowDragEnd,
        onClick: () => {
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
:deep(.radar-cell) {
  --radar-color: var(--color-text-secondary);
  --radar-bg: var(--color-surface-2);
  --radar-border: transparent;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  max-width: 100%;
  white-space: nowrap;
}
:deep(.radar-cell.tone-up) {
  --radar-color: var(--color-up);
  --radar-bg: var(--color-up-bg);
}
:deep(.radar-cell.tone-opportunity) {
  --radar-color: var(--color-warning);
  --radar-bg: var(--color-warning-bg);
}
:deep(.radar-cell.tone-down) {
  --radar-color: var(--color-down);
  --radar-bg: var(--color-down-bg);
}
:deep(.radar-cell.tone-neutral) {
  --radar-color: var(--color-text-secondary);
  --radar-bg: var(--color-surface-2);
  --radar-border: var(--color-border-1);
}
:deep(.radar-cell.tone-weak) {
  --radar-color: var(--color-down);
  --radar-bg: var(--color-surface-2);
  --radar-border: var(--color-border-0);
}
:deep(.radar-cell.is-tentative .radar-pill) {
  border-style: dashed;
  border-color: color-mix(in srgb, var(--radar-color) 45%, transparent);
  opacity: 0.82;
}
:deep(.radar-pill) {
  display: inline-flex;
  align-items: center;
  padding: 1px 5px;
  border: 1px solid var(--radar-border);
  border-radius: var(--radius-sm);
  background: var(--radar-bg);
  color: var(--radar-color);
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  line-height: 1.35;
  flex-shrink: 0;
}
:deep(.radar-metric) {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
