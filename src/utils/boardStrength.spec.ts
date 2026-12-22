import { describe, expect, it } from 'vitest';
import type { BenchmarkIntradayCurve } from '@/types';
import {
  alignIndependentMarketCurve,
  benchmarkForRadar,
  formatSignedExcess,
  formatSignedPct,
} from './boardStrength';

describe('boardStrength retained helpers', () => {
  it('formats signed percentages consistently', () => {
    expect(formatSignedPct(1.524)).toBe('+1.52%');
    expect(formatSignedPct(-0.831)).toBe('-0.83%');
    expect(formatSignedPct(-0.0001)).toBe('0.00%');
    expect(formatSignedPct(0)).toBe('0.00%');
    expect(formatSignedPct(null)).toBe('--');
    expect(formatSignedExcess(2.3, 1)).toBe('+2.3%');
  });

  it('maps per-board benchmarks (including STAR & ChiNext ETFs) identically to Rust', () => {
    expect(benchmarkForRadar('sz300750')).toBe('sz399006');
    expect(benchmarkForRadar('sz159915')).toBe('sz399006');
    expect(benchmarkForRadar('sz159949')).toBe('sz399006');
    expect(benchmarkForRadar('sz159977')).toBe('sz399006');
    expect(benchmarkForRadar('sz159952')).toBe('sz399006');
    expect(benchmarkForRadar('sh688981')).toBe('sh000688');
    expect(benchmarkForRadar('sh588000')).toBe('sh000688');
    expect(benchmarkForRadar('bj920185')).toBe('bj899050');
    expect(benchmarkForRadar('sh600519')).toBe('sh000001');
    expect(benchmarkForRadar('sh510300')).toBe('sh000001');
    expect(benchmarkForRadar('s_sh600519')).toBe('sh000001');
  });

  it('aligns intraday market curve with independent amplitude scaling centered at prevClose', () => {
    const prevDay = new Date(2026, 11, 21, 15, 0).getTime();
    const b0 = new Date(2026, 11, 22, 9, 30).getTime();
    const b1 = new Date(2026, 11, 22, 9, 31).getTime();
    const b2 = new Date(2026, 11, 22, 9, 32).getTime();
    const b3 = new Date(2026, 11, 22, 9, 33).getTime();
    const b4 = new Date(2026, 11, 22, 9, 35).getTime();

    const curve: BenchmarkIntradayCurve = {
      id: 'sh000001_leading',
      name: '上证领先',
      date: '2026-12-22',
      pre_close: 3400,
      points: [
        ['2026-12-22 09:31', 0.0],
        ['2026-12-22 09:32', 1.0],
        ['2026-12-22 09:33', -0.5],
      ],
    };

    const aligned = alignIndependentMarketCurve(
      [
        { timestamp: prevDay },
        { timestamp: b0 },
        { timestamp: b1 },
        { timestamp: b2 },
        { timestamp: b3 },
        { timestamp: b4 },
      ],
      100,
      10,
      curve,
      0.68,
      0.5,
    );
    expect(aligned[0]).toBeNull();
    expect(aligned[1]).toBeNull();
    expect(aligned[2]).toEqual({ pct: 0, mappedPrice: 100 });
    expect(aligned[3]!.mappedPrice).toBeCloseTo(106.8, 6);
    expect(aligned[4]!.mappedPrice).toBeCloseTo(96.6, 6);
    expect(aligned[5]).toEqual(aligned[4]);
  });
});
