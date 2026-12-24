import { beforeEach, describe, expect, it } from 'vitest';
import type { LiveSignal, SignalAlertEvent, StockStrategyProfile } from '@/types';
import {
  STRATEGY_BENCHMARKS,
  STRATEGY_ENGINE_DOCS,
  STRATEGY_FILTER_OPTIONS,
  STRATEGY_LOGIC_DOCS,
  calcPositionPnlPct,
  buildTickerWatchSections,
  compareStrategyTableRows,
  consumePolledSignalAlerts,
  createPolledAlertState,
  defaultStrategyTableSortDir,
  filterStrategyRows,
  formatDetailSignalStrip,
  formatMarketThermometer,
  formatCompactTickerBadge,
  formatWatchSignalSubrow,
  formatSignalAlertBanner,
  formatTickerSignal,
  formatTrendSummaryBadge,
  isActionableSignal,
  isEligibleAShare,
  isStrategyEligible,
  isStrongSignal,
  matchesSignalAlertMode,
  resolveStopPrice,
  exitReasonLabel,
  signalSortRank,
  sortItemsByPosition,
  sortItemsBySignal,
  stageLabel,
  strengthTagPriority,
  summarizeGroupSignals,
  supportsPosition,
  unifiedSignalSortScore,
  focusSortScore, formatBacktestPanelData, formatCompositeRegime,
  isFocusSignal, radarBadgeTone, radarSetupLabel, resolveAttentionTier,
  type StrategyTableSortInput,
} from './strategyFormat';

function sampleSignal(overrides: Partial<LiveSignal> = {}): LiveSignal {
  return {
    code: 'sh600519',
    market: 'CN',
    name: '贵州茅台',
    kind: 'buy',
    strategy: 'trend_pullback',
    strategy_name: '趋势分时回调',
    confidence: 'high',
    win_rate: 68.4,
    oos_win_rate: 62.5,
    score: 88,
    current_price: 1520.0,
    reference_price: 1510.0,
    stop_loss_price: 1460.0,
    n_stop_price: 1460.0,
    target_price: 1620.0,
    volume_ratio: 0.85,
    vwap_diff_pct: 0.3,
    market_regime: 'bullish',
    stage: 'pullback_ready',
    pullback_days: 7,
    pullback_depth_pct: 11.2,
    intraday_tag: '1h均价上升',
    position_pnl_pct: null,
    has_position: false,
    reason: '连续1小时站稳分时均价线上方上升，右侧买点',
    badge_text: '买·1h均',
    updated_at: 1700000000,
    ...overrides,
  };
}

function sampleProfile(overrides: Partial<StockStrategyProfile> = {}): StockStrategyProfile {
  return {
    code: 'sh600519',
    market: 'CN',
    name: '贵州茅台',
    benchmark_code: 'sh000001',
    best_strategy: 'trend_pullback',
    best_strategy_name: '趋势分时回调',
    confidence: 'high',
    win_rate: 65,
    oos_win_rate: 60,
    profit_factor: 2.1,
    expectancy_pct: 2.4,
    total_return_pct: 18.2,
    max_drawdown_pct: 8.5,
    trade_count: 8,
    oos_trade_count: 3,
    avg_holding_days: 9.5,
    bar_count: 750,
    last_bar_date: '2026-12-22',
    all_strategies: [],
    updated_at: '2026-12-22T14:00:00',
    trend_summary: {
      in_uptrend: true,
      trend_start_date: '2026-10-19',
      trend_days: 41,
      trend_return_pct: 22.6,
      weekly_bullish: true,
      daily_bullish: true,
      stage: 'pullback_ready',
      pullback_days: 7,
      pullback_depth_pct: 11.2,
      support_ma_period: 20,
      support_ma_price: 1495,
      n_stop_price: 1460,
      b_wave_ready: false,
      stage_note: '日周双多头 · 回调7天(-11.2%)近MA20 · N字止损1460.00',
      validated_ma: 'MA20',
      ma_above_pct: 87,
      ma_bounce_count: 6,
      trend_regime_trade_count: 2,
      trend_regime_return_pct: 18.5,
    },
    ...overrides,
  };
}

describe('isEligibleAShare / isStrategyEligible', () => {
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

  it('策略引擎纳入 CN A 股个股与场内 ETF，排除 LOF / 指数 / B 股 / 港美股', () => {
    expect(isStrategyEligible('sh600519', 'CN')).toBe(true);
    expect(isStrategyEligible('sh510300', 'CN')).toBe(true);
    expect(isStrategyEligible('sh588000', 'CN')).toBe(true);
    expect(isStrategyEligible('sz159915', 'CN')).toBe(true);

    expect(isStrategyEligible('sz161725', 'CN')).toBe(false);
    expect(isStrategyEligible('sh000001', 'CN')).toBe(false);
    expect(isStrategyEligible('sh900901', 'CN')).toBe(false);
    expect(isStrategyEligible('00700', 'HK')).toBe(false);
    expect(isStrategyEligible('AAPL', 'US')).toBe(false);
  });
});

