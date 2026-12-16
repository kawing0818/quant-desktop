<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue';
import { NSelect, useMessage } from 'naive-ui';
import { ArrowLeft, BookOpen, ChevronDown, ChevronUp, RefreshCw, ShieldAlert, TrendingUp, Wallet } from '@lucide/vue';
import type { DailyBarSelection, MainOverlayType, PeriodType, StrategyId, StrategyTradeRecord, SubIndicatorType } from '@/types';
import { useStrategyStore } from '@/stores/strategy';
import { useQuoteStore } from '@/stores/quote';
import { useWatchlistStore } from '@/stores/watchlist';
import { useSettingsStore } from '@/stores/settings';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import type { OpenStrategyTarget } from '@/utils/keys';
import { cnCategory, formatCode, formatPrice, getQuotePrecision } from '@/utils/format';
import {
  compareStrategyTableRows,
  confidenceLabel,
  defaultStrategyTableSortDir,
  exitReasonLabel,
  formatSignedPct,
  isActionableSignal,
  regimeLabel,
  signalTone,
  type StrategyTableSortDir,
  type StrategyTableSortInput,
  type StrategyTableSortKey,
} from '@/utils/strategyFormat';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import PositionDialog, { type PositionDialogTarget } from '@/components/watchlist/PositionDialog.vue';
import StrategyGuideDialog from './StrategyGuideDialog.vue';
import ChartSwitcher from '@/components/detail/ChartSwitcher.vue';
import MainOverlaySwitcher from '@/components/detail/MainOverlaySwitcher.vue';
import SubIndicatorSwitcher from '@/components/detail/SubIndicatorSwitcher.vue';
import MinuteMaToggle from '@/components/detail/MinuteMaToggle.vue';
import CompareAvg5Toggle from '@/components/detail/CompareAvg5Toggle.vue';
import MinuteChart, { type MinuteRefState } from '@/components/detail/MinuteChart.vue';
import MinuteRefChips from '@/components/detail/MinuteRefChips.vue';
import KLineChart from '@/components/detail/KLineChart.vue';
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

type FilterMode = 'all' | 'actionable' | 'buy' | 'high' | 'position';

interface SortHeader {
  align: 'left' | 'right';
  parts: { key: StrategyTableSortKey; label: string }[];
}

/** 表头即排序入口。最新价和涨跌共用一列，但各自都能点。 */
const TABLE_HEADERS: SortHeader[] = [
  { align: 'left', parts: [{ key: 'name', label: '标的' }] },
  {
    align: 'right',
    parts: [
      { key: 'price', label: '最新价' },
      { key: 'change_pct', label: '涨跌' },
    ],
  },
  { align: 'left', parts: [{ key: 'signal', label: '实时信号' }] },
  { align: 'left', parts: [{ key: 'strategy', label: '适配策略' }] },
  { align: 'left', parts: [{ key: 'confidence', label: '置信度' }] },
  { align: 'right', parts: [{ key: 'win_rate', label: '1年胜率' }] },
  { align: 'right', parts: [{ key: 'oos_win_rate', label: '样本外胜率' }] },
  { align: 'right', parts: [{ key: 'profit_factor', label: '盈亏比' }] },
  { align: 'right', parts: [{ key: 'expectancy', label: '期望收益' }] },
  { align: 'right', parts: [{ key: 'max_drawdown', label: '最大回撤' }] },
  { align: 'right', parts: [{ key: 'trade_count', label: '交易数' }] },
  { align: 'right', parts: [{ key: 'position_pnl', label: '持仓盈亏' }] },
];

const filterMode = ref<FilterMode>('all');
const groupFilterId = ref<number>(0);
const sortKey = ref<StrategyTableSortKey>('signal');
const sortDir = ref<StrategyTableSortDir>('desc');
const selectedKey = ref<string>('');
const selectedStrategyId = ref<StrategyId | null>(null);
const detailOpen = ref(true);
const showPositionDialog = ref(false);
const showGuideDialog = ref(false);
const positionTarget = ref<PositionDialogTarget | null>(null);

// 下半区右侧宽屏图表状态：默认展示日 K + 买卖点标注，一键切分时 / 周月 / 分钟 K
const activePeriod = ref<PeriodType>('daily');
const activeMainOverlay = ref<MainOverlayType>('MA');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const showSignalMarkers = ref(true);
const historicalSelection = ref<DailyBarSelection | null>(null);
const focusedTradeDate = ref<string | null>(null);
const klineChartRef = ref<InstanceType<typeof KLineChart> | null>(null);
const minuteChartRef = ref<InstanceType<typeof MinuteChart> | null>(null);
const minuteRefState = ref<MinuteRefState>({ nearbyMaItems: [], costDisplay: null });

