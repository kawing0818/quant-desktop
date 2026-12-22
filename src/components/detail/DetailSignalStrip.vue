<script setup lang="ts">
import { ref } from 'vue';
import { Activity } from '@lucide/vue';
import type { DetailSignalStripDisplay } from '@/utils/strategyFormat';

const props = withDefaults(
  defineProps<{
    strip: DetailSignalStripDisplay;
    density?: 'desktop' | 'compact' | 'mobile';
    actionLabel?: string;
    actionTitle?: string;
    actionIcon?: 'activity' | 'none';
    expandable?: boolean;
  }>(),
  {
    density: 'desktop',
    actionLabel: undefined,
    actionTitle: undefined,
    actionIcon: 'none',
    expandable: false,
  },
);

const emit = defineEmits<{
  action: [];
}>();

const expanded = ref(false);

function toggleExpand() {
  if (props.expandable) expanded.value = !expanded.value;
}
</script>

<template>
  <div class="signal-strip-shell" :class="`density-${density}`">
    <component
      :is="expandable ? 'button' : 'div'"
      :type="expandable ? 'button' : undefined"
      class="detail-signal-strip tabular-nums"
      :class="`sig-${strip.tone}`"
      :title="expandable ? undefined : strip.fullTitle"
      :aria-expanded="expandable ? expanded : undefined"
      @click="toggleExpand"
    >
      <span class="ds-badge">{{ strip.badge }}</span>
      <span
        v-if="strip.strengthChip"
        class="ds-strength-chip"
        :class="[`sc-${strip.strengthChip.tone}`, { 'is-tentative': strip.strengthChip.tentative }]"
        :title="strip.strengthChip.note"
      >
        <span class="sc-dot" aria-hidden="true" />
        <span class="sc-label">{{ strip.strengthChip.label }}</span>
        <span v-if="density !== 'mobile' && strip.strengthChip.metric" class="sc-metric">{{ strip.strengthChip.metric }}</span>
      </span>
      <span v-if="density === 'mobile'" class="ds-reason">
        {{ strip.reason ? `${strip.compactMeta} · ${strip.reason}` : strip.compactMeta }}
      </span>
      <template v-else>
        <span class="ds-meta">{{ strip.meta }}</span>
        <span v-if="strip.reason" class="ds-reason">{{ strip.reason }}</span>
        <span v-else class="ds-spacer" aria-hidden="true" />
      </template>

      <span
        v-if="strip.positionPnlText || strip.stopLossText || strip.targetText"
        class="ds-levels"
      >
        <span v-if="strip.positionPnlText" :class="strip.positionPnlTone">
          持仓 {{ strip.positionPnlText }}
        </span>
        <span v-if="strip.stopLossText" class="ds-level">
          {{ density === 'mobile' ? 'N止' : 'N止损' }} {{ strip.stopLossText }}
        </span>
        <span v-if="strip.targetText" class="ds-level">
          {{ density === 'mobile' ? '目' : '目标' }} {{ strip.targetText }}
        </span>
      </span>

      <button
        v-if="actionLabel"
        type="button"
        class="ds-action"
        :title="actionTitle"
        @click.stop="emit('action')"
      >
        <Activity v-if="actionIcon === 'activity'" :size="11" aria-hidden="true" />
        {{ actionLabel }}
      </button>
    </component>

    <div v-if="expandable && expanded" class="ds-expand-note tabular-nums">
      <div>{{ strip.fullTitle }}</div>
      <div v-if="strip.intradayTag" class="ds-expand-factors">分时状态：{{ strip.intradayTag }}</div>
      <div v-if="strip.strengthChip?.note" class="ds-expand-strength">强弱状态：{{ strip.strengthChip.note }}</div>
    </div>
  </div>
</template>

<style scoped>
.signal-strip-shell {
  --strip-pad: 4px 8px;
  --strip-gap: 8px;
  --strip-radius: var(--radius-sm);
  --badge-pad: 1px 6px;
  --badge-radius: var(--radius-sm);
  --badge-fs: 11px;
  --level-gap: 8px;
  --level-fs: 11px;
  --level-color: var(--color-text-secondary);
  --reason-color: var(--color-text-primary);
  --action-fs: 11px;
  display: flex;
  flex-direction: column;
  gap: 4px;
  flex-shrink: 0;
}

.signal-strip-shell.density-compact {
  --action-fs: 10.5px;
}

