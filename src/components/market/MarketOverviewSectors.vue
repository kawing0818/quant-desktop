<script setup lang="ts">
// 三端共用板块榜单组件（主界面 / 悬停浮窗 / 手机端）：纯 props，零 Pinia / naive-ui / Tauri 依赖。
import { computed } from 'vue';
import type { MarketDirection, SectorItem } from '@/types';

const props = withDefaults(
  defineProps<{
    industry: SectorItem[];
    concept: SectorItem[];
    direction: MarketDirection;
    loading?: boolean;
    error?: string | null;
    variant?: 'desktop' | 'popover' | 'mobile';
    skeletonRows?: number;
  }>(),
  {
    loading: false,
    error: null,
    variant: 'desktop',
    skeletonRows: 5,
  },
);

const columns = computed(() => [
  { key: 'industry', title: '行业板块', emptyText: '行业板块暂不可用', items: props.industry },
  { key: 'concept', title: '概念板块', emptyText: '概念板块暂不可用', items: props.concept },
]);

/** 移动端合并行业/概念为紧凑单榜并按涨跌幅排序，贴合卡片空间限制。 */
const mobileUnifiedItems = computed<SectorItem[]>(() => {
  const seen = new Set<string>();
  const all: SectorItem[] = [];
  for (const s of [...props.industry, ...props.concept]) {
    if (seen.has(s.code)) continue;
    seen.add(s.code);
    all.push(s);
  }
  return all.sort((a, b) =>
    props.direction === 'up' ? b.change_pct - a.change_pct : a.change_pct - b.change_pct,
  );
});

const skeletonCount = computed(() => Math.max(1, Math.min(20, Math.round(props.skeletonRows || 5))));

function rowClass(pct: number) {
  return pct > 0 ? 'row-up' : pct < 0 ? 'row-down' : 'row-flat';
}
function pctClass(pct: number) {
  return pct > 0 ? 'pct-up' : pct < 0 ? 'pct-down' : 'pct-flat';
}
const leaderLabel = computed(() => (props.direction === 'up' ? '领涨' : '领跌'));
function leaderOf(s: SectorItem) {
  return props.direction === 'up' ? s.leader_name : s.laggard_name;
}
function pctText(pct: number) {
  if (pct === 0) return '0.00%';
  return `${pct > 0 ? '+' : ''}${pct.toFixed(2)}%`;
}
function barWidth(pct: number) {
  const capped = Math.min(Math.abs(pct) / 10, 1);
  return `${Math.max(capped * 100, 3).toFixed(1)}%`;
}
</script>

<template>
  <div class="overview-sectors" :class="`is-${variant}`">
    <p v-if="error" class="sector-error">{{ error }}</p>
    <div v-else-if="variant === 'mobile'" class="mobile-sector-wrap">
      <ul v-if="mobileUnifiedItems.length > 0" class="sector-list">
        <li
          v-for="(s, i) in mobileUnifiedItems"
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
          <span class="sector-leader">{{ leaderOf(s) || '--' }}</span>
        </li>
      </ul>
      <ul v-else-if="loading" class="sector-list" aria-busy="true" aria-label="板块排行加载中">
        <li v-for="idx in skeletonCount" :key="idx" class="sector-row is-skeleton" aria-hidden="true">
          <span class="skel-bar skel-rank" />
          <span class="skel-bar skel-name" />
          <span class="skel-bar skel-pct" />
          <span class="skel-bar skel-leader" />
        </li>
      </ul>
      <p v-else class="sector-empty">板块数据暂不可用</p>
    </div>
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
        <ul v-else-if="loading" class="sector-list" aria-busy="true" aria-label="板块排行加载中">
          <li v-for="idx in skeletonCount" :key="idx" class="sector-row is-skeleton" aria-hidden="true">
            <span class="skel-bar skel-rank" />
            <span class="skel-bar skel-name" />
            <span class="skel-bar skel-pct" />
            <span class="skel-bar skel-leader" />
          </li>
        </ul>
        <p v-else class="sector-empty">{{ col.emptyText }}</p>
      </section>
    </div>
  </div>
