import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import type { V14DashboardResponse } from '@/types';

const { invokeMock, listenMock, emitMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(),
  emitMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ listen: listenMock, emit: emitMock }));

import { useStrategyStore } from './strategy';

function sampleDashboard(): V14DashboardResponse {
  return {
    snapshot: {
      as_of_date: '2026-12-25',
      updated_at: '2026-12-25T15:25:00+08:00',
      source: 'server',
      universe_count: 5100,
      eligible_all_count: 820,
      eligible_no688_count: 740,
      intraday_30m_applied: true,
      thermometer: {
        score: 9,
        regime_label: '寒冬防守',
        tone: 'defense',
        target_equity_pct: 20,
        attack_mode: false,
        small_cap_ok: false,
        breadth_ma20_pct: 18.2,
        breadth_up_pct: 31.0,
        zz1000_above_ma20: false,
        zz1000_above_ma60: false,
        sh_above_ma60: false,
        cap_mode_desc: '防守档：≥30亿中大盘红利',
        parking_etf_code: '511260',
        parking_etf_name: '十年国债ETF',
        guidance: '防守避险',
      },
      top_all: [],
      top_no688: [],
      etf_dom6: [],
      etf_g10: [],
      bond_etf: {
        code: '511260',
        name: '十年国债ETF',
        category: '债券',
        price: 135.2,
        r20_pct: 0.4,
        r60_pct: 1.2,
        above_ma20: true,
        trending: true,
        r2_trend_score: 0.9,
        vol20_pct: 2.1,
        target_weight: 1.0,
      },
      market_alerts: { '000651': ['业绩预亏'] },
      keep_ranks_all: {},
      keep_ranks_no688: {},
      ref_prices: { '600368': 5.2, '000651': 42.1 },
    },
    user_state: {
      config: {
        tier: 'd5_dom60',
        total_capital: 100000,
        exclude_star_688: true,
        exclude_bj: true,
        enable_intraday_30m: true,
        start_date: '2026-12-01',
      },
      tranches: [
        {
          id: 'A',
          offset_days: 0,
          holdings: [
            { code: '600368', name: '五洲交通', shares: 1000, cost_price: 5.0, entry_date: '2026-12-01' },
          ],
        },
      ],
      parking_holdings: [],
      etf_holdings: [
        { code: '518880', name: '黄金ETF', shares: 2000, cost_price: 6.1, entry_date: '2026-12-01' },
      ],
      cash_balance: 80000,
      ledger: [],
      nav_history: [],
      skipped_today_codes: [],
      updated_at: '2026-12-25T15:25:00+08:00',
    },
    action_plan: {
      as_of_date: '2026-12-25',
      status: 'routine_rotate',
      headline: '今日 A仓例行轮换（共 1 笔）',
      subline: '建议 14:40–14:50 从容下单',
      execution_window: '14:40–14:50',
      due_tranches: ['A'],
      etf_rebalance_due: false,
      tranche_statuses: [],
      orders: [
        {
          order_id: 'buy-A-600368',
          action: 'buy',
          engine: 'stock',
          tranche_id: 'A',
          code: '600368',
          name: '五洲交通',
          shares: 1000,
          ref_price: 5.2,
          est_amount: 5200,
          reason: 'A仓轮换新入选 #1',
          tags: ['回购'],
          rank: 1,
          can_substitute: true,
        },
      ],
      risk_alerts: [],
      current_equity_pct: 5,
      target_equity_pct: 20,
      total_market_value: 100000,
      stock_market_value: 5200,
      etf_market_value: 12200,
      parking_market_value: 0,
      cash_balance: 82600,
      next_action_hint: '下一次换仓：B仓',
      etf_allocations: [],
    },
    syncing: false,
    progress: null,
  };
}

