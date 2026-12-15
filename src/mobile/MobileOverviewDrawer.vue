<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { RefreshCw, X } from '@lucide/vue';
import type { MarketOverview, SectorItem } from '@/types';
import { formatAmount, formatTurnoverDelta } from '@/utils/format';
import { ApiError, mobileApi } from './api';
import type { MobileOverview } from './types';

type MarketDirection = 'up' | 'down';

const props = defineProps<{
  open: boolean;
  initialSummary: MobileOverview | null;
  topN: number;
}>();

const emit = defineEmits<{
  close: [];
}>();

const direction = ref<MarketDirection>('up');
const overview = ref<MarketOverview | null>(null);
const loading = ref(false);
const error = ref<string | null>(null);

let abortCtrl: AbortController | null = null;
let fetchSeq = 0;

const directionOptions: { key: MarketDirection; label: string }[] = [
  { key: 'up', label: '涨幅榜' },
  { key: 'down', label: '跌幅榜' },
];

async function fetchOverview(): Promise<void> {
  if (!props.open) return;
  abortCtrl?.abort();
  abortCtrl = new AbortController();
  const seq = ++fetchSeq;
  const reqDir = direction.value;

  loading.value = true;
  error.value = null;

  try {
    const data = await mobileApi.fetchMarketOverview(reqDir, props.topN, abortCtrl.signal);
    if (seq !== fetchSeq || reqDir !== direction.value) return;
    overview.value = data;
  } catch (err) {
    if (err instanceof DOMException && err.name === 'AbortError') return;
    if (err instanceof ApiError && err.status === 401) return;
    if (seq !== fetchSeq) return;
    error.value = err instanceof Error ? `市场概览加载失败: ${err.message}` : '市场概览加载失败';
  } finally {
    if (seq === fetchSeq) {
      loading.value = false;
    }
  }
}

function setDirection(next: MarketDirection): void {
  if (direction.value === next) return;
  direction.value = next;
  if (overview.value) {
    overview.value = { ...overview.value, industry: [], concept: [] };
  }
  void fetchOverview();
}

watch(
  () => props.open,
  (isOpen) => {
    if (isOpen) {
      void fetchOverview();
    } else {
      abortCtrl?.abort();
      abortCtrl = null;
    }
  },
);

watch(
  () => props.topN,
  () => {
    if (props.open) void fetchOverview();
  },
);

onBeforeUnmount(() => {
  abortCtrl?.abort();
});

const summarySource = computed(() => overview.value ?? props.initialSummary);
const turnoverText = computed(() => formatAmount(summarySource.value?.turnover));
const turnoverDelta = computed(() => summarySource.value?.turnover_delta ?? null);
const turnoverDeltaText = computed(() => formatTurnoverDelta(turnoverDelta.value));
const estimatedText = computed(() => {
  const est = summarySource.value?.estimated_turnover;
  return est != null && est > 0 ? formatAmount(est, '') : '';
});
const up = computed(() => summarySource.value?.up ?? 0);
const flat = computed(() => summarySource.value?.flat ?? 0);
const down = computed(() => summarySource.value?.down ?? 0);
const breadthAvailable = computed(() => up.value + flat.value + down.value > 0);

const leaderLabel = computed(() => (direction.value === 'up' ? '领涨' : '领跌'));
function leaderOf(s: SectorItem): string | null {
  return direction.value === 'up' ? s.leader_name : s.laggard_name;
}

function rowClass(pct: number): string {
  return pct > 0 ? 'row-up' : pct < 0 ? 'row-down' : 'row-flat';
}

function pctClass(pct: number): string {
  return pct > 0 ? 'pct-up' : pct < 0 ? 'pct-down' : 'pct-flat';
}

function pctText(pct: number): string {
  if (pct === 0) return '0.00%';
  return `${pct > 0 ? '+' : ''}${pct.toFixed(2)}%`;
}

function barWidth(pct: number): string {
  const capped = Math.min(Math.abs(pct) / 10, 1);
  return `${Math.max(capped * 100, 3).toFixed(1)}%`;
}
</script>

