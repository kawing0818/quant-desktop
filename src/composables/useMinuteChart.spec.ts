// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createApp, nextTick, ref, type Ref } from 'vue';
import { createPinia, setActivePinia } from 'pinia';
import type { MinuteData, VolumeCompareData } from '@/types';

const mocks = vi.hoisted(() => {
  const createdIndicators: Array<{
    name: string;
    paneId: string;
    yAxisId?: string;
    extendData?: any;
    createTooltipDataSource?: (params: any) => any;
  }> = [];
  const registeredIndicators = new Map<string, any>();
  const actionListeners = new Map<string, Set<(data: unknown) => void>>();
  const yAxes: Array<Record<string, any>> = [];
  let autoAxisSeq = 0;

  const getYAxes = vi.fn((filter?: { paneId?: string; id?: string }) =>
    yAxes.filter(
      (axis) =>
        (!filter?.paneId || axis.paneId === filter.paneId) &&
        (filter?.id == null || axis.id === filter.id),
    ),
  );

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
        const paneId = cfg.paneId ?? 'candle_pane';
        const existingPaneAxis = yAxes.find((a) => a.paneId === paneId);
        const yAxisId = cfg.yAxisId ?? existingPaneAxis?.id ?? `yAxis_auto_${++autoAxisSeq}`;
        createdIndicators.push({
          name: cfg.name,
          paneId,
          yAxisId,
          extendData: cfg.extendData,
          createTooltipDataSource: cfg.createTooltipDataSource,
        });
        if (!yAxes.some((a) => a.paneId === paneId && a.id === yAxisId)) {
          yAxes.push({ id: yAxisId, paneId });
        }
        return cfg.name;
      }),
      overrideIndicator: vi.fn((cfg: any) => {
        const hit = createdIndicators.find(
          (i) => i.paneId === cfg.paneId && i.name === cfg.name,
        );
        if (hit) {
          if (cfg.extendData !== undefined) hit.extendData = cfg.extendData;
          if (cfg.yAxisId !== undefined) hit.yAxisId = cfg.yAxisId;
        }
        return Boolean(hit);
      }),
      removeIndicator: vi.fn((filter?: { paneId?: string; name?: string }) => {
        const touchedPanes = new Set<string>();
        for (let i = createdIndicators.length - 1; i >= 0; i--) {
          const ind = createdIndicators[i];
          if (
            (!filter?.paneId || ind.paneId === filter.paneId) &&
            (!filter?.name || ind.name === filter.name)
          ) {
            touchedPanes.add(ind.paneId);
            createdIndicators.splice(i, 1);
          }
        }
        for (const paneId of touchedPanes) {
          if (paneId === 'candle_pane') continue;
          if (!createdIndicators.some((ind) => ind.paneId === paneId)) {
            for (let i = yAxes.length - 1; i >= 0; i--) {
              if (yAxes[i].paneId === paneId) yAxes.splice(i, 1);
            }
          }
        }
      }),
      getYAxes,
      createYAxis: vi.fn((cfg: any) => {
        const paneId = cfg.paneId ?? 'candle_pane';
        const id = cfg.id ?? `yAxis_auto_${++autoAxisSeq}`;
        // 还原 klinecharts 真实语义：同 pane 同 id 已存在时直接跳过，不做覆盖
        if (yAxes.some((a) => a.paneId === paneId && a.id === id)) {
          return id;
        }
        yAxes.push({ ...cfg, id, paneId });
        return id;
      }),
      overrideYAxis: vi.fn((cfg: any) => {
        // 还原 klinecharts 真实语义：未传 id 时匹配该 pane 下全部 Y 轴并逐一合并
        const targets = getYAxes({ paneId: cfg.paneId, id: cfg.id });
        for (const axis of targets) {
          Object.assign(axis, { ...cfg, id: axis.id });
        }
      }),
      removeYAxis: vi.fn((filter?: { paneId?: string; id?: string }) => {
        let removed = false;
        for (let i = yAxes.length - 1; i >= 0; i--) {
          const axis = yAxes[i];
          if (
            (!filter?.paneId || axis.paneId === filter.paneId) &&
            (filter?.id == null || axis.id === filter.id)
          ) {
            yAxes.splice(i, 1);
            removed = true;
          }
        }
        return removed;
      }),
      setDataLoader: vi.fn((loader: any) => {
        loader?.subscribeBar?.({ symbol: {}, period: {}, callback: vi.fn() });
      }),
      subscribeAction: vi.fn((type: string, cb: (data: unknown) => void) => {
        if (!actionListeners.has(type)) actionListeners.set(type, new Set());
        actionListeners.get(type)!.add(cb);
      }),
      unsubscribeAction: vi.fn((type: string, cb?: (data: unknown) => void) => {
        if (!cb) actionListeners.delete(type);
        else actionListeners.get(type)?.delete(cb);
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
  return { chart, createdIndicators, registeredIndicators, actionListeners, yAxes };
});

