<script setup lang="ts">
// 行情条悬停详情浮窗（左日K + 右分时，可切换单图，A 股另附可折叠的板块走势）。
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { NConfigProvider, NMessageProvider, darkTheme, lightTheme } from 'naive-ui';
import { ExternalLink, Pin, X } from '@lucide/vue';

import type {
  MarketDirection,
  PeriodType,
  StockPosition,
  SubIndicatorType,
  MainOverlayType,
} from '@/types';
import { useSettingsStore } from '@/stores/settings';
import { useQuoteStore } from '@/stores/quote';
import { useMarketStore } from '@/stores/market';
import { useStrategyStore } from '@/stores/strategy';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import {
  bestStrategyTrades,
  calcPositionPnlPct,
  isStrategyEligible,
  supportsPosition,
} from '@/utils/strategyFormat';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import { buildNaiveThemeOverrides } from '@/utils/naiveTheme';
import {
  cnCategory,
  formatCode,
  formatIndexCode,
  formatPrice,
  getQuotePrecision,
} from '@/utils/format';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import MarketOverviewSummary from '@/components/market/MarketOverviewSummary.vue';
import MarketOverviewBody from '@/components/market/MarketOverviewBody.vue';
import { provideBoardAxis } from '@/composables/boardAxis';
import { stockForBoards } from '@/utils/boardTrends';
import DetailChartPane from '@/components/detail/DetailChartPane.vue';
import { useTickerHistory } from '@/composables/useTickerHistory';
import DetailSignalStrip from '@/components/detail/DetailSignalStrip.vue';
import PositionPillButton from '@/components/detail/PositionPillButton.vue';
import HistoricalMinuteDialog from '@/components/detail/HistoricalMinuteDialog.vue';

interface TickerDetailTarget {
  kind: 'index' | 'stock' | 'overview';
  code: string;
  market: string;
  name: string;
}

const settings = useSettingsStore();
const quoteStore = useQuoteStore();
const marketStore = useMarketStore();
const strategyStore = useStrategyStore();

const target = ref<TickerDetailTarget | null>(null);
const visible = ref(false);
const pinned = ref(false);
const overviewTab = ref<'trend' | MarketDirection>('trend');

function setOverviewTab(next: 'trend' | MarketDirection) {
  overviewTab.value = next;
  if (next !== 'trend') {
    marketStore.setDirection(next);
  }
}

interface ClearedPositionToast {
  name: string;
  prev: StockPosition;
}
const clearedToast = ref<ClearedPositionToast | null>(null);
let clearedToastTimer: ReturnType<typeof setTimeout> | null = null;

function dismissClearedToast() {
  if (clearedToastTimer !== null) {
    clearTimeout(clearedToastTimer);
    clearedToastTimer = null;
  }
  clearedToast.value = null;
}

const isOverview = computed(() => target.value?.kind === 'overview');

watch(
  () => visible.value && isOverview.value,
  (active) => {
    if (active) void marketStore.startRefresh();
    else marketStore.stopRefresh();
  },
  { immediate: true },
);

const isDualMode = computed(() => settings.tickerHoverDetailDual);
const singlePeriod = ref<PeriodType>('minute');
const klinePeriod = ref<PeriodType>('daily');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const activeMainOverlay = ref<MainOverlayType>('MA');
const historyPeriod = computed({
  get: () => isDualMode.value ? klinePeriod.value : singlePeriod.value,
  set: (period: PeriodType) => {
    if (isDualMode.value) klinePeriod.value = period;
    else singlePeriod.value = period;
  },
});
const {
  markers: showSignalMarkers, dailyCount,
  onSymbolChange, setHistoryMarkers, historicalSelection, openMinute, closeMinute,
} = useTickerHistory(historyPeriod, { scope: 'popover' });

const isRadarStock = computed(() => {
  const t = target.value;
  return Boolean(
    t && t.kind === 'stock' && t.market.toUpperCase() === 'CN' && cnCategory(t.code) !== 'ZS',
  );
});

const { canOverlayMarket, intradayBenchmarks } = useMarketRhythmOverlay({
  code: computed(() => target.value?.code ?? ''),
  market: computed(() => target.value?.market ?? 'CN'),
  enabled: computed(() => visible.value && isRadarStock.value),
  isMinute: computed(() => isDualMode.value || singlePeriod.value === 'minute'),
});

watch(
  () => [target.value?.code, target.value?.market, visible.value] as const,
  () => {
    onSymbolChange();
  },
);

