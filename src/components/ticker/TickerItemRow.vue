<script setup lang="ts">
// 桌面行情条（248px 紧凑 / 324px 舒适）与设置页预览共用的单行标的组件：
// 纯 props/emits，零 Pinia / naive-ui / Tauri 依赖，分时图通过 #chart 插槽注入。
// 绝不在内部使用原生 HTML [title] 属性（悬停由自定义图表浮窗承接，无障碍走 aria-description）。
import { computed } from 'vue';
import type { TickerWidthMode } from '@/utils/prefs';
import type {
  CompactTickerBadge,
  TickerPositionDisplay,
  WatchSignalSubrow,
} from '@/utils/strategyFormat';
import type { TickerMaRowData } from './TickerSubRows.vue';

const props = withDefaults(
  defineProps<{
    widthMode?: TickerWidthMode;
    isIndex?: boolean;
    name: string;
    nameTitle?: string;
    priceText: string;
    hasPrice?: boolean;
    changePctText: string;
    hasChangePct?: boolean;
    tone: 'up' | 'down' | 'flat';
    deltaText?: string;
    deltaTone?: 'up' | 'down' | 'flat' | '';
    showChart?: boolean;
    showTurnoverDelta?: boolean;
    transparent?: boolean;
    tickerKey?: string;
    ma?: TickerMaRowData | null;
    watchMode?: boolean;
    watchSignal?: WatchSignalSubrow | null;
    positionAlert?: CompactTickerBadge | null;
    position?: TickerPositionDisplay | null;
    focusBadge?: CompactTickerBadge | null;
  }>(),
  {
    widthMode: 'comfort',
    isIndex: false,
    nameTitle: undefined,
    hasPrice: true,
    hasChangePct: true,
    deltaText: '',
    deltaTone: '',
    showChart: false,
    showTurnoverDelta: false,
    transparent: false,
    tickerKey: undefined,
    ma: null,
    watchMode: false,
    watchSignal: null,
    positionAlert: null,
    position: null,
    focusBadge: null,
  },
);

const emit = defineEmits<{
  mouseenter: [event: MouseEvent];
  contextmenu: [event: MouseEvent];
  editPosition: [];
}>();

const showDelta = computed(() => Boolean(props.showTurnoverDelta && props.deltaText));

const hasMeta = computed(() =>
  Boolean(!props.isIndex && (props.position || props.ma || showDelta.value)),
);

const activeBadge = computed<CompactTickerBadge | null>(() => {
  if (props.positionAlert) return props.positionAlert;
  if (props.watchSignal) {
    return {
      text: props.watchSignal.shortTag,
      tone: props.watchSignal.tone,
      title: props.watchSignal.title,
    };
  }
  return props.focusBadge ?? null;
});

const positionTagText = computed(() => {
  const p = props.position;
  if (!p) return '';
  return p.pnlText && p.pnlText !== '--' ? `持${p.pnlText}` : '持仓';
});

const rowDescription = computed(() =>
  [
    props.nameTitle,
    props.position && `持仓 · 成本 ${props.position.costText} · 盈亏 ${props.position.pnlText}`,
    props.positionAlert?.title,
    props.watchSignal?.title,
    !props.positionAlert && !props.watchSignal ? props.focusBadge?.title : undefined,
    props.ma && `${props.ma.label} ${props.ma.priceText} · ${props.ma.distanceText}`,
    showDelta.value && `增缩量 ${props.deltaText}`,
  ]
    .filter(Boolean)
    .join(' · ') || undefined,
);

const isNarrow = computed(() => props.widthMode === 'narrow');
</script>