describe('formatCompactTickerBadge', () => {
  it('静默和缺失信号不占位', () => {
    expect(formatCompactTickerBadge(null)).toBeNull();
    expect(formatCompactTickerBadge(sampleSignal({ attention_tier: 'quiet', kind: 'buy' }))).toBeNull();
  });
  it.each([
    ['stop_loss_hit', '破位', 'risk'], ['near_stop_loss', '破位近', 'risk'],
    ['intraday_fade_trim', '减仓', 'alt'], ['trailing_take_profit', '止盈', 'alt'],
    ['buy_breakout', '突破', 'buy'], ['buy_pullback_ma20', '回踩', 'buy'],
    ['buy_deep_rebound', '反包', 'alt'], ['near_ma20', '近MA20', 'near'],
    ['near_breakout', '近突破', 'near'], ['deep_watch', '深调', 'near'],
    ['early_watch', '早盘', 'near'], ['afternoon_caution', '午后', 'near'],
  ] as const)('%s', (radar_status, text, tone) => {
    const sig = sampleSignal({ radar_status, attention_tier: 'buy_approaching', invalidation_price: 12.3, has_position: false });
    expect(formatCompactTickerBadge(sig)).toEqual({ text, tone, title: `${sig.badge_text} · ${sig.reason} · 失效 12.3` });
  });
});

describe('formatMarketThermometer & STRATEGY_BENCHMARKS', () => {
  beforeEach(() => {
    expect(STRATEGY_BENCHMARKS[0]).toEqual({ code: 'sh000852', label: '中证1000' });
  });

  it('输出中证1000大盘温度计清晰指引', () => {
    expect(formatMarketThermometer('bullish')).toEqual({ label: '顺风', guidance: '容许趋势持有', compact: '顺风 · 趋势持有', tone: 'bull' });
    expect(formatMarketThermometer(null)).toEqual({ label: '震荡', guidance: '短线快打', compact: '震荡 · 短线快打', tone: 'neutral' });
    expect(formatMarketThermometer('bearish')).toEqual({ label: '防守', guidance: '暂停新开仓', compact: '防守 · 暂停开仓', tone: 'bear' });
  });
});

