<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import { NDropdown, useMessage } from 'naive-ui';
import {
  AlertTriangle,
  ArrowRight,
  BookOpen,
  Check,
  CheckCircle2,
  ChevronDown,
  Clock,
  CloudDownload,
  Copy,
  ExternalLink,
  FolderSync,
  History,
  Layers,
  RefreshCw,
  Search,
  ShieldCheck,
  SkipForward,
  SlidersHorizontal,
} from '@lucide/vue';
import { useStrategyStore } from '@/stores/strategy';
import type {
  V14Config,
  V14LedgerEntry,
  V14StockCandidate,
  V14Tier,
} from '@/types';
import {
  eastmoneyNoticeUrl,
  formatSignedPct,
  formatYuan,
  pctToneClass,
  resolveV14ExecutionDate,
  summarizeV14Orders,
  v14ConfigSummaryText,
  v14PlanStatusMeta,
  v14TierMeta,
} from '@/utils/strategyFormat';
import { openExternal } from '@/utils/external';
import V14ConfigModal from './V14ConfigModal.vue';
import V14ExecCheckinModal from './V14ExecCheckinModal.vue';
import V14HistoryTab from './V14HistoryTab.vue';
import V14LedgerTab from './V14LedgerTab.vue';
import V14StockDiagModal from './V14StockDiagModal.vue';

const emit = defineEmits<{
  'open-stock': [target: { code: string; market: string; name?: string }];
}>();

const strategy = useStrategyStore();
const message = useMessage();

type SubTab = 'today' | 'ledger' | 'history';
type DetailPanel = 'stocks' | 'etfs';

const activeTab = ref<SubTab>('today');
const detailPanel = ref<DetailPanel>('stocks');
const poolFilter = ref<'top' | 'held'>('top');
const poolSearch = ref('');

const showConfigModal = ref(false);
const showExecModal = ref(false);
const inspectedStock = ref<V14StockCandidate | null>(null);

const savingConfig = ref(false);
const syncingWatchlist = ref(false);
const skippingCode = ref<string | null>(null);
const submittingExec = ref(false);
const copiedCode = ref<string | null>(null);
let copiedTimer: ReturnType<typeof setTimeout> | null = null;

const userState = computed(() => strategy.userState);
const config = computed<V14Config>(() =>
  userState.value?.config ?? {
    tier: 'd5_dom60',
    total_capital: 100000,
    exclude_star_688: true,
    exclude_bj: true,
    enable_intraday_30m: true,
    start_date: null,
  },
);

const snapshot = computed(() => strategy.snapshot);
const thermometer = computed(() => strategy.thermometer);
const actionPlan = computed(() => strategy.actionPlan);
const activeTierInfo = computed(() => v14TierMeta(config.value.tier));
const configSummary = computed(() => v14ConfigSummaryText(config.value));

const planMeta = computed(() =>
  actionPlan.value ? v14PlanStatusMeta(actionPlan.value.status) : null,
);

const sellOrders = computed(() =>
  (actionPlan.value?.orders ?? []).filter((o) => o.action === 'sell'),
);
const buyOrders = computed(() =>
  (actionPlan.value?.orders ?? []).filter((o) => o.action === 'buy'),
);
const orderSummary = computed(() => summarizeV14Orders(actionPlan.value?.orders));

const heldCodeSet = computed(() => {
  const s = new Set<string>();
  const st = userState.value;
  if (!st) return s;
  for (const tr of st.tranches) {
    for (const h of tr.holdings) s.add(h.code);
  }
  return s;
});

const rawCandidates = computed<V14StockCandidate[]>(() => {
  const snap = snapshot.value;
  if (!snap) return [];
  return config.value.exclude_star_688 ? snap.top_no688 : snap.top_all;
});

const candidates = computed<V14StockCandidate[]>(() => {
  const q = poolSearch.value.trim().toLowerCase();
  return rawCandidates.value.filter((c) => {
    if (poolFilter.value === 'held' && !heldCodeSet.value.has(c.code)) return false;
    if (!q) return true;
    return (
      c.code.toLowerCase().includes(q) ||
      c.name.toLowerCase().includes(q) ||
      c.industry.toLowerCase().includes(q)
    );
  });
});

