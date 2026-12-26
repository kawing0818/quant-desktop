<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { Check, Plus, RefreshCw, Search, Settings2, X } from '@lucide/vue';
import type { MarketOverview, MarketDirection } from '@/types';
import { useBoardPolling, type BoardSource } from '@/composables/useBoardPolling';
import { boardColor, rankedCurves, type Curve } from '@/utils/boardTrends';
import BoardTrendChart from './BoardTrendChart.vue';
import MarketOverviewSectors from './MarketOverviewSectors.vue';

const props = withDefaults(defineProps<{ stock?: string; expanded?: boolean; popover?: boolean; mobile?: boolean; dual?: boolean; trendOnly?: boolean; fullHeight?: boolean;
  activeTab?: 'trend' | MarketDirection; hideTabs?: boolean;
  source: BoardSource; overview?: MarketOverview | null; loading?: boolean; rankError?: string | null }>(), { expanded: true });
const emit = defineEmits<{ toggle: []; direction: [MarketDirection]; 'update:activeTab': ['trend' | MarketDirection] }>();

const tab = ref<'trend' | MarketDirection>(props.activeTab ?? 'trend');
watch(() => props.activeTab, (next) => {
  if (!next) return;
  tab.value = next;
  if (next !== 'trend') emit('direction', next);
}, { immediate: true });
const settingsOpen = ref(false);
const pinAnchorRef = ref<HTMLElement | null>(null);
const pinPopoverRef = ref<HTMLElement | null>(null);
const pinPopoverStyle = ref<Record<string, string>>({});
const query = ref('');
const pinFilter = ref<'all' | 'industry' | 'concept'>('all');
const only = ref(false);

function updatePinPopoverPos() {
  const rect = pinAnchorRef.value?.getBoundingClientRect();
  if (!rect) return;
  const width = Math.min(348, window.innerWidth - 32);
  const left = Math.max(16, Math.min(rect.right - width, window.innerWidth - width - 16));
  const openBelow = rect.top < 280;
  pinPopoverStyle.value = openBelow
    ? { left: `${left}px`, top: `${rect.bottom + 6}px` }
    : { left: `${left}px`, bottom: `${window.innerHeight - rect.top + 6}px` };
}

function onDocPointerDown(e: PointerEvent) {
  const t = e.target as Node | null;
  if (pinAnchorRef.value?.contains(t) || pinPopoverRef.value?.contains(t)) return;
  settingsOpen.value = false;
}

function onDocKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape') settingsOpen.value = false;
}

watch(settingsOpen, (open) => {
  if (open) {
    updatePinPopoverPos();
    document.addEventListener('pointerdown', onDocPointerDown, true);
    document.addEventListener('keydown', onDocKeydown, true);
    window.addEventListener('resize', updatePinPopoverPos);
  } else {
    document.removeEventListener('pointerdown', onDocPointerDown, true);
    document.removeEventListener('keydown', onDocKeydown, true);
    window.removeEventListener('resize', updatePinPopoverPos);
  }
});

onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onDocPointerDown, true);
  document.removeEventListener('keydown', onDocKeydown, true);
  window.removeEventListener('resize', updatePinPopoverPos);
});
const { data, busy, error, load, unsupported } = useBoardPolling(() =>
  tab.value === 'trend' && props.expanded ? props.stock ?? '' : undefined, props.source);
const curves = computed(() => rankedCurves(data.value?.curves ?? [], only.value));
const cachedCurves = ref<Curve[]>([]);
watch(() => props.stock, () => {
  cachedCurves.value = [];
});
watch(curves, (list) => {
  if (list.length) cachedCurves.value = list;
}, { immediate: true });
const summaryChips = computed(() => {
  if (!props.stock) return [];
  const src = curves.value.length ? curves.value : cachedCurves.value;
  if (!src.length) return [];
  const rel = src.filter(c => c.related);
  return (rel.length ? rel : src).slice(0, 3).map(c => {
    const pct = c.points.at(-1)?.[1];
    return {
      code: c.board.code,
      name: c.board.name,
      related: c.related,
      color: boardColor(c.board.code),
      pctText: pct === undefined ? '—' : `${pct >= 0 ? '+' : ''}${pct.toFixed(2)}%`,
    };
  });
});
const pinnedBoards = computed(() => data.value?.pins ?? []);
const pinned = computed(() => new Set(pinnedBoards.value.map(b => b.code)));
const choices = computed(() => {
  const q = query.value.trim().toLowerCase();
  const all = [...pinnedBoards.value, ...(data.value?.catalog ?? []).filter(b => !pinned.value.has(b.code))];
  return all.filter(b => {
    if (pinFilter.value === 'industry' && !b.industry) return false;
    if (pinFilter.value === 'concept' && b.industry) return false;
    if (!q) return true;
    return (b.name + b.code + (b.industry ? '行业' : '概念')).toLowerCase().includes(q);
  });
});
function showRank(direction: MarketDirection) {
  tab.value = direction;
  emit('direction', direction);
  emit('update:activeTab', direction);
}
watch(unsupported, value => { if (value && !props.stock && !props.trendOnly) showRank('up'); });
watch(() => [props.stock, props.expanded, tab.value], () => {
  settingsOpen.value = false;
  query.value = '';
  pinFilter.value = 'all';
  only.value = false;
});
defineExpose({ tab, showRank });
</script>

