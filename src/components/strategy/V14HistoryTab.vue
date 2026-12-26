<script setup lang="ts">
import { computed, ref } from 'vue';
import { ArrowUpRight, Search, SlidersHorizontal } from '@lucide/vue';
import type { V14HistoryResponse, V14Tier } from '@/types';
import {
  formatSignedPct,
  pctToneClass,
  v14TierMeta,
} from '@/utils/strategyFormat';

const props = defineProps<{
  history: V14HistoryResponse | null;
  loading: boolean;
  activeTier: V14Tier;
  excludeStar688: boolean;
}>();

const emit = defineEmits<{
  'select-tier': [tier: V14Tier];
  'open-config': [];
  'open-stock': [target: { code: string; market: string; name?: string }];
}>();

// ── Equity & Drawdown Pure-SVG Geometry ──
const SVG_W = 860;
const EQ_H = 228;
const DD_H = 92;
const PAD_L = 48;
const PAD_R = 14;
const PAD_T = 14;
const PAD_B = 22;

const hoverIndex = ref<number | null>(null);
const tradeYear = ref<string>('ALL');
const tradeFilter = ref<'ALL' | 'BUY' | 'SELL'>('ALL');
const tradeSearch = ref('');
const visibleTradeLimit = ref(120);

const dates = computed(() => props.history?.dates ?? []);
const selected = computed(() => props.history?.selected ?? null);
const hs300 = computed(() => props.history?.benchmarks?.hs300 ?? []);
const zz1000 = computed(() => props.history?.benchmarks?.zz1000 ?? []);
const activeTierInfo = computed(() => v14TierMeta(props.activeTier));

const plotW = SVG_W - PAD_L - PAD_R;

function xAt(idx: number, total: number): number {
  if (total <= 1) return PAD_L;
  return PAD_L + (idx / (total - 1)) * plotW;
}

const eqBounds = computed(() => {
  const nav = selected.value?.nav ?? [];
  const allVals = [...nav, ...hs300.value, ...zz1000.value].filter((v) => Number.isFinite(v));
  if (allVals.length === 0) return { min: 0.8, max: 1.5 };
  const min = Math.min(...allVals);
  const max = Math.max(...allVals);
  const pad = Math.max(0.08, (max - min) * 0.08);
  return { min: Math.max(0.3, min - pad), max: max + pad };
});

function eqY(v: number): number {
  const { min, max } = eqBounds.value;
  const ratio = (v - min) / Math.max(1e-6, max - min);
  return PAD_T + (1 - ratio) * (EQ_H - PAD_T - PAD_B);
}

const ddMin = computed(() => {
  const dd = selected.value?.drawdown ?? [];
  if (dd.length === 0) return -25;
  const lowest = Math.min(0, ...dd);
  return Math.min(-10, Math.floor((lowest - 2) / 5) * 5);
});

function ddY(v: number): number {
  const min = ddMin.value;
  const ratio = (v - 0) / Math.min(-1e-6, min);
  return 10 + Math.max(0, Math.min(1, ratio)) * (DD_H - 28);
}

function buildLinePath(series: readonly number[], yFn: (v: number) => number): string {
  const n = series.length;
  if (n === 0) return '';
  let d = '';
  for (let i = 0; i < n; i++) {
    const x = xAt(i, n).toFixed(1);
    const y = yFn(series[i]).toFixed(1);
    d += i === 0 ? `M${x},${y}` : `L${x},${y}`;
  }
  return d;
}

function buildAreaPath(series: readonly number[], yFn: (v: number) => number, baseY: number): string {
  const n = series.length;
  if (n === 0) return '';
  const line = buildLinePath(series, yFn);
  const xLast = xAt(n - 1, n).toFixed(1);
  const xFirst = xAt(0, n).toFixed(1);
  return `${line}L${xLast},${baseY.toFixed(1)}L${xFirst},${baseY.toFixed(1)}Z`;
}

const v14LinePath = computed(() => buildLinePath(selected.value?.nav ?? [], eqY));
const v14AreaPath = computed(() => buildAreaPath(selected.value?.nav ?? [], eqY, EQ_H - PAD_B));
const hs300LinePath = computed(() => buildLinePath(hs300.value, eqY));
const zz1000LinePath = computed(() => buildLinePath(zz1000.value, eqY));
const ddAreaPath = computed(() => buildAreaPath(selected.value?.drawdown ?? [], ddY, 10));
const ddLinePath = computed(() => buildLinePath(selected.value?.drawdown ?? [], ddY));