useMinuteKUnavailable(singlePeriod);
useMinuteKUnavailable(klinePeriod);
useEscapeKey(() => {
  if (historicalSelection.value !== null) return;
  closeNow();
});

const themeOverrides = computed(() => buildNaiveThemeOverrides(settings.theme === 'dark'));

watch(
  () => settings.colorScheme,
  (v) => {
    settings.applyColorScheme(v);
  },
  { immediate: true },
);

const liveInfo = computed(() => {
  const t = target.value;
  if (!t || t.kind === 'overview') return null;
  if (t.kind === 'index') {
    const idx = quoteStore.indices.find((i) => i.code === t.code);
    if (!idx) return null;
    return {
      price: idx.price,
      change: idx.change,
      changePct: idx.change_pct,
      prevClose: idx.price - idx.change,
      precision: 2,
      klineQuote: { price: idx.price, volume: idx.volume },
    };
  }
  const q = quoteStore.getQuote(t.code, t.market);
  if (!q) return null;
  return {
    price: q.price,
    change: q.change,
    changePct: q.change_pct,
    prevClose: q.price - q.change,
    precision: getQuotePrecision(t.code, q.price),
    klineQuote: { price: q.price, open: q.open, high: q.high, low: q.low, volume: q.volume },
  };
});

const displayCode = computed(() => {
  const t = target.value;
  if (!t || t.kind === 'overview') return '';
  return t.kind === 'index' ? formatIndexCode(t.code) : formatCode(t.code);
});

const isUp = computed(() => (liveInfo.value?.changePct ?? 0) >= 0);

const hoverSignal = computed(() => {
  const t = target.value;
  if (!t || t.kind !== 'stock' || !isStrategyEligible(t.code, t.market)) return null;
  return strategyStore.getSignal(t.code, t.market) ?? null;
});

const hoverProfile = computed(() => {
  const t = target.value;
  if (!t || t.kind !== 'stock' || !isStrategyEligible(t.code, t.market)) return null;
  return strategyStore.getProfile(t.code, t.market) ?? null;
});

const canPosition = computed(() => {
  const t = target.value;
  return Boolean(t && t.kind === 'stock' && supportsPosition(t.code, t.market));
});

const hoverPosition = computed(() => {
  const t = target.value;
  if (!t || !canPosition.value) return null;
  return strategyStore.getPosition(t.code, t.market) ?? null;
});

const hoverPositionCost = computed(() => hoverPosition.value?.cost_price ?? null);

const hoverPositionPrecision = computed(() => {
  const t = target.value;
  if (!t) return 2;
  return getQuotePrecision(t.code, liveInfo.value?.price ?? hoverPositionCost.value ?? undefined);
});

const hoverPositionPnlPct = computed(() =>
  calcPositionPnlPct(liveInfo.value?.price, hoverPositionCost.value),
);

const eligible = computed(() => {
  const t = target.value;
  return t?.kind === 'stock' && isStrategyEligible(t.code, t.market);
});

function openPositionDialog() {
  const t = target.value;
  if (!t || t.kind !== 'stock' || !supportsPosition(t.code, t.market)) return;
  pinned.value = false;
  void invoke('open_position_in_main', {
    code: t.code,
    market: t.market,
    name: t.name,
  }).catch((e) => {
    console.warn('[TickerDetailApp] open_position_in_main failed:', e);
  });
}

async function handleClearPosition() {
  const t = target.value;
  const prev = hoverPosition.value;
  if (!t || t.kind !== 'stock' || !prev) return;
  ignoreLeaveUntil = Date.now() + 500;
  void invoke('cancel_hide_ticker_detail').catch(() => {});
  const snapshot: StockPosition = { ...prev };
  try {
    await strategyStore.removePosition(t.code, t.market);
    dismissClearedToast();
    clearedToast.value = { name: t.name, prev: snapshot };
    clearedToastTimer = setTimeout(() => {
      clearedToastTimer = null;
      clearedToast.value = null;
    }, 4000);
  } catch (e) {
    console.warn('[TickerDetailApp] removePosition failed:', e);
  }
}

async function undoClearPosition() {
  const toast = clearedToast.value;
  if (!toast) return;
  dismissClearedToast();
  ignoreLeaveUntil = Date.now() + 500;
  void invoke('cancel_hide_ticker_detail').catch(() => {});
  const p = toast.prev;
  try {
    await strategyStore.savePosition({
      code: p.code,
      market: p.market,
      costPrice: p.cost_price,
      quantity: p.quantity,
      stopLossPct: p.stop_loss_pct,
      takeProfitPct: p.take_profit_pct,
      stopLossPrice: p.stop_loss_price,
      entryDate: p.entry_date,
      autoStopPrice: p.auto_stop_price,
      partialTpDone: p.partial_tp_done,
    });
  } catch (e) {
    console.warn('[TickerDetailApp] undoClearPosition failed:', e);
  }
}

