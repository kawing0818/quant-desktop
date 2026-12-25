<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue';
import { formatSourceBadge, useHistoricalMinute } from '@/composables/useHistoricalMinute';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import { useSettingsStore } from '@/stores/settings';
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
import { evaluateHistoricalIntradayReplay } from '@/utils/intradayReplay';
import { createHorizontalSwipeTracker, type SwipeDirection } from '@/mobile/detailSwipe';
import MinuteChart from './MinuteChart.vue';
import MinuteSettingToggle from './MinuteSettingToggle.vue';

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

const settings = useSettingsStore();
const { canOverlayMarket, intradayBenchmarks } = useMarketRhythmOverlay({
  code: computed(() => props.code),
  market: computed(() => props.market),
  enabled: computed(() => props.visible),
  isMinute: true,
  date: computed(() => (props.visible ? currentDay.value?.date : undefined)),
});
const marketModeShortLabel = computed(() =>
  settings.chartCompareMarketMode === 'weighted' ? '加权' : '领先',
);

function toggleOverlayMarket() {
  void settings.setChartOverlayMarket(!settings.chartOverlayMarket);
}

function toggleOverlayMarketMode() {
  const next = settings.chartCompareMarketMode === 'leading' ? 'weighted' : 'leading';
  void settings.setChartCompareMarketMode(next);
}

const precision = computed(() =>
  getQuotePrecision(props.code, currentDay.value?.close ?? 0),
);

const expanded = ref(false);
watch(() => currentDay.value?.date, () => { expanded.value = false; });
const { data, loading, error, dailyBars: historicalDailyKlines, prevClose: resolvedPrevClose, retry: fetchHistoricalIntraday } =
  useHistoricalMinute(props, computed(() => props.visible ? currentDay.value?.date : undefined), historyDays);
const replay = computed(() => data.value && currentDay.value ? evaluateHistoricalIntradayReplay({
  data: data.value, date: currentDay.value.date, precision: precision.value,
}) : null);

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

// ── 移动端手势：顶部下拉关闭 + 左右滑切交易日（同时兼容触控与鼠标指针） ──
const dialogRef = ref<HTMLElement | null>(null);
const daySwipeTracker = createHorizontalSwipeTracker({ longPressMs: 320 });
const gestureOffsetX = ref(0);
const gestureOffsetY = ref(0);
const gestureMode = ref<'none' | 'down' | 'x'>('none');
const gestureDir = ref<SwipeDirection | null>(null);
const gestureReady = ref(false);
let gesturePointerId: number | null = null;
let gestureStartX = 0;
let gestureStartY = 0;
let gestureStartTime = 0;
let gestureNearTop = false;
let gestureSuppressClickUntil = 0;
let gestureListenersAttached = false;

function detachGestureListeners() {
  if (!gestureListenersAttached || typeof window === 'undefined') return;
  window.removeEventListener('pointermove', onDialogPointerMove);
  window.removeEventListener('pointerup', onDialogPointerEnd);
  window.removeEventListener('pointercancel', onDialogPointerCancel);
  window.removeEventListener('touchmove', onDialogTouchMove);
  gestureListenersAttached = false;
}

function resetGesture() {
  detachGestureListeners();
  daySwipeTracker.cancel();
  gesturePointerId = null;
  gestureMode.value = 'none';
  gestureOffsetX.value = 0;
  gestureOffsetY.value = 0;
  gestureDir.value = null;
  gestureReady.value = false;
  gestureNearTop = false;
}

function isMobileSheetViewport(): boolean {
  return typeof window !== 'undefined' && window.innerWidth <= 640;
}

