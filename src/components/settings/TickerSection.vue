<script setup lang="ts">
// 行情条与通用盯盘列表显示设置：精简核心两张卡片 + 实时预览 + 折叠高级选项。
import { computed, onBeforeUnmount, onDeactivated, ref, watch } from 'vue';
import { useSettingsStore } from '@/stores/settings';
import {
  clampTickerItems,
  clampTickerNearbyMaThreshold,
  clampTickerPlateOpacity,
  TICKER_ITEMS_MAX,
  TICKER_ITEMS_PRESETS,
  TICKER_NEARBY_MA_THRESHOLD_MAX,
  TICKER_NEARBY_MA_THRESHOLD_MIN,
  TICKER_NEARBY_MA_THRESHOLD_PRESETS,
  TICKER_PLATE_OPACITY_MAX,
  TICKER_PLATE_OPACITY_MIN,
  type TickerChartStyle,
  type TickerNearbyMaMode,
  type TickerPlateMode,
  type TickerWidthMode,
} from '@/utils/prefs';
import SparklinePreview from './SparklinePreview.vue';
import MarketOverviewStrip from '@/components/market/MarketOverviewStrip.vue';
import TickerIndices from '@/components/ticker/TickerIndices.vue';
import TickerItemRow from '@/components/ticker/TickerItemRow.vue';
import type { TickerMaRowData } from '@/utils/nearbyMa';
import type { MarketSummary } from '@/types';
import { useTickerStockList } from '@/composables/useTickerStockList';
import { formatV14Thermometer, formatTickerPositionDisplay, type CompactTickerBadge, type WatchSignalSubrow } from '@/utils/strategyFormat';
import {
  DAILY_MA_PERIODS,
  evaluateMaProximity,
  formatMaDistance,
  type DailyMaLevel,
} from '@/utils/nearbyMa';
import SettingsRow from './SettingsRow.vue';
import SegmentedControl from './SegmentedControl.vue';
import HotkeyInput from './HotkeyInput.vue';
import { NSwitch } from 'naive-ui';
import { ArrowUpDown, ChevronDown, CircleAlert } from '@lucide/vue';

const settings = useSettingsStore();

const plateModeOptions: { value: TickerPlateMode; label: string }[] = [
  { value: 'solid', label: '实心' },
  { value: 'translucent', label: '半透明' },
  { value: 'clear', label: '全透明' },
];

const widthModeOptions: { value: TickerWidthMode; label: string }[] = [
  { value: 'narrow', label: '紧凑 248px' },
  { value: 'comfort', label: '舒适 324px' },
];

// 滑条拖动时先改本地，预览立刻跟着走；落库去抖，避免每个像素都写一次 SQLite。
const plateOpacityDraft = ref(settings.tickerPlateOpacity);
let plateOpacityTimer: ReturnType<typeof setTimeout> | undefined;

watch(
  () => settings.tickerPlateOpacity,
  (n) => {
    if (plateOpacityTimer !== undefined) return;
    plateOpacityDraft.value = n;
  },
);

function persistPlateOpacity() {
  const n = plateOpacityDraft.value;
  if (n !== settings.tickerPlateOpacity) void settings.setTickerPlateOpacity(n);
}

function commitPlateOpacity() {
  if (plateOpacityTimer !== undefined) {
    clearTimeout(plateOpacityTimer);
    plateOpacityTimer = undefined;
  }
  persistPlateOpacity();
}

function onPlateOpacityInput(event: Event) {
  const n = clampTickerPlateOpacity(Number((event.target as HTMLInputElement).value));
  plateOpacityDraft.value = n;
  if (plateOpacityTimer !== undefined) clearTimeout(plateOpacityTimer);
  plateOpacityTimer = setTimeout(() => {
    plateOpacityTimer = undefined;
    persistPlateOpacity();
  }, 150);
}

onBeforeUnmount(commitPlateOpacity);
onDeactivated(commitPlateOpacity);

const previewPlateStyle = computed(() => {
  const width = settings.tickerWidthMode === 'narrow' ? '248px' : '324px';
  if (settings.tickerPlateMode !== 'translucent') return { width };
  return {
    width,
    background: `color-mix(in srgb, var(--color-surface-1) ${plateOpacityDraft.value}%, transparent)`,
  };
});

