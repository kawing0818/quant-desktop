<script setup lang="ts">
// 三端共用板块榜单组件（主界面 / 悬停浮窗 / 手机端概览抽屉）：
// 纯 props/emits，零 Pinia / naive-ui / Tauri 依赖。
import { computed } from 'vue';
import type { MarketDirection, SectorItem } from '@/types';

const props = withDefaults(
  defineProps<{
    industry: SectorItem[];
    concept: SectorItem[];
    direction: MarketDirection;
    hideDirection?: boolean;
    loading?: boolean;
    error?: string | null;
    variant?: 'desktop' | 'popover' | 'mobile';
  }>(),
  {
    loading: false,
    error: null,
    variant: 'desktop',
  },
);

const emit = defineEmits<{
  'update:direction': [direction: MarketDirection];
}>();

const directionOptions: { key: MarketDirection; label: string }[] = [
  { key: 'up', label: '涨幅榜' },
  { key: 'down', label: '跌幅榜' },
];

const columns = computed(() => [
  { key: 'industry', title: '行业板块', emptyText: '行业板块暂不可用', items: props.industry },
  { key: 'concept', title: '概念板块', emptyText: '概念板块暂不可用', items: props.concept },
]);

/** 涨跌配色:A股惯例红涨绿跌,持平为中性灰 —— 平盘不是涨,不能标红。 */
function rowClass(pct: number) {
  return pct > 0 ? 'row-up' : pct < 0 ? 'row-down' : 'row-flat';
}
function pctClass(pct: number) {
  return pct > 0 ? 'pct-up' : pct < 0 ? 'pct-down' : 'pct-flat';
}

/** 榜单方向决定看哪只成分股:涨幅榜看领涨股,跌幅榜看领跌股(不是同一个字段)。 */
const leaderLabel = computed(() => (props.direction === 'up' ? '领涨' : '领跌'));
function leaderOf(s: SectorItem) {
  return props.direction === 'up' ? s.leader_name : s.laggard_name;
}

function pctText(pct: number) {
  if (pct === 0) return '0.00%';
  return `${pct > 0 ? '+' : ''}${pct.toFixed(2)}%`;
}

/** 背景色条宽度:涨跌幅绝对值相对 10%(主板涨停)归一化,封顶 100%,下限 3%。 */
function barWidth(pct: number) {
  const capped = Math.min(Math.abs(pct) / 10, 1);
  return `${Math.max(capped * 100, 3).toFixed(1)}%`;
}
</script>

<template>
  <div class="overview-sectors" :class="`is-${variant}`">
    <div v-if="!hideDirection" class="direction-bar">
      <div class="direction-toggle" role="tablist" aria-label="板块榜单方向">
        <button
          v-for="opt in directionOptions"
          :key="opt.key"
          class="direction-btn"
          :class="{ 'direction-btn-active': direction === opt.key }"
          type="button"
          role="tab"
          :aria-selected="direction === opt.key"
          @click="emit('update:direction', opt.key)"
        >
          {{ opt.label }}
        </button>
      </div>
    </div>

    <!-- 命令整体失败时错误落地展示;部分字段失败由后端降级,不会走到这里 -->
    <p v-if="error" class="sector-error">{{ error }}</p>
    <div v-else class="sector-columns">
      <section v-for="col in columns" :key="col.key" class="sector-column">
        <h4 class="sector-column-title">{{ col.title }}</h4>
        <ul v-if="col.items.length > 0" class="sector-list">
          <li
            v-for="(s, i) in col.items"
            :key="s.code"
            class="sector-row"
            :class="rowClass(s.change_pct)"
          >
            <span
              v-if="s.change_pct !== 0"
              class="sector-bar"
              aria-hidden="true"
              :style="{ width: barWidth(s.change_pct) }"
            />
            <span class="sector-rank tabular-nums" :class="{ 'rank-top': i < 3 }">{{ i + 1 }}</span>
            <span class="sector-name">{{ s.name }}</span>
            <span class="sector-pct tabular-nums" :class="pctClass(s.change_pct)">
              {{ pctText(s.change_pct) }}
            </span>
            <span class="sector-leader">
              <template v-if="leaderOf(s)">
                <span class="leader-label">{{ leaderLabel }}</span>{{ leaderOf(s) }}
              </template>
              <template v-else>--</template>
            </span>
          </li>
        </ul>
        <p v-else-if="loading" class="sector-empty">加载中…</p>
        <p v-else class="sector-empty">{{ col.emptyText }}</p>
      </section>
    </div>
  </div>
