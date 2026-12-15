<script setup lang="ts">
import { ref, computed, watch } from 'vue';
import type { IndexQuote, PeriodType, SubIndicatorType, MainOverlayType, DailyBarSelection } from '@/types';
import { formatCapitalDelta, formatPrice, formatVolume, formatIndexCode } from '@/utils/format';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import MinuteChart, { type MinuteRefState } from './MinuteChart.vue';
import MinuteRefChips from './MinuteRefChips.vue';
import KLineChart from './KLineChart.vue';
import HistoricalMinuteDialog from './HistoricalMinuteDialog.vue';
import ChartSwitcher from './ChartSwitcher.vue';
import SubIndicatorSwitcher from './SubIndicatorSwitcher.vue';
import MainOverlaySwitcher from './MainOverlaySwitcher.vue';
import MinuteMaToggle from './MinuteMaToggle.vue';
import CompareAvg5Toggle from './CompareAvg5Toggle.vue';

const props = defineProps<{
  index: IndexQuote;
}>();

const emit = defineEmits<{
  close: [];
}>();

const isUp = computed(() => props.index.change_pct >= 0);

const activePeriod = ref<PeriodType>('minute');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const activeMainOverlay = ref<MainOverlayType>('MA');
const historicalSelection = ref<DailyBarSelection | null>(null);
const minuteChartRef = ref<InstanceType<typeof MinuteChart> | null>(null);
const minuteRefState = ref<MinuteRefState>({ nearbyMaItems: [], costDisplay: null });

watch(() => props.index.code, () => {
  historicalSelection.value = null;
  minuteRefState.value = { nearbyMaItems: [], costDisplay: null };
});

// 新浪数据源不支持 1 分钟：若正在查看 1 分钟时切到新浪，自动回落到 5 分钟。
useMinuteKUnavailable(activePeriod);

// Esc 关闭详情（面板挂载期间才监听）
useEscapeKey(() => emit('close'));

const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => props.index.code),
  market: 'CN',
});

// 指数摘要卡片（有今昨对比数据时扩展为 6 列，新增「较昨同期」放量/缩量资金卡片）
const statCards = computed(() => {
  const cards: Array<{ label: string; value: string; sub?: string; up: boolean | undefined; title?: string }> = [
    {
      label: '最新价',
      value: formatPrice(props.index.price),
      up: isUp.value,
    },
    {
      label: '涨跌额',
      value: `${isUp.value ? '+' : ''}${formatPrice(props.index.change)}`,
      up: isUp.value,
    },
    {
      label: '涨跌幅',
      value: `${isUp.value ? '+' : ''}${props.index.change_pct.toFixed(2)}%`,
      up: isUp.value,
    },
    {
      label: '成交量',
      value: formatVolume(props.index.volume),
      up: undefined,
    },
    {
      label: '成交额',
      value: props.index.turnover >= 100000000
        ? (props.index.turnover / 100000000).toFixed(2) + '亿'
        : (props.index.turnover / 10000).toFixed(2) + '万',
      up: undefined,
    },
  ];

  const vc = volumeCompare.value;
  if (vc) {
    const deltaText = formatCapitalDelta(vc.latest_turnover_delta);
    const ratio = vc.latest_volume_ratio;
    if (deltaText || ratio != null) {
      const ratioSub = ratio != null && Number.isFinite(ratio) ? `比 ${ratio.toFixed(2)}` : undefined;
      const dir =
        vc.latest_turnover_delta != null
          ? vc.latest_turnover_delta > 0
            ? true
            : vc.latest_turnover_delta < 0
              ? false
              : undefined
          : ratio != null
            ? ratio > 1
              ? true
              : ratio < 1
                ? false
                : undefined
            : undefined;
      cards.push({
        label: '较昨同期',
        value: deltaText || (ratio != null ? `${ratio.toFixed(2)}x` : '--'),
        sub: deltaText ? ratioSub : undefined,
        up: dir,
        title: `对比上一交易日 (${vc.prev_date}) 同一分钟累计成交`,
      });
    }
  }
  return cards;
});
</script>

