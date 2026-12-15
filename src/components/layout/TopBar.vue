<script setup lang="ts">
import { computed } from 'vue';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';
import { NDropdown } from 'naive-ui';
import { Activity, RefreshCw } from '@lucide/vue';

const emit = defineEmits<{
  openStrategy: [];
}>();

const settings = useSettingsStore();
const strategy = useStrategyStore();

const dsDisplayName = computed(() => {
  const found = settings.datasources.find(([id]) => id === settings.activeDatasource);
  return found ? found[1] : settings.activeDatasource;
});

const hasUnreadAlert = computed(
  () => strategy.getUnreadAlertKeys(settings.tickerSignalAlertMode).size > 0,
);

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

    <!-- Right: Strategy workbench entry + Data source switcher -->
    <div class="top-bar-right">
      <button
        type="button"
        class="strategy-entry-btn"
        title="打开 A 股波段策略回测与实时买卖点工作台"
        @click="emit('openStrategy')"
      >
        <Activity :size="12" aria-hidden="true" />
        <span>波段策略</span>
        <span
          v-if="strategy.strongSignalCount > 0"
          class="strategy-badge strong tabular-nums"
          :class="{ 'is-unread': hasUnreadAlert }"
          :title="
            hasUnreadAlert
              ? `盘中刚触发新买卖点（当前共 ${strategy.strongSignalCount} 只强信号），点击查看`
              : `当前 ${strategy.strongSignalCount} 只自选触发强买/卖/止损信号`
          "
        >
          {{ strategy.strongSignalCount }}
        </span>
        <span
          v-else-if="strategy.actionableSignalCount > 0"
          class="strategy-badge watch tabular-nums"
          :class="{ 'is-unread': hasUnreadAlert }"
          :title="
            hasUnreadAlert
              ? `盘中刚触发新买卖点（当前共 ${strategy.actionableSignalCount} 只可关注），点击查看`
              : `当前 ${strategy.actionableSignalCount} 只自选临近买点`
          "
        >
          {{ strategy.actionableSignalCount }}
        </span>
      </button>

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

.strategy-entry-btn {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 20px;
  padding: 0 var(--space-2);
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  cursor: pointer;
  user-select: none;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}
.strategy-entry-btn:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}
.strategy-badge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 14px;
  height: 14px;
  padding: 0 4px;
  border-radius: 9999px;
  font-size: 10px;
  font-family: var(--font-mono);
  font-weight: var(--font-weight-semibold);
  line-height: 1;
}
.strategy-badge.strong {
  background: var(--color-up);
  color: #fff;
}
.strategy-badge.watch {
  background: var(--color-warning-bg);
  color: var(--color-warning);
}
.strategy-badge.is-unread {
  animation: topbar-badge-pulse 1.6s ease-in-out infinite;
}
@keyframes topbar-badge-pulse {
  0%, 100% {
    box-shadow: 0 0 0 0 color-mix(in srgb, var(--color-up) 55%, transparent);
  }
  50% {
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--color-up) 0%, transparent);
  }
}
@media (prefers-reduced-motion: reduce) {
  .strategy-badge.is-unread {
    animation: none;
  }
}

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
