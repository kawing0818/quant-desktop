<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { BookOpen, ChevronDown, ChevronUp, LineChart, RefreshCw, Wallet, X } from '@lucide/vue';
import type { LiveSignal, StockPosition, StockStage, StockStrategyProfile } from '@/types';
import { formatCode, formatPrice, getQuotePrecision } from '@/utils/format';
import {
  STRATEGY_BENCHMARKS,
  STRATEGY_FILTER_OPTIONS,
  exitReasonLabel,
  filterStrategyRows,
  formatMarketThermometer,
  formatProfitFactor,
  formatPullbackShort,
  formatSignedPct,
  isActionableSignal,
  pctToneClass,
  regimeLabel,
  resolveRowStage,
  resolveStopPrice,
  signalKindLabel,
  signalSortRank,
  signalTone,
  stageLabel,
  stageSortRank,
  type StrategyFilterMode,
} from '@/utils/strategyFormat';
import { mobileApi } from './api';
import MobileSheet from './MobileSheet.vue';
import MobilePositionSheet, { type MobilePositionTarget } from './MobilePositionSheet.vue';
import MobileStrategyGuideSheet from './MobileStrategyGuideSheet.vue';
import type { MobileStrategyBundle, MobileTickerItem } from './types';

const props = defineProps<{
  open: boolean;
  items: MobileTickerItem[];
}>();

const emit = defineEmits<{
  close: [];
  openChart: [key: string];
  positionUpdated: [];
}>();

const bundle = ref<MobileStrategyBundle | null>(null);
const loading = ref(false);
const refreshing = ref(false);
const errorMsg = ref('');
const filterMode = ref<StrategyFilterMode>('all');
const expandedKey = ref<string | null>(null);
const guideOpen = ref(false);
const posTarget = ref<MobilePositionTarget | null>(null);

async function loadBundle(force = false) {
  if (force) refreshing.value = true;
  else loading.value = true;
  errorMsg.value = '';
  try {
    bundle.value = force
      ? await mobileApi.refreshStrategy()
      : await mobileApi.fetchStrategyOverview();
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '加载策略分析失败';
  } finally {
    loading.value = false;
    refreshing.value = false;
  }
}

let userPickedFilter = false;

function selectFilter(mode: StrategyFilterMode) {
  userPickedFilter = true;
  filterMode.value = mode;
}

watch(
  () => props.open,
  async (visible) => {
    if (!visible) return;
    userPickedFilter = false;
    if (!bundle.value && !loading.value) await loadBundle(false);
    if (!userPickedFilter) {
      if (counts.value.actionable > 0) filterMode.value = 'actionable';
      else if (counts.value.pullbackReady > 0) filterMode.value = 'pullback_ready';
      else filterMode.value = 'all';
    }
  },
  { immediate: true },
);

const zz1000Thermometer = computed(() =>
  formatMarketThermometer(bundle.value?.overview.benchmark_regimes?.['sh000852']),
);

const secondaryBenchmarks = computed(() =>
  STRATEGY_BENCHMARKS.filter((bm) => bm.code !== 'sh000852'),
);

const itemBySym = computed(() => {
  const map = new Map<string, MobileTickerItem>();
  for (const it of props.items) {
    if (it.kind === 'stock') map.set(`${it.market}:${it.code}`, it);
  }
  return map;
});

const signalBySym = computed(() => {
  const map = new Map<string, LiveSignal>();
  for (const s of bundle.value?.signals ?? []) map.set(`${s.market}:${s.code}`, s);
  for (const it of props.items) {
    if (it.kind === 'stock' && it.signal) {
      const k = `${it.market}:${it.code}`;
      map.set(k, it.signal);
    }
  }
  return map;
});

const positionBySym = computed(() => {
  const map = new Map<string, StockPosition>();
  for (const p of bundle.value?.positions ?? []) map.set(`${p.market}:${p.code}`, p);
  return map;
});

interface MobileStrategyRow {
  symKey: string;
  itemKey: string;
  profile: StockStrategyProfile;
  signal: LiveSignal | undefined;
  position: StockPosition | undefined;
  stage: StockStage;
  pullbackDays: number;
  pullbackDepthPct: number;
  supportMaPeriod: number | null;
  supportMaPrice: number | null;
  nStopPrice: number | null;
  price: number | null;
  changePct: number | null;
}

