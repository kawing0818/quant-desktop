<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';

import { useQuoteStore } from '@/stores/quote';
import { useWatchlistStore } from '@/stores/watchlist';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import { useTickerWindowHeight } from '@/composables/useTickerWindowHeight';
import { useTickerOverview } from '@/composables/useTickerOverview';
import { useTickerTurnoverDelta } from '@/composables/useTickerTurnoverDelta';
import { useTickerNearbyMa } from '@/composables/useTickerNearbyMa';
import { formatPrice, getQuotePrecision } from '@/utils/format';
import { formatTickerSignal, type TickerSignalDisplay } from '@/utils/strategyFormat';
import {
  buildTickerIndexEntries,
  buildTickerStockEntries,
  type TickerEntry,
} from '@/utils/tickerItems';
import { computeCappedListHeight } from '@/utils/tickerScroll';
import { SPARKLINE_CANVAS_HEIGHT, SPARKLINE_CANVAS_WIDTH } from '@/utils/tickerSparkline';
import TickerSparkline from './TickerSparkline.vue';
import TickerOverviewStrip from './TickerOverviewStrip.vue';

const quoteStore = useQuoteStore();
const watchlist = useWatchlistStore();
const settings = useSettingsStore();
const strategyStore = useStrategyStore();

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

/** 悬浮详情窗是否处于打开状态：已开时缩短切换标的重绘防抖。 */
const detailVisible = ref(false);
/** 首次建窗请求在途标记：建窗尚未广播 visible=true 前移出或拖拽也能正确取消弹出。 */
let detailRequested = false;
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

/** 自选区一屏最多展示几只，超出后可滚动。设置页可配，默认 2。 */
const maxVisibleStocks = computed(() => settings.tickerItemsPerPage);

const sparklinePlaceholderStyle = {
  width: `${SPARKLINE_CANVAS_WIDTH}px`,
  height: `${SPARKLINE_CANVAS_HEIGHT}px`,
};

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

// ── 分组选择（独立于主界面，记住上次选中的分组） ──

const activeGroupId = ref(0);
const groupTabsEl = ref<HTMLElement | null>(null);

function resolveInitialGroupId(): number {
  const saved = settings.tickerActiveGroupId;
  if (saved !== null && watchlist.groups.some((g) => g.id === saved)) {
    return saved;
  }
  if (watchlist.groups.some((g) => g.id === watchlist.defaultGroupId)) {
    return watchlist.defaultGroupId;
  }
  return watchlist.groups[0]?.id ?? 0;
}

watch(
  [() => watchlist.groups.map((g) => g.id).join(','), () => settings.tickerActiveGroupId],
  () => {
    if (
      activeGroupId.value === 0 ||
      !watchlist.groups.some((g) => g.id === activeGroupId.value)
    ) {
      activeGroupId.value = resolveInitialGroupId();
    }
    void nextTick(scrollActiveGroupTabIntoView);
  },
  { immediate: true },
);

function scrollActiveGroupTabIntoView() {
  const container = groupTabsEl.value;
  if (!container) return;
  const active = container.querySelector<HTMLElement>('.ticker-group-tab.active');
  if (!active) return;
  const cRect = container.getBoundingClientRect();
  const tRect = active.getBoundingClientRect();
  if (tRect.left < cRect.left) {
    container.scrollLeft += tRect.left - cRect.left - 4;
  } else if (tRect.right > cRect.right) {
    container.scrollLeft += tRect.right - cRect.right + 4;
  }
}

function selectGroup(groupId: number) {
  if (activeGroupId.value === groupId) return;
  clearHoverTimer();
  activeGroupId.value = groupId;
  if (stockListEl.value) {
    stockListEl.value.scrollTop = 0;
  }
  void settings.setTickerActiveGroupId(groupId);
  void nextTick(() => {
    scrollActiveGroupTabIntoView();
    updateStockListCap();
    rebuildVisibilityObserver();
  });
}

function onGroupTabsWheel(e: WheelEvent) {
  const el = groupTabsEl.value;
  if (!el || el.scrollWidth <= el.clientWidth) return;
  const delta = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
  if (delta === 0) return;
  const next = Math.max(0, Math.min(el.scrollWidth - el.clientWidth, el.scrollLeft + delta));
  if (next === el.scrollLeft) return;
  e.preventDefault();
  el.scrollLeft = next;
}

// ── 顶部固定指数 + 当前分组自选 ──