<template>
  <section
    v-if="!unsupported || !stock"
    class="boards"
    :class="{
      stock,
      expanded,
      popover,
      mobile,
      'full-height': fullHeight,
      'is-empty': tab === 'trend' && !curves.length,
    }"
  >
    <div v-if="!hideTabs" class="toolbar" :class="{ 'mobile-stock-head': mobile && stock && fullHeight, 'mobile-market-head': mobile && trendOnly && !stock }">
      <template v-if="mobile && stock && fullHeight">
        <div class="m-stock-board-top">
          <span class="m-stock-board-title">个股关联板块走势</span>
          <span class="m-stock-board-hint">点按/滑动看分时对比</span>
        </div>
        <div v-if="summaryChips.length" class="m-stock-board-chips tabular-nums">
          <span v-for="chip in summaryChips" :key="chip.code" class="summary-chip" :style="{ color: chip.color }">
            <span v-if="chip.related" class="chip-diamond" aria-hidden="true">◆</span>{{ chip.name }} {{ chip.pctText }}
          </span>
        </div>
      </template>
      <template v-else-if="mobile && trendOnly && !stock">
        <span class="mobile-trend-title">板块当日分时轮动</span>
        <span class="spacer" />
        <span class="mobile-trend-hours tabular-nums">09:30 - 15:00</span>
      </template>
      <template v-else>
      <template v-if="stock">
        <button v-if="!unsupported" type="button" class="tab stock-head-btn" :class="{ selected: tab === 'trend' }"
          :aria-expanded="expanded" @click="emit('toggle')">
          <span class="head-star" aria-hidden="true">✦</span>
          <span class="head-title">关联板块走势</span>
        </button>
        <span v-if="!mobile" class="link-hint">与分时图光标联动</span>
        <span v-if="summaryChips.length" class="summary-chips tabular-nums">
          <template v-for="(chip, idx) in summaryChips" :key="chip.code">
            <span v-if="idx > 0" class="chip-dot" aria-hidden="true">·</span>
            <span class="summary-chip" :style="{ color: chip.color }">
              <span v-if="chip.related" class="chip-diamond" aria-hidden="true">◆</span>{{ chip.name }} {{ chip.pctText }}
            </span>
          </template>
        </span>
      </template>
      <template v-else>
        <button v-if="!unsupported" type="button" class="tab" :class="{ selected: tab === 'trend' }"
          @click="tab = 'trend'">
          板块走势
        </button>
        <template v-if="!trendOnly">
          <button type="button" class="tab" :class="{ selected: tab === 'up' }" @click="showRank('up')">涨幅榜</button>
          <button type="button" class="tab" :class="{ selected: tab === 'down' }" @click="showRank('down')">跌幅榜</button>
        </template>
      </template>
      <span class="spacer" />
      <template v-if="expanded && tab === 'trend'">
        <label v-if="stock" class="only-toggle"><input v-model="only" type="checkbox" />仅看相关</label>
        <button type="button" class="ctrl-btn" title="按当前排名重选，保留固定关注" :disabled="busy" @click="load(true)">
          <RefreshCw :size="12" :class="{ spinning: busy }" />刷新板块
        </button>
        <span ref="pinAnchorRef" class="pin-anchor">
          <button
            type="button"
            class="ctrl-btn pin-trigger-btn"
            :class="{ selected: settingsOpen || pinned.size > 0 }"
            title="管理固定关注板块"
            aria-label="设置固定关注"
            :aria-expanded="settingsOpen"
            @click="settingsOpen = !settingsOpen"
          >
            <Settings2 :size="13" aria-hidden="true" />
            <span v-if="pinned.size > 0" class="pin-badge tabular-nums">{{ pinned.size }}</span>
          </button>
          <Teleport to="body">
            <div v-if="settingsOpen" ref="pinPopoverRef" class="pin-popover pin-popover-float" :style="pinPopoverStyle">
              <div class="pin-pop-head">
                <div class="pin-pop-title">
                  <strong>固定关注板块</strong>
                  <span class="pin-pop-cnt tabular-nums">已选 {{ pinned.size }}</span>
                </div>
                <button type="button" class="pin-done-btn" @click="settingsOpen = false">完成</button>
              </div>

              <div v-if="pinnedBoards.length > 0" class="pin-selected-chips">
                <button
                  v-for="pb in pinnedBoards"
                  :key="pb.code"
                  type="button"
                  class="pinned-chip"
                  :disabled="busy"
                  :title="`点击取消固定「${pb.name}」`"
                  @click="load(false, [pb.code, false])"
                >
                  <span class="pin-dot" :style="{ background: boardColor(pb.code) }" />
                  <span>{{ pb.name }}</span>
                  <X :size="11" aria-hidden="true" />
                </button>
              </div>

              <div class="pin-search-row">
                <div class="pin-search-box">
                  <Search :size="13" class="pin-search-ico" aria-hidden="true" />
                  <input
                    v-model="query"
                    type="search"
                    class="pin-search-input"
                    placeholder="搜索行业或概念..."
                    aria-label="搜索板块"
                  />
                </div>
                <div class="pin-filter-seg qd-seg" role="tablist" aria-label="板块类型筛选">
                  <button type="button" class="pin-seg-btn qd-seg-btn" :class="{ active: pinFilter === 'all' }" @click="pinFilter = 'all'">全部</button>
                  <button type="button" class="pin-seg-btn qd-seg-btn" :class="{ active: pinFilter === 'industry' }" @click="pinFilter = 'industry'">行业</button>
                  <button type="button" class="pin-seg-btn qd-seg-btn" :class="{ active: pinFilter === 'concept' }" @click="pinFilter = 'concept'">概念</button>
                </div>
              </div>

              <div class="pin-grid-wrap">
                <p v-if="error || !choices.length" class="pin-empty">
                  {{ error || (busy ? '正在加载板块…' : '暂无匹配板块') }}
                </p>
                <div v-else class="pin-grid">
                  <button
                    v-for="b in choices"
                    :key="b.code"
                    type="button"
                    class="pin-option"
                    :class="{ active: pinned.has(b.code) }"
                    :disabled="busy"
                    :aria-pressed="pinned.has(b.code)"
                    :title="`${b.industry ? '行业' : '概念'} · ${b.name} (${b.code})`"
                    @click="load(false, [b.code, !pinned.has(b.code)])"
                  >
                    <span class="pin-opt-left">
                      <span class="pin-type-tag" :class="b.industry ? 'ind' : 'con'">{{ b.industry ? '行' : '概' }}</span>
                      <span class="pin-opt-name">{{ b.name }}</span>
                    </span>
                    <Check v-if="pinned.has(b.code)" :size="12" class="pin-opt-ico active" aria-hidden="true" />
                    <Plus v-else :size="12" class="pin-opt-ico" aria-hidden="true" />
                  </button>
                </div>
              </div>
            </div>
          </Teleport>
        </span>
      </template>
      <button v-if="stock && !unsupported && !fullHeight" type="button" class="toggle-btn" :aria-expanded="expanded" @click="emit('toggle')">
        {{ expanded ? '收起 ▴' : '展开 ▾' }}
      </button>
      </template>
    </div>
    <div v-if="expanded" class="content">
      <MarketOverviewSectors v-if="tab !== 'trend'" :variant="mobile ? 'mobile' : popover ? 'popover' : 'desktop'"
        :industry="overview?.industry ?? []" :concept="overview?.concept ?? []"
        :direction="tab" :loading="loading" :error="rankError" />
      <template v-else>
        <p v-if="error">{{ error }}</p>
        <p v-else-if="!curves.length">{{ busy || !data ? '正在加载板块走势…' : data.partial ? '板块数据暂不可用，请稍后刷新' : only ? '暂无可用关联板块' : '暂无当日板块分时，请在交易日开盘后重试' }}</p>
        <p v-else-if="data?.partial || data?.missing || curves.some(c => c.stale)">部分行情缺失或延迟，已保留可用曲线</p>
        <p v-else-if="stock && !curves.some(c => c.related)">暂无关联板块，显示市场走势</p>
        <BoardTrendChart v-if="curves.length" :curves="curves" :stock="!!stock" :dual="dual" :mobile="mobile" />
      </template>
    </div>
  </section>
