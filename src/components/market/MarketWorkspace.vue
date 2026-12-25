<script setup lang="ts">
import { computed, defineAsyncComponent, defineComponent, h, onMounted, ref } from 'vue';
import { RefreshCw } from '@lucide/vue';
import { useMarketStore } from '@/stores/market';
import { useStrategyStore } from '@/stores/strategy';
import { useSettingsStore } from '@/stores/settings';
import { useQuoteStore } from '@/stores/quote';
import { formatMarketSummaryMetrics, formatPrice } from '@/utils/format';
import { formatCompositeRegime, formatMarketThermometer } from '@/utils/strategyFormat';
import { SECTOR_TOP_N_PRESETS } from '@/utils/prefs';
import type { IndexQuote, MarketDirection } from '@/types';
import DetailLoading from '@/components/detail/DetailLoading.vue';
import MarketOverviewBody from './MarketOverviewBody.vue';
import MarketOverviewSectors from './MarketOverviewSectors.vue';

const loadIndexDetail = () => import('@/components/detail/IndexDetail.vue');
const IndexDetail = defineAsyncComponent({
  loader: loadIndexDetail,
  loadingComponent: defineComponent({
    render: () => h(DetailLoading, { variant: 'index' }),
  }),
  delay: 120,
});

const market = useMarketStore();
const strategy = useStrategyStore();
const settings = useSettingsStore();
const quoteStore = useQuoteStore();

onMounted(() => {
  if (!market.overview && !market.loading) {
    void market.fetchOverview();
  }
});

const metrics = computed(() => formatMarketSummaryMetrics(market.overview));
const hasDelta = computed(() => metrics.value.delta !== null && Boolean(metrics.value.deltaText));

const turnoverNote = computed(() => {
  if (hasDelta.value && metrics.value.delta !== null) {
    if (metrics.value.delta > 0) return '较昨日同期放量 · 市场交投活跃';
    if (metrics.value.delta < 0) return '较昨日同期缩量 · 观望情绪偏浓';
    return '较昨日同期量能基本持平';
  }
  return market.loading ? '正在刷新两市成交数据…' : '沪深两市实时累计成交额';
});

const upRatioTone = computed<'up' | 'down' | 'flat'>(() => {
  if (!metrics.value.breadthAvailable) return 'flat';
  if (metrics.value.up > metrics.value.down) return 'up';
  if (metrics.value.up < metrics.value.down) return 'down';
  return 'flat';
});

const compositeRegime = computed(() => {
  const benchmarks = strategy.overview?.benchmark_regimes;
  const raw = benchmarks?.composite ?? benchmarks?.sh000852;
  return {
    composite: formatCompositeRegime(raw),
    thermometer: formatMarketThermometer(raw),
  };
});

/** 市场全景中栏指数卡片：优先展示用户顶栏已选指数，补足至最多 6 张卡。 */
const marketIndices = computed<IndexQuote[]>(() => {
  const all = quoteStore.indices;
  if (all.length === 0) return [];
  const byCode = new Map(all.map((i) => [i.code, i]));
  const picked: IndexQuote[] = [];
  const seen = new Set<string>();
  for (const code of settings.indexCodes) {
    const idx = byCode.get(code);
    if (idx && !seen.has(idx.code)) {
      picked.push(idx);
      seen.add(idx.code);
    }
    if (picked.length >= 6) return picked;
  }
  for (const idx of all) {
    if (!seen.has(idx.code)) {
      picked.push(idx);
      seen.add(idx.code);
    }
    if (picked.length >= 6) break;
  }
  return picked;
});

const selectedIndexCode = ref<string | null>(null);
const selectedIndex = computed<IndexQuote | null>(() => {
  if (!selectedIndexCode.value) return null;
  return quoteStore.indices.find((i) => i.code === selectedIndexCode.value) ?? null;
});

function toggleIndexCard(idx: IndexQuote) {
  selectedIndexCode.value = selectedIndexCode.value === idx.code ? null : idx.code;
}

const directionOptions: { key: MarketDirection; label: string }[] = [
  { key: 'up', label: '涨幅榜' },
  { key: 'down', label: '跌幅榜' },
];

