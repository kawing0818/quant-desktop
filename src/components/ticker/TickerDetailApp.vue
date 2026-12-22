<script setup lang="ts">
// 行情条悬停详情浮窗（默认双图 1160×500：左日K + 右分时；支持顶部一键切换单图 560×420）。
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { NConfigProvider, NMessageProvider, darkTheme, lightTheme } from 'naive-ui';
import { X } from '@lucide/vue';

import type {
  PeriodType,
  SubIndicatorType,
  MainOverlayType,
  DailyBarSelection,
  StockStrengthRadar,
} from '@/types';
import { useSettingsStore } from '@/stores/settings';
import { useQuoteStore } from '@/stores/quote';
import { useMarketStore } from '@/stores/market';
import { useStrategyStore } from '@/stores/strategy';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import {
  bestStrategyTrades,
  calcPositionPnlPct,
  formatDetailSignalStrip,
  isEligibleAShare,
  supportsPosition,
} from '@/utils/strategyFormat';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import {
  evaluateLiveStrengthRadar,
  getCurrentRadarTiming,
  RadarDebounceTracker,
} from '@/utils/boardStrength';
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
import MarketOverviewSectors from '@/components/market/MarketOverviewSectors.vue';
import DetailChartPane from '@/components/detail/DetailChartPane.vue';
import DetailSignalStrip from '@/components/detail/DetailSignalStrip.vue';
import StrengthRadarBadge from '@/components/detail/StrengthRadarBadge.vue';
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
const showSignalMarkers = ref(true);
const historicalSelection = ref<DailyBarSelection | null>(null);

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

const baseRadar = ref<StockStrengthRadar | null>(null);
const liveBenchmarkPctMap = computed<Record<string, number>>(() => {
  const map: Record<string, number> = {};
  for (const idx of quoteStore.indices) {
    if (Number.isFinite(idx.change_pct)) {
      map[formatIndexCode(idx.code)] = idx.change_pct;
    }
  }
  return map;
});
const radarDebouncer = new RadarDebounceTracker();

let radarTimer: ReturnType<typeof setInterval> | null = null;
let radarEpoch = 0;

function stopRadarPoll() {
  if (radarTimer !== null) {
    clearInterval(radarTimer);
    radarTimer = null;
  }
}

async function fetchPopoverRadar(code: string, market: string, gen: number) {
  try {
    const res = await invoke<Record<string, StockStrengthRadar>>('get_strength_radars', {
      symbols: [{ code, market }],
    });
    if (gen !== radarEpoch) return;
    baseRadar.value =
      res?.[`${market.toUpperCase()}:${code}`] ??
      res?.[`${market}:${code}`] ??
      res?.[code] ??
      null;
  } catch (e) {
    if (gen !== radarEpoch) return;
    console.warn('[TickerDetailApp] get_strength_radars failed:', e);
  }
}

watch(
  () => [target.value?.code, target.value?.market, visible.value, isRadarStock.value, settings.chartCompareMarketMode] as const,
  ([code, market, isVis, eligible]) => {
    stopRadarPoll();
    radarDebouncer.clear();
    radarEpoch += 1;
    const gen = radarEpoch;
    if (!isVis || !eligible || !code || !market) {
      baseRadar.value = null;
      return;
    }
    void fetchPopoverRadar(code, market, gen);
    radarTimer = setInterval(() => {
      void fetchPopoverRadar(code, market, gen);
    }, 30_000);
  },
  { immediate: true },
);

watch(
  () => [target.value?.code, target.value?.market, visible.value] as const,
  () => {
    historicalSelection.value = null;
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

const liveRadar = computed<StockStrengthRadar | null>(() => {
  const t = target.value;
  if (!isRadarStock.value || !t) return null;
  const key = `${t.market.toUpperCase()}:${t.code}`;
  const q = liveInfo.value?.klineQuote;
  const candidate = evaluateLiveStrengthRadar(
    baseRadar.value,
    liveInfo.value?.changePct,
    settings.chartCompareMarketMode,
    liveBenchmarkPctMap.value,
    {
      liveQuote: q
        ? {
            price: q.price,
            high: 'high' in q ? q.high : null,
            low: 'low' in q ? q.low : null,
            volume: q.volume,
          }
        : null,
      previousKind: radarDebouncer.confirmedKind(key),
      timing: getCurrentRadarTiming(),
    },
  );
  return radarDebouncer.stabilize(key, candidate);
});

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

function openPositionDialog() {
  const t = target.value;
  if (!t || t.kind !== 'stock' || !supportsPosition(t.code, t.market)) return;
  void invoke('open_position_in_main', {
    code: t.code,
    market: t.market,
    name: t.name,
  }).catch((e) => {
    console.warn('[TickerDetailApp] open_position_in_main failed:', e);
  });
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

const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => (visible.value && target.value && target.value.kind !== 'overview' ? target.value.code : '')),
  market: computed(() => (visible.value && target.value && target.value.kind !== 'overview' ? target.value.market : '')),
});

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
  void invoke('cancel_hide_ticker_detail').catch(() => {});
}

