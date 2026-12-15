<script setup lang="ts">
// 行情条：显示开关、快捷键、顶部固定指数与概览、外观、自选区最大显示条数。
import { computed, onBeforeUnmount, onDeactivated, ref, watch } from 'vue';
import { useSettingsStore } from '@/stores/settings';
import {
  clampTickerItems,
  clampTickerNearbyMaThreshold,
  clampTickerPlateOpacity,
  TICKER_ITEMS_MAX,
  TICKER_ITEMS_MIN,
  TICKER_ITEMS_PRESET_MAX,
  TICKER_NEARBY_MA_THRESHOLD_MAX,
  TICKER_NEARBY_MA_THRESHOLD_MIN,
  TICKER_NEARBY_MA_THRESHOLD_PRESETS,
  TICKER_PLATE_OPACITY_MAX,
  TICKER_PLATE_OPACITY_MIN,
  type TickerChartStyle,
  type TickerNearbyMaMode,
  type TickerPlateMode,
  type TickerSignalAlertMode,
  type TickerSignalMode,
} from '@/utils/prefs';
import SparklinePreview from './SparklinePreview.vue';
import {
  DAILY_MA_PERIODS,
  evaluateMaProximity,
  type DailyMaLevel,
  type MaProximityInfo,
} from '@/utils/nearbyMa';
import SettingsRow from './SettingsRow.vue';
import SegmentedControl from './SegmentedControl.vue';
import HotkeyInput from './HotkeyInput.vue';
import { NSwitch } from 'naive-ui';
import { CircleAlert, X, Zap } from '@lucide/vue';

const settings = useSettingsStore();

const plateModeOptions: { value: TickerPlateMode; label: string }[] = [
  { value: 'solid', label: '不透明' },
  { value: 'translucent', label: '半透明' },
  { value: 'clear', label: '全透明' },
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
  if (settings.tickerPlateMode !== 'translucent') return undefined;
  return {
    background: `color-mix(in srgb, var(--color-surface-1) ${plateOpacityDraft.value}%, transparent)`,
  };
});

/** 画法。默认带 x 轴线与刻度 —— 格子很小时「横轴是一整天」需要一条轴来说明。 */
const chartStyleOptions: { value: TickerChartStyle; label: string }[] = [
  { value: 'axis', label: '带刻度' },
  { value: 'plain', label: '纯曲线' },
];

const nearbyMaModeOptions: { value: TickerNearbyMaMode; label: string }[] = [
  { value: 'off', label: '关闭' },
  { value: 'nearby', label: '仅靠近时' },
  { value: 'always', label: '始终显示' },
];

const signalModeOptions: { value: TickerSignalMode; label: string }[] = [
  { value: 'off', label: '关闭' },
  { value: 'active', label: '仅买卖点' },
  { value: 'always', label: '始终显示' },
];

const signalAlertModeOptions: { value: TickerSignalAlertMode; label: string }[] = [
  { value: 'off', label: '关闭' },
  { value: 'strong', label: '仅强信号' },
  { value: 'actionable', label: '含临近买点' },
];

type HoverDetailLayoutMode = 'dual' | 'single';
const hoverDetailLayoutOptions: { value: HoverDetailLayoutMode; label: string }[] = [
  { value: 'dual', label: '双图（日K+分时）' },
  { value: 'single', label: '单图' },
];

// ── 均线警示阈值 ──
// 与「自选最多显示条数」同一套交互：预设 1% / 2% / 3%，其余值走「自定义」（0.1–20%）。
const thresholdPresets: readonly number[] = TICKER_NEARBY_MA_THRESHOLD_PRESETS;

type ThresholdMode = number | 'custom';

function deriveThresholdMode(n: number): ThresholdMode {
  return thresholdPresets.includes(n) ? n : 'custom';
}

const nearbyMaThresholdOptions = [
  ...thresholdPresets.map((p) => ({ value: p as number, label: `${p}%` })),
  { value: 'custom' as const, label: '自定义' },
];

const thresholdMode = ref<ThresholdMode>(deriveThresholdMode(settings.tickerNearbyMaThreshold));
const customThresholdText = ref(String(settings.tickerNearbyMaThreshold));

watch(
  () => settings.tickerNearbyMaThreshold,
  (n) => {
    thresholdMode.value = deriveThresholdMode(n);
    customThresholdText.value = String(n);
  },
);

function onThresholdModeChange(m: ThresholdMode) {
  thresholdMode.value = m;
  if (m === 'custom') return; // 等用户在输入框里填，不在这里改设置
  void settings.setTickerNearbyMaThreshold(m);
}

