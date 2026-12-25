// src/composables/useTickerTurnoverDelta.ts — 行情条每行较昨同期放量/缩量资金
//
// 与 useTickerSparkline 保持一致：缓存、在途标记、节流时间戳均放在模块作用域，
// 避免 3s 翻页导致重复拉取；在开启增缩量设置或手动切换盯盘末列时发起批量 IPC。
import { onUnmounted, ref, watch, type Ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { SymbolTurnoverDelta } from '@/types';
import type { TickerEntry } from '@/utils/tickerItems';
import { formatCapitalDelta } from '@/utils/format';

const POLL_MS = 30_000;
const CACHE_TTL_MS = 30_000;
const REQUEST_MIN_INTERVAL_MS = 10_000;
const CACHE_MAX = 256;

interface CacheEntry {
  data: SymbolTurnoverDelta;
  fetchedAt: number;
}

const cache = ref<Map<string, CacheEntry>>(new Map());
const lastAttempt = new Map<string, number>();
const inFlight = new Set<string>();

export interface FormattedTickerDelta {
  text: string;
  tone: 'up' | 'down' | '';
  turnoverDelta?: number | null;
}

function symbolKey(code: string, market: string): string {
  return `${market}:${code}`;
}

export function useTickerTurnoverDelta(
  enabled: Ref<boolean>,
  visibleItems: Ref<TickerEntry[]>,
) {
  let pollTimer: ReturnType<typeof setInterval> | null = null;

  async function fetchVisible(forceCheckWindow = false) {
    if (!enabled.value) return;
    if (forceCheckWindow) {
      try {
        const visible = await getCurrentWindow().isVisible();
        if (!visible) return;
      } catch {
        // 测试或窗口句柄不可用时继续
      }
    }

    const now = Date.now();
    const toFetch: Array<{ code: string; market: string; key: string }> = [];
    const seen = new Set<string>();

    for (const item of visibleItems.value) {
      const key = symbolKey(item.code, item.market);
      if (seen.has(key) || inFlight.has(key)) continue;
      seen.add(key);

      const cached = cache.value.get(key);
      if (cached && now - cached.fetchedAt < CACHE_TTL_MS) continue;

      const prevAttempt = lastAttempt.get(key) ?? 0;
      if (now - prevAttempt < REQUEST_MIN_INTERVAL_MS) continue;

      toFetch.push({ code: item.code, market: item.market, key });
    }

    if (toFetch.length === 0) return;

    for (const req of toFetch) {
      lastAttempt.set(req.key, now);
      inFlight.add(req.key);
    }

    try {
      const result = await invoke<Record<string, SymbolTurnoverDelta>>(
        'get_ticker_turnover_deltas',
        {
          symbols: toFetch.map(({ code, market }) => ({ code, market })),
        },
      );
      const next = new Map(cache.value);
      const fetchedAt = Date.now();
      for (const [k, v] of Object.entries(result)) {
        next.set(k, { data: v, fetchedAt });
      }
      // 简单容量淘汰
      if (next.size > CACHE_MAX) {
        const overflow = next.size - CACHE_MAX;
        let removed = 0;
        for (const k of next.keys()) {
          next.delete(k);
          removed += 1;
          if (removed >= overflow) break;
        }
      }
      cache.value = next;
    } catch (e) {
      console.warn('[useTickerTurnoverDelta] batch fetch failed:', e);
    } finally {
      for (const req of toFetch) {
        inFlight.delete(req.key);
      }
    }
  }

  function stopPolling() {
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
  }

  function startPolling() {
    stopPolling();
    if (!enabled.value) return;
    pollTimer = setInterval(() => {
      void fetchVisible(true);
    }, POLL_MS);
  }

  // 键按代码排序：涨跌幅实时重排只改顺序、不改集合，不能据此重启 30s 轮询。
  watch(
    [enabled, () => visibleItems.value.map((i) => `${i.market}:${i.code}`).sort().join(',')],
    ([isEnabled]) => {
      if (isEnabled) {
        void fetchVisible(false);
        startPolling();
      } else {
        stopPolling();
      }
    },
    { immediate: true },
  );

  onUnmounted(() => {
    stopPolling();
  });

  function getDelta(item: TickerEntry): FormattedTickerDelta | null {
    if (!enabled.value) return null;
    const entry = cache.value.get(symbolKey(item.code, item.market));
    if (!entry) return null;
    const { turnover_delta, volume_ratio, has_turnover } = entry.data;
    if (has_turnover && turnover_delta != null) {
      const text = formatCapitalDelta(turnover_delta, { compact: true });
      if (!text) return null;
      const tone = turnover_delta > 0 ? 'up' : turnover_delta < 0 ? 'down' : '';
      return { text, tone, turnoverDelta: turnover_delta };
    }
    if (volume_ratio != null && Number.isFinite(volume_ratio)) {
      const tone = volume_ratio > 1 ? 'up' : volume_ratio < 1 ? 'down' : '';
      return { text: `${volume_ratio.toFixed(2)}x`, tone };
    }
    return null;
  }

  function getVolumeRatio(item: TickerEntry): number | null {
    if (!enabled.value) return null;
    const entry = cache.value.get(symbolKey(item.code, item.market));
    if (!entry) return null;
    const ratio = entry.data.volume_ratio;
    return ratio != null && Number.isFinite(ratio) ? ratio : null;
  }

  return {
    getDelta,
    getVolumeRatio,
  };
}
