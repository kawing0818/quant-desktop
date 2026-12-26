<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import {
  AlertTriangle,
  ArrowRight,
  Check,
  CheckCircle2,
  ChevronRight,
  Clock,
  Copy,
  ExternalLink,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  SkipForward,
  SlidersHorizontal,
  Sparkles,
  XCircle,
} from '@lucide/vue';
import type {
  V14Config,
  V14DashboardResponse,
  V14HistoryResponse,
  V14LedgerEntry,
  V14StockCandidate,
  V14Tier,
} from '@/types';
import {
  buildV14HoldingsRows,
  eastmoneyNoticeUrl,
  estimateV14OrderFee,
  formatSignedPct,
  formatV14CapitalCompact,
  formatYuan,
  pctToneClass,
  resolveV14ExecutionDate,
  summarizeV14Orders,
  V14_CAPITAL_PRESETS,
  V14_TIER_OPTIONS,
  v14PlanStatusMeta,
  v14TierMeta,
} from '@/utils/strategyFormat';
import { mobileApi } from './api';
import MobileSheet from './MobileSheet.vue';

const props = defineProps<{
  active: boolean;
}>();

const emit = defineEmits<{
  mutated: [];
  'open-stock': [target: { code: string; market: string }];
}>();

type MobileStrategySub = 'today' | 'ledger' | 'history';
const subTab = ref<MobileStrategySub>('today');
const detailMode = ref<'stocks' | 'etfs'>('stocks');

const dashboard = ref<V14DashboardResponse | null>(null);
const history = ref<V14HistoryResponse | null>(null);
const loading = ref(false);
const historyLoading = ref(false);
const syncing = ref(false);
const mutating = ref(false);
const errorMsg = ref('');
const toastMsg = ref('');
const copiedCode = ref<string | null>(null);
let toastTimer: ReturnType<typeof setTimeout> | null = null;
let copyTimer: ReturnType<typeof setTimeout> | null = null;
let syncPollTimer: ReturnType<typeof setTimeout> | null = null;

// Sheets state
const configSheetOpen = ref(false);
const diagStock = ref<V14StockCandidate | null>(null);
const resetSheetOpen = ref(false);
const execSheetOpen = ref(false);

// Config draft state
const draftTier = ref<V14Tier>('d5_dom60');
const draftCapital = ref<number>(100000);
const draftEx688 = ref<boolean>(true);
const draft30m = ref<boolean>(true);
const configCapErr = ref('');

// Execution check-in rows
interface MobileFillRow {
  checked: boolean;
  order_id: string;
  action: 'buy' | 'sell';
  engine: 'stock' | 'parking_bond' | 'all_weather_etf';
  tranche_id?: string | null;
  code: string;
  name: string;
  shares: number;
  price: number;
  note: string;
}
const fillRows = ref<MobileFillRow[]>([]);
const syncWatchAfterExec = ref(true);

function showToast(msg: string) {
  if (toastTimer) clearTimeout(toastTimer);
  toastMsg.value = msg;
  toastTimer = setTimeout(() => {
    toastMsg.value = '';
    toastTimer = null;
  }, 2400);
}

const config = computed<V14Config>(() =>
  dashboard.value?.user_state.config ?? {
    tier: 'd5_dom60',
    total_capital: 100000,
    exclude_star_688: true,
    exclude_bj: true,
    enable_intraday_30m: true,
    start_date: null,
  },
);

const snapshot = computed(() => dashboard.value?.snapshot ?? null);
const syncProgress = computed(() => dashboard.value?.progress ?? null);
const thermo = computed(() => snapshot.value?.thermometer ?? null);
const plan = computed(() => dashboard.value?.action_plan ?? null);
const userState = computed(() => dashboard.value?.user_state ?? null);
const planMeta = computed(() => (plan.value ? v14PlanStatusMeta(plan.value.status) : null));
const tierMeta = computed(() => v14TierMeta(config.value.tier));

const hasPendingAction = computed(() => {
  const p = plan.value;
  if (!p) return false;
  return p.status !== 'rest' && (p.orders.length > 0 || p.risk_alerts.length > 0);
});

const sellOrders = computed(() => (plan.value?.orders ?? []).filter((o) => o.action === 'sell'));
const buyOrders = computed(() => (plan.value?.orders ?? []).filter((o) => o.action === 'buy'));
const orderSummary = computed(() => summarizeV14Orders(plan.value?.orders));

const heldCodeSet = computed(() => {
  const s = new Set<string>();
  for (const tr of userState.value?.tranches ?? []) {
    for (const h of tr.holdings) s.add(h.code);
  }
  return s;
});

const topStocks = computed(() => {
  const s = snapshot.value;
  if (!s) return [];
  return (config.value.exclude_star_688 ? s.top_no688 : s.top_all).slice(0, 15);
});

const etfItems = computed(() => {
  if (plan.value && plan.value.etf_allocations.length > 0) return plan.value.etf_allocations;
  const s = snapshot.value;
  if (!s) return [];
  const raw = tierMeta.value.domesticOnly ? s.etf_dom6 : s.etf_g10;
  return raw.map((e) => ({
    code: e.code,
    name: e.name,
    category: e.category,
    price: e.price,
    trending: e.trending,
    above_ma20: e.above_ma20,
    r20_pct: e.r20_pct,
    vol20_pct: e.vol20_pct,
    target_weight: e.target_weight,
    target_amount: 0,
    target_shares: 0,
    current_shares: 0,
    current_amount: 0,
  }));
});

// ── Ledger derived metrics ──
const holdingRows = computed(() => buildV14HoldingsRows(userState.value, snapshot.value));

const totalCapital = computed(() => Math.max(1, config.value.total_capital));
const stockValue = computed(() =>
  plan.value
    ? plan.value.stock_market_value
    : holdingRows.value.filter((r) => r.engine === 'stock').reduce((s, r) => s + r.marketValue, 0),
);
const etfValue = computed(() =>
  plan.value
    ? plan.value.etf_market_value
    : holdingRows.value
        .filter((r) => r.engine === 'all_weather_etf')
        .reduce((s, r) => s + r.marketValue, 0),
);
const bondValue = computed(() =>
  plan.value
    ? plan.value.parking_market_value
    : holdingRows.value
        .filter((r) => r.engine === 'parking_bond')
        .reduce((s, r) => s + r.marketValue, 0),
);
const cashValue = computed(() => Math.max(0, userState.value?.cash_balance ?? 0));
const totalAsset = computed(() =>
  plan.value
    ? plan.value.total_market_value
    : stockValue.value + etfValue.value + bondValue.value + cashValue.value,
);
const totalReturnYuan = computed(() => totalAsset.value - totalCapital.value);
const totalReturnPct = computed(() => (totalReturnYuan.value / totalCapital.value) * 100);

const allocSegments = computed(() => {
  const denom = Math.max(1, totalAsset.value);
  return [
    { key: 'stock', label: 'A股', pct: (stockValue.value / denom) * 100, cls: 'seg-stock' },
    { key: 'etf', label: 'ETF', pct: (etfValue.value / denom) * 100, cls: 'seg-etf' },
    { key: 'bond', label: '国债', pct: (bondValue.value / denom) * 100, cls: 'seg-bond' },
    { key: 'cash', label: '现金', pct: (cashValue.value / denom) * 100, cls: 'seg-cash' },
  ];
});

