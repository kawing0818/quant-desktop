import { describe, expect, it } from 'vitest';
import type { LiveSignal, SignalAlertEvent } from '@/types';
import {
  STRATEGY_ENGINE_DOCS,
  STRATEGY_LOGIC_DOCS,
  STRATEGY_PREFERENCE_OPTIONS,
  calcPositionPnlPct,
  compareStrategyTableRows,
  consumePolledSignalAlerts,
  createPolledAlertState,
  defaultStrategyTableSortDir,
  formatDetailSignalStrip,
  formatSignalAlertBanner,
  formatTickerSignal,
  formatTrendSummaryBadge,
  isActionableSignal,
  isEligibleAShare,
  isStrategyEligible,
  isStrongSignal,
  matchesSignalAlertMode,
  signalSortRank,
  sortItemsByPosition,
  sortItemsBySignal,
  strengthTagPriority,
  summarizeGroupSignals,
  supportsPosition,
  unifiedSignalSortScore,
  type StrategyTableSortInput,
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

describe('isStrategyEligible', () => {
  it('纳入 CN A 股个股与场内 ETF，排除 LOF / 指数 / B 股 / 港美股', () => {
    expect(isStrategyEligible('sh600519', 'CN')).toBe(true);
    expect(isStrategyEligible('sz300750', 'CN')).toBe(true);
    expect(isStrategyEligible('sh688981', 'CN')).toBe(true);
    expect(isStrategyEligible('bj920185', 'CN')).toBe(true);
    expect(isStrategyEligible('sh510300', 'CN')).toBe(true);
    expect(isStrategyEligible('sh588000', 'CN')).toBe(true);
    expect(isStrategyEligible('sz159915', 'CN')).toBe(true);

    expect(isStrategyEligible('sz161725', 'CN')).toBe(false);
    expect(isStrategyEligible('sh000001', 'CN')).toBe(false);
    expect(isStrategyEligible('sz399006', 'CN')).toBe(false);
    expect(isStrategyEligible('sh900901', 'CN')).toBe(false);
    expect(isStrategyEligible('00700', 'HK')).toBe(false);
    expect(isStrategyEligible('AAPL', 'US')).toBe(false);
  });
});

describe('formatTickerSignal', () => {
  it('off 模式下不渲染任何信号；支持场内 ETF，排除 LOF/指数', () => {
    expect(formatTickerSignal(sampleSignal(), 'off')).toBeNull();
    expect(formatTickerSignal(sampleSignal({ code: 'sz161725' }), 'always')).toBeNull();
    expect(formatTickerSignal(sampleSignal({ code: 'sh000001' }), 'always')).toBeNull();

    const etf = formatTickerSignal(sampleSignal({ code: 'sh510300', is_etf: true }), 'active');
    expect(etf).not.toBeNull();
    expect(etf!.badge).toBe('买·回踩');
  });

  it('可操作信号融合 shrunk_win_rate 与 strength_context 短标签到同一副行', () => {
    const buy = formatTickerSignal(
      sampleSignal({
        kind: 'buy',
        win_rate: 72,
        shrunk_win_rate: 61.8,
        strength_context: {
          tag: 'sector_lead',
          label: '主线共振',
          short_tag: '共振',
          tone: 'up',
          metric_text: '板+2.1%',
          industry_name: '白酒',
          alpha_d1: 2.3,
          rs5: 4.1,
          rs20: 8.2,
          rs20_pct: 85,
          phase: 'intraday',
          note: '白酒走强 +2.1%，个股领涨共振',
        },
      }),
      'active',
    );
    expect(buy).not.toBeNull();
    expect(buy!.meta).toBe('62%');
    expect(buy!.contextTag).toBe('共振');
    expect(buy!.isStrengthOnly).toBeUndefined();
    expect(buy!.title).toContain('白酒走强 +2.1%');
  });

  it('neutral 态在开启 showStrengthWhenNeutral 时于同一副行柔和展示客观强弱异动', () => {
    const neutralWithStrength = sampleSignal({
      kind: 'neutral',
      badge_text: '观望',
      strength_context: {
        tag: 'counter_strong',
        label: '逆势抗跌',
        short_tag: '逆势',
        tone: 'up',
        metric_text: 'α+1.9%',
        industry_name: '电池',
        alpha_d1: 1.9,
        rs5: 2.1,
        rs20: 4.0,
        rs20_pct: 70,
        phase: 'early',
        note: '盘初观察：创业板 -1.4%，个股 +0.5%',
      },
    });
    expect(formatTickerSignal(neutralWithStrength, 'active')).toBeNull();
    expect(
      formatTickerSignal(neutralWithStrength, 'active', { showStrengthWhenNeutral: false }),
    ).toBeNull();

    const shown = formatTickerSignal(neutralWithStrength, 'active', {
      showStrengthWhenNeutral: true,
    });
    expect(shown).not.toBeNull();
    expect(shown!.badge).toBe('逆势抗跌');
    expect(shown!.meta).toBe('电池');
    expect(shown!.rightText).toBe('α+1.9%');
    expect(shown!.tone).toBe('strength-up');
    expect(shown!.isStrengthOnly).toBe(true);
    expect(shown!.tentative).toBe(true);
    expect(shown!.strong).toBe(false);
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
  it('完整覆盖 4 套策略并均包含买卖与止损止盈说明', () => {
    expect(STRATEGY_LOGIC_DOCS.map((d) => d.id)).toEqual([
      'ma_trend_swing',
      'trend_pullback',
      'volume_breakout',
      'oversold_rebound',
    ]);
    for (const doc of STRATEGY_LOGIC_DOCS) {
      expect(doc.summary.length).toBeGreaterThan(10);
      expect(doc.entry.length).toBeGreaterThan(10);
      expect(doc.stopLoss.length).toBeGreaterThan(5);
      expect(doc.takeProfit.length).toBeGreaterThan(5);
    }
  });

  it('formatTrendSummaryBadge 格式化趋势段与验证均线摘要', () => {
    expect(formatTrendSummaryBadge(null)).toBe('');
    expect(
      formatTrendSummaryBadge({
        in_uptrend: true,
        trend_start_date: '2026-10-19',
        trend_days: 41,
        trend_return_pct: 78.6,
        weekly_bullish: true,
        validated_ma: 'MA30',
        ma_above_pct: 87,
        ma_bounce_count: 6,
        trend_regime_trade_count: 2,
        trend_regime_return_pct: 32.5,
      }),
    ).toBe('周线多头 · MA30验证6次(线上87%) · 趋势41天(+78.6%)');
  });
});

describe('summarizeGroupSignals / sortItemsBySignal / formatSignalAlertBanner', () => {
  it('按优先级统计分组信号并自动去重（纳入 CN ETF，排除 LOF / 指数）', () => {
    const signals = new Map<string, LiveSignal>([
      ['CN:sh600519', sampleSignal({ code: 'sh600519', name: '贵州茅台', kind: 'buy', win_rate: 70 })],
      ['CN:sz300750', sampleSignal({ code: 'sz300750', name: '宁德时代', kind: 'watch_buy', win_rate: 62 })],
      ['CN:sz002594', sampleSignal({ code: 'sz002594', name: '比亚迪', kind: 'stop_loss', win_rate: 55 })],
      ['CN:sh510300', sampleSignal({ code: 'sh510300', name: '沪深300ETF', kind: 'buy', win_rate: 64, is_etf: true })],
      ['CN:sz161725', sampleSignal({ code: 'sz161725', name: '招商中证白酒LOF', kind: 'stop_loss', win_rate: 99 })],
      ['CN:sh000001', sampleSignal({ code: 'sh000001', name: '上证指数', kind: 'stop_loss', win_rate: 99 })],
    ]);
    const getSig = (code: string, market = 'CN') => signals.get(`${market}:${code}`);

    // 重复的 sh600519 只算一次，CN ETF 纳入，LOF / 指数自动忽略
    const sum1 = summarizeGroupSignals(
      [
        { code: 'sh600519', market: 'CN' },
        { code: 'sh600519', market: 'CN' },
        { code: 'sz300750', market: 'CN' },
        { code: 'sh510300', market: 'CN' },
        { code: 'sz161725', market: 'CN' },
        { code: 'sh000001', market: 'CN' },
      ],
      getSig,
    );
    expect(sum1.strongCount).toBe(2);
    expect(sum1.actionableCount).toBe(3);
    expect(sum1.topTone).toBe('buy');
    expect(sum1.tooltip).toBe('2 推荐买点 · 1 临近买点');

    // 存在破位止损时最高色调为 stop
    const sum2 = summarizeGroupSignals(
      [
        { code: 'sh600519', market: 'CN' },
        { code: 'sz002594', market: 'CN' },
      ],
      getSig,
    );
    expect(sum2.topTone).toBe('stop');
    expect(sum2.strongCount).toBe(2);

    // 仅临买时色调为 watch，强信号数为 0
    const sum3 = summarizeGroupSignals([{ code: 'sz300750', market: 'CN' }], getSig);
    expect(sum3.topTone).toBe('watch');
    expect(sum3.strongCount).toBe(0);
    expect(sum3.actionableCount).toBe(1);
  });

  it('跨分组排序优先置顶刚触发的新信号，再按止损 > 买点 > 卖点 > 临买与胜率排序', () => {
    const signals = new Map<string, LiveSignal>([
      ['CN:sh600519', sampleSignal({ code: 'sh600519', name: '贵州茅台', kind: 'buy', win_rate: 72 })],
      ['CN:sz300750', sampleSignal({ code: 'sz300750', name: '宁德时代', kind: 'stop_loss', win_rate: 55 })],
      ['CN:sz002594', sampleSignal({ code: 'sz002594', name: '比亚迪', kind: 'watch_buy', win_rate: 80 })],
      ['CN:sh601318', sampleSignal({ code: 'sh601318', name: '中国平安', kind: 'neutral', win_rate: 90 })],
    ]);
    const items = [
      { code: 'sh601318', market: 'CN' },
      { code: 'sz002594', market: 'CN' },
      { code: 'sh600519', market: 'CN' },
      { code: 'sz300750', market: 'CN' },
      { code: 'sh600519', market: 'CN' }, // 跨分组重复项
    ];

    const sortedDefault = sortItemsBySignal(items, (c, m = 'CN') => signals.get(`${m}:${c}`));
    expect(sortedDefault.map((i) => i.code)).toEqual(['sz300750', 'sh600519', 'sz002594']);

    // sh600519 为刚触发新信号时置顶
    const sortedWithRecent = sortItemsBySignal(
      items,
      (c, m = 'CN') => signals.get(`${m}:${c}`),
      new Set(['CN:sh600519']),
    );
    expect(sortedWithRecent.map((i) => i.code)).toEqual(['sh600519', 'sz300750', 'sz002594']);
  });

  it('matchesSignalAlertMode 与 formatSignalAlertBanner 正确区分单只/多只与提醒范围', () => {
    expect(isStrongSignal('buy')).toBe(true);
    expect(isStrongSignal('stop_loss')).toBe(true);
    expect(isStrongSignal('watch_buy')).toBe(false);

    expect(matchesSignalAlertMode('buy', 'off')).toBe(false);
    expect(matchesSignalAlertMode('buy', 'strong')).toBe(true);
    expect(matchesSignalAlertMode('watch_buy', 'strong')).toBe(false);
    expect(matchesSignalAlertMode('watch_buy', 'actionable')).toBe(true);

    expect(formatSignalAlertBanner([])).toBeNull();

    const single: SignalAlertEvent[] = [
      {
        signal: sampleSignal({ code: 'sh600519', name: '贵州茅台', kind: 'buy', win_rate: 68.4 }),
        previous_kind: 'neutral',
        triggered_at: 100,
      },
    ];
    const b1 = formatSignalAlertBanner(single)!;
    expect(b1.badge).toBe('新买');
    expect(b1.text).toBe('贵州茅台');
    expect(b1.rightText).toBe('68%');
    expect(b1.tone).toBe('buy');

    const multi: SignalAlertEvent[] = [
      ...single,
      {
        signal: sampleSignal({ code: 'sz300750', name: '宁德时代', kind: 'stop_loss', badge_text: '止损' }),
        previous_kind: 'hold',
        triggered_at: 101,
      },
    ];
    const b2 = formatSignalAlertBanner(multi)!;
    expect(b2.badge).toBe('止损');
    expect(b2.text).toBe('宁德时代 等2只');
    expect(b2.rightText).toBe('2条');
    expect(b2.primary.code).toBe('sz300750');
  });
});

describe('consumePolledSignalAlerts (手机端轮询防刷屏)', () => {
  it('首帧建立静默基线，交易时段仅在状态跃迁时触发且当日同类型去重', () => {
    const state = createPolledAlertState();
    const today = '2026-12-15';

    // 首帧即使有买点也不误报
    const r0 = consumePolledSignalAlerts(state, {
      session: 'MorningTrade',
      today,
      mode: 'strong',
      nowSec: 100,
      items: [
        { code: 'sh600519', market: 'CN', signal: sampleSignal({ code: 'sh600519', kind: 'buy' }) },
        { code: 'sz300750', market: 'CN', signal: sampleSignal({ code: 'sz300750', kind: 'neutral' }) },
      ],
    });
    expect(r0).toHaveLength(0);

    // 非交易时段状态变化不提醒
    const r1 = consumePolledSignalAlerts(state, {
      session: 'LunchBreak',
      today,
      mode: 'strong',
      nowSec: 120,
      items: [
        { code: 'sh600519', market: 'CN', signal: sampleSignal({ code: 'sh600519', kind: 'buy' }) },
        { code: 'sz300750', market: 'CN', signal: sampleSignal({ code: 'sz300750', kind: 'watch_buy' }) },
      ],
    });
    expect(r1).toHaveLength(0);

    // 午盘交易时段从 watch_buy 跃迁至 buy 立即触发
    const r2 = consumePolledSignalAlerts(state, {
      session: 'AfternoonTrade',
      today,
      mode: 'strong',
      nowSec: 200,
      items: [
        { code: 'sh600519', market: 'CN', signal: sampleSignal({ code: 'sh600519', kind: 'buy' }) },
        { code: 'sz300750', market: 'CN', signal: sampleSignal({ code: 'sz300750', name: '宁德时代', kind: 'buy' }) },
      ],
    });
    expect(r2).toHaveLength(1);
    expect(r2[0].signal.code).toBe('sz300750');
    expect(r2[0].previous_kind).toBe('watch_buy');

    // 当日震荡 neutral -> buy 不再重复提醒
    consumePolledSignalAlerts(state, {
      session: 'AfternoonTrade',
      today,
      mode: 'strong',
      nowSec: 210,
      items: [
        { code: 'sz300750', market: 'CN', signal: sampleSignal({ code: 'sz300750', kind: 'neutral' }) },
      ],
    });
    const r3 = consumePolledSignalAlerts(state, {
      session: 'AfternoonTrade',
      today,
      mode: 'strong',
      nowSec: 220,
      items: [
        { code: 'sz300750', market: 'CN', signal: sampleSignal({ code: 'sz300750', kind: 'buy' }) },
      ],
    });
    expect(r3).toHaveLength(0);

    // 跨天后允许再次提醒
    const r4 = consumePolledSignalAlerts(state, {
      session: 'MorningTrade',
      today: '2026-12-16',
      mode: 'strong',
      nowSec: 900,
      items: [
        { code: 'sz300750', market: 'CN', signal: sampleSignal({ code: 'sz300750', kind: 'neutral' }) },
      ],
    });
    expect(r4).toHaveLength(0);
    const r5 = consumePolledSignalAlerts(state, {
      session: 'MorningTrade',
      today: '2026-12-16',
      mode: 'strong',
      nowSec: 910,
      items: [
        { code: 'sz300750', market: 'CN', signal: sampleSignal({ code: 'sz300750', kind: 'buy' }) },
      ],
    });
    expect(r5).toHaveLength(1);
  });

  it('supportsPosition 允许非指数标的（含 ETF/LOF/港美股）且排除指数，calcPositionPnlPct 正确计算浮盈亏', () => {
    expect(supportsPosition('sh600519', 'CN')).toBe(true);
    expect(supportsPosition('sh510300', 'CN')).toBe(true);
    expect(supportsPosition('sz159915', 'CN')).toBe(true);
    expect(supportsPosition('sz161725', 'CN')).toBe(true);
    expect(supportsPosition('00700', 'HK')).toBe(true);
    expect(supportsPosition('AAPL', 'US')).toBe(true);

    expect(supportsPosition('sh000001', 'CN')).toBe(false);
    expect(supportsPosition('s_sh000001', 'CN')).toBe(false);
    expect(supportsPosition('sz399006', 'CN')).toBe(false);
    expect(supportsPosition('bj899050', 'CN')).toBe(false);
    expect(supportsPosition('sh600519', 'CN', 'index')).toBe(false);
    expect(supportsPosition('', 'CN')).toBe(false);

    expect(calcPositionPnlPct(10.5, 10)).toBeCloseTo(5, 6);
    expect(calcPositionPnlPct(9.5, 10)).toBeCloseTo(-5, 6);
    expect(calcPositionPnlPct(null, 10)).toBeNull();
    expect(calcPositionPnlPct(10, 0)).toBeNull();
  });

  it('sortItemsByPosition 跨分组去重汇总持仓（含 ETF、排除指数），仅将止损/卖点置顶且其余保持原稳定顺位', () => {
    const held = new Set(['CN:sh600519', 'CN:sz300750', 'CN:sz002594', 'CN:sh510300', 'CN:s_sh000001']);
    const signals = new Map<string, LiveSignal>([
      ['CN:sh600519', sampleSignal({ code: 'sh600519', kind: 'hold' })],
      ['CN:sz300750', sampleSignal({ code: 'sz300750', kind: 'sell' })],
      ['CN:sz002594', sampleSignal({ code: 'sz002594', kind: 'stop_loss' })],
    ]);

    const items = [
      { code: 's_sh000001', market: 'CN', kind: 'index' as const },
      { code: 'sh601318', market: 'CN', kind: 'stock' as const }, // 未持仓
      { code: 'sh510300', market: 'CN', kind: 'stock' as const }, // ETF 持仓（顺位 1）
      { code: 'sh600519', market: 'CN', kind: 'stock' as const }, // A 股持有（顺位 2）
      { code: 'sz300750', market: 'CN', kind: 'stock' as const }, // 推荐卖点
      { code: 'sh510300', market: 'CN', kind: 'stock' as const }, // 跨分组重复项
      { code: 'sz002594', market: 'CN', kind: 'stock' as const }, // 破位止损
    ];

    const sorted = sortItemsByPosition(
      items,
      (c, m = 'CN') => held.has(`${m}:${c}`),
      (c, m = 'CN') => signals.get(`${m}:${c}`),
    );
    expect(sorted.map((i) => i.code)).toEqual(['sz002594', 'sz300750', 'sh510300', 'sh600519']);

    // 多个同级卖点时，刚触发的新提醒排前面，其余维持原顺位
    signals.set('CN:sh600519', sampleSignal({ code: 'sh600519', kind: 'sell' }));
    const withRecent = sortItemsByPosition(
      items,
      (c, m = 'CN') => held.has(`${m}:${c}`),
      (c, m = 'CN') => signals.get(`${m}:${c}`),
      new Set(['CN:sz300750']),
    );
    expect(withRecent.map((i) => i.code)).toEqual(['sz002594', 'sz300750', 'sh600519', 'sh510300']);
  });
});

describe('formatDetailSignalStrip (详情/浮窗/手机信号条去重与精简)', () => {
  it('hold 态顶栏已有持仓时，去除重复的持仓跟踪理由与持仓浮盈，保留止损/目标与完整提示', () => {
    const sig = sampleSignal({
      kind: 'hold',
      badge_text: '持有',
      strategy: 'volume_breakout',
      strategy_name: '放量突破',
      confidence: 'low',
      win_rate: 33,
      oos_win_rate: 0,
      has_position: true,
      position_pnl_pct: 3.0,
      stop_loss_price: 77.65,
      target_price: 98.29,
      market_regime: 'bullish',
      reason: '持仓跟踪（浮盈 +3.0%，止损 77.65 / 目标 98.29）',
    });

    const withHeader = formatDetailSignalStrip(sig, null, { hasHeaderPosition: true });
    expect(withHeader.badge).toBe('持有');
    expect(withHeader.tone).toBe('hold');
    expect(withHeader.meta).toBe('放量突破 · 胜率 33% · 弱模型 · 大盘多');
    expect(withHeader.compactMeta).toBe('放量突破 33%');
    expect(withHeader.reason).toBe('');
    expect(withHeader.positionPnlText).toBe('');
    expect(withHeader.stopLossText).toBe('77.65');
    expect(withHeader.targetText).toBe('98.29');
    expect(withHeader.fullTitle).toContain('放量突破');
    expect(withHeader.fullTitle).toContain('弱/不适用');
    expect(withHeader.fullTitle).toContain('持仓跟踪（浮盈 +3.0%，止损 77.65 / 目标 98.29）');

    // 顶栏未展示持仓时保留 positionPnlText
    const withoutHeader = formatDetailSignalStrip(sig, null, { hasHeaderPosition: false });
    expect(withoutHeader.positionPnlText).toBe('+3.0%');
    expect(withoutHeader.positionPnlTone).toBe('up');
  });

  it('sell / stop_loss 态在顶栏已有持仓时剔除末尾重复的持仓浮盈括号，保留核心卖点原因', () => {
    const sellSig = sampleSignal({
      kind: 'sell',
      badge_text: '卖·放量',
      has_position: true,
      position_pnl_pct: 5.2,
      reason: '高位放量滞涨（持仓浮盈 +5.2%）',
    });
    const res = formatDetailSignalStrip(sellSig, null, { hasHeaderPosition: true });
    expect(res.reason).toBe('高位放量滞涨');
    expect(res.positionPnlText).toBe('');

    const stopSig = sampleSignal({
      kind: 'stop_loss',
      badge_text: '止损',
      has_position: true,
      position_pnl_pct: -4.1,
      reason: '跌破止损线 77.65（持仓浮亏 -4.1%）',
    });
    expect(formatDetailSignalStrip(stopSig, null, { hasHeaderPosition: true }).reason).toBe(
      '跌破止损线 77.65',
    );
  });

  it('buy / neutral 态保留完整理由并按样本外交易数附带外胜率', () => {
    const buySig = sampleSignal({
      kind: 'buy',
      win_rate: 68,
      oos_win_rate: 62,
      market_regime: 'neutral',
      reason: '多头缩量回踩MA10企稳',
    });
    const profile = { oos_trade_count: 4 } as any;
    const buyRes = formatDetailSignalStrip(buySig, profile, { hasHeaderPosition: false });
    expect(buyRes.meta).toBe('顺势回踩 · 胜率 68%(外62%) · 大盘震荡');
    expect(buyRes.compactMeta).toBe('顺势回踩 68%');
    expect(buyRes.reason).toBe('多头缩量回踩MA10企稳');
    expect(buyRes.fullTitle).toContain('样本外 62%');

    const neutralSig = sampleSignal({
      kind: 'neutral',
      badge_text: '观望',
      confidence: 'low',
      win_rate: 33,
      market_regime: 'bearish',
      reason: '近1年回测未达高胜率门槛，不推荐买点',
    });
    const neutralRes = formatDetailSignalStrip(neutralSig, null, { hasHeaderPosition: false });
    expect(neutralRes.meta).toBe('顺势回踩 · 胜率 33% · 弱模型 · 大盘弱');
    expect(neutralRes.reason).toBe('近1年回测未达高胜率门槛，不推荐买点');
  });
});

function sortRow(overrides: Partial<StrategyTableSortInput> = {}): StrategyTableSortInput {
  return {
    name: '甲',
    price: 10,
    changePct: 0,
    signalKind: 'neutral',
    recentAlert: false,
    strategyName: '均线波段',
    confidence: 'medium',
    winRate: 50,
    tradeCount: 4,
    oosWinRate: 40,
    oosTradeCount: 2,
    profitFactor: 1.2,
    expectancyPct: 0.5,
    maxDrawdownPct: 8,
    positionPnlPct: null,
    ...overrides,
  };
}

function order(
  rows: StrategyTableSortInput[],
  key: Parameters<typeof compareStrategyTableRows>[2],
  dir: Parameters<typeof compareStrategyTableRows>[3],
): string[] {
  return [...rows].sort((a, b) => compareStrategyTableRows(a, b, key, dir)).map((r) => r.name);
}

describe('compareStrategyTableRows', () => {
  it('文字列默认升序，数值列默认降序', () => {
    expect(defaultStrategyTableSortDir('name')).toBe('asc');
    expect(defaultStrategyTableSortDir('strategy')).toBe('asc');
    expect(defaultStrategyTableSortDir('expectancy')).toBe('desc');
    expect(defaultStrategyTableSortDir('signal')).toBe('desc');
  });

  it('实时信号降序：新信号置顶，再按止损 > 买点 > 卖点，同级比胜率', () => {
    const rows = [
      sortRow({ name: '观望', signalKind: 'neutral', winRate: 90 }),
      sortRow({ name: '卖点', signalKind: 'sell', winRate: 10 }),
      sortRow({ name: '新止损', signalKind: 'stop_loss', recentAlert: true, winRate: 1 }),
      sortRow({ name: '买点低胜率', signalKind: 'buy', winRate: 40 }),
      sortRow({ name: '买点高胜率', signalKind: 'buy', winRate: 70 }),
      sortRow({ name: '无信号', signalKind: null, tradeCount: 0 }),
    ];
    expect(order(rows, 'signal', 'desc')).toEqual([
      '新止损',
      '买点高胜率',
      '买点低胜率',
      '卖点',
      '观望',
      '无信号',
    ]);
    expect(order(rows, 'signal', 'asc')[0]).toBe('无信号');
    expect(order(rows, 'signal', 'asc').at(-1)).toBe('新止损');
  });

  it('没有成交样本的胜率、盈亏比、期望收益沉底，不跟真实 0 混排', () => {
    const rows = [
      sortRow({ name: '无样本', tradeCount: 0, winRate: 0, profitFactor: 0, expectancyPct: 0 }),
      sortRow({ name: '亏', tradeCount: 3, winRate: 20, expectancyPct: -1.2, profitFactor: 0.4 }),
      sortRow({ name: '赚', tradeCount: 6, winRate: 66, expectancyPct: 2.4, profitFactor: 1.8 }),
      sortRow({ name: '打平', tradeCount: 2, winRate: 0, expectancyPct: 0, profitFactor: 0 }),
    ];
    expect(order(rows, 'win_rate', 'desc')).toEqual(['赚', '亏', '打平', '无样本']);
    expect(order(rows, 'win_rate', 'asc')).toEqual(['打平', '亏', '赚', '无样本']);
    expect(order(rows, 'expectancy', 'desc')[0]).toBe('赚');
    expect(order(rows, 'expectancy', 'desc').at(-1)).toBe('无样本');
    expect(order(rows, 'profit_factor', 'asc')[0]).toBe('打平');
  });

  it('样本外胜率只认有样本外成交的行', () => {
    const rows = [
      sortRow({ name: '无外', oosTradeCount: 0, oosWinRate: 99 }),
      sortRow({ name: '外低', oosTradeCount: 1, oosWinRate: 20 }),
      sortRow({ name: '外高', oosTradeCount: 3, oosWinRate: 80 }),
    ];
    expect(order(rows, 'oos_win_rate', 'desc')).toEqual(['外高', '外低', '无外']);
  });

  it('最大回撤按界面上的负百分比排，降序时回撤更小的在前', () => {
    const rows = [
      sortRow({ name: '深', maxDrawdownPct: 18 }),
      sortRow({ name: '浅', maxDrawdownPct: 3 }),
      sortRow({ name: '无', maxDrawdownPct: 0 }),
    ];
    expect(order(rows, 'max_drawdown', 'desc')).toEqual(['无', '浅', '深']);
    expect(order(rows, 'max_drawdown', 'asc')).toEqual(['深', '浅', '无']);
  });

  it('最新价、涨跌、持仓盈亏缺数据时沉底', () => {
    const rows = [
      sortRow({ name: '无行情', price: null, changePct: null }),
      sortRow({ name: '跌', price: 8, changePct: -2 }),
      sortRow({ name: '涨', price: 20, changePct: 3 }),
    ];
    expect(order(rows, 'price', 'desc')).toEqual(['涨', '跌', '无行情']);
    expect(order(rows, 'change_pct', 'desc')).toEqual(['涨', '跌', '无行情']);
    expect(order(rows, 'change_pct', 'asc')).toEqual(['跌', '涨', '无行情']);

    const pnl = [
      sortRow({ name: '空仓', positionPnlPct: null }),
      sortRow({ name: '浮亏', positionPnlPct: -4 }),
      sortRow({ name: '浮盈', positionPnlPct: 6 }),
    ];
    expect(order(pnl, 'position_pnl', 'desc')).toEqual(['浮盈', '浮亏', '空仓']);
  });

  it('置信度、策略名、标的名按各自方向排，同值再按名称', () => {
    const rows = [
      sortRow({ name: '乙中', confidence: 'medium', strategyName: '均线波段' }),
      sortRow({ name: '甲中', confidence: 'medium', strategyName: '均线波段' }),
      sortRow({ name: '高', confidence: 'high', strategyName: '放量突破' }),
      sortRow({ name: '低', confidence: 'low', strategyName: '超跌反弹' }),
    ];
    expect(order(rows, 'confidence', 'desc')).toEqual(['高', '甲中', '乙中', '低']);
    expect(order(rows, 'strategy', 'asc')).toEqual(['低', '高', '甲中', '乙中']);
    expect(order(rows, 'name', 'asc')).toEqual(['低', '高', '甲中', '乙中']);
    expect(order(rows, 'name', 'desc')[0]).toBe('乙中');
  });
});

describe('Stage 3 unified signal helpers & docs', () => {
  it('STRATEGY_PREFERENCE_OPTIONS 包含三档偏好', () => {
    expect(STRATEGY_PREFERENCE_OPTIONS).toEqual([
      { value: 'balanced', label: '均衡' },
      { value: 'win_rate', label: '偏高胜率' },
      { value: 'payoff', label: '偏高盈亏比' },
    ]);
  });

  it('unifiedSignalSortScore 保证可操作信号高于强弱异动高于普通观望', () => {
    expect(strengthTagPriority('counter_strong')).toBe(4);
    expect(strengthTagPriority('sector_lead')).toBe(3);
    expect(strengthTagPriority('sector_lag')).toBe(2);
    expect(strengthTagPriority('sustained_weak')).toBe(1);
    expect(strengthTagPriority(null)).toBe(0);

    const stop = sampleSignal({ kind: 'stop_loss' });
    const buy = sampleSignal({ kind: 'buy' });
    const sell = sampleSignal({ kind: 'sell' });
    const watch = sampleSignal({ kind: 'watch_buy' });
    const hold = sampleSignal({ kind: 'hold' });
    const cs = sampleSignal({
      kind: 'neutral',
      strength_context: {
        tag: 'counter_strong',
        label: '逆势抗跌',
        short_tag: '逆势',
        tone: 'up',
        metric_text: 'α+2.0%',
        industry_name: null,
        alpha_d1: 2.0,
        rs5: null,
        rs20: null,
        rs20_pct: null,
        phase: 'intraday',
        note: '',
      },
    });
    const lag = sampleSignal({
      kind: 'neutral',
      strength_context: {
        tag: 'sector_lag',
        label: '强板掉队',
        short_tag: '掉队',
        tone: 'down',
        metric_text: '板+2.5%',
        industry_name: '半导体',
        alpha_d1: -2.1,
        rs5: null,
        rs20: null,
        rs20_pct: null,
        phase: 'intraday',
        note: '',
      },
    });
    const quiet = sampleSignal({ kind: 'neutral' });

    expect(unifiedSignalSortScore(stop)).toBeGreaterThan(unifiedSignalSortScore(buy));
    expect(unifiedSignalSortScore(buy)).toBeGreaterThan(unifiedSignalSortScore(sell));
    expect(unifiedSignalSortScore(sell)).toBeGreaterThan(unifiedSignalSortScore(watch));
    expect(unifiedSignalSortScore(watch)).toBeGreaterThan(unifiedSignalSortScore(hold));
    expect(unifiedSignalSortScore(hold)).toBeGreaterThan(unifiedSignalSortScore(cs));
    expect(unifiedSignalSortScore(cs)).toBeGreaterThan(unifiedSignalSortScore(lag));
    expect(unifiedSignalSortScore(lag)).toBeGreaterThan(unifiedSignalSortScore(quiet));
    expect(unifiedSignalSortScore(quiet)).toBeGreaterThan(unifiedSignalSortScore(null));
  });

  it('formatDetailSignalStrip 输出 strengthChip 与 factorsText', () => {
    const sig = sampleSignal({
      win_rate: 70,
      shrunk_win_rate: 62.4,
      strength_context: {
        tag: 'sector_lead',
        label: '主线共振',
        short_tag: '共振',
        tone: 'up',
        metric_text: '板+2.1%',
        industry_name: '白酒',
        alpha_d1: 2.2,
        rs5: 3.1,
        rs20: 6.4,
        rs20_pct: 80,
        phase: 'early',
        note: '行业领涨共振',
      },
      factors: [
        { label: '回踩MA20', score: 22, max_score: 25 },
        { label: '缩量', score: 13, max_score: 15 },
      ],
    });
    const strip = formatDetailSignalStrip(sig, { oos_trade_count: 5, eval_days: 685 } as any);
    expect(strip.strengthChip).toEqual({
      label: '主线共振',
      metric: '板+2.1%',
      tone: 'up',
      note: '行业领涨共振',
      tentative: true,
    });
    expect(strip.factorsText).toBe('回踩MA20 22/25 · 缩量 13/15');
    expect(strip.meta).toContain('62%');
    expect(strip.fullTitle).toContain('近685日');
    expect(strip.fullTitle).toContain('收缩 62%');
    expect(strip.fullTitle).toContain('回踩MA20 22/25');
    expect(strip.fullTitle).toContain('行业领涨共振');
  });

  it('summarizeGroupSignals / sortItemsBySignal 纳入 CN ETF 并排除指数与 LOF', () => {
    const map = new Map<string, LiveSignal>([
      ['CN:sh510300', sampleSignal({ code: 'sh510300', kind: 'buy', is_etf: true })],
      ['CN:sz161725', sampleSignal({ code: 'sz161725', kind: 'buy' })],
      ['CN:sh000001', sampleSignal({ code: 'sh000001', kind: 'stop_loss' })],
    ]);
    const items = [
      { code: 'sh510300', market: 'CN' },
      { code: 'sz161725', market: 'CN' },
      { code: 'sh000001', market: 'CN' },
    ];
    const summary = summarizeGroupSignals(items, (code, market) => map.get(`${market}:${code}`));
    expect(summary.buyCount).toBe(1);
    expect(summary.stopCount).toBe(0);
    expect(sortItemsBySignal(items, (code, market) => map.get(`${market}:${code}`))).toEqual([
      { code: 'sh510300', market: 'CN' },
    ]);
  });

  it('STRATEGY_ENGINE_DOCS 反映 2.5 年回测、ETF 与强弱融合', () => {
    const allText = STRATEGY_ENGINE_DOCS.flatMap((s) => s.items.map((i) => i.body)).join(' ');
    expect(allText).toContain('ETF');
    expect(allText).toContain('750');
    expect(allText).toContain('0.15%');
    expect(allText).toContain('09:30–10:00');
  });
});
