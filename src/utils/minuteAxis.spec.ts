import { describe, expect, it } from 'vitest';
import {
  MINUTE_Y_AXIS_GAP,
  SESSION_MINUTES,
  SESSION_TICKS,
  cnPriceLimitRate,
  inferBarMinutes,
  minuteAxisLayout,
  percentText,
  sessionFits,
  sessionTicks,
  symmetricMinuteRange,
  symmetricPriceTicks,
  tradingMinutesOfDay,
} from './minuteAxis';

/**
 * 分时图横轴排版的契约。
 *
 * 背景：横轴固定一个交易日（09:30–15:00），曲线自左端起、未走到的时段留白。klinecharts
 * 默认按数据根数排版（不够铺满时贴右边），所以格子数、柱宽、右侧留白都得自己算 ——
 * 这几个数算错的表现是「曲线挤在右边」或「柱子与刻度对不上」，都是肉眼看不出原因的那类。
 */

function bars(times: string[]): { timestamp: number }[] {
  return times.map((t) => {
    const [h, m] = t.split(':').map(Number);
    return { timestamp: new Date(2026, 8, 24, h, m).getTime() };
  });
}

/** 09:30 起、每根 1 分钟的 n 根 bar */
function minuteBars(n: number): { timestamp: number }[] {
  return Array.from({ length: n }, (_, i) => {
    const t = 9 * 60 + 30 + i;
    return { timestamp: new Date(2026, 8, 24, Math.floor(t / 60), t % 60).getTime() };
  });
}

/** 09:35 起、每根 5 分钟（新浪分时）的 n 根 bar */
function fiveMinuteBars(n: number): { timestamp: number }[] {
  return Array.from({ length: n }, (_, i) => {
    const t = 9 * 60 + 35 + i * 5;
    return { timestamp: new Date(2026, 8, 24, Math.floor(t / 60), t % 60).getTime() };
  });
}

describe('tradingMinutesOfDay', () => {
  it('按交易时段计数，午休不计', () => {
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 9, 0))).toBe(0); // 开盘前
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 9, 30))).toBe(0);
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 10, 30))).toBe(60);
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 11, 30))).toBe(120);
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 12, 30))).toBe(120); // 午休
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 13, 0))).toBe(120);
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 14, 0))).toBe(180);
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 15, 0))).toBe(SESSION_MINUTES);
    expect(tradingMinutesOfDay(new Date(2026, 8, 24, 16, 0))).toBe(SESSION_MINUTES);
  });
});

describe('inferBarMinutes', () => {
  it('1 分钟线推 1，5 分钟线推 5', () => {
    expect(inferBarMinutes(minuteBars(30))).toBe(1);
    expect(inferBarMinutes(fiveMinuteBars(12))).toBe(5);
  });

  it('午休不算断层：11:30 与 13:01 的相邻差仍是 1 分钟', () => {
    const acrossLunch = bars(['11:29', '11:30', '13:01', '13:02']);
    expect(inferBarMinutes(acrossLunch)).toBe(1);
  });

  it('停牌造成的空洞不拉宽整条横轴（取中位数而非均值）', () => {
    // 10:00 之后停了 60 分钟，均值会被拉到 ~20 分钟
    const halted = bars(['09:58', '09:59', '10:00', '11:00', '11:01', '11:02']);
    expect(inferBarMinutes(halted)).toBe(1);
    // 连续 3 个 5 分钟后混入异常 1 分钟与 20 分钟，中位数仍为 5（验证 firstCount 回填）
    const mostly5 = bars(['09:30', '09:35', '09:40', '09:45', '09:46', '10:06']);
    expect(inferBarMinutes(mostly5)).toBe(5);
  });

  it('数据不足时退回 1 分钟', () => {
    expect(inferBarMinutes([])).toBe(1);
    expect(inferBarMinutes(minuteBars(1))).toBe(1);
    expect(inferBarMinutes(bars(['09:30', '09:30']))).toBe(1);
  });
});

