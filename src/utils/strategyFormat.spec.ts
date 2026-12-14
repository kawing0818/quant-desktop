import { describe, expect, it } from 'vitest';
import type { LiveSignal } from '@/types';
import {
  STRATEGY_LOGIC_DOCS,
  formatTickerSignal,
  getStrategyLogicDoc,
  isActionableSignal,
  isEligibleAShare,
  signalSortRank,
} from './strategyFormat';

function sampleSignal(overrides: Partial<LiveSignal> = {}): LiveSignal {
  return {
    code: 'sh600519',
    market: 'CN',
    name: '贵州茅台',
    kind: 'buy',
    strategy: 'trend_pullback',
    strategy_name: '顺势回踩',
    confidence: 'high',
    win_rate: 68.4,
    oos_win_rate: 62.5,
    score: 88,
    current_price: 1520.0,
    reference_price: 1510.0,
    stop_loss_price: 1460.0,
    target_price: 1620.0,
    volume_ratio: 0.85,
    vwap_diff_pct: 0.3,
    market_regime: 'bullish',
    position_pnl_pct: null,
    has_position: false,
    reason: '多头缩量回踩MA10企稳',
    badge_text: '买·回踩',
    updated_at: 1700000000,
    ...overrides,
  };
}

describe('isEligibleAShare', () => {
  it('只纳入 A 股个股，排除 ETF / LOF / 指数 / B 股 / 港美股', () => {
    expect(isEligibleAShare('sh600519', 'CN')).toBe(true);
    expect(isEligibleAShare('sz300750', 'CN')).toBe(true);
    expect(isEligibleAShare('sh688981', 'CN')).toBe(true);
    expect(isEligibleAShare('bj920185', 'CN')).toBe(true);

    expect(isEligibleAShare('sh510300', 'CN')).toBe(false);
    expect(isEligibleAShare('sz159915', 'CN')).toBe(false);
    expect(isEligibleAShare('sz161725', 'CN')).toBe(false);
    expect(isEligibleAShare('sh000001', 'CN')).toBe(false);
    expect(isEligibleAShare('sh900901', 'CN')).toBe(false);
    expect(isEligibleAShare('00700', 'HK')).toBe(false);
  });
});

describe('formatTickerSignal', () => {
  it('off 模式下不渲染任何信号，ETF 永远不渲染', () => {
    expect(formatTickerSignal(sampleSignal(), 'off')).toBeNull();
    expect(formatTickerSignal(sampleSignal({ code: 'sh510300' }), 'always')).toBeNull();
  });

  it('active 模式只展示买点/临近买点/卖点/止损，过滤观望与持有', () => {
    const buy = formatTickerSignal(sampleSignal({ kind: 'buy' }), 'active');
    expect(buy).not.toBeNull();
    expect(buy!.badge).toBe('买·回踩');
    expect(buy!.meta).toBe('68%');
    expect(buy!.rightText).toBe('止1460.00');
    expect(buy!.strong).toBe(true);

    expect(formatTickerSignal(sampleSignal({ kind: 'neutral' }), 'active')).toBeNull();
    expect(formatTickerSignal(sampleSignal({ kind: 'hold' }), 'active')).toBeNull();
  });

  it('always 模式展示持仓浮盈亏与观望状态', () => {
    const hold = formatTickerSignal(
      sampleSignal({
        kind: 'hold',
        badge_text: '持有',
        has_position: true,
        position_pnl_pct: 4.25,
      }),
      'always',
    );
    expect(hold).not.toBeNull();
    expect(hold!.rightText).toBe('盈+4.3%');
    expect(hold!.strong).toBe(false);
  });

  it('优先级排序符合风控顺序', () => {
    expect(isActionableSignal('buy')).toBe(true);
    expect(isActionableSignal('neutral')).toBe(false);
    expect(signalSortRank('stop_loss')).toBeGreaterThan(signalSortRank('buy'));
    expect(signalSortRank('buy')).toBeGreaterThan(signalSortRank('sell'));
    expect(signalSortRank('sell')).toBeGreaterThan(signalSortRank('watch_buy'));
    expect(signalSortRank('watch_buy')).toBeGreaterThan(signalSortRank('hold'));
  });
});

describe('STRATEGY_LOGIC_DOCS', () => {
  it('完整覆盖 3 套策略并均包含买卖与止损止盈说明', () => {
    expect(STRATEGY_LOGIC_DOCS.map((d) => d.id)).toEqual([
      'trend_pullback',
      'volume_breakout',
      'oversold_rebound',
    ]);
    for (const id of ['trend_pullback', 'volume_breakout', 'oversold_rebound'] as const) {
      const doc = getStrategyLogicDoc(id);
      expect(doc.id).toBe(id);
      expect(doc.summary.length).toBeGreaterThan(10);
      expect(doc.entry.length).toBeGreaterThan(10);
      expect(doc.stopLoss.length).toBeGreaterThan(5);
      expect(doc.takeProfit.length).toBeGreaterThan(5);
    }
  });
});