function onDialogPointerDown(e: PointerEvent) {
  resetGesture();
  if (!props.visible || !isMobileSheetViewport()) return;
  if (e.pointerType === 'mouse' && e.button !== 0) return;
  if (e.target instanceof Element && e.target.closest('input, select, textarea')) return;
  const el = dialogRef.value;
  if (!el) return;
  const rect = el.getBoundingClientRect();
  gesturePointerId = e.pointerId;
  gestureStartX = e.clientX;
  gestureStartY = e.clientY;
  gestureStartTime = Date.now();
  gestureNearTop =
    (e.target instanceof Element && Boolean(e.target.closest('.hist-sheet-handle-hit'))) ||
    e.clientY - rect.top <= 88;
  daySwipeTracker.start(e.clientX, e.clientY, gestureStartTime);
  if (!gestureListenersAttached && typeof window !== 'undefined') {
    window.addEventListener('pointermove', onDialogPointerMove);
    window.addEventListener('pointerup', onDialogPointerEnd);
    window.addEventListener('pointercancel', onDialogPointerCancel);
    window.addEventListener('touchmove', onDialogTouchMove, { passive: false });
    gestureListenersAttached = true;
  }
}

function onDialogTouchMove(e: TouchEvent) {
  if (gestureMode.value !== 'none' && e.cancelable) {
    e.preventDefault();
  }
}

function onDialogPointerMove(e: PointerEvent) {
  if (gesturePointerId !== e.pointerId) return;
  const dx = e.clientX - gestureStartX;
  const dy = e.clientY - gestureStartY;

  if (gestureMode.value === 'none') {
    if (gestureNearTop && dy > 10 && Math.abs(dy) > Math.abs(dx) * 1.15) {
      gestureMode.value = 'down';
      daySwipeTracker.cancel();
      gestureOffsetY.value = Math.max(0, Math.min(280, dy));
      return;
    }
    const res = daySwipeTracker.move(e.clientX, e.clientY, Date.now(), {
      hasPrev: hasPrev.value,
      hasNext: hasNext.value,
    });
    if (res.locked) {
      gestureMode.value = 'x';
      gestureOffsetX.value = res.offsetX;
      gestureDir.value = res.direction;
      gestureReady.value = res.ready;
    }
    return;
  }

  if (gestureMode.value === 'down') {
    gestureOffsetY.value = Math.max(0, Math.min(280, dy));
  } else if (gestureMode.value === 'x') {
    const res = daySwipeTracker.move(e.clientX, e.clientY, Date.now(), {
      hasPrev: hasPrev.value,
      hasNext: hasNext.value,
    });
    if (res.locked) {
      gestureOffsetX.value = res.offsetX;
      gestureDir.value = res.direction;
      gestureReady.value = res.ready;
    }
  }
}

function onDialogPointerEnd(e: PointerEvent) {
  if (gesturePointerId !== e.pointerId) return;
  const prevMode = gestureMode.value;
  const dy = e.clientY - gestureStartY;
  const elapsed = Math.max(1, Date.now() - gestureStartTime);
  const dir =
    prevMode === 'x'
      ? daySwipeTracker.end(e.clientX, e.clientY, Date.now(), {
          hasPrev: hasPrev.value,
          hasNext: hasNext.value,
        })
      : null;
  resetGesture();

  if (prevMode !== 'none') {
    gestureSuppressClickUntil = Date.now() + 180;
  }
  if (prevMode === 'down') {
    if (dy > 52 || (dy > 30 && dy / elapsed >= 0.35)) {
      emit('close');
    }
    return;
  }
  if (dir === 'prev') goPrev();
  else if (dir === 'next') goNext();
}

function onDialogPointerCancel(e: PointerEvent) {
  if (gesturePointerId !== e.pointerId) return;
  resetGesture();
}

function onDialogClickCapture(e: MouseEvent) {
  if (Date.now() < gestureSuppressClickUntil) {
    e.preventDefault();
    e.stopPropagation();
    gestureSuppressClickUntil = 0;
  }
}

