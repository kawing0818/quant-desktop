<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { History } from '@lucide/vue';
import type {
  BenchmarkIntradayOverlay,
  DailyBarItem,
  DailyBarSelection,
  LiveSignal,
  MainOverlayType,
  PeriodType,
  StrategyTradeRecord,
  SubIndicatorType,
  VolumeCompareData,
} from '@/types';
import { useSettingsStore } from '@/stores/settings';
import type { LiveKlineQuote } from '@/composables/useChart';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import ChartSwitcher from './ChartSwitcher.vue';
import SubIndicatorSwitcher from './SubIndicatorSwitcher.vue';
import MainOverlaySwitcher from './MainOverlaySwitcher.vue';
import MinuteSettingToggle from './MinuteSettingToggle.vue';
import MinuteRefChips from './MinuteRefChips.vue';
import MinuteChart, { type MinuteRefState } from './MinuteChart.vue';
import KLineChart from './KLineChart.vue';

const props = withDefaults(
  defineProps<{
    code: string;
    market: string;
    name?: string;
    prevClose?: number;
    /** 透传 undefined 时 MinuteChart 会内部自拉；传 null 表示外层正在加载。 */
    volumeCompare?: VolumeCompareData | null;
    liveQuote?: LiveKlineQuote | null;
    strategyTrades?: StrategyTradeRecord[];
    liveSignal?: LiveSignal | null;
    positionCost?: number | null;
    period?: PeriodType;
    fixedPeriod?: PeriodType;
    hideMinute?: boolean;
    subIndicator?: SubIndicatorType;
    mainOverlay?: MainOverlayType;
    showSignals?: boolean;
    dailyCount?: number;
    signalButton?: 'full' | 'compact' | 'none';
    signalToggleTitle?: string;
    showDailyHint?: boolean;
    showResetLatest?: boolean;
    resetLatestActive?: boolean;
    showHistoryBtn?: boolean;
    hideInRangeCost?: boolean;
    compact?: boolean;
    swipeSafe?: boolean;
    framed?: boolean;
    chartTitle?: string;
    allowMinuteFallback?: boolean;
    canOverlayMarket?: boolean;
    intradayBenchmarks?: BenchmarkIntradayOverlay[];
    hideToolbar?: boolean;
    paneSubtitle?: string;
  }>(),
  {
    name: '',
    prevClose: undefined,
    volumeCompare: undefined,
    liveQuote: null,
    strategyTrades: () => [],
    liveSignal: null,
    positionCost: null,
    period: 'minute',
    fixedPeriod: undefined,
    hideMinute: false,
    subIndicator: 'VOL',
    mainOverlay: 'MA',
    showSignals: true,
    dailyCount: undefined,
    signalButton: 'none',
    signalToggleTitle: '在日 K 主图标注历史回测买卖点',
    showDailyHint: false,
    showResetLatest: false,
    resetLatestActive: false,
    showHistoryBtn: false,
    hideInRangeCost: false,
    compact: false,
    swipeSafe: false,
    framed: false,
    chartTitle: undefined,
    allowMinuteFallback: true,
    canOverlayMarket: false,
    intradayBenchmarks: () => [],
    hideToolbar: false,
    paneSubtitle: undefined,
  },
);

const emit = defineEmits<{
  'update:period': [value: PeriodType];
  'update:subIndicator': [value: SubIndicatorType];
  'update:mainOverlay': [value: MainOverlayType];
  'update:showSignals': [value: boolean];
  selectDay: [selection: DailyBarSelection];
  hoverDay: [day: DailyBarItem | null];
  resetLatest: [];
}>();

const settings = useSettingsStore();
const effectivePeriod = computed(() => props.fixedPeriod ?? props.period);
const isMinute = computed(() => effectivePeriod.value === 'minute');
const isDaily = computed(() => effectivePeriod.value === 'daily');

const marketModeShortLabel = computed(() =>
  settings.chartCompareMarketMode === 'weighted' ? '加权' : '领先',
);

