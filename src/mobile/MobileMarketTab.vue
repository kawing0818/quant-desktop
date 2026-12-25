<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { ChevronLeft, ChevronRight } from '@lucide/vue';
import type { MarketDirection, MarketOverview } from '@/types';
import { formatMarketSummaryMetrics } from '@/utils/format';
import type { MarketThermometerDisplay } from '@/utils/strategyFormat';
import BoardOverview from '@/components/market/BoardOverview.vue';
import MarketOverviewSectors from '@/components/market/MarketOverviewSectors.vue';
import { ApiError, mobileApi, mobileBoards } from './api';
import { createHorizontalSwipeTracker, type SwipeDirection } from './detailSwipe';
import type { MobileOverview } from './types';

const props = defineProps<{
  active: boolean;
  initialSummary: MobileOverview | null;
  thermometer: MarketThermometerDisplay | null;
  topN: number;
}>();

const direction = ref<MarketDirection>('up');
const overview = ref<MarketOverview | null>(null);
const loading = ref(false);
const error = ref<string | null>(null);

let abortCtrl: AbortController | null = null;
let fetchSeq = 0;

async function fetchOverview(): Promise<void> {
  if (!props.active) return;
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
    if (seq === fetchSeq) loading.value = false;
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
  () => props.active,
  (isActive) => {
    if (isActive) {
      void fetchOverview();
    } else {
      abortCtrl?.abort();
      abortCtrl = null;
    }
  },
  { immediate: true },
);

watch(
  () => props.topN,
  () => {
    if (props.active) void fetchOverview();
  },
);

onBeforeUnmount(() => {
  abortCtrl?.abort();
  resetSwipe();
});

const summarySource = computed(() => overview.value ?? props.initialSummary);
const metrics = computed(() => formatMarketSummaryMetrics(summarySource.value));
const hasDelta = computed(() => metrics.value.delta !== null && Boolean(metrics.value.deltaText));

// ── Scoped horizontal swipe on Card 3 (#mMarketRankCard): 涨幅榜 ↔ 跌幅榜 (Pointer Events: Touch + Mouse) ──
const rankSwipeTracker = createHorizontalSwipeTracker({ longPressMs: 500 });
const swipeOffsetX = ref(0);
const swipeDragging = ref(false);
const swipeDir = ref<SwipeDirection | null>(null);
const swipeReady = ref(false);
let rankPointerId: number | null = null;
let rankSuppressClickUntil = 0;
let rankListenersAttached = false;

function detachRankListeners() {
  if (!rankListenersAttached || typeof window === 'undefined') return;
  window.removeEventListener('pointermove', onRankPointerMove);
  window.removeEventListener('pointerup', onRankPointerEnd);
  window.removeEventListener('pointercancel', onRankPointerCancel);
  window.removeEventListener('touchmove', onRankTouchMoveGuard);
  rankListenersAttached = false;
}

function resetSwipe() {
  detachRankListeners();
  rankPointerId = null;
  swipeOffsetX.value = 0;
  swipeDragging.value = false;
  swipeDir.value = null;
  swipeReady.value = false;
}

function shouldIgnoreRankSwipe(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return true;
  if (target.closest('button, input')) return true;
  return false;
}

function swipeBounds() {
  return {
    hasPrev: direction.value === 'down',
    hasNext: direction.value === 'up',
  };
}

function onRankPointerDown(e: PointerEvent) {
  resetSwipe();
  if ((e.pointerType === 'mouse' && e.button !== 0) || shouldIgnoreRankSwipe(e.target)) {
    rankSwipeTracker.cancel();
    return;
  }
  rankPointerId = e.pointerId;
  rankSwipeTracker.start(e.clientX, e.clientY, Date.now());
  if (!rankListenersAttached && typeof window !== 'undefined') {
    window.addEventListener('pointermove', onRankPointerMove);
    window.addEventListener('pointerup', onRankPointerEnd);
    window.addEventListener('pointercancel', onRankPointerCancel);
    window.addEventListener('touchmove', onRankTouchMoveGuard, { passive: false });
    rankListenersAttached = true;
  }
}

function onRankTouchMoveGuard(e: TouchEvent) {
  if (swipeDragging.value && e.cancelable) {
    e.preventDefault();
  }
}