function signedChange(change: number): string {
  return `${change >= 0 ? '+' : ''}${formatPrice(change)}`;
}

function signedPct(pct: number): string {
  if (pct === 0) return '0.00%';
  return `${pct > 0 ? '+' : ''}${pct.toFixed(2)}%`;
}

function idxTone(pct: number): 'up' | 'down' | 'flat' {
  return pct > 0 ? 'up' : pct < 0 ? 'down' : 'flat';
}
</script>

<template>
  <section class="market-workspace" aria-label="市场全景">
    <!-- Top 3-Card KPI Strip -->
    <div class="kpi-strip">
      <!-- Card 1: 两市实时成交额 -->
      <article class="kpi-box">
        <div class="kpi-top">
          <span>两市实时成交额</span>
          <span
            v-if="hasDelta"
            class="kpi-delta tabular-nums"
            :class="metrics.deltaClass"
            title="较上一交易日同一时刻累计成交额增减"
          >
            较昨同期 {{ metrics.deltaText }}
          </span>
        </div>
        <div class="kpi-big tabular-nums">
          <span>{{ metrics.turnoverText }}</span>
          <span v-if="metrics.estimatedText" class="kpi-big-sub">
            预计全天 {{ metrics.estimatedText }}
          </span>
        </div>
        <div class="kpi-note">{{ turnoverNote }}</div>
      </article>

      <!-- Card 2: 全市场涨跌分布 -->
      <article class="kpi-box">
        <div class="kpi-top">
          <span>全市场涨跌分布</span>
          <span v-if="metrics.breadthAvailable" class="breadth-inline tabular-nums">
            <span class="up">涨 {{ metrics.up }}</span>
            <span class="muted"> · </span>
            <span class="flat">平 {{ metrics.flat }}</span>
            <span class="muted"> · </span>
            <span class="down">跌 {{ metrics.down }}</span>
          </span>
          <span v-else class="muted tabular-nums">--</span>
        </div>
        <div class="kpi-big tabular-nums">
          <span :class="upRatioTone">{{ metrics.breadthAvailable ? metrics.upPct : '--' }}</span>
          <span v-if="metrics.breadthAvailable" class="kpi-big-sub">
            上涨占比 · 共 {{ metrics.totalCount }} 家
          </span>
        </div>
        <div
          class="breadth-track"
          role="img"
          :aria-label="
            metrics.breadthAvailable
              ? `上涨 ${metrics.up} 家，平盘 ${metrics.flat} 家，下跌 ${metrics.down} 家`
              : '涨跌家数暂不可用'
          "
        >
          <span class="bar-up" :style="{ flex: metrics.up || 0 }" />
          <span class="bar-flat" :style="{ flex: metrics.flat || 0 }" />
          <span class="bar-down" :style="{ flex: metrics.down || 0 }" />
        </div>
      </article>

      <!-- Card 3: 策略环境温度计 -->
      <article class="kpi-box">
        <div class="kpi-top">
          <span>策略环境温度计</span>
          <div class="kpi-top-right">
            <span class="regime-badge" :class="compositeRegime.thermometer.tone">
              {{ compositeRegime.composite.label }}
            </span>
            <button
              type="button"
              class="kpi-icon-btn"
              :disabled="strategy.analyzing"
              title="刷新市场环境与策略分析"
              aria-label="刷新市场环境"
              @click="strategy.refreshAnalysis()"
            >
              <RefreshCw :size="12" :class="{ 'is-spinning': strategy.analyzing }" aria-hidden="true" />
            </button>
          </div>
        </div>
        <div class="kpi-big kpi-regime-label" :class="compositeRegime.thermometer.tone">
          {{ compositeRegime.composite.guidance }}
        </div>
        <div class="kpi-note">中证1000 / 综合基准多头环境评估，回调买点可正常跟踪</div>
      </article>
    </div>

    <!-- Middle Index Card Grid -->
    <div v-if="marketIndices.length > 0" class="idx-card-anchor">
      <div class="idx-card-grid" role="list" aria-label="主要指数行情">
        <button
          v-for="idx in marketIndices"
          :key="idx.code"
          type="button"
          class="idx-big-card tabular-nums"
          :class="{ active: selectedIndexCode === idx.code }"
          :aria-pressed="selectedIndexCode === idx.code"
          :title="`${idx.name} ${formatPrice(idx.price)} (${signedPct(idx.change_pct)})，点击查看指数分时与K线`"
          @click="toggleIndexCard(idx)"
        >
          <span class="idx-n">{{ idx.name }}</span>
          <span class="idx-p" :class="idxTone(idx.change_pct)">{{ formatPrice(idx.price) }}</span>
          <span class="idx-c" :class="idxTone(idx.change_pct)">
            {{ signedChange(idx.change) }} ({{ signedPct(idx.change_pct) }})
          </span>
        </button>
      </div>

      <IndexDetail
        v-if="selectedIndex"
        :index="selectedIndex"
        @close="selectedIndexCode = null"
      />
    </div>

    <!-- Bottom 2-Column Split: Board Trends + Sector Rankings -->
    <div class="mkt-bottom-grid">
      <section class="mkt-panel board-panel" aria-label="当日热门板块分时轮动">
        <header class="panel-head">
          <h3>当日热门板块分时轮动</h3>
          <span class="panel-head-hint">点击右侧板块可锁定对比曲线</span>
        </header>
        <div class="board-body-wrap">
          <MarketOverviewBody :dual="false" trend-only full-height hide-tabs />
        </div>
      </section>

      <section class="mkt-panel sectors-panel" aria-label="行业与概念板块排行">
        <header class="panel-head">
          <h3>行业与概念板块排行</h3>
          <div class="panel-controls">
            <div class="seg" role="tablist" aria-label="板块榜单方向">
              <button
                v-for="opt in directionOptions"
                :key="opt.key"
                type="button"
                role="tab"
                class="seg-btn"
                :class="{ active: market.direction === opt.key }"
                :aria-selected="market.direction === opt.key"
                @click="market.setDirection(opt.key)"
              >
                {{ opt.label }}
              </button>
            </div>

            <div class="seg" role="radiogroup" aria-label="板块榜单条数">
              <button
                v-for="n in SECTOR_TOP_N_PRESETS"
                :key="n"
                type="button"
                role="radio"
                class="seg-btn tabular-nums"
                :class="{ active: settings.sectorTopN === n }"
                :aria-checked="settings.sectorTopN === n"
                @click="settings.setSectorTopN(n)"
              >
                {{ n }}条
              </button>
            </div>
          </div>
        </header>

        <div class="sectors-scroll">
          <MarketOverviewSectors
            hide-direction
            variant="desktop"
            :skeleton-rows="settings.sectorTopN"
            :industry="market.overview?.industry ?? []"
            :concept="market.overview?.concept ?? []"
            :direction="market.direction"
            :loading="market.loading"
            :error="market.error"
          />
        </div>
      </section>
    </div>
  </section>
