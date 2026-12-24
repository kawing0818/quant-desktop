<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { ChevronDown, RefreshCw, Settings2 } from '@lucide/vue';
import type { MarketOverview, MarketDirection } from '@/types';
import { useBoardPolling, type BoardSource } from '@/composables/useBoardPolling';
import { rankedCurves } from '@/utils/boardTrends';
import BoardTrendChart from './BoardTrendChart.vue';
import MarketOverviewSectors from './MarketOverviewSectors.vue';

const props = withDefaults(defineProps<{ stock?: string; expanded?: boolean; popover?: boolean; mobile?: boolean; dual?: boolean;
  source: BoardSource; overview?: MarketOverview | null; loading?: boolean; rankError?: string | null }>(), { expanded: true });
const emit = defineEmits<{ toggle: []; direction: [MarketDirection] }>();

const tab = ref<'trend' | MarketDirection>('trend');
const settingsOpen = ref(false);
const query = ref('');
const only = ref(false);
const { data, busy, error, load, unsupported } = useBoardPolling(() =>
  tab.value === 'trend' && props.expanded ? props.stock ?? '' : undefined, props.source);
const curves = computed(() => rankedCurves(data.value?.curves ?? [], only.value));
const pinned = computed(() => new Set(data.value?.pins.map(b => b.code)));
const choices = computed(() => {
  const q = query.value.trim().toLowerCase();
  const all = [...(data.value?.pins ?? []), ...(data.value?.catalog ?? []).filter(b => !pinned.value.has(b.code))];
  return all.filter(b => (b.name + b.code + (b.industry ? '行业' : '概念')).toLowerCase().includes(q));
});
function showRank(direction: MarketDirection) {
  tab.value = direction;
  emit('direction', direction);
}
watch(unsupported, value => { if (value && !props.stock) showRank('up'); });
watch(() => [props.stock, props.expanded, tab.value], () => {
  settingsOpen.value = false;
  query.value = '';
  only.value = false;
});
</script>

<template>
  <section v-if="!unsupported || !stock" class="boards" :class="{ stock, expanded, popover, mobile }">
    <div class="toolbar">
      <button v-if="!unsupported" type="button" class="tab" :class="{ selected: tab === 'trend' }"
        :aria-expanded="stock ? expanded : undefined" @click="stock ? emit('toggle') : tab = 'trend'">
        <ChevronDown v-if="stock" :size="13" :style="{ transform: expanded ? '' : 'rotate(-90deg)' }" />
        板块走势
      </button>
      <template v-if="!stock">
        <button type="button" class="tab" :class="{ selected: tab === 'up' }" @click="showRank('up')">涨幅榜</button>
        <button type="button" class="tab" :class="{ selected: tab === 'down' }" @click="showRank('down')">跌幅榜</button>
      </template>
      <template v-if="expanded && tab === 'trend'">
        <span class="spacer" />
        <label v-if="stock"><input v-model="only" type="checkbox" />仅看相关</label>
        <button type="button" title="按当前排名重选，保留固定关注" :disabled="busy" @click="load(true)">
          <RefreshCw :size="12" :class="{ spinning: busy }" />刷新板块
        </button>
        <button type="button" :class="{ selected: settingsOpen }" title="设置固定关注" aria-label="设置固定关注"
          :aria-expanded="settingsOpen" @click="settingsOpen = !settingsOpen"><Settings2 :size="15" /></button>
      </template>
    </div>
    <div v-if="expanded" class="content">
      <MarketOverviewSectors v-if="tab !== 'trend'" hide-direction :variant="mobile ? 'mobile' : popover ? 'popover' : 'desktop'"
        :industry="overview?.industry ?? []" :concept="overview?.concept ?? []"
        :direction="tab" :loading="loading" :error="rankError" />
      <div v-else-if="settingsOpen" class="settings">
        <div class="search">
          <strong>固定关注 · {{ pinned.size }}</strong>
          <input v-model="query" type="search" placeholder="搜索行业、概念或代码" aria-label="搜索板块" />
          <button type="button" @click="settingsOpen = false">完成</button>
        </div>
        <p v-if="error || !choices.length">{{ error || (busy ? '正在加载板块…' : '暂无匹配板块') }}</p>
        <button v-for="b in choices" :key="b.code" type="button" :disabled="busy" :aria-pressed="pinned.has(b.code)"
          @click="load(false, [b.code, !pinned.has(b.code)])">
          <small>{{ b.industry ? '行业' : '概念' }}</small>{{ b.name }}
          <small>{{ b.code }}</small><span class="spacer" />{{ pinned.has(b.code) ? '取消固定' : '＋ 固定' }}
        </button>
      </div>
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
.boards { display: flex; flex-direction: column; max-height: 39vh; color: var(--color-text-secondary); font-size: 12px; }
.popover { max-height: 100%; }
.stock { border-bottom: 1px solid var(--color-border-0); flex: none; }
.stock.expanded { height: min(38vh, 212px); max-height: none; }
.mobile { max-height: none; }
.mobile.stock.expanded { height: 212px; }
.mobile .toolbar { min-height: 34px; }
.mobile button { min-height: 32px; padding-inline: 4px; }
.mobile label { min-height: 32px; gap: 2px; }
.stock .content { flex: 1; }
.stock .content:has(.board-plot) { display: flex; flex-direction: column; }
.stock .content > .board-plot:not(.stacked) { min-height: 181px; }
.stock .content > .board-plot { flex: 1; min-height: 0; }
.stock .content > p:has(+ .board-plot) { margin: 0; font-size: 11px; }
.toolbar, button, label, .search { display: flex; align-items: center; gap: 5px; }
.toolbar { min-height: 28px; flex-wrap: wrap; gap: 2px; }
.spacer { flex: 1; }
button { border: 0; border-radius: 4px; padding: 4px 6px; color: inherit; background: none; cursor: pointer; font: inherit; }
button:hover, .selected, button[aria-pressed="true"] { color: var(--color-accent); background: var(--color-bg-elevated); }
button:disabled { cursor: progress; }
.tab { font-weight: 600; }
label { cursor: pointer; margin-right: 5px; }
input { accent-color: var(--color-accent); }
.content { overflow: auto; min-height: 0; }
.settings > button { min-height: 32px; width: 100%; padding: 7px; }
.search { position: sticky; top: 0; padding: 6px; background: var(--color-surface-1); }
.search input { flex: 1; min-width: 70px; border: 1px solid var(--color-border-0); border-radius: 4px; padding: 5px; background: var(--color-surface-0); color: var(--color-text-primary); }
p { text-align: center; margin: 8px 0; }
.spinning { animation: spin 1.4s linear infinite; }
@keyframes spin { to { transform: rotate(360deg); } }
</style>
