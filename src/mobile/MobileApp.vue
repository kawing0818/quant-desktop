<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import {
  Activity,
  ArrowUpDown,
  BarChart3,
  Check,
  ChevronLeft,
  ChevronRight,
  Compass,
  LayoutGrid,
  LogOut,
  Search,
  Server,
  SlidersHorizontal,
  Trash2,
  Wallet,
  X,
  Zap,
} from '@lucide/vue';
import type { PeriodType, StockPosition } from '@/types';
import { ApiError, mobileApi, STORAGE_KEYS } from './api';
import {
  cnCategory,
  formatCode,
  formatIndexCode,
  formatMarketSummaryMetrics,
  formatPrice,
  getQuotePrecision,
} from '@/utils/format';
import {
  calcPositionPnlPct,
  formatSignedPct,
  formatV14Thermometer,
  pctToneClass,
  sortItemsByPosition,
  supportsPosition,
} from '@/utils/strategyFormat';
import { syncMobileChartSettings } from './mobileSettingsStore';
import { createVisibilityPoller, type VisibilityPoller } from './polling';
import { clearSparklineCache } from './sparklineCache';
import { resolveNavigableItems } from './detailSwipe';
import { useHorizontalSwipe } from '@/composables/useHorizontalSwipe';
import { useScrollEdgeFade } from '@/composables/useScrollEdgeFade';
import {
  MOBILE_WATCH_GROUP_KEY,
  normalizeSavedMobileGroupName,
  resolveMobileActiveGroupName,
} from './activeGroup';
import {
  applyFrozenOrder,
  cycleTickerFieldSort,
  effectiveTickerSortMode,
  parseTickerSortMode,
  sortTickerItems,
  TICKER_SORT_LABELS,
  type TickerQuickSortField,
  type TickerSortMode,
} from '@/utils/tickerSort';
import { selectWatchFocusItems } from '@/utils/watchFocus';
import MobilePositionSheet, { type MobilePositionTarget } from './MobilePositionSheet.vue';
import MobileSheet from './MobileSheet.vue';
import MobileTickerRow from './MobileTickerRow.vue';
import MarketTag from '@/components/watchlist/MarketTag.vue';

const MobileDetailDrawer = defineAsyncComponent(() => import('./MobileDetailDrawer.vue'));
const MobileMarketTab = defineAsyncComponent(() => import('./MobileMarketTab.vue'));
const MobileStrategyTab = defineAsyncComponent(() => import('./MobileStrategyTab.vue'));

import type {
  AuthUser,
  MarketSession,
  MobileSearchStockResult,
  MobileTickerFeed,
  MobileTickerItem,
  MobileTickerSettings,
  MobileWatchGroup,
} from './types';

type MobileMainTab = 'watch' | 'market' | 'strategy';
type WatchPrefMode = 'sync' | 'local';
type ThemeOverrideMode = 'follow' | 'dark' | 'light';

interface MobileWatchPrefOverrides {
  showSparkline?: boolean;
  showTurnoverDelta?: boolean;
  nearbyMaMode?: 'off' | 'nearby' | 'always';
  showPositionSignal?: boolean;
}

const DEFAULT_SETTINGS: MobileTickerSettings = {
  theme: 'system',
  color_scheme: 'cn',
  ticker_chart_enabled: false,
  ticker_chart_style: 'axis',
  ticker_show_overview: true,
  ticker_show_turnover_delta: false,
  ticker_nearby_ma_mode: 'off',
  ticker_nearby_ma_threshold: 2,
  ticker_signal_mode: 'active',
  ticker_signal_alert_mode: 'strong',
  ticker_group_mode: 'stage',
  ticker_items_per_page: 2,
  minute_show_nearby_ma: false,
  minute_show_compare_avg5: true,
  chart_compare_market_mode: 'leading',
  chart_overlay_market: false,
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

function readStoredUsername(): string {
  try {
    const raw = localStorage.getItem(STORAGE_KEYS.user);
    if (!raw) return '';
    const parsed = JSON.parse(raw) as Partial<AuthUser> | null;
    return typeof parsed?.username === 'string' ? parsed.username : '';
  } catch {
    return '';
  }
}

const loggedInUsername = ref(readStoredUsername());

// ── 3-Tab Shell & Lazy Mount Latches (aligned with desktop: 盯盘 / 市场 / 策略) ──
const activeTab = ref<MobileMainTab>('watch');
const detailMounted = ref(false);
const marketMounted = ref(false);
const strategyMounted = ref(false);

const selectedKey = ref<string | null>(null);
const detailInitialPeriod = ref<PeriodType>('minute');

watch(selectedKey, (k) => {
  if (k) detailMounted.value = true;
});
watch(activeTab, (tab) => {
  if (tab === 'market') marketMounted.value = true;
  if (tab === 'strategy') strategyMounted.value = true;
  if (tab === 'watch') {
    void nextTick(() => {
      updateGroupTabsFade();
      scrollActiveGroupTabIntoView();
    });
  }
});

// ── Feed & Sheets State ──
const feed = ref<MobileTickerFeed | null>(null);
const feedLoading = ref(false);
const feedError = ref('');

const prefsSheetOpen = ref(false);
const sortSheetOpen = ref(false);
const searchSheetOpen = ref(false);
const searchQuery = ref('');
const searchInputRef = ref<HTMLInputElement | null>(null);
const addTargetGroup = ref('');
const remoteSearchResults = ref<MobileSearchStockResult[]>([]);
const searchLoading = ref(false);
const searchUnsupported = ref(false);
const addingStockCode = ref<string | null>(null);
const addedFeedback = ref('');
const addError = ref('');
const locallyAddedPairs = ref<Set<string>>(new Set());
let searchDebounceTimer: ReturnType<typeof setTimeout> | null = null;
let searchAbort: AbortController | null = null;
let feedbackTimer: ReturnType<typeof setTimeout> | null = null;

const POPULAR_STOCK_CANDIDATES: MobileSearchStockResult[] = [
  { code: 'sh688256', market: 'CN', name: '寒武纪', category: 'GP-A' },
  { code: 'sz002475', market: 'CN', name: '立讯精密', category: 'GP-A' },
  { code: 'sh601318', market: 'CN', name: '中国平安', category: 'GP-A' },
  { code: 'sz000333', market: 'CN', name: '美的集团', category: 'GP-A' },
  { code: 'sh512480', market: 'CN', name: '半导体ETF', category: 'ETF' },
  { code: 'sh600900', market: 'CN', name: '长江电力', category: 'GP-A' },
  { code: 'sh601138', market: 'CN', name: '工业富联', category: 'GP-A' },
  { code: 'sh600030', market: 'CN', name: '中信证券', category: 'GP-A' },
];

const quickPositionTarget = ref<MobilePositionTarget | null>(null);
const actionSheetKey = ref<string | null>(null);
const clearingActionPosition = ref(false);
const actionSheetError = ref('');

watch(searchSheetOpen, (open) => {
  if (open) {
    searchQuery.value = '';
    remoteSearchResults.value = [];
    searchLoading.value = false;
    addError.value = '';
    addedFeedback.value = '';
    const groups = watchGroups.value;
    if (!addTargetGroup.value || !groups.some((g) => g.name === addTargetGroup.value)) {
      addTargetGroup.value = activeGroup.value?.name || groups[0]?.name || '自选';
    }
    void nextTick(() => searchInputRef.value?.focus());
  } else {
    if (searchDebounceTimer) {
      clearTimeout(searchDebounceTimer);
      searchDebounceTimer = null;
    }
    searchAbort?.abort();
    searchAbort = null;
  }
});

watch(searchQuery, (raw) => {
  addError.value = '';
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer);
    searchDebounceTimer = null;
  }
  searchAbort?.abort();
  searchAbort = null;
  const kw = raw.trim();
  if (!kw) {
    remoteSearchResults.value = [];
    searchLoading.value = false;
    return;
  }
  if (searchUnsupported.value) return;
  searchLoading.value = true;
  searchDebounceTimer = setTimeout(async () => {
    searchDebounceTimer = null;
    const ctrl = new AbortController();
    searchAbort = ctrl;
    try {
      const list = await mobileApi.searchStocks(kw, ctrl.signal);
      if (searchAbort === ctrl) {
        remoteSearchResults.value = list;
      }
    } catch (err) {
      if (err instanceof DOMException && err.name === 'AbortError') return;
      if (err instanceof ApiError && (err.status === 404 || err.status === 405)) {
        searchUnsupported.value = true;
      }
      if (searchAbort === ctrl) {
        remoteSearchResults.value = [];
      }
    } finally {
      if (searchAbort === ctrl) {
        searchLoading.value = false;
      }
    }
  }, 220);
});

// ── Unified Display Preferences (Desktop Sync / Local Override) & Theme Override ──
function loadWatchPrefState(): { mode: WatchPrefMode; overrides: MobileWatchPrefOverrides } {
  try {
    const rawMode = localStorage.getItem(STORAGE_KEYS.watchPrefMode);
    const rawOverrides = localStorage.getItem(STORAGE_KEYS.watchPrefOverrides);
    let overrides: MobileWatchPrefOverrides = {};
    if (rawOverrides) {
      const parsed = JSON.parse(rawOverrides) as Record<string, unknown> | null;
      if (parsed && typeof parsed === 'object') {
        if (typeof parsed.showSparkline === 'boolean') overrides.showSparkline = parsed.showSparkline;
        if (typeof parsed.showTurnoverDelta === 'boolean') overrides.showTurnoverDelta = parsed.showTurnoverDelta;
        if (
          parsed.nearbyMaMode === 'off' ||
          parsed.nearbyMaMode === 'nearby' ||
          parsed.nearbyMaMode === 'always'
        ) {
          overrides.nearbyMaMode = parsed.nearbyMaMode;
        }
        if (typeof parsed.showPositionSignal === 'boolean') {
          overrides.showPositionSignal = parsed.showPositionSignal;
        }
      }
    }
    if (rawMode === 'local' || rawMode === 'sync') {
      return { mode: rawMode, overrides };
    }
    // Migrate legacy sparkline override if new preference key is unset
    const legacySpark = localStorage.getItem(STORAGE_KEYS.sparklineOverride);
    if (legacySpark === '1' || legacySpark === '0') {
      return { mode: 'local', overrides: { ...overrides, showSparkline: legacySpark === '1' } };
    }
    return { mode: 'sync', overrides };
  } catch {
    return { mode: 'sync', overrides: {} };
  }
}

