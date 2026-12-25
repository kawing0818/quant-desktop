<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue';
import { NModal, useMessage } from 'naive-ui';
import { invoke } from '@tauri-apps/api/core';
import type { StockBrief, WatchGroup } from '@/types';
import { useWatchlistStore } from '@/stores/watchlist';
import { cnCategory, formatCode } from '@/utils/format';
import { Check, CircleAlert, LoaderCircle, Plus, Search, X } from '@lucide/vue';
import MarketTag from './MarketTag.vue';

const props = defineProps<{ show: boolean }>();
const emit = defineEmits<{ (e: 'update:show', val: boolean): void }>();
const message = useMessage();
const watchlist = useWatchlistStore();

const POPULAR_STOCKS: readonly StockBrief[] = [
  { code: 'sh688256', name: '寒武纪-U', market: 'CN', category: 'GP-A' },
  { code: 'sz300308', name: '中际旭创', market: 'CN', category: 'GP-A' },
  { code: 'sh600519', name: '贵州茅台', market: 'CN', category: 'GP-A' },
  { code: 'sz300750', name: '宁德时代', market: 'CN', category: 'GP-A' },
  { code: 'sh688981', name: '中芯国际', market: 'CN', category: 'GP-A' },
  { code: 'sz002594', name: '比亚迪', market: 'CN', category: 'GP-A' },
  { code: 'sh600036', name: '招商银行', market: 'CN', category: 'GP-A' },
  { code: 'sh510300', name: '沪深300ETF', market: 'CN', category: 'ETF' },
];

const keyword = ref('');
const results = ref<StockBrief[]>([]);
const searching = ref(false);
const searchError = ref('');
const activeIdx = ref(0);
const searchInputRef = ref<HTMLInputElement | null>(null);
let debounceTimer: ReturnType<typeof setTimeout> | null = null;

/** 这次添加落到哪些分组。默认是打开对话框时所在的分组，用户可勾选多个。 */
const targetGroupIds = ref<number[]>([watchlist.activeGroupId]);

const selectedGroups = computed<WatchGroup[]>(() =>
  watchlist.groups.filter((g) => targetGroupIds.value.includes(g.id)),
);

const isQueryMode = computed(() => keyword.value.trim().length > 0);
const displayedList = computed<readonly StockBrief[]>(() =>
  isQueryMode.value ? results.value : POPULAR_STOCKS,
);

watch(() => props.show, async (visible) => {
  if (!visible) return;
  if (debounceTimer) {
    clearTimeout(debounceTimer);
    debounceTimer = null;
  }
  keyword.value = '';
  results.value = [];
  searchError.value = '';
  searching.value = false;
  activeIdx.value = 0;
  targetGroupIds.value = [
    watchlist.groups.some((g) => g.id === watchlist.activeGroupId)
      ? watchlist.activeGroupId
      : watchlist.defaultGroupId,
  ];
  await nextTick();
  searchInputRef.value?.focus();
});

onUnmounted(() => {
  if (debounceTimer) {
    clearTimeout(debounceTimer);
    debounceTimer = null;
  }
});

watch(() => keyword.value, (val) => {
  activeIdx.value = 0;
  if (debounceTimer) clearTimeout(debounceTimer);
  const trimmed = val.trim();
  if (!trimmed) {
    results.value = [];
    searchError.value = '';
    searching.value = false;
    return;
  }
  debounceTimer = setTimeout(async () => {
    searching.value = true;
    searchError.value = '';
    try {
      results.value = await invoke<StockBrief[]>('search_stocks', { keyword: trimmed });
      activeIdx.value = 0;
    } catch (e) {
      results.value = [];
      searchError.value = `搜索失败: ${String(e).slice(0, 60)}`;
    } finally {
      searching.value = false;
    }
  }, 240);
});

function toggleGroup(id: number) {
  if (targetGroupIds.value.includes(id)) {
    if (targetGroupIds.value.length <= 1) {
      message.warning('至少保留一个目标分组');
      return;
    }
    targetGroupIds.value = targetGroupIds.value.filter((x) => x !== id);
  } else {
    targetGroupIds.value = [...targetGroupIds.value, id];
  }
}

function missingGroupsFor(stock: StockBrief): WatchGroup[] {
  const existing = watchlist.items.find(
    (i) => i.code === stock.code && i.market === stock.market,
  );
  const memberOf = new Set(
    existing ? watchlist.groupsOf(existing.id).map((g) => g.id) : [],
  );
  return selectedGroups.value.filter((g) => !memberOf.has(g.id));
}

