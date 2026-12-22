<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import {
  Activity,
  ArrowUpDown,
  BarChart3,
  Check,
  ChevronRight,
  Folder,
  LogOut,
  RefreshCw,
  Server,
  Sparkles,
  Trash2,
  TrendingUp,
  Wallet,
  Zap,
} from '@lucide/vue';
import type { LiveSignal, PeriodType, SignalAlertEvent, StockPosition, StockStage } from '@/types';
import { ApiError, mobileApi, STORAGE_KEYS } from './api';
import { formatCode, formatIndexCode, formatPrice, getQuotePrecision } from '@/utils/format';
import {
  TICKER_STAGE_TABS,
  calcPositionPnlPct,
  consumePolledSignalAlerts,
  createPolledAlertState,
  formatMarketThermometer,
  formatSignalAlertBanner,
  formatSignedPct,
  isActionableSignal,
  isStrategyEligible,
  matchesSignalAlertMode,
  pctToneClass,
  resolveTickerItemStage,
  sortItemsByPosition,
  sortItemsBySignal,
  sortItemsByStage,
  summarizeGroupSignals,
  supportsPosition,
  type GroupSignalSummary,
} from '@/utils/strategyFormat';
import { syncMobileChartSettings } from './mobileSettingsStore';
import { createVisibilityPoller, type VisibilityPoller } from './polling';
import { clearSparklineCache } from './sparklineCache';
import { resolveNavigableItems } from './detailSwipe';
import {
  MOBILE_POSITIONS_GROUP,
  MOBILE_SIGNALS_GROUP,
  mobileGroupToStage,
  normalizeSavedMobileGroupName,
  resolveMobileActiveGroupName,
  resolveMobileStageFallbackGroup,
  stageToMobileGroup,
} from './activeGroup';
import {
  applyFrozenOrder,
  effectiveTickerSortMode,
  isTickerSortAvailable,
  parseTickerSortMode,
  sortTickerItems,
  TICKER_SORT_LABELS,
  TICKER_SORT_MODES,
  type TickerSortMode,
} from '@/utils/tickerSort';
import MarketOverviewStrip from '@/components/market/MarketOverviewStrip.vue';
import TickerAlertBanner from '@/components/ticker/TickerAlertBanner.vue';
import MobilePositionSheet, { type MobilePositionTarget } from './MobilePositionSheet.vue';
import MobileSheet from './MobileSheet.vue';
import MobileTickerRow from './MobileTickerRow.vue';

const MobileDetailDrawer = defineAsyncComponent(() => import('./MobileDetailDrawer.vue'));
const MobileOverviewDrawer = defineAsyncComponent(() => import('./MobileOverviewDrawer.vue'));
const MobileStrategyDrawer = defineAsyncComponent(() => import('./MobileStrategyDrawer.vue'));
import type {
  MarketSession,
  MobileTickerFeed,
  MobileTickerItem,
  MobileTickerSettings,
  MobileWatchGroup,
} from './types';

const DEFAULT_SETTINGS: MobileTickerSettings = {
  theme: 'system',
  color_scheme: 'cn',
  ticker_chart_enabled: false,
  ticker_chart_style: 'axis',
  ticker_show_overview: true,
  ticker_show_turnover_delta: false,
  ticker_nearby_ma_mode: 'off',
  ticker_signal_mode: 'active',
  ticker_signal_alert_mode: 'strong',
  ticker_group_mode: 'stage',
  ticker_items_per_page: 2,
  minute_show_nearby_ma: true,
  minute_show_compare_avg5: true,
  chart_compare_market_mode: 'leading',
  chart_overlay_market: false,
  ticker_strength_radar: true,
};

// ── Auth & Login Form State ──
const authenticated = ref(mobileApi.isAuthenticated());
const authMode = ref<'login' | 'register'>('login');
const username = ref('');
const password = ref('');
const serverUrlInput = ref(mobileApi.getServerUrl());
const showServerField = ref(
  typeof window !== 'undefined' && new URLSearchParams(window.location.search).has('server'),
);
const authLoading = ref(false);
const authError = ref('');

// ── Feed & UI State ──
const feed = ref<MobileTickerFeed | null>(null);
const feedLoading = ref(false);
const feedError = ref('');
const lastUpdatedAt = ref<number | null>(null);
const selectedKey = ref<string | null>(null);
const detailInitialPeriod = ref<PeriodType>('minute');
const overviewDrawerOpen = ref(false);
const strategyDrawerOpen = ref(false);
// Latch mount flags on first open so klinecharts stays out of mobile's initial chunk
// while preserving smooth slide-down transitions on subsequent closes.
const detailMounted = ref(false);
const overviewMounted = ref(false);
const strategyMounted = ref(false);
watch(selectedKey, (k) => { if (k) detailMounted.value = true; });
watch(overviewDrawerOpen, (v) => { if (v) overviewMounted.value = true; });
watch(strategyDrawerOpen, (v) => { if (v) strategyMounted.value = true; });
const quickPositionTarget = ref<MobilePositionTarget | null>(null);
const actionSheetKey = ref<string | null>(null);
const clearingActionPosition = ref(false);
const actionSheetError = ref('');

const actionSheetItem = computed<MobileTickerItem | null>(() => {
  if (!actionSheetKey.value || !feed.value) return null;
  return feed.value.items.find((i) => i.key === actionSheetKey.value) ?? null;
});

const actionSheetCanPosition = computed(() =>
  Boolean(
    actionSheetItem.value &&
      actionSheetItem.value.kind === 'stock' &&
      supportsPosition(actionSheetItem.value.code, actionSheetItem.value.market),
  ),
);

const actionSheetIsEligible = computed(() =>
  Boolean(
    actionSheetItem.value &&
      actionSheetItem.value.kind === 'stock' &&
      isStrategyEligible(actionSheetItem.value.code, actionSheetItem.value.market),
  ),
);

const actionSheetMeta = computed(() => {
  const it = actionSheetItem.value;
  if (!it) return null;
  const precision = getQuotePrecision(it.code, it.price ?? it.position?.cost_price ?? undefined);
  const priceText = formatPrice(it.price, '--', precision);
  const pct = it.change_pct;
  const pctText =
    pct != null && Number.isFinite(pct) ? `${pct > 0 ? '+' : ''}${pct.toFixed(2)}%` : '--';
  const pctTone = pctToneClass(pct);
  const cost = it.position?.cost_price;
  const pnl = calcPositionPnlPct(it.price, cost);
  return {
    codeText: formatCode(it.code),
    priceText,
    pctText,
    pctTone,
    costText: cost && cost > 0 ? cost.toFixed(precision) : null,
    pnlText: pnl !== null ? formatSignedPct(pnl, 1) : '',
    pnlTone: pctToneClass(pnl),
  };
});

function openQuickPosition(item: MobileTickerItem) {
  if (item.kind !== 'stock' || !supportsPosition(item.code, item.market)) return;
  actionSheetKey.value = null;
  actionSheetError.value = '';
  quickPositionTarget.value = {
    code: item.code,
    market: item.market,
    name: item.name,
    price: item.price,
    position: item.position ?? null,
    signal: item.signal ?? null,
  };
}

function openQuickActionSheet(item: MobileTickerItem) {
  actionSheetError.value = '';
  actionSheetKey.value = item.key;
}

function closeQuickActionSheet() {
  if (clearingActionPosition.value) return;
  actionSheetKey.value = null;
  actionSheetError.value = '';
}

function patchFeedPosition(ev: {
  code: string;
  market: string;
  position: StockPosition | null;
  signal: LiveSignal | null;
}) {
  if (!feed.value) return;
  feed.value = {
    ...feed.value,
    items: feed.value.items.map((it) => {
      if (it.kind !== 'stock' || it.code !== ev.code || it.market !== ev.market) return it;
      return {
        ...it,
        position: ev.position,
        signal: ev.signal ?? it.signal,
      };
    }),
  };
}

function handleQuickPositionSaved(ev: {
  code: string;
  market: string;
  position: StockPosition | null;
  signal: LiveSignal | null;
}) {
  patchFeedPosition(ev);
  handleManualRefresh();
}

async function handleClearPositionFromSheet() {
  const it = actionSheetItem.value;
  if (!it || !it.position || clearingActionPosition.value) return;
  clearingActionPosition.value = true;
  actionSheetError.value = '';
  try {
    const res = await mobileApi.deletePosition(it.code, it.market);
    patchFeedPosition({
      code: it.code,
      market: it.market,
      position: null,
      signal: res.signal ?? null,
    });
    actionSheetKey.value = null;
    handleManualRefresh();
  } catch (err) {
    actionSheetError.value = err instanceof Error ? err.message : '清除持仓失败';
  } finally {
    clearingActionPosition.value = false;
  }
}