describe('minuteAxisLayout', () => {
  it('一个交易日恰好铺满图宽，曲线自左端起', () => {
    const layout = minuteAxisLayout(720, minuteBars(41));

    expect(layout.slots).toBe(240);
    expect(layout.barSpace).toBe(3); // 720 / 240
    expect(layout.offsetRightDistance).toBe(720 - 41 * 3); // 右侧留白 = 没走到的时段
  });

  it('柱宽按 bar 的分钟跨度换算：一根 bar 占的宽度等于它那几分钟在全天里的占比', () => {
    const minute = minuteAxisLayout(720, minuteBars(41)); // 1 分钟一根
    const five = minuteAxisLayout(720, fiveMinuteBars(9)); // 5 分钟一根

    expect(minute.slots).toBe(240);
    expect(five.slots).toBe(48);
    // 同为 720px 图宽：1 分钟一根时一根 3px，5 分钟一根时一根 15px —— 横向时间尺度一致
    expect(minute.barSpace / 720).toBeCloseTo(1 / SESSION_MINUTES, 6);
    expect(five.barSpace / 720).toBeCloseTo(5 / SESSION_MINUTES, 6);
  });

  it('当天走完（曲线已顶到右边缘）时右侧留白为 0，不出现负留白', () => {
    const full = minuteAxisLayout(720, minuteBars(SESSION_MINUTES + 1));
    expect(full.offsetRightDistance).toBe(0);
  });

  it('宽度未知时不产生 NaN 排版', () => {
    const layout = minuteAxisLayout(0, minuteBars(10));
    expect(layout.barSpace).toBe(0);
    expect(layout.offsetRightDistance).toBe(0);
  });
});

describe('sessionFits', () => {
  it('图宽够铺一整天时为真', () => {
    expect(sessionFits(720, 1)).toBe(true); // 240 格 × 3px
    expect(sessionFits(240, 1)).toBe(true); // 刚好 1px 一格
    expect(sessionFits(48, 5)).toBe(true); // 5 分钟线：48 格 × 1px
  });

  it('柱宽会被 barSpaceLimit.min（1px）卡住时为假 —— 固定刻度得让给 klinecharts', () => {
    expect(sessionFits(239, 1)).toBe(false);
    expect(sessionFits(47, 5)).toBe(false);
  });

  it('宽度或跨度无效时为假', () => {
    expect(sessionFits(0, 1)).toBe(false);
    expect(sessionFits(720, 0)).toBe(false);
  });
});

describe('sessionTicks', () => {
  it('固定五个刻度，收盘贴着右缘但内缩半个标签宽', () => {
    const ticks = sessionTicks(720, 3, 1);

    expect(ticks.map((t) => t.text)).toEqual(SESSION_TICKS.map((t) => t.text));
    expect(ticks[0].coord).toBeGreaterThanOrEqual(16); // 09:30 内缩，否则半个字被裁掉
    expect(ticks[ticks.length - 1].coord).toBeLessThanOrEqual(720 - 16); // 15:00 同理
  });

  it('刻度位置随时间单调递增，中间刻度落在对应时刻的格子上', () => {
    const ticks = sessionTicks(720, 3, 1);
    const coords = ticks.map((t) => t.coord);
    expect([...coords].sort((a, b) => a - b)).toEqual(coords);
    expect(coords[1]).toBeCloseTo(3 * (60 + 0.5), 1); // 10:30 在第 60 格中心
  });

  it('5 分钟线下按格子换算，而不是按分钟数', () => {
    const ticks = sessionTicks(720, 15, 5);
    expect(ticks[1].coord).toBeCloseTo(15 * (60 / 5 + 0.5), 1); // 10:30 = 第 12 格
  });

  it('宽度或柱宽无效时给空列表（调用方据此退回默认刻度）', () => {
    expect(sessionTicks(0, 3, 1)).toEqual([]);
    expect(sessionTicks(720, 0, 1)).toEqual([]);
    expect(sessionTicks(720, 3, 0)).toEqual([]);
  });
});

describe('cnPriceLimitRate', () => {
  it('按板块与名称识别 A 股涨跌停比例', () => {
    expect(cnPriceLimitRate('sh603236', 'CN', '移远通信')).toBe(0.1);
    expect(cnPriceLimitRate('sz000001', 'CN', '平安银行')).toBe(0.1);
    expect(cnPriceLimitRate('sz002415', 'CN', '海康威视')).toBe(0.1);
    expect(cnPriceLimitRate('sh600000', 'CN', '*ST浦发')).toBe(0.05);
    expect(cnPriceLimitRate('sz000002', 'CN', 'ST万科')).toBe(0.05);
    expect(cnPriceLimitRate('sh688981', 'CN', '中芯国际')).toBe(0.2);
    expect(cnPriceLimitRate('sh688001', 'CN', '*ST华兴')).toBe(0.2); // 科创板 ST 仍为 20%
    expect(cnPriceLimitRate('sz300750', 'CN', '宁德时代')).toBe(0.2);
    expect(cnPriceLimitRate('sz301234', 'CN', '*ST创业')).toBe(0.2); // 创业板 ST 仍为 20%
    expect(cnPriceLimitRate('bj920185', 'CN', '北交所股')).toBe(0.3);
  });

  it('区分 10% 普通 ETF/LOF 与 20% 科创/创业/双创/北证 ETF', () => {
    expect(cnPriceLimitRate('sh510300', 'CN', '沪深300ETF')).toBe(0.1);
    expect(cnPriceLimitRate('sz161725', 'CN', '白酒LOF')).toBe(0.1);
    expect(cnPriceLimitRate('sh588000', 'CN', '科创50ETF')).toBe(0.2);
    expect(cnPriceLimitRate('sz159915', 'CN', '创业板ETF')).toBe(0.2);
    expect(cnPriceLimitRate('sz159781', 'CN', '双创50ETF')).toBe(0.2);
  });

  it('指数、无涨跌幅新股（N/C）与非 A 股返回 null', () => {
    expect(cnPriceLimitRate('s_sh000001', 'CN', '上证指数')).toBeNull();
    expect(cnPriceLimitRate('sz399006', 'CN', '创业板指')).toBeNull();
    expect(cnPriceLimitRate('bj899050', 'CN', '北证50')).toBeNull();
    expect(cnPriceLimitRate('sh603999', 'CN', 'N强邦')).toBeNull();
    expect(cnPriceLimitRate('sz301999', 'CN', 'C影石')).toBeNull();
    expect(cnPriceLimitRate('AAPL', 'US', 'Apple')).toBeNull();
    expect(cnPriceLimitRate('00700', 'HK', '腾讯控股')).toBeNull();
  });
});

