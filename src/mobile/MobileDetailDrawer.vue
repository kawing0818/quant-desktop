<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { History, X } from '@lucide/vue';
import type {
  DailyBarItem,
  DailyBarSelection,
  MainOverlayType,
  PeriodType,
  SubIndicatorType,
} from '@/types';
import {
  cnCategory,
  formatCapitalDelta,
  formatCode,
  formatIndexCode,
  formatPrice,
  getQuotePrecision,
  marketTag,
} from '@/utils/format';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import MinuteChart from '@/components/detail/MinuteChart.vue';
import KLineChart from '@/components/detail/KLineChart.vue';
import HistoricalMinuteDialog from '@/components/detail/HistoricalMinuteDialog.vue';
import MainOverlaySwitcher from '@/components/detail/MainOverlaySwitcher.vue';
import MinuteMaToggle from '@/components/detail/MinuteMaToggle.vue';
import CompareAvg5Toggle from '@/components/detail/CompareAvg5Toggle.vue';
import type { MobileTickerItem } from './types';

const props = defineProps<{
  item: MobileTickerItem | null;
}>();

const emit = defineEmits<{
  close: [];
}>();

const PERIOD_TABS: { key: PeriodType; label: string }[] = [
  { key: 'minute', label: '分时' },
  { key: 'daily', label: '日K' },
  { key: 'weekly', label: '周K' },
  { key: 'monthly', label: '月K' },
  { key: '5min', label: '5分' },
  { key: '15min', label: '15分' },
  { key: '30min', label: '30分' },
  { key: '60min', label: '60分' },
  { key: '1min', label: '1分' },
];

const SUB_INDICATORS: { key: SubIndicatorType; label: string }[] = [
  { key: 'VOL', label: '成交量' },
  { key: 'MACD', label: 'MACD' },
  { key: 'KDJ', label: 'KDJ' },
  { key: 'RSI', label: 'RSI' },
];

const activePeriod = ref<PeriodType>('minute');
const activeMainOverlay = ref<MainOverlayType>('MA');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const hoveredDailyBar = ref<DailyBarItem | null>(null);
const historicalSelection = ref<DailyBarSelection | null>(null);
const klineChartRef = ref<InstanceType<typeof KLineChart> | null>(null);

// 切标的或关抽屉时重置历史分时弹窗与悬停日
watch(
  () => props.item?.key,
  (next, prev) => {
    if (next !== prev) {
      historicalSelection.value = null;
      hoveredDailyBar.value = null;
    }
    if (!next) {
      activePeriod.value = 'minute';
    }
  },
);

watch(activePeriod, (p) => {
  if (p !== 'daily') {
    hoveredDailyBar.value = null;
  }
});

// 与桌面端详情页完全一致：一份今昨成交比数据同时喂给标题「较昨」徽标与分时图双副图
const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => props.item?.code ?? ''),
  market: computed(() => props.item?.market ?? ''),
  pollMs: 15_000,
});

const normalizedCode = computed(() => (props.item ? formatIndexCode(props.item.code) : ''));

const displayCode = computed(() => (props.item ? formatCode(props.item.code) : ''));

const badgeText = computed(() => {
  if (!props.item) return '';
  if (props.item.kind === 'index') return '指';
  return marketTag(props.item.code, cnCategory(props.item.code)) || props.item.market;
});

const precision = computed(() =>
  props.item ? getQuotePrecision(normalizedCode.value, props.item.price ?? undefined) : 2,
);

const priceText = computed(() =>
  props.item ? formatPrice(props.item.price, '--', precision.value) : '--',
);

const changeText = computed(() => {
  if (!props.item || props.item.change == null || props.item.change_pct == null) return '--';
  const sign = props.item.change > 0 ? '+' : '';
  const pctSign = props.item.change_pct > 0 ? '+' : '';
  return `${sign}${props.item.change.toFixed(precision.value)} (${pctSign}${props.item.change_pct.toFixed(2)}%)`;
});

const pctClass = computed(() => {
  const pct = props.item?.change_pct;
  if (pct == null || Math.abs(pct) < 1e-6) return 'flat';
  return pct > 0 ? 'up' : 'down';
});