const rows = computed<MobileStrategyRow[]>(() => {
  const list = bundle.value?.overview.profiles ?? [];
  const out: MobileStrategyRow[] = list.map((profile) => {
    const symKey = `${profile.market}:${profile.code}`;
    const ticker = itemBySym.value.get(symKey);
    const signal = signalBySym.value.get(symKey);
    const position = positionBySym.value.get(symKey);
    const ts = profile.trend_summary ?? null;
    const stage = resolveRowStage(profile, signal);
    return {
      symKey,
      itemKey: ticker?.key ?? `stock:${profile.market}:${profile.code}`,
      profile,
      signal,
      position,
      stage,
      pullbackDays: signal?.pullback_days ?? ts?.pullback_days ?? 0,
      pullbackDepthPct: signal?.pullback_depth_pct ?? ts?.pullback_depth_pct ?? 0,
      supportMaPeriod: ts?.support_ma_period ?? null,
      supportMaPrice: ts?.support_ma_price ?? null,
      nStopPrice: resolveStopPrice(position, signal, ts),
      price: ticker?.price ?? signal?.current_price ?? null,
      changePct: ticker?.change_pct ?? null,
    };
  });
  out.sort((a, b) => {
    const ra = a.signal ? signalSortRank(a.signal.kind) : 0;
    const rb = b.signal ? signalSortRank(b.signal.kind) : 0;
    if (rb !== ra) return rb - ra;
    const sa = stageSortRank(a.stage);
    const sb = stageSortRank(b.stage);
    if (sb !== sa) return sb - sa;
    if (a.stage === 'pullback_ready' && !a.position && !b.position) {
      const setup = (b.signal?.score ?? 0) - (a.signal?.score ?? 0);
      if (setup) return setup;
    }
    return b.profile.profit_factor - a.profile.profit_factor;
  });
  return out;
});

const counts = computed(() => {
  let actionable = 0;
  let pullbackReady = 0;
  let waitBWave = 0;
  let waitPullback = 0;
  let trendBroken = 0;
  let position = 0;
  for (const r of rows.value) {
    if (r.signal && isActionableSignal(r.signal.kind)) actionable += 1;
    if (r.position) position += 1;
    switch (r.stage) {
      case 'pullback_ready': pullbackReady += 1; break;
      case 'wait_b_wave': waitBWave += 1; break;
      case 'wait_pullback': waitPullback += 1; break;
      default: trendBroken += 1; break;
    }
  }
  return { actionable, pullbackReady, waitBWave, waitPullback, trendBroken, position };
});

function filterCount(mode: StrategyFilterMode): number {
  switch (mode) {
    case 'actionable': return counts.value.actionable;
    case 'pullback_ready': return counts.value.pullbackReady;
    case 'wait_b_wave': return counts.value.waitBWave;
    case 'wait_pullback': return counts.value.waitPullback;
    case 'trend_broken': return counts.value.trendBroken;
    case 'position': return counts.value.position;
    default: return rows.value.length;
  }
}

const filteredRows = computed(() => filterStrategyRows(rows.value, filterMode.value));

function toggleExpand(symKey: string) {
  expandedKey.value = expandedKey.value === symKey ? null : symKey;
}

function activeEval(row: MobileStrategyRow) {
  return row.profile.all_strategies[0] ?? null;
}

function openPositionEditor(row: MobileStrategyRow) {
  posTarget.value = {
    code: row.profile.code,
    market: row.profile.market,
    name: row.profile.name,
    price: row.price,
    position: row.position ?? null,
    signal: row.signal ?? null,
  };
}

function handlePositionSaved(ev: {
  code: string;
  market: string;
  position: StockPosition | null;
  signal: LiveSignal | null;
}) {
  if (bundle.value) {
    const nextPos = bundle.value.positions.filter((p) => !(p.code === ev.code && p.market === ev.market));
    if (ev.position) nextPos.push(ev.position);
    const nextSigs = bundle.value.signals.filter((s) => !(s.code === ev.code && s.market === ev.market));
    if (ev.signal) nextSigs.push(ev.signal);
    bundle.value = { ...bundle.value, positions: nextPos, signals: nextSigs };
  }
  emit('positionUpdated');
}

function fmtPrice(row: MobileStrategyRow, v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v) || v <= 0) return '--';
  return formatPrice(v, '--', getQuotePrecision(row.profile.code, row.price ?? v));
}
</script>