function openDetailFromSheet(period: PeriodType) {
  const it = actionSheetItem.value;
  if (!it) return;
  actionSheetKey.value = null;
  openDetail(it.key, period);
}

function openStrategyFromSheet() {
  actionSheetKey.value = null;
  openStrategyDrawer();
}

// ── 盘中动态新信号提醒（由轮询差分产出，规则与桌面 Rust 后端保持一致） ──
let polledAlertState = createPolledAlertState();
const mobileAlerts = ref<SignalAlertEvent[]>([]);
const mobileUnreadKeys = ref<Set<string>>(new Set());
const mobileRecentKeys = ref<Set<string>>(new Set());

function beijingTodayString(nowMs = Date.now()): string {
  const d = new Date(nowMs + 8 * 3600_000);
  const y = d.getUTCFullYear();
  const m = String(d.getUTCMonth() + 1).padStart(2, '0');
  const day = String(d.getUTCDate()).padStart(2, '0');
  return `${y}-${m}-${day}`;
}

function resetMobileAlerts(): void {
  polledAlertState = createPolledAlertState();
  mobileAlerts.value = [];
  mobileUnreadKeys.value = new Set();
  mobileRecentKeys.value = new Set();
}

function dismissMobileAlertBanner(): void {
  mobileAlerts.value = [];
}

function markMobileAlertsRead(): void {
  mobileAlerts.value = [];
  mobileUnreadKeys.value = new Set();
}

function openStrategyDrawer(): void {
  markMobileAlertsRead();
  strategyDrawerOpen.value = true;
}

function openDetail(key: string, period: PeriodType = 'minute') {
  detailInitialPeriod.value = period;
  selectedKey.value = key;
}

function openChartFromStrategy(key: string) {
  strategyDrawerOpen.value = false;
  openDetail(key, 'daily');
}

// ── Theme & Color Scheme Sync ──
const systemDark = ref(
  typeof window !== 'undefined' && window.matchMedia
    ? window.matchMedia('(prefers-color-scheme: dark)').matches
    : true,
);

const settings = computed<MobileTickerSettings>(() => feed.value?.settings ?? DEFAULT_SETTINGS);

const resolvedTheme = computed<'dark' | 'light'>(() => {
  const mode = settings.value.theme;
  if (mode === 'dark' || mode === 'light') return mode;
  return systemDark.value ? 'dark' : 'light';
});

const colorScheme = computed<'cn' | 'us'>(() =>
  settings.value.color_scheme === 'us' ? 'us' : 'cn',
);

const themeKey = computed(() => `${resolvedTheme.value}:${colorScheme.value}`);

function loadSparklineOverride(): boolean | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEYS.sparklineOverride);
    if (raw === '1') return true;
    if (raw === '0') return false;
    return null;
  } catch {
    return null;
  }
}

const sparklineOverride = ref<boolean | null>(loadSparklineOverride());

const showSparkline = computed(() =>
  sparklineOverride.value !== null ? sparklineOverride.value : settings.value.ticker_chart_enabled,
);

function toggleSparkline(): void {
  const next = !showSparkline.value;
  sparklineOverride.value = next;
  try {
    localStorage.setItem(STORAGE_KEYS.sparklineOverride, next ? '1' : '0');
  } catch {
    // Ignore storage errors
  }
}

watch(
  [
    resolvedTheme,
    colorScheme,
    () => settings.value.minute_show_nearby_ma,
    () => settings.value.minute_show_compare_avg5,
    () => settings.value.chart_compare_market_mode,
    () => settings.value.chart_overlay_market,
    () => settings.value.ticker_strength_radar,
  ],
  ([theme, scheme, nearbyMa, compareAvg5, marketMode, overlayMarket, strengthRadar]) => {
    syncMobileChartSettings({
      theme,
      colorScheme: scheme,
      minuteShowNearbyMa: nearbyMa,
      minuteShowCompareAvg5: compareAvg5,
      chartCompareMarketMode: marketMode,
      chartOverlayMarket: overlayMarket,
      tickerStrengthRadar: strengthRadar,
    });
    if (typeof document === 'undefined') return;
    document.documentElement.setAttribute('data-theme', theme);
    document.documentElement.setAttribute('data-color-scheme', scheme);
    const meta = document.querySelector('meta[name="theme-color"]');
    if (meta) {
      meta.setAttribute('content', theme === 'light' ? '#ffffff' : '#0d1117');
    }
  },
  { immediate: true },
);

// ── Session Display ──
const sessionInfo = computed(() => {
  const s: MarketSession | undefined = feed.value?.session;
  switch (s) {
    case 'MorningTrade':
    case 'AfternoonTrade':
      return { label: '交易中', live: true };
    case 'PreOpen':
      return { label: '盘前', live: false };
    case 'LunchBreak':
      return { label: '午休', live: false };
    case 'Closed':
      return { label: '已休市', live: false };
    default:
      return { label: '连接中', live: false };
  }
});

const lastUpdatedText = computed(() => {
  if (!lastUpdatedAt.value) return '';
  const d = new Date(lastUpdatedAt.value);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
});

const selectedItem = computed<MobileTickerItem | null>(() => {
  if (!selectedKey.value || !feed.value) return null;
  return feed.value.items.find((i) => i.key === selectedKey.value) ?? null;
});

// ── 固定指数 + 自选分组展示 ──

const indexItems = computed<MobileTickerItem[]>(() =>
  (feed.value?.items ?? []).filter((i) => i.kind === 'index'),
);

const fixedIndexCodeSet = computed<Set<string>>(
  () => new Set(indexItems.value.map((i) => formatIndexCode(i.code))),
);

const stockByKey = computed<Map<string, MobileTickerItem>>(() => {
  const m = new Map<string, MobileTickerItem>();
  for (const item of feed.value?.items ?? []) {
    if (item.kind === 'stock') m.set(item.key, item);
  }
  return m;
});

const watchGroups = computed<MobileWatchGroup[]>(() => {
  const serverGroups = feed.value?.groups;
  if (serverGroups && serverGroups.length > 0) {
    return serverGroups;
  }
  const stocks = (feed.value?.items ?? []).filter((i) => i.kind === 'stock');
  if (stocks.length === 0) return [];
  return [{ name: '自选股', keys: stocks.map((s) => s.key) }];
});

const groupTabsEl = ref<HTMLElement | null>(null);
const canScrollTabsLeft = ref(false);
const canScrollTabsRight = ref(false);
let groupTabsObserver: ResizeObserver | null = null;

function loadGroupModeOverride(): 'stage' | 'group' | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEYS.tickerGroupModeOverride);
    if (raw === 'stage' || raw === 'group') return raw;
    return null;
  } catch {
    return null;
  }
}

const groupModeOverride = ref<'stage' | 'group' | null>(loadGroupModeOverride());

function loadSavedGroupName(): string {
  try {
    return normalizeSavedMobileGroupName(localStorage.getItem(STORAGE_KEYS.activeGroupName));
  } catch {
    return '';
  }
}

const activeGroupName = ref<string>(loadSavedGroupName());
const isSignalsGroup = computed(() => activeGroupName.value === MOBILE_SIGNALS_GROUP);
const isPositionsGroup = computed(() => activeGroupName.value === MOBILE_POSITIONS_GROUP);
const activeStage = computed<StockStage | null>(() => mobileGroupToStage(activeGroupName.value));