const etfList = computed(() => {
  if (actionPlan.value && actionPlan.value.etf_allocations.length > 0) {
    return actionPlan.value.etf_allocations;
  }
  const snap = snapshot.value;
  if (!snap) return [];
  const raw = activeTierInfo.value.domesticOnly ? snap.etf_dom6 : snap.etf_g10;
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

const progressPct = computed(() => {
  const p = strategy.syncProgress;
  if (!p || !p.syncing) return 0;
  if (p.total <= 0) return 18;
  return Math.max(6, Math.min(100, Math.round((p.done / p.total) * 100)));
});

const syncMenuOptions = [
  { label: '优先同步云端快照（推荐 · 0.3秒）', key: 'cloud' },
  { label: '强制本机全市场重算（离线兜底）', key: 'local' },
];

onMounted(() => {
  if (!strategy.dashboard) {
    void strategy.fetchDashboard();
  }
  if (!strategy.history) {
    void strategy.fetchHistory(config.value.tier, config.value.exclude_star_688);
  }
});

watch(activeTab, (tab) => {
  if (tab === 'history' && !strategy.history) {
    void strategy.fetchHistory(config.value.tier, config.value.exclude_star_688);
  }
});

async function saveConfig(next: V14Config) {
  if (savingConfig.value) return;
  savingConfig.value = true;
  try {
    await strategy.updateConfig(next);
    showConfigModal.value = false;
    message.success(`已切换为 ${v14TierMeta(next.tier).title} ${v14TierMeta(next.tier).code}`);
  } catch (e) {
    message.error(String(e));
  } finally {
    savingConfig.value = false;
  }
}

async function handleSync(forceLocal: boolean) {
  await strategy.syncMarket(forceLocal);
  if (strategy.error) {
    message.error(strategy.error);
  } else {
    message.success(forceLocal ? '本地全市场 V14 重算完成' : '策略快照已更新至最新');
  }
}

function handleSyncMenuSelect(key: string) {
  void handleSync(key === 'local');
}

async function handleSkip(code: string, name: string) {
  const date = actionPlan.value?.as_of_date ?? snapshot.value?.as_of_date;
  if (!date || skippingCode.value) return;
  skippingCode.value = code;
  try {
    await strategy.skipCandidate(date, code);
    message.info(`已跳过 ${name}，已递补下一顺位候选股`);
  } catch (e) {
    message.error(`换备选失败: ${e}`);
  } finally {
    skippingCode.value = null;
  }
}

const executionDate = computed(() =>
  resolveV14ExecutionDate(actionPlan.value?.as_of_date ?? snapshot.value?.as_of_date),
);

async function handleSubmitExec(payload: { entries: V14LedgerEntry[]; syncWatchlist: boolean }) {
  const date = executionDate.value;
  if (!date || submittingExec.value) return;
  submittingExec.value = true;
  try {
    await strategy.recordExecutions(date, payload.entries, payload.syncWatchlist);
    showExecModal.value = false;
    message.success(`已记入 ${payload.entries.length} 笔成交并更新实盘账本`);
  } catch (e) {
    message.error(`打卡记账失败: ${e}`);
  } finally {
    submittingExec.value = false;
  }
}

async function handleSyncToWatchlist() {
  if (syncingWatchlist.value) return;
  syncingWatchlist.value = true;
  try {
    const n = await strategy.syncHoldingsToWatchlist();
    message.success(`已将 ${n} 只持仓同步至「V14策略持仓」自选分组`);
  } catch (e) {
    message.error(`同步自选失败: ${e}`);
  } finally {
    syncingWatchlist.value = false;
  }
}

async function handleResetLedger() {
  try {
    await strategy.resetLedger();
    message.success('已重置 V14 实盘账本');
  } catch (e) {
    message.error(`重置失败: ${e}`);
  }
}

async function openEastmoneyNotice(code: string) {
  try {
    await openExternal(eastmoneyNoticeUrl(code));
  } catch {
    window.open(eastmoneyNoticeUrl(code), '_blank', 'noopener,noreferrer');
  }
}

async function copyCode(code: string) {
  const clean = code.replace(/^(sh|sz|bj)/i, '');
  try {
    await navigator.clipboard.writeText(clean);
    copiedCode.value = code;
    if (copiedTimer) clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => {
      copiedCode.value = null;
      copiedTimer = null;
    }, 1400);
  } catch {
    message.info(`代码：${clean}`);
  }
}

async function handleHistoryTierSelect(tier: V14Tier) {
  await saveConfig({ ...config.value, tier });
  void strategy.fetchHistory(tier, config.value.exclude_star_688);
}

function engineBadgeLabel(engine: string, trancheId?: string | null): string {
  if (engine === 'stock') return `${trancheId ?? ''}仓`;
  return engine === 'parking_bond' ? '国债' : 'ETF';
}
</script>

<template>
  <div class="v14-shell">
    <!-- ── Clean Single-Row Top Bar ── -->
    <header class="v14-topbar">
      <div class="v14-topbar-inner">
        <div class="tb-left">
          <div class="qd-seg v14-nav-seg" role="tablist" aria-label="策略视图">
            <button
              type="button"
              role="tab"
              class="qd-seg-btn v14-nav-btn"
              :class="{ active: activeTab === 'today' }"
              :aria-selected="activeTab === 'today'"
              @click="activeTab = 'today'"
            >
              <Layers :size="13" aria-hidden="true" />
              <span>今日指令</span>
              <span v-if="strategy.hasPendingAction" class="nav-dot" aria-hidden="true" />
            </button>
            <button
              type="button"
              role="tab"
              class="qd-seg-btn v14-nav-btn"
              :class="{ active: activeTab === 'ledger' }"
              :aria-selected="activeTab === 'ledger'"
              @click="activeTab = 'ledger'"
            >
              <BookOpen :size="13" aria-hidden="true" />
              <span>实盘账本</span>
            </button>
            <button
              type="button"
              role="tab"
              class="qd-seg-btn v14-nav-btn"
              :class="{ active: activeTab === 'history' }"
              :aria-selected="activeTab === 'history'"
              @click="activeTab = 'history'"
            >
              <History :size="13" aria-hidden="true" />
              <span>历史回测</span>
            </button>
          </div>
        </div>

        <div class="tb-right">
          <span v-if="snapshot" class="snap-stamp tabular-nums" :title="`数据来源：${snapshot.source}`">
            {{ snapshot.as_of_date.slice(5) }} 更新 · {{ snapshot.universe_count }}股
          </span>

          <button
            type="button"
            class="cfg-trigger-pill tabular-nums"
            title="点击修改策略档位、本金与交易权限"
            @click="showConfigModal = true"
          >
            <SlidersHorizontal :size="12" aria-hidden="true" />
            <span>{{ configSummary }}</span>
            <ChevronDown :size="12" class="muted-ico" aria-hidden="true" />
          </button>

          <div class="sync-split">
            <button
              type="button"
              class="sync-main-btn"
              :class="{ primary: !snapshot }"
              :disabled="strategy.syncing"
              title="优先拉取云端 15:25 预计算结果，未登录时走本地增量同步"
              @click="handleSync(false)"
            >
              <CloudDownload v-if="!strategy.syncing && !snapshot" :size="13" aria-hidden="true" />
              <RefreshCw v-else :size="12" :class="{ 'is-spinning': strategy.syncing }" aria-hidden="true" />
              <span>{{ strategy.syncing ? '同步中' : snapshot ? '刷新' : '同步数据' }}</span>
            </button>
            <NDropdown trigger="click" :options="syncMenuOptions" @select="handleSyncMenuSelect">
              <button
                type="button"
                class="sync-more-btn"
                :class="{ primary: !snapshot }"
                :disabled="strategy.syncing"
                aria-label="更多同步选项"
                title="更多同步选项"
              >
                <ChevronDown :size="12" aria-hidden="true" />
              </button>
            </NDropdown>
          </div>
        </div>
      </div>

      <!-- Thin Progress Rail -->
      <div v-if="strategy.syncing" class="sync-rail">
        <div class="sync-rail-fill" :style="{ width: `${progressPct}%` }" />
      </div>
    </header>

    <!-- ── Scrollable Centered Reading Stage ── -->
    <div class="v14-stage">
      <div class="v14-container">
        <!-- Live Sync Status Strip -->
        <div v-if="strategy.syncing && strategy.syncProgress" class="sync-status-banner tabular-nums">
          <RefreshCw :size="13" class="is-spinning accent-ico" aria-hidden="true" />
          <span class="ssb-msg">{{ strategy.syncProgress.message || '正在同步全市场数据与排雷指标…' }}</span>
          <span v-if="strategy.syncProgress.total > 0" class="ssb-pct">
            {{ strategy.syncProgress.done }}/{{ strategy.syncProgress.total }} ({{ progressPct }}%)
          </span>
        </div>

        <!-- ════════════════ TAB 1: 今日指令 ════════════════ -->
        <template v-if="activeTab === 'today'">
          <!-- Clean 3-Step Onboarding when no snapshot yet -->
          <section v-if="!snapshot" class="onboard-stage">
            <div class="ob-hero">
              <span class="ob-eyebrow">V14 全天候双核策略</span>
              <h2 class="ob-heading">每天尾盘 1 分钟，清晰执行资产配置</h2>
              <p class="ob-lead">
                自动评估全市场温度与 6 道排雷指标，按 100 股整手生成明确指令；非调仓日安心工作，不必盯盘。
              </p>

              <div class="ob-actions">
                <button
                  type="button"
                  class="btn-hero-primary"
                  :disabled="strategy.syncing"
                  @click="handleSync(false)"
                >
                  <CloudDownload :size="15" aria-hidden="true" />
                  <span>{{ strategy.syncing ? '正在同步市场数据…' : '立即同步并生成今日指令' }}</span>
                </button>
                <button type="button" class="btn-hero-ghost" @click="activeTab = 'history'">
                  <History :size="14" aria-hidden="true" />
                  <span>先看 6 年历史回测</span>
                </button>
              </div>
            </div>

            <div class="ob-steps">
              <button type="button" class="ob-step-card is-interactive" @click="showConfigModal = true">
                <span class="step-num">01</span>
                <div class="step-title">
                  <span>当前方案 · {{ activeTierInfo.title }}</span>
                  <ArrowRight :size="13" class="step-arrow" aria-hidden="true" />
                </div>
                <p class="step-desc">{{ activeTierInfo.split }} · 本金 {{ formatYuan(config.total_capital) }}</p>
              </button>

              <div class="ob-step-card">
                <span class="step-num">02</span>
                <div class="step-title">自动排雷与同步</div>
                <p class="step-desc">登录云同步 0.3 秒直取收盘快照；本机首次同步约 30 秒，后续每日仅 3 秒。</p>
              </div>

              <div class="ob-step-card">
                <span class="step-num">03</span>
                <div class="step-title">尾盘按单执行</div>
                <p class="step-desc">14:40–14:50 查看指令清单，先卖后买并打卡记账，持仓自动同步到自选与手机。</p>
              </div>
            </div>
          </section>

          <template v-else-if="thermometer && actionPlan">
            <!-- 1. Hero Decision Banner + Thermometer -->
            <section class="hero-card" :class="`tone-${planMeta?.tone ?? 'ok'}`">
              <div class="hero-decision">
                <div class="hero-meta-row">
                  <span class="status-badge" :class="`st-${planMeta?.tone ?? 'ok'}`">
                    {{ planMeta?.badge }}
                  </span>
                  <span class="window-chip">
                    <Clock :size="11" aria-hidden="true" />
                    {{ actionPlan.execution_window }}
                  </span>
                  <span class="tier-chip">{{ activeTierInfo.title }} {{ activeTierInfo.code }}</span>
                </div>

                <h2 class="hero-title">{{ actionPlan.headline }}</h2>
                <p class="hero-sub">{{ actionPlan.subline }}</p>

                <div v-if="actionPlan.orders.length === 0" class="rest-hint">
                  <CheckCircle2 :size="14" class="rest-ico" aria-hidden="true" />
                  <span>{{ actionPlan.next_action_hint }}</span>
                </div>
              </div>

              <!-- 6-Tier Market Thermometer -->
              <div class="thermo-card tabular-nums">
                <div class="th-top">
                  <span class="th-lbl">大盘 6 档温度计</span>
                  <span class="th-regime" :class="thermometer.tone">{{ thermometer.regime_label }}</span>
                </div>
                <div class="th-score-row">
                  <strong class="th-score" :class="thermometer.tone">{{ thermometer.score }}</strong>
                  <span class="th-max">/ 100</span>
                  <span class="th-cap-mode">{{ thermometer.cap_mode_desc }}</span>
                </div>
                <div class="th-bar">
                  <div
                    class="th-pin"
                    :style="{ left: `${Math.max(3, Math.min(97, thermometer.score))}%` }"
                  />
                </div>
                <div class="th-foot">
                  <span>目标股仓 <b>{{ thermometer.target_equity_pct }}%</b></span>
                  <span>站上 20 日线 <b>{{ thermometer.breadth_ma20_pct.toFixed(1) }}%</b></span>
                </div>
              </div>
            </section>

            <!-- 2. Urgent Risk Alerts (if any) -->
            <section v-if="actionPlan.risk_alerts.length > 0" class="alert-panel">
              <div class="alert-panel-head">
                <AlertTriangle :size="15" aria-hidden="true" />
                <span>持仓突发排雷告警 · 建议优先清仓规避</span>
              </div>
              <div class="alert-items">
                <div v-for="al in actionPlan.risk_alerts" :key="al.code" class="alert-item">
                  <span class="al-tranche">{{ al.tranche_id }}仓</span>
                  <button
                    type="button"
                    class="stock-link-btn"
                    @click="emit('open-stock', { code: al.code, market: 'CN', name: al.name })"
                  >
                    {{ al.name }} <small>{{ al.code }}</small>
                  </button>
                  <span class="al-reasons">{{ al.reasons.join(' · ') }}</span>
                </div>
              </div>
            </section>

            <!-- 3. Actionable Orders Card (Primary Action Zone) -->
            <section v-if="actionPlan.orders.length > 0" class="surface-card orders-card">
              <div class="card-header">
                <div class="card-title-row">
                  <h3 class="card-title">今日操作清单</h3>
                  <div class="order-sum-pills tabular-nums">
                    <span v-if="orderSummary.sellCount > 0" class="os-pill sell">
                      卖 {{ orderSummary.sellCount }} 笔 · {{ formatYuan(orderSummary.sellTotal) }}
                    </span>
                    <span v-if="orderSummary.buyCount > 0" class="os-pill buy">
                      买 {{ orderSummary.buyCount }} 笔 · {{ formatYuan(orderSummary.buyTotal) }}
                    </span>
                  </div>
                </div>
                <div class="card-actions">
                  <button
                    type="button"
                    class="btn btn-ghost"
                    :disabled="syncingWatchlist"
                    @click="handleSyncToWatchlist"
                  >
                    <FolderSync :size="12" aria-hidden="true" />
                    <span>同步自选</span>
                  </button>
                  <button type="button" class="btn-accent" @click="showExecModal = true">
                    <CheckCircle2 :size="13" aria-hidden="true" />
                    <span>我已成交 · 打卡记账</span>
                  </button>
                </div>
              </div>

              <!-- Step 1: Sell Orders -->
              <div v-if="sellOrders.length > 0" class="order-group">
                <div class="og-label sell">第一步 · 卖出回笼资金</div>
                <div class="order-rows tabular-nums">
                  <div v-for="ord in sellOrders" :key="ord.order_id" class="ord-grid-row">
                    <span class="side-chip sell">卖出</span>
                    <span class="eng-chip">{{ engineBadgeLabel(ord.engine, ord.tranche_id) }}</span>
                    <div class="ord-stock">
                      <button
                        type="button"
                        class="stock-link-btn"
                        @click="emit('open-stock', { code: ord.code, market: 'CN', name: ord.name })"
                      >
                        <strong>{{ ord.name }}</strong>
                        <small>{{ ord.code }}</small>
                      </button>
                      <button
                        type="button"
                        class="copy-btn"
                        :title="copiedCode === ord.code ? '已复制代码' : '复制股票代码'"
                        @click="copyCode(ord.code)"
                      >
                        <Check v-if="copiedCode === ord.code" :size="11" class="ok-ico" />
                        <Copy v-else :size="11" />
                      </button>
                    </div>
                    <span class="ord-qty">{{ ord.shares.toLocaleString('zh-CN') }} 股</span>
                    <span class="ord-px">¥{{ ord.ref_price.toFixed(2) }}</span>
                    <span class="ord-amt">{{ formatYuan(ord.est_amount) }}</span>
                    <span class="ord-reason">{{ ord.reason }}</span>
                    <div class="ord-ops" />
                  </div>
                </div>
              </div>

              <!-- Step 2: Buy Orders -->
              <div v-if="buyOrders.length > 0" class="order-group">
                <div class="og-label buy">
                  {{ sellOrders.length > 0 ? '第二步 · 买入目标配置' : '买入目标配置' }}
                </div>
                <div class="order-rows tabular-nums">
                  <div v-for="ord in buyOrders" :key="ord.order_id" class="ord-grid-row">
                    <span class="side-chip buy">买入</span>
                    <span class="eng-chip">{{ engineBadgeLabel(ord.engine, ord.tranche_id) }}</span>
                    <div class="ord-stock">
                      <button
                        type="button"
                        class="stock-link-btn"
                        @click="emit('open-stock', { code: ord.code, market: 'CN', name: ord.name })"
                      >
                        <strong>{{ ord.name }}</strong>
                        <small>{{ ord.code }}</small>
                      </button>
                      <button
                        type="button"
                        class="copy-btn"
                        :title="copiedCode === ord.code ? '已复制代码' : '复制股票代码'"
                        @click="copyCode(ord.code)"
                      >
                        <Check v-if="copiedCode === ord.code" :size="11" class="ok-ico" />
                        <Copy v-else :size="11" />
                      </button>
                    </div>
                    <span class="ord-qty">{{ ord.shares.toLocaleString('zh-CN') }} 股</span>
                    <span class="ord-px">¥{{ ord.ref_price.toFixed(2) }}</span>
                    <span class="ord-amt">{{ formatYuan(ord.est_amount) }}</span>
                    <span class="ord-reason">
                      <span>{{ ord.reason }}</span>
                      <span v-for="tg in ord.tags.slice(0, 2)" :key="tg" class="mini-tag">{{ tg }}</span>
                    </span>
                    <div class="ord-ops">
                      <button
                        v-if="ord.engine === 'stock'"
                        type="button"
                        class="row-tool-btn"
                        title="查看东方财富个股公告"
                        @click="openEastmoneyNotice(ord.code)"
                      >
                        <ExternalLink :size="11" aria-hidden="true" />
                        <span>公告</span>
                      </button>
                      <button
                        v-if="ord.can_substitute"
                        type="button"
                        class="row-tool-btn"
                        :disabled="skippingCode === ord.code"
                        title="涨停买不进或公告有疑虑时，跳过并递补下一名"
                        @click="handleSkip(ord.code, ord.name)"
                      >
                        <SkipForward :size="11" aria-hidden="true" />
                        <span>换备选</span>
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            </section>

            <!-- 4. 4-Tranche Staggered Schedule Strip -->
            <section class="tranche-section tabular-nums">
              <div class="ts-head">
                <span class="ts-title">四分仓错峰节拍</span>
                <span class="ts-meta">
                  当前股仓 <b>{{ actionPlan.current_equity_pct.toFixed(0) }}%</b> / 目标 <b>{{ actionPlan.target_equity_pct.toFixed(0) }}%</b>
                  <span class="ts-dot">·</span>
                  {{ actionPlan.next_action_hint }}
                </span>
              </div>
              <div class="tranche-grid">
                <div
                  v-for="tr in actionPlan.tranche_statuses"
                  :key="tr.id"
                  class="tr-card"
                  :class="{ due: tr.is_due }"
                >
                  <div class="tr-card-top">
                    <span class="tr-id">{{ tr.id }} 仓</span>
                    <span v-if="tr.is_due" class="tr-badge due">今日到期</span>
                    <span v-else class="tr-badge">剩 {{ tr.days_remaining }} 交易日</span>
                  </div>
                  <div class="tr-card-val">{{ formatYuan(tr.market_value) }}</div>
                  <div class="tr-card-sub">
                    <span>{{ tr.holding_count }} 只持仓</span>
                    <span v-if="tr.next_rotate_date">{{ tr.next_rotate_date.slice(5) }} 轮换</span>
                  </div>
                </div>
              </div>
            </section>

            <!-- 5. Unified Market Details Card (Switchable: Stock Pool / All-Weather ETF) -->
            <section class="surface-card detail-card">
              <div class="card-header">
                <div class="detail-tabs-wrap">
                  <div class="qd-seg" role="tablist" aria-label="引擎明细切换">
                    <button
                      type="button"
                      role="tab"
                      class="qd-seg-btn"
                      :class="{ active: detailPanel === 'stocks' }"
                      :aria-selected="detailPanel === 'stocks'"
                      @click="detailPanel = 'stocks'"
                    >
                      选股池 Top {{ rawCandidates.length }}
                    </button>
                    <button
                      type="button"
                      role="tab"
                      class="qd-seg-btn"
                      :class="{ active: detailPanel === 'etfs' }"
                      :aria-selected="detailPanel === 'etfs'"
                      @click="detailPanel = 'etfs'"
                    >
                      全天候 ETF ({{ etfList.length }})
                    </button>
                  </div>
                  <span class="detail-caption">
                    <template v-if="detailPanel === 'stocks'">
                      达标 {{ config.exclude_star_688 ? snapshot.eligible_no688_count : snapshot.eligible_all_count }} 只 · 点击任意股票查看 6 道排雷体检
                    </template>
                    <template v-else>
                      趋势达标按 1/波动率分配，走弱自动泊入 {{ snapshot.bond_etf.name }} ({{ snapshot.bond_etf.code }})
                    </template>
                  </span>
                </div>

                <div v-if="detailPanel === 'stocks'" class="pool-tools">
                  <div class="search-pill">
                    <Search :size="12" aria-hidden="true" />
                    <input
                      v-model="poolSearch"
                      type="text"
                      placeholder="搜代码/名称/行业"
                      class="search-inp"
                    />
                  </div>
                  <div class="qd-seg">
                    <button
                      type="button"
                      class="qd-seg-btn"
                      :class="{ active: poolFilter === 'top' }"
                      @click="poolFilter = 'top'"
                    >
                      全部
                    </button>
                    <button
                      type="button"
                      class="qd-seg-btn"
                      :class="{ active: poolFilter === 'held' }"
                      @click="poolFilter = 'held'"
                    >
                      当前持仓
                    </button>
                  </div>
                </div>
              </div>

              <!-- Stock Pool Table -->
              <div v-if="detailPanel === 'stocks'" class="pool-table-wrap">
                <div v-if="candidates.length === 0" class="empty-inline">
                  {{ poolFilter === 'held' ? '当前选股池前排暂无已持仓标的' : '没有匹配的候选股' }}
                </div>
                <table v-else class="pool-table tabular-nums">
                  <thead>
                    <tr>
                      <th class="col-rk">#</th>
                      <th class="left">标的</th>
                      <th class="left">行业</th>
                      <th>现价</th>
                      <th>市值</th>
                      <th>PB</th>
                      <th>股息</th>
                      <th>5日</th>
                      <th class="left">核心特征</th>
                      <th class="col-act">体检</th>
                    </tr>
                  </thead>
                  <tbody>
                    <tr
                      v-for="c in candidates"
                      :key="c.code"
                      :class="{ 'is-held': heldCodeSet.has(c.code) }"
                      @click="inspectedStock = c"
                    >
                      <td class="rank-cell">
                        <span class="rank-badge" :class="{ 'is-top': c.rank <= 3 }">{{ c.rank }}</span>
                      </td>
                      <td class="left">
                        <span class="st-wrap">
                          <strong class="st-name">{{ c.name }}</strong>
                          <span class="code-dim">{{ c.code }}</span>
                          <span v-if="heldCodeSet.has(c.code)" class="held-tag">持仓</span>
                        </span>
                      </td>
                      <td class="left ind-cell">{{ c.industry || '--' }}</td>
                      <td class="bold">{{ c.price.toFixed(2) }}</td>
                      <td class="num-sec">{{ c.fmc_yi.toFixed(0) }}亿</td>
                      <td class="num-sec">{{ c.pb != null ? c.pb.toFixed(1) : '--' }}</td>
                      <td :class="c.div_yield != null && c.div_yield >= 3 ? 'div-hi' : 'num-sec'">
                        {{ c.div_yield != null ? `${c.div_yield.toFixed(1)}%` : '--' }}
                      </td>
                      <td>
                        <span
                          class="qd-pct-pill qd-tbl-pct"
                          :class="[pctToneClass(c.r5_pct), { 'is-extreme': Math.abs(c.r5_pct) >= 9.5 }]"
                        >
                          {{ formatSignedPct(c.r5_pct, 1) }}
                        </span>
                      </td>
                      <td class="left tags-cell">
                        <span v-for="tg in c.tags.slice(0, 3)" :key="tg" class="mini-tag">{{ tg }}</span>
                      </td>
                      <td class="col-act">
                        <span class="diag-hint">
                          <ShieldCheck :size="12" aria-hidden="true" />
                          体检
                        </span>
                      </td>
                    </tr>
                  </tbody>
                </table>
              </div>

              <!-- All-Weather ETF Grid -->
              <div v-else class="etf-panel-body">
                <div class="etf-grid tabular-nums">
                  <div v-for="e in etfList" :key="e.code" class="etf-card">
                    <div class="etf-card-head">
                      <div class="etf-name-wrap">
                        <span class="trend-dot" :class="e.trending ? 'on' : 'off'" />
                        <button
                          type="button"
                          class="stock-link-btn"
                          @click="emit('open-stock', { code: e.code, market: 'CN', name: e.name })"
                        >
                          <strong>{{ e.name }}</strong>
                          <small>{{ e.code }}</small>
                        </button>
                      </div>
                      <span class="cat-badge">{{ e.category }}</span>
                    </div>

                    <div class="etf-stats-row">
                      <span>现价 <b>{{ e.price.toFixed(3) }}</b></span>
                      <span :class="pctToneClass(e.r20_pct)">20日 {{ formatSignedPct(e.r20_pct, 1) }}</span>
                      <span>波动 {{ e.vol20_pct.toFixed(1) }}%</span>
                      <span class="etf-state" :class="e.trending ? 'on' : 'off'">
                        {{ e.trending ? '趋势达标' : '休眠泊债' }}
                      </span>
                    </div>

                    <div class="etf-wt-row">
                      <div class="etf-wt-bar">
                        <div
                          class="etf-wt-fill"
                          :style="{ width: `${Math.min(100, e.target_weight * 100)}%` }"
                        />
                      </div>
                      <strong class="etf-wt-num">{{ (e.target_weight * 100).toFixed(1) }}%</strong>
                      <span v-if="e.target_shares > 0" class="etf-wt-sh">
                        目标 {{ e.target_shares }}股
                      </span>
                    </div>
                  </div>
                </div>

                <div class="bond-bar tabular-nums">
                  <span class="bond-pill">避风港资产</span>
                  <button
                    type="button"
                    class="stock-link-btn"
                    @click="emit('open-stock', { code: snapshot.bond_etf.code, market: 'CN', name: snapshot.bond_etf.name })"
                  >
                    <strong>{{ snapshot.bond_etf.name }}</strong>
                    <small>{{ snapshot.bond_etf.code }}</small>
                  </button>
                  <span class="bond-meta">现价 {{ snapshot.bond_etf.price.toFixed(3) }}</span>
                  <span :class="pctToneClass(snapshot.bond_etf.r20_pct)">
                    20日 {{ formatSignedPct(snapshot.bond_etf.r20_pct, 2) }}
                  </span>
                </div>
              </div>
            </section>
          </template>
        </template>

        <!-- ════════════════ TAB 2: 实盘账本 ════════════════ -->
        <V14LedgerTab
          v-else-if="activeTab === 'ledger' && userState"
          :user-state="userState"
          :action-plan="actionPlan"
          :snapshot="snapshot"
          :syncing-watchlist="syncingWatchlist"
          @open-stock="emit('open-stock', $event)"
          @sync-watchlist="handleSyncToWatchlist"
          @reset-ledger="handleResetLedger"
          @go-today="activeTab = 'today'"
        />

        <!-- ════════════════ TAB 3: 历史回测 ════════════════ -->
        <V14HistoryTab
          v-else-if="activeTab === 'history'"
          :history="strategy.history"
          :loading="strategy.historyLoading"
          :active-tier="config.tier"
          :exclude-star-688="config.exclude_star_688"
          @select-tier="handleHistoryTierSelect"
          @open-config="showConfigModal = true"
          @open-stock="emit('open-stock', $event)"
        />
      </div>
    </div>

    <!-- Modals -->
    <V14ConfigModal
      :show="showConfigModal"
      :config="config"
      :summaries="strategy.history?.all_summaries"
      :saving="savingConfig"
      @close="showConfigModal = false"
      @save="saveConfig"
    />

    <V14StockDiagModal
      :stock="inspectedStock"
      @close="inspectedStock = null"
      @open-notice="openEastmoneyNotice"
      @open-stock="emit('open-stock', $event)"
    />

    <V14ExecCheckinModal
      :show="showExecModal"
      :as-of-date="executionDate"
      :orders="actionPlan?.orders ?? []"
      :submitting="submittingExec"
      @close="showExecModal = false"
      @submit="handleSubmitExec"
    />
  </div>
</template>

<style scoped>
.v14-shell {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-0);
  overflow: hidden;
}