<template>
  <Teleport to="body">
    <Transition name="drawer-fade">
      <div v-if="open" class="drawer-backdrop" @click.self="emit('close')">
        <div class="drawer-sheet" role="dialog" aria-modal="true" aria-label="市场概览详情">
          <div class="drawer-handle" aria-hidden="true" />

          <header class="drawer-header">
            <div class="drawer-title-block">
              <h2 class="drawer-title">市场概览</h2>
              <div class="summary-line tabular-nums">
                <span class="turnover-group">
                  <span class="label">两市成交额</span>
                  <span class="turnover-val">{{ turnoverText }}</span>
                </span>
                <span v-if="turnoverDelta !== null && turnoverDeltaText" class="delta-group">
                  <span class="label">较昨同期</span>
                  <span
                    class="delta-val"
                    :class="{ up: turnoverDelta > 0, down: turnoverDelta < 0 }"
                  >{{ turnoverDeltaText }}</span>
                </span>
                <span v-if="estimatedText" class="estimated-group">
                  <span class="label">预计成交额</span>
                  <span class="estimated-val">{{ estimatedText }}</span>
                </span>
              </div>
              <div v-if="breadthAvailable" class="breadth-block">
                <div class="breadth-counts tabular-nums">
                  <span class="up">涨 {{ up }}</span>
                  <span class="flat">平 {{ flat }}</span>
                  <span class="down">跌 {{ down }}</span>
                </div>
                <div
                  class="breadth-bar"
                  role="img"
                  :aria-label="`上涨${up}家，下跌${down}家，平盘${flat}家`"
                >
                  <span class="bar-up" :style="{ flex: up }" />
                  <span class="bar-flat" :style="{ flex: flat }" />
                  <span class="bar-down" :style="{ flex: down }" />
                </div>
              </div>
            </div>

            <div class="header-btns">
              <button
                type="button"
                class="drawer-icon-btn"
                aria-label="刷新市场概览"
                :disabled="loading"
                @click="fetchOverview"
              >
                <RefreshCw :size="15" :class="{ spinning: loading }" />
              </button>
              <button
                type="button"
                class="drawer-icon-btn"
                aria-label="关闭市场概览"
                @click="emit('close')"
              >
                <X :size="18" />
              </button>
            </div>
          </header>

          <div class="controls-row">
            <div class="direction-toggle" role="tablist" aria-label="板块榜单方向">
              <button
                v-for="opt in directionOptions"
                :key="opt.key"
                type="button"
                role="tab"
                class="direction-btn"
                :class="{ 'direction-btn-active': direction === opt.key }"
                :aria-selected="direction === opt.key"
                @click="setDirection(opt.key)"
              >
                {{ opt.label }}
              </button>
            </div>
          </div>

          <div class="drawer-body">
            <p v-if="error" class="sector-error">{{ error }}</p>
            <div v-else class="sector-columns">
              <section class="sector-column">
                <h3 class="sector-column-title">行业板块</h3>
                <ul v-if="overview && overview.industry.length > 0" class="sector-list">
                  <li
                    v-for="(s, i) in overview.industry"
                    :key="s.code"
                    class="sector-row"
                    :class="rowClass(s.change_pct)"
                  >
                    <span
                      v-if="s.change_pct !== 0"
                      class="sector-bar"
                      aria-hidden="true"
                      :style="{ width: barWidth(s.change_pct) }"
                    />
                    <span class="sector-rank tabular-nums" :class="{ 'rank-top': i < 3 }">{{ i + 1 }}</span>
                    <span class="sector-name">{{ s.name }}</span>
                    <span class="sector-pct tabular-nums" :class="pctClass(s.change_pct)">
                      {{ pctText(s.change_pct) }}
                    </span>
                    <span class="sector-leader">
                      <template v-if="leaderOf(s)">
                        <span class="leader-label">{{ leaderLabel }}</span>{{ leaderOf(s) }}
                      </template>
                      <template v-else>--</template>
                    </span>
                  </li>
                </ul>
                <p v-else-if="loading" class="sector-empty">加载中…</p>
                <p v-else class="sector-empty">行业板块暂不可用</p>
              </section>

              <section class="sector-column">
                <h3 class="sector-column-title">概念板块</h3>
                <ul v-if="overview && overview.concept.length > 0" class="sector-list">
                  <li
                    v-for="(s, i) in overview.concept"
                    :key="s.code"
                    class="sector-row"
                    :class="rowClass(s.change_pct)"
                  >
                    <span
                      v-if="s.change_pct !== 0"
                      class="sector-bar"
                      aria-hidden="true"
                      :style="{ width: barWidth(s.change_pct) }"
                    />
                    <span class="sector-rank tabular-nums" :class="{ 'rank-top': i < 3 }">{{ i + 1 }}</span>
                    <span class="sector-name">{{ s.name }}</span>
                    <span class="sector-pct tabular-nums" :class="pctClass(s.change_pct)">
                      {{ pctText(s.change_pct) }}
                    </span>
                    <span class="sector-leader">
                      <template v-if="leaderOf(s)">
                        <span class="leader-label">{{ leaderLabel }}</span>{{ leaderOf(s) }}
                      </template>
                      <template v-else>--</template>
                    </span>
                  </li>
                </ul>
                <p v-else-if="loading" class="sector-empty">加载中…</p>
                <p v-else class="sector-empty">概念板块暂不可用</p>
              </section>
            </div>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.drawer-backdrop {
  position: fixed;
  inset: 0;
  z-index: var(--z-modal, 300);
  background: rgba(0, 0, 0, 0.58);
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
}

.drawer-sheet {
  background: var(--color-surface-1);
  border-top: 1px solid var(--color-border-1);
  border-radius: 16px 16px 0 0;
  padding: 6px 12px calc(14px + env(safe-area-inset-bottom, 0px));
  max-height: 88dvh;
  display: flex;
  flex-direction: column;
  gap: 10px;
  box-shadow: var(--shadow-md);
}

