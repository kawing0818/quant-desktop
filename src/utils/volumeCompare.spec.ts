import { describe, expect, it } from 'vitest';
import type { VolumeCompareData } from '@/types';
import {
  attachVolumeCompare,
  calcCompareAxisBounds,
  extractBeijingDate,
  extractBeijingHHMM,
} from './volumeCompare';

function cstMs(isoWithoutTz: string): number {
  return Date.parse(`${isoWithoutTz}+08:00`);
}

function makeCompare(date = '2026-12-10'): VolumeCompareData {
  return {
    date,
    prev_date: '2026-12-09',
    is_today: true,
    points: [
      { hhmm: 930, today_volume: 10_000, prev_volume: 20_000, today_turnover: 1_000_000, prev_turnover: 2_000_000 },
      { hhmm: 931, today_volume: 30_000, prev_volume: 25_000, today_turnover: 3_000_000, prev_turnover: 2_500_000 },
      { hhmm: 935, today_volume: 80_000, prev_volume: 50_000, today_turnover: 8_000_000, prev_turnover: 5_000_000 },
    ],
    latest_turnover_delta: 3_000_000,
    latest_volume_ratio: 1.6,
    latest_today_turnover: 8_000_000,
    latest_prev_turnover: 5_000_000,
  };
}

describe('extractBeijingDate / extractBeijingHHMM', () => {
  it('按 UTC+8 解析交易日和分钟刻度，不受本机时区影响', () => {
    const ts = cstMs('2026-12-10T09:30:00');
    expect(extractBeijingDate(ts)).toBe('2026-12-10');
    expect(extractBeijingHHMM(ts)).toBe(930);

    const closeTs = cstMs('2026-12-10T15:00:00');
    expect(extractBeijingDate(closeTs)).toBe('2026-12-10');
    expect(extractBeijingHHMM(closeTs)).toBe(1500);
  });
});

describe('attachVolumeCompare', () => {
  it('同日期 1 分钟与 5 分钟 bar 均按 <= hhmm 对齐并计算比值与资金增量', () => {
    const bars = [
      { timestamp: cstMs('2026-12-10T09:30:00'), close: 10 },
      { timestamp: cstMs('2026-12-10T09:32:00'), close: 10.1 }, // 落回 09:31
      { timestamp: cstMs('2026-12-10T09:35:00'), close: 10.2 },
    ];
    const res = attachVolumeCompare(bars, makeCompare());
    expect(res.attached).toBe(true);
    expect(res.bars[0].vcRatio).toBeCloseTo(0.5);
    expect(res.bars[0].vcTurnoverDelta).toBe(-1_000_000);
    // 09:32 没有完全同分钟点，取 <= 932 的 09:31
    expect(res.bars[1].vcTodayVol).toBe(30_000);
    expect(res.bars[1].vcRatio).toBeCloseTo(1.2);
    expect(res.bars[2].vcRatio).toBeCloseTo(1.6);
    expect(res.maxCumVol).toBe(80_000);
    expect(res.maxRatio).toBeCloseTo(1.6);
  });

  it('交易日不匹配时不强行挂载', () => {
    const bars = [{ timestamp: cstMs('2026-12-09T09:30:00'), close: 10 }];
    const res = attachVolumeCompare(bars, makeCompare('2026-12-10'));
    expect(res.attached).toBe(false);
    expect(res.bars[0].vcTodayVol).toBeUndefined();
  });

  it('昨日累计量为 0 时比值置 null，无成交额时资金增量置 null', () => {
    const bars = [{ timestamp: cstMs('2026-12-10T09:30:00'), close: 10 }];
    const cmp: VolumeCompareData = {
      ...makeCompare(),
      points: [
        { hhmm: 930, today_volume: 5000, prev_volume: 0, today_turnover: null, prev_turnover: null },
      ],
    };
    const res = attachVolumeCompare(bars, cmp);
    expect(res.attached).toBe(true);
    expect(res.bars[0].vcRatio).toBeNull();
    expect(res.bars[0].vcTurnoverDelta).toBeNull();
    expect(res.bars[0].vcAvg5Vol).toBeUndefined();
  });

  it('挂载 avg5_volume 并在高于今/昨量时拉高 maxCumVol 上界', () => {
    const bars = [
      { timestamp: cstMs('2026-12-10T09:30:00'), close: 10 },
      { timestamp: cstMs('2026-12-10T09:31:00'), close: 10.1 },
    ];
    const cmp: VolumeCompareData = {
      ...makeCompare(),
      points: [
        { hhmm: 930, today_volume: 10_000, prev_volume: 20_000, avg5_volume: 45_000, today_turnover: null, prev_turnover: null },
        { hhmm: 931, today_volume: 30_000, prev_volume: 25_000, avg5_volume: null, today_turnover: null, prev_turnover: null },
      ],
    };
    const res = attachVolumeCompare(bars, cmp);
    expect(res.attached).toBe(true);
    expect(res.bars[0].vcAvg5Vol).toBe(45_000);
    expect(res.bars[1].vcAvg5Vol).toBeUndefined();
    expect(res.maxCumVol).toBe(45_000);
  });

  it('showAvg5 为 false 时不挂载 vcAvg5Vol，且 maxCumVol 不受 avg5_volume 影响', () => {
    const bars = [
      { timestamp: cstMs('2026-12-10T09:30:00'), close: 10 },
      { timestamp: cstMs('2026-12-10T09:31:00'), close: 10.1 },
    ];
    const cmp: VolumeCompareData = {
      ...makeCompare(),
      points: [
        { hhmm: 930, today_volume: 10_000, prev_volume: 20_000, avg5_volume: 45_000, today_turnover: null, prev_turnover: null },
        { hhmm: 931, today_volume: 30_000, prev_volume: 25_000, avg5_volume: 90_000, today_turnover: null, prev_turnover: null },
      ],
    };
    const res = attachVolumeCompare(bars, cmp, { showAvg5: false });
    expect(res.attached).toBe(true);
    expect(res.bars[0].vcTodayVol).toBe(10_000);
    expect(res.bars[0].vcPrevVol).toBe(20_000);
    expect(res.bars[0].vcAvg5Vol).toBeUndefined();
    expect(res.bars[1].vcAvg5Vol).toBeUndefined();
    expect(res.maxCumVol).toBe(30_000);
  });
});

describe('calcCompareAxisBounds', () => {
  it('保证 1.000 基准线始终位于左轴视野内', () => {
    expect(calcCompareAxisBounds(1000, 0.4)).toEqual({
      cumMax: 1050,
      ratioMax: 1.2,
    });
    expect(calcCompareAxisBounds(1000, 2.0)).toEqual({
      cumMax: 1050,
      ratioMax: 2.16,
    });
  });
});
