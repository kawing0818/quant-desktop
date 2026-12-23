<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { ChevronLeft, ChevronRight, CircleAlert, Clock, X } from '@lucide/vue';
import type {
  DailyBarItem,
  DailyBarSelection,
  HistoricalMinuteData,
  HistoricalMinuteTradeContext,
  KLineData,
} from '@/types';
import {
  cnCategory,
  formatCode,
  formatIndexCode,
  formatPrice,
  formatVolume,
  getQuotePrecision,
} from '@/utils/format';
import { formatVolumeCompareBadge } from '@/utils/volumeCompare';
import { evaluateHistoricalIntradayReplay, matchTradeDay } from '@/utils/intradayReplay';
import MinuteChart from './MinuteChart.vue';
import MinuteSettingToggle from './MinuteSettingToggle.vue';

const props = defineProps<{
  visible: boolean;
  code: string;
  market: string;
  name?: string;
  tradeContext?: HistoricalMinuteTradeContext | null;
  selection: DailyBarSelection | null;
}>();

const emit = defineEmits<{
  close: [];
}>();

const WEEKDAYS = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'] as const;

function formatDateWithWeekday(dateStr: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateStr);
  if (!m) return dateStr;
  const d = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  if (Number.isNaN(d.getTime())) return dateStr;
  return `${dateStr} ${WEEKDAYS[d.getDay()]}`;
}

function formatSourceBadge(info: HistoricalMinuteData): { text: string; degraded: boolean } {
  const interval = `${info.interval_minutes}分钟`;
  switch (info.source) {
    case 'archive':
      return { text: `${interval} · 云端归档`, degraded: info.interval_minutes > 1 };
    case 'tencent':
      return { text: `${interval} · 腾讯`, degraded: info.interval_minutes > 1 };
    case 'tdx':
      return { text: `${interval} · 通达信`, degraded: info.interval_minutes > 1 };
    case 'tdx_5m':
      return { text: '5分钟降级 · 通达信', degraded: true };
    case 'mairui':
      return { text: `${interval} · 麦蕊`, degraded: info.interval_minutes > 1 };
    case 'tushare':
      return { text: `${interval} · Tushare`, degraded: info.interval_minutes > 1 };
    default:
      return { text: `${interval} · ${info.source}`, degraded: info.interval_minutes > 1 };
  }
}

const currentIndex = ref(-1);
const loading = ref(false);
const error = ref('');
const data = ref<HistoricalMinuteData | null>(null);
let requestEpoch = 0;

const historyDays = computed<DailyBarItem[]>(() => props.selection?.historyDays ?? []);

const currentDay = computed<DailyBarItem | null>(() => {
  const days = historyDays.value;
  if (currentIndex.value >= 0 && currentIndex.value < days.length) {
    return days[currentIndex.value];
  }
  return props.selection;
});

const hasPrev = computed(() => currentIndex.value > 0);
const hasNext = computed(
  () => currentIndex.value >= 0 && currentIndex.value < historyDays.value.length - 1,
);

function goPrev() {
  if (hasPrev.value) {
    currentIndex.value -= 1;
  }
}

function goNext() {
  if (hasNext.value) {
    currentIndex.value += 1;
  }
}

const displayCode = computed(() => {
  if (props.code.startsWith('s_') || cnCategory(props.code) === 'ZS') {
    return formatIndexCode(props.code);
  }
  return formatCode(props.code);
});

const dateLabel = computed(() =>
  currentDay.value ? formatDateWithWeekday(currentDay.value.date) : '',
);

const precision = computed(() =>
  getQuotePrecision(props.code, currentDay.value?.close ?? 0),
);

const expanded = ref(false);
watch(() => currentDay.value?.date, () => { expanded.value = false; });
const matchedTradeContext = computed(() => matchTradeDay(props.tradeContext, currentDay.value?.date));
const replay = computed(() => data.value && currentDay.value ? evaluateHistoricalIntradayReplay({
  data: data.value, date: currentDay.value.date, tradeContext: matchedTradeContext.value, precision: precision.value,
}) : null);

