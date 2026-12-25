// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createApp, ref } from 'vue';
import { createPinia, setActivePinia } from 'pinia';

/**
 * K 线切股时的旧请求丢弃。
 *
 * 图表实例与 `allData` 跨标的复用；上一只股票的 forward 请求回来时若还往
 * 图表里 prepend，就会让新标的的图上多出一段旧历史（新标的 2010 年上市，
 * 图上却从 2000 年开始）。这里用假图表 + 挂起的 forward 请求复现交错。
 */
const mocks = vi.hoisted(() => {
  const state = {
    loader: null as {
      getBars: (params: any) => Promise<void>;
    } | null,
    actionListeners: new Map<string, Set<(data: unknown) => void>>(),
    overlays: new Map<string, any>(),
  };
  const chart = new Proxy(
    {
      setDataLoader: vi.fn((loader: typeof state.loader) => {
        state.loader = loader;
      }),
      getIndicators: vi.fn(() => []),
      subscribeAction: vi.fn((type: string, cb: (data: unknown) => void) => {
        if (!state.actionListeners.has(type)) {
          state.actionListeners.set(type, new Set());
        }
        state.actionListeners.get(type)!.add(cb);
      }),
      unsubscribeAction: vi.fn((type: string, cb?: (data: unknown) => void) => {
        if (!cb) state.actionListeners.delete(type);
        else state.actionListeners.get(type)?.delete(cb);
      }),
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
  return { state, chart };
});

vi.mock('klinecharts', () => ({
  init: vi.fn(() => mocks.chart),
  dispose: vi.fn(),
  registerOverlay: vi.fn((tpl: { name: string }) => {
    mocks.state.overlays.set(tpl.name, tpl);
  }),
}));

const { invokeMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));

import { useChart, type DailyBarSelection, type LiveKlineQuote } from './useChart';
import { resolveCandleColor, type CandlePalette } from './useChartCore';
import { beijingTodayString } from '@/utils/klineLive';
import type { LiveSignal, MainOverlayType, StrategyTradeRecord, SubIndicatorType } from '@/types';

function bar(date: string, close: number) {
  return { date, open: close, high: close, low: close, close, volume: 100 };
}

const A_MAIN = [bar('2020-01-02', 10), bar('2026-01-02', 11)];
const A_HISTORY = [bar('2000-01-04', 5)];
const B_MAIN = [bar('2010-01-04', 20), bar('2026-01-02', 21)];

let teardown: (() => void) | null = null;

function mountChart(opts?: {
  review?: boolean;
  onSelectDailyBar?: (sel: DailyBarSelection) => void;
  liveQuote?: ReturnType<typeof ref<LiveKlineQuote | null>>;
  strategyTrades?: ReturnType<typeof ref<StrategyTradeRecord[]>>;
  liveSignal?: ReturnType<typeof ref<LiveSignal | null>>;
  positionCost?: ReturnType<typeof ref<number | null>>;
  showSignals?: ReturnType<typeof ref<boolean>>;
  dailyCount?: ReturnType<typeof ref<number | undefined>>;
}) {
  const code = ref('sh600000');
  const market = ref('cn');
  const name = ref('A');
  const chartRef = ref<HTMLElement | null>(document.createElement('div'));
  let api!: ReturnType<typeof useChart>;
  const host = document.createElement('div');
  document.body.appendChild(host);
  const app = createApp({
    setup() {
      api = useChart({
        chartRef,
        review: opts?.review,
        code,
        market,
        name,
        subIndicator: ref<SubIndicatorType>('VOL'),
        mainOverlay: ref<MainOverlayType>('MA'),
        liveQuote: opts?.liveQuote,
        strategyTrades: opts?.strategyTrades,
        liveSignal: opts?.liveSignal,
        positionCost: opts?.positionCost,
        showSignals: opts?.showSignals,
        dailyCount: opts?.dailyCount,
        onSelectDailyBar: opts?.onSelectDailyBar,
      });
      return () => null;
    },
  });
  app.mount(host);
  teardown = () => {
    api?.disposeChart();
    app.unmount();
    host.remove();
  };
  return { api, code, chartRef };
}

describe('useChart 切股丢弃旧请求', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    mocks.state.loader = null;
    mocks.state.actionListeners.clear();
    vi.clearAllMocks();
  });

  afterEach(() => {
    teardown?.();
    teardown = null;
  });

  it('回测图常驻六条日均线，数值跟随入场日或十字线，历史不足不填零', async () => {
    invokeMock.mockResolvedValue(A_MAIN);
    const trades = ref<StrategyTradeRecord[]>([{
      strategy: 'trend_pullback', entry_date: A_MAIN[0].date, exit_date: A_MAIN[1].date,
      entry_price: 10, exit_price: 11, holding_days: 1, return_pct: 10, exit_reason: 'take_profit',
      entry_reason: '回踩企稳', exit_note: '止盈', is_oos: false,
    }]);
    const { api } = mountChart({ review: true, strategyTrades: trades });
    api.initChart('daily');
    await api.loadData('daily');
    const create = (mocks.chart as Record<string, ReturnType<typeof vi.fn>>).createIndicator;
    const ma = create.mock.calls.find(([item]) => item.name === 'MA')![0];
    const periods = [5, 10, 20, 30, 60, 120];
    expect(ma.calcParams).toEqual(periods);
    const lines = periods.map(period => ({ color: String(period) }));
    const indicator = {
      precision: 3, figures: periods.map((_, i) => ({ key: 'ma' + (i + 1) })),
      result: [{ ma1: 10.123 }, { ma1: 11, ma6: 9.5 }],
    };
    const read = (paneId?: string) => ma.createTooltipDataSource({
      chart: { getStyles: () => ({ indicator: { lines } }) },
      indicator, crosshair: { paneId, dataIndex: 1 },
    });
    expect(read().name).toBe('入场日');
    expect(read().legends[0].value.text).toBe('10.123');
    expect(read().legends[5].value.text).toBe('--');
    expect(read('candle_pane').legends[5].value.text).toBe('9.500');
    api.scrollToLatest();
    expect(read().name).toBe('最新日');
    expect(read().legends[0].value.text).toBe('11.000');
    await api.scrollToDate(A_MAIN[0].date, A_MAIN[1].date);
    expect(read().name).toBe('入场日');
    trades.value[0].entry_date = A_MAIN[1].date;
    expect(read().legends[0].value.text).toBe('11.000');
  });

  it('回测连续选交易只定位最后一笔，读取分时快照不直接弹窗', async () => {
    const bars = Array.from({ length: 90 }, (_, i) =>
      bar(new Date(Date.UTC(2026, 0, i + 1)).toISOString().slice(0, 10), i + 10));
    invokeMock.mockResolvedValue(bars);
    const onSelectDailyBar = vi.fn();
    const { api } = mountChart({ review: true, onSelectDailyBar });
    const chart = mocks.chart as Record<string, ReturnType<typeof vi.fn>>;
    chart.getSize.mockReturnValue({ width: 440 });
    chart.getBarSpace.mockReturnValue({ bar: 11 });
    try {
      api.initChart('daily');
      await api.loadData('daily');
      const first = api.scrollToDate(bars[20].date, bars[22].date);
      const last = api.scrollToDate(bars[40].date, bars[44].date);
      expect(await Promise.all([first, last])).toEqual([false, true]);
      expect(chart.scrollToDataIndex).toHaveBeenCalledTimes(1);
      expect(chart.scrollToDataIndex).toHaveBeenCalledWith(62, 0);
      expect(chart.setBarSpace).toHaveBeenCalledWith(11);
      const interrupted = api.scrollToDate(bars[10].date, bars[12].date);
      api.scrollToLatest();
      expect(await interrupted).toBe(false);
      expect(chart.scrollToRealTime).toHaveBeenCalledWith(0);
      expect(chart.scrollToDataIndex).toHaveBeenCalledTimes(1);
      expect(await api.scrollToDate(bars[40].date, '2027-01-01')).toBe(false);
      expect(await api.getDailyBar(bars[44].date)).toMatchObject({ date: bars[44].date, prevClose: 53 });
      expect(await api.getDailyBar('2027-01-01')).toBeNull();
      expect(onSelectDailyBar).not.toHaveBeenCalled();
    } finally {
      chart.getSize.mockReset();
      chart.getBarSpace.mockReset();
    }
  });

  it('切股后旧 forward 返回：不回调图表，也不污染 allData', async () => {
    let resolveForward!: (bars: unknown[]) => void;
    const forwardPromise = new Promise<unknown[]>((resolve) => {
      resolveForward = resolve;
    });
    invokeMock.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd !== 'get_kline') return undefined;
      if (args?.count === 200) return forwardPromise;
      if (args?.code === 'sh600000') return A_MAIN;
      return B_MAIN;
    });

    const { api, code } = mountChart();
    await api.initChart('daily');
    await api.loadData('daily');

    let forwarded: unknown[] | null = null;
    const loader = mocks.state.loader!;
    const pending = loader.getBars({
      type: 'forward',
      symbol: { ticker: 'sh600000' },
      period: { type: 'day', span: 1 },
      timestamp: null,
      callback: (data: unknown[]) => {
        forwarded = data;
      },
    });

    // 切换到 2010 年才上市的另一只
    code.value = 'sh600001';
    await api.loadData('daily');

    // 上一只的 forward 这时才回来
    resolveForward(A_HISTORY);
    await pending;

    expect(forwarded).toBeNull();
  });

  it('同一只股票的 forward 正常回调（闸门不误伤）', async () => {
    invokeMock.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd !== 'get_kline') return undefined;
      if (args?.count === 200) return A_HISTORY;
      return A_MAIN;
    });

    const { api } = mountChart();
    await api.initChart('daily');
    await api.loadData('daily');

    let forwarded: unknown[] | null = null;
    await mocks.state.loader!.getBars({
      type: 'forward',
      symbol: { ticker: 'sh600000' },
      period: { type: 'day', span: 1 },
      timestamp: null,
      callback: (data: unknown[]) => {
        forwarded = data;
      },
    });

    expect(forwarded).not.toBeNull();
    expect(forwarded![0]).toMatchObject({
      close: 5,
      timestamp: new Date('2000-01-04').getTime(),
    });
  });

  it('forward 响应与已有数据重叠时只回传新增部分', async () => {
    invokeMock.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd !== 'get_kline') return undefined;
      if (args?.count === 200) return [...A_MAIN, ...A_HISTORY];
      return A_MAIN;
    });

    const { api } = mountChart();
    await api.initChart('daily');
    await api.loadData('daily');

    let forwarded: unknown[] | null = null;
    await mocks.state.loader!.getBars({
      type: 'forward',
      symbol: { ticker: 'sh600000' },
      period: { type: 'day', span: 1 },
      timestamp: null,
      callback: (data: unknown[]) => {
        forwarded = data;
      },
    });

    // A_MAIN 已在图里；forward 只能把 2000 年那根交回图表，否则会 prepend 重复段
    expect(forwarded).toHaveLength(1);
    expect(forwarded![0]).toMatchObject({
      close: 5,
      timestamp: new Date('2000-01-04').getTime(),
    });
  });

  it('分钟 K 的 init 不声明还有更早数据（mkline 不支持翻页）', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd !== 'get_kline') return undefined;
      return A_MAIN;
    });

    const { api } = mountChart();
    await api.initChart('30min');
    await api.loadData('30min');

    let moreForward: boolean | undefined;
    await mocks.state.loader!.getBars({
      type: 'init',
      symbol: { ticker: 'sh600000' },
      period: { type: 'minute', span: 30 },
      timestamp: null,
      callback: (_data: unknown[], m: { forward?: boolean }) => {
        moreForward = m.forward;
      },
    });

    expect(moreForward).toBe(false);
  });

  it('加载失败后不再前向翻页', async () => {
    invokeMock.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd !== 'get_kline') return undefined;
      if (args?.code === 'sh600000') return A_MAIN;
      throw new Error('B failed');
    });

    const { api, code } = mountChart();
    await api.initChart('daily');
    await api.loadData('daily');
    code.value = 'sh600001';
    await api.loadData('daily');
    vi.mocked(invokeMock).mockClear();

    let forwarded: unknown[] | null = null;
    await mocks.state.loader!.getBars({
      type: 'forward',
      symbol: { ticker: 'sh600001' },
      period: { type: 'day', span: 1 },
      timestamp: null,
      callback: (data: unknown[]) => {
        forwarded = data;
      },
    });

    expect(forwarded).toEqual([]);
    expect(
      invokeMock.mock.calls.filter(
        ([, args]) => (args as { count?: number } | undefined)?.count === 200,
      ),
    ).toHaveLength(0);
  });

  it('新标的加载失败时，旧标的的自动刷新定时器必须停掉', async () => {
    vi.useFakeTimers();
    try {
      invokeMock.mockImplementation(async (cmd: string, args?: any) => {
        if (cmd !== 'get_kline') return undefined;
        if (args?.count === 10) return [];
        if (args?.code === 'sh600000') return A_MAIN;
        throw new Error('B failed');
      });

      const { api, code } = mountChart();
      await api.initChart('daily');
      await api.loadData('daily'); // A 成功，启动 30s 定时器

      code.value = 'sh600001';
      await api.loadData('daily'); // B 失败，不应留下 A 的定时器

      vi.mocked(invokeMock).mockClear();
      await vi.advanceTimersByTimeAsync(31_000);

      const incremental = invokeMock.mock.calls.filter(
        ([, args]) => (args as { count?: number } | undefined)?.count === 10,
      );
      expect(incremental).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it('组件卸载时自动停止 get_kline 刷新定时器并中止在途请求', async () => {
    vi.useFakeTimers();
    try {
      invokeMock.mockImplementation(async (cmd: string, args?: any) => {
        if (cmd !== 'get_kline') return undefined;
        if (args?.count === 10) return [];
        return A_MAIN;
      });

      const code = ref('sh600000');
      const market = ref('cn');
      const name = ref('A');
      const chartRef = ref<HTMLElement | null>(document.createElement('div'));
      let api!: ReturnType<typeof useChart>;
      const host = document.createElement('div');
      document.body.appendChild(host);
      const app = createApp({
        setup() {
          api = useChart({
            chartRef,
            code,
            market,
            name,
            subIndicator: ref<SubIndicatorType>('VOL'),
            mainOverlay: ref<MainOverlayType>('MA'),
          });
          return () => null;
        },
      });
      app.mount(host);
      teardown = () => {
        host.remove();
      };

      await api.initChart('daily');
      await api.loadData('daily'); // 启动 30s 刷新定时器

      // 不手动调用 api.disposeChart()，直接卸载组件验证 onUnmounted 清理
      app.unmount();
      host.remove();
      teardown = null;

      vi.mocked(invokeMock).mockClear();
      await vi.advanceTimersByTimeAsync(65_000);

      expect(invokeMock.mock.calls.filter(([cmd]) => cmd === 'get_kline')).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it('卸载后在途 loadData 返回时不再启动刷新定时器', async () => {
    vi.useFakeTimers();
    try {
      let resolveKline!: (bars: unknown[]) => void;
      const pendingKline = new Promise<unknown[]>((resolve) => {
        resolveKline = resolve;
      });
      invokeMock.mockImplementation(async (cmd: string, args?: any) => {
        if (cmd !== 'get_kline') return undefined;
        if (args?.count === 10) return [];
        return pendingKline;
      });

      const code = ref('sh600000');
      const market = ref('cn');
      const name = ref('A');
      const chartRef = ref<HTMLElement | null>(document.createElement('div'));
      let api!: ReturnType<typeof useChart>;
      const host = document.createElement('div');
      document.body.appendChild(host);
      const app = createApp({
        setup() {
          api = useChart({
            chartRef,
            code,
            market,
            name,
            subIndicator: ref<SubIndicatorType>('VOL'),
            mainOverlay: ref<MainOverlayType>('MA'),
          });
          return () => null;
        },
      });
      app.mount(host);

      await api.initChart('daily');
      const loadPromise = api.loadData('daily');

      // 请求仍在途时卸载组件，应中止 abortController
      app.unmount();
      host.remove();

      resolveKline(A_MAIN);
      await loadPromise;

      vi.mocked(invokeMock).mockClear();
      await vi.advanceTimersByTimeAsync(65_000);

      expect(invokeMock.mock.calls.filter(([cmd]) => cmd === 'get_kline')).toHaveLength(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it('K 线主图默认叠加 MA5/10/20/30/60/120 均线', async () => {
    const { api } = mountChart();
    await api.initChart('daily');

    const createIndicator = (mocks.chart as Record<string, ReturnType<typeof vi.fn>>).createIndicator;
    expect(createIndicator).toHaveBeenCalledWith(
      { name: 'MA', shortName: '', calcParams: [5, 10, 20, 30, 60, 120], paneId: 'candle_pane' },
      true,
    );
  });
});

describe('useChart 日 K 双击选日', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    mocks.state.loader = null;
    mocks.state.actionListeners.clear();
    vi.clearAllMocks();
  });

  afterEach(() => {
    teardown?.();
    teardown = null;
  });

  it('日 K 模式下悬停并双击返回准确日期、前一日收盘价及完整 historyDays', async () => {
    const dailyBars = [
      { date: '2026-12-07', open: 9.8, high: 10.2, low: 9.7, close: 10.0, volume: 1000 },
      { date: '2026-12-08', open: 10.1, high: 10.8, low: 10.0, close: 10.5, volume: 2500 },
      { date: '2026-12-09', open: 10.5, high: 10.9, low: 10.3, close: 10.6, volume: 1800 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_kline') return dailyBars;
      return undefined;
    });

    const onSelectDailyBar = vi.fn();
    const { api, chartRef } = mountChart({ onSelectDailyBar });
    await api.initChart('daily');
    await api.loadData('daily');

    const listeners = mocks.state.actionListeners.get('onCrosshairChange');
    expect(listeners?.size).toBe(1);
    for (const cb of listeners!) {
      cb({ dataIndex: 1, timestamp: new Date('2026-12-08').getTime() });
    }

    chartRef.value!.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));

    expect(onSelectDailyBar).toHaveBeenCalledTimes(1);
    const payload = onSelectDailyBar.mock.calls[0][0] as DailyBarSelection;
    expect(payload).toMatchObject({
      date: '2026-12-08',
      prevClose: 10.0,
      open: 10.1,
      high: 10.8,
      low: 10.0,
      close: 10.5,
      volume: 2500,
    });
    expect(payload.historyDays).toHaveLength(3);
    expect(payload.historyDays.map((d) => d.date)).toEqual([
      '2026-12-07',
      '2026-12-08',
      '2026-12-09',
    ]);
    expect(payload.historyDays[0].prevClose).toBeUndefined();
    expect(payload.historyDays[2].prevClose).toBe(10.5);
  });

  it('周 K 与分钟 K 双击不触发 onSelectDailyBar', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_kline') return A_MAIN;
      return undefined;
    });

    const onSelectDailyBar = vi.fn();
    const { api, chartRef } = mountChart({ onSelectDailyBar });

    for (const period of ['weekly', '5min'] as const) {
      await api.initChart(period);
      await api.loadData(period);
      for (const cb of mocks.state.actionListeners.get('onCrosshairChange') ?? []) {
        cb({ dataIndex: 1 });
      }
      chartRef.value!.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    }

    expect(onSelectDailyBar).not.toHaveBeenCalled();
  });

  it('disposeChart 清理 crosshair 订阅与 dblclick 监听', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_kline') return A_MAIN;
      return undefined;
    });

    const onSelectDailyBar = vi.fn();
    const { api, chartRef } = mountChart({ onSelectDailyBar });
    await api.initChart('daily');
    await api.loadData('daily');
    for (const cb of mocks.state.actionListeners.get('onCrosshairChange') ?? []) {
      cb({ dataIndex: 1 });
    }

    api.disposeChart();
    expect(mocks.chart.unsubscribeAction).toHaveBeenCalledWith('onCrosshairChange', expect.any(Function));

    chartRef.value!.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    expect(onSelectDailyBar).not.toHaveBeenCalled();
  });

  it('klinecharts v10 真实 onCrosshairChange 仅传 { x, y, paneId } 时经 convertFromPixel 准确选日', async () => {
    const dailyBars = [
      { date: '2026-12-07', open: 9.8, high: 10.2, low: 9.7, close: 10.0, volume: 1000 },
      { date: '2026-12-08', open: 10.1, high: 10.8, low: 10.0, close: 10.5, volume: 2500 },
      { date: '2026-12-09', open: 10.5, high: 10.9, low: 10.3, close: 10.6, volume: 1800 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_kline') return dailyBars;
      return undefined;
    });

    const convertFromPixel = vi.fn(({ x }: { x: number }) => ({
      dataIndex: x >= 150 ? 2 : 1,
      timestamp: new Date(x >= 150 ? '2026-12-09' : '2026-12-08').getTime(),
    }));
    (mocks.chart as Record<string, unknown>).convertFromPixel = convertFromPixel;
    (mocks.chart as Record<string, unknown>).getDom = vi.fn(() => ({
      getBoundingClientRect: () => ({ left: 20, right: 320, width: 300, top: 0, bottom: 200, height: 200 }),
    }));

    const onSelectDailyBar = vi.fn();
    const { api, chartRef } = mountChart({ onSelectDailyBar });
    await api.initChart('daily');
    await api.loadData('daily');

    // klinecharts v10 实际只传 { x, y, paneId }，不含 dataIndex/timestamp
    for (const cb of mocks.state.actionListeners.get('onCrosshairChange') ?? []) {
      cb({ x: 80, y: 60, paneId: 'candle_pane' });
    }
    expect(api.hoveredDay.value?.date).toBe('2026-12-08');

    // 双击 clientX=190 -> localX=170 -> 命中 2026-12-09
    chartRef.value!.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, clientX: 190, clientY: 60 }));
    expect(onSelectDailyBar).toHaveBeenCalledTimes(1);
    expect((onSelectDailyBar.mock.calls[0][0] as DailyBarSelection).date).toBe('2026-12-09');
    expect((onSelectDailyBar.mock.calls[0][0] as DailyBarSelection).prevClose).toBe(10.5);

    // 代码触发 selectDailyBar（供移动端按钮使用）
    expect(await api.selectDailyBar('2026-12-08')).toBe(true);
    expect(onSelectDailyBar).toHaveBeenCalledTimes(2);
    expect((onSelectDailyBar.mock.calls[1][0] as DailyBarSelection).date).toBe('2026-12-08');

    delete (mocks.chart as Record<string, unknown>).convertFromPixel;
    delete (mocks.chart as Record<string, unknown>).getDom;
  });

  it('日 K 加载今日在途柱后，liveQuote 变化实时推送 barSubscriber 并同步 hoveredDay', async () => {
    const today = beijingTodayString();
    const dailyBars = [
      { date: '2026-01-02', open: 26.4, high: 27.9, low: 25.09, close: 27.05, volume: 95_090_000 },
      { date: today, open: 27.18, high: 27.68, low: 26.0, close: 26.26, volume: 34_047_200 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_kline') return dailyBars;
      return undefined;
    });

    const liveQuote = ref<LiveKlineQuote | null>({
      price: 26.26,
      open: 27.18,
      high: 27.68,
      low: 26.0,
      volume: 34_047_200,
    });
    const { api } = mountChart({ liveQuote });
    await api.initChart('daily');
    await api.loadData('daily');

    const pushed: unknown[] = [];
    const loader = mocks.state.loader as unknown as {
      subscribeBar?: (args: { callback: (b: unknown) => void }) => void;
    };
    loader.subscribeBar?.({ callback: (b) => pushed.push(b) });

    liveQuote.value = {
      price: 25.80,
      open: 27.18,
      high: 27.68,
      low: 25.75,
      volume: 38_000_000,
    };
    await Promise.resolve();

    expect(pushed).toHaveLength(1);
    expect(pushed[0]).toMatchObject({
      open: 27.18,
      high: 27.68,
      low: 25.75,
      close: 25.80,
      volume: 38_000_000,
    });
    expect(api.hoveredDay.value?.close).toBe(25.80);
  });
});

