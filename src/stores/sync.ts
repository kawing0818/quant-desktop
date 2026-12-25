// src/stores/sync.ts
import { defineStore } from 'pinia';
import { ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { useSettingsStore } from './settings';
import { useStrategyStore } from './strategy';
import { useWatchlistStore } from './watchlist';

/**
 * Explicit whitelist of cross-device settings mirrored from
 * `src-tauri/src/sync.rs::SYNCABLE_SETTING_KEYS`.
 * Device-local keys (window geometry, hotkeys, autostart, silent_start,
 * ticker_visible, sync credentials) are excluded.
 */
export const SYNCABLE_SETTING_KEYS: ReadonlySet<string> = new Set([
  'active_datasource',
  'theme',
  'index_codes',
  'market_overview_visible',
  'sector_top_n',
  'ticker_transparent',
  'ticker_plate_mode',
  'ticker_plate_opacity',
  'ticker_click_wakes',
  'ticker_items_per_page',
  'ticker_chart_mode',
  'ticker_chart_style',
  'ticker_keep_in_screen',
  'ticker_show_indices',
  'ticker_show_overview',
  'ticker_hover_detail',
  'ticker_hover_detail_dual',
  'ticker_show_turnover_delta',
  'ticker_nearby_ma_mode',
  'ticker_nearby_ma_threshold',
  'ticker_signal_mode',
  'ticker_signal_alert_mode',
  'ticker_sort_mode',
  'ticker_group_mode',
  'ticker_width_mode',
  'watchlist_columns',
  'watchlist_default_sort',
  'color_scheme',
  'minute_show_nearby_ma',
  'minute_show_compare_avg5',
  'chart_compare_market_mode',
  'chart_overlay_market',
  'ticker_strength_radar',
]);

export function isSyncableSettingKey(key: string): boolean {
  return SYNCABLE_SETTING_KEYS.has(key);
}

export interface SyncStatus {
  logged_in: boolean;
  server_url: string;
  username: string;
  version: number;
  auto_sync: boolean;
  last_sync_at: string | null;
}

export interface SyncResult {
  status: 'pulled' | 'pushed' | 'up_to_date' | 'conflict';
  version: number;
  remote_version: number | null;
  remote_updated_at: string | null;
  last_sync_at: string | null;
}

export interface SyncConflict {
  localVersion: number;
  remoteVersion: number;
  remoteUpdatedAt: string | null;
}

const AUTO_PUSH_DEBOUNCE_MS = 3000;

export const useSyncStore = defineStore('sync', () => {
  const loggedIn = ref(false);
  const serverUrl = ref('');
  const username = ref('');
  const version = ref(0);
  const autoSync = ref(true);
  const lastSyncAt = ref<string | null>(null);
  const syncing = ref(false);
  const error = ref<string | null>(null);
  const lastMessage = ref<string | null>(null);
  const conflict = ref<SyncConflict | null>(null);

  let autoPushTimer: ReturnType<typeof setTimeout> | null = null;

  function cancelAutoPush() {
    if (autoPushTimer !== null) {
      clearTimeout(autoPushTimer);
      autoPushTimer = null;
    }
  }

  async function refreshLocalStores() {
    const watchlistStore = useWatchlistStore();
    const settingsStore = useSettingsStore();
    const strategyStore = useStrategyStore();
    await Promise.all([
      watchlistStore.fetchWatchlist(),
      settingsStore.fetchSettings(),
      strategyStore.fetchPositions(),
      strategyStore.fetchOverview(),
      strategyStore.fetchSignals(),
    ]);
    settingsStore.applyColorScheme(settingsStore.colorScheme);
  }

  async function applyResult(result: SyncResult) {
    if (result.status === 'conflict') {
      conflict.value = {
        localVersion: result.version,
        remoteVersion: result.remote_version ?? result.version,
        remoteUpdatedAt: result.remote_updated_at ?? null,
      };
      lastMessage.value = null;
      return;
    }

    conflict.value = null;
    version.value = result.version;
    if (result.last_sync_at) {
      lastSyncAt.value = result.last_sync_at;
    }

    if (result.status === 'pulled') {
      await refreshLocalStores();
      lastMessage.value = `已从云端拉取（版本 v${result.version}）`;
    } else if (result.status === 'pushed') {
      lastMessage.value = `已上传至云端（版本 v${result.version}）`;
    } else {
      lastMessage.value = `已是最新（版本 v${result.version}）`;
    }
  }

  async function fetchStatus() {
    try {
      const status = await invoke<SyncStatus>('sync_get_status');
      loggedIn.value = status.logged_in;
      serverUrl.value = status.server_url;
      username.value = status.username;
      version.value = status.version;
      autoSync.value = status.auto_sync;
      lastSyncAt.value = status.last_sync_at;
    } catch (e) {
      console.error('[sync] fetchStatus failed:', e);
    }
  }

  async function login(url: string, user: string, password: string): Promise<SyncResult | null> {
    syncing.value = true;
    error.value = null;
    lastMessage.value = null;
    try {
      const result = await invoke<SyncResult>('sync_login', {
        serverUrl: url,
        username: user,
        password,
      });
      await fetchStatus();
      await applyResult(result);
      return result;
    } catch (e) {
      error.value = String(e);
      return null;
    } finally {
      syncing.value = false;
    }
  }

  async function register(url: string, user: string, password: string): Promise<SyncResult | null> {
    syncing.value = true;
    error.value = null;
    lastMessage.value = null;
    try {
      const result = await invoke<SyncResult>('sync_register', {
        serverUrl: url,
        username: user,
        password,
      });
      await fetchStatus();
      await applyResult(result);
      return result;
    } catch (e) {
      error.value = String(e);
      return null;
    } finally {
      syncing.value = false;
    }
  }

  async function logout() {
    cancelAutoPush();
    syncing.value = true;
    error.value = null;
    lastMessage.value = null;
    try {
      await invoke('sync_logout');
      loggedIn.value = false;
      username.value = '';
      version.value = 0;
      lastSyncAt.value = null;
      conflict.value = null;
    } catch (e) {
      error.value = String(e);
    } finally {
      syncing.value = false;
    }
  }

  async function setAutoSync(enabled: boolean) {
    try {
      await invoke('sync_set_auto', { enabled });
      autoSync.value = enabled;
      if (!enabled) {
        cancelAutoPush();
      }
    } catch (e) {
      error.value = String(e);
    }
  }

  async function syncNow(options?: { preferPush?: boolean }): Promise<SyncResult | null> {
    if (!loggedIn.value || syncing.value) return null;
    cancelAutoPush();
    syncing.value = true;
    error.value = null;
    try {
      const result = await invoke<SyncResult>('sync_now', {
        preferPush: options?.preferPush ?? false,
      });
      await applyResult(result);
      return result;
    } catch (e) {
      error.value = String(e);
      return null;
    } finally {
      syncing.value = false;
    }
  }

  async function pullOverwrite(): Promise<SyncResult | null> {
    if (!loggedIn.value || syncing.value) return null;
    cancelAutoPush();
    syncing.value = true;
    error.value = null;
    try {
      const result = await invoke<SyncResult>('sync_pull_overwrite');
      await applyResult(result);
      return result;
    } catch (e) {
      error.value = String(e);
      return null;
    } finally {
      syncing.value = false;
    }
  }

  async function pushOverwrite(): Promise<SyncResult | null> {
    if (!loggedIn.value || syncing.value) return null;
    cancelAutoPush();
    syncing.value = true;
    error.value = null;
    try {
      const result = await invoke<SyncResult>('sync_push_overwrite');
      await applyResult(result);
      return result;
    } catch (e) {
      error.value = String(e);
      return null;
    } finally {
      syncing.value = false;
    }
  }

  /**
   * 3-second debounced auto-push triggered after local watchlist or syncable
   * setting mutations. No-op when logged out, auto-sync disabled, or syncing.
   */
  function scheduleAutoPush() {
    if (!loggedIn.value || !autoSync.value || syncing.value) return;
    cancelAutoPush();
    autoPushTimer = setTimeout(() => {
      autoPushTimer = null;
      if (!loggedIn.value || !autoSync.value || syncing.value) return;
      void syncNow({ preferPush: true });
    }, AUTO_PUSH_DEBOUNCE_MS);
  }

  return {
    loggedIn,
    serverUrl,
    username,
    version,
    autoSync,
    lastSyncAt,
    syncing,
    error,
    lastMessage,
    conflict,
    fetchStatus,
    login,
    register,
    logout,
    setAutoSync,
    syncNow,
    pullOverwrite,
    pushOverwrite,
    scheduleAutoPush,
    cancelAutoPush,
  };
});