const resolvedPrevClose = computed<number | undefined>(() => {
  const fromApi = data.value?.prev_close;
  if (fromApi != null && fromApi > 0) return fromApi;
  const fromDay = currentDay.value?.prevClose;
  return fromDay != null && fromDay > 0 ? fromDay : undefined;
});

const daySummary = computed(() => {
  const day = currentDay.value;
  if (!day) return null;
  const base = resolvedPrevClose.value;
  const change = base != null && base > 0 ? day.close - base : null;
  const changePct = change != null && base ? (change / base) * 100 : null;
  const dir =
    change != null
      ? change > 0
        ? 'up'
        : change < 0
          ? 'down'
          : ''
      : day.close > day.open
        ? 'up'
        : day.close < day.open
          ? 'down'
          : '';
  return {
    day,
    change,
    changePct,
    dir,
    openDir: base != null ? (day.open > base ? 'up' : day.open < base ? 'down' : '') : '',
    highDir: base != null ? (day.high > base ? 'up' : day.high < base ? 'down' : '') : '',
    lowDir: base != null ? (day.low > base ? 'up' : day.low < base ? 'down' : '') : '',
  };
});

const sourceBadge = computed(() => (data.value ? formatSourceBadge(data.value) : null));

/** 供分时图「最近均线」使用：将 K 线提供的全量历史日 K 转为 KLineData[]，还原当日的 MA5/10/20/30/60/120 */
const historicalDailyKlines = computed<KLineData[]>(() =>
  historyDays.value.map((d) => ({
    date: d.date,
    open: d.open,
    high: d.high,
    low: d.low,
    close: d.close,
    volume: d.volume,
    turnover: 0,
  })),
);

/** 当前历史交易日之前最近的最多 4 个交易日（按时间降序），供后端组装「今昨成交比 + 5日均」 */
const priorTradingDates = computed<string[]>(() => {
  const days = historyDays.value;
  const idx = currentIndex.value;
  if (idx <= 0 || days.length === 0) return [];
  return days
    .slice(Math.max(0, idx - 4), idx)
    .map((d) => d.date)
    .reverse();
});

const compareBadge = computed(() =>
  formatVolumeCompareBadge(data.value?.volume_compare, { compact: true, ratioPrefix: '量比' }),
);

async function fetchHistoricalIntraday() {
  const day = currentDay.value;
  if (!props.visible || !day || !props.code || !props.market) return;

  const epoch = ++requestEpoch;
  loading.value = true;
  error.value = '';
  data.value = null;

  try {
    const res = await invoke<HistoricalMinuteData | null>('get_historical_intraday', {
      code: props.code,
      market: props.market,
      date: day.date,
      prevCloseHint: day.prevClose,
      priorDates: priorTradingDates.value.length > 0 ? priorTradingDates.value : undefined,
    });
    if (epoch !== requestEpoch) return;
    data.value = res;
  } catch (e) {
    if (epoch !== requestEpoch) return;
    error.value = `加载历史分时失败: ${String(e).slice(0, 160)}`;
  } finally {
    if (epoch === requestEpoch) {
      loading.value = false;
    }
  }
}

watch(
  () => props.selection,
  (sel) => {
    if (!sel) {
      currentIndex.value = -1;
      return;
    }
    const idx = sel.historyDays.findIndex((d) => d.date === sel.date);
    currentIndex.value = idx;
  },
  { immediate: true },
);

watch(
  () => [props.visible, props.code, props.market, currentDay.value?.date] as const,
  ([vis]) => {
    if (!vis) {
      requestEpoch += 1;
      loading.value = false;
      error.value = '';
      data.value = null;
      return;
    }
    void fetchHistoricalIntraday();
  },
  { immediate: true },
);

// 捕获阶段监听 Esc 与左右方向键：Esc 只关闭本弹窗，不冒泡到下层详情面板的 useEscapeKey
let keyListenerAttached = false;