function commitCustomThreshold() {
  const raw = customThresholdText.value.trim().replace(/%$/, '');
  const n = raw ? Number(raw) : Number.NaN;
  if (!Number.isFinite(n)) {
    customThresholdText.value = String(settings.tickerNearbyMaThreshold);
    return;
  }
  const clamped = clampTickerNearbyMaThreshold(n);
  customThresholdText.value = String(clamped);
  if (clamped !== settings.tickerNearbyMaThreshold) {
    void settings.setTickerNearbyMaThreshold(clamped);
  }
}

// ── 自选最多显示条数 ──
// 预设只列到 TICKER_ITEMS_PRESET_MAX，更大的走「自定义」输入框（上限 TICKER_ITEMS_MAX）。
const itemPresets = Array.from(
  { length: TICKER_ITEMS_PRESET_MAX - TICKER_ITEMS_MIN + 1 },
  (_, i) => {
    const n = TICKER_ITEMS_MIN + i;
    return { value: n, label: `${n} 条` };
  },
);

type ItemsMode = number | 'custom';

function deriveItemsMode(n: number): ItemsMode {
  return itemPresets.some((o) => o.value === n) ? n : 'custom';
}

// mode 是本地状态而不是从设置推导的 computed：刚点「自定义」时还没输入任何数字，
// 此时推不推导都得停在自定义态等用户填，用本地值表达最直接。
const itemsMode = ref<ItemsMode>(deriveItemsMode(settings.tickerItemsPerPage));
const customItemsText = ref(String(settings.tickerItemsPerPage));

// 反向同步：值从别处变了（另一窗口广播的设置，或提交后被夹取）时模式跟着走 ——
// itemsMode 是本地状态，不跟就会与真实值脱节。
watch(
  () => settings.tickerItemsPerPage,
  (n) => {
    itemsMode.value = deriveItemsMode(n);
    customItemsText.value = String(n);
  },
);

const itemOptions = computed(() => [
  ...itemPresets,
  { value: 'custom' as const, label: '自定义' },
]);

function onItemsModeChange(m: ItemsMode) {
  itemsMode.value = m;
  if (m === 'custom') return; // 等用户在输入框里填，不在这里改设置
  void settings.setTickerItemsPerPage(m);
}

/** 失焦/回车时提交。解析失败就回滚到当前值，不写库里一个 NaN。 */
function commitCustomItems() {
  const n = Number.parseInt(customItemsText.value, 10);
  if (Number.isNaN(n)) {
    customItemsText.value = String(settings.tickerItemsPerPage);
    return;
  }
  const clamped = clampTickerItems(n);
  customItemsText.value = String(clamped);
  if (clamped !== settings.tickerItemsPerPage) void settings.setTickerItemsPerPage(clamped);
}

interface PreviewSignal {
  badge: string;
  meta: string;
  rightText: string;
  tone: 'buy' | 'watch' | 'sell' | 'neutral';
  strong: boolean;
  actionable: boolean;
}

interface PreviewRow {
  name: string;
  price: string;
  pct: string;
  delta: string;
  ma: DailyMaLevel;
  signal?: PreviewSignal;
}

function previewMa(period: (typeof DAILY_MA_PERIODS)[number], value: number): DailyMaLevel {
  return {
    period,
    label: `MA${period}`,
    value,
    colorIndex: DAILY_MA_PERIODS.indexOf(period),
  };
}

/** 预览用的样例自选行。条数上限是 TICKER_ITEMS_MAX，所以这里保留完整样例池。 */
const PREVIEW_ROWS: PreviewRow[] = [
  {
    name: '贵州茅台',
    price: '1486.20',
    pct: '+1.24%',
    delta: '+3.2亿',
    ma: previewMa(20, 1482.50),
    signal: { badge: '买·回踩', meta: '68%', rightText: '止1435.00', tone: 'buy', strong: true, actionable: true },
  },
  {
    name: '宁德时代',
    price: '268.44',
    pct: '+0.31%',
    delta: '-860万',
    ma: previewMa(5, 272.20),
    signal: { badge: '临买·突破', meta: '64%', rightText: '距-0.8%', tone: 'watch', strong: false, actionable: true },
  },
  {
    name: '比亚迪',
    price: '312.60',
    pct: '+2.31%',
    delta: '+5.8亿',
    ma: previewMa(30, 309.40),
    signal: { badge: '卖·止盈', meta: '', rightText: '盈+6.4%', tone: 'sell', strong: true, actionable: true },
  },
  { name: '招商银行', price: '42.18', pct: '-0.52%', delta: '-1.4亿', ma: previewMa(10, 42.36) },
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
  { name: '深证成指', price: '10845.60', pct: '+1.12%', delta: '+680亿', ma: previewMa(10, 10985.00) },
];

/** 复用与行情条相同的 evaluateMaProximity 规则，让预览随模式与阈值实时联动。 */
function previewMaOf(row: PreviewRow): MaProximityInfo | null {
  const mode = settings.tickerNearbyMaMode;
  if (mode === 'off') return null;
  const info = evaluateMaProximity(row.ma, Number(row.price), settings.tickerNearbyMaThreshold);
  if (mode === 'nearby' && !info.withinThreshold) return null;
  return info;
}

