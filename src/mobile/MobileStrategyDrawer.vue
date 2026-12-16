<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { BookOpen, ChevronDown, ChevronUp, LineChart, RefreshCw, Wallet, X } from '@lucide/vue';
import type {
  LiveSignal,
  StockPosition,
  StockStrategyProfile,
  StrategyId,
} from '@/types';
import { formatCode, formatPrice, getQuotePrecision } from '@/utils/format';
import {
  confidenceLabel,
  exitReasonLabel,
  formatSignedPct,
  formatTrendSummaryBadge,
  isActionableSignal,
  regimeLabel,
  signalKindLabel,
  signalSortRank,
  signalTone,
} from '@/utils/strategyFormat';
import { mobileApi } from './api';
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

type FilterMode = 'all' | 'actionable' | 'buy' | 'high' | 'position';

const bundle = ref<MobileStrategyBundle | null>(null);
const loading = ref(false);
const refreshing = ref(false);
const errorMsg = ref('');
const filterMode = ref<FilterMode>('all');
const expandedKey = ref<string | null>(null);
const inspectedStrategyByKey = ref<Record<string, StrategyId>>({});
const guideOpen = ref(false);
const posTarget = ref<MobilePositionTarget | null>(null);

const BENCHMARKS: { code: string; label: string }[] = [
  { code: 'sh000001', label: '上证' },
  { code: 'sz399006', label: '创业板' },
  { code: 'sh000688', label: '科创50' },
  { code: 'bj899050', label: '北证50' },
];

async function loadBundle(force = false) {
  if (force) {
    refreshing.value = true;
  } else {
    loading.value = true;
  }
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

function selectFilter(mode: FilterMode) {
  userPickedFilter = true;
  filterMode.value = mode;
}

watch(
  () => props.open,
  async (visible) => {
    if (!visible) return;
    userPickedFilter = false;
    if (!bundle.value && !loading.value) {
      await loadBundle(false);
    }
    if (!userPickedFilter) {
      filterMode.value = counts.value.actionable > 0 ? 'actionable' : 'all';
    }
  },
  { immediate: true },
);

const itemBySym = computed(() => {
  const map = new Map<string, MobileTickerItem>();
  for (const it of props.items) {
    if (it.kind === 'stock') {
      map.set(`${it.market}:${it.code}`, it);
    }
  }
  return map;
});

const signalBySym = computed(() => {
  const map = new Map<string, LiveSignal>();
  for (const s of bundle.value?.signals ?? []) {
    map.set(`${s.market}:${s.code}`, s);
  }
  for (const it of props.items) {
    if (it.kind === 'stock' && it.signal) {
      map.set(`${it.market}:${it.code}`, it.signal);
    }
  }
  return map;
});

const positionBySym = computed(() => {
  const map = new Map<string, StockPosition>();
  for (const p of bundle.value?.positions ?? []) {
    map.set(`${p.market}:${p.code}`, p);
  }
  return map;
});

interface MobileStrategyRow {
  symKey: string;
  itemKey: string;
  profile: StockStrategyProfile;
  signal: LiveSignal | undefined;
  position: StockPosition | undefined;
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
    return {
      symKey,
      itemKey: ticker?.key ?? `stock:${profile.market}:${profile.code}`,
      profile,
      signal,
      position,
      price: ticker?.price ?? signal?.current_price ?? null,
      changePct: ticker?.change_pct ?? null,
    };
  });
  out.sort((a, b) => {
    const ra = a.signal ? signalSortRank(a.signal.kind) : 0;
    const rb = b.signal ? signalSortRank(b.signal.kind) : 0;
    if (rb !== ra) return rb - ra;
    return b.profile.win_rate - a.profile.win_rate;
  });
  return out;
});

const counts = computed(() => {
  let actionable = 0;
  let buy = 0;
  let high = 0;
  let position = 0;
  for (const r of rows.value) {
    if (r.signal && isActionableSignal(r.signal.kind)) actionable += 1;
    if (r.signal?.kind === 'buy' || r.signal?.kind === 'watch_buy') buy += 1;
    if (r.profile.confidence === 'high') high += 1;
    if (r.position) position += 1;
  }
  return { actionable, buy, high, position };
});