</template>

<style scoped>
.boards { display: flex; flex-direction: column; max-height: 39vh; color: var(--color-text-secondary); font-size: 12px; --line-light: 65%; }
:global([data-theme="light"]) .boards { --line-light: 41%; }
.boards.full-height { flex: 1; min-height: 0; max-height: none; height: 100%; }
.boards.full-height .content { flex: 1; min-height: 0; display: flex; flex-direction: column; }
.boards.full-height .content > :deep(.board-plot) { flex: 1; min-height: 0; height: 100%; }
.popover { max-height: 100%; }
.boards.stock {
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 10px;
  padding: 6px 10px;
  box-shadow: var(--shadow-sm);
  flex: none;
  gap: 6px;
}
.boards.stock.expanded:not(.full-height):not(.is-empty) { height: auto; min-height: 200px; max-height: 252px; }
.boards.stock.expanded.is-empty:not(.full-height):not(.mobile) { height: auto; min-height: 0; }
.boards.stock.expanded.is-empty:not(.full-height):not(.mobile) .content p {
  margin: 2px 0 4px;
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}
.mobile { max-height: none; }
.boards.mobile.stock.expanded:not(.full-height) { height: 220px; min-height: 0; max-height: none; }
.boards.stock.full-height,
.boards.mobile.stock.full-height { flex: 1; min-height: 0; height: 100%; max-height: none; }
.boards.mobile.stock.full-height {
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
  border-radius: 10px;
  padding: 0;
  gap: 0;
  box-shadow: none;
  overflow: hidden;
}
.toolbar.mobile-stock-head {
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
  padding: 8px 10px;
  border-bottom: 1px solid var(--color-border-0);
  min-height: 0;
}
.m-stock-board-top {
  display: flex;
  align-items: baseline;
  gap: 8px;
}
.m-stock-board-title {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--color-text-secondary);
}
.m-stock-board-hint {
  font-size: 12px;
  color: var(--color-text-tertiary);
}
.m-stock-board-chips {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  font-family: var(--font-mono);
  font-size: 13px;
}
.toolbar.mobile-market-head {
  min-height: 26px;
  margin-bottom: 6px;
}
.mobile-trend-hours {
  font-size: 12.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
.boards.mobile:not(.stock) .content {
  border: 1px solid var(--color-border-0);
  border-radius: 10px;
  background: var(--color-surface-0);
  padding: 6px 4px;
}
.mobile .toolbar { min-height: 34px; }
.mobile button { min-height: 32px; padding-inline: 4px; }
.mobile label { min-height: 32px; gap: 2px; }
.stock .content { flex: 1; }
.stock .content:has(.board-plot) { display: flex; flex-direction: column; }
.stock .content > .board-plot:not(.stacked) { min-height: 168px; }
.stock .content > .board-plot { flex: 1; min-height: 0; }
.stock .content > p:has(+ .board-plot) { margin: 0 0 2px; font-size: 11px; }
.toolbar, button:not(.qd-seg-btn), label, .search { display: flex; align-items: center; gap: 5px; }
.toolbar { min-height: 26px; flex-wrap: nowrap; gap: 6px; min-width: 0; }
.spacer { flex: 1; min-width: 4px; }
button:not(.qd-seg-btn) { border: 0; border-radius: 5px; padding: 3px 6px; color: inherit; background: none; cursor: pointer; font: inherit; white-space: nowrap; }
button:not(.qd-seg-btn):hover, .selected, button:not(.qd-seg-btn)[aria-pressed="true"] { color: var(--color-accent); background: var(--color-surface-2); }
button:disabled { cursor: progress; }
.tab { font-weight: 600; }
.mobile-trend-title { color: var(--color-text-primary); font-size: 15.5px; font-weight: 700; white-space: nowrap; }
.stock-head-btn { padding: 2px 4px; color: var(--color-text-primary); }
.stock-head-btn.selected { background: transparent; color: var(--color-text-primary); }
.stock-head-btn:hover { color: var(--color-accent); background: var(--color-surface-2); }
.head-star { color: var(--color-accent); font-size: 11px; line-height: 1; }
.head-title { font-size: 12px; font-weight: 600; }
.link-hint { font-size: 11px; color: var(--color-text-tertiary); white-space: nowrap; flex-shrink: 0; }
.summary-chips {
  display: inline-flex; align-items: center; gap: 5px; min-width: 0;
  overflow: hidden; white-space: nowrap; text-overflow: ellipsis;
  font-family: var(--font-mono); font-size: 11.5px;
}
.summary-chip { font-weight: 600; white-space: nowrap; }
.chip-diamond { margin-right: 2px; font-size: 9px; }
.chip-dot { color: var(--color-text-tertiary); }
.only-toggle { font-size: 11.5px; white-space: nowrap; flex-shrink: 0; }
.ctrl-btn { font-size: 11.5px; padding: 2px 6px; }
.ctrl-btn.icon-only { padding: 3px; }
.toggle-btn { font-size: 11.5px; font-weight: 500; color: var(--color-text-secondary); padding: 2px 7px; border-radius: 5px; }
.toggle-btn:hover { background: var(--color-surface-2); color: var(--color-text-primary); }
label { cursor: pointer; margin-right: 2px; }
input { accent-color: var(--color-accent); }
.content { overflow: auto; min-height: 0; }
@media (max-width: 1120px) {
  .link-hint { display: none; }
}
.pin-trigger-btn {
  padding: 2px 5px;
  gap: 3px;
}
.pin-badge {
  font-family: var(--font-mono);
  font-size: 10px;
  font-weight: 600;
  line-height: 1;
}
.pin-anchor { display: inline-flex; }
.pin-popover {
  width: 348px;
  max-width: calc(100vw - 32px);
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px 12px;
  background: var(--color-surface-1);
  color: var(--color-text-primary);
  font-family: var(--font-sans);
}
.pin-popover-float {
  position: fixed;
  z-index: var(--z-modal, 400);
  border: 1px solid var(--color-border-1);
  border-radius: 10px;
  box-shadow: var(--shadow-md);
}
.pin-pop-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.pin-pop-title {
  display: flex;
  align-items: baseline;
  gap: 6px;
}
.pin-pop-title strong {
  font-size: 13px;
  font-weight: 600;
  color: var(--color-text-primary);
}
.pin-pop-cnt {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--color-text-tertiary);
}
.pin-done-btn {
  height: 22px;
  padding: 0 8px;
  border: none;
  border-radius: 5px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 11.5px;
  font-weight: 600;
  cursor: pointer;
}
.pin-done-btn:hover {
  background: color-mix(in srgb, var(--color-accent) 22%, transparent);
}
.pin-selected-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  padding-bottom: 4px;
  border-bottom: 1px solid var(--color-border-0);
}
.pinned-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 22px;
  padding: 0 7px;
  border-radius: 99px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-2);
  color: var(--color-text-primary);
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
}
.pinned-chip:hover {
  border-color: var(--color-accent);
  color: var(--color-accent);
}
.pin-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  flex-shrink: 0;
}
.pin-search-row {
  display: flex;
  align-items: center;
  gap: 6px;
}
.pin-search-box {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 8px;
  border-radius: 7px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
}
.pin-search-box:focus-within {
  border-color: var(--color-accent);
}
.pin-search-ico {
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}
.pin-search-input {
  flex: 1;
  min-width: 0;
  border: none;
  outline: none;
  background: transparent;
  color: var(--color-text-primary);
  font-size: 12px;
  font-family: var(--font-sans);
}
.pin-filter-seg {
  gap: 1px;
}
.pin-seg-btn {
  height: 22px;
  padding: 0 6px;
  font-size: 11px;
}
.pin-grid-wrap {
  max-height: 224px;
  overflow-y: auto;
  padding-right: 2px;
}
.pin-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 5px;
}
.pin-option {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 5px;
  height: 30px;
  padding: 0 8px;
  border-radius: 7px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-size: 11.5px;
  cursor: pointer;
  min-width: 0;
  transition: border-color var(--transition-fast), background var(--transition-fast);
}
.pin-option:hover {
  border-color: var(--color-border-1);
  background: var(--color-bg-elevated);
}
.pin-option.active {
  border-color: color-mix(in srgb, var(--color-accent) 45%, transparent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
}
.pin-opt-left {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
}
.pin-type-tag {
  flex-shrink: 0;
  padding: 0 3px;
  border-radius: 3px;
  font-size: 9.5px;
  line-height: 15px;
  font-weight: 600;
}
.pin-type-tag.ind {
  background: color-mix(in srgb, var(--color-accent) 12%, transparent);
  color: var(--color-accent);
}
.pin-type-tag.con {
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
}
.pin-opt-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-weight: 500;
}
.pin-opt-ico {
  flex-shrink: 0;
  color: var(--color-text-tertiary);
}
.pin-opt-ico.active {
  color: var(--color-accent);
}
.pin-empty {
  text-align: center;
  margin: 18px 0;
  font-size: 12px;
  color: var(--color-text-tertiary);
}
p { text-align: center; margin: 8px 0; }
.spinning { animation: spin 1.4s linear infinite; }
@keyframes spin { to { transform: rotate(360deg); } }
</style>
