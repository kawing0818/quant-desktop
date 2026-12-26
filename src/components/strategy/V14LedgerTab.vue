<script setup lang="ts">
import { computed, ref } from 'vue';
import { ArrowRight, ArrowUpRight, FolderSync, RotateCcw } from '@lucide/vue';
import type { V14ActionPlan, V14MarketSnapshot, V14UserState } from '@/types';
import {
  buildV14HoldingsRows,
  formatSignedPct,
  formatYuan,
  pctToneClass,
} from '@/utils/strategyFormat';
import ConfirmDialog from '@/components/common/ConfirmDialog.vue';

const props = defineProps<{
  userState: V14UserState;
  actionPlan: V14ActionPlan | null;
  snapshot: V14MarketSnapshot | null;
  syncingWatchlist?: boolean;
}>();

const emit = defineEmits<{
  'open-stock': [target: { code: string; market: string; name?: string }];
  'sync-watchlist': [];
  'reset-ledger': [];
  'go-today': [];
}>();

const showResetConfirm = ref(false);
const holdingFilter = ref<'all' | 'stock' | 'all_weather_etf' | 'parking_bond'>('all');
const navHoverIdx = ref<number | null>(null);

const totalCapital = computed(() => Math.max(1, props.userState.config.total_capital));

const holdingRows = computed(() => buildV14HoldingsRows(props.userState, props.snapshot));

const filteredHoldings = computed(() => {
  if (holdingFilter.value === 'all') return holdingRows.value;
  return holdingRows.value.filter((r) => r.engine === holdingFilter.value);
});

const stockValue = computed(() => {
  if (props.actionPlan) return props.actionPlan.stock_market_value;
  return holdingRows.value
    .filter((r) => r.engine === 'stock')
    .reduce((s, r) => s + r.marketValue, 0);
});

const etfValue = computed(() => {
  if (props.actionPlan) return props.actionPlan.etf_market_value;
  return holdingRows.value
    .filter((r) => r.engine === 'all_weather_etf')
    .reduce((s, r) => s + r.marketValue, 0);
});

const bondValue = computed(() => {
  if (props.actionPlan) return props.actionPlan.parking_market_value;
  return holdingRows.value
    .filter((r) => r.engine === 'parking_bond')
    .reduce((s, r) => s + r.marketValue, 0);
});

const cashValue = computed(() => Math.max(0, props.userState.cash_balance));

const totalMarketValue = computed(() => {
  if (props.actionPlan) return props.actionPlan.total_market_value;
  return stockValue.value + etfValue.value + bondValue.value + cashValue.value;
});

const allocSegments = computed(() => {
  const denom = Math.max(1, totalMarketValue.value);
  return [
    { key: 'stock', label: 'A股分仓', value: stockValue.value, pct: (stockValue.value / denom) * 100, cls: 'seg-stock' },
    { key: 'etf', label: '全天候ETF', value: etfValue.value, pct: (etfValue.value / denom) * 100, cls: 'seg-etf' },
    { key: 'bond', label: '国债避险', value: bondValue.value, pct: (bondValue.value / denom) * 100, cls: 'seg-bond' },
    { key: 'cash', label: '可用现金', value: cashValue.value, pct: (cashValue.value / denom) * 100, cls: 'seg-cash' },
  ];
});

const totalReturnPct = computed(
  () => ((totalMarketValue.value - totalCapital.value) / totalCapital.value) * 100,
);
const totalReturnYuan = computed(() => totalMarketValue.value - totalCapital.value);

// Backend stores `ledger` newest-first via `insert(0, logged)` — preserve order without reversing.
const ledgerReversed = computed(() => props.userState.ledger);

// ── Interactive SVG Real NAV Curve ──
const NAV_W = 860;
const NAV_H = 160;
const PAD_L = 46;
const PAD_R = 14;
const PAD_T = 16;
const PAD_B = 22;
const PLOT_W = NAV_W - PAD_L - PAD_R;

const navPts = computed(() => props.userState.nav_history ?? []);