vi.mock('klinecharts', () => ({
  init: vi.fn(() => mocks.chart),
  dispose: vi.fn(),
  registerIndicator: vi.fn((def: any) => {
    mocks.registeredIndicators.set(def.name, def);
  }),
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

function mountMinuteChart(opts?: {
  code?: Ref<string>;
  name?: Ref<string>;
  volumeCompare?: Ref<VolumeCompareData | null>;
  historicalBars?: Ref<MinuteData[] | null>;
  prevClose?: Ref<number | undefined>;
  positionCost?: Ref<number | null | undefined>;
  overlayBenchmarks?: Ref<import('@/types').BenchmarkIntradayOverlay[]>;
}) {
  const code = opts?.code ?? ref('sh600000');
  const market = ref('CN');
  const name = opts?.name ?? ref('浦发银行');
  const chartRef = ref<HTMLElement | null>(document.createElement('div'));
  let api!: ReturnType<typeof useMinuteChart>;
  const host = document.createElement('div');
  document.body.appendChild(host);
  const app = createApp({
    setup() {
      api = useMinuteChart({
        chartRef,
        code,
        market,
        name,
        prevClose: opts?.prevClose,
        volumeCompare: opts?.volumeCompare,
        historicalBars: opts?.historicalBars,
        positionCost: opts?.positionCost,
        overlayBenchmarks: opts?.overlayBenchmarks,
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

describe('useMinuteChart 最近均线叠加', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    clearMinuteNearbyMaCache();
    mocks.createdIndicators.length = 0;
    mocks.actionListeners.clear();
    mocks.yAxes.length = 0;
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

  it('nearbyMaDisplay 向外暴露完整价位/涨跌幅与超界标记，且关闭后清空', async () => {
    const settings = useSettingsStore();
    settings.applyRemoteSetting('minute_show_nearby_ma', '1');

    // 近 4 日收 9.5、更早收 13.0，现价/昨收 10.0：
    // MA5 = 9.60 (-4.00%，在 ±8% 可视区内 -> inRange=true)
    // MA10 = 11.30 (+13.00%，超出 ±8% 扩展上限 -> inRange=false)，其余长周期均线更高
    const start = new Date(Date.UTC(2025, 5, 1));
    const bars = Array.from({ length: 130 }, (_, i) => {
      const d = new Date(start.getTime() + i * 86_400_000);
      const date = d.toISOString().slice(0, 10);
      const close = i >= 126 ? 9.5 : 13.0;
      return { date, open: close, high: close, low: close, close, volume: 1000 };
    });
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return MINUTE_BARS;
      if (cmd === 'get_kline') return bars;
      return [];
    });

    const { api } = mountMinuteChart();
    api.initChart();
    await api.loadData();
    await flushMicrotasks();
    await nextTick();

    expect(api.nearbyMaDisplay.value.upper).toMatchObject({
      side: 'upper',
      label: 'MA10',
      priceText: '11.30',
      pctText: '+13.00%',
      inRange: false,
    });
    expect(api.nearbyMaDisplay.value.lower).toMatchObject({
      side: 'lower',
      label: 'MA5',
      priceText: '9.60',
      pctText: '-4.00%',
      inRange: true,
    });

    settings.applyRemoteSetting('minute_show_nearby_ma', '0');
    await nextTick();
    expect(api.nearbyMaDisplay.value).toEqual({ upper: null, lower: null });
  });

  it('画布内仅绘极简周期短标、自动避开曲线，且十字光标靠近时淡出、离开时恢复', async () => {
    const settings = useSettingsStore();
    settings.applyRemoteSetting('minute_show_nearby_ma', '1');

    const dailyBars = makeDailyBars(130, 10.0);
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return MINUTE_BARS;
      if (cmd === 'get_kline') return dailyBars;
      return [];
    });

    const { api, chartRef } = mountMinuteChart();
    api.initChart();
    await api.loadData();
    await flushMicrotasks();
    await nextTick();

    const maDef = mocks.registeredIndicators.get('MINUTE_NEARBY_MA');
    expect(maDef?.draw).toBeTypeOf('function');

    const runDraw = (
      extendData: any,
      opts?: { upperRawY?: number; lowerRawY?: number; curvePrices?: number[] },
    ) => {
      const upperRawY = opts?.upperRawY ?? 80;
      const lowerRawY = opts?.lowerRawY ?? 180;
      const drawnTexts: Array<{ text: string; x: number; y: number; alpha: number }> = [];
      const lineWidths: number[] = [];
      let currentAlpha = 1;
      const fakeCtx: any = {
        get globalAlpha() {
          return currentAlpha;
        },
        set globalAlpha(v: number) {
          currentAlpha = v;
        },
        lineWidth: 1,
        save: vi.fn(),
        restore: vi.fn(() => {
          currentAlpha = 1;
        }),
        beginPath: vi.fn(),
        closePath: vi.fn(),
        moveTo: vi.fn(),
        lineTo: vi.fn(),
        arcTo: vi.fn(),
        stroke: vi.fn(() => lineWidths.push(fakeCtx.lineWidth)),
        fill: vi.fn(),
        setLineDash: vi.fn(),
        measureText: vi.fn((t: string) => ({ width: t.length * 6 })),
        fillText: vi.fn((text: string, x: number, y: number) =>
          drawnTexts.push({ text, x, y, alpha: currentAlpha }),
        ),
      };
      const fakeDataList = (opts?.curvePrices ?? []).map((p, idx) => ({
        timestamp: idx,
        close: p,
        avgPrice: p,
      }));
      maDef.draw({
        ctx: fakeCtx,
        chart: {
          getSymbol: () => ({ pricePrecision: 2 }),
          getDataList: () => fakeDataList,
        },
        bounding: { left: 0, top: 0, width: 520, height: 240 },
        xAxis: {
          convertFromPixel: (px: number) => (px >= 400 ? 0 : -1),
        },
        yAxis: {
          getTicks: () => [{ coord: 80, value: 10.4, text: '10.40' }],
          convertToPixel: (val: number) => {
            if (Math.abs(val - extendData.upper.value) < 1e-6) return upperRawY;
            if (Math.abs(val - extendData.lower.value) < 1e-6) return lowerRawY;
            return val; // 直接将测试用 curvePrices 作为像素 Y 透传
          },
        },
        indicator: { extendData },
      });
      return { drawnTexts, lineWidths };
    };

    const getMaInd = () => mocks.createdIndicators.find((i) => i.name === 'MINUTE_NEARBY_MA')!;

    // 1. 画布内只绘极简周期名（MA5 / MA20），不含价格与涨跌幅；且上方有曲线挡住时自动翻到虚线下方
    const first = runDraw(getMaInd().extendData, {
      upperRawY: 80,
      lowerRawY: 180,
      curvePrices: [70, 72, 75], // 落在 MA5 虚线上方 [65..78]
    });
    expect(first.drawnTexts.map((t) => t.text)).toEqual(['MA5', 'MA20']);
    // MA5 应避让上方曲线翻到虚线(80)下方
    expect(first.drawnTexts[0].y).toBeGreaterThan(80);
    // MA20 保持在虚线(180)下方
    expect(first.drawnTexts[1].y).toBeGreaterThan(180);

    // 2. 超出可视区的均线不在画布内画浮标
    const outOfRange = runDraw(getMaInd().extendData, { upperRawY: -30, lowerRawY: 180 });
    expect(outOfRange.drawnTexts.map((t) => t.text)).toEqual(['MA20']);

    // 恢复双线绘制并记录真实 tagRects
    runDraw(getMaInd().extendData, { upperRawY: 80, lowerRawY: 180 });
    const upperRect = getMaInd().extendData.tagRects.upper;
    expect(upperRect).not.toBeNull();

    // 3. 十字光标移近 MA5 短标 → 仅 upperFaded 置 true，MA5 淡出至 0.14，MA20 不受影响
    for (const cb of mocks.actionListeners.get('onCrosshairChange') ?? []) {
      cb({ x: upperRect.x + 5, y: upperRect.y + 5, paneId: 'candle_pane' });
    }
    expect(getMaInd().extendData.upperFaded).toBe(true);
    expect(getMaInd().extendData.lowerFaded).toBe(false);
    const faded = runDraw(getMaInd().extendData, { upperRawY: 80, lowerRawY: 180 });
    expect(faded.drawnTexts[0].alpha).toBeCloseTo(0.14, 2);
    expect(faded.drawnTexts[1].alpha).toBeGreaterThan(0.8);

    // 4. 鼠标离开画布（klinecharts 不发 onCrosshairChange）→ mouseleave 恢复清晰
    chartRef.value!.dispatchEvent(new MouseEvent('mouseleave'));
    expect(getMaInd().extendData.upperFaded).toBe(false);

    // 5. 悬停顶部外置条芯片 → 对应虚线加粗高亮，另一条减弱
    api.setHoveredNearbyMa('upper');
    expect(getMaInd().extendData.emphasizedSide).toBe('upper');
    const emphasized = runDraw(getMaInd().extendData, { upperRawY: 80, lowerRawY: 180 });
    expect(emphasized.lineWidths[0]).toBeCloseTo(1.6, 2);
    expect(emphasized.drawnTexts[0].alpha).toBe(1);
    expect(emphasized.drawnTexts[1].alpha).toBeLessThan(0.5);

    api.setHoveredNearbyMa(null);
    expect(getMaInd().extendData.emphasizedSide).toBeNull();

    // 6. disposeChart 清理 onCrosshairChange 订阅
    api.disposeChart();
    expect(mocks.chart.unsubscribeAction).toHaveBeenCalledWith(
      'onCrosshairChange',
      expect.any(Function),
    );
  });
});

function makeVolumeCompare(
  todayVol: number,
  prevVol: number,
  avg5Vol: number | null = null,
): VolumeCompareData {
  return {
    date: '2025-12-11',
    prev_date: '2025-12-10',
    is_today: false,
    points: [
      {
        hhmm: 931,
        today_volume: Math.round(todayVol * 0.5),
        prev_volume: Math.round(prevVol * 0.5),
        avg5_volume: avg5Vol != null ? Math.round(avg5Vol * 0.5) : null,
        today_turnover: null,
        prev_turnover: null,
      },
      {
        hhmm: 932,
        today_volume: todayVol,
        prev_volume: prevVol,
        avg5_volume: avg5Vol,
        today_turnover: null,
        prev_turnover: null,
      },
    ],
    latest_turnover_delta: null,
    latest_volume_ratio: prevVol > 0 ? todayVol / prevVol : null,
    latest_today_turnover: null,
    latest_prev_turnover: null,
  };
}

describe('useMinuteChart 今昨成交比双 Y 轴', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    clearMinuteNearbyMaCache();
    mocks.createdIndicators.length = 0;
    mocks.yAxes.length = 0;
    vi.clearAllMocks();
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return MINUTE_BARS;
      return [];
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    teardown?.();
    teardown = null;
  });

  it('5 秒增量自动刷新后，左轴（比值）不被右轴（累计成交量）覆盖', async () => {
    vi.useFakeTimers();
    const volumeCompare = ref<VolumeCompareData | null>(
      makeVolumeCompare(558_000_000, 473_000_000),
    );
    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    const getCompareAxes = () => mocks.yAxes.filter((a) => a.paneId === 'minute_volume_compare_pane');

    // 首次加载：右轴为累计成交量，左轴为比值
    expect(getCompareAxes()).toHaveLength(2);
    const cumAxisInit = getCompareAxes().find((a) => a.id === 'minute_compare_cum')!;
    const ratioAxisInit = getCompareAxes().find((a) => a.id === 'minute_compare_ratio')!;
    expect(cumAxisInit.position).toBe('right');
    expect(cumAxisInit.createRange().to).toBeGreaterThan(500_000_000);
    expect(ratioAxisInit.position).toBe('left');
    expect(ratioAxisInit.createRange().to).toBeLessThan(10);
    expect(ratioAxisInit.displayValueToText(1)).toBe('1.000');

    const cumInd = mocks.createdIndicators.find((i) => i.name === 'VOL_COMPARE_CUM');
    const ratioInd = mocks.createdIndicators.find((i) => i.name === 'VOL_COMPARE_RATIO');
    expect(cumInd?.yAxisId).toBe('minute_compare_cum');
    expect(ratioInd?.yAxisId).toBe('minute_compare_ratio');

    // 推进 5 秒触发 startAutoRefresh 增量刷新（barSubscriber + syncComparePane）
    await vi.advanceTimersByTimeAsync(5000);

    expect(getCompareAxes()).toHaveLength(2);
    const cumAxisAfter = getCompareAxes().find((a) => a.id === 'minute_compare_cum')!;
    const ratioAxisAfter = getCompareAxes().find((a) => a.id === 'minute_compare_ratio')!;
    expect(cumAxisAfter.position).toBe('right');
    expect(cumAxisAfter.createRange().to).toBeGreaterThan(500_000_000);
    expect(ratioAxisAfter.position).toBe('left');
    expect(ratioAxisAfter.createRange().to).toBeLessThan(10);
    expect(ratioAxisAfter.displayValueToText(1)).toBe('1.000');
  });

  it('volumeCompare 刷新后，左轴 ratioMax 与右轴 cumMax 各自独立更新', async () => {
    const volumeCompare = ref<VolumeCompareData | null>(
      makeVolumeCompare(558_000_000, 473_000_000),
    );
    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    // 峰值比值升至 2.5，累计量升至 10 亿
    volumeCompare.value = makeVolumeCompare(1_000_000_000, 400_000_000);
    await nextTick();

    const compareAxes = mocks.yAxes.filter((a) => a.paneId === 'minute_volume_compare_pane');
    expect(compareAxes).toHaveLength(2);
    const cumAxis = compareAxes.find((a) => a.id === 'minute_compare_cum')!;
    const ratioAxis = compareAxes.find((a) => a.id === 'minute_compare_ratio')!;
    expect(cumAxis.position).toBe('right');
    expect(cumAxis.createRange().to).toBeCloseTo(1_000_000_000 * 1.05, 2);
    expect(ratioAxis.position).toBe('left');
    expect(ratioAxis.createRange().to).toBeCloseTo(2.5 * 1.08, 4);
    expect(ratioAxis.displayValueToText(2.5)).toBe('2.500');
  });

  it('对比数据清空卸载后再恢复，双指标与双 Y 轴均能干净重建', async () => {
    const volumeCompare = ref<VolumeCompareData | null>(
      makeVolumeCompare(558_000_000, 473_000_000),
    );
    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    volumeCompare.value = null;
    await nextTick();
    expect(mocks.createdIndicators.filter((i) => i.paneId === 'minute_volume_compare_pane')).toHaveLength(0);
    expect(mocks.yAxes.filter((a) => a.paneId === 'minute_volume_compare_pane')).toHaveLength(0);

    volumeCompare.value = makeVolumeCompare(600_000_000, 300_000_000);
    await nextTick();
    expect(mocks.createdIndicators.filter((i) => i.paneId === 'minute_volume_compare_pane')).toHaveLength(2);
    const compareAxes = mocks.yAxes.filter((a) => a.paneId === 'minute_volume_compare_pane');
    expect(compareAxes).toHaveLength(2);
    expect(compareAxes.find((a) => a.id === 'minute_compare_cum')?.position).toBe('right');
    expect(compareAxes.find((a) => a.id === 'minute_compare_ratio')?.position).toBe('left');
  });

  it('5 日平均成交量高于今/昨量时，右轴上界纳入 avg5_volume 且不影响左轴比值', async () => {
    const volumeCompare = ref<VolumeCompareData | null>(
      makeVolumeCompare(300_000_000, 250_000_000, 800_000_000),
    );
    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    const compareAxes = mocks.yAxes.filter((a) => a.paneId === 'minute_volume_compare_pane');
    const cumAxis = compareAxes.find((a) => a.id === 'minute_compare_cum')!;
    const ratioAxis = compareAxes.find((a) => a.id === 'minute_compare_ratio')!;
    expect(cumAxis.position).toBe('right');
    expect(cumAxis.createRange().to).toBeCloseTo(800_000_000 * 1.05, 2);
    expect(ratioAxis.position).toBe('left');
    expect(ratioAxis.createRange().to).toBeCloseTo(1.2 * 1.08, 4);
  });

  it('动态切换 minuteShowCompareAvg5 时实时移除/恢复 vcAvg5Vol 并重算右轴上界，不重拉网络', async () => {
    const settings = useSettingsStore();
    const volumeCompare = ref<VolumeCompareData | null>(
      makeVolumeCompare(300_000_000, 250_000_000, 800_000_000),
    );
    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    const readLoadedBars = async () => {
      const loader = mocks.chart.setDataLoader.mock.calls.at(-1)![0];
      let loaded: any[] = [];
      await loader.getBars({
        type: 'init',
        callback: (bars: any[]) => {
          loaded = bars;
        },
      });
      return loaded;
    };

    const getCumAxis = () =>
      mocks.yAxes.find((a) => a.paneId === 'minute_volume_compare_pane' && a.id === 'minute_compare_cum')!;

    // 默认开启：含 vcAvg5Vol，右轴按 800M 缩放
    const initialBars = await readLoadedBars();
    expect(initialBars.at(-1)?.vcAvg5Vol).toBe(800_000_000);
    expect(getCumAxis().createRange().to).toBeCloseTo(800_000_000 * 1.05, 2);

    const invokeCountBefore = invokeMock.mock.calls.length;

    // 动态关闭：清除 vcAvg5Vol，右轴缩回到 300M * 1.05，不发网络请求
    settings.applyRemoteSetting('minute_show_compare_avg5', '0');
    await nextTick();

    const hiddenBars = await readLoadedBars();
    expect(hiddenBars.every((b) => b.vcAvg5Vol === undefined)).toBe(true);
    expect(getCumAxis().createRange().to).toBeCloseTo(300_000_000 * 1.05, 2);
    expect(invokeMock.mock.calls.length).toBe(invokeCountBefore);

    // 重新开启：恢复 vcAvg5Vol，右轴恢复 800M * 1.05，仍不发网络请求
    settings.applyRemoteSetting('minute_show_compare_avg5', '1');
    await nextTick();

    const restoredBars = await readLoadedBars();
    expect(restoredBars.at(-1)?.vcAvg5Vol).toBe(800_000_000);
    expect(getCumAxis().createRange().to).toBeCloseTo(800_000_000 * 1.05, 2);
    expect(invokeMock.mock.calls.length).toBe(invokeCountBefore);
  });

  it('今昨成交比双轴留足顶部安全区并过滤顶区刻度，成交量副图右轴统一按手/万格式化', async () => {
    const volumeCompare = ref<VolumeCompareData | null>(
      makeVolumeCompare(558_000_000, 473_000_000),
    );
    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    const cumAxis = mocks.yAxes.find(
      (a) => a.paneId === 'minute_volume_compare_pane' && a.id === 'minute_compare_cum',
    )!;
    const ratioAxis = mocks.yAxes.find(
      (a) => a.paneId === 'minute_volume_compare_pane' && a.id === 'minute_compare_ratio',
    )!;
    expect(cumAxis.gap.top).toBeGreaterThanOrEqual(0.3);
    expect(ratioAxis.gap.top).toBeGreaterThanOrEqual(0.3);

    const sampleTicks = [
      { coord: 10, text: '1.600', value: 1.6 },
      { coord: 36, text: '1.000', value: 1.0 },
      { coord: 62, text: '0.400', value: 0.4 },
    ];
    const filteredRatio = ratioAxis.createTicks({
      bounding: { width: 520, height: 80 },
      defaultTicks: sampleTicks,
    });
    expect(filteredRatio.map((t: any) => t.text)).toEqual(['1.000', '0.400']);

    const volAxis = mocks.yAxes.find((a) => a.paneId === 'minute_volume_pane')!;
    expect(volAxis.displayValueToText(1_000_000)).toBe('1.0万');
    expect(volAxis.displayValueToText(400_000)).toBe('4000手');
  });
});

describe('useMinuteChart 每小时成交量叠加', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    clearMinuteNearbyMaCache();
    mocks.createdIndicators.length = 0;
    mocks.yAxes.length = 0;
    vi.clearAllMocks();
  });

  afterEach(() => {
    vi.useRealTimers();
    teardown?.();
    teardown = null;
  });

  it('在 minute_volume_pane 叠加 MINUTE_HOURLY_VOL 并计算各小时合计与较昨同小时%', async () => {
    const multiHourBars = [
      { time: '2025-12-10 15:00', price: 10.0, volume: 100, avg_price: 10.0 },
      { time: '2025-12-11 09:31', price: 10.0, volume: 300_000, avg_price: 10.0 },
      { time: '2025-12-11 10:30', price: 10.1, volume: 700_000, avg_price: 10.05 },
      { time: '2025-12-11 11:00', price: 10.2, volume: 500_000, avg_price: 10.1 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return multiHourBars;
      return [];
    });

    const volumeCompare = ref<VolumeCompareData | null>({
      date: '2025-12-11',
      prev_date: '2025-12-10',
      is_today: false,
      points: [
        { hhmm: 1030, today_volume: 1_000_000, prev_volume: 800_000, avg5_volume: null, today_turnover: null, prev_turnover: null },
        { hhmm: 1100, today_volume: 1_500_000, prev_volume: 1_800_000, avg5_volume: null, today_turnover: null, prev_turnover: null },
      ],
      latest_turnover_delta: null,
      latest_volume_ratio: 1.5 / 1.8,
      latest_today_turnover: null,
      latest_prev_turnover: null,
    });

    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    const hourlyInd = mocks.createdIndicators.find(
      (i) => i.paneId === 'minute_volume_pane' && i.name === 'MINUTE_HOURLY_VOL',
    );
    expect(hourlyInd).toBeDefined();
    expect(hourlyInd!.extendData.slots[0]).toMatchObject({
      started: true,
      volume: 1_000_000,
    });
    expect(hourlyInd!.extendData.slots[0].changePct).toBeCloseTo(25, 6);
    expect(hourlyInd!.extendData.slots[1]).toMatchObject({
      started: true,
      volume: 500_000,
    });
    // 10:30-11:00 今 50万 vs 昨 100万 => -50%
    expect(hourlyInd!.extendData.slots[1].changePct).toBeCloseTo(-50, 6);
    expect(hourlyInd!.extendData.slots[2].started).toBe(false);
    expect(hourlyInd!.extendData.slots[3].started).toBe(false);

    // 成交量副图 Y 轴留出顶部空间容纳图例 + 每小时胶囊
    const volAxis = mocks.yAxes.find((a) => a.paneId === 'minute_volume_pane');
    expect(volAxis?.gap).toEqual({ top: 0.45, bottom: 0.02 });
  });

  it('volumeCompare 异步到达或更新时实时刷新每小时较昨%', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return MINUTE_BARS;
      return [];
    });

    const volumeCompare = ref<VolumeCompareData | null>(null);
    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    let hourlyInd = mocks.createdIndicators.find((i) => i.name === 'MINUTE_HOURLY_VOL');
    expect(hourlyInd?.extendData.slots[0].volume).toBe(220);
    expect(hourlyInd?.extendData.slots[0].changePct).toBeNull();

    volumeCompare.value = makeVolumeCompare(240, 200);
    await nextTick();

    hourlyInd = mocks.createdIndicators.find((i) => i.name === 'MINUTE_HOURLY_VOL');
    expect(hourlyInd?.extendData.slots[0].volume).toBe(240);
    expect(hourlyInd?.extendData.slots[0].changePct).toBeCloseTo(20, 6);
  });

  it('5 秒增量自动刷新进入下一小时后，实时刷新每小时胶囊', async () => {
    vi.useFakeTimers();
    let callCount = 0;
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') {
        callCount += 1;
        return callCount === 1
          ? MINUTE_BARS
          : [
              ...MINUTE_BARS,
              { time: '2025-12-11 10:31', price: 10.2, volume: 350, avg_price: 10.1 },
            ];
      }
      return [];
    });

    const { api } = mountMinuteChart();
    api.initChart();
    await api.loadData();

    let hourlyInd = mocks.createdIndicators.find((i) => i.name === 'MINUTE_HOURLY_VOL');
    expect(hourlyInd?.extendData.slots[1].started).toBe(false);

    await vi.advanceTimersByTimeAsync(5000);

    hourlyInd = mocks.createdIndicators.find((i) => i.name === 'MINUTE_HOURLY_VOL');
    expect(hourlyInd?.extendData.slots[1].started).toBe(true);
    expect(hourlyInd?.extendData.slots[1].volume).toBe(350);
  });

  it('draw 在副图本地画布 (0..height) 内绘制分区线与胶囊，不叠加 bounding.top 偏移', async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return MINUTE_BARS;
      return [];
    });

    const volumeCompare = ref<VolumeCompareData | null>(makeVolumeCompare(240_000, 200_000));
    const { api } = mountMinuteChart({ volumeCompare });
    api.initChart();
    await api.loadData();

    const hourlyInd = mocks.createdIndicators.find((i) => i.name === 'MINUTE_HOURLY_VOL')!;
    const hourlyDef = mocks.registeredIndicators.get('MINUTE_HOURLY_VOL');
    expect(hourlyDef?.draw).toBeTypeOf('function');

    const drawnTexts: Array<{ text: string; x: number; y: number }> = [];
    const lineYs: number[] = [];
    const fakeCtx: any = {
      save: vi.fn(),
      restore: vi.fn(),
      beginPath: vi.fn(),
      closePath: vi.fn(),
      moveTo: vi.fn((_x: number, y: number) => lineYs.push(y)),
      lineTo: vi.fn((_x: number, y: number) => lineYs.push(y)),
      arcTo: vi.fn(),
      stroke: vi.fn(),
      fill: vi.fn(),
      setLineDash: vi.fn(),
      measureText: vi.fn((t: string) => ({ width: t.length * 6 })),
      fillText: vi.fn((text: string, x: number, y: number) => drawnTexts.push({ text, x, y })),
    };

    // 模拟真实 klinecharts 副图 bounding：top=266 是 pane 相对外层容器的偏移，画布本体只有 0..72px
    hourlyDef.draw({
      ctx: fakeCtx,
      chart: { getBarSpace: () => ({ bar: 520 / 240 }) },
      bounding: { left: 0, top: 266, width: 520, height: 72 },
      indicator: { extendData: hourlyInd.extendData },
    });

    // 3 条竖向分区线必须画在 [0, 72] 内，不能跑到 y=266+
    expect(lineYs.length).toBeGreaterThanOrEqual(6);
    for (const y of lineYs) {
      expect(y).toBeGreaterThanOrEqual(0);
      expect(y).toBeLessThanOrEqual(72);
    }

    // 第 1 小时胶囊的成交量与较昨% 都必须落在本地画布 [0, 72] 内
    expect(drawnTexts.some((t) => t.text === '2400手')).toBe(true);
    expect(drawnTexts.some((t) => t.text === '+20%')).toBe(true);
    for (const t of drawnTexts) {
      expect(t.y).toBeGreaterThan(20);
      expect(t.y).toBeLessThan(72);
    }

    // 同时守住 VOL_COMPARE_RATIO 的 1.000 虚线基准线同样使用本地画布坐标
    const ratioDef = mocks.registeredIndicators.get('VOL_COMPARE_RATIO');
    const ratioMoveYs: number[] = [];
    ratioDef.draw({
      ctx: { ...fakeCtx, moveTo: vi.fn((_x: number, y: number) => ratioMoveYs.push(y)), lineTo: vi.fn() },
      bounding: { left: 0, top: 340, width: 520, height: 86 },
      yAxis: { convertToPixel: () => 42 },
      indicator: { extendData: {} },
    });
    expect(ratioMoveYs).toEqual([42.5]);
  });
});