function updateGroupTabsFade(): void {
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

function scrollActiveGroupTabIntoView(): void {
  const container = groupTabsEl.value;
  if (!container) return;
  const active = container.querySelector<HTMLElement>('.group-tab.active');
  if (!active) return;
  const pad = 16;
  const cRect = container.getBoundingClientRect();
  const tRect = active.getBoundingClientRect();
  if (tRect.left < cRect.left + pad) {
    container.scrollLeft += tRect.left - cRect.left - pad;
  } else if (tRect.right > cRect.right - pad) {
    container.scrollLeft += tRect.right - cRect.right + pad;
  }
  updateGroupTabsFade();
}

function toggleGroupMode(): void {
  if (!hasEligibleStocks.value) return;
  clearTouchFreeze();
  const next: 'stage' | 'group' = effectiveGroupMode.value === 'stage' ? 'group' : 'stage';
  groupModeOverride.value = next;
  try {
    localStorage.setItem(STORAGE_KEYS.tickerGroupModeOverride, next);
  } catch {
    // Ignore storage errors
  }
  if (!isSignalsGroup.value && !isPositionsGroup.value) {
    const targetName =
      next === 'stage'
        ? resolveMobileStageFallbackGroup(stageCounts.value)
        : resolveMobileActiveGroupName({
            groupNames: watchGroups.value.map((g) => g.name),
            current: '',
            saved: loadSavedGroupName(),
            hasPositions: hasPositions.value,
            groupMode: 'group',
          });
    activeGroupName.value = targetName;
    persistActiveGroupName(targetName);
  }
  void nextTick(() => {
    updateGroupTabsFade();
    scrollActiveGroupTabIntoView();
  });
}

function persistActiveGroupName(name: string): void {
  try {
    localStorage.setItem(STORAGE_KEYS.activeGroupName, name);
  } catch {
    // Ignore storage errors
  }
}

function selectGroup(name: string): void {
  clearTouchFreeze();
  const wasSignals = activeGroupName.value === MOBILE_SIGNALS_GROUP;
  activeGroupName.value = name;
  persistActiveGroupName(name);
  if (name === MOBILE_SIGNALS_GROUP) {
    markMobileAlertsRead();
    void nextTick(scrollActiveGroupTabIntoView);
    return;
  }
  if (wasSignals) {
    mobileRecentKeys.value = new Set();
  }
  void nextTick(scrollActiveGroupTabIntoView);
}

function resolveGroupStocks(group: MobileWatchGroup): MobileTickerItem[] {
  const byKey = stockByKey.value;
  const fixedCodes = fixedIndexCodeSet.value;
  const out: MobileTickerItem[] = [];
  for (const key of group.keys) {
    const item = byKey.get(key);
    if (!item) continue;
    if (fixedCodes.has(formatIndexCode(item.code))) continue;
    out.push(item);
  }
  return out;
}

const allStockItems = computed<MobileTickerItem[]>(() => {
  const fixedCodes = fixedIndexCodeSet.value;
  const out: MobileTickerItem[] = [];
  for (const item of stockByKey.value.values()) {
    if (fixedCodes.has(formatIndexCode(item.code))) continue;
    out.push(item);
  }
  return out;
});

const hasEligibleStocks = computed(() =>
  allStockItems.value.some((it) => isStrategyEligible(it.code, it.market)),
);

const effectiveGroupMode = computed<'stage' | 'group'>(() =>
  hasEligibleStocks.value
    ? (groupModeOverride.value ?? settings.value.ticker_group_mode ?? 'stage')
    : 'group',
);

const signalBySym = computed(() => {
  const m = new Map<string, NonNullable<MobileTickerItem['signal']>>();
  for (const item of stockByKey.value.values()) {
    if (item.signal) m.set(`${item.market}:${item.code}`, item.signal);
  }
  return m;
});

const allSignalSummary = computed<GroupSignalSummary>(() =>
  summarizeGroupSignals(allStockItems.value, (code, market) =>
    signalBySym.value.get(`${market}:${code}`),
  ),
);

const actionableSignalCount = computed(() => allSignalSummary.value.actionableCount);

const groupSignalMap = computed<Map<string, GroupSignalSummary>>(() => {
  const m = new Map<string, GroupSignalSummary>();
  for (const g of watchGroups.value) {
    m.set(
      g.name,
      summarizeGroupSignals(resolveGroupStocks(g), (code, market) =>
        signalBySym.value.get(`${market}:${code}`),
      ),
    );
  }
  return m;
});

const signalStocks = computed<MobileTickerItem[]>(() =>
  sortItemsBySignal(
    allStockItems.value,
    (code, market) => signalBySym.value.get(`${market}:${code}`),
    mobileRecentKeys.value,
  ),
);

const orderedStockItems = computed<MobileTickerItem[]>(() => [
  ...watchGroups.value.flatMap((g) => resolveGroupStocks(g)),
  ...allStockItems.value,
]);

function getMobileItemStage(code: string, market = 'CN'): StockStage | null {
  return resolveTickerItemStage(signalBySym.value.get(`${market}:${code}`), null);
}

const stageStocksMap = computed<Map<StockStage, MobileTickerItem[]>>(() => {
  const m = new Map<StockStage, MobileTickerItem[]>();
  const source = orderedStockItems.value;
  for (const tab of TICKER_STAGE_TABS) {
    m.set(
      tab.stage,
      sortItemsByStage(
        source,
        tab.stage,
        getMobileItemStage,
        (code, market) => signalBySym.value.get(`${market}:${code}`),
        mobileRecentKeys.value,
      ),
    );
  }
  return m;
});

const stageSignalMap = computed<Map<StockStage, GroupSignalSummary>>(() => {
  const m = new Map<StockStage, GroupSignalSummary>();
  for (const tab of TICKER_STAGE_TABS) {
    m.set(
      tab.stage,
      summarizeGroupSignals(stageStocksMap.value.get(tab.stage) ?? [], (code, market) =>
        signalBySym.value.get(`${market}:${code}`),
      ),
    );
  }
  return m;
});

const stageCounts = computed<Record<StockStage, number>>(() => ({
  pullback_ready: stageStocksMap.value.get('pullback_ready')?.length ?? 0,
  wait_b_wave: stageStocksMap.value.get('wait_b_wave')?.length ?? 0,
  wait_pullback: stageStocksMap.value.get('wait_pullback')?.length ?? 0,
  trend_broken: stageStocksMap.value.get('trend_broken')?.length ?? 0,
}));

const positionStocks = computed<MobileTickerItem[]>(() =>
  sortItemsByPosition(
    orderedStockItems.value,
    (code, market) => {
      const it = stockByKey.value.get(`stock:${market}:${code}`);
      return Boolean(it?.position && it.position.cost_price > 0);
    },
    (code, market) => signalBySym.value.get(`${market}:${code}`),
    mobileRecentKeys.value,
  ),
);

const hasPositions = computed(() => positionStocks.value.length > 0);

const positionSignalSummary = computed<GroupSignalSummary>(() =>
  summarizeGroupSignals(positionStocks.value, (code, market) =>
    signalBySym.value.get(`${market}:${code}`),
  ),
);

watch(
  [watchGroups, hasPositions, effectiveGroupMode, stageCounts],
  ([groups, hasPos, mode, counts]) => {
    if (groups.length === 0) return;
    const next = resolveMobileActiveGroupName({
      groupNames: groups.map((g) => g.name),
      current: activeGroupName.value,
      saved: loadSavedGroupName(),
      hasPositions: hasPos,
      groupMode: mode,
      stageCounts: counts,
    });
    if (next !== activeGroupName.value) {
      activeGroupName.value = next;
    }
    void nextTick(() => {
      updateGroupTabsFade();
      scrollActiveGroupTabIntoView();
    });
  },
  { immediate: true },
);

const activeGroup = computed<MobileWatchGroup | null>(() =>
  watchGroups.value.find((g) => g.name === activeGroupName.value) ?? watchGroups.value[0] ?? null,
);

const activeGroupStocks = computed<MobileTickerItem[]>(() =>
  activeGroup.value ? resolveGroupStocks(activeGroup.value) : [],
);

function loadSavedSortMode(): TickerSortMode {
  try {
    return parseTickerSortMode(localStorage.getItem(STORAGE_KEYS.tickerSortMode));
  } catch {
    return 'default';
  }
}

const sortMode = ref<TickerSortMode>(loadSavedSortMode());
const sortSheetOpen = ref(false);

const sortAvailability = computed(() => ({
  ma: settings.value.ticker_nearby_ma_mode !== 'off',
  volume: settings.value.ticker_show_turnover_delta,
}));

const effectiveSortMode = computed<TickerSortMode>(() =>
  isSignalsGroup.value
    ? 'default'
    : effectiveTickerSortMode(sortMode.value, sortAvailability.value),
);

function sortUnavailableHint(mode: TickerSortMode): string | null {
  if (isTickerSortAvailable(mode, sortAvailability.value)) return null;
  if (mode === 'ma_desc' || mode === 'ma_asc') return '需在桌面端设置中开启「均线警示」';
  if (mode === 'volume_desc' || mode === 'volume_asc') return '需在桌面端设置中开启「增缩量」';
  return null;
}

const touchFrozenKeys = ref<string[] | null>(null);
let touchUnfreezeTimer: ReturnType<typeof setTimeout> | null = null;
const TOUCH_UNFREEZE_DELAY_MS = 400;

function clearTouchFreeze(): void {
  if (touchUnfreezeTimer !== null) {
    clearTimeout(touchUnfreezeTimer);
    touchUnfreezeTimer = null;
  }
  touchFrozenKeys.value = null;
}

function onTickerListTouchStart(): void {
  if (effectiveSortMode.value === 'default') return;
  if (touchUnfreezeTimer !== null) {
    clearTimeout(touchUnfreezeTimer);
    touchUnfreezeTimer = null;
  }
  if (!touchFrozenKeys.value) {
    touchFrozenKeys.value = displayedStocks.value.map((it) => it.key);
  }
}

function onTickerListTouchEnd(): void {
  if (!touchFrozenKeys.value) return;
  if (touchUnfreezeTimer !== null) {
    clearTimeout(touchUnfreezeTimer);
  }
  touchUnfreezeTimer = setTimeout(() => {
    touchUnfreezeTimer = null;
    touchFrozenKeys.value = null;
  }, TOUCH_UNFREEZE_DELAY_MS);
}

watch(activeGroupName, () => {
  clearTouchFreeze();
});

function selectSortMode(mode: TickerSortMode): void {
  if (!isTickerSortAvailable(mode, sortAvailability.value)) return;
  sortMode.value = mode;
  clearTouchFreeze();
  try {
    localStorage.setItem(STORAGE_KEYS.tickerSortMode, mode);
  } catch {
    // Ignore storage errors
  }
  sortSheetOpen.value = false;
}

const displayedStocks = computed<MobileTickerItem[]>(() => {
  if (isSignalsGroup.value) return signalStocks.value;
  const base = isPositionsGroup.value
    ? positionStocks.value
    : activeStage.value !== null
      ? (stageStocksMap.value.get(activeStage.value) ?? [])
      : activeGroupStocks.value;
  const mode = effectiveSortMode.value;
  const sorted = sortTickerItems(base, mode, (it) => ({
    changePct: it.change_pct,
    volumeRatio: it.volume_ratio ?? null,
    maPeriod: it.nearby_ma?.period ?? null,
  }));
  return touchFrozenKeys.value ? applyFrozenOrder(sorted, touchFrozenKeys.value) : sorted;
});

const emptyStageText = computed(() => {
  if (activeStage.value === null) return '';
  const spec = TICKER_STAGE_TABS.find((t) => t.stage === activeStage.value);
  return `当前暂无「${spec?.label ?? activeStage.value}」标的`;
});

const effectiveSignalMode = computed(() => {
  const mode = settings.value.ticker_signal_mode ?? 'active';
  return isSignalsGroup.value && mode === 'off' ? 'active' : mode;
});

const alertMode = computed(() => settings.value.ticker_signal_alert_mode ?? 'strong');

const mobileAlertBanner = computed(() =>
  formatSignalAlertBanner(
    mobileAlerts.value.filter((ev) => matchesSignalAlertMode(ev.signal.kind, alertMode.value)),
  ),
);

const zz1000Thermometer = computed(() => {
  const regime = feed.value?.zz1000_regime;
  return regime ? formatMarketThermometer(regime) : null;
});

function handleAlertBannerClick(): void {
  const primary = mobileAlertBanner.value?.primary;
  selectGroup(MOBILE_SIGNALS_GROUP);
  if (!primary) return;
  const itemKey = `stock:${primary.market}:${primary.code}`;
  if (stockByKey.value.has(itemKey)) {
    openDetail(itemKey, 'daily');
  }
}

const detailNavItems = computed<MobileTickerItem[]>(() =>
  resolveNavigableItems(
    selectedItem.value,
    indexItems.value,
    displayedStocks.value,
    feed.value?.items ?? [],
  ),
);

// ── Polling ──
let poller: VisibilityPoller | null = null;
let feedAbort: AbortController | null = null;

async function refreshFeed(): Promise<void> {
  if (!authenticated.value) return;
  feedAbort?.abort();
  feedAbort = new AbortController();
  feedLoading.value = true;

  try {
    const data = await mobileApi.fetchFeed(feedAbort.signal);
    feed.value = data;
    feedError.value = '';
    lastUpdatedAt.value = Date.now();
    // 盘中轮询信号差分：仅在交易时段且非首次拉取时产生提醒
    const mode = data.settings?.ticker_signal_alert_mode ?? 'strong';
    const newlyTriggered = consumePolledSignalAlerts(polledAlertState, {
      session: data.session,
      today: beijingTodayString(),
      items: data.items,
      mode,
      nowSec: Math.floor(Date.now() / 1000),
    });
    if (newlyTriggered.length > 0) {
      const merged = new Map<string, SignalAlertEvent>();
      for (const ev of newlyTriggered) {
        merged.set(`${ev.signal.market}:${ev.signal.code}`, ev);
      }
      for (const ev of mobileAlerts.value) {
        const k = `${ev.signal.market}:${ev.signal.code}`;
        if (!merged.has(k)) merged.set(k, ev);
      }
      mobileAlerts.value = Array.from(merged.values());
      const nextUnread = new Set(mobileUnreadKeys.value);
      const nextRecent = new Set(mobileRecentKeys.value);
      for (const ev of newlyTriggered) {
        const k = `${ev.signal.market}:${ev.signal.code}`;
        nextUnread.add(k);
        nextRecent.add(k);
      }
      mobileUnreadKeys.value = nextUnread;
      mobileRecentKeys.value = nextRecent;
    } else if (mobileAlerts.value.length > 0 || mobileRecentKeys.value.size > 0) {
      // 同步裁剪已失效的提醒
      const actionableSet = new Set<string>();
      for (const it of data.items) {
        if (it.kind === 'stock' && it.signal && isActionableSignal(it.signal.kind)) {
          actionableSet.add(`${it.market}:${it.code}`);
        }
      }
      if (mobileAlerts.value.length > 0) {
        mobileAlerts.value = mobileAlerts.value.filter((ev) =>
          actionableSet.has(`${ev.signal.market}:${ev.signal.code}`),
        );
      }
      if (mobileRecentKeys.value.size > 0) {
        const pruned = new Set<string>();
        for (const k of mobileRecentKeys.value) {
          if (actionableSet.has(k)) pruned.add(k);
        }
        mobileRecentKeys.value = pruned;
      }
    }
    if (poller && data.recommended_interval_ms > 0) {
      poller.setIntervalMs(data.recommended_interval_ms);
    }
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') return;
    if (err instanceof ApiError && err.status === 401) {
      return;
    }
    feedError.value = err instanceof Error ? err.message : '行情刷新失败';
  } finally {
    feedLoading.value = false;
  }
}

function startPolling(): void {
  if (!poller) {
    poller = createVisibilityPoller({
      intervalMs: feed.value?.recommended_interval_ms ?? 3000,
      onTick: refreshFeed,
    });
  }
  poller.start();
}

function stopPolling(): void {
  poller?.stop();
  feedAbort?.abort();
}

function handleManualRefresh(): void {
  if (poller?.isRunning()) {
    poller.triggerNow();
  } else {
    void refreshFeed();
  }
}

// ── Auth Actions ──
async function handleAuthSubmit(): Promise<void> {
  authError.value = '';
  const user = username.value.trim();
  const pass = password.value;
  if (!user || !pass) {
    authError.value = '请输入用户名和密码';
    return;
  }

  try {
    if (showServerField.value || serverUrlInput.value.trim()) {
      mobileApi.setServerUrl(serverUrlInput.value);
    }
  } catch (err) {
    authError.value = err instanceof Error ? err.message : '服务器地址无效';
    return;
  }

  authLoading.value = true;
  try {
    if (authMode.value === 'login') {
      await mobileApi.login(user, pass);
    } else {
      await mobileApi.register(user, pass);
    }
    password.value = '';
    authenticated.value = true;
    startPolling();
  } catch (err) {
    authError.value = err instanceof Error ? err.message : '认证失败，请重试';
  } finally {
    authLoading.value = false;
  }
}

function resetSessionState(options?: { clearFeed?: boolean }): void {
  stopPolling();
  clearTouchFreeze();
  resetMobileAlerts();
  selectedKey.value = null;
  overviewDrawerOpen.value = false;
  strategyDrawerOpen.value = false;
  quickPositionTarget.value = null;
  actionSheetKey.value = null;
  sortSheetOpen.value = false;
  if (options?.clearFeed) {
    clearSparklineCache();
    feed.value = null;
    feedError.value = '';
    lastUpdatedAt.value = null;
  }
  authenticated.value = false;
}

async function handleLogout(): Promise<void> {
  resetSessionState({ clearFeed: true });
  await mobileApi.logout();
}

// ── Lifecycle ──
let mediaQuery: MediaQueryList | null = null;
let unsubscribeAuthLost: (() => void) | null = null;

function handleSystemThemeChange(e: MediaQueryListEvent): void {
  systemDark.value = e.matches;
}

onMounted(() => {
  if (typeof window !== 'undefined' && window.matchMedia) {
    mediaQuery = window.matchMedia('(prefers-color-scheme: dark)');
    systemDark.value = mediaQuery.matches;
    mediaQuery.addEventListener('change', handleSystemThemeChange);
  }

  unsubscribeAuthLost = mobileApi.onAuthLost(() => {
    resetSessionState();
    authError.value = '登录状态已过期，请重新登录';
  });

  if (authenticated.value) {
    startPolling();
  }
});

onBeforeUnmount(() => {
  stopPolling();
  clearTouchFreeze();
  groupTabsObserver?.disconnect();
  groupTabsObserver = null;
  mediaQuery?.removeEventListener('change', handleSystemThemeChange);
  unsubscribeAuthLost?.();
});
</script>

<template>
  <div class="mobile-root">
    <!-- ── Login / Register Screen ── -->
    <main v-if="!authenticated" class="auth-screen">
      <div class="auth-card">
        <div class="auth-brand">
          <div class="brand-dot" aria-hidden="true" />
          <div>
            <h1 class="auth-title">Quant 行情</h1>
            <p class="auth-subtitle">连接你的云端行情服务，随时查看自选与分时</p>
          </div>
        </div>

        <div class="auth-mode-tabs" role="tablist">
          <button
            type="button"
            role="tab"
            class="mode-tab"
            :class="{ active: authMode === 'login' }"
            :aria-selected="authMode === 'login'"
            @click="authMode = 'login'; authError = ''"
          >
            登录
          </button>
          <button
            type="button"
            role="tab"
            class="mode-tab"
            :class="{ active: authMode === 'register' }"
            :aria-selected="authMode === 'register'"
            @click="authMode = 'register'; authError = ''"
          >
            注册
          </button>
        </div>

        <form class="auth-form" @submit.prevent="handleAuthSubmit">
          <div v-if="authError" class="error-banner" role="alert">
            {{ authError }}
          </div>

          <label class="field">
            <span class="field-label">用户名</span>
            <input
              v-model="username"
              type="text"
              autocomplete="username"
              placeholder="输入账号用户名"
              class="field-input"
              required
            />
          </label>

          <label class="field">
            <span class="field-label">密码</span>
            <input
              v-model="password"
              type="password"
              :autocomplete="authMode === 'login' ? 'current-password' : 'new-password'"
              placeholder="输入密码"
              class="field-input"
              required
            />
          </label>

          <div class="server-toggle-row">
            <button
              type="button"
              class="server-toggle-btn"
              @click="showServerField = !showServerField"
            >
              <Server :size="13" />
              <span>{{ showServerField ? '收起服务器地址' : '自定义服务器地址' }}</span>
            </button>
          </div>

          <label v-if="showServerField" class="field">
            <span class="field-label">服务器地址</span>
            <input
              v-model="serverUrlInput"
              type="url"
              inputmode="url"
              placeholder="https://your-server.example.com"
              class="field-input mono"
            />
          </label>

          <button type="submit" class="submit-btn" :disabled="authLoading">
            {{ authLoading ? '请稍候...' : authMode === 'login' ? '登录' : '注册并登录' }}
          </button>
        </form>
      </div>
    </main>

    <!-- ── Authenticated Main Shell ── -->
    <template v-else>
      <header class="top-header">
        <div class="header-left">
          <span class="app-title">Quant</span>
          <span class="session-pill" :class="{ 'is-live': sessionInfo.live }">
            <span class="session-dot" aria-hidden="true" />
            {{ sessionInfo.label }}
          </span>
        </div>

        <div class="header-actions">
          <button
            type="button"
            class="strategy-btn"
            :class="{ active: strategyDrawerOpen }"
            title="打开 A 股波段策略工作台"
            @click="openStrategyDrawer"
          >
            <TrendingUp :size="14" aria-hidden="true" />
            <span>策略</span>
            <span
              v-if="actionableSignalCount > 0"
              class="strategy-badge tabular-nums"
              :class="{ 'is-unread': mobileUnreadKeys.size > 0 }"
            >
              {{ actionableSignalCount }}
            </span>
          </button>

          <button
            type="button"
            class="icon-btn"
            :class="{ active: showSparkline }"
            :title="showSparkline ? '隐藏迷你分时图' : '显示迷你分时图'"
            :aria-label="showSparkline ? '隐藏迷你分时图' : '显示迷你分时图'"
            :aria-pressed="showSparkline"
            @click="toggleSparkline"
          >
            <Activity :size="15" />
          </button>

          <button
            type="button"
            class="icon-btn"
            title="手动刷新"
            aria-label="手动刷新"
            :disabled="feedLoading"
            @click="handleManualRefresh"
          >
            <RefreshCw :size="16" :class="{ 'is-spinning': feedLoading }" />
          </button>

          <button
            type="button"
            class="icon-btn"
            title="退出登录"
            aria-label="退出登录"
            @click="handleLogout"
          >
            <LogOut :size="16" />
          </button>
        </div>
      </header>

      <div v-if="feedError" class="stale-banner" role="status">
        <span>{{ feedError }}</span>
        <button type="button" class="stale-retry" @click="handleManualRefresh">重试</button>
      </div>

      <!-- 盘中新信号内联提醒条（点击直达日 K 买卖点并定位到买卖点汇总） -->
      <TickerAlertBanner
        v-if="mobileAlertBanner"
        variant="mobile"
        :badge="mobileAlertBanner.badge"
        :text="mobileAlertBanner.text"
        :right-text="mobileAlertBanner.rightText"
        :tone="mobileAlertBanner.tone"
        @click="handleAlertBannerClick"
        @dismiss="dismissMobileAlertBanner"
      />

      <MarketOverviewStrip
        v-if="settings.ticker_show_overview && feed?.overview"
        variant="mobile"
        :summary="feed.overview"
        @click="overviewDrawerOpen = true"
      />
      <button
        v-if="zz1000Thermometer"
        type="button"
        class="mobile-thermo-bar tabular-nums"
        :title="`中证1000 温度计：${zz1000Thermometer.compact}`"
        @click="openStrategyDrawer"
      >
        <span class="thermo-left">
          <span class="thermo-title">中证1000</span>
          <span class="thermo-state" :class="`thermo-${zz1000Thermometer.tone}`">
            <span class="thermo-dot" aria-hidden="true" />
            {{ zz1000Thermometer.label }}
          </span>
        </span>
        <span class="thermo-right">
          <span class="thermo-guide">{{ zz1000Thermometer.guidance }}</span>
          <ChevronRight :size="12" class="thermo-chevron" aria-hidden="true" />
        </span>
      </button>

      <main class="feed-content">
        <div v-if="!feed && feedLoading" class="empty-state">
          正在加载行情...
        </div>

        <div v-else-if="feed && indexItems.length === 0 && watchGroups.length === 0" class="empty-state">
          暂无行情标的，请在桌面端添加自选并开启同步
        </div>

        <template v-else-if="feed">
          <!-- 顶部固定指数区（指数不显示均线警示） -->
          <section v-if="indexItems.length > 0" class="indices-section" aria-label="主要指数">
            <MobileTickerRow
              v-for="item in indexItems"
              :key="item.key"
              :item="item"
              :session="feed.session"
              :show-sparkline="showSparkline"
              :sparkline-style="settings.ticker_chart_style"
              :show-turnover-delta="settings.ticker_show_turnover_delta"
              nearby-ma-mode="off"
              :theme-key="themeKey"
              @select="openDetail($event.key, 'minute')"
            />
          </section>

          <!-- 自选分组切换栏（左侧视图切换 + 滚动区「⚡ 买卖点」/「持仓」/ 策略分队或自选分组，右侧固定排序按钮） -->
          <div v-if="watchGroups.length > 0" class="group-bar-wrap" :class="{ 'has-mode-btn': hasEligibleStocks }">
            <button
              v-if="hasEligibleStocks"
              type="button"
              class="group-mode-btn"
              :class="{ 'is-stage': effectiveGroupMode === 'stage' }"
              :title="
                effectiveGroupMode === 'stage'
                  ? '当前：策略自动分队（点击切换为手动自选分组）'
                  : '当前：手动自选分组（点击切换为策略自动分队）'
              "
              @click="toggleGroupMode"
            >
              <Sparkles v-if="effectiveGroupMode === 'stage'" :size="12" aria-hidden="true" />
              <Folder v-else :size="12" aria-hidden="true" />
              <span>{{ effectiveGroupMode === 'stage' ? '分队' : '分组' }}</span>
            </button>
            <div
              ref="groupTabsEl"
              class="group-tabs-bar"
              :class="{ 'fade-left': canScrollTabsLeft, 'fade-right': canScrollTabsRight }"
              role="tablist"
              :aria-label="effectiveGroupMode === 'stage' ? '策略分队' : '自选分组'"
              @scroll.passive="updateGroupTabsFade"
            >
              <button
                type="button"
                role="tab"
                class="group-tab signal-group-tab"
                :class="[
                  `tone-${allSignalSummary.topTone}`,
                  {
                    active: isSignalsGroup,
                    'has-signals': allSignalSummary.actionableCount > 0,
                    'is-unread': mobileUnreadKeys.size > 0,
                  },
                ]"
                :aria-selected="isSignalsGroup"
                @click="selectGroup(MOBILE_SIGNALS_GROUP)"
              >
                <Zap :size="12" aria-hidden="true" />
                <span>买卖点</span>
                <span v-if="allSignalSummary.actionableCount > 0" class="group-tab-cnt tabular-nums">
                  {{ allSignalSummary.actionableCount }}
                </span>
              </button>
              <button
                v-if="hasPositions"
                type="button"
                role="tab"
                class="group-tab position-group-tab"
                :class="{ active: isPositionsGroup }"
                :aria-selected="isPositionsGroup"
                @click="selectGroup(MOBILE_POSITIONS_GROUP)"
              >
                <span>持仓</span>
                <span
                  v-if="positionSignalSummary.actionableCount > 0"
                  class="group-sig-dot"
                  :class="`tone-${positionSignalSummary.topTone}`"
                  aria-hidden="true"
                />
                <span class="group-tab-cnt tabular-nums">{{ positionStocks.length }}</span>
              </button>
              <template v-if="effectiveGroupMode === 'stage'">
                <button
                  v-for="tab in TICKER_STAGE_TABS"
                  :key="tab.stage"
                  type="button"
                  role="tab"
                  class="group-tab stage-group-tab"
                  :class="[
                    `stage-${tab.stage}`,
                    {
                      active: activeStage === tab.stage,
                      'is-empty': stageCounts[tab.stage] === 0,
                    },
                  ]"
                  :aria-selected="activeStage === tab.stage"
                  :title="`${tab.label}（${stageCounts[tab.stage]}只）· ${tab.desc}`"
                  @click="selectGroup(stageToMobileGroup(tab.stage))"
                >
                  <span>{{ tab.shortLabel }}</span>
                  <span
                    v-if="(stageSignalMap.get(tab.stage)?.actionableCount ?? 0) > 0"
                    class="group-sig-dot"
                    :class="`tone-${stageSignalMap.get(tab.stage)!.topTone}`"
                    aria-hidden="true"
                  />
                  <span class="group-tab-cnt tabular-nums">{{ stageCounts[tab.stage] }}</span>
                </button>
              </template>
              <template v-else>
                <button
                  v-for="g in watchGroups"
                  :key="g.name"
                  type="button"
                  role="tab"
                  class="group-tab"
                  :class="{ active: !isSignalsGroup && !isPositionsGroup && activeStage === null && activeGroup?.name === g.name }"
                  :aria-selected="!isSignalsGroup && !isPositionsGroup && activeStage === null && activeGroup?.name === g.name"
                  @click="selectGroup(g.name)"
                >
                  <span>{{ g.name }}</span>
                  <span
                    v-if="(groupSignalMap.get(g.name)?.actionableCount ?? 0) > 0"
                    class="group-sig-dot"
                    :class="`tone-${groupSignalMap.get(g.name)!.topTone}`"
                    aria-hidden="true"
                  />
                  <span class="group-tab-cnt tabular-nums">{{ resolveGroupStocks(g).length }}</span>
                </button>
              </template>
            </div>
            <button
              type="button"
              class="group-sort-btn"
              :class="{ active: effectiveSortMode !== 'default', 'is-disabled': isSignalsGroup }"
              :disabled="isSignalsGroup"
              :title="isSignalsGroup ? '买卖点视图固定按信号优先排序' : '排序方式'"
              aria-label="排序方式"
              @click="sortSheetOpen = true"
            >
              <ArrowUpDown :size="13" aria-hidden="true" />
              <span v-if="effectiveSortMode !== 'default'" class="group-sort-label">
                {{ TICKER_SORT_LABELS[effectiveSortMode].short }}
              </span>
            </button>
          </div>

          <!-- 当前分组（或跨分组买卖点）自选列表 -->
          <div
            v-if="displayedStocks.length > 0"
            class="ticker-list"
            @touchstart.passive="onTickerListTouchStart"
            @touchend.passive="onTickerListTouchEnd"
            @touchcancel.passive="onTickerListTouchEnd"
          >
            <MobileTickerRow
              v-for="item in displayedStocks"
              :key="item.key"
              :item="item"
              :session="feed.session"
              :show-sparkline="showSparkline"
              :sparkline-style="settings.ticker_chart_style"
              :show-turnover-delta="settings.ticker_show_turnover_delta"
              :nearby-ma-mode="settings.ticker_nearby_ma_mode"
              :signal-mode="effectiveSignalMode"
              :show-strength-radar="settings.ticker_strength_radar ?? true"
              :is-new="mobileRecentKeys.has(`${item.market}:${item.code}`)"
              :theme-key="themeKey"
              @select="openDetail($event.key, isSignalsGroup ? 'daily' : 'minute')"
              @edit-position="openQuickPosition($event)"
              @quick-action="openQuickActionSheet($event)"
            />
          </div>
          <div v-else-if="isSignalsGroup" class="empty-state empty-group">
            当前全自选暂无买卖点信号
          </div>
          <div v-else-if="isPositionsGroup" class="empty-state empty-group">
            当前暂无已录持仓
          </div>
          <div v-else-if="activeStage !== null" class="empty-state empty-group">
            {{ emptyStageText }}
          </div>
          <div v-else-if="activeGroup" class="empty-state empty-group">
            「{{ activeGroup.name }}」分组下暂无自选
          </div>
        </template>
      </main>

      <footer v-if="lastUpdatedText" class="feed-footer tabular-nums">
        更新于 {{ lastUpdatedText }} · 长按标的快捷设持仓
      </footer>

      <MobileDetailDrawer
        v-if="detailMounted"
        :item="selectedItem"
        :items="detailNavItems"
        :initial-period="detailInitialPeriod"
        @select="selectedKey = $event"
        @position-updated="handleManualRefresh"
        @close="selectedKey = null"
      />

      <MobileStrategyDrawer
        v-if="strategyMounted"
        :open="strategyDrawerOpen"
        :items="feed?.items ?? []"
        @open-chart="openChartFromStrategy"
        @position-updated="handleManualRefresh"
        @close="strategyDrawerOpen = false"
      />

      <MobileOverviewDrawer
        v-if="overviewMounted"
        :open="overviewDrawerOpen"
        :initial-summary="feed?.overview ?? null"
        :top-n="settings.sector_top_n ?? 5"
        @close="overviewDrawerOpen = false"
      />

      <MobilePositionSheet
        :open="Boolean(quickPositionTarget)"
        :target="quickPositionTarget"
        @close="quickPositionTarget = null"
        @saved="handleQuickPositionSaved"
      />

      <!-- 长按/右键快捷操作面板 -->
      <MobileSheet
        :open="Boolean(actionSheetItem && actionSheetMeta)"
        :label="actionSheetItem ? `${actionSheetItem.name} 快捷操作` : '快捷操作'"
        :z-index="360"
        :closable="!clearingActionPosition"
        @close="closeQuickActionSheet"
      >
        <template v-if="actionSheetItem && actionSheetMeta">
          <div class="quick-sheet-head tabular-nums">
            <div class="qs-title-row">
              <span class="qs-name">{{ actionSheetItem.name }}</span>
              <span class="qs-code">{{ actionSheetMeta.codeText }}</span>
            </div>
            <div class="qs-quote-row">
              <span class="qs-price" :class="actionSheetMeta.pctTone">{{ actionSheetMeta.priceText }}</span>
              <span class="qs-pct" :class="actionSheetMeta.pctTone">{{ actionSheetMeta.pctText }}</span>
              <span v-if="actionSheetMeta.costText" class="qs-pos-summary">
                成本 {{ actionSheetMeta.costText }}
                <span v-if="actionSheetMeta.pnlText" :class="actionSheetMeta.pnlTone">
                  ({{ actionSheetMeta.pnlText }})
                </span>
              </span>
            </div>
          </div>

          <div v-if="actionSheetError" class="qs-error" role="alert">
            {{ actionSheetError }}
          </div>

          <div class="quick-sheet-actions">
            <button
              v-if="actionSheetCanPosition"
              type="button"
              class="qs-btn is-primary"
              @click="openQuickPosition(actionSheetItem)"
            >
              <Wallet :size="16" aria-hidden="true" />
              <span>{{ actionSheetItem.position ? '编辑持仓成本' : '设置持仓成本' }}</span>
            </button>

            <button
              v-if="actionSheetItem.position"
              type="button"
              class="qs-btn is-danger"
              :disabled="clearingActionPosition"
              @click="handleClearPositionFromSheet"
            >
              <Trash2 :size="16" aria-hidden="true" />
              <span>{{ clearingActionPosition ? '清除中...' : '清除持仓' }}</span>
            </button>

            <button type="button" class="qs-btn" @click="openDetailFromSheet('minute')">
              <Activity :size="16" aria-hidden="true" />
              <span>查看分时图</span>
            </button>

            <button type="button" class="qs-btn" @click="openDetailFromSheet('daily')">
              <BarChart3 :size="16" aria-hidden="true" />
              <span>查看日 K 线</span>
            </button>

            <button v-if="actionSheetIsEligible" type="button" class="qs-btn" @click="openStrategyFromSheet">
              <TrendingUp :size="16" aria-hidden="true" />
              <span>查看波段策略</span>
            </button>
          </div>

          <button
            type="button"
            class="qs-cancel"
            :disabled="clearingActionPosition"
            @click="closeQuickActionSheet"
          >
            取消
          </button>
        </template>
      </MobileSheet>

      <!-- 排序方式底部面板 -->
      <MobileSheet
        :open="sortSheetOpen"
        label="排序方式"
        :z-index="360"
        @close="sortSheetOpen = false"
      >
        <div class="quick-sheet-head">
          <div class="qs-title-row">
            <span class="qs-name">排序方式</span>
          </div>
        </div>

        <div class="quick-sheet-actions" role="radiogroup" aria-label="排序方式">
          <button
            v-for="mode in TICKER_SORT_MODES"
            :key="mode"
            type="button"
            role="radio"
            class="qs-btn sort-option"
            :class="{
              'is-selected': sortMode === mode,
              'is-unavailable': !isTickerSortAvailable(mode, sortAvailability),
            }"
            :aria-checked="sortMode === mode"
            :disabled="!isTickerSortAvailable(mode, sortAvailability)"
            @click="selectSortMode(mode)"
          >
            <span class="sort-option-text">
              <span class="sort-option-label">{{ TICKER_SORT_LABELS[mode].menu }}</span>
              <span v-if="sortUnavailableHint(mode)" class="sort-option-hint">
                {{ sortUnavailableHint(mode) }}
              </span>
            </span>
            <Check
              v-if="sortMode === mode"
              :size="16"
              class="sort-option-check"
              aria-hidden="true"
            />
          </button>
        </div>

        <button type="button" class="qs-cancel" @click="sortSheetOpen = false">取消</button>
      </MobileSheet>
    </template>
  </div>