function onMouseLeave() {
  if (Date.now() < ignoreLeaveUntil || historicalSelection.value !== null) return;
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

    unlistenTarget = await listen<TickerDetailTarget>('ticker-detail-target', (event) => {
      target.value = event.payload;
    });
    unlistenVis = await listen<boolean>('ticker-detail-visibility', (event) => {
      visible.value = event.payload;
      if (!event.payload) {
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
  radarEpoch += 1;
  stopRadarPoll();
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
            <MarketOverviewSummary
              :summary="marketStore.overview"
              variant="popover"
              estimated-label="预计成交"
            />
            <button type="button" class="popover-close" aria-label="关闭市场概览" @click="closeNow">
              <X :size="14" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div class="popover-overview">
          <MarketOverviewSectors
            variant="popover"
            :industry="marketStore.overview?.industry ?? []"
            :concept="marketStore.overview?.concept ?? []"
            :direction="marketStore.direction"
            :loading="marketStore.loading"
            :error="marketStore.error"
            @update:direction="marketStore.setDirection"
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
            <StrengthRadarBadge density="compact" :radar="liveRadar" />
          </div>

          <div class="popover-right">
            <div v-if="liveInfo" class="popover-quote tabular-nums" :class="isUp ? 'up' : 'down'">
              <span class="q-price">{{ formatPrice(liveInfo.price, '--', liveInfo.precision) }}</span>
              <span class="q-change">{{ isUp ? '+' : '' }}{{ formatPrice(liveInfo.change, '--', liveInfo.precision) }}</span>
              <span class="q-pct">{{ isUp ? '+' : '' }}{{ liveInfo.changePct.toFixed(2) }}%</span>
            </div>

            <PositionPillButton
              v-if="canPosition"
              density="compact"
              :cost-price="hoverPosition?.cost_price"
              :pnl-pct="hoverPositionPnlPct"
              :precision="hoverPositionPrecision"
              :title="hoverPosition ? '点击编辑持仓成本' : '设置持仓成本（分时与K线将显示成本线）'"
              @click="openPositionDialog()"
            />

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

            <button type="button" class="popover-close" aria-label="关闭图表" @click="closeNow">
              <X :size="14" aria-hidden="true" />
            </button>
          </div>
        </header>

        <DetailSignalStrip
          v-if="signalStrip"
          density="compact"
          :strip="signalStrip"
          action-label="回测"
          action-title="在主界面打开该股完整 1 年回测与策略详情"
          action-icon="activity"
          @action="openStrategyInMain"
        />

        <!-- 双图并排模式：左K线（默认日K，可切周/月/分钟K）+ 右分时 -->
        <div v-if="isDualMode" class="popover-dual">
          <DetailChartPane
            v-if="visible"
            v-model:period="klinePeriod"
            v-model:sub-indicator="activeSubIndicator"
            v-model:main-overlay="activeMainOverlay"
            v-model:show-signals="showSignalMarkers"
            :code="target.code"
            :market="target.market"
            :name="target.name"
            :live-quote="liveInfo?.klineQuote ?? null"
            :strategy-trades="bestStrategyTrades(hoverProfile)"
            :live-signal="hoverSignal"
            :position-cost="hoverPositionCost"
            hide-minute
            compact
            :signal-button="hoverSignal ? 'compact' : 'none'"
            signal-toggle-title="显示或隐藏日K买卖点及止损/目标参考线"
            :chart-title="klinePeriod === 'daily' ? '双击任意日K柱查看当日历史分时' : undefined"
            :allow-minute-fallback="false"
            @select-day="historicalSelection = $event"
          />

          <div class="dual-divider" aria-hidden="true" />

          <DetailChartPane
            v-if="visible"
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
            hide-in-range-cost
            :allow-minute-fallback="false"
          />
        </div>

        <!-- 单图模式：经典单页签切换 -->
        <DetailChartPane
          v-else-if="visible"
          v-model:period="singlePeriod"
          v-model:sub-indicator="activeSubIndicator"
          v-model:main-overlay="activeMainOverlay"
          v-model:show-signals="showSignalMarkers"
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
          :signal-button="hoverSignal ? 'compact' : 'none'"
          signal-toggle-title="显示或隐藏日K买卖点及止损/目标参考线"
          hide-in-range-cost
          :chart-title="singlePeriod === 'daily' ? '双击任意日K柱查看当日历史分时' : undefined"
          :allow-minute-fallback="false"
          @select-day="historicalSelection = $event"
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

.layout-btn:hover { color: var(--color-text-secondary); }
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

.dual-divider {
  width: 1px;
  background: var(--color-border-0);
  flex-shrink: 0;
}

.overview-popover-header {
  padding-bottom: 6px;
  border-bottom: 1px solid var(--color-border-0);
}

.overview-popover-right {
  gap: 10px;
}

.popover-overview {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
}
</style>
