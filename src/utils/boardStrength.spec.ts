import { describe, expect, it } from 'vitest';
import type { BenchmarkIntradayCurve, RadarBaseline, StockStrengthRadar } from '@/types';
import {
  alignIndependentMarketCurve,
  benchmarkForRadar,
  empiricalVolumeProgress,
  evaluateLiveStrengthRadar,
  formatSignedExcess,
  formatSignedPct,
  formatTickerRadarRow,
  RadarDebounceTracker,
  radarPhaseAt,
  radarSortScore,
} from './boardStrength';

function sampleBaseline(overrides: Partial<RadarBaseline> = {}): RadarBaseline {
  return {
    sample_days: 100,
    sigma_stock: 2.0,
    sigma_market: 1.0,
    beta: 1.0,
    sigma_alpha: 1.2,
    atr_pct: 2.5,
    prev_close: 100.0,
    ma5: 99.0,
    ma10: 98.0,
    ma20: 95.0,
    ma20_slope_pct: 1.5,
    vol_ma5: 1_000_000,
    rs20_p75: 5.0,
    rs20_p20: -5.0,
    rs5_p78: 3.5,
    ind_corr: 0.65,
    sigma_industry: 1.4,
    sigma_ex_industry: 1.3,
    ...overrides,
  };
}

function makeRadar(overrides: Partial<StockStrengthRadar> = {}): StockStrengthRadar {
  return {
    code: 'sh600519',
    market: 'CN',
    kind: null,
    label: '',
    tone: '',
    short_tag: '',
    metric_text: '',
    reason: '',
    priority: 0,
    industry_name: '白酒',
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
    phase: 'closed',
    benchmark_code: 'sh000001',
    benchmark_name: '上证领先',
    baseline: null,
    live_ctx: {
      phase: 'closed',
      allow_sector_lag: true,
      vol_progress: 1.0,
      market_up: 2000,
      market_down: 2000,
    },
    ...overrides,
  };
}