describe('useMinuteChart 历史只读模式', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    clearMinuteNearbyMaCache();
    mocks.createdIndicators.length = 0;
    mocks.yAxes.length = 0;
    vi.clearAllMocks();
  });

  afterEach(() => {
    vi.useRealTimers();
    teardown?.();
    teardown = null;
  });

  async function readLoadedBars() {
    const loader = mocks.chart.setDataLoader.mock.calls.at(-1)![0];
    let loaded: any[] = [];
    await loader.getBars({
      type: 'init',
      callback: (bars: any[]) => {
        loaded = bars;
      },
    });
    return loaded;
  }

  it('不调用 get_intraday / get_kline、不启动 5 秒定时刷新，且保留全量历史 5 分钟 bar', async () => {
    vi.useFakeTimers();
    // 故意开启最近均线开关，确认历史模式下也不会拉日 K
    const settings = useSettingsStore();
    settings.applyRemoteSetting('minute_show_nearby_ma', '1');

    // 使用未来时间（2099 年）验证不会调用 visibleMinuteBars 截断历史 bar
    const bars5m: MinuteData[] = [
      { time: '2099-03-10 09:35', price: 10.1, open: 10.0, high: 10.2, low: 9.95, volume: 5000, avg_price: 10.0 },
      { time: '2099-03-10 09:40', price: 10.2, open: 10.1, high: 10.3, low: 10.05, volume: 6000, avg_price: 10.1 },
      { time: '2099-03-10 15:00', price: 10.5, open: 10.4, high: 10.6, low: 10.35, volume: 9000, avg_price: 10.4 },
    ];
    const historicalBars = ref<MinuteData[] | null>(bars5m);
    const prevClose = ref<number | undefined>(10.0);

    const { api } = mountMinuteChart({ historicalBars, prevClose });
    api.initChart();
    await api.loadData();

    expect(invokeMock).not.toHaveBeenCalled();

    const loaded = await readLoadedBars();
    expect(loaded).toHaveLength(3);
    expect(loaded[2].close).toBe(10.5);
    expect(typeof loaded[2].avgPrice).toBe('number');

    // 推进 15 秒确认无 5 秒轮询触发
    await vi.advanceTimersByTimeAsync(15_000);
    expect(invokeMock).not.toHaveBeenCalled();

    // 确认未挂载最近日线均线，但挂载了均价线、成交量副图与 0% 基准线
    expect(mocks.createdIndicators.some((i) => i.name === 'MINUTE_NEARBY_MA')).toBe(false);
    expect(mocks.createdIndicators.some((i) => i.name === 'MINUTE_AVG_PRICE')).toBe(true);
    expect(mocks.createdIndicators.some((i) => i.name === 'VOL' && i.paneId === 'minute_volume_pane')).toBe(true);
    expect(mocks.yAxes.some((a) => a.id === 'minute_percent')).toBe(true);
  });

  it('历史分时传入对应交易日大盘曲线时挂载 MINUTE_BENCH_OVERLAY', async () => {
    const bars: MinuteData[] = [
      { time: '2026-12-23 09:31', price: 10.2, open: 10.1, high: 10.3, low: 10.0, volume: 1000, avg_price: 10.1 },
      { time: '2026-12-23 09:32', price: 10.4, open: 10.2, high: 10.5, low: 10.2, volume: 1200, avg_price: 10.2 },
    ];
    const historicalBars = ref<MinuteData[] | null>(bars);
    const prevClose = ref<number | undefined>(10.0);
    const overlayBenchmarks = ref([
      {
        id: 'sh000001_leading',
        label: '上证领先',
        kind: 'market' as const,
        curve: {
          id: 'sh000001_leading',
          name: '上证领先',
          date: '2026-12-23',
          pre_close: 3600,
          points: [
            ['2026-12-23 09:31', 0.2],
            ['2026-12-23 09:32', 0.4],
          ] as [string, number][],
        },
      },
    ]);

    const { api } = mountMinuteChart({ historicalBars, prevClose, overlayBenchmarks });
    api.initChart();
    await api.loadData();

    expect(mocks.createdIndicators.some((i) => i.name === 'MINUTE_BENCH_OVERLAY')).toBe(true);
  });

  it('切换交易日更新 historicalBars 与 prevClose 时自动重绘，不发网络请求', async () => {
    const day1: MinuteData[] = [
      { time: '2026-12-08 09:31', price: 10.2, open: 10.1, high: 10.3, low: 10.0, volume: 1000, avg_price: 10.1 },
      { time: '2026-12-08 09:32', price: 10.4, open: 10.2, high: 10.5, low: 10.2, volume: 1200, avg_price: 10.2 },
    ];
    const day2: MinuteData[] = [
      { time: '2026-12-09 09:31', price: 10.6, open: 10.5, high: 10.7, low: 10.4, volume: 1500, avg_price: 10.5 },
      { time: '2026-12-09 09:32', price: 10.8, open: 10.6, high: 10.9, low: 10.6, volume: 1800, avg_price: 10.6 },
      { time: '2026-12-09 09:33', price: 10.9, open: 10.8, high: 11.0, low: 10.7, volume: 2000, avg_price: 10.8 },
    ];

    const historicalBars = ref<MinuteData[] | null>(day1);
    const prevClose = ref<number | undefined>(10.0);

    const { api } = mountMinuteChart({ historicalBars, prevClose });
    api.initChart();
    await api.loadData();

    let loaded = await readLoadedBars();
    expect(loaded).toHaveLength(2);
    expect(loaded[1].close).toBe(10.4);

    // 切换到下一交易日
    historicalBars.value = day2;
    prevClose.value = 10.4;
    await nextTick();

    loaded = await readLoadedBars();
    expect(loaded).toHaveLength(3);
    expect(loaded[2].close).toBe(10.9);
    expect(invokeMock).not.toHaveBeenCalled();

    const percentAxis = mocks.yAxes.find((a) => a.id === 'minute_percent')!;
    expect(percentAxis.displayValueToText(10.4)).toBe('0.00%');
  });
});