describe('formatTickerSignal', () => {
  it('off 模式下不渲染任何信号；支持场内 ETF，排除 LOF/指数', () => {
    expect(formatTickerSignal(sampleSignal(), 'off')).toBeNull();
    expect(formatTickerSignal(sampleSignal({ code: 'sz161725' }), 'always')).toBeNull();
    expect(formatTickerSignal(sampleSignal({ code: 'sh000001' }), 'always')).toBeNull();

    const etf = formatTickerSignal(sampleSignal({ code: 'sh510300', is_etf: true }), 'active');
    expect(etf).not.toBeNull();
    expect(etf!.badge).toBe('买·1h均');
  });

  it('buy 信号去掉胜率百分比干扰，展示动作标签与 N 字止损价', () => {
    const buy = formatTickerSignal(
      sampleSignal({
        kind: 'buy',
        badge_text: '买·放量踩',
        intraday_tag: '1h均价回踩稳',
        stop_loss_price: 1460.0,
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
          note: '白酒走强 +2.1%',
        },
      }),
      'active',
    );
    expect(buy).not.toBeNull();
    expect(buy!.badge).toBe('买·放量踩');
    expect(buy!.meta).toBe('1h均价回踩稳');
    expect(buy!.rightText).toBe('止1460.00');
    expect(buy!.contextTag).toBe('共振');
    expect(buy!.strong).toBe(true);
    expect(buy!.title).toContain('白酒走强 +2.1%');
  });

  it('watch_buy 显示参考距离，stop_loss 显示破位价格', () => {
    const watch = formatTickerSignal(
      sampleSignal({
        kind: 'watch_buy',
        badge_text: '观·稳2次',
        current_price: 10.05,
        reference_price: 10.0,
      }),
      'active',
    );
    expect(watch!.badge).toBe('观·稳2次');
    expect(watch!.rightText).toBe('距+0.5%');
    expect(watch!.strong).toBe(false);

    const stop = formatTickerSignal(
      sampleSignal({
        kind: 'stop_loss',
        badge_text: '破N止损',
        stop_loss_price: 13.82,
      }),
      'active',
    );
    expect(stop!.badge).toBe('破N止损');
    expect(stop!.rightText).toBe('破13.82');
    expect(stop!.strong).toBe(true);
  });

  it('neutral 态在 active 模式下隐藏（可按 showStrengthWhenNeutral 展示客观强弱），always 模式下显示阶段与回调进度', () => {
    const neutralStage = sampleSignal({
      kind: 'neutral',
      badge_text: '回调到位',
      stage: 'pullback_ready',
      pullback_days: 7,
      pullback_depth_pct: 11.2,
      intraday_tag: null,
    });
    expect(formatTickerSignal(neutralStage, 'active')).toBeNull();
    const shownAlways = formatTickerSignal(neutralStage, 'always');
    expect(shownAlways!.badge).toBe('回调到位');
    expect(shownAlways!.rightText).toBe('7天-11%');
    expect(shownAlways!.meta).toBe('');

    const neutralWithStrength = sampleSignal({
      kind: 'neutral',
      badge_text: '等回调',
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
        note: '盘初观察',
      },
    });
    expect(formatTickerSignal(neutralWithStrength, 'active', { showStrengthWhenNeutral: true })!.badge).toBe('逆势抗跌');
  });

  it('hold 模式展示持仓盈亏', () => {
    const hold = formatTickerSignal(
      sampleSignal({
        kind: 'hold',
        badge_text: '破10观察',
        has_position: true,
        position_pnl_pct: 4.25,
      }),
      'always',
    );
    expect(hold!.badge).toBe('破10观察');
    expect(hold!.rightText).toBe('盈+4.3%');
    expect(hold!.strong).toBe(false);
  });

  it('止盈减4成与持·守10 在持仓盈亏下干净渲染', () => {
    const partial = formatTickerSignal(
      sampleSignal({
        kind: 'sell',
        badge_text: '止盈减4成',
        has_position: true,
        position_pnl_pct: 6.8,
        intraday_tag: '达一目标',
        target_price: 1610.0,
      }),
      'always',
    );
    expect(partial!.badge).toBe('止盈减4成');
    expect(partial!.meta).toBe('达一目标');
    expect(partial!.rightText).toBe('盈+6.8%');
    expect(partial!.strong).toBe(true);
    expect(partial!.tone).toBe('sell');

    const runner = formatTickerSignal(
      sampleSignal({
        kind: 'hold',
        badge_text: '持·守10',
        has_position: true,
        position_pnl_pct: 14.2,
        intraday_tag: '过一目标',
      }),
      'always',
    );
    expect(runner!.badge).toBe('持·守10');
    expect(runner!.meta).toBe('过一目标');
    expect(runner!.rightText).toBe('盈+14.2%');
    expect(runner!.strong).toBe(false);
    expect(runner!.tone).toBe('hold');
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

describe('STRATEGY_LOGIC_DOCS / STRATEGY_ENGINE_DOCS / stage filters', () => {
  it('STRATEGY_LOGIC_DOCS 仅保留统一策略「趋势分时回调」', () => {
    expect(STRATEGY_LOGIC_DOCS.map((d) => d.id)).toEqual(['trend_pullback']);
    expect(STRATEGY_LOGIC_DOCS[0].name).toBe('趋势分时回调');
    expect(STRATEGY_LOGIC_DOCS[0].entry).toContain('买·1h均');
    expect(STRATEGY_LOGIC_DOCS[0].stopLoss).toContain('N字止损');
    expect(STRATEGY_LOGIC_DOCS[0].takeProfit).toContain('止盈减4成');
    expect(STRATEGY_LOGIC_DOCS[0].premise).toContain('MA60');
  });

  it('STRATEGY_ENGINE_DOCS 反映中证1000、1分钟雷达、N字止损与2.5年回测', () => {
    const allText = STRATEGY_ENGINE_DOCS.flatMap((s) => s.items.map((i) => i.body)).join(' ');
    expect(allText).toContain('sh000852');
    expect(allText).toContain('ETF');
    expect(allText).toContain('750');
    expect(allText).toContain('0.15%');
    expect(allText).toContain('N字止损价');
    expect(allText).toContain('止盈减4成');
    expect(allText).toContain('4~20');
  });

  it('STRATEGY_FILTER_OPTIONS 覆盖 7 个今日待办分队并正确筛选', () => {
    expect(STRATEGY_FILTER_OPTIONS.map((o) => o.value)).toEqual([
      'all',
      'actionable',
      'pullback_ready',
      'wait_b_wave',
      'wait_pullback',
      'trend_broken',
      'position',
    ]);
    const rows = [
      { profile: sampleProfile({ code: 'sh600001' }), signal: sampleSignal({ kind: 'buy', stage: 'pullback_ready' }), position: null },
      { profile: sampleProfile({ code: 'sh600002' }), signal: sampleSignal({ kind: 'neutral', stage: 'wait_b_wave' }), position: null },
      { profile: sampleProfile({ code: 'sh600003' }), signal: sampleSignal({ kind: 'neutral', stage: 'wait_pullback' }), position: null },
      { profile: sampleProfile({ code: 'sh600004' }), signal: sampleSignal({ kind: 'neutral', stage: 'trend_broken' }), position: { code: 'sh600004', market: 'CN', cost_price: 10, updated_at: '' } },
    ];
    expect(filterStrategyRows(rows, 'all')).toHaveLength(4);
    expect(filterStrategyRows(rows, 'actionable').map((r) => r.profile.code)).toEqual(['sh600001']);
    expect(filterStrategyRows(rows, 'pullback_ready').map((r) => r.profile.code)).toEqual(['sh600001']);
    expect(filterStrategyRows(rows, 'wait_b_wave').map((r) => r.profile.code)).toEqual(['sh600002']);
    expect(filterStrategyRows(rows, 'wait_pullback').map((r) => r.profile.code)).toEqual(['sh600003']);
    expect(filterStrategyRows(rows, 'trend_broken').map((r) => r.profile.code)).toEqual(['sh600004']);
    expect(filterStrategyRows(rows, 'position').map((r) => r.profile.code)).toEqual(['sh600004']);
  });

  it('stageLabel 与 formatTrendSummaryBadge 输出 stage_note', () => {
    expect(stageLabel('pullback_ready')).toBe('回调到位');
    expect(stageLabel('wait_b_wave')).toBe('等B浪');
    expect(stageLabel('wait_pullback')).toBe('等回调');
    expect(stageLabel('trend_broken')).toBe('趋势破');
    expect(formatTrendSummaryBadge(null)).toBe('');
    expect(formatTrendSummaryBadge(sampleProfile().trend_summary)).toBe(
      '日周双多头 · 回调7天(-11.2%)近MA20 · N字止损1460.00',
    );
  });
});

describe('summarizeGroupSignals / sortItemsBySignal / formatSignalAlertBanner', () => {
  it('按优先级统计分组信号并自动去重（纳入 CN ETF，排除 LOF / 指数）', () => {
    const signals = new Map<string, LiveSignal>([
      ['CN:sh600519', sampleSignal({ code: 'sh600519', kind: 'buy' })],
      ['CN:sz300750', sampleSignal({ code: 'sz300750', kind: 'watch_buy' })],
      ['CN:sz002594', sampleSignal({ code: 'sz002594', kind: 'stop_loss' })],
      ['CN:sh510300', sampleSignal({ code: 'sh510300', kind: 'buy', is_etf: true })],
      ['CN:sz161725', sampleSignal({ code: 'sz161725', kind: 'stop_loss' })],
      ['CN:sh000001', sampleSignal({ code: 'sh000001', kind: 'stop_loss' })],
    ]);
    const getSig = (code: string, market = 'CN') => signals.get(`${market}:${code}`);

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
    expect(sum1.tooltip).toBe('2 买点 · 1 观察/等踩');

    const sum2 = summarizeGroupSignals(
      [
        { code: 'sh600519', market: 'CN' },
        { code: 'sz002594', market: 'CN' },
      ],
      getSig,
    );
    expect(sum2.topTone).toBe('stop');
    expect(sum2.strongCount).toBe(2);
  });

  it('跨分组排序优先置顶刚触发的新信号，再按止损 > 买点 > 卖点 > 观察排序', () => {
    const signals = new Map<string, LiveSignal>([
      ['CN:sh600519', sampleSignal({ code: 'sh600519', kind: 'buy' })],
      ['CN:sz300750', sampleSignal({ code: 'sz300750', kind: 'stop_loss' })],
      ['CN:sz002594', sampleSignal({ code: 'sz002594', kind: 'watch_buy' })],
      ['CN:sh601318', sampleSignal({ code: 'sh601318', kind: 'neutral' })],
    ]);
    const items = [
      { code: 'sh601318', market: 'CN' },
      { code: 'sz002594', market: 'CN' },
      { code: 'sh600519', market: 'CN' },
      { code: 'sz300750', market: 'CN' },
      { code: 'sh600519', market: 'CN' },
    ];
    const sorted = sortItemsBySignal(items, (c, m = 'CN') => signals.get(`${m}:${c}`));
    expect(sorted.map((i) => i.code)).toEqual(['sz300750', 'sh600519', 'sz002594']);

    const sortedRecent = sortItemsBySignal(
      items,
      (c, m = 'CN') => signals.get(`${m}:${c}`),
      new Set(['CN:sh600519']),
    );
    expect(sortedRecent.map((i) => i.code)).toEqual(['sh600519', 'sz300750', 'sz002594']);
  });

  it('matchesSignalAlertMode 与 formatSignalAlertBanner 展示新动作徽章与止损价', () => {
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
        signal: sampleSignal({
          code: 'sh600519',
          name: '贵州茅台',
          kind: 'buy',
          badge_text: '买·放量踩',
          stop_loss_price: 1460.0,
        }),
        previous_kind: 'neutral',
        triggered_at: 100,
      },
    ];
    const b1 = formatSignalAlertBanner(single)!;
    expect(b1.badge).toBe('买·放量踩');
    expect(b1.text).toBe('贵州茅台');
    expect(b1.rightText).toBe('止1460.00');
    expect(b1.tone).toBe('buy');

    const multi: SignalAlertEvent[] = [
      ...single,
      {
        signal: sampleSignal({
          code: 'sz300750',
          name: '宁德时代',
          kind: 'stop_loss',
          badge_text: '破N止损',
          stop_loss_price: 215.5,
        }),
        previous_kind: 'hold',
        triggered_at: 101,
      },
    ];
    const b2 = formatSignalAlertBanner(multi)!;
    expect(b2.badge).toBe('破N止损');
    expect(b2.text).toBe('宁德时代 等2只');
    expect(b2.rightText).toBe('2条');
    expect(b2.primary.code).toBe('sz300750');
  });
});

