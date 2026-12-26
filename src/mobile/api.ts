import { UnsupportedBoards, type BoardSource } from '@/composables/useBoardPolling';
import type { Snapshot } from '@/utils/boardTrends';
import type {
  BenchmarkIntradayCurve,
  HistoricalMinuteData,
  KLineData,
  MarketOverview,
  MinuteData,
  V14ActionPlan,
  V14Config,
  V14DashboardResponse,
  V14HistoryResponse,
  V14LedgerEntry,
  V14SyncProgress,
  V14Tier,
  V14UserState,
  VolumeCompareData,
} from '@/types';
import type {
  AuthLoginResponse,
  AuthRefreshResponse,
  AuthUser,
  MobilePositionMutateResponse,
  MobileSearchStockResult,
  MobileTickerFeed,
  MobileWatchlistAddResponse,
  MobileWatchlistGroupMemberResponse,
  MobileWatchlistRemoveResponse,
} from './types';

export const STORAGE_KEYS = {
  serverUrl: 'qd_mobile_server_url',
  accessToken: 'qd_mobile_access_token',
  refreshToken: 'qd_mobile_refresh_token',
  user: 'qd_mobile_user',
  sparklineOverride: 'qd_mobile_sparkline_override',
  activeGroupName: 'qd_mobile_active_group',
  tickerSortMode: 'qd_mobile_ticker_sort',
  watchPrefMode: 'qd_mobile_watch_pref_mode',
  watchPrefOverrides: 'qd_mobile_watch_pref_overrides',
  themeOverride: 'qd_mobile_theme_override',
} as const;

export class ApiError extends Error {
  readonly status: number;
  readonly body: unknown;

  constructor(message: string, status: number, body?: unknown) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.body = body;
  }
}

/**
 * Normalizes a server URL (trims whitespace, validates http/https, strips trailing slashes).
 * Returns `null` if invalid.
 */
export function normalizeServerUrl(raw: string | null | undefined): string | null {
  const trimmed = raw?.trim();
  if (!trimmed) return null;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return null;
    return parsed.origin + parsed.pathname.replace(/\/+$/, '');
  } catch {
    return null;
  }
}

function defaultOrigin(): string {
  if (typeof window !== 'undefined' && window.location?.origin && window.location.origin !== 'null') {
    return window.location.origin.replace(/\/+$/, '');
  }
  return '';
}