describe('boardStrength history-calibrated radar & independent curve helpers', () => {
  it('formats signed percentages consistently', () => {
    expect(formatSignedPct(1.524)).toBe('+1.52%');
    expect(formatSignedPct(-0.831)).toBe('-0.83%');
    expect(formatSignedPct(-0.0001)).toBe('0.00%');
    expect(formatSignedPct(0)).toBe('0.00%');
    expect(formatSignedPct(null)).toBe('--');
    expect(formatSignedExcess(2.3, 1)).toBe('+2.3%');
  });

  it('maps per-board benchmarks and empirical session phases identically to Rust', () => {
    expect(benchmarkForRadar('sz300750')).toBe('sz399006');
    expect(benchmarkForRadar('sh688981')).toBe('sh000688');
    expect(benchmarkForRadar('sh588000')).toBe('sh000688');
    expect(benchmarkForRadar('bj920185')).toBe('bj899050');
    expect(benchmarkForRadar('sh600519')).toBe('sh000001');
    expect(benchmarkForRadar('sh510300')).toBe('sh000001');

    expect(radarPhaseAt(1, 9, 20)).toEqual({ phase: 'closed', allow_sector_lag: true, vol_progress: 1.0 });
    expect(radarPhaseAt(1, 9, 40).phase).toBe('early');
    expect(radarPhaseAt(1, 9, 40).allow_sector_lag).toBe(false);
    expect(radarPhaseAt(2, 10, 15).phase).toBe('intraday');
    expect(radarPhaseAt(2, 10, 15).allow_sector_lag).toBe(false);
    expect(radarPhaseAt(3, 10, 35).allow_sector_lag).toBe(true);
    expect(radarPhaseAt(4, 12, 0).vol_progress).toBeCloseTo(0.688, 6);
    expect(radarPhaseAt(5, 14, 40).phase).toBe('late');
    expect(radarPhaseAt(5, 15, 5).phase).toBe('closed');
    expect(radarPhaseAt(6, 10, 30).phase).toBe('closed');
    expect(radarPhaseAt(0, 14, 0).phase).toBe('closed');
    expect(empiricalVolumeProgress(0)).toBeCloseTo(0.05, 6);
    expect(empiricalVolumeProgress(240)).toBeCloseTo(1.0, 6);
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

  it('evaluates beta-adjusted counter_strong (priority 6) with per-board live benchmark map', () => {
    const base = makeRadar({
      code: 'sz300750',
      benchmark_code: 'sz399006',
      industry_name: '电池',
      used_leading: false,
      baseline: sampleBaseline({ beta: 1.0, sigma_market: 1.0, sigma_alpha: 1.2 }),
      market_d1: -0.2,
      industry_d1: 0.2,
      stock_d1: 0.8,
    });

    // Wrong benchmark weak (sh000001), own benchmark flat (sz399006) -> does NOT trigger
    const wrongBench = evaluateLiveStrengthRadar(
      base,
      0.8,
      'weighted',
      { sh000001: -2.0, sz399006: -0.1 },
      { liveQuote: { price: 100.8, high: 101.2, low: 99.8, vwap: 100.2 } },
    )!;
    expect(wrongBench.kind).toBeNull();

    // Own benchmark weak (sz399006 = -1.4%) -> triggers with 创业板指 / α+2.2%
    const hit = evaluateLiveStrengthRadar(
      base,
      0.8,
      'weighted',
      { sh000001: 0.5, sz399006: -1.4 },
      { liveQuote: { price: 100.8, high: 101.2, low: 99.8, vwap: 100.2 } },
    )!;
    expect(hit.kind).toBe('counter_strong');
    expect(hit.priority).toBe(6);
    expect(hit.tone).toBe('up');
    expect(hit.benchmark_name).toBe('创业板指');
    expect(hit.short_tag).toBe('创业板');
    expect(hit.metric_text).toBe('α+2.2%');
    expect(hit.reason).toContain('[收盘确认]');
  });

  it('splits strong_pullback into confirmed (priority 5) vs watch (priority 2) and rejects distribution', () => {
    const base = makeRadar({
      baseline: sampleBaseline(),
      market_d1: -0.2,
      market_d20: 2.0,
      industry_d1: -0.5,
      industry_d20: 5.0,
      stock_d1: -1.0,
      stock_d20: 10.0,
    });

    const confirmed = evaluateLiveStrengthRadar(base, -1.0, 'leading', { sh000001: -0.2 }, {
      timing: { phase: 'intraday', allow_sector_lag: true, vol_progress: 0.688 },
      liveQuote: { price: 99.0, vwap: 98.6, high: 99.6, low: 98.1, volume_ratio: 0.9 },
    })!;
    expect(confirmed.kind).toBe('strong_pullback');
    expect(confirmed.label).toBe('回踩企稳');
    expect(confirmed.tone).toBe('opportunity');
    expect(confirmed.priority).toBe(5);

    const watch = evaluateLiveStrengthRadar(base, -1.0, 'leading', { sh000001: -0.2 }, {
      timing: { phase: 'intraday', allow_sector_lag: true, vol_progress: 0.688 },
      liveQuote: { price: 99.0, vwap: 99.5, high: 100.2, low: 98.6, volume_ratio: 1.1 },
    })!;
    expect(watch.kind).toBe('strong_pullback');
    expect(watch.label).toBe('回调观察');
    expect(watch.tone).toBe('neutral');
    expect(watch.priority).toBe(2);

    // SectorLag (4) beats unconfirmed watch (2)
    const lagBeatsWatch = evaluateLiveStrengthRadar(
      { ...base, industry_d1: 2.8, market_d1: 0.3 },
      -1.0,
      'leading',
      { sh000001: 0.3 },
      {
        timing: { phase: 'intraday', allow_sector_lag: true, vol_progress: 0.688 },
        liveQuote: { price: 99.0, vwap: 99.5, high: 100.2, low: 98.6, volume_ratio: 1.1 },
      },
    )!;
    expect(lagBeatsWatch.kind).toBe('sector_lag');
    expect(lagBeatsWatch.priority).toBe(4);

    // Heavy distribution selloff rejects both
    const rejected = evaluateLiveStrengthRadar(base, -1.5, 'leading', { sh000001: -0.2 }, {
      timing: { phase: 'intraday', allow_sector_lag: true, vol_progress: 0.688 },
      liveQuote: { price: 98.5, vwap: 99.5, high: 100.5, low: 98.0, volume_ratio: 1.8 },
    })!;
    expect(rejected.kind).toBeNull();
  });

  it('enforces early suppression, tentative badge flag, 10:30 sector_lag gate, and hysteresis', () => {
    const base = makeRadar({
      baseline: sampleBaseline(),
      market_d1: -0.8,
      stock_d1: 0.4,
      industry_d1: 3.0,
      industry_d20: 5.0,
      stock_d20: 10.0,
    });

    // Early suppresses pullback & sector_lag
    const earlyPull = evaluateLiveStrengthRadar(
      { ...base, industry_d1: -0.5, market_d1: -0.2, stock_d1: -1.0 },
      -1.0,
      'leading',
      { sh000001: -0.2 },
      {
        timing: { phase: 'early', allow_sector_lag: false, vol_progress: 0.2 },
        liveQuote: { price: 99.0, vwap: 98.5, high: 99.2, low: 98.2, volume_ratio: 0.9 },
      },
    )!;
    expect(earlyPull.kind).toBeNull();

    // Early counter_strong marks tentative in TickerRadarRowData
    const earlyCs = evaluateLiveStrengthRadar(
      { ...base, industry_d1: 0.5, market_d1: -1.8, stock_d1: 1.2 },
      1.2,
      'leading',
      { sh000001: -1.8 },
      {
        timing: { phase: 'early', allow_sector_lag: false, vol_progress: 0.2 },
        liveQuote: { price: 101.2, vwap: 100.5, high: 101.5, low: 100.2 },
      },
    )!;
    expect(earlyCs.kind).toBe('counter_strong');
    expect(formatTickerRadarRow(earlyCs)?.tentative).toBe(true);

    // 10:30 gate for sector_lag
    const before1030 = evaluateLiveStrengthRadar(
      { ...base, industry_d1: 3.0, market_d1: 0.3, stock_d1: -0.5, stock_d20: 0 },
      -0.5,
      'leading',
      { sh000001: 0.3 },
      { timing: { phase: 'intraday', allow_sector_lag: false, vol_progress: 0.45 } },
    )!;
    expect(before1030.kind).toBeNull();

    // Hysteresis retains borderline counter_strong during intraday when previousKind matches
    const freshBorderline = evaluateLiveStrengthRadar(
      { ...base, industry_name: null, industry_d1: null, market_d1: -0.8, stock_d1: 0.4, stock_d20: 0 },
      0.4,
      'leading',
      { sh000001: -0.8 },
      {
        timing: { phase: 'intraday', allow_sector_lag: true, vol_progress: 0.688 },
        liveQuote: { price: 100.4, vwap: 100.0, high: 100.8, low: 99.8 },
      },
    )!;
    expect(freshBorderline.kind).toBeNull();

    const heldBorderline = evaluateLiveStrengthRadar(
      { ...base, industry_name: null, industry_d1: null, market_d1: -0.8, stock_d1: 0.4, stock_d20: 0 },
      0.4,
      'leading',
      { sh000001: -0.8 },
      {
        timing: { phase: 'intraday', allow_sector_lag: true, vol_progress: 0.688 },
        liveQuote: { price: 100.4, vwap: 100.0, high: 100.8, low: 99.8 },
        previousKind: 'counter_strong',
      },
    )!;
    expect(heldBorderline.kind).toBe('counter_strong');
  });

  it('debounces intraday transitions for 45s while committing cold start, late, and closed immediately', () => {
    const tracker = new RadarDebounceTracker();
    const quiet = makeRadar({ phase: 'intraday', kind: null, label: '', tone: '', priority: 0 });
    const lead = makeRadar({
      phase: 'intraday',
      kind: 'sector_lead',
      label: '主线共振',
      tone: 'up',
      priority: 3,
    });
    const closedLead = { ...lead, phase: 'closed' as const };

    // Cold start commits immediately
    expect(tracker.stabilize('CN:sh600519', quiet, 1000)?.kind).toBeNull();
    // Transition held until 45s elapsed
    expect(tracker.stabilize('CN:sh600519', lead, 2000)?.kind).toBeNull();
    expect(tracker.stabilize('CN:sh600519', lead, 46_999)?.kind).toBeNull();
    expect(tracker.stabilize('CN:sh600519', lead, 47_000)?.kind).toBe('sector_lead');
    expect(tracker.confirmedKind('CN:sh600519')).toBe('sector_lead');
    // Closed commits immediately
    expect(tracker.stabilize('CN:sh600519', quiet, 48_000)?.kind).toBe('sector_lead');
    expect(tracker.stabilize('CN:sh600519', closedLead, 48_500)?.phase).toBe('closed');
    expect(tracker.stabilize('CN:sh600519', { ...quiet, phase: 'late' }, 49_000)?.kind).toBeNull();
  });

  it('computes board-scaled fallback and deterministic sort order', () => {
    const bjNoHit = evaluateLiveStrengthRadar(
      makeRadar({ code: 'bj920185', benchmark_code: 'bj899050', industry_name: null, used_leading: false }),
      0.5,
      'weighted',
      { bj899050: -1.0 },
    )!;
    expect(bjNoHit.kind).toBeNull();

    const etfHit = evaluateLiveStrengthRadar(
      makeRadar({ code: 'sh510300', benchmark_code: 'sh000001', industry_name: null, used_leading: false }),
      0.2,
      'weighted',
      { sh000001: -0.9 },
    )!;
    expect(etfHit.kind).toBe('counter_strong');
    expect(etfHit.short_tag).toBe('加权');

    const spConfirmed = makeRadar({ kind: 'strong_pullback', label: '回踩企稳', tone: 'opportunity', priority: 5 });
    const lag = makeRadar({ kind: 'sector_lag', label: '强板掉队', tone: 'down', priority: 4 });
    const lead = makeRadar({ kind: 'sector_lead', label: '主线共振', tone: 'up', priority: 3 });
    const spWatch = makeRadar({ kind: 'strong_pullback', label: '回调观察', tone: 'neutral', priority: 2 });
    const weak = makeRadar({ kind: 'sustained_weak', label: '持续偏弱', tone: 'weak', priority: 1 });
    const quiet = makeRadar();

    expect(radarSortScore(etfHit)).toBeGreaterThan(radarSortScore(spConfirmed));
    expect(radarSortScore(spConfirmed)).toBeGreaterThan(radarSortScore(lag));
    expect(radarSortScore(lag)).toBeGreaterThan(radarSortScore(lead));
    expect(radarSortScore(lead)).toBeGreaterThan(radarSortScore(spWatch));
    expect(radarSortScore(spWatch)).toBeGreaterThan(radarSortScore(weak));
    expect(radarSortScore(weak)).toBeGreaterThan(radarSortScore(quiet));
    expect(radarSortScore(quiet)).toBeGreaterThan(radarSortScore(null));
  });
});