</template>

<style scoped>
.direction-bar {
  margin-bottom: var(--space-2);
}
.is-mobile .direction-bar {
  position: sticky;
  top: 0;
  z-index: 1;
  margin-bottom: 10px;
  padding-bottom: 2px;
  background: var(--color-surface-1);
}

.direction-toggle {
  display: flex;
  gap: 2px;
  padding: 2px;
  border-radius: var(--radius-md);
  background: var(--color-surface-2);
  width: fit-content;
}
.direction-btn {
  padding: 3px 12px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  font-size: var(--text-xs);
  font-family: var(--font-sans);
  line-height: 1.4;
  cursor: pointer;
  transition: all var(--transition-fast);
}
.is-mobile .direction-btn {
  padding: 4px 14px;
  font-size: 12px;
}
.direction-btn:hover {
  color: var(--color-text-secondary);
}
.direction-btn-active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}
.is-mobile .direction-btn-active {
  font-weight: var(--font-weight-semibold);
}

.sector-columns {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: var(--space-6);
}
.is-mobile .sector-columns {
  grid-template-columns: 1fr;
  gap: 16px;
}
@media (min-width: 640px) {
  .is-mobile .sector-columns {
    grid-template-columns: 1fr 1fr;
    gap: 20px;
  }
}

.sector-column-title {
  margin: 0 0 var(--space-3);
  font-size: var(--text-xs);
  font-weight: var(--font-weight-medium);
  color: var(--color-text-secondary);
}
.is-mobile .sector-column-title {
  margin-bottom: 8px;
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
}

.sector-list {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  list-style: none;
  margin: 0;
  padding: 0;
}
.is-mobile .sector-list {
  gap: 6px;
}

.sector-row {
  position: relative;
  display: grid;
  grid-template-columns: 14px minmax(0, 1fr) auto 104px;
  align-items: center;
  gap: var(--space-3);
  padding: 4px 8px;
  border-radius: var(--radius-md);
}
.is-mobile .sector-row {
  grid-template-columns: 16px minmax(0, 1fr) auto 96px;
  gap: 8px;
  padding: 6px 8px;
  font-size: 13px;
}

.sector-bar {
  position: absolute;
  left: 0;
  top: 0;
  bottom: 0;
  border-radius: var(--radius-md);
  pointer-events: none;
}
.row-up .sector-bar {
  background: linear-gradient(90deg, var(--color-up-bar), var(--color-up-bar-end));
}
.row-down .sector-bar {
  background: linear-gradient(90deg, var(--color-down-bar), var(--color-down-bar-end));
}

.sector-rank {
  position: relative;
  text-align: right;
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.is-mobile .sector-rank {
  font-size: 11.5px;
}
.rank-top {
  color: var(--color-text-secondary);
  font-weight: var(--font-weight-medium);
}
.is-mobile .rank-top {
  font-weight: var(--font-weight-semibold);
}

.sector-name {
  position: relative;
  min-width: 0;
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.is-mobile .sector-name {
  font-weight: var(--font-weight-medium);
}

.sector-pct {
  position: relative;
  justify-self: end;
  min-width: 56px;
  text-align: right;
  font-size: var(--text-xs);
  font-weight: var(--font-weight-semibold);
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  white-space: nowrap;
}
.is-mobile .sector-pct {
  font-size: 12px;
  font-family: var(--font-mono);
}
.pct-up { background: var(--color-up-bg); color: var(--color-up); }
.pct-down { background: var(--color-down-bg); color: var(--color-down); }
.pct-flat { background: var(--color-surface-2); color: var(--color-text-secondary); }

.sector-leader {
  position: relative;
  color: var(--color-text-secondary);
  text-align: left;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.is-mobile .sector-leader {
  font-size: 12px;
}
.leader-label {
  margin-right: 4px;
  color: var(--color-text-tertiary);
}

.sector-empty,
.sector-error {
  margin: 0;
  padding: var(--space-2) 0;
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.is-mobile .sector-empty,
.is-mobile .sector-error {
  font-size: 12px;
}
.sector-error {
  color: var(--color-text-secondary);
}
</style>
