// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createApp, nextTick, ref } from 'vue';
import { createPinia, setActivePinia } from 'pinia';

const mocks = vi.hoisted(() => {
  const createdIndicators: Array<{ name: string; paneId: string; extendData?: any }> = [];
  const chart = new Proxy(
    {
      getIndicators: vi.fn((filter?: { paneId?: string; name?: string }) =>
        createdIndicators.filter(
          (ind) =>
            (!filter?.paneId || ind.paneId === filter.paneId) &&
            (!filter?.name || ind.name === filter.name),
        ),
      ),
      createIndicator: vi.fn((cfg: any) => {
        createdIndicators.push({
          name: cfg.name,
          paneId: cfg.paneId,
          extendData: cfg.extendData,
        });
        return cfg.name;
      }),
      overrideIndicator: vi.fn((cfg: any) => {
        const hit = createdIndicators.find(
          (i) => i.paneId === cfg.paneId && i.name === cfg.name,
        );
        if (hit && cfg.extendData !== undefined) {
          hit.extendData = cfg.extendData;
        }
        return Boolean(hit);
      }),
      removeIndicator: vi.fn((filter?: { paneId?: string; name?: string }) => {
        for (let i = createdIndicators.length - 1; i >= 0; i--) {
          const ind = createdIndicators[i];
          if (
            (!filter?.paneId || ind.paneId === filter.paneId) &&
            (!filter?.name || ind.name === filter.name)
          ) {
            createdIndicators.splice(i, 1);
          }
        }
      }),
      getSize: vi.fn(() => ({ width: 600, height: 240 })),
      getBarSpace: vi.fn(() => ({ bar: 2.5 })),
    },
    {
      get(target, prop) {
        if (!(prop in target)) {
          (target as Record<string, unknown>)[prop as string] = vi.fn();
        }
        return (target as Record<string, unknown>)[prop as string];
      },
    },
  );
  return { chart, createdIndicators };
});

vi.mock('klinecharts', () => ({
  init: vi.fn(() => mocks.chart),
  dispose: vi.fn(),
  registerIndicator: vi.fn(),
}));

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));
vi.mock('@tauri-apps/api/event', () => ({ emit: vi.fn(async () => undefined) }));

import { useSettingsStore } from '@/stores/settings';
import { clearMinuteNearbyMaCache, useMinuteChart } from './useMinuteChart';

function makeDailyBars(count: number, baseClose: number) {
  // 生成早于 2025-12-11 的日 K（按日期升序，确保早于本机时钟不被 visibleMinuteBars 过滤）
  const start = new Date(Date.UTC(2025, 5, 1));
  return Array.from({ length: count }, (_, i) => {
    const d = new Date(start.getTime() + i * 86_400_000);
    const yyyy = d.getUTCFullYear();
    const mm = String(d.getUTCMonth() + 1).padStart(2, '0');
    const dd = String(d.getUTCDate()).padStart(2, '0');
    // 让不同周期均线有明确区分：近期偏高（+0.5）、中期偏低（-0.5）
    const close = i >= count - 9 ? baseClose + 0.5 : baseClose - 0.5;
    return { date: `${yyyy}-${mm}-${dd}`, open: close, high: close, low: close, close, volume: 1000 };
  });
}

const MINUTE_BARS = [
  { time: '2025-12-10 15:00', price: 10.0, volume: 100, avg_price: 10.0 },
  { time: '2025-12-11 09:31', price: 10.0, volume: 100, avg_price: 10.0 },
  { time: '2025-12-11 09:32', price: 10.0, volume: 120, avg_price: 10.0 },
];

async function flushMicrotasks() {
  for (let i = 0; i < 6; i++) {
    await Promise.resolve();
  }
}

let teardown: (() => void) | null = null;