describe('symmetricMinuteRange', () => {
  it('截图场景（主板 10% 票涨至 +6.74% >= 6% 阈值）：直接对称吸附到 ±10% 涨跌停', () => {
    const res = symmetricMinuteRange(
      [{ close: 76.93 }, { close: 81.99 }, { close: 81.94, avgPrice: 79.64 }],
      76.81,
      { limitRate: 0.1 },
    );
    expect(res.snappedToLimit).toBe(true);
    expect(res.halfSpan).toBeCloseTo(7.681, 6);
    expect(res.from).toBeCloseTo(69.129, 6);
    expect(res.to).toBeCloseTo(84.491, 6);
  });

  it('阈值边界：10% 票 +5.9% 不吸附并留 15% 呼吸余量，+6.0% 吸附到 ±10%', () => {
    const below = symmetricMinuteRange([{ close: 105.9 }], 100, { limitRate: 0.1 });
    expect(below.snappedToLimit).toBe(false);
    expect(below.halfSpan).toBeCloseTo(5.9 * 1.15, 6);
    expect(below.from).toBeCloseTo(100 - 5.9 * 1.15, 6);
    expect(below.to).toBeCloseTo(100 + 5.9 * 1.15, 6);

    const atThreshold = symmetricMinuteRange([{ close: 106.0 }], 100, { limitRate: 0.1 });
    expect(atThreshold.snappedToLimit).toBe(true);
    expect(atThreshold.from).toBeCloseTo(90, 6);
    expect(atThreshold.to).toBeCloseTo(110, 6);
  });

  it('下跌同样触发对称吸附，且各板块（5% ST / 20% 双创 / 30% 北交所）按各自 60% 阈值生效', () => {
    const down10 = symmetricMinuteRange([{ close: 93.5 }], 100, { limitRate: 0.1 });
    expect(down10.snappedToLimit).toBe(true);
    expect(down10.halfSpan).toBeCloseTo(10, 6);

    expect(symmetricMinuteRange([{ close: 102.9 }], 100, { limitRate: 0.05 }).snappedToLimit).toBe(false);
    expect(symmetricMinuteRange([{ close: 103.0 }], 100, { limitRate: 0.05 })).toMatchObject({
      snappedToLimit: true,
      from: 95,
      to: 105,
    });

    expect(symmetricMinuteRange([{ close: 111.5 }], 100, { limitRate: 0.2 }).snappedToLimit).toBe(false);
    expect(symmetricMinuteRange([{ close: 112.0 }], 100, { limitRate: 0.2 })).toMatchObject({
      snappedToLimit: true,
      from: 80,
      to: 120,
    });

    expect(symmetricMinuteRange([{ close: 117.5 }], 100, { limitRate: 0.3 }).snappedToLimit).toBe(false);
    expect(symmetricMinuteRange([{ close: 118.0 }], 100, { limitRate: 0.3 })).toMatchObject({
      snappedToLimit: true,
      from: 70,
      to: 130,
    });
  });

  it('全天走平时两侧保底 ±1%，免得被放大到满屏', () => {
    const res = symmetricMinuteRange([{ close: 100.1 }, { close: 100.05 }], 100, { limitRate: 0.1 });
    expect(res.snappedToLimit).toBe(false);
    expect(res.from).toBeCloseTo(99, 6);
    expect(res.to).toBeCloseTo(101, 6);
  });

  it('均价线与无效均价处理：均价参与取幅，非数字被忽略', () => {
    const byAvg = symmetricMinuteRange([{ close: 100, avgPrice: 106 }], 100, { limitRate: 0.1 });
    expect(byAvg.snappedToLimit).toBe(true);
    expect(byAvg.to).toBeCloseTo(110, 6);

    const missingAvg = symmetricMinuteRange(
      [{ close: 103, avgPrice: undefined }, { close: 97, avgPrice: NaN }],
      100,
      { limitRate: 0.1 },
    );
    expect(missingAvg.snappedToLimit).toBe(false);
    expect(missingAvg.halfSpan).toBeCloseTo(3 * 1.15, 6);
  });

  it('无涨跌停标的（指数等）永不吸附，始终按最大偏离 × 1.15 对称缩放', () => {
    const res = symmetricMinuteRange([{ close: 3210 }], 3000, { limitRate: null });
    expect(res.snappedToLimit).toBe(false);
    expect(res.halfSpan).toBeCloseTo(210 * 1.15, 6);
  });

  it('实际价格突破推断涨跌停时按真实数据外扩，绝不裁切曲线', () => {
    const res = symmetricMinuteRange([{ close: 114 }], 100, { limitRate: 0.1 });
    expect(res.snappedToLimit).toBe(false);
    expect(res.halfSpan).toBeCloseTo(14 * 1.15, 6);
    expect(res.to).toBeGreaterThan(114);
  });
});

