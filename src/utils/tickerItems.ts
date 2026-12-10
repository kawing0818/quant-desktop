// src/utils/tickerItems.ts — 行情条轮播列表组装（主界面指数 + 自选股）
//
// 拆成纯函数方便单测：指数按主界面 `indexCodes` 顺序排在自选股前面，
// 与自选股共享同一轮播队列；若用户恰好把某只指数也加进了自选，按去除 `s_`
// 前缀后的规范代码去重（指数项优先），避免同一屏出现两行相同标的。
import type { IndexQuote, Quote, WatchItem } from '@/types';
import { formatIndexCode } from './format';

export interface TickerEntry {
  /** Vue v-for 唯一键（区分指数与个股，避免同号冲突） */
  key: string;
  kind: 'index' | 'stock';
  code: string;
  market: string;
  name: string;
  price: number | null;
  change: number | null;
  changePct: number | null;
  /** 分时线用它判断报价是不是当天的（Unix 秒） */
  quoteTime?: number;
  /** 分时图数据里没有上一交易日时的兜底昨收 */
  prevClose?: number;
}

export interface BuildTickerEntriesInput {
  showIndices: boolean;
  indexCodes: readonly string[];
  indices: readonly IndexQuote[];
  /** 最近一次实时收到 `indices-updated` 事件的 Unix 秒；0 表示尚无实时推送 */
  indicesQuoteTime?: number;
  watchlistItems: readonly WatchItem[];
  getQuote: (code: string, market?: string) => Quote | undefined;
}

export function buildTickerEntries(input: BuildTickerEntriesInput): TickerEntry[] {
  const entries: TickerEntry[] = [];
  const seenNormalized = new Set<string>();

  if (input.showIndices) {
    const byCode = new Map(input.indices.map((idx) => [idx.code, idx]));
    const idxTime =
      input.indicesQuoteTime && input.indicesQuoteTime > 0
        ? input.indicesQuoteTime
        : undefined;
    for (const code of input.indexCodes) {
      const idx = byCode.get(code);
      if (!idx) continue;
      seenNormalized.add(formatIndexCode(idx.code));
      entries.push({
        key: `index:${idx.code}`,
        kind: 'index',
        code: idx.code,
        market: 'CN',
        name: idx.name,
        price: idx.price,
        change: idx.change,
        changePct: idx.change_pct,
        quoteTime: idxTime,
        prevClose: idx.price - idx.change,
      });
    }
  }

  for (const item of input.watchlistItems) {
    if (seenNormalized.has(formatIndexCode(item.code))) continue;
    const q = input.getQuote(item.code, item.market);
    entries.push({
      key: `stock:${item.market}:${item.code}`,
      kind: 'stock',
      code: item.code,
      market: item.market,
      name: item.name,
      price: q?.price ?? null,
      change: q?.change ?? null,
      changePct: q?.change_pct ?? null,
      quoteTime: q?.timestamp,
      prevClose: q ? q.price - q.change : undefined,
    });
  }

  return entries;
}
