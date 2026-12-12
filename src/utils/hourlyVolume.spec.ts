import { describe, expect, it } from 'vitest';
import type { VolumeCompareData, VolumeComparePoint } from '@/types';
import {
  computeHourlyVolumes,
  formatHourlyChangePct,
  hourlyPartitionCoords,
  hourSlotIndexOf,
} from './hourlyVolume';

function barAt(dateStr: string, timeStr: string, volume: number) {
  const [y, m, d] = dateStr.split('-').map(Number);
  const [h, mi] = timeStr.split(':').map(Number);
  return {
    timestamp: new Date(y, m - 1, d, h, mi).getTime(),
    volume,
  };
}

function makeCompare(date: string, points: VolumeComparePoint[]): VolumeCompareData {
  return {
    date,
    prev_date: '2026-12-09',
    is_today: true,
    points,
    latest_turnover_delta: null,
    latest_volume_ratio: null,
    latest_today_turnover: null,
    latest_prev_turnover: null,
  };
}

describe('hourSlotIndexOf', () => {
  it('按 A 股 4 个整点小时归类（含 10:30 / 11:30 / 13:00 / 14:00 边界）', () => {
    expect(hourSlotIndexOf(930)).toBe(0);
    expect(hourSlotIndexOf(931)).toBe(0);
    expect(hourSlotIndexOf(1030)).toBe(0);
    expect(hourSlotIndexOf(1031)).toBe(1);
    expect(hourSlotIndexOf(1130)).toBe(1);
    expect(hourSlotIndexOf(1300)).toBe(2);
    expect(hourSlotIndexOf(1301)).toBe(2);
    expect(hourSlotIndexOf(1400)).toBe(2);
    expect(hourSlotIndexOf(1401)).toBe(3);
    expect(hourSlotIndexOf(1500)).toBe(3);
  });
});

