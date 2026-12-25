<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted, h } from 'vue';
import { NButton, useNotification } from 'naive-ui';
import {
  ChevronRight,
  PanelRightClose,
  PanelRightOpen,
  X,
} from '@lucide/vue';
import { useTickerHistory } from '@/composables/useTickerHistory';
import type {
  WatchItem,
  PeriodType,
  SubIndicatorType,
  MainOverlayType,
} from '@/types';
import { useQuoteStore } from '@/stores/quote';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import { provideBoardAxis } from '@/composables/boardAxis';
import { stockForBoards } from '@/utils/boardTrends';
import { formatCode, formatPrice, cnCategory, getQuotePrecision } from '@/utils/format';
import {
  bestStrategyTrades,
  calcPositionPnlPct,
  isStrategyEligible,
  supportsPosition,
} from '@/utils/strategyFormat';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import PositionDialog from '@/components/watchlist/PositionDialog.vue';
import MarketOverviewBody from '@/components/market/MarketOverviewBody.vue';
import StockSummary from './StockSummary.vue';
import DepthPanel from './DepthPanel.vue';
import ChartSwitcher from './ChartSwitcher.vue';
import MainOverlaySwitcher from './MainOverlaySwitcher.vue';
import SubIndicatorSwitcher from './SubIndicatorSwitcher.vue';
import DetailChartPane from './DetailChartPane.vue';
import DetailSignalStrip from './DetailSignalStrip.vue';
import PositionPillButton from './PositionPillButton.vue';
import HistoricalMinuteDialog from './HistoricalMinuteDialog.vue';

const DUAL_STORAGE_KEY = 'qd_desktop_detail_dual';
const BOARD_STORAGE_KEY = 'qd_desktop_board_expanded';

function loadBoolPref(key: string, fallback: boolean): boolean {
  try {
    const raw = localStorage.getItem(key);
    if (raw === '1') return true;
    if (raw === '0') return false;
  } catch {
    // ignore storage errors
  }
  return fallback;
}

function saveBoolPref(key: string, val: boolean) {
  try {
    localStorage.setItem(key, val ? '1' : '0');
  } catch {
    // ignore storage errors
  }
}

const props = withDefaults(
  defineProps<{
    item: WatchItem;
    items?: WatchItem[];
    embedded?: boolean;
  }>(),
  {
    embedded: false,
  },
);

const emit = defineEmits<{
  close: [];
  select: [item: WatchItem];
  backtest: [];
}>();

const quoteStore = useQuoteStore();
const settings = useSettingsStore();
const strategyStore = useStrategyStore();
const notification = useNotification();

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
const tradeCount = computed(
  () => strategyProfile.value?.trade_count ?? liveSignal.value?.backtest_trade_count,
);
const isUp = computed(() => (quote.value?.change_pct ?? 0) >= 0);

const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => props.item.code),
  market: computed(() => props.item.market),
});

// 单图 / 双图切换（默认双图，本地持久化）
const isDual = ref<boolean>(loadBoolPref(DUAL_STORAGE_KEY, true));
function setDual(next: boolean) {
  if (isDual.value === next) return;
  isDual.value = next;
  saveBoolPref(DUAL_STORAGE_KEY, next);
}

const singlePeriod = ref<PeriodType>('minute');
const klinePeriod = ref<PeriodType>('daily');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const activeMainOverlay = ref<MainOverlayType>('MA');

const historyPeriod = computed({
  get: () => (isDual.value ? klinePeriod.value : singlePeriod.value),
  set: (p: PeriodType) => {
    if (isDual.value) klinePeriod.value = p;
    else singlePeriod.value = p;
  },
});

useMinuteKUnavailable(singlePeriod);
useMinuteKUnavailable(klinePeriod);

const {
  markers: showSignalMarkers,
  dailyCount,
  onSymbolChange,
  setHistoryMarkers,
  historicalSelection,
  openMinute,
  closeMinute,
} = useTickerHistory(historyPeriod, { scope: 'desktop' });

// 关联板块分时联动（右侧分时图与下方关联板块十字线同步）
const boardStock = computed(() =>
  stockForBoards({ kind: 'stock', market: props.item.market, code: props.item.code }),
);
provideBoardAxis(() => boardStock.value);