const dialogGestureStyle = computed(() => {
  if (gestureMode.value === 'down') {
    return {
      transform: `translate3d(0, ${Math.round(gestureOffsetY.value)}px, 0)`,
      transition: 'none',
    };
  }
  if (gestureMode.value === 'x') {
    return {
      transform: `translate3d(${Math.round(gestureOffsetX.value * 0.4)}px, 0, 0)`,
      transition: 'none',
    };
  }
  return undefined;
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
      resetGesture();
    }
  },
  { immediate: true },
);

onUnmounted(() => {
  detachKeyListener();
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
            <div v-if="canOverlayMarket" class="hist-overlay-pair">
              <button
                type="button"
                class="hist-overlay-btn"
                :class="{ active: settings.chartOverlayMarket }"
                :aria-pressed="settings.chartOverlayMarket"
                title="按独立振幅比例叠加当日大盘走势（0% 中轴对齐），用于观察盘中节奏与抗跌承接"
                @click="toggleOverlayMarket"
              >
                大盘线
              </button>
              <button
                v-if="settings.chartOverlayMarket"
                type="button"
                class="hist-overlay-mode"
                title="点击切换上证领先（黄线）/ 上证加权（白线）"
                @click="toggleOverlayMarketMode"
              >
                {{ marketModeShortLabel }}
              </button>
            </div>
          </div>
        </div>

        <section v-if="replay" class="hist-replay">
          <div class="replay-strip">
            <strong>分时复盘</strong>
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
            :overlay-benchmarks="intradayBenchmarks"
          />

          <div v-else class="hist-state hist-empty">
            <Clock :size="20" class="hist-state-icon muted" aria-hidden="true" />
            <p class="hist-state-title">该交易日暂无分时数据</p>
            <p class="hist-state-desc">
              免费源覆盖近 5 日腾讯 / 近 ~90 日通达信 1 分钟 / 近 ~2 年 5 分钟，更早日期可通过云端归档或付费源扩展查看。
            </p>
          </div>

          <div
            v-if="daySwipeHint"
            class="hist-swipe-pill"
            :class="[`side-${daySwipeHint.side}`, { 'is-ready': daySwipeHint.ready }]"
            aria-live="polite"
          >
            <ChevronLeft v-if="daySwipeHint.side === 'left'" :size="13" aria-hidden="true" />
            <span>{{ daySwipeHint.label }}</span>
            <ChevronRight v-if="daySwipeHint.side === 'right'" :size="13" aria-hidden="true" />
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

.hist-overlay-pair {
  display: inline-flex;
  align-items: center;
  gap: 2px;
}

.hist-overlay-btn,
.hist-overlay-mode {
  height: 22px;
  padding: 0 7px;
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
}

.hist-overlay-btn.active,
.hist-overlay-mode {
  border-color: rgba(251, 146, 60, 0.45);
  color: #fb923c;
  background: rgba(251, 146, 60, 0.12);
}

.hist-overlay-mode {
  padding: 0 5px;
  font-size: 10px;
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
  position: relative;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 8px 10px 10px;
}

.hist-sheet-handle-hit {
  display: none;
}

.hist-swipe-pill {
  position: absolute;
  top: 50%;
  transform: translateY(-50%);
  z-index: 6;
  pointer-events: none;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 6px 11px;
  border-radius: var(--radius-full);
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-1);
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 600;
  box-shadow: var(--shadow-md);
}
.hist-swipe-pill.side-left { left: 10px; }
.hist-swipe-pill.side-right { right: 10px; }
.hist-swipe-pill.is-ready {
  background: var(--color-accent);
  border-color: var(--color-accent);
  color: #ffffff;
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
    height: 86dvh;
    max-height: 86dvh;
    border-radius: 16px 16px 0 0;
    border-left: none;
    border-right: none;
    border-bottom: none;
    padding-bottom: env(safe-area-inset-bottom, 0px);
    touch-action: pan-y;
    transition: transform 170ms ease-out;
  }

  .hist-sheet-handle-hit {
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 8px 0 2px;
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