describe('computeHourlyVolumes', () => {
  it('空分时数据返回 4 个未开始时段', () => {
    const slots = computeHourlyVolumes([]);
    expect(slots).toHaveLength(4);
    expect(slots.every((s) => !s.started && s.volume === null && s.changePct === null)).toBe(true);
  });

  it('无今昨对比数据时按 bar 成交量按小时累加，未到时段留空', () => {
    const bars = [
      barAt('2026-12-10', '09:31', 100_000),
      barAt('2026-12-10', '10:30', 250_000),
      barAt('2026-12-10', '10:31', 80_000),
      barAt('2026-12-10', '10:50', 120_000),
    ];
    const slots = computeHourlyVolumes(bars, null);

    expect(slots[0]).toMatchObject({ started: true, inProgress: false, volume: 350_000, changePct: null });
    expect(slots[1]).toMatchObject({ started: true, inProgress: true, volume: 200_000, changePct: null });
    expect(slots[2]).toMatchObject({ started: false, inProgress: false, volume: null, changePct: null });
    expect(slots[3]).toMatchObject({ started: false, inProgress: false, volume: null, changePct: null });
  });

  it('11:30 午休时只展示前 2 个已完成小时，下午两个小时留空', () => {
    const bars = [
      barAt('2026-12-10', '09:35', 10_000),
      barAt('2026-12-10', '10:30', 20_000),
      barAt('2026-12-10', '11:00', 15_000),
      barAt('2026-12-10', '11:30', 25_000),
    ];
    const slots = computeHourlyVolumes(bars);
    expect(slots[0]).toMatchObject({ started: true, inProgress: false, volume: 30_000 });
    expect(slots[1]).toMatchObject({ started: true, inProgress: false, volume: 40_000 });
    expect(slots[2].started).toBe(false);
    expect(slots[3].started).toBe(false);
  });

  it('有同日今昨对比数据时，已结束与进行中小时均按同一分钟口径算较昨同小时变化%', () => {
    // 场景：当前走到 10:50，H0 已完成，H1 进行到 10:50，H2/H3 未开始
    const bars = [
      barAt('2026-12-10', '09:31', 50_000),
      barAt('2026-12-10', '10:30', 50_000),
      barAt('2026-12-10', '10:50', 60_000),
    ];
    const compare = makeCompare('2026-12-10', [
      { hhmm: 930, today_volume: 20_000, prev_volume: 10_000, today_turnover: null, prev_turnover: null },
      { hhmm: 1030, today_volume: 120_000, prev_volume: 100_000, today_turnover: null, prev_turnover: null },
      // H1 截至 10:50：今日增量 = 160k - 120k = 40k；昨日同截至 10:50 增量 = 150k - 100k = 50k -> -20%
      { hhmm: 1050, today_volume: 160_000, prev_volume: 150_000, today_turnover: null, prev_turnover: null },
    ]);

    const slots = computeHourlyVolumes(bars, compare);
    // H0: 120k vs 100k -> +20%
    expect(slots[0].started).toBe(true);
    expect(slots[0].inProgress).toBe(false);
    expect(slots[0].volume).toBe(120_000);
    expect(slots[0].changePct).toBeCloseTo(20, 4);

    // H1: 40k vs 50k -> -20%
    expect(slots[1].started).toBe(true);
    expect(slots[1].inProgress).toBe(true);
    expect(slots[1].volume).toBe(40_000);
    expect(slots[1].changePct).toBeCloseTo(-20, 4);

    expect(slots[2].started).toBe(false);
    expect(slots[3].started).toBe(false);
  });

  it('全天 4 小时之和严格等于今昨成交比的今日累计总量', () => {
    const bars = [
      barAt('2026-12-10', '10:30', 1),
      barAt('2026-12-10', '11:30', 1),
      barAt('2026-12-10', '14:00', 1),
      barAt('2026-12-10', '15:00', 1),
    ];
    const compare = makeCompare('2026-12-10', [
      { hhmm: 1030, today_volume: 100_000, prev_volume: 80_000, today_turnover: null, prev_turnover: null },
      { hhmm: 1130, today_volume: 170_000, prev_volume: 160_000, today_turnover: null, prev_turnover: null },
      { hhmm: 1400, today_volume: 260_000, prev_volume: 260_000, today_turnover: null, prev_turnover: null },
      { hhmm: 1500, today_volume: 400_000, prev_volume: 360_000, today_turnover: null, prev_turnover: null },
    ]);

    const slots = computeHourlyVolumes(bars, compare);
    expect(slots.map((s) => s.volume)).toEqual([100_000, 70_000, 90_000, 140_000]);
    expect(slots.reduce((acc, s) => acc + (s.volume ?? 0), 0)).toBe(400_000);
    // H0: 100/80 (+25%), H1: 70/80 (-12.5%), H2: 90/100 (-10%), H3: 140/100 (+40%)
    expect(slots[0].changePct).toBeCloseTo(25, 4);
    expect(slots[1].changePct).toBeCloseTo(-12.5, 4);
    expect(slots[2].changePct).toBeCloseTo(-10, 4);
    expect(slots[3].changePct).toBeCloseTo(40, 4);
  });

  it('对比数据日期不匹配时回退到分时 bar 累加且不产出错配百分比', () => {
    const bars = [barAt('2026-12-09', '10:00', 55_000)];
    const compare = makeCompare('2026-12-10', [
      { hhmm: 1000, today_volume: 999_000, prev_volume: 100_000, today_turnover: null, prev_turnover: null },
    ]);
    const slots = computeHourlyVolumes(bars, compare);
    expect(slots[0]).toMatchObject({ started: true, volume: 55_000, changePct: null });
  });

  it('昨日同小时成交量为 0 时 changePct 置 null（不产生 Infinity / NaN）', () => {
    const bars = [barAt('2026-12-10', '10:00', 50_000)];
    const compare = makeCompare('2026-12-10', [
      { hhmm: 1000, today_volume: 50_000, prev_volume: 0, today_turnover: null, prev_turnover: null },
    ]);
    const slots = computeHourlyVolumes(bars, compare);
    expect(slots[0].volume).toBe(50_000);
    expect(slots[0].changePct).toBeNull();
  });

  it('15s 对比轮询尚未追上刚进入的新小时时，平滑回退到分时 bar 累加', () => {
    const bars = [
      barAt('2026-12-10', '10:30', 100_000),
      barAt('2026-12-10', '10:31', 12_000),
    ];
    // compare 仍停在 10:30
    const compare = makeCompare('2026-12-10', [
      { hhmm: 1030, today_volume: 105_000, prev_volume: 100_000, today_turnover: null, prev_turnover: null },
    ]);
    const slots = computeHourlyVolumes(bars, compare);
    expect(slots[0]).toMatchObject({ started: true, volume: 105_000 });
    expect(slots[0].changePct).toBeCloseTo(5, 4);
    expect(slots[1]).toMatchObject({ started: true, inProgress: true, volume: 12_000, changePct: null });
  });

  it('13:00 零成交快照遇到 13:01 已有分时 bar 时，不把第 3 小时短暂显示成 0', () => {
    const bars = [
      barAt('2026-12-10', '11:30', 100_000),
      barAt('2026-12-10', '13:01', 18_000),
    ];
    const compare = makeCompare('2026-12-10', [
      { hhmm: 1030, today_volume: 60_000, prev_volume: 50_000, today_turnover: null, prev_turnover: null },
      { hhmm: 1130, today_volume: 100_000, prev_volume: 90_000, today_turnover: null, prev_turnover: null },
      { hhmm: 1300, today_volume: 100_000, prev_volume: 90_000, today_turnover: null, prev_turnover: null },
    ]);
    const slots = computeHourlyVolumes(bars, compare);
    expect(slots[2]).toMatchObject({ started: true, inProgress: true, volume: 18_000, changePct: null });
  });
});

describe('formatHourlyChangePct', () => {
  it('按整数百分比格式化，颜色方向与四舍五入结果一致且不出现 -0%', () => {
    expect(formatHourlyChangePct(18.4)).toEqual({ text: '+18%', tone: 'up' });
    expect(formatHourlyChangePct(-12.6)).toEqual({ text: '-13%', tone: 'down' });
    expect(formatHourlyChangePct(0.3)).toEqual({ text: '0%', tone: 'neutral' });
    expect(formatHourlyChangePct(-0.4)).toEqual({ text: '0%', tone: 'neutral' });
    expect(formatHourlyChangePct(0)).toEqual({ text: '0%', tone: 'neutral' });
    expect(formatHourlyChangePct(null)).toBeNull();
    expect(formatHourlyChangePct(Number.NaN)).toBeNull();
  });
});

describe('hourlyPartitionCoords', () => {
  it('1 分钟线与 5 分钟线的 3 条分区线严格四等分整日横轴', () => {
    // 1 分钟线：720px / 240 格 = 3px/格
    const m1 = hourlyPartitionCoords(0, 720, 3, 1);
    expect(m1.dividers).toEqual([180, 360, 540]);
    expect(m1.bounds).toEqual([0, 180, 360, 540, 720]);

    // 5 分钟线：720px / 48 格 = 15px/格
    const m5 = hourlyPartitionCoords(10, 720, 15, 5);
    expect(m5.dividers).toEqual([190, 370, 550]);
    expect(m5.bounds).toEqual([10, 190, 370, 550, 730]);
  });
});