</template>

<style scoped>
.mobile-root {
  min-height: 100dvh;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-0);
  color: var(--color-text-primary);
}

/* ── Auth Screen ── */
.auth-screen {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px 16px;
}

.auth-card {
  width: 100%;
  max-width: 380px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 14px;
  padding: 22px 18px;
  box-shadow: var(--shadow-md);
}

.auth-brand {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 18px;
}

.brand-dot {
  width: 34px;
  height: 34px;
  border-radius: 10px;
  background: linear-gradient(135deg, var(--color-accent), var(--color-up));
  flex: 0 0 auto;
}

.auth-title {
  margin: 0;
  font-size: 18px;
  font-weight: 700;
}

.auth-subtitle {
  margin: 2px 0 0;
  font-size: 12px;
  color: var(--color-text-secondary);
}

.auth-mode-tabs {
  display: flex;
  gap: 4px;
  padding: 3px;
  border-radius: var(--radius-md);
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
  margin-bottom: 16px;
}

.mode-tab {
  flex: 1;
  height: 32px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
}

.mode-tab.active {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.auth-form {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.error-banner {
  padding: 8px 10px;
  border-radius: var(--radius-md);
  background: var(--color-error-bg);
  border: 1px solid var(--color-error-border);
  color: var(--color-error);
  font-size: 12px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.field-label {
  font-size: 12px;
  color: var(--color-text-secondary);
  font-weight: 500;
}

.field-input {
  height: 40px;
  padding: 0 12px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-size: 14px;
  outline: none;
}

.field-input:focus {
  border-color: var(--color-accent);
}

.field-input.mono {
  font-family: var(--font-mono);
  font-size: 12px;
}

.server-toggle-row {
  display: flex;
  justify-content: flex-end;
}

.server-toggle-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 4px;
  border: none;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 12px;
  cursor: pointer;
}

.submit-btn {
  height: 42px;
  margin-top: 4px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-accent);
  color: #ffffff;
  font-size: 14px;
  font-weight: 600;
  cursor: pointer;
}

.submit-btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

/* ── Sticky Top Header ── */
.top-header {
  position: sticky;
  top: 0;
  z-index: var(--z-sticky);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: calc(10px + env(safe-area-inset-top, 0px)) 12px 10px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
}

.header-left {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.app-title {
  font-size: 16px;
  font-weight: 700;
  letter-spacing: -0.01em;
}

.session-pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 11px;
  font-weight: 600;
  padding: 2px 8px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}

.session-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-text-tertiary);
}

