<script setup lang="ts">
// 图层与叠加下拉菜单 —— 桌面主窗、行情条浮窗与移动端共享同一套文案与开关逻辑，
// 零 Pinia / naive-ui / @tauri-apps/api/event 依赖，仅访问 mobileSettingsStore 镜像字段。
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';
import { useSettingsStore } from '@/stores/settings';

const props = withDefaults(
  defineProps<{
    canOverlayMarket?: boolean;
    canPosition?: boolean;
    showCostLine?: boolean;
    compact?: boolean;
    syncNote?: string;
  }>(),
  {
    canOverlayMarket: false,
    canPosition: false,
    showCostLine: true,
    compact: false,
    syncNote: undefined,
  },
);

const emit = defineEmits<{
  'update:showCostLine': [value: boolean];
}>();

const settings = useSettingsStore();

const open = ref(false);
const triggerRef = ref<HTMLButtonElement | null>(null);
const menuRef = ref<HTMLDivElement | null>(null);
const menuPos = ref<{ top: number; left?: number; right?: number }>({ top: 0, right: 8 });

const marketModeLabel = computed(() =>
  settings.chartCompareMarketMode === 'weighted' ? '上证加权' : '上证领先',
);

function toggleMarketMode() {
  const next = settings.chartCompareMarketMode === 'leading' ? 'weighted' : 'leading';
  void settings.setChartCompareMarketMode(next);
}

function updatePosition() {
  const el = triggerRef.value;
  if (!el) return;
  const rect = el.getBoundingClientRect();
  menuPos.value = {
    top: Math.round(rect.bottom + 6),
    right: Math.max(8, Math.round(window.innerWidth - rect.right)),
  };
}

function close() {
  open.value = false;
}

async function toggleMenu() {
  if (open.value) {
    close();
    return;
  }
  updatePosition();
  open.value = true;
  await nextTick();
  const menu = menuRef.value;
  const trigger = triggerRef.value;
  if (!menu || !trigger) return;
  const mr = menu.getBoundingClientRect();
  const tr = trigger.getBoundingClientRect();
  let top = menuPos.value.top;
  if (mr.bottom > window.innerHeight - 8 && tr.top - mr.height - 6 >= 8) {
    top = Math.round(tr.top - mr.height - 6);
  }
  if (mr.left < 8) {
    menuPos.value = { top, left: 8 };
  } else {
    menuPos.value = { top, right: menuPos.value.right };
  }
}

function onPointerDown(e: PointerEvent) {
  const target = e.target as Node | null;
  if (triggerRef.value?.contains(target) || menuRef.value?.contains(target)) return;
  close();
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape' && !e.isComposing) {
    e.preventDefault();
    e.stopImmediatePropagation();
    close();
    triggerRef.value?.focus();
  }
}

function onWindowScroll(e: Event) {
  const target = e.target as Node | null;
  if (target && menuRef.value?.contains(target)) return;
  close();
}

let listenersAttached = false;

function setListeners(active: boolean) {
  if (typeof window === 'undefined' || active === listenersAttached) return;
  listenersAttached = active;
  if (active) {
    document.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('keydown', onKeydown, true);
    window.addEventListener('resize', close);
    window.addEventListener('scroll', onWindowScroll, true);
  } else {
    document.removeEventListener('pointerdown', onPointerDown, true);
    window.removeEventListener('keydown', onKeydown, true);
    window.removeEventListener('resize', close);
    window.removeEventListener('scroll', onWindowScroll, true);
  }
}

watch(open, setListeners);
onBeforeUnmount(() => setListeners(false));

const menuStyle = computed(() => ({
  top: `${menuPos.value.top}px`,
  ...(menuPos.value.left !== undefined ? { left: `${menuPos.value.left}px` } : {}),
  ...(menuPos.value.right !== undefined ? { right: `${menuPos.value.right}px` } : {}),
}));

defineExpose({ open, close });
</script>

