<script setup lang="ts">
import { ref, computed, watch, inject, onUnmounted } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import type {
  WatchItem,
  PeriodType,
  SubIndicatorType,
  MainOverlayType,
  DailyBarSelection,
  StockStrengthRadar,
} from '@/types';
import { useQuoteStore } from '@/stores/quote';
import { useStrategyStore } from '@/stores/strategy';
import { useSettingsStore } from '@/stores/settings';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import {
  evaluateLiveStrengthRadar,
  getCurrentRadarTiming,
  RadarDebounceTracker,
} from '@/utils/boardStrength';
import { formatCode, formatIndexCode, cnCategory, getQuotePrecision } from '@/utils/format';
import {
  bestStrategyTrades,
  calcPositionPnlPct,
  formatDetailSignalStrip,
  isEligibleAShare,
  supportsPosition,
} from '@/utils/strategyFormat';
import { OPEN_STRATEGY_PAGE_KEY, type OpenStrategyTarget } from '@/utils/keys';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import PositionDialog from '@/components/watchlist/PositionDialog.vue';
import StockSummary from './StockSummary.vue';
import DepthPanel from './DepthPanel.vue';
import DetailChartPane from './DetailChartPane.vue';
import DetailSignalStrip from './DetailSignalStrip.vue';
import StrengthRadarBadge from './StrengthRadarBadge.vue';
import PositionPillButton from './PositionPillButton.vue';
import HistoricalMinuteDialog from './HistoricalMinuteDialog.vue';

const props = defineProps<{
  item: WatchItem;
}>();

const emit = defineEmits<{
  close: [];
}>();

const quoteStore = useQuoteStore();
const strategyStore = useStrategyStore();
const settings = useSettingsStore();
const openStrategyPage = inject<((target?: OpenStrategyTarget) => void) | undefined>(OPEN_STRATEGY_PAGE_KEY);

const quote = computed(() => quoteStore.getQuote(props.item.code, props.item.market));
const isEligible = computed(() => isEligibleAShare(props.item.code, props.item.market));
const canPosition = computed(() => supportsPosition(props.item.code, props.item.market));
const liveSignal = computed(() =>
  isEligible.value ? strategyStore.getSignal(props.item.code, props.item.market) ?? null : null,
);
const strategyProfile = computed(() =>
  isEligible.value ? strategyStore.getProfile(props.item.code, props.item.market) ?? null : null,
);
const position = computed(() =>
  canPosition.value ? strategyStore.getPosition(props.item.code, props.item.market) ?? null : null,
);
const positionPnlPct = computed(() =>
  calcPositionPnlPct(quote.value?.price, position.value?.cost_price),
);
const pricePrecision = computed(() =>
  getQuotePrecision(props.item.code, quote.value?.price ?? position.value?.cost_price),
);
const signalStrip = computed(() =>
  isEligible.value && liveSignal.value
    ? formatDetailSignalStrip(liveSignal.value, strategyProfile.value, {
        hasHeaderPosition: Boolean(position.value),
        precision: pricePrecision.value,
      })
    : null,
);

const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => props.item.code),
  market: computed(() => props.item.market),
});

const activePeriod = ref<PeriodType>('minute');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const activeMainOverlay = ref<MainOverlayType>('MA');
const showSignalMarkers = ref(true);
const showPositionDialog = ref(false);
const historicalSelection = ref<DailyBarSelection | null>(null);

const isRadarEligible = computed(
  () => props.item.market.toUpperCase() === 'CN' && cnCategory(props.item.code) !== 'ZS',
);