describe('consumePolledSignalAlerts / supportsPosition / sortItemsByPosition', () => {
  it('首帧静默建基线，交易时段跃迁触发且当日去重', () => {
    const state = createPolledAlertState();
    const today = '2026-12-15';

    expect(
      consumePolledSignalAlerts(state, {
        session: 'MorningTrade',
        today,
        mode: 'strong',
        nowSec: 100,
        items: [
          { code: 'sh600519', market: 'CN', signal: sampleSignal({ code: 'sh600519', kind: 'buy' }) },
          { code: 'sz300750', market: 'CN', signal: sampleSignal({ code: 'sz300750', kind: 'neutral' }) },
        ],
      }),
    ).toHaveLength(0);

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
  });

  it('supportsPosition 排除指数并计算盈亏；sortItemsByPosition 置顶止损/卖点', () => {
    expect(supportsPosition('sh600519', 'CN')).toBe(true);
    expect(supportsPosition('sh510300', 'CN')).toBe(true);
    expect(supportsPosition('sh000001', 'CN')).toBe(false);
    expect(calcPositionPnlPct(10.5, 10)).toBeCloseTo(5, 6);

    const held = new Set(['CN:sh600519', 'CN:sz300750', 'CN:sz002594']);
    const signals = new Map<string, LiveSignal>([
      ['CN:sh600519', sampleSignal({ code: 'sh600519', kind: 'hold' })],
      ['CN:sz300750', sampleSignal({ code: 'sz300750', kind: 'sell' })],
      ['CN:sz002594', sampleSignal({ code: 'sz002594', kind: 'stop_loss' })],
    ]);
    const sorted = sortItemsByPosition(
      [
        { code: 'sh600519', market: 'CN', kind: 'stock' as const },
        { code: 'sz300750', market: 'CN', kind: 'stock' as const },
        { code: 'sz002594', market: 'CN', kind: 'stock' as const },
      ],
      (c, m = 'CN') => held.has(`${m}:${c}`),
      (c, m = 'CN') => signals.get(`${m}:${c}`),
    );
    expect(sorted.map((i) => i.code)).toEqual(['sz002594', 'sz300750', 'sh600519']);
  });
});