const compareBadge = computed<{ text: string; dir: 'up' | 'down' | '' } | null>(() => {
  const vc = volumeCompare.value;
  if (!vc) return null;
  const deltaText = formatCapitalDelta(vc.latest_turnover_delta);
  const ratio = vc.latest_volume_ratio;
  const ratioText = ratio != null && Number.isFinite(ratio) ? `比 ${ratio.toFixed(2)}` : '';
  const text = deltaText
    ? (ratioText ? `较昨 ${deltaText} · ${ratioText}` : `较昨 ${deltaText}`)
    : ratioText
      ? `量比 ${ratio!.toFixed(2)}`
      : '';
  if (!text) return null;
  const dir: 'up' | 'down' | '' =
    vc.latest_turnover_delta != null
      ? vc.latest_turnover_delta > 0
        ? 'up'
        : vc.latest_turnover_delta < 0
          ? 'down'
          : ''
      : ratio != null
        ? ratio > 1
          ? 'up'
          : ratio < 1
            ? 'down'
            : ''
        : '';
  return { text, dir };
});

const hoveredShortDate = computed(() => {
  const d = hoveredDailyBar.value?.date;
  return d ? d.slice(5) : '';
});

function openHoveredDayMinute() {
  klineChartRef.value?.selectDailyBar(hoveredDailyBar.value?.date);
}
</script>

<template>
  <Teleport to="body">
    <Transition name="drawer-fade">
      <div v-if="item" class="drawer-backdrop" @click.self="emit('close')">
        <div class="drawer-sheet" role="dialog" aria-modal="true" :aria-label="item.name">
          <div class="drawer-handle" aria-hidden="true" />

          <header class="drawer-header">
            <div class="drawer-title-block">
              <div class="drawer-name-row">
                <span class="drawer-badge" :class="{ 'is-index': item.kind === 'index' }">
                  {{ badgeText }}
                </span>
                <h2 class="drawer-name">{{ item.name }}</h2>
                <span class="drawer-code tabular-nums">{{ displayCode }}</span>
              </div>
              <div class="drawer-quote-row tabular-nums">
                <span class="drawer-price" :class="pctClass">{{ priceText }}</span>
                <span class="drawer-change" :class="pctClass">{{ changeText }}</span>
                <span
                  v-if="compareBadge"
                  class="compare-badge"
                  :class="compareBadge.dir"
                >
                  {{ compareBadge.text }}
                </span>
              </div>
            </div>

            <button
              type="button"
              class="drawer-close"
              aria-label="关闭详情"
              @click="emit('close')"
            >
              <X :size="18" />
            </button>
          </header>

          <!-- 周期切换栏：与桌面端完整一致（分时 + 日/周/月K + 1/5/15/30/60分K） -->
          <div class="period-bar" role="tablist" aria-label="周期切换">
            <button
              v-for="tab in PERIOD_TABS"
              :key="tab.key"
              type="button"
              role="tab"
              class="period-tab"
              :class="{ active: activePeriod === tab.key }"
              :aria-selected="activePeriod === tab.key"
              @click="activePeriod = tab.key"
            >
              {{ tab.label }}
            </button>
          </div>

          <!-- 指标与功能工具栏：完全复用桌面端开关 + 日K查当日分时按钮 -->
          <div class="tool-bar">
            <template v-if="activePeriod === 'minute'">
              <div class="tool-group">
                <MinuteMaToggle compact />
                <CompareAvg5Toggle compact />
              </div>
            </template>
            <template v-else>
              <div class="tool-group">
                <MainOverlaySwitcher v-model="activeMainOverlay" compact />
                <div class="sub-switcher" role="tablist" aria-label="副图指标">
                  <button
                    v-for="sub in SUB_INDICATORS"
                    :key="sub.key"
                    type="button"
                    role="tab"
                    class="sub-tab"
                    :class="{ active: activeSubIndicator === sub.key }"
                    :aria-selected="activeSubIndicator === sub.key"
                    @click="activeSubIndicator = sub.key"
                  >
                    {{ sub.label }}
                  </button>
                </div>
              </div>

              <button
                v-if="activePeriod === 'daily'"
                type="button"
                class="hist-btn tabular-nums"
                :disabled="!hoveredDailyBar"
                title="查看该交易日历史分时图（也可双击K线）"
                @click="openHoveredDayMinute"
              >
                <History :size="12" aria-hidden="true" />
                <span>{{ hoveredShortDate ? `${hoveredShortDate}分时` : '查分时' }}</span>
              </button>
            </template>
          </div>

          <!-- 图表画布：直接挂载桌面端 MinuteChart / KLineChart，零功能阉割 -->
          <div class="drawer-chart-wrap">
            <MinuteChart
              v-if="activePeriod === 'minute'"
              :code="item.code"
              :market="item.market"
              :name="item.name"
              :prev-close="item.prev_close ?? undefined"
              :volume-compare="volumeCompare"
            />
            <KLineChart
              v-else
              ref="klineChartRef"
              :code="item.code"
              :market="item.market"
              :name="item.name"
              :period="activePeriod"
              :sub-indicator="activeSubIndicator"
              :main-overlay="activeMainOverlay"
              @select-day="historicalSelection = $event"
              @hover-day="hoveredDailyBar = $event"
            />
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>

  <HistoricalMinuteDialog
    v-if="item"
    :visible="historicalSelection !== null"
    :code="item.code"
    :market="item.market"
    :name="item.name"
    :selection="historicalSelection"
    @close="historicalSelection = null"
  />
