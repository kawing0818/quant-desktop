// src/composables/useTickerOverview.ts — 行情条顶部市场概览条的数据拉取与同步
//
// 仅在 `enabled` 为真时运行：关掉开关不发请求、不挂定时器和事件监听。
// 同步两条路径：
// 1. 监听主窗口触发的 `market-summary-updated`，零额外请求即刻同步；
// 2. 按后端 `get_overview_interval` 与 `market-session-changed` 独立轮询
//    `get_market_summary`（跳过行业/概念榜单，且后端有 15s 缓存复用），
//    主界面关闭市场概览或停在设置页时行情条也能自己保持最新。
import { onUnmounted, ref, watch, type Ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { MarketSummary } from '@/types';

const DEFAULT_INTERVAL_MS = 60_000;

export function useTickerOverview(enabled: Ref<boolean>) {
  const summary = ref<MarketSummary | null>(null);

  let timer: ReturnType<typeof setTimeout> | null = null;
  let unlistenSummary: UnlistenFn | null = null;
  let unlistenSession: UnlistenFn | null = null;
  let intervalMs = DEFAULT_INTERVAL_MS;
  let running = false;
  let generation = 0;

  async function fetchSummary() {
    if (document.visibilityState !== 'visible') return;
    try {
      const data = await invoke<MarketSummary>('get_market_summary');
      if (running) summary.value = data;
    } catch (e) {
      console.error('[ticker-overview] get_market_summary failed:', e);
    }
  }

  async function tick() {
    const gen = ++generation;
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    await fetchSummary();
    if (!running || gen !== generation) return;
    timer = setTimeout(tick, intervalMs);
  }

  async function start() {
    if (running) return;
    running = true;

    try {
      intervalMs = (await invoke<number>('get_overview_interval')) * 1000;
    } catch (e) {
      console.error('[ticker-overview] get_overview_interval failed:', e);
    }

    try {
      unlistenSummary = await listen<MarketSummary>('market-summary-updated', (event) => {
        if (running) summary.value = event.payload;
      });
    } catch (e) {
      console.error('[ticker-overview] listen market-summary-updated failed:', e);
    }

    try {
      unlistenSession = await listen<{ overview_interval_secs?: number }>(
        'market-session-changed',
        (event) => {
          const secs = event.payload?.overview_interval_secs;
          if (typeof secs === 'number' && secs > 0) intervalMs = secs * 1000;
          if (running) void tick();
        },
      );
    } catch (e) {
      console.error('[ticker-overview] listen market-session-changed failed:', e);
    }

    if (running) await tick();
  }

  function stop() {
    running = false;
    generation++;
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    unlistenSummary?.();
    unlistenSummary = null;
    unlistenSession?.();
    unlistenSession = null;
  }

  const onVisibilityChange = () => {
    if (running && document.visibilityState === 'visible') {
      void tick();
    }
  };
  document.addEventListener('visibilitychange', onVisibilityChange);

  watch(
    enabled,
    (v) => {
      if (v) void start();
      else stop();
    },
    { immediate: true },
  );

  onUnmounted(() => {
    document.removeEventListener('visibilitychange', onVisibilityChange);
    stop();
  });

  return { summary };
}
