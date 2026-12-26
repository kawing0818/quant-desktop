// src/stores/strategy.ts — V14 全天候双核策略驾驶舱、历史回测与持仓成本 Store
import { defineStore } from 'pinia';
import { computed, ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  StockPosition,
  V14ActionPlan,
  V14Config,
  V14DashboardResponse,
  V14HistoryResponse,
  V14LedgerEntry,
  V14MarketSnapshot,
  V14SyncProgress,
  V14Tier,
} from '@/types';
import { useSyncStore } from './sync';

function symKey(market: string, code: string): string {
  return `${market}:${code}`;
}

export const useStrategyStore = defineStore('strategy', () => {
  const dashboard = ref<V14DashboardResponse | null>(null);
  const history = ref<V14HistoryResponse | null>(null);
  const positions = ref<Map<string, StockPosition>>(new Map());
  const syncProgress = ref<V14SyncProgress | null>(null);
  const actionReminder = ref<V14ActionPlan | null>(null);

  const syncing = ref(false);
  const loading = ref(false);
  const historyLoading = ref(false);
  const error = ref<string | null>(null);

  let unlistenUpdated: UnlistenFn | null = null;
  let unlistenProgress: UnlistenFn | null = null;
  let unlistenReminder: UnlistenFn | null = null;
  let unlistenPositions: UnlistenFn | null = null;
  let listening = false;

  const snapshot = computed<V14MarketSnapshot | null>(() => dashboard.value?.snapshot ?? null);
  const thermometer = computed(() => dashboard.value?.snapshot?.thermometer ?? null);
  const userState = computed(() => dashboard.value?.user_state ?? null);
  const actionPlan = computed<V14ActionPlan | null>(() => dashboard.value?.action_plan ?? null);

  const hasPendingAction = computed(() => {
    const p = actionPlan.value;
    if (!p) return false;
    return p.status !== 'rest' && (p.orders.length > 0 || p.risk_alerts.length > 0);
  });

  const v14TrancheByCode = computed<Map<string, string>>(() => {
    const m = new Map<string, string>();
    const st = userState.value;
    if (!st) return m;
    for (const tr of st.tranches) {
      for (const h of tr.holdings) {
        m.set(h.code, tr.id);
      }
    }
    for (const h of st.etf_holdings) {
      m.set(h.code, 'ETF');
    }
    for (const h of st.parking_holdings) {
      m.set(h.code, '国债');
    }
    return m;
  });

  function getV14Tranche(code: string, market = 'CN'): string | undefined {
    if (market !== 'CN') return undefined;
    return v14TrancheByCode.value.get(code);
  }

  function getV14Alerts(code: string, market = 'CN'): string[] {
    if (market !== 'CN') return [];
    return snapshot.value?.market_alerts?.[code] ?? [];
  }

  function getPosition(code: string, market = 'CN'): StockPosition | undefined {
    return positions.value.get(symKey(market, code));
  }

  function applyDashboard(res: V14DashboardResponse) {
    dashboard.value = res;
    syncing.value = res.syncing;
    if (res.progress) syncProgress.value = res.progress;
  }

  function applyPositionList(list: StockPosition[]) {
    const next = new Map<string, StockPosition>();
    for (const p of list) {
      next.set(symKey(p.market, p.code), p);
    }
    positions.value = next;
  }

  async function fetchDashboard() {
    loading.value = true;
    error.value = null;
    try {
      const res = await invoke<V14DashboardResponse>('v14_get_dashboard');
      applyDashboard(res);
    } catch (e) {
      error.value = `加载策略驾驶舱失败: ${e}`;
      console.warn('[strategy] fetchDashboard failed:', e);
    } finally {
      loading.value = false;
    }
  }

  async function syncMarket(forceLocal = false) {
    syncing.value = true;
    error.value = null;
    try {
      await invoke<V14MarketSnapshot>('v14_sync_market', { forceLocal });
      await fetchDashboard();
    } catch (e) {
      error.value = `${e}`;
      console.warn('[strategy] syncMarket failed:', e);
    } finally {
      syncing.value = false;
    }
  }

  async function updateConfig(config: V14Config) {
    error.value = null;
    try {
      const res = await invoke<V14DashboardResponse>('v14_update_config', { config });
      applyDashboard(res);
      useSyncStore().scheduleAutoPush();
      if (history.value) {
        void fetchHistory(config.tier, config.exclude_star_688);
      }
    } catch (e) {
      error.value = `保存策略配置失败: ${e}`;
      throw e;
    }
  }

  async function recordExecutions(
    asOfDate: string,
    entries: V14LedgerEntry[],
    syncToWatchlist = true,
  ) {
    error.value = null;
    const res = await invoke<V14DashboardResponse>('v14_record_executions', {
      asOfDate,
      entries,
      syncToWatchlist,
    });
    applyDashboard(res);
    if (syncToWatchlist) {
      await fetchPositions();
    }
    useSyncStore().scheduleAutoPush();
    return res;
  }

  async function skipCandidate(asOfDate: string, code: string) {
    error.value = null;
    const res = await invoke<V14DashboardResponse>('v14_skip_candidate', { asOfDate, code });
    applyDashboard(res);
    useSyncStore().scheduleAutoPush();
    return res;
  }

  async function syncHoldingsToWatchlist(): Promise<number> {
    const n = await invoke<number>('v14_sync_to_watchlist');
    await fetchPositions();
    useSyncStore().scheduleAutoPush();
    return n;
  }

  async function resetLedger() {
    const res = await invoke<V14DashboardResponse>('v14_reset_ledger');
    applyDashboard(res);
    useSyncStore().scheduleAutoPush();
    return res;
  }

  async function fetchHistory(tier?: V14Tier, excludeStar688?: boolean) {
    historyLoading.value = true;
    try {
      history.value = await invoke<V14HistoryResponse>('v14_get_history', {
        tier: tier ?? null,
        excludeStar688: excludeStar688 ?? null,
      });
    } catch (e) {
      console.warn('[strategy] fetchHistory failed:', e);
    } finally {
      historyLoading.value = false;
    }
  }

  function dismissReminder() {
    actionReminder.value = null;
  }

  async function fetchPositions() {
    try {
      const list = await invoke<StockPosition[]>('get_positions');
      applyPositionList(Array.isArray(list) ? list : []);
    } catch (e) {
      console.warn('[strategy] fetchPositions failed:', e);
    }
  }

  async function savePosition(payload: {
    code: string;
    market: string;
    costPrice: number;
    quantity?: number | null;
    stopLossPct?: number | null;
    takeProfitPct?: number | null;
    stopLossPrice?: number | null;
    entryDate?: string | null;
    autoStopPrice?: number | null;
    partialTpDone?: boolean;
  }): Promise<StockPosition> {
    const saved = await invoke<StockPosition>('upsert_position', {
      code: payload.code,
      market: payload.market,
      costPrice: payload.costPrice,
      quantity: payload.quantity ?? null,
      stopLossPct: payload.stopLossPct ?? null,
      takeProfitPct: payload.takeProfitPct ?? null,
      stopLossPrice: payload.stopLossPrice ?? null,
      entryDate: payload.entryDate ?? null,
      autoStopPrice: payload.autoStopPrice ?? null,
      partialTpDone: payload.partialTpDone ?? false,
    });
    const next = new Map(positions.value);
    next.set(symKey(saved.market, saved.code), saved);
    positions.value = next;
    useSyncStore().scheduleAutoPush();
    void emit('request-auto-sync').catch(() => {});
    return saved;
  }

  async function removePosition(code: string, market = 'CN') {
    await invoke<void>('delete_position', { code, market });
    const next = new Map(positions.value);
    next.delete(symKey(market, code));
    positions.value = next;
    useSyncStore().scheduleAutoPush();
    void emit('request-auto-sync').catch(() => {});
  }

  async function startListening(options?: { full?: boolean }) {
    const full = options?.full ?? true;
    if (listening) return;
    listening = true;

    const tasks: Promise<unknown>[] = [fetchPositions(), fetchDashboard()];
    if (full) {
      tasks.push(fetchHistory());
    }
    await Promise.all(tasks);

    try {
      unlistenPositions = await listen('positions-changed', () => {
        void fetchPositions();
      });
      unlistenUpdated = await listen('v14-updated', () => {
        void fetchDashboard();
      });
      if (full) {
        unlistenProgress = await listen<V14SyncProgress>('v14-sync-progress', (ev) => {
          syncProgress.value = ev.payload;
          syncing.value = ev.payload.syncing;
        });
        unlistenReminder = await listen<V14ActionPlan>('v14-action-reminder', (ev) => {
          actionReminder.value = ev.payload;
        });
      }
    } catch (e) {
      console.warn('[strategy] startListening failed:', e);
    }
  }

  function stopListening() {
    listening = false;
    unlistenUpdated?.();
    unlistenUpdated = null;
    unlistenProgress?.();
    unlistenProgress = null;
    unlistenReminder?.();
    unlistenReminder = null;
    unlistenPositions?.();
    unlistenPositions = null;
  }

  return {
    dashboard,
    history,
    snapshot,
    thermometer,
    userState,
    actionPlan,
    hasPendingAction,
    positions,
    syncProgress,
    actionReminder,
    syncing,
    loading,
    historyLoading,
    error,
    getV14Tranche,
    getV14Alerts,
    getPosition,
    fetchDashboard,
    syncMarket,
    updateConfig,
    recordExecutions,
    skipCandidate,
    syncHoldingsToWatchlist,
    resetLedger,
    fetchHistory,
    dismissReminder,
    fetchPositions,
    savePosition,
    removePosition,
    startListening,
    stopListening,
  };
});
