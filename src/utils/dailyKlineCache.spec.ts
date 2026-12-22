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

  it('传正整数 count 时携带 count 且与默认在途请求隔离；非法 count 保持无 count 载荷', async () => {
    let resolveDefault!: (bars: typeof SAMPLE) => void;
    let resolveLong!: (bars: typeof SAMPLE) => void;
    invokeMock.mockImplementation((_cmd: string, args: { count?: number }) => {
      if (args.count === 750) {
        return new Promise((resolve) => { resolveLong = resolve; });
      }
      return new Promise((resolve) => { resolveDefault = resolve; });
    });

    const pDefault = fetchDailyKlineFresh('tencent', 'sh600519', 'CN');
    const pLong = fetchDailyKlineFresh('tencent', 'sh600519', 'CN', 750);
    // 相同 count 复用同一条长请求
    const pLongDup = fetchDailyKlineFresh('tencent', 'sh600519', 'CN', 750);
    // 非法 count 回退默认键并复用默认在途请求
    const pInvalid = fetchDailyKlineFresh('tencent', 'sh600519', 'CN', 0);
    const pFloat = fetchDailyKlineFresh('tencent', 'sh600519', 'CN', 750.5);

    expect(invokeMock).toHaveBeenCalledTimes(2);
    expect(invokeMock).toHaveBeenNthCalledWith(1, 'get_kline', {
      code: 'sh600519',
      market: 'CN',
      period: 'daily',
    });
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'get_kline', {
      code: 'sh600519',
      market: 'CN',
      period: 'daily',
      count: 750,
    });

    const longBars = [
      { ...SAMPLE[0], date: '2024-06-03' },
      ...SAMPLE,
    ];
    resolveDefault(SAMPLE);
    resolveLong(longBars);

    expect(await pDefault).toEqual(SAMPLE);
    expect(await pInvalid).toEqual(SAMPLE);
    expect(await pFloat).toEqual(SAMPLE);
    expect(await pLong).toEqual(longBars);
    expect(await pLongDup).toEqual(longBars);
    expect(readFreshDailyKlineCache('tencent', 'CN', 'sh600519')).toEqual(longBars);
  });
});
