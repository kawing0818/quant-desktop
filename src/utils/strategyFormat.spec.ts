import { describe, expect, it } from 'vitest';
import type { StockPosition, V14ActionPlan, V14Config, V14Thermometer, V14UserState } from '@/types';
import {
  buildV14HoldingsRows,
  calcPositionPnlPct,
  eastmoneyNoticeUrl,
  estimateV14OrderFee,
  formatSignedPct,
  formatTickerPositionDisplay,
  formatV14CapitalCompact,
  formatV14StockBadge,
  formatV14Thermometer,
  formatV14TickerAction,
  formatYuan,
  isStrategyEligible,
  pctToneClass,
  positionToUpsertPayload,
  resolveV14ExecutionDate,
  sortItemsByPosition,
  summarizeV14Orders,
  supportsPosition,
  v14ConfigSummaryText,
  v14PlanStatusMeta,
  v14TierMeta,
} from './strategyFormat';

describe('V14 strategy formatters', () => {
  it('formats V14 stock badges prioritizing risk alerts over tranche tags', () => {
    expect(formatV14StockBadge(null, null)).toBeNull();
    expect(formatV14StockBadge('A', [])).toEqual({
      text: 'V14·A仓',
      tone: 'near',
      title: 'V14 策略持仓（V14·A仓）',
    });
    expect(formatV14StockBadge('ETF', [])).toEqual({
      text: 'V14·ETF',
      tone: 'near',
      title: 'V14 策略持仓（V14·ETF）',
    });
    expect(formatV14StockBadge('国债', [])).toEqual({
      text: 'V14·国债',
      tone: 'near',
      title: 'V14 策略持仓（V14·国债）',
    });
    expect(formatV14StockBadge('B', ['业绩预亏', '大额解禁'])).toEqual({
      text: '突雷',
      tone: 'risk',
      title: 'V14 排雷预警：业绩预亏；大额解禁',
    });
  });

  it('formats 6-tier V14 thermometer across states', () => {
    expect(formatV14Thermometer(null)).toMatchObject({
      label: '待同步',
      tone: 'neutral',
    });

    const bull: V14Thermometer = {
      score: 78,
      regime_label: '强势进攻',
      tone: 'bull',
      target_equity_pct: 100,
      attack_mode: true,
      small_cap_ok: true,
      breadth_ma20_pct: 68.5,
      breadth_up_pct: 62,
      zz1000_above_ma20: true,
      zz1000_above_ma60: true,
      sh_above_ma60: true,
      cap_mode_desc: '进攻档：≤50亿冷门绩优小盘',
      parking_etf_code: '511260',
      parking_etf_name: '十年国债ETF',
      guidance: '满仓进攻',
    };
    expect(formatV14Thermometer(bull)).toMatchObject({
      label: '强势进攻 78分',
      compact: '强势进攻 · 股仓100%',
      tone: 'bull',
    });

    const defense: V14Thermometer = {
      ...bull,
      score: 9,
      regime_label: '寒冬防守',
      tone: 'defense',
      target_equity_pct: 20,
      attack_mode: false,
      small_cap_ok: false,
      cap_mode_desc: '防守档：≥30亿中大盘红利',
    };
    expect(formatV14Thermometer(defense)).toMatchObject({
      label: '寒冬防守 9分',
      compact: '寒冬防守 · 股仓20%',
      tone: 'bear',
    });
  });

  it('maps plan status metadata, tier metadata, Eastmoney notice URL, and Yuan formatting', () => {
    expect(v14PlanStatusMeta('rest')).toEqual({ badge: '今日安心躺平', tone: 'ok' });
    expect(v14PlanStatusMeta('risk_alert')).toEqual({ badge: '突发排雷告警', tone: 'danger' });
    expect(v14PlanStatusMeta('routine_rotate')).toEqual({ badge: '例行分仓轮换', tone: 'warn' });
    expect(v14PlanStatusMeta('etf_rebalance')).toEqual({ badge: '双周 ETF 再平衡', tone: 'warn' });
    expect(v14TierMeta('d5_dom60').recommended).toBe(true);
    expect(eastmoneyNoticeUrl('sh600519')).toBe('https://data.eastmoney.com/notices/stock/600519.html');
    expect(eastmoneyNoticeUrl('000651')).toBe('https://data.eastmoney.com/notices/stock/000651.html');
    expect(formatYuan(12500)).toBe('¥12,500');
    expect(formatYuan(null)).toBe('--');
  });

  it('resolves execution date to today on weekdays after yesterday snapshot and estimates broker fees', () => {
    // Monday 2026-12-28 14:45 Beijing (06:45 UTC) acting on Friday 2026-12-25 snapshot -> stamps 2026-12-28
    expect(resolveV14ExecutionDate('2026-12-25', new Date('2026-12-28T06:45:00Z'))).toBe('2026-12-28');
    // Sunday 2026-12-27 14:00 Beijing (06:00 UTC) acting on Friday 2026-12-25 snapshot -> keeps 2026-12-25
    expect(resolveV14ExecutionDate('2026-12-25', new Date('2026-12-27T06:00:00Z'))).toBe('2026-12-25');
    // Friday 2026-12-25 15:30 Beijing (07:30 UTC) with Friday snapshot -> keeps 2026-12-25
    expect(resolveV14ExecutionDate('2026-12-25', new Date('2026-12-25T07:30:00Z'))).toBe('2026-12-25');

    // Stock buy ¥10,000 -> min ¥5 commission; stock sell ¥10,000 -> ¥5 comm + ¥5 stamp = ¥10
    expect(estimateV14OrderFee('stock', 'buy', 10000)).toBe(5);
    expect(estimateV14OrderFee('stock', 'sell', 10000)).toBe(10);
    // Stock sell ¥50,000 -> ¥12.50 comm + ¥25 stamp = ¥37.50
    expect(estimateV14OrderFee('stock', 'sell', 50000)).toBe(37.5);
    // ETF ¥10,000 -> ¥2.00; small ETF ¥1,000 -> min ¥1.00
    expect(estimateV14OrderFee('all_weather_etf', 'buy', 10000)).toBe(2);
    expect(estimateV14OrderFee('parking_bond', 'sell', 1000)).toBe(1);
  });

  it('formats compact capital, config summary pill, order totals, holdings rows, and ticker banner', () => {
    expect(formatV14CapitalCompact(100000)).toBe('10万');
    expect(formatV14CapitalCompact(250000)).toBe('25万');
    expect(formatV14CapitalCompact(15000)).toBe('1.5万');
    expect(formatV14CapitalCompact(12345)).toBe('¥12,345');

    const cfg: V14Config = {
      tier: 'd5_dom60',
      total_capital: 100000,
      exclude_star_688: true,
      exclude_bj: true,
      enable_intraday_30m: true,
      start_date: null,
    };
    expect(v14ConfigSummaryText(cfg)).toBe('均衡双核 D5 · 10万 · 不含688');
    expect(v14ConfigSummaryText({ ...cfg, tier: 'd0d_bond', exclude_star_688: false })).toBe(
      '纯股进攻 D0d · 10万',
    );

    const sum = summarizeV14Orders([
      {
        order_id: 's1',
        action: 'sell',
        engine: 'stock',
        tranche_id: 'A',
        code: '600001',
        name: '甲股',
        shares: 1000,
        ref_price: 10,
        est_amount: 10000,
        reason: '轮出',
        tags: [],
        can_substitute: false,
      },
      {
        order_id: 'b1',
        action: 'buy',
        engine: 'stock',
        tranche_id: 'A',
        code: '600002',
        name: '乙股',
        shares: 500,
        ref_price: 15,
        est_amount: 7500,
        reason: '轮入',
        tags: [],
        can_substitute: true,
      },
    ]);
    expect(sum).toEqual({ sellCount: 1, buyCount: 1, sellTotal: 10000, buyTotal: 7500 });

    const userState: V14UserState = {
      config: cfg,
      tranches: [
        {
          id: 'A',
          offset_days: 0,
          holdings: [
            { code: '600001', name: '甲股', shares: 1000, cost_price: 10, entry_date: '2026-12-01' },
          ],
        },
      ],
      parking_holdings: [
        { code: '511260', name: '十年国债ETF', shares: 100, cost_price: 130, entry_date: '2026-12-01' },
      ],
      etf_holdings: [
        { code: '518880', name: '黄金ETF', shares: 1000, cost_price: 6, entry_date: '2026-12-01' },
      ],
      cash_balance: 50000,
      ledger: [],
      nav_history: [],
      skipped_today_codes: [],
      updated_at: '2026-12-25',
    };
    const rows = buildV14HoldingsRows(userState, {
      ref_prices: { '600001': 11, '518880': 6.6 },
    } as never);
    expect(rows).toHaveLength(3);
    expect(rows[0]).toMatchObject({ group: 'A仓', engine: 'stock', marketValue: 11000, pnlPct: 10 });
    expect(rows[1]).toMatchObject({ group: '全天候ETF', engine: 'all_weather_etf', marketValue: 6600 });
    expect(rows[2]).toMatchObject({ group: '国债避险', engine: 'parking_bond', marketValue: 13000, pnlPct: 0 });

    const basePlan: V14ActionPlan = {
      as_of_date: '2026-12-25',
      status: 'rest',
      headline: '今日无需操作',
      subline: '',
      execution_window: '14:40-14:50',
      due_tranches: [],
      etf_rebalance_due: false,
      tranche_statuses: [],
      orders: [],
      risk_alerts: [],
      current_equity_pct: 60,
      target_equity_pct: 60,
      total_market_value: 100000,
      stock_market_value: 60000,
      etf_market_value: 40000,
      parking_market_value: 0,
      cash_balance: 0,
      next_action_hint: '',
      etf_allocations: [],
    };
    expect(formatV14TickerAction(basePlan)).toBeNull();
    expect(
      formatV14TickerAction({
        ...basePlan,
        status: 'routine_rotate',
        due_tranches: ['A'],
        orders: [
          {
            order_id: 'b1',
            action: 'buy',
            engine: 'stock',
            tranche_id: 'A',
            code: '600002',
            name: '乙股',
            shares: 500,
            ref_price: 15,
            est_amount: 7500,
            reason: '轮入',
            tags: [],
            can_substitute: true,
          },
        ],
      }),
    ).toEqual({
      badge: 'V14',
      text: 'A仓例行轮换',
      countText: '1笔',
      tone: 'warn',
    });
    expect(
      formatV14TickerAction({
        ...basePlan,
        status: 'risk_alert',
        risk_alerts: [{ code: '600001', name: '甲股', tranche_id: 'A', reasons: ['预亏'] }],
      }),
    ).toEqual({
      badge: '突雷',
      text: '甲股等 1 只持仓告警',
      countText: '1项',
      tone: 'danger',
    });
  });
});

