// @vitest-environment happy-dom
import { createApp, defineComponent, h, nextTick } from 'vue';
import { createPinia } from 'pinia';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useSettingsStore } from '@/stores/settings';
import type { DailyBarSelection } from '@/types';

const { invokeMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => undefined),
}));
vi.mock('./MinuteChart.vue', () => ({
  default: defineComponent({
    name: 'MinuteChartStub',
    props: ['hideRefBar', 'overlayBenchmarks'],
    emits: ['refState'],
    setup(_props, { emit }) {
      emit('refState', {
        nearbyMaItems: [
          {
            side: 'lower',
            period: 60,
            label: 'MA60',
            colorIndex: 4,
            value: 6.08,
            priceText: '6.08',
            pctText: '-5.68%',
            inRange: true,
          },
        ],
        costDisplay: null,
      });
      return () => h('div', { class: 'minute-chart-stub' });
    },
  }),
}));

import HistoricalMinuteDialog from './HistoricalMinuteDialog.vue';

const HISTORY_DAYS = [
  { date: '2026-10-29', open: 6.4, high: 6.5, low: 6.3, close: 6.45, prevClose: 6.4, volume: 134000 },
  { date: '2026-10-30', open: 6.3, high: 6.35, low: 6.01, close: 6.05, prevClose: 6.45, volume: 272600 },
  { date: '2026-11-02', open: 6.06, high: 6.2, low: 6.0, close: 6.18, prevClose: 6.05, volume: 198000 },
];

const SELECTION: DailyBarSelection = {
  ...HISTORY_DAYS[1],
  historyDays: HISTORY_DAYS,
};

let host: HTMLDivElement;
let unmount: (() => void) | null = null;

beforeEach(() => {
  host = document.createElement('div');
  document.body.appendChild(host);
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === 'get_historical_intraday') {
      const date = String(args?.date ?? '2026-10-30');
      return {
        code: 'sz002687',
        market: 'CN',
        date,
        prev_close: 6.45,
        interval_minutes: 1,
        source: 'tdx',
        bars: [
          { time: `${date} 09:30`, price: 6.3, open: 6.3, high: 6.3, low: 6.3, volume: 1000, avg_price: 6.3 },
          { time: `${date} 15:00`, price: 6.05, open: 6.05, high: 6.05, low: 6.05, volume: 1200, avg_price: 6.17 },
        ],
        volume_compare: null,
      };
    }
    if (cmd === 'get_benchmark_intraday') {
      return {
        id: 'sh000852',
        name: '中证1000',
        date: String(args?.date ?? '2026-10-30'),
        points: [[0, 0], [240, -1.2]],
      };
    }
    return undefined;
  });
});

afterEach(() => {
  unmount?.();
  unmount = null;
  host.remove();
  document.body.querySelectorAll('.hist-backdrop, .layers-menu').forEach((el) => el.remove());
});

it('uses ChartLayersMenu and framed MinuteRefChips without legacy replay bar, and closes menu before dialog on Escape', async () => {
  const onClose = vi.fn();
  const pinia = createPinia();
  const settings = useSettingsStore(pinia);
  await settings.setChartOverlayMarket(true);

  const app = createApp(() =>
    h(HistoricalMinuteDialog, {
      visible: true,
      code: 'sz002687',
      market: 'CN',
      name: '乔治白',
      selection: SELECTION,
      onClose,
    }),
  );
  app.use(pinia);
  app.mount(host);
  unmount = () => app.unmount();

  await vi.waitFor(() => {
    expect(document.body.querySelector('.minute-chart-stub')).not.toBeNull();
    expect(document.body.querySelector('.hist-chart-head')?.textContent).toContain('中证1000');
  });
  await nextTick();

  const dialog = document.body.querySelector('.hist-dialog')!;
  expect(dialog.textContent).not.toContain('分时复盘');
  expect(dialog.textContent).not.toContain('满足分时确认');
  expect(dialog.querySelector('.minute-setting-toggle')).toBeNull();
  expect(dialog.querySelector('.mot-pair')).toBeNull();

  // Framed header displays compact MA chip and fallback benchmark label (中证1000)
  const headText = dialog.querySelector('.hist-chart-head')?.textContent ?? '';
  expect(headText).toContain('历史分时 · 均价线');
  expect(headText).toContain('MA60');
  expect(headText).toContain('中证1000');

  // Mobile bottom nav exposes adjacent trading day labels and switches days on click
  const mobileNav = dialog.querySelector('.hist-mobile-nav')!;
  expect(mobileNav.textContent).toContain('10-29 上一日');
  expect(mobileNav.textContent).toContain('2/3 · 滑切');
  expect(mobileNav.textContent).toContain('下一日 11-02');

  mobileNav.querySelector<HTMLButtonElement>('.is-next')!.click();
  await vi.waitFor(() => {
    expect(dialog.querySelector('.hist-date-pill')?.textContent).toContain('2026-11-02');
    expect(mobileNav.textContent).toContain('3/3 · 滑切');
  });

  // Open ChartLayersMenu and ensure first Escape closes menu without closing dialog
  const trigger = dialog.querySelector<HTMLButtonElement>('.layers-trigger-btn')!;
  trigger.click();
  await nextTick();
  expect(document.body.querySelector('.layers-menu')).not.toBeNull();

  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
  await nextTick();
  expect(document.body.querySelector('.layers-menu')).toBeNull();
  expect(onClose).not.toHaveBeenCalled();

  // Second Escape closes the dialog
  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
  await nextTick();
  expect(onClose).toHaveBeenCalledTimes(1);
});
