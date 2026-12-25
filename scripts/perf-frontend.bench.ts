import { bench, describe } from 'vitest';
import type { KLineData, LiveSignal, MinuteData, SignalKind } from '../src/types';
import {
  computeDailyMAs,
  evaluateMaProximity,
  extractPriorClosesForQuote,
  extractPriorDailyCloses,
  nearbyMaPeriodsFor,
  selectClosestMa,
  trimPriorClosesForQuote,
} from '../src/utils/nearbyMa';
import {
  beijingNow,
  mapMinuteBars,
  parseMinuteSession,
  sessionPrevClose,
  visibleMinuteBars,
} from '../src/utils/minuteBars';
import {
  prepareSparklineSeries,
  SPARKLINE_CANVAS_WIDTH,
  sparklineCanvasPoints,
} from '../src/utils/tickerSparkline';
import {
  buildTickerWatchSections,
  formatCompactTickerBadge,
  formatWatchSignalSubrow,
  summarizeGroupSignals,
} from '../src/utils/strategyFormat';

// Deterministic PRNG (xorshift32)
function makeRng(seed: number) {
  let s = seed >>> 0;
  return () => {
    s ^= s << 13;
    s ^= s >>> 17;
    s ^= s << 5;
    return ((s >>> 0) & 0x0fffffff) / 0x10000000;
  };
}

function makeTradingDates(count: number, endYear = 2026, endMonth = 12, endDay = 18): string[] {
  const dates: string[] = [];
  const d = new Date(endYear, endMonth - 1, endDay);
  while (dates.length < count) {
    const dow = d.getDay();
    if (dow !== 0 && dow !== 6) {
      const y = d.getFullYear();
      const m = String(d.getMonth() + 1).padStart(2, '0');
      const day = String(d.getDate()).padStart(2, '0');
      dates.push(`${y}-${m}-${day}`);
    }
    d.setDate(d.getDate() - 1);
  }
  dates.reverse();
  return dates;
}

const rng = makeRng(0x1234abcd);
const TODAY_BJ = '2026-12-21';
const NOW_BJ_MS = new Date(2026, 11, 21, 14, 35).getTime();
const QUOTE_TS_SEC = Math.floor(Date.UTC(2026, 11, 21, 6, 35) / 1000);
const DAILY_DATES = makeTradingDates(150);

const STOCK_CODES_100 = Array.from({ length: 100 }, (_, i) => {
  if (i < 25) return `sh${600000 + i}`;
  if (i < 50) return `sz${String(i - 24).padStart(6, '0')}`;
  if (i < 75) return `sz${300001 + (i - 50)}`;
  return `sh${688001 + (i - 75)}`;
});

const dailyBarsByStock: { code: string; bars: KLineData[]; price: number; prevClose: number }[] =
  STOCK_CODES_100.map((code, idx) => {
    let p = 10 + (idx % 40) * 1.1;
    const bars: KLineData[] = DAILY_DATES.map((date) => {
      const prev = p;
      p = Math.max(1.5, p * (1 + (rng() - 0.49) * 0.04));
      return {
        date,
        open: prev,
        high: Math.max(prev, p) * 1.01,
        low: Math.min(prev, p) * 0.99,
        close: p,
        volume: 100_000 + Math.floor(rng() * 900_000),
        turnover: p * 300_000,
      };
    });
    const prevClose = bars[bars.length - 1].close;
    const price = prevClose * (1 + (rng() - 0.5) * 0.06);
    return { code, bars, price, prevClose };
  });