function loadThemeOverride(): ThemeOverrideMode {
  try {
    const raw = localStorage.getItem(STORAGE_KEYS.themeOverride);
    if (raw === 'dark' || raw === 'light' || raw === 'follow') return raw;
    return 'follow';
  } catch {
    return 'follow';
  }
}

const initialWatchPrefs = loadWatchPrefState();
const watchPrefMode = ref<WatchPrefMode>(initialWatchPrefs.mode);
const watchPrefOverrides = ref<MobileWatchPrefOverrides>(initialWatchPrefs.overrides);
const themeOverride = ref<ThemeOverrideMode>(loadThemeOverride());

function persistWatchPrefs() {
  try {
    localStorage.setItem(STORAGE_KEYS.watchPrefMode, watchPrefMode.value);
    localStorage.setItem(STORAGE_KEYS.watchPrefOverrides, JSON.stringify(watchPrefOverrides.value));
  } catch {
    // Ignore storage errors
  }
}

function snapshotWatchPrefs(): MobileWatchPrefOverrides {
  return {
    showSparkline: watchPrefOverrides.value.showSparkline ?? effectiveShowSparkline.value,
    showTurnoverDelta: watchPrefOverrides.value.showTurnoverDelta ?? effectiveShowTurnoverDelta.value,
    nearbyMaMode: watchPrefOverrides.value.nearbyMaMode ?? effectiveNearbyMaMode.value,
    showPositionSignal:
      watchPrefOverrides.value.showPositionSignal ?? effectiveShowPositionSignal.value,
  };
}

function setWatchPrefMode(mode: WatchPrefMode) {
  const prevMa = effectiveNearbyMaMode.value;
  const prevDelta = effectiveShowTurnoverDelta.value;
  if (mode === 'local' && watchPrefMode.value !== 'local') {
    watchPrefOverrides.value = snapshotWatchPrefs();
  }
  watchPrefMode.value = mode;
  persistWatchPrefs();
  if (effectiveNearbyMaMode.value !== prevMa || effectiveShowTurnoverDelta.value !== prevDelta) {
    handleManualRefresh();
  }
}

function updateWatchPref(patch: Partial<MobileWatchPrefOverrides>) {
  const prevMa = effectiveNearbyMaMode.value;
  const prevDelta = effectiveShowTurnoverDelta.value;
  watchPrefOverrides.value = { ...snapshotWatchPrefs(), ...patch };
  watchPrefMode.value = 'local';
  persistWatchPrefs();
  if (effectiveNearbyMaMode.value !== prevMa || effectiveShowTurnoverDelta.value !== prevDelta) {
    handleManualRefresh();
  }
}

const NAV_TABS: ReadonlyArray<{ id: MobileMainTab; label: string; icon: typeof Zap }> = [
  { id: 'watch', label: '盯盘', icon: Zap },
  { id: 'market', label: '市场', icon: LayoutGrid },
  { id: 'strategy', label: '策略', icon: Compass },
];

const NEARBY_MA_MODE_OPTIONS: ReadonlyArray<{ value: 'off' | 'nearby' | 'always'; label: string }> = [
  { value: 'off', label: '关闭' },
  { value: 'nearby', label: '仅靠近时' },
  { value: 'always', label: '始终' },
];

const watchPrefToggleRows = computed(() => [
  {
    key: 'sparkline',
    label: '列表迷你分时走势',
    desc: '在股票行内直接展示当日分时小曲线',
    on: effectiveShowSparkline.value,
    toggle: () => updateWatchPref({ showSparkline: !effectiveShowSparkline.value }),
  },
  {
    key: 'turnover',
    label: '较昨增缩量',
    desc: '展示相对昨日同期的放量/缩量金额',
    on: effectiveShowTurnoverDelta.value,
    toggle: () => updateWatchPref({ showTurnoverDelta: !effectiveShowTurnoverDelta.value }),
  },
  {
    key: 'pos',
    label: '持仓盈亏与策略微标',
    desc: '展示持仓浮盈亏与突破/回踩/预警微标',
    on: effectiveShowPositionSignal.value,
    toggle: () => updateWatchPref({ showPositionSignal: !effectiveShowPositionSignal.value }),
  },
]);

function setThemeOverride(next: ThemeOverrideMode) {
  themeOverride.value = next;
  try {
    localStorage.setItem(STORAGE_KEYS.themeOverride, next);
  } catch {
    // Ignore storage errors
  }
}

// ── Theme & Color Scheme Sync ──
const systemDark = ref(
  typeof window !== 'undefined' && window.matchMedia
    ? window.matchMedia('(prefers-color-scheme: dark)').matches
    : true,
);

const settings = computed<MobileTickerSettings>(() => feed.value?.settings ?? DEFAULT_SETTINGS);

const effectiveShowSparkline = computed<boolean>(() =>
  watchPrefMode.value === 'local' && watchPrefOverrides.value.showSparkline !== undefined
    ? watchPrefOverrides.value.showSparkline
    : settings.value.ticker_chart_enabled,
);

const effectiveShowTurnoverDelta = computed<boolean>(() =>
  watchPrefMode.value === 'local' && watchPrefOverrides.value.showTurnoverDelta !== undefined
    ? watchPrefOverrides.value.showTurnoverDelta
    : settings.value.ticker_show_turnover_delta,
);

const effectiveNearbyMaMode = computed<'off' | 'nearby' | 'always'>(() =>
  watchPrefMode.value === 'local' && watchPrefOverrides.value.nearbyMaMode !== undefined
    ? watchPrefOverrides.value.nearbyMaMode
    : settings.value.ticker_nearby_ma_mode,
);

const effectiveShowPositionSignal = computed<boolean>(() =>
  watchPrefMode.value === 'local' && watchPrefOverrides.value.showPositionSignal !== undefined
    ? watchPrefOverrides.value.showPositionSignal
    : settings.value.ticker_signal_mode !== 'off',
);

const resolvedTheme = computed<'dark' | 'light'>(() => {
  if (themeOverride.value === 'dark' || themeOverride.value === 'light') {
    return themeOverride.value;
  }
  const mode = settings.value.theme;
  if (mode === 'dark' || mode === 'light') return mode;
  return systemDark.value ? 'dark' : 'light';
});

const colorScheme = computed<'cn' | 'us'>(() =>
  settings.value.color_scheme === 'us' ? 'us' : 'cn',
);

const themeKey = computed(() => `${resolvedTheme.value}:${colorScheme.value}`);

watch(
  [
    resolvedTheme,
    colorScheme,
    () => settings.value.minute_show_nearby_ma,
    () => settings.value.minute_show_compare_avg5,
    () => settings.value.chart_compare_market_mode,
    () => settings.value.chart_overlay_market,
  ],
  ([theme, scheme, nearbyMa, compareAvg5, marketMode, overlayMarket]) => {
    syncMobileChartSettings({
      theme,
      colorScheme: scheme,
      minuteShowNearbyMa: nearbyMa,
      minuteShowCompareAvg5: compareAvg5,
      chartCompareMarketMode: marketMode,
      chartOverlayMarket: overlayMarket,
    });
    if (typeof document === 'undefined') return;
    document.documentElement.setAttribute('data-theme', theme);
    document.documentElement.setAttribute('data-color-scheme', scheme);
    const meta = document.querySelector('meta[name="theme-color"]');
    if (meta) {
      meta.setAttribute('content', theme === 'light' ? '#ffffff' : '#0f131b');
    }
  },
  { immediate: true },
);

// ── Session & Overview Display ──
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

const pulseMetrics = computed(() =>
  feed.value?.overview ? formatMarketSummaryMetrics(feed.value.overview, { compact: true }) : null,
);

const selectedItem = computed<MobileTickerItem | null>(() => {
  if (!selectedKey.value || !feed.value) return null;
  return feed.value.items.find((i) => i.key === selectedKey.value) ?? null;
});

// ── 指数 & 自选数据派生 ──
const indexItems = computed<MobileTickerItem[]>(() =>
  (feed.value?.items ?? []).filter((i) => i.kind === 'index'),
);

function shortIndexName(name: string): string {
  const exact: Record<string, string> = {
    上证指数: '沪',
    深证成指: '深',
    创业板指: '创',
    科创50: '科',
    中证1000: '千',
    沪深300: '300',
    恒生指数: '恒',
    恒生科技: '科',
    道琼斯: '道',
    纳斯达克: '纳',
    标普500: '标',
  };
  if (exact[name]) return exact[name];
  if (name.length > 3) {
    return name.replace(/(指数|成指|板指)$/, '');
  }
  return name;
}

function formatShortPct(pct: number | null | undefined): string {
  if (pct == null || !Number.isFinite(pct)) return '--';
  const sign = pct > 0 ? '+' : '';
  return `${sign}${pct.toFixed(2)}%`;
}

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

const v14Thermometer = computed(() => feed.value?.v14_thermometer ?? null);
const v14Badge = computed(() => feed.value?.v14_badge ?? null);
const regimePill = computed(() => {
  const f = formatV14Thermometer(v14Thermometer.value);
  return {
    ...f,
    shortLabel: v14Thermometer.value
      ? `${v14Thermometer.value.regime_label} ${v14Thermometer.value.target_equity_pct}%`
      : 'V14',
  };
});

const orderedStockItems = computed<MobileTickerItem[]>(() => [
  ...watchGroups.value.flatMap((g) => resolveGroupStocks(g)),
  ...allStockItems.value,
]);

const positionStocks = computed<MobileTickerItem[]>(() =>
  sortItemsByPosition(
    orderedStockItems.value,
    (code, market) => {
      const it = stockByKey.value.get(`stock:${market}:${code}`);
      return Boolean(it?.position && it.position.cost_price > 0);
    },
  ),
);

const hasPositions = computed(() => positionStocks.value.length > 0);

const portfolioAvgPnl = computed<number | null>(() => {
  if (positionStocks.value.length === 0) return null;
  let weightedCost = 0;
  let weightedPnl = 0;
  let sum = 0;
  let count = 0;
  for (const it of positionStocks.value) {
    const cost = it.position?.cost_price ?? 0;
    const qty = it.position?.quantity ?? 0;
    const pnl = calcPositionPnlPct(it.price, cost);
    if (pnl !== null) {
      sum += pnl;
      count += 1;
      if (it.price != null && cost > 0 && qty > 0) {
        weightedCost += cost * qty;
        weightedPnl += (it.price - cost) * qty;
      }
    }
  }
  if (weightedCost > 0) return (weightedPnl / weightedCost) * 100;
  return count > 0 ? sum / count : null;
});

