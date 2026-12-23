<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue';
import { NSelect, useMessage } from 'naive-ui';
import { ArrowLeft, BookOpen, ChevronDown, ChevronUp, RefreshCw, TrendingUp, Wallet } from '@lucide/vue';
import type { DailyBarSelection, MainOverlayType, PeriodType, StrategyTradeRecord, SubIndicatorType } from '@/types';
import { useStrategyStore } from '@/stores/strategy';
import { useQuoteStore } from '@/stores/quote';
import { useWatchlistStore } from '@/stores/watchlist';
import { useSettingsStore } from '@/stores/settings';
import { useEscapeKey } from '@/composables/useEscapeKey';
import type { OpenStrategyTarget } from '@/utils/keys';
import { cnCategory, formatCode, formatPrice, getQuotePrecision } from '@/utils/format';
import {
  STRATEGY_BENCHMARKS,
  STRATEGY_FILTER_OPTIONS,
  compareStrategyTableRows,
  defaultStrategyTableSortDir,
  exitReasonLabel,
  filterStrategyRows,
  formatMarketThermometer,
  formatProfitFactor,
  formatPullbackShort,
  formatSignedPct,
  isActionableSignal,
  regimeLabel,
  resolveRowStage,
  resolveStopPrice,
  signalTone,
  stageLabel,
  type StrategyFilterMode,
  type StrategyTableSortDir,
  type StrategyTableSortInput,
  type StrategyTableSortKey,
} from '@/utils/strategyFormat';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import PositionDialog, { type PositionDialogTarget } from '@/components/watchlist/PositionDialog.vue';
import StrategyGuideDialog from './StrategyGuideDialog.vue';
import DetailChartPane from '@/components/detail/DetailChartPane.vue';
import HistoricalMinuteDialog from '@/components/detail/HistoricalMinuteDialog.vue';

const props = defineProps<{
  initialTarget?: OpenStrategyTarget | null;
}>();

const emit = defineEmits<{
  close: [];
}>();

const strategyStore = useStrategyStore();
const quoteStore = useQuoteStore();
const watchlistStore = useWatchlistStore();
const settingsStore = useSettingsStore();
const message = useMessage();

const filterMode = ref<StrategyFilterMode>('all');

interface SortHeader {
  align: 'left' | 'right';
  parts: { key: StrategyTableSortKey; label: string }[];
}

/** 今日待办分队看板表头：清晰呈现分时信号、阶段趋势、支撑均线/N字止损与2.5年参考。 */
const TABLE_HEADERS: SortHeader[] = [
  { align: 'left', parts: [{ key: 'name', label: '标的' }] },
  {
    align: 'right',
    parts: [
      { key: 'price', label: '最新价' },
      { key: 'change_pct', label: '涨跌' },
    ],
  },
  { align: 'left', parts: [{ key: 'signal', label: '分时信号' }] },
  {
    align: 'left',
    parts: [
      { key: 'stage', label: '阶段与趋势' },
      { key: 'pullback_depth', label: '回调幅度' },
    ],
  },
  { align: 'right', parts: [{ key: 'n_stop', label: '支撑均线 / N字止损' }] },
  {
    align: 'right',
    parts: [
      { key: 'profit_factor', label: '盈亏比' },
      { key: 'win_rate', label: '胜率' },
      { key: 'trade_count', label: '笔数' },
    ],
  },
  { align: 'right', parts: [{ key: 'position_pnl', label: '持仓盈亏' }] },
];

const groupFilterId = ref<number>(0);
const sortKey = ref<StrategyTableSortKey>('signal');
const sortDir = ref<StrategyTableSortDir>('desc');
const selectedKey = ref<string>('');
const detailOpen = ref(true);
const showPositionDialog = ref(false);
const showGuideDialog = ref(false);
const positionTarget = ref<PositionDialogTarget | null>(null);

// 下半区右侧宽屏图表状态：默认日 K + 买卖点标注
const activePeriod = ref<PeriodType>('daily');
const activeMainOverlay = ref<MainOverlayType>('MA');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const showSignalMarkers = ref(true);
const historicalSelection = ref<DailyBarSelection | null>(null);
const focusedTradeDate = ref<string | null>(null);
const chartPaneRef = ref<InstanceType<typeof DetailChartPane> | null>(null);

useEscapeKey(() => {
  if (!showPositionDialog.value && !showGuideDialog.value && historicalSelection.value === null) {
    emit('close');
  }
});

onMounted(async () => {
  strategyStore.markAlertsRead();
  await Promise.all([
    strategyStore.fetchOverview(),
    strategyStore.fetchSignals(),
    strategyStore.fetchPositions(),
  ]);
  if (props.initialTarget) {
    selectedKey.value = `${props.initialTarget.market}:${props.initialTarget.code}`;
    detailOpen.value = true;
    void strategyStore.fetchStockDetail(props.initialTarget.code, props.initialTarget.market);
  } else if (stats.value.actionable > 0) {
    filterMode.value = 'actionable';
  } else if (stats.value.pullbackReady > 0) {
    filterMode.value = 'pullback_ready';
  }
});

watch(
  () => props.initialTarget,
  (t) => {
    if (t) {
      selectedKey.value = `${t.market}:${t.code}`;
      detailOpen.value = true;
      void strategyStore.fetchStockDetail(t.code, t.market);
    }
  },
);

const zz1000Thermometer = computed(() =>
  formatMarketThermometer(strategyStore.overview?.benchmark_regimes?.['sh000852']),
);

const secondaryBenchmarks = computed(() => {
  const map = strategyStore.overview?.benchmark_regimes ?? {};
  return STRATEGY_BENCHMARKS.filter((bm) => bm.code !== 'sh000852').map((bm) => ({
    code: bm.code,
    name: bm.label,
    regime: map[bm.code] ?? 'neutral',
  }));
});

const nameMap = computed(() => {
  const m = new Map<string, string>();
  for (const item of watchlistStore.items) {
    m.set(`${item.market}:${item.code}`, item.name);
  }
  return m;
});

function displayName(code: string, market: string, fallback: string): string {
  return nameMap.value.get(`${market}:${code}`) || fallback || formatCode(code);
}

const recentAlertKeys = computed(() =>
  strategyStore.getRecentAlertKeys(settingsStore.tickerSignalAlertMode),
);

