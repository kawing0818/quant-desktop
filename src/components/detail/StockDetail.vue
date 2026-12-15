<script setup lang="ts">
import { ref, computed, watch, inject } from 'vue';
import type { WatchItem, PeriodType, SubIndicatorType, MainOverlayType, DailyBarSelection } from '@/types';
import { useQuoteStore } from '@/stores/quote';
import { useStrategyStore } from '@/stores/strategy';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { formatCode, cnCategory, getQuotePrecision } from '@/utils/format';
import {
  bestStrategyTrades,
  calcPositionPnlPct,
  confidenceLabel,
  formatSignedPct,
  isEligibleAShare,
  regimeLabel,
  signalTone,
  supportsPosition,
} from '@/utils/strategyFormat';
import { Wallet } from '@lucide/vue';
import { OPEN_STRATEGY_PAGE_KEY, type OpenStrategyTarget } from '@/utils/keys';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import PositionDialog from '@/components/watchlist/PositionDialog.vue';
import StockSummary from './StockSummary.vue';
import DepthPanel from './DepthPanel.vue';
import MinuteChart from './MinuteChart.vue';
import KLineChart from './KLineChart.vue';
import HistoricalMinuteDialog from './HistoricalMinuteDialog.vue';
import ChartSwitcher from './ChartSwitcher.vue';
import SubIndicatorSwitcher from './SubIndicatorSwitcher.vue';
import MainOverlaySwitcher from './MainOverlaySwitcher.vue';
import MinuteMaToggle from './MinuteMaToggle.vue';
import CompareAvg5Toggle from './CompareAvg5Toggle.vue';

const props = defineProps<{
  item: WatchItem;
}>();

const emit = defineEmits<{
  close: [];
}>();

const quoteStore = useQuoteStore();
const strategyStore = useStrategyStore();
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

