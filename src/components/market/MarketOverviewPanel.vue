<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue';
import { useMarketStore } from '@/stores/market';
import { ChevronDown } from '@lucide/vue';
import MarketOverviewSummary from './MarketOverviewSummary.vue';
import MarketOverviewSectors from './MarketOverviewSectors.vue';

const market = useMarketStore();

function toggleExpand() {
  market.setExpanded(!market.expanded);
}

onMounted(() => {
  // 无论展开与否都要轮询:折叠时标题栏的成交额/涨跌家数依赖它。
  // startRefresh 内部会先立即拉一次,再按后端 market_clock 的时段间隔排期。
  void market.startRefresh();
});

onUnmounted(() => {
  market.stopRefresh();
});
</script>

<template>
  <section class="market-overview" aria-label="市场概览">
    <!-- 收起态/标题栏 —— 始终显示 -->
    <button
      class="overview-header"
      type="button"
      :aria-expanded="market.expanded"
      @click="toggleExpand"
    >
      <span class="header-title">
        <ChevronDown
          class="chevron"
          :class="{ 'chevron-expanded': market.expanded }"
          :size="10"
          aria-hidden="true"
        />
        市场概览
      </span>

      <MarketOverviewSummary
        :summary="market.overview"
        variant="desktop"
        show-breadth-fallback
      />
    </button>

    <!-- 展开态 body -->
    <div v-if="market.expanded" class="overview-body">
      <MarketOverviewSectors
        :industry="market.overview?.industry ?? []"
        :concept="market.overview?.concept ?? []"
        :direction="market.direction"
        :loading="market.loading"
        :error="market.error"
        @update:direction="market.setDirection"
      />
    </div>
  </section>
</template>

<style scoped>
.market-overview {
  flex-shrink: 0;
  border-bottom: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
}

/* ── 标题栏 ── */
.overview-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-4);
  width: 100%;
  padding: var(--space-2) var(--space-4);
  background: none;
  border: none;
  cursor: pointer;
  font-family: var(--font-sans);
  color: var(--color-text-primary);
  transition: background var(--transition-fast);
}
.overview-header:hover {
  background: var(--color-bg-elevated);
}
.overview-header:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: -2px;
}

.header-title {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--text-sm);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  flex-shrink: 0;
}
.chevron {
  color: var(--color-text-tertiary);
  transition: transform var(--transition-fast);
  transform: rotate(-90deg);
}
.chevron-expanded {
  transform: rotate(0deg);
}

/* ── 展开体 ── */
.overview-body {
  padding: var(--space-2) var(--space-4);
}
</style>