const urgentAlertItems = computed<MobileTickerItem[]>(() =>
  allStockItems.value.filter((it) => Boolean(it.v14_alerts && it.v14_alerts.length > 0)),
);

const hasUrgentWatchAlert = computed(
  () => Boolean(v14Badge.value?.has_action) || urgentAlertItems.value.length > 0,
);

const topUrgentAlert = computed(() => urgentAlertItems.value[0] ?? null);
const topUrgentPriceText = computed(() => {
  const it = topUrgentAlert.value;
  if (!it || it.price == null) return '';
  return formatPrice(it.price, '', getQuotePrecision(formatIndexCode(it.code), it.price));
});

// 三端统一「盯盘」虚拟组：突发排雷预警 ∪ V14 策略持仓 ∪ 已录持仓
const watchFocusItems = computed<MobileTickerItem[]>(() =>
  selectWatchFocusItems(
    orderedStockItems.value,
    (it) => it.key,
    (it) => ({
      hasAlert: Boolean(it.v14_alerts && it.v14_alerts.length > 0),
      hasV14Tranche: Boolean(it.v14_tranche),
      hasPosition: Boolean(it.position && it.position.cost_price > 0),
    }),
  ),
);

// ── Unified Group Tabs (盯盘 + Entity Groups), Column Sort & Scoped Horizontal Swipe ──
const groupTabsEl = ref<HTMLElement | null>(null);
const {
  canScrollLeft: canScrollTabsLeft,
  canScrollRight: canScrollTabsRight,
  update: updateGroupTabsFade,
  scrollActiveIntoView: scrollActiveGroupTabIntoView,
} = useScrollEdgeFade(groupTabsEl, { activeSelector: '.group-tab.active', pad: 16 });

function loadSavedGroupName(): string {
  try {
    return normalizeSavedMobileGroupName(localStorage.getItem(STORAGE_KEYS.activeGroupName));
  } catch {
    return '';
  }
}

const activeGroupName = ref<string>(loadSavedGroupName() || MOBILE_WATCH_GROUP_KEY);

const isWatchGroup = computed(() => activeGroupName.value === MOBILE_WATCH_GROUP_KEY);

const orderedGroupNames = computed<string[]>(() => [
  MOBILE_WATCH_GROUP_KEY,
  ...watchGroups.value.map((g) => g.name),
]);

function groupLabelByName(name: string): string {
  return name === MOBILE_WATCH_GROUP_KEY ? '盯盘' : name;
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
  activeGroupName.value = name;
  persistActiveGroupName(name);
  void nextTick(scrollActiveGroupTabIntoView);
}