const PERIOD_LABELS: Record<PeriodType, string> = {
  minute: '当日分时 · 均价线',
  daily: '日K走势',
  weekly: '周K走势',
  monthly: '月K走势',
  '1min': '1分K走势',
  '5min': '5分K走势',
  '15min': '15分K走势',
  '30min': '30分K走势',
  '60min': '60分K走势',
};
const primaryPaneSubtitle = computed(() => PERIOD_LABELS[historyPeriod.value] ?? '日K走势');
const marketModeLabel = computed(() =>
  settings.chartCompareMarketMode === 'weighted' ? '上证加权' : '上证领先',
);
function toggleMarketMode() {
  const next = settings.chartCompareMarketMode === 'leading' ? 'weighted' : 'leading';
  void settings.setChartCompareMarketMode(next);
}

const layersOpen = ref(false);
const layersAnchorRef = ref<HTMLElement | null>(null);
const showCostLine = ref<boolean>(loadBoolPref('qd_desktop_show_cost_line', true));
function toggleShowCostLine() {
  showCostLine.value = !showCostLine.value;
  saveBoolPref('qd_desktop_show_cost_line', showCostLine.value);
}
function onLayersDocPointerDown(e: PointerEvent) {
  if (!layersOpen.value) return;
  const target = e.target as Node | null;
  if (layersAnchorRef.value?.contains(target)) return;
  layersOpen.value = false;
}

const boardExpanded = ref<boolean>(loadBoolPref(BOARD_STORAGE_KEY, true));
function toggleBoardExpanded() {
  boardExpanded.value = !boardExpanded.value;
  saveBoolPref(BOARD_STORAGE_KEY, boardExpanded.value);
}

// 盘口侧栏：宽屏默认展开，<= 1280px 自动收起；窄屏点「展开盘口」走右侧浮层抽屉不挤压图表
const isNarrowViewport = ref(false);
const userShowSide = ref(true);
const showSide = ref(true);
let narrowMq: MediaQueryList | null = null;

function applyViewportWidth(matches: boolean) {
  isNarrowViewport.value = matches;
  if (matches) {
    showSide.value = false;
  } else {
    showSide.value = userShowSide.value;
  }
}

function handleMediaChange(e: MediaQueryListEvent) {
  applyViewportWidth(e.matches);
}

function toggleSidePanel() {
  showSide.value = !showSide.value;
  if (!isNarrowViewport.value) {
    userShowSide.value = showSide.value;
  }
}

const showSideOverlay = computed(() => isNarrowViewport.value && showSide.value);
const showSideInline = computed(() => !isNarrowViewport.value && showSide.value);

const index = computed(() => props.items?.findIndex((item) => item.id === props.item.id) ?? -1);
function navigate(offset: number) {
  const item = props.items?.[index.value + offset];
  if (item && index.value >= 0) emit('select', item);
}

function onKey(event: KeyboardEvent) {
  if (
    !event.altKey ||
    !['ArrowUp', 'ArrowDown'].includes(event.key) ||
    event.defaultPrevented ||
    showPositionDialog.value ||
    historicalSelection.value ||
    document.querySelector('[role="dialog"], .n-modal') ||
    (event.target instanceof HTMLElement &&
      (event.target.isContentEditable || event.target.closest('input, textarea, select')))
  ) {
    return;
  }
  event.preventDefault();
  navigate(event.key === 'ArrowUp' ? -1 : 1);
}

onMounted(() => {
  window.addEventListener('keydown', onKey);
  document.addEventListener('pointerdown', onLayersDocPointerDown, true);
  if (typeof window.matchMedia === 'function') {
    narrowMq = window.matchMedia('(max-width: 1280px)');
    applyViewportWidth(narrowMq.matches);
    narrowMq.addEventListener('change', handleMediaChange);
  }
});

onUnmounted(() => {
  window.removeEventListener('keydown', onKey);
  document.removeEventListener('pointerdown', onLayersDocPointerDown, true);
  narrowMq?.removeEventListener('change', handleMediaChange);
  narrowMq = null;
});