const groupFilterOptions = computed(() => [
  { label: '全部分组', value: 0 },
  ...watchlistStore.groups.map((g) => ({ label: g.name, value: g.id })),
]);

watch(
  () => watchlistStore.groups.map((g) => g.id).join(','),
  () => {
    if (groupFilterId.value !== 0 && !watchlistStore.groups.some((g) => g.id === groupFilterId.value)) {
      groupFilterId.value = 0;
    }
  },
);

const allRows = computed(() => {
  return strategyStore.profileList.map((profile) => {
    const key = `${profile.market}:${profile.code}`;
    const signal = strategyStore.getSignal(profile.code, profile.market) ?? null;
    const position = strategyStore.getPosition(profile.code, profile.market) ?? null;
    const quote = quoteStore.getQuote(profile.code, profile.market) ?? null;
    const stage = resolveRowStage(profile, signal);
    const ts = profile.trend_summary ?? null;
    const pullbackDays = signal?.pullback_days ?? ts?.pullback_days ?? 0;
    const pullbackDepthPct = signal?.pullback_depth_pct ?? ts?.pullback_depth_pct ?? 0;
    const nStopPrice = resolveStopPrice(position, signal, ts);
    const supportMaPeriod = ts?.support_ma_period ?? null;
    const supportMaPrice = ts?.support_ma_price ?? null;
    return {
      key,
      profile,
      signal,
      position,
      quote,
      stage,
      pullbackDays,
      pullbackDepthPct,
      nStopPrice,
      supportMaPeriod,
      supportMaPrice,
      name: displayName(profile.code, profile.market, profile.name),
    };
  });
});

const rows = computed(() => {
  if (groupFilterId.value === 0) return allRows.value;
  const allowed = new Set(
    watchlistStore.itemsOfGroup(groupFilterId.value).map((w) => `${w.market}:${w.code}`),
  );
  return allRows.value.filter((r) => allowed.has(r.key));
});

const stats = computed(() => {
  let actionable = 0;
  let pullbackReady = 0;
  let waitBWave = 0;
  let waitPullback = 0;
  let trendBroken = 0;
  let positions = 0;

  for (const r of rows.value) {
    if (r.signal && isActionableSignal(r.signal.kind)) actionable += 1;
    if (r.position) positions += 1;
    switch (r.stage) {
      case 'pullback_ready': pullbackReady += 1; break;
      case 'wait_b_wave': waitBWave += 1; break;
      case 'wait_pullback': waitPullback += 1; break;
      default: trendBroken += 1; break;
    }
  }

  return {
    analyzed: strategyStore.overview?.eligible_count ?? rows.value.length,
    skippedNonA: strategyStore.overview?.skipped_non_a_count ?? 0,
    actionable,
    pullbackReady,
    waitBWave,
    waitPullback,
    trendBroken,
    positions,
  };
});

const filteredRows = computed(() => {
  const sorted = filterStrategyRows(rows.value, filterMode.value);
  const key = sortKey.value;
  const dir = sortDir.value;
  const recent = recentAlertKeys.value;
  sorted.sort((a, b) => compareStrategyTableRows(toSortInput(a, recent), toSortInput(b, recent), key, dir));
  return sorted;
});

function filterCount(mode: StrategyFilterMode): number {
  switch (mode) {
    case 'actionable': return stats.value.actionable;
    case 'pullback_ready': return stats.value.pullbackReady;
    case 'wait_b_wave': return stats.value.waitBWave;
    case 'wait_pullback': return stats.value.waitPullback;
    case 'trend_broken': return stats.value.trendBroken;
    case 'position': return stats.value.positions;
    default: return rows.value.length;
  }
}

function toSortInput(
  row: (typeof allRows.value)[number],
  recent: ReadonlySet<string>,
): StrategyTableSortInput {
  const pnl = row.position && row.signal?.position_pnl_pct != null ? row.signal.position_pnl_pct : null;
  return {
    name: row.name,
    price: row.quote?.price ?? null,
    changePct: row.quote?.change_pct ?? null,
    signalKind: row.signal?.kind ?? null,
    setupScore: row.stage === 'pullback_ready' && !row.position ? row.signal?.score : undefined,
    recentAlert: recent.has(row.key),
    stage: row.stage,
    pullbackDepthPct: row.pullbackDepthPct,
    nStopPrice: row.nStopPrice,
    profitFactor: row.profile.profit_factor,
    winRate: row.profile.win_rate,
    tradeCount: row.profile.trade_count,
    positionPnlPct: pnl,
  };
}

function toggleSort(key: StrategyTableSortKey) {
  if (sortKey.value === key) {
    sortDir.value = sortDir.value === 'desc' ? 'asc' : 'desc';
  } else {
    sortKey.value = key;
    sortDir.value = defaultStrategyTableSortDir(key);
  }
}

function ariaSort(key: StrategyTableSortKey): 'ascending' | 'descending' | 'none' {
  if (sortKey.value !== key) return 'none';
  return sortDir.value === 'asc' ? 'ascending' : 'descending';
}

function sortButtonLabel(key: StrategyTableSortKey, label: string): string {
  if (sortKey.value !== key) {
    const dir = defaultStrategyTableSortDir(key);
    return `${label}，点击按${dir === 'asc' ? '升序' : '降序'}排列`;
  }
  return sortDir.value === 'desc'
    ? `${label}，当前降序，点击改为升序`
    : `${label}，当前升序，点击改为降序`;
}

watch(
  filteredRows,
  (list) => {
    if (list.length === 0) return;
    if (!selectedKey.value || !list.some((r) => r.key === selectedKey.value)) {
      selectedKey.value = list[0].key;
    }
  },
  { immediate: true },
);

const selectedRow = computed(() => {
  const byFiltered = filteredRows.value.find((r) => r.key === selectedKey.value);
  if (byFiltered) return byFiltered;
  return allRows.value.find((r) => r.key === selectedKey.value) ?? null;
});

const activeStrategyEval = computed(() => {
  const profile = selectedRow.value?.profile;
  if (!profile) return null;
  return profile.all_strategies[0] ?? null;
});

const selectedTradesDesc = computed(() => {
  const trades = activeStrategyEval.value?.trades ?? [];
  return [...trades].reverse();
});

watch(selectedKey, () => {
  historicalSelection.value = null;
  focusedTradeDate.value = null;
});

function selectStockRow(key: string) {
  selectedKey.value = key;
  detailOpen.value = true;
}

