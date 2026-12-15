<script setup lang="ts">
// 行情条悬停详情浮窗（默认双图 1160×500：左日K + 右分时；支持顶部一键切换单图 560×420）。
//
// 顶部共享标题栏（名称/代码/实时现价/涨跌幅/单双图切换/关闭），主体按模式渲染：
// - 双图：左栏默认日K并支持切周/月/分钟K与主副图指标，右栏固定当日分时（含每小时成交量与今昨对比）；
// - 单图：沿用单图切页布局。
// 窗口隐藏时卸载全部图表组件，彻底停掉轮询；再次从隐藏打开时重置周期，
// 连续在多行间滑动时保留当前周期。
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { NConfigProvider, NMessageProvider, darkTheme, lightTheme } from 'naive-ui';
import { Activity, Wallet, X } from '@lucide/vue';

import type { PeriodType, SubIndicatorType, MainOverlayType, DailyBarSelection } from '@/types';
import { useSettingsStore } from '@/stores/settings';
import { useQuoteStore } from '@/stores/quote';
import { useMarketStore } from '@/stores/market';
import { useStrategyStore } from '@/stores/strategy';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import {
  bestStrategyTrades,
  calcPositionPnlPct,
  formatDetailSignalStrip,
  formatSignedPct,
  isEligibleAShare,
  supportsPosition,
} from '@/utils/strategyFormat';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { buildNaiveThemeOverrides } from '@/utils/naiveTheme';
import {
  cnCategory,
  formatAmount,
  formatCode,
  formatIndexCode,
  formatPrice,
  formatTurnoverDelta,
  getQuotePrecision,
} from '@/utils/format';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import PositionDialog from '@/components/watchlist/PositionDialog.vue';
import MarketOverviewSectors from '@/components/market/MarketOverviewSectors.vue';
import ChartSwitcher from '@/components/detail/ChartSwitcher.vue';
import MainOverlaySwitcher from '@/components/detail/MainOverlaySwitcher.vue';
import SubIndicatorSwitcher from '@/components/detail/SubIndicatorSwitcher.vue';
import MinuteMaToggle from '@/components/detail/MinuteMaToggle.vue';
import CompareAvg5Toggle from '@/components/detail/CompareAvg5Toggle.vue';
import MinuteChart, { type MinuteRefState } from '@/components/detail/MinuteChart.vue';
import MinuteRefChips from '@/components/detail/MinuteRefChips.vue';
import KLineChart from '@/components/detail/KLineChart.vue';
import HistoricalMinuteDialog from '@/components/detail/HistoricalMinuteDialog.vue';

interface TickerDetailTarget {
  kind: 'index' | 'stock' | 'overview';
  code: string;
  market: string;
  name: string;
  open_position?: boolean;
}

const settings = useSettingsStore();
const quoteStore = useQuoteStore();
const marketStore = useMarketStore();
const strategyStore = useStrategyStore();

const target = ref<TickerDetailTarget | null>(null);
const visible = ref(false);

const isOverview = computed(() => target.value?.kind === 'overview');
const overviewTurnoverText = computed(() => formatAmount(marketStore.overview?.turnover));
const overviewDelta = computed(() => marketStore.overview?.turnover_delta ?? null);
const overviewDeltaText = computed(() => formatTurnoverDelta(overviewDelta.value));
const overviewEstimatedText = computed(() => {
  const est = marketStore.overview?.estimated_turnover;
  return est != null && est > 0 ? formatAmount(est, '') : '';
});
const overviewUp = computed(() => marketStore.overview?.up ?? 0);
const overviewFlat = computed(() => marketStore.overview?.flat ?? 0);
const overviewDown = computed(() => marketStore.overview?.down ?? 0);
const overviewBreadthAvailable = computed(
  () => overviewUp.value + overviewFlat.value + overviewDown.value > 0,
);

watch(
  () => visible.value && isOverview.value,
  (active) => {
    if (active) {
      void marketStore.startRefresh();
    } else {
      marketStore.stopRefresh();
    }
  },
  { immediate: true },
);