const filteredRows = computed(() => {
  switch (filterMode.value) {
    case 'actionable':
      return rows.value.filter((r) => r.signal && isActionableSignal(r.signal.kind));
    case 'buy':
      return rows.value.filter((r) => r.signal?.kind === 'buy' || r.signal?.kind === 'watch_buy');
    case 'high':
      return rows.value.filter((r) => r.profile.confidence === 'high');
    case 'position':
      return rows.value.filter((r) => Boolean(r.position));
    default:
      return rows.value;
  }
});

function toggleExpand(symKey: string, best: StrategyId) {
  if (expandedKey.value === symKey) {
    expandedKey.value = null;
  } else {
    expandedKey.value = symKey;
    if (!inspectedStrategyByKey.value[symKey]) {
      inspectedStrategyByKey.value = { ...inspectedStrategyByKey.value, [symKey]: best };
    }
  }
}

function selectStrategy(symKey: string, id: StrategyId) {
  inspectedStrategyByKey.value = { ...inspectedStrategyByKey.value, [symKey]: id };
}

function activeEval(row: MobileStrategyRow) {
  const id = inspectedStrategyByKey.value[row.symKey] ?? row.profile.best_strategy;
  return (
    row.profile.all_strategies.find((s) => s.strategy === id) ??
    row.profile.all_strategies[0]
  );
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
    const nextPos = bundle.value.positions.filter(
      (p) => !(p.code === ev.code && p.market === ev.market),
    );
    if (ev.position) nextPos.push(ev.position);
    const nextSigs = bundle.value.signals.filter(
      (s) => !(s.code === ev.code && s.market === ev.market),
    );
    if (ev.signal) nextSigs.push(ev.signal);
    bundle.value = {
      ...bundle.value,
      positions: nextPos,
      signals: nextSigs,
    };
  }
  emit('positionUpdated');
}

function fmtPrice(row: MobileStrategyRow, v: number | null | undefined): string {
  const prec = getQuotePrecision(row.profile.code, row.price ?? 10);
  return formatPrice(v, '--', prec);
}

function fmtRatio(v: number): string {
  if (!Number.isFinite(v) || v <= 0) return '--';
  return v >= 99 ? '∞' : v.toFixed(2);
}

function pctCls(v: number | null | undefined): string {
  if (v == null || Math.abs(v) < 1e-6) return 'flat';
  return v > 0 ? 'up' : 'down';
}
</script>

