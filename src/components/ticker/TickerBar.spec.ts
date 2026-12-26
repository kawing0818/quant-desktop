// @vitest-environment happy-dom
import { createApp, h, nextTick } from 'vue';
import { createPinia } from 'pinia';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const { invokeMock, listenMock, emitMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(async () => () => {}),
  emitMock: vi.fn(async () => undefined),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ listen: listenMock, emit: emitMock }));
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    scaleFactor: vi.fn(async () => 1),
    isVisible: vi.fn(async () => true),
    startDragging: vi.fn(async () => undefined),
    onScaleChanged: vi.fn(async () => () => {}),
    onMoved: vi.fn(async () => () => {}),
  }),
}));

import TickerBar from './TickerBar.vue';

let host: HTMLDivElement;
let unmount: (() => void) | null = null;

beforeEach(() => {
  host = document.createElement('div');
  document.body.appendChild(host);
  invokeMock.mockReset();
  listenMock.mockClear();
  emitMock.mockClear();
  invokeMock.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'get_settings':
        return {
          ticker_show_turnover_delta: '1',
          ticker_chart_mode: 'on',
          ticker_signal_mode: 'active',
          ticker_sort_mode: 'default',
        };
      case 'list_datasources':
        return [['tencent', '主数据源']];
      case 'list_index_pool':
        return [['s_sh000001', '上证指数']];
      case 'get_autostart':
      case 'get_portable_mode':
      case 'is_store_build':
        return false;
      case 'get_watchlist':
        return {
          items: [{ id: 1, code: 'sz002687', market: 'CN', name: '乔治白', added_at: '' }],
          groups: [{ id: 1, name: '自选', sort_order: 0, watch_ids: [1] }],
          default_group_id: 1,
        };
      case 'get_positions':
        return [
          {
            code: 'sz002687',
            market: 'CN',
            cost_price: 7.42,
            updated_at: '2026-12-26T15:00:00',
          },
        ];
      case 'v14_get_dashboard':
        return {
          snapshot: null,
          user_state: { tranches: [], etf_holdings: [], parking_holdings: [] },
          action_plan: null,
          syncing: false,
          progress: null,
        };
      case 'get_quotes':
      case 'get_indices':
      case 'get_intraday':
        return [];
      case 'get_ticker_turnover_deltas':
        return {};
      case 'set_window_theme':
      case 'resize_ticker_window':
        return undefined;
      default:
        return undefined;
    }
  });
});

afterEach(() => {
  unmount?.();
  unmount = null;
  host.remove();
});

it('mounts TickerBar without initialization errors and renders unified tabs and column headers', async () => {
  const app = createApp(() => h(TickerBar));
  app.use(createPinia());
  app.mount(host);
  unmount = () => app.unmount();

  await vi.waitFor(() => {
    const tabsText = Array.from(host.querySelectorAll('.ticker-group-tab')).map((el) =>
      el.textContent?.replace(/\s+/g, ' ').trim(),
    );
    expect(tabsText).toEqual(['盯盘1', '自选1']);
  });
  await nextTick();

  expect(host.querySelector('.ticker-bar')).not.toBeNull();
  expect(host.querySelector('.ticker-col-header')?.textContent).toContain('现价');
  expect(host.querySelector('.ticker-col-header')?.textContent).toContain('涨跌幅');
  expect(host.querySelector('.ticker-col-header')?.textContent).toContain('增缩量');
  expect(host.textContent).toContain('乔治白');
});
