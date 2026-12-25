import { describe, expect, it } from 'vitest';
import type { LiveSignal, StockStrategyProfile } from '@/types';
import {
  buildTickerWatchSections,
  calcPositionPnlPct,
  exitReasonLabel,
  focusSortScore,
  formatBacktestPanelData,
  formatCompactTickerBadge,
  formatCompositeRegime,
  formatMarketThermometer,
  formatSignedPct,
  formatTickerPositionDisplay,
  formatWatchSignalSubrow,
  isActionableSignal,
  isEligibleAShare,
  isFocusSignal,
  isStrategyEligible,
  isStrongSignal,
  matchesSignalAlertMode,
  pctToneClass,
  radarBadgeTone,
  radarSetupLabel,
  regimeLabel,
  resolveAttentionTier,
  signalSortRank,
  sortItemsByPosition,
  summarizeGroupSignals,
  supportsPosition,
  unifiedSignalSortScore,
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
    score: 50,
    current_price: 1520.0,
    reference_price: 1510.0,
    stop_loss_price: 1460.0,
    n_stop_price: 1460.0,
    target_price: 1620.0,
    volume_ratio: 1.65,
    vwap_diff_pct: 0.3,
    market_regime: 'bullish',
    stage: 'pullback_ready',
    pullback_days: 7,
    pullback_depth_pct: 11.2,
    intraday_tag: '大盘共振',
    position_pnl_pct: null,
    has_position: false,
    reason: '放量(1.7x)过15日高点1510.00 · 分时站稳均价 · 大盘共振',
    badge_text: '平台突破',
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
    ['stop_loss_hit', '破位', 'risk'],
    ['near_stop_loss', '破位近', 'risk'],
    ['intraday_fade_trim', '减仓', 'alt'],
    ['trailing_take_profit', '止盈', 'alt'],
    ['buy_breakout', '突破', 'buy'],
    ['buy_pullback_ma20', '回踩', 'buy'],
    ['buy_deep_rebound', '反包', 'alt'],
    ['near_ma20', '近MA20', 'near'],
    ['near_breakout', '近突破', 'near'],
    ['deep_watch', '深调', 'near'],
    ['early_watch', '早盘', 'near'],
    ['afternoon_caution', '午后', 'near'],
  ] as const)('%s', (radar_status, text, tone) => {
    const sig = sampleSignal({
      radar_status,
      attention_tier: 'buy_approaching',
      invalidation_price: 12.3,
      has_position: false,
    });
    expect(formatCompactTickerBadge(sig)).toEqual({
      text,
      tone,
      title: `${sig.badge_text} · ${sig.reason} · 失效 12.3`,
    });
  });
});

describe('formatMarketThermometer & formatCompositeRegime', () => {
  it('输出复合市况温度计与指引', () => {
    expect(formatMarketThermometer('bullish')).toEqual({
      label: '顺风',
      guidance: '容许趋势持有',
      compact: '顺风 · 趋势持有',
      tone: 'bull',
    });
    expect(formatMarketThermometer(null)).toEqual({
      label: '震荡',
      guidance: '短线快打',
      compact: '震荡 · 短线快打',
      tone: 'neutral',
    });
    expect(formatMarketThermometer('bearish')).toEqual({
      label: '防守',
      guidance: '暂停新开仓',
      compact: '防守 · 暂停开仓',
      tone: 'bear',
    });
    expect(formatCompositeRegime(null).shortLabel).toBe('震荡');
    expect(formatCompositeRegime('bullish').guidance).toBe('容许趋势持有');
    expect(formatCompositeRegime('bearish').guidance).toBe('暂停新开仓');
    expect(regimeLabel('bullish')).toBe('多头');
    expect(regimeLabel('bearish')).toBe('弱势');
    expect(regimeLabel('neutral')).toBe('震荡');
  });
});