.session-pill.is-live {
  background: var(--color-up-bg);
  color: var(--color-up);
}

.session-pill.is-live .session-dot {
  background: var(--color-up);
}

.header-actions {
  display: flex;
  align-items: center;
  gap: 6px;
}

.strategy-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 32px;
  padding: 0 9px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.strategy-btn.active {
  background: var(--color-accent-dim);
  border-color: transparent;
  color: var(--color-accent);
}
.strategy-badge {
  min-width: 16px;
  height: 16px;
  padding: 0 4px;
  border-radius: var(--radius-full);
  background: var(--color-up);
  color: #ffffff;
  font-size: 10px;
  font-weight: 700;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-family: var(--font-mono);
}
.strategy-badge.is-unread {
  animation: mobile-sig-pulse 1.6s ease-in-out infinite;
}

.icon-btn {
  width: 32px;
  height: 32px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}

.icon-btn:active {
  background: var(--color-surface-2);
}

.icon-btn.active {
  background: var(--color-accent-dim);
  border-color: transparent;
  color: var(--color-accent);
}

/* ── Stale / Error Banner ── */
.stale-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 7px 14px;
  background: var(--color-warning-bg);
  border-bottom: 1px solid var(--color-warning-border);
  color: var(--color-warning);
  font-size: 12px;
}

