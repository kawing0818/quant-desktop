// @vitest-environment happy-dom
import { createApp, defineComponent, h, nextTick, provide } from 'vue';
import { createPinia } from 'pinia';
import { NMessageProvider } from 'naive-ui';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Quote, WatchItem } from '@/types';
import { CLEAR_INDEX_DETAIL_KEY } from '@/utils/keys';

const { invokeMock, listenMock, emitMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  listenMock: vi.fn(async () => () => {}),
  emitMock: vi.fn(async () => undefined),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ listen: listenMock, emit: emitMock }));

vi.mock('@/components/detail/StockDetail.vue', () => ({
  __esModule: true,
  default: defineComponent({
    name: 'StockDetailStub',
    setup: () => () => h('div', { class: 'stock-detail-stub' }),
  }),
}));

vi.mock('@/components/ticker/TickerSparkline.vue', () => ({
  default: defineComponent({
    name: 'TickerSparklineStub',
    props: {
      code: String,
      width: Number,
      height: Number,
    },
    setup: (props) => () =>
      h('canvas', {
        class: 'mock-stream-spark',
        'data-code': props.code,
        'data-width': String(props.width),
        'data-height': String(props.height),
      }),
  }),
}));

vi.mock('./PositionDialog.vue', () => ({
  default: defineComponent({
    name: 'PositionDialogStub',
    props: {
      show: Boolean,
      target: Object,
    },
    setup: (props) => () =>
      props.show
        ? h('div', {
            class: 'position-dialog-stub',
            'data-code': (props.target as { code?: string } | null)?.code ?? '',
          })
        : null,
  }),
}));

import WatchlistTable from './WatchlistTable.vue';
import { useWatchlistStore } from '@/stores/watchlist';
import { useQuoteStore } from '@/stores/quote';
import { useSettingsStore } from '@/stores/settings';
import { useStrategyStore } from '@/stores/strategy';

let host: HTMLDivElement;
let unmount: (() => void) | null = null;

function makeQuote(code: string, name: string, price: number, changePct: number): Quote {
  return {
    code,
    name,
    market: 'CN',
    price,
    change: Number((price * (changePct / 100)).toFixed(2)),
    change_pct: changePct,
    open: price,
    high: price,
    low: price,
    volume: 100_000,
    turnover: 50_000_000,
    turnover_rate: 1.5,
    timestamp: Math.floor(Date.now() / 1000),
  };
}

function mountTable() {
  const pinia = createPinia();
  const Wrapper = defineComponent({
    setup() {
      provide(CLEAR_INDEX_DETAIL_KEY, {
        clearIndexDetail: vi.fn(),
        registerClearStockFn: vi.fn(),
      });
      return () =>
        h(NMessageProvider, null, {
          default: () => h(WatchlistTable),
        });
    },
  });
  const app = createApp(Wrapper);
  app.use(pinia);

  const watchlist = useWatchlistStore(pinia);
  const quoteStore = useQuoteStore(pinia);
  const settings = useSettingsStore(pinia);
  const strategy = useStrategyStore(pinia);

  const items: WatchItem[] = [
    { id: 1, code: 'sz002687', market: 'CN', name: '乔治白', added_at: '' },
    { id: 2, code: 'sh603236', market: 'CN', name: '移远通信', added_at: '' },
  ];
  watchlist.items = items;
  watchlist.groups = [{ id: 1, name: '自选', sort_order: 0, created_at: '', watch_ids: [1, 2] }];
  watchlist.defaultGroupId = 1;
  watchlist.activeGroupId = 1;

  quoteStore.quotes = new Map([
    ['CN:sz002687', makeQuote('sz002687', '乔治白', 7.58, 2.02)],
    ['CN:sh603236', makeQuote('sh603236', '移远通信', 73.73, -9.58)],
  ]);

  settings.settings = {
    ticker_chart_mode: 'on',
    ticker_show_turnover_delta: '1',
    ticker_signal_mode: 'active',
    ticker_nearby_ma_mode: 'off',
  };

  app.mount(host);
  unmount = () => app.unmount();
  return { watchlist, quoteStore, settings, strategy };
}