function makeMinuteData(day: string, count: number, basePrice: number): MinuteData[] {
  const out: MinuteData[] = [];
  let p = basePrice;
  const prevDay = '2026-12-18';
  const prevBars = Math.min(20, Math.floor(count * 0.08));
  for (let i = 0; i < count; i++) {
    const isToday = i >= prevBars;
    const dateStr = isToday ? day : prevDay;
    const mIdx = (isToday ? i - prevBars : 242 - prevBars + i) % 242;
    const totalMin = mIdx < 121 ? 9 * 60 + 30 + mIdx : 13 * 60 + (mIdx - 121);
    const hh = String(Math.floor(totalMin / 60)).padStart(2, '0');
    const mm = String(totalMin % 60).padStart(2, '0');
    const open = p;
    p = Math.max(1, p * (1 + (rng() - 0.495) * 0.004));
    out.push({
      time: `${dateStr} ${hh}:${mm}`,
      price: p,
      open,
      high: Math.max(open, p) * 1.001,
      low: Math.min(open, p) * 0.999,
      volume: 2000 + Math.floor(rng() * 18000),
      avg_price: (open + p) * 0.5,
    });
  }
  return out;
}

const minuteData50 = Array.from({ length: 50 }, (_, i) =>
  makeMinuteData(TODAY_BJ, 242, 12 + i * 0.8),
);

const mappedSparklines20 = Array.from({ length: 20 }, (_, i) => {
  const raw = makeMinuteData(TODAY_BJ, 242, 15 + i * 1.2);
  const bars = mapMinuteBars(raw);
  const prevClose = sessionPrevClose(raw);
  const lastPrice = bars[bars.length - 1]?.close ?? 15;
  return {
    bars,
    prevClose,
    price: lastPrice * 1.005,
  };
});

const KINDS: SignalKind[] = ['buy', 'watch_buy', 'sell', 'stop_loss', 'hold', 'neutral'];
const signalsMap = new Map<string, LiveSignal>();
const watchStocks100 = STOCK_CODES_100.map((code, i) => {
  const kind = KINDS[i % KINDS.length];
  const price = 15 + (i % 30) * 1.5;
  const sig: LiveSignal = {
    code,
    market: 'CN',
    name: `合成股${i + 1}`,
    kind,
    strategy: 'trend_pullback',
    strategy_name: '趋势分时回调',
    confidence: i % 3 === 0 ? 'high' : 'medium',
    win_rate: 52 + (i % 25),
    oos_win_rate: 48 + (i % 20),
    score: 40 + (i % 55),
    current_price: price,
    reference_price: price * 0.99,
    stop_loss_price: price * 0.94,
    target_price: price * 1.09,
    volume_ratio: 1.15,
    vwap_diff_pct: 0.4,
    market_regime: 'bullish',
    position_pnl_pct: i % 6 === 0 ? 3.2 : null,
    has_position: i % 6 === 0,
    reason: '缩量回踩MA20后放量企稳',
    badge_text: kind === 'buy' ? '回踩企稳' : kind === 'stop_loss' ? '触及止损' : '观望',
    updated_at: QUOTE_TS_SEC,
  };
  signalsMap.set(`CN:${code}`, sig);
  return { code, market: 'CN', name: sig.name };
});

const groups5 = Array.from({ length: 5 }, (_, g) =>
  watchStocks100.filter((_, i) => i % 5 === g || (i % 10 === g && g < 3)),
);
const heldSet = new Set<string>(
  STOCK_CODES_100.filter((_, i) => i % 6 === 0).map((code) => `CN:${code}`),
);
const hasPosition = (code: string, market = 'CN') => heldSet.has(`${market}:${code}`);
const getSignal = (code: string, market = 'CN') => signalsMap.get(`${market}:${code}`);

const cachedPriorByStock = dailyBarsByStock.map((s) => ({
  code: s.code,
  priorCloses: extractPriorDailyCloses(s.bars, TODAY_BJ),
  price: s.price,
  prevClose: s.prevClose,
}));

// Sink to prevent dead-code elimination
let sink = 0;