.stale-retry {
  border: 1px solid var(--color-warning-border);
  background: transparent;
  color: inherit;
  border-radius: var(--radius-sm);
  padding: 2px 8px;
  font-size: 11px;
  cursor: pointer;
}

/* ── ZZ1000 Market Thermometer ── */
.mobile-thermo-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  padding: 5px 12px;
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11px;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--transition-fast);
}
.mobile-thermo-bar:active {
  background: var(--color-surface-2);
}
.thermo-left,
.thermo-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.thermo-title {
  font-weight: 500;
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}
.thermo-state {
  --th-color: var(--color-text-tertiary);
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: color-mix(in srgb, var(--th-color) 82%, var(--color-text-secondary));
  font-weight: 600;
  flex-shrink: 0;
}
.thermo-state.thermo-bull { --th-color: var(--color-up); }
.thermo-state.thermo-bear { --th-color: var(--color-down); }
.thermo-dot {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--th-color) 85%, transparent);
  flex-shrink: 0;
}
.thermo-guide {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--color-text-secondary);
}
.thermo-chevron {
  flex-shrink: 0;
  color: var(--color-text-tertiary);
  opacity: 0.7;
}

/* ── Feed Content ── */
.feed-content {
  flex: 1;
  display: flex;
  flex-direction: column;
}

