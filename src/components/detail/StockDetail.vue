<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted, h } from 'vue';
import { NButton, useNotification } from 'naive-ui';
import {
  PanelLeftClose,
  PanelLeftOpen,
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
import { useStrategyStore } from '@/stores/strategy';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import { provideBoardAxis } from '@/composables/boardAxis';
import { stockForBoards } from '@/utils/boardTrends';
import { formatCode, formatPrice, cnCategory, getQuotePrecision } from '@/utils/format';
import {
  DEFAULT_DUAL_SPLIT_RATIO,
  clampDualSplitRatio,
  dualGridTemplateColumns,
  parseDualSplitRatio,
} from '@/utils/paneSize';
import {
  calcPositionPnlPct,
  positionToUpsertPayload,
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
import ChartLayersMenu from './ChartLayersMenu.vue';
import DetailChartPane from './DetailChartPane.vue';
import PositionPillButton from './PositionPillButton.vue';
import HistoricalMinuteDialog from './HistoricalMinuteDialog.vue';

const DUAL_STORAGE_KEY = 'qd_desktop_detail_dual';
const DUAL_SPLIT_STORAGE_KEY = 'qd_desktop_dual_split_ratio';
const BOARD_STORAGE_KEY = 'qd_desktop_board_expanded';

function loadDualSplitRatio(): number {
  try {
    return parseDualSplitRatio(localStorage.getItem(DUAL_SPLIT_STORAGE_KEY));
  } catch {
    return DEFAULT_DUAL_SPLIT_RATIO;
  }
}

function saveDualSplitRatio(val: number) {
  try {
    localStorage.setItem(DUAL_SPLIT_STORAGE_KEY, clampDualSplitRatio(val).toFixed(3));
  } catch {
    // ignore storage errors
  }
}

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
    showListToggle?: boolean;
    listCollapsed?: boolean;
  }>(),
  {
    embedded: false,
    showListToggle: false,
    listCollapsed: false,
  },
);

const emit = defineEmits<{
  close: [];
  select: [item: WatchItem];
  'open-strategy': [];
  'toggle-list': [];
}>();

const quoteStore = useQuoteStore();
const strategyStore = useStrategyStore();
const notification = useNotification();