describe('symmetricPriceTicks', () => {
  function applyGap(from: number, to: number, height: number) {
    const span = to - from;
    const topRate = MINUTE_Y_AXIS_GAP.top / height;
    const bottomRate = MINUTE_Y_AXIS_GAP.bottom / height;
    const realFrom = from - span * bottomRate;
    const realTo = to + span * topRate;
    return { realFrom, realRange: realTo - realFrom };
  }

  it('200px 矮主图（双图浮窗）下以 0.00% 锚定出 5 档对称刻度，顶刻度避开 20px tooltip 栏', () => {
    const prev = 76.81;
    const halfSpan = 7.681;
    const { realFrom, realRange } = applyGap(prev - halfSpan, prev + halfSpan, 200);
    const pctTicks = symmetricPriceTicks({
      prevClose: prev,
      halfSpan,
      realFrom,
      realRange,
      height: 200,
      formatValue: (v) => percentText(v, prev),
    });
    const priceTicks = symmetricPriceTicks({
      prevClose: prev,
      halfSpan,
      realFrom,
      realRange,
      height: 200,
      formatValue: (v) => v.toFixed(2),
    });

    expect(pctTicks.map((t) => t.text)).toEqual(['-10.00%', '-5.00%', '0.00%', '+5.00%', '+10.00%']);
    expect(priceTicks.map((t) => t.text)).toEqual(['69.13', '72.97', '76.81', '80.65', '84.49']);
    expect(pctTicks.map((t) => t.coord)).toEqual(priceTicks.map((t) => t.coord));
    // 顶刻度居中绘制（半字高 ~5px），coord >= 25 即可完全避开顶部 ~20px tooltip
    expect(pctTicks[4].coord).toBeGreaterThanOrEqual(25);
    expect(pctTicks[0].coord).toBeLessThanOrEqual(195);
  });

  it('高主图（340px）自动细分为 9 档四等分，极矮视口（90px）退回 3 档', () => {
    const tallGap = applyGap(90, 110, 340);
    const tall = symmetricPriceTicks({
      prevClose: 100,
      halfSpan: 10,
      ...tallGap,
      height: 340,
      formatValue: (v) => percentText(v, 100),
    });
    expect(tall.map((t) => t.text)).toEqual([
      '-10.00%', '-7.50%', '-5.00%', '-2.50%', '0.00%', '+2.50%', '+5.00%', '+7.50%', '+10.00%',
    ]);

    const tinyGap = applyGap(90, 110, 90);
    const tiny = symmetricPriceTicks({
      prevClose: 100,
      halfSpan: 10,
      ...tinyGap,
      height: 90,
      formatValue: (v) => percentText(v, 100),
    });
    expect(tiny.map((t) => t.text)).toEqual(['-10.00%', '0.00%', '+10.00%']);
  });

  it('参数非法时返回空数组', () => {
    expect(
      symmetricPriceTicks({
        prevClose: 0,
        halfSpan: 1,
        realFrom: 0,
        realRange: 2,
        height: 200,
        formatValue: String,
      }),
    ).toEqual([]);
  });
});

describe('percentText', () => {
  it('按昨收换算，正数带 + 号，0 附近不写出 -0.00%', () => {
    expect(percentText(110, 100)).toBe('+10.00%');
    expect(percentText(90, 100)).toBe('-10.00%');
    expect(percentText(100, 100)).toBe('0.00%');
    expect(percentText(100 - 1e-12, 100)).toBe('0.00%');
  });

  it('昨收无效时给空串，不写出 Infinity%', () => {
    expect(percentText(110, 0)).toBe('');
    expect(percentText(110, NaN)).toBe('');
  });
});
