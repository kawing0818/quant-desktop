<script setup lang="ts">
// 设置页外壳：左侧精简 4 分区导航（对齐原型）+ 右侧单列滚动内容区。
import { computed, ref, watch } from 'vue';
import type { SettingsSectionKey } from '@/utils/keys';
import TickerSection from './TickerSection.vue';
import GeneralSection from './GeneralSection.vue';
import SyncSection from './SyncSection.vue';
import AboutSection from './AboutSection.vue';
import {
  Cloud,
  Info,
  RectangleEllipsis,
  Settings,
} from '@lucide/vue';

const props = defineProps<{
  initialSection?: SettingsSectionKey;
}>();

defineEmits<{ (e: 'close'): void }>();

const sections = [
  { key: 'ticker', title: '盯盘显示与行情条', component: TickerSection, icon: RectangleEllipsis },
  { key: 'general', title: '外观与通用', component: GeneralSection, icon: Settings },
  { key: 'sync', title: '云同步与手机 PWA', component: SyncSection, icon: Cloud },
  { key: 'about', title: '关于与交流群', component: AboutSection, icon: Info },
] as const;

type VisibleSectionKey = (typeof sections)[number]['key'];

function normalizeSection(sec?: SettingsSectionKey): VisibleSectionKey {
  if (sec === 'ticker' || sec === 'general' || sec === 'sync' || sec === 'about') return sec;
  if (sec === 'index' || sec === 'market' || sec === 'watchlist') return 'general';
  return 'ticker';
}

const active = ref<VisibleSectionKey>(normalizeSection(props.initialSection));
watch(
  () => props.initialSection,
  (sec) => {
    if (sec) active.value = normalizeSection(sec);
  },
);
const activeSection = computed(
  () => sections.find((s) => s.key === active.value) ?? sections[0],
);
</script>

<template>
  <div class="settings-page">
    <nav class="set-nav" aria-label="设置分区">
      <div class="set-nav-title">偏好设置</div>
      <div class="set-nav-list">
        <button
          v-for="s in sections"
          :key="s.key"
          class="set-nav-item"
          type="button"
          :class="{ active: active === s.key }"
          :aria-current="active === s.key ? 'page' : undefined"
          @click="active = s.key"
        >
          <component :is="s.icon" :size="15" aria-hidden="true" />
          <span class="set-nav-label">{{ s.title }}</span>
        </button>
      </div>
    </nav>

    <div class="settings-content">
      <div class="set-container">
        <h2 class="set-heading">{{ activeSection.title }}</h2>
        <KeepAlive>
          <component :is="activeSection.component" :key="activeSection.key" />
        </KeepAlive>
      </div>
    </div>
  </div>
</template>

<style scoped>
.settings-page {
  display: grid;
  grid-template-columns: 204px minmax(0, 1fr);
  flex: 1;
  min-height: 0;
  overflow: hidden;
  background: var(--color-surface-0);
}

.set-nav {
  background: var(--color-surface-1);
  border-right: 1px solid var(--color-border-0);
  padding: 14px 10px;
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-height: 0;
  overflow-y: auto;
}

.set-nav-title {
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-tertiary);
  padding: 4px 10px 8px;
  letter-spacing: 0.04em;
  flex-shrink: 0;
}

.set-nav-list {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.set-nav-item {
  height: 34px;
  padding: 0 10px;
  border-radius: 8px;
  border: none;
  background: transparent;
  color: var(--color-text-secondary);
  font-family: var(--font-sans);
  font-size: 12.5px;
  font-weight: var(--font-weight-medium);
  line-height: 1;
  display: flex;
  align-items: center;
  gap: 9px;
  text-align: left;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.set-nav-item svg {
  flex-shrink: 0;
}

.set-nav-label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.set-nav-item:hover {
  background: var(--color-bg-elevated);
  color: var(--color-text-primary);
}

.set-nav-item.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.set-nav-item:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: -2px;
}

.settings-content {
  min-width: 0;
  min-height: 0;
  overflow-y: auto;
  padding: 20px 28px 36px;
}

.set-container {
  max-width: 740px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.set-heading {
  margin: 0;
  font-size: 18px;
  font-weight: var(--font-weight-bold);
  color: var(--color-text-primary);
  line-height: 1.3;
  letter-spacing: -0.01em;
}

@media (max-width: 1040px) {
  .settings-page {
    grid-template-columns: 168px minmax(0, 1fr);
  }
  .settings-content {
    padding: 18px 20px 28px;
  }
}
</style>