<template>
  <Teleport to="body">
    <Transition name="drawer-fade">
      <div v-if="open" class="st-backdrop" @click.self="emit('close')">
        <div class="st-sheet" role="dialog" aria-modal="true" aria-label="A 股波段策略工作台">
          <div class="sheet-handle" aria-hidden="true" />

          <header class="st-header">
            <div class="st-header-left">
              <h2 class="st-title">A 股波段策略</h2>
              <span v-if="bundle" class="st-sub tabular-nums">
                {{ bundle.overview.eligible_count }} 股 · 高置信 {{ bundle.overview.high_confidence_count }}
              </span>
            </div>
            <div class="st-header-actions">
              <button
                type="button"
                class="st-pill-btn"
                title="查看 3 套策略逻辑与风控规则"
                @click="guideOpen = true"
              >
                <BookOpen :size="13" aria-hidden="true" />
                <span>策略说明</span>
              </button>
              <button
                type="button"
                class="st-icon-btn"
                title="强制重新拉取 1 年日 K 回测"
                aria-label="重新分析"
                :disabled="loading || refreshing"
                @click="loadBundle(true)"
              >
                <RefreshCw :size="15" :class="{ spinning: loading || refreshing }" />
              </button>
              <button
                type="button"
                class="st-icon-btn"
                aria-label="关闭策略页"
                @click="emit('close')"
              >
                <X :size="17" />
              </button>
            </div>
          </header>

          <!-- 大盘基准状态条 -->
          <div v-if="bundle" class="regime-strip">
            <span class="regime-label">大盘环境</span>
            <span
              v-for="bm in BENCHMARKS"
              :key="bm.code"
              class="regime-chip"
              :class="`reg-${bundle.overview.benchmark_regimes[bm.code] ?? 'neutral'}`"
            >
              {{ bm.label }} · {{ regimeLabel(bundle.overview.benchmark_regimes[bm.code] ?? 'neutral') }}
            </span>
          </div>

          <!-- 筛选标签 -->
          <div class="filter-bar" role="tablist">
            <button
              type="button"
              class="f-tab"
              :class="{ active: filterMode === 'all' }"
              @click="selectFilter('all')"
            >
              全部 ({{ rows.length }})
            </button>
            <button
              type="button"
              class="f-tab"
              :class="{ active: filterMode === 'actionable' }"
              @click="selectFilter('actionable')"
            >
              买卖信号 ({{ counts.actionable }})
            </button>
            <button
              type="button"
              class="f-tab"
              :class="{ active: filterMode === 'buy' }"
              @click="selectFilter('buy')"
            >
              买点关注 ({{ counts.buy }})
            </button>
            <button
              type="button"
              class="f-tab"
              :class="{ active: filterMode === 'high' }"
              @click="selectFilter('high')"
            >
              高置信 ({{ counts.high }})
            </button>
            <button
              type="button"
              class="f-tab"
              :class="{ active: filterMode === 'position' }"
              @click="selectFilter('position')"
            >
              持仓中 ({{ counts.position }})
            </button>
          </div>

          <div v-if="errorMsg" class="st-error" role="alert">
            <span>{{ errorMsg }}</span>
            <button type="button" class="retry-btn" @click="loadBundle(false)">重试</button>
          </div>

          <div class="st-body">
            <div v-if="loading && !bundle" class="st-empty">
              正在同步近 1 年前复权日 K 并运行 Walk-Forward 回测…
            </div>
            <div v-else-if="filteredRows.length === 0" class="st-empty">
              {{ rows.length === 0 ? '暂无可分析的 A 股自选（已自动排除 ETF/指数）' : '当前筛选下暂无标的' }}
            </div>

            <article
              v-for="row in filteredRows"
              :key="row.symKey"
              class="stock-card"
            >
              <div class="card-top">
                <div class="card-id">
                  <span class="c-name">{{ row.profile.name }}</span>
                  <span class="c-code tabular-nums">{{ formatCode(row.profile.code) }}</span>
                  <span class="conf-pill" :class="`conf-${row.profile.confidence}`">
                    {{ confidenceLabel(row.profile.confidence) }}
                  </span>
                </div>
                <div class="card-quote tabular-nums">
                  <span class="c-price" :class="pctCls(row.changePct)">
                    {{ fmtPrice(row, row.price) }}
                  </span>
                  <span class="c-pct" :class="pctCls(row.changePct)">
                    {{ row.changePct != null ? formatSignedPct(row.changePct, 2) : '--' }}
                  </span>
                </div>
              </div>

              <div class="card-signal-row">
                <span
                  class="sig-pill"
                  :class="row.signal ? `sig-${signalTone(row.signal.kind)}` : 'sig-neutral'"
                >
                  {{ row.signal?.badge_text || (row.signal ? signalKindLabel(row.signal.kind) : '观望') }}
                </span>
                <span class="best-name">首选 · {{ row.profile.best_strategy_name }}</span>
                <span v-if="row.position && row.signal?.position_pnl_pct != null" class="pos-pnl tabular-nums" :class="pctCls(row.signal.position_pnl_pct)">
                  持仓 {{ formatSignedPct(row.signal.position_pnl_pct, 1) }}
                </span>
              </div>

              <p v-if="row.signal?.reason" class="card-reason">
                {{ row.signal.reason }}
              </p>

              <div class="metrics-grid tabular-nums">
                <div class="m-cell">
                  <span class="m-lbl">1年胜率</span>
                  <span class="m-val" :class="row.profile.win_rate >= 60 ? 'up' : ''">
                    {{ row.profile.trade_count > 0 ? `${row.profile.win_rate.toFixed(1)}%` : '--' }}
                  </span>
                </div>
                <div class="m-cell">
                  <span class="m-lbl">样本外</span>
                  <span class="m-val" :class="row.profile.oos_win_rate >= 50 && row.profile.oos_trade_count > 0 ? 'up' : ''">
                    {{ row.profile.oos_trade_count > 0 ? `${row.profile.oos_win_rate.toFixed(0)}% (${row.profile.oos_trade_count})` : '--' }}
                  </span>
                </div>
                <div class="m-cell">
                  <span class="m-lbl">盈亏比</span>
                  <span class="m-val">{{ row.profile.trade_count > 0 ? fmtRatio(row.profile.profit_factor) : '--' }}</span>
                </div>
                <div class="m-cell">
                  <span class="m-lbl">期望 / 回撤</span>
                  <span class="m-val">
                    <em :class="row.profile.expectancy_pct > 0 ? 'up' : row.profile.expectancy_pct < 0 ? 'down' : ''">
                      {{ row.profile.trade_count > 0 ? formatSignedPct(row.profile.expectancy_pct, 1) : '--' }}
                    </em>
                    /
                    <em class="down">-{{ row.profile.max_drawdown_pct.toFixed(1) }}%</em>
                  </span>
                </div>
              </div>

              <div class="card-actions">
                <button
                  type="button"
                  class="act-btn act-primary"
                  @click="emit('openChart', row.itemKey)"
                >
                  <LineChart :size="13" aria-hidden="true" />
                  <span>日K买卖点</span>
                </button>
                <button
                  type="button"
                  class="act-btn"
                  @click="toggleExpand(row.symKey, row.profile.best_strategy)"
                >
                  <ChevronUp v-if="expandedKey === row.symKey" :size="13" aria-hidden="true" />
                  <ChevronDown v-else :size="13" aria-hidden="true" />
                  <span>{{ row.profile.all_strategies.length }} 策略与逐笔</span>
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

              <!-- 展开区：多套策略横向对比 + 逐笔模拟交易 -->
              <div v-if="expandedKey === row.symKey" class="expand-box">
                <p
                  v-if="row.profile.trend_summary || activeEval(row)?.active_open_trade"
                  class="trend-line tabular-nums"
                >
                  <span v-if="row.profile.trend_summary">{{ formatTrendSummaryBadge(row.profile.trend_summary) }}</span>
                  <span v-if="activeEval(row)?.active_open_trade">
                    {{ row.profile.trend_summary ? ' · ' : '' }}在途 {{ activeEval(row)!.active_open_trade!.holding_days }}日 {{ formatSignedPct(activeEval(row)!.active_open_trade!.unrealized_pnl_pct ?? 0, 1) }}
                  </span>
                </p>
                <table class="mini-tbl tabular-nums">
                  <thead>
                    <tr>
                      <th>策略</th>
                      <th class="num">笔数</th>
                      <th class="num">胜率</th>
                      <th class="num">样本外</th>
                      <th class="num">盈亏比</th>
                      <th class="num">累计</th>
                    </tr>
                  </thead>
                  <tbody>
                    <tr
                      v-for="cand in row.profile.all_strategies"
                      :key="cand.strategy"
                      :class="{ viewing: cand.strategy === activeEval(row)?.strategy }"
                      @click="selectStrategy(row.symKey, cand.strategy)"
                    >
                      <td>
                        {{ cand.strategy_name }}
                        <span v-if="cand.strategy === row.profile.best_strategy" class="best-badge">首选</span>
                      </td>
                      <td class="num">{{ cand.trade_count }}</td>
                      <td class="num">{{ cand.trade_count > 0 ? `${cand.win_rate.toFixed(0)}%` : '--' }}</td>
                      <td class="num">
                        {{ cand.oos_trade_count > 0 ? `${cand.oos_win_rate.toFixed(0)}%` : '--' }}
                      </td>
                      <td class="num">{{ cand.trade_count > 0 ? fmtRatio(cand.profit_factor) : '--' }}</td>
                      <td class="num" :class="cand.total_return_pct > 0 ? 'up' : cand.total_return_pct < 0 ? 'down' : ''">
                        {{ cand.trade_count > 0 ? formatSignedPct(cand.total_return_pct, 1) : '--' }}
                      </td>
                    </tr>
                  </tbody>
                </table>

                <div class="trades-list">
                  <div class="trades-hd">
                    {{ activeEval(row)?.strategy_name }} · 近 1 年模拟交易（{{ activeEval(row)?.trades.length ?? 0 }} 笔）
                  </div>
                  <div v-if="!activeEval(row)?.trades.length" class="trades-empty">
                    近 1 年未触发该策略买点
                  </div>
                  <div
                    v-for="(t, idx) in [...(activeEval(row)?.trades ?? [])].reverse().slice(0, 8)"
                    :key="`${t.entry_date}-${idx}`"
                    class="trade-item tabular-nums"
                  >
                    <span class="t-tag" :class="t.is_oos ? 'is-oos' : ''">
                      {{ t.is_oos ? '样本外' : '样本内' }}
                    </span>
                    <span class="t-dates">
                      {{ t.entry_date.slice(5) }}→{{ t.exit_date.slice(5) }}
                    </span>
                    <span class="t-reason">{{ exitReasonLabel(t.exit_reason) }}</span>
                    <span class="t-pnl" :class="t.return_pct >= 0 ? 'up' : 'down'">
                      {{ formatSignedPct(t.return_pct, 1) }}
                    </span>
                  </div>
                </div>
              </div>
            </article>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>

  <MobileStrategyGuideSheet :open="guideOpen" @close="guideOpen = false" />
  <MobilePositionSheet
    :open="Boolean(posTarget)"
    :target="posTarget"
    @close="posTarget = null"
    @saved="handlePositionSaved"
  />