const ledgerNavPath = computed(() => {
  const pts = userState.value?.nav_history ?? [];
  if (pts.length < 2) return '';
  const vals = pts.map((p) => p.nav);
  const min = Math.min(1, ...vals);
  const max = Math.max(1, ...vals);
  const span = Math.max(0.02, max - min);
  return pts
    .map((p, i) => {
      const x = 6 + (i / (pts.length - 1)) * 308;
      const y = 10 + (1 - (p.nav - min) / span) * 68;
      return `${i === 0 ? 'M' : 'L'}${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join('');
});

// ── History SVG Geometry (with HS300 benchmark comparison) ──
const historyBounds = computed(() => {
  const nav = history.value?.selected.nav ?? [];
  const hs300 = history.value?.benchmarks?.hs300 ?? [];
  const all = [...nav, ...hs300].filter((v) => Number.isFinite(v));
  if (all.length === 0) return { min: 0.8, max: 1.5 };
  const min = Math.min(...all);
  const max = Math.max(...all);
  const pad = Math.max(0.06, (max - min) * 0.08);
  return { min: Math.max(0.3, min - pad), max: max + pad };
});

function buildHistPath(series: readonly number[]): string {
  if (series.length < 2) return '';
  const { min, max } = historyBounds.value;
  const span = Math.max(0.05, max - min);
  return series
    .map((v, i) => {
      const x = 6 + (i / (series.length - 1)) * 308;
      const y = 8 + (1 - (v - min) / span) * 104;
      return `${i === 0 ? 'M' : 'L'}${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join('');
}

const historyPath = computed(() => buildHistPath(history.value?.selected.nav ?? []));
const historyAreaPath = computed(() => {
  if (!historyPath.value) return '';
  return `${historyPath.value}L314,114L6,114Z`;
});
const historyHs300Path = computed(() => buildHistPath(history.value?.benchmarks?.hs300 ?? []));

const annualMaxAbs = computed(() => {
  const rows = history.value?.selected.annual_returns ?? [];
  return Math.max(15, ...rows.map(([, v]) => Math.abs(v)));
});

const historySummaries = computed(() =>
  (history.value?.all_summaries ?? []).filter(
    (s) => s.exclude_688 === config.value.exclude_star_688,
  ),
);

const draftSummaryByTier = computed(() => {
  const m = new Map<string, { cagr: number; dd: number }>();
  for (const s of history.value?.all_summaries ?? []) {
    if (s.exclude_688 === draftEx688.value) {
      m.set(s.tier, { cagr: s.cagr_pct, dd: s.max_dd_pct });
    }
  }
  return m;
});

const execTotals = computed(() => {
  let count = 0;
  let sell = 0;
  let buy = 0;
  for (const f of fillRows.value) {
    if (!f.checked || f.shares <= 0 || f.price <= 0) continue;
    count += 1;
    if (f.action === 'sell') sell += f.shares * f.price;
    else buy += f.shares * f.price;
  }
  return { count, sell, buy };
});

// ── Stock Diagnosis helpers ──
const diagShields = computed(() => {
  const s = diagStock.value?.shields;
  if (!s) return [];
  return [
    { label: '非ST/无退市警示', ok: s.non_st },
    { label: '扣非净利润为正', ok: s.profit_positive },
    { label: '经营现金流健康', ok: s.ocf_healthy },
    { label: '无预亏/首亏预告', ok: s.no_bad_forecast },
    { label: '30日无大额解禁', ok: s.no_major_unlock_30d },
    { label: '无大额高管减持', ok: s.no_heavy_insider_sell },
  ];
});

const diagFactors = computed(() => {
  const f = diagStock.value?.factors;
  if (!f) return [];
  return [
    { label: '冷门流动性溢价', pct: Math.round(f.amihud_cold_pct) },
    { label: '隔夜聪明钱吸筹', pct: Math.round(f.overnight_smart_pct) },
    { label: '行业防拥挤度', pct: Math.round(f.industry_anti_crowd_pct) },
    { label: '行业隔夜动量', pct: Math.round(f.industry_overnight_pct) },
  ];
});

// ── Actions ──
function stopSyncPoll() {
  if (syncPollTimer !== null) {
    clearTimeout(syncPollTimer);
    syncPollTimer = null;
  }
}

function scheduleSyncPoll() {
  stopSyncPoll();
  if (!props.active || !syncing.value) return;
  syncPollTimer = setTimeout(() => {
    syncPollTimer = null;
    void loadDashboard(true);
  }, 2500);
}

async function loadDashboard(silent = false) {
  if (!silent) {
    loading.value = true;
    errorMsg.value = '';
  }
  try {
    const wasSyncing = syncing.value;
    const res = await mobileApi.fetchV14Dashboard();
    dashboard.value = res;
    syncing.value = res.syncing;
    if (res.syncing) {
      scheduleSyncPoll();
    } else {
      stopSyncPoll();
      if (res.progress?.stage === 'error' && res.progress.message) {
        errorMsg.value = res.progress.message;
      } else if (wasSyncing && res.snapshot) {
        showToast(`云端策略快照已更新（截至 ${res.snapshot.as_of_date.slice(5)}）`);
        emit('mutated');
      }
    }
  } catch (e) {
    if (!silent) {
      errorMsg.value = e instanceof Error ? e.message : '加载策略数据失败';
    }
  } finally {
    if (!silent) {
      loading.value = false;
    }
  }
}

async function loadHistory(tier?: V14Tier, ex688?: boolean) {
  historyLoading.value = true;
  try {
    history.value = await mobileApi.fetchV14History(
      tier ?? config.value.tier,
      ex688 ?? config.value.exclude_star_688,
    );
  } catch {
    // non-fatal
  } finally {
    historyLoading.value = false;
  }
}

async function handleTriggerSync() {
  if (syncing.value) return;
  syncing.value = true;
  errorMsg.value = '';
  try {
    await mobileApi.triggerV14Sync();
    showToast('已触发云端计算，正在实时跟踪进度…');
    scheduleSyncPoll();
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '触发同步失败';
    syncing.value = false;
    stopSyncPoll();
  }
}

function openConfigSheet() {
  draftTier.value = config.value.tier;
  draftCapital.value = Math.max(10000, Math.round(config.value.total_capital || 100000));
  draftEx688.value = config.value.exclude_star_688;
  draft30m.value = config.value.enable_intraday_30m;
  configCapErr.value = '';
  configSheetOpen.value = true;
  if (!history.value) {
    void loadHistory();
  }
}

async function saveConfigDraft() {
  const cap = Math.round(Number(draftCapital.value));
  if (!Number.isFinite(cap) || cap < 10000) {
    configCapErr.value = '总本金至少为 10,000 元';
    return;
  }
  configCapErr.value = '';
  await patchConfig({
    tier: draftTier.value,
    total_capital: cap,
    exclude_star_688: draftEx688.value,
    exclude_bj: true,
    enable_intraday_30m: draft30m.value,
  });
  configSheetOpen.value = false;
  showToast(`已切换为 ${v14TierMeta(draftTier.value).title} ${v14TierMeta(draftTier.value).code}`);
}

async function patchConfig(patch: Partial<V14Config>) {
  if (mutating.value) return;
  mutating.value = true;
  errorMsg.value = '';
  try {
    const next: V14Config = { ...config.value, ...patch };
    const res = await mobileApi.updateV14Config(next);
    if (dashboard.value) {
      dashboard.value = {
        ...dashboard.value,
        user_state: res.user_state,
        action_plan: res.action_plan,
      };
    }
    emit('mutated');
    if (subTab.value === 'history' || history.value) {
      void loadHistory(next.tier, next.exclude_star_688);
    }
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '更新策略配置失败';
  } finally {
    mutating.value = false;
  }
}

async function handleSkip(code: string, name: string) {
  const date = plan.value?.as_of_date ?? snapshot.value?.as_of_date;
  if (!date || mutating.value) return;
  mutating.value = true;
  try {
    const res = await mobileApi.skipV14Candidate(date, code);
    if (dashboard.value) {
      dashboard.value = {
        ...dashboard.value,
        user_state: res.user_state,
        action_plan: res.action_plan,
      };
    }
    showToast(`已跳过 ${name}，已递补下一顺位`);
    emit('mutated');
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '换备选失败';
  } finally {
    mutating.value = false;
  }
}

function openExecSheet() {
  const p = plan.value;
  if (!p || p.orders.length === 0) return;
  fillRows.value = p.orders.map((o) => ({
    checked: true,
    order_id: o.order_id,
    action: o.action,
    engine: o.engine,
    tranche_id: o.tranche_id ?? null,
    code: o.code,
    name: o.name,
    shares: o.shares,
    price: Number(o.ref_price.toFixed(3)),
    note: o.reason,
  }));
  execSheetOpen.value = true;
}

async function submitExec() {
  const date = resolveV14ExecutionDate(plan.value?.as_of_date ?? snapshot.value?.as_of_date);
  if (!date || mutating.value) return;
  const chosen = fillRows.value.filter((r) => r.checked && r.shares > 0 && r.price > 0);
  if (chosen.length === 0) {
    errorMsg.value = '请至少勾选一笔有效成交';
    return;
  }
  mutating.value = true;
  try {
    const entries: V14LedgerEntry[] = chosen.map((f) => {
      const amount = f.shares * f.price;
      return {
        id: `${date}-${f.order_id}-${Math.random().toString(36).slice(2, 6)}`,
        date,
        action: f.action,
        engine: f.engine,
        tranche_id: f.tranche_id ?? null,
        code: f.code,
        name: f.name,
        shares: Math.round(f.shares),
        price: f.price,
        amount,
        fee: estimateV14OrderFee(f.engine, f.action, amount),
        note: f.note,
      };
    });
    const res = await mobileApi.executeV14Orders(date, entries, syncWatchAfterExec.value);
    if (dashboard.value) {
      dashboard.value = {
        ...dashboard.value,
        user_state: res.user_state,
        action_plan: res.action_plan,
      };
    }
    execSheetOpen.value = false;
    showToast(`已记入 ${entries.length} 笔成交并同步桌面端`);
    emit('mutated');
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '打卡失败';
  } finally {
    mutating.value = false;
  }
}

async function confirmResetLedger() {
  if (mutating.value) return;
  mutating.value = true;
  try {
    await mobileApi.resetV14Ledger();
    resetSheetOpen.value = false;
    await loadDashboard();
    showToast('已重置实盘账本');
    emit('mutated');
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '重置失败';
  } finally {
    mutating.value = false;
  }
}

async function copyCode(code: string) {
  const digits = code.replace(/^(sh|sz|bj)/i, '');
  try {
    await navigator.clipboard.writeText(digits);
    copiedCode.value = code;
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copiedCode.value = null;
      copyTimer = null;
    }, 1400);
  } catch {
    showToast(`代码：${digits}`);
  }
}

function engineLabel(engine: string, trancheId?: string | null): string {
  if (engine === 'stock') return `${trancheId ?? ''}仓`;
  return engine === 'parking_bond' ? '国债' : 'ETF';
}

watch(
  () => props.active,
  (isActive) => {
    if (isActive) {
      void loadDashboard();
      if (subTab.value === 'history' && !history.value) {
        void loadHistory();
      }
    } else {
      stopSyncPoll();
    }
  },
);

watch(subTab, (t) => {
  if (t === 'history' && !history.value) {
    void loadHistory();
  }
});

onMounted(() => {
  if (props.active) {
    void loadDashboard();
  }
});

onUnmounted(() => {
  stopSyncPoll();
  if (toastTimer) clearTimeout(toastTimer);
  if (copyTimer) clearTimeout(copyTimer);
});
</script>

<template>
  <div class="ms-wrap">
    <!-- ── Clean Single-Row Top Bar ── -->
    <div class="ms-topbar">
      <div class="qd-seg" role="tablist" aria-label="策略视图">
        <button
          type="button"
          role="tab"
          class="qd-seg-btn ms-seg-btn"
          :class="{ active: subTab === 'today' }"
          :aria-selected="subTab === 'today'"
          @click="subTab = 'today'"
        >
          <span>指令</span>
          <span v-if="hasPendingAction" class="seg-dot" aria-hidden="true" />
        </button>
        <button
          type="button"
          role="tab"
          class="qd-seg-btn ms-seg-btn"
          :class="{ active: subTab === 'ledger' }"
          :aria-selected="subTab === 'ledger'"
          @click="subTab = 'ledger'"
        >
          账本
        </button>
        <button
          type="button"
          role="tab"
          class="qd-seg-btn ms-seg-btn"
          :class="{ active: subTab === 'history' }"
          :aria-selected="subTab === 'history'"
          @click="subTab = 'history'"
        >
          回测
        </button>
      </div>

      <div class="ms-top-right">
        <button
          type="button"
          class="ms-cfg-pill tabular-nums"
          aria-label="修改策略方案与参数"
          @click="openConfigSheet"
        >
          <SlidersHorizontal :size="11" aria-hidden="true" />
          <span>{{ tierMeta.title }} · {{ formatV14CapitalCompact(config.total_capital) }}</span>
        </button>

        <button
          type="button"
          class="ms-ico-btn"
          :disabled="loading || syncing"
          aria-label="刷新策略数据"
          @click="loadDashboard()"
        >
          <RefreshCw :size="13" :class="{ 'is-spinning': loading || syncing }" aria-hidden="true" />
        </button>
      </div>
    </div>

    <div v-if="errorMsg" class="ms-toast err" role="alert">{{ errorMsg }}</div>
    <div v-else-if="toastMsg" class="ms-toast ok" role="status">{{ toastMsg }}</div>

    <!-- ── Scrollable Stage ── -->
    <div class="ms-scroll">
      <!-- ════════ SUB 1: 今日指令 ════════ -->
      <template v-if="subTab === 'today'">
        <div v-if="loading && !dashboard" class="ms-empty">正在加载策略快照…</div>

        <section v-else-if="!snapshot" class="ms-card ms-onboard">
          <span class="ob-pill">V14 双核全天候</span>
          <h3>今日策略快照尚未生成</h3>
          <p>服务端每个交易日 15:25 自动预计算，桌面端生成后也会自动同步至云端；你也可以立即手动触发云端计算。</p>
          <div v-if="syncing" class="ob-progress tabular-nums" role="status">
            <span>{{ syncProgress?.message || '正在拉取全市场数据并计算打分…' }}</span>
            <span v-if="syncProgress && syncProgress.total > 0" class="ob-progress-pct">
              {{ Math.min(100, Math.round((syncProgress.done / syncProgress.total) * 100)) }}%
            </span>
          </div>
          <button type="button" class="ob-cfg-row" @click="openConfigSheet">
            <span>当前方案：{{ tierMeta.title }} {{ tierMeta.code }} · {{ formatV14CapitalCompact(config.total_capital) }}</span>
            <ChevronRight :size="14" aria-hidden="true" />
          </button>
          <div class="ob-btns">
            <button type="button" class="m-primary-btn full" :disabled="syncing" @click="handleTriggerSync">
              {{ syncing ? '云端计算中…' : '立即触发云端计算' }}
            </button>
            <button type="button" class="m-ghost-btn full" @click="subTab = 'history'">
              先看 6 年历史回测
            </button>
          </div>
        </section>

        <template v-else-if="thermo && plan">
          <!-- 1. Decision Hero + Thermometer -->
          <section class="ms-card hero-card" :class="`tone-${planMeta?.tone ?? 'ok'}`">
            <div class="hero-top">
              <span class="st-badge" :class="`st-${planMeta?.tone ?? 'ok'}`">{{ planMeta?.badge }}</span>
              <span class="hero-win">
                <Clock :size="11" aria-hidden="true" />
                {{ plan.execution_window.split('（')[0] }}
              </span>
              <span class="hero-date tabular-nums">{{ snapshot.as_of_date.slice(5) }}</span>
            </div>

            <h2 class="hero-h">{{ plan.headline }}</h2>
            <p class="hero-sub">{{ plan.subline }}</p>

            <!-- Compact 6-Tier Thermometer -->
            <div class="m-thermo tabular-nums">
              <div class="mt-head">
                <span class="mt-lbl">大盘温度计</span>
                <strong class="mt-val" :class="thermo.tone">
                  {{ thermo.score }}分 · {{ thermo.regime_label }} · 股仓 {{ thermo.target_equity_pct }}%
                </strong>
              </div>
              <div class="mt-track">
                <div class="mt-pin" :style="{ left: `${Math.max(3, Math.min(97, thermo.score))}%` }" />
              </div>
              <div class="mt-foot">
                <span>{{ thermo.cap_mode_desc }}</span>
                <span>站上MA20 {{ thermo.breadth_ma20_pct.toFixed(0) }}%</span>
              </div>
            </div>
          </section>

          <!-- 2. Urgent Risk Alerts -->
          <section v-if="plan.risk_alerts.length > 0" class="ms-card alert-card">
            <div class="al-head">
              <AlertTriangle :size="14" aria-hidden="true" />
              <span>持仓突发排雷告警</span>
            </div>
            <div v-for="al in plan.risk_alerts" :key="al.code" class="al-item">
              <strong>{{ al.tranche_id }}仓 · {{ al.name }} ({{ al.code }})</strong>
              <span>{{ al.reasons.join(' · ') }}</span>
            </div>
          </section>

          <!-- 3. Today's Action Orders -->
          <section v-if="plan.orders.length > 0" class="ms-card">
            <div class="sec-head">
              <h3>今日操作单（先卖后买）</h3>
              <div class="ord-sum-chips tabular-nums">
                <span v-if="orderSummary.sellCount > 0" class="os-chip sell">卖{{ orderSummary.sellCount }}</span>
                <span v-if="orderSummary.buyCount > 0" class="os-chip buy">买{{ orderSummary.buyCount }}</span>
              </div>
            </div>

            <div v-if="sellOrders.length > 0" class="ord-step-block">
              <div class="ord-step-lbl sell">第一步 · 卖出回笼 {{ formatYuan(orderSummary.sellTotal) }}</div>
              <div class="ord-list tabular-nums">
                <div v-for="ord in sellOrders" :key="ord.order_id" class="m-ord-row">
                  <div class="m-ord-l">
                    <div class="m-ord-top">
                      <span class="side-tag sell">卖</span>
                      <span class="eng-tag">{{ engineLabel(ord.engine, ord.tranche_id) }}</span>
                      <strong class="m-ord-name">{{ ord.name }}</strong>
                      <span class="code-sub">{{ ord.code }}</span>
                      <button
                        type="button"
                        class="copy-ico-btn"
                        aria-label="复制代码"
                        @click="copyCode(ord.code)"
                      >
                        <Check v-if="copiedCode === ord.code" :size="11" class="down" />
                        <Copy v-else :size="11" />
                      </button>
                    </div>
                    <div class="m-ord-meta">
                      <b>{{ ord.shares }}股</b> × ¥{{ ord.ref_price.toFixed(2) }} ≈ {{ formatYuan(ord.est_amount) }}
                    </div>
                    <div class="m-ord-reason">{{ ord.reason }}</div>
                  </div>
                </div>
              </div>
            </div>

            <div v-if="buyOrders.length > 0" class="ord-step-block">
              <div class="ord-step-lbl buy">
                {{ sellOrders.length > 0 ? '第二步 · 买入配置' : '买入目标配置' }} {{ formatYuan(orderSummary.buyTotal) }}
              </div>
              <div class="ord-list tabular-nums">
                <div v-for="ord in buyOrders" :key="ord.order_id" class="m-ord-row">
                  <div class="m-ord-l">
                    <div class="m-ord-top">
                      <span class="side-tag buy">买</span>
                      <span class="eng-tag">{{ engineLabel(ord.engine, ord.tranche_id) }}</span>
                      <strong class="m-ord-name">{{ ord.name }}</strong>
                      <span class="code-sub">{{ ord.code }}</span>
                      <button
                        type="button"
                        class="copy-ico-btn"
                        aria-label="复制代码"
                        @click="copyCode(ord.code)"
                      >
                        <Check v-if="copiedCode === ord.code" :size="11" class="down" />
                        <Copy v-else :size="11" />
                      </button>
                    </div>
                    <div class="m-ord-meta">
                      <b>{{ ord.shares }}股</b> × ¥{{ ord.ref_price.toFixed(2) }} ≈ {{ formatYuan(ord.est_amount) }}
                    </div>
                    <div class="m-ord-reason">{{ ord.reason }}</div>
                  </div>
                  <div class="m-ord-r">
                    <a
                      v-if="ord.engine === 'stock'"
                      :href="eastmoneyNoticeUrl(ord.code)"
                      target="_blank"
                      rel="noopener noreferrer"
                      class="ord-act-btn"
                    >
                      <ExternalLink :size="11" aria-hidden="true" />
                      <span>公告</span>
                    </a>
                    <button
                      v-if="ord.can_substitute"
                      type="button"
                      class="ord-act-btn"
                      :disabled="mutating"
                      @click="handleSkip(ord.code, ord.name)"
                    >
                      <SkipForward :size="11" aria-hidden="true" />
                      <span>换备选</span>
                    </button>
                  </div>
                </div>
              </div>
            </div>

            <button type="button" class="m-primary-btn full" @click="openExecSheet">
              <CheckCircle2 :size="15" aria-hidden="true" />
              <span>我已按单成交 · 打卡记账</span>
            </button>
          </section>

          <section v-else class="ms-card rest-card">
            <CheckCircle2 :size="16" class="down" aria-hidden="true" />
            <div class="rest-copy">
              <strong>今日无需操作</strong>
              <span>{{ plan.next_action_hint }}</span>
            </div>
          </section>

          <!-- 4. 4-Tranche Staggered Status -->
          <section class="ms-card">
            <div class="sec-head">
              <h3>四分仓错峰节拍</h3>
              <span class="muted-xs tabular-nums">
                股仓 {{ plan.current_equity_pct.toFixed(0) }}% / 目标 {{ plan.target_equity_pct.toFixed(0) }}%
              </span>
            </div>
            <div class="tr-grid tabular-nums">
              <div v-for="tr in plan.tranche_statuses" :key="tr.id" class="tr-box" :class="{ due: tr.is_due }">
                <div class="tr-t">{{ tr.id }}仓</div>
                <div class="tr-s" :class="{ due: tr.is_due }">
                  {{ tr.is_due ? '今日到期' : `剩${tr.days_remaining}日` }}
                </div>
                <div class="tr-v">{{ tr.holding_count }}只</div>
              </div>
            </div>
          </section>

          <!-- 5. Switchable Market Details (Stock Pool / All-Weather ETF) -->
          <section class="ms-card">
            <div class="sec-head">
              <div class="qd-seg" role="tablist">
                <button
                  type="button"
                  role="tab"
                  class="qd-seg-btn"
                  :class="{ active: detailMode === 'stocks' }"
                  @click="detailMode = 'stocks'"
                >
                  选股池 Top {{ topStocks.length }}
                </button>
                <button
                  type="button"
                  role="tab"
                  class="qd-seg-btn"
                  :class="{ active: detailMode === 'etfs' }"
                  @click="detailMode = 'etfs'"
                >
                  全天候 ETF
                </button>
              </div>
              <span class="muted-xs">
                {{ detailMode === 'stocks' ? '点行看体检' : `泊债 ${snapshot.bond_etf.code}` }}
              </span>
            </div>

            <div v-if="detailMode === 'stocks'" class="mini-list tabular-nums">
              <button
                v-for="c in topStocks"
                :key="c.code"
                type="button"
                class="pool-tap-row"
                @click="diagStock = c"
              >
                <span class="rk">#{{ c.rank }}</span>
                <div class="nm-col">
                  <div class="nm-line">
                    <strong>{{ c.name }}</strong>
                    <small>{{ c.code }}</small>
                    <span v-if="heldCodeSet.has(c.code)" class="held-mini">持</span>
                  </div>
                  <div class="nm-sub">{{ c.industry || '--' }} · {{ c.fmc_yi.toFixed(0) }}亿</div>
                </div>
                <div class="px-col">
                  <strong>{{ c.price.toFixed(2) }}</strong>
                  <span :class="pctToneClass(c.r5_pct)">5日 {{ formatSignedPct(c.r5_pct, 1) }}</span>
                </div>
                <ChevronRight :size="13" class="row-chev" aria-hidden="true" />
              </button>
            </div>

            <div v-else class="etf-m-list tabular-nums">
              <div v-for="e in etfItems" :key="e.code" class="etf-m-row">
                <div class="etf-m-top">
                  <span class="tdot" :class="e.trending ? 'on' : 'off'" />
                  <strong class="etf-m-name">{{ e.name }}</strong>
                  <span class="code-sub">{{ e.code }}</span>
                  <span :class="pctToneClass(e.r20_pct)" class="etf-m-r20">
                    20日 {{ formatSignedPct(e.r20_pct, 1) }}
                  </span>
                  <strong class="etf-m-wt">{{ (e.target_weight * 100).toFixed(0) }}%</strong>
                </div>
                <div class="etf-m-bar">
                  <div class="etf-m-fill" :style="{ width: `${Math.min(100, e.target_weight * 100)}%` }" />
                </div>
              </div>
              <div class="bond-m-foot">
                <span>避风港 · {{ snapshot.bond_etf.name }} ({{ snapshot.bond_etf.code }})</span>
                <span :class="pctToneClass(snapshot.bond_etf.r20_pct)">
                  20日 {{ formatSignedPct(snapshot.bond_etf.r20_pct, 2) }}
                </span>
              </div>
            </div>
          </section>
        </template>
      </template>

      <!-- ════════ SUB 2: 实盘账本 ════════ -->
      <template v-else-if="subTab === 'ledger' && userState">
        <!-- Asset Summary + Allocation Bar -->
        <section class="ms-card tabular-nums">
          <div class="ledger-hero">
            <div class="lh-main">
              <span class="lh-lbl">实盘账本总资产</span>
              <strong class="lh-val">{{ formatYuan(totalAsset) }}</strong>
            </div>
            <div class="lh-pnl">
              <span class="lh-lbl">累计盈亏</span>
              <strong :class="pctToneClass(totalReturnPct)">
                {{ formatSignedPct(totalReturnPct, 2) }}
              </strong>
              <small :class="pctToneClass(totalReturnYuan)">
                {{ totalReturnYuan >= 0 ? '+' : '' }}{{ formatYuan(totalReturnYuan) }}
              </small>
            </div>
          </div>

          <div class="m-alloc-bar">
            <span
              v-for="seg in allocSegments"
              :key="seg.key"
              v-show="seg.pct > 0.4"
              :class="seg.cls"
              :style="{ width: `${seg.pct}%` }"
            />
          </div>
          <div class="m-alloc-legs">
            <span v-for="seg in allocSegments" :key="seg.key" class="m-leg">
              <i :class="seg.cls" />{{ seg.label }} {{ seg.pct.toFixed(0) }}%
            </span>
          </div>
        </section>

        <!-- Real NAV Mini Curve -->
        <section v-if="(userState.nav_history?.length ?? 0) >= 2" class="ms-card">
          <div class="sec-head">
            <h3>实盘净值曲线</h3>
            <span class="muted-xs tabular-nums">{{ userState.nav_history.length }} 次记录</span>
          </div>
          <svg viewBox="0 0 320 88" class="m-nav-svg" preserveAspectRatio="none">
            <path :d="ledgerNavPath" fill="none" stroke="var(--color-up)" stroke-width="2" />
          </svg>
        </section>

        <!-- Current Holdings (Full visibility on Mobile!) -->
        <section class="ms-card">
          <div class="sec-head">
            <h3>当前实盘持仓（{{ holdingRows.length }} 只）</h3>
            <button type="button" class="ord-act-btn danger" :disabled="mutating" @click="resetSheetOpen = true">
              <RotateCcw :size="11" aria-hidden="true" />
              <span>重置</span>
            </button>
          </div>
          <div v-if="holdingRows.length === 0" class="ms-empty-sm">
            <p>暂无持仓，在「指令」页按单成交打卡后自动记入。</p>
            <button type="button" class="inline-jump-btn" @click="subTab = 'today'">
              <span>去查看今日指令</span>
              <ArrowRight :size="12" aria-hidden="true" />
            </button>
          </div>
          <div v-else class="mini-list tabular-nums">
            <button
              v-for="h in holdingRows"
              :key="`${h.group}-${h.code}`"
              type="button"
              class="hold-row"
              @click="emit('open-stock', { code: h.code, market: 'CN' })"
            >
              <div class="hold-l">
                <div class="hold-top">
                  <span class="eng-tag">{{ h.group }}</span>
                  <strong>{{ h.name }}</strong>
                  <small>{{ h.code }}</small>
                </div>
                <div class="hold-sub">
                  {{ h.shares }}股 · 成本 {{ h.costPrice.toFixed(2) }} / 现 {{ h.refPrice.toFixed(2) }}
                </div>
              </div>
              <div class="hold-r">
                <strong>{{ formatYuan(h.marketValue) }}</strong>
                <span class="hold-pnl qd-pct-pill" :class="pctToneClass(h.pnlPct)">
                  {{ formatSignedPct(h.pnlPct, 1) }}
                </span>
              </div>
            </button>
          </div>
        </section>

        <!-- Execution Ledger -->
        <section class="ms-card">
          <div class="sec-head">
            <h3>成交流水（{{ userState.ledger.length }} 笔）</h3>
            <span class="muted-xs">双端自动同步</span>
          </div>
          <div v-if="userState.ledger.length === 0" class="ms-empty-sm">暂无打卡成交记录</div>
          <div v-else class="mini-list tabular-nums">
            <div v-for="e in userState.ledger.slice(0, 40)" :key="e.id" class="ledger-row">
              <span class="side-tag" :class="e.action">{{ e.action === 'buy' ? '买' : '卖' }}</span>
              <div class="nm-col">
                <div class="nm-line">
                  <strong>{{ e.name }}</strong>
                  <small>{{ e.date.slice(5) }}</small>
                </div>
                <div class="nm-sub">{{ engineLabel(e.engine, e.tranche_id) }} · {{ e.shares }}股 @ ¥{{ e.price.toFixed(2) }}</div>
              </div>
              <strong class="ledger-amt">{{ formatYuan(e.amount) }}</strong>
            </div>
          </div>
        </section>
      </template>

      <!-- ════════ SUB 3: 6 年回测 ════════ -->
      <template v-else-if="subTab === 'history'">
        <div v-if="historyLoading && !history" class="ms-empty">正在载入 6 年历史回测…</div>
        <template v-else-if="history">
          <button type="button" class="ms-scope-bar tabular-nums" @click="openConfigSheet">
            <span>{{ history.period_start }} ~ {{ history.period_end }} · {{ config.exclude_star_688 ? '不含688' : '含688' }}</span>
            <span class="scope-edit">调整方案 ›</span>
          </button>

          <section class="ms-card kpi-2col tabular-nums">
            <div class="mkpi highlight">
              <span>10 万 6 年终值</span>
              <strong class="up">{{ history.selected.final_wan.toFixed(1) }} 万</strong>
            </div>
            <div class="mkpi">
              <span>复合年化</span>
              <strong class="up">+{{ history.selected.cagr_pct.toFixed(1) }}%</strong>
            </div>
            <div class="mkpi">
              <span>6 年最大回撤</span>
              <strong class="down">{{ history.selected.max_dd_pct.toFixed(1) }}%</strong>
            </div>
            <div class="mkpi">
              <span>卡玛 / 夏普</span>
              <strong>{{ history.selected.calmar.toFixed(2) }} / {{ history.selected.sharpe.toFixed(2) }}</strong>
            </div>
          </section>

          <section class="ms-card">
            <div class="sec-head">
              <h3>6 年净值走势（{{ tierMeta.title }} {{ tierMeta.code }}）</h3>
              <div class="m-chart-leg">
                <span><i class="leg-v14" />策略</span>
                <span><i class="leg-hs300" />沪深300</span>
              </div>
            </div>
            <svg viewBox="0 0 320 120" class="m-hist-svg" preserveAspectRatio="none">
              <defs>
                <linearGradient id="mV14HistFill" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stop-color="var(--color-up)" stop-opacity="0.22" />
                  <stop offset="100%" stop-color="var(--color-up)" stop-opacity="0.01" />
                </linearGradient>
              </defs>
              <path :d="historyAreaPath" fill="url(#mV14HistFill)" />
              <path :d="historyHs300Path" fill="none" stroke="var(--color-text-tertiary)" stroke-width="1.2" stroke-dasharray="3 3" />
              <path :d="historyPath" fill="none" stroke="var(--color-up)" stroke-width="2" />
            </svg>
            <div class="m-annual-list tabular-nums">
              <div v-for="[yr, val] in history.selected.annual_returns" :key="yr" class="m-ann-row">
                <span class="m-ann-yr">{{ yr }}</span>
                <div class="m-ann-track">
                  <div
                    class="m-ann-fill"
                    :class="val >= 0 ? 'up-fill' : 'down-fill'"
                    :style="{ width: `${Math.max(5, (Math.abs(val) / annualMaxAbs) * 100)}%` }"
                  />
                </div>
                <strong class="m-ann-val" :class="pctToneClass(val)">{{ formatSignedPct(val, 1) }}</strong>
              </div>
            </div>
          </section>

          <section class="ms-card">
            <div class="sec-head">
              <h3>6 大方案对比（点击切换）</h3>
              <span class="muted-xs">{{ config.exclude_star_688 ? '不含688' : '含688' }}</span>
            </div>
            <div class="mini-list tabular-nums">
              <button
                v-for="s in historySummaries"
                :key="s.key"
                type="button"
                class="tier-cmp-row"
                :class="{ active: s.tier === config.tier }"
                @click="patchConfig({ tier: s.tier as V14Tier })"
              >
                <span class="nm">{{ v14TierMeta(s.tier as V14Tier).shortLabel }}</span>
                <span class="up bold">{{ s.final_wan.toFixed(1) }}万</span>
                <span class="up">+{{ s.cagr_pct.toFixed(1) }}%</span>
                <span class="down">{{ s.max_dd_pct.toFixed(1) }}%</span>
              </button>
            </div>
          </section>
        </template>
      </template>
    </div>

    <!-- ════════ SHEET 1: 策略方案与参数配置 ════════ -->
    <MobileSheet
      :open="configSheetOpen"
      label="策略方案与参数"
      :z-index="380"
      :closable="!mutating"
      @close="configSheetOpen = false"
    >
      <template #header>
        <div class="sec-head">
          <h3>策略方案与参数</h3>
          <button type="button" class="ord-act-btn" :disabled="mutating" @click="configSheetOpen = false">
            关闭
          </button>
        </div>
      </template>

      <div class="cfg-sheet-body">
        <div class="cfg-label">配置方案</div>
        <div class="m-tier-grid">
          <button
            v-for="t in V14_TIER_OPTIONS"
            :key="t.key"
            type="button"
            class="m-tier-card"
            :class="{ active: draftTier === t.key }"
            @click="draftTier = t.key"
          >
            <div class="mtc-top">
              <strong>{{ t.title }}</strong>
              <span class="mtc-code">{{ t.code }}</span>
              <Sparkles v-if="t.recommended" :size="11" class="up" aria-hidden="true" />
            </div>
            <span class="mtc-split">{{ t.split }}</span>
            <span v-if="draftSummaryByTier.get(t.key)" class="mtc-stat tabular-nums">
              <b class="up">+{{ draftSummaryByTier.get(t.key)!.cagr.toFixed(0) }}%</b>
              ·
              <b class="down">{{ draftSummaryByTier.get(t.key)!.dd.toFixed(0) }}%</b>
            </span>
          </button>
        </div>

        <div class="cfg-label">策略总本金</div>
        <div class="m-cap-presets tabular-nums">
          <button
            v-for="p in V14_CAPITAL_PRESETS"
            :key="p"
            type="button"
            class="m-cap-btn"
            :class="{ active: Math.round(draftCapital) === p }"
            @click="draftCapital = p; configCapErr = ''"
          >
            {{ formatV14CapitalCompact(p) }}
          </button>
        </div>
        <label class="m-cap-input-row tabular-nums">
          <span>自定义 ¥</span>
          <input v-model.number="draftCapital" type="number" min="10000" step="10000" />
          <span>元</span>
        </label>
        <p v-if="configCapErr" class="cfg-err">{{ configCapErr }}</p>

        <div class="cfg-label">交易权限与精排</div>
        <div class="m-tog-list">
          <button type="button" class="m-tog-row" @click="draftEx688 = !draftEx688">
            <div>
              <strong>排除科创板 (688)</strong>
              <small>未开通科创板权限时开启</small>
            </div>
            <span class="m-sw" :class="{ on: draftEx688 }"><i /></span>
          </button>
          <div class="m-tog-row is-readonly">
            <div>
              <strong>北交所与 ST/*ST 标的</strong>
              <small>底层引擎默认强制排除</small>
            </div>
            <span class="muted-xs">已强制排除</span>
          </div>
          <button type="button" class="m-tog-row" @click="draft30m = !draft30m">
            <div>
              <strong>30m 聪明钱精排</strong>
              <small>结合尾盘资金流二次精排</small>
            </div>
            <span class="m-sw" :class="{ on: draft30m }"><i /></span>
          </button>
        </div>

        <button type="button" class="m-primary-btn full" :disabled="mutating" @click="saveConfigDraft">
          {{ mutating ? '保存中…' : '保存配置并同步' }}
        </button>
      </div>
    </MobileSheet>

    <!-- ════════ SHEET 2: 白盒排雷体检 ════════ -->
    <MobileSheet
      :open="Boolean(diagStock)"
      :label="diagStock ? `${diagStock.name} 排雷体检` : '白盒体检'"
      :z-index="380"
      @close="diagStock = null"
    >
      <template v-if="diagStock" #header>
        <div class="sec-head">
          <div class="diag-m-head">
            <span class="diag-m-rk tabular-nums">#{{ diagStock.rank }}</span>
            <h3>{{ diagStock.name }}</h3>
            <span class="code-sub">{{ diagStock.code }}</span>
          </div>
          <button type="button" class="ord-act-btn" @click="diagStock = null">关闭</button>
        </div>
      </template>

      <div v-if="diagStock" class="diag-m-body tabular-nums">
        <div class="diag-m-kpis">
          <div><span>现价</span><strong>{{ diagStock.price.toFixed(2) }}</strong></div>
          <div><span>市值</span><strong>{{ diagStock.fmc_yi.toFixed(0) }}亿</strong></div>
          <div><span>5日</span><strong :class="pctToneClass(diagStock.r5_pct)">{{ formatSignedPct(diagStock.r5_pct, 1) }}</strong></div>
          <div><span>综合分</span><strong class="accent">{{ diagStock.score.toFixed(2) }}</strong></div>
        </div>

        <div class="diag-m-sec">
          <div class="diag-m-lbl"><ShieldCheck :size="13" aria-hidden="true" /> 6 道排雷盾</div>
          <div class="m-shield-grid">
            <div v-for="sh in diagShields" :key="sh.label" class="m-sh-pill" :class="sh.ok ? 'ok' : 'bad'">
              <CheckCircle2 v-if="sh.ok" :size="12" aria-hidden="true" />
              <XCircle v-else :size="12" aria-hidden="true" />
              <span>{{ sh.label }}</span>
            </div>
          </div>
        </div>

        <div class="diag-m-sec">
          <div class="diag-m-lbl">核心因子分位</div>
          <div class="m-fb-list">
            <div v-for="f in diagFactors" :key="f.label" class="m-fb-row">
              <span>{{ f.label }}</span>
              <div class="m-fb-track"><div class="m-fb-fill" :style="{ width: `${Math.min(100, Math.max(0, f.pct))}%` }" /></div>
              <strong>{{ f.pct }}%</strong>
            </div>
          </div>
          <div
            v-if="diagStock.factors.chain_working_cap_pct != null || diagStock.factors.buyback_pct > 0 || diagStock.factors.holder_chg_pct != null"
            class="muted-xs"
            style="display: flex; flex-wrap: wrap; gap: 8px; margin-top: 6px;"
          >
            <span v-if="diagStock.factors.chain_working_cap_pct != null">
              产业链占款 {{ formatSignedPct(diagStock.factors.chain_working_cap_pct, 1) }}
            </span>
            <span v-if="diagStock.factors.buyback_pct > 0">
              回购 {{ diagStock.factors.buyback_pct.toFixed(2) }}%
            </span>
            <span v-if="diagStock.factors.holder_chg_pct != null">
              股东户数 {{ formatSignedPct(diagStock.factors.holder_chg_pct, 1) }}
            </span>
          </div>
        </div>

        <a
          :href="eastmoneyNoticeUrl(diagStock.code)"
          target="_blank"
          rel="noopener noreferrer"
          class="m-ghost-btn full"
        >
          <ExternalLink :size="13" aria-hidden="true" />
          <span>查看东财个股公告</span>
        </a>
      </div>
    </MobileSheet>

    <!-- ════════ SHEET 3: 确认成交打卡 ════════ -->
    <MobileSheet
      :open="execSheetOpen"
      label="确认成交打卡"
      :z-index="380"
      :closable="!mutating"
      @close="execSheetOpen = false"
    >
      <template #header>
        <div class="sec-head">
          <h3>确认真实成交打卡</h3>
          <button type="button" class="ord-act-btn" :disabled="mutating" @click="execSheetOpen = false">
            取消
          </button>
        </div>
      </template>

      <div class="m-exec-sum tabular-nums">
        <span>已选 <b>{{ execTotals.count }}</b> 笔</span>
        <span v-if="execTotals.sell > 0" class="down">卖 {{ formatYuan(execTotals.sell) }}</span>
        <span v-if="execTotals.buy > 0" class="up">买 {{ formatYuan(execTotals.buy) }}</span>
      </div>

      <div class="m-fill-list tabular-nums">
        <div v-for="f in fillRows" :key="f.order_id" class="m-fill-row">
          <input v-model="f.checked" type="checkbox" />
          <span class="side-tag" :class="f.action">{{ f.action === 'buy' ? '买' : '卖' }}</span>
          <span class="m-fill-name">{{ f.name }}</span>
          <input v-model.number="f.shares" type="number" step="100" class="m-fill-inp" aria-label="股数" />
          <input v-model.number="f.price" type="number" step="0.01" class="m-fill-inp" aria-label="价格" />
        </div>
      </div>

      <label class="m-sync-chk">
        <input v-model="syncWatchAfterExec" type="checkbox" />
        <span>同步至「V14策略持仓」自选组与成本线</span>
      </label>

      <button
        type="button"
        class="m-primary-btn full"
        :disabled="mutating || execTotals.count === 0"
        @click="submitExec"
      >
        {{ mutating ? '写入中…' : `确认写入 ${execTotals.count} 笔成交` }}
      </button>
    </MobileSheet>

    <!-- ════════ SHEET 4: 重置账本确认 ════════ -->
    <MobileSheet
      :open="resetSheetOpen"
      label="重置实盘账本"
      :z-index="390"
      :closable="!mutating"
      @close="resetSheetOpen = false"
    >
      <template #header>
        <div class="sec-head">
          <h3>重置 V14 实盘账本？</h3>
          <button type="button" class="ord-act-btn" :disabled="mutating" @click="resetSheetOpen = false">
            取消
          </button>
        </div>
      </template>
      <p class="reset-desc">
        将清空当前所有分仓持仓、ETF 持仓、净值记录与成交流水，现金恢复为当前总本金（配置方案保留），且同步清空云端账本。此操作不可撤销。
      </p>
      <div class="reset-btns">
        <button type="button" class="m-ghost-btn full" :disabled="mutating" @click="resetSheetOpen = false">
          暂不重置
        </button>
        <button type="button" class="m-danger-btn full" :disabled="mutating" @click="confirmResetLedger">
          {{ mutating ? '重置中…' : '确认重置账本' }}
        </button>
      </div>
    </MobileSheet>
  </div>
</template>

<style scoped>
.ms-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-0);
}

/* ── Single-Row Clean Top Bar ── */
.ms-topbar {
  flex-shrink: 0;
  height: 48px;
  padding: 0 12px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.ms-seg-btn {
  position: relative;
  gap: 4px;
  padding: 5px 11px;
  font-size: 13.5px;
}
.seg-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-up);
}

.ms-top-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.ms-cfg-pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 32px;
  padding: 0 10px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
  max-width: 168px;
  overflow: hidden;
  text-overflow: ellipsis;
  cursor: pointer;
}

