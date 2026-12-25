<script setup lang="ts">
import { computed, defineAsyncComponent, defineComponent, h, nextTick, ref, inject, onMounted, onUnmounted, watch } from 'vue';
import { useQuoteStore } from '@/stores/quote';
import { useSettingsStore } from '@/stores/settings';
import type { IndexQuote } from '@/types';
import { formatPrice } from '@/utils/format';
import DetailLoading from '@/components/detail/DetailLoading.vue';
import { prefetchWhenIdle } from '@/utils/prefetch';
import { CLEAR_INDEX_DETAIL_KEY } from '@/utils/keys';

/**
 * 指数详情同样懒加载：它复用 KLineChart，会把 klinecharts 带进首屏。
 * 两个入口（这里与 WatchlistTable）都必须异步，否则 klinecharts 仍会被静态链加载。
 */
const loadIndexDetail = () => import('@/components/detail/IndexDetail.vue');

const IndexDetail = defineAsyncComponent({
  loader: loadIndexDetail,
  loadingComponent: defineComponent({
    render: () => h(DetailLoading, { variant: 'index' }),
  }),
  delay: 120,
});

const quote = useQuoteStore();
const settings = useSettingsStore();

const indexDetailCoord = inject<{
  registerClearIndexFn: (fn: () => void) => void;
  clearStockDetail: () => void;
} | undefined>(CLEAR_INDEX_DETAIL_KEY);

onMounted(() => {
  indexDetailCoord?.registerClearIndexFn(() => {
    selectedIndex.value = null;
  });
  prefetchWhenIdle(loadIndexDetail);
  void nextTick(() => {
    updateOverflow();
    if (typeof ResizeObserver !== 'undefined' && chipsEl.value) {
      chipsRo = new ResizeObserver(() => updateOverflow());
      chipsRo.observe(chipsEl.value);
    }
  });
});

onUnmounted(() => {
  chipsRo?.disconnect();
  chipsRo = null;
});

const COMPACT_INDEX_NAMES: Record<string, string> = {
  上证指数: '上证',
  深证成指: '深证',
  创业板指: '创业板',
  深证综指: '深综',
  科创综指: '科创综',
};

function chipLabel(name: string): string {
  return COMPACT_INDEX_NAMES[name] ?? name;
}

/**
 * 顶栏实际展示的指数：按设置里的顺序与勾选过滤。
 *
 * 后端一次性拉取整个候选池（16 个），前端在这里筛选排序 —— 这样用户在设置页
 * 勾一个指数**当场**就能看到它出现，不必等下一轮轮询（盘中 2 秒、休市可达 30 秒）。
 */
const displayIndices = computed<IndexQuote[]>(() => {
  const byCode = new Map(quote.indices.map((i) => [i.code, i]));
  return settings.indexCodes
    .map((code) => byCode.get(code))
    .filter((i): i is IndexQuote => i !== undefined);
});

const chipsEl = ref<HTMLElement | null>(null);
const canScrollRight = ref(false);
let chipsRo: ResizeObserver | null = null;

watch(displayIndices, () => {
  void nextTick(updateOverflow);
});

function updateOverflow() {
  const el = chipsEl.value;
  if (!el) return;
  canScrollRight.value = el.scrollLeft + el.clientWidth < el.scrollWidth - 2;
}

const selectedIndex = ref<IndexQuote | null>(null);

function handleSelect(index: IndexQuote) {
  if (selectedIndex.value?.code === index.code) {
    selectedIndex.value = null;
  } else {
    indexDetailCoord?.clearStockDetail();
    selectedIndex.value = index;
  }
}

function handleCloseDetail() {
  selectedIndex.value = null;
}

defineExpose({
  clearSelection: () => { selectedIndex.value = null; },
});
</script>

<template>
  <div class="index-section">
    <div
      v-if="displayIndices.length > 0"
      ref="chipsEl"
      class="index-chips"
      :class="{ 'fade-right': canScrollRight }"
      role="list"
      aria-label="主要指数"
      @scroll.passive="updateOverflow"
    >
      <button
        v-for="idx in displayIndices"
        :key="idx.code"
        type="button"
        class="idx-chip tabular-nums"
        :class="{ active: selectedIndex?.code === idx.code }"
        :aria-pressed="selectedIndex?.code === idx.code"
        :title="`${idx.name} ${formatPrice(idx.price)} (${idx.change_pct >= 0 ? '+' : ''}${idx.change_pct.toFixed(2)}%)，点击查看分时与K线`"
        @click="handleSelect(idx)"
      >
        <span class="idx-name">{{ chipLabel(idx.name) }}</span>
        <span class="idx-price" :class="idx.change_pct >= 0 ? 'up' : 'down'">
          {{ formatPrice(idx.price) }}
        </span>
        <span class="idx-pct" :class="idx.change_pct >= 0 ? 'up' : 'down'">
          {{ idx.change_pct >= 0 ? '+' : '' }}{{ idx.change_pct.toFixed(2) }}%
        </span>
      </button>
    </div>

    <div v-else class="index-placeholder">
      <span class="placeholder-dot" />
      <span>{{ settings.indexCodes.length === 0 ? '未选择指数，请在设置中勾选' : '等待指数数据...' }}</span>
    </div>

    <IndexDetail
      v-if="selectedIndex"
      :index="selectedIndex"
      @close="handleCloseDetail"
    />
  </div>
</template>

<style scoped>
/* position: static 让 IndexDetail（position: absolute; top: 100%; left: 0; right: 0）
   锚定到外层 TopBar（position: relative），跨整个顶栏全宽展开而不被 chips 裁切。 */
.index-section {
  position: static;
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  height: 100%;
  overflow: hidden;
}

.index-chips {
  display: flex;
  align-items: center;
  flex-wrap: nowrap;
  gap: 2px;
  width: 100%;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
  -webkit-app-region: no-drag;
}

.index-chips::-webkit-scrollbar {
  display: none;
}

.index-chips.fade-right {
  -webkit-mask-image: linear-gradient(to right, #000 0, #000 calc(100% - 28px), transparent 100%);
  mask-image: linear-gradient(to right, #000 0, #000 calc(100% - 28px), transparent 100%);
}

.idx-chip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 8px;
  border-radius: var(--radius-md);
  border: 1px solid transparent;
  background: transparent;
  color: var(--color-text-primary);
  font-family: var(--font-sans);
  font-size: 12px;
  line-height: 1;
  white-space: nowrap;
  flex-shrink: 0;
  cursor: pointer;
  transition: background var(--transition-fast), border-color var(--transition-fast);
}

.idx-chip:hover {
  background: var(--color-bg-elevated);
  border-color: var(--color-border-0);
}

.idx-chip.active {
  background: var(--color-accent-dim);
  border-color: color-mix(in srgb, var(--color-accent) 45%, transparent);
}

.idx-chip:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: -1px;
}

.idx-name {
  font-size: 11.5px;
  font-weight: var(--font-weight-medium);
  color: var(--color-text-secondary);
}

.idx-price {
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
}

.idx-pct {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }

.index-placeholder {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  white-space: nowrap;
}

.placeholder-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-text-tertiary);
  animation: pulse 1.5s ease-in-out infinite;
}

@keyframes pulse {
  0%, 100% { opacity: 0.3; }
  50% { opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .placeholder-dot { animation: none; opacity: 0.5; }
}

@media (max-width: 1180px) {
  .idx-chip {
    padding: 0 5px;
    gap: 4px;
  }
  .idx-price {
    font-size: 11.5px;
  }
  .idx-pct {
    font-size: 10.5px;
  }
}
</style>