describe('summarizeGroupSignals / alert modes / signal priority', () => {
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
    expect(sum1.tooltip).toBe('2 买点 · 1 临近观察');

    const sum2 = summarizeGroupSignals(
      [
        { code: 'sh600519', market: 'CN' },
        { code: 'sz002594', market: 'CN' },
      ],
      getSig,
    );
    expect(sum2.topTone).toBe('stop');
    expect(sum2.strongCount).toBe(2);
    expect(sum2.tooltip).toBe('1 止损预警 · 1 买点');
  });

  it('优先级排序与提醒范围匹配正确', () => {
    expect(isActionableSignal('buy')).toBe(true);
    expect(isActionableSignal('neutral')).toBe(false);
    expect(isStrongSignal('buy')).toBe(true);
    expect(isStrongSignal('stop_loss')).toBe(true);
    expect(isStrongSignal('watch_buy')).toBe(false);
    expect(matchesSignalAlertMode('buy', 'off')).toBe(false);
    expect(matchesSignalAlertMode('buy', 'strong')).toBe(true);
    expect(matchesSignalAlertMode('watch_buy', 'strong')).toBe(false);
    expect(matchesSignalAlertMode('watch_buy', 'actionable')).toBe(true);

    expect(signalSortRank('stop_loss')).toBeGreaterThan(signalSortRank('buy'));
    expect(signalSortRank('buy')).toBeGreaterThan(signalSortRank('sell'));
    expect(signalSortRank('sell')).toBeGreaterThan(signalSortRank('watch_buy'));
    expect(signalSortRank('watch_buy')).toBeGreaterThan(signalSortRank('hold'));
    expect(signalSortRank('hold')).toBeGreaterThan(signalSortRank('neutral'));
  });
});

describe('supportsPosition / sortItemsByPosition / formatTickerPositionDisplay', () => {
  it('supportsPosition 排除指数并计算盈亏；sortItemsByPosition 置顶止损/卖点', () => {
    expect(supportsPosition('sh600519', 'CN')).toBe(true);
    expect(supportsPosition('sh510300', 'CN')).toBe(true);
    expect(supportsPosition('sh000001', 'CN')).toBe(false);
    expect(calcPositionPnlPct(10.5, 10)).toBeCloseTo(5, 6);
    expect(formatTickerPositionDisplay(10, 10.5, 2)).toEqual({
      costText: '10.00',
      pnlText: '+5.0%',
      tone: 'up',
    });
    expect(pctToneClass(1)).toBe('up');
    expect(pctToneClass(-1)).toBe('down');
    expect(pctToneClass(0)).toBe('flat');
    expect(formatSignedPct(1.234)).toBe('+1.23%');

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
      (code) => held.has(code),
      (code) => signals.get(code),
    );
    expect(sections.positions).toEqual([stop, sell, quiet, noSignal]);
    expect(sections.signals).toEqual([buy, tied, near]);
  });
});