watch(
  () => watchGroups.value.map((g) => g.name).join('\0'),
  () => {
    const next = resolveMobileActiveGroupName({
      groupNames: watchGroups.value.map((g) => g.name),
      current: activeGroupName.value,
      saved: loadSavedGroupName(),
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
  isWatchGroup.value
    ? null
    : watchGroups.value.find((g) => g.name === activeGroupName.value) ?? null,
);

const baseDisplayedStocks = computed<MobileTickerItem[]>(() => {
  if (isWatchGroup.value) return watchFocusItems.value;
  return activeGroup.value ? resolveGroupStocks(activeGroup.value) : [];
});

// ── Unified Column Quick Sort + Compact Sort Sheet ──
function loadSavedSortMode(): TickerSortMode {
  try {
    return parseTickerSortMode(localStorage.getItem(STORAGE_KEYS.tickerSortMode));
  } catch {
    return 'default';
  }
}

const sortMode = ref<TickerSortMode>(loadSavedSortMode());

const sortAvailability = computed(() => ({
  ma: effectiveNearbyMaMode.value !== 'off',
  volume: effectiveShowTurnoverDelta.value,
  position: effectiveShowPositionSignal.value,
}));

const effectiveSortMode = computed<TickerSortMode>(() =>
  effectiveTickerSortMode(sortMode.value, sortAvailability.value),
);

interface MobileSortOption {
  mode: TickerSortMode;
  label: string;
  disabled: boolean;
  hint?: string;
  dividerBefore?: boolean;
}

const sortMenuOptions = computed<MobileSortOption[]>(() => [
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

function applySortMode(mode: TickerSortMode): void {
  sortMode.value = mode;
  clearTouchFreeze();
  try {
    localStorage.setItem(STORAGE_KEYS.tickerSortMode, mode);
  } catch {
    // Ignore storage errors
  }
}

function toggleFieldSort(field: TickerQuickSortField): void {
  if (field === 'volume' && !sortAvailability.value.volume) return;
  applySortMode(cycleTickerFieldSort(effectiveSortMode.value, field));
}

function selectSortOption(opt: MobileSortOption): void {
  if (opt.disabled) return;
  sortSheetOpen.value = false;
  applySortMode(opt.mode);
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

const displayedStocks = computed<MobileTickerItem[]>(() => {
  const mode = effectiveSortMode.value;
  const sorted = sortTickerItems(baseDisplayedStocks.value, mode, (it) => ({
    changePct: it.change_pct,
    price: it.price,
    volumeRatio: mode.startsWith('volume') ? (it.volume_ratio ?? null) : null,
    maPeriod: mode.startsWith('ma_') ? (it.nearby_ma?.period ?? null) : null,
    positionPnlPct:
      mode.startsWith('position') && effectiveShowPositionSignal.value && it.position && it.position.cost_price > 0
        ? calcPositionPnlPct(it.price, it.position.cost_price)
        : null,
  }));
  return touchFrozenKeys.value ? applyFrozenOrder(sorted, touchFrozenKeys.value) : sorted;
});

// ── Scoped Group Swipe on `#mListScroll` ONLY (Pointer Events: Touch + Mouse) ──
const activeGroupIndex = computed(() => orderedGroupNames.value.indexOf(activeGroupName.value));
const prevGroupName = computed(() =>
  activeGroupIndex.value > 0 ? orderedGroupNames.value[activeGroupIndex.value - 1] : null,
);
const nextGroupName = computed(() =>
  activeGroupIndex.value >= 0 && activeGroupIndex.value < orderedGroupNames.value.length - 1
    ? orderedGroupNames.value[activeGroupIndex.value + 1]
    : null,
);

const {
  offsetX: groupSwipeOffsetX,
  dragging: groupSwipeDragging,
  direction: groupSwipeDir,
  ready: groupSwipeReady,
  style: listSwipeStyle,
  onPointerDown: onWatchlistScrollPointerDown,
  onClickCapture: onWatchlistScrollClickCapture,
  reset: resetGroupSwipe,
} = useHorizontalSwipe({
  longPressMs: 380,
  scale: 0.42,
  bounds: () => ({
    hasPrev: Boolean(prevGroupName.value),
    hasNext: Boolean(nextGroupName.value),
  }),
  canStart: () => orderedGroupNames.value.length > 1,
  onLock: clearTouchFreeze,
  onPointerDownExtra: (e) => {
    if (e.pointerType === 'touch') onTickerListTouchStart();
  },
  onPointerEndExtra: (e) => {
    if (e.pointerType === 'touch') onTickerListTouchEnd();
  },
  onCommit: (dir) => {
    if (dir === 'prev' && prevGroupName.value) selectGroup(prevGroupName.value);
    else if (dir === 'next' && nextGroupName.value) selectGroup(nextGroupName.value);
  },
});

const groupSwipeHint = computed<{ label: string; edge: boolean; ready: boolean; side: 'left' | 'right' } | null>(() => {
  if (!groupSwipeDragging.value || !groupSwipeDir.value || Math.abs(groupSwipeOffsetX.value) < 18) {
    return null;
  }
  if (groupSwipeDir.value === 'prev') {
    return prevGroupName.value
      ? { label: groupLabelByName(prevGroupName.value), edge: false, ready: groupSwipeReady.value, side: 'left' }
      : { label: '已是首组', edge: true, ready: false, side: 'left' };
  }
  return nextGroupName.value
    ? { label: groupLabelByName(nextGroupName.value), edge: false, ready: groupSwipeReady.value, side: 'right' }
    : { label: '已是末组', edge: true, ready: false, side: 'right' };
});

// ── Detail Drawer Navigation Context ──
const detailNavItems = computed<MobileTickerItem[]>(() => {
  const activeStocks =
    displayedStocks.value.length > 0 ? displayedStocks.value : allStockItems.value;
  return resolveNavigableItems(
    selectedItem.value,
    indexItems.value,
    activeStocks,
    feed.value?.items ?? [],
  );
});

// ── Search & Add to Watchlist ──
const targetGroupKeySet = computed<Set<string>>(() => {
  const gn = addTargetGroup.value;
  const grp = watchGroups.value.find((g) => g.name === gn);
  return new Set(grp?.keys ?? []);
});

function isInTargetGroup(code: string, market: string): boolean {
  const stockKey = `stock:${market}:${code}`;
  if (targetGroupKeySet.value.has(stockKey)) return true;
  return locallyAddedPairs.value.has(`${addTargetGroup.value}|${stockKey}`);
}

interface SearchAddCandidate {
  code: string;
  market: string;
  name: string;
  price: number | null;
  changePct: number | null;
  syncedKey: string | null;
}

const searchAddCandidates = computed<SearchAddCandidate[]>(() => {
  const kw = searchQuery.value.trim().toLowerCase();
  const byKey = stockByKey.value;
  const enrich = (c: MobileSearchStockResult): SearchAddCandidate => {
    const k = `stock:${c.market}:${c.code}`;
    const local = byKey.get(k);
    return {
      code: c.code,
      market: c.market,
      name: local?.name || c.name,
      price: c.price ?? local?.price ?? null,
      changePct: c.change_pct ?? local?.change_pct ?? null,
      syncedKey: local ? local.key : null,
    };
  };

  if (!kw) {
    return POPULAR_STOCK_CANDIDATES.map(enrich);
  }
  if (remoteSearchResults.value.length > 0) {
    return remoteSearchResults.value.map(enrich);
  }
  // 回退：本地已同步标的与热门池模糊匹配
  const seen = new Set<string>();
  const out: SearchAddCandidate[] = [];
  for (const it of feed.value?.items ?? []) {
    if (it.kind !== 'stock') continue;
    const shortCode = formatCode(it.code).toLowerCase();
    if (
      it.name.toLowerCase().includes(kw) ||
      shortCode.includes(kw) ||
      it.code.toLowerCase().includes(kw)
    ) {
      seen.add(it.code);
      out.push({
        code: it.code,
        market: it.market,
        name: it.name,
        price: it.price,
        changePct: it.change_pct,
        syncedKey: it.key,
      });
    }
  }
  for (const c of POPULAR_STOCK_CANDIDATES) {
    if (seen.has(c.code)) continue;
    if (
      c.name.toLowerCase().includes(kw) ||
      formatCode(c.code).toLowerCase().includes(kw) ||
      c.code.toLowerCase().includes(kw)
    ) {
      out.push(enrich(c));
    }
  }
  return out.slice(0, 20);
});

function showAddedToast(msg: string) {
  if (feedbackTimer) clearTimeout(feedbackTimer);
  addedFeedback.value = msg;
  feedbackTimer = setTimeout(() => {
    addedFeedback.value = '';
    feedbackTimer = null;
  }, 2600);
}

async function handleAddWatchCandidate(cand: SearchAddCandidate) {
  if (addingStockCode.value) return;
  addingStockCode.value = cand.code;
  addError.value = '';
  const targetGroup = addTargetGroup.value || watchGroups.value[0]?.name || '自选';
  try {
    const res = await mobileApi.addWatchStock({
      code: cand.code,
      market: cand.market,
      name: cand.name,
      groupName: targetGroup,
    });
    const next = new Set(locallyAddedPairs.value);
    next.add(`${res.group_name}|stock:${cand.market}:${cand.code}`);
    locallyAddedPairs.value = next;
    showAddedToast(`已加入 ${cand.name} 至「${res.group_name}」`);
    handleManualRefresh();
  } catch (err) {
    addError.value = err instanceof Error ? err.message : '添加自选失败，请稍后重试';
  } finally {
    addingStockCode.value = null;
  }
}

function openSyncedCandidate(cand: SearchAddCandidate) {
  if (!cand.syncedKey) return;
  searchSheetOpen.value = false;
  openDetail(cand.syncedKey, 'minute');
}

// ── Quick Action Sheet & Position Mutators ──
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
  };
}

function openQuickActionSheet(item: MobileTickerItem) {
  actionSheetError.value = '';
  actionSheetKey.value = item.key;
}

const actionSheetMutating = ref(false);
const actionSheetBusy = computed(() => clearingActionPosition.value || actionSheetMutating.value);

const actionSheetGroupSet = computed<Set<string>>(() => {
  const it = actionSheetItem.value;
  if (!it) return new Set();
  const set = new Set<string>();
  for (const g of watchGroups.value) {
    if (g.keys.includes(it.key)) set.add(g.name);
  }
  return set;
});

function closeQuickActionSheet() {
  if (actionSheetBusy.value) return;
  actionSheetKey.value = null;
  actionSheetError.value = '';
}

async function handleToggleActionGroup(groupName: string) {
  const it = actionSheetItem.value;
  if (!it || actionSheetBusy.value) return;
  const currentlyIn = actionSheetGroupSet.value.has(groupName);
  if (currentlyIn && actionSheetGroupSet.value.size <= 1) {
    actionSheetError.value = '至少保留一个所属分组';
    return;
  }
  actionSheetMutating.value = true;
  actionSheetError.value = '';
  try {
    await mobileApi.setWatchStockGroupMember({
      code: it.code,
      market: it.market,
      groupName,
      member: !currentlyIn,
    });
    if (feed.value?.groups) {
      feed.value = {
        ...feed.value,
        groups: feed.value.groups.map((g) => {
          if (g.name !== groupName) return g;
          const nextKeys = currentlyIn
            ? g.keys.filter((k) => k !== it.key)
            : g.keys.includes(it.key)
              ? g.keys
              : [...g.keys, it.key];
          return { ...g, keys: nextKeys };
        }),
      };
    }
    handleManualRefresh();
  } catch (err) {
    actionSheetError.value = err instanceof Error ? err.message : '切换分组失败';
  } finally {
    actionSheetMutating.value = false;
  }
}

async function handleRemoveWatchFromSheet() {
  const it = actionSheetItem.value;
  if (!it || actionSheetBusy.value) return;
  actionSheetMutating.value = true;
  actionSheetError.value = '';
  try {
    await mobileApi.removeWatchStock(it.code, it.market);
    if (feed.value) {
      feed.value = {
        ...feed.value,
        items: feed.value.items.filter((x) => x.key !== it.key),
        groups: feed.value.groups?.map((g) => ({
          ...g,
          keys: g.keys.filter((k) => k !== it.key),
        })),
      };
    }
    if (selectedKey.value === it.key) selectedKey.value = null;
    actionSheetKey.value = null;
    handleManualRefresh();
  } catch (err) {
    actionSheetError.value = err instanceof Error ? err.message : '移出自选失败';
  } finally {
    actionSheetMutating.value = false;
  }
}

function patchFeedPosition(ev: {
  code: string;
  market: string;
  position: StockPosition | null;
}) {
  if (!feed.value) return;
  feed.value = {
    ...feed.value,
    items: feed.value.items.map((it) => {
      if (it.kind !== 'stock' || it.code !== ev.code || it.market !== ev.market) return it;
      return {
        ...it,
        position: ev.position,
      };
    }),
  };
}

function handleQuickPositionSaved(ev: {
  code: string;
  market: string;
  position: StockPosition | null;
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
    await mobileApi.deletePosition(it.code, it.market);
    patchFeedPosition({
      code: it.code,
      market: it.market,
      position: null,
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

function openDetail(key: string, period: PeriodType = 'minute') {
  detailInitialPeriod.value = period;
  selectedKey.value = key;
}

function openStrategyStock(target: { code: string; market: string }) {
  const digits = target.code.replace(/^(sh|sz|bj)/i, '');
  const found = (feed.value?.items ?? []).find(
    (it) =>
      it.kind === 'stock' &&
      (it.code === target.code || it.code.replace(/^(sh|sz|bj)/i, '') === digits),
  );
  if (found) {
    openDetail(found.key, 'daily');
  }
}

// ── Polling ──
let poller: VisibilityPoller | null = null;
let feedAbort: AbortController | null = null;

async function refreshFeed(): Promise<void> {
  if (!authenticated.value) return;
  feedAbort?.abort();
  feedAbort = new AbortController();
  feedLoading.value = true;

  try {
    const data = await mobileApi.fetchFeed(
      watchPrefMode.value === 'local'
        ? {
            signal: feedAbort.signal,
            nearbyMaMode: effectiveNearbyMaMode.value,
            turnoverDelta: effectiveShowTurnoverDelta.value,
          }
        : feedAbort.signal,
    );
    feed.value = data;
    feedError.value = '';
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
    loggedInUsername.value = readStoredUsername() || user;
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
  selectedKey.value = null;
  prefsSheetOpen.value = false;
  sortSheetOpen.value = false;
  searchSheetOpen.value = false;
  quickPositionTarget.value = null;
  actionSheetKey.value = null;
  if (options?.clearFeed) {
    clearSparklineCache();
    feed.value = null;
    feedError.value = '';
    loggedInUsername.value = '';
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
  resetGroupSwipe();
  clearTouchFreeze();
  if (searchDebounceTimer) clearTimeout(searchDebounceTimer);
  if (feedbackTimer) clearTimeout(feedbackTimer);
  searchAbort?.abort();
  mediaQuery?.removeEventListener('change', handleSystemThemeChange);
  unsubscribeAuthLost?.();
});
</script>

<template>
  <div class="mobile-root" @dragstart.prevent>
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

    <!-- ── Authenticated 3-Tab Shell ── -->
    <template v-else>
      <!-- Fixed Top Header (44px) -->
      <header class="top-header">
        <div class="header-left">
          <span class="app-title">Quant</span>
          <span class="session-pill" :class="{ 'is-live': sessionInfo.live }">
            <span class="session-dot" aria-hidden="true" />
            {{ sessionInfo.label }}
          </span>
          <button
            v-if="v14Thermometer"
            type="button"
            class="regime-pill qd-regime-tone"
            :class="regimePill.tone"
            :title="regimePill.guidance"
            @click="activeTab = 'strategy'"
          >
            {{ regimePill.shortLabel }}
          </button>
        </div>

        <div class="header-actions">
          <button
            type="button"
            class="icon-btn"
            title="快速搜索"
            aria-label="快速搜索"
            @click="searchSheetOpen = true"
          >
            <Search :size="20" />
          </button>

          <button
            type="button"
            class="icon-btn"
            title="盯盘显示偏好"
            aria-label="盯盘显示偏好"
            @click="prefsSheetOpen = true"
          >
            <SlidersHorizontal :size="20" />
          </button>
        </div>
      </header>

      <div v-if="feedError" class="stale-banner" role="status">
        <span>{{ feedError }}</span>
        <button type="button" class="stale-retry" @click="handleManualRefresh">重试</button>
      </div>

      <!-- ── TAB 1: 盯盘 (Fixed Top Controls + Independent #mFeedScroll) ── -->
      <section v-show="activeTab === 'watch'" class="tab-panel" aria-label="盯盘">
        <div class="fixed-top-area">
          <!-- 1. 1-Row Horizontal Index Chips -->
          <div v-if="indexItems.length > 0" class="index-chips-bar qd-scroll-x" aria-label="主要指数">
            <button
              v-for="idx in indexItems"
              :key="idx.key"
              type="button"
              class="index-chip tabular-nums"
              @click="openDetail(idx.key, 'minute')"
            >
              <span class="index-chip-name">{{ shortIndexName(idx.name) }}</span>
              <span class="index-chip-pct" :class="pctToneClass(idx.change_pct)">
                {{ formatShortPct(idx.change_pct) }}
              </span>
            </button>
          </div>

          <!-- 2. 1-Line Market Pulse Strip -->
          <button
            v-if="settings.ticker_show_overview && pulseMetrics"
            type="button"
            class="market-pulse-strip tabular-nums"
            @click="activeTab = 'market'"
          >
            <span class="pulse-turnover">
              两市 <strong>{{ pulseMetrics.turnoverText }}</strong>
              <span
                v-if="pulseMetrics.deltaText"
                class="pulse-delta"
                :class="pulseMetrics.deltaClass"
              >
                {{ pulseMetrics.deltaText }}
              </span>
            </span>
            <span v-if="pulseMetrics.breadthAvailable" class="pulse-breadth">
              <span class="up">{{ pulseMetrics.up }}</span>
              <span
                v-if="pulseMetrics.up + pulseMetrics.down > 0"
                class="pulse-mini-breadth qd-breadth-bar"
                aria-hidden="true"
              >
                <span class="bar-up" :style="{ flex: Math.max(0, pulseMetrics.up) }" />
                <span class="bar-down" :style="{ flex: Math.max(0, pulseMetrics.down) }" />
              </span>
              <span v-else class="pulse-sep">/</span>
              <span class="down">{{ pulseMetrics.down }}</span>
              <span class="pulse-chevron" aria-hidden="true">›</span>
            </span>
            <span v-else class="pulse-more">市场 ›</span>
          </button>

          <!-- 3. Conditional V14 Urgent Risk Alert or Today's Action Banner -->
          <button
            v-if="topUrgentAlert && topUrgentAlert.v14_alerts?.length"
            type="button"
            class="urgent-alert-banner is-risk"
            @click="openDetail(topUrgentAlert.key, 'minute')"
          >
            <span class="urgent-tag">突雷</span>
            <span class="urgent-name">{{ topUrgentAlert.name }}</span>
            <span class="urgent-badge tabular-nums">{{ topUrgentAlert.v14_alerts.join(' · ') }}</span>
            <span class="urgent-right tabular-nums">
              <span v-if="topUrgentPriceText" class="urgent-price">{{ topUrgentPriceText }}</span>
              <ChevronRight :size="16" class="urgent-arrow" aria-hidden="true" />
            </span>
          </button>
          <button
            v-else-if="v14Badge?.has_action"
            type="button"
            class="urgent-alert-banner is-v14"
            @click="activeTab = 'strategy'"
          >
            <span class="urgent-tag">策略</span>
            <span class="urgent-badge">{{ v14Badge.headline }}</span>
            <span class="urgent-right tabular-nums">
              <span class="urgent-price">{{ v14Badge.order_count }}笔</span>
              <ChevronRight :size="16" class="urgent-arrow" aria-hidden="true" />
            </span>
          </button>

          <!-- 4. Unified Group Tabs Row (盯盘 + Entity Groups) + Portfolio PnL + Sort Trigger -->
          <div class="watch-group-row">
            <div
              ref="groupTabsEl"
              class="group-tabs-bar qd-scroll-x"
              :class="{ 'fade-left': canScrollTabsLeft, 'fade-right': canScrollTabsRight }"
              role="tablist"
              aria-label="盯盘与自选分组"
              @scroll.passive="updateGroupTabsFade"
            >
              <button
                type="button"
                role="tab"
                class="group-tab"
                :class="{ active: isWatchGroup }"
                :aria-selected="isWatchGroup"
                @click="selectGroup(MOBILE_WATCH_GROUP_KEY)"
              >
                <span v-if="!isWatchGroup && hasUrgentWatchAlert" class="urgent-dot" aria-hidden="true" />
                <span>盯盘</span>
                <span class="pill-cnt tabular-nums">{{ watchFocusItems.length }}</span>
              </button>

              <button
                v-for="g in watchGroups"
                :key="g.name"
                type="button"
                role="tab"
                class="group-tab"
                :class="{ active: activeGroupName === g.name }"
                :aria-selected="activeGroupName === g.name"
                @click="selectGroup(g.name)"
              >
                <span>{{ g.name }}</span>
                <span class="pill-cnt tabular-nums">{{ resolveGroupStocks(g).length }}</span>
              </button>
            </div>

            <div class="watch-group-right">
              <span
                v-if="isWatchGroup && hasPositions && portfolioAvgPnl !== null && effectiveShowPositionSignal"
                class="portfolio-pnl tabular-nums"
                :class="pctToneClass(portfolioAvgPnl)"
                title="持仓加权/等权浮盈亏"
              >
                持 {{ formatSignedPct(portfolioAvgPnl, 1) }}
              </span>
              <button
                type="button"
                class="sort-trigger-btn"
                :class="{ active: effectiveSortMode !== 'default' }"
                aria-label="切换排序方式"
                @click="sortSheetOpen = true"
              >
                <ArrowUpDown :size="15" aria-hidden="true" />
                <span v-if="effectiveSortMode !== 'default'" class="sort-trigger-text">
                  {{ TICKER_SORT_LABELS[effectiveSortMode].compact }}
                </span>
              </button>
            </div>
          </div>

          <!-- 5. Unified Clickable Column Header Strip (Targets / Sparkline / Price · Change%) -->
          <div
            v-if="displayedStocks.length > 0"
            class="col-head-strip tabular-nums"
            :class="{ 'no-spark': !effectiveShowSparkline }"
          >
            <span class="col-head-left">
              <span>标的</span>
              <template v-if="effectiveShowTurnoverDelta">
                <span class="col-sep">/</span>
                <button
                  type="button"
                  class="col-sort-btn"
                  :class="{
                    active: effectiveSortMode === 'volume_desc' || effectiveSortMode === 'volume_asc',
                  }"
                  aria-label="按增缩量排序"
                  @click="toggleFieldSort('volume')"
                >
                  增缩量<span class="col-sort-arrow">{{
                    effectiveSortMode === 'volume_desc'
                      ? '↓'
                      : effectiveSortMode === 'volume_asc'
                        ? '↑'
                        : '↕'
                  }}</span>
                </button>
              </template>
            </span>
            <span v-if="effectiveShowSparkline" class="col-head-spark">分时</span>
            <span class="col-head-right">
              <button
                type="button"
                class="col-sort-btn"
                :class="{
                  active: effectiveSortMode === 'price_desc' || effectiveSortMode === 'price_asc',
                }"
                aria-label="按现价排序"
                @click="toggleFieldSort('price')"
              >
                现价<span class="col-sort-arrow">{{
                  effectiveSortMode === 'price_desc'
                    ? '↓'
                    : effectiveSortMode === 'price_asc'
                      ? '↑'
                      : '↕'
                }}</span>
              </button>
              <span class="col-sep">/</span>
              <button
                type="button"
                class="col-sort-btn"
                :class="{
                  active: effectiveSortMode === 'change_desc' || effectiveSortMode === 'change_asc',
                }"
                aria-label="按涨跌幅排序"
                @click="toggleFieldSort('change')"
              >
                涨跌幅<span class="col-sort-arrow">{{
                  effectiveSortMode === 'change_desc'
                    ? '↓'
                    : effectiveSortMode === 'change_asc'
                      ? '↑'
                      : '↕'
                }}</span>
              </button>
            </span>
          </div>
        </div>

        <!-- Scoped Horizontal Group-Swipe Stage + Independent Vertical Scroll (#mFeedScroll) -->
        <div class="list-swipe-stage">
          <div
            id="mFeedScroll"
            class="list-scroll"
            :style="listSwipeStyle"
            @pointerdown="onWatchlistScrollPointerDown"
            @click.capture="onWatchlistScrollClickCapture"
            @dragstart.prevent
          >
            <div v-if="!feed && feedLoading" class="empty-state">正在加载行情...</div>
            <div
              v-else-if="feed && indexItems.length === 0 && watchGroups.length === 0"
              class="empty-state"
            >
              暂无行情标的，请在桌面端添加自选并开启同步
            </div>
            <template v-else-if="feed">
              <div v-if="displayedStocks.length > 0" class="ticker-list">
                <MobileTickerRow
                  v-for="item in displayedStocks"
                  :key="item.key"
                  :item="item"
                  :session="feed.session"
                  :show-sparkline="effectiveShowSparkline"
                  :sparkline-style="settings.ticker_chart_style"
                  :show-turnover-delta="effectiveShowTurnoverDelta"
                  :nearby-ma-mode="effectiveNearbyMaMode"
                  :nearby-ma-threshold="settings.ticker_nearby_ma_threshold"
                  :signal-mode="settings.ticker_signal_mode"
                  :show-position-signal="effectiveShowPositionSignal"
                  :theme-key="themeKey"
                  @select="openDetail($event.key)"
                  @edit-position="openQuickPosition($event)"
                  @quick-action="openQuickActionSheet($event)"
                />
              </div>
              <div v-else-if="isWatchGroup" class="empty-state empty-group">
                <p>今日暂无持仓或 V14 策略标的</p>
                <button
                  v-if="watchGroups.length > 0"
                  type="button"
                  class="empty-jump-btn"
                  @click="selectGroup(watchGroups[0].name)"
                >
                  去「{{ watchGroups[0].name }}」查看全部
                </button>
              </div>
              <div v-else-if="activeGroup" class="empty-state empty-group">
                「{{ activeGroup.name }}」分组下暂无自选
              </div>
            </template>
          </div>

          <div
            v-if="groupSwipeHint"
            class="qd-swipe-pill"
            :class="[
              `side-${groupSwipeHint.side}`,
              { 'is-ready': groupSwipeHint.ready, 'is-edge': groupSwipeHint.edge },
            ]"
            aria-live="polite"
          >
            <ChevronLeft
              v-if="groupSwipeHint.side === 'left' && !groupSwipeHint.edge"
              :size="13"
              aria-hidden="true"
            />
            <span>{{ groupSwipeHint.label }}</span>
            <ChevronRight
              v-if="groupSwipeHint.side === 'right' && !groupSwipeHint.edge"
              :size="13"
              aria-hidden="true"
            />
          </div>
        </div>
      </section>

      <!-- ── TAB 2: 市场 (Lazy-Loaded First-Class Market Tab) ── -->
      <section v-show="activeTab === 'market'" class="tab-panel" aria-label="市场">
        <MobileMarketTab
          v-if="marketMounted"
          :active="activeTab === 'market'"
          :initial-summary="feed?.overview ?? null"
          :top-n="settings.sector_top_n ?? 5"
        />
      </section>

      <!-- ── TAB 3: 策略 (Lazy-Loaded V14 Dual-Core Mobile Strategy Tab) ── -->
      <section v-show="activeTab === 'strategy'" class="tab-panel" aria-label="V14 策略">
        <MobileStrategyTab
          v-if="strategyMounted"
          :active="activeTab === 'strategy'"
          @mutated="handleManualRefresh"
          @open-stock="openStrategyStock"
        />
      </section>

      <!-- ── Fixed 3-Tab Bottom Navigation Bar (aligned with desktop: 盯盘 / 市场 / 策略) ── -->
      <nav class="bottom-nav" aria-label="主导航">
        <button
          v-for="tab in NAV_TABS"
          :key="tab.id"
          type="button"
          class="bottom-nav-item"
          :class="{ active: activeTab === tab.id }"
          :aria-current="activeTab === tab.id ? 'page' : undefined"
          @click="activeTab = tab.id"
        >
          <span class="nav-icon-wrap">
            <component :is="tab.icon" :size="22" aria-hidden="true" />
            <span
              v-if="tab.id === 'strategy' && v14Badge?.has_action"
              class="nav-action-dot"
              aria-hidden="true"
            />
          </span>
          <span class="nav-label">{{ tab.label }}</span>
        </button>
      </nav>

      <!-- ── Lazy-Loaded Detail Drawer ── -->
      <MobileDetailDrawer
        v-if="detailMounted"
        :item="selectedItem"
        :items="detailNavItems"
        :initial-period="detailInitialPeriod"
        @select="selectedKey = $event"
        @position-updated="handleManualRefresh"
        @close="selectedKey = null"
      />

      <!-- ── Position Edit Sheet ── -->
      <MobilePositionSheet
        :open="Boolean(quickPositionTarget)"
        :target="quickPositionTarget"
        @close="quickPositionTarget = null"
        @saved="handleQuickPositionSaved"
      />

      <!-- ── Sort Picker Bottom Sheet ── -->
      <MobileSheet
        :open="sortSheetOpen"
        label="列表排序方式"
        :z-index="360"
        @close="sortSheetOpen = false"
      >
        <template #header>
          <div class="sheet-head-row">
            <h3 class="sheet-title">列表排序方式</h3>
            <button type="button" class="sheet-close-text" @click="sortSheetOpen = false">
              关闭
            </button>
          </div>
        </template>

        <div class="sort-sheet-list" role="radiogroup" aria-label="排序方式">
          <template v-for="opt in sortMenuOptions" :key="opt.mode">
            <div v-if="opt.dividerBefore" class="sort-sheet-sep" />
            <button
              type="button"
              role="radio"
              class="sort-sheet-item"
              :class="{ active: effectiveSortMode === opt.mode, disabled: opt.disabled }"
              :aria-checked="effectiveSortMode === opt.mode"
              :disabled="opt.disabled"
              @click="selectSortOption(opt)"
            >
              <span>{{ opt.label }}</span>
              <span v-if="opt.hint" class="sort-sheet-hint">{{ opt.hint }}</span>
              <Check v-else-if="effectiveSortMode === opt.mode" :size="15" class="sort-sheet-check" aria-hidden="true" />
            </button>
          </template>
        </div>
      </MobileSheet>

      <!-- ── Unified Watch Display Preferences Sheet ── -->
      <MobileSheet
        :open="prefsSheetOpen"
        label="盯盘显示偏好"
        :z-index="360"
        @close="prefsSheetOpen = false"
      >
        <template #header>
          <div class="sheet-head-row">
            <h3 class="sheet-title">盯盘显示偏好</h3>
            <button type="button" class="sheet-close-text" @click="prefsSheetOpen = false">
              关闭
            </button>
          </div>
        </template>

        <div class="prefs-body">
          <!-- Inline Sync / Local Mode Switch -->
          <div class="pref-source-row">
            <span class="pref-source-label">列表显示配置来源</span>
            <div class="qd-seg" role="radiogroup" aria-label="偏好来源">
              <button
                type="button"
                role="radio"
                class="qd-seg-btn pref-seg-btn"
                :class="{ active: watchPrefMode === 'sync' }"
                :aria-checked="watchPrefMode === 'sync'"
                @click="setWatchPrefMode('sync')"
              >
                跟随三端统一
              </button>
              <button
                type="button"
                role="radio"
                class="qd-seg-btn pref-seg-btn"
                :class="{ active: watchPrefMode === 'local' }"
                :aria-checked="watchPrefMode === 'local'"
                @click="setWatchPrefMode('local')"
              >
                本机独立覆写
              </button>
            </div>
          </div>

          <!-- 4 Unified Watch Toggles + Inline Theme Switch -->
          <div class="pref-list">
            <div v-for="row in watchPrefToggleRows" :key="row.key" class="pref-row">
              <div class="pref-info">
                <span class="pref-label">{{ row.label }}</span>
                <span class="pref-desc">{{ row.desc }}</span>
              </div>
              <button
                type="button"
                role="switch"
                class="m-switch"
                :class="{ on: row.on }"
                :aria-checked="row.on"
                @click="row.toggle()"
              >
                <span class="m-switch-thumb" />
              </button>
            </div>

            <div class="pref-row">
              <div class="pref-info">
                <span class="pref-label">最近均线距离</span>
                <span class="pref-desc">轻量标注距最近日线均线的支撑/压力距</span>
              </div>
              <div class="qd-seg" role="radiogroup" aria-label="最近均线距离">
                <button
                  v-for="opt in NEARBY_MA_MODE_OPTIONS"
                  :key="opt.value"
                  type="button"
                  role="radio"
                  class="qd-seg-btn pref-seg-btn"
                  :class="{ active: effectiveNearbyMaMode === opt.value }"
                  :aria-checked="effectiveNearbyMaMode === opt.value"
                  @click="updateWatchPref({ nearbyMaMode: opt.value })"
                >
                  {{ opt.label }}
                </button>
              </div>
            </div>

            <div class="pref-row">
              <div class="pref-info">
                <span class="pref-label">界面主题</span>
                <span class="pref-desc">暗色 / 亮色快速切换</span>
              </div>
              <div class="qd-seg" role="radiogroup" aria-label="界面主题">
                <button
                  type="button"
                  role="radio"
                  class="qd-seg-btn pref-seg-btn"
                  :class="{ active: resolvedTheme === 'dark' }"
                  :aria-checked="resolvedTheme === 'dark'"
                  @click="setThemeOverride('dark')"
                >
                  暗色
                </button>
                <button
                  type="button"
                  role="radio"
                  class="qd-seg-btn pref-seg-btn"
                  :class="{ active: resolvedTheme === 'light' }"
                  :aria-checked="resolvedTheme === 'light'"
                  @click="setThemeOverride('light')"
                >
                  亮色
                </button>
              </div>
            </div>
          </div>

          <!-- Compact Account Footer -->
          <footer v-if="loggedInUsername" class="prefs-account-footer">
            <span class="account-meta-inline">账号 {{ loggedInUsername }}</span>
            <button type="button" class="logout-btn" @click="handleLogout">
              <LogOut :size="13" aria-hidden="true" />
              <span>退出登录</span>
            </button>
          </footer>
        </div>
      </MobileSheet>

      <!-- ── Search & Add to Watchlist Bottom Sheet ── -->
      <MobileSheet
        :open="searchSheetOpen"
        label="搜索并添加自选"
        :z-index="360"
        height="82%"
        max-height="82%"
        overflow-hidden
        @close="searchSheetOpen = false"
      >
        <template #header>
          <div class="add-sheet-top">
            <div class="sheet-head-row">
              <h3 class="sheet-title">搜索并添加自选</h3>
              <button type="button" class="sheet-close-text" @click="searchSheetOpen = false">
                完成
              </button>
            </div>
            <div class="search-input-wrap">
              <input
                ref="searchInputRef"
                v-model="searchQuery"
                type="search"
                class="search-input"
                placeholder="输入 6 位代码或股票简称（如 寒武纪 / 688256）"
                aria-label="搜索股票代码或名称"
              />
              <button
                v-if="searchQuery"
                type="button"
                class="search-clear-btn"
                aria-label="清空"
                @click="searchQuery = ''"
              >
                <X :size="14" />
              </button>
            </div>
            <div v-if="watchGroups.length > 0" class="add-group-row">
              <span class="add-group-label">添加到分组:</span>
              <div class="add-group-pills qd-scroll-x">
                <button
                  v-for="g in watchGroups"
                  :key="g.name"
                  type="button"
                  class="add-group-pill"
                  :class="{ active: addTargetGroup === g.name }"
                  @click="addTargetGroup = g.name"
                >
                  {{ g.name }}
                </button>
              </div>
            </div>
            <div v-if="addedFeedback" class="add-feedback-bar" role="status">
              {{ addedFeedback }}
            </div>
            <div v-else-if="addError" class="add-error-bar" role="alert">
              {{ addError }}
            </div>
          </div>
        </template>

        <div class="search-results-scroll">
          <div v-if="searchLoading && searchAddCandidates.length === 0" class="empty-state empty-group">
            正在搜索标的...
          </div>
          <div v-else-if="searchAddCandidates.length === 0" class="empty-state empty-group">
            未找到匹配的标的
          </div>
          <div
            v-for="cand in searchAddCandidates"
            :key="`${cand.market}:${cand.code}`"
            class="add-result-card tabular-nums"
          >
            <button
              type="button"
              class="add-card-info"
              :class="{ clickable: Boolean(cand.syncedKey) }"
              @click="openSyncedCandidate(cand)"
            >
              <MarketTag :code="cand.code" :category="cnCategory(cand.code)" />
              <span class="sr-name">{{ cand.name }}</span>
              <span class="sr-code">{{ formatCode(cand.code) }}</span>
            </button>
            <div class="add-card-right">
              <span
                v-if="cand.changePct != null && Number.isFinite(cand.changePct)"
                class="add-card-pct"
                :class="pctToneClass(cand.changePct)"
              >
                {{ formatShortPct(cand.changePct) }}
              </span>
              <button
                v-if="isInTargetGroup(cand.code, cand.market)"
                type="button"
                class="add-stock-btn is-added"
                disabled
              >
                已在组内
              </button>
              <button
                v-else
                type="button"
                class="add-stock-btn"
                :disabled="addingStockCode === cand.code"
                @click="handleAddWatchCandidate(cand)"
              >
                {{ addingStockCode === cand.code ? '加入中' : '+ 加入' }}
              </button>
            </div>
          </div>
        </div>
      </MobileSheet>

      <!-- ── Long-Press / Right-Click Quick Action Sheet ── -->
      <MobileSheet
        :open="Boolean(actionSheetItem && actionSheetMeta)"
        :label="actionSheetItem ? `${actionSheetItem.name} 快捷操作` : '快捷操作'"
        :z-index="360"
        :closable="!actionSheetBusy"
        @close="closeQuickActionSheet"
      >
        <template v-if="actionSheetItem && actionSheetMeta">
          <div class="quick-sheet-head tabular-nums">
            <div class="qs-title-row">
              <span class="qs-name">{{ actionSheetItem.name }}</span>
              <span class="qs-code">{{ actionSheetMeta.codeText }}</span>
              <button
                type="button"
                class="qs-close-btn"
                aria-label="关闭快捷操作"
                :disabled="actionSheetBusy"
                @click="closeQuickActionSheet"
              >
                <X :size="15" aria-hidden="true" />
              </button>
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
              :disabled="actionSheetBusy"
              @click="openQuickPosition(actionSheetItem)"
            >
              <Wallet :size="16" aria-hidden="true" />
              <span>{{ actionSheetItem.position ? '编辑持仓成本与止损' : '记录持仓成本与止损' }}</span>
            </button>

            <button
              v-if="actionSheetItem.position"
              type="button"
              class="qs-btn is-cost"
              :disabled="actionSheetBusy"
              @click="handleClearPositionFromSheet"
            >
              <Trash2 :size="16" aria-hidden="true" />
              <span>{{ clearingActionPosition ? '清除中...' : '快速清空持仓' }}</span>
            </button>

            <div v-if="watchGroups.length > 0" class="qs-groups-block">
              <span class="qs-groups-label">快速加入 / 切换分组</span>
              <div class="qs-groups-pills">
                <button
                  v-for="g in watchGroups"
                  :key="g.name"
                  type="button"
                  class="qs-group-pill"
                  :class="{ active: actionSheetGroupSet.has(g.name) }"
                  :disabled="actionSheetBusy"
                  @click="handleToggleActionGroup(g.name)"
                >
                  {{ actionSheetGroupSet.has(g.name) ? '✓ ' : '' }}{{ g.name }}
                </button>
              </div>
            </div>

            <div class="qs-chart-row">
              <button type="button" class="qs-btn qs-btn-half" :disabled="actionSheetBusy" @click="openDetailFromSheet('minute')">
                <Activity :size="15" aria-hidden="true" />
                <span>分时图</span>
              </button>
              <button type="button" class="qs-btn qs-btn-half" :disabled="actionSheetBusy" @click="openDetailFromSheet('daily')">
                <BarChart3 :size="15" aria-hidden="true" />
                <span>日 K 线</span>
              </button>
            </div>

            <button
              type="button"
              class="qs-btn is-danger"
              :disabled="actionSheetBusy"
              @click="handleRemoveWatchFromSheet"
            >
              <Trash2 :size="16" aria-hidden="true" />
              <span>{{ actionSheetMutating ? '移出中...' : '移出自选' }}</span>
            </button>
          </div>
        </template>
      </MobileSheet>
    </template>
  </div>
</template>

<style scoped>
.mobile-root {
  flex: 1;
  width: 100%;
  height: 100%;
  min-height: 0;
  overflow: hidden;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-0);
  color: var(--color-text-primary);
}

/* ── Auth Screen ── */
.auth-screen {
  min-height: 0;
  overflow-y: auto;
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
  font-size: 20px;
  font-weight: 700;
}

.auth-subtitle {
  margin: 3px 0 0;
  font-size: 13.5px;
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
  height: 36px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 14.5px;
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

.error-banner,
.add-error-bar,
.qs-error {
  padding: 8px 11px;
  border-radius: var(--radius-md);
  background: var(--color-error-bg);
  border: 1px solid var(--color-error-border);
  color: var(--color-error);
  font-size: 13px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.field-label {
  font-size: 13.5px;
  color: var(--color-text-secondary);
  font-weight: 500;
}

.field-input {
  height: 44px;
  padding: 0 12px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-size: 15px;
  outline: none;
}

.field-input:focus {
  border-color: var(--color-accent);
}

.field-input.mono {
  font-family: var(--font-mono);
  font-size: 13.5px;
}

.server-toggle-row {
  display: flex;
  justify-content: flex-end;
}

.server-toggle-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 3px 4px;
  border: none;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 13px;
  cursor: pointer;
}

.submit-btn {
  height: 46px;
  margin-top: 4px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-accent);
  color: #ffffff;
  font-size: 15.5px;
  font-weight: 600;
  cursor: pointer;
}

.submit-btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

/* ── Fixed Top Header (48px + tightened safe-area) ── */
.top-header {
  flex-shrink: 0;
  z-index: var(--z-sticky);
  min-height: calc(48px + var(--m-safe-top, 0px));
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: var(--m-safe-top, 6px) 12px 7px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
}

.header-left {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}

.app-title {
  font-size: 19px;
  font-weight: 700;
  letter-spacing: -0.01em;
  white-space: nowrap;
}

.session-pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  font-weight: 600;
  padding: 3px 8px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  white-space: nowrap;
}

.session-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--color-text-tertiary);
}

.session-pill.is-live {
  background: rgba(29, 201, 138, 0.14);
  color: #1dc98a;
}

.session-pill.is-live .session-dot {
  background: #1dc98a;
}

.regime-pill {
  flex: none;
  border: none;
  font-size: 12px;
  font-weight: 600;
  border-radius: var(--radius-full);
  padding: 3px 9px;
  white-space: nowrap;
  cursor: pointer;
}

.header-actions {
  display: flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
}

.icon-btn {
  width: 38px;
  height: 38px;
  border-radius: 9px;
  border: none;
  background: transparent;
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
  color: var(--color-accent);
}

.icon-btn:disabled {
  opacity: 0.55;
}

/* ── Stale / Error Banner ── */
.stale-banner {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 12px;
  background: var(--color-warning-bg);
  border-bottom: 1px solid var(--color-warning-border);
  color: var(--color-warning);
  font-size: 13px;
}

.stale-retry {
  border: 1px solid var(--color-warning-border);
  background: transparent;
  color: inherit;
  border-radius: var(--radius-sm);
  padding: 3px 10px;
  font-size: 12px;
  cursor: pointer;
}

/* ── Main Tab Panels (Fixed Top + List-Only Scroll) ── */
.tab-panel {
  flex: 1;
  min-height: 0;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.fixed-top-area {
  flex-shrink: 0;
  background: var(--color-surface-1);
  display: flex;
  flex-direction: column;
}

.list-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior-y: contain;
  -webkit-overflow-scrolling: touch;
  background: var(--color-surface-0);
  display: flex;
  flex-direction: column;
}

.ticker-list {
  display: flex;
  flex-direction: column;
}

/* ── Tab 1: Index Chips ── */
.index-chips-bar {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 12px 6px;
}

.index-chip {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 32px;
  padding: 0 9px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 13px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.index-chip:active {
  background: var(--color-surface-2);
}

.index-chip-name {
  color: var(--color-text-secondary);
}

.index-chip-pct {
  font-family: var(--font-mono);
  font-weight: 700;
}

/* ── Tab 1: 1-Line Market Pulse Strip ── */
.market-pulse-strip {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 7px 12px 8px;
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 13px;
  text-align: left;
  cursor: pointer;
}

.market-pulse-strip:active {
  background: var(--color-surface-2);
}

.pulse-turnover {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  white-space: nowrap;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.pulse-turnover strong {
  color: var(--color-text-primary);
  font-family: var(--font-mono);
  font-weight: 700;
}

.pulse-delta {
  font-family: var(--font-mono);
  font-weight: 600;
}

.pulse-breadth {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-family: var(--font-mono);
  font-weight: 600;
  white-space: nowrap;
  flex-shrink: 0;
}

.pulse-mini-breadth {
  width: 48px;
  height: 5px;
  gap: 1px;
  margin: 0 3px;
  flex-shrink: 0;
}

.pulse-chevron {
  margin-left: 3px;
  color: var(--color-text-tertiary);
  font-weight: 600;
}

.pulse-sep {
  color: var(--color-text-tertiary);
}

.pulse-more {
  color: var(--color-accent);
  font-weight: 600;
  white-space: nowrap;
  flex-shrink: 0;
}

/* ── Tab 1: Conditional Urgent Alert / V14 Action Banner ── */
.urgent-alert-banner {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 9px 12px;
  border: none;
  border-bottom: 1px solid var(--color-error-border);
  background: var(--color-error-bg);
  color: var(--color-error);
  font-size: 13px;
  text-align: left;
  cursor: pointer;
}

.urgent-alert-banner.is-v14 {
  border-bottom-color: color-mix(in srgb, var(--color-accent) 22%, transparent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
}

.urgent-tag {
  flex-shrink: 0;
  padding: 2px 6px;
  border-radius: 5px;
  background: currentColor;
  font-size: 11px;
  font-weight: 700;
  line-height: 1.35;
}
.urgent-alert-banner.is-risk .urgent-tag {
  background: var(--color-error);
  color: #fff;
}
.urgent-alert-banner.is-v14 .urgent-tag {
  background: var(--color-accent);
  color: #fff;
}

.urgent-name {
  font-weight: 700;
  color: var(--color-text-primary);
  white-space: nowrap;
  flex-shrink: 0;
}

.urgent-badge {
  flex: 1;
  min-width: 0;
  font-size: 13px;
  font-weight: 500;
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.urgent-right {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-shrink: 0;
  font-family: var(--font-mono);
}

.urgent-price {
  font-weight: 700;
  color: currentColor;
}

.urgent-arrow {
  flex-shrink: 0;
  color: currentColor;
  opacity: 0.85;
}

/* ── Unified Group Tabs Row ── */
.watch-group-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 7px 12px;
  background: var(--color-surface-0);
  border-bottom: 1px solid var(--color-border-0);
}

.group-tabs-bar {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 0;
  --qd-fade: 16px;
}

.group-tab,
.add-group-pill {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 33px;
  padding: 0 11px;
  border: none;
  border-radius: 8px;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 14.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.group-tab.active,
.add-group-pill.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.urgent-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-up);
  flex-shrink: 0;
}

.pill-cnt {
  font-size: 12px;
  opacity: 0.78;
}

.watch-group-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.portfolio-pnl {
  font-family: var(--font-mono);
  font-size: 12.5px;
  font-weight: 700;
  white-space: nowrap;
}

.sort-trigger-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  min-width: 30px;
  height: 30px;
  padding: 0 8px;
  border-radius: 8px;
  border: 1px solid transparent;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
}

.sort-trigger-btn:active {
  background: var(--color-surface-2);
}

.sort-trigger-btn.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}

.sort-trigger-text {
  font-size: 12px;
  line-height: 1;
}

/* ── Unified Clickable Column Header Strip (Pixel-Aligned Grid with MobileTickerRow) ── */
.col-head-strip {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 62px 152px;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 12px;
  background: var(--color-surface-2);
  border-bottom: 1px solid var(--color-border-0);
  font-size: 12px;
  color: var(--color-text-tertiary);
  user-select: none;
  flex-shrink: 0;
}

.col-head-strip.no-spark {
  grid-template-columns: minmax(0, 1fr) 152px;
}

.col-head-left {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  white-space: nowrap;
}

.col-head-spark {
  text-align: center;
}

.col-head-right {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  gap: 4px;
  white-space: nowrap;
}

.col-sep {
  opacity: 0.45;
  font-size: 11px;
}

.col-sort-btn {
  border: none;
  background: transparent;
  padding: 3px 5px;
  margin: -3px -5px;
  border-radius: 5px;
  font-family: inherit;
  font-size: inherit;
  line-height: 1.3;
  color: inherit;
  display: inline-flex;
  align-items: center;
  gap: 2px;
  cursor: pointer;
}

.col-sort-arrow {
  font-size: 10.5px;
  opacity: 0.65;
}

.col-sort-btn.active {
  color: var(--color-accent);
  background: var(--color-accent-dim);
  font-weight: 600;
}

.col-sort-btn.active .col-sort-arrow {
  opacity: 1;
}

.list-swipe-stage {
  position: relative;
  flex: 1;
  min-height: 0;
  overflow: hidden;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-0);
}

.list-swipe-stage > .list-scroll {
  will-change: transform;
  touch-action: pan-y;
}

/* ── Sort Picker Bottom Sheet ── */
.sort-sheet-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
  overflow-y: auto;
}

.sort-sheet-sep {
  height: 1px;
  background: var(--color-border-0);
  margin: 4px 4px;
}

.sort-sheet-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  width: 100%;
  height: 46px;
  padding: 0 12px;
  border: none;
  border-radius: 8px;
  background: transparent;
  color: var(--color-text-primary);
  font-size: 15px;
  font-weight: 500;
  text-align: left;
  cursor: pointer;
}