async function runAfterDailyReady(
  entryDate: string,
  action: () => Promise<boolean> | undefined,
) {
  const targetKey = selectedKey.value;
  focusedTradeDate.value = entryDate;
  if (activePeriod.value !== 'daily') {
    activePeriod.value = 'daily';
    await nextTick();
  }
  const ok = (await action()) ?? false;
  if (!ok && focusedTradeDate.value === entryDate && selectedKey.value === targetKey) {
    message.info('当前数据源历史日 K 暂未覆盖该交易日');
  }
}

async function focusTradeOnChart(t: StrategyTradeRecord) {
  showSignalMarkers.value = true;
  await runAfterDailyReady(t.entry_date, () =>
    chartPaneRef.value?.scrollToDate(t.entry_date, t.exit_date),
  );
}

async function openTradeEntryMinute(t: StrategyTradeRecord) {
  await runAfterDailyReady(t.entry_date, () =>
    chartPaneRef.value?.selectDailyBar(t.entry_date),
  );
}

function resetChartToLatest() {
  focusedTradeDate.value = null;
  chartPaneRef.value?.scrollToLatest();
}

async function handleRefreshAll() {
  try {
    await strategyStore.refreshAnalysis();
    message.success('已触发 2.5 年前复权日 K 同步与趋势分时回调重算');
  } catch (e) {
    message.error(`刷新失败: ${String(e).slice(0, 80)}`);
  }
}

async function handleRefreshSingle() {
  const row = selectedRow.value;
  if (!row) return;
  try {
    await strategyStore.refreshAnalysis(row.profile.code, row.profile.market);
    message.success(`已刷新 ${row.name} 策略分析`);
  } catch (e) {
    message.error(`刷新失败: ${String(e).slice(0, 80)}`);
  }
}

function openPositionEditor(code: string, market: string, name: string) {
  positionTarget.value = { code, market, name };
  showPositionDialog.value = true;
}

function regimeClass(r: string): string {
  if (r === 'bullish') return 'regime-bull';
  if (r === 'bearish') return 'regime-bear';
  return 'regime-neutral';
}

function fmtPrice(code: string, value: number | null | undefined, refPrice?: number | null): string {
  if (value == null || !Number.isFinite(value) || value <= 0) return '--';
  return formatPrice(value, '--', getQuotePrecision(code, refPrice ?? value));
}
</script>