describe('重点盯盘与个股历史', () => {
  it('分层优先于旧信号，缺失时回退到 kind，且无新版字段时仍保留兼容排序', () => {
    expect(isFocusSignal(null)).toBe(false);
    expect(resolveAttentionTier(sampleSignal({ kind: 'sell' }))).toBe('position_alert');
    expect(resolveAttentionTier(sampleSignal({ kind: 'watch_buy' }))).toBe('buy_approaching');
    expect(isFocusSignal(sampleSignal({ kind: 'buy', attention_tier: 'quiet' }))).toBe(false);

    const ordered = [
      ['position_alert', 'stop_loss_hit', 'risk'],
      ['position_alert', 'near_stop_loss', 'risk'],
      ['position_alert', 'intraday_fade_trim', 'alt'],
      ['position_alert', 'trailing_take_profit', 'alt'],
      ['buy_triggered', 'buy_breakout', 'buy'],
      ['buy_triggered', 'buy_pullback_ma20', 'buy'],
      ['buy_triggered', 'buy_deep_rebound', 'alt'],
      ['buy_approaching', 'near_ma20', 'near'],
      ['buy_approaching', 'early_watch', 'near'],
      ['buy_approaching', 'deep_watch', 'near'],
      ['quiet', 'holding_safe', 'quiet'],
      ['quiet', 'watch_quiet', 'quiet'],
      ['quiet', 'overheated', 'quiet'],
      ['quiet', 'defense_blocked', 'quiet'],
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

    // Legacy fallback ordering when attention_tier / radar_status are absent
    expect(unifiedSignalSortScore(sampleSignal({ kind: 'stop_loss' }))).toBeGreaterThan(
      unifiedSignalSortScore(sampleSignal({ kind: 'buy' })),
    );
    expect(unifiedSignalSortScore(sampleSignal({ kind: 'buy' }))).toBeGreaterThan(
      unifiedSignalSortScore(sampleSignal({ kind: 'neutral', stage: 'pullback_ready' })),
    );
  });

  it('形态与退出原因文案与 V8 引擎对齐', () => {
    expect(radarSetupLabel('breakout_a2')).toBe('平台突破');
    expect(radarSetupLabel('pullback_ma20_a1')).toBe('回踩MA20');
    expect(radarSetupLabel('deep_rebound_b1')).toBe('深调反包');
    expect(exitReasonLabel('stop_loss')).toBe('触及止损');
    expect(exitReasonLabel('take_profit')).toBe('达标止盈');
    expect(exitReasonLabel('trailing_stop')).toBe('移动止盈');
    expect(exitReasonLabel('time_stop')).toBe('到期离场');
  });

  it('逐笔倒序不改变原数据，保留价格精度与逆风环境', () => {
    const profile = sampleProfile();
    const trades = ['2025-01-02', '2026-01-02'].map((entry_date) => ({
      entry_date,
      strategy: profile.best_strategy,
      setup: 'breakout_a2' as const,
      regime: 'bearish' as const,
      entry_price: 1.234,
      exit_price: 1.2,
      exit_date: '2026-01-05',
      holding_days: 1,
      return_pct: -2.76,
      exit_reason: 'stop_loss' as const,
      entry_reason: '',
      exit_note: '止损',
      is_oos: false,
    }));
    profile.all_strategies = [
      {
        ...profile,
        strategy: profile.best_strategy,
        strategy_name: profile.best_strategy_name,
        win_count: 5,
        avg_win_pct: 4,
        avg_loss_pct: -2,
        oos_expectancy_pct: 1,
        oos_total_return_pct: 2,
        trades,
      },
    ];
    const data = formatBacktestPanelData(profile, 3);
    expect(data.rows[0]).toMatchObject({
      entryDate: '2026-01-02',
      setupLabel: '平台突破',
      regimeLabel: '逆风',
      entryPriceText: '1.234',
      exitPriceText: '1.200',
      returnText: '-2.76%',
    });
    expect(data.rows[0].entryRules).toContain('平台突破');
    expect(data.rows[0].exitRules.join('')).toContain('止损');
    Object.assign(trades[1], {
      initial_stop_price: 1.111,
      peak_return_pct: 6.2,
      entry_rules: ['平台放量'],
      exit_rules: ['破位'],
    });
    expect(formatBacktestPanelData(profile, 3).rows[0]).toMatchObject({
      initialStopText: '1.111',
      peakReturnText: '+6.2%',
      entryRules: ['平台放量'],
      exitRules: ['破位'],
    });
    expect(trades[0].entry_date).toBe('2025-01-02');
    expect(data.avgReturnText).toBe('+2.40%');
    expect(formatBacktestPanelData(null, 2).rows).toEqual([]);
  });
});

describe('formatWatchSignalSubrow', () => {
  it('忽略缺失或静默信号', () => {
    expect(formatWatchSignalSubrow(null)).toBeNull();
    expect(
      formatWatchSignalSubrow(sampleSignal({ attention_tier: 'quiet', radar_status: 'holding_safe' })),
    ).toBeNull();
  });

  const labels = {
    stop_loss_hit: '破位止损',
    near_stop_loss: '逼近止损',
    intraday_fade_trim: '冲高减仓',
    trailing_take_profit: '移动止盈',
    buy_breakout: '平台突破',
    buy_pullback_ma20: '回踩MA20',
    buy_deep_rebound: '深调反包',
    near_ma20: '临近MA20',
    near_breakout: '临近突破',
    deep_watch: '深调观察',
    early_watch: '早盘观察',
    afternoon_caution: '午后观察',
  } as const;
  for (const status of Object.keys(labels) as (keyof typeof labels)[]) {
    it(status, () => {
      const sig = sampleSignal({ radar_status: status });
      expect(formatWatchSignalSubrow(sig)).toMatchObject({
        label: labels[status],
        tone: radarBadgeTone(sig),
        shortTag: formatCompactTickerBadge(sig)?.text,
      });
    });
  }

  it('优先显示失效价，持仓时显示止损，并保留原因与精度', () => {
    const sig = sampleSignal({ invalidation_price: 12.5, key_level_price: 13, reason: '放量', badge_text: '突破' });
    expect(formatWatchSignalSubrow(sig, 3)).toMatchObject({
      label: '突破',
      title: '突破 · 放量 · 失效 12.500',
      rightText: '失效 12.500',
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
