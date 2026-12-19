// src/composables/useSessionPoller.ts — 桌面端交易时段自适应轮询器
//
// 封装 `get_overview_interval` 初始种子、`market-session-changed` 事件监听、
// `setTimeout` 递归排期与代次守卫，供市场概览 store 与行情条概览条共用。
// 仅限桌面 Tauri 环境（含 `@tauri-apps/api/event`），勿引入移动端 bundle。
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

const DEFAULT_INTERVAL_MS = 60_000;

export interface SessionPollerOptions {
  /** 单轮拉取回调，返回后按当前时段间隔排下一次 */
  onTick: () => Promise<void> | void;
  /** 日志前缀，用于区分调用方 */
  logPrefix: string;
  /** 启动时附带执行的异步钩子（如注册额外事件监听） */
  onStart?: () => Promise<void> | void;
  /** 停止时附带执行的清理钩子 */
  onStop?: () => void;
  /** 为真时若已在运行则忽略重复 start()；否则先 stop() 再重启 */
  ignoreIfRunning?: boolean;
}

export function useSessionPoller(options: SessionPollerOptions) {
  let timer: ReturnType<typeof setTimeout> | null = null;
  let unlistenSession: UnlistenFn | null = null;
  let intervalMs = DEFAULT_INTERVAL_MS;
  let running = false;
  /** 递增的轮次号：避免 async tick 或 start 在中断后残留旧定时器或监听 */
  let generation = 0;

  async function tick() {
    const gen = ++generation;
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    await options.onTick();
    if (!running || gen !== generation) return;
    timer = setTimeout(tick, intervalMs);
  }

  async function start() {
    if (options.ignoreIfRunning) {
      if (running) return;
    } else {
      stop();
    }
    running = true;
    const startGen = generation;

    // 初始节奏种子 —— market-session-changed 只在时段切换时推送，启动时不补发
    try {
      const secs = await invoke<number>('get_overview_interval');
      if (running && startGen === generation) intervalMs = secs * 1000;
    } catch (e) {
      console.error(`${options.logPrefix} get_overview_interval 失败,回退 60s:`, e);
    }

    if (!running || startGen !== generation) return;

    if (options.onStart) {
      await options.onStart();
      if (!running || startGen !== generation) return;
    }

    try {
      const unlisten = await listen<{ overview_interval_secs?: number }>(
        'market-session-changed',
        (event) => {
          const secs = event.payload?.overview_interval_secs;
          if (typeof secs === 'number' && secs > 0) intervalMs = secs * 1000;
          if (running) void tick();
        },
      );
      if (!running || startGen !== generation) {
        unlisten();
        return;
      }
      unlistenSession = unlisten;
    } catch (e) {
      console.error(`${options.logPrefix} 监听 market-session-changed 失败:`, e);
    }

    if (running && startGen === generation) await tick();
  }

  function stop() {
    running = false;
    generation++;
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    if (unlistenSession) {
      unlistenSession();
      unlistenSession = null;
    }
    options.onStop?.();
  }

  return {
    start,
    stop,
    tick,
    isRunning: () => running,
  };
}
