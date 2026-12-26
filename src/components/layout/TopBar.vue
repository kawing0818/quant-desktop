<script setup lang="ts">
import { computed } from 'vue';
import { NDropdown } from 'naive-ui';
import { RefreshCw, Search } from '@lucide/vue';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import { useMarketStore } from '@/stores/market';
import { formatMarketSummaryMetrics } from '@/utils/format';
import { formatV14Thermometer } from '@/utils/strategyFormat';
import IndexBar from '@/components/index/IndexBar.vue';
import type { DesktopWorkspace } from '@/utils/keys';

const props = withDefaults(
  defineProps<{
    activeWorkspace?: DesktopWorkspace;
  }>(),
  {
    activeWorkspace: 'watch',
  },
);

const emit = defineEmits<{
  'open-market': [];
  'open-strategy': [];
  'open-search': [];
}>();

const settings = useSettingsStore();
const strategy = useStrategyStore();
const market = useMarketStore();

const dsDisplayName = computed(() => {
  const found = settings.datasources.find(([id]) => id === settings.activeDatasource);
  return found ? found[1] : settings.activeDatasource;
});

const regime = computed(() => {
  const th = strategy.thermometer;
  const formatted = formatV14Thermometer(th);
  return {
    ...formatted,
    synced: Boolean(th),
    shortLabel: th ? `${th.regime_label} ${th.target_equity_pct}%` : '策略未同步',
  };
});

const marketMetrics = computed(() =>
  formatMarketSummaryMetrics(market.overview, { compact: true }),
);

const dsOptions = computed(() =>
  settings.datasources.map(([id, name]) => ({
    label: name,
    key: id,
  })),
);

function handleDsSelect(key: string) {
  void settings.switchDatasource(key);
}
</script>

<template>
  <header class="top-bar">
    <div class="top-bar-left">
      <IndexBar />
    </div>

    <div class="top-bar-right">
      <div
        class="market-pulse-group"
        :class="{
          'is-market-active': props.activeWorkspace === 'market',
          'is-strategy-active': props.activeWorkspace === 'strategy',
        }"
      >
        <button
          type="button"
          class="pulse-regime-btn tabular-nums"
          :class="{ active: props.activeWorkspace === 'strategy' }"
          :title="`${regime.label} · ${regime.guidance}（点击进入策略页）`"
          @click="emit('open-strategy')"
        >
          <span class="regime-tag" :class="regime.synced ? regime.tone : 'idle'">
            <span class="regime-dot" aria-hidden="true" />
            {{ regime.shortLabel }}
          </span>
        </button>

        <button
          v-if="market.overview"
          type="button"
          class="market-pulse-btn tabular-nums"
          title="点击进入市场全景"
          @click="emit('open-market')"
        >
          <span class="pulse-sep" aria-hidden="true" />
          <span class="pulse-turnover">
            两市 <b>{{ marketMetrics.turnoverText }}</b>
            <span
              v-if="marketMetrics.delta !== null && marketMetrics.deltaText"
              class="pulse-delta"
              :class="marketMetrics.deltaClass"
            >
              {{ marketMetrics.deltaText }}
            </span>
          </span>
          <template v-if="marketMetrics.breadthAvailable">
            <span class="pulse-sep pulse-breadth-sep" aria-hidden="true" />
            <span class="pulse-breadth">
              <span class="up">涨{{ marketMetrics.up }}</span>
              <span class="breadth-slash">/</span>
              <span class="down">跌{{ marketMetrics.down }}</span>
            </span>
          </template>
        </button>

        <button
          type="button"
          class="pulse-refresh-btn"
          :disabled="strategy.syncing"
          title="同步 V14 全市场数据与 6 档温度计"
          aria-label="同步 V14 策略数据"
          @click.stop="strategy.syncMarket(false)"
        >
          <RefreshCw :size="12" :class="{ 'is-spinning': strategy.syncing }" aria-hidden="true" />
        </button>
      </div>

      <button
        type="button"
        class="search-trigger-btn"
        title="搜索并添加自选股 (Ctrl+K)"
        @click="emit('open-search')"
      >
        <Search :size="13" aria-hidden="true" />
        <span class="search-label">搜股 / 加自选</span>
        <kbd class="search-kbd">Ctrl K</kbd>
      </button>

      <NDropdown trigger="click" :options="dsOptions" @select="handleDsSelect">
        <button type="button" class="ds-pill" title="点击切换行情数据源">
          <span class="ds-dot" aria-hidden="true" />
          <span class="ds-label">{{ dsDisplayName }}</span>
        </button>
      </NDropdown>
    </div>
  </header>