const navBounds = computed(() => {
  const vals = navPts.value.map((p) => p.nav);
  if (vals.length === 0) return { min: 0.95, max: 1.05 };
  const min = Math.min(1, ...vals);
  const max = Math.max(1, ...vals);
  const pad = Math.max(0.02, (max - min) * 0.14);
  return { min: Math.max(0.2, min - pad), max: max + pad };
});

function navX(idx: number): number {
  const n = navPts.value.length;
  if (n <= 1) return PAD_L;
  return PAD_L + (idx / (n - 1)) * PLOT_W;
}

function navY(val: number): number {
  const { min, max } = navBounds.value;
  const ratio = (val - min) / Math.max(1e-6, max - min);
  return PAD_T + (1 - ratio) * (NAV_H - PAD_T - PAD_B);
}

const navLinePath = computed(() => {
  const pts = navPts.value;
  if (pts.length < 2) return '';
  return pts
    .map((p, i) => `${i === 0 ? 'M' : 'L'}${navX(i).toFixed(1)},${navY(p.nav).toFixed(1)}`)
    .join('');
});

const navAreaPath = computed(() => {
  const pts = navPts.value;
  if (pts.length < 2) return '';
  const baseY = (NAV_H - PAD_B).toFixed(1);
  return `${navLinePath.value}L${navX(pts.length - 1).toFixed(1)},${baseY}L${navX(0).toFixed(1)},${baseY}Z`;
});

const navTicks = computed(() => {
  const { min, max } = navBounds.value;
  return [min, (min + max) / 2, max].map((v) => ({
    val: v,
    label: v.toFixed(2),
    y: navY(v),
  }));
});

function onNavMove(e: MouseEvent) {
  const svg = e.currentTarget as SVGSVGElement | null;
  const n = navPts.value.length;
  if (!svg || n < 2) return;
  const rect = svg.getBoundingClientRect();
  const relX = ((e.clientX - rect.left) / Math.max(1, rect.width)) * NAV_W;
  const ratio = Math.max(0, Math.min(1, (relX - PAD_L) / PLOT_W));
  navHoverIdx.value = Math.round(ratio * (n - 1));
}

const navHoverInfo = computed(() => {
  const i = navHoverIdx.value;
  const pts = navPts.value;
  if (i == null || i < 0 || i >= pts.length) return null;
  const pt = pts[i];
  return {
    x: navX(i),
    y: navY(pt.nav),
    date: pt.date,
    nav: pt.nav,
    retPct: (pt.nav - 1) * 100,
    totalValue: pt.total_value,
  };
});

function engineLabel(engine: string, trancheId?: string | null): string {
  if (engine === 'stock') return trancheId ? `${trancheId}仓` : '股票';
  if (engine === 'parking_bond') return '国债避险';
  return '全天候ETF';
}

function handleConfirmReset() {
  showResetConfirm.value = false;
  emit('reset-ledger');
}
</script>