describe('useStrategyStore (V14 + positions)', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    invokeMock.mockReset();
    listenMock.mockReset();
    emitMock.mockReset();
    emitMock.mockResolvedValue(undefined);
  });

  it('启动监听并正确读取 V14 仪表盘、分仓标签、突发告警与持仓 IPC 参数名', async () => {
    const handlers = new Map<string, (ev: { payload: unknown }) => void>();
    listenMock.mockImplementation(async (event: string, cb: (ev: { payload: unknown }) => void) => {
      handlers.set(event, cb);
      return () => {};
    });

    const dash = sampleDashboard();
    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      switch (cmd) {
        case 'v14_get_dashboard':
          return dash;
        case 'v14_get_history':
          return null;
        case 'get_positions':
          return [];
        case 'upsert_position':
          expect(args).toEqual({
            code: 'sh600519',
            market: 'CN',
            costPrice: 1480.5,
            quantity: 100,
            stopLossPct: 5,
            takeProfitPct: 12,
            stopLossPrice: 1420,
            entryDate: '2026-12-01',
            autoStopPrice: 1390,
            partialTpDone: true,
          });
          return {
            code: 'sh600519',
            market: 'CN',
            cost_price: 1480.5,
            quantity: 100,
            stop_loss_pct: 5,
            take_profit_pct: 12,
            stop_loss_price: 1420,
            entry_date: '2026-12-01',
            auto_stop_price: 1390,
            partial_tp_done: true,
            updated_at: '2026-12-14T10:00:00',
          };
        case 'delete_position':
          expect(args).toEqual({ code: 'sh600519', market: 'CN' });
          return undefined;
        default:
          throw new Error(`unexpected cmd: ${cmd}`);
      }
    });

    const store = useStrategyStore();
    await store.startListening({ full: true });

    expect(store.thermometer?.score).toBe(9);
    expect(store.hasPendingAction).toBe(true);
    expect(store.getV14Tranche('600368', 'CN')).toBe('A');
    expect(store.getV14Tranche('518880', 'CN')).toBe('ETF');
    expect(store.getV14Alerts('000651', 'CN')).toEqual(['业绩预亏']);

    // 14:35 提醒事件
    handlers.get('v14-action-reminder')?.({ payload: dash.action_plan });
    expect(store.actionReminder?.headline).toContain('A仓例行轮换');
    store.dismissReminder();
    expect(store.actionReminder).toBeNull();

    // 保存并删除通用持仓成本
    await store.savePosition({
      code: 'sh600519',
      market: 'CN',
      costPrice: 1480.5,
      quantity: 100,
      stopLossPct: 5,
      takeProfitPct: 12,
      stopLossPrice: 1420,
      entryDate: '2026-12-01',
      autoStopPrice: 1390,
      partialTpDone: true,
    });
    expect(store.getPosition('sh600519', 'CN')?.cost_price).toBe(1480.5);

    await store.removePosition('sh600519', 'CN');
    expect(store.getPosition('sh600519', 'CN')).toBeUndefined();
    expect(emitMock).toHaveBeenCalledWith('request-auto-sync');

    store.stopListening();
  });

  it('行情条/悬停浮窗 full=false 模式加载持仓与 V14 摘要，并监听 positions-changed', async () => {
    const handlers = new Map<string, (ev: { payload: unknown }) => void>();
    listenMock.mockImplementation(async (event: string, cb: (ev: { payload: unknown }) => void) => {
      handlers.set(event, cb);
      return () => {};
    });

    let positionsResult = [
      {
        code: 'sh510300',
        market: 'CN',
        cost_price: 3.852,
        quantity: null,
        stop_loss_pct: null,
        take_profit_pct: null,
        updated_at: '2026-12-14T10:00:00',
      },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'v14_get_dashboard') return sampleDashboard();
      if (cmd === 'get_positions') return positionsResult;
      throw new Error(`unexpected cmd in full=false mode: ${cmd}`);
    });

    const store = useStrategyStore();
    await store.startListening({ full: false });
    expect(store.getPosition('sh510300', 'CN')?.cost_price).toBe(3.852);
    expect(handlers.has('positions-changed')).toBe(true);
    expect(handlers.has('v14-action-reminder')).toBe(false);

    positionsResult = [
      {
        code: 'sh510300',
        market: 'CN',
        cost_price: 3.91,
        quantity: null,
        stop_loss_pct: null,
        take_profit_pct: null,
        updated_at: '2026-12-14T10:05:00',
      },
    ];
    handlers.get('positions-changed')?.({ payload: null });
    await Promise.resolve();
    await Promise.resolve();
    expect(store.getPosition('sh510300', 'CN')?.cost_price).toBe(3.91);

    store.stopListening();
  });
});