const quote = computed(() => quoteStore.getQuote(props.item.code, props.item.market));
const canPosition = computed(() => supportsPosition(props.item.code, props.item.market));
const v14Tranche = computed(() => strategyStore.getV14Tranche(props.item.code, props.item.market));
const v14Alerts = computed(() => strategyStore.getV14Alerts(props.item.code, props.item.market));
const v14Candidate = computed(() => {
  const snap = strategyStore.snapshot;
  if (!snap || props.item.market !== 'CN') return null;
  const list = strategyStore.userState?.config.exclude_star_688 ? snap.top_no688 : snap.top_all;
  return list.find((s) => s.code === props.item.code) ?? null;
});
const position = computed(() =>
  canPosition.value ? strategyStore.getPosition(props.item.code, props.item.market) ?? null : null,
);
const positionPnlPct = computed(() =>
  calcPositionPnlPct(quote.value?.price, position.value?.cost_price),
);
const pricePrecision = computed(() =>
  getQuotePrecision(props.item.code, quote.value?.price ?? position.value?.cost_price),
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

// 双图左右比例（默认 56% : 44%，支持中缝拖拽调节并记忆）
const chartGridRef = ref<HTMLElement | null>(null);
const dualSplitRatio = ref<number>(loadDualSplitRatio());
const isDraggingSplit = ref(false);
const DUAL_HANDLE_WIDTH = 10;

const chartGridStyle = computed(() =>
  isDual.value
    ? { gridTemplateColumns: dualGridTemplateColumns(dualSplitRatio.value, DUAL_HANDLE_WIDTH) }
    : undefined,
);

function onSplitPointerDown(e: PointerEvent) {
  if (e.button !== 0 || !chartGridRef.value) return;
  e.preventDefault();
  (e.currentTarget as HTMLElement | null)?.setPointerCapture?.(e.pointerId);
  isDraggingSplit.value = true;
}

function onSplitPointerMove(e: PointerEvent) {
  if (!isDraggingSplit.value || !chartGridRef.value) return;
  const rect = chartGridRef.value.getBoundingClientRect();
  const usable = rect.width - DUAL_HANDLE_WIDTH;
  if (usable <= 0) return;
  const raw = (e.clientX - rect.left - DUAL_HANDLE_WIDTH / 2) / usable;
  dualSplitRatio.value = clampDualSplitRatio(raw);
}

function onSplitPointerUp() {
  if (!isDraggingSplit.value) return;
  isDraggingSplit.value = false;
  saveDualSplitRatio(dualSplitRatio.value);
}

function resetDualSplit() {
  dualSplitRatio.value = DEFAULT_DUAL_SPLIT_RATIO;
  saveDualSplitRatio(dualSplitRatio.value);
}

function onSplitKeydown(e: KeyboardEvent) {
  if (e.key === 'ArrowLeft') {
    e.preventDefault();
    dualSplitRatio.value = clampDualSplitRatio(dualSplitRatio.value - 0.02);
    saveDualSplitRatio(dualSplitRatio.value);
  } else if (e.key === 'ArrowRight') {
    e.preventDefault();
    dualSplitRatio.value = clampDualSplitRatio(dualSplitRatio.value + 0.02);
    saveDualSplitRatio(dualSplitRatio.value);
  } else if (e.key === 'Home') {
    e.preventDefault();
    resetDualSplit();
  }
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
const COST_LINE_STORAGE_KEY = 'qd_desktop_show_cost_line';
const primaryPaneSubtitle = computed(() => PERIOD_LABELS[historyPeriod.value] ?? '日K走势');
const primaryFramedHint = computed(() =>
  historyPeriod.value === 'daily'
    ? '拖拽平移 · 滚轮缩放 · 双击查分时'
    : '拖拽平移 · 滚轮缩放',
);

const layersMenuRef = ref<InstanceType<typeof ChartLayersMenu> | null>(null);
const showCostLine = ref<boolean>(loadBoolPref(COST_LINE_STORAGE_KEY, true));
function setShowCostLine(val: boolean) {
  showCostLine.value = val;
  saveBoolPref(COST_LINE_STORAGE_KEY, val);
}
function onStorageSync(e: StorageEvent) {
  if (e.key === COST_LINE_STORAGE_KEY) {
    showCostLine.value = e.newValue !== '0';
  }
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
  window.addEventListener('storage', onStorageSync);
  if (typeof window.matchMedia === 'function') {
    narrowMq = window.matchMedia('(max-width: 1280px)');
    applyViewportWidth(narrowMq.matches);
    narrowMq.addEventListener('change', handleMediaChange);
  }
});

onUnmounted(() => {
  window.removeEventListener('keydown', onKey);
  window.removeEventListener('storage', onStorageSync);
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
                await strategyStore.savePosition(positionToUpsertPayload(prev));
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
  () => {
    onSymbolChange();
  },
  { immediate: true },
);

// 非嵌入模式（或窄屏抽屉/图层菜单展开时）支持 Esc 关闭
useEscapeKey(() => {
  if (layersMenuRef.value?.open) {
    layersMenuRef.value.close();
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
        <button
          v-if="props.showListToggle"
          type="button"
          class="dh-list-toggle"
          :class="{ active: !props.listCollapsed }"
          :title="props.listCollapsed ? '展开自选列表' : '收起自选列表'"
          :aria-label="props.listCollapsed ? '展开自选列表' : '收起自选列表'"
          :aria-pressed="props.listCollapsed"
          @click="emit('toggle-list')"
        >
          <PanelLeftOpen v-if="props.listCollapsed" :size="14" aria-hidden="true" />
          <PanelLeftClose v-else :size="14" aria-hidden="true" />
        </button>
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

        <div class="qd-seg" role="radiogroup" aria-label="图表布局切换">
          <button
            type="button"
            role="radio"
            class="qd-seg-btn layout-seg-btn"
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
            class="qd-seg-btn layout-seg-btn"
            :class="{ active: isDual }"
            :aria-checked="isDual"
            title="双图并排：左K线 + 右分时"
            @click="setDual(true)"
          >
            双图
          </button>
        </div>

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

    <!-- V14 策略状态条（仅在当前标的为 V14 持仓、突发排雷或入围今日全市场前 60 时显示） -->
    <div v-if="v14Alerts.length > 0 || v14Tranche || v14Candidate" class="signal-slot">
      <div class="v14-detail-strip">
        <span
          v-if="v14Alerts.length > 0"
          class="v14-chip tone-risk"
        >突雷预警</span>
        <span
          v-else-if="v14Tranche"
          class="v14-chip tone-hold"
        >V14·{{ v14Tranche }}</span>
        <span
          v-else-if="v14Candidate"
          class="v14-chip tone-top"
        >V14 #{{ v14Candidate.rank }}</span>

        <span class="v14-strip-text">
          <template v-if="v14Alerts.length > 0">{{ v14Alerts.join(' · ') }}</template>
          <template v-else-if="v14Candidate">今日全市场得分 {{ v14Candidate.score.toFixed(2) }} · {{ v14Candidate.tags.join(' · ') }}</template>
          <template v-else>已纳入 V14 实盘持仓 · 6 道排雷盾全绿</template>
        </span>

        <button type="button" class="v14-strip-link" @click="emit('open-strategy')">
          策略页 ›
        </button>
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
              <ChartLayersMenu
                ref="layersMenuRef"
                :can-overlay-market="canOverlayMarket"
                :can-position="canPosition"
                :show-cost-line="showCostLine"
                @update:show-cost-line="setShowCostLine"
              />
            </div>
          </div>

          <div
            ref="chartGridRef"
            class="chart-canvas-grid"
            :class="{ dual: isDual, 'is-resizing': isDraggingSplit }"
            :style="chartGridStyle"
          >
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
              :position-cost="showCostLine ? (position?.cost_price ?? null) : null"
              :can-overlay-market="canOverlayMarket"
              :intraday-benchmarks="intradayBenchmarks"
              :hide-minute="isDual"
              :compact="isDual"
              hide-toolbar
              :pane-subtitle="primaryPaneSubtitle"
              framed
              framed-header="always"
              dense-header
              :framed-hint="primaryFramedHint"
              signal-button="none"
              show-daily-hint
              hide-in-range-cost
              :allow-minute-fallback="false"
              @select-day="openMinute"
            />

            <div
              v-if="isDual"
              class="chart-split-handle"
              :class="{ dragging: isDraggingSplit }"
              role="separator"
              tabindex="0"
              aria-orientation="vertical"
              aria-label="调整左右图表宽度比例"
              :aria-valuenow="Math.round(dualSplitRatio * 100)"
              aria-valuemin="38"
              aria-valuemax="72"
              title="左右拖动调整图表比例，双击恢复默认 (56:44)"
              @pointerdown="onSplitPointerDown"
              @pointermove="onSplitPointerMove"
              @pointerup="onSplitPointerUp"
              @pointercancel="onSplitPointerUp"
              @lostpointercapture="onSplitPointerUp"
              @dblclick="resetDualSplit"
              @keydown="onSplitKeydown"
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
              framed-header="always"
              dense-header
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

.dh-list-toggle {
  align-self: center;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
  flex-shrink: 0;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}

.dh-list-toggle:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}

.dh-list-toggle.active {
  color: var(--color-text-primary);
  background: var(--color-surface-2);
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

.layout-seg-btn {
  height: 20px;
  padding: 0 8px;
  font-size: 11px;
  line-height: 1;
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

.detail-close,
.drawer-close {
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
.drawer-close { width: 22px; height: 22px; }
.detail-close:hover,
.drawer-close:hover {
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

.v14-detail-strip {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 11.5px;
  min-width: 0;
}
.v14-chip {
  flex-shrink: 0;
  padding: 1px 7px;
  border-radius: 5px;
  font-size: 11px;
  font-weight: 700;
}
.v14-chip.tone-risk { background: var(--color-error-bg); color: var(--color-error); }
.v14-chip.tone-hold { background: var(--color-accent-dim); color: var(--color-accent); }
.v14-chip.tone-top { background: var(--color-up-bg); color: var(--color-up); }
.v14-strip-text {
  flex: 1;
  min-width: 0;
  color: var(--color-text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.v14-strip-link {
  flex-shrink: 0;
  border: none;
  background: transparent;
  padding: 0 2px;
  color: var(--color-accent);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: 600;
  cursor: pointer;
}
.v14-strip-link:hover { text-decoration: underline; }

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
  grid-template-columns: minmax(0, 1fr) 216px;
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

.chart-canvas-grid {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 10px;
}

.chart-canvas-grid.dual {
  grid-template-columns: minmax(0, 56fr) 10px minmax(0, 44fr);
  gap: 0;
}

.chart-canvas-grid.is-resizing {
  user-select: none;
  cursor: col-resize;
}

.chart-split-handle {
  position: relative;
  width: 10px;
  height: 100%;
  cursor: col-resize;
  display: flex;
  align-items: center;
  justify-content: center;
  touch-action: none;
  user-select: none;
  outline: none;
}

.chart-split-handle::after {
  content: '';
  width: 2px;
  height: 28px;
  border-radius: 99px;
  background: var(--color-border-1);
  opacity: 0.65;
  transition: width var(--transition-fast), height var(--transition-fast), background var(--transition-fast), opacity var(--transition-fast);
}

.chart-split-handle:hover::after,
.chart-split-handle.dragging::after,
.chart-split-handle:focus-visible::after {
  width: 3px;
  height: 44px;
  background: var(--color-accent);
  opacity: 1;
}

.linked-board-card {
  flex-shrink: 0;
}

@container chart-shell (max-width: 580px) {
  .tb-left { gap: 4px; }
  .tb-right :deep(.layers-trigger-btn) { padding: 0 7px; font-size: 11px; }
}

@container stock-detail (max-width: 820px) {
  .side-toggle-label, .dh-code { display: none; }
  .dh-name { font-size: 16px; max-width: 120px; }
  .dh-price { font-size: 17px; }
  .dh-chg { font-size: 11.5px; }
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

@media (max-width: 1360px) {
  .detail-workspace-grid:not(.hide-side) { grid-template-columns: minmax(0, 1fr) 204px; }
  .dh-name { font-size: 16px; }
  .dh-price { font-size: 18px; }
}

@media (max-height: 800px) {
  .stock-detail { gap: 6px; padding: 8px 12px; }
  .detail-header { min-height: 26px; }
  .dh-name { font-size: 16px; }
  .dh-price { font-size: 18px; }
  .chart-workspace { gap: 6px; }
}
</style>