</template>

<style scoped>
.drawer-backdrop {
  position: fixed;
  inset: 0;
  z-index: var(--z-modal, 300);
  background: rgba(0, 0, 0, 0.58);
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
}

.drawer-sheet {
  background: var(--color-surface-1);
  border-top: 1px solid var(--color-border-1);
  border-radius: 16px 16px 0 0;
  padding: 6px 10px calc(10px + env(safe-area-inset-bottom, 0px));
  height: 92dvh;
  max-height: 92dvh;
  display: flex;
  flex-direction: column;
  gap: 8px;
  box-shadow: var(--shadow-md);
}

.drawer-handle {
  width: 36px;
  height: 4px;
  border-radius: 2px;
  background: var(--color-border-1);
  margin: 0 auto;
  flex-shrink: 0;
}

.drawer-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
  padding: 0 2px;
  flex-shrink: 0;
}

.drawer-title-block {
  min-width: 0;
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.drawer-name-row {
  display: flex;
  align-items: center;
  gap: 6px;
}

.drawer-badge {
  font-size: 9.5px;
  font-weight: 600;
  padding: 2px 4px;
  border-radius: 3px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  border: 1px solid var(--color-border-0);
}

.drawer-badge.is-index {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  border-color: transparent;
}

.drawer-name {
  margin: 0;
  font-size: 16px;
  font-weight: 700;
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.drawer-code {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
}

.drawer-quote-row {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 6px 8px;
}

.drawer-price {
  font-size: 18px;
  font-weight: 700;
  font-family: var(--font-mono);
}

.drawer-change {
  font-size: 12px;
  font-weight: 600;
  font-family: var(--font-mono);
}

.compare-badge {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
}

.compare-badge.up {
  color: var(--color-up);
  background: var(--color-up-bg);
}

.compare-badge.down {
  color: var(--color-down);
  background: var(--color-down-bg);
}

.drawer-close {
  flex: 0 0 auto;
  width: 30px;
  height: 30px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}

/* ── 周期切换栏 ── */
.period-bar {
  display: flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  background: var(--color-surface-2);
  border-radius: var(--radius-md);
  overflow-x: auto;
  scrollbar-width: none;
  flex-shrink: 0;
}
.period-bar::-webkit-scrollbar {
  display: none;
}

.period-tab {
  flex: 1 0 auto;
  min-width: 40px;
  padding: 4px 8px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.period-tab.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

/* ── 指标与查分时工具栏 ── */
.tool-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  flex-wrap: wrap;
  flex-shrink: 0;
}

.tool-group {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.sub-switcher {
  display: inline-flex;
  gap: 2px;
  padding: 2px;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
}

.sub-tab {
  padding: 2px 7px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11px;
  line-height: 1.4;
  white-space: nowrap;
  cursor: pointer;
}

.sub-tab.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.hist-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 3px 8px;
  border: 1px solid var(--color-accent);
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 11px;
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
}

.hist-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}

/* ── 图表容器（由 flex 填满剩余空间，确保分时双副图/K线副图全部清晰可见） ── */
.drawer-chart-wrap {
  flex: 1;
  min-height: 280px;
  width: 100%;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  overflow: hidden;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }

.drawer-fade-enter-active,
.drawer-fade-leave-active {
  transition: opacity 180ms ease;
}

.drawer-fade-enter-active .drawer-sheet,
.drawer-fade-leave-active .drawer-sheet {
  transition: transform 200ms ease;
}

.drawer-fade-enter-from,
.drawer-fade-leave-to {
  opacity: 0;
}

.drawer-fade-enter-from .drawer-sheet,
.drawer-fade-leave-to .drawer-sheet {
  transform: translateY(100%);
}
</style>
