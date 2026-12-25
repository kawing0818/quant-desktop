<script setup lang="ts">
import { computed } from 'vue';
import {
  ChartNoAxesCombined,
  Cloud,
  LayoutGrid,
  Moon,
  Settings,
  Sun,
  TrendingUp,
} from '@lucide/vue';
import { useSettingsStore } from '@/stores/settings';
import { useSyncStore } from '@/stores/sync';
import { useUpdaterStore } from '@/stores/updater';
import type { DesktopWorkspace, SettingsSectionKey } from '@/utils/keys';

const props = withDefaults(
  defineProps<{
    activeWorkspace: DesktopWorkspace;
    hasUnreadSignals?: boolean;
  }>(),
  {
    hasUnreadSignals: false,
  },
);

const emit = defineEmits<{
  select: [workspace: Exclude<DesktopWorkspace, 'settings'>];
  'open-settings': [section?: SettingsSectionKey];
}>();

const settings = useSettingsStore();
const sync = useSyncStore();
const updater = useUpdaterStore();

const navItems = [
  { key: 'watch', label: '看盘', icon: TrendingUp },
  { key: 'market', label: '市场', icon: LayoutGrid },
  { key: 'backtest', label: '复盘', icon: ChartNoAxesCombined },
] as const;

const isDark = computed(() => settings.theme === 'dark');
const themeTitle = computed(() =>
  isDark.value ? '当前深色主题，点击切换浅色' : '当前浅色主题，点击切换深色',
);
const syncTitle = computed(() =>
  sync.loggedIn
    ? `云同步已连接（${sync.username || '已登录'}），点击管理`
    : '账号同步（未登录）',
);
const hasUpdate = computed(() => updater.updateStatus === 'available');
const settingsTitle = computed(() =>
  hasUpdate.value
    ? `设置（有新版本 v${updater.updateInfo?.latest_version ?? ''}）`
    : '设置',
);

function toggleTheme() {
  void settings.setThemeMode(isDark.value ? 'light' : 'dark');
}
</script>

<template>
  <aside class="icon-rail" aria-label="主工作区导航">
    <div class="brand-badge" title="QuantDesktop" aria-hidden="true">Q</div>

    <nav class="rail-nav" aria-label="工作区">
      <button
        v-for="item in navItems"
        :key="item.key"
        type="button"
        class="rail-nav-btn"
        :class="{ active: props.activeWorkspace === item.key }"
        :aria-current="props.activeWorkspace === item.key ? 'page' : undefined"
        :title="item.label"
        @click="emit('select', item.key)"
      >
        <component :is="item.icon" :size="18" aria-hidden="true" />
        <span class="rail-nav-label">{{ item.label }}</span>
        <span
          v-if="item.key === 'watch' && props.hasUnreadSignals"
          class="alert-pip"
          aria-hidden="true"
        />
      </button>
    </nav>

    <div class="rail-spacer" />

    <div class="rail-utils">
      <button
        type="button"
        class="rail-util-btn"
        :title="syncTitle"
        :aria-label="syncTitle"
        @click="emit('open-settings', 'sync')"
      >
        <Cloud :size="17" aria-hidden="true" />
        <span v-if="sync.loggedIn" class="sync-dot" aria-hidden="true" />
      </button>

      <button
        type="button"
        class="rail-util-btn"
        :title="themeTitle"
        :aria-label="themeTitle"
        @click="toggleTheme"
      >
        <Sun v-if="isDark" :size="17" aria-hidden="true" />
        <Moon v-else :size="17" aria-hidden="true" />
      </button>

      <button
        type="button"
        class="rail-util-btn"
        :class="{ active: props.activeWorkspace === 'settings' }"
        :aria-current="props.activeWorkspace === 'settings' ? 'page' : undefined"
        :title="settingsTitle"
        :aria-label="settingsTitle"
        @click="emit('open-settings')"
      >
        <Settings :size="17" aria-hidden="true" />
        <span v-if="hasUpdate" class="update-dot" aria-hidden="true" />
      </button>
    </div>
  </aside>
</template>

<style scoped>
.icon-rail {
  width: 56px;
  flex-shrink: 0;
  background: var(--color-surface-1);
  border-right: 1px solid var(--color-border-0);
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 10px 0;
  gap: 8px;
  user-select: none;
  z-index: 25;
}

.brand-badge {
  width: 32px;
  height: 32px;
  border-radius: 9px;
  background: linear-gradient(135deg, var(--color-accent), #1dc98a);
  color: #fff;
  font-size: 15px;
  font-weight: 800;
  font-family: var(--font-sans);
  display: flex;
  align-items: center;
  justify-content: center;
  margin-bottom: 6px;
  letter-spacing: -0.5px;
  box-shadow: 0 3px 10px color-mix(in srgb, var(--color-accent) 30%, transparent);
}

.rail-nav {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
}

.rail-nav-btn {
  width: 42px;
  height: 44px;
  border-radius: 10px;
  border: none;
  background: transparent;
  color: var(--color-text-tertiary);
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 3px;
  padding: 0;
  font-family: var(--font-sans);
  font-size: 10px;
  font-weight: var(--font-weight-medium);
  line-height: 1;
  position: relative;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.rail-nav-btn:hover {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}

.rail-nav-btn.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.rail-nav-btn:focus-visible,
.rail-util-btn:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: 1px;
}

.rail-nav-label {
  line-height: 1;
}

.alert-pip {
  position: absolute;
  top: 7px;
  right: 7px;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-up);
  box-shadow: 0 0 0 2px var(--color-surface-1);
}

.rail-spacer {
  flex: 1;
}

.rail-utils {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 4px;
}

.rail-util-btn {
  width: 36px;
  height: 36px;
  border-radius: 9px;
  border: none;
  background: transparent;
  color: var(--color-text-tertiary);
  display: flex;
  align-items: center;
  justify-content: center;
  position: relative;
  padding: 0;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.rail-util-btn:hover {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}

.rail-util-btn.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
}

.sync-dot {
  position: absolute;
  bottom: 6px;
  right: 6px;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: #3fb950;
  box-shadow: 0 0 0 2px var(--color-surface-1);
}

.update-dot {
  position: absolute;
  top: 6px;
  right: 6px;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--color-accent);
  box-shadow: 0 0 0 2px var(--color-surface-1);
}

@media (max-width: 1180px) {
  .icon-rail {
    width: 48px;
    padding: 8px 0;
    gap: 6px;
  }

  .brand-badge {
    width: 28px;
    height: 28px;
    border-radius: 8px;
    font-size: 13px;
    margin-bottom: 4px;
  }

  .rail-nav-btn {
    width: 38px;
    height: 40px;
    font-size: 9.5px;
  }

  .rail-util-btn {
    width: 32px;
    height: 32px;
  }
}
</style>
