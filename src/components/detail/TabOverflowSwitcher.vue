<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';

export interface SwitcherOption {
  key: string;
  label: string;
}

const props = withDefaults(
  defineProps<{
    modelValue: string;
    tabs: readonly SwitcherOption[];
    moreOptions?: readonly SwitcherOption[];
    compact?: boolean;
    label: string;
    menuAlign?: 'left' | 'right';
  }>(),
  {
    moreOptions: () => [],
    compact: false,
    menuAlign: 'left',
  },
);

const emit = defineEmits<{
  'update:modelValue': [value: string];
}>();

const open = ref(false);
const triggerRef = ref<HTMLButtonElement | null>(null);
const menuRef = ref<HTMLDivElement | null>(null);
const menuPos = ref<{ top: number; left?: number; right?: number }>({ top: 0, left: 0 });

const activeMore = computed(() =>
  props.moreOptions.find((o) => o.key === props.modelValue) ?? null,
);
const moreLabel = computed(() => activeMore.value?.label ?? '更多');

function updatePosition() {
  const el = triggerRef.value;
  if (!el) return;
  const rect = el.getBoundingClientRect();
  const top = Math.round(rect.bottom + 4);
  if (props.menuAlign === 'right') {
    menuPos.value = { top, right: Math.max(8, Math.round(window.innerWidth - rect.right)) };
  } else {
    menuPos.value = { top, left: Math.max(8, Math.round(rect.left)) };
  }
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
  // Clamp menu within viewport horizontally if needed.
  const menu = menuRef.value;
  if (!menu) return;
  const mr = menu.getBoundingClientRect();
  if (mr.right > window.innerWidth - 8 && menuPos.value.left !== undefined) {
    menuPos.value = { top: menuPos.value.top, right: 8 };
  } else if (mr.left < 8 && menuPos.value.right !== undefined) {
    menuPos.value = { top: menuPos.value.top, left: 8 };
  }
}

function select(key: string) {
  emit('update:modelValue', key);
  close();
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

let listenersAttached = false;

function setListeners(active: boolean) {
  if (typeof window === 'undefined' || active === listenersAttached) return;
  listenersAttached = active;
  if (active) {
    document.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('keydown', onKeydown, true);
    window.addEventListener('resize', close);
    window.addEventListener('scroll', close, true);
  } else {
    document.removeEventListener('pointerdown', onPointerDown, true);
    window.removeEventListener('keydown', onKeydown, true);
    window.removeEventListener('resize', close);
    window.removeEventListener('scroll', close, true);
  }
}

watch(open, setListeners);
onBeforeUnmount(() => setListeners(false));

const menuStyle = computed(() => ({
  top: `${menuPos.value.top}px`,
  ...(menuPos.value.left !== undefined ? { left: `${menuPos.value.left}px` } : {}),
  ...(menuPos.value.right !== undefined ? { right: `${menuPos.value.right}px` } : {}),
}));
</script>

<template>
  <div class="tab-switcher" :class="{ compact }" role="tablist" :aria-label="label">
    <button
      v-for="tab in tabs"
      :key="tab.key"
      type="button"
      role="tab"
      :aria-selected="modelValue === tab.key"
      class="switcher-tab"
      :class="{ active: modelValue === tab.key }"
      @click="select(tab.key)"
    >
      {{ tab.label }}
    </button>

    <template v-if="moreOptions.length > 0">
      <button
        ref="triggerRef"
        type="button"
        class="switcher-tab switcher-more"
        :class="{ active: Boolean(activeMore) }"
        :aria-selected="Boolean(activeMore)"
        aria-haspopup="menu"
        :aria-expanded="open"
        @click="toggleMenu"
      >
        {{ moreLabel }}<span class="more-caret" aria-hidden="true">▾</span>
      </button>

      <Teleport to="body">
        <div
          v-if="open"
          ref="menuRef"
          class="switcher-menu"
          :style="menuStyle"
          role="menu"
          :aria-label="`${label}更多选项`"
        >
          <button
            v-for="opt in moreOptions"
            :key="opt.key"
            type="button"
            role="menuitemradio"
            :aria-checked="modelValue === opt.key"
            class="switcher-menu-item"
            :class="{ active: modelValue === opt.key }"
            @click="select(opt.key)"
          >
            <span class="switcher-menu-check" aria-hidden="true">{{ modelValue === opt.key ? '✓' : '' }}</span>
            <span>{{ opt.label }}</span>
          </button>
        </div>
      </Teleport>
    </template>
  </div>
</template>

<style scoped>
.tab-switcher {
  --sw-pad: 3px 10px;
  --sw-fs: 11.5px;
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 2px;
  border-radius: 7px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  width: fit-content;
  flex-shrink: 0;
}

.tab-switcher.compact {
  --sw-pad: 2px 7px;
  --sw-fs: 11px;
}

.switcher-tab {
  padding: var(--sw-pad);
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: var(--sw-fs);
  font-weight: var(--font-weight-medium);
  font-family: var(--font-sans);
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), box-shadow var(--transition-fast);
  line-height: 1.4;
  white-space: nowrap;
}

.switcher-tab:hover {
  color: var(--color-text-secondary);
}

.switcher-tab.active {
  background: var(--color-surface-1);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
  box-shadow: var(--shadow-sm);
}

.switcher-more {
  display: inline-flex;
  align-items: center;
  gap: 3px;
}

.more-caret {
  font-size: 9px;
  line-height: 1;
}

.switcher-menu {
  position: fixed;
  z-index: calc(var(--z-toast, 500) + 10);
  min-width: 84px;
  display: flex;
  flex-direction: column;
  padding: 4px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-1);
  box-shadow: var(--shadow-md);
}

.switcher-menu-item {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 10px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-primary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  text-align: left;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.switcher-menu-item:hover {
  background: var(--color-surface-2);
}

.switcher-menu-item.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

.switcher-menu-check {
  width: 10px;
  font-size: 10px;
  line-height: 1;
  text-align: center;
}
</style>