describe('buildTickerWatchSections', () => {
  it('止损、卖点、安静持仓优先，跨组及持仓信号去重，策略按关注度稳定排序', () => {
    const item = (code: string) => ({ code, market: 'CN' });
    const quiet = item('sh600519');
    const sell = item('sz300750');
    const stop = item('sz002594');
    const noSignal = item('sh510300');
    const near = item('sh600036');
    const buy = item('sh601318');
    const tied = item('sz000858');
    const signals = new Map([
      [quiet.code, sampleSignal({ kind: 'hold', attention_tier: 'quiet' })],
      [sell.code, sampleSignal({ kind: 'sell' })],
      [stop.code, sampleSignal({ kind: 'stop_loss' })],
      [near.code, sampleSignal({ kind: 'watch_buy' })],
      [buy.code, sampleSignal({ kind: 'buy' })],
      [tied.code, sampleSignal({ kind: 'buy' })],
    ]);
    const held = new Set([quiet.code, sell.code, stop.code, noSignal.code]);
    const sections = buildTickerWatchSections(
      [quiet, sell, quiet, tied, near, stop],
      [noSignal, near, buy, sell, stop, quiet, tied, { ...buy }, item('sz000001')],
      code => held.has(code),
      code => signals.get(code),
    );
    expect(sections.positions).toEqual([stop, sell, quiet, noSignal]);
    expect(sections.signals).toEqual([buy, tied, near]);
  });
});