const isDualMode = computed(() => settings.tickerHoverDetailDual);
const singlePeriod = ref<PeriodType>('minute');
const klinePeriod = ref<PeriodType>('daily');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const activeMainOverlay = ref<MainOverlayType>('MA');
const showSignalMarkers = ref(true);
const minuteChartRef = ref<InstanceType<typeof MinuteChart> | null>(null);
const minuteRefState = ref<MinuteRefState>({ nearbyMaItems: [], costDisplay: null });
const historicalSelection = ref<DailyBarSelection | null>(null);
const showPositionDialog = ref(false);
const positionDialogTarget = ref<{ code: string; market: string; name: string } | null>(null);
const pointerOverPopover = ref(false);

watch(
  () => [target.value?.code, target.value?.market, visible.value] as const,
  ([, , isVis], prev) => {
    historicalSelection.value = null;
    minuteRefState.value = { nearbyMaItems: [], costDisplay: null };
    // 只在浮窗从可见变为隐藏时关编辑框。目标事件到达时可见性可能还是 false，
    // 这里若无条件关掉，点击持仓行和右键「编辑持仓成本」都会马上被清掉。
    if (prev?.[2] && !isVis) {
      showPositionDialog.value = false;
    }
  },
);

useMinuteKUnavailable(singlePeriod);
useMinuteKUnavailable(klinePeriod);
useEscapeKey(() => {
  if (showPositionDialog.value || historicalSelection.value !== null) return;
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
      klineQuote: {
        price: idx.price,
        volume: idx.volume,
      },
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
    klineQuote: {
      price: q.price,
      open: q.open,
      high: q.high,
      low: q.low,
      volume: q.volume,
    },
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
  if (!t || t.kind !== 'stock' || !isEligibleAShare(t.code, t.market)) return null;
  return strategyStore.getSignal(t.code, t.market) ?? null;
});

const hoverProfile = computed(() => {
  const t = target.value;
  if (!t || t.kind !== 'stock' || !isEligibleAShare(t.code, t.market)) return null;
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

const signalStrip = computed(() =>
  hoverSignal.value
    ? formatDetailSignalStrip(hoverSignal.value, hoverProfile.value, {
        hasHeaderPosition: Boolean(hoverPosition.value),
        precision: hoverPositionPrecision.value,
      })
    : null,
);

function openPositionDialog(explicit?: { code: string; market: string; name: string }) {
  const t = explicit ?? target.value;
  if (!t || !supportsPosition(t.code, t.market)) return;
  // 钉住后，行情条因浮窗抢焦点产生的 mouseleave 不能把编辑框收掉。
  void invoke('set_ticker_detail_position_hold', { hold: true }).catch(() => {});
  void invoke('cancel_hide_ticker_detail').catch(() => {});
  positionDialogTarget.value = { code: t.code, market: t.market, name: t.name };
  showPositionDialog.value = true;
}

watch(showPositionDialog, (open, wasOpen) => {
  if (wasOpen && !open) {
    void releasePositionHold();
  }
});

async function releasePositionHold() {
  try {
    await invoke('set_ticker_detail_position_hold', { hold: false });
  } catch (e) {
    console.warn('[TickerDetailApp] release position hold failed:', e);
    return;
  }
  // 松开会安排一次悬停隐藏。指针还在浮窗里就取消，让图表留到真正移出。
  if (pointerOverPopover.value) {
    void invoke('cancel_hide_ticker_detail').catch(() => {});
  }
}

watch(
  () => [target.value?.code, target.value?.market, target.value?.kind, visible.value] as const,
  ([code, market, kind, isVis]) => {
    if (isVis && kind === 'stock' && code && market && isEligibleAShare(code, market)) {
      void strategyStore.fetchStockDetail(code, market);
    }
  },
  { immediate: true },
);

// 浮窗隐藏或展示市场概览时传空 code/market，停掉 15s 轮询
const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => (visible.value && target.value && target.value.kind !== 'overview' ? target.value.code : '')),
  market: computed(() => (visible.value && target.value && target.value.kind !== 'overview' ? target.value.market : '')),
});

