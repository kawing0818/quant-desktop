import { describe, expect, it } from 'vitest';
import {
  DAILY_MA_PERIODS,
  INDEX_NEARBY_MA_PERIODS,
  chooseMiniTagAnchorX,
  chooseMiniTagDesiredY,
  computeDailyMAs,
  evaluateMaProximity,
  expandRangeWithNearbyMAs,
  extractPriorDailyCloses,
  trimPriorClosesForQuote,
  isMaInPriceRange,
  isPointerNearRect,
  layoutNearbyMaPills,
  nearbyMaPeriodsFor,
  selectClosestMa,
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

  it('严格升序快路径、末尾重复日期、乱序日期与无效价格结果一致', () => {
    const ascending = [
      { date: '2026-12-01', close: 10 },
      { date: '2026-12-02', close: 11 },
      { date: '2026-12-03', close: 12 },
      { date: '2026-12-04', close: 13 },
    ];
    expect(extractPriorDailyCloses(ascending, '2026-12-04')).toEqual([10, 11, 12]);

    const dupTail = [
      { date: '2026-12-01', close: 10 },
      { date: '2026-12-02', close: 11 },
      { date: '2026-12-02', close: 11.8 },
      { date: '2026-12-03', close: 12 },
    ];
    expect(extractPriorDailyCloses(dupTail, '2026-12-04')).toEqual([10, 11.8, 12]);

    const shuffledWithInvalid = [
      { date: '2026-12-01', close: 10 },
      { date: '2026-12-03', close: 12 },
      { date: '2026-12-02', close: -1 },
      { date: '2026-12-02', close: 11 },
      { date: '2026-12-03', close: 12.5 },
      { date: '2026-12-01', close: 10.2 },
    ];
    expect(extractPriorDailyCloses(shuffledWithInvalid, '2026-12-04')).toEqual([10.2, 11, 12.5]);
  });
});