<template>
  <div class="strategy-page">
    <!-- 顶栏 -->
    <header class="sp-header">
      <div class="sp-header-left">
        <button type="button" class="sp-back-btn" @click="emit('close')">
          <ArrowLeft :size="14" aria-hidden="true" />
          返回看盘
        </button>
        <div class="sp-title-group">
          <h1 class="sp-title">趋势分时回调工作台</h1>
          <span class="sp-subtitle">支撑附近观察 · 收复 MA5 后等分时确认 · 历史统计为日线模拟</span>
        </div>
      </div>

      <div class="sp-header-right">
        <span v-if="strategyStore.analyzing" class="sp-progress tabular-nums">
          正在分析 {{ strategyStore.progressDone }} / {{ strategyStore.progressTotal || '?' }}
        </span>
        <button
          type="button"
          class="sp-guide-btn"
          title="查看趋势分时回调入场、等B浪、N字止损、MA5/MA10退出与反T规则"
          @click="showGuideDialog = true"
        >
          <BookOpen :size="13" aria-hidden="true" />
          策略说明
        </button>
        <button
          type="button"
          class="sp-refresh-btn"
          :disabled="strategyStore.analyzing"
          @click="handleRefreshAll"
        >
          <RefreshCw :size="13" :class="{ 'is-spinning': strategyStore.analyzing }" aria-hidden="true" />
          {{ strategyStore.analyzing ? '分析中…' : '重新分析 2.5 年数据' }}
        </button>
      </div>
    </header>

    <!-- 中证1000 温度计 + 阶段计数摘要条 -->
    <section class="sp-summary-bar tabular-nums">
      <div class="summary-left">
        <span class="thermo-pill" :class="`thermo-${zz1000Thermometer.tone}`">
          <span class="thermo-dot" aria-hidden="true" />
          <strong>中证1000</strong>
          <span>{{ zz1000Thermometer.compact }}</span>
        </span>

        <span class="metric-div" aria-hidden="true" />

        <span class="metric-item" :title="`已自动排除 ${stats.skippedNonA} 只指数/LOF/非CN标的`">
          <span class="metric-label">已分析</span>
          <strong>{{ stats.analyzed }}</strong>
        </span>
        <span class="metric-item">
          <span class="metric-label">有信号</span>
          <strong class="up">{{ stats.actionable }}</strong>
        </span>
        <span class="metric-item">
          <span class="metric-label">今日盯买</span>
          <strong class="accent">{{ stats.pullbackReady }}</strong>
        </span>
        <span class="metric-item">
          <span class="metric-label">等B浪</span>
          <strong class="warn">{{ stats.waitBWave }}</strong>
        </span>
        <span class="metric-item">
          <span class="metric-label">持仓</span>
          <strong>{{ stats.positions }}</strong>
        </span>
      </div>

      <div class="summary-regimes">
        <span v-for="b in secondaryBenchmarks" :key="b.code" class="regime-chip">
          <span class="regime-name">{{ b.name }}</span>
          <span class="regime-pill" :class="regimeClass(b.regime)">{{ regimeLabel(b.regime) }}</span>
        </span>
      </div>
    </section>

    <!-- 今日待办分队筛选条 -->
    <div class="sp-toolbar">
      <div class="sp-filters" role="tablist" aria-label="阶段分队筛选">
        <NSelect
          v-if="watchlistStore.groups.length > 1"
          v-model:value="groupFilterId"
          size="tiny"
          class="group-filter-select"
          :options="groupFilterOptions"
          aria-label="按自选分组筛选"
        />
        <button
          v-for="opt in STRATEGY_FILTER_OPTIONS"
          :key="opt.value"
          type="button"
          class="filter-chip"
          :class="{ active: filterMode === opt.value }"
          @click="filterMode = opt.value"
        >
          {{ opt.label }} ({{ filterCount(opt.value) }})
        </button>
      </div>

      <div class="sp-toolbar-right">
        <button
          v-if="selectedRow"
          type="button"
          class="drawer-toggle-btn"
          :title="detailOpen ? '收起下方详情，全屏查看看板' : '展开下方单股图表与规则明细'"
          @click="detailOpen = !detailOpen"
        >
          <ChevronDown v-if="detailOpen" :size="13" aria-hidden="true" />
          <ChevronUp v-else :size="13" aria-hidden="true" />
          {{ detailOpen ? '收起详情' : '展开详情' }}
        </button>
      </div>
    </div>

    <!-- 上半区：全宽今日待办分队看板表 -->
    <section class="sp-table-pane">
      <div v-if="rows.length === 0" class="sp-empty">
        <TrendingUp :size="28" class="empty-icon" aria-hidden="true" />
        <p class="empty-title">
          {{ strategyStore.analyzing ? '正在同步近 2.5 年前复权日 K 并评估双多头与回调阶段…' : '暂无符合条件的 A 股 / ETF 自选分析结果' }}
        </p>
        <p class="empty-desc">
          覆盖 CN A 股个股（主板 / 创业板 / 科创板 / 北交所）与场内 ETF，指数、LOF 与 B 股已自动排除。
        </p>
      </div>

      <div v-else-if="filteredRows.length === 0" class="sp-empty">
        <p class="empty-title">当前分队下暂无标的</p>
        <button type="button" class="filter-reset" @click="filterMode = 'all'; groupFilterId = 0">查看全部标的</button>
      </div>

      <table v-else class="sp-table tabular-nums">
        <thead>
          <tr>
            <th
              v-for="col in TABLE_HEADERS"
              :key="col.parts.map((p) => p.key).join('/')"
              :class="{ num: col.align === 'right' }"
              :aria-sort="col.parts.length === 1 ? ariaSort(col.parts[0].key) : undefined"
            >
              <span
                class="th-sort-group"
                :class="{ 'is-num': col.align === 'right', 'is-split': col.parts.length > 1 }"
              >
                <template v-for="(part, pi) in col.parts" :key="part.key">
                  <span v-if="pi > 0" class="th-sep" aria-hidden="true">/</span>
                  <button
                    type="button"
                    class="th-sort"
                    :class="{ active: sortKey === part.key }"
                    :aria-label="sortButtonLabel(part.key, part.label)"
                    @click="toggleSort(part.key)"
                  >
                    {{ part.label }}
                    <span v-if="sortKey === part.key" class="th-arrow" aria-hidden="true">
                      <ChevronUp v-if="sortDir === 'asc'" :size="11" />
                      <ChevronDown v-else :size="11" />
                    </span>
                  </button>
                </template>
              </span>
            </th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="r in filteredRows"
            :key="r.key"
            :class="{ selected: selectedRow?.key === r.key }"
            @click="selectStockRow(r.key)"
          >
            <td>
              <div class="stock-cell">
                <MarketTag :code="r.profile.code" :category="cnCategory(r.profile.code)" />
                <span class="stock-name">{{ r.name }}</span>
                <span class="stock-code">{{ formatCode(r.profile.code) }}</span>
              </div>
            </td>
            <td class="num">
              <span v-if="r.quote" :class="r.quote.change_pct >= 0 ? 'up' : 'down'">
                {{ fmtPrice(r.profile.code, r.quote.price, r.quote.price) }}
                <span class="quote-pct">{{ formatSignedPct(r.quote.change_pct, 2) }}</span>
              </span>
              <span v-else class="muted">--</span>
            </td>
            <td>
              <div class="sig-cell">
                <span v-if="r.signal" class="sig-badge-wrap">
                  <span
                    v-if="recentAlertKeys.has(r.key)"
                    class="sig-new-tag"
                    :class="`sig-${signalTone(r.signal.kind)}`"
                  >新</span>
                  <span class="sig-badge" :class="`sig-${signalTone(r.signal.kind)}`">
                    {{ r.signal.badge_text }}
                  </span>
                </span>
                <span v-else class="muted">--</span>
                <span v-if="r.signal?.intraday_tag" class="intraday-hint">{{ r.signal.intraday_tag }}</span>
              </div>
            </td>
            <td>
              <div class="stage-cell">
                <span class="stage-pill" :class="`stage-${r.stage}`">{{ stageLabel(r.stage) }}</span>
                <span class="dw-dots" :title="`日K${r.profile.trend_summary?.daily_bullish ? '多头' : '未共振'} · 周K${r.profile.trend_summary?.weekly_bullish ? '多头' : '未共振'}`">
                  <span class="dw-tag" :class="r.profile.trend_summary?.daily_bullish ? 'is-ok' : ''">日</span>
                  <span class="dw-tag" :class="r.profile.trend_summary?.weekly_bullish ? 'is-ok' : ''">周</span>
                </span>
                <span v-if="formatPullbackShort(r.pullbackDays, r.pullbackDepthPct)" class="pb-text">
                  {{ formatPullbackShort(r.pullbackDays, r.pullbackDepthPct) }}
                </span>
              </div>
            </td>
            <td class="num">
              <div class="levels-cell">
                <span v-if="r.supportMaPeriod && r.supportMaPrice" class="lvl-ma">
                  MA{{ r.supportMaPeriod }} {{ fmtPrice(r.profile.code, r.supportMaPrice, r.quote?.price) }}
                </span>
                <span v-else class="muted">--</span>
                <span v-if="r.nStopPrice" class="lvl-stop" :class="{ 'is-custom': Boolean(r.position?.stop_loss_price) }">
                  止 {{ fmtPrice(r.profile.code, r.nStopPrice, r.quote?.price) }}
                </span>
              </div>
            </td>
            <td class="num">
              <template v-if="r.profile.trade_count > 0">
                <span class="ref-cell">
                  <strong>{{ formatProfitFactor(r.profile.profit_factor) }}</strong>
                  <span class="ref-sep">·</span>
                  <span :class="r.profile.win_rate >= 55 ? 'up' : ''">{{ r.profile.win_rate.toFixed(0) }}%</span>
                  <span class="ref-sep">·</span>
                  <span class="muted">{{ r.profile.trade_count }}笔</span>
                </span>
              </template>
              <span v-else class="muted">暂无样本</span>
            </td>
            <td class="num">
              <template v-if="r.position && r.signal?.position_pnl_pct != null">
                <span :class="r.signal.position_pnl_pct >= 0 ? 'up' : 'down'">
                  {{ formatSignedPct(r.signal.position_pnl_pct, 1) }}
                </span>
              </template>
              <span v-else-if="r.position" class="muted">已持仓</span>
              <span v-else class="muted">--</span>
            </td>
          </tr>
        </tbody>
      </table>
    </section>

    <!-- 下半区：全宽单股透视面板（左：信号与规则拆解 + 历史逐笔 | 右：宽屏日 K / 分时大图表） -->
    <section v-if="selectedRow && detailOpen" class="sp-detail-drawer">
      <div class="drawer-header">
        <div class="drawer-stock-head tabular-nums">
          <MarketTag :code="selectedRow.profile.code" :category="cnCategory(selectedRow.profile.code)" />
          <span class="detail-name">{{ selectedRow.name }}</span>
          <span class="detail-code">{{ formatCode(selectedRow.profile.code) }}</span>
          <span
            v-if="selectedRow.quote"
            class="detail-price"
            :class="selectedRow.quote.change_pct >= 0 ? 'up' : 'down'"
          >
            {{ fmtPrice(selectedRow.profile.code, selectedRow.quote.price, selectedRow.quote.price) }}
            ({{ formatSignedPct(selectedRow.quote.change_pct, 2) }})
          </span>
          <span class="stage-pill" :class="`stage-${selectedRow.stage}`">{{ stageLabel(selectedRow.stage) }}</span>
          <template v-if="selectedRow.signal">
            <span class="sig-badge" :class="`sig-${signalTone(selectedRow.signal.kind)}`">
              {{ selectedRow.signal.badge_text }}
            </span>
            <span v-if="selectedRow.signal.volume_ratio != null" class="live-chip">
              量比 {{ selectedRow.signal.volume_ratio.toFixed(2) }}x
            </span>
            <span v-if="selectedRow.signal.vwap_diff_pct != null" class="live-chip">
              偏均价 {{ formatSignedPct(selectedRow.signal.vwap_diff_pct, 2) }}
            </span>
          </template>
        </div>

        <div class="detail-actions">
          <button
            type="button"
            class="mini-btn"
            @click="openPositionEditor(selectedRow.profile.code, selectedRow.profile.market, selectedRow.name)"
          >
            <Wallet :size="12" aria-hidden="true" />
            {{ selectedRow.position ? '编辑持仓 / N止损' : '设置持仓 / N止损' }}
          </button>
          <button type="button" class="mini-btn" @click="handleRefreshSingle">
            <RefreshCw :size="12" aria-hidden="true" />
            刷新该股
          </button>
          <button
            type="button"
            class="drawer-close"
            title="收起底部详情"
            aria-label="收起底部详情"
            @click="detailOpen = false"
          >
            &times;
          </button>
        </div>
      </div>

      <div class="drawer-body">
        <!-- 左列：实时信号依据 + 统一规则拆解 + 历史逐笔交易明细 -->
        <div class="drawer-left">
          <div v-if="selectedRow.signal" class="live-card tabular-nums">
            <div class="live-reason-row">
              <p class="live-reason">{{ selectedRow.signal.reason }}</p>
              <span
                v-if="selectedRow.signal.strength_context?.tag"
                class="live-strength-chip"
                :class="[
                  `sc-${selectedRow.signal.strength_context.tone || 'weak'}`,
                  { 'is-tentative': selectedRow.signal.strength_context.phase === 'early' },
                ]"
                :title="selectedRow.signal.strength_context.note"
              >
                {{ selectedRow.signal.strength_context.label }}
                <span v-if="selectedRow.signal.strength_context.metric_text">{{ selectedRow.signal.strength_context.metric_text }}</span>
              </span>
            </div>
            <div class="live-levels">
              <span v-if="selectedRow.nStopPrice != null">
                N字止损 <strong>{{ fmtPrice(selectedRow.profile.code, selectedRow.nStopPrice, selectedRow.quote?.price) }}</strong>
                <em v-if="selectedRow.position?.stop_loss_price" class="custom-tag">手动</em>
              </span>
              <span v-if="selectedRow.signal.target_price != null">
                参考目标 <strong>{{ fmtPrice(selectedRow.profile.code, selectedRow.signal.target_price, selectedRow.quote?.price) }}</strong>
              </span>
              <span v-if="selectedRow.position">
                持仓成本 <strong>{{ fmtPrice(selectedRow.profile.code, selectedRow.position.cost_price, selectedRow.quote?.price) }}</strong>
                <template v-if="selectedRow.signal.position_pnl_pct != null">
                  （<span :class="selectedRow.signal.position_pnl_pct >= 0 ? 'up' : 'down'">{{ formatSignedPct(selectedRow.signal.position_pnl_pct, 2) }}</span>）
                </template>
              </span>
            </div>
          </div>

          <!-- 规则拆解卡片（取代原 4 策略对比表） -->
          <div class="rule-card tabular-nums">
            <div class="rule-card-head">
              <span class="sub-title">趋势分时回调 · 规则拆解</span>
              <span v-if="selectedRow.profile.trend_summary?.b_wave_ready" class="bwave-badge">B浪已到位</span>
            </div>
            <p v-if="selectedRow.signal?.reason || selectedRow.profile.trend_summary?.stage_note" class="stage-note">
              {{ selectedRow.signal?.reason || selectedRow.profile.trend_summary?.stage_note }}
            </p>
            <div class="rule-grid">
              <div class="rule-item">
                <span class="r-lbl">日K趋势</span>
                <span class="r-val" :class="selectedRow.profile.trend_summary?.daily_bullish ? 'up' : 'muted'">
                  {{ selectedRow.profile.trend_summary?.daily_bullish ? '✓ 多头' : '✗ 未共振' }}
                </span>
              </div>
              <div class="rule-item">
                <span class="r-lbl">周K趋势</span>
                <span class="r-val" :class="selectedRow.profile.trend_summary?.weekly_bullish ? 'up' : 'muted'">
                  {{ selectedRow.profile.trend_summary?.weekly_bullish ? '✓ 多头' : '✗ 未共振' }}
                </span>
              </div>
              <div class="rule-item">
                <span class="r-lbl">回调进度</span>
                <span class="r-val">
                  {{ selectedRow.pullbackDays > 0 ? `${selectedRow.pullbackDays}天 (-${selectedRow.pullbackDepthPct.toFixed(1)}%)` : '未回调' }}
                </span>
              </div>
              <div class="rule-item">
                <span class="r-lbl">支撑均线</span>
                <span class="r-val">
                  {{ selectedRow.supportMaPeriod && selectedRow.supportMaPrice ? `MA${selectedRow.supportMaPeriod} ${fmtPrice(selectedRow.profile.code, selectedRow.supportMaPrice, selectedRow.quote?.price)}` : '--' }}
                </span>
              </div>
              <div class="rule-item">
                <span class="r-lbl">止损价</span>
                <span class="r-val">
                  {{ selectedRow.nStopPrice ? fmtPrice(selectedRow.profile.code, selectedRow.nStopPrice, selectedRow.quote?.price) : '--' }}
                </span>
              </div>
              <div class="rule-item">
                <span class="r-lbl">日线模拟</span>
                <span class="r-val">
                  {{ selectedRow.profile.trade_count > 0 ? `盈亏比${formatProfitFactor(selectedRow.profile.profit_factor)} · 胜${selectedRow.profile.win_rate.toFixed(0)}%` : '暂无样本' }}
                </span>
              </div>
            </div>
            <div v-if="activeStrategyEval?.active_open_trade" class="open-wave-line">
              日线持仓模拟 · {{ activeStrategyEval.active_open_trade.entry_date }} 买入 · {{ activeStrategyEval.active_open_trade.holding_days }}日
              <strong :class="(activeStrategyEval.active_open_trade.unrealized_pnl_pct ?? 0) >= 0 ? 'up' : 'down'">
                {{ formatSignedPct(activeStrategyEval.active_open_trade.unrealized_pnl_pct ?? 0, 1) }}
              </strong>
              <span v-if="activeStrategyEval.active_open_trade.stop_loss > 0">
                （防守 {{ fmtPrice(selectedRow.profile.code, activeStrategyEval.active_open_trade.stop_loss, selectedRow.quote?.price) }}）
              </span>
            </div>
          </div>

          <div class="sub-section trades-section">
            <div class="sub-title-row">
              <h2 class="sub-title">
                日线模拟逐笔（{{ selectedTradesDesc.length }} 笔，单击居中定位日 K · 双击看分时）
              </h2>
            </div>
            <div v-if="selectedTradesDesc.length === 0" class="no-trades">
              近 2.5 年在双多头与时间×幅度过滤下暂无已平仓交易记录。
            </div>
            <div v-else class="trades-scroll">
              <table class="mini-table tabular-nums">
                <thead>
                  <tr>
                    <th>区间</th>
                    <th>买入日 / 价</th>
                    <th>卖出日 / 价</th>
                    <th class="num">天</th>
                    <th class="num">净收益</th>
                    <th>退出依据</th>
                  </tr>
                </thead>
                <tbody>
                  <tr
                    v-for="(t, idx) in selectedTradesDesc"
                    :key="`${t.entry_date}-${idx}`"
                    class="trade-row"
                    :class="{ focused: focusedTradeDate === t.entry_date }"
                    title="单击在右侧日 K 定位该笔交易，双击查看买入日历史分时"
                    @click="focusTradeOnChart(t)"
                    @dblclick="openTradeEntryMinute(t)"
                  >
                    <td>
                      <span class="oos-tag" :class="t.is_oos ? 'oos' : 'is'">
                        {{ t.is_oos ? '样本外' : '样本内' }}
                      </span>
                    </td>
                    <td>{{ t.entry_date }} · {{ t.entry_price.toFixed(2) }}</td>
                    <td>{{ t.exit_date }} · {{ t.exit_price.toFixed(2) }}</td>
                    <td class="num">{{ t.holding_days }}d</td>
                    <td class="num" :class="t.return_pct >= 0 ? 'up' : 'down'">
                      {{ formatSignedPct(t.return_pct, 2) }}
                    </td>
                    <td :title="t.exit_note">{{ exitReasonLabel(t.exit_reason) }}</td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>
        </div>

        <!-- 右列：宽屏交互式日 K / 分时大图表 -->
        <DetailChartPane
          ref="chartPaneRef"
          v-model:period="activePeriod"
          v-model:sub-indicator="activeSubIndicator"
          v-model:main-overlay="activeMainOverlay"
          v-model:show-signals="showSignalMarkers"
          :code="selectedRow.profile.code"
          :market="selectedRow.profile.market"
          :name="selectedRow.name"
          :prev-close="selectedRow.quote ? selectedRow.quote.price - selectedRow.quote.change : undefined"
          :live-quote="selectedRow.quote ? { price: selectedRow.quote.price, open: selectedRow.quote.open, high: selectedRow.quote.high, low: selectedRow.quote.low, volume: selectedRow.quote.volume } : null"
          :strategy-trades="activeStrategyEval?.trades ?? []"
          :live-signal="selectedRow.signal"
          :position-cost="selectedRow.position?.cost_price ?? null"
          :daily-count="750"
          signal-button="full"
          signal-toggle-title="在日 K 主图叠加近 2.5 年历史 B/S 买卖点及 N字止损线（持仓成本线在各周期常驻）"
          show-daily-hint
          show-reset-latest
          :reset-latest-active="focusedTradeDate !== null"
          hide-in-range-cost
          framed
          @select-day="historicalSelection = $event"
          @reset-latest="resetChartToLatest"
        />
      </div>
    </section>

    <PositionDialog v-model:show="showPositionDialog" :target="positionTarget" />
    <StrategyGuideDialog v-model:show="showGuideDialog" focus-strategy="trend_pullback" />
    <HistoricalMinuteDialog
      v-if="selectedRow"
      :visible="historicalSelection !== null"
      :code="selectedRow.profile.code"
      :market="selectedRow.profile.market"
      :name="selectedRow.name"
      :selection="historicalSelection"
      @close="historicalSelection = null"
    />
  </div>