.ms-ico-btn {
  width: 32px;
  height: 32px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  cursor: pointer;
}

.ms-toast {
  margin: 8px 12px 0;
  padding: 8px 12px;
  border-radius: 8px;
  font-size: 13px;
  font-weight: 500;
}
.ms-toast.err { background: var(--color-error-bg); color: var(--color-error); }
.ms-toast.ok { background: var(--color-down-bg); color: var(--color-down); }

.ms-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior-y: contain;
  -webkit-overflow-scrolling: touch;
  padding: 12px 12px 22px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.ms-card {
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 13px;
  padding: 14px 15px;
  box-shadow: var(--shadow-sm);
  display: flex;
  flex-direction: column;
  gap: 11px;
}

.ms-empty { padding: 48px 16px; text-align: center; color: var(--color-text-tertiary); font-size: 14.5px; }
.ms-empty-sm {
  padding: 18px 8px;
  text-align: center;
  color: var(--color-text-tertiary);
  font-size: 13.5px;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 9px;
}
.ms-empty-sm p { margin: 0; }
.inline-jump-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 34px;
  padding: 0 14px;
  border-radius: 8px;
  border: 1px solid var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 13.5px;
  font-weight: 600;
  cursor: pointer;
}

/* Onboarding */
.ms-onboard { text-align: center; align-items: center; padding: 24px 16px; gap: 12px; }
.ob-pill {
  padding: 3px 11px;
  border-radius: 99px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 12px;
  font-weight: 600;
}
.ms-onboard h3 { margin: 0; font-size: 18px; font-weight: 700; }
.ms-onboard p { margin: 0; font-size: 13.5px; color: var(--color-text-secondary); line-height: 1.55; }
.ob-cfg-row {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 11px 13px;
  border-radius: 9px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 13.5px;
  font-weight: 500;
  cursor: pointer;
}
.ob-btns { width: 100%; display: flex; flex-direction: column; gap: 9px; }
.ob-progress {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 9px 12px;
  border-radius: 9px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 13px;
  text-align: left;
  line-height: 1.4;
}
.ob-progress-pct {
  flex-shrink: 0;
  font-family: var(--font-mono);
  font-weight: 700;
}