describe('computeDailyMAs', () => {
  it('按最新价动态合成 MA5/10/20/30/60/120，色槽顺序与周期一致', () => {
    // 119 个历史交易日收盘价全为 10，现价为 15
    const prior = Array.from({ length: 119 }, () => 10);
    const levels = computeDailyMAs(prior, 15);

    expect(levels.map((l) => l.period)).toEqual([...DAILY_MA_PERIODS]);
    expect(levels.map((l) => l.label)).toEqual(['MA5', 'MA10', 'MA20', 'MA30', 'MA60', 'MA120']);
    expect(levels.map((l) => l.colorIndex)).toEqual([0, 1, 2, 3, 4, 5]);
    expect(levels[0].value).toBeCloseTo((40 + 15) / 5, 6);
    expect(levels[1].value).toBeCloseTo((90 + 15) / 10, 6);
    expect(levels[3].value).toBeCloseTo((290 + 15) / 30, 6);
    expect(levels[5].value).toBeCloseTo((1190 + 15) / 120, 6);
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

  it('指数候选周期剔除 MA5 且仍保持与 K 线一致的色槽索引', () => {
    expect(nearbyMaPeriodsFor('s_sh000001', 'index')).toEqual(INDEX_NEARBY_MA_PERIODS);
    expect(nearbyMaPeriodsFor('sz399006')).toEqual(INDEX_NEARBY_MA_PERIODS);
    expect(nearbyMaPeriodsFor('sh600519', 'stock')).toEqual(DAILY_MA_PERIODS);

    const prior = Array.from({ length: 119 }, () => 3000);
    const levels = computeDailyMAs(prior, 3050, nearbyMaPeriodsFor('s_sh000001', 'index'));
    expect(levels.map((l) => l.label)).toEqual(['MA10', 'MA20', 'MA30', 'MA60', 'MA120']);
    expect(levels.map((l) => l.colorIndex)).toEqual([1, 2, 3, 4, 5]);
  });
});

describe('selectNearbyMAs', () => {
  const sample: DailyMaLevel[] = [
    { period: 5, label: 'MA5', value: 10.2, colorIndex: 0 },
    { period: 10, label: 'MA10', value: 10.5, colorIndex: 1 },
    { period: 20, label: 'MA20', value: 9.8, colorIndex: 2 },
    { period: 30, label: 'MA30', value: 9.5, colorIndex: 3 },
    { period: 60, label: 'MA60', value: 9.2, colorIndex: 4 },
    { period: 120, label: 'MA120', value: 8.5, colorIndex: 5 },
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

  it('均线在合理扩展幅度（默认 8%）内时以昨收为中心对称扩展并留少量呼吸余量', () => {
    const res = expandRangeWithNearbyMAs(
      { from: 9.9, to: 10.1 },
      10.0,
      { upper: mk('MA5', 10.4), lower: mk('MA20', 9.9) },
    );
    expect(res.to).toBeCloseTo(10.0 + 0.4 * 1.06, 6);
    expect(res.from).toBeCloseTo(10.0 - 0.4 * 1.06, 6);
  });

  it('极远端均线超出扩展上限时不撑爆纵轴，避免压扁分时曲线', () => {
    const res = expandRangeWithNearbyMAs(
      { from: 9.9, to: 10.1 },
      10.0,
      { upper: mk('MA120', 13.5), lower: mk('MA5', 9.7) },
    );
    expect(res.to).toBeCloseTo(10.0 + 0.3 * 1.06, 6);
    expect(res.from).toBeCloseTo(10.0 - 0.3 * 1.06, 6);
  });

  it('已在基础区间内的均线不收缩纵轴', () => {
    const res = expandRangeWithNearbyMAs(
      { from: 9.2, to: 10.8 },
      10.0,
      { upper: mk('MA5', 10.2), lower: mk('MA10', 9.9) },
    );
    expect(res).toEqual({ from: 9.2, to: 10.8 });
  });

  it('传入 limitRate 时：已吸附涨跌停不因板外均线撑破 ±涨跌停；板内接近涨跌停的余量亦封顶于涨跌停', () => {
    const snapped = expandRangeWithNearbyMAs(
      { from: 9.0, to: 11.0 },
      10.0,
      { upper: mk('MA60', 11.3), lower: mk('MA20', 10.7) },
      { limitRate: 0.1 },
    );
    expect(snapped).toEqual({ from: 9.0, to: 11.0 });

    // 5% ST 股：+6% 均线在板外，不纳入
    const stBlocked = expandRangeWithNearbyMAs(
      { from: 9.9, to: 10.1 },
      10.0,
      { upper: mk('MA10', 10.6), lower: null },
      { limitRate: 0.05 },
    );
    expect(stBlocked).toEqual({ from: 9.9, to: 10.1 });

    // 10% 票基础区间 ±2%，MA 在 +9.8%（板内）：扩展带余量但不超过 ±10%
    const nearLimit = expandRangeWithNearbyMAs(
      { from: 9.8, to: 10.2 },
      10.0,
      { upper: mk('MA20', 10.98), lower: null },
      { limitRate: 0.1 },
    );
    expect(nearLimit).toEqual({ from: 9.0, to: 11.0 });
  });

  it('上下均线求扩展区间与顺序无关', () => {
    const a = expandRangeWithNearbyMAs(
      { from: 9.9, to: 10.1 },
      10.0,
      { upper: mk('MA5', 10.5), lower: mk('MA20', 9.49) },
    );
    const b = expandRangeWithNearbyMAs(
      { from: 9.9, to: 10.1 },
      10.0,
      { upper: mk('MA5', 10.51), lower: mk('MA20', 9.5) },
    );
    expect(a.to - 10).toBeCloseTo(b.to - 10, 6);
    expect(10 - a.from).toBeCloseTo(10 - b.from, 6);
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

describe('isMaInPriceRange & chooseMiniTagDesiredY & isPointerNearRect', () => {
  it('isMaInPriceRange 准确判断均线是否落在扩展后的纵轴区间内', () => {
    const range = { from: 9.7, to: 10.3 };
    expect(isMaInPriceRange({ period: 5, label: 'MA5', value: 10.3, colorIndex: 0 }, range)).toBe(true);
    expect(isMaInPriceRange({ period: 20, label: 'MA20', value: 9.7, colorIndex: 2 }, range)).toBe(true);
    expect(isMaInPriceRange({ period: 120, label: 'MA120', value: 12.5, colorIndex: 5 }, range)).toBe(false);
    expect(isMaInPriceRange({ period: 120, label: 'MA120', value: NaN, colorIndex: 5 }, range)).toBe(false);
  });

  it('无曲线干扰时保持优先侧；优先侧被曲线穿过时自动翻到更空旷的另一侧', () => {
    // 无曲线采样点：upper 保持在线上方 (100 - 13 - 2 = 85)
    expect(
      chooseMiniTagDesiredY({
        lineY: 100,
        preferredSide: 'above',
        tagHeight: 13,
        lineGap: 2,
        minY: 20,
        maxBottomY: 200,
        curveYs: [],
      }),
    ).toBe(85);

    // 线上方 [85..98] 有黄色领先线穿过，线下方 [102..115] 空旷 → 自动翻到下方 102
    expect(
      chooseMiniTagDesiredY({
        lineY: 100,
        preferredSide: 'above',
        tagHeight: 13,
        lineGap: 2,
        minY: 20,
        maxBottomY: 200,
        curveYs: [88, 91, 94],
      }),
    ).toBe(102);

    // 优先侧贴近顶部越界时自动翻到下方，不强压顶部 tooltip
    expect(
      chooseMiniTagDesiredY({
        lineY: 26,
        preferredSide: 'above',
        tagHeight: 13,
        lineGap: 2,
        minY: 20,
        maxBottomY: 200,
        curveYs: [],
      }),
    ).toBe(28);

    // 优先侧贴近底部越界时自动翻到上方
    expect(
      chooseMiniTagDesiredY({
        lineY: 194,
        preferredSide: 'below',
        tagHeight: 13,
        lineGap: 2,
        minY: 20,
        maxBottomY: 200,
        curveYs: [],
      }),
    ).toBe(179);
  });

  it('成本胶囊默认靠左；左侧被分时线穿过时挪到最近空隙，并在让开后保持稳定', () => {
    const base = {
      preferredX: 48,
      minX: 48,
      maxX: 400,
      lineY: 100,
      tagHeight: 14,
      lineGap: 2,
      minY: 20,
      maxBottomY: 220,
      preferredSide: 'above' as const,
    };
    // 曲线离成本线很远：留在左侧默认位
    expect(
      chooseMiniTagAnchorX({
        ...base,
        curveYsAt: () => [40],
      }),
    ).toBe(48);

    // 左侧价线同时穿过上下两侧（早盘陡跌穿过成本线），右侧空白可以放下
    const blockedOnLeft = (x: number) => (x < 160 ? [92, 108] : []);
    expect(
      chooseMiniTagAnchorX({
        ...base,
        curveYsAt: blockedOnLeft,
      }),
    ).toBe(160);

    // 已经让到 240 且那里仍然空着：不要跟着每根新 bar 往更近的空隙爬
    expect(
      chooseMiniTagAnchorX({
        ...base,
        lastAnchorX: 240,
        curveYsAt: blockedOnLeft,
      }),
    ).toBe(240);

    // 左侧明显空出来之后回到默认位
    expect(
      chooseMiniTagAnchorX({
        ...base,
        lastAnchorX: 240,
        curveYsAt: () => [40],
      }),
    ).toBe(48);

    // 旧位置被新的分时挡住，但默认位只是勉强空出：留在旁边的空隙，不立刻弹回左侧
    expect(
      chooseMiniTagAnchorX({
        ...base,
        lastAnchorX: 240,
        curveYsAt: (x) => {
          if (Math.abs(x - 240) <= 1) return [92, 108];
          if (Math.abs(x - 48) <= 1) return [96];
          return [];
        },
      }),
    ).toBe(64);
  });

  it('整段都贴着成本线时，选挡住最少的位置而不是钉死在左侧', () => {
    const x = chooseMiniTagAnchorX({
      preferredX: 40,
      minX: 40,
      maxX: 200,
      lineY: 100,
      tagHeight: 14,
      lineGap: 2,
      minY: 20,
      maxBottomY: 220,
      preferredSide: 'above',
      curveYsAt: (tagX) => (tagX < 180 ? [90, 100, 110] : [100]),
    });
    expect(x).toBeGreaterThanOrEqual(180);
    expect(x).toBeLessThanOrEqual(200);
  });

  it('isPointerNearRect 正确处理容差边界与空值', () => {
    const rect = { x: 460, y: 80, width: 32, height: 13 };
    expect(isPointerNearRect({ x: 470, y: 85 }, rect, 28, 18)).toBe(true);
    expect(isPointerNearRect({ x: 432, y: 62 }, rect, 28, 18)).toBe(true); // 恰好在左/上外扩边界上
    expect(isPointerNearRect({ x: 431, y: 85 }, rect, 28, 18)).toBe(false);
    expect(isPointerNearRect({ x: 470, y: 112 }, rect, 28, 18)).toBe(false);
    expect(isPointerNearRect(null, rect)).toBe(false);
    expect(isPointerNearRect({ x: 470, y: 85 }, null)).toBe(false);
  });
});

describe('trimPriorClosesForQuote + extractPriorDailyCloses', () => {
  const run = (bars: { date: string; close: number }[], today: string, prevClose?: number) =>
    trimPriorClosesForQuote(extractPriorDailyCloses(bars, today), prevClose);

  it('交易日内剔除今日 bar，保留严格早于今日的历史收盘价', () => {
    const bars = [
      { date: '2026-12-09', close: 10.0 },
      { date: '2026-12-10', close: 10.5 },
      { date: '2026-12-11', close: 11.0 },
    ];
    expect(run(bars, '2026-12-11', 10.5)).toEqual([10.0, 10.5]);
  });

  it('周末/节假日时通过 prevClose 识别最后一根已是报价当日，避免重复计入周五', () => {
    const bars = [
      { date: '2026-12-09', close: 10.0 },
      { date: '2026-12-10', close: 10.5 },
      { date: '2026-12-11', close: 11.0 },
    ];
    expect(run(bars, '2026-12-12', 10.5)).toEqual([10.0, 10.5]);
  });

  it('盘中日 K 尚未包含今日 bar 时保留最后一根（即昨收）', () => {
    const bars = [
      { date: '2026-12-09', close: 10.0 },
      { date: '2026-12-10', close: 10.5 },
    ];
    expect(run(bars, '2026-12-11', 10.5)).toEqual([10.0, 10.5]);
  });
});

describe('selectClosestMa & evaluateMaProximity', () => {
  const levels: DailyMaLevel[] = [
    { period: 5, label: 'MA5', value: 10.3, colorIndex: 0 },
    { period: 20, label: 'MA20', value: 9.85, colorIndex: 2 },
    { period: 60, label: 'MA60', value: 10.15, colorIndex: 4 },
  ];

  it('选出距现价绝对距离最近的一条，等距时优先短周期', () => {
    expect(selectClosestMa(levels, 10.0)?.label).toBe('MA20'); // |9.85-10| === |10.15-10|，MA20 < MA60
    expect(selectClosestMa(levels, 10.2)?.label).toBe('MA60');
  });

  it('按阈值区分两级警示（L1 常规 / L2 触线）与 withinThreshold，乖离率现价在均线上方为正、下方为负', () => {
    const upTouch = evaluateMaProximity({ period: 60, label: 'MA60', value: 10.08, colorIndex: 4 }, 10.0, 2);
    expect(upTouch.side).toBe('resistance');
    expect(upTouch.distancePct).toBeLessThan(0);
    expect(upTouch.withinThreshold).toBe(true);
    expect(upTouch.level).toBe(2);

    const downTouch = evaluateMaProximity({ period: 20, label: 'MA20', value: 9.91, colorIndex: 2 }, 10.0, 2);
    expect(downTouch.side).toBe('support');
    expect(downTouch.distancePct).toBeGreaterThan(0);
    expect(downTouch.withinThreshold).toBe(true);
    expect(downTouch.level).toBe(2);

    const downNear = evaluateMaProximity({ period: 20, label: 'MA20', value: 9.85, colorIndex: 2 }, 10.0, 2);
    expect(downNear.side).toBe('support');
    expect(downNear.distancePct).toBeGreaterThan(0);
    expect(downNear.withinThreshold).toBe(true);
    expect(downNear.level).toBe(1);

    const far = evaluateMaProximity({ period: 120, label: 'MA120', value: 10.25, colorIndex: 5 }, 10.0, 2);
    expect(far.distancePct).toBeLessThan(0);
    expect(far.withinThreshold).toBe(false);
    expect(far.level).toBe(1);
  });

  it('不同阈值档位（1% / 2% / 3%）触线边界均为阈值一半（0.5% / 1.0% / 1.5%）', () => {
    const ma10 = { period: 5, label: 'MA5', value: 10.0, colorIndex: 0 };
    // 现价 9.88 相对 MA=10.00 为 -1.20%：1% 档超阈值(L1)，2% 档在阈值内(L1)，3% 档落在 <= 1.5% 内触线(L2)
    expect(evaluateMaProximity(ma10, 9.88, 1)).toMatchObject({ withinThreshold: false, level: 1 });
    expect(evaluateMaProximity(ma10, 9.88, 2)).toMatchObject({ withinThreshold: true, level: 1 });
    expect(evaluateMaProximity(ma10, 9.88, 3)).toMatchObject({ withinThreshold: true, level: 2 });

    // 正负恰好 0.5%：1% 档均稳定触线(2)；0.6% 为阈值内常规(1)；1.0% 恰踩阈值边界
    expect(evaluateMaProximity(ma10, 10.05, 1)).toMatchObject({ withinThreshold: true, level: 2 });
    expect(evaluateMaProximity(ma10, 9.95, 1)).toMatchObject({ withinThreshold: true, level: 2 });
    expect(evaluateMaProximity(ma10, 10.06, 1)).toMatchObject({ withinThreshold: true, level: 1 });
    expect(evaluateMaProximity(ma10, 10.1, 1)).toMatchObject({ withinThreshold: true, level: 1 });
    expect(evaluateMaProximity(ma10, 10.11, 1)).toMatchObject({ withinThreshold: false, level: 1 });
  });
});