function onKeydown(e: KeyboardEvent) {
  if (e.isComposing) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    e.stopImmediatePropagation();
    emit('close');
    return;
  }
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === 'ArrowLeft') {
    if (hasPrev.value) {
      e.preventDefault();
      e.stopPropagation();
      goPrev();
    }
  } else if (e.key === 'ArrowRight') {
    if (hasNext.value) {
      e.preventDefault();
      e.stopPropagation();
      goNext();
    }
  }
}

function attachKeyListener() {
  if (keyListenerAttached) return;
  window.addEventListener('keydown', onKeydown, true);
  keyListenerAttached = true;
}

function detachKeyListener() {
  if (!keyListenerAttached) return;
  window.removeEventListener('keydown', onKeydown, true);
  keyListenerAttached = false;
}

watch(
  () => props.visible,
  (vis) => {
    if (vis) attachKeyListener();
    else detachKeyListener();
  },
  { immediate: true },
);

onUnmounted(() => {
  detachKeyListener();
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="visible && currentDay"
      class="hist-backdrop"
      role="dialog"
      aria-modal="true"
      :aria-label="`${name || displayCode} ${currentDay.date} 历史分时`"
      @click.self="emit('close')"
    >
      <div class="hist-dialog">
        <header class="hist-header">
          <div class="hist-title-group">
            <span class="hist-name">{{ name || displayCode }}</span>
            <span class="hist-code tabular-nums">{{ displayCode }}</span>
            <span class="hist-date-pill tabular-nums">{{ dateLabel }}</span>
            <span
              v-if="sourceBadge"
              class="hist-source-badge"
              :class="{ degraded: sourceBadge.degraded }"
            >
              {{ sourceBadge.text }}
            </span>
          </div>

          <div class="hist-actions">
            <div class="hist-nav" role="group" aria-label="切换交易日">
              <button
                type="button"
                class="hist-nav-btn"
                :disabled="!hasPrev"
                title="上一交易日（←）"
                @click="goPrev"
              >
                <ChevronLeft :size="13" aria-hidden="true" />
                <span>上一交易日</span>
              </button>
              <button
                type="button"
                class="hist-nav-btn"
                :disabled="!hasNext"
                title="下一交易日（→）"
                @click="goNext"
              >
                <span>下一交易日</span>
                <ChevronRight :size="13" aria-hidden="true" />
              </button>
            </div>
            <button
              type="button"
              class="hist-close"
              aria-label="关闭历史分时"
              @click="emit('close')"
            >
              <X :size="15" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div v-if="daySummary" class="hist-summary tabular-nums">
          <div class="hist-summary-stats">
            <span class="sum-item">
              <span class="sum-label">收</span>
              <span class="sum-val strong" :class="daySummary.dir">
                {{ formatPrice(daySummary.day.close, '--', precision) }}
              </span>
            </span>
            <span v-if="daySummary.changePct != null && daySummary.change != null" class="sum-item">
              <span class="sum-label">涨跌</span>
              <span class="sum-val" :class="daySummary.dir">
                {{ daySummary.change > 0 ? '+' : '' }}{{ formatPrice(daySummary.change, '--', precision) }}
                ({{ daySummary.changePct > 0 ? '+' : '' }}{{ daySummary.changePct.toFixed(2) }}%)
              </span>
            </span>
            <span class="sum-item">
              <span class="sum-label">开</span>
              <span class="sum-val" :class="daySummary.openDir">
                {{ formatPrice(daySummary.day.open, '--', precision) }}
              </span>
            </span>
            <span class="sum-item">
              <span class="sum-label">高</span>
              <span class="sum-val" :class="daySummary.highDir">
                {{ formatPrice(daySummary.day.high, '--', precision) }}
              </span>
            </span>
            <span class="sum-item">
              <span class="sum-label">低</span>
              <span class="sum-val" :class="daySummary.lowDir">
                {{ formatPrice(daySummary.day.low, '--', precision) }}
              </span>
            </span>
            <span class="sum-item">
              <span class="sum-label">量</span>
              <span class="sum-val">{{ formatVolume(daySummary.day.volume) }}</span>
            </span>
          </div>

          <div class="hist-summary-tools">
            <span
              v-if="compareBadge"
              class="hist-compare-badge"
              :class="compareBadge.direction"
              :title="compareBadge.ratioValue != null ? `当日全天量比 ${compareBadge.ratioValue.toFixed(2)}x` : '较前一日全天成交差'"
            >
              {{ compareBadge.compactText }}
            </span>
            <MinuteSettingToggle kind="nearby-ma" compact />
            <MinuteSettingToggle v-if="data?.volume_compare" kind="compare-avg5" compact />
          </div>
        </div>

        <section v-if="replay" class="hist-replay">
          <div class="replay-strip">
            <strong>{{ matchedTradeContext ? (matchedTradeContext.focusSide === 'entry' ? '入场日复盘' : '退出日复盘') : '分时复盘' }}</strong>
            <span :class="{ warn: replay.isApproximate }">{{ replay.granularityLabel }}</span>
            <span v-for="badge in replay.badges.slice(0, 3)" :key="badge.text" :class="badge.tone">{{ badge.text }}</span>
            <button type="button" :aria-expanded="expanded" @click="expanded = !expanded">{{ expanded ? '收起' : '详情' }}</button>
          </div>
          <div v-if="expanded" class="replay-details">
            <ul><li v-for="detail in replay.details" :key="detail">{{ detail }}</li></ul>
            <div class="replay-scope-note">{{ replay.scopeNote }}</div>
          </div>
        </section>
        <div class="hist-body">
          <div v-if="loading" class="hist-state">
            <span class="hist-state-text">加载历史分时数据...</span>
          </div>

          <div v-else-if="error" class="hist-state hist-error" role="alert">
            <CircleAlert :size="18" class="hist-state-icon" aria-hidden="true" />
            <p class="hist-state-title">{{ error }}</p>
            <button type="button" class="hist-retry-btn" @click="fetchHistoricalIntraday">
              重试
            </button>
          </div>

          <MinuteChart
            v-else-if="data && data.bars.length > 0"
            :code="code"
            :market="market"
            :name="name"
            :prev-close="resolvedPrevClose"
            :volume-compare="data.volume_compare ?? null"
            :historical-bars="data.bars"
            :historical-daily-bars="historicalDailyKlines"
          />

          <div v-else class="hist-state hist-empty">
            <Clock :size="20" class="hist-state-icon muted" aria-hidden="true" />
            <p class="hist-state-title">该交易日暂无分时数据</p>
            <p class="hist-state-desc">
              免费源覆盖近 5 日腾讯 / 近 ~90 日通达信 1 分钟 / 近 ~2 年 5 分钟，更早日期可通过云端归档或付费源扩展查看。
            </p>
          </div>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.hist-replay {
  flex: none;
  padding: 5px 14px;
  font-size: 11px;
  color: var(--color-text-secondary);
  background: var(--color-surface-0);
  border-bottom: 1px solid var(--color-border-0);
}
.replay-strip { display: flex; align-items: center; flex-wrap: wrap; gap: 5px; }
.replay-strip strong { color: var(--color-text-primary); font-weight: 600; }
.replay-strip span { padding: 1px 6px; border-radius: 4px; background: var(--color-surface-2); }
.replay-strip .good { color: var(--color-up); background: var(--color-up-bg); }
.replay-strip .warn { color: var(--color-warning); background: var(--color-warning-bg); }
.replay-strip .risk { color: var(--color-down); background: var(--color-down-bg); }
.replay-strip button { color: var(--color-accent); border: none; background: none; margin-left: auto; padding: 0 2px; cursor: pointer; font: inherit; }
.replay-details { max-height: 18dvh; overflow-y: auto; line-height: 1.6; margin-top: 4px; }
.replay-details ul { margin: 2px 0 4px; padding-left: 16px; }
.replay-scope-note { color: var(--color-text-tertiary); font-size: 10px; }
.hist-backdrop {
  position: fixed;
  inset: 0;
  z-index: var(--z-modal, 400);
  display: flex;
  align-items: center;
  justify-content: center;
  background: rgba(0, 0, 0, 0.56);
  backdrop-filter: blur(2px);
  padding: 12px;
}

.hist-dialog {
  width: min(860px, calc(100vw - 24px));
  height: min(560px, calc(100vh - 24px));
  display: flex;
  flex-direction: column;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-md);
  color: var(--color-text-primary);
  font-family: var(--font-sans);
  overflow: hidden;
}

.hist-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
  flex-wrap: wrap;
}