<template>
  <div
    :data-ticker-key="tickerKey"
    class="ticker-item"
    :class="[
      `mode-${widthMode}`,
      {
        'is-index': isIndex,
        'has-meta': hasMeta,
        'with-chart': showChart,
        'is-watch-row': watchMode,
        'is-holding': Boolean(position),
        'is-transparent': transparent,
      },
    ]"
    role="group"
    :aria-label="name"
    :aria-description="rowDescription"
    @mouseenter="emit('mouseenter', $event)"
    @contextmenu="emit('contextmenu', $event)"
  >
    <!-- 1. 展开指数行（始终清爽单行） -->
    <div v-if="isIndex" class="tk-line tk-index-row">
      <div class="tk-index-left">
        <span class="tk-name">{{ name }}</span>
        <span
          v-if="showDelta && !isNarrow"
          class="tk-delta tabular-nums"
          :class="deltaTone"
        >{{ deltaText }}</span>
      </div>
      <div v-if="showChart" class="tk-chart">
        <slot name="chart" />
      </div>
      <div class="tk-right">
        <span v-if="hasPrice" class="tk-price tabular-nums">{{ priceText }}</span>
        <span v-else class="tk-na tabular-nums">--</span>
        <span class="tk-pct-pill tabular-nums" :class="hasChangePct ? tone : 'flat'">
          {{ hasChangePct ? changePctText : '--' }}
        </span>
      </div>
    </div>

    <!-- 2. 舒适模式（324px）：统一水平骨架，分时图显隐不引起布局变形 -->
    <div v-else-if="!isNarrow" class="tk-line tk-comfort-row">
      <div class="tk-comfort-left">
        <div class="tk-head">
          <span class="tk-name">{{ name }}</span>
          <span
            v-if="activeBadge"
            class="focus-badge"
            :data-focus="activeBadge.tone"
          >{{ activeBadge.text }}</span>
        </div>
        <div v-if="hasMeta" class="tk-meta tabular-nums">
          <button
            v-if="position"
            type="button"
            class="tk-pos-btn tabular-nums"
            :class="position.tone"
            :aria-label="`编辑 ${name} 持仓成本 ${position.costText}，盈亏 ${position.pnlText}`"
            @mousedown.left.stop="emit('editPosition')"
            @click.stop="!$event.detail && emit('editPosition')"
          >{{ positionTagText }}</button>
          <span
            v-if="ma"
            class="tk-ma tabular-nums"
            :class="[`ma-c-${ma.colorIndex}`, { 'is-touch': ma.level === 2 }]"
          >{{ ma.label }} {{ ma.distanceText }}</span>
          <span
            v-if="showDelta"
            class="tk-delta tabular-nums"
            :class="deltaTone"
          >{{ deltaText }}</span>
        </div>
      </div>
      <div v-if="showChart" class="tk-chart">
        <slot name="chart" />
      </div>
      <div class="tk-right">
        <span v-if="hasPrice" class="tk-price tabular-nums">{{ priceText }}</span>
        <span v-else class="tk-na tabular-nums">--</span>
        <span class="tk-pct-pill tabular-nums" :class="hasChangePct ? tone : 'flat'">
          {{ hasChangePct ? changePctText : '--' }}
        </span>
      </div>
    </div>

    <!-- 3a. 紧凑模式（248px）且有副行元数据：Mobile 灵感两行布局 -->
    <div v-else-if="hasMeta" class="tk-narrow-2line">
      <div class="tk-narrow-top">
        <div class="tk-head">
          <span class="tk-name">{{ name }}</span>
          <span
            v-if="activeBadge"
            class="focus-badge"
            :data-focus="activeBadge.tone"
          >{{ activeBadge.text }}</span>
        </div>
        <div class="tk-right">
          <span v-if="hasPrice" class="tk-price tabular-nums">{{ priceText }}</span>
          <span v-else class="tk-na tabular-nums">--</span>
          <span class="tk-pct-pill tabular-nums" :class="hasChangePct ? tone : 'flat'">
            {{ hasChangePct ? changePctText : '--' }}
          </span>
        </div>
      </div>
      <div class="tk-narrow-bottom">
        <div class="tk-meta tabular-nums">
          <button
            v-if="position"
            type="button"
            class="tk-pos-btn tabular-nums"
            :class="position.tone"
            :aria-label="`编辑 ${name} 持仓成本 ${position.costText}，盈亏 ${position.pnlText}`"
            @mousedown.left.stop="emit('editPosition')"
            @click.stop="!$event.detail && emit('editPosition')"
          >{{ positionTagText }}</button>
          <span
            v-if="ma"
            class="tk-ma tabular-nums"
            :class="[`ma-c-${ma.colorIndex}`, { 'is-touch': ma.level === 2 }]"
          >{{ ma.label }} {{ ma.distanceText }}</span>
          <span
            v-if="showDelta"
            class="tk-delta tabular-nums"
            :class="deltaTone"
          >{{ deltaText }}</span>
        </div>
        <div v-if="showChart" class="tk-chart">
          <slot name="chart" />
        </div>
      </div>
    </div>

    <!-- 3b. 紧凑模式（248px）且无副行元数据：高密度清爽单行折叠 -->
    <div v-else class="tk-line tk-narrow-1line" :class="{ 'has-inline-chart': showChart && !activeBadge }">
      <div class="tk-head">
        <span class="tk-name">{{ name }}</span>
        <span
          v-if="activeBadge"
          class="focus-badge"
          :data-focus="activeBadge.tone"
        >{{ activeBadge.text }}</span>
      </div>
      <div v-if="showChart && !activeBadge" class="tk-chart">
        <slot name="chart" />
      </div>
      <div class="tk-right">
        <span v-if="hasPrice" class="tk-price tabular-nums">{{ priceText }}</span>
        <span v-else class="tk-na tabular-nums">--</span>
        <span class="tk-pct-pill tabular-nums" :class="hasChangePct ? tone : 'flat'">
          {{ hasChangePct ? changePctText : '--' }}
        </span>
      </div>
    </div>
  </div>