const showPositionDialog = ref(false);

async function handleQuickClearPosition() {
  const prev = position.value ? { ...position.value } : null;
  if (!prev) return;
  const stockName = props.item.name;
  try {
    await strategyStore.removePosition(props.item.code, props.item.market);
    let undone = false;
    const notice = notification.create({
      title: '已清除持仓',
      content: `已清除 ${stockName} 的持仓记录`,
      duration: 5000,
      keepAliveOnHover: true,
      action: () =>
        h(
          NButton,
          {
            text: true,
            type: 'primary',
            size: 'small',
            onClick: async () => {
              if (undone) return;
              undone = true;
              notice.destroy();
              try {
                await strategyStore.savePosition({
                  code: prev.code,
                  market: prev.market,
                  costPrice: prev.cost_price,
                  quantity: prev.quantity,
                  stopLossPct: prev.stop_loss_pct,
                  takeProfitPct: prev.take_profit_pct,
                  stopLossPrice: prev.stop_loss_price,
                  entryDate: prev.entry_date,
                  autoStopPrice: prev.auto_stop_price,
                  partialTpDone: prev.partial_tp_done,
                });
              } catch (e) {
                console.error('[StockDetail] undo clear position failed:', e);
              }
            },
          },
          { default: () => '撤销' },
        ),
    });
  } catch (e) {
    console.error('[StockDetail] removePosition failed:', e);
  }
}

const isRadarEligible = computed(
  () => props.item.market.toUpperCase() === 'CN' && cnCategory(props.item.code) !== 'ZS',
);

const { canOverlayMarket, intradayBenchmarks } = useMarketRhythmOverlay({
  code: computed(() => props.item.code),
  market: computed(() => props.item.market),
  enabled: isRadarEligible,
  isMinute: computed(() => isDual.value || singlePeriod.value === 'minute'),
});

watch(
  () => [props.item.code, props.item.market] as const,
  ([code, market]) => {
    onSymbolChange();
    if (isStrategyEligible(code, market)) {
      void strategyStore.fetchStockDetail(code, market);
    }
  },
  { immediate: true },
);

// 非嵌入模式（或窄屏抽屉/图层菜单展开时）支持 Esc 关闭
useEscapeKey(() => {
  if (layersOpen.value) {
    layersOpen.value = false;
    return;
  }
  if (showSideOverlay.value) {
    showSide.value = false;
    return;
  }
  if (!props.embedded) emit('close');
});
</script>