function togglePin() {
  pinned.value = !pinned.value;
  void invoke('set_ticker_detail_pinned', { pinned: pinned.value }).catch(() => {});
  if (pinned.value) {
    void invoke('cancel_hide_ticker_detail').catch(() => {});
  }
}

function openInMain() {
  const t = target.value;
  pinned.value = false;
  dismissClearedToast();
  if (t?.kind === 'stock') {
    void invoke('open_stock_detail_in_main', {
      code: t.code,
      market: t.market,
    }).catch((e) => {
      console.warn('[TickerDetailApp] open_stock_detail_in_main failed:', e);
    });
    return;
  }
  void invoke('hide_ticker_detail_now').catch(() => {});
  void invoke('show_main_window').catch((e) => {
    console.warn('[TickerDetailApp] show_main_window failed:', e);
  });
}

watch(
  () => [target.value?.code, target.value?.market, target.value?.kind, visible.value] as const,
  ([code, market, kind, isVis]) => {
    if (isVis && kind === 'stock' && code && market && isStrategyEligible(code, market)) {
      void strategyStore.fetchStockDetail(code, market);
    }
  },
  { immediate: true },
);

const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => (visible.value && target.value && target.value.kind !== 'overview' ? target.value.code : '')),
  market: computed(() => (visible.value && target.value && target.value.kind !== 'overview' ? target.value.market : '')),
});

let ignoreLeaveUntil = 0;
let pointerEntered = false;
const boardStock = computed(() => stockForBoards(target.value));
provideBoardAxis(() => boardStock.value);
const expanded = computed(() => settings.settings.ticker_board_expanded === '1');

function syncWindowSize() {
  if (!visible.value || !target.value || isOverview.value) return;
  void invoke('resize_ticker_detail', { dual: isDualMode.value, expanded: expanded.value }).catch((e) => {
    console.error('[TickerDetailApp] resize_ticker_detail failed:', e);
  });
}

function toggleBoards() {
  ignoreLeaveUntil = Date.now() + 450;
  void invoke('cancel_hide_ticker_detail').catch(() => {});
  void settings.setSetting('ticker_board_expanded', expanded.value ? '0' : '1');
}
watch([target, visible, isDualMode, expanded], syncWindowSize);

async function setDualLayout(next: boolean) {
  if (isDualMode.value === next) return;
  ignoreLeaveUntil = Date.now() + 450;
  void invoke('cancel_hide_ticker_detail').catch(() => {});
  await settings.setTickerHoverDetailDual(next);
}

function onMouseEnter() {
  pointerEntered = true;
  void invoke('cancel_hide_ticker_detail').catch(() => {});
}

function onMouseLeave() {
  if (!pointerEntered || pinned.value || Date.now() < ignoreLeaveUntil || historicalSelection.value !== null) return;
  pointerEntered = false;
  void invoke('schedule_hide_ticker_detail', { delayMs: 250 }).catch(() => {});
}

function closeNow() {
  pinned.value = false;
  dismissClearedToast();
  void invoke('hide_ticker_detail_now').catch(() => {});
}

let unlistenTarget: UnlistenFn | null = null;
let unlistenVis: UnlistenFn | null = null;
let unlistenSettings: UnlistenFn | null = null;
let unlistenDatasource: UnlistenFn | null = null;

onMounted(async () => {
  try {
    await settings.fetchSettings();
    settings.applyColorScheme(settings.colorScheme);
    await quoteStore.startListening();
    await strategyStore.startListening({ full: false });

    unlistenTarget = await listen<TickerDetailTarget>('ticker-detail-target', (event) => {
      const prev = target.value;
      const next = event.payload;
      if (!prev || prev.kind !== next.kind || prev.code !== next.code || prev.market !== next.market) {
        ignoreLeaveUntil = Date.now() + 500;
      }
      target.value = next;
    });
    unlistenVis = await listen<boolean>('ticker-detail-visibility', (event) => {
      visible.value = event.payload;
      pointerEntered = false;
      if (event.payload) {
        ignoreLeaveUntil = Date.now() + 500;
      } else {
        pinned.value = false;
        dismissClearedToast();
        singlePeriod.value = 'minute';
        klinePeriod.value = 'daily';
      }
    });
    unlistenSettings = await listen<{ key: string; value: string }>('settings-changed', (event) => {
      settings.applyRemoteSetting(event.payload.key, event.payload.value);
    });
    unlistenDatasource = await listen<{ datasource: string }>('datasource-changed', (event) => {
      settings.activeDatasource = event.payload.datasource;
    });

    const [initialTarget, initialVis] = await invoke<[TickerDetailTarget | null, boolean]>(
      'get_ticker_detail_target',
    );
    visible.value = initialVis;
    if (initialTarget) target.value = initialTarget;
  } catch (e) {
    console.error('[TickerDetailApp] init failed:', e);
  }
});

