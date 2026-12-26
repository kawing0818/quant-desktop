<script setup lang="ts">
import { computed } from 'vue';
import { NCard, NModal } from 'naive-ui';
import {
  ArrowUpRight,
  CheckCircle2,
  ExternalLink,
  ShieldCheck,
  X,
  XCircle,
} from '@lucide/vue';
import type { V14StockCandidate } from '@/types';
import { formatSignedPct, pctToneClass } from '@/utils/strategyFormat';

const props = defineProps<{
  stock: V14StockCandidate | null;
}>();

const emit = defineEmits<{
  close: [];
  'open-stock': [target: { code: string; market: string; name?: string }];
  'open-notice': [code: string];
}>();

const shieldItems = computed(() => {
  const s = props.stock?.shields;
  if (!s) return [];
  return [
    { label: '非 ST / 无退市警示', ok: s.non_st },
    { label: '扣非净利润为正', ok: s.profit_positive },
    { label: '经营现金流健康', ok: s.ocf_healthy },
    { label: '无预亏 / 首亏预告', ok: s.no_bad_forecast },
    { label: '30 日内无大额解禁', ok: s.no_major_unlock_30d },
    { label: '无大额高管减持', ok: s.no_heavy_insider_sell },
  ];
});

const factorItems = computed(() => {
  const f = props.stock?.factors;
  if (!f) return [];
  const rows: Array<{ label: string; pct: number }> = [
    { label: '冷门流动性溢价 (Amihud)', pct: Math.round(f.amihud_cold_pct * 100) },
    { label: '隔夜聪明钱吸筹', pct: Math.round(f.overnight_smart_pct * 100) },
    { label: '行业防拥挤度', pct: Math.round(f.industry_anti_crowd_pct * 100) },
    { label: '行业隔夜动量', pct: Math.round(f.industry_overnight_pct * 100) },
  ];
  if (f.chain_working_cap_pct != null) {
    rows.push({ label: '产业链占款优势 (AP-AR)', pct: Math.round(f.chain_working_cap_pct * 100) });
  }
  return rows;
});
</script>

<template>
  <NModal
    :show="stock !== null"
    :mask-closable="true"
    @update:show="!$event && emit('close')"
  >
    <NCard v-if="stock" class="diag-card" size="small" :bordered="true" role="dialog" aria-modal="true">
      <template #header>
        <div class="diag-head">
          <div class="diag-title-group">
            <span class="diag-rank tabular-nums">#{{ stock.rank }}</span>
            <span class="diag-name">{{ stock.name }}</span>
            <span class="diag-code tabular-nums">{{ stock.code }}</span>
            <span v-if="stock.industry" class="diag-ind">{{ stock.industry }}</span>
          </div>
          <button type="button" class="diag-close" aria-label="关闭体检" @click="emit('close')">
            <X :size="16" aria-hidden="true" />
          </button>
        </div>
      </template>

      <div class="diag-body">
        <!-- Metric Strip -->
        <div class="diag-kpis tabular-nums">
          <div class="dk-item">
            <span class="dk-k">现价</span>
            <strong class="dk-v">{{ stock.price.toFixed(2) }}</strong>
          </div>
          <div class="dk-item">
            <span class="dk-k">5日涨跌</span>
            <strong class="dk-v" :class="pctToneClass(stock.r5_pct)">
              {{ formatSignedPct(stock.r5_pct, 1) }}
            </strong>
          </div>
          <div class="dk-item">
            <span class="dk-k">流通市值</span>
            <strong class="dk-v">{{ stock.fmc_yi.toFixed(1) }}亿</strong>
          </div>
          <div class="dk-item">
            <span class="dk-k">20日均额</span>
            <strong class="dk-v">{{ stock.amt20_wan.toFixed(0) }}万</strong>
          </div>
          <div class="dk-item">
            <span class="dk-k">综合得分</span>
            <strong class="dk-v accent">{{ stock.score.toFixed(2) }}</strong>
          </div>
        </div>

        <!-- 6 Hard Shields -->
        <section class="diag-sec">
          <div class="diag-sec-title">
            <ShieldCheck :size="14" aria-hidden="true" />
            <span>6 道硬排雷盾</span>
          </div>
          <div class="shield-grid">
            <div
              v-for="item in shieldItems"
              :key="item.label"
              class="sh-pill"
              :class="item.ok ? 'ok' : 'bad'"
            >
              <CheckCircle2 v-if="item.ok" :size="13" aria-hidden="true" />
              <XCircle v-else :size="13" aria-hidden="true" />
              <span>{{ item.label }}</span>
            </div>
          </div>
        </section>

        <!-- Factor Breakdown -->
        <section class="diag-sec">
          <div class="diag-sec-title">核心因子透明分位</div>
          <div class="factor-bars tabular-nums">
            <div v-for="row in factorItems" :key="row.label" class="fb-row">
              <span class="fb-lbl">{{ row.label }}</span>
              <div class="fb-track">
                <div class="fb-fill" :style="{ width: `${Math.max(0, Math.min(100, row.pct))}%` }" />
              </div>
              <strong class="fb-val">{{ row.pct }}%</strong>
            </div>
          </div>

          <div class="diag-extra tabular-nums">
            <span v-if="stock.pb != null">PB {{ stock.pb.toFixed(2) }}</span>
            <span v-if="stock.div_yield != null">股息率 {{ stock.div_yield.toFixed(2) }}%</span>
            <span v-if="stock.factors.buyback_pct > 0">回购 {{ stock.factors.buyback_pct.toFixed(2) }}%</span>
            <span v-if="stock.factors.holder_chg_pct != null">
              股东户数 {{ formatSignedPct(stock.factors.holder_chg_pct, 1) }}
            </span>
            <span v-if="stock.factors.eps_rev_pct != null">
              券商盈利预期 {{ formatSignedPct(stock.factors.eps_rev_pct, 1) }}
            </span>
            <span v-if="stock.factors.commodity_boost !== 0">
              期货共振 {{ formatSignedPct(stock.factors.commodity_boost * 100, 1) }}
            </span>
            <span v-if="stock.factors.intraday_30m_boost != null">
              30m聪明钱 {{ stock.factors.intraday_30m_boost > 0 ? '+' : '' }}{{ stock.factors.intraday_30m_boost.toFixed(2) }}
            </span>
          </div>
        </section>
      </div>

      <template #footer>
        <div class="diag-foot">
          <button type="button" class="btn btn-ghost" @click="emit('open-notice', stock.code)">
            <ExternalLink :size="12" aria-hidden="true" />
            <span>东财公告（买前扫一眼）</span>
          </button>
          <button
            type="button"
            class="btn-primary"
            @click="emit('open-stock', { code: stock.code, market: 'CN', name: stock.name }); emit('close')"
          >
            <ArrowUpRight :size="13" aria-hidden="true" />
            <span>去看板看 K 线</span>
          </button>
        </div>
      </template>
    </NCard>
  </NModal>