<template>
  <div class="stock-detail" :class="{ embedded: props.embedded }">
    <!-- Top Stock Header -->
    <header class="detail-header">
      <div class="dh-left">
        <MarketTag :code="item.code" :category="cnCategory(item.code)" />
        <h2 class="dh-name" :title="item.name">{{ item.name }}</h2>
        <span class="dh-code tabular-nums">{{ formatCode(item.code) }}</span>

        <template v-if="quote">
          <span class="dh-price tabular-nums" :class="isUp ? 'up' : 'down'">
            {{ formatPrice(quote.price, '--', pricePrecision) }}
          </span>
          <span class="dh-chg tabular-nums" :class="isUp ? 'up' : 'down'">
            {{ isUp ? '+' : '' }}{{ formatPrice(quote.change, '--', pricePrecision) }}
            ({{ isUp ? '+' : '' }}{{ quote.change_pct.toFixed(2) }}%)
          </span>
        </template>
      </div>

      <div class="dh-right">
        <PositionPillButton
          v-if="canPosition"
          clearable
          :cost-price="position?.cost_price"
          :pnl-pct="positionPnlPct"
          :precision="pricePrecision"
          @click="showPositionDialog = true"
          @clear="handleQuickClearPosition"
        />

        <div class="layout-seg" role="radiogroup" aria-label="图表布局切换">
          <button
            type="button"
            role="radio"
            class="layout-seg-btn"
            :class="{ active: !isDual }"
            :aria-checked="!isDual"
            title="单图模式"
            @click="setDual(false)"
          >
            单图
          </button>
          <button
            type="button"
            role="radio"
            class="layout-seg-btn"
            :class="{ active: isDual }"
            :aria-checked="isDual"
            title="双图并排：左K线 + 右分时"
            @click="setDual(true)"
          >
            双图
          </button>
        </div>

        <button
          v-if="isEligible"
          type="button"
          class="dh-action-btn accent"
          :title="tradeCount != null ? `查看历史回测（共 ${tradeCount} 笔）` : '查看历史回测'"
          @click="emit('backtest')"
        >
          <span>回测复盘</span>
          <ChevronRight :size="13" aria-hidden="true" />
        </button>

        <button
          type="button"
          class="dh-action-btn"
          :class="{ active: showSide }"
          :title="showSide ? '收起盘口与指标' : '展开盘口与指标'"
          @click="toggleSidePanel"
        >
          <PanelRightClose v-if="showSide" :size="14" aria-hidden="true" />
          <PanelRightOpen v-else :size="14" aria-hidden="true" />
          <span class="side-toggle-label">{{ showSide ? '收起盘口' : '展开盘口' }}</span>
        </button>

        <button
          v-if="!props.embedded"
          type="button"
          class="detail-close"
          aria-label="关闭详情"
          @click="emit('close')"
        >
          <X :size="16" aria-hidden="true" />
        </button>
      </div>
    </header>

    <!-- Fixed-height Signal Strip Slot (prevents vertical shift on stock switch) -->
    <div class="signal-slot">
      <DetailSignalStrip
        v-if="liveSignal"
        class="signal-slot-strip"
        :signal="liveSignal"
        :precision="pricePrecision"
      />
      <div v-else class="signal-quiet-line">
        <span class="quiet-dot" aria-hidden="true" />
        <span>{{ isEligible ? '趋势雷达静默监控中 · 当前无触发信号' : '该品种暂未纳入策略信号雷达' }}</span>
      </div>
    </div>

    <!-- Main Workspace Grid -->
    <div
      class="detail-workspace-grid"
      :class="{ 'hide-side': !showSideInline }"
    >
      <div class="chart-workspace">
        <div class="chart-shell">
          <div class="chart-toolbar">
            <div class="tb-left">
              <ChartSwitcher
                v-model="historyPeriod"
                :hide-minute="isDual"
                compact
              />
              <MainOverlaySwitcher
                v-if="isDual || singlePeriod !== 'minute'"
                v-model="activeMainOverlay"
                compact
              />
              <SubIndicatorSwitcher
                v-if="isDual || singlePeriod !== 'minute'"
                v-model="activeSubIndicator"
                compact
              />
            </div>

            <div class="tb-right">
              <span class="tb-hint">拖拽平移 · 滚轮缩放 · 双击日K查分时</span>
              <div ref="layersAnchorRef" class="popover-anchor">
                <button
                  type="button"
                  class="layers-trigger-btn"
                  :class="{ open: layersOpen }"
                  :aria-expanded="layersOpen"
                  @click.stop="layersOpen = !layersOpen"
                >
                  图层与叠加 ▾
                </button>
                <div v-if="layersOpen" class="layers-menu" role="menu">
                  <button
                    type="button"
                    class="layer-item"
                    :class="{ on: settings.minuteShowNearbyMa }"
                    @click="settings.setMinuteShowNearbyMa(!settings.minuteShowNearbyMa)"
                  >
                    <span>分时最近日线均线</span>
                    <span class="chk">{{ settings.minuteShowNearbyMa ? '✓' : '' }}</span>
                  </button>
                  <button
                    type="button"
                    class="layer-item"
                    :class="{ on: settings.minuteShowCompareAvg5 }"
                    @click="settings.setMinuteShowCompareAvg5(!settings.minuteShowCompareAvg5)"
                  >
                    <span>今昨量比 · 5日均量线</span>
                    <span class="chk">{{ settings.minuteShowCompareAvg5 ? '✓' : '' }}</span>
                  </button>
                  <template v-if="canOverlayMarket">
                    <button
                      type="button"
                      class="layer-item"
                      :class="{ on: settings.chartOverlayMarket }"
                      @click="settings.setChartOverlayMarket(!settings.chartOverlayMarket)"
                    >
                      <span>分时叠加 · 大盘对照线</span>
                      <span class="chk">{{ settings.chartOverlayMarket ? '✓' : '' }}</span>
                    </button>
                    <button
                      type="button"
                      class="layer-item"
                      @click="toggleMarketMode"
                    >
                      <span class="layer-sub-label">大盘口径</span>
                      <span class="layer-mode-badge">{{ marketModeLabel }}</span>
                    </button>
                  </template>
                  <template v-if="isEligible || canPosition">
                    <div class="layer-sep" />
                    <button
                      v-if="isEligible"
                      type="button"
                      class="layer-item"
                      :class="{ on: showSignalMarkers }"
                      @click="setHistoryMarkers(!showSignalMarkers)"
                    >
                      <span>日K标注 · 历史买卖点 B/S</span>
                      <span class="chk">{{ showSignalMarkers ? '✓' : '' }}</span>
                    </button>
                    <button
                      v-if="canPosition"
                      type="button"
                      class="layer-item"
                      :class="{ on: showCostLine }"
                      @click="toggleShowCostLine"
                    >
                      <span>图表叠加 · 持仓成本线</span>
                      <span class="chk">{{ showCostLine ? '✓' : '' }}</span>
                    </button>
                  </template>
                </div>
              </div>
            </div>
          </div>

          <div class="chart-canvas-grid" :class="{ dual: isDual }">
            <DetailChartPane
              v-model:period="historyPeriod"
              v-model:sub-indicator="activeSubIndicator"
              v-model:main-overlay="activeMainOverlay"
              :daily-count="dailyCount"
              :show-signals="showSignalMarkers"
              @update:show-signals="setHistoryMarkers"
              :code="item.code"
              :market="item.market"
              :name="item.name"
              :prev-close="quote ? quote.price - quote.change : undefined"
              :volume-compare="volumeCompare"
              :live-quote="
                quote
                  ? {
                      price: quote.price,
                      open: quote.open,
                      high: quote.high,
                      low: quote.low,
                      volume: quote.volume,
                    }
                  : null
              "
              :strategy-trades="bestStrategyTrades(strategyProfile)"
              :live-signal="liveSignal"
              :position-cost="showCostLine ? (position?.cost_price ?? null) : null"
              :can-overlay-market="canOverlayMarket"
              :intraday-benchmarks="intradayBenchmarks"
              :hide-minute="isDual"
              :compact="isDual"
              hide-toolbar
              :pane-subtitle="primaryPaneSubtitle"
              framed
              :signal-button="isEligible ? (isDual ? 'compact' : 'full') : 'none'"
              show-daily-hint
              hide-in-range-cost
              :allow-minute-fallback="false"
              @select-day="openMinute"
            />

            <DetailChartPane
              v-if="isDual"
              fixed-period="minute"
              :code="item.code"
              :market="item.market"
              :name="item.name"
              :prev-close="quote ? quote.price - quote.change : undefined"
              :volume-compare="volumeCompare"
              :position-cost="showCostLine ? (position?.cost_price ?? null) : null"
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
        </div>

        <div v-if="boardStock" class="linked-board-card">
          <MarketOverviewBody
            :stock="boardStock"
            :dual="isDual"
            :expanded="boardExpanded"
            @toggle="toggleBoardExpanded"
          />
        </div>
      </div>

      <!-- Inline Right Side Panel (> 1180px) -->
      <aside v-if="showSideInline" class="side-panel" aria-label="行情摘要与五档盘口">
        <StockSummary v-if="quote" :quote="quote" :volume-compare="volumeCompare" />
        <DepthPanel :code="item.code" :market="item.market" />
      </aside>

      <!-- Overlay Side Drawer (<= 1180px when expanded) -->
      <template v-if="showSideOverlay">
        <div class="side-drawer-backdrop" @click="showSide = false" />
        <aside class="side-panel is-overlay" aria-label="行情摘要与五档盘口">
          <div class="drawer-head">
            <span>盘口与指标</span>
            <button
              type="button"
              class="drawer-close"
              aria-label="收起盘口抽屉"
              @click="showSide = false"
            >
              <X :size="14" aria-hidden="true" />
            </button>
          </div>
          <StockSummary v-if="quote" :quote="quote" :volume-compare="volumeCompare" />
          <DepthPanel :code="item.code" :market="item.market" />
        </aside>
      </template>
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
      @close="closeMinute"
    />
  </div>