.sort-sheet-item:active:not(:disabled) {
  background: var(--color-surface-2);
}

.sort-sheet-item.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.sort-sheet-item.disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.sort-sheet-hint {
  font-size: 12.5px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
}

.sort-sheet-check {
  flex-shrink: 0;
  color: var(--color-accent);
}

/* ── Empty State & Footer ── */
.empty-state {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 12px;
  text-align: center;
  padding: 40px 24px;
  color: var(--color-text-secondary);
  font-size: 14.5px;
}

.empty-state p {
  margin: 0;
}

.empty-group {
  padding: 36px 24px;
  font-size: 14px;
}

.empty-jump-btn {
  height: 38px;
  padding: 0 18px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 14px;
  font-weight: 600;
  cursor: pointer;
}

/* ── Fixed 3-Tab Bottom Navigation Bar ── */
.bottom-nav {
  flex-shrink: 0;
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  padding: 6px 8px var(--m-safe-bottom, 8px);
  background: var(--color-surface-1);
  border-top: 1px solid var(--color-border-0);
}

.nav-action-dot {
  position: absolute;
  top: -1px;
  right: -4px;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--color-up);
  box-shadow: 0 0 0 1.5px var(--color-surface-1);
}

.bottom-nav-item {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 3px;
  min-height: 44px;
  padding: 2px 0;
  border: none;
  border-radius: var(--radius-md);
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
  transition: color var(--transition-fast);
}