const eqTicks = computed(() => {
  const { min, max } = eqBounds.value;
  const steps = 4;
  return Array.from({ length: steps + 1 }, (_, i) => {
    const v = min + ((max - min) * i) / steps;
    return { val: v, label: `${(v * 10).toFixed(0)}万`, y: eqY(v) };
  });
});

const ddTicks = computed(() => {
  const min = ddMin.value;
  const mid = Math.round(min / 2);
  return [
    { val: 0, label: '0%', y: ddY(0) },
    { val: mid, label: `${mid}%`, y: ddY(mid) },
    { val: min, label: `${min}%`, y: ddY(min) },
  ];
});

const yearMarkers = computed(() => {
  const list = dates.value;
  const out: Array<{ label: string; x: number }> = [];
  let prevYear = '';
  for (let i = 0; i < list.length; i++) {
    const yr = list[i].slice(0, 4);
    if (yr !== prevYear) {
      prevYear = yr;
      out.push({ label: yr, x: xAt(i, list.length) });
    }
  }
  return out;
});

function onSvgPointerMove(e: MouseEvent) {
  const svg = e.currentTarget as SVGSVGElement | null;
  const n = dates.value.length;
  if (!svg || n < 2) return;
  const rect = svg.getBoundingClientRect();
  const relX = ((e.clientX - rect.left) / Math.max(1, rect.width)) * SVG_W;
  const ratio = Math.max(0, Math.min(1, (relX - PAD_L) / plotW));
  hoverIndex.value = Math.round(ratio * (n - 1));
}

const hoverInfo = computed(() => {
  const idx = hoverIndex.value;
  const sel = selected.value;
  if (idx == null || !sel || idx < 0 || idx >= dates.value.length) return null;
  const nav = sel.nav[idx] ?? 1;
  const dd = sel.drawdown[idx] ?? 0;
  const h3 = hs300.value[idx] ?? 1;
  const z1 = zz1000.value[idx] ?? 1;
  return {
    idx,
    x: xAt(idx, dates.value.length),
    y: eqY(nav),
    ddY: ddY(dd),
    date: dates.value[idx],
    wan: (nav * 10).toFixed(2),
    ddPct: dd.toFixed(1),
    hs300Wan: (h3 * 10).toFixed(2),
    zz1000Wan: (z1 * 10).toFixed(2),
  };
});

const annualMaxAbs = computed(() => {
  const rows = selected.value?.annual_returns ?? [];
  return Math.max(15, ...rows.map(([, v]) => Math.abs(v)));
});

const summariesForScope = computed(() => {
  const all = props.history?.all_summaries ?? [];
  return all.filter((s) => s.exclude_688 === props.excludeStar688);
});

const tradeYears = computed(() => {
  const set = new Set<string>();
  for (const t of props.history?.recent_trades ?? []) {
    set.add(t.date.slice(0, 4));
  }
  return [...set].sort((a, b) => b.localeCompare(a));
});

const allFilteredTrades = computed(() => {
  const list = props.history?.recent_trades ?? [];
  const q = tradeSearch.value.trim().toLowerCase();
  return list.filter((t) => {
    if (tradeYear.value !== 'ALL' && !t.date.startsWith(tradeYear.value)) return false;
    if (tradeFilter.value !== 'ALL' && t.action !== tradeFilter.value) return false;
    if (!q) return true;
    return t.code.toLowerCase().includes(q) || t.name.toLowerCase().includes(q);
  });
});

const filteredTrades = computed(() => allFilteredTrades.value.slice(0, visibleTradeLimit.value));

const liveSeriesKey = computed(
  () => `${props.activeTier}_${props.excludeStar688 ? 'no688' : 'all'}`,
);
</script>

