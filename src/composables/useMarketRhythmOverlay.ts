// src/composables/useMarketRhythmOverlay.ts — 分时图「大盘线」独立比例节奏叠加曲线按需拉取
//
// 纯共享 composable，供桌面 StockDetail / TickerDetailApp 与移动端 MobileDetailDrawer 共用：
// 零 Pinia / naive-ui / @tauri-apps/api/event 依赖，仅读取 mobileSettingsStore 镜像的设置字段。
import { computed, onUnmounted, ref, unref, watch, type MaybeRef } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import type { BenchmarkIntradayCurve, BenchmarkIntradayOverlay } from '@/types';
import { useSettingsStore } from '@/stores/settings';
import { cnCategory } from '@/utils/format';

const POLL_INTERVAL_MS = 15_000;

export function useMarketRhythmOverlay(options: {
  code: MaybeRef<string>;
  market: MaybeRef<string>;
  enabled?: MaybeRef<boolean>;
  isMinute: MaybeRef<boolean>;
  /** 历史分时交易日 `YYYY-MM-DD`；缺省拉取当日实时大盘曲线 */
  date?: MaybeRef<string | undefined>;
}) {
  const settings = useSettingsStore();
  const curve = ref<BenchmarkIntradayCurve | null>(null);

  const canOverlayMarket = computed(() => {
    const enabled = options.enabled === undefined ? true : Boolean(unref(options.enabled));
    const code = unref(options.code)?.trim() ?? '';
    const market = unref(options.market)?.trim().toUpperCase() ?? '';
    return enabled && Boolean(code) && market === 'CN' && cnCategory(code) !== 'ZS';
  });

  const targetId = computed<'sh000001_leading' | 'sh000001_weighted'>(() =>
    settings.chartCompareMarketMode === 'weighted' ? 'sh000001_weighted' : 'sh000001_leading',
  );

  const shouldFetch = computed(
    () => canOverlayMarket.value && Boolean(unref(options.isMinute)) && settings.chartOverlayMarket,
  );

  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let epoch = 0;
  let lastTargetId: 'sh000001_leading' | 'sh000001_weighted' | null = null;

  function stopPolling() {
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
  }

  function overlayDate(): string | undefined {
    const date = unref(options.date)?.trim();
    return date || undefined;
  }

  function todayDash(): string {
    const now = new Date();
    const pad = (n: number) => String(n).padStart(2, '0');
    return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
  }

  async function fetchCurve(id: 'sh000001_leading' | 'sh000001_weighted', gen: number) {
    try {
      const date = overlayDate();
      const res = await invoke<BenchmarkIntradayCurve | null>(
        'get_benchmark_intraday',
        date ? { id, date } : { id },
      );
      if (gen !== epoch) return;
      curve.value = res ?? null;
    } catch (e) {
      if (gen !== epoch) return;
      console.warn('[useMarketRhythmOverlay] get_benchmark_intraday failed:', e);
    }
  }

  function syncPolling() {
    epoch += 1;
    stopPolling();
    if (!shouldFetch.value) {
      curve.value = null;
      return;
    }
    const id = targetId.value;
    const gen = epoch;
    if (lastTargetId !== null && lastTargetId !== id) {
      curve.value = null;
    }
    lastTargetId = id;
    void fetchCurve(id, gen);
    const date = overlayDate();
    if (!date || date === todayDash()) {
      pollTimer = setInterval(() => {
        void fetchCurve(id, gen);
      }, POLL_INTERVAL_MS);
    }
  }

  watch(
    [shouldFetch, targetId, () => overlayDate()],
    () => {
      syncPolling();
    },
    { immediate: true },
  );

  onUnmounted(() => {
    epoch += 1;
    stopPolling();
  });

  const intradayBenchmarks = computed<BenchmarkIntradayOverlay[]>(() => {
    if (!shouldFetch.value || !curve.value || curve.value.points.length === 0) return [];
    const label =
      curve.value.id === 'sh000852'
        ? '中证1000'
        : curve.value.id === 'sh000001_weighted'
          ? '上证加权'
          : curve.value.name || (targetId.value === 'sh000001_weighted' ? '上证加权' : '上证领先');
    return [
      {
        id: curve.value.id,
        label,
        kind: 'market',
        curve: curve.value,
      },
    ];
  });

  return {
    canOverlayMarket,
    intradayBenchmarks,
  };
}