describe('useMinuteChart 指数领先指标（黄线）', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    clearMinuteNearbyMaCache();
    mocks.createdIndicators.length = 0;
    mocks.yAxes.length = 0;
    vi.clearAllMocks();
  });

  afterEach(() => {
    vi.useRealTimers();
    teardown?.();
    teardown = null;
  });

  async function readLoadedBars(): Promise<any[]> {
    const loader = mocks.chart.setDataLoader.mock.calls.at(-1)![0];
    let loaded: any[] = [];
    await loader.getBars({
      type: 'init',
      callback: (bars: any[]) => {
        loaded = bars;
      },
    });
    return loaded;
  }

  it('bar 带 leading_price 时图例显示「领先」与相对昨收涨跌幅，无 leading_price 时显示「均价」', async () => {
    const indexBars: MinuteData[] = [
      { time: '2025-12-10 15:00', price: 3600.0, open: 3600.0, high: 3600.0, low: 3600.0, volume: 100, avg_price: 3600.0 },
      { time: '2025-12-11 09:31', price: 3610.0, open: 3605.0, high: 3612.0, low: 3604.0, volume: 100, avg_price: 3605.0, leading_price: 3636.0 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return indexBars;
      return [];
    });

    const { api } = mountMinuteChart({ code: ref('s_sh000001') });
    api.initChart();
    await api.loadData();

    const loaded = await readLoadedBars();
    expect(loaded).toHaveLength(1);
    expect(loaded[0].avgPrice).toBe(3636.0);
    expect((loaded[0] as { leadingPrice?: number }).leadingPrice).toBe(3636.0);

    // 读取注册给 klinecharts 的 tooltip legend template
    const setStylesMock = (mocks.chart as Record<string, any>).setStyles;
    const styleCall = [...setStylesMock.mock.calls]
      .reverse()
      .find((args: any[]) => args[0]?.candle?.tooltip?.legend?.template);
    expect(styleCall).toBeDefined();
    const template = styleCall![0].candle.tooltip.legend.template as (data: any) => any[];

    const textOf = (item: { title: string | { text: string }; value: string | { text: string } }) => {
      const title = typeof item.title === 'string' ? item.title : item.title.text;
      const value = typeof item.value === 'string' ? item.value : item.value.text;
      return `${title}${value}`;
    };

    const leadingLegends = template({ current: loaded[0] });
    // 非当天的 bar 保留日期；价是这一分钟的收盘相对昨收，不再报开高低收
    expect(leadingLegends.map(textOf)).toEqual([
      '时间 2025-12-11 09:31',
      '价 3,610.00 (+0.28%)',
      '领先 3,636.00 (+1.00%)',
      '量 1手',
    ]);
    const yellowLegend = leadingLegends[2];
    expect(yellowLegend.title.text).toBe('领先 ');
    expect(yellowLegend.value.text).toBe('3,636.00 (+1.00%)');

    const now = new Date();
    const todayLegends = template({
      current: {
        timestamp: new Date(now.getFullYear(), now.getMonth(), now.getDate(), 13, 58).getTime(),
        close: 86.33,
        avgPrice: 84.24,
        volume: 166_000,
      },
    });
    // 当天只留钟点。这个用例的昨收是指数样本的 3600，涨跌幅按它计算
    expect(textOf(todayLegends[0])).toBe('时间 13:58');
    expect(textOf(todayLegends[2])).toBe('均价 84.24');
    expect(textOf(todayLegends[3])).toBe('量 1660手');
    expect(textOf(todayLegends[1])).toMatch(/^价 86\.33 \([+-]\d+\.\d+%\)$/);

    // 无 leadingPrice（个股/降级/历史）退回「均价」；缺时间与量时留空，不回退成 0
    const vwapLegends = template({ current: { close: 10.5, avgPrice: 10.25 } });
    const vwapLegend = vwapLegends[2];
    expect(vwapLegend.title.text).toBe('均价 ');
    expect(vwapLegend.value.text).toBe('10.25');
    expect(textOf(vwapLegends[0])).toBe('时间 --');
    expect(textOf(vwapLegends[3])).toBe('量 --');

    const volInd = mocks.createdIndicators.find((i) => i.name === 'VOL' && i.paneId === 'minute_volume_pane');
    const volTooltip = volInd?.createTooltipDataSource?.({
      indicator: { result: [{ volume: 166_000 }, { volume: 1_250_000 }] },
      crosshair: { dataIndex: 1 },
    });
    expect(volTooltip?.legends).toEqual([{ title: '成交量 ', value: '1.3万' }]);
  });

  it('5 秒轮询从无领先指标恢复为有领先指标时触发全量 setDataLoader 重挂', async () => {
    vi.useFakeTimers();
    let tick = 0;
    const baseBars: MinuteData[] = [
      { time: '2025-12-10 15:00', price: 3600.0, open: 3600.0, high: 3600.0, low: 3600.0, volume: 100, avg_price: 3600.0 },
      { time: '2025-12-11 09:31', price: 3610.0, open: 3605.0, high: 3612.0, low: 3604.0, volume: 100, avg_price: 3605.0 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd !== 'get_intraday') return [];
      tick += 1;
      if (tick === 1) return baseBars;
      return [
        baseBars[0],
        { ...baseBars[1], leading_price: 3640.0 },
        { time: '2025-12-11 09:32', price: 3615.0, open: 3610.0, high: 3616.0, low: 3609.0, volume: 120, avg_price: 3610.0, leading_price: 3645.0 },
      ];
    });

    const { api } = mountMinuteChart({ code: ref('s_sh000001') });
    api.initChart();
    await api.loadData();

    const initialLoads = mocks.chart.setDataLoader.mock.calls.length;
    await vi.advanceTimersByTimeAsync(5000);

    // 从无领先切换为有领先必须重挂全量数据，避免历史段保留 VWAP
    expect(mocks.chart.setDataLoader.mock.calls.length).toBeGreaterThan(initialLoads);
    const loaded = await readLoadedBars();
    expect(loaded.map((b: any) => b.avgPrice)).toEqual([3640.0, 3645.0]);
  });
});