.empty-state {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  text-align: center;
  padding: 48px 24px;
  color: var(--color-text-secondary);
  font-size: 14px;
}

.ticker-list {
  display: flex;
  flex-direction: column;
}

.indices-section {
  display: flex;
  flex-direction: column;
  border-bottom: 6px solid var(--color-surface-2);
}

.group-bar-wrap {
  display: flex;
  align-items: center;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
}

.group-mode-btn {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 3px;
  height: 28px;
  margin-left: 10px;
  padding: 0 8px;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  background: var(--color-surface-0);
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
}

.group-mode-btn:active {
  background: var(--color-surface-2);
}

.group-mode-btn.is-stage {
  background: var(--color-accent-dim);
  border-color: transparent;
  color: var(--color-accent);
  font-weight: 600;
}

.group-tabs-bar {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 8px 8px 12px;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  -webkit-overflow-scrolling: touch;
}

.group-bar-wrap.has-mode-btn .group-tabs-bar {
  padding-left: 6px;
}

.group-tabs-bar::-webkit-scrollbar {
  display: none;
}

.group-tabs-bar.fade-left {
  -webkit-mask-image: linear-gradient(to right, transparent 0, #000 16px, #000 100%);
  mask-image: linear-gradient(to right, transparent 0, #000 16px, #000 100%);
}

.group-tabs-bar.fade-right {
  -webkit-mask-image: linear-gradient(to right, #000 0, #000 calc(100% - 16px), transparent 100%);
  mask-image: linear-gradient(to right, #000 0, #000 calc(100% - 16px), transparent 100%);
}

.group-tabs-bar.fade-left.fade-right {
  -webkit-mask-image: linear-gradient(
    to right,
    transparent 0,
    #000 16px,
    #000 calc(100% - 16px),
    transparent 100%
  );
  mask-image: linear-gradient(
    to right,
    transparent 0,
    #000 16px,
    #000 calc(100% - 16px),
    transparent 100%
  );
}

.group-sort-btn {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  height: 28px;
  margin-right: 10px;
  padding: 0 8px;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  background: var(--color-surface-0);
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
}

.group-sort-btn:active:not(:disabled) {
  background: var(--color-surface-2);
}

.group-sort-btn.active {
  background: var(--color-accent-dim);
  border-color: transparent;
  color: var(--color-accent);
  font-weight: 600;
}

.group-sort-btn.is-disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.group-sort-label {
  font-size: 11px;
  line-height: 1;
}

.group-tab {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 10px;
  border: 1px solid transparent;
  border-radius: var(--radius-md);
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
}

.group-tab:active {
  background: var(--color-surface-2);
}

.group-tab.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.stage-group-tab.is-empty:not(.active) {
  opacity: 0.48;
}

.stage-group-tab.active.stage-pullback_ready {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}

.stage-group-tab.active.stage-wait_b_wave {
  background: var(--color-warning-bg);
  color: var(--color-warning);
}

.stage-group-tab.active.stage-wait_pullback {
  background: var(--color-up-bg);
  color: var(--color-up);
}

.stage-group-tab.active.stage-trend_broken {
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}

.signal-group-tab {
  --sg-color: var(--color-text-secondary);
  --sg-bg: transparent;
  --pulse-color: var(--sg-color);
  border: 1px solid transparent;
  background: var(--sg-bg);
  color: var(--sg-color);
}
.signal-group-tab.has-signals.tone-buy {
  --sg-color: var(--color-up);
  --sg-bg: var(--color-up-bg);
}
.signal-group-tab.has-signals.tone-sell,
.signal-group-tab.has-signals.tone-stop {
  --sg-color: var(--color-down);
  --sg-bg: var(--color-down-bg);
}
.signal-group-tab.has-signals.tone-watch {
  --sg-color: var(--color-warning);
  --sg-bg: color-mix(in srgb, var(--color-warning) 14%, transparent);
}
.signal-group-tab.active {
  border-color: var(--sg-color);
  background: var(--sg-bg);
  color: var(--sg-color);
}
.signal-group-tab.active:not(.has-signals) {
  border-color: transparent;
  background: var(--color-accent-dim);
  color: var(--color-accent);
}
.signal-group-tab.is-unread {
  animation: mobile-sig-pulse 1.6s ease-in-out infinite;
}

.position-group-tab {
  border: 1px solid transparent;
  background: transparent;
  color: var(--color-cost-line);
}
.position-group-tab:active {
  background: var(--color-surface-2);
}
.position-group-tab.active {
  border-color: var(--color-cost-line);
  background: transparent;
  color: var(--color-cost-line);
  font-weight: 600;
}

.group-sig-dot {
  width: 5.5px;
  height: 5.5px;
  border-radius: 9999px;
  flex-shrink: 0;
}
.group-sig-dot.tone-buy { background: var(--color-up); }
.group-sig-dot.tone-sell,
.group-sig-dot.tone-stop { background: var(--color-down); }
.group-sig-dot.tone-watch { background: var(--color-warning); }

@keyframes mobile-sig-pulse {
  0%, 100% {
    box-shadow: 0 0 0 0 color-mix(in srgb, var(--pulse-color, var(--color-up)) 48%, transparent);
  }
  50% {
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--pulse-color, var(--color-up)) 0%, transparent);
  }
}
@media (prefers-reduced-motion: reduce) {
  .strategy-badge.is-unread,
  .signal-group-tab.is-unread {
    animation: none;
  }
}

.group-tab-cnt {
  font-size: 10px;
  opacity: 0.78;
}

.empty-group {
  padding: 36px 24px;
  font-size: 13px;
}

.feed-footer {
  text-align: center;
  padding: 12px 12px calc(14px + env(safe-area-inset-bottom, 0px));
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.quick-sheet-head {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 0 2px 6px;
  border-bottom: 1px solid var(--color-border-0);
}

.qs-title-row {
  display: flex;
  align-items: baseline;
  gap: 6px;
}

.qs-name {
  font-size: 16px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.qs-code {
  font-size: 11.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}

.qs-quote-row {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 8px;
  font-family: var(--font-mono);
  font-size: 13px;
}

.qs-price {
  font-weight: 600;
}

.qs-pos-summary {
  margin-left: auto;
  font-size: 11.5px;
  color: var(--color-cost-line);
}

.qs-error {
  padding: 7px 10px;
  border-radius: var(--radius-md);
  background: var(--color-error-bg);
  border: 1px solid var(--color-error-border);
  color: var(--color-error);
  font-size: 12px;
}

.quick-sheet-actions {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.qs-btn {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  height: 44px;
  padding: 0 14px;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-size: 14px;
  font-weight: 500;
  cursor: pointer;
  text-align: left;
}

.qs-btn:active {
  background: var(--color-surface-2);
}

.qs-btn.is-primary {
  border-color: color-mix(in srgb, var(--color-cost-line) 48%, transparent);
  background: color-mix(in srgb, var(--color-cost-line) 12%, transparent);
  color: var(--color-cost-line);
  font-weight: 600;
}

.qs-btn.is-danger {
  border-color: var(--color-error-border);
  background: var(--color-error-bg);
  color: var(--color-error);
}

.qs-btn:disabled,
.qs-cancel:disabled {
  opacity: 0.55;
  cursor: not-allowed;
}

.sort-option {
  height: auto;
  min-height: 44px;
  padding: 8px 14px;
  justify-content: space-between;
}

.sort-option.is-selected {
  border-color: color-mix(in srgb, var(--color-accent) 45%, transparent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.sort-option-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.sort-option-label {
  line-height: 1.3;
}

.sort-option-hint {
  font-size: 11.5px;
  font-weight: 400;
  color: var(--color-text-tertiary);
  line-height: 1.3;
}

.sort-option-check {
  flex-shrink: 0;
  color: var(--color-accent);
}

.qs-cancel {
  height: 42px;
  width: 100%;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 14px;
  font-weight: 600;
  cursor: pointer;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
</style>
