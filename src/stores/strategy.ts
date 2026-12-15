// src/stores/strategy.ts — 自选 A 股 1 年策略回测画像、实时买卖信号与持仓成本 Store
//
// 主窗口、行情条与悬停详情浮窗共用：
// - 实时信号来自 Rust 侧 `StrategyEngine` 统一推送的 `signals-updated` 事件，三端完全同口径；
// - 持仓增删与手动重算通过 IPC 触发，后端落库并立刻广播最新快照。
import { defineStore } from 'pinia';
import { computed, ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { emit, listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  LiveSignal,
  MarketRegime,
  SignalAlertEvent,
  StockPosition,
  StockStrategyProfile,
  StrategyOverviewResponse,
  StrategyProgressEvent,
} from '@/types';
import type { TickerSignalAlertMode } from '@/utils/prefs';
import {
  isActionableSignal,
  isStrongSignal,
  matchesSignalAlertMode,
  signalSortRank,
} from '@/utils/strategyFormat';
import { useSyncStore } from './sync';

function symKey(market: string, code: string): string {
  return `${market}:${code}`;
}

export const useStrategyStore = defineStore('strategy', () => {
  const overview = ref<StrategyOverviewResponse | null>(null);
  const profiles = ref<Map<string, StockStrategyProfile>>(new Map());
  const liveSignals = ref<Map<string, LiveSignal>>(new Map());
  const positions = ref<Map<string, StockPosition>>(new Map());

  /** 盘中新触发的提醒横幅队列（按 `market:code` 去重；展示时按设置页提醒范围过滤）。 */
  const activeAlerts = ref<Map<string, SignalAlertEvent>>(new Map());
  /** 尚未被用户点开信号视图或工作台查看的新触发标的（用于角标脉冲）。 */
  const unreadAlerts = ref<Map<string, SignalAlertEvent>>(new Map());
  /** 刚触发过且仍处于可操作态的新信号标的（用于切入「买卖点」Tab 时置顶并标注「新」）。 */
  const recentAlerts = ref<Map<string, SignalAlertEvent>>(new Map());
  const lastAlertAt = ref(0);

  const analyzing = ref(false);
  const progressDone = ref(0);
  const progressTotal = ref(0);
  const loading = ref(false);
  const error = ref<string | null>(null);

  let unlistenSignals: UnlistenFn | null = null;
  let unlistenTriggered: UnlistenFn | null = null;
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
      if (isStrongSignal(s.kind)) n += 1;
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

  function sortAlerts(list: SignalAlertEvent[]): SignalAlertEvent[] {
    return list.sort((a, b) => {
      const rankDiff = signalSortRank(b.signal.kind) - signalSortRank(a.signal.kind);
      if (rankDiff !== 0) return rankDiff;
      if (b.signal.win_rate !== a.signal.win_rate) return b.signal.win_rate - a.signal.win_rate;
      return b.triggered_at - a.triggered_at;
    });
  }

  function getVisibleAlerts(mode: TickerSignalAlertMode): SignalAlertEvent[] {
    if (mode === 'off') return [];
    const list: SignalAlertEvent[] = [];
    for (const ev of activeAlerts.value.values()) {
      if (matchesSignalAlertMode(ev.signal.kind, mode)) {
        list.push(ev);
      }
    }
    return sortAlerts(list);
  }

  function getUnreadAlertKeys(mode: TickerSignalAlertMode): Set<string> {
    const out = new Set<string>();
    if (mode === 'off') return out;
    for (const [key, ev] of unreadAlerts.value.entries()) {
      if (matchesSignalAlertMode(ev.signal.kind, mode)) {
        out.add(key);
      }
    }
    return out;
  }

  function getRecentAlertKeys(mode: TickerSignalAlertMode): Set<string> {
    const out = new Set<string>();
    if (mode === 'off') return out;
    for (const [key, ev] of recentAlerts.value.entries()) {
      if (matchesSignalAlertMode(ev.signal.kind, mode)) {
        out.add(key);
      }
    }
    return out;
  }

  function applyTriggeredAlerts(events: SignalAlertEvent[]) {
    if (events.length === 0) return;
    const nextActive = new Map(activeAlerts.value);
    const nextUnread = new Map(unreadAlerts.value);
    const nextRecent = new Map(recentAlerts.value);
    for (const ev of events) {
      if (!isActionableSignal(ev.signal.kind)) continue;
      const key = symKey(ev.signal.market, ev.signal.code);
      nextActive.set(key, ev);
      nextUnread.set(key, ev);
      nextRecent.set(key, ev);
    }
    activeAlerts.value = nextActive;
    unreadAlerts.value = nextUnread;
    recentAlerts.value = nextRecent;
    lastAlertAt.value = Date.now();
  }

  function dismissAlerts() {
    if (activeAlerts.value.size > 0) {
      activeAlerts.value = new Map();
    }
  }

  function markAlertsRead() {
    if (activeAlerts.value.size > 0) {
      activeAlerts.value = new Map();
    }
    if (unreadAlerts.value.size > 0) {
      unreadAlerts.value = new Map();
    }
  }

  function clearRecentAlerts() {
    if (recentAlerts.value.size > 0) {
      recentAlerts.value = new Map();
    }
  }

  function markStockAlertRead(code: string, market = 'CN') {
    const key = symKey(market, code);
    if (activeAlerts.value.has(key)) {
      const next = new Map(activeAlerts.value);
      next.delete(key);
      activeAlerts.value = next;
    }
    if (unreadAlerts.value.has(key)) {
      const next = new Map(unreadAlerts.value);
      next.delete(key);
      unreadAlerts.value = next;
    }
  }

  function getSignal(code: string, market = 'CN'): LiveSignal | undefined {
    return liveSignals.value.get(symKey(market, code));
  }

  function getProfile(code: string, market = 'CN'): StockStrategyProfile | undefined {
    return profiles.value.get(symKey(market, code));
  }

  function getPosition(code: string, market = 'CN'): StockPosition | undefined {
    return positions.value.get(symKey(market, code));
  }

  function pruneStaleAlertMap(
    map: Map<string, SignalAlertEvent>,
    latestSignals: Map<string, LiveSignal>,
  ): Map<string, SignalAlertEvent> {
    if (map.size === 0) return map;
    let changed = false;
    const next = new Map<string, SignalAlertEvent>();
    for (const [key, ev] of map.entries()) {
      const cur = latestSignals.get(key);
      if (cur && isActionableSignal(cur.kind)) {
        // 同步最新价格/理由，保留首次触发时间戳
        next.set(key, cur !== ev.signal ? { ...ev, signal: cur } : ev);
        if (cur !== ev.signal) changed = true;
      } else {
        changed = true;
      }
    }
    return changed ? next : map;
  }

  function applySignalList(list: LiveSignal[]) {
    const next = new Map<string, LiveSignal>();
    for (const s of list) {
      next.set(symKey(s.market, s.code), s);
    }
    liveSignals.value = next;
    activeAlerts.value = pruneStaleAlertMap(activeAlerts.value, next);
    unreadAlerts.value = pruneStaleAlertMap(unreadAlerts.value, next);
    recentAlerts.value = pruneStaleAlertMap(recentAlerts.value, next);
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
    // 行情条/悬停浮窗各自独立 Pinia 实例，未持登录态；向主窗口发事件触发防抖自动云同步。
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

    // 持仓列表轻量且三端都需要实时展示成本线与盈亏，不论 full 与否都拉取并订阅 positions-changed
    const tasks: Promise<unknown>[] = [fetchSignals(), fetchPositions()];
    if (full) {
      tasks.push(fetchOverview());
    }
    await Promise.all(tasks);

    try {
      unlistenSignals = await listen<LiveSignal[]>('signals-updated', (ev) => {
        if (Array.isArray(ev.payload)) {
          applySignalList(ev.payload);
        }
      });
      unlistenTriggered = await listen<SignalAlertEvent[]>('signal-triggered', (ev) => {
        if (Array.isArray(ev.payload) && ev.payload.length > 0) {
          applyTriggeredAlerts(ev.payload);
        }
      });
      unlistenPositions = await listen('positions-changed', () => {
        void fetchPositions();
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
      }
    } catch (e) {
      console.warn('[strategy] startListening failed:', e);
    }
  }

  function stopListening() {
    listening = false;
    unlistenSignals?.();
    unlistenSignals = null;
    unlistenTriggered?.();
    unlistenTriggered = null;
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
    activeAlerts,
    unreadAlerts,
    recentAlerts,
    lastAlertAt,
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
    getVisibleAlerts,
    getUnreadAlertKeys,
    getRecentAlertKeys,
    applyTriggeredAlerts,
    dismissAlerts,
    markAlertsRead,
    clearRecentAlerts,
    markStockAlertRead,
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
