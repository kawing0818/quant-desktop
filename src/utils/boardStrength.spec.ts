import { describe, expect, it } from 'vitest';
import type { BenchmarkIntradayCurve, StockStrengthRadar } from '@/types';
import {
  alignIndependentMarketCurve,
  evaluateLiveStrengthRadar,
  formatSignedExcess,
  formatSignedPct,
  formatTickerRadarRow,
  radarSortScore,
} from './boardStrength';

function makeRadar(overrides: Partial<StockStrengthRadar> = {}): StockStrengthRadar {
  return {
    code: 'sz300750',
    market: 'CN',
    kind: null,
    label: '',
    tone: '',
    short_tag: '',
    metric_text: '',
    reason: '',
    priority: 0,
    industry_name: '电池',
    used_leading: true,
    market_d1: -0.2,
    market_d5: 0.5,
    market_d20: 1.0,
    industry_d1: 0.1,
    industry_d5: 1.0,
    industry_d20: 2.0,
    stock_d1: 0.2,
    stock_d5: 1.2,
    stock_d20: 2.5,
    ...overrides,
  };
}

describe('boardStrength slim radar & independent curve helpers', () => {
  it('formats signed percentages consistently', () => {
    expect(formatSignedPct(1.524)).toBe('+1.52%');
    expect(formatSignedPct(-0.831)).toBe('-0.83%');
    expect(formatSignedPct(-0.0001)).toBe('0.00%');
    expect(formatSignedPct(0)).toBe('0.00%');
    expect(formatSignedPct(null)).toBe('--');
    expect(formatSignedExcess(2.3, 1)).toBe('+2.3%');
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

    // maxAbsPct = 1.0 (>= 0.5 floor), stockHalfSpan = 10, fillRatio = 0.68 -> ±6.8 mapped span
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
    expect(aligned[0]).toBeNull(); // prior day
    expect(aligned[1]).toBeNull(); // before first point
    expect(aligned[2]).toEqual({ pct: 0, mappedPrice: 100 }); // strictly 0% centered
    expect(aligned[3]!.pct).toBe(1.0);
    expect(aligned[3]!.mappedPrice).toBeCloseTo(106.8, 6);
    expect(aligned[4]!.pct).toBe(-0.5);
    expect(aligned[4]!.mappedPrice).toBeCloseTo(96.6, 6);
    expect(aligned[5]).toEqual(aligned[4]); // carried forward via binary search
    for (const pt of aligned) {
      if (pt) expect(Math.abs(pt.mappedPrice - 100)).toBeLessThanOrEqual(10 * 0.68 + 1e-9);
    }
  });

  it('applies the 0.5% floor when benchmark daily amplitude is very flat', () => {
    const t1 = new Date(2026, 11, 22, 9, 31).getTime();
    const curve: BenchmarkIntradayCurve = {
      id: 'sh000001_weighted',
      name: '上证加权',
      date: '2026-12-22',
      pre_close: 3400,
      points: [['2026-12-22 09:31', 0.1]],
    };
    const aligned = alignIndependentMarketCurve([{ timestamp: t1 }], 100, 10, curve, 0.68, 0.5);
    // effectiveSpanPct = 0.5 -> 0.1 / 0.5 * 6.8 = 1.36
    expect(aligned[0]!.mappedPrice).toBeCloseTo(101.36, 6);
  });

  it('handles out-of-order curve points and empty/invalid inputs safely', () => {
    const t1 = new Date(2026, 11, 22, 9, 31).getTime();
    const t2 = new Date(2026, 11, 22, 9, 32).getTime();
    const curve: BenchmarkIntradayCurve = {
      id: 'sh000001_leading',
      name: '上证领先',
      date: '2026-12-22',
      pre_close: 3400,
      points: [
        ['2026-12-22 09:32', -0.8],
        ['2026-12-22 09:31', 0.4],
        ['2026-12-21 15:00', 9.9], // ignored wrong date
      ],
    };
    const aligned = alignIndependentMarketCurve([{ timestamp: t1 }, { timestamp: t2 }], 50, 5, curve);
    expect(aligned[0]!.mappedPrice).toBeCloseTo(50 + (0.4 / 0.8) * (5 * 0.68), 6);
    expect(aligned[1]!.mappedPrice).toBeCloseTo(50 - 5 * 0.68, 6);

    expect(alignIndependentMarketCurve([{ timestamp: t1 }], 0, 5, curve)).toEqual([null]);
    expect(alignIndependentMarketCurve([{ timestamp: t1 }], 50, 0, curve)).toEqual([null]);
  });

  it('evaluates counter_strong (priority 5) and honors weighted mode switch', () => {
    const base = makeRadar({
      used_leading: true,
      market_d1: -1.5,
      industry_d1: -0.2,
      stock_d1: 0.4,
    });

    const leading = evaluateLiveStrengthRadar(base, 0.4, 'leading', 0.2)!;
    expect(leading.kind).toBe('counter_strong');
    expect(leading.priority).toBe(5);
    expect(leading.tone).toBe('up');
    expect(leading.short_tag).toBe('领先');
    expect(leading.metric_text).toBe('超额+1.9%');
    expect(leading.used_leading).toBe(true);

    // Switching to weighted mode where weighted market is +0.2% cancels counter_strong
    const weighted = evaluateLiveStrengthRadar(base, 0.4, 'weighted', 0.2)!;
    expect(weighted.kind).toBeNull();
    expect(weighted.used_leading).toBe(false);
    expect(weighted.market_d1).toBe(0.2);

    // If weighted market is also weak, short_tag switches to 加权
    const weightedStrong = evaluateLiveStrengthRadar(base, 0.6, 'weighted', -1.2)!;
    expect(weightedStrong.kind).toBe('counter_strong');
    expect(weightedStrong.short_tag).toBe('加权');
    expect(weightedStrong.reason).toContain('上证加权');
  });

  it('evaluates strong_pullback (priority 4) for 20d and 5d windows', () => {
    const pull20 = evaluateLiveStrengthRadar(
      makeRadar({
        market_d1: -0.2,
        industry_name: '白酒',
        industry_d1: -0.5,
        industry_d20: 4.0,
        market_d20: 1.0,
        stock_d20: 9.5,
        stock_d1: -1.2,
      }),
      -1.2,
      'leading',
      -0.2,
    )!;
    expect(pull20.kind).toBe('strong_pullback');
    expect(pull20.priority).toBe(4);
    expect(pull20.tone).toBe('opportunity');
    expect(pull20.short_tag).toBe('白酒');
    expect(pull20.metric_text).toBe('20日+8.5%');
    expect(pull20.reason).toContain('温和回踩');

    const pull5 = evaluateLiveStrengthRadar(
      makeRadar({
        market_d1: 0.0,
        industry_name: null,
        industry_d5: null,
        industry_d20: null,
        market_d20: 2.0,
        stock_d20: 1.0,
        market_d5: 0.5,
        stock_d5: 5.0,
        stock_d1: 0.2,
      }),
      0.2,
      'leading',
      0.0,
    )!;
    expect(pull5.kind).toBe('strong_pullback');
    expect(pull5.short_tag).toBe('波段');
    expect(pull5.metric_text).toBe('5日+4.5%');
    expect(pull5.reason).toContain('浅幅整理');
  });

  it('evaluates sector_lag (priority 3), sector_lead (priority 2), sustained_weak (priority 1), and quiet (0)', () => {
    const lag = evaluateLiveStrengthRadar(
      makeRadar({
        industry_name: '半导体',
        industry_d1: 2.8,
        market_d1: 0.3,
        stock_d1: -0.4,
      }),
      -0.4,
      'leading',
      0.3,
    )!;
    expect(lag.kind).toBe('sector_lag');
    expect(lag.priority).toBe(3);
    expect(lag.tone).toBe('down');
    expect(lag.metric_text).toBe('板+2.8%');

    const lead = evaluateLiveStrengthRadar(
      makeRadar({
        industry_name: '人工智能',
        industry_d1: 2.1,
        market_d1: 0.5,
        stock_d1: 4.0,
      }),
      4.0,
      'leading',
      0.5,
    )!;
    expect(lead.kind).toBe('sector_lead');
    expect(lead.priority).toBe(2);
    expect(lead.tone).toBe('up');
    expect(lead.metric_text).toBe('板+2.1%');

    const weak = evaluateLiveStrengthRadar(
      makeRadar({
        industry_name: '房地产',
        market_d1: 0.2,
        market_d5: 1.0,
        market_d20: 3.0,
        industry_d5: 0.5,
        industry_d20: 1.0,
        stock_d1: -0.5,
        stock_d5: -2.0,
        stock_d20: -4.0,
      }),
      -0.5,
      'leading',
      0.2,
    )!;
    expect(weak.kind).toBe('sustained_weak');
    expect(weak.priority).toBe(1);
    expect(weak.tone).toBe('weak');
    expect(weak.metric_text).toBe('20日-7.0%');

    const quiet = evaluateLiveStrengthRadar(makeRadar(), 0.2, 'leading', -0.2)!;
    expect(quiet.kind).toBeNull();
    expect(quiet.priority).toBe(0);
    expect(quiet.label).toBe('');
    expect(formatTickerRadarRow(quiet)).toBeNull();
    expect(formatTickerRadarRow(null)).toBeNull();
  });

  it('respects strict priority order when multiple rules match simultaneously', () => {
    // Matches both counter_strong and strong_pullback -> counter_strong (5) wins
    const radar = evaluateLiveStrengthRadar(
      makeRadar({
        market_d1: -1.5,
        market_d20: 0.0,
        industry_d1: -0.5,
        industry_d20: 1.0,
        stock_d1: -0.1,
        stock_d20: 10.0,
      }),
      -0.1,
      'leading',
      -1.5,
    )!;
    expect(radar.kind).toBe('counter_strong');
    expect(radar.priority).toBe(5);
  });

  it('formats TickerRadarRowData and computes deterministic sort scores', () => {
    const cs = evaluateLiveStrengthRadar(
      makeRadar({ market_d1: -1.5, industry_d1: -0.2, stock_d1: 1.0 }),
      1.0,
      'leading',
      -1.5,
    )!;
    const sp = evaluateLiveStrengthRadar(
      makeRadar({
        market_d1: 0.0,
        market_d20: 1.0,
        industry_d20: 2.0,
        stock_d1: -1.0,
        stock_d20: 8.0,
      }),
      -1.0,
      'leading',
      0.0,
    )!;
    const sl = evaluateLiveStrengthRadar(
      makeRadar({ industry_d1: 3.0, market_d1: 0.5, stock_d1: -1.0 }),
      -1.0,
      'leading',
      0.5,
    )!;
    const quiet = evaluateLiveStrengthRadar(makeRadar(), 0.2, 'leading', -0.2)!;

    expect(formatTickerRadarRow(cs)).toEqual({
      kind: 'counter_strong',
      label: '逆势抗跌',
      shortTag: '领先',
      metricText: '超额+2.5%',
      tone: 'up',
      title: cs.reason,
    });
    expect(radarSortScore(cs)).toBeGreaterThan(radarSortScore(sp));
    expect(radarSortScore(sp)).toBeGreaterThan(radarSortScore(sl));
    expect(radarSortScore(sl)).toBeGreaterThan(radarSortScore(quiet));
    expect(radarSortScore(quiet)).toBeGreaterThan(radarSortScore(null));
  });
});