function onRankPointerMove(e: PointerEvent) {
  if (rankPointerId !== e.pointerId) return;
  const res = rankSwipeTracker.move(e.clientX, e.clientY, Date.now(), swipeBounds());
  if (res.locked) {
    swipeDragging.value = true;
    swipeOffsetX.value = res.offsetX;
    swipeDir.value = res.direction;
    swipeReady.value = res.ready;
  }
}

function onRankPointerEnd(e: PointerEvent) {
  if (rankPointerId !== e.pointerId) return;
  const wasDragging = swipeDragging.value;
  const dir = rankSwipeTracker.end(e.clientX, e.clientY, Date.now(), swipeBounds());
  resetSwipe();
  if (wasDragging) {
    rankSuppressClickUntil = Date.now() + 180;
  }
  if (dir === 'next' && direction.value === 'up') {
    setDirection('down');
  } else if (dir === 'prev' && direction.value === 'down') {
    setDirection('up');
  }
}

function onRankPointerCancel(e: PointerEvent) {
  if (rankPointerId !== e.pointerId) return;
  rankSwipeTracker.cancel();
  resetSwipe();
}

function onRankClickCapture(e: MouseEvent) {
  if (Date.now() < rankSuppressClickUntil) {
    e.preventDefault();
    e.stopPropagation();
    rankSuppressClickUntil = 0;
  }
}

const rankSwipeStyle = computed(() =>
  !swipeDragging.value && swipeOffsetX.value === 0
    ? undefined
    : {
        transform: `translate3d(${Math.round(swipeOffsetX.value * 0.35)}px, 0, 0)`,
        transition: swipeDragging.value ? 'none' : 'transform 160ms ease-out',
      },
);

const rankSwipeHint = computed<{ label: string; ready: boolean; side: 'left' | 'right' } | null>(() => {
  if (!swipeDragging.value || !swipeDir.value || Math.abs(swipeOffsetX.value) < 18) return null;
  if (swipeDir.value === 'next' && direction.value === 'up') {
    return { label: '切换跌幅榜', ready: swipeReady.value, side: 'right' };
  }
  if (swipeDir.value === 'prev' && direction.value === 'down') {
    return { label: '切换涨幅榜', ready: swipeReady.value, side: 'left' };
  }
  return null;
});
</script>

<template>
  <div class="market-tab-scroll">
    <!-- 1. Compact Market Hero Card -->
    <section class="market-hero-card" aria-label="市场总览">
      <div class="hero-turnover-row tabular-nums">
        <div class="hero-main-metric">
          <span class="hero-label">两市成交额</span>
          <span class="hero-turnover-val">{{ metrics.turnoverText }}</span>
        </div>

        <div class="hero-sub-metrics">
          <span v-if="hasDelta" class="hero-delta-val" :class="metrics.deltaClass">
            较昨 {{ metrics.deltaText }}
          </span>
          <span v-if="metrics.estimatedText" class="hero-est">
            预计全天 <strong>{{ metrics.estimatedText }}</strong>
          </span>
        </div>
      </div>

      <div
        v-if="metrics.breadthAvailable"
        class="breadth-bar"
        role="img"
        :aria-label="`上涨${metrics.up}家，平盘${metrics.flat}家，下跌${metrics.down}家`"
      >
        <span class="bar-up" :style="{ flex: metrics.up }" />
        <span class="bar-flat" :style="{ flex: metrics.flat }" />
        <span class="bar-down" :style="{ flex: metrics.down }" />
      </div>
    </section>

    <!-- 2. Always-Visible Intraday Sector Rotation Card -->
    <section class="market-card market-trend-card" aria-label="板块当日分时轮动">
      <BoardOverview
        mobile
        trend-only
        :source="mobileBoards"
      />
    </section>

    <!-- 3. Always-Visible Hot Sector Ranking Card (Scoped Horizontal Swipe: 涨幅榜 ↔ 跌幅榜) -->
    <section
      id="mMarketRankCard"
      class="market-card market-rank-card"
      aria-label="热点板块排行"
      @pointerdown="onRankPointerDown"
      @click.capture="onRankClickCapture"
      @dragstart.prevent
    >
      <div class="rank-card-head">
        <div class="rank-head-left">
          <h3 class="rank-card-title">热点板块排行</h3>
          <span class="rank-swipe-hint-text">左右滑切榜</span>
        </div>
        <div class="rank-seg" role="tablist" aria-label="板块涨跌榜切换">
          <button
            type="button"
            role="tab"
            class="rank-seg-btn"
            :class="{ active: direction === 'up' }"
            :aria-selected="direction === 'up'"
            @click="setDirection('up')"
          >
            涨幅榜
          </button>
          <button
            type="button"
            role="tab"
            class="rank-seg-btn"
            :class="{ active: direction === 'down' }"
            :aria-selected="direction === 'down'"
            @click="setDirection('down')"
          >
            跌幅榜
          </button>
        </div>
      </div>

      <div class="rank-swipe-inner" :style="rankSwipeStyle">
        <MarketOverviewSectors
          hide-direction
          variant="mobile"
          :industry="overview?.industry ?? []"
          :concept="overview?.concept ?? []"
          :direction="direction"
          :loading="loading"
          :error="error"
          :skeleton-rows="topN"
        />
      </div>

      <div
        v-if="rankSwipeHint"
        class="rank-swipe-pill"
        :class="[`side-${rankSwipeHint.side}`, { 'is-ready': rankSwipeHint.ready }]"
        aria-live="polite"
      >
        <ChevronLeft v-if="rankSwipeHint.side === 'left'" :size="13" aria-hidden="true" />
        <span>{{ rankSwipeHint.label }}</span>
        <ChevronRight v-if="rankSwipeHint.side === 'right'" :size="13" aria-hidden="true" />
      </div>
    </section>
  </div>
