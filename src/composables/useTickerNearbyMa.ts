// src/composables/useTickerNearbyMa.ts — 行情条每行最近日线均线及渐进警示
//
// 与 useTickerTurnoverDelta / useTickerSparkline 一致：缓存、在途标记与节流时间戳
// 放模块作用域，避免 3s 翻页导致重复拉取；历史日 K 全天不变，按 30 分钟缓存，
// 每 2s 行情推送实时价时在本地零网络开销重算均线与警示强度。
import { ref, watch, type Ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { KLineData } from '@/types';
import type { TickerEntry } from '@/utils/tickerItems';
import type { TickerNearbyMaMode } from '@/utils/prefs';
import { beijingNow, sessionKeyOf } from '@/utils/minuteBars';
import {
  computeDailyMAs,
  DAILY_MA_PERIODS,
  evaluateMaProximity,
  extractPriorDailyCloses,
  isIndexSymbol,
  selectClosestMa,
  trimPriorClosesForQuote,
  type MaProximityInfo,
} from '@/utils/nearbyMa';

const CACHE_TTL_MS = 30 * 60_000;
const REQUEST_MIN_INTERVAL_MS = 15_000;
const CACHE_MAX = 256;
const MAX_CONCURRENCY = 4;

interface CacheEntry {
  bars: KLineData[];
  fetchedAt: number;
  priorDay?: string;
  priorCloses?: number[];
}

const cache = ref<Map<string, CacheEntry>>(new Map());
const lastAttempt = new Map<string, number>();
const inFlight = new Set<string>();

/** 供单测在用例间清理缓存 */
export function clearTickerNearbyMaCache() {
  cache.value = new Map();
  lastAttempt.clear();
  inFlight.clear();
}

function cacheKey(datasource: string, market: string, code: string): string {
  return `${datasource}:${market}:${code}`;
}

export function useTickerNearbyMa(options: {
  mode: Ref<TickerNearbyMaMode>;
  threshold: Ref<number>;
  datasource: Ref<string>;
  visibleItems: Ref<TickerEntry[]>;
}) {
  async function fetchVisible(checkWindow = false) {
    if (options.mode.value === 'off') return;
    if (checkWindow) {
      try {
        const visible = await getCurrentWindow().isVisible();
        if (!visible) return;
      } catch {
        // 测试或窗口句柄不可用时继续
      }
    }

    const ds = options.datasource.value || 'tencent';
    const now = Date.now();
    const toFetch: Array<{ code: string; market: string; key: string }> = [];
    const seen = new Set<string>();

    for (const item of options.visibleItems.value) {
      // 指数不在行情条展示均线警示，直接跳过日 K 拉取以减少网络开销
      if (isIndexSymbol(item.code, item.kind)) continue;
      const key = cacheKey(ds, item.market, item.code);
      if (seen.has(key) || inFlight.has(key)) continue;
      seen.add(key);

      const cached = cache.value.get(key);
      if (cached && now - cached.fetchedAt < CACHE_TTL_MS) continue;

      const prevAttempt = lastAttempt.get(key) ?? 0;
      if (now - prevAttempt < REQUEST_MIN_INTERVAL_MS) continue;

      toFetch.push({ code: item.code, market: item.market, key });
    }

    if (toFetch.length === 0) return;

    for (const req of toFetch) {
      lastAttempt.set(req.key, now);
      inFlight.add(req.key);
    }

    let cursor = 0;
    const worker = async () => {
      while (cursor < toFetch.length) {
        const req = toFetch[cursor++];
        try {
          const bars = await invoke<KLineData[]>('get_kline', {
            code: req.code,
            market: req.market,
            period: 'daily',
            count: 150,
          });
          if (Array.isArray(bars) && bars.length > 0) {
            const next = new Map(cache.value);
            next.set(req.key, { bars, fetchedAt: Date.now() });
            while (next.size > CACHE_MAX) {
              const oldest = next.keys().next().value;
              if (oldest === undefined) break;
              next.delete(oldest);
            }
            cache.value = next;
          }
        } catch (e) {
          console.warn('[useTickerNearbyMa] daily kline fetch failed:', req.code, e);
        } finally {
          inFlight.delete(req.key);
        }
      }
    };

    const workers = Array.from(
      { length: Math.min(MAX_CONCURRENCY, toFetch.length) },
      () => worker(),
    );
    await Promise.all(workers);
  }

  // 键按代码排序：实时重排只改顺序、不改集合，避免同一批日 K 被反复判定成「换了一批」。
  watch(
    [
      options.mode,
      options.datasource,
      () => options.visibleItems.value.map((i) => `${i.market}:${i.code}`).sort().join(','),
    ],
    ([mode]) => {
      if (mode !== 'off') {
        void fetchVisible(false);
      }
    },
    { immediate: true },
  );

  /**
   * 获取指定行情条标的的「最近日线均线 + 两级警示信息」。
   * 根据当前显示模式过滤：
   * - `off`：始终返回 null
   * - `nearby`：仅当距离 <= 阈值（`withinThreshold`）时返回
   * - `always`：只要有日 K 均线就返回（常规 L1 虚线边，触线 L2 粗实线边）
   */
  function getNearbyMa(item: TickerEntry): MaProximityInfo | null {
    const mode = options.mode.value;
    if (mode === 'off') return null;
    if (isIndexSymbol(item.code, item.kind)) return null;
    if (item.price === null || !Number.isFinite(item.price) || item.price <= 0) return null;

    const ds = options.datasource.value || 'tencent';
    const entry = cache.value.get(cacheKey(ds, item.market, item.code));
    if (!entry || entry.bars.length === 0) return null;

    const todayBeijing = sessionKeyOf(beijingNow());
    if (entry.priorDay !== todayBeijing || !entry.priorCloses) {
      entry.priorDay = todayBeijing;
      entry.priorCloses = extractPriorDailyCloses(entry.bars, todayBeijing);
    }
    const priorCloses = trimPriorClosesForQuote(entry.priorCloses, item.prevClose);
    const levels = computeDailyMAs(priorCloses, item.price, DAILY_MA_PERIODS);
    const closest = selectClosestMa(levels, item.price);
    if (!closest) return null;

    const info = evaluateMaProximity(closest, item.price, options.threshold.value);
    if (mode === 'nearby' && !info.withinThreshold) return null;
    return info;
  }

  return {
    getNearbyMa,
  };
}
