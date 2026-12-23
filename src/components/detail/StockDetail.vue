<script setup lang="ts">
import { ref, computed, watch, nextTick } from 'vue';
import type {
  WatchItem,
  StrategyTradeRecord,
  PeriodType,
  SubIndicatorType,
  MainOverlayType,
  DailyBarSelection,
} from '@/types';
import { useQuoteStore } from '@/stores/quote';
import { useStrategyStore } from '@/stores/strategy';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import { formatCode, cnCategory, getQuotePrecision } from '@/utils/format';
import {
  bestStrategyTrades,
  calcPositionPnlPct,
  formatHistorySummaryChip,
  isStrategyEligible,
  supportsPosition,
} from '@/utils/strategyFormat';
import StockBacktestPanel from './StockBacktestPanel.vue';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import PositionDialog from '@/components/watchlist/PositionDialog.vue';
import StockSummary from './StockSummary.vue';
import DepthPanel from './DepthPanel.vue';
import DetailChartPane from './DetailChartPane.vue';
import DetailSignalStrip from './DetailSignalStrip.vue';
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

const quote = computed(() => quoteStore.getQuote(props.item.code, props.item.market));
const isEligible = computed(() => isStrategyEligible(props.item.code, props.item.market));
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
const historyChip = computed(() => formatHistorySummaryChip(liveSignal.value, strategyProfile.value));

const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => props.item.code),
  market: computed(() => props.item.market),
});

const activePeriod = ref<PeriodType>('minute');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const activeMainOverlay = ref<MainOverlayType>('MA');
const showSignalMarkers = ref(false);
const showBacktestPanel = ref(false);
const detailChartPaneRef = ref<InstanceType<typeof DetailChartPane> | null>(null);
// 一旦加载长历史，收起面板时保留当前视口，直到切换标的。
const dailyCount = ref<number>();
watch([showBacktestPanel, showSignalMarkers], ([open, markers]) => {
  if (open || markers) dailyCount.value = 750;
});

function setHistoryMarkers(enabled: boolean) {
  showSignalMarkers.value = enabled;
  if (enabled) activePeriod.value = 'daily';
}

async function jumpTrade(trade: StrategyTradeRecord) {
  setHistoryMarkers(true);
  await nextTick();
  await detailChartPaneRef.value?.scrollToDate(trade.entry_date, trade.exit_date);
}

async function viewMinute(date: string) {
  activePeriod.value = 'daily';
  await nextTick();
  await detailChartPaneRef.value?.selectDailyBar(date);
}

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

watch(
  () => [props.item.code, props.item.market] as const,
  ([code, market]) => {
    historicalSelection.value = null;
    showBacktestPanel.value = false;
    showSignalMarkers.value = false;
    dailyCount.value = undefined;
    if (isStrategyEligible(code, market)) {
      void strategyStore.fetchStockDetail(code, market);
    }
  },
  { immediate: true },
);

// Esc 关闭详情（面板挂载期间才监听）
useEscapeKey(() => emit('close'));
</script>

<template>
  <div class="stock-detail" :class="{ expanded: showBacktestPanel }">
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
          ref="detailChartPaneRef"
          :daily-count="dailyCount"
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
              v-if="liveSignal || historyChip"
              :signal="liveSignal"
              :precision="pricePrecision"
              :history-chip-text="historyChip?.text"
              :history-open="showBacktestPanel"
              @toggle-history="showBacktestPanel = !showBacktestPanel"
            />
            <StockBacktestPanel
              v-if="showBacktestPanel"
              :profile="strategyProfile"
              :precision="pricePrecision"
              :show-signals="showSignalMarkers"
              @update:show-signals="setHistoryMarkers"
              @jump-trade="jumpTrade"
              @view-minute="viewMinute"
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
.stock-detail.expanded { height: min(70vh, 745px); }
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