describe('quant-desktop frontend hot utils', () => {
  bench('1. nearbyMa hot loop (100 stocks x 150 daily bars)', () => {
    let acc = 0;
    for (let i = 0; i < dailyBarsByStock.length; i++) {
      const s = dailyBarsByStock[i];
      const prior = extractPriorClosesForQuote(s.bars, TODAY_BJ, s.prevClose);
      const levels = computeDailyMAs(prior, s.price, nearbyMaPeriodsFor(s.code, 'stock'));
      const closest = selectClosestMa(levels, s.price);
      if (closest) {
        const info = evaluateMaProximity(closest, s.price, 2);
        acc += info.distancePct + info.level;
      }
    }
    sink = acc;
  });

  bench('2. mapMinuteBars + sessionPrevClose + visibleMinuteBars (242 x 50 stocks)', () => {
    let acc = 0;
    const now = beijingNow(Date.UTC(2026, 11, 21, 6, 35));
    for (let i = 0; i < minuteData50.length; i++) {
      const raw = minuteData50[i];
      const mapped = mapMinuteBars(raw);
      const prev = sessionPrevClose(raw);
      const vis = visibleMinuteBars(mapped, now);
      acc += vis.length + (prev ?? 0);
    }
    sink = acc;
  });

  bench('3. prepareSparklineSeries + sparklineCanvasPoints (242 bars x 20 rows)', () => {
    let acc = 0;
    for (let i = 0; i < mappedSparklines20.length; i++) {
      const row = mappedSparklines20[i];
      const series = prepareSparklineSeries({
        bars: row.bars,
        dataPrevClose: row.prevClose,
        fallbackPrevClose: row.prevClose,
        price: row.price,
        quoteTime: QUOTE_TS_SEC,
        now: NOW_BJ_MS,
      });
      const pts = sparklineCanvasPoints(
        series.bars,
        series.range,
        SPARKLINE_CANVAS_WIDTH,
        series.xSpanMinutes,
      );
      acc += pts.length;
    }
    sink = acc;
  });

  bench('4. summarizeGroupSignals + buildTickerWatchSections + radar badges (100 x 5 groups)', () => {
    let acc = 0;
    for (let g = 0; g < groups5.length; g++) {
      const summary = summarizeGroupSignals(groups5[g], getSignal);
      const watch = buildTickerWatchSections(groups5[g], watchStocks100, hasPosition, getSignal);
      acc += summary.actionableCount + watch.positions.length + watch.signals.length;
    }
    for (let i = 0; i < watchStocks100.length; i++) {
      const st = watchStocks100[i];
      const sig = getSignal(st.code, st.market);
      const badge = formatCompactTickerBadge(sig);
      const sub = formatWatchSignalSubrow(sig, 2);
      if (badge) acc += badge.text.length;
      if (sub) acc += sub.rightText.length;
    }
    sink = acc;
  });

  bench('5. parseMinuteSession + visibleMinuteBars (242 x 50 stocks)', () => {
    let acc = 0;
    const now = beijingNow(Date.UTC(2026, 11, 21, 6, 35));
    for (let i = 0; i < minuteData50.length; i++) {
      const { bars, prevClose } = parseMinuteSession(minuteData50[i]);
      const vis = visibleMinuteBars(bars, now);
      acc += vis.length + (prevClose ?? 0);
    }
    sink = acc;
  });

  bench('6. nearbyMa cached priorCloses hot loop (100 stocks)', () => {
    let acc = 0;
    for (let i = 0; i < cachedPriorByStock.length; i++) {
      const s = cachedPriorByStock[i];
      const prior = trimPriorClosesForQuote(s.priorCloses, s.prevClose);
      const levels = computeDailyMAs(prior, s.price, nearbyMaPeriodsFor(s.code, 'stock'));
      const closest = selectClosestMa(levels, s.price);
      if (closest) {
        const info = evaluateMaProximity(closest, s.price, 2);
        acc += info.distancePct + info.level;
      }
    }
    sink = acc;
  });
});

// Prevent unused warning on sink
export function _getSink(): number {
  return sink;
}