<template>
  <div class="index-detail">
    <div class="detail-header">
      <div class="detail-title">
        <span class="detail-name">{{ index.name }}</span>
        <span class="detail-code">{{ formatIndexCode(index.code) }}</span>
      </div>
      <button class="detail-close" @click="emit('close')" aria-label="关闭指数详情">&times;</button>
    </div>

    <div class="detail-body">
      <!-- 摘要卡片网格 -->
      <div class="summary-grid" :class="{ 'cols-6': statCards.length === 6 }">
        <div
          v-for="card in statCards"
          :key="card.label"
          class="summary-card"
          :class="{
            'card-up': card.up === true,
            'card-down': card.up === false,
          }"
          :title="card.title"
        >
          <span class="card-label">{{ card.label }}</span>
          <span class="card-value-row">
            <span
              class="card-value tabular-nums"
              :class="{
                'up': card.up === true,
                'down': card.up === false,
              }"
            >{{ card.value }}</span>
            <span v-if="card.sub" class="card-sub tabular-nums">{{ card.sub }}</span>
          </span>
        </div>
      </div>

      <!-- 全宽图表 -->
      <div class="chart-section">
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
          <MinuteRefChips
            v-if="activePeriod === 'minute'"
            compact
            :nearby-ma-items="minuteRefState.nearbyMaItems"
            :cost-display="minuteRefState.costDisplay"
            @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
            @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
          />
          <div v-else class="chart-toolbar-group">
            <span v-if="activePeriod === 'daily'" class="kline-hint">双击K线看分时</span>
            <SubIndicatorSwitcher v-model="activeSubIndicator" />
          </div>
        </div>
        <MinuteChart
          v-if="activePeriod === 'minute'"
          ref="minuteChartRef"
          :code="index.code"
          market="CN"
          :name="index.name"
          :prev-close="index.price - index.change"
          :volume-compare="volumeCompare"
          hide-ref-bar
          @ref-state="minuteRefState = $event"
        />
        <KLineChart
          v-else
          :code="index.code"
          market="CN"
          :name="index.name"
          :period="activePeriod"
          :sub-indicator="activeSubIndicator"
          :main-overlay="activeMainOverlay"
          :live-quote="{ price: index.price, volume: index.volume }"
          @select-day="historicalSelection = $event"
        />
      </div>
    </div>

    <HistoricalMinuteDialog
      :visible="historicalSelection !== null"
      :code="index.code"
      market="CN"
      :name="index.name"
      :selection="historicalSelection"
      @close="historicalSelection = null"
    />
  </div>
</template>

<style scoped>
.index-detail {
  position: absolute;
  top: 100%;
  left: 0;
  right: 0;
  z-index: 10;
  border-top: 1px solid var(--color-border, rgba(255,255,255,0.08));
  background: var(--color-surface-1);
  padding: 12px 16px;
  /* 确定高度（而不是 max-height）才能让图表 flex 到剩余空间。上限同时受两条约束：
     560px 是桌面上的舒适高度，100vh - 160px 保证小视口下不压到状态栏。
     内容极短时由 overflow-y 兜底滚动，图表本身不再溢出。 */
  height: min(560px, calc(100vh - 160px));
  display: flex;
  flex-direction: column;
  overflow-y: auto;
  box-shadow: 0 4px 12px rgba(0,0,0,0.3);
}

.detail-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  flex-shrink: 0;
  margin-bottom: 12px;
}

.detail-title {
  display: flex;
  align-items: baseline;
  gap: 8px;
}

.detail-name {
  font-size: 15px;
  font-weight: 600;
  color: var(--color-text-primary);
}

.detail-code {
  font-size: 12px;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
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

.detail-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

/* 摘要卡片网格 */
.summary-grid {
  display: grid;
  grid-template-columns: repeat(5, 1fr);
  gap: 8px;
  flex-shrink: 0;
}

.summary-grid.cols-6 {
  grid-template-columns: repeat(6, 1fr);
}

.card-value-row {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  min-width: 0;
}

.card-sub {
  font-size: 10px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  white-space: nowrap;
}

.summary-card {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 8px 10px;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  transition: background var(--transition-fast);
}

.summary-card.card-up {
  background: var(--color-up-bg);
}
.summary-card.card-down {
  background: var(--color-down-bg);
}

.card-label {
  font-size: 10px;
  color: var(--color-text-tertiary);
}

.card-value {
  font-size: 14px;
  font-weight: 600;
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
  color: var(--color-text-primary);
}

.card-value.up { color: var(--color-up); }
.card-value.down { color: var(--color-down); }

.chart-section {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.chart-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 8px;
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

/* 矮视口收紧留白，摘要卡与标题各让出几像素给图表 */
@media (max-height: 820px) {
  .index-detail {
    padding: 8px 16px 10px;
  }
  .detail-header {
    margin-bottom: 8px;
  }
  .detail-body {
    gap: 8px;
  }
  .summary-card {
    padding: 6px 8px;
  }
}
</style>