describe('position & eligibility helpers', () => {
  it('checks A-share eligibility and position support', () => {
    expect(isStrategyEligible('sh600519', 'CN')).toBe(true);
    expect(isStrategyEligible('sh510300', 'CN')).toBe(true);
    expect(isStrategyEligible('sh000001', 'CN')).toBe(false);
    expect(isStrategyEligible('AAPL', 'US')).toBe(false);

    expect(supportsPosition('sh600519', 'CN')).toBe(true);
    expect(supportsPosition('AAPL', 'US')).toBe(true);
    expect(supportsPosition('sh000001', 'CN')).toBe(false);
    expect(supportsPosition('sh600519', 'CN', 'index')).toBe(false);
  });

  it('calculates PnL, ticker position display, signed pct, and tones', () => {
    expect(calcPositionPnlPct(11, 10)).toBeCloseTo(10);
    expect(calcPositionPnlPct(0, 10)).toBeNull();
    expect(formatSignedPct(3.456, 2)).toBe('+3.46%');
    expect(formatSignedPct(-1.2, 1)).toBe('-1.2%');
    expect(pctToneClass(0.5)).toBe('up');
    expect(pctToneClass(-0.5)).toBe('down');
    expect(pctToneClass(0)).toBe('flat');

    expect(formatTickerPositionDisplay(10, 10.5, 2)).toEqual({
      costText: '10.00',
      pnlText: '+5.0%',
      tone: 'up',
    });
    expect(formatTickerPositionDisplay(0, 10.5, 2)).toBeNull();
  });

  it('deduplicates and filters held items in sortItemsByPosition', () => {
    const items = [
      { code: 'sh000001', market: 'CN' },
      { code: 'sh600519', market: 'CN' },
      { code: 'sh600519', market: 'CN' },
      { code: 'sz000651', market: 'CN' },
    ];
    const res = sortItemsByPosition(items, (c) => c === 'sh600519' || c === 'sh000001');
    expect(res).toEqual([{ code: 'sh600519', market: 'CN' }]);
  });

  it('converts StockPosition to upsert payload cleanly', () => {
    const pos: StockPosition = {
      code: 'sh600519',
      market: 'CN',
      cost_price: 1500,
      quantity: 100,
      stop_loss_pct: 6,
      take_profit_pct: 15,
      stop_loss_price: 1410,
      entry_date: '2026-12-01',
      auto_stop_price: 1400,
      partial_tp_done: true,
      updated_at: '2026-12-10T10:00:00',
    };
    expect(positionToUpsertPayload(pos)).toEqual({
      code: 'sh600519',
      market: 'CN',
      costPrice: 1500,
      quantity: 100,
      stopLossPct: 6,
      takeProfitPct: 15,
      stopLossPrice: 1410,
      entryDate: '2026-12-01',
      autoStopPrice: 1400,
      partialTpDone: true,
    });
  });
});
