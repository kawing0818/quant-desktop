// src/utils/dailyKlineCache.ts
//
// 日 K 线共享缓存与在途请求去重（模块级）：
// - 分时图开启「最近均线」时只需历史收盘价，允许 30 分钟缓存，反复切股/悬停免重复 IPC；
// - 行情条悬停双图浮窗同时挂载「分时图 + 日 K 图」时，两侧在同一帧请求同一标的日 K，
//   共享同一条在途 Promise，只发一次 `get_kline` IPC；
// - K 线图重新加载仍总是发起新鲜请求（或复用此刻已在途的新鲜请求）以保证当日实时 K 线不滞后，
//   返回后顺带刷新共享缓存供分时图复用。
import { invoke } from '@tauri-apps/api/core';
import type { KLineData } from '@/types';

const DAILY_CACHE_TTL_MS = 30 * 60_000;
const DAILY_CACHE_MAX = 256;

const dailyBarsCache = new Map<string, { bars: KLineData[]; fetchedAt: number }>();
const dailyBarsInflight = new Map<string, Promise<KLineData[]>>();

function dailyCacheKey(datasource: string, market: string, code: string): string {
  return `${datasource}:${market}:${code}`;
}

/** 供单测在用例间清理共享日 K 缓存与在途表。 */
export function clearDailyKlineCache() {
  dailyBarsCache.clear();
  dailyBarsInflight.clear();
}

/** 删除单只标的的日 K 缓存（如跨交易日重拉）。 */
export function invalidateDailyKlineCache(datasource: string, market: string, code: string) {
  dailyBarsCache.delete(dailyCacheKey(datasource, market, code));
}

/** 同步读取未过期的日 K 缓存；未命中或已过期返回 null。 */
export function readFreshDailyKlineCache(
  datasource: string,
  market: string,
  code: string,
): KLineData[] | null {
  const key = dailyCacheKey(datasource, market, code);
  const entry = dailyBarsCache.get(key);
  if (!entry) return null;
  if (Date.now() - entry.fetchedAt > DAILY_CACHE_TTL_MS) {
    dailyBarsCache.delete(key);
    return null;
  }
  return entry.bars;
}

function storeDailyCache(key: string, bars: KLineData[]) {
  if (bars.length === 0) return;
  dailyBarsCache.set(key, { bars, fetchedAt: Date.now() });
  while (dailyBarsCache.size > DAILY_CACHE_MAX) {
    const oldest = dailyBarsCache.keys().next().value;
    if (oldest === undefined) break;
    dailyBarsCache.delete(oldest);
  }
}

/**
 * 发起或复用同一标的的在途日 K 请求（不读历史 TTL 缓存），用于 K 线图主加载：
 * - 若同一帧内分时图「最近均线」已发出同标的日 K 请求，直接复用其 Promise，零重复 IPC；
 * - 否则发起新鲜 `get_kline(period='daily')`（默认 200 根），完成后同步回填共享缓存。
 */
export function fetchDailyKlineFresh(
  datasource: string,
  code: string,
  market: string,
  count?: number,
): Promise<KLineData[]> {
  const key = dailyCacheKey(datasource, market, code);
  const validCount =
    typeof count === 'number' && Number.isFinite(count) && count > 0 && Number.isInteger(count)
      ? count
      : undefined;
  const inflightKey = validCount !== undefined ? `${key}:${validCount}` : key;
  const pending = dailyBarsInflight.get(inflightKey);
  if (pending) return pending;

  const payload: { code: string; market: string; period: 'daily'; count?: number } = {
    code,
    market,
    period: 'daily',
  };
  if (validCount !== undefined) {
    payload.count = validCount;
  }

  const req = invoke<KLineData[]>('get_kline', payload)
    .then((bars) => {
      const list = Array.isArray(bars) ? bars : [];
      storeDailyCache(key, list);
      return list;
    })
    .finally(() => {
      dailyBarsInflight.delete(inflightKey);
    });

  dailyBarsInflight.set(inflightKey, req);
  return req;
}

/**
 * 带 30 分钟缓存的日 K 获取（供分时图「最近均线」使用）：
 * 优先命中缓存 → 其次复用在途请求（含双图右侧日 K 发起的请求） → 最后发新请求。
 */
export function fetchDailyKlineCached(
  datasource: string,
  code: string,
  market: string,
  count?: number,
): Promise<KLineData[]> {
  const cached = readFreshDailyKlineCache(datasource, market, code);
  if (cached) return Promise.resolve(cached);
  return fetchDailyKlineFresh(datasource, code, market, count);
}