onUnmounted(() => {
  dismissClearedToast();
  unlistenTarget?.();
  unlistenVis?.();
  unlistenSettings?.();
  unlistenDatasource?.();
  marketStore.stopRefresh();
  quoteStore.stopListening();
  strategyStore.stopListening();
});
</script>

<template>
  <NConfigProvider :theme="settings.theme === 'dark' ? darkTheme : lightTheme" :theme-overrides="themeOverrides">
    <NMessageProvider>
    <div
      class="detail-popover"
      @mouseenter="onMouseEnter"
      @mouseleave="onMouseLeave"
    >
      <template v-if="target && isOverview">
        <header class="popover-header overview-popover-header">
          <div class="popover-title overview-title-group">
            <span class="popover-name">市场概览</span>
            <MarketOverviewSummary
              :summary="marketStore.overview"
              variant="popover"
              estimated-label="预计"
            />
          </div>

          <div class="popover-right overview-popover-right">
            <div class="layout-toggle" role="tablist" aria-label="市场概览视图切换">
              <button
                type="button"
                role="tab"
                class="layout-btn"
                :class="{ active: overviewTab === 'trend' }"
                :aria-selected="overviewTab === 'trend'"
                @click="setOverviewTab('trend')"
              >
                板块走势
              </button>
              <button
                type="button"
                role="tab"
                class="layout-btn"
                :class="{ active: overviewTab === 'up' }"
                :aria-selected="overviewTab === 'up'"
                @click="setOverviewTab('up')"
              >
                涨幅榜
              </button>
              <button
                type="button"
                role="tab"
                class="layout-btn"
                :class="{ active: overviewTab === 'down' }"
                :aria-selected="overviewTab === 'down'"
                @click="setOverviewTab('down')"
              >
                跌幅榜
              </button>
            </div>

            <button
              type="button"
              class="popover-action-btn"
              :class="{ active: pinned }"
              :aria-pressed="pinned"
              :title="pinned ? '取消钉住（移出后自动收起）' : '钉住浮窗（移出不自动收起）'"
              @click="togglePin"
            >
              <Pin :size="12" aria-hidden="true" />
              <span>{{ pinned ? '已钉住' : '钉住' }}</span>
            </button>
            <button
              type="button"
              class="popover-action-btn"
              title="在主窗口中打开"
              @click="openInMain"
            >
              <ExternalLink :size="11" aria-hidden="true" />
              <span>主窗</span>
            </button>
            <button type="button" class="popover-close" aria-label="关闭市场概览" @click="closeNow">
              <X :size="14" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div class="popover-overview">
          <MarketOverviewBody
            v-if="visible"
            popover
            full-height
            hide-tabs
            :active-tab="overviewTab"
            @update:active-tab="overviewTab = $event"
          />
        </div>
      </template>

      <template v-else-if="target">
        <header class="popover-header">
          <div class="popover-title">
            <span v-if="target.kind === 'index'" class="index-badge">指数</span>
            <MarketTag v-else :code="target.code" :category="cnCategory(target.code)" />
            <span class="popover-name">{{ target.name }}</span>
            <span class="popover-code tabular-nums">{{ displayCode }}</span>
            <div v-if="liveInfo" class="popover-quote tabular-nums" :class="isUp ? 'up' : 'down'">
              <span class="q-price">{{ formatPrice(liveInfo.price, '--', liveInfo.precision) }}</span>
              <span class="q-pct">{{ isUp ? '+' : '' }}{{ liveInfo.changePct.toFixed(2) }}%</span>
            </div>
            <PositionPillButton
              v-if="canPosition"
              density="compact"
              clearable
              :show-cost-prefix="false"
              :cost-price="hoverPosition?.cost_price"
              :pnl-pct="hoverPositionPnlPct"
              :precision="hoverPositionPrecision"
              :title="hoverPosition ? '点击编辑持仓成本' : '设置持仓成本（分时与K线将显示成本线）'"
              @click="openPositionDialog()"
              @clear="handleClearPosition()"
            />
          </div>

          <div class="popover-right">
            <button
              v-if="boardStock"
              type="button"
              class="popover-action-btn"
              :class="{ active: expanded }"
              :aria-expanded="expanded"
              title="展开或收起关联板块走势"
              @click="toggleBoards"
            >
              <span>{{ expanded ? '板块 ▴' : '板块 ▾' }}</span>
            </button>

            <button
              type="button"
              class="popover-action-btn"
              :class="{ active: pinned }"
              :aria-pressed="pinned"
              :title="pinned ? '取消钉住（移出后自动收起）' : '钉住浮窗（移出不自动收起）'"
              @click="togglePin"
            >
              <Pin :size="12" aria-hidden="true" />
              <span>{{ pinned ? '已钉住' : '钉住' }}</span>
            </button>

            <div class="layout-toggle" role="radiogroup" aria-label="浮窗布局切换">
              <button
                type="button"
                role="radio"
                class="layout-btn"
                :class="{ active: !isDualMode }"
                :aria-checked="!isDualMode"
                title="单图模式"
                @click="setDualLayout(false)"
              >
                单图
              </button>
              <button
                type="button"
                role="radio"
                class="layout-btn"
                :class="{ active: isDualMode }"
                :aria-checked="isDualMode"
                title="双图并排：左K线 + 右分时"
                @click="setDualLayout(true)"
              >
                双图
              </button>
            </div>

            <button
              type="button"
              class="popover-action-btn popover-ghost-btn"
              title="在主窗口中打开详情"
              @click="openInMain"
            >
              <span>主窗</span>
              <ExternalLink :size="11" aria-hidden="true" />
            </button>

            <button type="button" class="popover-close" aria-label="关闭图表" @click="closeNow">
              <X :size="14" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div v-if="eligible" class="popover-signal-slot">
          <DetailSignalStrip
            :signal="hoverSignal"
            :precision="hoverPositionPrecision"
          />
        </div>

        <MarketOverviewBody v-if="visible && boardStock && expanded" :stock="boardStock" :dual="isDualMode" :expanded="expanded" @toggle="toggleBoards" />

        <div v-if="visible" class="popover-charts" :class="{ dual: isDualMode }">
          <DetailChartPane
            v-model:period="historyPeriod"
            v-model:sub-indicator="activeSubIndicator"
            v-model:main-overlay="activeMainOverlay"
            :daily-count="dailyCount"
            :show-signals="showSignalMarkers" @update:show-signals="setHistoryMarkers"
            :code="target.code"
            :market="target.market"
            :name="target.name"
            :prev-close="liveInfo?.prevClose"
            :volume-compare="volumeCompare"
            :live-quote="liveInfo?.klineQuote ?? null"
            :strategy-trades="bestStrategyTrades(hoverProfile)"
            :live-signal="hoverSignal"
            :position-cost="hoverPositionCost"
            :can-overlay-market="canOverlayMarket"
            :intraday-benchmarks="intradayBenchmarks"
            :hide-minute="isDualMode"
            :compact="isDualMode"
            :hide-toolbar="isDualMode"
            :pane-subtitle="isDualMode ? '日K · 均线' : undefined"
            framed
            hide-in-range-cost
            :signal-button="eligible ? 'compact' : 'none'"
            signal-toggle-title="显示或隐藏日K买卖点"
            :chart-title="historyPeriod === 'daily' ? '双击任意日K柱查看当日历史分时' : undefined"
            :allow-minute-fallback="false"
            @select-day="openMinute"
          />
          <DetailChartPane
            v-if="isDualMode"
            fixed-period="minute"
            :code="target.code"
            :market="target.market"
            :name="target.name"
            :prev-close="liveInfo?.prevClose"
            :volume-compare="volumeCompare"
            :position-cost="hoverPositionCost"
            :can-overlay-market="canOverlayMarket"
            :intraday-benchmarks="intradayBenchmarks"
            compact
            hide-toolbar
            pane-subtitle="当日分时 · 均价线"
            framed
            hide-in-range-cost
            :allow-minute-fallback="false"
          />
        </div>

        <footer class="popover-footer">
          <span>悬停股票/指数/顶栏市场概览即可直接看全图，无需跳转主窗口</span>
          <span :class="{ 'is-pinned': pinned }">
            {{ pinned ? '已钉住常驻（点击取消）' : '鼠标移出自动收起' }}
          </span>
        </footer>

        <HistoricalMinuteDialog
          :visible="historicalSelection !== null"
          :code="target.code"
          :market="target.market"
          :name="target.name"
          :selection="historicalSelection"
          @close="closeMinute"
        />
      </template>

      <div v-if="clearedToast" class="popover-toast" role="status" aria-live="polite">
        <span>已清除 {{ clearedToast.name }} 持仓</span>
        <button type="button" class="popover-toast-undo" @click="undoClearPosition">撤销</button>
      </div>
    </div>
    </NMessageProvider>
  </NConfigProvider>
