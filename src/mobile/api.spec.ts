// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  ApiError,
  applyServerFromQuery,
  MobileApiClient,
  normalizeServerUrl,
  STORAGE_KEYS,
} from './api';
import { createVisibilityPoller } from './polling';

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('normalizeServerUrl & applyServerFromQuery', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('normalizes valid http/https URLs and strips trailing slashes', () => {
    expect(normalizeServerUrl('https://quant.example.com///')).toBe('https://quant.example.com');
    expect(normalizeServerUrl('  http://192.168.1.10:8080/api/  ')).toBe('http://192.168.1.10:8080/api');
    expect(normalizeServerUrl('javascript:alert(1)')).toBeNull();
    expect(normalizeServerUrl('not-a-url')).toBeNull();
    expect(normalizeServerUrl('')).toBeNull();
  });

  it('prefills and persists server URL from ?server= query parameter', () => {
    const resolved = applyServerFromQuery('?server=https%3A%2F%2Fmy.quant.io%2F&foo=1');
    expect(resolved).toBe('https://my.quant.io');
    expect(localStorage.getItem(STORAGE_KEYS.serverUrl)).toBe('https://my.quant.io');
  });

  it('ignores invalid ?server= query values without overwriting storage', () => {
    localStorage.setItem(STORAGE_KEYS.serverUrl, 'https://existing.example.com');
    expect(applyServerFromQuery('?server=ftp://bad.host')).toBeNull();
    expect(localStorage.getItem(STORAGE_KEYS.serverUrl)).toBe('https://existing.example.com');
  });
});

describe('MobileApiClient auth & 401 refresh retry', () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it('refreshes access token on 401 and retries original request once', async () => {
    localStorage.setItem(STORAGE_KEYS.accessToken, 'expired-access');
    localStorage.setItem(STORAGE_KEYS.refreshToken, 'valid-refresh');

    const calls: { url: string; auth: string | null }[] = [];
    const fetchMock = vi.fn<typeof fetch>(async (input, init) => {
      const url = String(input);
      const headers = new Headers(init?.headers);
      calls.push({ url, auth: headers.get('Authorization') });

      if (url.endsWith('/api/ticker/feed') && headers.get('Authorization') === 'Bearer expired-access') {
        return jsonResponse({ error: 'token expired' }, 401);
      }
      if (url.endsWith('/api/auth/refresh')) {
        const body = JSON.parse(String(init?.body)) as { refresh_token: string };
        expect(body.refresh_token).toBe('valid-refresh');
        return jsonResponse({
          access_token: 'fresh-access',
          refresh_token: 'fresh-refresh',
        });
      }
      if (url.endsWith('/api/ticker/feed') && headers.get('Authorization') === 'Bearer fresh-access') {
        return jsonResponse({
          session: 'MorningTrade',
          recommended_interval_ms: 2000,
          server_time: 1700000000,
          settings: {
            theme: 'dark',
            color_scheme: 'cn',
            ticker_chart_enabled: false,
            ticker_chart_style: 'axis',
            ticker_show_overview: true,
            ticker_show_turnover_delta: false,
            ticker_nearby_ma_mode: 'off',
            ticker_items_per_page: 2,
            ticker_rotate_seconds: 3,
          },
          items: [],
        });
      }
      return jsonResponse({ error: 'unexpected' }, 500);
    });

    const client = new MobileApiClient({
      fetchImpl: fetchMock,
      defaultServerUrl: 'https://api.example.com',
    });

    const feed = await client.fetchFeed();
    expect(feed.session).toBe('MorningTrade');
    expect(calls.map((c) => c.url)).toEqual([
      'https://api.example.com/api/ticker/feed',
      'https://api.example.com/api/auth/refresh',
      'https://api.example.com/api/ticker/feed',
    ]);
    expect(client.getAccessToken()).toBe('fresh-access');
    expect(client.getRefreshToken()).toBe('fresh-refresh');
    expect(localStorage.getItem(STORAGE_KEYS.accessToken)).toBe('fresh-access');
    expect(localStorage.getItem(STORAGE_KEYS.refreshToken)).toBe('fresh-refresh');
  });

  it('deduplicates concurrent 401 refreshes into a single refresh request', async () => {
    localStorage.setItem(STORAGE_KEYS.accessToken, 'old-token');
    localStorage.setItem(STORAGE_KEYS.refreshToken, 'r-token');

    let refreshCount = 0;
    const fetchMock = vi.fn<typeof fetch>(async (input, init) => {
      const url = String(input);
      const headers = new Headers(init?.headers);
      if (url.endsWith('/api/auth/refresh')) {
        refreshCount++;
        return jsonResponse({ access_token: 'new-token', refresh_token: 'new-r-token' });
      }
      if (headers.get('Authorization') === 'Bearer old-token') {
        return jsonResponse({ error: 'expired' }, 401);
      }
      return jsonResponse([]);
    });

    const client = new MobileApiClient({
      fetchImpl: fetchMock,
      defaultServerUrl: 'https://api.example.com',
    });

    const [a, b] = await Promise.all([
      client.fetchSparkline('sh600519', 'CN'),
      client.fetchSparkline('sz000001', 'CN'),
    ]);
    expect(a).toEqual([]);
    expect(b).toEqual([]);
    expect(refreshCount).toBe(1);
  });

  it('clears tokens and triggers onAuthLost when refresh fails', async () => {
    localStorage.setItem(STORAGE_KEYS.accessToken, 'expired-access');
    localStorage.setItem(STORAGE_KEYS.refreshToken, 'revoked-refresh');

    const fetchMock = vi.fn<typeof fetch>(async (input) => {
      const url = String(input);
      if (url.endsWith('/api/auth/refresh')) {
        return jsonResponse({ error: 'invalid refresh token' }, 401);
      }
      return jsonResponse({ error: 'unauthorized' }, 401);
    });

    const client = new MobileApiClient({
      fetchImpl: fetchMock,
      defaultServerUrl: 'https://api.example.com',
    });
    const onAuthLost = vi.fn();
    client.onAuthLost(onAuthLost);

    await expect(client.fetchFeed()).rejects.toBeInstanceOf(ApiError);
    expect(onAuthLost).toHaveBeenCalledTimes(1);
    expect(client.isAuthenticated()).toBe(false);
    expect(localStorage.getItem(STORAGE_KEYS.accessToken)).toBeNull();
    expect(localStorage.getItem(STORAGE_KEYS.refreshToken)).toBeNull();
  });
});