.hist-title-group {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
  flex-wrap: wrap;
}

.hist-name {
  font-size: 14px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

.hist-code {
  font-size: 12px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}

.hist-date-pill {
  display: inline-flex;
  align-items: center;
  padding: 2px 7px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  font-size: 11px;
  font-family: var(--font-mono);
  font-weight: var(--font-weight-medium);
  color: var(--color-text-primary);
}

.hist-source-badge {
  display: inline-flex;
  align-items: center;
  padding: 2px 7px;
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 11px;
  font-weight: var(--font-weight-medium);
  white-space: nowrap;
}

.hist-source-badge.degraded {
  background: var(--color-warning-bg);
  color: var(--color-warning);
  border: 1px solid var(--color-warning-border);
}

.hist-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
}

.hist-nav {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}

.hist-nav-btn {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  height: 24px;
  padding: 0 7px;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
  transition: background var(--transition-fast), color var(--transition-fast), border-color var(--transition-fast);
}

.hist-nav-btn:hover:not(:disabled) {
  color: var(--color-text-primary);
  border-color: var(--color-border-1);
  background: var(--color-surface-3);
}

.hist-nav-btn:disabled {
  opacity: 0.38;
  cursor: not-allowed;
}

.hist-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.hist-close:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.hist-summary {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px 14px;
  flex-wrap: wrap;
  padding: 6px 14px;
  background: var(--color-surface-0);
  border-bottom: 1px solid var(--color-border-0);
  font-size: 12px;
  font-family: var(--font-mono);
  flex-shrink: 0;
}

