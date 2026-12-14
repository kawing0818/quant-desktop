import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';

const { invokeMock, listenMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ listen: listenMock }));

import { useStrategyStore } from './strategy';

describe('useStrategyStore', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    invokeMock.mockReset();
    listenMock.mockReset();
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
          });
          return {
            code: 'sh600519',
            market: 'CN',
            cost_price: 1480.5,
            quantity: 100,
            stop_loss_pct: 5,
            take_profit_pct: 12,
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

    // 保存并删除持仓
    await store.savePosition({
      code: 'sh600519',
      market: 'CN',
      costPrice: 1480.5,
      quantity: 100,
      stopLossPct: 5,
      takeProfitPct: 12,
    });
    expect(store.getPosition('sh600519', 'CN')?.cost_price).toBe(1480.5);

    await store.removePosition('sh600519', 'CN');
    expect(store.getPosition('sh600519', 'CN')).toBeUndefined();

    store.stopListening();
  });
});