const previewIndexRows = computed(() =>
  settings.tickerShowIndices ? PREVIEW_INDEX_ROWS : [],
);

function previewSignalOf(row: PreviewRow): PreviewSignal | null {
  const mode = settings.tickerSignalMode;
  if (mode === 'off') return null;
  const sig: PreviewSignal = row.signal ?? {
    badge: '观望',
    meta: '',
    rightText: '61%',
    tone: 'neutral',
    strong: false,
    actionable: false,
  };
  if (mode === 'active' && !sig.actionable) return null;
  return sig;
}

const previewStockRows = computed(() =>
  PREVIEW_ROWS.slice(0, settings.tickerItemsPerPage).map((row) => ({
    row,
    maInfo: previewMaOf(row),
    signalInfo: previewSignalOf(row),
  })),
);

function formatPreviewMaDistance(pct: number): string {
  if (Math.abs(pct) < 0.005) return '0.00%';
  const sign = pct > 0 ? '+' : '';
  return `${sign}${pct.toFixed(2)}%`;
}

/** 预览行的方向。以前价与涨跌都写死 up，跌的行会显示成红色，与实物不符。 */
function rowTone(pct: string): 'up' | 'down' {
  return pct.trim().startsWith('-') ? 'down' : 'up';
}
</script>

<template>
  <section class="panel">
    <p class="panel-hint">桌面右下角悬浮的行情小窗：顶部固定指数，自选按分组展示并支持手动滚动。</p>

    <div class="card">
      <div class="card-body">
        <SettingsRow title="显示行情条" description="与系统托盘菜单里的「显示/隐藏行情条」是同一个开关">
          <NSwitch
            size="small"
            :value="settings.tickerVisible"
            aria-label="显示行情条"
            @update:value="settings.setTickerVisible($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="显示/隐藏快捷键"
          description="全局快捷键，按下即可切换行情条显示或隐藏；退格/Delete 可清除"
        >
          <HotkeyInput
            :model-value="settings.tickerHotkey"
            label="行情条显示/隐藏快捷键"
            @update:model-value="settings.setTickerHotkey($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="固定显示指数"
          description="在行情条顶部固定显示主界面顶栏勾选的全部指数（顺序同步主界面指数设置）"
        >
          <NSwitch
            size="small"
            :value="settings.tickerShowIndices"
            aria-label="行情条固定显示指数"
            @update:value="settings.setTickerShowIndices($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="显示市场概览"
          description="在行情条顶部固定以两行显示两市成交额、较昨同期、盘中预计成交额及涨跌平家数"
        >
          <NSwitch
            size="small"
            :value="settings.tickerShowOverview"
            aria-label="行情条显示市场概览"
            @update:value="settings.setTickerShowOverview($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="显示放量/缩量资金"
          description="在每行行情旁显示较昨日同期的成交额增减（北交所等无成交额标的自动显示量比）；关闭时不发额外请求"
        >
          <NSwitch
            size="small"
            :value="settings.tickerShowTurnoverDelta"
            aria-label="行情条显示放量缩量资金"
            @update:value="settings.setTickerShowTurnoverDelta($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="显示最近均线警示"
          description="在自选标的下方显示离现价最近的日线均线（MA5/10/20/30/60/120，指数不显示），均线沿用主图本色，乖离率以上/下边框标明在线下或线上"
        >
          <SegmentedControl
            :model-value="settings.tickerNearbyMaMode"
            :options="nearbyMaModeOptions"
            label="行情条最近均线显示方式"
            @update:model-value="settings.setTickerNearbyMaMode($event)"
          />
        </SettingsRow>

        <SettingsRow
          v-if="settings.tickerNearbyMaMode !== 'off'"
          title="均线警示阈值"
          :description="`仅靠近时模式按该阈值决定是否显示均线行（可选 ${TICKER_NEARBY_MA_THRESHOLD_MIN}–${TICKER_NEARBY_MA_THRESHOLD_MAX}%）；进入半值内（如 2% 档为 1% 内）触发触线粗边高亮`"
        >
          <SegmentedControl
            :model-value="thresholdMode"
            :options="nearbyMaThresholdOptions"
            label="行情条均线警示阈值"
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
          title="显示买卖点信号"
          description="基于 1 年回测策略与盘中量比/分时/大盘实时过滤，在 A 股下方显示推荐买点、临近买点、卖点与止损提示（自动排除 ETF 与指数）"
        >
          <SegmentedControl
            :model-value="settings.tickerSignalMode"
            :options="signalModeOptions"
            label="行情条买卖点信号显示方式"
            @update:model-value="settings.setTickerSignalMode($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="盘中出信号提醒"
          description="仅在交易时段当 A 股首次触发新买卖点时在行情条顶部弹出内联提醒（悬停看图、点击直达跨分组买卖点汇总）；启动与休市不误报，同日同类信号不重复打扰"
        >
          <SegmentedControl
            :model-value="settings.tickerSignalAlertMode"
            :options="signalAlertModeOptions"
            label="盘中出信号提醒范围"
            @update:model-value="settings.setTickerSignalAlertMode($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="悬停显示行情图表"
          description="鼠标悬停在行情条的股票或指数上时，弹出分时/K 线详情浮窗"
        >
          <NSwitch
            size="small"
            :value="settings.tickerHoverDetail"
            aria-label="悬停行情条显示行情图表"
            @update:value="settings.setTickerHoverDetail($event)"
          />
        </SettingsRow>

        <SettingsRow
          v-if="settings.tickerHoverDetail"
          title="悬停浮窗布局"
          description="双图并排同时展示左栏日 K 线（支持切周/月/分钟 K）与右栏当日分时；浮窗顶部也可一键切换"
        >
          <SegmentedControl
            :model-value="settings.tickerHoverDetailDual ? 'dual' : 'single'"
            :options="hoverDetailLayoutOptions"
            label="悬停浮窗布局"
            @update:model-value="settings.setTickerHoverDetailDual($event === 'dual')"
          />
        </SettingsRow>

        <SettingsRow
          title="背景透明度"
          description="不透明是实心底板。半透明只淡化底板，文字保持实色，圆角还在。全透明去掉底板、圆角与阴影，只留文字浮在桌面上"
        >
          <SegmentedControl
            :model-value="settings.tickerPlateMode"
            :options="plateModeOptions"
            label="行情条背景透明度"
            @update:model-value="settings.setTickerPlateMode($event)"
          />
        </SettingsRow>

        <SettingsRow
          v-if="settings.tickerPlateMode === 'translucent'"
          title="底板不透明度"
          description="可在 30% 到 90% 之间调节。再淡底板就几乎看不见，不如直接选全透明"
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
          title="点击唤醒主界面"
          description="开启时点击行情条会叫出主界面；关闭后它只是纯展示，恢复主界面走托盘或老板键"
        >
          <NSwitch
            size="small"
            :value="settings.tickerClickWakes"
            aria-label="点击行情条唤醒主界面"
            @update:value="settings.setTickerClickWakes($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="限制在屏幕内"
          description="开启时行情条始终留在显示器工作区内，任务栏与 Dock 也遮不住它；关闭后可以拖出屏幕边缘（例如只露出一半），位置同样会记住"
        >
          <NSwitch
            size="small"
            :value="settings.tickerKeepInScreen"
            aria-label="限制行情条在屏幕内"
            @update:value="settings.setTickerKeepInScreen($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="迷你分时线"
          description="在每行行情右侧画一段当日分时走势（09:30–15:00）；关闭后行情条恢复紧凑高度。"
        >
          <NSwitch
            size="small"
            :value="settings.tickerChartEnabled"
            aria-label="行情条迷你分时线"
            @update:value="settings.setTickerChartEnabled($event)"
          />
        </SettingsRow>

        <SettingsRow
          v-if="settings.tickerChartEnabled"
          title="分时线刻度"
          description="带刻度：底部多一条 x 轴线与刻度（早盘两个端点、11:30 后三个，不标文字），横轴范围更好辨认。纯曲线：只留 0% 虚线与价格线，更干净。"
        >
          <SegmentedControl
            :model-value="settings.tickerChartStyle"
            :options="chartStyleOptions"
            label="迷你分时线画法"
            @update:model-value="settings.setTickerChartStyle($event)"
          />
        </SettingsRow>

        <SettingsRow
          title="自选显示条数"
          :description="`按设定条数固定自选区高度（切换分组时窗口不再上下跳动），可选 ${TICKER_ITEMS_MIN}–${TICKER_ITEMS_MAX} 条；内容超出可视高度时可滚轮滚动查看`"
        >
          <SegmentedControl
            :model-value="itemsMode"
            :options="itemOptions"
            label="自选显示条数"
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
      </div>

      <!-- 实景观感预览：按「市场概览 → 固定指数 → 分组切换栏 → 自选列表」分层展示 -->
      <div class="preview-wrap">
        <div class="preview" :class="{ transparent: settings.tickerTransparent }">
          <div class="preview-pill" :class="{ bare: settings.tickerTransparent }" :style="previewPlateStyle">
            <div
              v-if="settings.tickerSignalAlertMode !== 'off'"
              class="preview-alert-banner tabular-nums"
              :class="{ bare: settings.tickerTransparent }"
            >
              <span class="preview-alert-left">
                <Zap :size="10" class="preview-alert-icon" aria-hidden="true" />
                <span class="preview-alert-badge">新买</span>
                <span class="preview-alert-text">贵州茅台</span>
              </span>
              <span class="preview-alert-right">
                <span>买·回踩</span>
                <X :size="9" class="preview-alert-x" aria-hidden="true" />
              </span>
            </div>

            <div v-if="settings.tickerShowOverview" class="preview-overview" :class="{ bare: settings.tickerTransparent }">
              <div class="preview-ov-line">
                <span class="preview-ov-left">
                  <span><span class="ov-muted">两市</span> 1.67万亿</span>
                  <span class="up">+2455亿</span>
                </span>
                <span><span class="ov-muted">预</span> <span class="ov-est">2.15万亿</span></span>
              </div>
              <div class="preview-ov-line">
                <span class="up">涨 4558</span>
                <span class="ov-muted">平 106</span>
                <span class="down">跌 722</span>
              </div>
              <div class="preview-breadth-bar" aria-hidden="true">
                <span class="bar-up" style="width: 84.6%" />
                <span class="bar-flat" style="width: 2.0%" />
                <span class="bar-down" style="width: 13.4%" />
              </div>
            </div>

            <div
              v-if="previewIndexRows.length > 0"
              class="preview-indices"
              :class="{ bare: settings.tickerTransparent }"
            >
              <div
                v-for="row in previewIndexRows"
                :key="row.name"
                class="preview-item"
                :class="{
                  'with-chart': settings.tickerChartEnabled,
                  'is-transparent': settings.tickerTransparent,
                }"
              >
                <div
                  class="preview-row"
                  :class="{ 'with-chart': settings.tickerChartEnabled, 'with-delta': settings.tickerShowTurnoverDelta }"
                >
                  <span class="preview-text">
                    <span class="preview-name-row">
                      <span class="preview-name">{{ row.name }}</span>
                      <span
                        v-if="settings.tickerChartEnabled && settings.tickerShowTurnoverDelta"
                        class="preview-delta"
                        :class="rowTone(row.delta)"
                      >{{ row.delta }}</span>
                    </span>
                    <span class="preview-figures">
                      <span class="preview-price" :class="rowTone(row.pct)">{{ row.price }}</span>
                      <span class="preview-pct" :class="rowTone(row.pct)">{{ row.pct }}</span>
                      <span
                        v-if="!settings.tickerChartEnabled && settings.tickerShowTurnoverDelta"
                        class="preview-delta compact-delta"
                        :class="rowTone(row.delta)"
                      >{{ row.delta }}</span>
                    </span>
                  </span>
                  <SparklinePreview
                    v-if="settings.tickerChartEnabled"
                    :chart-style="settings.tickerChartStyle"
                    :rising="rowTone(row.pct) === 'up'"
                  />
                </div>
              </div>
            </div>

            <div class="preview-group-bar" :class="{ bare: settings.tickerTransparent }">
              <span class="preview-signal-tab tabular-nums">
                <Zap :size="9" aria-hidden="true" />
                3
              </span>
              <span class="preview-pos-tab">持仓</span>
              <span class="preview-group-tab active">
                自选股
                <span class="preview-sig-dot" aria-hidden="true" />
              </span>
              <span class="preview-group-count tabular-nums">{{ PREVIEW_ROWS.length }}</span>
            </div>

            <div class="preview-stock-wrap">
              <div class="preview-stock-list">
                <div
                  v-for="{ row, maInfo, signalInfo } in previewStockRows"
                  :key="row.name"
                  class="preview-item"
                  :class="{
                    'with-chart': settings.tickerChartEnabled,
                    'with-ma': Boolean(maInfo || signalInfo),
                    'is-transparent': settings.tickerTransparent,
                  }"
                >
                  <div
                    class="preview-row"
                    :class="{ 'with-chart': settings.tickerChartEnabled, 'with-delta': settings.tickerShowTurnoverDelta }"
                  >
                    <span class="preview-text">
                      <span class="preview-name-row">
                        <span class="preview-name">{{ row.name }}</span>
                        <span
                          v-if="settings.tickerChartEnabled && settings.tickerShowTurnoverDelta"
                          class="preview-delta"
                          :class="rowTone(row.delta)"
                        >{{ row.delta }}</span>
                      </span>
                      <span class="preview-figures">
                        <span class="preview-price" :class="rowTone(row.pct)">{{ row.price }}</span>
                        <span class="preview-pct" :class="rowTone(row.pct)">{{ row.pct }}</span>
                        <span
                          v-if="!settings.tickerChartEnabled && settings.tickerShowTurnoverDelta"
                          class="preview-delta compact-delta"
                          :class="rowTone(row.delta)"
                        >{{ row.delta }}</span>
                      </span>
                    </span>
                    <SparklinePreview
                      v-if="settings.tickerChartEnabled"
                      :chart-style="settings.tickerChartStyle"
                      :rising="rowTone(row.pct) === 'up'"
                    />
                  </div>

                  <div
                    v-if="maInfo"
                    class="preview-ma-row tabular-nums"
                    :class="[
                      `ma-lv-${maInfo.level}`,
                      `ma-${maInfo.side}`,
                      `ma-c-${maInfo.ma.colorIndex}`,
                    ]"
                  >
                    <span class="ma-left">
                      <span class="ma-bar" aria-hidden="true" />
                      <span class="ma-name">{{ maInfo.ma.label }}</span>
                      <span class="ma-price">{{ maInfo.ma.value.toFixed(2) }}</span>
                    </span>
                    <span class="ma-pill">
                      <span class="ma-dist">{{ formatPreviewMaDistance(maInfo.distancePct) }}</span>
                    </span>
                  </div>

                  <div
                    v-if="signalInfo"
                    class="preview-signal-row tabular-nums"
                    :class="[`sig-${signalInfo.tone}`, { 'sig-strong': signalInfo.strong }]"
                  >
                    <span class="sig-left">
                      <span class="sig-dot" aria-hidden="true" />
                      <span class="sig-badge">{{ signalInfo.badge }}</span>
                      <span v-if="signalInfo.meta" class="sig-meta">{{ signalInfo.meta }}</span>
                    </span>
                    <span class="sig-right">{{ signalInfo.rightText }}</span>
                  </div>
                </div>
              </div>
              <span
                v-if="settings.tickerItemsPerPage < PREVIEW_ROWS.length"
                class="preview-scrollbar"
                aria-hidden="true"
              >
                <span class="preview-scrollbar-thumb" />
              </span>
            </div>
          </div>
        </div>
      </div>

      <p class="card-foot">
        行情条按自选分组展示，可在行情条上直接切换分组；分组顺序与组内自选顺序请在「自选列表」中调整。
      </p>
    </div>

    <div v-if="settings.tickerHotkeyError" class="note">
      <CircleAlert :size="12" aria-hidden="true" />
      <span>{{ settings.tickerHotkeyError }}，原快捷键保持不变。</span>
    </div>
  </section>