function safeStorageGet(storage: Storage | undefined, key: string): string | null {
  try {
    return storage?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function safeStorageSet(storage: Storage | undefined, key: string, value: string): void {
  try {
    storage?.setItem(key, value);
  } catch {
    // Ignore quota / private-browsing errors
  }
}

function safeStorageRemove(storage: Storage | undefined, key: string): void {
  try {
    storage?.removeItem(key);
  } catch {
    // Ignore storage errors
  }
}

/**
 * Reads `?server=...` from the URL query string (e.g., scanned from desktop QR code).
 * If valid, persists it to `localStorage` and returns the normalized URL.
 */
export function applyServerFromQuery(
  search: string = typeof window !== 'undefined' ? window.location.search : '',
  storage: Storage | undefined = typeof localStorage !== 'undefined' ? localStorage : undefined,
): string | null {
  if (!search) return null;
  const params = new URLSearchParams(search);
  const raw = params.get('server');
  const normalized = normalizeServerUrl(raw);
  if (!normalized) return null;
  safeStorageSet(storage, STORAGE_KEYS.serverUrl, normalized);
  return normalized;
}

export interface MobileApiOptions {
  fetchImpl?: typeof fetch;
  storage?: Storage;
  defaultServerUrl?: string;
}

export interface FetchFeedOptions {
  signal?: AbortSignal;
  nearbyMaMode?: 'off' | 'nearby' | 'always';
  turnoverDelta?: boolean;
}

export class MobileApiClient {
  private readonly fetchImpl: typeof fetch;
  private readonly storage: Storage | undefined;
  private serverUrl: string;
  private accessToken: string | null;
  private refreshToken: string | null;
  private refreshInFlight: Promise<boolean> | null = null;
  private authLostListeners = new Set<() => void>();

  constructor(options: MobileApiOptions = {}) {
    this.fetchImpl = options.fetchImpl ?? ((...args) => fetch(...args));
    this.storage =
      options.storage ?? (typeof localStorage !== 'undefined' ? localStorage : undefined);

    const storedServer = normalizeServerUrl(safeStorageGet(this.storage, STORAGE_KEYS.serverUrl));
    this.serverUrl = storedServer ?? options.defaultServerUrl ?? defaultOrigin();
    this.accessToken = safeStorageGet(this.storage, STORAGE_KEYS.accessToken);
    this.refreshToken = safeStorageGet(this.storage, STORAGE_KEYS.refreshToken);
  }

  getServerUrl(): string {
    return this.serverUrl;
  }

  setServerUrl(raw: string): string {
    const trimmed = raw.trim();
    if (!trimmed) {
      this.serverUrl = defaultOrigin();
      safeStorageRemove(this.storage, STORAGE_KEYS.serverUrl);
      return this.serverUrl;
    }
    const normalized = normalizeServerUrl(trimmed);
    if (!normalized) {
      throw new Error('服务器地址无效，请以 http:// 或 https:// 开头');
    }
    this.serverUrl = normalized;
    safeStorageSet(this.storage, STORAGE_KEYS.serverUrl, normalized);
    return normalized;
  }

  isAuthenticated(): boolean {
    return Boolean(this.accessToken || this.refreshToken);
  }

  getAccessToken(): string | null {
    return this.accessToken;
  }

  getRefreshToken(): string | null {
    return this.refreshToken;
  }

  onAuthLost(listener: () => void): () => void {
    this.authLostListeners.add(listener);
    return () => {
      this.authLostListeners.delete(listener);
    };
  }

  private notifyAuthLost(): void {
    for (const listener of this.authLostListeners) {
      listener();
    }
  }

  private persistTokens(accessToken: string, refreshToken: string, user?: AuthUser): void {
    this.accessToken = accessToken;
    this.refreshToken = refreshToken;
    safeStorageSet(this.storage, STORAGE_KEYS.accessToken, accessToken);
    safeStorageSet(this.storage, STORAGE_KEYS.refreshToken, refreshToken);
    if (user) {
      safeStorageSet(this.storage, STORAGE_KEYS.user, JSON.stringify(user));
    }
  }

  clearAuth(): void {
    this.accessToken = null;
    this.refreshToken = null;
    safeStorageRemove(this.storage, STORAGE_KEYS.accessToken);
    safeStorageRemove(this.storage, STORAGE_KEYS.refreshToken);
    safeStorageRemove(this.storage, STORAGE_KEYS.user);
  }

  private buildUrl(path: string): string {
    const base = this.serverUrl.replace(/\/+$/, '');
    const normalizedPath = path.startsWith('/') ? path : `/${path}`;
    return `${base}${normalizedPath}`;
  }

  private async extractErrorMessage(res: Response): Promise<{ message: string; body: unknown }> {
    const text = await res.text().catch(() => '');
    if (!text) return { message: `请求失败 (${res.status})`, body: null };
    try {
      const json = JSON.parse(text) as { error?: string; message?: string };
      return {
        message: json.error || json.message || `请求失败 (${res.status})`,
        body: json,
      };
    } catch {
      return { message: text, body: text };
    }
  }

  async login(
    username: string,
    password: string,
    deviceName = defaultDeviceName(),
  ): Promise<AuthLoginResponse> {
    const res = await this.fetchImpl(this.buildUrl('/api/auth/login'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ username, password, device_name: deviceName }),
    });
    if (!res.ok) {
      const { message, body } = await this.extractErrorMessage(res);
      throw new ApiError(message, res.status, body);
    }
    const data = (await res.json()) as AuthLoginResponse;
    this.persistTokens(data.access_token, data.refresh_token, data.user);
    return data;
  }

  async register(username: string, password: string): Promise<AuthLoginResponse> {
    const res = await this.fetchImpl(this.buildUrl('/api/auth/register'), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ username, password }),
    });
    if (!res.ok) {
      const { message, body } = await this.extractErrorMessage(res);
      throw new ApiError(message, res.status, body);
    }
    const data = (await res.json()) as AuthLoginResponse;
    this.persistTokens(data.access_token, data.refresh_token, data.user);
    return data;
  }

  async refresh(): Promise<boolean> {
    if (this.refreshInFlight) return this.refreshInFlight;

    const currentRefresh = this.refreshToken;
    if (!currentRefresh) {
      this.clearAuth();
      this.notifyAuthLost();
      return false;
    }

    this.refreshInFlight = (async () => {
      try {
        const res = await this.fetchImpl(this.buildUrl('/api/auth/refresh'), {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ refresh_token: currentRefresh }),
        });
        if (!res.ok) {
          this.clearAuth();
          this.notifyAuthLost();
          return false;
        }
        const data = (await res.json()) as AuthRefreshResponse;
        if (!data.access_token || !data.refresh_token) {
          this.clearAuth();
          this.notifyAuthLost();
          return false;
        }
        this.persistTokens(data.access_token, data.refresh_token);
        return true;
      } catch {
        // Network error during refresh: do not immediately wipe tokens unless unauthorized,
        // wait — if refresh request itself fails when retrying a 401, treat as auth lost.
        this.clearAuth();
        this.notifyAuthLost();
        return false;
      } finally {
        this.refreshInFlight = null;
      }
    })();

    return this.refreshInFlight;
  }

  async logout(): Promise<void> {
    const token = this.refreshToken;
    this.clearAuth();
    if (!token) return;
    try {
      await this.fetchImpl(this.buildUrl('/api/auth/logout'), {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ refresh_token: token }),
      });
    } catch {
      // Best-effort server logout
    }
  }

  private async requestAuth<T>(
    path: string,
    init: RequestInit = {},
    allowRetry = true,
  ): Promise<T> {
    if (!this.accessToken && this.refreshToken) {
      const ok = await this.refresh();
      if (!ok) {
        throw new ApiError('登录已过期，请重新登录', 401);
      }
    }

    const headers = new Headers(init.headers);
    if (this.accessToken) {
      headers.set('Authorization', `Bearer ${this.accessToken}`);
    }

    const res = await this.fetchImpl(this.buildUrl(path), {
      ...init,
      headers,
    });

    if (res.status === 401) {
      if (allowRetry) {
        const refreshed = await this.refresh();
        if (refreshed) {
          return this.requestAuth<T>(path, init, false);
        }
      } else {
        this.clearAuth();
        this.notifyAuthLost();
      }
      throw new ApiError('登录已过期，请重新登录', 401);
    }

    if (!res.ok) {
      const { message, body } = await this.extractErrorMessage(res);
      throw new ApiError(message, res.status, body);
    }

    return (await res.json()) as T;
  }

  fetchFeed(signalOrOptions?: AbortSignal | FetchFeedOptions): Promise<MobileTickerFeed> {
    const opts: FetchFeedOptions =
      signalOrOptions && 'aborted' in signalOrOptions
        ? { signal: signalOrOptions }
        : (signalOrOptions ?? {});
    const params = new URLSearchParams();
    if (opts.nearbyMaMode) {
      params.set('nearby_ma_mode', opts.nearbyMaMode);
    }
    if (opts.turnoverDelta !== undefined) {
      params.set('turnover_delta', opts.turnoverDelta ? 'true' : 'false');
    }
    const qs = params.toString();
    return this.requestAuth<MobileTickerFeed>(
      `/api/ticker/feed${qs ? `?${qs}` : ''}`,
      { method: 'GET', signal: opts.signal },
    );
  }

  async fetchBoardTrends(stock?: string, refresh = false, pin?: [string, boolean], signal?: AbortSignal) {
    try {
      const data = await this.requestAuth<Snapshot>('/api/market/board-trends', {
        method: 'POST', signal, headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ stock, refresh, pin }),
      });
      if (!Array.isArray(data?.curves)) throw new UnsupportedBoards();
      return data;
    } catch (e) {
      if (e instanceof SyntaxError || (e instanceof ApiError && [404, 405].includes(e.status))) {
        throw new UnsupportedBoards();
      }
      throw e;
    }
  }

  fetchMarketOverview(
    direction: 'up' | 'down' = 'up',
    topN = 5,
    signal?: AbortSignal,
  ): Promise<MarketOverview> {
    const qs = new URLSearchParams({
      direction,
      top_n: String(topN),
    }).toString();
    return this.requestAuth<MarketOverview>(`/api/market/overview?${qs}`, {
      method: 'GET',
      signal,
    });
  }

  fetchSparkline(code: string, market: string, signal?: AbortSignal): Promise<MinuteData[]> {
    const qs = new URLSearchParams({ code, market }).toString();
    return this.requestAuth<MinuteData[]>(`/api/market/sparkline?${qs}`, {
      method: 'GET',
      signal,
    });
  }

  fetchIntraday(code: string, market: string, signal?: AbortSignal): Promise<MinuteData[]> {
    const qs = new URLSearchParams({ code, market }).toString();
    return this.requestAuth<MinuteData[]>(`/api/market/intraday?${qs}`, {
      method: 'GET',
      signal,
    });
  }

  fetchKline(
    code: string,
    market: string,
    period = 'daily',
    count = 200,
    signalOrEndDate?: AbortSignal | string,
    maybeSignal?: AbortSignal,
  ): Promise<KLineData[]> {
    const endDate = typeof signalOrEndDate === 'string' ? signalOrEndDate : undefined;
    const signal = typeof signalOrEndDate === 'string' ? maybeSignal : signalOrEndDate;
    const params: Record<string, string> = {
      code,
      market,
      period,
      count: String(count),
    };
    if (endDate) {
      params.end_date = endDate;
    }
    const qs = new URLSearchParams(params).toString();
    return this.requestAuth<KLineData[]>(`/api/market/kline?${qs}`, {
      method: 'GET',
      signal,
    });
  }

  fetchVolumeCompare(
    code: string,
    market: string,
    signal?: AbortSignal,
  ): Promise<VolumeCompareData | null> {
    const qs = new URLSearchParams({ code, market }).toString();
    return this.requestAuth<VolumeCompareData | null>(`/api/market/volume-compare?${qs}`, {
      method: 'GET',
      signal,
    });
  }

  fetchHistMinute(
    code: string,
    market: string,
    date: string,
    signalOrPrevClose?: AbortSignal | number,
    priorDatesOrSignal?: string[] | AbortSignal,
    maybeSignal?: AbortSignal,
  ): Promise<HistoricalMinuteData | null> {
    const prevClose = typeof signalOrPrevClose === 'number' ? signalOrPrevClose : undefined;
    const priorDates = Array.isArray(priorDatesOrSignal) ? priorDatesOrSignal : undefined;
    const signal =
      typeof signalOrPrevClose === 'number'
        ? Array.isArray(priorDatesOrSignal)
          ? maybeSignal
          : priorDatesOrSignal
        : signalOrPrevClose;
    const params: Record<string, string> = { code, market, date };
    if (prevClose != null && Number.isFinite(prevClose) && prevClose > 0) {
      params.prev_close = String(prevClose);
    }
    if (priorDates && priorDates.length > 0) {
      params.prior_dates = priorDates.join(',');
    }
    const qs = new URLSearchParams(params).toString();
    return this.requestAuth<HistoricalMinuteData | null>(`/api/market/hist-minute?${qs}`, {
      method: 'GET',
      signal,
    });
  }

  fetchV14Dashboard(signal?: AbortSignal): Promise<V14DashboardResponse> {
    return this.requestAuth<V14DashboardResponse>('/api/v14/dashboard', {
      method: 'GET',
      signal,
    });
  }

  triggerV14Sync(): Promise<{ syncing: boolean; progress: V14SyncProgress | null }> {
    return this.requestAuth<{ syncing: boolean; progress: V14SyncProgress | null }>('/api/v14/sync', {
      method: 'POST',
    });
  }

  updateV14Config(config: V14Config): Promise<{
    version: number;
    user_state: V14UserState;
    action_plan: V14ActionPlan | null;
  }> {
    return this.requestAuth('/api/v14/config', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(config),
    });
  }

  executeV14Orders(
    asOfDate: string,
    entries: V14LedgerEntry[],
    syncToWatchlist = true,
  ): Promise<{
    version: number;
    user_state: V14UserState;
    action_plan: V14ActionPlan | null;
  }> {
    return this.requestAuth('/api/v14/execute', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        as_of_date: asOfDate,
        entries,
        sync_to_watchlist: syncToWatchlist,
      }),
    });
  }

  skipV14Candidate(
    asOfDate: string,
    code: string,
  ): Promise<{
    version: number;
    user_state: V14UserState;
    action_plan: V14ActionPlan | null;
  }> {
    return this.requestAuth('/api/v14/skip', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ as_of_date: asOfDate, code }),
    });
  }

  resetV14Ledger(): Promise<{ version: number; user_state: V14UserState }> {
    return this.requestAuth('/api/v14/reset-ledger', {
      method: 'POST',
    });
  }

  fetchV14History(
    tier?: V14Tier,
    exclude688?: boolean,
    signal?: AbortSignal,
  ): Promise<V14HistoryResponse> {
    const params: Record<string, string> = {};
    if (tier) params.tier = tier;
    if (exclude688 !== undefined) params.exclude_688 = String(exclude688);
    const qs = new URLSearchParams(params).toString();
    return this.requestAuth<V14HistoryResponse>(`/api/v14/history${qs ? `?${qs}` : ''}`, {
      method: 'GET',
      signal,
    });
  }

  upsertPosition(payload: {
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
  }): Promise<MobilePositionMutateResponse> {
    return this.requestAuth<MobilePositionMutateResponse>('/api/strategy/position', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        code: payload.code,
        market: payload.market,
        cost_price: payload.costPrice,
        quantity: payload.quantity ?? null,
        stop_loss_pct: payload.stopLossPct ?? null,
        take_profit_pct: payload.takeProfitPct ?? null,
        stop_loss_price: payload.stopLossPrice ?? null,
        entry_date: payload.entryDate ?? null,
        auto_stop_price: payload.autoStopPrice ?? null,
        partial_tp_done: payload.partialTpDone ?? false,
      }),
    });
  }

  deletePosition(code: string, market = 'CN'): Promise<MobilePositionMutateResponse> {
    const qs = new URLSearchParams({ code, market }).toString();
    return this.requestAuth<MobilePositionMutateResponse>(`/api/strategy/position?${qs}`, {
      method: 'DELETE',
    });
  }

  fetchBenchmarkIntraday(
    id: string,
    dateOrSignal?: string | AbortSignal,
    maybeSignal?: AbortSignal,
  ): Promise<BenchmarkIntradayCurve | null> {
    const date = typeof dateOrSignal === 'string' ? dateOrSignal : undefined;
    const signal = typeof dateOrSignal === 'string' ? maybeSignal : dateOrSignal;
    const params: Record<string, string> = { id };
    if (date) params.date = date;
    const qs = new URLSearchParams(params).toString();
    return this.requestAuth<BenchmarkIntradayCurve | null>(`/api/market/benchmark-intraday?${qs}`, {
      method: 'GET',
      signal,
    });
  }

  searchStocks(keyword: string, signal?: AbortSignal): Promise<MobileSearchStockResult[]> {
    const qs = new URLSearchParams({ keyword }).toString();
    return this.requestAuth<MobileSearchStockResult[]>(`/api/market/search?${qs}`, {
      method: 'GET',
      signal,
    });
  }

  addWatchStock(payload: {
    code: string;
    market?: string;
    name: string;
    groupName?: string;
  }): Promise<MobileWatchlistAddResponse> {
    return this.requestAuth<MobileWatchlistAddResponse>('/api/watchlist/add', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        code: payload.code,
        market: payload.market ?? 'CN',
        name: payload.name,
        group_name: payload.groupName,
      }),
    });
  }

  setWatchStockGroupMember(payload: {
    code: string;
    market?: string;
    groupName: string;
    member: boolean;
  }): Promise<MobileWatchlistGroupMemberResponse> {
    return this.requestAuth<MobileWatchlistGroupMemberResponse>('/api/watchlist/group', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        code: payload.code,
        market: payload.market ?? 'CN',
        group_name: payload.groupName,
        member: payload.member,
      }),
    });
  }

  removeWatchStock(code: string, market = 'CN'): Promise<MobileWatchlistRemoveResponse> {
    const qs = new URLSearchParams({ code, market }).toString();
    return this.requestAuth<MobileWatchlistRemoveResponse>(`/api/watchlist/item?${qs}`, {
      method: 'DELETE',
    });
  }
}

function defaultDeviceName(): string {
  if (typeof navigator === 'undefined') return 'Mobile Web';
  const ua = navigator.userAgent;
  if (/iPhone/i.test(ua)) return 'iPhone PWA';
  if (/iPad/i.test(ua)) return 'iPad PWA';
  if (/Android/i.test(ua)) return 'Android PWA';
  return 'Mobile Web';
}

export const mobileApi = new MobileApiClient();

export const mobileBoards: BoardSource = { fetch: mobileApi.fetchBoardTrends.bind(mobileApi) };