</template>

<style scoped>
.diag-card {
  width: 560px;
  max-width: calc(100vw - 24px);
}

.diag-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.diag-title-group {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  flex-wrap: wrap;
}

.diag-rank {
  padding: 2px 7px;
  border-radius: 5px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 700;
}

.diag-name {
  font-size: 15px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.diag-code {
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--color-text-tertiary);
}

.diag-ind {
  padding: 1px 7px;
  border-radius: 5px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
}

.diag-close {
  width: 28px;
  height: 28px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--color-text-tertiary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}
.diag-close:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.diag-body {
  display: flex;
  flex-direction: column;
  gap: 15px;
}

.diag-kpis {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: 8px;
  padding: 10px 12px;
  border-radius: 9px;
  background: var(--color-surface-2);
}

.dk-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.dk-k {
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.dk-v {
  font-family: var(--font-mono);
  font-size: 14px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.dk-v.accent { color: var(--color-accent); }

.diag-sec {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.diag-sec-title {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 12px;
  font-weight: 600;
  color: var(--color-text-primary);
}

.shield-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 7px;
}

.sh-pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 7px 10px;
  border-radius: 7px;
  font-size: 12px;
  font-weight: 500;
}
.sh-pill.ok {
  background: var(--color-down-bg);
  color: var(--color-down);
}
.sh-pill.bad {
  background: var(--color-error-bg);
  color: var(--color-error);
}

.factor-bars {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.fb-row {
  display: grid;
  grid-template-columns: 156px 1fr 40px;
  align-items: center;
  gap: 10px;
  font-size: 12px;
}
.fb-lbl { color: var(--color-text-secondary); }
.fb-track {
  height: 6px;
  border-radius: 99px;
  background: var(--color-surface-2);
  overflow: hidden;
}
.fb-fill {
  height: 100%;
  border-radius: 99px;
  background: var(--color-accent);
}
.fb-val {
  text-align: right;
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}

.diag-extra {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 2px;
}
.diag-extra span {
  padding: 2px 8px;
  border-radius: 5px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
}

.diag-foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

.btn {
  gap: 5px;
}

.btn-primary {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 30px;
  padding: 0 14px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-accent);
  color: #fff;
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}
.btn-primary:hover { filter: brightness(1.06); }

.up { color: var(--color-up); }
.down { color: var(--color-down); }
</style>
