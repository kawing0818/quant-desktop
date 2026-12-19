<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { RefreshCw, X } from '@lucide/vue';
import type { MarketDirection, MarketOverview } from '@/types';
import MarketOverviewSummary from '@/components/market/MarketOverviewSummary.vue';
import MarketOverviewSectors from '@/components/market/MarketOverviewSectors.vue';
import { ApiError, mobileApi } from './api';
import MobileSheet from './MobileSheet.vue';
import type { MobileOverview } from './types';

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
  () => props.open,
  (isOpen) => {
    if (isOpen) {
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
    if (props.open) void fetchOverview();
  },
);

onBeforeUnmount(() => {
  abortCtrl?.abort();
});

const summarySource = computed(() => overview.value ?? props.initialSummary);
</script>

<template>
  <MobileSheet
    :open="open"
    label="市场概览详情"
    :z-index="300"
    max-height="88dvh"
    padding="6px 12px calc(14px + env(safe-area-inset-bottom, 0px))"
    handle-margin="0 auto"
    @close="emit('close')"
  >
    <template #header>
      <header class="drawer-header">
        <div class="drawer-title-block">
          <h2 class="drawer-title">市场概览</h2>
          <MarketOverviewSummary :summary="summarySource" variant="mobile" />
        </div>

        <div class="header-btns">
          <button
            type="button"
            class="drawer-icon-btn"
            aria-label="刷新市场概览"
            :disabled="loading"
            @click="fetchOverview"
          >
            <RefreshCw :size="15" :class="{ 'is-spinning': loading }" />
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
    </template>

    <div class="drawer-body">
      <MarketOverviewSectors
        variant="mobile"
        :industry="overview?.industry ?? []"
        :concept="overview?.concept ?? []"
        :direction="direction"
        :loading="loading"
        :error="error"
        @update:direction="setDirection"
      />
    </div>
  </MobileSheet>
</template>

<style scoped>
.drawer-header {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
  padding-bottom: 8px;
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
}
.drawer-title-block { min-width: 0; flex: 1; display: flex; flex-direction: column; gap: 6px; }
.drawer-title { margin: 0; font-size: 16px; font-weight: 700; color: var(--color-text-primary); }
.header-btns { display: inline-flex; align-items: center; gap: 6px; flex-shrink: 0; }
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
.drawer-icon-btn:disabled { opacity: 0.5; }
.drawer-body { flex: 1; min-height: 0; overflow-y: auto; padding-bottom: 4px; }
</style>