</template>

<style scoped>
.sector-columns {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 14px;
}
.sector-column { min-width: 0; }
.sector-column-title {
  margin: 0 0 8px;
  font-size: 11.5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-secondary);
}
.sector-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  list-style: none;
  margin: 0;
  padding: 0;
}
.sector-row {
  position: relative;
  display: grid;
  grid-template-columns: 18px minmax(0, 1fr) 62px 84px;
  align-items: center;
  gap: 6px;
  padding: 6px 8px;
  min-height: 31px;
  border-radius: 7px;
  font-size: 12px;
  line-height: 1.4;
  background: var(--color-surface-2);
  overflow: hidden;
}
.is-mobile .sector-row {
  grid-template-columns: 20px minmax(0, 1fr) auto 76px;
  gap: 8px;
  padding: 8px 10px;
  min-height: 44px;
  border-radius: 8px;
  font-size: 15px;
}
.sector-row.is-skeleton { pointer-events: none; }
.skel-bar {
  display: block;
  height: 11px;
  border-radius: 4px;
  background: var(--color-surface-3);
  animation: sector-skel-pulse 1.3s ease-in-out infinite;
}
.skel-rank { width: 12px; justify-self: end; }
.skel-name { width: 72%; }
.skel-pct { width: 48px; height: 16px; justify-self: end; }
.skel-leader { width: 76%; }
@keyframes sector-skel-pulse {
  0%, 100% { opacity: 0.45; }
  50% { opacity: 0.9; }
}
@media (prefers-reduced-motion: reduce) {
  .skel-bar { animation: none; opacity: 0.65; }
}
.sector-bar {
  position: absolute;
  left: 0;
  top: 0;
  bottom: 0;
  border-radius: 7px;
  pointer-events: none;
  z-index: 0;
}
.row-up .sector-bar { background: linear-gradient(90deg, var(--color-up-bar), var(--color-up-bar-end)); }
.row-down .sector-bar { background: linear-gradient(90deg, var(--color-down-bar), var(--color-down-bar-end)); }
.sector-rank {
  position: relative;
  z-index: 1;
  text-align: right;
  font-size: 11px;
  color: var(--color-text-tertiary);
}
.is-mobile .sector-rank { font-size: 13px; }
.rank-top { color: var(--color-text-secondary); font-weight: var(--font-weight-semibold); }
.sector-name {
  position: relative;
  z-index: 1;
  min-width: 0;
  color: var(--color-text-primary);
  font-weight: var(--font-weight-medium);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.sector-pct {
  position: relative;
  z-index: 1;
  justify-self: end;
  min-width: 56px;
  text-align: right;
  font-family: var(--font-mono);
  font-size: 11.5px;
  font-weight: var(--font-weight-semibold);
  padding: 1px 6px;
  border-radius: 4px;
  white-space: nowrap;
}
.is-mobile .sector-pct { font-size: 14px; padding: 2px 7px; }
.pct-up { background: var(--color-up-bg); color: var(--color-up); }
.pct-down { background: var(--color-down-bg); color: var(--color-down); }
.pct-flat { background: var(--color-surface-3); color: var(--color-text-secondary); }
.sector-leader {
  position: relative;
  z-index: 1;
  color: var(--color-text-secondary);
  font-size: 11.5px;
  text-align: left;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.is-mobile .sector-leader { font-size: 13.5px; text-align: right; }
.leader-label { margin-right: 4px; color: var(--color-text-tertiary); }
.sector-empty,
.sector-error {
  margin: 0;
  padding: var(--space-2) 0;
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.is-mobile .sector-empty,
.is-mobile .sector-error { font-size: 13.5px; }
.sector-error { color: var(--color-text-secondary); }
</style>
