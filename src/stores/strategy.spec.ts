import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';

const { invokeMock, listenMock, emitMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(),
  emitMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ listen: listenMock, emit: emitMock }));

import { useStrategyStore } from './strategy';

describe('useStrategyStore', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    invokeMock.mockReset();
    listenMock.mockReset();
    emitMock.mockReset();
    emitMock.mockResolvedValue(undefined);
  });

  it('启动监听并正确接收实时信号推送与持仓 IPC 参数名', async () => {
    const handlers = new Map<string, (ev: { payload: unknown }) => void>();
    listenMock.mockImplementation(async (event: string, cb: (ev: { payload: unknown }) => void) => {
      handlers.set(event, cb);
      return () => {};
    });

    invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      switch (cmd) {
        case 'get_live_signals':
          return [];
        case 'get_strategy_profiles':
          return {
            profiles: [],
            eligible_count: 3,
            skipped_non_a_count: 2,
            high_confidence_count: 1,
            medium_confidence_count: 1,
            benchmark_regimes: { sh000001: 'bullish' },
            analyzing: false,
            progress_done: 3,
            progress_total: 3,
          };
        case 'get_positions':
          return [];
        case 'upsert_position':
          // 断言 camelCase IPC 参数与 Rust snake_case 对齐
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
    expect(store.overview?.skipped_non_a_count).toBe(2);

    // 模拟后端推送实时信号
    handlers.get('signals-updated')?.({
      payload: [
        {
          code: 'sh600519',
          market: 'CN',
          name: '贵州茅台',
          kind: 'buy',
          strategy: 'trend_pullback',
          strategy_name: '顺势回踩',
          confidence: 'high',
          win_rate: 70,
          oos_win_rate: 66.7,
          score: 90,
          current_price: 1500,
          market_regime: 'bullish',
          has_position: false,
          reason: '缩量回踩MA10企稳',
          badge_text: '买·回踩',
          updated_at: 1700000000,
        },
      ],
    });
    expect(store.strongSignalCount).toBe(1);
    expect(store.getSignal('sh600519', 'CN')?.badge_text).toBe('买·回踩');

    // 模拟盘中新信号触发事件：支持按提醒模式过滤，并在信号回退观望时自动清理过期提醒
    handlers.get('signal-triggered')?.({
      payload: [
        {
          signal: {
            code: 'sh600519',
            market: 'CN',
            name: '贵州茅台',
            kind: 'buy',
            strategy: 'trend_pullback',
            strategy_name: '顺势回踩',
            confidence: 'high',
            win_rate: 70,
            oos_win_rate: 66.7,
            score: 90,
            current_price: 1500,
            market_regime: 'bullish',
            has_position: false,
            reason: '缩量回踩MA10企稳',
            badge_text: '买·回踩',
            updated_at: 1700000001,
          },
          previous_kind: 'neutral',
          triggered_at: 1700000001,
        },
        {
          signal: {
            code: 'sz300750',
            market: 'CN',
            name: '宁德时代',
            kind: 'watch_buy',
            strategy: 'trend_pullback',
            strategy_name: '趋势分时回调',
            confidence: 'medium',
            win_rate: 64,
            oos_win_rate: 58,
            score: 75,
            current_price: 268,
            market_regime: 'bullish',
            has_position: false,
            reason: '回踩支撑均线分时稳住2次，可轻仓试错',
            badge_text: '试·稳2次',
            updated_at: 1700000001,
          },
          previous_kind: 'neutral',
          triggered_at: 1700000001,
        },
      ],
    });

    expect(store.getVisibleAlerts('off')).toHaveLength(0);
    expect(store.getVisibleAlerts('strong').map((a) => a.signal.code)).toEqual(['sh600519']);
    expect(store.getVisibleAlerts('actionable').map((a) => a.signal.code)).toEqual(['sh600519', 'sz300750']);
    expect(store.getUnreadAlertKeys('strong').has('CN:sh600519')).toBe(true);
    expect(store.getRecentAlertKeys('strong').has('CN:sh600519')).toBe(true);

    store.dismissAlerts();
    expect(store.getVisibleAlerts('actionable')).toHaveLength(0);
    // 仅关闭横幅时未读角标与刚触发标记仍保留，直到用户查看
    expect(store.getUnreadAlertKeys('strong').has('CN:sh600519')).toBe(true);

    store.markAlertsRead();
    expect(store.getUnreadAlertKeys('strong').size).toBe(0);
    expect(store.getRecentAlertKeys('strong').has('CN:sh600519')).toBe(true);

    // 信号恢复观望后，过期 recent 自动清理
    handlers.get('signals-updated')?.({
      payload: [
        {
          code: 'sh600519',
          market: 'CN',
          name: '贵州茅台',
          kind: 'neutral',
          strategy: 'trend_pullback',
          strategy_name: '顺势回踩',
          confidence: 'high',
          win_rate: 70,
          oos_win_rate: 66.7,
          score: 30,
          current_price: 1490,
          market_regime: 'bullish',
          has_position: false,
          reason: '观望',
          badge_text: '观望',
          updated_at: 1700000010,
        },
      ],
    });
    expect(store.getRecentAlertKeys('strong').size).toBe(0);

    // 保存并删除持仓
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
    expect(store.getPosition('sh600519', 'CN')?.stop_loss_price).toBe(1420);

    await store.removePosition('sh600519', 'CN');
    expect(store.getPosition('sh600519', 'CN')).toBeUndefined();
    expect(emitMock).toHaveBeenCalledWith('request-auto-sync');

    store.stopListening();
  });

  it('行情条/悬停浮窗 full=false 模式也会加载持仓并监听 positions-changed 实时同步', async () => {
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
      if (cmd === 'get_live_signals') return [];
      if (cmd === 'get_positions') return positionsResult;
      throw new Error(`unexpected cmd in full=false mode: ${cmd}`);
    });

    const store = useStrategyStore();
    await store.startListening({ full: false });
    expect(store.getPosition('sh510300', 'CN')?.cost_price).toBe(3.852);
    expect(handlers.has('positions-changed')).toBe(true);
    expect(handlers.has('strategy-profiles-updated')).toBe(false);

    // 另一窗口改了持仓成本后触发 positions-changed，本窗口自动刷新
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