.signal-strip-shell.density-mobile {
  --strip-pad: 5px 8px;
  --strip-gap: 6px;
  --strip-radius: var(--radius-md);
  --badge-radius: 3px;
  --badge-fs: 10.5px;
  --level-gap: 6px;
  --level-fs: 10.5px;
  --level-color: var(--color-text-primary);
  --reason-color: var(--color-text-secondary);
}

.detail-signal-strip {
  --sig-color: var(--color-text-secondary);
  --sig-bg: var(--color-surface-2);
  width: 100%;
  display: flex;
  align-items: center;
  gap: var(--strip-gap);
  padding: var(--strip-pad);
  border-radius: var(--strip-radius);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  font-size: 11px;
  font-family: var(--font-sans);
  line-height: 1.3;
  text-align: left;
  overflow: hidden;
}

button.detail-signal-strip {
  cursor: pointer;
}

.detail-signal-strip.sig-buy { --sig-color: var(--color-up); --sig-bg: var(--color-up-bg); }
.detail-signal-strip.sig-watch { --sig-color: var(--color-warning); --sig-bg: var(--color-warning-bg); }
.detail-signal-strip.sig-sell,
.detail-signal-strip.sig-stop { --sig-color: var(--color-down); --sig-bg: var(--color-down-bg); }
.detail-signal-strip.sig-hold { --sig-color: var(--color-accent); --sig-bg: var(--color-accent-dim); }

.ds-badge {
  flex-shrink: 0;
  padding: var(--badge-pad);
  border-radius: var(--badge-radius);
  background: var(--sig-bg);
  color: var(--sig-color);
  font-size: var(--badge-fs);
  font-weight: var(--font-weight-semibold);
}

.ds-strength-chip {
  --sc-color: var(--color-text-secondary);
  --sc-bg: var(--color-surface-2);
  --sc-border: transparent;
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  padding: 1px 5px;
  border: 1px solid var(--sc-border);
  border-radius: var(--radius-full);
  background: var(--sc-bg);
  color: var(--sc-color);
  font-size: 10px;
  line-height: 1.2;
  white-space: nowrap;
}

.ds-strength-chip.sc-up {
  --sc-color: var(--color-up);
  --sc-bg: var(--color-up-bg);
}

.ds-strength-chip.sc-down {
  --sc-color: var(--color-down);
  --sc-bg: var(--color-down-bg);
}

.ds-strength-chip.sc-weak {
  --sc-color: var(--color-text-secondary);
  --sc-bg: var(--color-surface-2);
  --sc-border: var(--color-border-0);
}

.ds-strength-chip.is-tentative {
  border-style: dashed;
  border-color: color-mix(in srgb, var(--sc-color) 45%, transparent);
  opacity: 0.82;
}

.sc-dot {
  width: 4px;
  height: 4px;
  border-radius: 9999px;
  background: var(--sc-color);
  flex-shrink: 0;
}

.sc-label {
  font-weight: var(--font-weight-medium);
}

.sc-metric {
  font-family: var(--font-mono);
  opacity: 0.88;
}

.density-mobile .sig-buy .ds-badge { background: var(--color-up); color: #ffffff; }
.density-mobile .sig-sell .ds-badge,
.density-mobile .sig-stop .ds-badge { background: var(--color-down); color: #ffffff; }

.ds-meta {
  flex-shrink: 0;
  color: var(--color-text-secondary);
}

.ds-reason {
  flex: 1;
  min-width: 0;
  color: var(--reason-color);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ds-spacer {
  flex: 1;
  min-width: 0;
}

.ds-levels {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: var(--level-gap);
  font-family: var(--font-mono);
  font-size: var(--level-fs);
  color: var(--level-color);
  white-space: nowrap;
}

.ds-levels .up { color: var(--color-up); font-weight: var(--font-weight-semibold); }
.ds-levels .down { color: var(--color-down); font-weight: var(--font-weight-semibold); }
.ds-level { white-space: nowrap; }

.ds-action {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 20px;
  padding: 0 7px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: var(--action-fs);
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}

.ds-action:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
  background: var(--color-accent-dim);
}

.ds-expand-note {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 5px 8px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 11px;
  line-height: 1.45;
  word-break: break-word;
}

.ds-expand-factors,
.ds-expand-strength {
  font-size: 10.5px;
  color: var(--color-text-tertiary);
}
</style>