// 单/双图切换改窗口尺寸时，窗口边缘可能瞬间移过鼠标；短窗口内忽略 mouseleave 防止误关
let ignoreLeaveUntil = 0;
let lastResizedDual: boolean | null = null;

function syncWindowSize(dual: boolean) {
  if (lastResizedDual === dual) return;
  lastResizedDual = dual;
  void invoke('resize_ticker_detail', { dual }).catch((e) => {
    console.error('[TickerDetailApp] resize_ticker_detail failed:', e);
  });
}

async function setDualLayout(next: boolean) {
  if (isDualMode.value === next) return;
  ignoreLeaveUntil = Date.now() + 450;
  void invoke('cancel_hide_ticker_detail').catch(() => {});
  await settings.setTickerHoverDetailDual(next);
  syncWindowSize(next);
}

watch(isDualMode, (dual) => {
  if (lastResizedDual === null || isOverview.value) return;
  syncWindowSize(dual);
});

function onMouseEnter() {
  pointerOverPopover.value = true;
  void invoke('cancel_hide_ticker_detail').catch(() => {});
}

function onMouseLeave() {
  pointerOverPopover.value = false;
  if (
    Date.now() < ignoreLeaveUntil ||
    historicalSelection.value !== null ||
    showPositionDialog.value
  ) {
    return;
  }
  void invoke('schedule_hide_ticker_detail', { delayMs: 250 }).catch(() => {});
}

function closeNow() {
  void invoke('hide_ticker_detail_now').catch(() => {});
}

function openStrategyInMain() {
  const t = target.value;
  if (!t || t.kind !== 'stock') return;
  void invoke('open_strategy_in_main', { code: t.code, market: t.market }).catch((e) => {
    console.warn('[TickerDetailApp] open_strategy_in_main failed:', e);
  });
}

let unlistenTarget: UnlistenFn | null = null;
let unlistenVis: UnlistenFn | null = null;
let unlistenSettings: UnlistenFn | null = null;
let unlistenDatasource: UnlistenFn | null = null;

onMounted(async () => {
  try {
    await settings.fetchSettings();
    lastResizedDual = isDualMode.value;
    settings.applyColorScheme(settings.colorScheme);
    await quoteStore.startListening();
    await strategyStore.startListening({ full: false });

    const applyIncomingTarget = (incoming: TickerDetailTarget) => {
      target.value = incoming;
      if (incoming.open_position && incoming.kind === 'stock' && supportsPosition(incoming.code, incoming.market)) {
        openPositionDialog({ code: incoming.code, market: incoming.market, name: incoming.name });
      }
    };

    unlistenTarget = await listen<TickerDetailTarget>('ticker-detail-target', (event) => {
      applyIncomingTarget(event.payload);
    });
    unlistenVis = await listen<boolean>('ticker-detail-visibility', (event) => {
      visible.value = event.payload;
      if (!event.payload) {
        singlePeriod.value = 'minute';
        klinePeriod.value = 'daily';
        showPositionDialog.value = false;
      }
    });
    unlistenSettings = await listen<{ key: string; value: string }>('settings-changed', (event) => {
      settings.applyRemoteSetting(event.payload.key, event.payload.value);
    });
    unlistenDatasource = await listen<{ datasource: string }>('datasource-changed', (event) => {
      settings.activeDatasource = event.payload.datasource;
    });

    // 主动拉取一次当前目标与可见状态：消除首次懒创建窗口时 Rust 先 emit、
    // webview 后挂载导致的事件错过。
    const [initialTarget, initialVis] = await invoke<[TickerDetailTarget | null, boolean]>(
      'get_ticker_detail_target',
    );
    visible.value = initialVis;
    if (initialTarget) applyIncomingTarget(initialTarget);
  } catch (e) {
    console.error('[TickerDetailApp] init failed:', e);
  }
});