</template>

<style scoped>
.stock-detail {
  flex: 1;
  height: 100%;
  min-width: 0;
  min-height: 0;
  max-height: none;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px 14px;
  background: var(--color-surface-0);
  overflow: hidden;
  container-type: inline-size;
  container-name: stock-detail;
}

.stock-detail:not(.embedded) {
  border-top: 1px solid var(--color-border-0);
}

/* ── Header ── */
.detail-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-shrink: 0;
  min-height: 30px;
}

.dh-left {
  display: flex;
  align-items: baseline;
  gap: 7px;
  min-width: 0;
  overflow: hidden;
  flex-wrap: nowrap;
}

.dh-name {
  margin: 0;
  font-size: 18px;
  font-weight: var(--font-weight-bold);
  color: var(--color-text-primary);
  letter-spacing: -0.01em;
  line-height: 1.2;
  white-space: nowrap;
  flex-shrink: 0;
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
}

.dh-code {
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
}

.dh-price {
  font-family: var(--font-mono);
  font-size: 20px;
  font-weight: var(--font-weight-bold);
  line-height: 1.1;
  margin-left: 4px;
  white-space: nowrap;
  flex-shrink: 0;
}

.dh-chg {
  font-family: var(--font-mono);
  font-size: 12.5px;
  font-weight: var(--font-weight-semibold);
  white-space: nowrap;
  flex-shrink: 0;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }

.dh-right {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
  white-space: nowrap;
}

.layout-seg {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  border-radius: 7px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
}

.layout-seg-btn {
  height: 20px;
  padding: 0 8px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
  font-size: 11px;
  font-weight: var(--font-weight-medium);
  line-height: 1;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), box-shadow var(--transition-fast);
}

.layout-seg-btn:hover {
  color: var(--color-text-primary);
}

.layout-seg-btn.active {
  background: var(--color-surface-1);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
  box-shadow: var(--shadow-sm);
}

.dh-action-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 8px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-medium);
  cursor: pointer;
  white-space: nowrap;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}

.dh-action-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}

.dh-action-btn.accent {
  border-color: var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}

.dh-action-btn.active {
  color: var(--color-text-primary);
  background: var(--color-surface-2);
}

.detail-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
}

.detail-close:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

/* ── Fixed-height Signal Slot ── */
.signal-slot {
  height: 30px;
  flex-shrink: 0;
  display: flex;
  align-items: center;
  padding: 0 10px;
  border-radius: var(--radius-md);
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  overflow: hidden;
}

.signal-slot-strip {
  width: 100%;
  padding: 0;
}

.signal-quiet-line {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 11.5px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.quiet-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-text-tertiary);
  opacity: 0.45;
  flex-shrink: 0;
}

/* ── Workspace Grid ── */
.detail-workspace-grid {
  position: relative;
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr) 244px;
  gap: 10px;
}

.detail-workspace-grid.hide-side {
  grid-template-columns: minmax(0, 1fr);
}

.chart-workspace {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.chart-shell {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px 12px;
  border-radius: 10px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  box-shadow: var(--shadow-sm);
  overflow: hidden;
  container-type: inline-size;
  container-name: chart-shell;
}

.chart-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  height: 30px;
  min-width: 0;
  flex-shrink: 0;
  flex-wrap: nowrap;
}

.chart-toolbar :deep(.tab-switcher) {
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  border-radius: 7px;
}

.chart-shell :deep(.dcp-viewport.framed) {
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  border-radius: 8px;
}

.tb-left {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 1 1 0;
  min-width: 0;
  overflow-x: auto;
  scrollbar-width: none;
  white-space: nowrap;
}

.tb-left::-webkit-scrollbar {
  display: none;
}

.tb-right {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
  white-space: nowrap;
}

.tb-hint {
  font-size: 11px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  user-select: none;
}

