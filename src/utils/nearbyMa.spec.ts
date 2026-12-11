import { describe, expect, it } from 'vitest';
import {
  DAILY_MA_PERIODS,
  computeDailyMAs,
  expandRangeWithNearbyMAs,
  extractPriorDailyCloses,
  layoutNearbyMaPills,
  selectNearbyMAs,
  type DailyMaLevel,
} from './nearbyMa';

describe('extractPriorDailyCloses', () => {
  it('只保留严格早于当前分时交易日的收盘价，并按日期升序去重', () => {
    const bars = [
      { date: '2026-12-11', close: 15 }, // 当日，应剔除
      { date: '2026-12-09', close: 11 },
      { date: '2026-12-10', close: 12 },
      { date: '2026-12-08', close: 10 },
      { date: '2026-12-09', close: 11.5 }, // 重复日期保后者
      { date: '2026-12-07', close: 0 }, // 无效价格剔除
    ];
    expect(extractPriorDailyCloses(bars, '2026-12-11')).toEqual([10, 11.5, 12]);
  });

  it('带时间后缀的日期字符串按前 10 位切分，sessionDate 为空返回空数组', () => {
    const bars = [
      { date: '2026-12-09 15:00', close: 9.8 },
      { date: '2026-12-10 15:00', close: 10.2 },
    ];
    expect(extractPriorDailyCloses(bars, '2026-12-10')).toEqual([9.8]);
    expect(extractPriorDailyCloses(bars, '')).toEqual([]);
  });
});

describe('computeDailyMAs', () => {
  it('按最新价动态合成 MA5/10/20/60/120，色槽顺序与周期一致', () => {
    // 119 个历史交易日收盘价全为 10，现价为 15
    const prior = Array.from({ length: 119 }, () => 10);
    const levels = computeDailyMAs(prior, 15);

    expect(levels.map((l) => l.period)).toEqual([...DAILY_MA_PERIODS]);
    expect(levels.map((l) => l.label)).toEqual(['MA5', 'MA10', 'MA20', 'MA60', 'MA120']);
    expect(levels.map((l) => l.colorIndex)).toEqual([0, 1, 2, 3, 4]);
    expect(levels[0].value).toBeCloseTo((40 + 15) / 5, 6);
    expect(levels[1].value).toBeCloseTo((90 + 15) / 10, 6);
    expect(levels[4].value).toBeCloseTo((1190 + 15) / 120, 6);
  });

  it('次新股历史不足时自动跳过长周期均线', () => {
    const prior = Array.from({ length: 12 }, () => 20); // 可算 MA5/MA10，不够 MA20
    const levels = computeDailyMAs(prior, 20);
    expect(levels.map((l) => l.label)).toEqual(['MA5', 'MA10']);
  });

  it('现价非法时返回空列表', () => {
    const prior = Array.from({ length: 20 }, () => 10);
    expect(computeDailyMAs(prior, 0)).toEqual([]);
    expect(computeDailyMAs(prior, NaN)).toEqual([]);
  });
});

describe('selectNearbyMAs', () => {
  const sample: DailyMaLevel[] = [
    { period: 5, label: 'MA5', value: 10.2, colorIndex: 0 },
    { period: 10, label: 'MA10', value: 10.5, colorIndex: 1 },
    { period: 20, label: 'MA20', value: 9.8, colorIndex: 2 },
    { period: 60, label: 'MA60', value: 9.2, colorIndex: 3 },
    { period: 120, label: 'MA120', value: 8.5, colorIndex: 4 },
  ];

  it('选取离现价最近的上方与下方两条均线', () => {
    const { upper, lower } = selectNearbyMAs(sample, 10.0);
    expect(upper?.label).toBe('MA5');
    expect(lower?.label).toBe('MA20');
  });

  it('所有均线都在下方时 upper 为 null，只返回最近的下方均线', () => {
    const { upper, lower } = selectNearbyMAs(sample, 11.0);
    expect(upper).toBeNull();
    expect(lower?.label).toBe('MA10');
  });

  it('所有均线都在上方时 lower 为 null，只返回最近的上方均线', () => {
    const { upper, lower } = selectNearbyMAs(sample, 8.0);
    expect(upper?.label).toBe('MA120');
    expect(lower).toBeNull();
  });

  it('均线恰等于现价时归入 upper 且不重复占 lower，同价优先短周期', () => {
    const tied: DailyMaLevel[] = [
      { period: 10, label: 'MA10', value: 10.0, colorIndex: 1 },
      { period: 5, label: 'MA5', value: 10.0, colorIndex: 0 },
      { period: 20, label: 'MA20', value: 9.8, colorIndex: 2 },
    ];
    const { upper, lower } = selectNearbyMAs(tied, 10.0);
    expect(upper?.label).toBe('MA5');
    expect(lower?.label).toBe('MA20');
  });
});

describe('expandRangeWithNearbyMAs', () => {
  const mk = (label: string, value: number): DailyMaLevel => ({
    period: 5,
    label,
    value,
    colorIndex: 0,
  });

  it('均线在合理扩展幅度（默认 8%）内时纳入纵轴区间', () => {
    const res = expandRangeWithNearbyMAs(
      { from: 9.9, to: 10.1 },
      10.0,
      { upper: mk('MA5', 10.4), lower: mk('MA20', 9.6) },
    );
    expect(res).toEqual({ from: 9.6, to: 10.4 });
  });

  it('极远端均线超出扩展上限时不撑爆纵轴，避免压扁分时曲线', () => {
    const res = expandRangeWithNearbyMAs(
      { from: 9.9, to: 10.1 },
      10.0,
      { upper: mk('MA120', 13.5), lower: mk('MA5', 9.7) },
    );
    expect(res).toEqual({ from: 9.7, to: 10.1 });
  });

  it('已在基础区间内的均线不收缩纵轴', () => {
    const res = expandRangeWithNearbyMAs(
      { from: 9.5, to: 10.8 },
      10.0,
      { upper: mk('MA5', 10.2), lower: mk('MA10', 9.9) },
    );
    expect(res).toEqual({ from: 9.5, to: 10.8 });
  });
});

describe('layoutNearbyMaPills', () => {
  it('上下标签距离足够时保持各自期望位置', () => {
    expect(
      layoutNearbyMaPills({
        upperDesiredY: 40,
        lowerDesiredY: 120,
        pillHeight: 16,
        minY: 20,
        maxBottomY: 200,
      }),
    ).toEqual({ upperY: 40, lowerY: 120 });
  });

  it('上下均线极近导致标签碰撞时自动错开且仍在安全区内', () => {
    const res = layoutNearbyMaPills({
      upperDesiredY: 95,
      lowerDesiredY: 100,
      pillHeight: 16,
      minY: 20,
      maxBottomY: 200,
      gap: 2,
    });
    expect(res.upperY).not.toBeNull();
    expect(res.lowerY).not.toBeNull();
    expect(res.lowerY! - res.upperY!).toBeGreaterThanOrEqual(18);
    expect(res.upperY!).toBeGreaterThanOrEqual(20);
    expect(res.lowerY! + 16).toBeLessThanOrEqual(200);
  });

  it('期望坐标越界时钳到安全区域', () => {
    const res = layoutNearbyMaPills({
      upperDesiredY: 5,
      lowerDesiredY: 195,
      pillHeight: 16,
      minY: 20,
      maxBottomY: 200,
    });
    expect(res).toEqual({ upperY: 20, lowerY: 184 });
  });
});
