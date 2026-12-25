<script setup lang="ts">
import { ref, onMounted, onUnmounted, watch, computed } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import type { Depth, Level } from '@/types';
import { getPricePrecision, formatVolume } from '@/utils/format';

const props = defineProps<{
  code: string;
  market: string;
}>();

const depth = ref<Depth | null>(null);
const loading = ref(false);
const error = ref('');
let refreshTimer: ReturnType<typeof setInterval> | null = null;

async function fetchDepth(showLoading = false) {
  if (showLoading) loading.value = true;
  error.value = '';
  try {
    depth.value = await invoke<Depth>('get_depth', { code: props.code, market: props.market });
  } catch (e) {
    // 不在前端重复记日志：get_depth 失败在后端已按 5 分钟节流记过 warn，
    // 这里每 3s 轮询一次，跟着记只会把同一句话刷满日志文件。
    error.value = String(e);
  } finally {
    if (showLoading) loading.value = false;
  }
}

function startAutoRefresh() {
  stopAutoRefresh();
  refreshTimer = setInterval(() => fetchDepth(false), 3000);
}

function stopAutoRefresh() {
  if (refreshTimer !== null) {
    clearInterval(refreshTimer);
    refreshTimer = null;
  }
}

onMounted(() => {
  fetchDepth(true);
  startAutoRefresh();
});

onUnmounted(() => stopAutoRefresh());

watch(() => [props.code, props.market], () => {
  fetchDepth(true);
  startAutoRefresh();
});

const levels = computed(() => {
  const rawBids = depth.value ? [...depth.value.bids] : [];
  const rawAsks = depth.value ? [...depth.value.asks] : [];

  // Sort: bids high→low (买1..买5), asks low→high (卖1..卖5)
  rawBids.sort((a, b) => b.price - a.price);
  rawAsks.sort((a, b) => a.price - b.price);

  const bids = Array.from({ length: 5 }, (_, i) => ({
    label: `买${i + 1}`,
    level: rawBids[i] ?? null,
  }));
  // Reversed asks: 卖5 down to 卖1 so 卖1 sits closest to center spread
  const asks = Array.from({ length: 5 }, (_, i) => {
    const rank = 5 - i;
    return {
      label: `卖${rank}`,
      level: rawAsks[rank - 1] ?? null,
    };
  });

  const bidVols = bids.map((r) => r.level?.volume ?? 0);
  const askVols = asks.map((r) => r.level?.volume ?? 0);
  const totalBidVol = bidVols.reduce((sum, v) => sum + v, 0);
  const totalAskVol = askVols.reduce((sum, v) => sum + v, 0);
  const totalVol = totalBidVol + totalAskVol;
  const weibi = totalVol > 0 ? ((totalBidVol - totalAskVol) / totalVol) * 100 : null;

  const allVols = [...bids, ...asks]
    .map((r) => r.level)
    .filter((l): l is Level => l !== null)
    .map((l) => l.volume);
  const maxVol = Math.max(...allVols, 1);

  return { bids, asks, maxVol, weibi };
});

const weibiText = computed(() => {
  const w = levels.value.weibi;
  if (w == null || !Number.isFinite(w)) return '';
  return `委比 ${w >= 0 ? '+' : ''}${w.toFixed(1)}%`;
});

const weibiTone = computed(() => {
  const w = levels.value.weibi;
  if (w == null || Math.abs(w) < 0.05) return 'flat';
  return w > 0 ? 'up' : 'down';
});

function barWidth(vol: number, max: number): string {
  return `${Math.max((vol / max) * 100, 2)}%`;
}
</script>

<template>
  <div class="depth-panel">
    <div class="depth-head">
      <span class="depth-title">五档盘口</span>
      <span v-if="weibiText" class="depth-weibi tabular-nums" :class="weibiTone">
        {{ weibiText }}
      </span>
    </div>

    <div v-if="loading" class="depth-placeholder">加载中...</div>
    <div v-else-if="error" class="depth-placeholder error">{{ error }}</div>

    <div v-else class="depth-list tabular-nums">
      <!-- Top section: Asks 卖5 → 卖1 -->
      <div
        v-for="row in levels.asks"
        :key="row.label"
        class="depth-line"
      >
        <div
          class="bar ask-bar"
          :style="{ width: row.level ? barWidth(row.level.volume, levels.maxVol) : '0' }"
        />
        <span class="depth-rank">{{ row.label }}</span>
        <span class="depth-price ask-price">
          {{ row.level ? row.level.price.toFixed(getPricePrecision(row.level.price)) : '--' }}
        </span>
        <span class="depth-vol">{{ row.level ? formatVolume(row.level.volume) : '--' }}</span>
      </div>

      <div class="depth-sep" aria-hidden="true" />

      <!-- Bottom section: Bids 买1 → 买5 -->
      <div
        v-for="row in levels.bids"
        :key="row.label"
        class="depth-line"
      >
        <div
          class="bar bid-bar"
          :style="{ width: row.level ? barWidth(row.level.volume, levels.maxVol) : '0' }"
        />
        <span class="depth-rank">{{ row.label }}</span>
        <span class="depth-price bid-price">
          {{ row.level ? row.level.price.toFixed(getPricePrecision(row.level.price)) : '--' }}
        </span>
        <span class="depth-vol">{{ row.level ? formatVolume(row.level.volume) : '--' }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.depth-panel {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
  min-height: 230px;
  padding: 11px 12px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 10px;
  box-shadow: var(--shadow-sm);
}

.depth-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  flex-shrink: 0;
}

.depth-title {
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

.depth-weibi {
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: var(--font-weight-semibold);
  white-space: nowrap;
}

.depth-weibi.up { color: var(--color-up); }
.depth-weibi.down { color: var(--color-down); }
.depth-weibi.flat { color: var(--color-text-tertiary); }

.depth-placeholder {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.depth-placeholder.error { color: var(--color-error); }

.depth-list {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 3px;
  font-family: var(--font-mono);
}

.depth-line {
  position: relative;
  display: grid;
  grid-template-columns: 28px 1fr auto;
  align-items: center;
  height: 22px;
  padding: 0 5px;
  border-radius: 4px;
  font-size: 11.5px;
  overflow: hidden;
}

.depth-line .bar {
  position: absolute;
  right: 0;
  top: 2px;
  bottom: 2px;
  border-radius: 3px;
  opacity: 0.14;
  transition: width var(--transition-fast);
  z-index: 0;
}
.bid-bar { background: var(--color-up); }
.ask-bar { background: var(--color-down); }

.depth-rank,
.depth-price,
.depth-vol {
  position: relative;
  z-index: 1;
}

.depth-rank {
  font-family: var(--font-sans);
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.depth-price {
  font-weight: var(--font-weight-semibold);
}
.bid-price { color: var(--color-up); }
.ask-price { color: var(--color-down); }

.depth-vol {
  text-align: right;
  color: var(--color-text-secondary);
}

.depth-sep {
  height: 1px;
  background: var(--color-border-0);
  margin: 4px 0;
  flex-shrink: 0;
}

/* 矮视口（1080p @150% 全屏）压缩行高，让五档盘口与右侧图表同屏 */
@media (max-height: 820px) {
  .depth-panel {
    min-height: 204px;
    padding: 8px 10px;
    gap: 4px;
  }
  .depth-list {
    gap: 2px;
  }
  .depth-line {
    height: 19px;
    font-size: 11px;
  }
  .depth-sep {
    margin: 3px 0;
  }
}
</style>