</template>

<style scoped>
.top-bar {
  position: relative;
  z-index: 30;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  height: 44px;
  padding: 0 14px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
  flex-shrink: 0;
  -webkit-app-region: drag;
}

.top-bar-left {
  flex: 1;
  min-width: 0;
  height: 100%;
  display: flex;
  align-items: center;
}

.top-bar-right {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  flex-shrink: 0;
  -webkit-app-region: no-drag;
}

/* ── Market Pulse Pill ── */
.market-pulse-group {
  display: inline-flex;
  align-items: center;
  height: 28px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  overflow: hidden;
  transition: border-color var(--transition-fast);
}

.market-pulse-group:hover,
.market-pulse-group.is-market-active,
.market-pulse-group.is-strategy-active {
  border-color: color-mix(in srgb, var(--color-accent) 45%, var(--color-border-1));
}

.pulse-regime-btn {
  display: inline-flex;
  align-items: center;
  height: 100%;
  padding: 0 7px 0 10px;
  border: none;
  background: transparent;
  font-family: var(--font-sans);
  font-size: 11.5px;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast);
}
.pulse-regime-btn:hover,
.pulse-regime-btn.active {
  background: var(--color-bg-elevated);
}

.market-pulse-btn {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  height: 100%;
  padding: 0 7px 0 0;
  border: none;
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 11.5px;
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--transition-fast);
}

.market-pulse-btn:hover {
  color: var(--color-text-primary);
}

.regime-tag {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

.regime-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
}

.regime-tag.bull { color: var(--color-up); }
.regime-tag.bear { color: var(--color-down); }
.regime-tag.neutral { color: var(--color-warning); }
.regime-tag.idle { color: var(--color-text-tertiary); font-weight: var(--font-weight-medium); }

.pulse-sep {
  width: 1px;
  height: 11px;
  background: var(--color-border-1);
  flex-shrink: 0;
}

.pulse-turnover {
  display: inline-flex;
  align-items: baseline;
  gap: 4px;
}

.pulse-turnover b {
  font-family: var(--font-mono);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

.pulse-delta {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: var(--font-weight-medium);
}

.pulse-breadth {
  display: inline-flex;
  align-items: baseline;
  gap: 2px;
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: var(--font-weight-medium);
}

.breadth-slash {
  color: var(--color-text-tertiary);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }

.pulse-refresh-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 100%;
  padding: 0 2px 0 0;
  border: none;
  border-left: 1px solid var(--color-border-0);
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast);
}

.pulse-refresh-btn:hover:not(:disabled) {
  color: var(--color-accent);
  background: var(--color-bg-elevated);
}

.pulse-refresh-btn:disabled {
  opacity: 0.6;
  cursor: wait;
}

/* ── Quick Search Button ── */
.search-trigger-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 28px;
  padding: 0 9px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 12px;
  white-space: nowrap;
  cursor: pointer;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}

.search-trigger-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-text-primary);
  background: var(--color-bg-elevated);
}

.search-kbd {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 1px 4px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  color: var(--color-text-tertiary);
  line-height: 1.2;
}

/* ── Data source pill ── */
.ds-pill {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--color-border-0);
  background: transparent;
  color: var(--color-text-tertiary);
  font-family: var(--font-sans);
  font-size: 11px;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), border-color var(--transition-fast), color var(--transition-fast);
}

.ds-pill:hover {
  background: var(--color-bg-elevated);
  border-color: var(--color-border-1);
  color: var(--color-text-primary);
}

.ds-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-down);
  flex-shrink: 0;
}

.ds-label {
  line-height: 1;
}

.ds-swap-icon {
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}

@media (max-width: 1180px) {
  .top-bar {
    padding: 0 8px;
    gap: 6px;
  }
  .top-bar-right {
    gap: 5px;
  }
  .search-kbd {
    display: none;
  }
  .market-pulse-btn {
    padding: 0 5px 0 8px;
    gap: 5px;
    font-size: 11px;
  }
  .search-trigger-btn {
    padding: 0 7px;
    font-size: 11.5px;
  }
  .ds-pill {
    padding: 0 6px;
    font-size: 11px;
  }
}

@media (max-width: 980px) {
  .pulse-breadth,
  .pulse-breadth-sep {
    display: none;
  }
  .search-label {
    display: none;
  }
}
</style>