const chartStyleOptions: { value: TickerChartStyle; label: string }[] = [
  { value: 'axis', label: '带刻度' },
  { value: 'plain', label: '纯曲线' },
];

const nearbyMaModeOptions: { value: TickerNearbyMaMode; label: string }[] = [
  { value: 'off', label: '关闭' },
  { value: 'nearby', label: '仅靠近时' },
  { value: 'always', label: '始终' },
];

type HoverMode = 'off' | 'single' | 'dual';
const hoverModeOptions: { value: HoverMode; label: string }[] = [
  { value: 'off', label: '关闭' },
  { value: 'single', label: '单图' },
  { value: 'dual', label: '双图（日K+分时）' },
];

const hoverMode = computed<HoverMode>(() => {
  if (!settings.tickerHoverDetail) return 'off';
  return settings.tickerHoverDetailDual ? 'dual' : 'single';
});

function setHoverMode(mode: HoverMode) {
  if (mode === 'off') {
    void settings.setTickerHoverDetail(false);
    return;
  }
  if (!settings.tickerHoverDetail) void settings.setTickerHoverDetail(true);
  void settings.setTickerHoverDetailDual(mode === 'dual');
}

const minimalTopBar = computed(() => !settings.tickerShowOverview && !settings.tickerShowIndices);
function setMinimalTopBar(enabled: boolean) {
  void settings.setTickerShowOverview(!enabled);
  void settings.setTickerShowIndices(!enabled);
}

function usePresetOrCustomNumber(opts: {
  presets: readonly number[];
  getValue: () => number;
  setValue: (n: number) => Promise<void> | void;
  parse: (raw: string) => number;
  clamp: (n: number) => number;
}) {
  type Mode = number | 'custom';
  const deriveMode = (n: number): Mode => (opts.presets.includes(n) ? n : 'custom');
  const mode = ref<Mode>(deriveMode(opts.getValue()));
  const customText = ref(String(opts.getValue()));

  watch(opts.getValue, (n) => {
    mode.value = deriveMode(n);
    customText.value = String(n);
  });

  function onModeChange(m: Mode) {
    mode.value = m;
    if (m === 'custom') return;
    void opts.setValue(m);
  }

  function commitCustom() {
    const n = opts.parse(customText.value);
    if (!Number.isFinite(n)) {
      customText.value = String(opts.getValue());
      return;
    }
    const clamped = opts.clamp(n);
    customText.value = String(clamped);
    if (clamped !== opts.getValue()) void opts.setValue(clamped);
  }

  return { mode, customText, onModeChange, commitCustom };
}

const thresholdPresets: readonly number[] = TICKER_NEARBY_MA_THRESHOLD_PRESETS;
const nearbyMaThresholdOptions = [
  ...thresholdPresets.map((p) => ({ value: p as number, label: `${p}%` })),
  { value: 'custom' as const, label: '自定义' },
];
const {
  mode: thresholdMode,
  customText: customThresholdText,
  onModeChange: onThresholdModeChange,
  commitCustom: commitCustomThreshold,
} = usePresetOrCustomNumber({
  presets: thresholdPresets,
  getValue: () => settings.tickerNearbyMaThreshold,
  setValue: (n) => settings.setTickerNearbyMaThreshold(n),
  parse: (raw) => {
    const s = raw.trim().replace(/%$/, '');
    return s ? Number(s) : Number.NaN;
  },
  clamp: clampTickerNearbyMaThreshold,
});

const itemOptions = [
  ...TICKER_ITEMS_PRESETS.map((value) => ({
    value,
    label: value === 1 ? '最小' : value === 2 ? '标准' : `${value} 条`,
  })),
  { value: 'custom' as const, label: '自定义' },
];
const {
  mode: itemsMode,
  customText: customItemsText,
  onModeChange: onItemsModeChange,
  commitCustom: commitCustomItems,
} = usePresetOrCustomNumber({
  presets: TICKER_ITEMS_PRESETS,
  getValue: () => settings.tickerItemsPerPage,
  setValue: (n) => settings.setTickerItemsPerPage(n),
  parse: (raw) => Number.parseInt(raw, 10),
  clamp: clampTickerItems,
});