function toggleOverlayMarket() {
  void settings.setChartOverlayMarket(!settings.chartOverlayMarket);
}

function toggleOverlayMarketMode() {
  const next = settings.chartCompareMarketMode === 'leading' ? 'weighted' : 'leading';
  void settings.setChartCompareMarketMode(next);
}

const minuteChartRef = ref<InstanceType<typeof MinuteChart> | null>(null);
const klineChartRef = ref<InstanceType<typeof KLineChart> | null>(null);
const minuteRefState = ref<MinuteRefState>({ nearbyMaItems: [], costDisplay: null });
const hoveredDailyBar = ref<DailyBarItem | null>(null);

// 受控 period 同步新浪不支持 1min 自动回落
const periodMirror = ref<PeriodType>(effectivePeriod.value);
watch(effectivePeriod, (v) => {
  periodMirror.value = v;
});
watch(periodMirror, (v) => {
  if (!props.fixedPeriod && v !== props.period) {
    emit('update:period', v);
  }
});
if (props.allowMinuteFallback) {
  useMinuteKUnavailable(periodMirror);
}

watch(
  () => [props.code, props.market] as const,
  () => {
    minuteRefState.value = { nearbyMaItems: [], costDisplay: null };
    hoveredDailyBar.value = null;
  },
);

watch(effectivePeriod, (p) => {
  if (p !== 'daily') {
    hoveredDailyBar.value = null;
  }
});

const marketOverlayLabel = computed(() => {
  if (!props.intradayBenchmarks || props.intradayBenchmarks.length === 0) return '';
  return props.intradayBenchmarks[0]?.label ?? '';
});

const showFramedHeader = computed(() => props.hideToolbar && props.framed && isMinute.value);

const hoveredShortDate = computed(() => hoveredDailyBar.value?.date?.slice(5) ?? '');

function handleHoverDay(day: DailyBarItem | null) {
  hoveredDailyBar.value = day;
  emit('hoverDay', day);
}

function selectDailyBar(date?: string): Promise<boolean> {
  return klineChartRef.value?.selectDailyBar(date) ?? Promise.resolve(false);
}

function scrollToDate(entryDate: string, exitDate?: string): Promise<boolean> {
  return klineChartRef.value?.scrollToDate(entryDate, exitDate) ?? Promise.resolve(false);
}

function scrollToLatest() {
  klineChartRef.value?.scrollToLatest();
}

function zoomBy(scale: number) {
  klineChartRef.value?.zoomBy(scale);
}

defineExpose({ selectDailyBar, scrollToDate, scrollToLatest, zoomBy });
</script>

