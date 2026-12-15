import { describe, expect, it } from 'vitest';
import { computeFixedStockListHeight } from './tickerScroll';

describe('computeFixedStockListHeight', () => {
  it('纯紧凑模式下按设定条数给出稳定固定高度', () => {
    expect(
      computeFixedStockListHeight({
        rows: 1,
        showChart: false,
        nearbyMaMode: 'off',
        signalMode: 'off',
      }),
    ).toBe(18);
    expect(
      computeFixedStockListHeight({
        rows: 4,
        showChart: false,
        nearbyMaMode: 'off',
        signalMode: 'off',
      }),
    ).toBe(72);
  });

  it('开启迷你分时图、均线警示与买卖点信号时自动按档位抬高，保持单调递增', () => {
    const base = computeFixedStockListHeight({
      rows: 4,
      showChart: false,
      nearbyMaMode: 'off',
      signalMode: 'off',
    })!;
    const withChart = computeFixedStockListHeight({
      rows: 4,
      showChart: true,
      nearbyMaMode: 'off',
      signalMode: 'off',
    })!;
    const withNearbyMa = computeFixedStockListHeight({
      rows: 4,
      showChart: false,
      nearbyMaMode: 'nearby',
      signalMode: 'off',
    })!;
    const withAlwaysMa = computeFixedStockListHeight({
      rows: 4,
      showChart: false,
      nearbyMaMode: 'always',
      signalMode: 'off',
    })!;
    const withAlwaysMaAndActiveSignal = computeFixedStockListHeight({
      rows: 4,
      showChart: false,
      nearbyMaMode: 'always',
      signalMode: 'active',
    })!;
    const withAlwaysMaAndAlwaysSignal = computeFixedStockListHeight({
      rows: 4,
      showChart: false,
      nearbyMaMode: 'always',
      signalMode: 'always',
    })!;

    expect(withChart).toBe(148);
    expect(withNearbyMa).toBe(124);
    expect(withAlwaysMa).toBe(169);
    expect(withAlwaysMaAndActiveSignal).toBe(209);
    expect(withAlwaysMaAndAlwaysSignal).toBe(233);

    expect(withChart).toBeGreaterThan(base);
    expect(withNearbyMa).toBeGreaterThan(base);
    expect(withAlwaysMa).toBeGreaterThan(withNearbyMa);
    expect(withAlwaysMaAndActiveSignal).toBeGreaterThan(withAlwaysMa);
    expect(withAlwaysMaAndAlwaysSignal).toBeGreaterThan(withAlwaysMaAndActiveSignal);
  });

  it('非法或非正条数返回 null', () => {
    expect(
      computeFixedStockListHeight({
        rows: 0,
        showChart: false,
        nearbyMaMode: 'off',
        signalMode: 'off',
      }),
    ).toBeNull();
    expect(
      computeFixedStockListHeight({
        rows: -2,
        showChart: true,
        nearbyMaMode: 'always',
        signalMode: 'always',
      }),
    ).toBeNull();
    expect(
      computeFixedStockListHeight({
        rows: Number.NaN,
        showChart: false,
        nearbyMaMode: 'off',
        signalMode: 'off',
      }),
    ).toBeNull();
  });
});