const { canOverlayMarket, intradayBenchmarks } = useMarketRhythmOverlay({
  code: computed(() => props.item.code),
  market: computed(() => props.item.market),
  enabled: isRadarEligible,
  isMinute: computed(() => activePeriod.value === 'minute'),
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
const liveRadar = computed<StockStrengthRadar | null>(() => {
  if (!isRadarEligible.value) return null;
  const key = `${props.item.market.toUpperCase()}:${props.item.code}`;
  const q = quote.value;
  const candidate = evaluateLiveStrengthRadar(
    baseRadar.value,
    q?.change_pct,
    settings.chartCompareMarketMode,
    liveBenchmarkPctMap.value,
    {
      liveQuote: q ? { price: q.price, high: q.high, low: q.low, volume: q.volume } : null,
      previousKind: radarDebouncer.confirmedKind(key),
      timing: getCurrentRadarTiming(),
    },
  );
  return radarDebouncer.stabilize(key, candidate);
});

let radarTimer: ReturnType<typeof setInterval> | null = null;
let radarEpoch = 0;

function stopRadarPoll() {
  if (radarTimer !== null) {
    clearInterval(radarTimer);
    radarTimer = null;
  }
}

async function fetchStockRadar(code: string, market: string, gen: number) {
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
    console.warn('[StockDetail] get_strength_radars failed:', e);
  }
}

watch(
  () => [props.item.code, props.item.market, settings.chartCompareMarketMode] as const,
  ([code, market]) => {
    stopRadarPoll();
    radarDebouncer.clear();
    radarEpoch += 1;
    const gen = radarEpoch;
    if (market.toUpperCase() !== 'CN' || cnCategory(code) === 'ZS') {
      baseRadar.value = null;
      return;
    }
    void fetchStockRadar(code, market, gen);
    radarTimer = setInterval(() => {
      void fetchStockRadar(code, market, gen);
    }, 30_000);
  },
  { immediate: true },
);

onUnmounted(() => {
  radarEpoch += 1;
  stopRadarPoll();
});

watch(
  () => [props.item.code, props.item.market] as const,
  ([code, market]) => {
    historicalSelection.value = null;
    if (isEligibleAShare(code, market)) {
      void strategyStore.fetchStockDetail(code, market);
    }
  },
  { immediate: true },
);

// Esc 关闭详情（面板挂载期间才监听）
useEscapeKey(() => emit('close'));
</script>

<template>
  <div class="stock-detail">
    <div class="detail-header">
      <div class="detail-title">
        <span class="detail-name-cell">
          <MarketTag :code="item.code" :category="cnCategory(item.code)" />
          <span class="detail-name">{{ item.name }}</span>
        </span>
        <span class="detail-code">{{ formatCode(item.code) }}</span>
        <PositionPillButton
          v-if="canPosition"
          :cost-price="position?.cost_price"
          :pnl-pct="positionPnlPct"
          :precision="pricePrecision"
          @click="showPositionDialog = true"
        />
        <StrengthRadarBadge :radar="liveRadar" />
      </div>
      <button class="detail-close" @click="emit('close')" aria-label="关闭详情">&times;</button>
    </div>

    <div class="detail-content">
      <div class="detail-left">
        <StockSummary v-if="quote" :quote="quote" :volume-compare="volumeCompare" />
        <DepthPanel :code="item.code" :market="item.market" />
      </div>
      <div class="detail-right">
        <DetailChartPane
          v-model:period="activePeriod"
          v-model:sub-indicator="activeSubIndicator"
          v-model:main-overlay="activeMainOverlay"
          v-model:show-signals="showSignalMarkers"
          :code="item.code"
          :market="item.market"
          :name="item.name"
          :prev-close="quote ? quote.price - quote.change : undefined"
          :volume-compare="volumeCompare"
          :live-quote="quote ? { price: quote.price, open: quote.open, high: quote.high, low: quote.low, volume: quote.volume } : null"
          :strategy-trades="bestStrategyTrades(strategyProfile)"
          :live-signal="liveSignal"
          :position-cost="position?.cost_price ?? null"
          :can-overlay-market="canOverlayMarket"
          :intraday-benchmarks="intradayBenchmarks"
          :signal-button="isEligible ? 'full' : 'none'"
          show-daily-hint
          hide-in-range-cost
          @select-day="historicalSelection = $event"
        >
          <template #above-chart>
            <DetailSignalStrip
              v-if="signalStrip"
              :strip="signalStrip"
              :action-label="openStrategyPage ? '策略详情' : undefined"
              @action="openStrategyPage?.({ code: item.code, market: item.market })"
            />
          </template>
        </DetailChartPane>
      </div>
    </div>

    <PositionDialog
      v-model:show="showPositionDialog"
      :target="{ code: item.code, market: item.market, name: item.name }"
    />

    <HistoricalMinuteDialog
      :visible="historicalSelection !== null"
      :code="item.code"
      :market="item.market"
      :name="item.name"
      :selection="historicalSelection"
      @close="historicalSelection = null"
    />
  </div>
</template>

<style scoped>
.stock-detail {
  /* 详情是看盘界面的下半部分：高度按视口取一个确定值，剩下的让给自选表。 */
  flex: 0 1 auto;
  height: clamp(240px, 52vh, 560px);
  display: flex;
  flex-direction: column;
  border-top: 1px solid var(--color-border, rgba(255,255,255,0.08));
  background: var(--color-surface-1);
  padding: 12px 16px;
}
.detail-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  flex-shrink: 0;
  margin-bottom: 10px;
}
.detail-title {
  display: flex;
  align-items: center;
  gap: 8px;
}
.detail-name-cell {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.detail-name {
  font-size: 15px;
  font-weight: 600;
  color: var(--color-text-primary);
}
.detail-code {
  font-size: 12px;
  color: var(--color-text-tertiary);
}
.detail-close {
  background: none;
  border: none;
  color: var(--color-text-tertiary);
  font-size: 20px;
  cursor: pointer;
  padding: 0 4px;
  line-height: 1;
}
.detail-close:hover { color: var(--color-text-primary); }
.detail-content {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 16px;
}
.detail-left {
  display: flex;
  flex-direction: column;
  gap: 8px;
  flex: 0 0 310px;
  min-width: 288px;
  min-height: 0;
  overflow-y: auto;
}
.detail-right {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

@media (max-height: 820px) {
  .stock-detail {
    padding: 8px 16px 10px;
  }
  .detail-header {
    margin-bottom: 6px;
  }
  .detail-content {
    gap: 12px;
  }
  .detail-left {
    gap: 8px;
  }
}
</style>