<template>
  <div class="detail-chart-pane" :class="{ compact, framed, 'hide-toolbar': hideToolbar }">
    <div v-if="!hideToolbar" class="dcp-toolbar" :data-swipe-ignore="swipeSafe ? '' : undefined">
      <div class="dcp-toolbar-group">
        <span v-if="fixedPeriod === 'minute'" class="dcp-pane-pill">分时</span>
        <ChartSwitcher
          v-else
          :model-value="effectivePeriod"
          :hide-minute="hideMinute"
          :compact="compact"
          @update:model-value="emit('update:period', $event)"
        />

        <template v-if="isMinute">
          <MinuteSettingToggle kind="nearby-ma" :compact="compact" />
          <MinuteSettingToggle kind="compare-avg5" :compact="compact" />
          <div v-if="canOverlayMarket" class="dcp-overlay-pair">
            <button
              type="button"
              class="dcp-toggle-btn dcp-bench-market"
              :class="{ active: settings.chartOverlayMarket }"
              :aria-pressed="settings.chartOverlayMarket"
              title="按独立振幅比例叠加当日大盘走势（0% 中轴对齐），用于观察盘中节奏与抗跌承接"
              @click="toggleOverlayMarket"
            >
              大盘线
            </button>
            <button
              v-if="settings.chartOverlayMarket"
              type="button"
              class="dcp-mode-pill"
              title="点击切换上证领先（黄线）/ 上证加权（白线）"
              @click="toggleOverlayMarketMode"
            >
              {{ marketModeShortLabel }}
            </button>
          </div>
        </template>
        <MainOverlaySwitcher
          v-else
          :model-value="mainOverlay"
          :compact="compact"
          @update:model-value="emit('update:mainOverlay', $event)"
        />
      </div>

      <MinuteRefChips
        v-if="isMinute"
        compact
        :hide-in-range-cost="hideInRangeCost"
        :nearby-ma-items="minuteRefState.nearbyMaItems"
        :cost-display="minuteRefState.costDisplay"
        @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
        @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
      />
      <div v-else class="dcp-toolbar-group">
        <button
          v-if="showResetLatest"
          type="button"
          class="dcp-toggle-btn"
          :class="{ active: resetLatestActive }"
          title="平滑复位 K 线视图到最新交易日"
          @click="emit('resetLatest')"
        >
          回到最新
        </button>

        <button
          v-if="isDaily && signalButton !== 'none'"
          type="button"
          class="dcp-toggle-btn"
          :class="{ active: showSignals }"
          :aria-pressed="showSignals"
          :title="signalToggleTitle"
          @click="emit('update:showSignals', !showSignals)"
        >
          {{ signalButton === 'compact' ? '买卖点' : '历史买卖点' }}
        </button>

        <button
          v-if="isDaily && showHistoryBtn"
          type="button"
          class="dcp-hist-btn tabular-nums"
          title="查看该交易日历史分时图（也可双击K线）"
          @click="selectDailyBar(hoveredDailyBar?.date)"
        >
          <History :size="12" aria-hidden="true" />
          <span>{{ hoveredShortDate ? `查 ${hoveredShortDate} 分时` : '查分时' }}</span>
        </button>

        <span v-if="isDaily && showDailyHint" class="dcp-hint">双击K线看分时</span>

        <SubIndicatorSwitcher
          :model-value="subIndicator"
          :compact="compact"
          @update:model-value="emit('update:subIndicator', $event)"
        />
      </div>
    </div>

    <div v-else-if="(paneSubtitle || isMinute) && !framed" class="dcp-subhead">
      <span v-if="paneSubtitle" class="dcp-subtitle">{{ paneSubtitle }}</span>
      <MinuteRefChips
        v-if="isMinute"
        compact
        :hide-in-range-cost="hideInRangeCost"
        :nearby-ma-items="minuteRefState.nearbyMaItems"
        :cost-display="minuteRefState.costDisplay"
        @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
        @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
      />
    </div>

    <slot name="above-chart" />

    <div
      class="dcp-viewport"
      :class="{ framed }"
      :data-chart-pan="swipeSafe ? '' : undefined"
      :title="chartTitle"
    >
      <div v-if="showFramedHeader" class="dcp-framed-head">
        <div class="dcp-head-top">
          <span class="dcp-subtitle">{{ paneSubtitle || '当日分时 · 均价线' }}</span>
          <span class="dcp-head-hint">{{ swipeSafe ? '点按/滑动十字查价' : '移动光标同步联动板块' }}</span>
        </div>
        <MinuteRefChips
          compact
          :hide-in-range-cost="false"
          :nearby-ma-items="minuteRefState.nearbyMaItems"
          :cost-display="minuteRefState.costDisplay"
          :market-label="marketOverlayLabel"
          @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
          @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
        />
      </div>
      <div class="dcp-canvas-wrap">
        <MinuteChart
          v-if="isMinute"
          ref="minuteChartRef"
          :code="code"
          :market="market"
          :name="name"
          :prev-close="prevClose"
          :volume-compare="volumeCompare"
          :position-cost="positionCost"
          :overlay-benchmarks="intradayBenchmarks"
          hide-ref-bar
          :hide-in-range-cost="hideInRangeCost"
          @ref-state="minuteRefState = $event"
        />
        <KLineChart
          v-else
          :key="isDaily ? dailyCount : undefined"
          ref="klineChartRef"
          :code="code"
          :market="market"
          :name="name"
          :period="effectivePeriod"
          :sub-indicator="subIndicator"
          :main-overlay="mainOverlay"
          :live-quote="liveQuote"
          :strategy-trades="strategyTrades"
          :live-signal="liveSignal"
          :position-cost="positionCost"
          :show-signals="showSignals"
          :daily-count="dailyCount"
          @select-day="emit('selectDay', $event)"
          @hover-day="handleHoverDay"
        />
        <slot name="chart-overlay" />
      </div>
    </div>
  </div>