.bottom-nav-item.active {
  color: var(--color-accent);
}

.nav-icon-wrap {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
}

.nav-label {
  font-size: 12px;
  font-weight: 600;
  line-height: 1.2;
}

/* ── Unified Display Preferences Sheet ── */
.sheet-head-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.sheet-title {
  margin: 0;
  font-size: 17px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.sheet-close-text {
  border: none;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 14.5px;
  font-weight: 500;
  padding: 4px 2px;
  cursor: pointer;
}

.prefs-body {
  display: flex;
  flex-direction: column;
  gap: 4px;
  overflow-y: auto;
}

.pref-source-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 6px 0 12px;
  border-bottom: 1px solid var(--color-border-0);
}

.pref-source-label {
  font-size: 13.5px;
  color: var(--color-text-secondary);
  white-space: nowrap;
}

.pref-seg-btn {
  height: 28px;
  padding: 0 10px;
  font-size: 12.5px;
}

.pref-list {
  display: flex;
  flex-direction: column;
}

.pref-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 13px 0;
  border-bottom: 1px solid var(--color-border-0);
}

.pref-row:last-child {
  border-bottom: none;
}

.pref-info {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.pref-label {
  font-size: 15px;
  font-weight: 600;
  color: var(--color-text-primary);
}

.pref-desc {
  font-size: 12.5px;
  color: var(--color-text-tertiary);
}

.m-switch {
  flex-shrink: 0;
  width: 44px;
  height: 24px;
  padding: 2px;
  border-radius: var(--radius-full);
  border: none;
  background: var(--color-surface-3, var(--color-border-1));
  display: inline-flex;
  align-items: center;
  cursor: pointer;
  transition: background var(--transition-fast);
}

.m-switch.on {
  background: var(--color-accent);
}

.m-switch-thumb {
  width: 20px;
  height: 20px;
  border-radius: 50%;
  background: #ffffff;
  transform: translateX(0);
  transition: transform var(--transition-fast);
}

.m-switch.on .m-switch-thumb {
  transform: translateX(20px);
}

.prefs-account-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 12px 0 2px;
  border-top: 1px solid var(--color-border-0);
}