onUnmounted(() => {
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
          <div class="popover-title">
            <span class="popover-name">市场概览</span>
          </div>

          <div class="popover-right overview-popover-right">
            <span class="ov-turnover">
              <span class="ov-label">两市成交额</span>
              <span class="ov-value tabular-nums">{{ overviewTurnoverText }}</span>
              <span v-if="overviewDelta !== null" class="ov-delta">
                <span class="ov-label">较昨同期</span>
                <span
                  class="ov-delta-val tabular-nums"
                  :class="{ up: overviewDelta > 0, down: overviewDelta < 0 }"
                >{{ overviewDeltaText }}</span>
              </span>
              <span
                v-if="overviewEstimatedText"
                class="ov-estimated"
                title="按近 4 个交易日同分钟累计成交占比推算的全天预计成交额"
              >
                <span class="ov-label">预计成交</span>
                <span class="ov-estimated-val tabular-nums">{{ overviewEstimatedText }}</span>
              </span>
            </span>

            <span v-if="overviewBreadthAvailable" class="ov-breadth">
              <span class="ov-breadth-counts tabular-nums">
                <span class="up">涨 {{ overviewUp }}</span>
                <span class="flat">平 {{ overviewFlat }}</span>
                <span class="down">跌 {{ overviewDown }}</span>
              </span>
              <span
                class="ov-breadth-bar"
                role="img"
                :aria-label="`上涨${overviewUp}家，下跌${overviewDown}家，平盘${overviewFlat}家`"
              >
                <span class="bar-up" :style="{ flex: overviewUp }"></span>
                <span class="bar-flat" :style="{ flex: overviewFlat }"></span>
                <span class="bar-down" :style="{ flex: overviewDown }"></span>
              </span>
            </span>

            <button
              type="button"
              class="popover-close"
              aria-label="关闭市场概览"
              @click="closeNow"
            >
              <X :size="14" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div class="popover-overview">
          <MarketOverviewSectors />
        </div>
      </template>

      <template v-else-if="target">
        <header class="popover-header">
          <div class="popover-title">
            <span v-if="target.kind === 'index'" class="index-badge">指数</span>
            <MarketTag v-else :code="target.code" :category="cnCategory(target.code)" />
            <span class="popover-name">{{ target.name }}</span>
            <span class="popover-code tabular-nums">{{ displayCode }}</span>
          </div>

          <div class="popover-right">
            <div v-if="liveInfo" class="popover-quote tabular-nums" :class="isUp ? 'up' : 'down'">
              <span class="q-price">{{ formatPrice(liveInfo.price, '--', liveInfo.precision) }}</span>
              <span class="q-change">{{ isUp ? '+' : '' }}{{ formatPrice(liveInfo.change, '--', liveInfo.precision) }}</span>
              <span class="q-pct">{{ isUp ? '+' : '' }}{{ liveInfo.changePct.toFixed(2) }}%</span>
            </div>

            <button
              v-if="canPosition"
              type="button"
              class="popover-pos-btn tabular-nums"
              :class="{ 'has-pos': Boolean(hoverPosition) }"
              :title="hoverPosition ? '点击编辑持仓成本' : '设置持仓成本（分时与K线将显示成本线）'"
              @click="openPositionDialog()"
            >
              <Wallet :size="11" aria-hidden="true" />
              <template v-if="hoverPosition">
                <span>成本 {{ hoverPosition.cost_price.toFixed(hoverPositionPrecision) }}</span>
                <span
                  v-if="hoverPositionPnlPct != null"
                  class="popover-pos-pnl"
                  :class="hoverPositionPnlPct >= 0 ? 'up' : 'down'"
                >{{ formatSignedPct(hoverPositionPnlPct, 1) }}</span>
              </template>
              <template v-else>
                <span>设持仓</span>
              </template>
            </button>

            <div class="layout-toggle" role="radiogroup" aria-label="浮窗布局切换">
              <button
                type="button"
                role="radio"
                class="layout-btn"
                :class="{ active: !isDualMode }"
                :aria-checked="!isDualMode"
                title="单图模式（560×420）"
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
                title="双图并排：左K线 + 右分时（1160×500）"
                @click="setDualLayout(true)"
              >
                双图
              </button>
            </div>

            <button
              type="button"
              class="popover-close"
              aria-label="关闭图表"
              @click="closeNow"
            >
              <X :size="14" aria-hidden="true" />
            </button>
          </div>
        </header>

        <!-- 实时策略信号依据条（仅 A 股个股，自动排除 ETF 与指数；去重顶栏持仓与复读理由） -->
        <div
          v-if="signalStrip"
          class="popover-signal-strip tabular-nums"
          :class="`sig-${signalStrip.tone}`"
          :title="signalStrip.fullTitle"
        >
          <span class="ps-badge">{{ signalStrip.badge }}</span>
          <span class="ps-meta">{{ signalStrip.meta }}</span>
          <span v-if="signalStrip.reason" class="ps-reason">{{ signalStrip.reason }}</span>
          <span v-else class="ps-spacer" aria-hidden="true" />
          <span
            v-if="signalStrip.positionPnlText || signalStrip.stopLossText || signalStrip.targetText"
            class="ps-levels"
          >
            <span
              v-if="signalStrip.positionPnlText"
              :class="signalStrip.positionPnlTone"
            >
              持仓 {{ signalStrip.positionPnlText }}
            </span>
            <span v-if="signalStrip.stopLossText" class="ps-level">止损 {{ signalStrip.stopLossText }}</span>
            <span v-if="signalStrip.targetText" class="ps-level">目标 {{ signalStrip.targetText }}</span>
          </span>
          <button
            type="button"
            class="ps-strategy-btn"
            title="在主界面打开该股完整 1 年回测与策略详情"
            @click="openStrategyInMain"
          >
            <Activity :size="11" aria-hidden="true" />
            回测
          </button>
        </div>

        <!-- 双图并排模式：左K线（默认日K，可切周/月/分钟K）+ 右分时 -->
        <div v-if="isDualMode" class="popover-dual">
          <section class="dual-pane">
            <div class="pane-toolbar">
              <div class="toolbar-group">
                <ChartSwitcher v-model="klinePeriod" hide-minute compact />
                <MainOverlaySwitcher v-model="activeMainOverlay" compact />
              </div>
              <div class="toolbar-group">
                <button
                  v-if="klinePeriod === 'daily' && hoverSignal"
                  type="button"
                  class="signal-toggle-btn"
                  :class="{ active: showSignalMarkers }"
                  :aria-pressed="showSignalMarkers"
                  title="显示或隐藏日K买卖点及止损/目标参考线"
                  @click="showSignalMarkers = !showSignalMarkers"
                >
                  买卖点
                </button>
                <SubIndicatorSwitcher v-model="activeSubIndicator" compact />
              </div>
            </div>
            <div
              class="popover-chart"
              :title="klinePeriod === 'daily' ? '双击任意日K柱查看当日历史分时' : undefined"
            >
              <KLineChart
                v-if="visible"
                :code="target.code"
                :market="target.market"
                :name="target.name"
                :period="klinePeriod"
                :sub-indicator="activeSubIndicator"
                :main-overlay="activeMainOverlay"
                :live-quote="liveInfo?.klineQuote ?? null"
                :strategy-trades="bestStrategyTrades(hoverProfile)"
                :live-signal="hoverSignal"
                :position-cost="hoverPositionCost"
                :show-signals="Boolean(hoverSignal) && showSignalMarkers"
                @select-day="historicalSelection = $event"
              />
            </div>
          </section>

          <div class="dual-divider" aria-hidden="true" />

          <section class="dual-pane">
            <div class="pane-toolbar">
              <div class="toolbar-group">
                <span class="pane-pill">分时</span>
                <MinuteMaToggle compact />
                <CompareAvg5Toggle compact />
              </div>
              <MinuteRefChips
                compact
                hide-in-range-cost
                :nearby-ma-items="minuteRefState.nearbyMaItems"
                :cost-display="minuteRefState.costDisplay"
                @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
                @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
              />
            </div>
            <div class="popover-chart">
              <MinuteChart
                v-if="visible"
                ref="minuteChartRef"
                :code="target.code"
                :market="target.market"
                :name="target.name"
                :prev-close="liveInfo?.prevClose"
                :volume-compare="volumeCompare"
                :position-cost="hoverPositionCost"
                hide-ref-bar
                hide-in-range-cost
                @ref-state="minuteRefState = $event"
              />
            </div>
          </section>
        </div>

        <!-- 单图模式：经典单页签切换 -->
        <div v-else class="popover-single">
          <div class="popover-toolbar">
            <div class="toolbar-group">
              <ChartSwitcher v-model="singlePeriod" />
              <template v-if="singlePeriod === 'minute'">
                <MinuteMaToggle />
                <CompareAvg5Toggle />
              </template>
              <MainOverlaySwitcher
                v-else
                v-model="activeMainOverlay"
              />
            </div>
            <MinuteRefChips
              v-if="singlePeriod === 'minute'"
              compact
              hide-in-range-cost
              :nearby-ma-items="minuteRefState.nearbyMaItems"
              :cost-display="minuteRefState.costDisplay"
              @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
              @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
            />
            <div v-if="singlePeriod !== 'minute'" class="toolbar-group">
              <button
                v-if="singlePeriod === 'daily' && hoverSignal"
                type="button"
                class="signal-toggle-btn"
                :class="{ active: showSignalMarkers }"
                :aria-pressed="showSignalMarkers"
                title="显示或隐藏日K买卖点及止损/目标参考线"
                @click="showSignalMarkers = !showSignalMarkers"
              >
                买卖点
              </button>
              <SubIndicatorSwitcher v-model="activeSubIndicator" />
            </div>
          </div>

          <div
            class="popover-chart"
            :title="singlePeriod === 'daily' ? '双击任意日K柱查看当日历史分时' : undefined"
          >
            <MinuteChart
              v-if="visible && singlePeriod === 'minute'"
              ref="minuteChartRef"
              :code="target.code"
              :market="target.market"
              :name="target.name"
              :prev-close="liveInfo?.prevClose"
              :volume-compare="volumeCompare"
              :position-cost="hoverPositionCost"
              hide-ref-bar
              hide-in-range-cost
              @ref-state="minuteRefState = $event"
            />
            <KLineChart
              v-else-if="visible"
              :code="target.code"
              :market="target.market"
              :name="target.name"
              :period="singlePeriod"
              :sub-indicator="activeSubIndicator"
              :main-overlay="activeMainOverlay"
              :live-quote="liveInfo?.klineQuote ?? null"
              :strategy-trades="bestStrategyTrades(hoverProfile)"
              :live-signal="hoverSignal"
              :position-cost="hoverPositionCost"
              :show-signals="Boolean(hoverSignal) && showSignalMarkers"
              @select-day="historicalSelection = $event"
            />
          </div>
        </div>

        <PositionDialog
          v-model:show="showPositionDialog"
          :target="positionDialogTarget"
        />

        <HistoricalMinuteDialog
          :visible="historicalSelection !== null"
          :code="target.code"
          :market="target.market"
          :name="target.name"
          :selection="historicalSelection"
          @close="historicalSelection = null"
        />
      </template>
    </div>
    </NMessageProvider>
  </NConfigProvider>
</template>

<style scoped>
.detail-popover {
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
  gap: 6px;
  min-width: 0;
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
  font-weight: var(--font-weight-medium);
  flex-shrink: 0;
}

.popover-name {
  font-size: 14px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.popover-code {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}

.popover-right {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}

.popover-quote {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  font-family: var(--font-mono);
}

.q-price {
  font-size: 14px;
  font-weight: var(--font-weight-semibold);
}

.q-change,
.q-pct {
  font-size: 11px;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }

.popover-pos-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 22px;
  padding: 0 7px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}

.popover-pos-btn:hover {
  border-color: var(--color-cost-line);
  color: var(--color-cost-line);
  background: color-mix(in srgb, var(--color-cost-line) 12%, transparent);
}

.popover-pos-btn.has-pos {
  border-color: color-mix(in srgb, var(--color-cost-line) 42%, transparent);
  background: color-mix(in srgb, var(--color-cost-line) 10%, transparent);
  color: var(--color-text-primary);
  font-family: var(--font-mono);
}

.popover-pos-btn.has-pos svg {
  color: var(--color-cost-line);
}

.popover-pos-pnl {
  font-weight: var(--font-weight-semibold);
}
.popover-pos-pnl.up { color: var(--color-up); }
.popover-pos-pnl.down { color: var(--color-down); }

.layout-toggle {
  display: inline-flex;
  gap: 2px;
  padding: 2px;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
}

.layout-btn {
  padding: 2px 7px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11px;
  font-family: var(--font-sans);
  line-height: 1.4;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.layout-btn:hover {
  color: var(--color-text-secondary);
}

.layout-btn.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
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

.popover-dual {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 10px;
}

.dual-pane {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.dual-divider {
  width: 1px;
  background: var(--color-border-0);
  flex-shrink: 0;
}

.popover-single {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.popover-toolbar,
.pane-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  flex-shrink: 0;
}

.toolbar-group {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.signal-toggle-btn {
  height: 22px;
  padding: 0 7px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}

.signal-toggle-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
}

.signal-toggle-btn.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.pane-pill {
  display: inline-flex;
  align-items: center;
  padding: 4px 8px;
  border-radius: var(--radius-md);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 11px;
  font-weight: var(--font-weight-medium);
  line-height: 1.4;
  white-space: nowrap;
}

.popover-chart {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

/* ── 市场概览浮窗 ── */
.overview-popover-header {
  padding-bottom: 6px;
  border-bottom: 1px solid var(--color-border-0);
}

.overview-popover-right {
  gap: 10px;
}

.ov-turnover {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  white-space: nowrap;
}

.ov-label {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}

.ov-value {
  font-size: var(--text-md);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

.ov-delta {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  font-size: var(--text-xs);
}

.ov-delta-val {
  color: var(--color-text-secondary);
}

.ov-estimated {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  font-size: var(--text-xs);
}

.ov-estimated-val {
  color: var(--color-text-secondary);
  font-weight: var(--font-weight-medium);
}

.ov-breadth {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.ov-breadth-counts {
  display: inline-flex;
  gap: 6px;
  font-size: var(--text-xs);
  white-space: nowrap;
}

.ov-breadth-bar {
  display: flex;
  width: 72px;
  height: 6px;
  border-radius: var(--radius-full);
  overflow: hidden;
  background: var(--color-surface-2);
}

.bar-up { background: var(--color-up); }
.bar-flat { background: var(--color-text-tertiary); }
.bar-down { background: var(--color-down); }
.flat { color: var(--color-text-tertiary); }

.popover-overview {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
}

/* ── 实时策略信号依据条 ── */
.popover-signal-strip {
  --sig-color: var(--color-text-secondary);
  --sig-bg: var(--color-surface-2);
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 4px 8px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  font-size: 11px;
  line-height: 1.3;
  flex-shrink: 0;
  overflow: hidden;
}
.popover-signal-strip.sig-buy {
  --sig-color: var(--color-up);
  --sig-bg: var(--color-up-bg);
}
.popover-signal-strip.sig-watch {
  --sig-color: var(--color-warning);
  --sig-bg: var(--color-warning-bg);
}
.popover-signal-strip.sig-sell,
.popover-signal-strip.sig-stop {
  --sig-color: var(--color-down);
  --sig-bg: var(--color-down-bg);
}
.popover-signal-strip.sig-hold {
  --sig-color: var(--color-accent);
  --sig-bg: var(--color-accent-dim);
}
.ps-badge {
  flex-shrink: 0;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--sig-bg);
  color: var(--sig-color);
  font-weight: var(--font-weight-semibold);
}
.ps-meta {
  flex-shrink: 0;
  color: var(--color-text-secondary);
}
.ps-reason {
  flex: 1;
  min-width: 0;
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.ps-spacer {
  flex: 1;
  min-width: 0;
}
.ps-levels {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
}
.ps-level {
  white-space: nowrap;
}
.ps-strategy-btn {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 20px;
  padding: 0 7px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 10.5px;
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}
.ps-strategy-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
</style>