</template>

<style scoped>
/* 棋盘格底：透明与否只有在「有东西可以透过去」时才看得出来 */
.preview-wrap {
  padding: 0 var(--space-4) var(--space-3);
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
  min-width: 216px;
  padding: 5px 10px;
  border-radius: 7px;
  background: var(--color-surface-1);
  box-shadow: 0 2px 8px rgba(0, 0, 0, 0.28), 0 0 0 0.5px rgba(255, 255, 255, 0.06);
}
/* 透明模式下底板、圆角、阴影必须一起消失 —— 只去 background 会留一圈阴影脏边 */
.preview-pill.bare {
  background: transparent;
  border-radius: 0;
  box-shadow: none;
}
.preview-indices {
  padding-bottom: 4px;
  margin-bottom: 4px;
  border-bottom: 1px solid var(--color-border-0);
}
.preview-indices.bare {
  border-bottom-color: rgba(128, 128, 128, 0.28);
}
.preview-group-bar {
  display: flex;
  align-items: center;
  gap: 3px;
  margin-bottom: 3px;
  padding-bottom: 3px;
  border-bottom: 1px solid var(--color-border-0);
}
.preview-group-bar.bare {
  border-bottom-color: rgba(128, 128, 128, 0.24);
}
.preview-group-tab {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px 5px;
  border-radius: var(--radius-sm);
  font-size: 10px;
  line-height: 14px;
  color: var(--color-text-tertiary);
}
.preview-signal-tab {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 1px 4px;
  border-radius: var(--radius-sm);
  background: var(--color-up-bg);
  color: var(--color-up);
  font-family: var(--font-mono);
  font-size: 9.5px;
  font-weight: var(--font-weight-semibold);
  line-height: 14px;
}
.preview-pos-tab {
  display: inline-flex;
  align-items: center;
  padding: 1px 4px;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-cost-line);
  font-family: var(--font-sans);
  font-size: 9.5px;
  font-weight: var(--font-weight-medium);
  line-height: 14px;
}
.preview-sig-dot {
  width: 4.5px;
  height: 4.5px;
  border-radius: 9999px;
  background: var(--color-up);
}
.preview-alert-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 4px;
  margin-bottom: 4px;
  padding: 2px 4px 2px 5px;
  border-radius: 4px;
  border: 1px solid color-mix(in srgb, var(--color-up) 40%, transparent);
  background: var(--color-up-bg);
  font-size: 9.5px;
  line-height: 1.3;
}
.preview-alert-banner.bare {
  background: color-mix(in srgb, var(--color-surface-1) 76%, var(--color-up-bg));
}
.preview-alert-left {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  min-width: 0;
}
.preview-alert-icon {
  color: var(--color-up);
  flex-shrink: 0;
}
.preview-alert-badge {
  padding: 0 3px;
  border-radius: 2px;
  background: var(--color-up);
  color: #fff;
  font-size: 8.5px;
  font-weight: var(--font-weight-semibold);
  line-height: 13px;
}
.preview-alert-text {
  color: var(--color-text-primary);
  font-weight: var(--font-weight-medium);
}
.preview-alert-right {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  color: var(--color-up);
  font-family: var(--font-mono);
  font-size: 9px;
  font-weight: var(--font-weight-semibold);
}
.preview-alert-x {
  color: var(--color-text-tertiary);
}
.preview-group-tab.active {
  color: var(--color-accent);
  background: var(--color-accent-dim);
  font-weight: var(--font-weight-medium);
}
.preview-group-count {
  margin-left: auto;
  font-size: 9.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
.preview-stock-wrap {
  display: flex;
  align-items: stretch;
  gap: 3px;
}
.preview-stock-list {
  flex: 1;
  min-width: 0;
}
.preview-scrollbar {
  width: 3px;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
}
.preview-scrollbar-thumb {
  width: 3px;
  height: 45%;
  min-height: 12px;
  border-radius: 9999px;
  background: var(--color-border-1);
}

.preview-item {
  display: flex;
  flex-direction: column;
}
.preview-item.with-chart + .preview-item.with-chart {
  margin-top: var(--space-1);
}
.preview-item.with-ma + .preview-item,
.preview-item + .preview-item.with-ma {
  margin-top: 3px;
  padding-top: 3px;
  border-top: 1px solid var(--color-border-0);
}
.preview-item.is-transparent.with-ma + .preview-item,
.preview-item.is-transparent + .preview-item.with-ma {
  border-top-color: rgba(128, 128, 128, 0.22);
}
.preview-row {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  line-height: 1.4;
  font-size: var(--text-xs);
}
.preview-row.with-chart {
  gap: var(--space-2);
}

/* ── 均线副行预览：与 TickerBar.vue 的 .ticker-ma-row 保持同款视觉 ── */
.preview-ma-row {
  --ma-color: var(--color-text-secondary);
  --ma-dist-color: var(--color-text-tertiary);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  margin-top: 1px;
  padding: 2px 0 0;
  font-size: 9.5px;
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}
.preview-ma-row.ma-c-0 { --ma-color: var(--color-ma-5); }
.preview-ma-row.ma-c-1 { --ma-color: var(--color-ma-10); }
.preview-ma-row.ma-c-2 { --ma-color: var(--color-ma-20); }
.preview-ma-row.ma-c-3 { --ma-color: var(--color-ma-30); }
.preview-ma-row.ma-c-4 { --ma-color: var(--color-ma-60); }
.preview-ma-row.ma-c-5 { --ma-color: var(--color-ma-120); }
.preview-ma-row.ma-resistance { --ma-dist-color: var(--color-down); }
.preview-ma-row.ma-support { --ma-dist-color: var(--color-up); }
.preview-ma-row .ma-left {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  color: var(--color-text-secondary);
}
.preview-ma-row .ma-bar {
  --mark: var(--ma-color);
  width: 5px;
  height: 9px;
  flex-shrink: 0;
  position: relative;
}
.preview-ma-row .ma-bar::before {
  content: "";
  position: absolute;
  left: 0;
  top: 0;
  width: 2.5px;
  height: 9px;
  border-radius: 1px;
  background: var(--mark);
}
.preview-ma-row .ma-name {
  color: var(--ma-color);
  font-weight: var(--font-weight-medium);
}
.preview-ma-row .ma-pill {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  flex-shrink: 0;
  padding: 1px 0;
  background: transparent;
  color: var(--ma-dist-color);
  line-height: 13px;
}
.preview-ma-row.ma-lv-1 .ma-bar { opacity: 0.52; }
.preview-ma-row.ma-lv-1 .ma-name { opacity: 0.78; }
.preview-ma-row.ma-lv-1 .ma-price { color: var(--color-text-secondary); }
.preview-ma-row.ma-lv-1 .ma-pill { opacity: 0.78; }
.preview-ma-row.ma-lv-1.ma-resistance .ma-pill { border-top: 1px dashed var(--ma-dist-color); }
.preview-ma-row.ma-lv-1.ma-support .ma-pill { border-bottom: 1px dashed var(--ma-dist-color); }
.preview-ma-row.ma-lv-2 .ma-name,
.preview-ma-row.ma-lv-2 .ma-price { font-weight: var(--font-weight-semibold); }
.preview-ma-row.ma-lv-2 .ma-price { color: var(--color-text-primary); }
.preview-ma-row.ma-lv-2 .ma-pill { font-weight: var(--font-weight-bold); }
.preview-ma-row.ma-lv-2.ma-resistance .ma-pill {
  padding: 1px 0 0;
  border-top: 2px solid var(--ma-dist-color);
}
.preview-ma-row.ma-lv-2.ma-support .ma-pill {
  padding: 0 0 1px;
  border-bottom: 2px solid var(--ma-dist-color);
}
.preview-text {
  display: contents;
}
.preview-name-row {
  display: contents;
}
.preview-row.with-chart .preview-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  flex: 1;
  min-width: 0;
}
.preview-row.with-chart .preview-name-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 4px;
  width: 100%;
  min-width: 0;
}
.preview-delta {
  flex-shrink: 0;
  font-size: 10px;
  font-family: var(--font-mono);
  text-align: right;
  white-space: nowrap;
}
.preview-delta.compact-delta {
  min-width: 36px;
}
.preview-row.with-delta:not(.with-chart) .preview-pct {
  width: 42px;
}
.preview-figures {
  display: flex;
  align-items: baseline;
  gap: var(--space-1);
}
.preview-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  color: var(--color-text-primary);
}
.preview-row.with-chart .preview-name {
  flex: 0 1 auto;
  line-height: 1.3;
}
.preview-price {
  text-align: right;
  font-family: var(--font-mono);
}
.preview-pct {
  width: 48px;
  text-align: right;
  font-family: var(--font-mono);
}
/* 与行情条的挂图态一致：价格 12px/600、涨跌收进同色胶囊 */
.preview-row.with-chart .preview-figures {
  width: 100%;
  align-items: center;
  justify-content: space-between;
}
.preview-row.with-chart .preview-price {
  width: auto;
  font-size: var(--text-sm);
  line-height: 1.3;
  font-weight: var(--font-weight-semibold);
}
.preview-row.with-chart .preview-pct {
  width: auto;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0 3px;
  border-radius: var(--radius-sm);
  font-size: 10px;
  line-height: 14px;
  font-weight: var(--font-weight-semibold);
  background: var(--color-up-bg);
}
.preview-row.with-chart .preview-pct.down {
  background: var(--color-down-bg);
}
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.preview-overview {
  display: flex;
  flex-direction: column;
  gap: 1px;
  padding-bottom: 4px;
  margin-bottom: 4px;
  border-bottom: 1px solid var(--color-border-0);
  font-size: 10px;
  line-height: 1.35;
  font-family: var(--font-mono);
  min-width: 196px;
}
.preview-overview.bare {
  border-bottom-color: rgba(128, 128, 128, 0.28);
}
.preview-ov-line {
  display: flex;
  justify-content: space-between;
  gap: 6px;
  white-space: nowrap;
  color: var(--color-text-primary);
}
.preview-ov-left {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
}
.ov-muted {
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
}
.ov-est {
  color: var(--color-text-secondary);
}
.preview-breadth-bar {
  display: flex;
  height: 2px;
  margin-top: 2px;
  border-radius: 2px;
  overflow: hidden;
  background: var(--color-surface-2);
  gap: 1px;
}
.preview-overview.bare .preview-breadth-bar {
  background: rgba(128, 128, 128, 0.2);
}
.preview-breadth-bar .bar-up { background: var(--color-up); }
.preview-breadth-bar .bar-flat { background: var(--color-text-tertiary); }
.preview-breadth-bar .bar-down { background: var(--color-down); }
.input-with-unit {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
.input-unit {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.preview-signal-row {
  --sig-color: var(--color-text-tertiary);
  --sig-bg: transparent;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  margin-top: 1px;
  padding: 1px 0;
  border-radius: 3px;
  background: var(--sig-bg);
  font-size: 9.5px;
  font-family: var(--font-mono);
  line-height: 1.3;
  white-space: nowrap;
}
.preview-signal-row.sig-buy { --sig-color: var(--color-up); }
.preview-signal-row.sig-buy.sig-strong { --sig-bg: var(--color-up-bg); }
.preview-signal-row.sig-watch { --sig-color: var(--color-warning); }
.preview-signal-row.sig-sell { --sig-color: var(--color-down); }
.preview-signal-row.sig-sell.sig-strong { --sig-bg: var(--color-down-bg); }
.preview-signal-row .sig-left {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
.preview-signal-row .sig-dot {
  width: 5px;
  height: 5px;
  border-radius: 9999px;
  background: var(--sig-color);
}
.preview-signal-row .sig-badge {
  color: var(--sig-color);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-semibold);
}
.preview-signal-row .sig-meta {
  color: var(--color-text-secondary);
  font-size: 9px;
}
.preview-signal-row .sig-right {
  color: var(--color-text-secondary);
  font-size: 9px;
}
.preview-signal-row.sig-strong .sig-right {
  color: var(--sig-color);
  font-weight: var(--font-weight-semibold);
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
</style>
