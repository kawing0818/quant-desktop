<script setup lang="ts">
import TopBar from './TopBar.vue';
import IndexBar from '@/components/index/IndexBar.vue';
import MarketOverviewPanel from '@/components/market/MarketOverviewPanel.vue';
import WatchlistTable from '@/components/watchlist/WatchlistTable.vue';
import StatusBar from './StatusBar.vue';
import { defineAsyncComponent, nextTick, onMounted, onUnmounted, provide, ref } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { useSettingsStore } from '@/stores/settings';
import { CircleAlert, RefreshCw, TriangleAlert } from '@lucide/vue';
import { prefetchWhenIdle } from '@/utils/prefetch';
import { CLEAR_INDEX_DETAIL_KEY, OPEN_STRATEGY_PAGE_KEY, type OpenStrategyTarget } from '@/utils/keys';
import SettingsFallback from '@/components/settings/SettingsFallback.vue';

// 设置页低频、体量大（NModal/NSelect/NSwitch 等只有它用），不进首屏。
// 空闲预取后，托盘「设置」或状态栏入口点开时一般已经就绪。
// 它替换掉整块看盘界面，所以加载中/失败都必须有可见占位，不能白屏。
const loadSettingsPage = () => import('@/components/settings/SettingsPage.vue');
const SettingsPage = defineAsyncComponent({
  loader: loadSettingsPage,
  loadingComponent: SettingsFallback,
  errorComponent: SettingsFallback,
  delay: 150,
  timeout: 15000,
  onError(_error, retry, fail, attempts) {
    // chunk 加载偶发失败时先自动重试两次，仍失败才落到错误占位
    if (attempts <= 2) retry();
    else fail();
  },
});

// 策略分析工作台同样采用异步懒加载，避免拖累首屏渲染。
const loadStrategyPage = () => import('@/components/strategy/StrategyPage.vue');
const StrategyPage = defineAsyncComponent({
  loader: loadStrategyPage,
  loadingComponent: SettingsFallback,
  errorComponent: SettingsFallback,
  delay: 150,
  timeout: 15000,
  onError(_error, retry, fail, attempts) {
    if (attempts <= 2) retry();
    else fail();
  },
});

const settings = useSettingsStore();

/**
 * 设置页用 v-if 而不是 v-show 覆盖看盘界面。
 *
 * 两个后果都是想要的：
 * - 设置期间看盘界面的轮询全部停掉（MarketOverviewPanel 卸载即 stopRefresh），
 *   改配置时不会有行情刷新在背后抢 IPC；
 * - 返回看盘时自选表重建，`defaultSortOrder` 这类只在挂载时生效的初值会按新
 *   设置重新应用 —— 否则改完默认排序得重启应用才看得到效果。
 */
const showSettings = ref(false);
const showStrategy = ref(false);
const strategyTarget = ref<OpenStrategyTarget | null>(null);
const watchlistTableRef = ref<InstanceType<typeof WatchlistTable> | null>(null);

function openStrategyPage(target?: OpenStrategyTarget) {
  showSettings.value = false;
  strategyTarget.value = target ?? null;
  showStrategy.value = true;
}

function openSettingsPage() {
  showStrategy.value = false;
  showSettings.value = true;
}

async function openStockDetailInWatchlist(target: { code: string; market: string }) {
  showSettings.value = false;
  showStrategy.value = false;
  await nextTick();
  watchlistTableRef.value?.selectByCode(target.code, target.market);
}

async function openPositionEditor(target: { code: string; market: string; name: string }) {
  showSettings.value = false;
  showStrategy.value = false;
  await nextTick();
  watchlistTableRef.value?.openPositionByCode(target.code, target.market, target.name);
}

const clearIndexDetailFn = ref<(() => void) | null>(null);
const clearStockDetailFn = ref<(() => void) | null>(null);

provide(CLEAR_INDEX_DETAIL_KEY, {
  registerClearIndexFn: (fn: () => void) => { clearIndexDetailFn.value = fn; },
  clearIndexDetail: () => { clearIndexDetailFn.value?.(); },
  registerClearStockFn: (fn: () => void) => { clearStockDetailFn.value = fn; },
  clearStockDetail: () => { clearStockDetailFn.value?.(); },
});

provide(OPEN_STRATEGY_PAGE_KEY, openStrategyPage);

/**
 * 托盘的「设置」菜单项：主窗口可能是隐藏的，由 Rust 侧先恢复窗口再发这个
 * 事件。webview 是常驻的(隐藏不等于卸载)，所以这里的监听从挂载起就能收到。
 */
let unlistenOpenSettings: UnlistenFn | null = null;
let unlistenOpenStrategy: UnlistenFn | null = null;
let unlistenOpenStockDetail: UnlistenFn | null = null;
let unlistenOpenPosition: UnlistenFn | null = null;