</template>

<style scoped>
.market-workspace {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 14px 16px;
  background: var(--color-surface-0);
  overflow-y: auto;
}

/* ── Top 3-Card KPI Strip ── */
.kpi-strip {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 12px;
  flex-shrink: 0;
}

.kpi-box {
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  gap: 6px;
  padding: 13px 15px;
  border-radius: 10px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  box-shadow: var(--shadow-sm);
  min-width: 0;
}

.kpi-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
  color: var(--color-text-secondary);
}

.kpi-top-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.kpi-delta {
  font-family: var(--font-mono);
  font-size: 11.5px;
  font-weight: var(--font-weight-semibold);
  white-space: nowrap;
}

.kpi-big {
  font-family: var(--font-mono);
  font-size: 22px;
  font-weight: var(--font-weight-bold);
  color: var(--color-text-primary);
  display: flex;
  align-items: baseline;
  gap: 10px;
  line-height: 1.25;
  min-width: 0;
}

.kpi-big-sub {
  font-family: var(--font-sans);
  font-size: 12px;
  font-weight: var(--font-weight-medium);
  color: var(--color-text-secondary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.kpi-regime-label {
  font-family: var(--font-sans);
  font-size: 18px;
  font-weight: var(--font-weight-bold);
}

.kpi-regime-label.bull { color: var(--color-up); }
.kpi-regime-label.bear { color: var(--color-down); }
.kpi-regime-label.neutral { color: var(--color-warning); }

.kpi-note {
  font-size: 11px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.breadth-inline {
  font-family: var(--font-mono);
  font-size: 11.5px;
  white-space: nowrap;
}

.breadth-track {
  display: flex;
  height: 7px;
  border-radius: 99px;
  overflow: hidden;
  gap: 2px;
  background: var(--color-surface-3);
}

.bar-up { background: var(--color-up); }
.bar-flat { background: var(--color-text-tertiary); }
.bar-down { background: var(--color-down); }

.regime-badge {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px 6px;
  border-radius: 5px;
  font-size: 10.5px;
  line-height: 16px;
  font-weight: var(--font-weight-semibold);
  white-space: nowrap;
}

.regime-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
}

.regime-badge.bull { background: var(--color-up-bg); color: var(--color-up); }
.regime-badge.bear { background: var(--color-down-bg); color: var(--color-down); }
.regime-badge.neutral { background: var(--color-warning-bg); color: var(--color-warning); }

.kpi-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.kpi-icon-btn:hover:not(:disabled) {
  background: var(--color-surface-2);
  color: var(--color-accent);
}

.kpi-icon-btn:disabled {
  opacity: 0.55;
  cursor: wait;
}

/* ── Middle Index Card Grid ── */
.idx-card-anchor {
  position: relative;
  flex-shrink: 0;
}

.idx-card-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(150px, 1fr));
  gap: 8px;
}