const indexEntries = computed<TickerEntry[]>(() =>
  buildTickerIndexEntries({
    showIndices: settings.tickerShowIndices,
    indexCodes: settings.indexCodes,
    indices: quoteStore.indices,
    indicesQuoteTime: quoteStore.lastIndicesUpdate,
  }),
);

const stockEntries = computed<TickerEntry[]>(() =>
  buildTickerStockEntries({
    watchlistItems: watchlist.itemsOfGroup(activeGroupId.value),
    getQuote: (code, market) => quoteStore.getQuote(code, market),
    excludeIndexCodes: indexEntries.value.map((e) => e.code),
  }),
);

const isStockOverflowing = computed(
  () => stockEntries.value.length > maxVisibleStocks.value,
);

// ── 自选滚动区高度封顶 ──

const stockListEl = ref<HTMLElement | null>(null);
const stockInnerEl = ref<HTMLElement | null>(null);
const stockListMaxHeight = ref<number | null>(null);
let stockInnerObserver: ResizeObserver | null = null;

function updateStockListCap() {
  const inner = stockInnerEl.value;
  if (!inner) {
    stockListMaxHeight.value = null;
    return;
  }
  const items = inner.querySelectorAll<HTMLElement>(':scope > .ticker-item');
  const bottoms: number[] = [];
  items.forEach((el) => {
    bottoms.push(el.offsetTop + el.offsetHeight);
  });
  stockListMaxHeight.value = computeCappedListHeight(bottoms, maxVisibleStocks.value);
}

const stockListStyle = computed(() =>
  stockListMaxHeight.value !== null
    ? { maxHeight: `${stockListMaxHeight.value}px` }
    : undefined,
);

// ── 视口按需拉取（防长分组并发风暴） ──

const observedStockKeys = ref<Set<string>>(new Set());
let visibilityObserver: IntersectionObserver | null = null;

function rebuildVisibilityObserver() {
  visibilityObserver?.disconnect();
  visibilityObserver = null;

  const root = stockListEl.value;
  const inner = stockInnerEl.value;
  if (!root || !inner || typeof IntersectionObserver === 'undefined') {
    observedStockKeys.value = new Set(stockEntries.value.map((e) => e.key));
    return;
  }

  const nextVisible = new Set<string>();
  const initialCount = Math.min(stockEntries.value.length, maxVisibleStocks.value + 2);
  for (let i = 0; i < initialCount; i++) {
    nextVisible.add(stockEntries.value[i].key);
  }
  observedStockKeys.value = nextVisible;

  visibilityObserver = new IntersectionObserver(
    (entries) => {
      const updated = new Set(observedStockKeys.value);
      let changed = false;
      for (const entry of entries) {
        const key = (entry.target as HTMLElement).dataset.tickerKey;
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
      if (changed) {
        observedStockKeys.value = updated;
      }
    },
    { root, rootMargin: '60px 0px', threshold: 0 },
  );

  inner.querySelectorAll<HTMLElement>(':scope > .ticker-item[data-ticker-key]').forEach((el) => {
    visibilityObserver?.observe(el);
  });
}

function isStockActive(key: string): boolean {
  if (observedStockKeys.value.size === 0) return true;
  return observedStockKeys.value.has(key);
}

const activeEntries = computed<TickerEntry[]>(() => [
  ...indexEntries.value,
  ...stockEntries.value.filter((item) => isStockActive(item.key)),
]);

const showChart = computed(
  () => heightReady.value && settings.tickerChartEnabled,
);

const showTurnoverDelta = computed(
  () => heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value && settings.tickerShowTurnoverDelta,
);
const { getDelta } = useTickerTurnoverDelta(showTurnoverDelta, activeEntries);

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
  visibleItems: activeEntries,
});

const signalMode = computed(() =>
  heightReady.value && !initFailed.value && !retryHintVisible.value && !openError.value
    ? settings.tickerSignalMode
    : 'off',
);

function getTickerSignal(item: TickerEntry): TickerSignalDisplay | null {
  if (item.kind !== 'stock' || signalMode.value === 'off') return null;
  const sig = strategyStore.getSignal(item.code, item.market);
  return formatTickerSignal(sig, signalMode.value);
}