const PREVIEW_OVERVIEW_SUMMARY: MarketSummary = {
  turnover: 1.67e12,
  turnover_delta: 2455e8,
  estimated_turnover: 2.15e12,
  up: 4558,
  flat: 106,
  down: 722,
};

const PREVIEW_THERMOMETER = formatV14Thermometer({
  score: 76,
  regime_label: '强势进攻',
  tone: 'bull',
  target_equity_pct: 90,
  attack_mode: true,
  small_cap_ok: true,
  breadth_ma20_pct: 58,
  breadth_up_pct: 64,
  zz1000_above_ma20: true,
  zz1000_above_ma60: true,
  sh_above_ma60: true,
  cap_mode_desc: '进攻小盘',
  parking_etf_code: 'sh511260',
  parking_etf_name: '十年国债ETF',
  guidance: '',
});

interface PreviewRow {
  name: string;
  price: string;
  pct: string;
  delta: string;
  ma: DailyMaLevel;
  cost?: number;
  focusBadge?: CompactTickerBadge;
  watchSignal?: WatchSignalSubrow;
}

function previewMa(period: (typeof DAILY_MA_PERIODS)[number], value: number): DailyMaLevel {
  return {
    period,
    label: `MA${period}`,
    value,
    colorIndex: DAILY_MA_PERIODS.indexOf(period),
  };
}

const PREVIEW_ROWS: PreviewRow[] = [
  {
    name: '贵州茅台',
    price: '1486.20',
    pct: '+1.24%',
    delta: '+3.2亿',
    ma: previewMa(20, 1482.50),
    watchSignal: { label: '回踩MA20', shortTag: '回踩', tone: 'buy', rightText: '失效 1460.00', title: '回踩MA20 · 均线支撑 · 失效 1460.00' },
  },
  {
    name: '宁德时代',
    price: '268.44',
    pct: '+0.31%',
    delta: '-860万',
    ma: previewMa(5, 272.20),
    cost: 269.88,
  },
  {
    name: '比亚迪',
    price: '312.60',
    pct: '+2.31%',
    delta: '+5.8亿',
    ma: previewMa(30, 309.40),
    watchSignal: { label: '临近突破', shortTag: '近突破', tone: 'near', rightText: '平台 315.00', title: '临近突破 · 接近平台上沿 315.00' },
  },
  {
    name: '招商银行',
    price: '42.18',
    pct: '-0.52%',
    delta: '-1.4亿',
    ma: previewMa(10, 42.36),
    cost: 38.60,
    focusBadge: { text: '止盈', tone: 'alt', title: '移动止盈 · 持仓收益回撤' },
  },
  { name: '中国平安', price: '56.72', pct: '+0.88%', delta: '+2.1亿', ma: previewMa(120, 55.80) },
  { name: '五粮液', price: '138.90', pct: '-1.07%', delta: '-6200万', ma: previewMa(60, 141.10) },
  { name: '隆基绿能', price: '18.63', pct: '+3.42%', delta: '+4.5亿', ma: previewMa(5, 18.50) },
  { name: '长江电力', price: '29.15', pct: '+0.14%', delta: '+950万', ma: previewMa(60, 29.38) },
  { name: '万华化学', price: '78.06', pct: '-0.76%', delta: '-3100万', ma: previewMa(10, 79.40) },
  { name: '紫金矿业', price: '19.84', pct: '+1.95%', delta: '+1.9亿', ma: previewMa(30, 19.20) },
  { name: '中芯国际', price: '92.40', pct: '+2.68%', delta: '+6.4亿', ma: previewMa(5, 91.85) },
  { name: '美的集团', price: '74.15', pct: '+0.45%', delta: '+8200万', ma: previewMa(120, 74.95) },
  { name: '海康威视', price: '31.28', pct: '-0.89%', delta: '-5400万', ma: previewMa(20, 31.42) },
  { name: '恒瑞医药', price: '49.60', pct: '+1.12%', delta: '+1.3亿', ma: previewMa(60, 48.20) },
  { name: '兴业银行', price: '21.05', pct: '+0.24%', delta: '+4100万', ma: previewMa(10, 20.92) },
  { name: '中信证券', price: '28.76', pct: '+1.84%', delta: '+3.9亿', ma: previewMa(5, 29.12) },
  { name: '工业富联', price: '23.42', pct: '-1.35%', delta: '-2.2亿', ma: previewMa(30, 24.30) },
  { name: '东方财富', price: '24.88', pct: '+2.15%', delta: '+7.1亿', ma: previewMa(10, 24.68) },
  { name: '中国神华', price: '41.30', pct: '-0.18%', delta: '-1900万', ma: previewMa(120, 41.95) },
  { name: '迈瑞医疗', price: '256.50', pct: '+0.92%', delta: '+1.1亿', ma: previewMa(60, 254.80) },
];