useMinuteKUnavailable(activePeriod);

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
    // 非定向跳转且存在买卖点信号时，默认切到「买卖信号」视图直达机会
    filterMode.value = 'actionable';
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

const BENCHMARK_LABELS: Record<string, string> = {
  sh000001: '上证',
  sz399006: '创业板',
  sh000688: '科创50',
  bj899050: '北证50',
};

const benchmarkList = computed(() => {
  const map = strategyStore.overview?.benchmark_regimes ?? {};
  return Object.entries(BENCHMARK_LABELS).map(([code, name]) => ({
    code,
    name,
    regime: map[code] ?? 'neutral',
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
    return {
      key,
      profile,
      signal,
      position,
      quote,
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
  let high = 0;
  let medium = 0;
  let buy = 0;
  let watchBuy = 0;
  let sell = 0;
  let stopLoss = 0;
  let actionable = 0;
  let positions = 0;

  for (const r of rows.value) {
    if (r.profile.confidence === 'high') high += 1;
    else if (r.profile.confidence === 'medium') medium += 1;
    if (r.position) positions += 1;
    const kind = r.signal?.kind;
    if (kind === 'buy') buy += 1;
    else if (kind === 'watch_buy') watchBuy += 1;
    else if (kind === 'sell') sell += 1;
    else if (kind === 'stop_loss') stopLoss += 1;
    if (kind && isActionableSignal(kind)) actionable += 1;
  }

  return {
    analyzed: strategyStore.overview?.eligible_count ?? rows.value.length,
    skippedNonA: strategyStore.overview?.skipped_non_a_count ?? 0,
    high,
    medium,
    buy,
    watchBuy,
    sell,
    stopLoss,
    actionable,
    positions,
  };
});

const filteredRows = computed(() => {
  let list = rows.value;
  switch (filterMode.value) {
    case 'actionable':
      list = list.filter((r) => r.signal && isActionableSignal(r.signal.kind));
      break;
    case 'buy':
      list = list.filter((r) => r.signal?.kind === 'buy' || r.signal?.kind === 'watch_buy');
      break;
    case 'high':
      list = list.filter((r) => r.profile.confidence === 'high');
      break;
    case 'position':
      list = list.filter((r) => Boolean(r.position));
      break;
  }

  const sorted = [...list];
  const key = sortKey.value;
  const dir = sortDir.value;
  const recent = recentAlertKeys.value;
  sorted.sort((a, b) => compareStrategyTableRows(toSortInput(a, recent), toSortInput(b, recent), key, dir));
  return sorted;
});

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
    recentAlert: recent.has(row.key),
    strategyName: row.profile.best_strategy_name,
    confidence: row.profile.confidence,
    winRate: row.profile.win_rate,
    tradeCount: row.profile.trade_count,
    oosWinRate: row.profile.oos_win_rate,
    oosTradeCount: row.profile.oos_trade_count,
    profitFactor: row.profile.profit_factor,
    expectancyPct: row.profile.expectancy_pct,
    maxDrawdownPct: row.profile.max_drawdown_pct,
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

/** 当前在下方查看的策略（默认首选策略，点击「3 套策略对比」任意行可切换查看非首选策略的历史模拟与日 K 标注）。 */
const activeStrategyEval = computed(() => {
  const profile = selectedRow.value?.profile;
  if (!profile) return null;
  const targetId = selectedStrategyId.value ?? profile.best_strategy;
  return (
    profile.all_strategies.find((s) => s.strategy === targetId)
    ?? profile.all_strategies.find((s) => s.strategy === profile.best_strategy)
    ?? profile.all_strategies[0]
    ?? null
  );
});

const isViewingBestStrategy = computed(() => {
  const profile = selectedRow.value?.profile;
  if (!profile || !activeStrategyEval.value) return true;
  return activeStrategyEval.value.strategy === profile.best_strategy;
});

const selectedTradesDesc = computed(() => {
  const trades = activeStrategyEval.value?.trades ?? [];
  return [...trades].reverse();
});

watch(selectedKey, () => {
  selectedStrategyId.value = null;
  historicalSelection.value = null;
  focusedTradeDate.value = null;
});

function selectStrategyToInspect(id: StrategyId) {
  selectedStrategyId.value = id;
  focusedTradeDate.value = null;
}

function selectStockRow(key: string) {
  selectedKey.value = key;
  detailOpen.value = true;
}

async function focusTradeOnChart(t: StrategyTradeRecord) {
  focusedTradeDate.value = t.entry_date;
  showSignalMarkers.value = true;
  if (activePeriod.value !== 'daily') {
    activePeriod.value = 'daily';
    await nextTick();
    setTimeout(() => {
      klineChartRef.value?.scrollToDate(t.entry_date, t.exit_date);
    }, 280);
  } else {
    klineChartRef.value?.scrollToDate(t.entry_date, t.exit_date);
  }
}

async function openTradeEntryMinute(t: StrategyTradeRecord) {
  focusedTradeDate.value = t.entry_date;
  if (activePeriod.value !== 'daily') {
    activePeriod.value = 'daily';
    await nextTick();
    setTimeout(() => {
      klineChartRef.value?.selectDailyBar(t.entry_date);
    }, 280);
  } else {
    klineChartRef.value?.selectDailyBar(t.entry_date);
  }
}

function resetChartToLatest() {
  focusedTradeDate.value = null;
  klineChartRef.value?.scrollToLatest();
}

async function handleRefreshAll() {
  try {
    await strategyStore.refreshAnalysis();
    message.success('已触发 1 年前复权日 K 同步与 Walk-Forward 重算');
  } catch (e) {
    message.error(`刷新失败: ${String(e).slice(0, 80)}`);
  }
}

async function handleRefreshSingle() {
  const row = selectedRow.value;
  if (!row) return;
  try {
    await strategyStore.refreshAnalysis(row.profile.code, row.profile.market);
    message.success(`已刷新 ${row.name} 策略回测`);
  } catch (e) {
    message.error(`刷新失败: ${String(e).slice(0, 80)}`);
  }
}

function openPositionEditor(code: string, market: string, name: string) {
  positionTarget.value = { code, market, name };
  showPositionDialog.value = true;
}

function formatRatio(v: number): string {
  if (!Number.isFinite(v)) return '--';
  if (v >= 99) return '99+';
  return v.toFixed(2);
}

function regimeClass(r: string): string {
  if (r === 'bullish') return 'regime-bull';
  if (r === 'bearish') return 'regime-bear';
  return 'regime-neutral';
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
          <h1 class="sp-title">A 股波段策略工作台</h1>
          <span class="sp-subtitle">近 1 年前复权日 K · 无未来函数 · Walk-Forward 样本外验证 · 盘中量比/分时融合</span>
        </div>
      </div>

      <div class="sp-header-right">
        <span v-if="strategyStore.analyzing" class="sp-progress tabular-nums">
          正在分析 {{ strategyStore.progressDone }} / {{ strategyStore.progressTotal || '?' }}
        </span>
        <button
          type="button"
          class="sp-guide-btn"
          title="查看 3 套策略入场/止损/止盈规则、样本外置信度与盘中风控逻辑"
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
          <RefreshCw :size="13" :class="{ spin: strategyStore.analyzing }" aria-hidden="true" />
          {{ strategyStore.analyzing ? '分析中…' : '重新分析 1 年数据' }}
        </button>
      </div>
    </header>

    <!-- 紧凑单行统计 + 大盘基准状态条（释放纵向高度给排行表与宽屏图表） -->
    <section class="sp-summary-bar tabular-nums">
      <div class="summary-metrics">
        <span class="metric-item" :title="`已自动排除 ${stats.skippedNonA} 只 ETF/LOF/指数`">
          <span class="metric-label">已分析</span>
          <strong>{{ stats.analyzed }}</strong>
          <span class="metric-sub">A股 (排除 {{ stats.skippedNonA }} 非A股)</span>
        </span>
        <span class="metric-div" aria-hidden="true" />
        <span class="metric-item" title="高置信门槛：1年胜率≥60% · 盈亏比≥1.2 · 样本外胜率≥50%">
          <span class="metric-label">模型</span>
          <strong>{{ stats.high }}</strong> 高置信 / <strong>{{ stats.medium }}</strong> 中置信
        </span>
        <span class="metric-div" aria-hidden="true" />
        <span class="metric-item">
          <span class="metric-label">买点</span>
          <strong class="up">{{ stats.buy }}</strong> 推荐 · <strong class="warn">{{ stats.watchBuy }}</strong> 临近
        </span>
        <span class="metric-div" aria-hidden="true" />
        <span class="metric-item">
          <span class="metric-label">卖/持仓</span>
          <strong class="down">{{ stats.sell + stats.stopLoss }}</strong> 卖/止损 · <strong>{{ stats.positions }}</strong> 持仓
        </span>
      </div>

      <div class="summary-regimes">
        <span class="metric-label">大盘</span>
        <span v-for="b in benchmarkList" :key="b.code" class="regime-chip">
          <span class="regime-name">{{ b.name }}</span>
          <span class="regime-pill" :class="regimeClass(b.regime)">{{ regimeLabel(b.regime) }}</span>
        </span>
      </div>
    </section>

    <!-- 筛选条；排序在表头上 -->
    <div class="sp-toolbar">
      <div class="sp-filters" role="tablist" aria-label="策略标的筛选">
        <NSelect
          v-if="watchlistStore.groups.length > 1"
          v-model:value="groupFilterId"
          size="tiny"
          class="group-filter-select"
          :options="groupFilterOptions"
          aria-label="按自选分组筛选"
        />
        <button
          type="button"
          class="filter-chip"
          :class="{ active: filterMode === 'all' }"
          @click="filterMode = 'all'"
        >
          全部 ({{ rows.length }})
        </button>
        <button
          type="button"
          class="filter-chip"
          :class="{ active: filterMode === 'actionable' }"
          @click="filterMode = 'actionable'"
        >
          买卖信号 ({{ stats.actionable }})
        </button>
        <button
          type="button"
          class="filter-chip"
          :class="{ active: filterMode === 'buy' }"
          @click="filterMode = 'buy'"
        >
          买点关注 ({{ stats.buy + stats.watchBuy }})
        </button>
        <button
          type="button"
          class="filter-chip"
          :class="{ active: filterMode === 'high' }"
          @click="filterMode = 'high'"
        >
          高置信模型 ({{ stats.high }})
        </button>
        <button
          type="button"
          class="filter-chip"
          :class="{ active: filterMode === 'position' }"
          @click="filterMode = 'position'"
        >
          已录持仓 ({{ stats.positions }})
        </button>
      </div>

      <button
        v-if="selectedRow"
        type="button"
        class="drawer-toggle-btn"
        :title="detailOpen ? '收起下方详情，全屏查看排行表' : '展开下方单股图表与回测明细'"
        @click="detailOpen = !detailOpen"
      >
        <ChevronDown v-if="detailOpen" :size="13" aria-hidden="true" />
        <ChevronUp v-else :size="13" aria-hidden="true" />
        {{ detailOpen ? '收起详情' : '展开详情' }}
      </button>
    </div>

    <!-- 上半区：100% 全宽自选策略排行表（所有列完整展示，绝不裁切） -->
    <section class="sp-table-pane">
      <div v-if="rows.length === 0" class="sp-empty">
        <TrendingUp :size="28" class="empty-icon" aria-hidden="true" />
        <p class="empty-title">
          {{ strategyStore.analyzing ? '正在同步近 1 年前复权日 K 并运行 Walk-Forward 回测…' : '暂无符合条件的 A 股自选分析结果' }}
        </p>
        <p class="empty-desc">
          仅对 A 股个股（主板 / 创业板 / 科创板 / 北交所）进行短线波段策略分析，ETF、LOF 与指数已自动排除。
        </p>
      </div>

      <div v-else-if="filteredRows.length === 0" class="sp-empty">
        <p class="empty-title">当前筛选条件下暂无标的</p>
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
              <span
                v-if="r.quote"
                :class="r.quote.change_pct >= 0 ? 'up' : 'down'"
              >
                {{ formatPrice(r.quote.price, '--', getQuotePrecision(r.profile.code, r.quote.price)) }}
                <span class="quote-pct">{{ formatSignedPct(r.quote.change_pct, 2) }}</span>
              </span>
              <span v-else class="muted">--</span>
            </td>
            <td>
              <span v-if="r.signal" class="sig-badge-wrap">
                <span
                  v-if="recentAlertKeys.has(r.key)"
                  class="sig-new-tag"
                  :class="`sig-${signalTone(r.signal.kind)}`"
                >新</span>
                <span
                  class="sig-badge"
                  :class="`sig-${signalTone(r.signal.kind)}`"
                >
                  {{ r.signal.badge_text }}
                </span>
              </span>
              <span v-else class="muted">--</span>
            </td>
            <td class="strategy-col">{{ r.profile.best_strategy_name }}</td>
            <td>
              <span class="conf-pill" :class="`conf-${r.profile.confidence}`">
                {{ confidenceLabel(r.profile.confidence) }}
              </span>
            </td>
            <td class="num" :class="r.profile.win_rate >= 60 ? 'up' : ''">
              {{ r.profile.trade_count > 0 ? `${r.profile.win_rate.toFixed(1)}%` : '--' }}
            </td>
            <td class="num" :class="r.profile.oos_trade_count > 0 && r.profile.oos_win_rate >= 50 ? 'up' : 'muted'">
              {{ r.profile.oos_trade_count > 0 ? `${r.profile.oos_win_rate.toFixed(1)}%` : '--' }}
            </td>
            <td class="num">
              {{ r.profile.trade_count > 0 ? formatRatio(r.profile.profit_factor) : '--' }}
            </td>
            <td class="num" :class="r.profile.expectancy_pct > 0 ? 'up' : r.profile.expectancy_pct < 0 ? 'down' : ''">
              {{ r.profile.trade_count > 0 ? formatSignedPct(r.profile.expectancy_pct, 2) : '--' }}
            </td>
            <td class="num down">
              {{ r.profile.max_drawdown_pct > 0 ? `-${r.profile.max_drawdown_pct.toFixed(1)}%` : '0.0%' }}
            </td>
            <td class="num">{{ r.profile.trade_count }}</td>
            <td class="num">
              <template v-if="r.position && r.signal?.position_pnl_pct != null">
                <span :class="r.signal.position_pnl_pct >= 0 ? 'up' : 'down'">
                  {{ formatSignedPct(r.signal.position_pnl_pct, 1) }}
                </span>
              </template>
              <span v-else class="muted">--</span>
            </td>
          </tr>
        </tbody>
      </table>
    </section>

    <!-- 下半区：全宽单股透视面板（左：信号与策略/逐笔明细 | 右：宽屏日 K / 分时大图表） -->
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
            {{ formatPrice(selectedRow.quote.price, '--', getQuotePrecision(selectedRow.profile.code, selectedRow.quote.price)) }}
            ({{ formatSignedPct(selectedRow.quote.change_pct, 2) }})
          </span>
          <template v-if="selectedRow.signal">
            <span class="sig-badge" :class="`sig-${signalTone(selectedRow.signal.kind)}`">
              {{ selectedRow.signal.badge_text }}
            </span>
            <span class="head-meta">
              {{ selectedRow.signal.strategy_name }} · {{ confidenceLabel(selectedRow.signal.confidence) }}
              · 大盘{{ regimeLabel(selectedRow.signal.market_regime) }}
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
            {{ selectedRow.position ? '编辑持仓' : '设置持仓' }}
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
        <!-- 左列：实时信号依据 + 3 策略对比 + 历史逐笔交易明细 -->
        <div class="drawer-left">
          <div v-if="selectedRow.signal" class="live-card tabular-nums">
            <p class="live-reason">{{ selectedRow.signal.reason }}</p>
            <div class="live-levels">
              <span v-if="selectedRow.signal.stop_loss_price != null">
                参考止损 <strong>{{ selectedRow.signal.stop_loss_price.toFixed(2) }}</strong>
              </span>
              <span v-if="selectedRow.signal.target_price != null">
                参考目标 <strong>{{ selectedRow.signal.target_price.toFixed(2) }}</strong>
              </span>
              <span v-if="selectedRow.position">
                持仓成本 <strong>{{ selectedRow.position.cost_price.toFixed(2) }}</strong>
                <template v-if="selectedRow.signal.position_pnl_pct != null">
                  （<span :class="selectedRow.signal.position_pnl_pct >= 0 ? 'up' : 'down'">{{ formatSignedPct(selectedRow.signal.position_pnl_pct, 2) }}</span>）
                </template>
              </span>
            </div>
            <div v-if="selectedRow.profile.confidence === 'low'" class="low-conf-note">
              <ShieldAlert :size="12" aria-hidden="true" />
              <span>样本外验证未达置信度门槛，不主动推送买点，仅保留持仓止损提醒。</span>
            </div>
          </div>

          <div
            v-if="selectedRow.profile.trend_summary || activeStrategyEval?.active_open_trade"
            class="trend-banner tabular-nums"
          >
            <template v-if="selectedRow.profile.trend_summary">
              <span
                class="trend-pill"
                :class="selectedRow.profile.trend_summary.weekly_bullish ? 'is-bull' : ''"
              >
                {{ selectedRow.profile.trend_summary.weekly_bullish ? '周线多头' : '周线未共振' }}
              </span>
              <span v-if="selectedRow.profile.trend_summary.in_uptrend && selectedRow.profile.trend_summary.trend_start_date">
                趋势段 {{ selectedRow.profile.trend_summary.trend_start_date }} 起（{{ selectedRow.profile.trend_summary.trend_days }}日
                <strong :class="selectedRow.profile.trend_summary.trend_return_pct >= 0 ? 'up' : 'down'">
                  {{ formatSignedPct(selectedRow.profile.trend_summary.trend_return_pct, 1) }}
                </strong>）
              </span>
              <span v-else>非连续多头段</span>
              <span v-if="selectedRow.profile.trend_summary.validated_ma" class="trend-ma">
                验证均线 <strong>{{ selectedRow.profile.trend_summary.validated_ma }}</strong>（45日线上{{ selectedRow.profile.trend_summary.ma_above_pct }}% · 回踩{{ selectedRow.profile.trend_summary.ma_bounce_count }}次）
              </span>
              <span v-if="selectedRow.profile.trend_summary.trend_regime_trade_count > 0">
                趋势段模拟 {{ selectedRow.profile.trend_summary.trend_regime_trade_count }} 笔
                <strong :class="selectedRow.profile.trend_summary.trend_regime_return_pct >= 0 ? 'up' : 'down'">
                  {{ formatSignedPct(selectedRow.profile.trend_summary.trend_regime_return_pct, 1) }}
                </strong>
              </span>
            </template>
            <span v-if="activeStrategyEval?.active_open_trade" class="open-wave-tag">
              在途模拟（{{ activeStrategyEval.active_open_trade.entry_date }} 买入 · {{ activeStrategyEval.active_open_trade.holding_days }}日
              <strong
                :class="(activeStrategyEval.active_open_trade.unrealized_pnl_pct ?? 0) >= 0 ? 'up' : 'down'"
              >
                {{ formatSignedPct(activeStrategyEval.active_open_trade.unrealized_pnl_pct ?? 0, 1) }}
              </strong>）
            </span>
          </div>

          <div class="sub-section">
            <h2 class="sub-title">
              {{ selectedRow.profile.all_strategies.length }} 套策略对比（点击切换查看模拟 · 近 {{ selectedRow.profile.bar_count }} 根日 K）
            </h2>
            <table class="mini-table tabular-nums">
              <thead>
                <tr>
                  <th>策略</th>
                  <th class="num">笔数</th>
                  <th class="num">1年胜率</th>
                  <th class="num">样本外</th>
                  <th class="num">盈亏比</th>
                  <th class="num">期望</th>
                  <th class="num">累计</th>
                  <th class="num">回撤</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="cand in selectedRow.profile.all_strategies"
                  :key="cand.strategy"
                  class="strategy-row"
                  :class="{ viewing: cand.strategy === activeStrategyEval?.strategy }"
                  title="点击切换查看该策略的逐笔模拟交易及日 K 买卖点"
                  @click="selectStrategyToInspect(cand.strategy)"
                >
                  <td>
                    {{ cand.strategy_name }}
                    <span v-if="cand.strategy === selectedRow.profile.best_strategy" class="best-tag">首选</span>
                    <span
                      v-else-if="cand.strategy === activeStrategyEval?.strategy"
                      class="viewing-tag"
                    >
                      查看中
                    </span>
                  </td>
                  <td class="num">{{ cand.trade_count }}</td>
                  <td class="num">{{ cand.trade_count > 0 ? `${cand.win_rate.toFixed(1)}%` : '--' }}</td>
                  <td class="num">
                    {{ cand.oos_trade_count > 0 ? `${cand.oos_win_rate.toFixed(0)}% (${cand.oos_trade_count})` : '--' }}
                  </td>
                  <td class="num">{{ cand.trade_count > 0 ? formatRatio(cand.profit_factor) : '--' }}</td>
                  <td class="num" :class="cand.expectancy_pct > 0 ? 'up' : cand.expectancy_pct < 0 ? 'down' : ''">
                    {{ cand.trade_count > 0 ? formatSignedPct(cand.expectancy_pct, 1) : '--' }}
                  </td>
                  <td class="num" :class="cand.total_return_pct > 0 ? 'up' : cand.total_return_pct < 0 ? 'down' : ''">
                    {{ cand.trade_count > 0 ? formatSignedPct(cand.total_return_pct, 1) : '--' }}
                  </td>
                  <td class="num down">
                    {{ cand.max_drawdown_pct > 0 ? `-${cand.max_drawdown_pct.toFixed(1)}%` : '0%' }}
                  </td>
                </tr>
              </tbody>
            </table>
          </div>

          <div class="sub-section trades-section">
            <div class="sub-title-row">
              <h2 class="sub-title">
                {{ activeStrategyEval?.strategy_name ?? '策略' }} · 历史模拟逐笔（{{ selectedTradesDesc.length }} 笔，单击居中定位日 K · 双击看分时）
              </h2>
              <button
                v-if="!isViewingBestStrategy"
                type="button"
                class="back-best-link"
                @click="selectedStrategyId = null"
              >
                切回首选
              </button>
            </div>
            <div v-if="selectedTradesDesc.length === 0" class="no-trades">
              近 1 年在严格风控过滤下暂无已平仓交易记录。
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
                    <td>{{ exitReasonLabel(t.exit_reason) }}</td>
                  </tr>
                </tbody>
              </table>
            </div>
          </div>
        </div>

        <!-- 右列：宽屏交互式日 K / 分时大图表 -->
        <div class="drawer-right">
          <div class="chart-toolbar">
            <div class="chart-toolbar-group">
              <ChartSwitcher v-model="activePeriod" />
              <template v-if="activePeriod === 'minute'">
                <MinuteMaToggle />
                <CompareAvg5Toggle />
              </template>
              <MainOverlaySwitcher v-else v-model="activeMainOverlay" />
            </div>
            <MinuteRefChips
              v-if="activePeriod === 'minute'"
              compact
              hide-in-range-cost
              :nearby-ma-items="minuteRefState.nearbyMaItems"
              :cost-display="minuteRefState.costDisplay"
              @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
              @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
            />
            <div v-else class="chart-toolbar-group">
              <button
                type="button"
                class="signal-overlay-toggle"
                :class="{ active: focusedTradeDate !== null }"
                title="平滑复位 K 线视图到最新交易日"
                @click="resetChartToLatest"
              >
                回到最新
              </button>
              <button
                v-if="activePeriod === 'daily'"
                type="button"
                class="signal-overlay-toggle"
                :class="{ active: showSignalMarkers }"
                :aria-pressed="showSignalMarkers"
                title="在日 K 主图叠加近 1 年历史 B/S 买卖点及参考止损/目标线（持仓成本线在各周期常驻）"
                @click="showSignalMarkers = !showSignalMarkers"
              >
                买卖点标注
              </button>
              <span v-if="activePeriod === 'daily'" class="kline-hint">双击K线看分时</span>
              <SubIndicatorSwitcher v-model="activeSubIndicator" />
            </div>
          </div>

          <div class="drawer-chart-wrap">
            <MinuteChart
              v-if="activePeriod === 'minute'"
              ref="minuteChartRef"
              :code="selectedRow.profile.code"
              :market="selectedRow.profile.market"
              :name="selectedRow.name"
              :prev-close="selectedRow.quote ? selectedRow.quote.price - selectedRow.quote.change : undefined"
              :position-cost="selectedRow.position?.cost_price ?? null"
              hide-ref-bar
              hide-in-range-cost
              @ref-state="minuteRefState = $event"
            />
            <KLineChart
              v-else
              ref="klineChartRef"
              :code="selectedRow.profile.code"
              :market="selectedRow.profile.market"
              :name="selectedRow.name"
              :period="activePeriod"
              :sub-indicator="activeSubIndicator"
              :main-overlay="activeMainOverlay"
              :live-quote="selectedRow.quote ? { price: selectedRow.quote.price, open: selectedRow.quote.open, high: selectedRow.quote.high, low: selectedRow.quote.low, volume: selectedRow.quote.volume } : null"
              :strategy-trades="activeStrategyEval?.trades ?? []"
              :live-signal="isViewingBestStrategy ? selectedRow.signal : null"
              :position-cost="selectedRow.position?.cost_price ?? null"
              :show-signals="showSignalMarkers"
              @select-day="historicalSelection = $event"
            />
          </div>
        </div>
      </div>
    </section>

    <PositionDialog v-model:show="showPositionDialog" :target="positionTarget" />
    <StrategyGuideDialog
      v-model:show="showGuideDialog"
      :focus-strategy="activeStrategyEval?.strategy ?? null"
    />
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

/* ── 顶栏 ── */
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
.spin {
  animation: sp-spin 1s linear infinite;
}
@keyframes sp-spin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

/* ── 单行摘要 + 大盘状态条 ── */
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
.summary-metrics,
.summary-regimes {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  white-space: nowrap;
}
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
.metric-item strong.down { color: var(--color-down); }
.metric-item strong.warn { color: var(--color-warning); }
.metric-label {
  font-size: 11px;
  color: var(--color-text-tertiary);
}
.metric-sub {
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

/* ── 筛选条 ── */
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

/* ── 上半区：全宽排行表 ── */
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
  justify-content: flex-end;
  padding: 0 8px 0 10px;
  box-sizing: border-box;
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
  letter-spacing: inherit;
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
.th-sort:hover {
  color: var(--color-text-primary);
}
.th-sort.active {
  color: var(--color-accent);
}
.th-sort:focus-visible {
  outline: 1px solid var(--color-accent);
  outline-offset: -1px;
}
.th-arrow {
  display: inline-flex;
  width: 11px;
  height: 11px;
  flex-shrink: 0;
}
.th-sep {
  margin: 0 1px;
  color: var(--color-text-tertiary);
}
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
.sp-table tbody tr:hover {
  background: var(--color-surface-1);
}
.sp-table tbody tr.selected {
  background: var(--color-accent-dim);
}
.sp-table tbody td {
  padding: 6px 10px;
  white-space: nowrap;
}
.trend-banner {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px 10px;
  padding: 6px 10px;
  margin-bottom: 8px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  font-size: 11px;
  color: var(--color-text-secondary);
}
.trend-pill {
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-weight: var(--font-weight-semibold);
}
.trend-pill.is-bull {
  background: var(--color-up-bg);
  color: var(--color-up);
}
.open-wave-tag {
  color: var(--color-text-primary);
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
.strategy-col {
  color: var(--color-text-secondary);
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

.conf-pill {
  padding: 1px 5px;
  border-radius: var(--radius-sm);
  font-size: 10.5px;
}
.conf-high { background: var(--color-up-bg); color: var(--color-up); font-weight: var(--font-weight-semibold); }
.conf-medium { background: var(--color-accent-dim); color: var(--color-accent); }
.conf-low { background: var(--color-surface-2); color: var(--color-text-tertiary); }

/* ── 下半区：全宽单股透视面板（同 StockDetail 确定高度策略） ── */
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
.detail-name {
  font-size: 15px;
  font-weight: var(--font-weight-semibold);
}
.detail-code {
  font-size: 12px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
.detail-price {
  font-size: 12.5px;
  font-family: var(--font-mono);
  font-weight: var(--font-weight-semibold);
}
.head-meta {
  font-size: 11.5px;
  color: var(--color-text-secondary);
}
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
.drawer-close:hover {
  color: var(--color-text-primary);
}

.drawer-body {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 16px;
  overflow: hidden;
}

/* 左列：策略依据 + 对比表 + 逐笔明细 */
.drawer-left {
  flex: 0 0 clamp(420px, 36vw, 500px);
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
  overflow-y: auto;
  padding-right: 2px;
}
.live-card {
  display: flex;
  flex-direction: column;
  gap: 5px;
  padding: 7px 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  flex-shrink: 0;
}
.live-reason {
  margin: 0;
  font-size: 12px;
  line-height: 1.45;
  color: var(--color-text-primary);
}
.live-levels {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  font-size: 11.5px;
  color: var(--color-text-secondary);
  font-family: var(--font-mono);
}
.live-levels strong {
  color: var(--color-text-primary);
}
.low-conf-note {
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 4px 7px;
  border-radius: var(--radius-sm);
  background: var(--color-warning-bg);
  color: var(--color-warning);
  font-size: 11px;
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
.sub-title-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.back-best-link {
  flex-shrink: 0;
  padding: 0 5px;
  border: none;
  background: transparent;
  color: var(--color-accent);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
}
.back-best-link:hover {
  text-decoration: underline;
}
.mini-table tbody tr.strategy-row {
  cursor: pointer;
  transition: background var(--transition-fast);
}
.mini-table tbody tr.strategy-row:hover td {
  background: var(--color-surface-1);
}
.mini-table tbody tr.strategy-row.viewing td {
  background: var(--color-accent-dim);
}
.mini-table tbody tr.strategy-row.viewing td:first-child {
  box-shadow: inset 2px 0 0 var(--color-accent);
}
.mini-table tbody tr.trade-row {
  cursor: pointer;
  transition: background var(--transition-fast);
}
.mini-table tbody tr.trade-row:hover td {
  background: var(--color-surface-1);
}
.mini-table tbody tr.trade-row.focused td {
  background: var(--color-accent-dim);
}
.best-tag {
  margin-left: 4px;
  padding: 0 4px;
  border-radius: 3px;
  background: var(--color-accent);
  color: #fff;
  font-size: 9.5px;
}
.viewing-tag {
  margin-left: 4px;
  padding: 0 4px;
  border-radius: 3px;
  border: 1px solid var(--color-accent);
  color: var(--color-accent);
  font-size: 9.5px;
}
.oos-tag {
  padding: 0 4px;
  border-radius: 3px;
  font-size: 10px;
}
.oos-tag.oos {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}
.oos-tag.is {
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
}
.no-trades {
  padding: 14px;
  text-align: center;
  font-size: 11.5px;
  color: var(--color-text-tertiary);
  border: 1px dashed var(--color-border-0);
  border-radius: var(--radius-sm);
  background: var(--color-surface-0);
}

/* 右列：宽屏图表区 */
.drawer-right {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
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
.drawer-chart-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-sm);
  background: var(--color-surface-0);
  padding: 4px 6px 6px;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.warn { color: var(--color-warning); }
.muted { color: var(--color-text-tertiary); }

@media (max-height: 820px) {
  .sp-detail-drawer {
    padding: 8px 14px 10px;
  }
  .drawer-header {
    padding-bottom: 6px;
    margin-bottom: 6px;
  }
  .drawer-body {
    gap: 12px;
  }
}
</style>
