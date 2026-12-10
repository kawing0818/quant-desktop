import { describe, expect, it } from 'vitest';
import type { IndexQuote, Quote, WatchItem } from '@/types';
import { buildTickerEntries } from './tickerItems';

const sampleIndices: IndexQuote[] = [
  { code: 's_sh000001', name: '上证指数', price: 3380.5, change: 20.5, change_pct: 0.61, volume: 100, turnover: 1000 },
  { code: 's_sz399001', name: '深证成指', price: 10850.2, change: -50.2, change_pct: -0.46, volume: 200, turnover: 2000 },
  { code: 's_sz399006', name: '创业板指', price: 2210.0, change: 10.0, change_pct: 0.45, volume: 300, turnover: 3000 },
];

const sampleWatchlist: WatchItem[] = [
  { id: 1, code: 'sh600519', market: 'CN', name: '贵州茅台', added_at: '', ticker_enabled: true, ticker_order: 0 },
  { id: 2, code: 'sz300750', market: 'CN', name: '宁德时代', added_at: '', ticker_enabled: true, ticker_order: 1 },
];

const quoteMap = new Map<string, Quote>([
  [
    'CN:sh600519',
    {
      code: 'sh600519',
      market: 'CN',
      name: '贵州茅台',
      price: 1500,
      change: 15,
      change_pct: 1.01,
      open: 1490,
      high: 1510,
      low: 1485,
      volume: 1000,
      turnover: 1500000,
      turnover_rate: 0.5,
      timestamp: 1_700_000_000,
    },
  ],
]);

describe('buildTickerEntries', () => {
  it('关闭显示指数时只输出自选股', () => {
    const entries = buildTickerEntries({
      showIndices: false,
      indexCodes: ['s_sh000001', 's_sz399001'],
      indices: sampleIndices,
      watchlistItems: sampleWatchlist,
      getQuote: (code, market = 'CN') => quoteMap.get(`${market}:${code}`),
    });

    expect(entries.map((e) => e.code)).toEqual(['sh600519', 'sz300750']);
    expect(entries.every((e) => e.kind === 'stock')).toBe(true);
    expect(entries[0].prevClose).toBe(1485);
    expect(entries[0].quoteTime).toBe(1_700_000_000);
    expect(entries[1].price).toBeNull();
  });

  it('开启显示指数时按主界面 indexCodes 顺序排在自选股之前', () => {
    const entries = buildTickerEntries({
      showIndices: true,
      indexCodes: ['s_sz399006', 's_sh000001'],
      indices: sampleIndices,
      indicesQuoteTime: 1_700_000_123,
      watchlistItems: sampleWatchlist,
      getQuote: (code, market = 'CN') => quoteMap.get(`${market}:${code}`),
    });

    expect(entries.map((e) => `${e.kind}:${e.code}`)).toEqual([
      'index:s_sz399006',
      'index:s_sh000001',
      'stock:sh600519',
      'stock:sz300750',
    ]);
    expect(entries[0].prevClose).toBe(2200);
    expect(entries[0].quoteTime).toBe(1_700_000_123);
  });

  it('自选股里同时加了已显示的指数时按规范代码去重（指数项优先）', () => {
    const watchlistWithIndex: WatchItem[] = [
      { id: 1, code: 'sh000001', market: 'CN', name: '上证指数', added_at: '', ticker_enabled: true, ticker_order: 0 },
      ...sampleWatchlist,
    ];
    const entries = buildTickerEntries({
      showIndices: true,
      indexCodes: ['s_sh000001'],
      indices: sampleIndices,
      watchlistItems: watchlistWithIndex,
      getQuote: (code, market = 'CN') => quoteMap.get(`${market}:${code}`),
    });

    expect(entries.map((e) => `${e.kind}:${e.code}`)).toEqual([
      'index:s_sh000001',
      'stock:sh600519',
      'stock:sz300750',
    ]);
  });
});