</template>

<style scoped>
.detail-chart-pane {
  --dcp-gap: 8px;
  --dcp-btn-px: 8px;
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: var(--dcp-gap);
}

.detail-chart-pane.compact {
  --dcp-gap: 5px;
  --dcp-btn-px: 6px;
}

.dcp-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--dcp-gap);
  flex-wrap: nowrap;
  overflow-x: auto;
  scrollbar-width: none;
  flex-shrink: 0;
}

@supports (animation-timeline: scroll(self inline)) {
  .compact .dcp-toolbar {
    animation: toolbar-fade linear both;
    animation-timeline: scroll(self inline);
  }
  @keyframes toolbar-fade {
    0%, 95% { mask-image: linear-gradient(to right, black calc(100% - 14px), transparent); }
    100% { mask-image: none; }
  }
}
.dcp-toolbar::-webkit-scrollbar {
  display: none;
}

.dcp-toolbar-group {
  display: inline-flex;
  align-items: center;
  gap: var(--dcp-gap);
  flex-wrap: nowrap;
  flex-shrink: 0;
  min-width: 0;
}

.dcp-pane-pill {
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

.dcp-toggle-btn {
  height: 22px;
  padding: 0 var(--dcp-btn-px);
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

.dcp-toggle-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
}

.dcp-toggle-btn.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.dcp-overlay-pair {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-shrink: 0;
}

.dcp-bench-market.active {
  border-color: #fb923c;
  color: #fb923c;
  background: rgba(251, 146, 60, 0.14);
}

.dcp-mode-pill {
  height: 22px;
  padding: 0 5px;
  border: 1px solid rgba(251, 146, 60, 0.45);
  border-radius: var(--radius-sm);
  background: rgba(251, 146, 60, 0.1);
  color: #fb923c;
  font-size: 10px;
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
  white-space: nowrap;
}

.dcp-mode-pill:hover {
  border-color: #fb923c;
  background: rgba(251, 146, 60, 0.2);
}

:global([data-theme="light"]) .dcp-bench-market.active,
:global([data-theme="light"]) .dcp-mode-pill {
  border-color: #ea580c;
  color: #ea580c;
  background: rgba(234, 88, 12, 0.1);
}

.dcp-hist-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 22px;
  padding: 0 7px;
  border: 1px solid var(--color-accent);
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 11px;
  font-weight: 600;
  font-family: var(--font-sans);
  white-space: nowrap;
  cursor: pointer;
}

.dcp-hist-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

.dcp-hint {
  font-size: 11px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  user-select: none;
}

.dcp-viewport {
  position: relative;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.dcp-subhead {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  min-height: 22px;
  padding: 0 2px;
  flex-shrink: 0;
  overflow: hidden;
}

.dcp-subtitle {
  font-size: 11px;
  font-weight: var(--font-weight-medium);
  color: var(--color-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
}

.dcp-viewport.framed {
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  border-radius: 8px;
  padding: 0;
  overflow: hidden;
}

.dcp-framed-head {
  display: flex;
  flex-direction: column;
  align-items: stretch;
  justify-content: center;
  gap: 2px;
  min-height: 40px;
  padding: 5px 10px;
  border-bottom: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  flex-shrink: 0;
  overflow: hidden;
}

.dcp-head-top {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.dcp-head-hint {
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  opacity: 0.8;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.dcp-canvas-wrap {
  position: relative;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

@media (max-width: 1180px) {
  .dcp-hint {
    display: none;
  }
}
</style>
