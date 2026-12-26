// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';

const { invokeMock, emitMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  emitMock: vi.fn(async () => undefined),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ emit: emitMock }));

import { isSyncableSettingKey, useSyncStore } from './sync';

function mockRefreshCommands(overrides: Record<string, unknown> = {}) {
  invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd in overrides) {
      const val = overrides[cmd];
      return typeof val === 'function' ? (val as (a?: Record<string, unknown>) => unknown)(args) : val;
    }
    switch (cmd) {
      case 'get_watchlist':
        return { items: [], groups: [{ id: 1, name: '自选股', sort_order: 0, watch_ids: [] }], default_group_id: 1 };
      case 'get_settings':
        return { color_scheme: 'cn', theme: 'system' };
      case 'list_datasources':
        return [['tencent', '主数据源']];
      case 'list_index_pool':
        return [['s_sh000001', '上证指数']];
      case 'get_autostart':
      case 'get_portable_mode':
      case 'is_store_build':
        return false;
      case 'set_window_theme':
        return undefined;
      case 'get_positions':
        return [];
      case 'v14_get_dashboard':
        return {
          snapshot: null,
          user_state: {
            config: {
              tier: 'd5_dom60',
              total_capital: 100000,
              exclude_star_688: true,
              exclude_bj: true,
              enable_intraday_30m: true,
              start_date: null,
            },
            tranches: [],
            parking_holdings: [],
            etf_holdings: [],
            cash_balance: 100000,
            ledger: [],
            nav_history: [],
            skipped_today_codes: [],
            updated_at: '',
          },
          action_plan: null,
          syncing: false,
          progress: null,
        };
      default:
        throw new Error(`unexpected command: ${cmd}`);
    }
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  setActivePinia(createPinia());
  invokeMock.mockReset();
  emitMock.mockClear();
  window.matchMedia = (() => ({
    matches: false,
    media: '(prefers-color-scheme: dark)',
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
});

afterEach(() => {
  vi.useRealTimers();
});

describe('sync store', () => {
  it('loads sync status from backend', async () => {
    mockRefreshCommands({
      sync_get_status: {
        logged_in: true,
        server_url: 'https://sync.example.com',
        username: 'alice',
        version: 7,
        auto_sync: true,
        last_sync_at: '2026-12-12 15:00:00',
      },
    });

    const store = useSyncStore();
    await store.fetchStatus();

    expect(store.loggedIn).toBe(true);
    expect(store.serverUrl).toBe('https://sync.example.com');
    expect(store.username).toBe('alice');
    expect(store.version).toBe(7);
    expect(store.autoSync).toBe(true);
    expect(store.lastSyncAt).toBe('2026-12-12 15:00:00');
  });

  it('logs in, refreshes stores on pull, and clears state on logout', async () => {
    mockRefreshCommands({
      sync_login: {
        status: 'pulled',
        version: 3,
        remote_version: 3,
        remote_updated_at: '2026-12-12T07:00:00Z',
        last_sync_at: '2026-12-12 15:00:00',
      },
      sync_get_status: {
        logged_in: true,
        server_url: 'https://sync.example.com',
        username: 'alice',
        version: 3,
        auto_sync: true,
        last_sync_at: '2026-12-12 15:00:00',
      },
      sync_logout: undefined,
    });

    const store = useSyncStore();
    const res = await store.login('https://sync.example.com', 'alice', 'secret123');
    expect(res?.status).toBe('pulled');
    expect(store.loggedIn).toBe(true);
    expect(store.version).toBe(3);
    expect(invokeMock).toHaveBeenCalledWith('get_watchlist');
    expect(invokeMock).toHaveBeenCalledWith('get_settings');

    await store.logout();
    expect(invokeMock).toHaveBeenCalledWith('sync_logout');
    expect(store.loggedIn).toBe(false);
    expect(store.username).toBe('');
    expect(store.version).toBe(0);
    expect(store.conflict).toBeNull();
  });

  it('records conflict state on 409 and resolves via pullOverwrite or pushOverwrite', async () => {
    mockRefreshCommands({
      sync_get_status: {
        logged_in: true,
        server_url: 'https://sync.example.com',
        username: 'alice',
        version: 2,
        auto_sync: true,
        last_sync_at: null,
      },
      sync_now: {
        status: 'conflict',
        version: 2,
        remote_version: 5,
        remote_updated_at: '2026-12-12T08:00:00Z',
        last_sync_at: null,
      },
      sync_push_overwrite: {
        status: 'pushed',
        version: 6,
        remote_version: 6,
        remote_updated_at: '2026-12-12T08:01:00Z',
        last_sync_at: '2026-12-12 16:01:00',
      },
    });

    const store = useSyncStore();
    await store.fetchStatus();
    await store.syncNow({ preferPush: true });

    expect(store.conflict).toEqual({
      localVersion: 2,
      remoteVersion: 5,
      remoteUpdatedAt: '2026-12-12T08:00:00Z',
    });

    await store.pushOverwrite();
    expect(store.conflict).toBeNull();
    expect(store.version).toBe(6);
  });

  it('debounces scheduleAutoPush by 3 seconds and ignores when logged out or autoSync disabled', async () => {
    const syncNowCalls: unknown[] = [];
    mockRefreshCommands({
      sync_get_status: {
        logged_in: true,
        server_url: 'https://sync.example.com',
        username: 'alice',
        version: 1,
        auto_sync: true,
        last_sync_at: null,
      },
      sync_now: (args?: Record<string, unknown>) => {
        syncNowCalls.push(args);
        return {
          status: 'pushed',
          version: 2,
          remote_version: 2,
          remote_updated_at: null,
          last_sync_at: '2026-12-12 16:00:00',
        };
      },
      sync_set_auto: undefined,
    });

    const store = useSyncStore();
    // Logged out -> no-op
    store.scheduleAutoPush();
    await vi.advanceTimersByTimeAsync(4000);
    expect(syncNowCalls).toHaveLength(0);

    // Logged in + autoSync on -> rapid calls collapse into one sync_now after 3s
    await store.fetchStatus();
    store.scheduleAutoPush();
    await vi.advanceTimersByTimeAsync(1500);
    store.scheduleAutoPush();
    await vi.advanceTimersByTimeAsync(1500);
    expect(syncNowCalls).toHaveLength(0);

    await vi.advanceTimersByTimeAsync(1500);
    expect(syncNowCalls).toHaveLength(1);
    expect(syncNowCalls[0]).toEqual({ preferPush: true });

    // Disable autoSync -> cancels & ignores subsequent calls
    await store.setAutoSync(false);
    store.scheduleAutoPush();
    await vi.advanceTimersByTimeAsync(4000);
    expect(syncNowCalls).toHaveLength(1);
  });

  it('classifies syncable vs device-local setting keys accurately', () => {
    expect(isSyncableSettingKey('theme')).toBe(true);
    expect(isSyncableSettingKey('index_codes')).toBe(true);
    expect(isSyncableSettingKey('ticker_signal_alert_mode')).toBe(true);
    expect(isSyncableSettingKey('ticker_sort_mode')).toBe(true);
    expect(isSyncableSettingKey('ticker_group_mode')).toBe(true);
    expect(isSyncableSettingKey('ticker_width_mode')).toBe(true);
    expect(isSyncableSettingKey('minute_show_compare_avg5')).toBe(true);
    expect(isSyncableSettingKey('chart_compare_market_mode')).toBe(true);
    expect(isSyncableSettingKey('chart_overlay_market')).toBe(true);
    expect(isSyncableSettingKey('ticker_strength_radar')).toBe(false);
    expect(isSyncableSettingKey('strategy_preference')).toBe(false);
    expect(isSyncableSettingKey('chart_overlay_board')).toBe(false);
    expect(isSyncableSettingKey('stock_pinned_concepts')).toBe(false);
    expect(isSyncableSettingKey('window_x')).toBe(false);
    expect(isSyncableSettingKey('boss_key')).toBe(false);
    expect(isSyncableSettingKey('auto_launch')).toBe(false);
    expect(isSyncableSettingKey('silent_start')).toBe(false);
    expect(isSyncableSettingKey('ticker_visible')).toBe(false);
    expect(isSyncableSettingKey('sync_access_token')).toBe(false);
  });
});