describe('useMinuteChart 纵轴对称缩放、涨跌停吸附与 0% 锚定刻度', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    clearMinuteNearbyMaCache();
    mocks.createdIndicators.length = 0;
    mocks.yAxes.length = 0;
    vi.clearAllMocks();
  });

  afterEach(() => {
    teardown?.();
    teardown = null;
  });

  function applyPixelGap(range: { from: number; to: number }, gap: { top: number; bottom: number }, height: number) {
    const span = range.to - range.from;
    const realFrom = range.from - span * (gap.bottom / height);
    const realTo = range.to + span * (gap.top / height);
    return { realFrom, realTo, realRange: realTo - realFrom };
  }

  it('主板 10% 股涨至 +6.74%（≥6%）自动吸附到 ±10% 涨跌停，左右双轴按 0.00% 锚定且逐像素对齐', async () => {
    const bars: MinuteData[] = [
      { time: '2025-12-10 15:00', price: 76.81, open: 76.81, high: 76.81, low: 76.81, volume: 100, avg_price: 76.81 },
      { time: '2025-12-11 09:31', price: 76.93, open: 76.93, high: 76.93, low: 76.93, volume: 100, avg_price: 76.93 },
      { time: '2025-12-11 14:55', price: 81.99, open: 81.90, high: 81.99, low: 81.90, volume: 200, avg_price: 81.90 },
      { time: '2025-12-11 15:00', price: 81.94, open: 81.93, high: 81.94, low: 81.93, volume: 300, avg_price: 81.93 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return bars;
      return [];
    });

    const { api } = mountMinuteChart({
      code: ref('sh603236'),
      name: ref('移远通信'),
    });
    api.initChart();
    await api.loadData();

    const candleAxes = mocks.yAxes.filter((a) => a.paneId === 'candle_pane');
    const percentAxis = candleAxes.find((a) => a.id === 'minute_percent')!;
    const priceAxis = candleAxes.find((a) => a.id !== 'minute_percent')!;
    expect(percentAxis).toBeDefined();
    expect(priceAxis).toBeDefined();

    // 顶部留足像素安全区避开 tooltip
    expect(priceAxis.gap).toEqual({ top: 34, bottom: 12 });
    expect(percentAxis.gap).toEqual({ top: 34, bottom: 12 });

    const range = priceAxis.createRange({ defaultRange: {} });
    expect(range.from).toBeCloseTo(76.81 * 0.9, 6);
    expect(range.to).toBeCloseTo(76.81 * 1.1, 6);

    const postGap = applyPixelGap(range, priceAxis.gap, 200);
    const tickParams = {
      range: { ...range, ...postGap },
      bounding: { width: 520, height: 200 },
      defaultTicks: [],
    };
    const rightTicks = priceAxis.createTicks(tickParams);
    const leftTicks = percentAxis.createTicks(tickParams);

    expect(rightTicks.map((t: any) => t.text)).toEqual(['69.13', '72.97', '76.81', '80.65', '84.49']);
    expect(leftTicks.map((t: any) => t.text)).toEqual(['-10.00%', '-5.00%', '0.00%', '+5.00%', '+10.00%']);
    expect(rightTicks.map((t: any) => t.coord)).toEqual(leftTicks.map((t: any) => t.coord));
  });

  it('指数无涨跌停限制：不吸附，对称带 15% 呼吸余量且右轴价格带千分位分隔符', async () => {
    const indexBars: MinuteData[] = [
      { time: '2025-12-10 15:00', price: 3600.0, open: 3600.0, high: 3600.0, low: 3600.0, volume: 100, avg_price: 3600.0 },
      { time: '2025-12-11 09:31', price: 3852.0, open: 3852.0, high: 3852.0, low: 3852.0, volume: 100, avg_price: 3852.0 }, // +7%
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return indexBars;
      return [];
    });

    const { api } = mountMinuteChart({
      code: ref('s_sh000001'),
      name: ref('上证指数'),
    });
    api.initChart();
    await api.loadData();

    const priceAxis = mocks.yAxes.find((a) => a.paneId === 'candle_pane' && a.id !== 'minute_percent')!;
    const range = priceAxis.createRange({ defaultRange: {} });
    // 7% * 1.15 = 8.05%，不会被主板 10% 规则吸附
    expect(range.to).toBeCloseTo(3600 + 252 * 1.15, 4);
    expect(range.from).toBeCloseTo(3600 - 252 * 1.15, 4);

    const postGap = applyPixelGap(range, priceAxis.gap, 200);
    const rightTicks = priceAxis.createTicks({
      range: { ...range, ...postGap },
      bounding: { width: 520, height: 200 },
      defaultTicks: [],
    });
    expect(rightTicks[2].text).toBe('3,600.00');
  });
});

