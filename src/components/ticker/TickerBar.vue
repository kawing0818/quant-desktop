<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';

import { useQuoteStore } from '@/stores/quote';
import { useWatchlistStore } from '@/stores/watchlist';
import { useSettingsStore } from '@/stores/settings';
import { useTickerWindowHeight } from '@/composables/useTickerWindowHeight';
import { useTickerOverview } from '@/composables/useTickerOverview';
import { useTickerTurnoverDelta } from '@/composables/useTickerTurnoverDelta';
import { useTickerNearbyMa } from '@/composables/useTickerNearbyMa';
import { formatPrice, getQuotePrecision } from '@/utils/format';
import { nextPageStart, windowItems } from '@/utils/paging';
import { buildTickerEntries, type TickerEntry } from '@/utils/tickerItems';
import TickerSparkline from './TickerSparkline.vue';
import TickerOverviewStrip from './TickerOverviewStrip.vue';

const quoteStore = useQuoteStore();
const watchlist = useWatchlistStore();
const settings = useSettingsStore();

// 行情条窗口高度跟着内容走（见 composable 注释），避免系统缩放切换后高度不匹配。
// 初始加载完成（或失败）前内容是「暂无自选」占位行，量它会把窗口先压扁再
// 弹回（启动时 40→24→39 的跳变）；ready 之前 composable 不动窗口。
const tickerContent = ref<HTMLElement | null>(null);
const heightReady = ref(false);
useTickerWindowHeight(tickerContent, { ready: heightReady });

const showOverview = computed(
  () => heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value && settings.tickerShowOverview,
);
const { summary: marketSummary } = useTickerOverview(showOverview);

const paused = ref(false);
/** 悬浮详情窗是否处于打开状态：打开期间保持轮播暂停，避免移入图表看盘时背后翻页。 */
const detailVisible = ref(false);
/** 首次建窗请求在途标记：建窗尚未广播 visible=true 前移出或拖拽也能正确取消弹出。 */
let detailRequested = false;
const page = ref(0);
let cycleTimer: ReturnType<typeof setInterval> | null = null;
let hoverTimer: ReturnType<typeof setTimeout> | null = null;
let unlistenDatasource: UnlistenFn | null = null;
let unlistenWatchlist: UnlistenFn | null = null;
let unlistenSettings: UnlistenFn | null = null;
let unlistenDetailVis: UnlistenFn | null = null;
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

/** 每屏展示几只。设置页可配，默认 2。 */
const perPage = computed(() => settings.tickerItemsPerPage);

/**
 * 透明背景是窗口级的视觉效果，而底板画在 #app 上（见 ticker.html），
 * 不在 Vue 组件里 —— 所以开关要落到 document.body 的 class 上。
 */