<template>
  <div class="hist-wrap">
    <div v-if="loading && !history" class="hist-empty">正在载入封板 6 年回测基线数据…</div>

    <template v-else-if="history && selected">
      <!-- Scope & Honesty Strip -->
      <section class="scope-strip">
        <div class="scope-left tabular-nums">
          <span class="scope-pill">封板 6 年基线</span>
          <span>{{ history.period_start }} ~ {{ history.period_end }}</span>
          <span class="sep">·</span>
          <span>{{ excludeStar688 ? '普通户口径（不含科创688）' : '全市场口径（含科创688）' }}</span>
          <span class="sep">·</span>
          <span>{{ history.cost_desc }}</span>
        </div>
        <button type="button" class="scope-cfg-btn" @click="emit('open-config')">
          <SlidersHorizontal :size="12" aria-hidden="true" />
          <span>调整方案 / 口径</span>
        </button>
      </section>

      <!-- KPI Strip -->
      <section class="kpi-grid tabular-nums">
        <div class="kpi-card highlight">
          <span class="kpi-label">10 万 6 年终值</span>
          <strong class="kpi-val up">{{ selected.final_wan.toFixed(1) }} 万</strong>
          <span class="kpi-sub">{{ activeTierInfo.title }} {{ activeTierInfo.code }} · {{ activeTierInfo.split }}</span>
        </div>
        <div class="kpi-card">
          <span class="kpi-label">复合年化收益</span>
          <strong class="kpi-val up">+{{ selected.cagr_pct.toFixed(1) }}%</strong>
          <span class="kpi-sub">近 2 年样本外 +{{ selected.oos_cagr_pct.toFixed(1) }}%</span>
        </div>
        <div class="kpi-card">
          <span class="kpi-label">6 年最大回撤</span>
          <strong class="kpi-val down">{{ selected.max_dd_pct.toFixed(1) }}%</strong>
          <span class="kpi-sub">24 初微盘股灾 {{ selected.crash24_dd_pct.toFixed(1) }}%</span>
        </div>
        <div class="kpi-card">
          <span class="kpi-label">收益回撤比 (卡玛)</span>
          <strong class="kpi-val">{{ selected.calmar.toFixed(2) }}</strong>
          <span class="kpi-sub">夏普比率 {{ selected.sharpe.toFixed(2) }}</span>
        </div>
      </section>

      <!-- Interactive Equity + Drawdown SVG Chart -->
      <section class="hist-card">
        <div class="chart-head">
          <div class="chart-title-row">
            <h3 class="sec-title">6 年净值曲线与水下回撤（起点 10 万）</h3>
            <div class="chart-legend tabular-nums">
              <span class="leg-item"><i class="leg-dot v14" />{{ activeTierInfo.title }} {{ activeTierInfo.code }}</span>
              <span class="leg-item"><i class="leg-dot hs300" />沪深300</span>
              <span class="leg-item"><i class="leg-dot zz1000" />中证1000</span>
            </div>
          </div>
          <div v-if="hoverInfo" class="hover-readout tabular-nums">
            <span class="hr-date">{{ hoverInfo.date }}</span>
            <span class="up">策略 <b>{{ hoverInfo.wan }}万</b></span>
            <span class="down">回撤 <b>{{ hoverInfo.ddPct }}%</b></span>
            <span class="muted">沪深300 {{ hoverInfo.hs300Wan }}万</span>
            <span class="muted">中证1000 {{ hoverInfo.zz1000Wan }}万</span>
          </div>
          <div v-else class="hover-readout muted">移动鼠标查看任意交易日净值与回撤</div>
        </div>

        <div class="svg-stage">
          <svg
            :viewBox="`0 0 ${SVG_W} ${EQ_H}`"
            class="equity-svg"
            preserveAspectRatio="none"
            @mousemove="onSvgPointerMove"
            @mouseleave="hoverIndex = null"
          >
            <defs>
              <linearGradient id="v14EqFill" x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stop-color="var(--color-up)" stop-opacity="0.22" />
                <stop offset="100%" stop-color="var(--color-up)" stop-opacity="0.01" />
              </linearGradient>
            </defs>

            <g v-for="t in eqTicks" :key="t.label">
              <line
                :x1="PAD_L"
                :x2="SVG_W - PAD_R"
                :y1="t.y"
                :y2="t.y"
                stroke="var(--color-border-0)"
                stroke-dasharray="3 3"
              />
              <text :x="PAD_L - 6" :y="t.y + 3" text-anchor="end" class="svg-axis-txt">
                {{ t.label }}
              </text>
            </g>

            <g v-for="ym in yearMarkers" :key="ym.label">
              <line
                :x1="ym.x"
                :x2="ym.x"
                :y1="PAD_T"
                :y2="EQ_H - PAD_B"
                stroke="var(--color-border-0)"
                stroke-opacity="0.5"
              />
              <text :x="ym.x + 3" :y="EQ_H - 6" class="svg-axis-txt">{{ ym.label }}</text>
            </g>

            <path :d="v14AreaPath" fill="url(#v14EqFill)" />
            <path :d="hs300LinePath" fill="none" stroke="var(--color-text-tertiary)" stroke-width="1.3" stroke-dasharray="4 3" />
            <path :d="zz1000LinePath" fill="none" stroke="var(--color-accent)" stroke-width="1.3" stroke-opacity="0.7" />
            <path :d="v14LinePath" fill="none" stroke="var(--color-up)" stroke-width="2.1" />

            <g v-if="hoverInfo">
              <line
                :x1="hoverInfo.x"
                :x2="hoverInfo.x"
                :y1="PAD_T"
                :y2="EQ_H - PAD_B"
                stroke="var(--color-border-1)"
                stroke-width="1"
              />
              <circle
                :cx="hoverInfo.x"
                :cy="hoverInfo.y"
                r="4"
                fill="var(--color-up)"
                stroke="var(--color-surface-1)"
                stroke-width="1.5"
              />
            </g>
          </svg>

          <svg
            :viewBox="`0 0 ${SVG_W} ${DD_H}`"
            class="dd-svg"
            preserveAspectRatio="none"
            @mousemove="onSvgPointerMove"
            @mouseleave="hoverIndex = null"
          >
            <g v-for="t in ddTicks" :key="t.label">
              <line
                :x1="PAD_L"
                :x2="SVG_W - PAD_R"
                :y1="t.y"
                :y2="t.y"
                stroke="var(--color-border-0)"
                stroke-dasharray="2 3"
              />
              <text :x="PAD_L - 6" :y="t.y + 3" text-anchor="end" class="svg-axis-txt">
                {{ t.label }}
              </text>
            </g>
            <path :d="ddAreaPath" fill="var(--color-down-bg)" />
            <path :d="ddLinePath" fill="none" stroke="var(--color-down)" stroke-width="1.4" />
            <g v-if="hoverInfo">
              <line
                :x1="hoverInfo.x"
                :x2="hoverInfo.x"
                :y1="10"
                :y2="DD_H - 16"
                stroke="var(--color-border-1)"
                stroke-width="1"
              />
              <circle :cx="hoverInfo.x" :cy="hoverInfo.ddY" r="3.2" fill="var(--color-down)" />
            </g>
          </svg>
        </div>
      </section>

      <!-- Annual Returns + 6-Tier Comparison -->
      <div class="hist-two-col">
        <section class="hist-card">
          <h3 class="sec-title">2021~2026 逐年收益表现</h3>
          <div class="annual-bars tabular-nums">
            <div v-for="[yr, val] in selected.annual_returns" :key="yr" class="annual-row">
              <span class="annual-yr">{{ yr }}</span>
              <div class="annual-track">
                <div
                  class="annual-fill"
                  :class="val >= 0 ? 'up-fill' : 'down-fill'"
                  :style="{ width: `${Math.max(4, (Math.abs(val) / annualMaxAbs) * 100)}%` }"
                />
              </div>
              <span class="annual-val" :class="pctToneClass(val)">
                {{ formatSignedPct(val, 1) }}
              </span>
            </div>
          </div>
          <p class="annual-note">
            2021 起步自 4 月末；全部回测按次日 14:55 尾盘涨跌停校验及 0.30% 双边滑点计算。
          </p>
        </section>

        <section class="hist-card">
          <div class="card-head-inline">
            <h3 class="sec-title">6 大配置方案横向对比</h3>
            <span class="muted-xs">点击任意方案直接切换</span>
          </div>
          <div class="tier-table-wrap">
            <table class="mini-table tabular-nums">
              <thead>
                <tr>
                  <th class="left">方案</th>
                  <th>10万变</th>
                  <th>年化</th>
                  <th>最大回撤</th>
                  <th>卡玛</th>
                  <th>24股灾</th>
                </tr>
              </thead>
              <tbody>
                <tr
                  v-for="s in summariesForScope"
                  :key="s.key"
                  :class="{ active: s.tier === activeTier }"
                  @click="emit('select-tier', s.tier as V14Tier)"
                >
                  <td class="left">
                    <span class="tier-name-cell">
                      <span>{{ v14TierMeta(s.tier as V14Tier).shortLabel }}</span>
                      <span v-if="s.tier === 'd5_dom60'" class="rec-tag">推荐</span>
                    </span>
                  </td>
                  <td class="up bold">{{ s.final_wan.toFixed(1) }}万</td>
                  <td class="up">+{{ s.cagr_pct.toFixed(1) }}%</td>
                  <td class="down">{{ s.max_dd_pct.toFixed(1) }}%</td>
                  <td>{{ s.calmar.toFixed(2) }}</td>
                  <td class="down">{{ s.crash24_dd_pct.toFixed(1) }}%</td>
                </tr>
              </tbody>
            </table>
          </div>
        </section>
      </div>

      <!-- Post-Launch Out-of-Sample Live Track -->
      <section class="hist-card">
        <div class="card-head-inline">
          <h3 class="sec-title">上线后实盘样本外每日跟踪</h3>
          <span class="muted-xs">每个交易日 15:25 自动永久记录，零事后回填</span>
        </div>
        <div v-if="history.live_track.length > 0" class="tier-table-wrap">
          <table class="mini-table tabular-nums">
            <thead>
              <tr>
                <th class="left">交易日</th>
                <th>温度计</th>
                <th>目标股仓</th>
                <th>当前方案净值</th>
                <th>沪深300</th>
                <th>中证1000</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="pt in [...history.live_track].reverse().slice(0, 30)" :key="pt.date">
                <td class="left muted">{{ pt.date }}</td>
                <td :class="pt.thermo_score >= 65 ? 'up' : pt.thermo_score <= 35 ? 'down' : 'warn'">
                  {{ pt.thermo_score }} 分
                </td>
                <td class="num-sec">{{ pt.target_equity_pct }}%</td>
                <td
                  class="bold"
                  :class="pctToneClass(((pt.nav_by_series[liveSeriesKey] ?? 1) - 1) * 100)"
                >
                  {{ (pt.nav_by_series[liveSeriesKey] ?? 1).toFixed(4) }}
                </td>
                <td class="num-sec">{{ pt.hs300_nav.toFixed(4) }}</td>
                <td class="num-sec">{{ pt.zz1000_nav.toFixed(4) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <p v-else class="live-track-hint">
          当前尚未产生上线后实盘跟踪记录。部署服务端或执行每日收盘同步后，每天 15:25 会自动追加实盘样本外净值点。
        </p>
      </section>

      <!-- Full 6-Year Historical Trades Log -->
      <section class="hist-card">
        <div class="trades-head">
          <h3 class="sec-title">
            {{ history.period_start.slice(0, 4) }}~{{ history.period_end.slice(0, 4) }} 历史真实调仓明细
            <span class="muted-xs tabular-nums">（{{ allFilteredTrades.length }} 笔 · 点击标的看 K 线）</span>
          </h3>
          <div class="trades-controls">
            <div class="qd-seg">
              <button
                type="button"
                class="qd-seg-btn"
                :class="{ active: tradeYear === 'ALL' }"
                @click="tradeYear = 'ALL'; visibleTradeLimit = 120"
              >
                全部
              </button>
              <button
                v-for="yr in tradeYears"
                :key="yr"
                type="button"
                class="qd-seg-btn tabular-nums"
                :class="{ active: tradeYear === yr }"
                @click="tradeYear = yr; visibleTradeLimit = 200"
              >
                {{ yr }}
              </button>
            </div>
            <div class="qd-seg">
              <button
                v-for="f in (['ALL', 'BUY', 'SELL'] as const)"
                :key="f"
                type="button"
                class="qd-seg-btn"
                :class="{ active: tradeFilter === f }"
                @click="tradeFilter = f; visibleTradeLimit = 120"
              >
                {{ f === 'ALL' ? '买卖' : f === 'BUY' ? '买入' : '卖出' }}
              </button>
            </div>
            <div class="search-box">
              <Search :size="12" aria-hidden="true" />
              <input
                v-model="tradeSearch"
                type="text"
                placeholder="筛选代码/名称"
                class="search-input"
              />
            </div>
          </div>
        </div>

        <div class="trades-table-wrap">
          <table class="mini-table tabular-nums">
            <thead>
              <tr>
                <th class="left">日期</th>
                <th>分仓</th>
                <th>方向</th>
                <th class="left">标的</th>
                <th>参考价</th>
                <th>单笔盈亏</th>
                <th>温度</th>
                <th class="left">调仓原因</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="(t, i) in filteredTrades"
                :key="`${t.date}-${t.tranche}-${t.code}-${t.action}-${i}`"
                @click="emit('open-stock', { code: t.code, market: 'CN', name: t.name })"
              >
                <td class="left muted">{{ t.date }}</td>
                <td><span class="tranche-pill">{{ t.tranche }}仓</span></td>
                <td>
                  <span class="act-pill" :class="t.action === 'BUY' ? 'buy' : 'sell'">
                    {{ t.action === 'BUY' ? '买入' : '卖出' }}
                  </span>
                </td>
                <td class="left">
                  <span class="stock-link">
                    <span>{{ t.name }}</span>
                    <span class="code-sub">{{ t.code }}</span>
                    <ArrowUpRight :size="11" class="jump-ico" aria-hidden="true" />
                  </span>
                </td>
                <td class="num-sec">{{ t.price.toFixed(2) }}</td>
                <td>
                  <span
                    v-if="t.ret_pct != null"
                    class="qd-pct-pill qd-tbl-pct"
                    :class="[pctToneClass(t.ret_pct), { 'is-extreme': Math.abs(t.ret_pct) >= 15 }]"
                  >
                    {{ formatSignedPct(t.ret_pct, 1) }}
                  </span>
                  <span v-else class="muted">--</span>
                </td>
                <td :class="t.thermo_score >= 65 ? 'up' : t.thermo_score <= 35 ? 'down' : 'num-sec'">
                  {{ t.thermo_score }}分
                </td>
                <td class="left reason-cell">{{ t.reason }}</td>
              </tr>
            </tbody>
          </table>
        </div>

        <div v-if="allFilteredTrades.length > filteredTrades.length" class="trades-more-bar tabular-nums">
          <span>已显示 {{ filteredTrades.length }} / {{ allFilteredTrades.length }} 笔</span>
          <button type="button" class="more-btn" @click="visibleTradeLimit += 200">再加载 200 笔</button>
          <button type="button" class="more-btn" @click="visibleTradeLimit = allFilteredTrades.length">显示全部</button>
        </div>
      </section>
    </template>
  </div>
</template>

<style scoped>
.hist-wrap {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.hist-empty {
  padding: 48px 16px;
  text-align: center;
  color: var(--color-text-tertiary);
  font-size: 13px;
}

.scope-strip {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 10px 16px;
  border-radius: 10px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
}

.scope-left {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 7px;
  font-size: 12px;
  color: var(--color-text-secondary);
}

.scope-pill {
  padding: 2px 8px;
  border-radius: 5px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 11px;
  font-weight: 600;
}

.sep { color: var(--color-text-tertiary); }

.scope-cfg-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 10px;
  border-radius: 7px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11.5px;
  font-weight: 500;
  cursor: pointer;
}
.scope-cfg-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
}

.kpi-grid {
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
.kpi-card.highlight {
  border-color: color-mix(in srgb, var(--color-up) 28%, var(--color-border-0));
  background: linear-gradient(135deg, color-mix(in srgb, var(--color-up) 6%, var(--color-surface-1)), var(--color-surface-1));
}
.kpi-label { font-size: 11.5px; color: var(--color-text-tertiary); }
.kpi-val { font-family: var(--font-mono); font-size: 22px; font-weight: 700; line-height: 1.2; color: var(--color-text-primary); }
.kpi-sub { font-size: 11px; color: var(--color-text-secondary); }

.hist-card {
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 12px;
  padding: 16px 18px;
  box-shadow: var(--shadow-sm);
}

.sec-title {
  margin: 0;
  font-size: 13.5px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.chart-head {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-bottom: 12px;
}
.chart-title-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.chart-legend {
  display: inline-flex;
  align-items: center;
  gap: 14px;
  font-size: 11.5px;
  color: var(--color-text-secondary);
}
.leg-item { display: inline-flex; align-items: center; gap: 5px; }
.leg-dot { display: inline-block; width: 10px; height: 3px; border-radius: 2px; }
.leg-dot.v14 { background: var(--color-up); }
.leg-dot.hs300 { background: var(--color-text-tertiary); }
.leg-dot.zz1000 { background: var(--color-accent); }

.hover-readout {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  font-size: 11.5px;
  font-family: var(--font-mono);
  min-height: 18px;
}
.hr-date { color: var(--color-text-primary); font-weight: 600; }

.svg-stage {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.equity-svg { width: 100%; height: 228px; display: block; cursor: crosshair; }
.dd-svg { width: 100%; height: 92px; display: block; cursor: crosshair; }
.svg-axis-txt { font-size: 10px; fill: var(--color-text-tertiary); font-family: var(--font-mono); }

.hist-two-col {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1.35fr);
  gap: 14px;
}

.annual-bars {
  margin-top: 14px;
  display: flex;
  flex-direction: column;
  gap: 9px;
}
.annual-row {
  display: grid;
  grid-template-columns: 42px 1fr 56px;
  align-items: center;
  gap: 8px;
  font-size: 12px;
}
.annual-yr { font-family: var(--font-mono); color: var(--color-text-secondary); }
.annual-track {
  height: 11px;
  border-radius: 99px;
  background: var(--color-surface-2);
  overflow: hidden;
}
.annual-fill { height: 100%; border-radius: 99px; }
.annual-fill.up-fill { background: var(--color-up); }
.annual-fill.down-fill { background: var(--color-down); }
.annual-val { font-family: var(--font-mono); font-weight: 600; text-align: right; }
.annual-note { margin: 14px 0 0; font-size: 11px; color: var(--color-text-tertiary); line-height: 1.55; }

.card-head-inline {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 10px;
}
.muted-xs { font-size: 11px; color: var(--color-text-tertiary); font-weight: 400; }

.tier-table-wrap,
.trades-table-wrap {
  overflow-x: auto;
}
.trades-table-wrap { max-height: 440px; overflow-y: auto; }

.trades-more-bar {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 10px;
  padding-top: 12px;
  font-size: 12px;
  color: var(--color-text-secondary);
}
.more-btn {
  height: 26px;
  padding: 0 10px;
  border-radius: 6px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 11.5px;
  cursor: pointer;
}
.more-btn:hover { border-color: var(--color-accent); color: var(--color-accent); }

.mini-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}
.mini-table th {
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
.mini-table td {
  padding: 8px;
  text-align: right;
  border-bottom: 1px solid var(--color-border-0);
  white-space: nowrap;
  vertical-align: middle;
}
.mini-table th.left,
.mini-table td.left { text-align: left; }
.mini-table tbody tr { cursor: pointer; transition: background var(--transition-fast); }
.mini-table tbody tr:nth-child(even) {
  background: color-mix(in srgb, var(--color-surface-2) 52%, transparent);
}
.mini-table tbody tr:hover { background: var(--color-bg-elevated); }
.mini-table tbody tr.active {
  background: var(--color-accent-dim);
}
.mini-table tbody tr.active td:first-child {
  box-shadow: inset 2px 0 0 var(--color-accent);
}

.tier-name-cell {
  font-family: var(--font-sans);
  font-weight: 600;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.rec-tag {
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--color-up-bg);
  color: var(--color-up);
  font-size: 10px;
  font-weight: 600;
}

.live-track-hint {
  margin: 0;
  font-size: 12px;
  color: var(--color-text-secondary);
  line-height: 1.6;
}

.trades-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 10px;
}
.trades-controls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.search-box {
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
.search-input {
  width: 112px;
  border: none;
  background: transparent;
  color: var(--color-text-primary);
  font-size: 11.5px;
  outline: none;
}

.tranche-pill {
  padding: 1px 6px;
  border-radius: 4px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
}
.act-pill {
  padding: 1px 6px;
  border-radius: 4px;
  font-size: 11px;
  font-weight: 600;
  font-family: var(--font-sans);
}
.act-pill.buy { background: var(--color-up-bg); color: var(--color-up); }
.act-pill.sell { background: var(--color-down-bg); color: var(--color-down); }

.stock-link {
  font-family: var(--font-sans);
  font-weight: 600;
  display: inline-flex;
  align-items: center;
  gap: 5px;
}
.code-sub { font-family: var(--font-mono); font-size: 11px; color: var(--color-text-tertiary); font-weight: 400; }
.jump-ico { color: var(--color-text-tertiary); opacity: 0.65; }
.mini-table td.reason-cell { font-family: var(--font-sans); color: var(--color-text-secondary); max-width: 240px; overflow: hidden; text-overflow: ellipsis; }
.mini-table td.num-sec { color: var(--color-text-secondary); }
.mini-table td.warn { color: var(--color-warning); font-weight: 600; }

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.muted { color: var(--color-text-tertiary); }
.bold { font-weight: 700; }

@media (max-width: 1080px) {
  .kpi-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .hist-two-col { grid-template-columns: 1fr; }
}
</style>
