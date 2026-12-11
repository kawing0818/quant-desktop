// src/composables/useVolumeCompare.ts
import { ref, watch, onUnmounted, unref, type MaybeRef } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import type { VolumeCompareData } from '@/types';

/**
 * 单只股票/指数的「今昨成交比」数据拉取与轮询。
 *
 * 由详情页（StockDetail / IndexDetail / TickerDetailApp）统一持有，一份数据同时喂给
 * 摘要卡片（较昨同期资金 & 量比）与 MinuteChart（成交量 + 今昨成交比双副图）。
 * 切换到日 K 时摘要仍保持可见与刷新，不会因分时图卸载而丢失较昨同期指标。
 */
export function useVolumeCompare(options: {
  code: MaybeRef<string>;
  market: MaybeRef<string>;
  /** 轮询间隔（毫秒），默认 15s；设为 0 则不自动轮询 */
  pollMs?: number;
}) {
  const data = ref<VolumeCompareData | null>(null);
  const loading = ref(false);
  const pollMs = options.pollMs ?? 15_000;

  let epoch = 0;
  let timer: ReturnType<typeof setInterval> | null = null;

  async function fetchOnce(resetBeforeFetch: boolean) {
    const code = unref(options.code);
    const market = unref(options.market);
    if (!code || !market) {
      data.value = null;
      return;
    }

    const reqEpoch = resetBeforeFetch ? ++epoch : epoch;
    if (resetBeforeFetch) {
      data.value = null;
      loading.value = true;
    }

    try {
      const res = await invoke<VolumeCompareData | null>('get_volume_compare', { code, market });
      if (reqEpoch !== epoch) return;
      data.value = res ?? null;
    } catch (e) {
      if (reqEpoch !== epoch) return;
      console.warn('[useVolumeCompare] fetch failed:', e);
    } finally {
      if (reqEpoch === epoch && resetBeforeFetch) {
        loading.value = false;
      }
    }
  }

  function stopPolling() {
    if (timer !== null) {
      clearInterval(timer);
      timer = null;
    }
  }

  function startPolling() {
    stopPolling();
    if (pollMs > 0) {
      timer = setInterval(() => {
        fetchOnce(false);
      }, pollMs);
    }
  }

  watch(
    () => [unref(options.code), unref(options.market)],
    () => {
      stopPolling();
      fetchOnce(true);
      startPolling();
    },
    { immediate: true },
  );

  onUnmounted(() => {
    epoch += 1;
    stopPolling();
  });

  return {
    data,
    loading,
    refresh: () => fetchOnce(false),
  };
}
