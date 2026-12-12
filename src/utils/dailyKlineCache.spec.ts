import { beforeEach, describe, expect, it, vi } from 'vitest';

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));

import {
  clearDailyKlineCache,
  fetchDailyKlineCached,
  fetchDailyKlineFresh,
  invalidateDailyKlineCache,
  readFreshDailyKlineCache,
} from './dailyKlineCache';

const SAMPLE = [
  { date: '2026-12-09', open: 10, high: 11, low: 9.5, close: 10.5, volume: 1000, turnover: 10000 },
  { date: '2026-12-10', open: 10.5, high: 11.2, low: 10.2, close: 11, volume: 1200, turnover: 13000 },
];

describe('dailyKlineCache 共享日 K 缓存与在途去重', () => {
  beforeEach(() => {
    clearDailyKlineCache();
    invokeMock.mockReset();
  });

  it('双图同帧发起「最近均线缓存请求」与「日 K 新鲜请求」时只触发一次 IPC', async () => {
    let resolveReq!: (bars: typeof SAMPLE) => void;
    invokeMock.mockImplementation(
      () => new Promise((resolve) => { resolveReq = resolve; }),
    );

    const pMa = fetchDailyKlineCached('tencent', 'sh600519', 'CN');
    const pChart = fetchDailyKlineFresh('tencent', 'sh600519', 'CN');

    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock).toHaveBeenCalledWith('get_kline', {
      code: 'sh600519',
      market: 'CN',
      period: 'daily',
    });

    resolveReq(SAMPLE);
    const [r1, r2] = await Promise.all([pMa, pChart]);
    expect(r1).toEqual(SAMPLE);
    expect(r2).toEqual(SAMPLE);
    expect(readFreshDailyKlineCache('tencent', 'CN', 'sh600519')).toEqual(SAMPLE);
  });

  it('日 K 图先发起请求时，分时图均线请求直接复用同一在途 Promise', async () => {
    let resolveReq!: (bars: typeof SAMPLE) => void;
    invokeMock.mockImplementation(
      () => new Promise((resolve) => { resolveReq = resolve; }),
    );

    const pChart = fetchDailyKlineFresh('tencent', 'sh600519', 'CN');
    const pMa = fetchDailyKlineCached('tencent', 'sh600519', 'CN');

    expect(invokeMock).toHaveBeenCalledTimes(1);
    resolveReq(SAMPLE);
    expect(await pChart).toEqual(SAMPLE);
    expect(await pMa).toEqual(SAMPLE);
  });

  it('cached 命中 30 分钟缓存免 IPC；fresh 始终拉最新日 K 并回写缓存', async () => {
    invokeMock.mockResolvedValueOnce(SAMPLE);
    await fetchDailyKlineCached('tencent', 'sh600519', 'CN');
    expect(invokeMock).toHaveBeenCalledTimes(1);

    // 再次走 cached：零 IPC
    const hit = await fetchDailyKlineCached('tencent', 'sh600519', 'CN');
    expect(hit).toEqual(SAMPLE);
    expect(invokeMock).toHaveBeenCalledTimes(1);

    // K 线图重新加载走 fresh：拿到最新一根并刷新缓存
    const updated = [...SAMPLE, { ...SAMPLE[1], date: '2026-12-11', close: 11.5 }];
    invokeMock.mockResolvedValueOnce(updated);
    const fresh = await fetchDailyKlineFresh('tencent', 'sh600519', 'CN');
    expect(fresh).toEqual(updated);
    expect(invokeMock).toHaveBeenCalledTimes(2);
    expect(readFreshDailyKlineCache('tencent', 'CN', 'sh600519')).toEqual(updated);

    invalidateDailyKlineCache('tencent', 'CN', 'sh600519');
    expect(readFreshDailyKlineCache('tencent', 'CN', 'sh600519')).toBeNull();
  });
});