.popover-anchor {
  position: relative;
}

.layers-trigger-btn {
  height: 24px;
  padding: 0 9px;
  border: 1px solid transparent;
  border-radius: 6px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-semibold);
  cursor: pointer;
  white-space: nowrap;
  transition: background var(--transition-fast), border-color var(--transition-fast);
}

.layers-trigger-btn:hover,
.layers-trigger-btn.open {
  background: color-mix(in srgb, var(--color-accent) 22%, transparent);
}

.layers-menu {
  position: absolute;
  top: calc(100% + 6px);
  right: 0;
  width: 224px;
  padding: 6px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-1);
  border-radius: 10px;
  box-shadow: var(--shadow-md);
  z-index: 40;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.layer-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  padding: 7px 8px;
  border: none;
  border-radius: 7px;
  background: transparent;
  font-family: var(--font-sans);
  font-size: 12px;
  color: var(--color-text-secondary);
  text-align: left;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.layer-item:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.layer-item .chk {
  width: 15px;
  height: 15px;
  border-radius: 4px;
  border: 1.5px solid var(--color-border-1);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 10px;
  color: #ffffff;
  flex-shrink: 0;
}

.layer-item.on .chk {
  background: var(--color-accent);
  border-color: var(--color-accent);
}

.layer-sub-label {
  padding-left: 10px;
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.layer-mode-badge {
  padding: 1px 6px;
  border-radius: 4px;
  font-size: 10.5px;
  font-weight: var(--font-weight-semibold);
  background: color-mix(in srgb, var(--color-cost-line) 14%, transparent);
  color: var(--color-cost-line);
}

.layer-sep {
  height: 1px;
  background: var(--color-border-0);
  margin: 4px 6px;
}

.chart-canvas-grid {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 10px;
}

.chart-canvas-grid.dual {
  grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
}

.linked-board-card {
  flex-shrink: 0;
}

@container chart-shell (max-width: 880px) {
  .tb-hint {
    display: none;
  }
}

@container chart-shell (max-width: 580px) {
  .tb-left {
    gap: 4px;
  }
  .layers-trigger-btn {
    padding: 0 7px;
    font-size: 11px;
  }
}

@container stock-detail (max-width: 820px) {
  .side-toggle-label {
    display: none;
  }
  .dh-code {
    display: none;
  }
  .dh-name {
    font-size: 16px;
    max-width: 120px;
  }
  .dh-price {
    font-size: 17px;
  }
  .dh-chg {
    font-size: 11.5px;
  }
}

@media (max-width: 1280px) {
  .tb-hint {
    display: none;
  }
}

/* ── Side Panel & Narrow Overlay Drawer ── */
.side-panel {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
}

.side-drawer-backdrop {
  position: absolute;
  inset: 0;
  z-index: 19;
  background: rgba(0, 0, 0, 0.25);
  border-radius: var(--radius-md);
}

.side-panel.is-overlay {
  position: absolute;
  top: 0;
  right: 0;
  bottom: 0;
  width: 248px;
  z-index: 20;
  padding: 10px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-md);
  box-shadow: var(--shadow-md);
}

.drawer-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  padding-bottom: 4px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
}

.drawer-close {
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
}

.drawer-close:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

@media (max-width: 1360px) {
  .detail-workspace-grid:not(.hide-side) {
    grid-template-columns: minmax(0, 1fr) 220px;
  }
  .dh-name {
    font-size: 16px;
  }
  .dh-price {
    font-size: 18px;
  }
}

@media (max-width: 1180px) {
  .side-toggle-label {
    display: none;
  }
  .dh-code {
    display: none;
  }
  .dh-name {
    font-size: 16px;
  }
  .dh-price {
    font-size: 17px;
  }
  .dh-chg {
    font-size: 11.5px;
  }
}

@media (max-height: 800px) {
  .stock-detail {
    gap: 6px;
    padding: 8px 12px;
  }
  .detail-header {
    min-height: 26px;
  }
  .dh-name {
    font-size: 16px;
  }
  .dh-price {
    font-size: 18px;
  }
  .chart-workspace {
    gap: 6px;
  }
}
</style>