describe('createVisibilityPoller', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'visible',
    });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  function setVisibility(state: DocumentVisibilityState): void {
    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: state,
    });
    document.dispatchEvent(new Event('visibilitychange'));
  }

  it('pauses polling when document becomes hidden and immediately refreshes when visible again', async () => {
    const onTick = vi.fn();
    const poller = createVisibilityPoller({ intervalMs: 2000, onTick });

    poller.start();
    await Promise.resolve();
    expect(onTick).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(2000);
    expect(onTick).toHaveBeenCalledTimes(2);

    // Background / lock screen
    setVisibility('hidden');
    await vi.advanceTimersByTimeAsync(10_000);
    expect(onTick).toHaveBeenCalledTimes(2);

    // Foreground again: immediate refresh + resume interval
    setVisibility('visible');
    await Promise.resolve();
    expect(onTick).toHaveBeenCalledTimes(3);

    await vi.advanceTimersByTimeAsync(2000);
    expect(onTick).toHaveBeenCalledTimes(4);

    poller.stop();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(onTick).toHaveBeenCalledTimes(4);
  });

  it('dynamically updates polling interval via setIntervalMs', async () => {
    const onTick = vi.fn();
    const poller = createVisibilityPoller({ intervalMs: 2000, onTick });

    poller.start();
    await Promise.resolve();
    expect(onTick).toHaveBeenCalledTimes(1);

    poller.setIntervalMs(5000);
    await vi.advanceTimersByTimeAsync(4000);
    expect(onTick).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(1000);
    expect(onTick).toHaveBeenCalledTimes(2);

    poller.stop();
  });
});
