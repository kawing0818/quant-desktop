import type { MinuteData } from '@/types';
import { mobileApi } from './api';
import type { MarketSession } from './types';

interface CacheEntry {
  data: MinuteData[];
  fetchedAt: number;
  failedUntil: number;
}

const cache = new Map<string, CacheEntry>();
const inFlight = new Map<string, Promise<MinuteData[] | null>>();

const TTL_TRADING_MS = 30_000;
const TTL_CLOSED_MS = 120_000;
const RETRY_BACKOFF_MS = 15_000;

function cacheKey(code: string, market: string): string {
  return `${market}:${code}`;
}

export function getCachedSparkline(code: string, market: string): MinuteData[] | null {
  return cache.get(cacheKey(code, market))?.data ?? null;
}

export function clearSparklineCache(): void {
  cache.clear();
  inFlight.clear();
}

export async function loadSparkline(
  code: string,
  market: string,
  session: MarketSession,
): Promise<MinuteData[] | null> {
  const key = cacheKey(code, market);
  const now = Date.now();
  const ttl = session === 'MorningTrade' || session === 'AfternoonTrade'
    ? TTL_TRADING_MS
    : TTL_CLOSED_MS;

  const existing = cache.get(key);
  if (existing) {
    if (existing.data.length > 0 && now - existing.fetchedAt < ttl) {
      return existing.data;
    }
    if (existing.failedUntil > now) {
      return existing.data.length > 0 ? existing.data : null;
    }
  }

  const pending = inFlight.get(key);
  if (pending) return pending;

  const req = mobileApi
    .fetchSparkline(code, market)
    .then((bars) => {
      cache.set(key, {
        data: bars,
        fetchedAt: Date.now(),
        failedUntil: 0,
      });
      return bars;
    })
    .catch(() => {
      cache.set(key, {
        data: existing?.data ?? [],
        fetchedAt: existing?.fetchedAt ?? 0,
        failedUntil: Date.now() + RETRY_BACKOFF_MS,
      });
      return existing?.data ?? null;
    })
    .finally(() => {
      inFlight.delete(key);
    });

  inFlight.set(key, req);
  return req;
}