describe('K 线蜡烛涨跌色（resolveCandleColor）', () => {
  const palette: CandlePalette = { up: '#up', down: '#down', noChange: '#flat' };
  const makeBar = (open: number, close: number) => ({
    timestamp: 0,
    open,
    high: Math.max(open, close),
    low: Math.min(open, close),
    close,
  });

  afterEach(() => {
    teardown?.();
    teardown = null;
  });

  it('按收盘 vs 开盘定阴阳：高开低走但高于昨收的假阴线取阴线色，低开高走但低于昨收的假阳线取阳线色', () => {
    // 真阳线
    expect(resolveCandleColor({ prev: makeBar(9.8, 10.0), current: makeBar(10.1, 10.5), next: null }, palette)).toBe('#up');
    // 假阳线（低开高走，收 < 昨收，但收 > 开）
    expect(resolveCandleColor({ prev: makeBar(10.0, 10.0), current: makeBar(9.4, 9.8), next: null }, palette)).toBe('#up');
    // 真阴线
    expect(resolveCandleColor({ prev: makeBar(10.0, 10.0), current: makeBar(9.9, 9.5), next: null }, palette)).toBe('#down');
    // 假阴线（高开低走，收 > 昨收，但收 < 开 —— 如开 32.81 收 30.93 昨收 30.37）
    expect(resolveCandleColor({ prev: makeBar(28.8, 30.37), current: makeBar(32.81, 30.93), next: null }, palette)).toBe('#down');
    expect(resolveCandleColor({ prev: makeBar(48.0, 48.94), current: makeBar(51.0, 50.0), next: null }, palette)).toBe('#down');
  });

  it('收 == 开（十字星 / 一字板）退回收盘 vs 昨收区分方向，避免一字涨跌停变灰', () => {
    // 一字涨停 / 高开十字星
    expect(resolveCandleColor({ prev: makeBar(9.8, 10.0), current: makeBar(11.0, 11.0), next: null }, palette)).toBe('#up');
    // 一字跌停 / 低开十字星
    expect(resolveCandleColor({ prev: makeBar(10.2, 10.0), current: makeBar(9.0, 9.0), next: null }, palette)).toBe('#down');
    // 真平盘十字星
    expect(resolveCandleColor({ prev: makeBar(9.8, 10.0), current: makeBar(10.0, 10.0), next: null }, palette)).toBe('#flat');
    // 无前一根且收 == 开
    expect(resolveCandleColor({ prev: null, current: makeBar(10.0, 10.0), next: null }, palette)).toBe('#flat');
    // 空 current 兜底
    expect(resolveCandleColor({ prev: null, current: null, next: null }, palette)).toBe('#flat');
  });

  it('initChart(daily) 写入的 candle.bar 与 indicator.ohlc 回调将假阴线染阴线色且对齐边框/影线', async () => {
    setActivePinia(createPinia());
    mocks.state.loader = null;
    mocks.state.actionListeners.clear();
    vi.clearAllMocks();

    const { api } = mountChart();
    await api.initChart('daily');

    const setStyles = (mocks.chart as Record<string, ReturnType<typeof vi.fn>>).setStyles;
    const calls = setStyles.mock.calls.map(([arg]) => arg as Record<string, any>);
    const lastCandleBar = [...calls].reverse().find((s) => typeof s?.candle?.bar === 'function')?.candle?.bar;
    const lastOhlc = [...calls].reverse().find((s) => typeof s?.indicator?.ohlc === 'function')?.indicator?.ohlc;

    expect(typeof lastCandleBar).toBe('function');
    expect(typeof lastOhlc).toBe('function');

    const fakeBear = { prev: makeBar(28.8, 30.37), current: makeBar(32.81, 30.93), next: null };
    const limitUp = { prev: makeBar(9.8, 10.0), current: makeBar(11.0, 11.0), next: null };

    const bearStyle = lastCandleBar(fakeBear);
    expect(bearStyle.color).toBe('#3fb950');
    expect(bearStyle.borderColor).toBe(bearStyle.color);
    expect(bearStyle.wickColor).toBe(bearStyle.color);
    expect(lastOhlc(fakeBear)).toBe('#3fb950');

    const upStyle = lastCandleBar(limitUp);
    expect(upStyle.color).toBe('#f85149');
    expect(upStyle.borderColor).toBe(upStyle.color);
    expect(upStyle.wickColor).toBe(upStyle.color);
    expect(lastOhlc(limitUp)).toBe('#f85149');
  });

  it('日 K 实时参考线独立于历史 B/S 开关，非持仓静默股和周 K 隐藏参考线', async () => {
    setActivePinia(createPinia());
    mocks.state.loader = null;
    mocks.state.actionListeners.clear();
    vi.clearAllMocks();

    const dailyBars = [
      { date: '2026-12-07', open: 10.0, high: 10.5, low: 9.8, close: 10.2, volume: 1000 },
      { date: '2026-12-08', open: 10.2, high: 11.0, low: 10.1, close: 10.8, volume: 1500 },
      { date: '2026-12-09', open: 10.8, high: 11.3, low: 10.6, close: 11.1, volume: 1800 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_kline') return dailyBars;
      return undefined;
    });

    const strategyTrades = ref<StrategyTradeRecord[]>([
      {
        strategy: 'trend_pullback',
        entry_date: '2026-12-07',
        entry_price: 10.2,
        exit_date: '2026-12-09',
        exit_price: 11.1,
        holding_days: 2,
        return_pct: 8.5,
        exit_reason: 'take_profit',
        entry_reason: '回踩企稳',
        exit_note: '止盈',
        is_oos: true,
      },
    ]);
    const liveSignal = ref<LiveSignal | null>({
      code: 'sh600000',
      market: 'cn',
      name: 'A',
      kind: 'buy',
      strategy: 'trend_pullback',
      strategy_name: '顺势回踩低吸',
      confidence: 'high',
      win_rate: 68,
      oos_win_rate: 62,
      score: 85,
      current_price: 11.1,
      reference_price: 11.0,
      stop_loss_price: 10.3,
      key_level_price: 12.2,
      key_level_label: '突破线',
      attention_tier: 'buy_triggered',
      radar_status: 'buy_breakout',
      volume_ratio: 0.9,
      vwap_diff_pct: 0.4,
      market_regime: 'bullish',
      position_pnl_pct: null,
      has_position: false,
      reason: '回踩企稳',
      badge_text: '买·回踩',
      updated_at: 1733711400,
    });
    const showSignals = ref(true);

    const { api } = mountChart({ strategyTrades, liveSignal, showSignals });
    await api.initChart('daily');
    await api.loadData('daily');

    const createOverlay = (mocks.chart as Record<string, ReturnType<typeof vi.fn>>).createOverlay;
    const removeOverlay = (mocks.chart as Record<string, ReturnType<typeof vi.fn>>).removeOverlay;
    expect(createOverlay).toHaveBeenCalled();
    const lastOverlays = createOverlay.mock.calls[createOverlay.mock.calls.length - 1][0] as Array<{ name: string }>;
    // 1 B + 1 S + 失效线 + 突破线 = 4
    expect(lastOverlays).toHaveLength(4);
    expect(lastOverlays.filter((o) => o.name === 'quantSignalMarker')).toHaveLength(2);
    expect(lastOverlays.filter((o) => o.name === 'quantPriceLevel')).toHaveLength(2);

    // 关闭开关只清除 B/S
    createOverlay.mockClear();
    removeOverlay.mockClear();
    showSignals.value = false;
    await Promise.resolve();
    expect(removeOverlay).toHaveBeenCalledWith({ groupId: 'quant_strategy_overlay' });
    const labels = () => createOverlay.mock.calls.at(-1)?.[0].map(
      (o: { extendData: { label: string } }) => o.extendData.label,
    );
    expect(labels()).toEqual(['失效 10.30', '突破线 12.20']);
    liveSignal.value!.invalidation_price = 12.20001;
    await Promise.resolve();
    expect(labels()).toEqual(['失效 12.20']);
    createOverlay.mockClear();
    liveSignal.value!.attention_tier = 'quiet';
    await Promise.resolve();
    expect(createOverlay).not.toHaveBeenCalled();
    liveSignal.value!.has_position = true;
    await Promise.resolve();
    expect(labels()).toEqual(['止损 12.20']);

    // 重新打开后切到周 K：清空且不绘制
    showSignals.value = true;
    await Promise.resolve();
    createOverlay.mockClear();
    removeOverlay.mockClear();
    await api.initChart('weekly');
    await api.loadData('weekly');
    expect(removeOverlay).toHaveBeenCalledWith({ groupId: 'quant_strategy_overlay' });
    expect(createOverlay).not.toHaveBeenCalled();

    // 验证 overlay 视口裁剪：滚出可视区域的 B/S 与超出价格区间的止损线不得贴边错乱绘制
    const markerTpl = mocks.state.overlays.get('quantSignalMarker');
    const levelTpl = mocks.state.overlays.get('quantPriceLevel');
    expect(markerTpl).toBeDefined();
    expect(levelTpl).toBeDefined();
    const bounding = { width: 600, height: 300 };
    expect(
      markerTpl.createPointFigures({
        coordinates: [{ x: -40, y: 120 }],
        bounding,
        overlay: { extendData: { side: 'sell', label: 'S +9.8%', color: '#2f81f7', textColor: '#fff', stagger: 0 } },
      }),
    ).toEqual([]);
    const visibleFigs = markerTpl.createPointFigures({
      coordinates: [{ x: 260, y: 140 }],
      bounding,
      overlay: { extendData: { side: 'buy', label: 'B', color: '#f85149', textColor: '#fff', stagger: 0 } },
    });
    expect(visibleFigs).toHaveLength(2);
    expect(visibleFigs[1].attrs.x).toBe(260);
    expect(
      levelTpl.createPointFigures({
        coordinates: [{ x: 500, y: -10 }],
        bounding,
        overlay: { extendData: { label: '目标 30.00', color: '#f85149' } },
      }),
    ).toEqual([]);
    const levelFigs = levelTpl.createPointFigures({
      coordinates: [{ x: 500, y: 100 }],
      bounding,
      overlay: { extendData: { label: '止损 20.58', color: '#3fb950' } },
    });
    expect(levelFigs).toHaveLength(2);
    expect(levelFigs[1].attrs.x).toBe(6);
    expect(levelFigs[1].attrs.align).toBe('left');
  });

  it('scrollToDate 将目标交易（起止中点）居中定位到视口中间而非最右侧', async () => {
    setActivePinia(createPinia());
    mocks.state.loader = null;
    mocks.state.actionListeners.clear();
    vi.clearAllMocks();

    const dailyBars = Array.from({ length: 120 }, (_, i) => {
      const d = new Date(Date.UTC(2026, 0, 1 + i));
      const yyyy = d.getUTCFullYear();
      const mm = String(d.getUTCMonth() + 1).padStart(2, '0');
      const dd = String(d.getUTCDate()).padStart(2, '0');
      return { date: `${yyyy}-${mm}-${dd}`, open: 10, high: 11, low: 9.5, close: 10.5, volume: 1000 };
    });
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_kline') return dailyBars;
      return undefined;
    });

    const scrollToDataIndex = vi.fn();
    (mocks.chart as Record<string, unknown>).getVisibleRange = vi.fn(() => ({ from: 80, to: 120 }));
    (mocks.chart as Record<string, unknown>).scrollToDataIndex = scrollToDataIndex;

    const { api } = mountChart();
    await api.initChart('daily');
    await api.loadData('daily');

    // 第 30 根到第 34 根（中点 32），可见宽度 40 根 → 右边界索引应为 32 + 20 = 52
    expect(await api.scrollToDate(dailyBars[30].date, dailyBars[34].date)).toBe(true);
    expect(scrollToDataIndex).toHaveBeenCalledWith(52, 240);

    delete (mocks.chart as Record<string, unknown>).getVisibleRange;
    delete (mocks.chart as Record<string, unknown>).scrollToDataIndex;
  });

  it('dailyCount 透传至 get_kline，且 scrollToDate 自动前向翻页补齐样本内日期并刷新 overlay', async () => {
    setActivePinia(createPinia());
    mocks.state.loader = null;
    mocks.state.actionListeners.clear();
    vi.clearAllMocks();

    const makeRange = (startYear: number, startMonth: number, startDay: number, len: number) =>
      Array.from({ length: len }, (_, i) => {
        const d = new Date(Date.UTC(startYear, startMonth, startDay + i));
        const yyyy = d.getUTCFullYear();
        const mm = String(d.getUTCMonth() + 1).padStart(2, '0');
        const dd = String(d.getUTCDate()).padStart(2, '0');
        return { date: `${yyyy}-${mm}-${dd}`, open: 10, high: 11, low: 9.5, close: 10.5, volume: 1000 };
      });

    const olderBars = makeRange(2024, 5, 1, 120);
    const recentBars = makeRange(2026, 0, 1, 120);

    invokeMock.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd !== 'get_kline') return undefined;
      if (args?.endDate) return olderBars;
      return recentBars;
    });

    const resetData = vi.fn();
    const scrollToDataIndex = vi.fn();
    (mocks.chart as Record<string, unknown>).resetData = resetData;
    (mocks.chart as Record<string, unknown>).getVisibleRange = vi.fn(() => ({ from: 80, to: 120 }));
    (mocks.chart as Record<string, unknown>).scrollToDataIndex = scrollToDataIndex;

    const strategyTrades = ref<StrategyTradeRecord[]>([
      {
        strategy: 'trend_pullback',
        entry_date: olderBars[20].date,
        entry_price: 10,
        exit_date: olderBars[24].date,
        exit_price: 11,
        holding_days: 4,
        return_pct: 10,
        exit_reason: 'take_profit',
        entry_reason: '回踩企稳',
        exit_note: '止盈',
        is_oos: false,
      },
    ]);
    const showSignals = ref(true);
    const dailyCount = ref<number | undefined>(750);

    const { api } = mountChart({ strategyTrades, showSignals, dailyCount });
    await api.initChart('daily');
    await api.loadData('daily');

    expect(invokeMock).toHaveBeenCalledWith('get_kline', {
      code: 'sh600000',
      market: 'cn',
      period: 'daily',
      count: 750,
    });

    resetData.mockClear();
    const createOverlay = (mocks.chart as Record<string, ReturnType<typeof vi.fn>>).createOverlay;
    createOverlay.mockClear();

    // 目标样本内交易早于 recentBars[0]，应自动翻页加载 olderBars、resetData 并重绘 overlay 后居中滚动
    const ok = await api.scrollToDate(olderBars[20].date, olderBars[24].date);
    expect(ok).toBe(true);
    expect(
      invokeMock.mock.calls.some(([, args]) => Boolean((args as { endDate?: string } | undefined)?.endDate)),
    ).toBe(true);
    expect(resetData).toHaveBeenCalledTimes(1);
    expect(createOverlay).toHaveBeenCalled();
    // olderBars[20..24] 在拼接后中点索引 22，半视口 20 → 42
    expect(scrollToDataIndex).toHaveBeenCalledWith(42, 240);

    delete (mocks.chart as Record<string, unknown>).resetData;
    delete (mocks.chart as Record<string, unknown>).getVisibleRange;
    delete (mocks.chart as Record<string, unknown>).scrollToDataIndex;
  });

  it('selectDailyBar 显式传入旧日期时自动翻页命中；不存在时返回 false 且不回退到最新一根', async () => {
    setActivePinia(createPinia());
    mocks.state.loader = null;
    mocks.state.actionListeners.clear();
    vi.clearAllMocks();

    const olderBars = [
      { date: '2024-06-03', open: 9, high: 9.5, low: 8.8, close: 9.2, volume: 1000 },
      { date: '2024-06-04', open: 9.2, high: 9.8, low: 9.1, close: 9.6, volume: 1100 },
    ];
    const recentBars = [
      { date: '2026-12-08', open: 10, high: 10.5, low: 9.9, close: 10.2, volume: 1000 },
      { date: '2026-12-09', open: 10.2, high: 10.8, low: 10.1, close: 10.6, volume: 1200 },
    ];

    invokeMock.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd !== 'get_kline') return undefined;
      if (args?.endDate) return olderBars;
      return recentBars;
    });

    const onSelectDailyBar = vi.fn();
    const { api } = mountChart({ onSelectDailyBar });
    await api.initChart('daily');
    await api.loadData('daily');

    // 自动前向补齐历史后准确触发 2024-06-04
    expect(await api.selectDailyBar('2024-06-04')).toBe(true);
    expect(onSelectDailyBar).toHaveBeenCalledTimes(1);
    expect((onSelectDailyBar.mock.calls[0][0] as DailyBarSelection).date).toBe('2024-06-04');

    // 已加载区间内缺失的非交易日（如 2026-12-06）返回 false，不误开最新一根
    onSelectDailyBar.mockClear();
    expect(await api.selectDailyBar('2026-12-06')).toBe(false);
    expect(onSelectDailyBar).not.toHaveBeenCalled();

    // 早于历史起点的日期同样返回 false，不误开最新一根
    expect(await api.selectDailyBar('2019-01-02')).toBe(false);
    expect(onSelectDailyBar).not.toHaveBeenCalled();
  });

  it('持仓成本线与策略开关解耦：关掉买卖点标注、切到周 K / 分钟 K 时均常驻显示，且支持超界贴边与止损防重叠', async () => {
    setActivePinia(createPinia());
    mocks.state.loader = null;
    mocks.state.actionListeners.clear();
    vi.clearAllMocks();

    const bars = [
      { date: '2025-12-08', open: 10.0, high: 10.4, low: 9.8, close: 10.2, volume: 1000 },
      { date: '2025-12-09', open: 10.2, high: 11.2, low: 10.1, close: 11.0, volume: 1200 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_kline') return bars;
      return undefined;
    });

    const positionCost = ref<number | null>(10.0);
    const showSignals = ref(false);
    const liveQuote = ref<LiveKlineQuote | null>({ price: 11.0 });
    const liveSignal = ref<LiveSignal | null>({
      code: 'sh600000',
      market: 'cn',
      name: '浦发银行',
      strategy: 'trend_pullback',
      strategy_name: '均线回踩',
      kind: 'hold',
      confidence: 'high',
      score: 78,
      win_rate: 60,
      oos_win_rate: 55,
      current_price: 11.0,
      reference_price: 10.5,
      // 止损 10.1 与成本 10.0 仅差 1% (< 2.5%)，开启信号后止损胶囊应自动右移防重叠
      stop_loss_price: 10.1,
      key_level_price: 12.5,
      volume_ratio: 1.0,
      vwap_diff_pct: 0.2,
      market_regime: 'bullish',
      position_pnl_pct: 10.0,
      has_position: true,
      reason: '持股',
      badge_text: '持股',
      updated_at: 1733711400,
    });

    const { api } = mountChart({ positionCost, showSignals, liveQuote, liveSignal });
    await api.initChart('daily');
    await api.loadData('daily');

    const createOverlay = (mocks.chart as Record<string, ReturnType<typeof vi.fn>>).createOverlay;
    const removeOverlay = (mocks.chart as Record<string, ReturnType<typeof vi.fn>>).removeOverlay;

    // showSignals=false 时仍然绘制独立分组的持仓成本线，并带实时盈亏%
    const costCall = createOverlay.mock.calls
      .map((c) => c[0] as Array<{ groupId?: string; extendData?: Record<string, unknown> }>)
      .find((arr) => arr.some((o) => o.groupId === 'quant_position_cost_overlay'));
    expect(costCall).toBeDefined();
    expect(costCall![0].extendData?.label).toBe('成本 10.00 (+10.0%)');
    expect(costCall![0].extendData?.emphasized).toBe(true);
    expect(costCall![0].extendData?.pinOutOfRange).toBe(true);

    // 切到周 K / 5 分钟 K 均继续保留持仓成本线
    createOverlay.mockClear();
    await api.initChart('weekly');
    await api.loadData('weekly');
    expect(
      createOverlay.mock.calls.some((c) =>
        (c[0] as Array<{ groupId?: string }>).some((o) => o.groupId === 'quant_position_cost_overlay'),
      ),
    ).toBe(true);

    createOverlay.mockClear();
    await api.initChart('5min');
    await api.loadData('5min');
    expect(
      createOverlay.mock.calls.some((c) =>
        (c[0] as Array<{ groupId?: string }>).some((o) => o.groupId === 'quant_position_cost_overlay'),
      ),
    ).toBe(true);

    // 回到日 K 并打开策略信号：止损 10.10 与成本 10.00 接近，止损 xOffset 自动右移避免压住成本胶囊
    createOverlay.mockClear();
    await api.initChart('daily');
    await api.loadData('daily');
    createOverlay.mockClear();
    showSignals.value = true;
    await Promise.resolve();
    const strategyCall = createOverlay.mock.calls
      .map((c) => c[0] as Array<{ groupId?: string; extendData?: Record<string, unknown> }>)
      .find((arr) => arr.some((o) => o.groupId === 'quant_strategy_overlay'));
    expect(strategyCall).toBeDefined();
    const stopOverlay = strategyCall!.find((o) => String(o.extendData?.label ?? '').startsWith('止损'));
    const targetOverlay = strategyCall!.find((o) => String(o.extendData?.label ?? '').startsWith('关键位'));
    expect(Number(stopOverlay?.extendData?.xOffset)).toBeGreaterThan(6);
    expect(targetOverlay?.extendData?.xOffset).toBe(6);

    // 验证持仓成本线超界贴顶/贴底渲染
    const levelTpl = mocks.state.overlays.get('quantPriceLevel');
    const bounding = { width: 600, height: 300 };
    const pinnedTop = levelTpl.createPointFigures({
      coordinates: [{ x: 500, y: -15 }],
      bounding,
      overlay: { extendData: { label: '成本 25.00 (-56.0%)', color: '#fb923c', pinOutOfRange: true } },
    });
    expect(pinnedTop).toHaveLength(1);
    expect(pinnedTop[0].attrs.text).toBe('↑ 成本 25.00 (-56.0%)');

    const pinnedBottom = levelTpl.createPointFigures({
      coordinates: [{ x: 500, y: 340 }],
      bounding,
      overlay: { extendData: { label: '成本 5.00 (+120.0%)', color: '#fb923c', pinOutOfRange: true } },
    });
    expect(pinnedBottom).toHaveLength(1);
    expect(pinnedBottom[0].attrs.text).toBe('↓ 成本 5.00 (+120.0%)');

    // 清空持仓成本后清理独立分组
    removeOverlay.mockClear();
    positionCost.value = null;
    await Promise.resolve();
    expect(removeOverlay).toHaveBeenCalledWith({ groupId: 'quant_position_cost_overlay' });
  });

  it('初始加载或容器缩放触发 onVisibleRangeChange 时不误显复位按钮，仅用户缩放/平移后才显示并可复位', async () => {
    vi.useFakeTimers();
    try {
      const bars = Array.from({ length: 120 }, (_, i) => {
        const d = new Date(Date.UTC(2026, 0, 1 + i)).toISOString().slice(0, 10);
        return bar(d, 10 + i * 0.05);
      });
      let currentBarSpace = 10;
      let currentRange = { from: 49, to: 120 }; // 71 bars visible vs default 56

      const ch = mocks.chart as Record<string, ReturnType<typeof vi.fn>>;
      ch.getSize = vi.fn(() => ({ width: 560, height: 300 }));
      ch.setBarSpace = vi.fn((s: number) => {
        currentBarSpace = s;
      });
      ch.getBarSpace = vi.fn(() => ({ bar: currentBarSpace }));
      ch.getVisibleRange = vi.fn(() => currentRange);
      ch.zoomAtCoordinate = vi.fn((scale: number) => {
        currentBarSpace = currentBarSpace * scale;
        currentRange = { from: 75, to: 120 };
      });
      ch.scrollToRealTime = vi.fn(() => {
        currentRange = { from: 49, to: 120 };
      });

      invokeMock.mockResolvedValue(bars);
      const { api } = mountChart();
      api.initChart('daily');
      await api.loadData('daily');

      // 初始加载后即使 klinecharts 报告 71 根可见（与理论 56 根不同），也不应显示复位按钮
      mocks.state.actionListeners.get('onVisibleRangeChange')?.forEach((cb) => cb({}));
      expect(api.viewModified.value).toBe(false);
      expect(api.visibleBarCount.value).toBe(71);

      // 超过加载保护窗口后，容器尺寸变化引发 onVisibleRangeChange 仍不应误触复位按钮
      vi.advanceTimersByTime(500);
      currentRange = { from: 35, to: 120 };
      mocks.state.actionListeners.get('onVisibleRangeChange')?.forEach((cb) => cb({}));
      expect(api.viewModified.value).toBe(false);

      // 用户真正向左平移（onScroll）时才显示复位按钮
      currentRange = { from: 20, to: 90 };
      mocks.state.actionListeners.get('onScroll')?.forEach((cb) => cb({}));
      expect(api.viewModified.value).toBe(true);

      // 复位后恢复隐藏
      api.resetView();
      expect(api.viewModified.value).toBe(false);

      // 点击放大按钮（zoomBy）后立即显示复位按钮
      api.zoomBy(1.25);
      expect(api.viewModified.value).toBe(true);
      expect(api.visibleBarCount.value).toBe(45);

      api.resetView();
      expect(api.viewModified.value).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});
