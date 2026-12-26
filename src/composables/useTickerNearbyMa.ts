// src/composables/useTickerNearbyMa.ts — 行情条每行最近日线均线及渐进警示
//
// 复用共享日 K 缓存 `dailyKlineCache`（30 分钟 TTL + 在途去重），避免与悬停详情双图重复发 IPC；
// 每 2s 行情推送实时价时在本地零网络开销重算均线与警示强度。
import { ref, watch, type Ref } from 'vue';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { KLineData } from '@/types';
import type { TickerEntry } from '@/utils/tickerItems';
import type { TickerNearbyMaMode } from '@/utils/prefs';
import { beijingNow, sessionKeyOf } from '@/utils/minuteBars';
import {
  clearDailyKlineCache,
  fetchDailyKlineCached,
  readFreshDailyKlineCache,
} from '@/utils/dailyKlineCache';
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

const REQUEST_MIN_INTERVAL_MS = 15_000;
const MAX_CONCURRENCY = 4;

const cacheVersion = ref(0);
const lastAttempt = new Map<string, number>();
const priorClosesMemo = new WeakMap<KLineData[], { day: string; closes: number[] }>();

/** 供单测在用例间清理缓存 */
export function clearTickerNearbyMaCache() {
  clearDailyKlineCache();
  lastAttempt.clear();
  cacheVersion.value++;
}

function attemptKey(datasource: string, market: string, code: string): string {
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
      if (isIndexSymbol(item.code, item.kind)) continue;
      const key = attemptKey(ds, item.market, item.code);
      if (seen.has(key)) continue;
      seen.add(key);

      if (readFreshDailyKlineCache(ds, item.market, item.code)) continue;
      if (now - (lastAttempt.get(key) ?? 0) < REQUEST_MIN_INTERVAL_MS) continue;

      toFetch.push({ code: item.code, market: item.market, key });
    }

    if (toFetch.length === 0) return;
    for (const req of toFetch) lastAttempt.set(req.key, now);

    let cursor = 0;
    const worker = async () => {
      while (cursor < toFetch.length) {
        const req = toFetch[cursor++];
        try {
          const bars = await fetchDailyKlineCached(ds, req.code, req.market, 150);
          if (bars.length > 0) cacheVersion.value++;
        } catch (e) {
          console.warn('[useTickerNearbyMa] daily kline fetch failed:', req.code, e);
        }
      }
    };

    await Promise.all(
      Array.from({ length: Math.min(MAX_CONCURRENCY, toFetch.length) }, () => worker()),
    );
  }

  // 键按代码排序：实时重排只改顺序、不改集合，避免同一批日 K 被反复判定成「换了一批」。
  watch(
    [
      options.mode,
      options.datasource,
      () => options.visibleItems.value.map((i) => `${i.market}:${i.code}`).sort().join(','),
    ],
    ([mode]) => {
      if (mode !== 'off') void fetchVisible(false);
    },
    { immediate: true },
  );

  function getNearbyMa(item: TickerEntry): MaProximityInfo | null {
    // 订阅缓存版本，数据落盘后触发调用方 computed/渲染重算
    void cacheVersion.value;
    const mode = options.mode.value;
    if (mode === 'off' || isIndexSymbol(item.code, item.kind)) return null;
    if (item.price === null || !Number.isFinite(item.price) || item.price <= 0) return null;

    const ds = options.datasource.value || 'tencent';
    const bars = readFreshDailyKlineCache(ds, item.market, item.code);
    if (!bars || bars.length === 0) return null;

    const todayBeijing = sessionKeyOf(beijingNow());
    let memo = priorClosesMemo.get(bars);
    if (!memo || memo.day !== todayBeijing) {
      memo = { day: todayBeijing, closes: extractPriorDailyCloses(bars, todayBeijing) };
      priorClosesMemo.set(bars, memo);
    }
    const priorCloses = trimPriorClosesForQuote(memo.closes, item.prevClose);
    const levels = computeDailyMAs(priorCloses, item.price, DAILY_MA_PERIODS);
    const closest = selectClosestMa(levels, item.price);
    if (!closest) return null;

    const info = evaluateMaProximity(closest, item.price, options.threshold.value);
    return mode === 'nearby' && !info.withinThreshold ? null : info;
  }

  return { getNearbyMa };
}
