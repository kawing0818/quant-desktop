<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import {
  Activity,
  LogOut,
  RefreshCw,
  Server,
  TrendingUp,
} from '@lucide/vue';
import type { PeriodType } from '@/types';
import { ApiError, mobileApi, STORAGE_KEYS } from './api';
import { formatIndexCode } from '@/utils/format';
import { isActionableSignal } from '@/utils/strategyFormat';
import { syncMobileChartSettings } from './mobileSettingsStore';
import { createVisibilityPoller, type VisibilityPoller } from './polling';
import { clearSparklineCache } from './sparklineCache';
import { resolveNavigableItems } from './detailSwipe';
import MobileDetailDrawer from './MobileDetailDrawer.vue';
import MobileOverviewDrawer from './MobileOverviewDrawer.vue';
import MobileOverviewStrip from './MobileOverviewStrip.vue';
import MobileStrategyDrawer from './MobileStrategyDrawer.vue';
import MobileTickerRow from './MobileTickerRow.vue';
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
  ticker_items_per_page: 2,
  ticker_rotate_seconds: 3,
  minute_show_nearby_ma: true,
  minute_show_compare_avg5: true,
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

const actionableSignalCount = computed(() => {
  let n = 0;
  for (const it of feed.value?.items ?? []) {
    if (it.kind === 'stock' && it.signal && isActionableSignal(it.signal.kind)) {
      n += 1;
    }
  }
  return n;
});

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
  ],
  ([theme, scheme, nearbyMa, compareAvg5]) => {
    syncMobileChartSettings({
      theme,
      colorScheme: scheme,
      minuteShowNearbyMa: nearbyMa,
      minuteShowCompareAvg5: compareAvg5,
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

function loadSavedGroupName(): string {
  try {
    return localStorage.getItem(STORAGE_KEYS.activeGroupName) ?? '';
  } catch {
    return '';
  }
}

const activeGroupName = ref<string>(loadSavedGroupName());

watch(
  watchGroups,
  (groups) => {
    if (groups.length === 0) return;
    if (!groups.some((g) => g.name === activeGroupName.value)) {
      activeGroupName.value = groups[0].name;
    }
  },
  { immediate: true },
);

function selectGroup(name: string): void {
  activeGroupName.value = name;
  try {
    localStorage.setItem(STORAGE_KEYS.activeGroupName, name);
  } catch {
    // Ignore storage errors
  }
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

const activeGroup = computed<MobileWatchGroup | null>(() =>
  watchGroups.value.find((g) => g.name === activeGroupName.value) ?? watchGroups.value[0] ?? null,
);

const activeGroupStocks = computed<MobileTickerItem[]>(() =>
  activeGroup.value ? resolveGroupStocks(activeGroup.value) : [],
);

const detailNavItems = computed<MobileTickerItem[]>(() =>
  resolveNavigableItems(
    selectedItem.value,
    indexItems.value,
    activeGroupStocks.value,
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

async function handleLogout(): Promise<void> {
  stopPolling();
  clearSparklineCache();
  selectedKey.value = null;
  overviewDrawerOpen.value = false;
  strategyDrawerOpen.value = false;
  feed.value = null;
  feedError.value = '';
  lastUpdatedAt.value = null;
  await mobileApi.logout();
  authenticated.value = false;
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
    stopPolling();
    selectedKey.value = null;
    overviewDrawerOpen.value = false;
    strategyDrawerOpen.value = false;
    authenticated.value = false;
    authError.value = '登录状态已过期，请重新登录';
  });

  if (authenticated.value) {
    startPolling();
  }
});

onBeforeUnmount(() => {
  stopPolling();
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
            @click="strategyDrawerOpen = true"
          >
            <TrendingUp :size="14" aria-hidden="true" />
            <span>策略</span>
            <span v-if="actionableSignalCount > 0" class="strategy-badge tabular-nums">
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
            <RefreshCw :size="16" :class="{ spinning: feedLoading }" />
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

      <MobileOverviewStrip
        v-if="settings.ticker_show_overview && feed?.overview"
        :overview="feed.overview"
        @select="overviewDrawerOpen = true"
      />

      <main class="feed-content">
        <div v-if="!feed && feedLoading" class="empty-state">
          正在加载行情...
        </div>

        <div v-else-if="feed && indexItems.length === 0 && watchGroups.length === 0" class="empty-state">
          暂无行情标的，请在桌面端添加自选并开启同步
        </div>

        <template v-else-if="feed">
          <!-- 顶部固定指数区 -->
          <section v-if="indexItems.length > 0" class="indices-section" aria-label="主要指数">
            <MobileTickerRow
              v-for="item in indexItems"
              :key="item.key"
              :item="item"
              :session="feed.session"
              :show-sparkline="showSparkline"
              :sparkline-style="settings.ticker_chart_style"
              :show-turnover-delta="settings.ticker_show_turnover_delta"
              :nearby-ma-mode="settings.ticker_nearby_ma_mode"
              :theme-key="themeKey"
              @select="openDetail($event.key, 'minute')"
            />
          </section>

          <!-- 自选分组切换栏 -->
          <div v-if="watchGroups.length > 0" class="group-tabs-bar" role="tablist" aria-label="自选分组">
            <button
              v-for="g in watchGroups"
              :key="g.name"
              type="button"
              role="tab"
              class="group-tab"
              :class="{ active: activeGroup?.name === g.name }"
              :aria-selected="activeGroup?.name === g.name"
              @click="selectGroup(g.name)"
            >
              <span>{{ g.name }}</span>
              <span class="group-tab-cnt tabular-nums">{{ resolveGroupStocks(g).length }}</span>
            </button>
          </div>

          <!-- 当前分组自选列表 -->
          <div v-if="activeGroupStocks.length > 0" class="ticker-list">
            <MobileTickerRow
              v-for="item in activeGroupStocks"
              :key="item.key"
              :item="item"
              :session="feed.session"
              :show-sparkline="showSparkline"
              :sparkline-style="settings.ticker_chart_style"
              :show-turnover-delta="settings.ticker_show_turnover_delta"
              :nearby-ma-mode="settings.ticker_nearby_ma_mode"
              :signal-mode="settings.ticker_signal_mode ?? 'active'"
              :theme-key="themeKey"
              @select="openDetail($event.key, 'minute')"
            />
          </div>
          <div v-else-if="activeGroup" class="empty-state empty-group">
            「{{ activeGroup.name }}」分组下暂无自选
          </div>
        </template>
      </main>

      <footer v-if="lastUpdatedText" class="feed-footer tabular-nums">
        更新于 {{ lastUpdatedText }}
      </footer>

      <MobileDetailDrawer
        :item="selectedItem"
        :items="detailNavItems"
        :initial-period="detailInitialPeriod"
        @select="selectedKey = $event"
        @position-updated="handleManualRefresh"
        @close="selectedKey = null"
      />

      <MobileStrategyDrawer
        :open="strategyDrawerOpen"
        :items="feed?.items ?? []"
        @open-chart="openChartFromStrategy"
        @position-updated="handleManualRefresh"
        @close="strategyDrawerOpen = false"
      />

      <MobileOverviewDrawer
        :open="overviewDrawerOpen"
        :initial-summary="feed?.overview ?? null"
        :top-n="settings.sector_top_n ?? 5"
        @close="overviewDrawerOpen = false"
      />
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

.group-tabs-bar {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 8px 12px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  -webkit-overflow-scrolling: touch;
}

.group-tabs-bar::-webkit-scrollbar {
  display: none;
}

.group-tab {
  flex: 0 0 auto;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 10px;
  border: none;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.group-tab.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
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

.spinning {
  animation: spin 0.9s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