function mountMinuteChart() {
  const code = ref('sh600000');
  const market = ref('CN');
  const name = ref('浦发银行');
  const chartRef = ref<HTMLElement | null>(document.createElement('div'));
  let api!: ReturnType<typeof useMinuteChart>;
  const host = document.createElement('div');
  document.body.appendChild(host);
  const app = createApp({
    setup() {
      api = useMinuteChart({ chartRef, code, market, name });
      return () => null;
    },
  });
  app.mount(host);
  teardown = () => {
    api?.disposeChart();
    app.unmount();
    host.remove();
  };
  return { api, code };
}

describe('useMinuteChart 最近均线叠加', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    clearMinuteNearbyMaCache();
    mocks.createdIndicators.length = 0;
    vi.clearAllMocks();
  });

  afterEach(() => {
    teardown?.();
    teardown = null;
  });

  it('设置关闭时不请求日 K，也不挂载 MINUTE_NEARBY_MA 指标', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return MINUTE_BARS;
      return [];
    });

    const { api } = mountMinuteChart();
    api.initChart();
    await api.loadData();

    const klineCalls = invokeMock.mock.calls.filter(([cmd]) => cmd === 'get_kline');
    expect(klineCalls).toHaveLength(0);
    expect(mocks.createdIndicators.some((i) => i.name === 'MINUTE_NEARBY_MA')).toBe(false);
  });

  it('设置开启时拉取日 K 并挂载上下最近两条均线；关闭后立即移除', async () => {
    const settings = useSettingsStore();
    settings.applyRemoteSetting('minute_show_nearby_ma', '1');

    const dailyBars = makeDailyBars(130, 10.0);
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return MINUTE_BARS;
      if (cmd === 'get_kline') return dailyBars;
      return [];
    });

    const { api } = mountMinuteChart();
    api.initChart();
    await api.loadData();
    await flushMicrotasks();
    await nextTick();

    const klineCalls = invokeMock.mock.calls.filter(([cmd]) => cmd === 'get_kline');
    expect(klineCalls).toHaveLength(1);
    expect(klineCalls[0][1]).toMatchObject({ code: 'sh600000', market: 'CN', period: 'daily' });

    const maInd = mocks.createdIndicators.find((i) => i.name === 'MINUTE_NEARBY_MA');
    expect(maInd).toBeDefined();
    expect(maInd!.extendData.upper?.label).toBe('MA5');
    expect(maInd!.extendData.lower?.label).toBe('MA20');

    // 动态关闭开关：立即移除指标
    settings.applyRemoteSetting('minute_show_nearby_ma', '0');
    await nextTick();
    expect(mocks.createdIndicators.some((i) => i.name === 'MINUTE_NEARBY_MA')).toBe(false);
  });

  it('切股后上一标的延迟返回的日 K 被代次闸门丢弃，不污染新标的', async () => {
    const settings = useSettingsStore();
    settings.applyRemoteSetting('minute_show_nearby_ma', '1');

    let resolveDailyA!: (bars: unknown[]) => void;
    const dailyA = new Promise<unknown[]>((resolve) => {
      resolveDailyA = resolve;
    });
    const dailyB = makeDailyBars(130, 20.0);

    invokeMock.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === 'get_intraday') {
        return args?.code === 'sh600000'
          ? MINUTE_BARS
          : MINUTE_BARS.map((b) => ({ ...b, price: 20.0, avg_price: 20.0 }));
      }
      if (cmd === 'get_kline') {
        return args?.code === 'sh600000' ? dailyA : dailyB;
      }
      return [];
    });

    const { api, code } = mountMinuteChart();
    api.initChart();
    await api.loadData(); // 股票 A，日 K 仍在途

    code.value = 'sh600001';
    await api.loadData(); // 切换到股票 B
    await flushMicrotasks();

    // 股票 A 的日 K 这时才回来，必须被丢弃
    resolveDailyA(makeDailyBars(130, 10.0));
    await flushMicrotasks();
    await nextTick();

    const maInd = mocks.createdIndicators.find((i) => i.name === 'MINUTE_NEARBY_MA');
    expect(maInd).toBeDefined();
    expect(maInd!.extendData.upper?.value).toBeGreaterThan(19);
    expect(maInd!.extendData.lower?.value).toBeGreaterThan(18);
  });
});