<template>
  <MobileSheet
    :open="open"
    label="趋势分时回调看板"
    :z-index="310"
    height="92dvh"
    max-height="92dvh"
    surface="0"
    padding="0"
    gap="0"
    handle-margin="7px auto 2px"
    overflow-hidden
    @close="emit('close')"
  >
    <template #header>
      <header class="st-header">
        <div class="st-header-left">
          <h2 class="st-title">趋势分时回调 · 待办看板</h2>
          <span v-if="bundle" class="st-sub tabular-nums">
            {{ bundle.overview.eligible_count }} 标的 · 盯买 {{ counts.pullbackReady }} · 信号 {{ counts.actionable }}
          </span>
        </div>
        <div class="st-header-actions">
          <button
            type="button"
            class="st-pill-btn"
            title="查看趋势分时回调规则与 N字风控说明"
            @click="guideOpen = true"
          >
            <BookOpen :size="13" aria-hidden="true" />
            <span>说明</span>
          </button>
          <button
            type="button"
            class="st-icon-btn"
            title="强制重新拉取 2.5 年日 K 回测"
            aria-label="重新分析"
            :disabled="loading || refreshing"
            @click="loadBundle(true)"
          >
            <RefreshCw :size="15" :class="{ 'is-spinning': loading || refreshing }" />
          </button>
          <button type="button" class="st-icon-btn" aria-label="关闭策略页" @click="emit('close')">
            <X :size="17" />
          </button>
        </div>
      </header>
    </template>

    <!-- 中证1000 温度计 + 其余指数 -->
    <div v-if="bundle" class="regime-strip tabular-nums">
      <span class="thermo-chip" :class="`thermo-${zz1000Thermometer.tone}`">
        <span class="thermo-dot" aria-hidden="true" />
        <strong>中证1000</strong>
        <span>{{ zz1000Thermometer.compact }}</span>
      </span>
      <span
        v-for="bm in secondaryBenchmarks"
        :key="bm.code"
        class="regime-chip"
        :class="`reg-${bundle.overview.benchmark_regimes[bm.code] ?? 'neutral'}`"
      >
        {{ bm.label }}·{{ regimeLabel(bundle.overview.benchmark_regimes[bm.code] ?? 'neutral') }}
      </span>
    </div>

    <!-- 阶段分队筛选胶囊 -->
    <div class="filter-bar" role="tablist" aria-label="阶段分队筛选">
      <button
        v-for="opt in STRATEGY_FILTER_OPTIONS"
        :key="opt.value"
        type="button"
        class="f-tab"
        :class="{ active: filterMode === opt.value }"
        @click="selectFilter(opt.value)"
      >
        {{ opt.label }} ({{ filterCount(opt.value) }})
      </button>
    </div>

    <div v-if="errorMsg" class="st-error" role="alert">
      <span>{{ errorMsg }}</span>
      <button type="button" class="retry-btn" @click="loadBundle(false)">重试</button>
    </div>

    <div class="st-body">
      <div v-if="loading && !bundle" class="st-empty">
        正在同步近 2.5 年前复权日 K 并评估双多头阶段…
      </div>
      <div v-else-if="filteredRows.length === 0" class="st-empty">
        {{ rows.length === 0 ? '暂无可分析的 A 股或 ETF 自选（已排除指数与 LOF）' : '当前分队下暂无标的' }}
      </div>

      <article v-for="row in filteredRows" :key="row.symKey" class="stock-card">
        <div class="card-top">
          <div class="card-id">
            <span class="c-name">{{ row.profile.name }}</span>
            <span class="c-code tabular-nums">{{ formatCode(row.profile.code) }}</span>
            <span class="stage-pill" :class="`stage-${row.stage}`">{{ stageLabel(row.stage) }}</span>
          </div>
          <div class="card-quote tabular-nums">
            <span class="c-price" :class="pctToneClass(row.changePct)">{{ fmtPrice(row, row.price) }}</span>
            <span class="c-pct" :class="pctToneClass(row.changePct)">
              {{ row.changePct != null ? formatSignedPct(row.changePct, 2) : '--' }}
            </span>
          </div>
        </div>

        <div class="card-signal-row">
          <span class="sig-pill" :class="row.signal ? `sig-${signalTone(row.signal.kind)}` : 'sig-neutral'">
            {{ row.signal?.badge_text || (row.signal ? signalKindLabel(row.signal.kind) : '观望') }}
          </span>
          <span v-if="row.signal?.intraday_tag" class="intraday-tag">{{ row.signal.intraday_tag }}</span>
          <span class="dw-dots">
            <span class="dw-tag" :class="row.profile.trend_summary?.daily_bullish ? 'is-ok' : ''">日</span>
            <span class="dw-tag" :class="row.profile.trend_summary?.weekly_bullish ? 'is-ok' : ''">周</span>
          </span>
          <span
            v-if="row.position && row.signal?.position_pnl_pct != null"
            class="pos-pnl tabular-nums"
            :class="pctToneClass(row.signal.position_pnl_pct)"
          >
            持仓 {{ formatSignedPct(row.signal.position_pnl_pct, 1) }}
          </span>
        </div>

        <p v-if="row.signal?.reason" class="card-reason">{{ row.signal.reason }}</p>

        <div class="metrics-grid tabular-nums">
          <div class="m-cell">
            <span class="m-lbl">回调进度</span>
            <span class="m-val">
              {{ formatPullbackShort(row.pullbackDays, row.pullbackDepthPct) || '未回调' }}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-lbl">支撑均线</span>
            <span class="m-val">
              {{ row.supportMaPeriod && row.supportMaPrice ? `MA${row.supportMaPeriod} ${fmtPrice(row, row.supportMaPrice)}` : '--' }}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-lbl">止损价</span>
            <span class="m-val" :class="{ 'is-custom': Boolean(row.position?.stop_loss_price) }">
              {{ fmtPrice(row, row.nStopPrice) }}
            </span>
          </div>
          <div class="m-cell">
            <span class="m-lbl">日线模拟</span>
            <span class="m-val">
              {{ row.profile.trade_count > 0 ? `${formatProfitFactor(row.profile.profit_factor)} / ${row.profile.win_rate.toFixed(0)}%` : '--' }}
            </span>
          </div>
        </div>

        <div class="card-actions">
          <button type="button" class="act-btn act-primary" @click="emit('openChart', row.itemKey)">
            <LineChart :size="13" aria-hidden="true" />
            <span>日K买卖点</span>
          </button>
          <button type="button" class="act-btn" @click="toggleExpand(row.symKey)">
            <ChevronUp v-if="expandedKey === row.symKey" :size="13" aria-hidden="true" />
            <ChevronDown v-else :size="13" aria-hidden="true" />
            <span>详情与逐笔</span>
          </button>
          <button
            type="button"
            class="act-btn"
            :class="{ 'act-pos': Boolean(row.position) }"
            @click="openPositionEditor(row)"
          >
            <Wallet :size="13" aria-hidden="true" />
            <span>{{ row.position ? '编辑持仓' : '持仓' }}</span>
          </button>
        </div>

        <div v-if="expandedKey === row.symKey" class="expand-box">
          <div class="rule-summary tabular-nums">
            <p v-if="row.signal?.reason || row.profile.trend_summary?.stage_note" class="stage-note">
              {{ row.signal?.reason || row.profile.trend_summary?.stage_note }}
            </p>
            <div class="rule-meta">
              <span>日K：{{ row.profile.trend_summary?.daily_bullish ? '多头' : '未共振' }}</span>
              <span>周K：{{ row.profile.trend_summary?.weekly_bullish ? '多头' : '未共振' }}</span>
              <span>样本：{{ row.profile.trade_count }} 笔</span>
              <span v-if="row.stage === 'pullback_ready' && row.profile.trend_summary?.b_wave_ready" class="bwave-tag">B浪到位</span>
            </div>
            <p v-if="activeEval(row)?.active_open_trade" class="open-line">
              日线持仓模拟 · {{ activeEval(row)!.active_open_trade!.holding_days }}日
              <strong :class="pctToneClass(activeEval(row)!.active_open_trade!.unrealized_pnl_pct)">
                {{ formatSignedPct(activeEval(row)!.active_open_trade!.unrealized_pnl_pct ?? 0, 1) }}
              </strong>
              · 防守 {{ fmtPrice(row, activeEval(row)!.active_open_trade!.stop_loss) }}
            </p>
          </div>

          <div class="trades-list">
            <div class="trades-hd">
              近 2.5 年日线模拟逐笔（{{ activeEval(row)?.trades.length ?? 0 }} 笔）
            </div>
            <div v-if="!activeEval(row)?.trades.length" class="trades-empty">近 2.5 年未触发该策略买点</div>
            <div
              v-for="(t, idx) in [...(activeEval(row)?.trades ?? [])].reverse().slice(0, 8)"
              :key="`${t.entry_date}-${idx}`"
              class="trade-item tabular-nums"
            >
              <span class="t-tag" :class="t.is_oos ? 'is-oos' : ''">{{ t.is_oos ? '样本外' : '样本内' }}</span>
              <span class="t-dates">{{ t.entry_date.slice(5) }}→{{ t.exit_date.slice(5) }}</span>
              <span class="t-reason">{{ exitReasonLabel(t.exit_reason) }}</span>
              <span class="t-pnl" :class="pctToneClass(t.return_pct)">{{ formatSignedPct(t.return_pct, 1) }}</span>
            </div>
          </div>
        </div>
      </article>
    </div>
  </MobileSheet>

  <MobileStrategyGuideSheet :open="guideOpen" @close="guideOpen = false" />
  <MobilePositionSheet
    :open="Boolean(posTarget)"
    :target="posTarget"
    @close="posTarget = null"
    @saved="handlePositionSaved"
  />