async function handleAdd(stock: StockBrief) {
  if (selectedGroups.value.length === 0) {
    message.warning('请先选择要加入的分组');
    return;
  }
  const missing = missingGroupsFor(stock);
  if (missing.length === 0) {
    message.info(`「${stock.name}」已在所选分组中`);
    return;
  }
  try {
    await watchlist.addStock(
      stock.code,
      stock.market,
      stock.name,
      missing.map((g) => g.id),
    );
    if (watchlist.error) {
      message.error(watchlist.error);
      return;
    }
    message.success(`已添加到${missing.map((g) => `「${g.name}」`).join('、')}`);
    if (isQueryMode.value) {
      keyword.value = '';
      results.value = [];
    }
    await nextTick();
    searchInputRef.value?.focus();
  } catch (e) {
    message.error(`添加失败: ${e}`);
  }
}

function onInputKeydown(e: KeyboardEvent) {
  const len = displayedList.value.length;
  if (e.key === 'ArrowDown' && len > 0) {
    e.preventDefault();
    activeIdx.value = (activeIdx.value + 1) % len;
  } else if (e.key === 'ArrowUp' && len > 0) {
    e.preventDefault();
    activeIdx.value = (activeIdx.value - 1 + len) % len;
  } else if (e.key === 'Enter' && len > 0) {
    e.preventDefault();
    const target = displayedList.value[activeIdx.value];
    if (target) void handleAdd(target);
  }
}
</script>

<template>
  <NModal :show="props.show" :auto-focus="false" @update:show="emit('update:show', $event)">
    <div class="add-modal" role="dialog" aria-modal="true" aria-label="快速搜索股票或添加自选">
      <div class="add-modal-head">
        <h3>快速搜索股票 / 添加自选</h3>
        <button type="button" class="esc-btn" @click="emit('update:show', false)">Esc</button>
      </div>

      <div class="add-search-wrap">
        <Search :size="15" class="search-ico" aria-hidden="true" />
        <input
          ref="searchInputRef"
          v-model="keyword"
          type="text"
          class="add-search-input"
          placeholder="输入 6 位代码或股票简称（如 寒武纪 / 688256 / 茅台）"
          autocomplete="off"
          spellcheck="false"
          @keydown="onInputKeydown"
        />
        <LoaderCircle v-if="searching" :size="14" class="spin-ico" aria-hidden="true" />
        <button
          v-else-if="keyword"
          type="button"
          class="clear-btn"
          aria-label="清空搜索"
          @click="keyword = ''; searchInputRef?.focus()"
        >
          <X :size="13" aria-hidden="true" />
        </button>
      </div>

      <div class="add-group-row">
        <span class="add-group-label">添加到分组：</span>
        <div class="add-group-pills" role="group" aria-label="目标分组">
          <button
            v-for="g in watchlist.groups"
            :key="g.id"
            type="button"
            class="g-pill"
            :class="{ active: targetGroupIds.includes(g.id) }"
            :aria-pressed="targetGroupIds.includes(g.id)"
            @click="toggleGroup(g.id)"
          >
            <Check v-if="targetGroupIds.includes(g.id) && watchlist.groups.length > 1" :size="11" aria-hidden="true" />
            <span>{{ g.name }}</span>
          </button>
        </div>
      </div>

      <div class="add-list-section">
        <div class="add-list-subhead">
          <span>{{ isQueryMode ? '搜索结果' : '热门关注 · 点击即加' }}</span>
          <span class="kbd-hint">↑↓ 选择 · Enter 加入</span>
        </div>

        <div v-if="searchError" class="search-error" role="alert">
          <CircleAlert :size="14" aria-hidden="true" />
          <span>{{ searchError }}</span>
        </div>

        <div v-else-if="isQueryMode && !searching && displayedList.length === 0" class="no-results">
          未找到与「{{ keyword.trim() }}」匹配的标的
        </div>

        <div v-else class="results-list">
          <div
            v-for="(s, idx) in displayedList"
            :key="`${s.market}:${s.code}`"
            class="result-row"
            :class="{ highlighted: idx === activeIdx }"
            @mouseenter="activeIdx = idx"
            @click="handleAdd(s)"
          >
            <div class="result-info">
              <MarketTag :code="s.code" :category="cnCategory(s.code)" />
              <span class="result-name">{{ s.name }}</span>
              <span class="result-code tabular-nums">{{ formatCode(s.code) }}</span>
            </div>

            <span v-if="selectedGroups.length > 0 && missingGroupsFor(s).length === 0" class="result-added">
              <Check :size="12" aria-hidden="true" />
              已在自选
            </span>
            <button v-else type="button" class="result-add-btn" @click.stop="handleAdd(s)">
              <Plus :size="12" aria-hidden="true" />
              加入
            </button>
          </div>
        </div>
      </div>
    </div>
  </NModal>