watch(
  () => settings.tickerTransparent,
  (v) => {
    document.body.classList.toggle('ticker-transparent', v);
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

onMounted(async () => {
  try {
    await settings.fetchSettings();
    // 主题不在这里应用：fetchSettings 填好设置表之后，store 里的解析链会把
    // `<html data-theme>` 与本窗口的原生同步一起带过去（见 stores/settings.ts）。
    settings.applyColorScheme(settings.colorScheme);
    await watchlist.fetchWatchlist();
    await quoteStore.startListening();
    startCycle();
    startDatasourceListen();
    startWatchlistListener();
    startSettingsListen();
    startDetailVisListen();
    heightReady.value = true;
  } catch (e) {
    initFailed.value = true;
    // 失败态（错误行）也是终态，按它设窗口高度没问题
    heightReady.value = true;
    console.error('[TickerBar] init failed:', e);
  }
});

onUnmounted(() => {
  clearHoverTimer();
  stopMouseTracking?.();
  clearOpenError();
  quoteStore.stopListening();
  if (cycleTimer) clearInterval(cycleTimer);
  if (unlistenDatasource) unlistenDatasource();
  if (unlistenWatchlist) unlistenWatchlist();
  if (unlistenSettings) unlistenSettings();
  if (unlistenDetailVis) unlistenDetailVis();
});

function startWatchlistListener() {
  listen('watchlist-changed', () => {
    watchlist.fetchWatchlist().catch((e) => {
      console.error('[TickerBar] watchlist-changed refresh failed:', e);
    });
  }).then((unlisten) => {
    unlistenWatchlist = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen watchlist-changed:', e);
  });
}

function startSettingsListen() {
  listen<{ key: string; value: string }>('settings-changed', (event) => {
    settings.applyRemoteSetting(event.payload.key, event.payload.value);
  }).then((unlisten) => {
    unlistenSettings = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen settings-changed:', e);
  });
}

function startDatasourceListen() {
  listen<{ datasource: string }>('datasource-changed', (event) => {
    settings.activeDatasource = event.payload.datasource;
  }).then((unlisten) => {
    unlistenDatasource = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen datasource-changed:', e);
  });
}

function startDetailVisListen() {
  listen<boolean>('ticker-detail-visibility', (event) => {
    detailVisible.value = event.payload;
    if (!event.payload) detailRequested = false;
  }).then((unlisten) => {
    unlistenDetailVis = unlisten;
  }).catch((e) => {
    console.error('[TickerBar] Failed to listen ticker-detail-visibility:', e);
  });
}

let extendedDwellUsed = false;

function startCycle() {
  if (cycleTimer) clearInterval(cycleTimer);
  cycleTimer = setInterval(() => {
    if (paused.value || detailVisible.value) return;
    // 本屏有触线（L2）标的时多停留一个轮播周期，方便余光注意到并悬停看分时，但不会永久锁死轮播
    if (hasTouchAlertOnPage.value && !extendedDwellUsed) {
      extendedDwellUsed = true;
      return;
    }
    extendedDwellUsed = false;
    page.value = nextPageStart(page.value, tickerItems.value.length, perPage.value);
  }, settings.tickerRotateSeconds * 1000);
}

watch(
  () => settings.tickerRotateSeconds,
  () => {
    if (cycleTimer) startCycle();
  },
);

/**
 * 播报列表：开启「显示指数」时主界面指数排在自选股前面一起轮播；
 * 自选股顺序取自 store 的 `tickerItems`（按 `ticker_order` 排）。
 */
const tickerItems = computed<TickerEntry[]>(() =>
  buildTickerEntries({
    showIndices: settings.tickerShowIndices,
    indexCodes: settings.indexCodes,
    indices: quoteStore.indices,
    indicesQuoteTime: quoteStore.lastIndicesUpdate,
    watchlistItems: watchlist.tickerItems,
    getQuote: (code, market) => quoteStore.getQuote(code, market),
  }),
);

watch(
  [() => tickerItems.value.length, perPage],
  () => {
    page.value = 0;
    extendedDwellUsed = false;
  },
);

const visibleItems = computed(() =>
  windowItems(tickerItems.value, page.value, perPage.value),
);

const showChart = computed(
  () => heightReady.value && settings.tickerChartEnabled,
);

const showTurnoverDelta = computed(
  () => heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value && settings.tickerShowTurnoverDelta,
);
const { getDelta } = useTickerTurnoverDelta(showTurnoverDelta, visibleItems);

const nearbyMaMode = computed(() =>
  heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value
    ? settings.tickerNearbyMaMode
    : 'off',
);
const nearbyMaThreshold = computed(() => settings.tickerNearbyMaThreshold);
const activeDatasource = computed(() => settings.activeDatasource);
const { getNearbyMa } = useTickerNearbyMa({
  mode: nearbyMaMode,
  threshold: nearbyMaThreshold,
  datasource: activeDatasource,
  visibleItems,
});

const hasTouchAlertOnPage = computed(() =>
  visibleItems.value.some((item) => getNearbyMa(item)?.level === 2),
);

function formatItemPrice(item: TickerEntry): string {
  const precision = item.kind === 'index' ? 2 : getQuotePrecision(item.code, item.price ?? undefined);
  return formatPrice(item.price, '--', precision);
}

function formatMaPrice(item: TickerEntry, value: number): string {
  const precision = item.kind === 'index' ? 2 : getQuotePrecision(item.code, item.price ?? undefined);
  return value.toFixed(precision);
}

function formatMaDistance(pct: number): string {
  if (Math.abs(pct) < 0.005) return '0.00%';
  const sign = pct > 0 ? '+' : '';
  return `${sign}${pct.toFixed(2)}%`;
}

// ── 悬停详情浮窗 ──

function clearHoverTimer() {
  if (hoverTimer) {
    clearTimeout(hoverTimer);
    hoverTimer = null;
  }
}

function onRowEnter(item: TickerEntry) {
  if (!settings.tickerHoverDetail || isDragging || initFailed.value) return;
  clearHoverTimer();
  const delay = detailVisible.value ? HOVER_SWITCH_DELAY_MS : HOVER_OPEN_DELAY_MS;
  hoverTimer = setTimeout(() => {
    hoverTimer = null;
    if (isDragging || !settings.tickerHoverDetail) return;
    detailRequested = true;
    void invoke('show_ticker_detail', {
      target: {
        kind: item.kind,
        code: item.code,
        market: item.market,
        name: item.name,
      },
    }).catch((e) => {
      detailRequested = false;
      console.warn('[TickerBar] show_ticker_detail failed:', e);
    });
  }, delay);
}

function onOverviewEnter() {
  if (!settings.tickerHoverDetail || isDragging || initFailed.value) return;
  clearHoverTimer();
  const delay = detailVisible.value ? HOVER_SWITCH_DELAY_MS : HOVER_OPEN_DELAY_MS;
  hoverTimer = setTimeout(() => {
    hoverTimer = null;
    if (isDragging || !settings.tickerHoverDetail) return;
    detailRequested = true;
    void invoke('show_ticker_detail', {
      target: {
        kind: 'overview',
        code: 'overview',
        market: 'CN',
        name: '市场概览',
      },
    }).catch((e) => {
      detailRequested = false;
      console.warn('[TickerBar] show_ticker_detail(overview) failed:', e);
    });
  }, delay);
}

function onBarEnter() {
  paused.value = true;
}

function onBarLeave() {
  paused.value = false;
  clearHoverTimer();
  if (detailVisible.value || detailRequested) {
    void invoke('schedule_hide_ticker_detail', { delayMs: HOVER_CLOSE_DELAY_MS }).catch(() => {});
  }
}

const retryHintVisible = ref(false);

// ── Dragging ──
const DRAG_THRESHOLD_PX = 6;
let isDragging = false;

function onMouseDown(e: MouseEvent) {
  if (e.button !== 0) return;
  clearHoverTimer();
  if (detailVisible.value || detailRequested) {
    detailRequested = false;
    void invoke('hide_ticker_detail_now').catch(() => {});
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
  if (event instanceof MouseEvent && (event.button !== 0 || isDragging)) return;
  if (initFailed.value) {
    if (cycleTimer) { clearInterval(cycleTimer); cycleTimer = null; }
    if (unlistenDatasource) { unlistenDatasource(); unlistenDatasource = null; }
    if (unlistenWatchlist) { unlistenWatchlist(); unlistenWatchlist = null; }
    if (unlistenSettings) { unlistenSettings(); unlistenSettings = null; }
    if (unlistenDetailVis) { unlistenDetailVis(); unlistenDetailVis = null; }
    quoteStore.stopListening();

    initFailed.value = false;
    retryHintVisible.value = true;
    heightReady.value = false;
    try {
      await settings.fetchSettings();
      settings.applyColorScheme(settings.colorScheme);
      await watchlist.fetchWatchlist();
      await quoteStore.startListening();
      startCycle();
      startDatasourceListen();
      startWatchlistListener();
      startSettingsListen();
      startDetailVisListen();
      retryHintVisible.value = false;
      heightReady.value = true;
    } catch (e) {
      initFailed.value = true;
      retryHintVisible.value = false;
      heightReady.value = true;
      console.error('[TickerBar] retry failed:', e);
    }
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
    @keydown.enter="handleClick"
    @keydown.space.prevent="handleClick"
    @mousedown="onMouseDown"
    @mouseenter="onBarEnter"
    @mouseleave="onBarLeave"
    @click="handleClick"
  >
    <div ref="tickerContent" class="ticker-content">
      <template v-if="initFailed">
        <div class="ticker-row ticker-error-row">
          <span class="ticker-error-text" :title="'点击重试'">QuantDesktop</span>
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
        <TickerOverviewStrip
          v-if="showOverview"
          :summary="marketSummary"
          :transparent="settings.tickerTransparent"
          @mouseenter="onOverviewEnter"
        />
        <template v-if="visibleItems.length > 0">
          <div
            v-for="item in visibleItems"
            :key="item.key"
            class="ticker-item"
            :class="{
              'with-chart': showChart,
              'with-ma': Boolean(getNearbyMa(item)),
              'is-transparent': settings.tickerTransparent,
            }"
            @mouseenter="onRowEnter(item)"
          >
            <div
              class="ticker-row"
              :class="{ 'with-chart': showChart, 'with-delta': showTurnoverDelta }"
            >
              <div class="ticker-text">
                <div class="ticker-name-row">
                  <span class="ticker-name">{{ item.name }}</span>
                  <span
                    v-if="showChart && showTurnoverDelta && getDelta(item)"
                    class="ticker-delta tabular-nums"
                    :class="getDelta(item)!.tone"
                  >{{ getDelta(item)!.text }}</span>
                </div>
                <span class="ticker-figures">
                  <span
                    v-if="item.price !== null"
                    class="ticker-price tabular-nums"
                    :class="item.changePct !== null && item.changePct >= 0 ? 'up' : 'down'"
                  >{{ formatItemPrice(item) }}</span>
                  <span v-else class="ticker-na">--</span>
                  <span
                    v-if="item.changePct !== null"
                    class="ticker-change tabular-nums"
                    :class="item.changePct >= 0 ? 'up' : 'down'"
                  >{{ item.changePct >= 0 ? '+' : '' }}{{ item.changePct.toFixed(2) }}%</span>
                  <span
                    v-if="!showChart && showTurnoverDelta && getDelta(item)"
                    class="ticker-delta compact-delta tabular-nums"
                    :class="getDelta(item)!.tone"
                  >{{ getDelta(item)!.text }}</span>
                </span>
              </div>
              <TickerSparkline
                v-if="showChart"
                :code="item.code"
                :market="item.market"
                :chart-style="settings.tickerChartStyle"
                :prev-close="item.prevClose"
                :price="item.price"
                :quote-time="item.quoteTime"
              />
            </div>

            <div
              v-if="getNearbyMa(item)"
              class="ticker-ma-row tabular-nums"
              :class="[
                `ma-lv-${getNearbyMa(item)!.level}`,
                `ma-${getNearbyMa(item)!.side}`,
                `ma-c-${getNearbyMa(item)!.ma.colorIndex}`,
              ]"
            >
              <span class="ma-left">
                <span class="ma-bar" aria-hidden="true" />
                <span class="ma-name">{{ getNearbyMa(item)!.ma.label }}</span>
                <span class="ma-price">{{ formatMaPrice(item, getNearbyMa(item)!.ma.value) }}</span>
              </span>
              <span class="ma-pill">
                <span class="ma-dist">{{ formatMaDistance(getNearbyMa(item)!.distancePct) }}</span>
              </span>
            </div>
          </div>
        </template>
        <div v-else-if="!showOverview" class="ticker-empty">
          {{ watchlist.items.length === 0 ? '暂无自选' : '暂未设置播报标的' }}
        </div>
      </template>
    </div>
  </div>
</template>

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
.ticker-content {
  display: flex;
  flex-direction: column;
  justify-content: center;
  padding: var(--space-1) var(--space-2);
}
.ticker-item {
  display: flex;
  flex-direction: column;
}
.ticker-item.with-chart + .ticker-item.with-chart {
  margin-top: var(--space-1);
}
/* 带均线副行时，标与标之间补一条极淡分隔线，让均线明确归属到上方那只股票 */
.ticker-item.with-ma + .ticker-item,
.ticker-item + .ticker-item.with-ma {
  margin-top: 3px;
  padding-top: 3px;
  border-top: 1px solid var(--color-border-0);
}
.ticker-item.is-transparent.with-ma + .ticker-item,
.ticker-item.is-transparent + .ticker-item.with-ma {
  border-top-color: rgba(128, 128, 128, 0.22);
}
.ticker-row {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  line-height: 1.4;
}
.ticker-row.with-chart {
  gap: var(--space-2);
}

/* ── 最近日线均线副行：左侧均线本色，右侧正红负绿 + 上/下边框（无底纹），两级分层 ── */
.ticker-ma-row {
  --ma-color: var(--color-text-secondary);
  --ma-dist-color: var(--color-text-tertiary);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  margin-top: 1px;
  padding: 1px 0;
  font-size: 9.5px;
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}

/* 左侧均线本色槽（与 K 线主图 / 分时图 lineColors 顺序一致：MA5/10/20/60/120） */
.ticker-ma-row.ma-c-0 { --ma-color: var(--color-ma-5); }
.ticker-ma-row.ma-c-1 { --ma-color: var(--color-ma-10); }
.ticker-ma-row.ma-c-2 { --ma-color: var(--color-ma-20); }
.ticker-ma-row.ma-c-3 { --ma-color: var(--color-ma-60); }
.ticker-ma-row.ma-c-4 { --ma-color: var(--color-ma-120); }

/* 右侧乖离率沿用股票涨跌语义色：线上为正（--color-up）、线下为负（--color-down） */
.ticker-ma-row.ma-resistance {
  --ma-dist-color: var(--color-down);
}
.ticker-ma-row.ma-support {
  --ma-dist-color: var(--color-up);
}

.ma-left {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  color: var(--color-text-secondary);
}
.ma-bar {
  width: 2.5px;
  height: 9px;
  border-radius: 1px;
  background: var(--ma-color);
  flex-shrink: 0;
}
.ma-name {
  color: var(--ma-color);
  font-weight: var(--font-weight-medium);
}

.ma-pill {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  flex-shrink: 0;
  padding: 1px 2px;
  background: transparent;
  color: var(--ma-dist-color);
  line-height: 13px;
  transition: color var(--transition-fast), border-color var(--transition-fast), opacity var(--transition-fast);
}

/* L1（常规，未触线）：柔和均线色 + 常规字重 + 1px 虚线上/下边框（线下上边、线上底边） */
.ticker-ma-row.ma-lv-1 .ma-bar {
  opacity: 0.52;
}
.ticker-ma-row.ma-lv-1 .ma-name {
  opacity: 0.78;
}
.ticker-ma-row.ma-lv-1 .ma-price {
  color: var(--color-text-secondary);
}
.ticker-ma-row.ma-lv-1 .ma-pill {
  opacity: 0.78;
}
.ticker-ma-row.ma-lv-1.ma-resistance .ma-pill {
  border-top: 1px dashed var(--ma-dist-color);
}
.ticker-ma-row.ma-lv-1.ma-support .ma-pill {
  border-bottom: 1px dashed var(--ma-dist-color);
}

/* L2（触线，阈值半值内）：满饱和均线本色 + 主色半粗均线价 + 2px 实线上/下边框加粗数字（无底纹） */
.ticker-ma-row.ma-lv-2 .ma-name,
.ticker-ma-row.ma-lv-2 .ma-price {
  font-weight: var(--font-weight-semibold);
}
.ticker-ma-row.ma-lv-2 .ma-price {
  color: var(--color-text-primary);
}
.ticker-ma-row.ma-lv-2 .ma-pill {
  font-weight: var(--font-weight-bold);
}
.ticker-ma-row.ma-lv-2.ma-resistance .ma-pill {
  padding: 1px 2px 0;
  border-top: 2px solid var(--ma-dist-color);
}
.ticker-ma-row.ma-lv-2.ma-support .ma-pill {
  padding: 0 2px 1px;
  border-bottom: 2px solid var(--ma-dist-color);
}
.ticker-text {
  display: contents;
}
.ticker-name-row {
  display: contents;
}
.ticker-row.with-chart .ticker-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  flex: 1;
  min-width: 0;
}
.ticker-row.with-chart .ticker-name-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 4px;
  width: 100%;
  min-width: 0;
}
.ticker-delta {
  flex-shrink: 0;
  font-size: 10px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
  text-align: right;
  white-space: nowrap;
}
.ticker-delta.compact-delta {
  min-width: 36px;
}
.ticker-row.with-delta:not(.with-chart) .ticker-change {
  width: 42px;
}
.ticker-figures {
  display: flex;
  align-items: baseline;
  gap: var(--space-1);
  flex-shrink: 0;
}
.ticker-name {
  flex: 1;
  min-width: 0;
  color: var(--color-text-primary);
  font-size: var(--text-xs);
  font-weight: var(--font-weight-medium);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.ticker-row.with-chart .ticker-name {
  flex: 0 1 auto;
  line-height: 1.3;
}
.ticker-price {
  flex-shrink: 0;
  font-weight: var(--font-weight-semibold);
  font-size: var(--text-xs);
  font-family: var(--font-mono);
  text-align: right;
  color: var(--color-text-primary);
}
.ticker-na {
  flex-shrink: 0;
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  font-family: var(--font-mono);
  text-align: right;
}
.ticker-change {
  flex-shrink: 0;
  font-size: var(--text-xs);
  font-family: var(--font-mono);
  width: 48px;
  text-align: right;
}
.ticker-row.with-chart .ticker-figures {
  width: 100%;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-1);
}
.ticker-row.with-chart .ticker-price {
  width: auto;
  font-size: var(--text-sm);
  line-height: 1.3;
}
.ticker-row.with-chart .ticker-change {
  width: auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0 3px;
  border-radius: var(--radius-sm);
  font-size: 10px;
  line-height: 14px;
  font-weight: var(--font-weight-semibold);
}
.ticker-row.with-chart .ticker-change.up {
  background: var(--color-up-bg);
}
.ticker-row.with-chart .ticker-change.down {
  background: var(--color-down-bg);
}
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.ticker-empty {
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  text-align: center;
  width: 100%;
}
.ticker-error-row {
  justify-content: center;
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