</template>

<style scoped>
.market-tab-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior-y: contain;
  -webkit-overflow-scrolling: touch;
  padding: 10px 12px 18px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  background: var(--color-surface-0);
}

.market-hero-card {
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 12px 14px;
  border-radius: 13px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  box-shadow: var(--shadow-sm);
}

.hero-turnover-row {
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 8px 12px;
}

.hero-main-metric {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.hero-label {
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.hero-turnover-val {
  font-size: 22px;
  font-weight: 700;
  font-family: var(--font-mono);
  line-height: 1.1;
  color: var(--color-text-primary);
}

.hero-sub-metrics {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 3px;
}

.hero-delta-val {
  font-size: 13.5px;
  font-weight: 700;
  font-family: var(--font-mono);
  color: var(--color-text-secondary);
}

.hero-est {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
}

.hero-est strong {
  color: var(--color-text-secondary);
  font-weight: 600;
}

.breadth-bar {
  display: flex;
  height: 6px;
  border-radius: var(--radius-full);
  overflow: hidden;
  gap: 2px;
  background: var(--color-surface-2);
}

.bar-up { background: var(--color-up); }
.bar-flat { background: var(--color-text-tertiary); }
.bar-down { background: var(--color-down); }

.market-card {
  flex-shrink: 0;
  border-radius: 13px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  box-shadow: var(--shadow-sm);
  padding: 10px 12px;
}

.market-trend-card {
  overflow: hidden;
}

.market-rank-card {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 8px;
  overflow: hidden;
  touch-action: pan-y;
}

.rank-card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.rank-head-left {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  min-width: 0;
}

.rank-card-title {
  margin: 0;
  font-size: 13px;
  font-weight: 700;
  color: var(--color-text-primary);
  white-space: nowrap;
}

.rank-swipe-hint-text {
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  user-select: none;
}

.rank-seg {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  border-radius: 7px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  flex-shrink: 0;
}

.rank-seg-btn {
  border: none;
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: 11.5px;
  font-weight: 500;
  padding: 3px 9px;
  border-radius: 5px;
  line-height: 1.25;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--transition-fast), color var(--transition-fast);
}

.rank-seg-btn.active {
  background: var(--color-surface-1);
  color: var(--color-accent);
  box-shadow: var(--shadow-sm);
  font-weight: 600;
}

.rank-swipe-inner {
  will-change: transform;
}

.rank-swipe-pill {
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

.rank-swipe-pill.side-left { left: 10px; }
.rank-swipe-pill.side-right { right: 10px; }
.rank-swipe-pill.is-ready {
  background: var(--color-accent);
  border-color: var(--color-accent);
  color: #ffffff;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