</template>

<style scoped>
.st-header {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 4px 12px 8px;
  border-bottom: 1px solid var(--color-border-0);
}
.st-header-left { display: flex; flex-direction: column; gap: 1px; min-width: 0; }
.st-title { margin: 0; font-size: 16px; font-weight: 700; color: var(--color-text-primary); }
.st-sub { font-size: 11px; color: var(--color-text-tertiary); font-family: var(--font-mono); }
.st-header-actions { display: flex; align-items: center; gap: 6px; }
.st-pill-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 30px;
  padding: 0 9px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}
.st-icon-btn {
  width: 30px;
  height: 30px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}
.st-icon-btn:disabled { opacity: 0.5; }
.regime-strip,
.filter-bar {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  overflow-x: auto;
  scrollbar-width: none;
  border-bottom: 1px solid var(--color-border-0);
}
.regime-strip { padding: 6px 12px; background: var(--color-surface-1); }
.filter-bar { padding: 8px 12px; }
.regime-strip::-webkit-scrollbar,
.filter-bar::-webkit-scrollbar { display: none; }
.thermo-chip {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 8px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
}
.thermo-dot { width: 6px; height: 6px; border-radius: 50%; background: var(--color-text-tertiary); }
.thermo-chip.thermo-bull { background: var(--color-up-bg); color: var(--color-up); }
.thermo-chip.thermo-bull .thermo-dot { background: var(--color-up); }
.thermo-chip.thermo-bear { background: var(--color-down-bg); color: var(--color-down); }
.thermo-chip.thermo-bear .thermo-dot { background: var(--color-down); }
.regime-chip { flex-shrink: 0; font-size: 11px; padding: 2px 7px; border-radius: var(--radius-full); background: var(--color-surface-2); color: var(--color-text-secondary); }
.regime-chip.reg-bullish { background: var(--color-up-bg); color: var(--color-up); }
.regime-chip.reg-bearish { background: var(--color-down-bg); color: var(--color-down); }
.f-tab { flex: 0 0 auto; padding: 4px 10px; border-radius: var(--radius-full); border: none; background: var(--color-surface-2); color: var(--color-text-secondary); font-size: 12px; white-space: nowrap; cursor: pointer; }
.f-tab.active { background: var(--color-accent-dim); color: var(--color-accent); font-weight: 600; }
.st-error { flex-shrink: 0; display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 7px 12px; background: var(--color-error-bg); color: var(--color-error); font-size: 12px; }
.retry-btn { border: 1px solid var(--color-error-border); background: transparent; color: inherit; border-radius: var(--radius-sm); padding: 2px 8px; font-size: 11px; }
.st-body { flex: 1; min-height: 0; overflow-y: auto; padding: 10px 12px calc(16px + env(safe-area-inset-bottom, 0px)); display: flex; flex-direction: column; gap: 10px; }
.st-empty { text-align: center; padding: 44px 20px; font-size: 13px; color: var(--color-text-secondary); }
.stock-card { padding: 11px 12px; border-radius: var(--radius-md); background: var(--color-surface-1); border: 1px solid var(--color-border-0); display: flex; flex-direction: column; gap: 7px; }
.card-top { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.card-id { display: inline-flex; align-items: center; gap: 6px; min-width: 0; }
.c-name { font-size: 14.5px; font-weight: 700; color: var(--color-text-primary); }
.c-code { font-size: 11px; font-family: var(--font-mono); color: var(--color-text-tertiary); }
.stage-pill { font-size: 10px; padding: 1px 5px; border-radius: 3px; font-weight: 600; background: var(--color-surface-2); color: var(--color-text-secondary); }
.stage-pill.stage-pullback_ready { background: var(--color-accent-dim); color: var(--color-accent); }
.stage-pill.stage-wait_b_wave { background: var(--color-warning-bg); color: var(--color-warning); }
.stage-pill.stage-wait_pullback { background: var(--color-up-bg); color: var(--color-up); }
.stage-pill.stage-trend_broken { background: var(--color-surface-2); color: var(--color-text-tertiary); }
.card-quote { display: inline-flex; align-items: baseline; gap: 6px; font-family: var(--font-mono); }
.c-price { font-size: 14px; font-weight: 700; }
.c-pct { font-size: 12px; }
.card-signal-row { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.sig-pill { padding: 2px 7px; border-radius: var(--radius-sm); font-size: 11px; font-weight: 600; background: var(--color-surface-2); color: var(--color-text-secondary); }
.sig-pill.sig-buy { background: var(--color-up); color: #ffffff; }
.sig-pill.sig-watch { background: var(--color-warning-bg); color: var(--color-warning); }
.sig-pill.sig-sell,
.sig-pill.sig-stop { background: var(--color-down); color: #ffffff; }
.sig-pill.sig-hold { background: var(--color-accent-dim); color: var(--color-accent); }
.intraday-tag { font-size: 11px; color: var(--color-text-secondary); }
.dw-dots { display: inline-flex; align-items: center; gap: 2px; }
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
.dw-tag.is-ok { background: var(--color-up-bg); color: var(--color-up); font-weight: 600; }
.pos-pnl { margin-left: auto; font-size: 11.5px; font-weight: 600; font-family: var(--font-mono); }
.card-reason { margin: 0; font-size: 12px; line-height: 1.45; color: var(--color-text-secondary); }
.metrics-grid { display: grid; grid-template-columns: repeat(4, 1fr); gap: 6px; padding: 6px 8px; border-radius: var(--radius-sm); background: var(--color-surface-0); border: 1px solid var(--color-border-0); }
.m-cell { display: flex; flex-direction: column; gap: 2px; }
.m-lbl { font-size: 10px; color: var(--color-text-tertiary); }
.m-val { font-size: 11px; font-weight: 600; font-family: var(--font-mono); color: var(--color-text-primary); }
.m-val.is-custom { color: var(--color-warning); }
.card-actions { display: flex; gap: 6px; }
.act-btn { flex: 1; display: inline-flex; align-items: center; justify-content: center; gap: 4px; height: 30px; border-radius: var(--radius-sm); border: 1px solid var(--color-border-1); background: var(--color-surface-0); color: var(--color-text-secondary); font-size: 11.5px; font-weight: 500; cursor: pointer; }
.act-btn.act-primary { border-color: var(--color-accent); background: var(--color-accent-dim); color: var(--color-accent); font-weight: 600; }
.act-btn.act-pos { border-color: var(--color-warning); color: var(--color-warning); }
.expand-box { margin-top: 2px; padding-top: 8px; border-top: 1px dashed var(--color-border-0); display: flex; flex-direction: column; gap: 8px; }
.rule-summary { display: flex; flex-direction: column; gap: 4px; padding: 7px 8px; border-radius: var(--radius-sm); background: var(--color-surface-0); border: 1px solid var(--color-border-0); }
.stage-note { margin: 0; font-size: 11.5px; color: var(--color-text-secondary); line-height: 1.4; }
.rule-meta { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; font-size: 11px; color: var(--color-text-secondary); }
.bwave-tag { padding: 0 5px; border-radius: 3px; background: var(--color-accent-dim); color: var(--color-accent); font-size: 10px; font-weight: 600; }
.open-line { margin: 0; font-size: 11px; color: var(--color-text-primary); }
.trades-list { display: flex; flex-direction: column; gap: 4px; }
.trades-hd { font-size: 11px; font-weight: 600; color: var(--color-text-secondary); }
.trades-empty { font-size: 11.5px; color: var(--color-text-tertiary); }
.trade-item { display: flex; align-items: center; gap: 8px; font-size: 11.5px; padding: 3px 6px; border-radius: var(--radius-sm); background: var(--color-surface-0); }
.t-tag { font-size: 10px; padding: 0 4px; border-radius: 3px; background: var(--color-surface-2); color: var(--color-text-tertiary); }
.t-tag.is-oos { background: var(--color-accent-dim); color: var(--color-accent); }
.t-dates { font-family: var(--font-mono); color: var(--color-text-primary); }
.t-reason { color: var(--color-text-secondary); }
.t-pnl { margin-left: auto; font-family: var(--font-mono); font-weight: 600; }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