const PREVIEW_INDEX_ROWS: PreviewRow[] = [
  { name: '上证指数', price: '3382.15', pct: '+0.68%', delta: '+420亿', ma: previewMa(20, 3368.40) },
  { name: '创业板指', price: '2229.49', pct: '+0.10%', delta: '+131亿', ma: previewMa(10, 2215.00) },
  { name: '深证成指', price: '10845.60', pct: '+1.12%', delta: '+680亿', ma: previewMa(10, 10985.00) },
];

function previewMaOf(row: PreviewRow): TickerMaRowData | null {
  const mode = settings.tickerNearbyMaMode;
  if (mode === 'off') return null;
  const info = evaluateMaProximity(row.ma, Number(row.price), settings.tickerNearbyMaThreshold);
  if (mode === 'nearby' && !info.withinThreshold) return null;
  return {
    label: info.ma.label,
    priceText: info.ma.value.toFixed(2),
    distanceText: formatMaDistance(info.distancePct, 1),
    side: info.side,
    level: info.level,
    colorIndex: info.ma.colorIndex,
  };
}

const previewIndexRows = computed(() =>
  settings.tickerShowIndices
    ? PREVIEW_INDEX_ROWS.map((row) => ({ ...row, changePct: Number.parseFloat(row.pct) }))
    : [],
);

const previewWatch = ref(true);
const previewHoldings = PREVIEW_ROWS.filter((row) => row.cost);
const previewSignals = PREVIEW_ROWS.filter((row) => !row.cost && row.watchSignal);
const previewRows = computed(() => (previewWatch.value ? [...previewHoldings, ...previewSignals] : PREVIEW_ROWS));
const { stockListStyle, indicesExpanded } = useTickerStockList(computed(() => previewIndexRows.value.length));

const previewIndexSparklineSize = computed(() =>
  settings.tickerWidthMode === 'narrow'
    ? { width: 36, height: 16 }
    : { width: 42, height: 18 },
);

function previewStockSparklineSize(hasMeta: boolean) {
  if (settings.tickerWidthMode === 'comfort') {
    return { width: 40, height: 22 };
  }
  return hasMeta ? { width: 48, height: 18 } : { width: 38, height: 18 };
}

function previewRowProps(row: PreviewRow) {
  const showSignal = settings.tickerSignalMode !== 'off';
  const position = showSignal ? formatTickerPositionDisplay(row.cost, Number(row.price), 2) : null;
  const ma = previewMaOf(row);
  const compactBadge: CompactTickerBadge | null = !showSignal
    ? null
    : row.focusBadge
      ?? (row.watchSignal
        ? { text: row.watchSignal.shortTag, tone: row.watchSignal.tone, title: row.watchSignal.title }
        : null);
  const hasMeta = Boolean(position || ma || (settings.tickerShowTurnoverDelta && row.delta));
  return {
    ma,
    watchMode: previewWatch.value,
    deltaText: row.delta,
    deltaTone: rowTone(row.delta),
    position,
    positionAlert: showSignal && previewWatch.value && position ? row.focusBadge ?? null : null,
    watchSignal: showSignal && previewWatch.value && !position ? row.watchSignal ?? null : null,
    focusBadge: showSignal && !previewWatch.value ? compactBadge : null,
    hasMeta,
  };
}

const previewViewRows = computed(() =>
  previewRows.value.map((row) => ({
    row,
    ...previewRowProps(row),
  })),
);