</template>

<style scoped>
.st-backdrop {
  position: fixed;
  inset: 0;
  z-index: 310;
  background: rgba(0, 0, 0, 0.56);
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
}
.st-sheet {
  background: var(--color-surface-0);
  border-top: 1px solid var(--color-border-1);
  border-radius: 16px 16px 0 0;
  height: 92dvh;
  max-height: 92dvh;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  box-shadow: var(--shadow-md);
}
.sheet-handle {
  width: 36px;
  height: 4px;
  border-radius: 2px;
  background: var(--color-border-1);
  margin: 7px auto 2px;
  flex-shrink: 0;
}
.st-header {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 4px 12px 8px;
  border-bottom: 1px solid var(--color-border-0);
}
.st-header-left {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
}
.st-title {
  margin: 0;
  font-size: 16px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.st-sub {
  font-size: 11px;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
}
.st-header-actions {
  display: flex;
  align-items: center;
  gap: 6px;
}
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
.st-icon-btn:disabled {
  opacity: 0.5;
}
.regime-strip {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 12px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
  overflow-x: auto;
  scrollbar-width: none;
}
.regime-strip::-webkit-scrollbar {
  display: none;
}
.regime-label {
  flex-shrink: 0;
  font-size: 11px;
  color: var(--color-text-tertiary);
}
.regime-chip {
  flex-shrink: 0;
  font-size: 11px;
  padding: 2px 7px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}
.regime-chip.reg-bullish {
  background: var(--color-up-bg);
  color: var(--color-up);
}
.regime-chip.reg-bearish {
  background: var(--color-down-bg);
  color: var(--color-down);
}
.filter-bar {
  flex-shrink: 0;
  display: flex;
  gap: 6px;
  padding: 8px 12px;
  overflow-x: auto;
  scrollbar-width: none;
  border-bottom: 1px solid var(--color-border-0);
}
.filter-bar::-webkit-scrollbar {
  display: none;
}
.f-tab {
  flex: 0 0 auto;
  padding: 4px 10px;
  border-radius: var(--radius-full);
  border: none;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 12px;
  white-space: nowrap;
  cursor: pointer;
}
.f-tab.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}
.st-error {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 7px 12px;
  background: var(--color-error-bg);
  color: var(--color-error);
  font-size: 12px;
}
.retry-btn {
  border: 1px solid var(--color-error-border);
  background: transparent;
  color: inherit;
  border-radius: var(--radius-sm);
  padding: 2px 8px;
  font-size: 11px;
}
.st-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 10px 12px calc(16px + env(safe-area-inset-bottom, 0px));
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.st-empty {
  text-align: center;
  padding: 44px 20px;
  font-size: 13px;
  color: var(--color-text-secondary);
}
.trend-line {
  margin: 0 0 6px;
  font-size: 11px;
  color: var(--color-text-secondary);
  line-height: 1.4;
}
.stock-card {
  padding: 11px 12px;
  border-radius: var(--radius-md);
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  display: flex;
  flex-direction: column;
  gap: 7px;
}
.card-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.card-id {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.c-name {
  font-size: 14.5px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.c-code {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
.conf-pill {
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 3px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}
.conf-pill.conf-high {
  background: var(--color-up-bg);
  color: var(--color-up);
}
.conf-pill.conf-medium {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}
.card-quote {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  font-family: var(--font-mono);
}
.c-price {
  font-size: 14px;
  font-weight: 700;
}
.c-pct {
  font-size: 12px;
}
.card-signal-row {
  display: flex;
  align-items: center;
  gap: 7px;
  flex-wrap: wrap;
}
.sig-pill {
  padding: 2px 7px;
  border-radius: var(--radius-sm);
  font-size: 11px;
  font-weight: 600;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
}
.sig-pill.sig-buy {
  background: var(--color-up);
  color: #ffffff;
}
.sig-pill.sig-watch {
  background: var(--color-warning-bg);
  color: var(--color-warning);
}
.sig-pill.sig-sell,
.sig-pill.sig-stop {
  background: var(--color-down);
  color: #ffffff;
}
.sig-pill.sig-hold {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}
.best-name {
  font-size: 11.5px;
  color: var(--color-text-secondary);
}
.pos-pnl {
  margin-left: auto;
  font-size: 11.5px;
  font-weight: 600;
  font-family: var(--font-mono);
}
.card-reason {
  margin: 0;
  font-size: 12px;
  line-height: 1.45;
  color: var(--color-text-secondary);
}
.metrics-grid {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 6px;
  padding: 6px 8px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
}
.m-cell {
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.m-lbl {
  font-size: 10px;
  color: var(--color-text-tertiary);
}
.m-val {
  font-size: 11.5px;
  font-weight: 600;
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}
.m-val em {
  font-style: normal;
}
.card-actions {
  display: flex;
  gap: 6px;
}
.act-btn {
  flex: 1;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  height: 30px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-0);
  color: var(--color-text-secondary);
  font-size: 11.5px;
  font-weight: 500;
  cursor: pointer;
}
.act-btn.act-primary {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}
.act-btn.act-pos {
  border-color: var(--color-warning);
  color: var(--color-warning);
}
.expand-box {
  margin-top: 2px;
  padding-top: 8px;
  border-top: 1px dashed var(--color-border-0);
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.mini-tbl {
  width: 100%;
  border-collapse: collapse;
  font-size: 11px;
}
.mini-tbl th {
  text-align: left;
  padding: 4px;
  color: var(--color-text-tertiary);
  font-weight: 500;
  border-bottom: 1px solid var(--color-border-0);
}
.mini-tbl td {
  padding: 5px 4px;
  border-bottom: 1px solid var(--color-border-0);
  color: var(--color-text-primary);
}
.mini-tbl th.num,
.mini-tbl td.num {
  text-align: right;
  font-family: var(--font-mono);
}
.mini-tbl tbody tr {
  cursor: pointer;
}
.mini-tbl tbody tr.viewing td {
  background: var(--color-accent-dim);
}
.best-badge {
  margin-left: 3px;
  padding: 0 3px;
  border-radius: 3px;
  background: var(--color-accent);
  color: #fff;
  font-size: 9.5px;
}
.trades-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.trades-hd {
  font-size: 11px;
  font-weight: 600;
  color: var(--color-text-secondary);
}
.trades-empty {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}
.trade-item {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 11.5px;
  padding: 3px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-0);
}
.t-tag {
  font-size: 10px;
  padding: 0 4px;
  border-radius: 3px;
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
}
.t-tag.is-oos {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}
.t-dates {
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}
.t-reason {
  color: var(--color-text-secondary);
}
.t-pnl {
  margin-left: auto;
  font-family: var(--font-mono);
  font-weight: 600;
}
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
.spinning {
  animation: spin 0.9s linear infinite;
}
@keyframes spin {
  to { transform: rotate(360deg); }
}
.drawer-fade-enter-active,
.drawer-fade-leave-active {
  transition: opacity 180ms ease;
}
.drawer-fade-enter-active .st-sheet,
.drawer-fade-leave-active .st-sheet {
  transition: transform 200ms ease;
}
.drawer-fade-enter-from,
.drawer-fade-leave-to {
  opacity: 0;
}
.drawer-fade-enter-from .st-sheet,
.drawer-fade-leave-to .st-sheet {
  transform: translateY(100%);
}
</style>