onMounted(async () => {
  prefetchWhenIdle(loadSettingsPage);
  prefetchWhenIdle(loadStrategyPage);
  try {
    unlistenOpenSettings = await listen('open-settings', () => {
      openSettingsPage();
    });
  } catch (e) {
    console.error('[AppLayout] Failed to listen open-settings:', e);
  }
  try {
    unlistenOpenStrategy = await listen<OpenStrategyTarget>('open-strategy', (event) => {
      openStrategyPage(event.payload);
    });
  } catch (e) {
    console.error('[AppLayout] Failed to listen open-strategy:', e);
  }
  try {
    unlistenOpenStockDetail = await listen<{ code: string; market: string }>(
      'open-stock-detail',
      (event) => {
        void openStockDetailInWatchlist(event.payload);
      },
    );
  } catch (e) {
    console.error('[AppLayout] Failed to listen open-stock-detail:', e);
  }
  try {
    unlistenOpenPosition = await listen<{ code: string; market: string; name: string }>(
      'open-position-editor',
      (event) => {
        void openPositionEditor(event.payload);
      },
    );
  } catch (e) {
    console.error('[AppLayout] Failed to listen open-position-editor:', e);
  }
});

onUnmounted(() => {
  if (unlistenOpenSettings) unlistenOpenSettings();
  if (unlistenOpenStrategy) unlistenOpenStrategy();
  if (unlistenOpenStockDetail) unlistenOpenStockDetail();
  if (unlistenOpenPosition) unlistenOpenPosition();
});

defineProps<{
  initError?: string | null;
  initReady?: boolean;
  quoteError?: string | null;
  appError?: string | null;
}>();

defineEmits<{
  retry: [];
  dismissAppError: [];
}>();
</script>

<template>
  <div class="app-layout">
    <!-- Global init error banner -->
    <div v-if="initError" class="error-banner" role="alert">
      <div class="error-banner-content">
        <CircleAlert class="error-icon" :size="14" aria-hidden="true" />
        <span class="error-text">{{ initError }}</span>
        <button class="error-retry-btn" @click="$emit('retry')" aria-label="重新加载应用">
          <RefreshCw :size="12" aria-hidden="true" />
          重试
        </button>
      </div>
    </div>

    <!-- Global child component error boundary (non-blocking) -->
    <div v-else-if="appError && initReady" class="warning-banner" role="alert">
      <div class="warning-banner-content">
        <TriangleAlert class="warning-icon" :size="13" aria-hidden="true" />
        <span class="warning-text">{{ appError }}</span>
        <button class="error-dismiss-btn" @click="$emit('dismissAppError')" aria-label="关闭">✕</button>
      </div>
    </div>

    <!-- Quote listener error (non-blocking warning) -->
    <div v-else-if="quoteError && initReady" class="warning-banner" role="alert">
      <div class="warning-banner-content">
        <TriangleAlert class="warning-icon" :size="13" aria-hidden="true" />
        <span class="warning-text">行情数据连接异常，部分数据可能不是最新</span>
      </div>
    </div>

    <SettingsPage v-if="showSettings" @close="showSettings = false" />
    <StrategyPage
      v-else-if="showStrategy"
      :initial-target="strategyTarget"
      @close="showStrategy = false"
    />

    <template v-else>
      <TopBar @open-strategy="openStrategyPage()" />
      <IndexBar />
      <MarketOverviewPanel v-if="settings.marketOverviewVisible" />
      <main class="main-content">
        <WatchlistTable ref="watchlistTableRef" />
      </main>
    </template>
    <StatusBar :settings-open="showSettings" @open-settings="openSettingsPage" />
  </div>
</template>

<style scoped>
.app-layout {
  display: flex;
  flex-direction: column;
  height: 100vh;
  background: var(--color-surface-0);
}

.main-content {
  flex: 1;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

/* --- Error banner (blocking) --- */
.error-banner {
  background: var(--color-warning-bg);
  border-bottom: 1px solid var(--color-warning-border);
  flex-shrink: 0;
}
.error-banner-content {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 12px;
  max-width: 100%;
}
.error-icon {
  color: var(--color-warning);
  flex-shrink: 0;
}
.error-text {
  flex: 1;
  min-width: 0;
  font-size: var(--text-xs);
  color: var(--color-warning);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.error-retry-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex-shrink: 0;
  padding: 2px 8px;
  border: 1px solid var(--color-warning-border);
  border-radius: var(--radius-sm);
  background: var(--color-warning-bg);
  color: var(--color-warning);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
  transition: background var(--transition-fast);
}
.error-retry-btn:hover {
  filter: brightness(1.2);
}

/* --- Warning banner (non-blocking, quote error) --- */
.warning-banner {
  background: var(--color-warning-bg);
  border-bottom: 1px solid var(--color-warning-border);
  flex-shrink: 0;
  opacity: 0.7;
}
.warning-banner-content {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 4px 12px;
}
.warning-icon {
  color: var(--color-warning);
  flex-shrink: 0;
}
.warning-text {
  font-size: 11px;
  color: var(--color-warning);
}
.error-dismiss-btn {
  flex-shrink: 0;
  background: none;
  border: none;
  color: var(--color-warning);
  font-size: 12px;
  cursor: pointer;
  padding: 2px 4px;
  line-height: 1;
  opacity: 0.6;
  transition: opacity var(--transition-fast);
}
.error-dismiss-btn:hover {
  opacity: 1;
}
</style>