</template>

<style scoped>
.detail-popover {
  overflow: auto;
  position: relative;
  display: flex;
  flex-direction: column;
  height: 100%;
  padding: 10px 12px;
  box-sizing: border-box;
  gap: 8px;
  background: var(--color-surface-1);
  color: var(--color-text-primary);
  user-select: none;
}

.popover-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-shrink: 0;
}

.popover-title {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  overflow: hidden;
}

.overview-title-group {
  gap: 10px;
}

.index-badge {
  display: inline-flex;
  align-items: center;
  padding: 0 4px;
  height: 16px;
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 10px;
  font-weight: var(--font-weight-semibold);
  flex-shrink: 0;
}

.popover-name {
  font-size: 15px;
  font-weight: var(--font-weight-bold);
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.popover-code {
  font-size: 11.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}

.popover-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.popover-quote {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  font-family: var(--font-mono);
  flex-shrink: 0;
}

.q-price,
.q-pct {
  font-size: 15px;
  font-weight: var(--font-weight-bold);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }

.layout-toggle {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  border: 1px solid var(--color-border-0);
  border-radius: 7px;
  background: var(--color-surface-2);
}

.layout-btn {
  padding: 2px 8px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11px;
  font-weight: var(--font-weight-medium);
  font-family: var(--font-sans);
  line-height: 1.4;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), box-shadow var(--transition-fast);
}