describe('formatDetailSignalStrip', () => {
  it('展示日周双多头、回调进度、分时标签与 N 字止损，移除旧评分因子文本', () => {
    const sig = sampleSignal({
      kind: 'buy',
      badge_text: '买·1h均',
      intraday_tag: '1h均价上升',
      stop_loss_price: 1460.0,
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
    });
    const strip = formatDetailSignalStrip(sig, sampleProfile(), { hasHeaderPosition: false, precision: 2 });
    expect(strip.badge).toBe('买·1h均');
    expect(strip.meta).toBe('日周双多头 · 回调7天(-11.2%) · 1h均价上升 · 中证多头');
    expect(strip.compactMeta).toBe('回调到位 · 1h均价上升');
    expect(strip.stopLossText).toBe('1460.00');
    expect(strip.factorsText).toBe('');
    expect(strip.intradayTag).toBe('1h均价上升');
    expect(strip.strengthChip).toEqual({
      label: '主线共振',
      metric: '板+2.1%',
      tone: 'up',
      note: '行业领涨共振',
      tentative: true,
    });
  });

  it('sell / stop_loss 态在顶栏已有持仓时去掉末尾重复浮盈括号', () => {
    const stopSig = sampleSignal({
      kind: 'stop_loss',
      badge_text: '破N止损',
      has_position: true,
      position_pnl_pct: -4.1,
      reason: '跌破N字止损位 1460.00（持仓浮亏 -4.1%）',
    });
    const strip = formatDetailSignalStrip(stopSig, null, { hasHeaderPosition: true });
    expect(strip.reason).toBe('跌破N字止损位 1460.00');
    expect(strip.positionPnlText).toBe('');
  });
});