</template>

<style scoped src="./focusBadge.css"></style>
<style scoped>
.ticker-item {
  display: flex;
  flex-direction: column;
  justify-content: center;
  box-sizing: border-box;
  border-radius: 5px;
  border-bottom: 1px solid color-mix(in srgb, var(--color-border-0) 55%, transparent);
  transition: background-color var(--transition-fast);
}
.ticker-item:last-child {
  border-bottom: none;
}
.ticker-item.is-transparent {
  border-bottom-color: rgba(128, 128, 128, 0.2);
}
.ticker-item:hover {
  background: var(--color-accent-dim);
}

/* ── 高度与内边距分档 ── */
.ticker-item.is-index {
  min-height: 28px;
  padding: 3px 5px;
}
.ticker-item.mode-comfort:not(.is-index):not(.has-meta) {
  min-height: 30px;
  padding: 4px 5px;
}
.ticker-item.mode-comfort:not(.is-index).has-meta {
  min-height: 44px;
  padding: 5px 5px;
}
.ticker-item.mode-narrow:not(.is-index):not(.has-meta) {
  min-height: 30px;
  padding: 4px 5px;
}
.ticker-item.mode-narrow:not(.is-index).has-meta {
  min-height: 44px;
  padding: 4px 5px;
}

/* ── 水平行骨架（与 .ticker-col-header 共用完全一致的 CSS Grid 列宽） ── */
.tk-line {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 104px;
  align-items: center;
  gap: 4px;
  min-width: 0;
  width: 100%;
}
.with-chart .tk-comfort-row,
.with-chart .tk-index-row {
  grid-template-columns: minmax(0, 1fr) 40px 104px;
  gap: 3px;
}
.mode-narrow .tk-index-row,
.tk-narrow-1line {
  grid-template-columns: minmax(0, 1fr) 104px;
  gap: 4px;
}
.mode-narrow.with-chart .tk-index-row,
.tk-narrow-1line.has-inline-chart {
  grid-template-columns: minmax(0, 1fr) 38px 104px;
  gap: 4px;
}
.tk-index-left {
  display: flex;
  align-items: baseline;
  gap: 6px;
  min-width: 0;
  overflow: hidden;
}
.tk-comfort-left {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.tk-head {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
}
.tk-name {
  flex: 0 1 auto;
  min-width: 0;
  color: var(--color-text-primary);
  font-size: 12.5px;
  font-weight: 600;
  line-height: 1.25;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.mode-narrow .tk-name,
.is-index .tk-name {
  font-size: 12px;
}
.focus-badge {
  font-family: var(--font-sans);
  font-size: 9.5px;
  line-height: 15px;
  padding: 0 4px;
  border-radius: 3px;
}

/* ── 副行元数据（持仓盈亏 + 最近均线 + 增缩量同屏并列） ── */
.tk-meta {
  display: flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  font-family: var(--font-mono);
  font-size: 10px;
  line-height: 1.25;
}
.mode-narrow .tk-meta {
  flex: 1;
  gap: 4px;
  font-size: 10px;
}

.tk-pos-btn {
  flex: none;
  display: inline-flex;
  align-items: center;
  height: auto;
  padding: 0;
  border: none;
  border-radius: 0;
  background: transparent;
  font: inherit;
  font-weight: 600;
  line-height: 1.25;
  white-space: nowrap;
  cursor: pointer;
  transition: opacity var(--transition-fast);
}
.tk-pos-btn:hover {
  text-decoration: underline;
}
.tk-pos-btn.flat {
  color: var(--color-cost-line);
}

.tk-ma {
  flex: none;
  white-space: nowrap;
  color: var(--color-text-secondary);
}
.tk-ma.is-touch {
  font-weight: 600;
}
.ma-c-0 { color: var(--color-ma-5); }
.ma-c-1 { color: var(--color-ma-10); }
.ma-c-2 { color: var(--color-ma-20); }
.ma-c-3 { color: var(--color-ma-30); }
.ma-c-4 { color: var(--color-ma-60); }
.ma-c-5 { color: var(--color-ma-120); }

.tk-delta {
  flex: none;
  white-space: nowrap;
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--color-text-secondary);
}
.mode-narrow .tk-delta {
  font-size: 10px;
}

/* ── 迷你分时槽 ── */
.tk-chart {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
}

/* ── 右侧现价 + 柔和底色涨跌幅胶囊 ── */
.tk-right {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 4px;
  min-width: 0;
  flex-shrink: 0;
  font-family: var(--font-mono);
}
.tk-price {
  color: var(--color-text-primary);
  font-size: 12.5px;
  font-weight: 700;
  line-height: 1.2;
  text-align: right;
  white-space: nowrap;
}
.mode-narrow .tk-price,
.is-index .tk-price {
  font-size: 12px;
}
.tk-na {
  color: var(--color-text-tertiary);
  font-size: 12px;
  text-align: right;
}
.tk-pct-pill {
  min-width: 52px;
  height: 22px;
  padding: 0 4px;
  box-sizing: border-box;
  border-radius: 5px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 11px;
  font-weight: 600;
  line-height: 1;
  white-space: nowrap;
}
.is-index .tk-pct-pill {
  height: 20px;
  font-size: 10.5px;
}
.mode-narrow .tk-pct-pill {
  min-width: 48px;
  height: 20px;
  padding: 0 4px;
  font-size: 10.5px;
}
.mode-narrow.is-index .tk-pct-pill {
  height: 19px;
  font-size: 10px;
}
.tk-pct-pill.up {
  color: var(--color-up);
  background: var(--color-up-bg);
}
.tk-pct-pill.down {
  color: var(--color-down);
  background: var(--color-down-bg);
}
.tk-pct-pill.flat {
  color: var(--color-text-secondary);
  background: var(--color-surface-2);
}

/* ── 紧凑模式两行布局 ── */
.tk-narrow-2line {
  display: flex;
  flex-direction: column;
  gap: 3px;
  width: 100%;
  min-width: 0;
}
.tk-narrow-top {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 104px;
  align-items: center;
  gap: 4px;
  min-width: 0;
  width: 100%;
}
.tk-narrow-bottom {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  min-width: 0;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-secondary); }
</style>