<template>
  <div class="ledger-wrap">
    <!-- 1. 4-Card Portfolio Summary -->
    <section class="kpi-row tabular-nums">
      <div class="kpi-card">
        <span class="kpi-k">实盘账本总资产</span>
        <strong class="kpi-v">{{ formatYuan(totalMarketValue) }}</strong>
        <span class="kpi-sub">初始本金 {{ formatYuan(totalCapital) }}</span>
      </div>
      <div
        class="kpi-card"
        :class="
          totalReturnPct > 0
            ? 'is-up'
            : totalReturnPct < 0
              ? 'is-down'
              : ''
        "
      >
        <span class="kpi-k">累计总盈亏</span>
        <strong class="kpi-v" :class="pctToneClass(totalReturnPct)">
          {{ formatSignedPct(totalReturnPct, 2) }}
        </strong>
        <span class="kpi-sub" :class="pctToneClass(totalReturnYuan)">
          {{ totalReturnYuan >= 0 ? '+' : '' }}{{ formatYuan(totalReturnYuan) }}
        </span>
      </div>
      <div class="kpi-card">
        <span class="kpi-k">A 股分仓资产</span>
        <strong class="kpi-v">{{ formatYuan(stockValue) }}</strong>
        <span class="kpi-sub">占总资产 {{ ((stockValue / Math.max(1, totalMarketValue)) * 100).toFixed(1) }}%</span>
      </div>
      <div class="kpi-card">
        <span class="kpi-k">ETF + 国债资产</span>
        <strong class="kpi-v">{{ formatYuan(etfValue + bondValue) }}</strong>
        <span class="kpi-sub">可用现金 {{ formatYuan(cashValue) }}</span>
      </div>
    </section>

    <!-- 2. Asset Allocation Strip -->
    <section class="panel-card alloc-card tabular-nums">
      <div class="alloc-head">
        <span class="sec-title">资产分布结构</span>
        <div class="alloc-legends">
          <span v-for="seg in allocSegments" :key="seg.key" class="alloc-leg">
            <i class="leg-swatch" :class="seg.cls" />
            <span>{{ seg.label }}</span>
            <b>{{ seg.pct.toFixed(1) }}%</b>
          </span>
        </div>
      </div>
      <div class="alloc-bar">
        <span
          v-for="seg in allocSegments"
          :key="seg.key"
          v-show="seg.pct > 0.2"
          class="alloc-seg"
          :class="seg.cls"
          :style="{ width: `${seg.pct}%` }"
          :title="`${seg.label} ${formatYuan(seg.value)} (${seg.pct.toFixed(1)}%)`"
        />
      </div>
    </section>

    <!-- 3. Interactive Real NAV Curve -->
    <section v-if="navPts.length >= 2" class="panel-card">
      <div class="card-head">
        <div class="nav-title-wrap">
          <h3 class="sec-title">实盘累计净值走势</h3>
          <span class="muted-xs tabular-nums">
            {{ navPts[0].date }} ~ {{ navPts[navPts.length - 1].date }}（{{ navPts.length }} 次打卡）
          </span>
        </div>
        <div v-if="navHoverInfo" class="nav-readout tabular-nums">
          <span>{{ navHoverInfo.date }}</span>
          <span>净值 <b>{{ navHoverInfo.nav.toFixed(4) }}</b></span>
          <span :class="pctToneClass(navHoverInfo.retPct)">
            {{ formatSignedPct(navHoverInfo.retPct, 2) }}
          </span>
          <span>{{ formatYuan(navHoverInfo.totalValue) }}</span>
        </div>
        <span v-else class="muted-xs">移动鼠标查看每日净值</span>
      </div>

      <svg
        :viewBox="`0 0 ${NAV_W} ${NAV_H}`"
        class="nav-svg"
        preserveAspectRatio="none"
        @mousemove="onNavMove"
        @mouseleave="navHoverIdx = null"
      >
        <defs>
          <linearGradient id="v14LedgerNavFill" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="var(--color-up)" stop-opacity="0.22" />
            <stop offset="100%" stop-color="var(--color-up)" stop-opacity="0.01" />
          </linearGradient>
        </defs>
        <g v-for="t in navTicks" :key="t.label">
          <line
            :x1="PAD_L"
            :x2="NAV_W - PAD_R"
            :y1="t.y"
            :y2="t.y"
            stroke="var(--color-border-0)"
            stroke-dasharray="3 3"
          />
          <text :x="PAD_L - 6" :y="t.y + 3" text-anchor="end" class="svg-axis-txt">{{ t.label }}</text>
        </g>
        <line
          :x1="PAD_L"
          :x2="NAV_W - PAD_R"
          :y1="navY(1)"
          :y2="navY(1)"
          stroke="var(--color-border-1)"
          stroke-dasharray="4 3"
        />
        <path :d="navAreaPath" fill="url(#v14LedgerNavFill)" />
        <path :d="navLinePath" fill="none" stroke="var(--color-up)" stroke-width="2" />
        <g v-if="navHoverInfo">
          <line
            :x1="navHoverInfo.x"
            :x2="navHoverInfo.x"
            :y1="PAD_T"
            :y2="NAV_H - PAD_B"
            stroke="var(--color-border-1)"
          />
          <circle
            :cx="navHoverInfo.x"
            :cy="navHoverInfo.y"
            r="4"
            fill="var(--color-up)"
            stroke="var(--color-surface-1)"
            stroke-width="1.5"
          />
        </g>
      </svg>
    </section>

    <!-- 4. Current Real Holdings -->
    <section class="panel-card">
      <div class="card-head">
        <div class="card-head-left">
          <h3 class="sec-title">当前实盘持仓</h3>
          <div v-if="holdingRows.length > 0" class="qd-seg">
            <button
              type="button"
              class="qd-seg-btn"
              :class="{ active: holdingFilter === 'all' }"
              @click="holdingFilter = 'all'"
            >
              全部 ({{ holdingRows.length }})
            </button>
            <button
              type="button"
              class="qd-seg-btn"
              :class="{ active: holdingFilter === 'stock' }"
              @click="holdingFilter = 'stock'"
            >
              股票分仓
            </button>
            <button
              type="button"
              class="qd-seg-btn"
              :class="{ active: holdingFilter === 'all_weather_etf' }"
              @click="holdingFilter = 'all_weather_etf'"
            >
              全天候ETF
            </button>
            <button
              type="button"
              class="qd-seg-btn"
              :class="{ active: holdingFilter === 'parking_bond' }"
              @click="holdingFilter = 'parking_bond'"
            >
              国债避险
            </button>
          </div>
        </div>
        <div class="head-actions">
          <button
            type="button"
            class="act-btn"
            :disabled="syncingWatchlist || holdingRows.length === 0"
            @click="emit('sync-watchlist')"
          >
            <FolderSync :size="12" aria-hidden="true" />
            <span>同步到自选分组</span>
          </button>
          <button type="button" class="act-btn danger" @click="showResetConfirm = true">
            <RotateCcw :size="12" aria-hidden="true" />
            <span>重置账本</span>
          </button>
        </div>
      </div>

      <div v-if="holdingRows.length === 0" class="empty-box">
        <p>尚无实盘持仓记录。在「今日指令」按单下单并点击「我已成交 · 打卡记账」后，持仓与成本线会自动记入此处。</p>
        <button type="button" class="empty-cta" @click="emit('go-today')">
          <span>前往今日指令</span>
          <ArrowRight :size="13" aria-hidden="true" />
        </button>
      </div>
      <div v-else-if="filteredHoldings.length === 0" class="empty-box">
        <p>当前分类下暂无持仓。</p>
      </div>
      <div v-else class="table-wrap">
        <table class="data-table tabular-nums">
          <thead>
            <tr>
              <th class="left">归属</th>
              <th class="left">标的</th>
              <th>持仓股数</th>
              <th>成本价</th>
              <th>参考现价</th>
              <th>参考市值</th>
              <th>浮盈亏</th>
              <th>建仓日</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="r in filteredHoldings"
              :key="`${r.group}-${r.code}`"
              @click="emit('open-stock', { code: r.code, market: 'CN', name: r.name })"
            >
              <td class="left"><span class="grp-tag">{{ r.group }}</span></td>
              <td class="left">
                <span class="name-cell">
                  <span>{{ r.name }}</span>
                  <span class="code-sub">{{ r.code }}</span>
                  <ArrowUpRight :size="11" class="jump-ico" aria-hidden="true" />
                </span>
              </td>
              <td class="num-sec">{{ r.shares.toLocaleString('zh-CN') }}</td>
              <td class="num-sec">{{ r.costPrice.toFixed(3) }}</td>
              <td class="bold" :class="pctToneClass(r.pnlPct)">{{ r.refPrice.toFixed(3) }}</td>
              <td class="bold">{{ formatYuan(r.marketValue) }}</td>
              <td>
                <span
                  class="pnl-pill qd-pct-pill qd-tbl-pct"
                  :class="[pctToneClass(r.pnlPct), { 'is-extreme': Math.abs(r.pnlPct) >= 9.5 }]"
                >
                  {{ formatSignedPct(r.pnlPct, 2) }}
                </span>
              </td>
              <td class="muted">{{ r.entryDate }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <!-- 5. Execution Ledger -->
    <section class="panel-card">
      <div class="card-head">
        <h3 class="sec-title">真实成交流水（{{ ledgerReversed.length }} 笔）</h3>
        <span class="muted-xs">双向云同步至桌面端与手机 PWA</span>
      </div>
      <div v-if="ledgerReversed.length === 0" class="empty-box compact">
        暂无已打卡成交记录。
      </div>
      <div v-else class="table-wrap ledger-scroll">
        <table class="data-table tabular-nums">
          <thead>
            <tr>
              <th class="left">日期</th>
              <th>方向</th>
              <th>归属</th>
              <th class="left">标的</th>
              <th>股数</th>
              <th>成交价</th>
              <th>成交额</th>
              <th>预估费税</th>
              <th class="left">备注</th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="entry in ledgerReversed"
              :key="entry.id"
              @click="emit('open-stock', { code: entry.code, market: 'CN', name: entry.name })"
            >
              <td class="left muted">{{ entry.date }}</td>
              <td>
                <span class="side-pill" :class="entry.action === 'buy' ? 'buy' : 'sell'">
                  {{ entry.action === 'buy' ? '买入' : '卖出' }}
                </span>
              </td>
              <td><span class="grp-tag">{{ engineLabel(entry.engine, entry.tranche_id) }}</span></td>
              <td class="left">
                <span class="name-cell">
                  <span>{{ entry.name }}</span>
                  <span class="code-sub">{{ entry.code }}</span>
                </span>
              </td>
              <td class="num-sec">{{ entry.shares.toLocaleString('zh-CN') }}</td>
              <td class="num-sec">{{ entry.price.toFixed(3) }}</td>
              <td class="bold">{{ formatYuan(entry.amount) }}</td>
              <td class="muted">{{ formatYuan(entry.fee) }}</td>
              <td class="left note-cell">{{ entry.note }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <ConfirmDialog
      :show="showResetConfirm"
      title="重置 V14 实盘账本？"
      description="将清空当前 A/B/C/D 分仓持仓、ETF 持仓、净值曲线与成交流水，现金恢复为当前设置的总本金（策略方案配置保留）。此操作不可撤销。"
      confirm-text="确认重置"
      @close="showResetConfirm = false"
      @confirm="handleConfirmReset"
    />
  </div>
</template>

<style scoped>
.ledger-wrap {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.kpi-row {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 12px;
}

.kpi-card {
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 12px;
  padding: 14px 16px;
  box-shadow: var(--shadow-sm);
  display: flex;
  flex-direction: column;
  gap: 5px;
}
.kpi-card.is-up {
  border-color: color-mix(in srgb, var(--color-up) 26%, var(--color-border-0));
  background: linear-gradient(
    135deg,
    color-mix(in srgb, var(--color-up) 6%, var(--color-surface-1)),
    var(--color-surface-1)
  );
}
.kpi-card.is-down {
  border-color: color-mix(in srgb, var(--color-down) 26%, var(--color-border-0));
  background: linear-gradient(
    135deg,
    color-mix(in srgb, var(--color-down) 6%, var(--color-surface-1)),
    var(--color-surface-1)
  );
}
.kpi-k { font-size: 11.5px; color: var(--color-text-tertiary); }
.kpi-v { font-family: var(--font-mono); font-size: 21px; font-weight: 700; color: var(--color-text-primary); line-height: 1.2; }
.kpi-sub { font-size: 11.5px; color: var(--color-text-secondary); }

.panel-card {
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 12px;
  padding: 16px 18px;
  box-shadow: var(--shadow-sm);
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.alloc-card { gap: 10px; padding: 13px 18px; }
.alloc-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}
.alloc-legends {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  font-size: 11.5px;
  color: var(--color-text-secondary);
}
.alloc-leg { display: inline-flex; align-items: center; gap: 5px; }
.alloc-leg b { font-family: var(--font-mono); color: var(--color-text-primary); }
.leg-swatch { width: 8px; height: 8px; border-radius: 2px; display: inline-block; }

.alloc-bar {
  display: flex;
  height: 8px;
  border-radius: 99px;
  overflow: hidden;
  gap: 2px;
  background: var(--color-surface-2);
}
.alloc-seg { transition: width var(--transition-normal); }
.seg-stock { background: var(--color-up); }
.seg-etf { background: var(--color-accent); }
.seg-bond { background: var(--color-down); }
.seg-cash { background: var(--color-border-1); }

.card-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}
.card-head-left,
.nav-title-wrap {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}
.sec-title { margin: 0; font-size: 13.5px; font-weight: 700; color: var(--color-text-primary); }
.muted-xs { font-size: 11.5px; color: var(--color-text-tertiary); }
.head-actions { display: inline-flex; align-items: center; gap: 7px; }

.nav-readout {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--color-text-secondary);
}
.nav-readout b { color: var(--color-text-primary); }
.nav-svg { width: 100%; height: 160px; display: block; cursor: crosshair; }
.svg-axis-txt { font-size: 10px; fill: var(--color-text-tertiary); font-family: var(--font-mono); }

.act-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 27px;
  padding: 0 10px;
  border-radius: 7px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11.5px;
  cursor: pointer;
}
.act-btn:hover:not(:disabled) { color: var(--color-text-primary); border-color: var(--color-accent); }
.act-btn.danger:hover:not(:disabled) { color: var(--color-error); border-color: var(--color-error-border); }
.act-btn:disabled { opacity: 0.5; cursor: not-allowed; }

