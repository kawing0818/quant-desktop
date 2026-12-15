import { describe, expect, it } from 'vitest';
import {
  COST_LINE_COLOR_DARK,
  COST_LINE_COLOR_LIGHT,
  buildCostLineDisplay,
  costLineColor,
  expandRangeWithCostLine,
  formatCostLevelLabel,
  isCostInPriceRange,
  resolvePriceLevelTagX,
} from './costLine';

describe('costLine', () => {
  it('按深浅主题返回独立的高辨识成本线配色', () => {
    expect(costLineColor('dark')).toBe(COST_LINE_COLOR_DARK);
    expect(costLineColor('light')).toBe(COST_LINE_COLOR_LIGHT);
    expect(COST_LINE_COLOR_DARK).not.toBe(COST_LINE_COLOR_LIGHT);
  });

  it('expandRangeWithCostLine 仅对温和偏离内的成本价对称扩展，远端成本不撑爆分时纵轴', () => {
    // 昨收 10，当日波动 ±2% -> [9.8, 10.2]
    const base = { from: 9.8, to: 10.2 };

    // 成本已在当前区间内：不动
    expect(expandRangeWithCostLine(base, 10, 10.1)).toEqual(base);

    // 成本 10.5（偏离 5%，落在 2%+8%=10% 内且未超 10% 涨停）：对称扩展并带 1.06 余量
    const mild = expandRangeWithCostLine(base, 10, 10.5, { limitRate: 0.1 });
    expect(mild.to).toBeCloseTo(10.53, 4);
    expect(mild.from).toBeCloseTo(9.47, 4);
    expect(isCostInPriceRange(10.5, mild)).toBe(true);

    // 成本 10.98（偏离 9.8%，1.06 倍会超涨停 11.00）：封顶在 ±涨跌停 [9.0, 11.0]
    const nearLimit = expandRangeWithCostLine(base, 10, 10.98, { limitRate: 0.1 });
    expect(nearLimit.to).toBeCloseTo(11.0, 4);
    expect(nearLimit.from).toBeCloseTo(9.0, 4);

    // 深套成本 13.5（+35% 远超 8% 上限与涨停）：不撑爆纵轴，维持原区间
    const far = expandRangeWithCostLine(base, 10, 13.5, { limitRate: 0.1 });
    expect(far).toEqual(base);
    expect(isCostInPriceRange(13.5, far)).toBe(false);

    // 无效成本：原样返回
    expect(expandRangeWithCostLine(base, 10, null)).toEqual(base);
    expect(expandRangeWithCostLine(base, 10, 0)).toEqual(base);
  });

  it('buildCostLineDisplay 正确生成价位、盈亏% 与超界方向（支持 3 位小数 ETF）', () => {
    const inside = buildCostLineDisplay({
      costPrice: 3.852,
      currentPrice: 3.929,
      precision: 3,
      range: { from: 3.8, to: 4.0 },
    });
    expect(inside).not.toBeNull();
    expect(inside!.priceText).toBe('3.852');
    expect(inside!.pnlText).toBe('+2.00%');
    expect(inside!.tone).toBe('up');
    expect(inside!.inRange).toBe(true);
    expect(inside!.direction).toBe('inside');

    const above = buildCostLineDisplay({
      costPrice: 25.0,
      currentPrice: 20.0,
      precision: 2,
      range: { from: 19.0, to: 21.0 },
    });
    expect(above!.inRange).toBe(false);
    expect(above!.direction).toBe('above');
    expect(above!.tone).toBe('down');
    expect(above!.pnlText).toBe('-20.00%');

    const below = buildCostLineDisplay({
      costPrice: 12.0,
      currentPrice: 20.0,
      precision: 2,
      range: { from: 19.0, to: 21.0 },
    });
    expect(below!.inRange).toBe(false);
    expect(below!.direction).toBe('below');
    expect(below!.tone).toBe('up');
    expect(below!.pnlText).toBe('+66.67%');

    expect(
      buildCostLineDisplay({ costPrice: null, currentPrice: 20, precision: 2, range: null }),
    ).toBeNull();
  });

  it('formatCostLevelLabel 正确拼接 K 线成本价与实时盈亏%', () => {
    expect(formatCostLevelLabel(18.6, 19.2, 2)).toBe('成本 18.60 (+3.2%)');
    expect(formatCostLevelLabel(3.852, 3.75, 3)).toBe('成本 3.852 (-2.6%)');
    expect(formatCostLevelLabel(18.6, null, 2)).toBe('成本 18.60');
  });

  it('resolvePriceLevelTagX 在相邻价位接近时自动向右错开，避免胶囊重叠', () => {
    // 无冲突保持最左侧 6px
    expect(resolvePriceLevelTagX(18.6, [])).toBe(6);
    expect(resolvePriceLevelTagX(15.0, [18.6])).toBe(6);

    // 止损 18.4 与成本 18.6 仅差 1.08% (< 2.5%) -> 自动右移一格
    expect(resolvePriceLevelTagX(18.4, [18.6])).toBe(6 + 108);

    // 两条都贴近 -> 再右移一格
    expect(resolvePriceLevelTagX(18.5, [18.6, 18.4])).toBe(6 + 216);
  });
});