const previewNarrowSingleSpark = computed(() =>
  settings.tickerWidthMode === 'narrow'
  && settings.tickerChartEnabled
  && previewViewRows.value.length > 0
  && previewViewRows.value.every((e) => !e.hasMeta && !e.focusBadge && !e.positionAlert && !e.watchSignal),
);

const showPreviewColChart = computed(() =>
  (settings.tickerChartEnabled && settings.tickerWidthMode === 'comfort') || previewNarrowSingleSpark.value,
);

function rowTone(pct: string): 'up' | 'down' {
  return pct.trim().startsWith('-') ? 'down' : 'up';
}
</script>

<template>
  <section class="panel">
    <p class="panel-hint">桌面主界面分栏列表、桌面行情条与移动端共用同一套「通用盯盘列表显示」开关，下方仅保留桌面行情条窗口专属形态。</p>

    <!-- Card 1: 通用盯盘列表显示（桌面主界面分栏、桌面行情条与移动端三端统一） -->
    <div class="card">
      <div class="card-head">
        <h3>通用盯盘列表显示</h3>
        <span class="sync-unified-badge">三端统一</span>
      </div>
      <div class="card-body">
        <SettingsRow
          title="列表迷你分时走势"
          description="在股票行内直接展示当日分时小曲线"
        >
          <SegmentedControl
            v-if="settings.tickerChartEnabled"
            :model-value="settings.tickerChartStyle"
            :options="chartStyleOptions"
            label="迷你分时线画法"
            small
            @update:model-value="settings.setTickerChartStyle($event)"
          />
          <NSwitch
            size="small"
            :value="settings.tickerChartEnabled"
            aria-label="列表迷你分时走势"
            @update:value="settings.setTickerChartEnabled($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="较昨增缩量"
          description="展示相对昨日同期的放量/缩量金额"
        >
          <NSwitch
            size="small"
            :value="settings.tickerShowTurnoverDelta"
            aria-label="较昨增缩量"
            @update:value="settings.setTickerShowTurnoverDelta($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="最近均线距离"
          description="轻量标注距最近日线均线的支撑/压力距"
        >
          <SegmentedControl
            :model-value="settings.tickerNearbyMaMode"
            :options="nearbyMaModeOptions"
            label="最近均线距离"
            @update:model-value="settings.setTickerNearbyMaMode($event)"
          />
        </SettingsRow>

        <SettingsRow
          v-if="settings.tickerNearbyMaMode !== 'off'"
          title="均线触发阈值"
          :description="`仅靠近时按该距离显示（${TICKER_NEARBY_MA_THRESHOLD_MIN}–${TICKER_NEARBY_MA_THRESHOLD_MAX}%），半值内加粗高亮`"
        >
          <SegmentedControl
            :model-value="thresholdMode"
            :options="nearbyMaThresholdOptions"
            label="均线触发阈值"
            small
            @update:model-value="onThresholdModeChange"
          />
          <span v-if="thresholdMode === 'custom'" class="input-with-unit">
            <input
              v-model="customThresholdText"
              class="num-input"
              type="text"
              inputmode="decimal"
              maxlength="5"
              aria-label="自定义均线警示阈值（%）"
              :placeholder="String(settings.tickerNearbyMaThreshold)"
              @blur="commitCustomThreshold"
              @keydown.enter="commitCustomThreshold"
            />
            <span class="input-unit">%</span>
          </span>
        </SettingsRow>

        <SettingsRow
          title="持仓盈亏与策略微标"
          description="展示持仓浮盈亏与突破/回踩/预警微标"
        >
          <NSwitch
            size="small"
            :value="settings.tickerSignalMode !== 'off'"
            aria-label="持仓盈亏与策略微标"
            @update:value="settings.setTickerSignalMode($event ? 'active' : 'off')"
          />
        </SettingsRow>
      </div>
    </div>

    <!-- Card 2: 桌面行情条窗口形态 -->
    <div class="card">
      <div class="card-head">
        <h3>桌面行情条窗口形态</h3>
      </div>
      <div class="card-body">
        <SettingsRow
          title="行情条宽度"
          description="舒适 324px 展开三列与移动端同款层次；紧凑 248px 双行省空间"
        >
          <SegmentedControl
            :model-value="settings.tickerWidthMode"
            :options="widthModeOptions"
            label="行情条宽度"
            @update:model-value="settings.setTickerWidthMode($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="底板透明度"
          description="半透明保留微毛玻璃圆角，全透明只留文字浮于桌面"
        >
          <SegmentedControl
            :model-value="settings.tickerPlateMode"
            :options="plateModeOptions"
            label="底板透明度"
            @update:model-value="settings.setTickerPlateMode($event)"
          />
        </SettingsRow>

        <SettingsRow
          v-if="settings.tickerPlateMode === 'translucent'"
          title="底板不透明度"
          description="30%–90% 精细调节半透明底板深浅"
        >
          <input
            class="plate-slider"
            type="range"
            :min="TICKER_PLATE_OPACITY_MIN"
            :max="TICKER_PLATE_OPACITY_MAX"
            step="1"
            :value="plateOpacityDraft"
            aria-label="底板不透明度"
            :aria-valuemin="TICKER_PLATE_OPACITY_MIN"
            :aria-valuemax="TICKER_PLATE_OPACITY_MAX"
            :aria-valuenow="plateOpacityDraft"
            :aria-valuetext="`${plateOpacityDraft}%`"
            @input="onPlateOpacityInput"
            @change="commitPlateOpacity"
          />
          <span class="plate-opacity-value tabular-nums">{{ plateOpacityDraft }}%</span>
        </SettingsRow>

        <SettingsRow
          title="极简顶栏（隐藏市场概览与指数）"
          description="开启后仅保留股票报价列表，最大化节省桌面高度"
        >
          <NSwitch
            size="small"
            :value="minimalTopBar"
            aria-label="极简顶栏"
            @update:value="setMinimalTopBar($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="悬停浮窗布局"
          description="悬停标的弹出大浮窗，支持在浮窗内按需展开关联板块与钉住"
        >
          <SegmentedControl
            :model-value="hoverMode"
            :options="hoverModeOptions"
            label="悬停浮窗布局"
            @update:model-value="setHoverMode"
          />
        </SettingsRow>
      </div>

      <!-- 实时外观预览 -->
      <div class="preview-wrap">
        <div class="preview" :class="{ transparent: settings.tickerTransparent }">
          <div class="preview-pill" :class="{ bare: settings.tickerTransparent }" :style="previewPlateStyle">
            <MarketOverviewStrip
              v-if="settings.tickerShowOverview"
              variant="preview"
              :summary="PREVIEW_OVERVIEW_SUMMARY"
              :thermometer="PREVIEW_THERMOMETER"
              :transparent="settings.tickerTransparent"
            />

            <TickerIndices
              v-if="previewIndexRows.length"
              v-model:expanded="indicesExpanded"
              :rows="previewIndexRows"
            >
              <TickerItemRow
                v-for="row in previewIndexRows"
                :key="row.name"
                :width-mode="settings.tickerWidthMode"
                :is-index="true"
                :name="row.name"
                :price-text="row.price"
                :change-pct-text="row.pct"
                :tone="rowTone(row.pct)"
                :delta-text="row.delta"
                :delta-tone="rowTone(row.delta)"
                :show-chart="settings.tickerChartEnabled"
                :show-turnover-delta="settings.tickerShowTurnoverDelta"
                :transparent="settings.tickerTransparent"
              >
                <template #chart>
                  <SparklinePreview
                    :chart-style="settings.tickerChartStyle"
                    :rising="rowTone(row.pct) === 'up'"
                    :width="previewIndexSparklineSize.width"
                    :height="previewIndexSparklineSize.height"
                  />
                </template>
              </TickerItemRow>
            </TickerIndices>

            <div class="ticker-group-bar" :class="{ 'is-transparent': settings.tickerTransparent }">
              <button type="button" class="ticker-group-tab" :class="{ active: previewWatch }" :aria-pressed="previewWatch" @click="previewWatch = true">
                盯盘<span class="tab-count tabular-nums">{{ previewHoldings.length + previewSignals.length }}</span>
                <span v-if="!previewWatch" class="urgent-dot" role="img" aria-label="持仓预警" />
              </button>
              <button type="button" class="ticker-group-tab" :class="{ active: !previewWatch }" :aria-pressed="!previewWatch" @click="previewWatch = false">
                自选<span class="tab-count tabular-nums">{{ PREVIEW_ROWS.length }}</span>
              </button>
              <span class="preview-sort-pill">
                <ArrowUpDown v-if="settings.tickerWidthMode === 'narrow'" :size="11" aria-hidden="true" />
                <span v-else>排序 ▾</span>
              </span>
            </div>

            <div
              class="ticker-col-header"
              :class="{
                'is-transparent': settings.tickerTransparent,
                'with-chart': settings.tickerChartEnabled && settings.tickerWidthMode === 'comfort',
                'is-narrow': settings.tickerWidthMode === 'narrow',
                'with-narrow-spark': previewNarrowSingleSpark,
              }"
              aria-hidden="true"
            >
              <span class="ticker-col-left">{{ settings.tickerShowTurnoverDelta ? '标的 / 增缩量' : '标的' }}</span>
              <span v-if="showPreviewColChart" class="ticker-col-chart">分时</span>
              <span class="ticker-col-right">现价 / 涨跌幅</span>
            </div>

            <div
              :key="String(previewWatch)"
              ref="stockListEl"
              class="ticker-stock-list"
              :class="{ 'is-transparent': settings.tickerTransparent }"
              :style="stockListStyle"
            >
              <div ref="stockInnerEl" class="ticker-stock-inner">
                <TickerItemRow
                  v-for="entry in previewViewRows"
                  :key="entry.row.name"
                  :width-mode="settings.tickerWidthMode"
                  :name="entry.row.name"
                  :price-text="entry.row.price"
                  :change-pct-text="entry.row.pct"
                  :tone="rowTone(entry.row.pct)"
                  :show-chart="settings.tickerChartEnabled"
                  :show-turnover-delta="settings.tickerShowTurnoverDelta"
                  :transparent="settings.tickerTransparent"
                  :ma="entry.ma"
                  :watch-mode="entry.watchMode"
                  :delta-text="entry.deltaText"
                  :delta-tone="entry.deltaTone"
                  :position="entry.position"
                  :position-alert="entry.positionAlert"
                  :watch-signal="entry.watchSignal"
                  :focus-badge="entry.focusBadge"
                >
                  <template #chart>
                    <SparklinePreview
                      :chart-style="settings.tickerChartStyle"
                      :rising="rowTone(entry.row.pct) === 'up'"
                      :width="previewStockSparklineSize(entry.hasMeta).width"
                      :height="previewStockSparklineSize(entry.hasMeta).height"
                    />
                  </template>
                </TickerItemRow>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Card 3 (折叠): 窗口行为、高度与快捷键 -->
    <details class="card more-card">
      <summary class="more-summary">
        <span>更多窗口与快捷键选项</span>
        <span class="more-summary-right">
          <span class="more-summary-hint">显隐开关 · 快捷键 · 列表高度 · 顶栏分项</span>
          <ChevronDown :size="14" class="more-chevron" aria-hidden="true" />
        </span>
      </summary>
      <div class="card-body">
        <SettingsRow title="显示行情条" description="与系统托盘菜单「显示/隐藏行情条」同步">
          <NSwitch
            size="small"
            :value="settings.tickerVisible"
            aria-label="显示行情条"
            @update:value="settings.setTickerVisible($event)"
          />
        </SettingsRow>

        <SettingsRow title="显示/隐藏快捷键" description="全局切换行情条显示状态，退格键可清除">
          <HotkeyInput
            :model-value="settings.tickerHotkey"
            label="行情条显示/隐藏快捷键"
            @update:value="settings.setTickerHotkey($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="列表高度"
          :description="`自选区参考展示条数，自定义上限 ${TICKER_ITEMS_MAX} 条`"
        >
          <SegmentedControl
            :model-value="itemsMode"
            :options="itemOptions"
            label="列表高度"
            small
            @update:model-value="onItemsModeChange"
          />
          <input
            v-if="itemsMode === 'custom'"
            v-model="customItemsText"
            class="num-input"
            type="text"
            inputmode="numeric"
            maxlength="2"
            aria-label="自定义自选显示条数"
            :placeholder="String(settings.tickerItemsPerPage)"
            @blur="commitCustomItems"
            @keydown.enter="commitCustomItems"
          />
        </SettingsRow>

        <SettingsRow title="顶栏分项显隐" description="单独控制市场概览与顶部固定指数的显示">
          <div class="mini-toggles">
            <button
              type="button"
              class="mini-chip"
              :class="{ on: settings.tickerShowOverview }"
              @click="settings.setTickerShowOverview(!settings.tickerShowOverview)"
            >市场概览</button>
            <button
              type="button"
              class="mini-chip"
              :class="{ on: settings.tickerShowIndices }"
              @click="settings.setTickerShowIndices(!settings.tickerShowIndices)"
            >固定指数</button>
          </div>
        </SettingsRow>

        <SettingsRow title="点击唤醒主界面" description="点击行情条条目时唤醒主窗口">
          <NSwitch
            size="small"
            :value="settings.tickerClickWakes"
            aria-label="点击行情条唤醒主界面"
            @update:value="settings.setTickerClickWakes($event)"
          />
        </SettingsRow>

        <SettingsRow title="限制在屏幕内" description="防止行情条被拖出显示器工作区或被任务栏遮挡">
          <NSwitch
            size="small"
            :value="settings.tickerKeepInScreen"
            aria-label="限制行情条在屏幕内"
            @update:value="settings.setTickerKeepInScreen($event)"
          />
        </SettingsRow>
      </div>
    </details>

    <div v-if="settings.tickerHotkeyError" class="note">
      <CircleAlert :size="12" aria-hidden="true" />
      <span>{{ settings.tickerHotkeyError }}，原快捷键保持不变。</span>
    </div>
  </section>
