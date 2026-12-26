<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue';
import { formatSourceBadge, useHistoricalMinute } from '@/composables/useHistoricalMinute';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import { useHorizontalSwipe } from '@/composables/useHorizontalSwipe';
import { ChevronLeft, ChevronRight, CircleAlert, Clock, X } from '@lucide/vue';
import type {
  DailyBarItem,
  DailyBarSelection,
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
import ChartLayersMenu from './ChartLayersMenu.vue';
import MinuteChart, { type MinuteRefState } from './MinuteChart.vue';
import MinuteRefChips from './MinuteRefChips.vue';

const props = defineProps<{
  visible: boolean;
  code: string;
  market: string;
  name?: string;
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

const currentIndex = ref(-1);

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

const prevShortDate = computed(() =>
  hasPrev.value ? (historyDays.value[currentIndex.value - 1]?.date.slice(5) ?? '') : '',
);
const nextShortDate = computed(() =>
  hasNext.value ? (historyDays.value[currentIndex.value + 1]?.date.slice(5) ?? '') : '',
);
const navPositionText = computed(() =>
  currentIndex.value >= 0 && historyDays.value.length > 0
    ? `${currentIndex.value + 1}/${historyDays.value.length} · 滑切`
    : '滑切交易日',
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

const { canOverlayMarket, intradayBenchmarks } = useMarketRhythmOverlay({
  code: computed(() => props.code),
  market: computed(() => props.market),
  enabled: computed(() => props.visible),
  isMinute: true,
  date: computed(() => (props.visible ? currentDay.value?.date : undefined)),
});

const marketOverlayLabel = computed(() => intradayBenchmarks.value[0]?.label ?? '');

const precision = computed(() =>
  getQuotePrecision(props.code, currentDay.value?.close ?? 0),
);

const layersMenuRef = ref<InstanceType<typeof ChartLayersMenu> | null>(null);
const minuteChartRef = ref<InstanceType<typeof MinuteChart> | null>(null);
const minuteRefState = ref<MinuteRefState>({ nearbyMaItems: [], costDisplay: null });

watch(
  () => [props.code, props.market, currentDay.value?.date] as const,
  () => {
    minuteRefState.value = { nearbyMaItems: [], costDisplay: null };
  },
);

const {
  data,
  loading,
  error,
  dailyBars: historicalDailyKlines,
  prevClose: resolvedPrevClose,
  retry: fetchHistoricalIntraday,
} = useHistoricalMinute(
  props,
  computed(() => (props.visible ? currentDay.value?.date : undefined)),
  historyDays,
);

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

const compareBadge = computed(() =>
  formatVolumeCompareBadge(data.value?.volume_compare, { compact: true, ratioPrefix: '量比' }),
);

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

// 捕获阶段监听 Esc 与左右方向键：Esc 优先关闭图层菜单，再关闭本弹窗，不冒泡到下层详情面板
let keyListenerAttached = false;

function onKeydown(e: KeyboardEvent) {
  if (e.isComposing) return;
  if (e.key === 'Escape') {
    e.preventDefault();
    e.stopImmediatePropagation();
    if (layersMenuRef.value?.open) {
      layersMenuRef.value.close();
      return;
    }
    emit('close');
    return;
  }
  if (e.ctrlKey || e.metaKey || e.altKey || layersMenuRef.value?.open) return;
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

// ── 移动端手势：顶部下拉关闭 + 左右滑切交易日（同时兼容触控与鼠标指针） ──
const dialogRef = ref<HTMLElement | null>(null);
const {
  offsetX: gestureOffsetX,
  mode: gestureMode,
  direction: gestureDir,
  ready: gestureReady,
  style: dialogGestureStyle,
  onPointerDown: onDialogPointerDown,
  onClickCapture: onDialogClickCapture,
  reset: resetGesture,
} = useHorizontalSwipe({
  longPressMs: 320,
  scale: 0.4,
  releaseTransition: 'none',
  bounds: () => ({ hasPrev: hasPrev.value, hasNext: hasNext.value }),
  canStart: (e) => {
    if (!props.visible || typeof window === 'undefined' || window.innerWidth > 640) return false;
    if (layersMenuRef.value?.open) return false;
    if (e.target instanceof Element) {
      if (e.target.closest('input, select, textarea, .hist-mobile-nav')) return false;
      const scrollStrip = e.target.closest('[data-swipe-ignore]');
      if (scrollStrip && scrollStrip.scrollWidth > scrollStrip.clientWidth + 1) return false;
    }
    return Boolean(dialogRef.value);
  },
  onCommit: (dir) => (dir === 'prev' ? goPrev() : goNext()),
  pullDown: {
    isNearTop: (e) => {
      const rect = dialogRef.value?.getBoundingClientRect();
      return (
        (e.target instanceof Element && Boolean(e.target.closest('.hist-sheet-handle-hit'))) ||
        (rect ? e.clientY - rect.top <= 88 : false)
      );
    },
    onDismiss: () => emit('close'),
  },
});

const daySwipeHint = computed<{ label: string; ready: boolean; side: 'left' | 'right' } | null>(() => {
  if (gestureMode.value !== 'x' || !gestureDir.value || Math.abs(gestureOffsetX.value) < 18) return null;
  if (gestureDir.value === 'prev') {
    return {
      label: hasPrev.value ? '上一交易日' : '已是最早交易日',
      ready: hasPrev.value && gestureReady.value,
      side: 'left',
    };
  }
  return {
    label: hasNext.value ? '下一交易日' : '已是最新交易日',
    ready: hasNext.value && gestureReady.value,
    side: 'right',
  };
});

watch(
  () => props.visible,
  (vis) => {
    if (vis) attachKeyListener();
    else {
      detachKeyListener();
      layersMenuRef.value?.close();
      resetGesture();
    }
  },
  { immediate: true },
);

onUnmounted(() => {
  detachKeyListener();
  layersMenuRef.value?.close();
  resetGesture();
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
      <div
        ref="dialogRef"
        class="hist-dialog"
        :style="dialogGestureStyle"
        @pointerdown="onDialogPointerDown"
        @click.capture="onDialogClickCapture"
        @dragstart.prevent
      >
        <div class="hist-sheet-handle-hit" aria-hidden="true">
          <div class="hist-sheet-handle" />
        </div>

        <header class="hist-header">
          <div class="hist-title-group">
            <span class="hist-name" :title="name || displayCode">{{ name || displayCode }}</span>
            <span class="hist-code tabular-nums">{{ displayCode }}</span>
            <span class="hist-date-pill tabular-nums">{{ dateLabel }}</span>
            <span
              v-if="sourceBadge"
              class="hist-source-badge hist-source-desktop"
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
              <X :size="16" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div v-if="daySummary" class="hist-summary tabular-nums">
          <div class="hist-summary-primary">
            <span class="sum-item sum-close">
              <span class="sum-label sum-close-label">收</span>
              <span class="sum-val strong" :class="daySummary.dir">
                {{ formatPrice(daySummary.day.close, '--', precision) }}
              </span>
            </span>
            <span v-if="daySummary.changePct != null && daySummary.change != null" class="sum-item sum-change">
              <span class="sum-label sum-change-label">涨跌</span>
              <span class="sum-val" :class="daySummary.dir">
                {{ daySummary.change > 0 ? '+' : '' }}{{ formatPrice(daySummary.change, '--', precision) }}
                ({{ daySummary.changePct > 0 ? '+' : '' }}{{ daySummary.changePct.toFixed(2) }}%)
              </span>
            </span>
          </div>

          <div data-swipe-ignore class="hist-summary-ohlc">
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
            <span
              v-if="compareBadge"
              class="hist-compare-badge"
              :class="compareBadge.direction"
              :title="compareBadge.ratioValue != null ? `当日全天量比 ${compareBadge.ratioValue.toFixed(2)}x` : '较前一日全天成交差'"
            >
              {{ compareBadge.compactText }}
            </span>
          </div>

          <div class="hist-summary-tools">
            <ChartLayersMenu
              ref="layersMenuRef"
              :can-overlay-market="canOverlayMarket"
              compact
            />
          </div>
        </div>

        <div class="hist-body">
          <div class="hist-chart-card">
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

            <template v-else-if="data && data.bars.length > 0">
              <div class="hist-chart-head">
                <div class="hist-head-top">
                  <span class="hist-head-subtitle">历史分时 · 均价线</span>
                  <span class="hist-head-hint">← / → 切换交易日 · Esc 关闭</span>
                  <span
                    v-if="sourceBadge"
                    class="hist-source-badge hist-source-mobile"
                    :class="{ degraded: sourceBadge.degraded }"
                  >
                    {{ sourceBadge.text }}
                  </span>
                </div>
                <MinuteRefChips
                  compact
                  :nearby-ma-items="minuteRefState.nearbyMaItems"
                  :cost-display="minuteRefState.costDisplay"
                  :market-label="marketOverlayLabel"
                  @hover-ma="minuteChartRef?.setHoveredNearbyMa($event)"
                  @hover-cost="minuteChartRef?.setHoveredPositionCost($event)"
                />
              </div>

              <div class="hist-canvas-wrap">
                <MinuteChart
                  ref="minuteChartRef"
                  :code="code"
                  :market="market"
                  :name="name"
                  :prev-close="resolvedPrevClose"
                  :volume-compare="data.volume_compare ?? null"
                  :historical-bars="data.bars"
                  :historical-daily-bars="historicalDailyKlines"
                  :overlay-benchmarks="intradayBenchmarks"
                  hide-ref-bar
                  @ref-state="minuteRefState = $event"
                />
              </div>
            </template>

            <div v-else class="hist-state hist-empty">
              <Clock :size="20" class="hist-state-icon muted" aria-hidden="true" />
              <p class="hist-state-title">该交易日暂无分时数据</p>
              <p class="hist-state-desc">
                免费源覆盖近 5 日腾讯 / 近 ~90 日通达信 1 分钟 / 近 ~2 年 5 分钟，更早日期可通过云端归档或付费源扩展查看。
              </p>
            </div>
          </div>

          <div
            v-if="daySwipeHint"
            class="qd-swipe-pill"
            :class="[`side-${daySwipeHint.side}`, { 'is-ready': daySwipeHint.ready }]"
            aria-live="polite"
          >
            <ChevronLeft v-if="daySwipeHint.side === 'left'" :size="13" aria-hidden="true" />
            <span>{{ daySwipeHint.label }}</span>
            <ChevronRight v-if="daySwipeHint.side === 'right'" :size="13" aria-hidden="true" />
          </div>
        </div>

        <nav v-if="historyDays.length > 1" class="hist-mobile-nav" aria-label="切换交易日">
          <button
            type="button"
            class="hist-mobile-nav-btn is-prev"
            :disabled="!hasPrev"
            :aria-label="prevShortDate ? `上一交易日：${prevShortDate}` : '已是最早交易日'"
            @click="goPrev"
          >
            <ChevronLeft :size="15" aria-hidden="true" />
            <span class="hist-mobile-nav-label">{{ prevShortDate ? `${prevShortDate} 上一日` : '已是最早' }}</span>
          </button>

          <span class="hist-mobile-nav-pos tabular-nums">{{ navPositionText }}</span>

          <button
            type="button"
            class="hist-mobile-nav-btn is-next"
            :disabled="!hasNext"
            :aria-label="nextShortDate ? `下一交易日：${nextShortDate}` : '已是最新交易日'"
            @click="goNext"
          >
            <span class="hist-mobile-nav-label">{{ nextShortDate ? `下一日 ${nextShortDate}` : '已是最新' }}</span>
            <ChevronRight :size="15" aria-hidden="true" />
          </button>
        </nav>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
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

.hist-sheet-handle-hit {
  display: none;
}

.hist-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 14px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
}

.hist-title-group {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  flex: 1;
  overflow: hidden;
}

.hist-name {
  font-size: 14px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  min-width: 0;
}

.hist-code {
  font-size: 12px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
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
  white-space: nowrap;
  flex-shrink: 0;
}

.hist-source-badge {
  display: inline-flex;
  align-items: center;
  padding: 2px 7px;
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 10.5px;
  font-weight: var(--font-weight-medium);
  white-space: nowrap;
  flex-shrink: 0;
}

.hist-source-badge.degraded {
  background: var(--color-warning-bg);
  color: var(--color-warning);
  border: 1px solid var(--color-warning-border);
}

.hist-source-mobile {
  display: none;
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
  width: 26px;
  height: 26px;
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
  gap: 6px 12px;
  padding: 6px 14px;
  background: var(--color-surface-0);
  border-bottom: 1px solid var(--color-border-0);
  font-size: 12px;
  font-family: var(--font-mono);
  flex-shrink: 0;
}

.hist-summary-primary,
.hist-summary-ohlc {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}

.hist-summary-primary {
  flex-shrink: 0;
}

.hist-summary-ohlc {
  flex: 1;
  overflow-x: auto;
  scrollbar-width: none;
  white-space: nowrap;
}

.hist-summary-ohlc::-webkit-scrollbar {
  display: none;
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
  flex-shrink: 0;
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
  white-space: nowrap;
  flex-shrink: 0;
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
  position: relative;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 10px 12px 12px;
}

.hist-chart-card {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  border-radius: 8px;
  overflow: hidden;
}

.hist-chart-head {
  display: flex;
  flex-direction: column;
  align-items: stretch;
  justify-content: center;
  gap: 2px;
  padding: 5px 10px;
  border-bottom: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  flex-shrink: 0;
  overflow: hidden;
}

.hist-head-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  min-width: 0;
}

.hist-head-subtitle {
  font-size: 11px;
  font-weight: var(--font-weight-medium);
  color: var(--color-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
}

.hist-head-hint {
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  opacity: 0.8;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.hist-canvas-wrap {
  position: relative;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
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
  background: var(--color-surface-1);
  color: var(--color-text-primary);
  font-size: 12px;
  cursor: pointer;
}

.hist-retry-btn:hover {
  background: var(--color-surface-3);
}

.hist-mobile-nav {
  display: none;
}

@media (max-width: 640px) {
  .hist-backdrop {
    align-items: flex-end;
    padding: 0;
  }

  @media (display-mode: standalone), (display-mode: fullscreen) {
    .hist-backdrop {
      height: 100vh;
      min-height: 100vh;
    }
  }

  :global(html.is-standalone) .hist-backdrop {
    height: 100vh;
    min-height: 100vh;
  }

  .hist-dialog {
    width: 100%;
    max-width: 100%;
    height: 88dvh;
    max-height: 88dvh;
    border-radius: 16px 16px 0 0;
    border-left: none;
    border-right: none;
    border-bottom: none;
    padding-bottom: calc(8px + env(safe-area-inset-bottom, 0px));
    touch-action: pan-y;
    transition: transform 170ms ease-out;
  }

  .hist-sheet-handle-hit {
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 8px 0 4px;
    touch-action: none;
    flex-shrink: 0;
  }

  .hist-sheet-handle {
    width: 36px;
    height: 4px;
    border-radius: 2px;
    background: var(--color-border-1);
  }

  .hist-header {
    padding: 2px 10px 6px;
    border-bottom: none;
    gap: 6px;
  }

  .hist-name {
    font-size: 15px;
    font-weight: var(--font-weight-bold);
  }

  .hist-code {
    font-size: 11px;
  }

  .hist-date-pill {
    font-size: 10.5px;
    padding: 1px 6px;
  }

  .hist-source-desktop,
  .hist-nav,
  .hist-head-hint {
    display: none;
  }

  .hist-source-mobile {
    display: inline-flex;
    padding: 1px 6px;
    font-size: 10px;
  }

  .hist-close {
    width: 28px;
    height: 28px;
  }

  .hist-summary {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    grid-template-areas:
      'primary tools'
      'ohlc ohlc';
    align-items: center;
    gap: 4px 8px;
    padding: 0 10px 6px;
    background: transparent;
    border-bottom: none;
  }

  .hist-summary-primary {
    grid-area: primary;
    gap: 7px;
    overflow: hidden;
  }

  .hist-summary-tools {
    grid-area: tools;
    margin-left: 0;
  }

  .hist-summary-ohlc {
    grid-area: ohlc;
    gap: 10px;
    font-size: 11px;
    padding-top: 2px;
  }

  .sum-close-label,
  .sum-change-label {
    display: none;
  }

  .sum-close .sum-val {
    font-size: 19px;
    font-weight: var(--font-weight-bold);
    line-height: 1.15;
  }

  .sum-change .sum-val {
    font-size: 11.5px;
    font-weight: var(--font-weight-semibold);
  }

  .hist-body {
    padding: 0 10px 6px;
  }

  .hist-chart-head {
    padding: 5px 8px;
  }

  .hist-mobile-nav {
    flex-shrink: 0;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto minmax(0, 1fr);
    align-items: center;
    gap: 8px;
    padding: 2px 10px 0;
  }

  .hist-mobile-nav-btn {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 32px;
    padding: 0 8px;
    border-radius: var(--radius-md);
    border: 1px solid var(--color-border-0);
    background: var(--color-surface-2);
    color: var(--color-text-primary);
    font-family: var(--font-sans);
    font-size: 12px;
    font-weight: var(--font-weight-medium);
    min-width: 0;
    cursor: pointer;
  }

  .hist-mobile-nav-btn.is-prev {
    justify-content: flex-start;
  }

  .hist-mobile-nav-btn.is-next {
    justify-content: flex-end;
  }

  .hist-mobile-nav-btn:active:not(:disabled) {
    background: var(--color-surface-3);
  }

  .hist-mobile-nav-btn:disabled {
    opacity: 0.36;
    cursor: not-allowed;
  }

  .hist-mobile-nav-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hist-mobile-nav-pos {
    font-size: 11px;
    font-family: var(--font-mono);
    color: var(--color-text-tertiary);
    white-space: nowrap;
    padding: 0 4px;
  }
}
</style>
