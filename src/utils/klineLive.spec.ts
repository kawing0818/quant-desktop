import { describe, expect, it } from 'vitest';
import type { KLineData as KCLineData } from 'klinecharts';
import { formatBeijingDate, mergeLiveQuoteIntoLastBar } from './klineLive';

function mkBar(date: string, open: number, high: number, low: number, close: number, volume: number): KCLineData {
  return {
    timestamp: new Date(date).getTime(),
    open,
    high,
    low,
    close,
    volume,
  };
}

describe('klineLive 盘中实时报价同步 K 线最后一柱', () => {
  it('日 K 最后一根为今日时，实时同步开高低收与成交量', () => {
    const bars = [
      mkBar('2026-12-11', 26.4, 27.9, 25.09, 27.05, 95_090_000),
      mkBar('2026-12-14', 27.18, 27.68, 26.0, 26.26, 34_047_200),
    ];

    const updated = mergeLiveQuoteIntoLastBar(
      bars,
      'daily',
      { price: 25.72, open: 27.18, high: 27.68, low: 25.70, volume: 37_668_300 },
      '2026-12-14',
    );

    expect(updated).not.toBeNull();
    expect(formatBeijingDate(updated!.timestamp)).toBe('2026-12-14');
    expect(updated).toMatchObject({
      open: 27.18,
      high: 27.68,
      low: 25.70,
      close: 25.72,
      volume: 37_668_300,
    });
  });

  it('指数实时报价不含 open/high/low 时，仅靠 price 扩展高低点并更新收盘价', () => {
    const bars = [
      mkBar('2026-12-14', 3630.06, 3648.41, 3630.06, 3637.97, 19_281_795_000),
    ];

    const updated = mergeLiveQuoteIntoLastBar(
      bars,
      'daily',
      { price: 3655.12, volume: 20_377_984_300 },
      '2026-12-14',
    );

    expect(updated).toMatchObject({
      open: 3630.06,
      high: 3655.12,
      low: 3630.06,
      close: 3655.12,
      volume: 20_377_984_300,
    });
  });

  it('周/月 K 只更新收盘价与高低极值，不覆写周/月开盘价与累计量', () => {
    const bars = [
      mkBar('2026-12-14', 25.19, 28.70, 22.20, 25.79, 796_010_300),
    ];

    const updated = mergeLiveQuoteIntoLastBar(
      bars,
      'monthly',
      { price: 29.10, open: 27.18, high: 29.15, low: 25.70, volume: 35_000_000 },
      '2026-12-14',
    );

    expect(updated).toMatchObject({
      open: 25.19,
      high: 29.15,
      low: 22.20,
      close: 29.10,
      volume: 796_010_300,
    });
  });

  it('最后一根非今日（周末/节假日/历史）或分钟 K 不篡改', () => {
    const friday = [mkBar('2026-12-11', 26.4, 27.9, 25.09, 27.05, 95_090_000)];
    expect(
      mergeLiveQuoteIntoLastBar(friday, 'daily', { price: 26.09 }, '2026-12-14'),
    ).toBeNull();

    const today = [mkBar('2026-12-14', 27.18, 27.68, 26.0, 26.26, 34_047_200)];
    expect(
      mergeLiveQuoteIntoLastBar(today, '5min', { price: 26.50 }, '2026-12-14'),
    ).toBeNull();
  });

  it('实时价与最后一柱完全一致时返回 null，避免冗余重绘', () => {
    const today = [mkBar('2026-12-14', 27.18, 27.68, 26.0, 26.26, 34_047_200)];
    expect(
      mergeLiveQuoteIntoLastBar(
        today,
        'daily',
        { price: 26.26, open: 27.18, high: 27.68, low: 26.0, volume: 34_047_200 },
        '2026-12-14',
      ),
    ).toBeNull();
  });
});