.idx-big-card {
  padding: 10px 12px;
  border-radius: 10px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  box-shadow: var(--shadow-sm);
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 3px;
  text-align: left;
  cursor: pointer;
  transition: border-color var(--transition-fast), transform var(--transition-fast), background var(--transition-fast);
}

.idx-big-card:hover {
  border-color: var(--color-border-1);
  transform: translateY(-1px);
}

.idx-big-card.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
}

.idx-big-card:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: 1px;
}

.idx-n {
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-medium);
  color: var(--color-text-secondary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  max-width: 100%;
}

.idx-p {
  font-family: var(--font-mono);
  font-size: 16px;
  font-weight: var(--font-weight-bold);
  line-height: 1.25;
}

.idx-c {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  white-space: nowrap;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat,
.muted { color: var(--color-text-tertiary); }

/* ── Bottom 2-Column Split ── */
.mkt-bottom-grid {
  flex: 1;
  min-height: 320px;
  display: grid;
  grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
  gap: 12px;
}

.mkt-panel {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  padding: 13px 15px;
  border-radius: 10px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  box-shadow: var(--shadow-sm);
  gap: 10px;
  overflow: hidden;
}

.panel-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-shrink: 0;
}

.panel-head h3 {
  margin: 0;
  font-size: 13.5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  white-space: nowrap;
}

.panel-head-hint {
  font-size: 11px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.board-body-wrap {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.panel-controls {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.seg {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  border-radius: 7px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
}

.seg-btn {
  padding: 3px 9px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-medium);
  line-height: 1.35;
  cursor: pointer;
  white-space: nowrap;
  transition: background var(--transition-fast), color var(--transition-fast), box-shadow var(--transition-fast);
}

.seg-btn:hover {
  color: var(--color-text-secondary);
}

.seg-btn.active {
  background: var(--color-surface-1);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
  box-shadow: var(--shadow-sm);
}

.sectors-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
}

@media (max-width: 1040px) {
  .kpi-strip {
    grid-template-columns: minmax(0, 1fr);
  }
  .mkt-bottom-grid {
    grid-template-columns: minmax(0, 1fr);
    min-height: auto;
  }
  .board-panel {
    min-height: 300px;
  }
  .sectors-panel {
    min-height: 320px;
  }
}

@media (max-height: 800px) {
  .market-workspace {
    padding: 10px 12px;
    gap: 10px;
  }
  .kpi-box {
    padding: 10px 13px;
  }
  .kpi-big {
    font-size: 20px;
  }
}
</style>
