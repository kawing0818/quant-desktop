// src/utils/tickerItems.ts — 行情条条目组装（顶部固定指数 + 当前分组自选股）
//
// 指数与自选股分两区展示：指数按主界面 `indexCodes` 顺序固定在顶部，
// 自选股按当前选中分组的组内顺序展示。开启固定指数时，若当前分组里恰好
// 也加了同一只指数，按去除 `s_` 前缀后的规范代码去重（固定指数优先），
// 避免上下两区重复出现同一标的。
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

export interface BuildTickerIndexEntriesInput {
  showIndices: boolean;
  indexCodes: readonly string[];
  indices: readonly IndexQuote[];
  /** 最近一次实时收到 `indices-updated` 事件的 Unix 秒；0 表示尚无实时推送 */
  indicesQuoteTime?: number;
}

export interface BuildTickerStockEntriesInput {
  watchlistItems: readonly WatchItem[];
  getQuote: (code: string, market?: string) => Quote | undefined;
  /** 已固定展示的指数代码集合；用于避免同一指数在自选区重复出现 */
  excludeIndexCodes?: readonly string[];
}

export function buildTickerIndexEntries(input: BuildTickerIndexEntriesInput): TickerEntry[] {
  if (!input.showIndices) return [];
  const byCode = new Map(input.indices.map((idx) => [idx.code, idx]));
  const idxTime =
    input.indicesQuoteTime && input.indicesQuoteTime > 0
      ? input.indicesQuoteTime
      : undefined;

  const entries: TickerEntry[] = [];
  for (const code of input.indexCodes) {
    const idx = byCode.get(code);
    if (!idx) continue;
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
  return entries;
}

export function buildTickerStockEntries(input: BuildTickerStockEntriesInput): TickerEntry[] {
  const excluded = new Set(
    (input.excludeIndexCodes ?? []).map((code) => formatIndexCode(code)),
  );
  const entries: TickerEntry[] = [];

  for (const item of input.watchlistItems) {
    if (excluded.has(formatIndexCode(item.code))) continue;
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

const INDEX_SHORT_NAMES: Record<string, string> = {
  上证指数: '沪', 深证成指: '深', 创业板指: '创', 科创50: '科', 科创100: '科百',
  中证500: '500', 科创综指: '科综', 上证50: '沪50', 沪深300: '300',
  中证1000: '千', 中证800: '800', 北证50: '北', 深证综指: '深综',
  中小100: '中小', 中证A500: 'A500', 深证100: '深百',
};

export function shortIndexName(name: string): string {
  return INDEX_SHORT_NAMES[name] ?? name.slice(0, 2);
}