.empty-box {
  padding: 28px 16px;
  text-align: center;
  color: var(--color-text-tertiary);
  font-size: 12.5px;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 12px;
}
.empty-box.compact { padding: 18px 12px; }
.empty-box p { margin: 0; max-width: 460px; line-height: 1.6; }
.empty-cta {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 30px;
  padding: 0 14px;
  border: 1px solid var(--color-accent);
  border-radius: 7px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}

.table-wrap { overflow-x: auto; }
.ledger-scroll { max-height: 360px; overflow-y: auto; }

.data-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}
.data-table th {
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
.data-table td {
  padding: 8px;
  text-align: right;
  border-bottom: 1px solid var(--color-border-0);
  white-space: nowrap;
  vertical-align: middle;
}
.data-table th.left,
.data-table td.left { text-align: left; }
.data-table tbody tr { cursor: pointer; transition: background var(--transition-fast); }
.data-table tbody tr:nth-child(even) {
  background: color-mix(in srgb, var(--color-surface-2) 52%, transparent);
}
.data-table tbody tr:hover { background: var(--color-bg-elevated); }

.grp-tag {
  padding: 2px 6px;
  border-radius: 5px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-sans);
}
.name-cell {
  font-family: var(--font-sans);
  font-weight: 600;
  display: inline-flex;
  align-items: center;
  gap: 5px;
}
.code-sub { font-family: var(--font-mono); font-size: 11px; color: var(--color-text-tertiary); font-weight: 400; }
.jump-ico { color: var(--color-text-tertiary); opacity: 0.65; }
.data-table td.note-cell { font-family: var(--font-sans); color: var(--color-text-secondary); }
.data-table td.num-sec { color: var(--color-text-secondary); }

.pnl-pill {
  padding: 2px 7px;
  border-radius: 5px;
  font-size: 11.5px;
  font-weight: 600;
}

.side-pill {
  padding: 2px 7px;
  border-radius: 5px;
  font-family: var(--font-sans);
  font-size: 11px;
  font-weight: 600;
}
.side-pill.buy { background: var(--color-up-bg); color: var(--color-up); }
.side-pill.sell { background: var(--color-down-bg); color: var(--color-down); }

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.muted { color: var(--color-text-tertiary); }
.bold { font-weight: 700; }

@media (max-width: 1080px) {
  .kpi-row { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}
</style>
