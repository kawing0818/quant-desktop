<script setup lang="ts">
import { computed } from 'vue';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import { NDropdown } from 'naive-ui';
import { RefreshCw } from '@lucide/vue';
import { formatCompositeRegime } from '@/utils/strategyFormat';

const settings = useSettingsStore();
const strategy = useStrategyStore();

const dsDisplayName = computed(() => {
  const found = settings.datasources.find(([id]) => id === settings.activeDatasource);
  return found ? found[1] : settings.activeDatasource;
});

const regime = computed(() => {
  const benchmarks = strategy.overview?.benchmark_regimes;
  return formatCompositeRegime(benchmarks?.composite ?? benchmarks?.sh000852);
});

const dsOptions = computed(() =>
  settings.datasources.map(([id, name]) => ({
    label: name,
    key: id,
  }))
);

function handleDsSelect(key: string) {
  settings.switchDatasource(key);
}
</script>

<template>
  <header class="top-bar">
    <!-- Slogan -->
    <span class="brand-slogan">实时行情 · 多源切换 · 免费高效</span>

    <div class="top-bar-right">
      <div class="regime" :class="regime.tone">
        <strong>{{ regime.label }}</strong> · {{ regime.guidance }}
        <button :disabled="strategy.analyzing" title="刷新策略分析" aria-label="刷新策略分析"
          @click="strategy.refreshAnalysis()">
          <RefreshCw :size="12" :class="{ spinning: strategy.analyzing }" />
        </button>
      </div>

      <n-dropdown
        trigger="click"
        :options="dsOptions"
        @select="handleDsSelect"
      >
        <span class="ds-tag" title="点击切换数据源">
          <span class="ds-label">{{ dsDisplayName }}</span>
          <RefreshCw :size="12" class="ds-swap-icon" aria-hidden="true" />
        </span>
      </n-dropdown>
    </div>
  </header>
</template>

<style scoped>
.top-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: var(--header-height);
  padding: 0 var(--space-4);
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
  -webkit-app-region: drag;
}

/* ── Slogan ── */
.brand-slogan {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
  white-space: nowrap;
  letter-spacing: 0.02em;
}

/* ── Right group ── */
.top-bar-right {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  -webkit-app-region: no-drag;
}

.regime {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 2px 5px 2px 9px;
  border-radius: 14px;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 12px;
  white-space: nowrap;
}
.regime strong::before { content: '●'; margin-right: 5px; font-size: 9px; }
.bull strong { color: var(--color-up); }
.bear strong { color: var(--color-down); }
.regime button {
  display: grid;
  padding: 4px;
  background: transparent;
  color: inherit;
  border: 0;
  cursor: pointer;
}
.regime button:hover { color: var(--color-accent); }
.spinning { animation: spin 1s linear infinite; }
@keyframes spin { to { transform: rotate(360deg); } }


/* ── Data source tag ── */
.ds-tag {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 20px;
  padding: 0 var(--space-2);
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: var(--text-xs);
  cursor: pointer;
  user-select: none;
  transition: background var(--transition-fast), color var(--transition-fast);
  -webkit-app-region: no-drag;
}
.ds-tag:hover {
  filter: brightness(1.4);
}
.ds-label {
  line-height: 1;
}
.ds-swap-icon {
  color: inherit;
  flex-shrink: 0;
}
</style>
