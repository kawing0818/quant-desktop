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
import { useSessionPoller } from './useSessionPoller';

export function useTickerOverview(enabled: Ref<boolean>) {
  const summary = ref<MarketSummary | null>(null);
  let unlistenSummary: UnlistenFn | null = null;

  async function fetchSummary() {
    if (document.visibilityState !== 'visible') return;
    try {
      const data = await invoke<MarketSummary>('get_market_summary');
      if (poller.isRunning()) summary.value = data;
    } catch (e) {
      console.error('[ticker-overview] get_market_summary failed:', e);
    }
  }

  const poller = useSessionPoller({
    onTick: fetchSummary,
    logPrefix: '[ticker-overview]',
    ignoreIfRunning: true,
    onStart: async () => {
      try {
        const unlisten = await listen<MarketSummary>('market-summary-updated', (event) => {
          if (poller.isRunning()) summary.value = event.payload;
        });
        if (!poller.isRunning()) {
          unlisten();
          return;
        }
        unlistenSummary = unlisten;
      } catch (e) {
        console.error('[ticker-overview] listen market-summary-updated failed:', e);
      }
    },
    onStop: () => {
      unlistenSummary?.();
      unlistenSummary = null;
    },
  });

  const onVisibilityChange = () => {
    if (poller.isRunning() && document.visibilityState === 'visible') {
      void poller.tick();
    }
  };
  document.addEventListener('visibilitychange', onVisibilityChange);

  watch(
    enabled,
    (v) => {
      if (v) void poller.start();
      else poller.stop();
    },
    { immediate: true },
  );

  onUnmounted(() => {
    document.removeEventListener('visibilitychange', onVisibilityChange);
    poller.stop();
  });

  return { summary };
}
