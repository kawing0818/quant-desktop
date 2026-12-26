<script setup lang="ts">
import { computed, defineAsyncComponent, nextTick, onMounted, onUnmounted, provide, ref } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { CircleAlert, RefreshCw, TriangleAlert } from '@lucide/vue';
import { useMarketStore } from '@/stores/market';
import { useStrategyStore } from '@/stores/strategy';
import { prefetchWhenIdle } from '@/utils/prefetch';
import {
  CLEAR_INDEX_DETAIL_KEY,
  type DesktopWorkspace,
  type OpenStrategyTarget,
  type SettingsSectionKey,
} from '@/utils/keys';
import IconRail from './IconRail.vue';
import TopBar from './TopBar.vue';
import WatchlistTable from '@/components/watchlist/WatchlistTable.vue';
import SettingsFallback from '@/components/settings/SettingsFallback.vue';

// 设置页低频、体量大（NModal/NSelect/NSwitch 等只有它用），不进首屏。
// 空闲预取后，托盘「设置」或侧栏入口点开时一般已经就绪。
const loadSettingsPage = () => import('@/components/settings/SettingsPage.vue');
const SettingsPage = defineAsyncComponent({
  loader: loadSettingsPage,
  loadingComponent: SettingsFallback,
  errorComponent: SettingsFallback,
  delay: 150,
  timeout: 15000,
  onError(_error, retry, fail, attempts) {
    if (attempts <= 2) retry();
    else fail();
  },
});

const StrategyWorkspace = defineAsyncComponent(
  () => import('@/components/strategy/StrategyWorkspace.vue'),
);
const MarketWorkspace = defineAsyncComponent(
  () => import('@/components/market/MarketWorkspace.vue'),
);

const market = useMarketStore();
const strategy = useStrategyStore();

const activeWorkspace = ref<DesktopWorkspace>('watch');
const prevWorkspace = ref<Exclude<DesktopWorkspace, 'settings'>>('watch');
const settingsInitialSection = ref<SettingsSectionKey | undefined>(undefined);

const watchlistTableRef = ref<InstanceType<typeof WatchlistTable> | null>(null);

const hasUnreadSignals = computed(() => strategy.hasPendingAction);

// 顶栏始终常驻，持续轮询市场概览让「市场脉搏」胶囊与市场全景保持实时数据。
onMounted(() => {
  void market.startRefresh();
});

function selectWorkspace(ws: Exclude<DesktopWorkspace, 'settings'>) {
  clearIndexDetailFn.value?.();
  activeWorkspace.value = ws;
}

function openSettingsPage(section?: SettingsSectionKey) {
  clearIndexDetailFn.value?.();
  if (activeWorkspace.value !== 'settings') {
    prevWorkspace.value = activeWorkspace.value;
  }
  settingsInitialSection.value = section;
  activeWorkspace.value = 'settings';
}

function closeSettingsPage() {
  activeWorkspace.value = prevWorkspace.value;
}

async function openQuickSearch() {
  if (activeWorkspace.value === 'settings') {
    activeWorkspace.value = 'watch';
    await nextTick();
  }
  watchlistTableRef.value?.openAddDialog();
}

async function openStockDetailInWatchlist(target: { code: string; market: string; name?: string }) {
  activeWorkspace.value = 'watch';
  await nextTick();
  watchlistTableRef.value?.selectByCode(target.code, target.market, target.name);
}

/** 行情条「打开 V14 策略驾驶舱」直接切入策略工作区。 */
function openStrategyWorkspace() {
  clearIndexDetailFn.value?.();
  activeWorkspace.value = 'strategy';
}

async function openPositionEditor(target: { code: string; market: string; name: string }) {
  activeWorkspace.value = 'watch';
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

function onGlobalKeydown(e: KeyboardEvent) {
  if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    void openQuickSearch();
  }
}

let unlistenOpenSettings: UnlistenFn | null = null;
let unlistenOpenStrategy: UnlistenFn | null = null;
let unlistenOpenStockDetail: UnlistenFn | null = null;
let unlistenOpenPosition: UnlistenFn | null = null;

onMounted(async () => {
  prefetchWhenIdle(loadSettingsPage);
  window.addEventListener('keydown', onGlobalKeydown);
  try {
    unlistenOpenSettings = await listen('open-settings', () => {
      openSettingsPage();
    });
  } catch (e) {
    console.error('[AppLayout] Failed to listen open-settings:', e);
  }
  try {
    unlistenOpenStrategy = await listen<OpenStrategyTarget>('open-strategy', () => {
      openStrategyWorkspace();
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
  window.removeEventListener('keydown', onGlobalKeydown);
  market.stopRefresh();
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

    <!-- 14:35 V14 调仓日轻提醒横幅（仅在今日有行动指令或持仓突雷时出现） -->
    <div v-else-if="strategy.actionReminder && initReady" class="warning-banner" role="status">
      <div class="warning-banner-content">
        <TriangleAlert class="warning-icon" :size="13" aria-hidden="true" />
        <span class="warning-text" style="flex:1">
          V14 调仓提醒（建议 14:40–14:50 下单）：{{ strategy.actionReminder.headline }}
        </span>
        <button class="error-retry-btn" @click="openStrategyWorkspace(); strategy.dismissReminder()">
          去查看指令
        </button>
        <button class="error-dismiss-btn" @click="strategy.dismissReminder()" aria-label="关闭">✕</button>
      </div>
    </div>

    <div class="app-shell">
      <IconRail
        :active-workspace="activeWorkspace"
        :has-unread-signals="hasUnreadSignals"
        @select="selectWorkspace"
        @open-settings="openSettingsPage"
      />

      <div class="shell-main">
        <TopBar
          :active-workspace="activeWorkspace"
          @open-market="selectWorkspace('market')"
          @open-strategy="selectWorkspace('strategy')"
          @open-search="openQuickSearch"
        />

        <div class="workspace-stage">
          <main
            class="workspace-pane"
            :class="{ parked: activeWorkspace !== 'watch' }"
            :inert="activeWorkspace !== 'watch'"
          >
            <WatchlistTable ref="watchlistTableRef" @open-strategy="openStrategyWorkspace" />
          </main>

          <MarketWorkspace
            v-if="activeWorkspace === 'market'"
            class="workspace-pane"
            @open-strategy="openStrategyWorkspace"
          />

          <StrategyWorkspace
            v-if="activeWorkspace === 'strategy'"
            class="workspace-pane"
            @open-stock="openStockDetailInWatchlist"
          />

          <SettingsPage
            v-if="activeWorkspace === 'settings'"
            class="workspace-pane"
            :initial-section="settingsInitialSection"
            @close="closeSettingsPage"
          />
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.app-layout {
  display: flex;
  flex-direction: column;
  height: 100vh;
  background: var(--color-surface-0);
  overflow: hidden;
}

.app-shell {
  flex: 1;
  min-height: 0;
  display: flex;
  overflow: hidden;
}

.shell-main {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  position: relative;
}

.workspace-stage {
  flex: 1;
  min-height: 0;
  position: relative;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.workspace-pane {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

/* 保留自选表位置与图表尺寸，避免切走再切回时分时图在零尺寸画布上重绘。 */
.parked {
  position: absolute;
  inset: 0;
  visibility: hidden;
  pointer-events: none;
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