/* ── Clean Single-Row Top Bar ── */
.v14-topbar {
  position: relative;
  flex-shrink: 0;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
}

.v14-topbar-inner {
  max-width: 1240px;
  margin: 0 auto;
  height: 48px;
  padding: 0 20px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.tb-left,
.tb-right {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.v14-nav-seg {
  padding: 3px;
  border-radius: 8px;
}

.v14-nav-btn {
  gap: 5px;
  height: 28px;
  padding: 0 12px;
  font-size: 12.5px;
}

.nav-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-up);
}

.snap-stamp {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
}

.cfg-trigger-pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 30px;
  padding: 0 11px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: border-color var(--transition-fast), background var(--transition-fast);
}
.cfg-trigger-pill:hover {
  border-color: var(--color-accent);
  background: var(--color-bg-elevated);
}
.muted-ico { color: var(--color-text-tertiary); }

.sync-split {
  display: inline-flex;
  align-items: stretch;
  border-radius: 8px;
  overflow: hidden;
  border: 1px solid var(--color-border-0);
}

.sync-main-btn,
.sync-more-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  height: 28px;
  border: none;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}
.sync-main-btn { padding: 0 10px; }
.sync-more-btn {
  width: 24px;
  padding: 0;
  border-left: 1px solid var(--color-border-0);
}
.sync-main-btn:hover:not(:disabled),
.sync-more-btn:hover:not(:disabled) {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}
.sync-main-btn.primary,
.sync-more-btn.primary {
  background: var(--color-accent);
  color: #fff;
  border-left-color: rgba(255, 255, 255, 0.22);
}
.sync-main-btn.primary:hover:not(:disabled),
.sync-more-btn.primary:hover:not(:disabled) {
  filter: brightness(1.06);
  color: #fff;
}
.sync-main-btn:disabled,
.sync-more-btn:disabled {
  opacity: 0.55;
  cursor: not-allowed;
}

