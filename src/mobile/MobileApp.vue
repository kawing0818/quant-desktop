<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import {
  Activity,
  BarChart3,
  ChevronLeft,
  ChevronRight,
  LayoutGrid,
  LogOut,
  Search,
  Server,
  SlidersHorizontal,
  Star,
  Trash2,
  Wallet,
  X,
  Zap,
} from '@lucide/vue';
import type { LiveSignal, PeriodType, StockPosition } from '@/types';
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
  focusSortScore,
  formatCompositeRegime,
  formatMarketThermometer,
  formatSignedPct,
  isFocusSignal,
  isStrategyEligible,
  pctToneClass,
  resolveAttentionTier,
  sortItemsByPosition,
  supportsPosition,
} from '@/utils/strategyFormat';
import { syncMobileChartSettings } from './mobileSettingsStore';
import { createVisibilityPoller, type VisibilityPoller } from './polling';
import { clearSparklineCache } from './sparklineCache';
import {
  createHorizontalSwipeTracker,
  resolveNavigableItems,
  type SwipeDirection,
} from './detailSwipe';
import {
  MOBILE_POSITIONS_GROUP,
  normalizeSavedMobileGroupName,
  resolveMobileActiveGroupName,
} from './activeGroup';
import {
  applyFrozenOrder,
  effectiveTickerSortMode,
  isTickerSortAvailable,
  parseTickerSortMode,
  sortTickerItems,
  TICKER_SORT_MODES,
  type TickerSortMode,
} from '@/utils/tickerSort';
import MobilePositionSheet, { type MobilePositionTarget } from './MobilePositionSheet.vue';
import MobileSheet from './MobileSheet.vue';
import MobileTickerRow from './MobileTickerRow.vue';
import MarketTag from '@/components/watchlist/MarketTag.vue';

const MobileDetailDrawer = defineAsyncComponent(() => import('./MobileDetailDrawer.vue'));
const MobileMarketTab = defineAsyncComponent(() => import('./MobileMarketTab.vue'));

import type {
  AuthUser,
  MarketSession,
  MobileSearchStockResult,
  MobileTickerFeed,
  MobileTickerItem,
  MobileTickerSettings,
  MobileWatchGroup,
} from './types';

type MobileMainTab = 'watch' | 'watchlist' | 'market';
type WatchFilterMode = 'focus' | 'positions' | 'signals';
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