</template>

<style scoped>
.strategy-page {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  overflow: hidden;
}

.sp-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 8px 16px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
}
.sp-header-left {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}
.sp-back-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
}
.sp-back-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
.sp-title-group {
  display: flex;
  align-items: baseline;
  gap: 10px;
  min-width: 0;
}
.sp-title {
  margin: 0;
  font-size: 14px;
  font-weight: var(--font-weight-semibold);
  white-space: nowrap;
}
.sp-subtitle {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.sp-header-right {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-shrink: 0;
}
.sp-progress {
  font-size: var(--text-xs);
  color: var(--color-accent);
  font-family: var(--font-mono);
}
.sp-guide-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
}
.sp-guide-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
.sp-refresh-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 12px;
  border: none;
  border-radius: var(--radius-sm);
  background: var(--color-accent);
  color: #fff;
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
}
.sp-refresh-btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

/* ── 中证1000 温度计摘要条 ── */
.sp-summary-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 6px 16px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
  font-size: 12px;
  flex-shrink: 0;
  overflow-x: auto;
}
.summary-left,
.summary-regimes {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  white-space: nowrap;
}
.thermo-pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 2px 9px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11.5px;
}
.thermo-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-text-tertiary);
}
.thermo-pill.thermo-bull { background: var(--color-up-bg); color: var(--color-up); }
.thermo-pill.thermo-bull .thermo-dot { background: var(--color-up); }
.thermo-pill.thermo-bear { background: var(--color-down-bg); color: var(--color-down); }
.thermo-pill.thermo-bear .thermo-dot { background: var(--color-down); }
.metric-item {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
  color: var(--color-text-secondary);
}
.metric-item strong {
  color: var(--color-text-primary);
  font-family: var(--font-mono);
  font-weight: var(--font-weight-semibold);
}
.metric-item strong.up { color: var(--color-up); }
.metric-item strong.accent { color: var(--color-accent); }
.metric-item strong.warn { color: var(--color-warning); }
.metric-label {
  font-size: 11px;
  color: var(--color-text-tertiary);
}
.metric-div {
  width: 1px;
  height: 12px;
  background: var(--color-border-0);
}
.regime-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
.regime-name {
  font-size: 11.5px;
  color: var(--color-text-secondary);
}
.regime-pill {
  padding: 0 5px;
  border-radius: var(--radius-sm);
  font-size: 10.5px;
  font-weight: var(--font-weight-semibold);
}
.regime-bull { background: var(--color-up-bg); color: var(--color-up); }
.regime-bear { background: var(--color-down-bg); color: var(--color-down); }
.regime-neutral { background: var(--color-surface-2); color: var(--color-text-secondary); }