.account-meta-inline {
  font-size: 13px;
  color: var(--color-text-tertiary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.logout-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 32px;
  padding: 0 12px;
  border-radius: 7px;
  border: 1px solid var(--color-error-border);
  background: var(--color-error-bg);
  color: var(--color-error);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  white-space: nowrap;
}

/* ── Search & Add to Watchlist Bottom Sheet ── */
.add-sheet-top {
  display: flex;
  flex-direction: column;
  gap: 10px;
  flex-shrink: 0;
}

.search-input-wrap {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 6px;
  height: 44px;
  padding: 0 12px;
  border-radius: 10px;
  border: 1.5px solid var(--color-border-1);
  background: var(--color-surface-0);
  transition: border-color var(--transition-fast), box-shadow var(--transition-fast);
}

.search-input-wrap:focus-within {
  border-color: var(--color-accent);
  box-shadow: 0 0 0 2px var(--color-accent-dim);
}

.search-input {
  flex: 1;
  min-width: 0;
  border: none;
  background: transparent;
  color: var(--color-text-primary);
  font-size: 15px;
  outline: none;
}

.search-input::placeholder {
  color: var(--color-text-tertiary);
}

.search-clear-btn {
  width: 24px;
  height: 24px;
  border: none;
  border-radius: 50%;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  flex-shrink: 0;
}

.add-group-row {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.add-group-label {
  font-size: 13px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
}

.add-group-pills {
  display: flex;
  align-items: center;
  gap: 6px;
}

.add-feedback-bar {
  padding: 7px 11px;
  border-radius: 8px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 13px;
  font-weight: 500;
}

.search-results-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  -webkit-overflow-scrolling: touch;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding-top: 2px;
}

.add-result-card {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 12px 13px;
  border-radius: 10px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
}

.add-card-info {
  flex: 1;
  min-width: 0;
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 0;
  border: none;
  background: transparent;
  color: inherit;
  text-align: left;
  cursor: default;
}

.add-card-info.clickable {
  cursor: pointer;
}

.sr-name {
  font-size: 15.5px;
  font-weight: 700;
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sr-code {
  font-size: 13px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}

.add-card-right {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  flex-shrink: 0;
}

.add-card-pct {
  font-family: var(--font-mono);
  font-size: 14px;
  font-weight: 700;
}

.add-stock-btn {
  height: 32px;
  padding: 0 12px;
  border: none;
  border-radius: 7px;
  background: var(--color-accent);
  color: #ffffff;
  font-size: 13px;
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
  transition: filter var(--transition-fast), opacity var(--transition-fast);
}

.add-stock-btn:active:not(:disabled) {
  filter: brightness(0.92);
}

.add-stock-btn.is-added {
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
  cursor: default;
}

.add-stock-btn:disabled:not(.is-added) {
  opacity: 0.6;
  cursor: wait;
}

/* ── Quick Action Sheet ── */
.quick-sheet-head {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 0 2px 8px;
  border-bottom: 1px solid var(--color-border-0);
}

.qs-title-row {
  display: flex;
  align-items: center;
  gap: 7px;
}

.qs-close-btn {
  margin-left: auto;
  width: 32px;
  height: 32px;
  border: none;
  border-radius: 7px;
  background: transparent;
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}

.qs-groups-block {
  display: flex;
  flex-direction: column;
  gap: 7px;
  padding: 6px 2px;
}

.qs-groups-label {
  font-size: 12.5px;
  color: var(--color-text-tertiary);
}

.qs-groups-pills {
  display: flex;
  flex-wrap: wrap;
  gap: 7px;
}

.qs-group-pill {
  height: 32px;
  padding: 0 12px;
  border: none;
  border-radius: 8px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.qs-group-pill.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.qs-chart-row {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 8px;
}

.qs-btn-half {
  justify-content: center;
  height: 44px;
  font-size: 14.5px;
}

.qs-btn.is-cost {
  border-color: color-mix(in srgb, var(--color-cost-line) 36%, transparent);
  background: var(--color-surface-0);
  color: var(--color-cost-line);
}

.qs-name {
  font-size: 17.5px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.qs-code {
  font-size: 13px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}

.qs-quote-row {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 8px;
  font-family: var(--font-mono);
  font-size: 14.5px;
}

.qs-price {
  font-weight: 700;
}

.qs-pos-summary {
  margin-left: auto;
  font-size: 13px;
  color: var(--color-cost-line);
}

.quick-sheet-actions {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.qs-btn {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  height: 48px;
  padding: 0 14px;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-size: 15px;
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

.qs-btn:disabled {
  opacity: 0.55;
  cursor: not-allowed;
}
</style>