describe('useMinuteChart 持仓成本线叠加', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    clearMinuteNearbyMaCache();
    mocks.createdIndicators.length = 0;
    mocks.actionListeners.clear();
    mocks.yAxes.length = 0;
    vi.clearAllMocks();
  });

  afterEach(() => {
    teardown?.();
    teardown = null;
  });

  it('有持仓成本时自动挂载 MINUTE_POSITION_COST、温和扩展纵轴并计算实时盈亏；清空成本后卸载', async () => {
    // 昨收 10.00，当日小幅波动 10.05..10.10，成本 10.45（+4.5%，落在温和扩展范围内）
    const bars: MinuteData[] = [
      { time: '2025-12-10 15:00', price: 10.0, open: 10.0, high: 10.0, low: 10.0, volume: 100, avg_price: 10.0 },
      { time: '2025-12-11 09:31', price: 10.05, open: 10.05, high: 10.05, low: 10.05, volume: 100, avg_price: 10.05 },
      { time: '2025-12-11 09:32', price: 10.1, open: 10.05, high: 10.1, low: 10.05, volume: 120, avg_price: 10.08 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return bars;
      return [];
    });

    const positionCost = ref<number | null>(10.45);
    const { api } = mountMinuteChart({ positionCost });
    api.initChart();
    await api.loadData();

    const ind = mocks.createdIndicators.find((i) => i.name === 'MINUTE_POSITION_COST');
    expect(ind).toBeDefined();
    expect(ind!.paneId).toBe('candle_pane');
    expect(ind!.extendData.costPrice).toBe(10.45);
    expect(ind!.extendData.label).toBe('成本 10.45');

    // 纵轴应温和扩展到覆盖 10.45
    const priceAxis = mocks.yAxes.find((a) => a.paneId === 'candle_pane' && a.id !== 'minute_percent')!;
    const range = priceAxis.createRange({ defaultRange: {} });
    expect(range.to).toBeGreaterThanOrEqual(10.45);
    expect(api.costDisplay.value?.inRange).toBe(true);
    expect(api.costDisplay.value?.priceText).toBe('10.45');
    expect(api.costDisplay.value?.tone).toBe('down');

    // 悬停成本芯片会高亮线
    api.setHoveredPositionCost(true);
    expect(ind!.extendData.emphasized).toBe(true);
    api.setHoveredPositionCost(false);
    expect(ind!.extendData.emphasized).toBe(false);

    // 清空持仓成本后立即移除指标并清空 costDisplay
    positionCost.value = null;
    await flushMicrotasks();
    expect(mocks.createdIndicators.some((i) => i.name === 'MINUTE_POSITION_COST')).toBe(false);
    expect(api.costDisplay.value).toBeNull();
  });

  it('远端持仓成本（如深套 +35%）不撑爆纵轴，costDisplay 标记为超界并给出向上箭头方向', async () => {
    const bars: MinuteData[] = [
      { time: '2025-12-10 15:00', price: 10.0, open: 10.0, high: 10.0, low: 10.0, volume: 100, avg_price: 10.0 },
      { time: '2025-12-11 09:31', price: 10.1, open: 10.1, high: 10.1, low: 10.1, volume: 100, avg_price: 10.1 },
    ];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_intraday') return bars;
      return [];
    });

    const positionCost = ref<number | null>(13.5);
    const { api } = mountMinuteChart({ positionCost });
    api.initChart();
    await api.loadData();

    const priceAxis = mocks.yAxes.find((a) => a.paneId === 'candle_pane' && a.id !== 'minute_percent')!;
    const range = priceAxis.createRange({ defaultRange: {} });
    expect(range.to).toBeLessThan(11.1);
    expect(api.costDisplay.value?.inRange).toBe(false);
    expect(api.costDisplay.value?.direction).toBe('above');
  });

  it('历史只读分时模式即使传入 positionCost 也不叠加当前持仓成本线', async () => {
    const histBars = ref<MinuteData[] | null>([
      { time: '2025-10-08 15:00', price: 10.0, open: 10.0, high: 10.0, low: 10.0, volume: 100, avg_price: 10.0 },
      { time: '2025-10-09 09:31', price: 10.2, open: 10.1, high: 10.2, low: 10.1, volume: 100, avg_price: 10.15 },
    ]);
    const positionCost = ref<number | null>(10.15);
    const { api } = mountMinuteChart({ historicalBars: histBars, positionCost });
    api.initChart();
    await api.loadData();

    expect(mocks.createdIndicators.some((i) => i.name === 'MINUTE_POSITION_COST')).toBe(false);
    expect(api.costDisplay.value).toBeNull();
  });

  it('左侧被分时价线穿过时，成本胶囊自动挪到当前价右侧的空隙，且不压住同高的均线短标', () => {
    const costDef = mocks.registeredIndicators.get('MINUTE_POSITION_COST');
    expect(costDef?.draw).toBeTypeOf('function');

    const drawAt = (avoidUpper: { x: number; y: number; width: number; height: number } | null) => {
      const drawn: Array<{ text: string; x: number }> = [];
      const anchor = { value: null as number | null };
      const ctx: any = {
        save: () => {},
        restore: () => {},
        beginPath: () => {},
        moveTo: () => {},
        lineTo: () => {},
        stroke: () => {},
        fill: () => {},
        arcTo: () => {},
        closePath: () => {},
        setLineDash: () => {},
        measureText: (t: string) => ({ width: t.length * 6 }),
        fillText: (text: string, x: number) => drawn.push({ text, x }),
        font: '',
        lineWidth: 1,
        globalAlpha: 1,
      };
      // 前 6 根分时贴着成本线（像素 Y = 120），更右侧是尚未走出的空白
      const bars = Array.from({ length: 6 }, (_, i) => ({ close: 120, avgPrice: 120, timestamp: i }));
      costDef.draw({
        ctx,
        chart: { getDataList: () => bars },
        bounding: { left: 0, top: 0, width: 520, height: 240 },
        xAxis: { convertFromPixel: (px: number) => px / 20 },
        yAxis: { convertToPixel: (v: number) => v },
        indicator: {
          extendData: {
            costPrice: 120,
            label: '成本 83.49',
            color: '#fb923c',
            isDark: true,
            tagBg: 'rgba(22, 27, 34, 0.78)',
            faded: false,
            emphasized: false,
            tagRect: { value: null },
            anchorX: anchor,
            avoidTagRects: { upper: avoidUpper, lower: null },
          },
        },
      });
      return { drawn, anchor };
    };

    const clear = drawAt(null);
    expect(clear.drawn.map((t) => t.text)).toEqual(['成本 83.49']);
    // 默认靠左大约在 x=54；穿过成本线后应让到当前价右侧
    expect(clear.drawn[0].x).toBeGreaterThan(100);
    expect(clear.anchor.value).toBe(clear.drawn[0].x - 5);

    // 右侧均线短标与成本线同高时，胶囊停在短标左边
    const blocked = drawAt({ x: 160, y: 112, width: 40, height: 14 });
    const tagWidth = '成本 83.49'.length * 6 + 10;
    expect(blocked.anchor.value).not.toBeNull();
    expect(blocked.anchor.value! + tagWidth).toBeLessThanOrEqual(160 - 8);
  });
});
