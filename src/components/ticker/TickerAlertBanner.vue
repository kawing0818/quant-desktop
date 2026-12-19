<script setup lang="ts">
// 三端共用盘中新信号提醒条（桌面行情条 / 手机端首页 / 设置页预览）：
// 纯 props/emits，零 Pinia / naive-ui / Tauri 依赖。
import { computed } from 'vue';
import { X, Zap } from '@lucide/vue';
import type { SignalVisualTone } from '@/utils/strategyFormat';

const props = withDefaults(
  defineProps<{
    badge: string;
    text: string;
    rightText?: string;
    tone: SignalVisualTone;
    title?: string;
    variant?: 'desktop' | 'mobile' | 'preview';
    transparent?: boolean;
    dismissible?: boolean;
  }>(),
  {
    rightText: '',
    title: undefined,
    variant: 'desktop',
    transparent: false,
    dismissible: true,
  },
);

const emit = defineEmits<{
  click: [event: MouseEvent];
  dismiss: [];
  mouseenter: [event: MouseEvent];
  mouseleave: [event: MouseEvent];
}>();

const isMobile = computed(() => props.variant === 'mobile');
const isPreview = computed(() => props.variant === 'preview');
const iconSize = computed(() => (isMobile.value ? 13 : 10));
const closeSize = computed(() => (isMobile.value ? 14 : isPreview.value ? 9 : 10));
</script>

<template>
  <div
    class="ticker-alert-banner tabular-nums"
    :class="[
      `sig-${tone}`,
      {
        'is-mobile': isMobile,
        'is-preview': isPreview,
        'is-transparent': transparent,
      },
    ]"
    :role="isPreview ? undefined : 'status'"
    :aria-live="isPreview ? undefined : 'polite'"
    :title="title"
    @mousedown="isPreview ? undefined : $event.stopPropagation()"
    @mouseenter="emit('mouseenter', $event)"
    @mouseleave="emit('mouseleave', $event)"
    @click.stop="emit('click', $event)"
  >
    <span class="alert-left">
      <Zap class="alert-icon" :size="iconSize" aria-hidden="true" />
      <span class="alert-badge">{{ badge }}</span>
      <span class="alert-text">{{ text }}</span>
    </span>
    <span class="alert-actions">
      <span v-if="rightText" class="alert-right">{{ rightText }}</span>
      <button
        v-if="dismissible && !isPreview"
        type="button"
        class="alert-close"
        aria-label="关闭提醒"
        title="关闭提醒"
        @mousedown.stop
        @click.stop="emit('dismiss')"
      >
        <X :size="closeSize" />
      </button>
      <X v-else-if="isPreview" :size="closeSize" class="alert-close-static" aria-hidden="true" />
    </span>
  </div>
</template>

<style scoped>
.ticker-alert-banner {
  --alert-color: var(--color-up);
  --alert-bg: var(--color-up-bg);
  --alert-border: color-mix(in srgb, var(--color-up) 36%, transparent);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 4px;
  margin-bottom: 4px;
  padding: 3px 4px 3px 5px;
  border-radius: 4px;
  border: 1px solid var(--alert-border);
  background: var(--alert-bg);
  color: var(--color-text-primary);
  font-size: 10px;
  line-height: 1.3;
  cursor: pointer;
  animation: ticker-alert-in 0.22s ease-out;
  transition: filter var(--transition-fast), border-color var(--transition-fast);
}
.ticker-alert-banner:hover:not(.is-preview):not(.is-mobile) {
  filter: brightness(1.06);
}
.ticker-alert-banner.is-preview {
  padding: 2px 4px 2px 5px;
  font-size: 9.5px;
  cursor: default;
  animation: none;
}
.ticker-alert-banner.is-transparent {
  background: color-mix(in srgb, var(--color-surface-1) 78%, var(--alert-bg));
  backdrop-filter: blur(4px);
}
.ticker-alert-banner.is-mobile {
  gap: 8px;
  margin-bottom: 0;
  padding: 8px 10px 8px 12px;
  border: none;
  border-bottom: 1px solid var(--alert-border);
  border-radius: 0;
  font-size: 12px;
  animation: none;
}
.ticker-alert-banner.sig-buy {
  --alert-color: var(--color-up);
  --alert-bg: var(--color-up-bg);
  --alert-border: color-mix(in srgb, var(--color-up) 42%, transparent);
}
.ticker-alert-banner.sig-sell,
.ticker-alert-banner.sig-stop {
  --alert-color: var(--color-down);
  --alert-bg: var(--color-down-bg);
  --alert-border: color-mix(in srgb, var(--color-down) 42%, transparent);
}
.ticker-alert-banner.sig-watch {
  --alert-color: var(--color-warning);
  --alert-bg: color-mix(in srgb, var(--color-warning) 16%, transparent);
  --alert-border: color-mix(in srgb, var(--color-warning) 42%, transparent);
}
.ticker-alert-banner.is-mobile.sig-sell,
.ticker-alert-banner.is-mobile.sig-stop,
.ticker-alert-banner.is-mobile.sig-buy {
  --alert-border: color-mix(in srgb, var(--alert-color) 38%, transparent);
}
.ticker-alert-banner.is-mobile.sig-watch {
  --alert-bg: var(--color-warning-bg);
  --alert-border: color-mix(in srgb, var(--color-warning) 38%, transparent);
}

.alert-left {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  min-width: 0;
  flex: 1;
}
.is-mobile .alert-left {
  gap: 6px;
}
.alert-icon {
  flex-shrink: 0;
  color: var(--alert-color);
}
.alert-badge {
  flex-shrink: 0;
  padding: 0 3px;
  border-radius: 2px;
  background: var(--alert-color);
  color: #ffffff;
  font-family: var(--font-sans);
  font-size: 9px;
  font-weight: var(--font-weight-semibold);
  line-height: 14px;
}
.is-preview .alert-badge {
  font-size: 8.5px;
  line-height: 13px;
}
.is-mobile .alert-badge {
  padding: 1px 5px;
  border-radius: 3px;
  font-size: 10.5px;
  line-height: 1.3;
}
.alert-text {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--font-sans);
  font-weight: var(--font-weight-medium);
  color: var(--color-text-primary);
}
.is-mobile .alert-text {
  font-weight: var(--font-weight-semibold);
}
.alert-actions {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  flex-shrink: 0;
}
.is-mobile .alert-actions {
  gap: 6px;
}
.alert-right {
  font-family: var(--font-mono);
  font-size: 9px;
  font-weight: var(--font-weight-semibold);
  color: var(--alert-color);
  white-space: nowrap;
}
.is-mobile .alert-right {
  font-size: 11px;
}
.alert-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 14px;
  height: 14px;
  padding: 0;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast);
}
.alert-close:hover {
  color: var(--color-text-primary);
  background: rgba(128, 128, 128, 0.2);
}
.is-mobile .alert-close {
  width: 22px;
  height: 22px;
  border-radius: var(--radius-sm);
  color: var(--color-text-secondary);
}
.alert-close-static {
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}

@keyframes ticker-alert-in {
  from {
    opacity: 0;
    transform: translateY(-3px);
  }
  to {
    opacity: 1;
    transform: translateY(0);
  }
}
@media (prefers-reduced-motion: reduce) {
  .ticker-alert-banner {
    animation: none;
  }
}
</style>