beforeEach(() => {
  host = document.createElement('div');
  document.body.appendChild(host);
  invokeMock.mockReset();
  listenMock.mockClear();
  emitMock.mockClear();
  invokeMock.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'get_ticker_turnover_deltas':
        return {
          'CN:sz002687': {
            has_turnover: true,
            turnover_delta: 75_000_000,
            volume_ratio: 1.71,
          },
          'CN:sh603236': {
            has_turnover: true,
            turnover_delta: 290_000_000,
            volume_ratio: 1.97,
          },
        };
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

it('有持仓与增缩量时采用窄屏两行布局，分时挪到第 2 行右下角且点击持仓可编辑', async () => {
  const { strategy } = mountTable();
  strategy.positions = new Map([
    [
      'CN:sz002687',
      {
        code: 'sz002687',
        market: 'CN',
        cost_price: 7.42,
        updated_at: '2026-12-26T15:00:00',
      },
    ],
  ]);

  await vi.waitFor(() => {
    const firstRow = host.querySelector<HTMLElement>('.stream-row[data-stream-key="CN:sz002687"]');
    expect(firstRow?.querySelector('.stream-narrow-2line')).not.toBeNull();
    expect(firstRow?.querySelector('.stream-delta')?.textContent?.trim()).toBe('+7500万');
  });

  const head = host.querySelector<HTMLElement>('.wl-stream-head')!;
  expect(head.classList.contains('with-single-spark')).toBe(false);
  expect(head.querySelector('.col-h-spark')).toBeNull();

  const firstRow = host.querySelector<HTMLElement>('.stream-row[data-stream-key="CN:sz002687"]')!;
  expect(firstRow.querySelector('.stream-row-top .stream-name')?.textContent).toBe('乔治白');
  expect(firstRow.querySelector('.stream-row-top .stream-price')?.textContent).toBe('7.58');
  expect(firstRow.querySelector('.stream-row-bottom .stream-pos')?.textContent?.trim()).toBe('持+2.2%');
  const spark = firstRow.querySelector<HTMLCanvasElement>('.stream-row-bottom .mock-stream-spark');
  expect(spark).not.toBeNull();
  expect(spark?.dataset.width).toBe('48');
  expect(spark?.dataset.height).toBe('18');

  // 非批量模式下点击持仓标签直接打开编辑弹窗
  firstRow.querySelector<HTMLButtonElement>('.stream-pos')!.click();
  await nextTick();
  expect(host.querySelector('.position-dialog-stub')?.getAttribute('data-code')).toBe('sz002687');
});

it('全为无副行且无信号徽标的单行条目时，行内嵌迷你分时并在列头显示分时列', async () => {
  const { settings } = mountTable();
  settings.settings = {
    ticker_chart_mode: 'on',
    ticker_show_turnover_delta: '0',
    ticker_signal_mode: 'off',
    ticker_nearby_ma_mode: 'off',
  };
  await nextTick();

  const head = host.querySelector<HTMLElement>('.wl-stream-head')!;
  expect(head.classList.contains('with-single-spark')).toBe(true);
  expect(head.querySelector('.col-h-spark')?.textContent?.trim()).toBe('分时');

  const rows = host.querySelectorAll<HTMLElement>('.stream-row');
  expect(rows).toHaveLength(2);
  for (const row of rows) {
    expect(row.querySelector('.stream-narrow-2line')).toBeNull();
    const single = row.querySelector<HTMLElement>('.stream-narrow-1line');
    expect(single?.classList.contains('has-inline-spark')).toBe(true);
    const spark = single?.querySelector<HTMLCanvasElement>('.stream-spark-inline .mock-stream-spark');
    expect(spark?.dataset.width).toBe('38');
    expect(spark?.dataset.height).toBe('18');
  }
});

it('单行存在信号徽标时优先保留徽标并隐藏该行行内分时与分时列头', async () => {
  const { settings, strategy } = mountTable();
  settings.settings = {
    ticker_chart_mode: 'on',
    ticker_show_turnover_delta: '0',
    ticker_signal_mode: 'active',
    ticker_nearby_ma_mode: 'off',
  };
  strategy.dashboard = {
    snapshot: {
      market_alerts: { sz002687: ['破位止损'] },
    } as never,
    user_state: { tranches: [], etf_holdings: [], parking_holdings: [] } as never,
    action_plan: null,
    syncing: false,
    progress: null,
  };
  await nextTick();

  const head = host.querySelector<HTMLElement>('.wl-stream-head')!;
  expect(head.classList.contains('with-single-spark')).toBe(false);
  expect(head.querySelector('.col-h-spark')).toBeNull();

  const alertRow = host.querySelector<HTMLElement>('.stream-row[data-stream-key="CN:sz002687"]')!;
  const single = alertRow.querySelector<HTMLElement>('.stream-narrow-1line')!;
  expect(single.classList.contains('has-inline-spark')).toBe(false);
  expect(single.querySelector('.stream-sig-pill')).not.toBeNull();
  expect(single.querySelector('.stream-spark-inline')).toBeNull();
});

it('批量模式下点击持仓标签走批量勾选而非弹出编辑持仓弹窗', async () => {
  const { strategy } = mountTable();
  strategy.positions = new Map([
    [
      'CN:sz002687',
      {
        code: 'sz002687',
        market: 'CN',
        cost_price: 7.42,
        updated_at: '2026-12-26T15:00:00',
      },
    ],
  ]);
  await nextTick();

  const batchBtn = Array.from(host.querySelectorAll<HTMLButtonElement>('.wl-tool-btn')).find((b) =>
    b.textContent?.includes('批量'),
  );
  expect(batchBtn).toBeDefined();
  batchBtn!.click();
  await nextTick();

  const firstRow = host.querySelector<HTMLElement>('.stream-row[data-stream-key="CN:sz002687"]')!;
  firstRow.querySelector<HTMLButtonElement>('.stream-pos')!.click();
  await nextTick();

  expect(host.querySelector('.position-dialog-stub')).toBeNull();
  expect(firstRow.classList.contains('batch-selected')).toBe(true);
});