</template>

<style scoped src="../ticker/watchSections.css"></style>
<style scoped>
.preview-wrap {
  padding: 6px 0 14px;
}
.sync-unified-badge {
  display: inline-flex;
  align-items: center;
  padding: 2px 8px;
  border-radius: 5px;
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  line-height: 16px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  white-space: nowrap;
}
.preview {
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 62px;
  padding: var(--space-2) 0;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-md);
  overflow: hidden;
  background-color: var(--color-surface-2);
  background-image:
    linear-gradient(45deg, var(--color-surface-1) 25%, transparent 25%),
    linear-gradient(-45deg, var(--color-surface-1) 25%, transparent 25%),
    linear-gradient(45deg, transparent 75%, var(--color-surface-1) 75%),
    linear-gradient(-45deg, transparent 75%, var(--color-surface-1) 75%);
  background-size: 14px 14px;
  background-position: 0 0, 0 7px, 7px -7px, -7px 0;
}
.preview-pill {
  box-sizing: border-box;
  width: 324px;
  flex-shrink: 0;
  --text-xs: 0.6875rem;
  --text-sm: 0.75rem;
  border-radius: 10px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-1);
  box-shadow: 0 2px 10px rgba(0, 0, 0, 0.22);
}
.preview-pill.bare {
  background: transparent;
  border-color: transparent;
  border-radius: 0;
  box-shadow: none;
}
.preview-sort-pill {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  margin-left: auto;
  padding: 0 4px;
  height: 17px;
  border-radius: var(--radius-sm);
  font-size: 9.5px;
  color: var(--color-text-tertiary);
}

.input-with-unit {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
.input-unit {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.plate-slider {
  width: 120px;
  height: 16px;
  margin: 0;
  accent-color: var(--color-accent);
  cursor: pointer;
}
.plate-opacity-value {
  min-width: 2.6em;
  font-family: var(--font-mono);
  font-size: var(--text-xs);
  color: var(--color-text-secondary);
  text-align: right;
}

.more-summary-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.more-chevron {
  color: var(--color-text-tertiary);
  transition: transform var(--transition-fast);
}
details[open] .more-chevron {
  transform: rotate(180deg);
}

.mini-toggles {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.mini-chip {
  height: 24px;
  padding: 0 10px;
  border-radius: 6px;
  border: 1px solid var(--color-border-1);
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-medium);
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
}
.mini-chip.on {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}
</style>