.layout-btn:hover { color: var(--color-text-secondary); }
.layout-btn.active {
  background: var(--color-surface-1);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
  box-shadow: var(--shadow-sm);
}

.popover-action-btn {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 22px;
  padding: 0 7px;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11px;
  line-height: 1;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
}

.popover-action-btn:hover {
  color: var(--color-text-primary);
  border-color: var(--color-border-1);
  background: var(--color-surface-3);
}

.popover-action-btn.active {
  color: var(--color-accent);
  border-color: color-mix(in srgb, var(--color-accent) 45%, transparent);
  background: var(--color-accent-dim);
  font-weight: var(--font-weight-medium);
}

.popover-ghost-btn {
  border-color: transparent;
  background: transparent;
  padding: 0 5px;
}

.popover-ghost-btn:hover {
  border-color: transparent;
  background: var(--color-surface-2);
}

.popover-signal-slot {
  min-height: 28px;
  padding: 1px 10px;
  border: 1px solid var(--color-border-0);
  border-radius: 8px;
  background: var(--color-surface-0);
  display: flex;
  align-items: center;
  flex-shrink: 0;
}

.popover-signal-slot > :deep(*) {
  width: 100%;
}

.popover-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-shrink: 0;
  font-size: 11px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  overflow: hidden;
}

.popover-footer > span:first-child {
  overflow: hidden;
  text-overflow: ellipsis;
}

.popover-footer > span.is-pinned {
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.popover-toast {
  position: absolute;
  left: 50%;
  bottom: 14px;
  transform: translateX(-50%);
  z-index: 30;
  display: inline-flex;
  align-items: center;
  gap: 10px;
  padding: 6px 12px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 11.5px;
  box-shadow: 0 4px 14px rgba(0, 0, 0, 0.28);
  white-space: nowrap;
}

.popover-toast-undo {
  border: none;
  border-radius: var(--radius-sm);
  padding: 2px 7px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-family: var(--font-sans);
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  cursor: pointer;
  transition: background var(--transition-fast);
}

.popover-toast-undo:hover {
  background: color-mix(in srgb, var(--color-accent) 24%, transparent);
}

.popover-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.popover-close:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.popover-charts {
  flex: 1;
  min-height: 220px;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 10px;
}

.popover-charts.dual {
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
}

.overview-popover-header {
  padding-bottom: 7px;
  border-bottom: 1px solid var(--color-border-0);
}

.overview-popover-right {
  gap: 6px;
}

.popover-overview {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
</style>