watch(
  [
    () => stockEntries.value.map((e) => e.key).join(','),
    maxVisibleStocks,
    showChart,
    nearbyMaMode,
    signalMode,
    () => strategyStore.liveSignals,
    showTurnoverDelta,
    heightReady,
  ],
  async () => {
    await nextTick();
    updateStockListCap();
    rebuildVisibilityObserver();
  },
);

watch(stockInnerEl, (el) => {
  stockInnerObserver?.disconnect();
  stockInnerObserver = null;
  if (el && typeof ResizeObserver !== 'undefined') {
    stockInnerObserver = new ResizeObserver(() => updateStockListCap());
    stockInnerObserver.observe(el);
    void nextTick(updateStockListCap);
  }
});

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

// ── 生命周期与事件监听 ──

onMounted(async () => {
  try {
    await settings.fetchSettings();
    // 主题不在这里应用：fetchSettings 填好设置表之后，store 里的解析链会把
    // `<html data-theme>` 与本窗口的原生同步一起带过去（见 stores/settings.ts）。
    settings.applyColorScheme(settings.colorScheme);
    await watchlist.fetchWatchlist();
    activeGroupId.value = resolveInitialGroupId();
    await quoteStore.startListening();
    await strategyStore.startListening({ full: false });
    startDatasourceListen();
    startWatchlistListener();
    startSettingsListen();
    startDetailVisListen();
    await nextTick();
    updateStockListCap();
    rebuildVisibilityObserver();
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
  stockInnerObserver?.disconnect();
  stockInnerObserver = null;
  visibilityObserver?.disconnect();
  visibilityObserver = null;
  quoteStore.stopListening();
  strategyStore.stopListening();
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

function onBarLeave() {
  clearHoverTimer();
  if (detailVisible.value || detailRequested) {
    void invoke('schedule_hide_ticker_detail', { delayMs: HOVER_CLOSE_DELAY_MS }).catch(() => {});
  }
}

function onStockListScroll() {
  clearHoverTimer();
}

const retryHintVisible = ref(false);

// ── Dragging ──
const DRAG_THRESHOLD_PX = 6;
let isDragging = false;
let isScrollbarInteraction = false;

function isPointerOnStockScrollbar(e: MouseEvent): boolean {
  const el = stockListEl.value;
  if (!el || el.scrollHeight <= el.clientHeight) return false;
  const rect = el.getBoundingClientRect();
  return (
    e.clientY >= rect.top &&
    e.clientY <= rect.bottom &&
    e.clientX >= rect.left + el.clientWidth &&
    e.clientX <= rect.right
  );
}

function onMouseDown(e: MouseEvent) {
  if (e.button !== 0) return;
  clearHoverTimer();
  if (detailVisible.value || detailRequested) {
    detailRequested = false;
    void invoke('hide_ticker_detail_now').catch(() => {});
  }
  if (isPointerOnStockScrollbar(e)) {
    isScrollbarInteraction = true;
    const clearScrollbar = () => {
      // click 事件在 mouseup 后同步派发，留到下一帧清理以拦住误唤醒主界面
      setTimeout(() => { isScrollbarInteraction = false; }, 0);
      document.removeEventListener('mouseup', clearScrollbar);
      window.removeEventListener('blur', clearScrollbar);
    };
    document.addEventListener('mouseup', clearScrollbar);
    window.addEventListener('blur', clearScrollbar);
    return;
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
  if (event instanceof MouseEvent && (event.button !== 0 || isDragging || isScrollbarInteraction)) return;
  if (initFailed.value) {
    if (unlistenDatasource) { unlistenDatasource(); unlistenDatasource = null; }
    if (unlistenWatchlist) { unlistenWatchlist(); unlistenWatchlist = null; }
    if (unlistenSettings) { unlistenSettings(); unlistenSettings = null; }
    if (unlistenDetailVis) { unlistenDetailVis(); unlistenDetailVis = null; }
    quoteStore.stopListening();
    strategyStore.stopListening();

    initFailed.value = false;
    retryHintVisible.value = true;
    heightReady.value = false;
    try {
      await settings.fetchSettings();
      settings.applyColorScheme(settings.colorScheme);
      await watchlist.fetchWatchlist();
      activeGroupId.value = resolveInitialGroupId();
      await quoteStore.startListening();
      await strategyStore.startListening({ full: false });
      startDatasourceListen();
      startWatchlistListener();
      startSettingsListen();
      startDetailVisListen();
      retryHintVisible.value = false;
      await nextTick();
      updateStockListCap();
      rebuildVisibilityObserver();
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

        <!-- 顶部固定指数区 -->
        <div
          v-if="indexEntries.length > 0"
          class="ticker-indices"
          :class="{
            'is-transparent': settings.tickerTransparent,
            'has-following': watchlist.groups.length > 0,
          }"
        >
          <div
            v-for="item in indexEntries"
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
        </div>

        <!-- 自选分组切换栏 -->
        <div
          v-if="watchlist.groups.length > 0"
          class="ticker-group-bar"
          :class="{ 'is-transparent': settings.tickerTransparent }"
          @mouseenter="clearHoverTimer"
        >
          <div
            ref="groupTabsEl"
            class="ticker-group-tabs"
            role="tablist"
            aria-label="切换自选分组"
            @wheel="onGroupTabsWheel"
          >
            <button
              v-for="g in watchlist.groups"
              :key="g.id"
              type="button"
              role="tab"
              class="ticker-group-tab"
              :class="{ active: activeGroupId === g.id }"
              :aria-selected="activeGroupId === g.id"
              @mousedown.stop
              @click.stop="selectGroup(g.id)"
            >{{ g.name }}</button>
          </div>
          <span
            v-if="stockEntries.length > 0"
            class="ticker-group-count tabular-nums"
            :title="isStockOverflowing ? `共 ${stockEntries.length} 只，可上下滚动` : `共 ${stockEntries.length} 只`"
          >{{ stockEntries.length }}</span>
        </div>

        <!-- 自选列表区（按条数封顶高度，超出手动滚动） -->
        <div
          v-if="stockEntries.length > 0"
          ref="stockListEl"
          class="ticker-stock-list"
          :class="{
            'is-scrollable': isStockOverflowing,
            'is-transparent': settings.tickerTransparent,
          }"
          :style="stockListStyle"
          @scroll.passive="onStockListScroll"
        >
          <div ref="stockInnerEl" class="ticker-stock-inner">
            <div
              v-for="item in stockEntries"
              :key="item.key"
              :data-ticker-key="item.key"
              class="ticker-item"
              :class="{
                'with-chart': showChart,
                'with-ma': Boolean(getNearbyMa(item) || getTickerSignal(item)),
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
                  v-if="showChart && isStockActive(item.key)"
                  :code="item.code"
                  :market="item.market"
                  :chart-style="settings.tickerChartStyle"
                  :prev-close="item.prevClose"
                  :price="item.price"
                  :quote-time="item.quoteTime"
                />
                <span
                  v-else-if="showChart"
                  class="sparkline-placeholder"
                  :style="sparklinePlaceholderStyle"
                  aria-hidden="true"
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

              <div
                v-if="getTickerSignal(item)"
                class="ticker-signal-row tabular-nums"
                :class="[
                  `sig-${getTickerSignal(item)!.tone}`,
                  { 'sig-strong': getTickerSignal(item)!.strong },
                ]"
                :title="getTickerSignal(item)!.title"
              >
                <span class="sig-left">
                  <span class="sig-dot" aria-hidden="true" />
                  <span class="sig-badge">{{ getTickerSignal(item)!.badge }}</span>
                  <span v-if="getTickerSignal(item)!.meta" class="sig-meta">{{ getTickerSignal(item)!.meta }}</span>
                </span>
                <span v-if="getTickerSignal(item)!.rightText" class="sig-right">
                  {{ getTickerSignal(item)!.rightText }}
                </span>
              </div>
            </div>
          </div>
        </div>
        <div v-else-if="!showOverview && indexEntries.length === 0" class="ticker-empty">
          {{ watchlist.items.length === 0 ? '暂无自选' : '当前分组暂无自选' }}
        </div>
        <div v-else-if="watchlist.groups.length > 0" class="ticker-empty">
          当前分组暂无自选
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

/* ── 顶部固定指数区 ── */
.ticker-indices {
  display: flex;
  flex-direction: column;
}
.ticker-indices.has-following {
  padding-bottom: 4px;
  margin-bottom: 4px;
  border-bottom: 1px solid var(--color-border-0);
}
.ticker-indices.is-transparent.has-following {
  border-bottom-color: rgba(128, 128, 128, 0.28);
}

/* ── 分组切换栏 ── */
.ticker-group-bar {
  display: flex;
  align-items: center;
  gap: 4px;
  margin-bottom: 3px;
  padding-bottom: 3px;
  border-bottom: 1px solid var(--color-border-0);
}
.ticker-group-bar.is-transparent {
  border-bottom-color: rgba(128, 128, 128, 0.24);
}
.ticker-group-tabs {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 2px;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  overscroll-behavior-x: contain;
}
.ticker-group-tabs::-webkit-scrollbar {
  display: none;
}
.ticker-group-tab {
  flex-shrink: 0;
  padding: 1px 5px;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
  font-size: 10px;
  line-height: 15px;
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast);
}
.ticker-group-tab:hover {
  color: var(--color-text-primary);
  background: var(--color-bg-elevated);
}
.ticker-group-tab.active {
  color: var(--color-accent);
  background: var(--color-accent-dim);
  font-weight: var(--font-weight-medium);
}
.ticker-group-count {
  flex-shrink: 0;
  font-size: 9.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  line-height: 15px;
}

/* ── 自选滚动区 ── */
.ticker-stock-list {
  overflow-x: hidden;
  overflow-y: visible;
}
.ticker-stock-list.is-scrollable {
  overflow-y: auto;
  overscroll-behavior-y: contain;
  padding-right: 2px;
}
.ticker-stock-list.is-scrollable::-webkit-scrollbar {
  width: 4px;
}
.ticker-stock-list.is-scrollable::-webkit-scrollbar-track {
  background: transparent;
}
.ticker-stock-list.is-scrollable::-webkit-scrollbar-thumb {
  background: var(--color-border-1);
  border-radius: 9999px;
}
.ticker-stock-list.is-scrollable::-webkit-scrollbar-thumb:hover {
  background: var(--color-text-tertiary);
}
.ticker-stock-list.is-transparent.is-scrollable::-webkit-scrollbar-thumb {
  background: rgba(128, 128, 128, 0.38);
}
.ticker-stock-inner {
  position: relative;
  display: flex;
  flex-direction: column;
}

.sparkline-placeholder {
  display: block;
  flex: none;
  pointer-events: none;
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

/* 左侧均线本色槽（与 K 线主图 / 分时图 lineColors 顺序一致：MA5/10/20/30/60/120） */
.ticker-ma-row.ma-c-0 { --ma-color: var(--color-ma-5); }
.ticker-ma-row.ma-c-1 { --ma-color: var(--color-ma-10); }
.ticker-ma-row.ma-c-2 { --ma-color: var(--color-ma-20); }
.ticker-ma-row.ma-c-3 { --ma-color: var(--color-ma-30); }
.ticker-ma-row.ma-c-4 { --ma-color: var(--color-ma-60); }
.ticker-ma-row.ma-c-5 { --ma-color: var(--color-ma-120); }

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

/* ── 实时买卖点信号副行（仅 A 股个股，220px 宽紧凑排版） ── */
.ticker-signal-row {
  --sig-color: var(--color-text-tertiary);
  --sig-bg: transparent;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  margin-top: 1px;
  padding: 1px 3px;
  border-radius: 3px;
  background: var(--sig-bg);
  font-size: 9.5px;
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}
.ticker-signal-row.sig-buy {
  --sig-color: var(--color-up);
}
.ticker-signal-row.sig-buy.sig-strong {
  --sig-bg: var(--color-up-bg);
}
.ticker-signal-row.sig-watch {
  --sig-color: var(--color-warning);
}
.ticker-signal-row.sig-sell,
.ticker-signal-row.sig-stop {
  --sig-color: var(--color-down);
}
.ticker-signal-row.sig-sell.sig-strong,
.ticker-signal-row.sig-stop.sig-strong {
  --sig-bg: var(--color-down-bg);
}
.ticker-signal-row.sig-hold {
  --sig-color: var(--color-accent);
}
.ticker-signal-row.sig-neutral {
  --sig-color: var(--color-text-tertiary);
}
.sig-left {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
}
.sig-dot {
  width: 5px;
  height: 5px;
  border-radius: 9999px;
  background: var(--sig-color);
  flex-shrink: 0;
}
.sig-badge {
  color: var(--sig-color);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-semibold);
}
.sig-meta {
  color: var(--color-text-secondary);
  font-size: 9px;
}
.sig-right {
  flex-shrink: 0;
  color: var(--color-text-secondary);
  font-size: 9px;
}
.ticker-signal-row.sig-strong .sig-right {
  color: var(--sig-color);
  font-weight: var(--font-weight-semibold);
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
  padding: 2px 0;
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