/* ── 分队筛选条 ── */
.sp-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 6px 16px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
  flex-wrap: wrap;
}
.sp-filters {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}
.group-filter-select {
  width: 118px;
}
.filter-chip,
.drawer-toggle-btn {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 24px;
  padding: 0 9px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-1);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 11.5px;
  font-family: var(--font-sans);
  cursor: pointer;
}
.filter-chip.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}
.drawer-toggle-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
}
.sp-toolbar-right {
  display: flex;
  align-items: center;
  gap: 8px;
}

/* ── 上半区：看板表格 ── */
.sp-table-pane {
  flex: 1;
  min-height: 120px;
  overflow: auto;
  padding: 0 16px;
}
.sp-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 40px 24px;
  text-align: center;
  color: var(--color-text-tertiary);
}
.empty-icon { opacity: 0.4; }
.empty-title {
  margin: 0;
  font-size: var(--text-md);
  color: var(--color-text-secondary);
}
.empty-desc {
  margin: 0;
  font-size: var(--text-xs);
  max-width: 420px;
}
.filter-reset {
  padding: 4px 12px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-1);
  background: transparent;
  color: var(--color-accent);
  cursor: pointer;
  font-size: var(--text-xs);
}

.sp-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
}
.sp-table thead th {
  position: sticky;
  top: 0;
  z-index: 1;
  padding: 0;
  text-align: left;
  font-weight: var(--font-weight-medium);
  font-size: 11px;
  color: var(--color-text-tertiary);
  background: var(--color-surface-0);
  border-bottom: 1px solid var(--color-border-0);
  white-space: nowrap;
}
.th-sort-group {
  display: flex;
  align-items: center;
  width: 100%;
}
.th-sort-group.is-split {
  padding: 0 8px 0 10px;
  box-sizing: border-box;
}
.th-sort-group.is-num.is-split {
  justify-content: flex-end;
}
.th-sort {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  width: 100%;
  margin: 0;
  padding: 7px 10px;
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  cursor: pointer;
  white-space: nowrap;
  user-select: none;
}
.th-sort-group.is-num:not(.is-split) .th-sort {
  justify-content: flex-end;
}
.th-sort-group.is-split .th-sort {
  width: auto;
  padding: 7px 2px;
}
.th-sort:hover { color: var(--color-text-primary); }
.th-sort.active { color: var(--color-accent); }
.th-arrow { display: inline-flex; width: 11px; height: 11px; flex-shrink: 0; }
.th-sep { margin: 0 1px; color: var(--color-text-tertiary); }
.sp-table thead th.num,
.sp-table td.num {
  text-align: right;
  font-family: var(--font-mono);
}
.sp-table tbody tr {
  cursor: pointer;
  border-bottom: 1px solid var(--color-border-0);
  transition: background var(--transition-fast);
}
.sp-table tbody tr:hover { background: var(--color-surface-1); }
.sp-table tbody tr.selected { background: var(--color-accent-dim); }
.sp-table tbody td {
  padding: 6px 10px;
  white-space: nowrap;
}