.sync-rail {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  height: 2px;
  background: var(--color-surface-2);
}
.sync-rail-fill {
  height: 100%;
  background: var(--color-accent);
  transition: width 220ms ease;
}

/* ── Centered Scroll Stage ── */
.v14-stage {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 18px 20px 28px;
}

.v14-container {
  max-width: 1200px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.sync-status-banner {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 9px 14px;
  border-radius: 10px;
  background: var(--color-surface-1);
  border: 1px solid color-mix(in srgb, var(--color-accent) 30%, var(--color-border-0));
  font-size: 12px;
  color: var(--color-text-secondary);
}
.accent-ico { color: var(--color-accent); flex-shrink: 0; }
.ssb-msg { flex: 1; min-width: 0; }
.ssb-pct { font-family: var(--font-mono); font-weight: 600; color: var(--color-accent); }

/* ── Onboarding Empty State ── */
.onboard-stage {
  margin: 28px auto 12px;
  max-width: 780px;
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.ob-hero {
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 14px;
  padding: 36px 32px 32px;
  text-align: center;
  box-shadow: var(--shadow-sm);
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 12px;
}

.ob-eyebrow {
  padding: 3px 11px;
  border-radius: 99px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 11.5px;
  font-weight: 600;
}

.ob-heading {
  margin: 0;
  font-size: 22px;
  font-weight: 700;
  letter-spacing: -0.01em;
  color: var(--color-text-primary);
}

.ob-lead {
  margin: 0;
  max-width: 520px;
  font-size: 13px;
  line-height: 1.65;
  color: var(--color-text-secondary);
}

.ob-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 10px;
  margin-top: 8px;
}

.btn-hero-primary {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  height: 38px;
  padding: 0 20px;
  border: none;
  border-radius: 9px;
  background: var(--color-accent);
  color: #fff;
  font-size: 13.5px;
  font-weight: 600;
  cursor: pointer;
  transition: filter var(--transition-fast);
}
.btn-hero-primary:hover:not(:disabled) { filter: brightness(1.06); }
.btn-hero-primary:disabled { opacity: 0.6; cursor: not-allowed; }

.btn-hero-ghost {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 38px;
  padding: 0 16px;
  border-radius: 9px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  transition: border-color var(--transition-fast), color var(--transition-fast);
}
.btn-hero-ghost:hover {
  border-color: var(--color-accent);
  color: var(--color-text-primary);
}

.ob-steps {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 12px;
}

.ob-step-card {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 6px;
  padding: 16px 18px;
  border-radius: 12px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  text-align: left;
}
.ob-step-card.is-interactive {
  cursor: pointer;
  transition: border-color var(--transition-fast), transform var(--transition-fast);
}
.ob-step-card.is-interactive:hover {
  border-color: var(--color-accent);
  transform: translateY(-1px);
}
.step-num {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 700;
  color: var(--color-accent);
}
.step-title {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 13.5px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.step-arrow { color: var(--color-text-tertiary); }
.step-desc {
  margin: 0;
  font-size: 12px;
  line-height: 1.55;
  color: var(--color-text-secondary);
}

/* ── 1. Hero Decision Card ── */
.hero-card {
  display: grid;
  grid-template-columns: minmax(0, 1.45fr) minmax(290px, 0.85fr);
  gap: 18px;
  align-items: center;
  padding: 20px 22px;
  border-radius: 12px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-left-width: 3px;
  box-shadow: var(--shadow-sm);
}
.hero-card.tone-ok { border-left-color: var(--color-down); }
.hero-card.tone-info { border-left-color: var(--color-accent); }
.hero-card.tone-warn { border-left-color: var(--color-warning); }
.hero-card.tone-danger { border-left-color: var(--color-error); }

.hero-decision {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
}

.hero-meta-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 7px;
}

.status-badge {
  padding: 2px 9px;
  border-radius: 6px;
  font-size: 11.5px;
  font-weight: 700;
}
.st-ok { background: var(--color-down-bg); color: var(--color-down); }
.st-warn { background: var(--color-warning-bg); color: var(--color-warning); }
.st-danger { background: var(--color-error-bg); color: var(--color-error); }
.st-info { background: var(--color-accent-dim); color: var(--color-accent); }

.window-chip,
.tier-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 8px;
  border-radius: 6px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
}