</template>

<style scoped>
.add-modal {
  width: 460px;
  max-width: calc(100vw - 32px);
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-1);
  border-radius: 12px;
  box-shadow: var(--shadow-lg, 0 18px 44px rgba(0, 0, 0, 0.28));
  padding: 16px 18px 14px;
  display: flex;
  flex-direction: column;
  gap: 12px;
  font-family: var(--font-sans);
}

.add-modal-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.add-modal-head h3 {
  margin: 0;
  font-size: 15px;
  font-weight: var(--font-weight-bold);
  color: var(--color-text-primary);
}

.esc-btn {
  height: 22px;
  padding: 0 7px;
  border-radius: 5px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
  font-size: 11px;
  cursor: pointer;
}

.esc-btn:hover {
  color: var(--color-text-primary);
  border-color: var(--color-border-1);
}

.add-search-wrap {
  display: flex;
  align-items: center;
  gap: 8px;
  height: 38px;
  padding: 0 11px;
  border-radius: 9px;
  border: 1.5px solid var(--color-accent);
  background: var(--color-surface-0);
  box-shadow: 0 0 0 3px var(--color-accent-dim);
}

.search-ico {
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}

.add-search-input {
  flex: 1;
  min-width: 0;
  border: none;
  outline: none;
  background: transparent;
  color: var(--color-text-primary);
  font-size: 13px;
  font-family: var(--font-sans);
}

.add-search-input::placeholder {
  color: var(--color-text-tertiary);
}

.spin-ico {
  color: var(--color-accent);
  flex-shrink: 0;
  animation: spin 0.9s linear infinite;
}

@keyframes spin {
  to { transform: rotate(360deg); }
}

.clear-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 20px;
  height: 20px;
  border: none;
  border-radius: 50%;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  cursor: pointer;
  flex-shrink: 0;
}

.clear-btn:hover {
  color: var(--color-text-primary);
}

.add-group-row {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.add-group-label {
  font-size: 11.5px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
}

.add-group-pills {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 5px;
  min-width: 0;
}

.g-pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 24px;
  padding: 0 9px;
  border-radius: 7px;
  border: 1px solid transparent;
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.g-pill:hover {
  color: var(--color-text-primary);
}

.g-pill.active {
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}

.add-list-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.add-list-subhead {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11px;
  color: var(--color-text-tertiary);
  padding: 0 2px;
}

.kbd-hint {
  font-family: var(--font-mono);
  font-size: 10.5px;
}

.results-list {
  max-height: 292px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 5px;
  padding-right: 2px;
}

.result-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 8px 10px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  cursor: pointer;
  transition: background var(--transition-fast), border-color var(--transition-fast);
}

.result-row:hover,
.result-row.highlighted {
  background: var(--color-bg-elevated);
  border-color: var(--color-border-1);
}

.result-info {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  overflow: hidden;
}

.result-name {
  font-size: 13px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.result-code {
  font-size: 11.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
}

.result-add-btn {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 24px;
  padding: 0 9px;
  border: none;
  border-radius: 6px;
  background: var(--color-accent);
  color: #ffffff;
  font-size: 11.5px;
  font-weight: 600;
  font-family: var(--font-sans);
  cursor: pointer;
  white-space: nowrap;
  flex-shrink: 0;
  transition: filter var(--transition-fast);
}

.result-add-btn:hover {
  filter: brightness(1.08);
}

.result-added {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  font-size: 11.5px;
  color: var(--color-text-tertiary);
  white-space: nowrap;
  flex-shrink: 0;
}

.no-results {
  text-align: center;
  padding: 28px 12px;
  color: var(--color-text-tertiary);
  font-size: 12.5px;
}

.search-error {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 20px 12px;
  color: var(--color-warning);
  font-size: 12px;
}
</style>