/* Hero */
.hero-card { border-left: 3px solid var(--color-down); }
.hero-card.tone-info { border-left-color: var(--color-accent); }
.hero-card.tone-warn { border-left-color: var(--color-warning); }
.hero-card.tone-danger { border-left-color: var(--color-error); }

.hero-top { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; }
.st-badge { padding: 3px 9px; border-radius: 6px; font-size: 12px; font-weight: 700; }
.st-ok { background: var(--color-down-bg); color: var(--color-down); }
.st-warn { background: var(--color-warning-bg); color: var(--color-warning); }
.st-danger { background: var(--color-error-bg); color: var(--color-error); }
.st-info { background: var(--color-accent-dim); color: var(--color-accent); }
.hero-win { display: inline-flex; align-items: center; gap: 4px; font-size: 12.5px; color: var(--color-text-secondary); }
.hero-date { margin-left: auto; font-size: 12.5px; color: var(--color-text-tertiary); font-family: var(--font-mono); }
.hero-h { margin: 0; font-size: 18px; font-weight: 700; line-height: 1.3; color: var(--color-text-primary); }
.hero-sub { margin: 0; font-size: 13.5px; color: var(--color-text-secondary); line-height: 1.5; }

.m-thermo {
  padding: 11px 12px;
  border-radius: 10px;
  background: var(--color-surface-2);
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.mt-head { display: flex; justify-content: space-between; align-items: baseline; gap: 6px; font-size: 13px; }
.mt-lbl { color: var(--color-text-tertiary); }
.mt-val.bull, .mt-val.ice { color: var(--color-up); }
.mt-val.defense { color: var(--color-down); }
.mt-val.warm, .mt-val.neutral { color: var(--color-warning); }
.mt-track {
  position: relative;
  height: 8px;
  border-radius: 99px;
  background: linear-gradient(90deg, var(--color-down), var(--color-warning), var(--color-up));
}
.mt-pin {
  position: absolute;
  top: -3px;
  width: 6px;
  height: 14px;
  border-radius: 3px;
  background: var(--color-text-primary);
  transform: translateX(-50%);
}
.mt-foot {
  display: flex;
  justify-content: space-between;
  gap: 6px;
  font-size: 12px;
  color: var(--color-text-tertiary);
}

/* Alerts */
.alert-card { background: var(--color-error-bg); border-color: var(--color-error-border); }
.al-head { display: flex; align-items: center; gap: 6px; color: var(--color-error); font-size: 14px; font-weight: 700; }
.al-item { display: flex; flex-direction: column; gap: 3px; font-size: 13.5px; color: var(--color-error); }

/* Orders */
.sec-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.sec-head h3 { margin: 0; font-size: 15.5px; font-weight: 700; color: var(--color-text-primary); }
.muted-xs { font-size: 12.5px; color: var(--color-text-tertiary); }

.ord-sum-chips { display: inline-flex; gap: 5px; }
.os-chip { padding: 2px 7px; border-radius: 5px; font-size: 12.5px; font-weight: 700; font-family: var(--font-mono); }
.os-chip.sell { background: var(--color-down-bg); color: var(--color-down); }
.os-chip.buy { background: var(--color-up-bg); color: var(--color-up); }

.ord-step-block { display: flex; flex-direction: column; gap: 7px; }
.ord-step-lbl { font-size: 13px; font-weight: 600; }
.ord-step-lbl.sell { color: var(--color-down); }
.ord-step-lbl.buy { color: var(--color-up); }

.ord-list { display: flex; flex-direction: column; gap: 8px; }
.m-ord-row {
  display: flex;
  justify-content: space-between;
  gap: 8px;
  padding: 11px 12px;
  border-radius: 10px;
  background: var(--color-surface-2);
}
.m-ord-l { display: flex; flex-direction: column; gap: 4px; min-width: 0; flex: 1; }
.m-ord-top { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
.m-ord-name { font-size: 15.5px; }
.m-ord-meta { font-size: 13.5px; font-family: var(--font-mono); color: var(--color-text-primary); }
.m-ord-reason { font-size: 12.5px; color: var(--color-text-secondary); line-height: 1.45; }
.m-ord-r { display: flex; flex-direction: column; gap: 6px; flex-shrink: 0; justify-content: center; }

.copy-ico-btn {
  width: 24px;
  height: 24px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--color-text-tertiary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}

.side-tag {
  padding: 2px 6px;
  border-radius: 4px;
  font-size: 12px;
  font-weight: 700;
}
.side-tag.buy { background: var(--color-up-bg); color: var(--color-up); }
.side-tag.sell { background: var(--color-down-bg); color: var(--color-down); }

.eng-tag {
  padding: 2px 6px;
  border-radius: 4px;
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 11.5px;
}

.ord-act-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  height: 30px;
  padding: 0 10px;
  border-radius: 7px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 12.5px;
  text-decoration: none;
  cursor: pointer;
}
.ord-act-btn.danger { color: var(--color-error); border-color: var(--color-error-border); }

.rest-card { flex-direction: row; align-items: center; gap: 11px; }
.rest-copy { display: flex; flex-direction: column; gap: 3px; font-size: 13.5px; color: var(--color-text-secondary); }
.rest-copy strong { font-size: 15px; color: var(--color-text-primary); }

/* 4-Tranche */
.tr-grid { display: grid; grid-template-columns: repeat(4, 1fr); gap: 7px; }
.tr-box {
  padding: 9px 6px;
  border-radius: 9px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  text-align: center;
  display: flex;
  flex-direction: column;
  gap: 3px;
}
.tr-box.due { border-color: var(--color-warning-border); background: var(--color-warning-bg); }
.tr-t { font-size: 13px; font-weight: 700; }
.tr-s { font-size: 11.5px; color: var(--color-text-secondary); }
.tr-s.due { color: var(--color-warning); font-weight: 700; }
.tr-v { font-size: 11.5px; color: var(--color-text-tertiary); font-family: var(--font-mono); }

/* Market Details (Pool / ETF) */
.mini-list { display: flex; flex-direction: column; }
.pool-tap-row {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 2px;
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  background: transparent;
  color: inherit;
  text-align: left;
  cursor: pointer;
}
.pool-tap-row:last-child { border-bottom: none; }
.rk { width: 26px; font-family: var(--font-mono); font-size: 13px; color: var(--color-text-tertiary); }
.nm-col { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
.nm-line { display: flex; align-items: center; gap: 6px; font-size: 15px; }
.nm-line small { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-tertiary); }
.held-mini { padding: 1px 5px; border-radius: 4px; background: var(--color-accent-dim); color: var(--color-accent); font-size: 11px; font-weight: 700; }
.nm-sub { font-size: 12.5px; color: var(--color-text-tertiary); }
.px-col { display: flex; flex-direction: column; align-items: flex-end; gap: 2px; font-family: var(--font-mono); font-size: 14px; }
.px-col span { font-size: 12px; }
.row-chev { color: var(--color-text-tertiary); flex-shrink: 0; }

.etf-m-list { display: flex; flex-direction: column; gap: 11px; }
.etf-m-row { display: flex; flex-direction: column; gap: 6px; }
.etf-m-top { display: flex; align-items: center; gap: 7px; font-size: 13.5px; }
.tdot { width: 8px; height: 8px; border-radius: 50%; flex-shrink: 0; }
.tdot.on { background: var(--color-up); }
.tdot.off { background: var(--color-text-tertiary); opacity: 0.45; }
.etf-m-name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.etf-m-r20 { font-family: var(--font-mono); font-size: 12.5px; }
.etf-m-wt { font-family: var(--font-mono); min-width: 38px; text-align: right; }
.etf-m-bar { height: 6px; border-radius: 99px; background: var(--color-surface-2); overflow: hidden; }
.etf-m-fill { height: 100%; border-radius: 99px; background: var(--color-accent); }
.bond-m-foot {
  display: flex;
  justify-content: space-between;
  padding-top: 9px;
  border-top: 1px dashed var(--color-border-1);
  font-size: 13px;
  color: var(--color-text-secondary);
}

/* Ledger */
.ledger-hero { display: flex; justify-content: space-between; align-items: flex-start; gap: 10px; }
.lh-main, .lh-pnl { display: flex; flex-direction: column; gap: 4px; }
.lh-pnl { align-items: flex-end; }
.lh-lbl { font-size: 13px; color: var(--color-text-tertiary); }
.lh-val { font-family: var(--font-mono); font-size: 25px; font-weight: 700; line-height: 1.1; }
.lh-pnl strong { font-family: var(--font-mono); font-size: 18px; }
.lh-pnl small { font-family: var(--font-mono); font-size: 12.5px; }

.m-alloc-bar {
  display: flex;
  height: 8px;
  border-radius: 99px;
  overflow: hidden;
  gap: 2px;
  background: var(--color-surface-2);
}
.seg-stock { background: var(--color-up); }
.seg-etf { background: var(--color-accent); }
.seg-bond { background: var(--color-down); }
.seg-cash { background: var(--color-border-1); }

.m-alloc-legs { display: flex; flex-wrap: wrap; gap: 10px; font-size: 12.5px; color: var(--color-text-secondary); }
.m-leg { display: inline-flex; align-items: center; gap: 5px; }
.m-leg i { width: 8px; height: 8px; border-radius: 2px; display: inline-block; }

.m-nav-svg { width: 100%; height: 92px; display: block; }

.hold-row {
  width: 100%;
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
  padding: 11px 2px;
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  background: transparent;
  color: inherit;
  text-align: left;
  cursor: pointer;
}
.hold-row:last-child { border-bottom: none; }
.hold-l { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
.hold-top { display: flex; align-items: center; gap: 6px; font-size: 15px; }
.hold-top small { font-family: var(--font-mono); font-size: 12px; color: var(--color-text-tertiary); }
.hold-sub { font-family: var(--font-mono); font-size: 12.5px; color: var(--color-text-tertiary); }
.hold-r { display: flex; flex-direction: column; align-items: flex-end; gap: 4px; font-family: var(--font-mono); font-size: 14px; }
.hold-pnl { padding: 2px 7px; border-radius: 5px; font-size: 12.5px; font-weight: 700; }

.ledger-row {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 0;
  border-bottom: 1px solid var(--color-border-0);
}
.ledger-row:last-child { border-bottom: none; }
.ledger-amt { font-family: var(--font-mono); font-size: 14px; }

/* History */
.ms-scope-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 10px 13px;
  border-radius: 10px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 13px;
  cursor: pointer;
}
.scope-edit { color: var(--color-accent); font-weight: 600; }

.kpi-2col { display: grid; grid-template-columns: repeat(2, 1fr); gap: 9px; }
.mkpi {
  padding: 11px 12px;
  border-radius: 10px;
  background: var(--color-surface-2);
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.mkpi.highlight {
  background: linear-gradient(135deg, color-mix(in srgb, var(--color-up) 8%, var(--color-surface-2)), var(--color-surface-2));
}
.mkpi span { font-size: 12.5px; color: var(--color-text-tertiary); }
.mkpi strong { font-size: 19px; font-family: var(--font-mono); }

.m-chart-leg { display: inline-flex; gap: 9px; font-size: 12px; color: var(--color-text-tertiary); }
.m-chart-leg span { display: inline-flex; align-items: center; gap: 4px; }
.m-chart-leg i { width: 9px; height: 2px; display: inline-block; }
.leg-v14 { background: var(--color-up); }
.leg-hs300 { background: var(--color-text-tertiary); }

.m-hist-svg { width: 100%; height: 128px; display: block; }
.m-annual-list { display: flex; flex-direction: column; gap: 7px; }
.m-ann-row { display: grid; grid-template-columns: 42px 1fr 56px; align-items: center; gap: 8px; font-size: 13px; }
.m-ann-yr { font-family: var(--font-mono); color: var(--color-text-secondary); }
.m-ann-track { height: 9px; border-radius: 99px; background: var(--color-surface-2); overflow: hidden; }
.m-ann-fill { height: 100%; border-radius: 99px; }
.m-ann-fill.up-fill { background: var(--color-up); }
.m-ann-fill.down-fill { background: var(--color-down); }
.m-ann-val { text-align: right; font-family: var(--font-mono); }

.tier-cmp-row {
  width: 100%;
  display: grid;
  grid-template-columns: 1fr 56px 58px 56px;
  align-items: center;
  gap: 6px;
  padding: 10px;
  margin-bottom: 6px;
  border-radius: 9px;
  border: 1px solid transparent;
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 13.5px;
  font-family: var(--font-mono);
  text-align: right;
  cursor: pointer;
}
.tier-cmp-row:last-child { margin-bottom: 0; }
.tier-cmp-row .nm { text-align: left; font-family: var(--font-sans); font-weight: 600; }
.tier-cmp-row.active { border-color: var(--color-accent); background: var(--color-accent-dim); }

/* Config Sheet */
.cfg-sheet-body { display: flex; flex-direction: column; gap: 11px; max-height: 70vh; overflow-y: auto; }
.cfg-label { font-size: 13.5px; font-weight: 600; color: var(--color-text-secondary); margin-top: 2px; }
.m-tier-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
.m-tier-card {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
  padding: 10px 11px;
  border-radius: 9px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  text-align: left;
  cursor: pointer;
}
.m-tier-card.active { border-color: var(--color-accent); background: var(--color-accent-dim); }
.mtc-top { display: flex; align-items: center; gap: 5px; font-size: 14px; color: var(--color-text-primary); }
.mtc-code { font-family: var(--font-mono); font-size: 11.5px; color: var(--color-text-tertiary); }
.mtc-split { font-size: 12px; color: var(--color-text-secondary); }
.mtc-stat { font-size: 12px; color: var(--color-text-tertiary); font-family: var(--font-mono); }

.m-cap-presets { display: grid; grid-template-columns: repeat(4, 1fr); gap: 7px; }
.m-cap-btn {
  height: 36px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-family: var(--font-mono);
  font-size: 13.5px;
  font-weight: 600;
  cursor: pointer;
}
.m-cap-btn.active { border-color: var(--color-accent); background: var(--color-accent-dim); color: var(--color-accent); }

.m-cap-input-row {
  display: flex;
  align-items: center;
  gap: 6px;
  height: 42px;
  padding: 0 11px;
  border-radius: 8px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-0);
  font-size: 13.5px;
  color: var(--color-text-tertiary);
}
.m-cap-input-row input {
  flex: 1;
  min-width: 0;
  border: none;
  background: transparent;
  color: var(--color-text-primary);
  font-family: var(--font-mono);
  font-size: 15.5px;
  font-weight: 700;
  outline: none;
}
.cfg-err { margin: 0; font-size: 12.5px; color: var(--color-error); }

.m-tog-list { border-radius: 9px; border: 1px solid var(--color-border-0); overflow: hidden; background: var(--color-surface-2); }
.m-tog-row {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 11px 12px;
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  background: transparent;
  text-align: left;
  cursor: pointer;
}
.m-tog-row:last-child { border-bottom: none; }
.m-tog-row strong { display: block; font-size: 14px; color: var(--color-text-primary); }
.m-tog-row small { display: block; font-size: 12.5px; color: var(--color-text-tertiary); }
.m-sw {
  width: 40px;
  height: 22px;
  border-radius: 99px;
  background: var(--color-border-1);
  position: relative;
  flex-shrink: 0;
}
.m-sw.on { background: var(--color-accent); }
.m-sw i {
  position: absolute;
  top: 2px;
  left: 2px;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  background: #fff;
  transition: transform var(--transition-fast);
}
.m-sw.on i { transform: translateX(18px); }

/* Diag Sheet */
.diag-m-head { display: inline-flex; align-items: center; gap: 6px; }
.diag-m-rk { padding: 2px 7px; border-radius: 5px; background: var(--color-accent-dim); color: var(--color-accent); font-size: 13px; font-weight: 700; }
.diag-m-body { display: flex; flex-direction: column; gap: 13px; }
.diag-m-kpis {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 6px;
  padding: 10px;
  border-radius: 9px;
  background: var(--color-surface-2);
  text-align: center;
}
.diag-m-kpis span { display: block; font-size: 12px; color: var(--color-text-tertiary); }
.diag-m-kpis strong { font-size: 15px; font-family: var(--font-mono); }
.diag-m-sec { display: flex; flex-direction: column; gap: 8px; }
.diag-m-lbl { display: inline-flex; align-items: center; gap: 5px; font-size: 13.5px; font-weight: 600; color: var(--color-text-primary); }
.m-shield-grid { display: grid; grid-template-columns: repeat(2, 1fr); gap: 7px; }
.m-sh-pill { display: inline-flex; align-items: center; gap: 5px; padding: 7px 9px; border-radius: 8px; font-size: 12.5px; }
.m-sh-pill.ok { background: var(--color-down-bg); color: var(--color-down); }
.m-sh-pill.bad { background: var(--color-error-bg); color: var(--color-error); }
.m-fb-list { display: flex; flex-direction: column; gap: 8px; }
.m-fb-row { display: grid; grid-template-columns: 112px 1fr 38px; align-items: center; gap: 8px; font-size: 13px; color: var(--color-text-secondary); }
.m-fb-track { height: 7px; border-radius: 99px; background: var(--color-surface-2); overflow: hidden; }
.m-fb-fill { height: 100%; border-radius: 99px; background: var(--color-accent); }
.m-fb-row strong { text-align: right; color: var(--color-text-primary); font-family: var(--font-mono); }

/* Exec & Reset Sheets */
.m-exec-sum {
  display: flex;
  gap: 12px;
  padding: 9px 11px;
  border-radius: 8px;
  background: var(--color-surface-2);
  font-size: 13.5px;
  color: var(--color-text-secondary);
}
.m-exec-sum b { color: var(--color-text-primary); }
.m-fill-list { display: flex; flex-direction: column; gap: 8px; max-height: 240px; overflow-y: auto; }
.m-fill-row { display: flex; align-items: center; gap: 6px; font-size: 13.5px; }
.m-fill-name { flex: 1; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.m-fill-inp {
  width: 74px;
  height: 32px;
  padding: 0 7px;
  border-radius: 6px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-family: var(--font-mono);
  font-size: 13.5px;
}
.m-sync-chk { display: flex; align-items: center; gap: 7px; font-size: 13.5px; color: var(--color-text-secondary); }

.reset-desc { margin: 0; font-size: 14px; line-height: 1.55; color: var(--color-text-secondary); }
.reset-btns { display: grid; grid-template-columns: 1fr 1fr; gap: 9px; }

/* Buttons */
.m-primary-btn,
.m-ghost-btn,
.m-danger-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  height: 44px;
  padding: 0 16px;
  border-radius: 10px;
  font-size: 14.5px;
  font-weight: 600;
  text-decoration: none;
  cursor: pointer;
}
.m-primary-btn { border: none; background: var(--color-accent); color: #fff; }
.m-ghost-btn { border: 1px solid var(--color-border-1); background: var(--color-surface-2); color: var(--color-text-primary); }
.m-danger-btn { border: none; background: var(--color-danger-solid); color: var(--color-on-danger); }
.full { width: 100%; }
button:disabled { opacity: 0.55; cursor: not-allowed; }

.code-sub { font-size: 12px; color: var(--color-text-tertiary); font-family: var(--font-mono); }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.accent { color: var(--color-accent); }
.bold { font-weight: 700; }
</style>