function sortRow(overrides: Partial<StrategyTableSortInput> = {}): StrategyTableSortInput {
  return {
    name: '甲',
    price: 10,
    changePct: 0,
    signalKind: 'neutral',
    recentAlert: false,
    stage: 'pullback_ready',
    pullbackDepthPct: 8.5,
    nStopPrice: 9.2,
    profitFactor: 1.5,
    winRate: 55,
    tradeCount: 5,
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

describe('持仓和回测文案', () => {
  it('持仓止损不跟随当前波段下移，手工价和余仓保护按优先级展示', () => {
    const signal = sampleSignal({ has_position: true, n_stop_price: 90, stop_loss_price: 90 });
    const pos = { code: signal.code, market: signal.market, cost_price: 100, updated_at: '', auto_stop_price: 96 };
    expect(resolveStopPrice(pos, signal, null)).toBe(96);
    expect(resolveStopPrice({ ...pos, stop_loss_pct: 3 }, signal, null)).toBe(97);
    expect(resolveStopPrice({ ...pos, stop_loss_price: 95, stop_loss_pct: 3 }, signal, null)).toBe(95);
    expect(resolveStopPrice({ ...pos, partial_tp_done: true }, signal, null)).toBe(98.5);
    expect(resolveStopPrice({ ...pos, auto_stop_price: null }, sampleSignal(), null)).toBeNull();
    expect(exitReasonLabel('trailing_stop')).toBe('破MA10退出');
    expect(exitReasonLabel('time_stop')).toBe('未启动退出');
  });

  it('行情条在只看信号时保留 MA5 预警，但不当成强制卖出', () => {
    const signal = sampleSignal({ has_position: true, kind: 'hold', badge_text: '破5预警' });
    expect(formatTickerSignal(signal, 'active')).toMatchObject({ badge: '破5预警', strong: false });
  });
});

describe('compareStrategyTableRows & unifiedSignalSortScore', () => {
  it('同类候选按引擎给出的回调质量和止损距离分排序', () => {
    expect(unifiedSignalSortScore(sampleSignal({ score: 88 })))
      .toBeGreaterThan(unifiedSignalSortScore(sampleSignal({ score: 78 })));
  });
  it('默认排序方向正确', () => {
    expect(defaultStrategyTableSortDir('name')).toBe('asc');
    expect(defaultStrategyTableSortDir('signal')).toBe('desc');
    expect(defaultStrategyTableSortDir('stage')).toBe('desc');
    expect(defaultStrategyTableSortDir('profit_factor')).toBe('desc');
  });

  it('按信号、阶段、回调幅度、盈亏比、持仓盈亏排序准确', () => {
    const rows = [
      sortRow({ name: '观望破', signalKind: 'neutral', stage: 'trend_broken', profitFactor: 3.0 }),
      sortRow({ name: '观望盯买', signalKind: 'neutral', stage: 'pullback_ready', profitFactor: 1.2 }),
      sortRow({ name: '新止损', signalKind: 'stop_loss', recentAlert: true, profitFactor: 0.5 }),
      sortRow({ name: '买点', signalKind: 'buy', profitFactor: 2.0 }),
    ];
    expect(order(rows, 'signal', 'desc')).toEqual(['新止损', '买点', '观望盯买', '观望破']);
    expect(order(rows, 'stage', 'desc').at(-1)).toBe('观望破');

    const samples = [
      sortRow({ name: '无样本', tradeCount: 0, profitFactor: 99, winRate: 99 }),
      sortRow({ name: '低', tradeCount: 3, profitFactor: 0.8, winRate: 30 }),
      sortRow({ name: '高', tradeCount: 5, profitFactor: 2.5, winRate: 65 }),
    ];
    expect(order(samples, 'profit_factor', 'desc')).toEqual(['高', '低', '无样本']);
    expect(order(samples, 'win_rate', 'desc')).toEqual(['高', '低', '无样本']);

    const pnl = [
      sortRow({ name: '空仓', positionPnlPct: null }),
      sortRow({ name: '浮亏', positionPnlPct: -3 }),
      sortRow({ name: '浮盈', positionPnlPct: 5 }),
    ];
    expect(order(pnl, 'position_pnl', 'desc')).toEqual(['浮盈', '浮亏', '空仓']);
  });

  it('unifiedSignalSortScore 保证动作信号 > 中性阶段分队 > 强弱标签', () => {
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
    const ready = sampleSignal({ kind: 'neutral', stage: 'pullback_ready' });
    const broken = sampleSignal({ kind: 'neutral', stage: 'trend_broken' });
    expect(unifiedSignalSortScore(stop)).toBeGreaterThan(unifiedSignalSortScore(buy));
    expect(unifiedSignalSortScore(buy)).toBeGreaterThan(unifiedSignalSortScore(sell));
    expect(unifiedSignalSortScore(sell)).toBeGreaterThan(unifiedSignalSortScore(watch));
    expect(unifiedSignalSortScore(watch)).toBeGreaterThan(unifiedSignalSortScore(hold));
    expect(unifiedSignalSortScore(hold)).toBeGreaterThan(unifiedSignalSortScore(ready));
    expect(unifiedSignalSortScore(ready)).toBeGreaterThan(unifiedSignalSortScore(broken));
  });
});

describe('重点盯盘与个股历史', () => {
  it('分层优先于旧信号，缺失时回退到 kind', () => {
    expect(isFocusSignal(null)).toBe(false);
    expect(resolveAttentionTier(sampleSignal({ kind: 'sell' }))).toBe('position_alert');
    expect(resolveAttentionTier(sampleSignal({ kind: 'watch_buy' }))).toBe('buy_approaching');
    expect(isFocusSignal(sampleSignal({ kind: 'buy', attention_tier: 'quiet' }))).toBe(false);
    const ordered = [
      ['position_alert', 'stop_loss_hit', 'risk'], ['position_alert', 'near_stop_loss', 'risk'],
      ['position_alert', 'intraday_fade_trim', 'alt'], ['position_alert', 'trailing_take_profit', 'alt'],
      ['buy_triggered', 'buy_breakout', 'buy'], ['buy_triggered', 'buy_pullback_ma20', 'buy'],
      ['buy_triggered', 'buy_deep_rebound', 'alt'], ['buy_approaching', 'near_ma20', 'near'],
      ['buy_approaching', 'early_watch', 'near'], ['buy_approaching', 'deep_watch', 'near'],
      ['quiet', 'holding_safe', 'quiet'], ['quiet', 'watch_quiet', 'quiet'],
      ['quiet', 'overheated', 'quiet'], ['quiet', 'defense_blocked', 'quiet'],
      ['quiet', 'weak_excluded', 'quiet'],
    ] as const;
    let previous = Infinity;
    for (const [attention_tier, radar_status, tone] of ordered) {
      const sig = sampleSignal({ attention_tier, radar_status });
      expect(radarBadgeTone(sig)).toBe(tone);
      expect(focusSortScore(sig)).toBeLessThan(previous);
      previous = focusSortScore(sig);
      expect(unifiedSignalSortScore(sig)).toBe(previous);
    }
  });

  it('环境和结构', () => {
    expect(formatCompositeRegime(null).shortLabel).toBe('震荡');
    expect(formatCompositeRegime('bullish').guidance).toBe('容许趋势持有');
    expect(formatCompositeRegime('bearish').guidance).toBe('暂停新开仓');
    expect(radarSetupLabel('pullback_ma20_a1')).toBe('回踩MA20');
    expect(radarSetupLabel('deep_rebound_b1')).toBe('深调反包');
  });

  it('逐笔倒序不改变原数据，保留价格精度与逆风环境', () => {
    const profile = sampleProfile();
    const trades = ['2025-01-02', '2026-01-02'].map(entry_date => ({
      entry_date, strategy: profile.best_strategy, setup: 'breakout_a2' as const,
      regime: 'bearish' as const, entry_price: 1.234, exit_price: 1.2,
      exit_date: '2026-01-05', holding_days: 1, return_pct: -2.76,
      exit_reason: 'stop_loss' as const, entry_reason: '', exit_note: '止损', is_oos: false,
    }));
    profile.all_strategies = [{
      ...profile, strategy: profile.best_strategy, strategy_name: profile.best_strategy_name,
      win_count: 5, avg_win_pct: 4, avg_loss_pct: -2, oos_expectancy_pct: 1, oos_total_return_pct: 2, trades,
    }];
    const data = formatBacktestPanelData(profile, 3);
    expect(data.rows[0]).toMatchObject({ entryDate: '2026-01-02', setupLabel: '平台突破',
      regimeLabel: '逆风', entryPriceText: '1.234', exitPriceText: '1.200', returnText: '-2.76%' });
    expect(data.rows[0].entryRules).toContain('平台突破');
    expect(data.rows[0].exitRules.join('')).toContain('止损');
    Object.assign(trades[1], { initial_stop_price: 1.111, peak_return_pct: 6.2,
      entry_rules: ['平台放量'], exit_rules: ['破位'] });
    expect(formatBacktestPanelData(profile, 3).rows[0]).toMatchObject({
      initialStopText: '1.111', peakReturnText: '+6.2%', entryRules: ['平台放量'], exitRules: ['破位'],
    });
    expect(trades[0].entry_date).toBe('2025-01-02');
    expect(data.avgReturnText).toBe('+2.40%');
    expect(formatBacktestPanelData(null, 2).rows).toEqual([]);
  });
});

describe('formatWatchSignalSubrow', () => {
  it('忽略缺失或静默信号', () => {
    expect(formatWatchSignalSubrow(null)).toBeNull();
    expect(formatWatchSignalSubrow(sampleSignal({ attention_tier: 'quiet', radar_status: 'holding_safe' }))).toBeNull();
  });

  const labels = {
    stop_loss_hit: '破位止损', near_stop_loss: '逼近止损', intraday_fade_trim: '冲高减仓',
    trailing_take_profit: '移动止盈', buy_breakout: '平台突破', buy_pullback_ma20: '回踩MA20',
    buy_deep_rebound: '深调反包', near_ma20: '临近MA20', near_breakout: '临近突破',
    deep_watch: '深调观察', early_watch: '早盘观察', afternoon_caution: '午后观察',
  } as const;
  for (const status of Object.keys(labels) as (keyof typeof labels)[]) {
    it(status, () => {
      const sig = sampleSignal({ radar_status: status });
      expect(formatWatchSignalSubrow(sig)).toMatchObject({
        label: labels[status], tone: radarBadgeTone(sig), shortTag: formatCompactTickerBadge(sig)?.text,
      });
    });
  }

  it('优先显示失效价，持仓时显示止损，并保留原因与精度', () => {
    const sig = sampleSignal({ invalidation_price: 12.5, key_level_price: 13, reason: '放量', badge_text: '突破' });
    expect(formatWatchSignalSubrow(sig, 3)).toMatchObject({
      label: '突破', title: '突破 · 放量 · 失效 12.500', rightText: '失效 12.500',
    });
    expect(formatWatchSignalSubrow({ ...sig, has_position: true })?.rightText).toBe('止损 12.50');
  });

  it('跳过无效价位，按关键位、止损、共振依次回退', () => {
    const sig = sampleSignal({ invalidation_price: Infinity, key_level_price: 15, stop_loss_price: null, n_stop_price: 10 });
    expect(formatWatchSignalSubrow(sig)?.rightText).toBe('参考 15.00');
    expect(formatWatchSignalSubrow({ ...sig, key_level_label: '平台' })?.rightText).toBe('平台 15.00');
    expect(formatWatchSignalSubrow({ ...sig, key_level_price: NaN })?.rightText).toBe('止损 10.00');
    const empty = { ...sig, key_level_price: -1, n_stop_price: 0, badge_text: '' };
    expect(formatWatchSignalSubrow(empty)).toMatchObject({ label: '重点关注', rightText: '' });
    expect(formatWatchSignalSubrow({ ...empty, resonance_tag: '共振', radar_status: 'holding_safe' }))
      .toMatchObject({ tone: 'near', rightText: '共振' });
  });
});