const SORT_CHIP_LABELS: Record<TickerSortMode, string> = {
  default: '默认',
  change_desc: '涨幅↓',
  change_asc: '跌幅↓',
  volume_desc: '放量↓',
  volume_asc: '缩量↑',
  ma_desc: '均线↓',
  ma_asc: '均线↑',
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

// ── 3-Tab Shell & Lazy Mount Latches ──
const activeTab = ref<MobileMainTab>('watch');
const watchFilter = ref<WatchFilterMode>('focus');
const detailMounted = ref(false);
const marketMounted = ref(false);

const selectedKey = ref<string | null>(null);
const detailInitialPeriod = ref<PeriodType>('minute');

watch(selectedKey, (k) => {
  if (k) detailMounted.value = true;
});
watch(activeTab, (tab) => {
  if (tab === 'market') marketMounted.value = true;
  if (tab === 'watchlist') {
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
const lastUpdatedAt = ref<number | null>(null);

const prefsSheetOpen = ref(false);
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

function setWatchPrefMode(mode: WatchPrefMode) {
  if (mode === 'local' && watchPrefMode.value !== 'local') {
    watchPrefOverrides.value = {
      showSparkline: watchPrefOverrides.value.showSparkline ?? effectiveShowSparkline.value,
      showTurnoverDelta: watchPrefOverrides.value.showTurnoverDelta ?? effectiveShowTurnoverDelta.value,
      nearbyMaMode: watchPrefOverrides.value.nearbyMaMode ?? effectiveNearbyMaMode.value,
      showPositionSignal:
        watchPrefOverrides.value.showPositionSignal ?? effectiveShowPositionSignal.value,
    };
  }
  watchPrefMode.value = mode;
  persistWatchPrefs();
}

function updateWatchPref(patch: Partial<MobileWatchPrefOverrides>) {
  watchPrefOverrides.value = {
    showSparkline: watchPrefOverrides.value.showSparkline ?? effectiveShowSparkline.value,
    showTurnoverDelta: watchPrefOverrides.value.showTurnoverDelta ?? effectiveShowTurnoverDelta.value,
    nearbyMaMode: watchPrefOverrides.value.nearbyMaMode ?? effectiveNearbyMaMode.value,
    showPositionSignal:
      watchPrefOverrides.value.showPositionSignal ?? effectiveShowPositionSignal.value,
    ...patch,
  };
  watchPrefMode.value = 'local';
  persistWatchPrefs();
}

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

function toggleSparkline(): void {
  updateWatchPref({ showSparkline: !effectiveShowSparkline.value });
}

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

const eligibleStocks = computed(() =>
  allStockItems.value.filter((item) => isStrategyEligible(item.code, item.market)),
);

const focusStockItems = computed(() =>
  eligibleStocks.value
    .filter((item) => isFocusSignal(item.signal))
    .sort((a, b) => focusSortScore(b.signal) - focusSortScore(a.signal)),
);

const marketRegime = computed(
  () =>
    feed.value?.benchmark_regimes?.composite ??
    feed.value?.benchmark_regimes?.sh000852 ??
    feed.value?.zz1000_regime,
);
const regimePill = computed(() => formatCompositeRegime(marketRegime.value));
const marketThermometer = computed(() =>
  marketRegime.value ? formatMarketThermometer(marketRegime.value) : null,
);

const signalBySym = computed(() => {
  const m = new Map<string, NonNullable<MobileTickerItem['signal']>>();
  for (const item of stockByKey.value.values()) {
    if (item.signal) m.set(`${item.market}:${item.code}`, item.signal);
  }
  return m;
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
    (code, market) => signalBySym.value.get(`${market}:${code}`),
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
  allStockItems.value
    .filter((it) => resolveAttentionTier(it.signal) === 'position_alert')
    .sort((a, b) => focusSortScore(b.signal) - focusSortScore(a.signal)),
);

const topUrgentAlert = computed(() => urgentAlertItems.value[0] ?? null);
const topUrgentPriceText = computed(() => {
  const it = topUrgentAlert.value;
  if (!it || it.price == null) return '';
  return formatPrice(it.price, '', getQuotePrecision(formatIndexCode(it.code), it.price));
});
const topUrgentStopText = computed(() => {
  const it = topUrgentAlert.value;
  const inv = it?.signal?.invalidation_price;
  if (!it || inv == null || !Number.isFinite(inv) || inv <= 0) return '';
  const prec = getQuotePrecision(formatIndexCode(it.code), it.price ?? inv);
  return ` · 止损 ${inv.toFixed(prec)}`;
});

// Tab 1 (`盯盘`): deduplicated union for `重点`
const watchFocusUnion = computed<MobileTickerItem[]>(() => {
  const seen = new Set<string>();
  const out: MobileTickerItem[] = [];
  for (const it of positionStocks.value) {
    if (seen.has(it.key)) continue;
    seen.add(it.key);
    out.push(it);
  }
  for (const it of focusStockItems.value) {
    if (seen.has(it.key)) continue;
    seen.add(it.key);
    out.push(it);
  }
  return out;
});

const watchDisplayedStocks = computed<MobileTickerItem[]>(() => {
  if (watchFilter.value === 'positions') return positionStocks.value;
  if (watchFilter.value === 'signals') return focusStockItems.value;
  return watchFocusUnion.value;
});

// ── Tab 2 (`自选`): Group Tabs, 1-Tap Sort Chips & Scoped List-Only Horizontal Swipe ──
const groupTabsEl = ref<HTMLElement | null>(null);
const canScrollTabsLeft = ref(false);
const canScrollTabsRight = ref(false);
let groupTabsObserver: ResizeObserver | null = null;

function loadSavedGroupName(): string {
  try {
    return normalizeSavedMobileGroupName(localStorage.getItem(STORAGE_KEYS.activeGroupName));
  } catch {
    return '';
  }
}

const activeGroupName = ref<string>(loadSavedGroupName());
const isPositionsGroup = computed(() => activeGroupName.value === MOBILE_POSITIONS_GROUP);

const orderedGroupNames = computed<string[]>(() => watchGroups.value.map((g) => g.name));

function groupLabelByName(name: string): string {
  return name === MOBILE_POSITIONS_GROUP ? '持仓' : name;
}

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
  watchGroups,
  (groups) => {
    if (groups.length === 0) return;
    const next = resolveMobileActiveGroupName({
      groupNames: groups.map((g) => g.name),
      current: activeGroupName.value,
      saved: loadSavedGroupName(),
      hasPositions: false,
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

const activeGroup = computed<MobileWatchGroup | null>(
  () => watchGroups.value.find((g) => g.name === activeGroupName.value) ?? watchGroups.value[0] ?? null,
);

const activeGroupStocks = computed<MobileTickerItem[]>(() =>
  activeGroup.value ? resolveGroupStocks(activeGroup.value) : [],
);

// ── 1-Tap Horizontal Sort Chips ──
function loadSavedSortMode(): TickerSortMode {
  try {
    return parseTickerSortMode(localStorage.getItem(STORAGE_KEYS.tickerSortMode));
  } catch {
    return 'default';
  }
}

const sortMode = ref<TickerSortMode>(loadSavedSortMode());
const sortHintText = ref('');
let sortHintTimer: ReturnType<typeof setTimeout> | null = null;

const sortAvailability = computed(() => ({
  ma: effectiveNearbyMaMode.value !== 'off',
  volume: effectiveShowTurnoverDelta.value,
}));

const effectiveSortMode = computed<TickerSortMode>(() =>
  effectiveTickerSortMode(sortMode.value, sortAvailability.value),
);

function clearSortHint() {
  if (sortHintTimer !== null) {
    clearTimeout(sortHintTimer);
    sortHintTimer = null;
  }
  sortHintText.value = '';
}

function showSortHint(message: string) {
  if (sortHintTimer !== null) clearTimeout(sortHintTimer);
  sortHintText.value = message;
  sortHintTimer = setTimeout(() => {
    sortHintText.value = '';
    sortHintTimer = null;
  }, 4000);
}

function onTapSortChip(mode: TickerSortMode): void {
  if (!isTickerSortAvailable(mode, sortAvailability.value)) {
    if (mode === 'volume_desc' || mode === 'volume_asc') {
      showSortHint(`「${SORT_CHIP_LABELS[mode]}」需开启「较昨增缩量」`);
    } else if (mode === 'ma_desc' || mode === 'ma_asc') {
      showSortHint(`「${SORT_CHIP_LABELS[mode]}」需开启「最近均线距离」`);
    }
    return;
  }
  clearSortHint();
  sortMode.value = mode;
  clearTouchFreeze();
  try {
    localStorage.setItem(STORAGE_KEYS.tickerSortMode, mode);
  } catch {
    // Ignore storage errors
  }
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
  const base = isPositionsGroup.value ? positionStocks.value : activeGroupStocks.value;
  const mode = effectiveSortMode.value;
  const sorted = sortTickerItems(base, mode, (it) => ({
    changePct: it.change_pct,
    volumeRatio: it.volume_ratio ?? null,
    maPeriod: it.nearby_ma?.period ?? null,
  }));
  return touchFrozenKeys.value ? applyFrozenOrder(sorted, touchFrozenKeys.value) : sorted;
});

// ── Scoped Group Swipe on `#mListScroll` ONLY (Pointer Events: Touch + Mouse) ──
const groupSwipeTracker = createHorizontalSwipeTracker({ longPressMs: 380 });
const groupSwipeOffsetX = ref(0);
const groupSwipeDragging = ref(false);
const groupSwipeDir = ref<SwipeDirection | null>(null);
const groupSwipeReady = ref(false);
let groupSwipePointerId: number | null = null;
let groupSwipeSuppressClickUntil = 0;
let groupSwipeListenersAttached = false;

const activeGroupIndex = computed(() => orderedGroupNames.value.indexOf(activeGroupName.value));
const prevGroupName = computed(() =>
  activeGroupIndex.value > 0 ? orderedGroupNames.value[activeGroupIndex.value - 1] : null,
);
const nextGroupName = computed(() =>
  activeGroupIndex.value >= 0 && activeGroupIndex.value < orderedGroupNames.value.length - 1
    ? orderedGroupNames.value[activeGroupIndex.value + 1]
    : null,
);

function detachGroupSwipeListeners() {
  if (!groupSwipeListenersAttached || typeof window === 'undefined') return;
  window.removeEventListener('pointermove', onGroupWindowPointerMove);
  window.removeEventListener('pointerup', onGroupWindowPointerEnd);
  window.removeEventListener('pointercancel', onGroupWindowPointerCancel);
  window.removeEventListener('touchmove', onGroupWindowTouchMove);
  groupSwipeListenersAttached = false;
}

function resetGroupSwipe() {
  detachGroupSwipeListeners();
  groupSwipePointerId = null;
  groupSwipeOffsetX.value = 0;
  groupSwipeDragging.value = false;
  groupSwipeDir.value = null;
  groupSwipeReady.value = false;
}

function onWatchlistScrollPointerDown(e: PointerEvent) {
  if (e.pointerType === 'touch') onTickerListTouchStart();
  resetGroupSwipe();
  if (e.pointerType === 'mouse' && e.button !== 0) {
    groupSwipeTracker.cancel();
    return;
  }
  if (orderedGroupNames.value.length <= 1) {
    groupSwipeTracker.cancel();
    return;
  }
  groupSwipePointerId = e.pointerId;
  groupSwipeTracker.start(e.clientX, e.clientY, Date.now());
  if (!groupSwipeListenersAttached && typeof window !== 'undefined') {
    window.addEventListener('pointermove', onGroupWindowPointerMove);
    window.addEventListener('pointerup', onGroupWindowPointerEnd);
    window.addEventListener('pointercancel', onGroupWindowPointerCancel);
    window.addEventListener('touchmove', onGroupWindowTouchMove, { passive: false });
    groupSwipeListenersAttached = true;
  }
}

function onGroupWindowTouchMove(e: TouchEvent) {
  if (groupSwipeDragging.value && e.cancelable) {
    e.preventDefault();
  }
}

function onGroupWindowPointerMove(e: PointerEvent) {
  if (groupSwipePointerId !== e.pointerId) return;
  const res = groupSwipeTracker.move(e.clientX, e.clientY, Date.now(), {
    hasPrev: Boolean(prevGroupName.value),
    hasNext: Boolean(nextGroupName.value),
  });
  if (res.locked) {
    clearTouchFreeze();
    groupSwipeDragging.value = true;
    groupSwipeOffsetX.value = res.offsetX;
    groupSwipeDir.value = res.direction;
    groupSwipeReady.value = res.ready;
  }
}

function onGroupWindowPointerEnd(e: PointerEvent) {
  if (groupSwipePointerId !== e.pointerId) return;
  if (e.pointerType === 'touch') onTickerListTouchEnd();
  const wasDragging = groupSwipeDragging.value;
  const dir =
    orderedGroupNames.value.length > 1
      ? groupSwipeTracker.end(e.clientX, e.clientY, Date.now(), {
          hasPrev: Boolean(prevGroupName.value),
          hasNext: Boolean(nextGroupName.value),
        })
      : (groupSwipeTracker.cancel(), null);
  resetGroupSwipe();
  if (wasDragging) {
    groupSwipeSuppressClickUntil = Date.now() + 180;
  }
  if (dir === 'prev' && prevGroupName.value) {
    selectGroup(prevGroupName.value);
  } else if (dir === 'next' && nextGroupName.value) {
    selectGroup(nextGroupName.value);
  }
}

function onGroupWindowPointerCancel(e: PointerEvent) {
  if (groupSwipePointerId !== e.pointerId) return;
  if (e.pointerType === 'touch') onTickerListTouchEnd();
  groupSwipeTracker.cancel();
  resetGroupSwipe();
}

function onWatchlistScrollClickCapture(e: MouseEvent) {
  if (Date.now() < groupSwipeSuppressClickUntil) {
    e.preventDefault();
    e.stopPropagation();
    groupSwipeSuppressClickUntil = 0;
  }
}

const listSwipeStyle = computed(() =>
  !groupSwipeDragging.value && groupSwipeOffsetX.value === 0
    ? undefined
    : {
        transform: `translate3d(${Math.round(groupSwipeOffsetX.value * 0.42)}px, 0, 0)`,
        transition: groupSwipeDragging.value ? 'none' : 'transform 160ms ease-out',
      },
);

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
    activeTab.value === 'watch'
      ? watchDisplayedStocks.value.length > 1
        ? watchDisplayedStocks.value
        : allStockItems.value
      : displayedStocks.value;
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
    signal: item.signal ?? null,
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

function openDetail(key: string, period: PeriodType = 'minute') {
  detailInitialPeriod.value = period;
  selectedKey.value = key;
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
    const data = await mobileApi.fetchFeed(feedAbort.signal);
    feed.value = data;
    feedError.value = '';
    lastUpdatedAt.value = Date.now();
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
  clearSortHint();
  selectedKey.value = null;
  prefsSheetOpen.value = false;
  searchSheetOpen.value = false;
  quickPositionTarget.value = null;
  actionSheetKey.value = null;
  if (options?.clearFeed) {
    clearSparklineCache();
    feed.value = null;
    feedError.value = '';
    lastUpdatedAt.value = null;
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
  clearSortHint();
  if (searchDebounceTimer) clearTimeout(searchDebounceTimer);
  if (feedbackTimer) clearTimeout(feedbackTimer);
  searchAbort?.abort();
  groupTabsObserver?.disconnect();
  groupTabsObserver = null;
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
          <span
            v-if="marketRegime"
            class="regime-pill"
            :class="regimePill.tone"
            :title="regimePill.guidance"
          >
            {{ regimePill.shortLabel }}
          </span>
        </div>

        <div class="header-actions">
          <button
            type="button"
            class="icon-btn"
            title="快速搜索"
            aria-label="快速搜索"
            @click="searchSheetOpen = true"
          >
            <Search :size="16" />
          </button>

          <button
            type="button"
            class="icon-btn"
            title="盯盘显示偏好"
            aria-label="盯盘显示偏好"
            @click="prefsSheetOpen = true"
          >
            <SlidersHorizontal :size="16" />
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
          <div v-if="indexItems.length > 0" class="index-chips-bar" aria-label="主要指数">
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
                class="pulse-mini-breadth"
                aria-hidden="true"
              >
                <span class="pulse-bar-up" :style="{ flex: Math.max(0, pulseMetrics.up) }" />
                <span class="pulse-bar-down" :style="{ flex: Math.max(0, pulseMetrics.down) }" />
              </span>
              <span v-else class="pulse-sep">/</span>
              <span class="down">{{ pulseMetrics.down }}</span>
              <span class="pulse-chevron" aria-hidden="true">›</span>
            </span>
            <span v-else class="pulse-more">市场 ›</span>
          </button>

          <!-- 3. Conditional Urgent Position Alert Banner -->
          <button
            v-if="topUrgentAlert && topUrgentAlert.signal"
            type="button"
            class="urgent-alert-banner"
            @click="openDetail(topUrgentAlert.key, 'minute')"
          >
            <span class="urgent-tag">预警</span>
            <span class="urgent-name">{{ topUrgentAlert.name }}</span>
            <span class="urgent-badge tabular-nums">{{ topUrgentAlert.signal.badge_text }}{{ topUrgentStopText }}</span>
            <span class="urgent-right tabular-nums">
              <span v-if="topUrgentPriceText" class="urgent-price">{{ topUrgentPriceText }}</span>
              <ChevronRight :size="14" class="urgent-arrow" aria-hidden="true" />
            </span>
          </button>

          <!-- 4. Filter Row + Portfolio Avg PnL + Quick 分时 Toggle -->
          <div class="watch-filter-row">
            <div class="filter-pills" role="tablist" aria-label="盯盘筛选">
              <button
                type="button"
                role="tab"
                class="filter-pill"
                :class="{ active: watchFilter === 'focus' }"
                :aria-selected="watchFilter === 'focus'"
                @click="watchFilter = 'focus'"
              >
                重点 <span class="pill-cnt tabular-nums">{{ watchFocusUnion.length }}</span>
              </button>
              <button
                type="button"
                role="tab"
                class="filter-pill"
                :class="{ active: watchFilter === 'positions' }"
                :aria-selected="watchFilter === 'positions'"
                @click="watchFilter = 'positions'"
              >
                持仓 <span class="pill-cnt tabular-nums">{{ positionStocks.length }}</span>
              </button>
              <button
                type="button"
                role="tab"
                class="filter-pill"
                :class="{ active: watchFilter === 'signals' }"
                :aria-selected="watchFilter === 'signals'"
                @click="watchFilter = 'signals'"
              >
                信号 <span class="pill-cnt tabular-nums">{{ focusStockItems.length }}</span>
              </button>
            </div>

            <div class="filter-right">
              <span
                v-if="hasPositions && portfolioAvgPnl !== null"
                class="portfolio-pnl tabular-nums"
                :class="pctToneClass(portfolioAvgPnl)"
                title="持仓等权平均浮盈亏"
              >
                持 {{ formatSignedPct(portfolioAvgPnl, 1) }}
              </span>
              <button
                type="button"
                class="spark-pill-btn"
                :class="{ active: effectiveShowSparkline }"
                :aria-pressed="effectiveShowSparkline"
                @click="toggleSparkline"
              >
                分时
              </button>
            </div>
          </div>

          <!-- 5. Slim Column Header Strip -->
          <div
            class="col-head-strip"
            :class="{ 'no-spark': !effectiveShowSparkline }"
            aria-hidden="true"
          >
            <span class="col-head-left">{{ effectiveShowTurnoverDelta ? '标的 / 较昨增缩量' : '标的' }}</span>
            <span v-if="effectiveShowSparkline" class="col-head-spark">分时</span>
            <span class="col-head-right">现价 / 涨跌幅</span>
          </div>
        </div>

        <!-- Independent Vertical Scroll Container (#mFeedScroll) -->
        <div id="mFeedScroll" class="list-scroll">
          <div v-if="!feed && feedLoading" class="empty-state">正在加载行情...</div>
          <div
            v-else-if="feed && indexItems.length === 0 && watchGroups.length === 0"
            class="empty-state"
          >
            暂无行情标的，请在桌面端添加自选并开启同步
          </div>
          <template v-else-if="feed">
            <div v-if="watchDisplayedStocks.length > 0" class="ticker-list">
              <MobileTickerRow
                v-for="item in watchDisplayedStocks"
                :key="item.key"
                :item="item"
                :session="feed.session"
                :show-sparkline="effectiveShowSparkline"
                :sparkline-style="settings.ticker_chart_style"
                :show-turnover-delta="effectiveShowTurnoverDelta"
                :nearby-ma-mode="effectiveNearbyMaMode"
                :signal-mode="settings.ticker_signal_mode"
                :show-position-signal="effectiveShowPositionSignal"
                :theme-key="themeKey"
                @select="openDetail($event.key)"
                @edit-position="openQuickPosition($event)"
                @quick-action="openQuickActionSheet($event)"
              />
            </div>
            <div v-else class="empty-state empty-group">
              <p v-if="watchFilter === 'positions'">当前暂无已录持仓，长按自选标的即可快捷设置</p>
              <p v-else-if="watchFilter === 'signals'">今日暂无重点策略信号触发</p>
              <p v-else>今日暂无持仓或重点信号</p>
              <button type="button" class="empty-jump-btn" @click="activeTab = 'watchlist'">
                去「自选」查看全部
              </button>
            </div>
          </template>
        </div>
      </section>

      <!-- ── TAB 2: 自选 (Fixed Group Tabs + 1-Tap Sort Chips + Scoped Swipe #mListScroll) ── -->
      <section v-show="activeTab === 'watchlist'" class="tab-panel" aria-label="自选">
        <div class="fixed-top-area watchlist-top-area">
          <!-- 1. Group Tabs Strip + Quick 分时 Pill -->
          <div v-if="watchGroups.length > 0" class="group-bar-wrap">
            <div
              ref="groupTabsEl"
              class="group-tabs-bar"
              :class="{ 'fade-left': canScrollTabsLeft, 'fade-right': canScrollTabsRight }"
              role="tablist"
              aria-label="自选分组"
              @scroll.passive="updateGroupTabsFade"
            >
              <button
                v-for="g in watchGroups"
                :key="g.name"
                type="button"
                role="tab"
                class="group-tab"
                :class="{ active: !isPositionsGroup && activeGroup?.name === g.name }"
                :aria-selected="!isPositionsGroup && activeGroup?.name === g.name"
                @click="selectGroup(g.name)"
              >
                <span>{{ g.name }}</span>
              </button>
            </div>

            <div class="group-bar-right">
              <button
                type="button"
                class="spark-pill-btn"
                :class="{ active: effectiveShowSparkline }"
                :aria-pressed="effectiveShowSparkline"
                @click="toggleSparkline"
              >
                分时
              </button>
            </div>
          </div>

          <!-- 2. 1-Tap Horizontal Sort Chip Strip -->
          <div class="sort-chips-bar" role="radiogroup" aria-label="排序方式">
            <button
              v-for="mode in TICKER_SORT_MODES"
              :key="mode"
              type="button"
              role="radio"
              class="sort-chip"
              :class="{
                active: effectiveSortMode === mode,
                unavailable: !isTickerSortAvailable(mode, sortAvailability),
              }"
              :aria-checked="effectiveSortMode === mode"
              @click="onTapSortChip(mode)"
            >
              {{ SORT_CHIP_LABELS[mode] }}
            </button>
          </div>

          <!-- Inline Unavailable Sort Hint -->
          <div v-if="sortHintText" class="sort-hint-bar" role="status">
            <span>{{ sortHintText }}</span>
            <button
              type="button"
              class="sort-hint-btn"
              @click="clearSortHint(); prefsSheetOpen = true"
            >
              显示设置
            </button>
          </div>
        </div>

        <!-- Scoped Horizontal Group-Swipe Stage: Porcelain Card Framing + glides ONLY #mListScroll -->
        <div class="list-swipe-stage">
          <div class="watchlist-card">
            <div
              id="mListScroll"
              class="list-scroll"
              :style="listSwipeStyle"
              @pointerdown="onWatchlistScrollPointerDown"
              @click.capture="onWatchlistScrollClickCapture"
              @dragstart.prevent
            >
              <div v-if="!feed && feedLoading" class="empty-state">正在加载行情...</div>
              <div v-else-if="feed && watchGroups.length === 0" class="empty-state">
                暂无自选股，请在桌面端添加并开启同步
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
                    :signal-mode="settings.ticker_signal_mode"
                    :show-position-signal="effectiveShowPositionSignal"
                    show-market-tag
                    :theme-key="themeKey"
                    @select="openDetail($event.key)"
                    @edit-position="openQuickPosition($event)"
                    @quick-action="openQuickActionSheet($event)"
                  />
                </div>
                <div v-else-if="isPositionsGroup" class="empty-state empty-group">
                  当前暂无已录持仓
                </div>
                <div v-else-if="activeGroup" class="empty-state empty-group">
                  「{{ activeGroup.name }}」分组下暂无自选
                </div>
              </template>
            </div>
          </div>

          <div
            v-if="groupSwipeHint"
            class="group-swipe-pill"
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

      <!-- ── TAB 3: 市场 (Lazy-Loaded First-Class Market Tab) ── -->
      <section v-show="activeTab === 'market'" class="tab-panel" aria-label="市场">
        <MobileMarketTab
          v-if="marketMounted"
          :active="activeTab === 'market'"
          :initial-summary="feed?.overview ?? null"
          :thermometer="marketThermometer"
          :top-n="settings.sector_top_n ?? 5"
        />
      </section>

      <!-- ── Fixed 3-Tab Bottom Navigation Bar ── -->
      <nav class="bottom-nav" aria-label="主导航">
        <button
          type="button"
          class="bottom-nav-item"
          :class="{ active: activeTab === 'watch' }"
          :aria-current="activeTab === 'watch' ? 'page' : undefined"
          @click="activeTab = 'watch'"
        >
          <span class="nav-icon-wrap">
            <Zap :size="19" aria-hidden="true" />
          </span>
          <span class="nav-label">盯盘</span>
        </button>

        <button
          type="button"
          class="bottom-nav-item"
          :class="{ active: activeTab === 'watchlist' }"
          :aria-current="activeTab === 'watchlist' ? 'page' : undefined"
          @click="activeTab = 'watchlist'"
        >
          <span class="nav-icon-wrap">
            <Star :size="19" aria-hidden="true" />
          </span>
          <span class="nav-label">自选</span>
        </button>

        <button
          type="button"
          class="bottom-nav-item"
          :class="{ active: activeTab === 'market' }"
          :aria-current="activeTab === 'market' ? 'page' : undefined"
          @click="activeTab = 'market'"
        >
          <span class="nav-icon-wrap">
            <LayoutGrid :size="19" aria-hidden="true" />
          </span>
          <span class="nav-label">市场</span>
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
            <span class="pref-source-label">盯盘显示配置来源</span>
            <div class="pref-seg-control" role="radiogroup" aria-label="偏好来源">
              <button
                type="button"
                role="radio"
                class="pref-seg-btn"
                :class="{ active: watchPrefMode === 'sync' }"
                :aria-checked="watchPrefMode === 'sync'"
                @click="setWatchPrefMode('sync')"
              >
                同步桌面行情条
              </button>
              <button
                type="button"
                role="radio"
                class="pref-seg-btn"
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
            <div class="pref-row">
              <div class="pref-info">
                <span class="pref-label">列表迷你分时走势</span>
                <span class="pref-desc">在股票行内直接展示当日分时小曲线</span>
              </div>
              <button
                type="button"
                role="switch"
                class="m-switch"
                :class="{ on: effectiveShowSparkline }"
                :aria-checked="effectiveShowSparkline"
                @click="updateWatchPref({ showSparkline: !effectiveShowSparkline })"
              >
                <span class="m-switch-thumb" />
              </button>
            </div>

            <div class="pref-row">
              <div class="pref-info">
                <span class="pref-label">较昨增缩量</span>
                <span class="pref-desc">展示相对昨日同期的放量/缩量金额</span>
              </div>
              <button
                type="button"
                role="switch"
                class="m-switch"
                :class="{ on: effectiveShowTurnoverDelta }"
                :aria-checked="effectiveShowTurnoverDelta"
                @click="updateWatchPref({ showTurnoverDelta: !effectiveShowTurnoverDelta })"
              >
                <span class="m-switch-thumb" />
              </button>
            </div>

            <div class="pref-row">
              <div class="pref-info">
                <span class="pref-label">最近均线距离</span>
                <span class="pref-desc">轻量标注距最近日线均线的支撑/压力距</span>
              </div>
              <button
                type="button"
                role="switch"
                class="m-switch"
                :class="{ on: effectiveNearbyMaMode !== 'off' }"
                :aria-checked="effectiveNearbyMaMode !== 'off'"
                @click="updateWatchPref({ nearbyMaMode: effectiveNearbyMaMode === 'off' ? 'nearby' : 'off' })"
              >
                <span class="m-switch-thumb" />
              </button>
            </div>

            <div class="pref-row">
              <div class="pref-info">
                <span class="pref-label">持仓盈亏与策略微标</span>
                <span class="pref-desc">展示持仓浮盈亏与突破/回踩/预警微标</span>
              </div>
              <button
                type="button"
                role="switch"
                class="m-switch"
                :class="{ on: effectiveShowPositionSignal }"
                :aria-checked="effectiveShowPositionSignal"
                @click="updateWatchPref({ showPositionSignal: !effectiveShowPositionSignal })"
              >
                <span class="m-switch-thumb" />
              </button>
            </div>

            <div class="pref-row">
              <div class="pref-info">
                <span class="pref-label">界面主题</span>
                <span class="pref-desc">暗色 / 亮色快速切换</span>
              </div>
              <div class="pref-seg-control" role="radiogroup" aria-label="界面主题">
                <button
                  type="button"
                  role="radio"
                  class="pref-seg-btn"
                  :class="{ active: resolvedTheme === 'dark' }"
                  :aria-checked="resolvedTheme === 'dark'"
                  @click="setThemeOverride('dark')"
                >
                  暗色
                </button>
                <button
                  type="button"
                  role="radio"
                  class="pref-seg-btn"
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
              <div class="add-group-pills">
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

/* ── Fixed Top Header (48px + safe-area) ── */
.top-header {
  flex-shrink: 0;
  z-index: var(--z-sticky);
  min-height: calc(48px + env(safe-area-inset-top, 0px));
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: calc(6px + env(safe-area-inset-top, 0px)) 12px 6px;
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
  font-size: 16px;
  font-weight: 700;
  letter-spacing: -0.01em;
  white-space: nowrap;
}

.session-pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  font-weight: 600;
  padding: 2px 7px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  white-space: nowrap;
}

.session-dot {
  width: 6px;
  height: 6px;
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
  font-size: 11px;
  font-weight: 600;
  border-radius: var(--radius-full);
  padding: 2px 7px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  white-space: nowrap;
}

.regime-pill.bull {
  background: var(--color-up-bg);
  color: var(--color-up);
}

.regime-pill.bear {
  background: var(--color-down-bg);
  color: var(--color-down);
}

.regime-pill.neutral {
  background: var(--color-warning-bg);
  color: var(--color-warning);
}

.header-actions {
  display: flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
}

.icon-btn {
  width: 34px;
  height: 34px;
  border-radius: 8px;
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
  padding: 6px 12px;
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
  padding: 7px 12px 5px;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  -webkit-overflow-scrolling: touch;
}

.index-chips-bar::-webkit-scrollbar {
  display: none;
}

.index-chip {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 26px;
  padding: 0 8px;
  border-radius: 7px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 11.5px;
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
  font-weight: 600;
}

/* ── Tab 1: 1-Line Market Pulse Strip ── */
.market-pulse-strip {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 5px 12px 6px;
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 11.5px;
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
  font-weight: 600;
}

.pulse-delta {
  font-family: var(--font-mono);
  font-weight: 600;
}

.pulse-breadth {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  font-family: var(--font-mono);
  font-weight: 500;
  white-space: nowrap;
  flex-shrink: 0;
}

.pulse-mini-breadth {
  display: inline-flex;
  width: 44px;
  height: 4px;
  border-radius: 99px;
  overflow: hidden;
  gap: 1px;
  margin: 0 3px;
  background: var(--color-surface-2);
  flex-shrink: 0;
}

.pulse-bar-up {
  background: var(--color-up);
}

.pulse-bar-down {
  background: var(--color-down);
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

/* ── Tab 1: Conditional Urgent Alert Banner ── */
.urgent-alert-banner {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 7px 12px;
  border: none;
  border-bottom: 1px solid color-mix(in srgb, var(--color-down) 22%, transparent);
  background: var(--color-down-bg);
  color: var(--color-down);
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.urgent-tag {
  flex-shrink: 0;
  font-size: 11px;
  font-weight: 700;
  color: var(--color-text-primary);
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
  font-size: 11.5px;
  font-weight: 500;
  color: var(--color-text-secondary);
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
  color: var(--color-down);
}

.urgent-arrow {
  flex-shrink: 0;
  color: var(--color-down);
  opacity: 0.85;
}

/* ── Tab 1: Filter Row ── */
.watch-filter-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 7px 12px;
  background: var(--color-surface-0);
  border-bottom: 1px solid var(--color-border-0);
}

.filter-pills {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 0;
  border: none;
  background: transparent;
}

.filter-pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 26px;
  padding: 0 9px;
  border: none;
  border-radius: 7px;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.filter-pill.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.pill-cnt {
  font-size: 10.5px;
  opacity: 0.72;
}

.filter-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.portfolio-pnl {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  white-space: nowrap;
}

.spark-pill-btn {
  height: 24px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 11px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.spark-pill-btn.active {
  border-color: color-mix(in srgb, var(--color-accent) 45%, transparent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

/* ── Slim Column Header Strip (Pixel-Aligned Grid with MobileTickerRow) ── */
.col-head-strip {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 54px 126px;
  align-items: center;
  gap: 5px;
  height: 24px;
  padding: 0 12px;
  background: var(--color-surface-2);
  border-bottom: 1px solid var(--color-border-0);
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  user-select: none;
  flex-shrink: 0;
}

.col-head-strip.no-spark {
  grid-template-columns: minmax(0, 1fr) 126px;
}

.col-head-left {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.col-head-spark {
  text-align: center;
}

.col-head-right {
  text-align: right;
}

/* ── Tab 2: Group Tabs + 1-Tap Sort Chips + Porcelain Card Framing ── */
.watchlist-top-area {
  background: var(--color-surface-0);
  padding: 8px 12px 6px;
  gap: 6px;
}

.group-bar-wrap {
  display: flex;
  align-items: center;
  gap: 6px;
}

.group-tabs-bar {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 0;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  -webkit-overflow-scrolling: touch;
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

.group-bar-right {
  flex-shrink: 0;
  padding: 0;
}

.group-tab {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 27px;
  padding: 0 10px;
  border: none;
  border-radius: 7px;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 12.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.group-tab.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.position-group-tab {
  color: var(--color-cost-line);
}

.position-group-tab.active {
  border-color: color-mix(in srgb, var(--color-cost-line) 55%, transparent);
  background: color-mix(in srgb, var(--color-cost-line) 10%, transparent);
  color: var(--color-cost-line);
}

.group-tab-cnt {
  font-size: 10.5px;
  opacity: 0.78;
}

.sort-chips-bar {
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 0;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  -webkit-overflow-scrolling: touch;
}

.sort-chips-bar::-webkit-scrollbar {
  display: none;
}

.sort-chip {
  flex: 0 0 auto;
  height: 24px;
  padding: 0 9px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 11px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.sort-chip.active {
  border-color: color-mix(in srgb, var(--color-accent) 48%, transparent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.sort-chip.unavailable {
  opacity: 0.48;
  border-style: dashed;
}

.sort-hint-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 5px 10px;
  border-radius: 8px;
  background: var(--color-warning-bg);
  border: 1px solid var(--color-warning-border);
  color: var(--color-warning);
  font-size: 11.5px;
}

.sort-hint-btn {
  border: 1px solid var(--color-warning-border);
  background: transparent;
  color: inherit;
  border-radius: var(--radius-sm);
  padding: 2px 8px;
  font-size: 11px;
  font-weight: 600;
  cursor: pointer;
  white-space: nowrap;
}

.list-swipe-stage {
  position: relative;
  flex: 1;
  min-height: 0;
  overflow: hidden;
  display: flex;
  flex-direction: column;
  padding: 0 12px 10px;
  background: var(--color-surface-0);
}

.watchlist-card {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  border-radius: 13px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  box-shadow: var(--shadow-sm);
  overflow: hidden;
}

.watchlist-card > .list-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  background: var(--color-surface-1);
  will-change: transform;
  touch-action: pan-y;
}

.watchlist-card .ticker-list :deep(.ticker-row:last-child) {
  border-bottom: none;
}

.group-swipe-pill {
  position: absolute;
  top: 50%;
  transform: translateY(-50%);
  z-index: 6;
  pointer-events: none;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 6px 11px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-1);
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 600;
  box-shadow: var(--shadow-md);
}

.group-swipe-pill.side-left { left: 10px; }
.group-swipe-pill.side-right { right: 10px; }
.group-swipe-pill.is-ready {
  background: var(--color-accent);
  border-color: var(--color-accent);
  color: #ffffff;
}
.group-swipe-pill.is-edge {
  color: var(--color-text-tertiary);
}

/* ── Empty State & Footer ── */
.empty-state {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  text-align: center;
  padding: 40px 24px;
  color: var(--color-text-secondary);
  font-size: 13.5px;
}

.empty-state p {
  margin: 0;
}

.empty-group {
  padding: 36px 24px;
  font-size: 13px;
}

.empty-jump-btn {
  height: 32px;
  padding: 0 14px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}

.feed-footer {
  text-align: center;
  padding: 12px 12px 16px;
  font-size: 11px;
  color: var(--color-text-tertiary);
}

/* ── Fixed 3-Tab Bottom Navigation Bar ── */
.bottom-nav {
  flex-shrink: 0;
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  padding: 5px 8px calc(6px + env(safe-area-inset-bottom, 0px));
  background: var(--color-surface-1);
  border-top: 1px solid var(--color-border-0);
}

.bottom-nav-item {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 2px;
  min-height: 44px;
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

.nav-alert-dot {
  position: absolute;
  top: -2px;
  right: -4px;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--color-error);
  box-shadow: 0 0 0 1.5px var(--color-surface-1);
}

.nav-label {
  font-size: 11px;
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
  font-size: 16px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.sheet-close-text {
  border: none;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 13px;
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
  padding: 4px 0 10px;
  border-bottom: 1px solid var(--color-border-0);
}

.pref-source-label {
  font-size: 12px;
  color: var(--color-text-secondary);
  white-space: nowrap;
}

.pref-seg-control {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  border-radius: 7px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  flex-shrink: 0;
}

.pref-seg-btn {
  height: 24px;
  padding: 0 9px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.pref-seg-btn.active {
  background: var(--color-surface-1);
  color: var(--color-accent);
  font-weight: 600;
  box-shadow: var(--shadow-sm);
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
  padding: 12px 0;
  border-bottom: 1px solid var(--color-border-0);
}

.pref-row:last-child {
  border-bottom: none;
}

.pref-info {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.pref-label {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--color-text-primary);
}

.pref-desc {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}

.m-switch {
  flex-shrink: 0;
  width: 40px;
  height: 22px;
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
  width: 18px;
  height: 18px;
  border-radius: 50%;
  background: #ffffff;
  transform: translateX(0);
  transition: transform var(--transition-fast);
}

.m-switch.on .m-switch-thumb {
  transform: translateX(18px);
}

.prefs-account-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 10px 0 2px;
  border-top: 1px solid var(--color-border-0);
}

.account-meta-inline {
  font-size: 12px;
  color: var(--color-text-tertiary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.logout-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 10px;
  border-radius: 6px;
  border: 1px solid var(--color-error-border);
  background: var(--color-error-bg);
  color: var(--color-error);
  font-size: 12px;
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
  height: 40px;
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
  font-size: 13.5px;
  outline: none;
}

.search-input::placeholder {
  color: var(--color-text-tertiary);
}

.search-clear-btn {
  width: 22px;
  height: 22px;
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
  font-size: 12px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
}

.add-group-pills {
  display: flex;
  align-items: center;
  gap: 6px;
  overflow-x: auto;
  scrollbar-width: none;
}

.add-group-pills::-webkit-scrollbar {
  display: none;
}

.add-group-pill {
  height: 26px;
  padding: 0 10px;
  border: none;
  border-radius: 7px;
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 12.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.add-group-pill.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.add-feedback-bar {
  padding: 6px 10px;
  border-radius: 8px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 12px;
  font-weight: 500;
}

.add-error-bar {
  padding: 6px 10px;
  border-radius: 8px;
  background: var(--color-error-bg);
  color: var(--color-error);
  font-size: 12px;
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
  padding: 10px 12px;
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
  font-size: 14px;
  font-weight: 700;
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sr-code {
  font-size: 12px;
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
  font-size: 13px;
  font-weight: 600;
}

.add-stock-btn {
  height: 28px;
  padding: 0 11px;
  border: none;
  border-radius: 7px;
  background: var(--color-accent);
  color: #ffffff;
  font-size: 12px;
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
  gap: 3px;
  padding: 0 2px 6px;
  border-bottom: 1px solid var(--color-border-0);
}

.qs-title-row {
  display: flex;
  align-items: center;
  gap: 6px;
}

.qs-close-btn {
  margin-left: auto;
  width: 28px;
  height: 28px;
  border: none;
  border-radius: 6px;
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
  gap: 6px;
  padding: 6px 2px;
}

.qs-groups-label {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}

.qs-groups-pills {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.qs-group-pill {
  height: 28px;
  padding: 0 11px;
  border: none;
  border-radius: 7px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 12px;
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
  gap: 6px;
}

.qs-btn-half {
  justify-content: center;
  height: 40px;
  font-size: 13px;
}

.qs-btn.is-cost {
  border-color: color-mix(in srgb, var(--color-cost-line) 36%, transparent);
  background: var(--color-surface-0);
  color: var(--color-cost-line);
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