.drawer-handle {
  width: 36px;
  height: 4px;
  border-radius: 2px;
  background: var(--color-border-1);
  margin: 0 auto;
  flex-shrink: 0;
}

.drawer-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
  padding-bottom: 8px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
}

.drawer-title-block {
  min-width: 0;
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.drawer-title {
  margin: 0;
  font-size: 16px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.summary-line {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 4px 12px;
}

.turnover-group,
.delta-group,
.estimated-group {
  display: inline-flex;
  align-items: baseline;
  gap: 5px;
  white-space: nowrap;
}

.label {
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.turnover-val {
  font-size: 15px;
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-mono);
  color: var(--color-text-primary);
}

.delta-val,
.estimated-val {
  font-size: 12px;
  font-weight: var(--font-weight-medium);
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
}

.breadth-block {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.breadth-counts {
  display: flex;
  align-items: baseline;
  gap: 12px;
  font-size: 11.5px;
  font-family: var(--font-mono);
  font-weight: var(--font-weight-medium);
}

.breadth-bar {
  display: flex;
  width: 100%;
  max-width: 240px;
  height: 5px;
  border-radius: var(--radius-full);
  overflow: hidden;
  background: var(--color-surface-2);
}

.bar-up { background: var(--color-up); }
.bar-flat { background: var(--color-text-tertiary); }
.bar-down { background: var(--color-down); }

.header-btns {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.drawer-icon-btn {
  width: 30px;
  height: 30px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}

.drawer-icon-btn:disabled {
  opacity: 0.5;
}

.controls-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-shrink: 0;
}

.direction-toggle {
  display: flex;
  gap: 2px;
  padding: 2px;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  width: fit-content;
}

.direction-btn {
  padding: 4px 14px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 12px;
  font-family: var(--font-sans);
  line-height: 1.4;
  cursor: pointer;
  transition: all var(--transition-fast);
}

.direction-btn-active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.drawer-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding-bottom: 4px;
}

.sector-columns {
  display: grid;
  grid-template-columns: 1fr;
  gap: 16px;
}

@media (min-width: 640px) {
  .sector-columns {
    grid-template-columns: 1fr 1fr;
    gap: 20px;
  }
}

.sector-column-title {
  margin: 0 0 8px;
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-secondary);
}

.sector-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  list-style: none;
  margin: 0;
  padding: 0;
}

.sector-row {
  position: relative;
  display: grid;
  grid-template-columns: 16px minmax(0, 1fr) auto 96px;
  align-items: center;
  gap: 8px;
  padding: 6px 8px;
  border-radius: var(--radius-md);
  font-size: 13px;
}

.sector-bar {
  position: absolute;
  left: 0;
  top: 0;
  bottom: 0;
  border-radius: var(--radius-md);
  pointer-events: none;
}

.row-up .sector-bar {
  background: linear-gradient(90deg, var(--color-up-bar), var(--color-up-bar-end));
}

.row-down .sector-bar {
  background: linear-gradient(90deg, var(--color-down-bar), var(--color-down-bar-end));
}

.sector-rank {
  position: relative;
  text-align: right;
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}

.rank-top {
  color: var(--color-text-secondary);
  font-weight: var(--font-weight-semibold);
}

.sector-name {
  position: relative;
  min-width: 0;
  color: var(--color-text-primary);
  font-weight: var(--font-weight-medium);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sector-pct {
  position: relative;
  justify-self: end;
  min-width: 56px;
  text-align: right;
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
  font-family: var(--font-mono);
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  white-space: nowrap;
}

.pct-up { background: var(--color-up-bg); color: var(--color-up); }
.pct-down { background: var(--color-down-bg); color: var(--color-down); }
.pct-flat { background: var(--color-surface-2); color: var(--color-text-secondary); }

.sector-leader {
  position: relative;
  font-size: 12px;
  color: var(--color-text-secondary);
  text-align: left;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.leader-label {
  margin-right: 4px;
  color: var(--color-text-tertiary);
}

.sector-empty,
.sector-error {
  margin: 0;
  padding: 8px 0;
  font-size: 12px;
  color: var(--color-text-tertiary);
}

.sector-error {
  color: var(--color-text-secondary);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }

.spinning {
  animation: spin 0.9s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

.drawer-fade-enter-active,
.drawer-fade-leave-active {
  transition: opacity 180ms ease;
}

.drawer-fade-enter-active .drawer-sheet,
.drawer-fade-leave-active .drawer-sheet {
  transition: transform 200ms ease;
}

.drawer-fade-enter-from,
.drawer-fade-leave-to {
  opacity: 0;
}

.drawer-fade-enter-from .drawer-sheet,
.drawer-fade-leave-to .drawer-sheet {
  transform: translateY(100%);
}
</style>