.stock-cell {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.stock-name {
  font-weight: var(--font-weight-medium);
  color: var(--color-text-primary);
}
.stock-code {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
.quote-pct {
  margin-left: 5px;
  font-size: 11px;
  opacity: 0.9;
}
.sig-cell {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.sig-badge-wrap {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
.sig-new-tag {
  padding: 0 3.5px;
  border-radius: 3px;
  font-size: 9.5px;
  font-weight: var(--font-weight-semibold);
  line-height: 14px;
  color: #fff;
  background: var(--color-accent);
}
.sig-new-tag.sig-buy { background: var(--color-up); }
.sig-new-tag.sig-watch { background: var(--color-warning); }
.sig-new-tag.sig-sell,
.sig-new-tag.sig-stop { background: var(--color-down); }
.sig-badge {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}
.sig-badge.sig-buy { background: var(--color-up-bg); color: var(--color-up); }
.sig-badge.sig-watch { background: var(--color-warning-bg); color: var(--color-warning); }
.sig-badge.sig-sell,
.sig-badge.sig-stop { background: var(--color-down-bg); color: var(--color-down); }
.sig-badge.sig-hold { background: var(--color-accent-dim); color: var(--color-accent); }
.intraday-hint {
  font-size: 11px;
  color: var(--color-text-secondary);
}

.stage-cell {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.stage-pill {
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  font-size: 10.5px;
  font-weight: var(--font-weight-semibold);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}
.stage-pill.stage-pullback_ready { background: var(--color-accent-dim); color: var(--color-accent); }
.stage-pill.stage-wait_b_wave { background: var(--color-warning-bg); color: var(--color-warning); }
.stage-pill.stage-wait_pullback { background: var(--color-up-bg); color: var(--color-up); }
.stage-pill.stage-trend_broken { background: var(--color-surface-2); color: var(--color-text-tertiary); }
.dw-dots {
  display: inline-flex;
  align-items: center;
  gap: 2px;
}
.dw-tag {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 15px;
  height: 15px;
  border-radius: 3px;
  font-size: 9.5px;
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
}
.dw-tag.is-ok {
  background: var(--color-up-bg);
  color: var(--color-up);
  font-weight: var(--font-weight-semibold);
}
.pb-text {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
}
.levels-cell {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
}
.lvl-ma { color: var(--color-text-secondary); }
.lvl-stop { color: var(--color-text-primary); font-weight: var(--font-weight-medium); }
.lvl-stop.is-custom { color: var(--color-warning); }
.ref-cell {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
.ref-sep { color: var(--color-text-tertiary); }

/* ── 下半区：单股透视面板 ── */
.sp-detail-drawer {
  flex: 0 0 auto;
  height: clamp(320px, 51vh, 490px);
  display: flex;
  flex-direction: column;
  border-top: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  padding: 10px 16px 12px;
  overflow: hidden;
}
.drawer-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding-bottom: 8px;
  margin-bottom: 8px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
}
.drawer-stock-head {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
}
.detail-name { font-size: 15px; font-weight: var(--font-weight-semibold); }
.detail-code { font-size: 12px; font-family: var(--font-mono); color: var(--color-text-tertiary); }
.detail-price { font-size: 12.5px; font-family: var(--font-mono); font-weight: var(--font-weight-semibold); }
.live-chip {
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
}
.detail-actions {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}
.mini-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 8px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
}
.mini-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
.drawer-close {
  background: none;
  border: none;
  color: var(--color-text-tertiary);
  font-size: 19px;
  cursor: pointer;
  padding: 0 4px;
  line-height: 1;
}
.drawer-close:hover { color: var(--color-text-primary); }

.drawer-body {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 16px;
  overflow: hidden;
}
.drawer-left {
  flex: 0 0 clamp(400px, 34vw, 480px);
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
  overflow-y: auto;
  padding-right: 2px;
}
.live-card,
.rule-card {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  flex-shrink: 0;
}
.live-reason-row {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
}
.live-reason {
  margin: 0;
  font-size: 12px;
  line-height: 1.45;
  color: var(--color-text-primary);
}
.live-strength-chip {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 1px 6px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 10.5px;
  font-weight: var(--font-weight-medium);
  white-space: nowrap;
}
.live-strength-chip.sc-up { background: var(--color-up-bg); color: var(--color-up); }
.live-strength-chip.sc-down { background: var(--color-down-bg); color: var(--color-down); }
.live-strength-chip.is-tentative { border: 1px dashed currentColor; opacity: 0.82; }
.live-levels {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  font-size: 11.5px;
  color: var(--color-text-secondary);
  font-family: var(--font-mono);
}
.live-levels strong { color: var(--color-text-primary); }
.custom-tag {
  margin-left: 3px;
  padding: 0 3px;
  border-radius: 2px;
  font-style: normal;
  font-size: 9.5px;
  background: var(--color-warning-bg);
  color: var(--color-warning);
}

.rule-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.bwave-badge {
  padding: 0 5px;
  border-radius: 3px;
  font-size: 10px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}
.stage-note {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.4;
  color: var(--color-text-secondary);
}
.rule-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 6px;
}
.rule-item {
  display: flex;
  flex-direction: column;
  gap: 1px;
  padding: 4px 6px;
  border-radius: 4px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
}
.r-lbl { font-size: 10px; color: var(--color-text-tertiary); }
.r-val { font-size: 11.5px; font-weight: var(--font-weight-semibold); font-family: var(--font-mono); color: var(--color-text-primary); }
.open-wave-line {
  font-size: 11px;
  color: var(--color-text-secondary);
  padding-top: 4px;
  border-top: 1px dashed var(--color-border-0);
}

.sub-section {
  display: flex;
  flex-direction: column;
  gap: 4px;
  flex-shrink: 0;
}
.trades-section {
  flex: 1;
  min-height: 110px;
  overflow: hidden;
}
.sub-title-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.sub-title {
  margin: 0;
  font-size: 11.5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-secondary);
}
.trades-scroll {
  flex: 1;
  min-height: 0;
  overflow: auto;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-sm);
  background: var(--color-surface-0);
}
.mini-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 11px;
  background: var(--color-surface-0);
}
.mini-table th {
  position: sticky;
  top: 0;
  z-index: 1;
  padding: 4px 6px;
  text-align: left;
  font-weight: var(--font-weight-medium);
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
  white-space: nowrap;
}
.mini-table th.num,
.mini-table td.num {
  text-align: right;
  font-family: var(--font-mono);
}
.mini-table td {
  padding: 4px 6px;
  border-bottom: 1px solid var(--color-border-0);
  white-space: nowrap;
}
.mini-table tbody tr.trade-row { cursor: pointer; transition: background var(--transition-fast); }
.mini-table tbody tr.trade-row:hover td { background: var(--color-surface-1); }
.mini-table tbody tr.trade-row.focused td { background: var(--color-accent-dim); }
.oos-tag {
  padding: 0 4px;
  border-radius: 3px;
  font-size: 10px;
}
.oos-tag.oos { background: var(--color-accent-dim); color: var(--color-accent); font-weight: var(--font-weight-semibold); }
.oos-tag.is { background: var(--color-surface-2); color: var(--color-text-tertiary); }
.no-trades {
  padding: 14px;
  text-align: center;
  font-size: 11.5px;
  color: var(--color-text-tertiary);
  border: 1px dashed var(--color-border-0);
  border-radius: var(--radius-sm);
  background: var(--color-surface-0);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.warn { color: var(--color-warning); }
.muted { color: var(--color-text-tertiary); }
</style>