// 新浪数据源不支持 1 分钟：若正在查看 1 分钟时切到新浪，自动回落到 5 分钟。
useMinuteKUnavailable(activePeriod);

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
        <button
          v-if="canPosition"
          type="button"
          class="detail-pos-btn tabular-nums"
          :class="{ 'has-pos': Boolean(position) }"
          :title="position ? '编辑持仓成本' : '设置持仓成本（分时与K线将显示成本线）'"
          @click="showPositionDialog = true"
        >
          <Wallet :size="12" aria-hidden="true" />
          <template v-if="position">
            <span>成本 {{ position.cost_price.toFixed(pricePrecision) }}</span>
            <span
              v-if="positionPnlPct != null"
              class="detail-pos-pnl"
              :class="positionPnlPct >= 0 ? 'up' : 'down'"
            >{{ formatSignedPct(positionPnlPct, 1) }}</span>
          </template>
          <template v-else>
            <span>设持仓</span>
          </template>
        </button>
      </div>
      <button class="detail-close" @click="emit('close')" aria-label="关闭详情">&times;</button>
    </div>

    <div class="detail-content">
      <div class="detail-left">
        <StockSummary v-if="quote" :quote="quote" :volume-compare="volumeCompare" />
        <DepthPanel :code="item.code" :market="item.market" />
      </div>
      <div class="detail-right">
        <div class="chart-toolbar">
          <div class="chart-toolbar-group">
            <ChartSwitcher v-model="activePeriod" />
            <template v-if="activePeriod === 'minute'">
              <MinuteMaToggle />
              <CompareAvg5Toggle />
            </template>
            <MainOverlaySwitcher
              v-else
              v-model="activeMainOverlay"
            />
          </div>
          <div v-if="activePeriod !== 'minute'" class="chart-toolbar-group">
            <button
              v-if="activePeriod === 'daily' && isEligible"
              type="button"
              class="signal-overlay-toggle"
              :class="{ active: showSignalMarkers }"
              :aria-pressed="showSignalMarkers"
              title="在日 K 主图叠加近 1 年回测 B/S 买卖点及参考止损/目标线"
              @click="showSignalMarkers = !showSignalMarkers"
            >
              买卖点标注
            </button>
            <span v-if="activePeriod === 'daily'" class="kline-hint">双击K线看分时</span>
            <SubIndicatorSwitcher v-model="activeSubIndicator" />
          </div>
        </div>

        <!-- 实时策略信号依据条（仅 A 股个股；ETF/指数自动隐藏） -->
        <div
          v-if="isEligible && liveSignal"
          class="detail-signal-strip tabular-nums"
          :class="`sig-${signalTone(liveSignal.kind)}`"
        >
          <span class="ds-badge">{{ liveSignal.badge_text }}</span>
          <span class="ds-meta">
            {{ liveSignal.strategy_name }} · {{ confidenceLabel(liveSignal.confidence) }}
            <template v-if="liveSignal.win_rate > 0">
              · 胜率 {{ liveSignal.win_rate.toFixed(0) }}%
              <template v-if="strategyProfile && strategyProfile.oos_trade_count > 0">
                (样本外 {{ liveSignal.oos_win_rate.toFixed(0) }}%)
              </template>
            </template>
            · 大盘{{ regimeLabel(liveSignal.market_regime) }}
          </span>
          <span class="ds-reason" :title="liveSignal.reason">{{ liveSignal.reason }}</span>
          <span class="ds-levels">
            <span v-if="position && liveSignal.position_pnl_pct != null" :class="liveSignal.position_pnl_pct >= 0 ? 'up' : 'down'">
              持仓 {{ formatSignedPct(liveSignal.position_pnl_pct, 1) }}
            </span>
            <span v-if="liveSignal.stop_loss_price != null">止损 {{ liveSignal.stop_loss_price.toFixed(2) }}</span>
            <span v-if="liveSignal.target_price != null">目标 {{ liveSignal.target_price.toFixed(2) }}</span>
          </span>
          <button
            type="button"
            class="ds-action"
            @click="showPositionDialog = true"
          >
            {{ position ? '编辑持仓' : '设置持仓' }}
          </button>
          <button
            v-if="openStrategyPage"
            type="button"
            class="ds-action"
            @click="openStrategyPage({ code: item.code, market: item.market })"
          >
            策略详情
          </button>
        </div>

        <MinuteChart
          v-if="activePeriod === 'minute'"
          :code="item.code"
          :market="item.market"
          :name="item.name"
          :prev-close="quote ? quote.price - quote.change : undefined"
          :volume-compare="volumeCompare"
          :position-cost="position?.cost_price ?? null"
        />
        <KLineChart
          v-else
          :code="item.code"
          :market="item.market"
          :name="item.name"
          :period="activePeriod"
          :sub-indicator="activeSubIndicator"
          :main-overlay="activeMainOverlay"
          :live-quote="quote ? { price: quote.price, open: quote.open, high: quote.high, low: quote.low, volume: quote.volume } : null"
          :strategy-trades="bestStrategyTrades(strategyProfile)"
          :live-signal="liveSignal"
          :position-cost="position?.cost_price ?? null"
          :show-signals="isEligible && showSignalMarkers"
          @select-day="historicalSelection = $event"
        />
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
  /* 详情是看盘界面的下半部分：高度按视口取一个确定值，剩下的让给自选表。
     不能由内容撑开 —— 内容里的图表一旦按内容算高度，小视口下整块就会超出
     .main-content 的 overflow:hidden，底部副图直接被裁掉。
     52vh 在 1280×720（1080p @150%）下约 374px，自选表还能留 2 行。 */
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
/* 标签 + 名称作为一组，间距与自选表名称列一致 —— 详情页与列表读的是同一个东西，
   两处间距不同会显得名称与代码的疏密关系不一致 */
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
.detail-pos-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 22px;
  padding: 0 8px;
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
.detail-pos-btn:hover {
  border-color: var(--color-cost-line);
  color: var(--color-cost-line);
  background: color-mix(in srgb, var(--color-cost-line) 10%, transparent);
}
.detail-pos-btn.has-pos {
  border-color: color-mix(in srgb, var(--color-cost-line) 42%, transparent);
  background: color-mix(in srgb, var(--color-cost-line) 10%, transparent);
  color: var(--color-text-primary);
  font-family: var(--font-mono);
}
.detail-pos-btn.has-pos svg {
  color: var(--color-cost-line);
}
.detail-pos-pnl {
  font-weight: var(--font-weight-semibold);
}
.detail-pos-pnl.up { color: var(--color-up); }
.detail-pos-pnl.down { color: var(--color-down); }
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
  gap: 10px;
  flex: 0 0 300px;
  min-width: 280px;
  min-height: 0;
  /* 窗口被压到极短（市场概览展开 + 详情同时开着）时左列滚动而不是被裁 */
  overflow-y: auto;
}
.detail-right {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.chart-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-shrink: 0;
}

.chart-toolbar-group {
  display: flex;
  align-items: center;
  gap: 8px;
}

.kline-hint {
  font-size: 11px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  user-select: none;
}

.signal-overlay-toggle {
  height: 22px;
  padding: 0 8px;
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
.signal-overlay-toggle:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
}
.signal-overlay-toggle.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.detail-signal-strip {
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
.detail-signal-strip.sig-buy { --sig-color: var(--color-up); --sig-bg: var(--color-up-bg); }
.detail-signal-strip.sig-watch { --sig-color: var(--color-warning); --sig-bg: var(--color-warning-bg); }
.detail-signal-strip.sig-sell,
.detail-signal-strip.sig-stop { --sig-color: var(--color-down); --sig-bg: var(--color-down-bg); }
.detail-signal-strip.sig-hold { --sig-color: var(--color-accent); --sig-bg: var(--color-accent-dim); }
.ds-badge {
  flex-shrink: 0;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--sig-bg);
  color: var(--sig-color);
  font-weight: var(--font-weight-semibold);
}
.ds-meta {
  flex-shrink: 0;
  color: var(--color-text-secondary);
}
.ds-reason {
  flex: 1;
  min-width: 0;
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.ds-levels {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
}
.ds-levels .up { color: var(--color-up); font-weight: var(--font-weight-semibold); }
.ds-levels .down { color: var(--color-down); font-weight: var(--font-weight-semibold); }
.ds-action {
  flex-shrink: 0;
  height: 20px;
  padding: 0 7px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
}
.ds-action:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}

/* 矮视口（1080p @150% 全屏约 720px）收紧留白，把空间让给图表 */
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