.hero-title {
  margin: 0;
  font-size: 19px;
  font-weight: 700;
  line-height: 1.3;
  color: var(--color-text-primary);
}

.hero-sub {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--color-text-secondary);
}

.rest-hint {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin-top: 2px;
  font-size: 12px;
  color: var(--color-text-secondary);
}
.rest-ico { color: var(--color-down); flex-shrink: 0; }

/* Thermometer Sub-Card */
.thermo-card {
  display: flex;
  flex-direction: column;
  gap: 9px;
  padding: 13px 15px;
  border-radius: 10px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
}

.th-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.th-lbl { font-size: 11.5px; color: var(--color-text-tertiary); }
.th-regime { font-size: 12px; font-weight: 700; color: var(--color-text-primary); }
.th-regime.bull, .th-regime.ice, .th-score.bull, .th-score.ice { color: var(--color-up); }
.th-regime.defense, .th-score.defense { color: var(--color-down); }
.th-regime.warm, .th-regime.neutral, .th-score.warm, .th-score.neutral { color: var(--color-warning); }

.th-score-row {
  display: flex;
  align-items: baseline;
  gap: 5px;
}
.th-score {
  font-family: var(--font-mono);
  font-size: 24px;
  font-weight: 800;
  line-height: 1;
}
.th-max {
  font-family: var(--font-mono);
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}
.th-cap-mode {
  margin-left: auto;
  font-size: 11px;
  color: var(--color-text-secondary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.th-bar {
  position: relative;
  height: 7px;
  border-radius: 99px;
  background: linear-gradient(90deg, var(--color-down) 0%, var(--color-warning) 50%, var(--color-up) 100%);
}
.th-pin {
  position: absolute;
  top: -3px;
  width: 6px;
  height: 13px;
  border-radius: 3px;
  background: var(--color-text-primary);
  transform: translateX(-50%);
  box-shadow: 0 0 0 2px var(--color-surface-2);
}

.th-foot {
  display: flex;
  justify-content: space-between;
  gap: 8px;
  font-size: 11.5px;
  color: var(--color-text-secondary);
}
.th-foot b { color: var(--color-text-primary); font-family: var(--font-mono); }

/* ── 2. Risk Alert Panel ── */
.alert-panel {
  padding: 13px 16px;
  border-radius: 12px;
  background: var(--color-error-bg);
  border: 1px solid var(--color-error-border);
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.alert-panel-head {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
  font-weight: 700;
  color: var(--color-error);
}
.alert-items { display: flex; flex-direction: column; gap: 6px; }
.alert-item {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  font-size: 12.5px;
}
.al-tranche {
  padding: 1px 6px;
  border-radius: 4px;
  background: var(--color-surface-1);
  font-size: 11px;
  font-weight: 600;
}
.al-reasons { color: var(--color-error); }

/* ── Shared Surface Card ── */
.surface-card {
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 12px;
  padding: 16px 18px;
  box-shadow: var(--shadow-sm);
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.card-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.card-title-row {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}

.card-title {
  margin: 0;
  font-size: 14px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.order-sum-pills {
  display: inline-flex;
  gap: 6px;
}
.os-pill {
  padding: 2px 8px;
  border-radius: 6px;
  font-family: var(--font-mono);
  font-size: 11.5px;
  font-weight: 600;
}
.os-pill.sell { background: var(--color-down-bg); color: var(--color-down); }
.os-pill.buy { background: var(--color-up-bg); color: var(--color-up); }

.card-actions {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.btn {
  gap: 5px;
}

.btn-accent {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 13px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-accent);
  color: #fff;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.btn-accent:hover { filter: brightness(1.06); }

/* ── 3. Orders List ── */
.order-group {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.og-label {
  font-size: 11.5px;
  font-weight: 600;
  padding-left: 2px;
}
.og-label.sell { color: var(--color-down); }
.og-label.buy { color: var(--color-up); }

.order-rows {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.ord-grid-row {
  display: grid;
  grid-template-columns: 44px 48px minmax(145px, 1.05fr) 76px 72px 86px minmax(180px, 1.8fr) auto;
  align-items: center;
  gap: 10px;
  padding: 9px 12px;
  border-radius: 9px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  font-size: 12.5px;
}

.side-chip {
  text-align: center;
  padding: 2px 0;
  border-radius: 5px;
  font-size: 11px;
  font-weight: 700;
}
.side-chip.buy { background: var(--color-up-bg); color: var(--color-up); }
.side-chip.sell { background: var(--color-down-bg); color: var(--color-down); }

.eng-chip {
  text-align: center;
  padding: 2px 5px;
  border-radius: 5px;
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 11px;
}

.ord-stock {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
}

.stock-link-btn {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  border: none;
  background: transparent;
  padding: 0;
  color: var(--color-text-primary);
  font: inherit;
  cursor: pointer;
  min-width: 0;
}
.stock-link-btn:hover strong { color: var(--color-accent); }
.stock-link-btn strong {
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.stock-link-btn small {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.copy-btn {
  width: 20px;
  height: 20px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--color-text-tertiary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  flex-shrink: 0;
}
.copy-btn:hover { background: var(--color-surface-1); color: var(--color-text-primary); }
.ok-ico { color: var(--color-down); }

.ord-qty { font-family: var(--font-mono); font-weight: 700; text-align: right; }
.ord-px { font-family: var(--font-mono); color: var(--color-text-secondary); text-align: right; }
.ord-amt { font-family: var(--font-mono); font-weight: 600; text-align: right; }

.ord-reason {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 5px;
  font-size: 11.5px;
  color: var(--color-text-secondary);
  min-width: 0;
}

.ord-ops {
  display: inline-flex;
  align-items: center;
  justify-content: flex-end;
  gap: 5px;
}

.row-tool-btn {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 24px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 11px;
  cursor: pointer;
  white-space: nowrap;
}
.row-tool-btn:hover:not(:disabled) {
  border-color: var(--color-accent);
  color: var(--color-accent);
}
.row-tool-btn:disabled { opacity: 0.5; cursor: not-allowed; }

/* ── 4. 4-Tranche Staggered Grid ── */
.tranche-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.ts-head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  padding: 0 2px;
}

.ts-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--color-text-secondary);
}

.ts-meta {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}
.ts-meta b { color: var(--color-text-primary); font-family: var(--font-mono); }
.ts-dot { margin: 0 6px; }

.tranche-grid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 10px;
}

.tr-card {
  padding: 12px 14px;
  border-radius: 10px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  display: flex;
  flex-direction: column;
  gap: 5px;
}
.tr-card.due {
  border-color: var(--color-warning-border);
  background: linear-gradient(135deg, var(--color-warning-bg), var(--color-surface-1));
}

.tr-card-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}
.tr-id { font-size: 13px; font-weight: 700; color: var(--color-text-primary); }
.tr-badge {
  padding: 1px 6px;
  border-radius: 5px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 10.5px;
  font-weight: 600;
}
.tr-badge.due {
  background: var(--color-warning-bg);
  color: var(--color-warning);
}
.tr-card-val {
  font-family: var(--font-mono);
  font-size: 16px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.tr-card-sub {
  display: flex;
  justify-content: space-between;
  font-size: 11px;
  color: var(--color-text-tertiary);
}

/* ── 5. Market Details Card (Stocks / ETFs) ── */
.detail-tabs-wrap {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}

.detail-caption {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}

.pool-tools {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.search-pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 27px;
  padding: 0 9px;
  border-radius: 7px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  color: var(--color-text-tertiary);
}
.search-inp {
  width: 120px;
  border: none;
  background: transparent;
  color: var(--color-text-primary);
  font-size: 11.5px;
  outline: none;
}

.pool-table-wrap {
  max-height: 440px;
  overflow: auto;
}

.empty-inline {
  padding: 28px 12px;
  text-align: center;
  font-size: 12.5px;
  color: var(--color-text-tertiary);
}

.pool-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}
.pool-table th {
  position: sticky;
  top: 0;
  z-index: 2;
  background: var(--color-surface-2);
  padding: 8px;
  text-align: right;
  font-family: var(--font-sans);
  font-size: 11px;
  font-weight: 600;
  color: var(--color-text-secondary);
  border-top: 1px solid var(--color-border-0);
  border-bottom: 1px solid var(--color-border-1);
  white-space: nowrap;
}
.pool-table td {
  padding: 8px;
  text-align: right;
  border-bottom: 1px solid var(--color-border-0);
  white-space: nowrap;
  vertical-align: middle;
}
.pool-table th.left,
.pool-table td.left { text-align: left; }
.pool-table th.col-rk,
.pool-table td.rank-cell { text-align: center; width: 42px; }
.pool-table th.col-act,
.pool-table td.col-act { text-align: center; width: 68px; }

.pool-table tbody tr {
  cursor: pointer;
  transition: background var(--transition-fast);
}
.pool-table tbody tr:nth-child(even) {
  background: color-mix(in srgb, var(--color-surface-2) 52%, transparent);
}
.pool-table tbody tr:hover { background: var(--color-bg-elevated); }
.pool-table tbody tr.is-held {
  background: color-mix(in srgb, var(--color-accent) 7%, transparent);
}

.pool-table td.rank-cell { color: var(--color-text-tertiary); font-weight: 600; }
.rank-badge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 22px;
  height: 20px;
  padding: 0 5px;
  border-radius: 5px;
  font-size: 11px;
}
.rank-badge.is-top {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 700;
}
.st-wrap {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-family: var(--font-sans);
}
.st-name { font-weight: 600; }
.held-tag {
  padding: 0 5px;
  border-radius: 4px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 10px;
  font-weight: 700;
}
.pool-table td.ind-cell { font-family: var(--font-sans); color: var(--color-text-secondary); }
.pool-table td.num-sec { color: var(--color-text-secondary); }
.pool-table td.div-hi { color: var(--color-warning); font-weight: 600; }
.tags-cell { font-family: var(--font-sans); }
.mini-tag {
  display: inline-block;
  margin-right: 4px;
  padding: 1px 6px;
  border-radius: 4px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 10.5px;
}

.diag-hint {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 2px 7px;
  border-radius: 5px;
  font-family: var(--font-sans);
  font-size: 11px;
  color: var(--color-text-tertiary);
  transition: background var(--transition-fast), color var(--transition-fast);
}
.pool-table tbody tr:hover .diag-hint {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}

/* ETF Grid */
.etf-panel-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.etf-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
}

.etf-card {
  padding: 12px 14px;
  border-radius: 10px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.etf-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.etf-name-wrap { display: inline-flex; align-items: center; gap: 7px; min-width: 0; }
.trend-dot { width: 7px; height: 7px; border-radius: 50%; flex-shrink: 0; }
.trend-dot.on { background: var(--color-up); }
.trend-dot.off { background: var(--color-text-tertiary); opacity: 0.45; }
.cat-badge {
  padding: 1px 7px;
  border-radius: 5px;
  background: var(--color-surface-1);
  color: var(--color-text-tertiary);
  font-size: 10.5px;
}

.etf-stats-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  font-family: var(--font-mono);
  font-size: 11.5px;
  color: var(--color-text-secondary);
}
.etf-stats-row b { color: var(--color-text-primary); }
.etf-state { margin-left: auto; font-family: var(--font-sans); font-size: 11px; }
.etf-state.on { color: var(--color-up); font-weight: 600; }
.etf-state.off { color: var(--color-text-tertiary); }

.etf-wt-row {
  display: flex;
  align-items: center;
  gap: 10px;
}
.etf-wt-bar {
  flex: 1;
  height: 6px;
  border-radius: 99px;
  background: var(--color-surface-1);
  overflow: hidden;
}
.etf-wt-fill {
  height: 100%;
  border-radius: 99px;
  background: var(--color-accent);
}
.etf-wt-num { font-family: var(--font-mono); font-size: 12.5px; color: var(--color-text-primary); }
.etf-wt-sh { font-size: 11px; color: var(--color-text-tertiary); }

.bond-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 10px 14px;
  border-radius: 9px;
  background: var(--color-surface-0);
  border: 1px dashed var(--color-border-1);
  font-size: 12px;
  color: var(--color-text-secondary);
}
.bond-pill {
  padding: 2px 7px;
  border-radius: 5px;
  background: var(--color-down-bg);
  color: var(--color-down);
  font-size: 11px;
  font-weight: 600;
}
.bond-meta { font-family: var(--font-mono); }

.code-dim { color: var(--color-text-tertiary); font-family: var(--font-mono); font-size: 11px; }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
.bold { font-weight: 700; }

@media (max-width: 1080px) {
  .hero-card { grid-template-columns: 1fr; }
  .tranche-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .ord-grid-row {
    grid-template-columns: 44px 48px minmax(120px, 1fr) 72px 80px;
  }
  .ord-px,
  .ord-reason {
    grid-column: 1 / -1;
  }
  .ord-ops {
    grid-column: 1 / -1;
    justify-content: flex-start;
  }
  .etf-grid { grid-template-columns: 1fr; }
  .ob-steps { grid-template-columns: 1fr; }
}

@media (max-width: 820px) {
  .snap-stamp { display: none; }
}
</style>
