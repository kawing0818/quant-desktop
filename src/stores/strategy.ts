// src/stores/strategy.ts — 自选 A 股 1 年策略回测画像、实时买卖信号与持仓成本 Store
//
// 主窗口、行情条与悬停详情浮窗共用：
// - 实时信号来自 Rust 侧 `StrategyEngine` 统一推送的 `signals-updated` 事件，三端完全同口径；
// - 持仓增删与手动重算通过 IPC 触发，后端落库并立刻广播最新快照。
import { defineStore } from 'pinia';
import { computed, ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  LiveSignal,
  MarketRegime,
  StockPosition,
  StockStrategyProfile,
  StrategyOverviewResponse,
  StrategyProgressEvent,
} from '@/types';
import { isActionableSignal } from '@/utils/strategyFormat';
import { useSyncStore } from './sync';

function symKey(market: string, code: string): string {
  return `${market}:${code}`;
}

export const useStrategyStore = defineStore('strategy', () => {
  const overview = ref<StrategyOverviewResponse | null>(null);
  const profiles = ref<Map<string, StockStrategyProfile>>(new Map());
  const liveSignals = ref<Map<string, LiveSignal>>(new Map());
  const positions = ref<Map<string, StockPosition>>(new Map());

  const analyzing = ref(false);
  const progressDone = ref(0);
  const progressTotal = ref(0);
  const loading = ref(false);
  const error = ref<string | null>(null);

  let unlistenSignals: UnlistenFn | null = null;
  let unlistenProfiles: UnlistenFn | null = null;
  let unlistenProgress: UnlistenFn | null = null;
  let unlistenPositions: UnlistenFn | null = null;
  let listening = false;

  const profileList = computed<StockStrategyProfile[]>(() => overview.value?.profiles ?? []);
  const benchmarkRegimes = computed<Record<string, MarketRegime>>(
    () => overview.value?.benchmark_regimes ?? {},
  );

  /** 当前活跃（买点/卖点/止损）的强信号数量，供顶栏角标提示。 */
  const strongSignalCount = computed(() => {
    let n = 0;
    for (const s of liveSignals.value.values()) {
      if (s.kind === 'buy' || s.kind === 'sell' || s.kind === 'stop_loss') n += 1;
    }
    return n;
  });

  const actionableSignalCount = computed(() => {
    let n = 0;
    for (const s of liveSignals.value.values()) {
      if (isActionableSignal(s.kind)) n += 1;
    }
    return n;
  });

  function getSignal(code: string, market = 'CN'): LiveSignal | undefined {
    return liveSignals.value.get(symKey(market, code));
  }

  function getProfile(code: string, market = 'CN'): StockStrategyProfile | undefined {
    return profiles.value.get(symKey(market, code));
  }

  function getPosition(code: string, market = 'CN'): StockPosition | undefined {
    return positions.value.get(symKey(market, code));
  }

  function applySignalList(list: LiveSignal[]) {
    const next = new Map<string, LiveSignal>();
    for (const s of list) {
      next.set(symKey(s.market, s.code), s);
    }
    liveSignals.value = next;
  }

  function applyOverview(res: StrategyOverviewResponse) {
    overview.value = res;
    analyzing.value = res.analyzing;
    progressDone.value = res.progress_done;
    progressTotal.value = res.progress_total;
    const next = new Map<string, StockStrategyProfile>();
    for (const p of res.profiles) {
      next.set(symKey(p.market, p.code), p);
    }
    profiles.value = next;
  }

  function applyPositionList(list: StockPosition[]) {
    const next = new Map<string, StockPosition>();
    for (const p of list) {
      next.set(symKey(p.market, p.code), p);
    }
    positions.value = next;
  }

  async function fetchSignals() {
    try {
      const list = await invoke<LiveSignal[]>('get_live_signals');
      applySignalList(Array.isArray(list) ? list : []);
    } catch (e) {
      console.warn('[strategy] fetchSignals failed:', e);
    }
  }

  async function fetchOverview() {
    loading.value = true;
    error.value = null;
    try {
      const res = await invoke<StrategyOverviewResponse>('get_strategy_profiles');
      applyOverview(res);
    } catch (e) {
      error.value = `加载策略分析失败: ${e}`;
      console.warn('[strategy] fetchOverview failed:', e);
    } finally {
      loading.value = false;
    }
  }

  async function fetchPositions() {
    try {
      const list = await invoke<StockPosition[]>('get_positions');
      applyPositionList(Array.isArray(list) ? list : []);
    } catch (e) {
      console.warn('[strategy] fetchPositions failed:', e);
    }
  }

  async function fetchStockDetail(
    code: string,
    market = 'CN',
  ): Promise<StockStrategyProfile | null> {
    try {
      const res = await invoke<StockStrategyProfile | null>('get_stock_strategy_detail', {
        code,
        market,
      });
      if (res) {
        const next = new Map(profiles.value);
        next.set(symKey(res.market, res.code), res);
        profiles.value = next;
      }
      return res;
    } catch (e) {
      console.warn('[strategy] fetchStockDetail failed:', code, e);
      return null;
    }
  }

  async function refreshAnalysis(code?: string, market?: string) {
    analyzing.value = true;
    error.value = null;
    try {
      const res = await invoke<StrategyOverviewResponse>('refresh_strategy_analysis', {
        code: code ?? null,
        market: market ?? null,
      });
      applyOverview(res);
      await fetchSignals();
    } catch (e) {
      error.value = `重新分析失败: ${e}`;
      console.warn('[strategy] refreshAnalysis failed:', e);
      analyzing.value = false;
    }
  }

  async function savePosition(payload: {
    code: string;
    market: string;
    costPrice: number;
    quantity?: number | null;
    stopLossPct?: number | null;
    takeProfitPct?: number | null;
  }): Promise<StockPosition> {
    const saved = await invoke<StockPosition>('upsert_position', {
      code: payload.code,
      market: payload.market,
      costPrice: payload.costPrice,
      quantity: payload.quantity ?? null,
      stopLossPct: payload.stopLossPct ?? null,
      takeProfitPct: payload.takeProfitPct ?? null,
    });
    const next = new Map(positions.value);
    next.set(symKey(saved.market, saved.code), saved);
    positions.value = next;
    useSyncStore().scheduleAutoPush();
    return saved;
  }

  async function removePosition(code: string, market = 'CN') {
    await invoke<void>('delete_position', { code, market });
    const next = new Map(positions.value);
    next.delete(symKey(market, code));
    positions.value = next;
    useSyncStore().scheduleAutoPush();
  }

  async function startListening(options?: { full?: boolean }) {
    const full = options?.full ?? true;
    if (listening) return;
    listening = true;

    const tasks: Promise<unknown>[] = [fetchSignals()];
    if (full) {
      tasks.push(fetchOverview(), fetchPositions());
    }
    await Promise.all(tasks);

    try {
      unlistenSignals = await listen<LiveSignal[]>('signals-updated', (ev) => {
        if (Array.isArray(ev.payload)) {
          applySignalList(ev.payload);
        }
      });
      if (full) {
        unlistenProfiles = await listen('strategy-profiles-updated', () => {
          void fetchOverview();
        });
        unlistenProgress = await listen<StrategyProgressEvent>(
          'strategy-analysis-progress',
          (ev) => {
            analyzing.value = ev.payload.analyzing;
            progressDone.value = ev.payload.done;
            progressTotal.value = ev.payload.total;
          },
        );
        unlistenPositions = await listen('positions-changed', () => {
          void fetchPositions();
        });
      }
    } catch (e) {
      console.warn('[strategy] startListening failed:', e);
    }
  }

  function stopListening() {
    listening = false;
    unlistenSignals?.();
    unlistenSignals = null;
    unlistenProfiles?.();
    unlistenProfiles = null;
    unlistenProgress?.();
    unlistenProgress = null;
    unlistenPositions?.();
    unlistenPositions = null;
  }

  return {
    overview,
    profiles,
    profileList,
    benchmarkRegimes,
    liveSignals,
    positions,
    analyzing,
    progressDone,
    progressTotal,
    loading,
    error,
    strongSignalCount,
    actionableSignalCount,
    getSignal,
    getProfile,
    getPosition,
    fetchSignals,
    fetchOverview,
    fetchPositions,
    fetchStockDetail,
    refreshAnalysis,
    savePosition,
    removePosition,
    startListening,
    stopListening,
  };
});
