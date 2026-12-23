<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted } from 'vue';
import { ChevronLeft, ChevronRight } from '@lucide/vue';
import { useTickerHistory } from '@/composables/useTickerHistory';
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
  items?: WatchItem[];
}>();

const emit = defineEmits<{
  close: [];
  select: [item: WatchItem];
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
const {
  historyOpen, markers: showSignalMarkers, dailyCount, setHistoryOpen, toggleHistory,
  onSymbolChange, setHistoryMarkers, jumpTrade: locateTrade, viewMinute, pendingTradeContext: historicalTradeContext,
} = useTickerHistory(activePeriod, { scope: 'desktop', persistOpen: true, persistPeriod: true });
const activeTradeEntryDate = ref<string | null>(null);
function jumpTrade(trade: StrategyTradeRecord) {
  activeTradeEntryDate.value = trade.entry_date;
  void locateTrade(trade);
}

const index = computed(() => props.items?.findIndex(item => item.id === props.item.id) ?? -1);
function navigate(offset: number) {
  const item = props.items?.[index.value + offset];
  if (item && index.value >= 0) emit('select', item);
}
function onKey(event: KeyboardEvent) {
  if (!event.altKey || !['ArrowUp', 'ArrowDown'].includes(event.key) || event.defaultPrevented
    || showPositionDialog.value || historicalSelection.value || document.querySelector('[role="dialog"], .n-modal')
    || (event.target instanceof HTMLElement && (event.target.isContentEditable || event.target.closest('input, textarea, select')))) return;
  event.preventDefault();
  navigate(event.key === 'ArrowUp' ? -1 : 1);
}
onMounted(() => window.addEventListener('keydown', onKey));
onUnmounted(() => window.removeEventListener('keydown', onKey));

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
    onSymbolChange();
    activeTradeEntryDate.value = null;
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
      </div>
      <nav v-if="items && items.length > 1 && index >= 0" class="stock-nav tabular-nums">
        <button type="button" title="上一只 (Alt+↑)" :disabled="index === 0" @click="navigate(-1)"><ChevronLeft :size="15" /></button>
        {{ index + 1 }} / {{ items.length }}
        <button type="button" title="下一只 (Alt+↓)" :disabled="index === items.length - 1" @click="navigate(1)"><ChevronRight :size="15" /></button>
      </nav>
      <button class="detail-close" @click="emit('close')" aria-label="关闭详情">&times;</button>
    </div>

    <div class="detail-content">
      <div class="detail-left" :class="{ reviewing: isEligible && historyOpen }">
        <nav v-if="isEligible" class="tabs">
          <button type="button" :aria-pressed="!historyOpen" @click="setHistoryOpen(false)">盘口</button>
          <button type="button" :aria-pressed="historyOpen" @click="setHistoryOpen(true)">历史实测 · {{ strategyProfile?.trade_count ?? liveSignal?.backtest_trade_count ?? '—' }}</button>
        </nav>
        <StockBacktestPanel v-if="isEligible && historyOpen" layout="sidebar"
          :profile="strategyProfile" :precision="pricePrecision" :active-entry-date="activeTradeEntryDate"
          :show-signals="showSignalMarkers" @update:show-signals="setHistoryMarkers"
          @jump-trade="jumpTrade" @view-minute="viewMinute($event.date, $event.tradeContext)" />
        <div v-else class="detail-left-scroll">
          <StockSummary v-if="quote" :quote="quote" :volume-compare="volumeCompare" />
          <DepthPanel :code="item.code" :market="item.market" />
        </div>
      </div>
      <div class="detail-right">
        <DetailChartPane
          ref="dailyChart"
          :daily-count="dailyCount"
          v-model:period="activePeriod"
          v-model:sub-indicator="activeSubIndicator"
          v-model:main-overlay="activeMainOverlay"
          :show-signals="showSignalMarkers" @update:show-signals="setHistoryMarkers"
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
              :history-open="historyOpen"
              @toggle-history="toggleHistory"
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
      :selection="historicalSelection" :trade-context="historicalTradeContext"
      @close="historicalSelection = null; historicalTradeContext = null"
    />
  </div>
</template>

<style scoped>
.stock-nav, .tabs { display: flex; align-items: center; gap: 4px; font-size: 12px; flex-shrink: 0; }
.stock-nav { margin: 0 10px 0 auto; }
.stock-nav button, .tabs button {
  display: flex; justify-content: center; padding: 4px 6px; color: var(--color-text-secondary);
  background: var(--color-surface-2); border: 0; border-radius: 5px; cursor: pointer;
}
.stock-nav button:disabled { opacity: 0.4; }
.tabs button { flex: 1; }
.tabs button[aria-pressed="true"] { color: var(--color-accent); background: var(--color-accent-dim); }
.stock-detail {
  /* 详情是看盘界面的下半部分：高度按视口取一个确定值，剩下的让给自选表。 */
  flex: 0 1 auto;
  height: clamp(280px, 55vh, 580px);
  min-height: 0;
  max-height: calc(100% - 156px);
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
  transition: flex-basis 160ms;
}
.detail-left.reviewing { flex: 0 0 368px; min-width: 340px; }
.detail-left-scroll {
  display: grid;
  gap: 8px;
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