<template>
  <div class="layers-anchor">
    <button
      ref="triggerRef"
      type="button"
      class="layers-trigger-btn"
      :class="{ open, compact }"
      aria-haspopup="menu"
      :aria-expanded="open"
      @click.stop="toggleMenu"
    >
      图层与叠加 ▾
    </button>

    <Teleport to="body">
      <div
        v-if="open"
        ref="menuRef"
        class="layers-menu"
        :style="menuStyle"
        role="menu"
        aria-label="图层与叠加"
      >
        <button
          type="button"
          role="menuitemcheckbox"
          :aria-checked="settings.minuteShowNearbyMa"
          class="layer-item"
          :class="{ on: settings.minuteShowNearbyMa }"
          @click="settings.setMinuteShowNearbyMa(!settings.minuteShowNearbyMa)"
        >
          <span>分时最近日线均线</span>
          <span class="chk" aria-hidden="true">{{ settings.minuteShowNearbyMa ? '✓' : '' }}</span>
        </button>

        <button
          type="button"
          role="menuitemcheckbox"
          :aria-checked="settings.minuteShowCompareAvg5"
          class="layer-item"
          :class="{ on: settings.minuteShowCompareAvg5 }"
          @click="settings.setMinuteShowCompareAvg5(!settings.minuteShowCompareAvg5)"
        >
          <span>今昨量比 · 5日均量线</span>
          <span class="chk" aria-hidden="true">{{ settings.minuteShowCompareAvg5 ? '✓' : '' }}</span>
        </button>

        <template v-if="canOverlayMarket">
          <button
            type="button"
            role="menuitemcheckbox"
            :aria-checked="settings.chartOverlayMarket"
            class="layer-item"
            :class="{ on: settings.chartOverlayMarket }"
            @click="settings.setChartOverlayMarket(!settings.chartOverlayMarket)"
          >
            <span>分时叠加 · 大盘对照线</span>
            <span class="chk" aria-hidden="true">{{ settings.chartOverlayMarket ? '✓' : '' }}</span>
          </button>
          <button
            type="button"
            role="menuitem"
            class="layer-item"
            @click="toggleMarketMode"
          >
            <span class="layer-sub-label">大盘口径</span>
            <span class="layer-mode-badge">{{ marketModeLabel }}</span>
          </button>
        </template>

        <template v-if="canPosition">
          <div class="layer-sep" />
          <button
            type="button"
            role="menuitemcheckbox"
            :aria-checked="showCostLine"
            class="layer-item"
            :class="{ on: showCostLine }"
            @click="emit('update:showCostLine', !showCostLine)"
          >
            <span>图表叠加 · 持仓成本线</span>
            <span class="chk" aria-hidden="true">{{ showCostLine ? '✓' : '' }}</span>
          </button>
        </template>

        <div v-if="syncNote" class="layer-sync-note">{{ syncNote }}</div>
      </div>
    </Teleport>
  </div>
</template>

<style scoped>
.layers-anchor {
  position: relative;
  flex-shrink: 0;
}

.layers-trigger-btn {
  height: 24px;
  padding: 0 9px;
  border: 1px solid transparent;
  border-radius: 6px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-family: var(--font-sans);
  font-size: 11.5px;
  font-weight: var(--font-weight-semibold);
  cursor: pointer;
  white-space: nowrap;
  transition: background var(--transition-fast), border-color var(--transition-fast);
}

.layers-trigger-btn.compact {
  height: 22px;
  padding: 0 7px;
  font-size: 11px;
}

.layers-trigger-btn:hover,
.layers-trigger-btn.open {
  background: color-mix(in srgb, var(--color-accent) 22%, transparent);
}

.layers-menu {
  position: fixed;
  width: 224px;
  padding: 6px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-1);
  border-radius: 10px;
  box-shadow: var(--shadow-md);
  z-index: calc(var(--z-toast, 500) + 10);
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.layer-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  padding: 7px 8px;
  border: none;
  border-radius: 7px;
  background: transparent;
  font-family: var(--font-sans);
  font-size: 12px;
  color: var(--color-text-secondary);
  text-align: left;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.layer-item:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.layer-item .chk {
  width: 15px;
  height: 15px;
  border-radius: 4px;
  border: 1.5px solid var(--color-border-1);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 10px;
  color: #ffffff;
  flex-shrink: 0;
}

.layer-item.on .chk {
  background: var(--color-accent);
  border-color: var(--color-accent);
}

.layer-sub-label {
  padding-left: 10px;
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.layer-mode-badge {
  padding: 1px 6px;
  border-radius: 4px;
  font-size: 10.5px;
  font-weight: var(--font-weight-semibold);
  background: color-mix(in srgb, var(--color-cost-line) 14%, transparent);
  color: var(--color-cost-line);
}

.layer-sep {
  height: 1px;
  background: var(--color-border-0);
  margin: 4px 6px;
}

.layer-sync-note {
  padding: 5px 8px 2px;
  font-size: 10.5px;
  line-height: 1.4;
  color: var(--color-text-tertiary);
}
</style>
