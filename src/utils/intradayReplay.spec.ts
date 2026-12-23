import { expect, it } from 'vitest';
import type { HistoricalMinuteData, StrategyTradeRecord } from '@/types';
import { evaluateHistoricalIntradayReplay, matchTradeDay, selectHistoryDay } from './intradayReplay';

const date = '2026-01-06';
const trade = { entry_date: '2026-01-05', exit_date: date, initial_stop_price: 99 } as StrategyTradeRecord;
const bar = (time: string, price = 100) => ({
  time, price, open: price, low: price - 1, high: price + 0.5, avg_price: price, volume: 1,
});
function replay(bars: HistoricalMinuteData['bars'], interval_minutes = 1, exit = false) {
  return evaluateHistoricalIntradayReplay({ date, precision: 2,
    tradeContext: exit ? { trade, focusSide: 'exit' } : null,
    data: { bars, date, code: '', market: 'CN', prev_close: 100, interval_minutes, source: 'archive' },
  });
}

it('separates early observation from actionable confirmation and ignores other dates', () => {
  const bars = ['35','36','37','38','39','40'].map(m => bar(date + ' 09:' + m));
  const result = replay([bar('2026-01-05 15:00', 500), ...bars])!;
  expect(result.details.join()).toContain('09:39 · 早盘观察');
  expect(result.badges[0].text).toBe('09:40 满足分时确认');
  expect(result.closeVsVwapPct).toBe(0);
  expect(replay([bar('2026-01-05 15:00')])).toBeNull();
});

it('scales streaks and detects the first fade and first stop touch', () => {
  const result = replay([{ ...bar('09:45'), high: 104, low: 100 }, bar('09:50', 98)], 5, true)!;
  expect(result.isApproximate).toBe(true);
  expect(result.details[0]).toContain('09:50 触发冲高');
  expect(result.details[1]).toContain('09:50 触及初始止损 99.00');
  expect(replay([bar('13:05')], 5)!.details[0]).toContain('仅午后慎追');
  expect(replay([bar('09:45', 104), bar('09:50')])!.details.join()).toContain('冲高回落陷阱');
});

it('matches only trade dates and supplies daily navigation without mounting a chart', () => {
  expect(matchTradeDay({ trade, focusSide: 'exit' }, trade.entry_date)?.focusSide).toBe('entry');
  expect(matchTradeDay({ trade, focusSide: 'entry' }, '2026-01-07')).toBeNull();
  const bars = [trade.entry_date, date].map(date => ({ ...bar(''), date, close: 99, turnover: 0 }));
  expect(selectHistoryDay(bars, date)?.prevClose).toBe(99);
  expect(selectHistoryDay(bars, 'missing')).toBeNull();
});

it('uses same-minute volume for a late low and fills missing VWAP from avg_price', () => {
  const data: HistoricalMinuteData = {
    bars: [{ ...bar('14:15'), price: 99, volume: 0 }], date, code: '', market: 'CN',
    prev_close: 100, interval_minutes: 1, source: 'archive',
    volume_compare: {
      date, is_today: false, prev_date: trade.entry_date, latest_volume_ratio: null,
      latest_turnover_delta: null, latest_today_turnover: null, latest_prev_turnover: null,
      points: [{ hhmm: 1415, today_volume: 115, prev_volume: 100, today_turnover: null, prev_turnover: null }],
    },
  };
  const result = evaluateHistoricalIntradayReplay({ data, date, precision: 2 })!;
  expect(result.details).toContain('14:15 尾盘破低放量');
  expect(result.closeVsVwapPct).toBeCloseTo(-1);
  const legacy = { ...trade, initial_stop_price: null, exit_reason: 'stop_loss' as const, exit_price: 99 };
  expect(evaluateHistoricalIntradayReplay({ data, date, precision: 3,
    tradeContext: { trade: legacy, focusSide: 'exit' },
  })!.details).toContain('14:15 触及止损成交价 99.000');
});