.hist-summary-stats {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  min-width: 0;
}

.hist-summary-tools {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
  margin-left: auto;
}

.hist-compare-badge {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-mono);
  font-weight: var(--font-weight-medium);
  white-space: nowrap;
}

.hist-compare-badge.up {
  color: var(--color-up);
  background: var(--color-up-bg);
}

.hist-compare-badge.down {
  color: var(--color-down);
  background: var(--color-down-bg);
}

.sum-item {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
}

.sum-label {
  font-family: var(--font-sans);
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.sum-val {
  color: var(--color-text-primary);
}

.sum-val.strong {
  font-weight: var(--font-weight-semibold);
}

.sum-val.up {
  color: var(--color-up);
}

.sum-val.down {
  color: var(--color-down);
}

.hist-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 8px 10px 10px;
}

.hist-state {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 24px;
  text-align: center;
}

.hist-state-icon {
  color: var(--color-error);
}

.hist-state-icon.muted {
  color: var(--color-text-tertiary);
}

.hist-state-text {
  font-size: 12px;
  color: var(--color-text-secondary);
}

.hist-state-title {
  margin: 0;
  font-size: 13px;
  font-weight: var(--font-weight-medium);
  color: var(--color-text-primary);
}

.hist-state-desc {
  margin: 0;
  max-width: 440px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--color-text-secondary);
}

.hist-retry-btn {
  padding: 4px 12px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 12px;
  cursor: pointer;
}

.hist-retry-btn:hover {
  background: var(--color-surface-3);
}

@media (max-width: 640px) {
  .hist-backdrop {
    padding: 0;
    align-items: flex-end;
  }

  .hist-dialog {
    width: 100vw;
    height: 92dvh;
    border-radius: 16px 16px 0 0;
    border-left: none;
    border-right: none;
    border-bottom: none;
    padding-bottom: env(safe-area-inset-bottom, 0px);
  }

  .hist-header {
    padding: 10px 12px;
  }

  .hist-nav-btn {
    height: 28px;
    padding: 0 8px;
  }

  .hist-close {
    width: 30px;
    height: 30px;
  }

  .hist-summary {
    gap: 10px;
    padding: 6px 12px;
    font-size: 11px;
  }

  .hist-body {
    padding: 6px 6px 8px;
  }
}
</style>
