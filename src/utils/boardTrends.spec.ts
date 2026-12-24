import { afterEach, describe, expect, it, vi } from 'vitest';
import { effectScope, ref } from 'vue';
import { createBoardAxis, minuteAt, minuteX } from '@/composables/boardAxis';
import { formatCapitalDelta } from './format';
import { sessionTicks } from './minuteAxis';
import { invoke } from '@tauri-apps/api/core';
import { useBoardPolling } from '@/composables/useBoardPolling';
import { useBoardTrends } from '@/composables/useBoardTrends';
import { boardColor, minuteLabel, rankedCurves, stockForBoards, type Curve } from './boardTrends';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }));

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe('板块分时', () => {
  it('按最新值排序，个股过滤不改变基础曲线及颜色', () => {
    const curves: Curve[] = [1, -2, 3].map((pct, i) => ({
      board: { code: 'cls' + i, name: String(i), industry: false },
      points: [[0, -pct], [240, pct]], related: i === 1, stale: false,
    }));
    const color = boardColor(curves[1].board.code);
    expect(rankedCurves(curves, false)).toEqual([curves[2], curves[0], curves[1]]);
    expect(rankedCurves(curves, true)).toEqual([curves[1]]);
    expect(boardColor(rankedCurves(curves, false)[2].board.code)).toBe(color);
    expect([0, 120, 121, 240].map(minuteLabel)).toEqual(['09:30', '11:30', '13:01', '15:00']);
  });

  it('仅 A 股个股查询关联', () => {
    const stock = { market: 'CN', kind: 'stock', code: 'sz300750' };
    expect(stockForBoards(stock)).toBe(stock.code);
    expect(stockForBoards({ ...stock, market: 'HK' })).toBe('');
    expect(stockForBoards({ ...stock, kind: 'index' })).toBe('');
    for (const code of ['sh000001', 'sz399006', 'sh510300', 'sz159915', 'bj899050']) {
      expect(stockForBoards({ ...stock, code })).toBe('');
    }
  });

  it('切股后忽略旧请求，收起后停止轮询', async () => {
    vi.useFakeTimers();
    vi.stubGlobal('document', { hidden: false, addEventListener: vi.fn(), removeEventListener: vi.fn() });
    const stock = ref<string | undefined>('sz300750');
    let finish!: (v: unknown) => void;
    vi.mocked(invoke).mockReturnValueOnce(new Promise(resolve => { finish = resolve; }))
      .mockResolvedValueOnce({ day: 2, active: true });
    const scope = effectScope();
    const state = scope.run(() => useBoardTrends(() => stock.value))!;
    await vi.advanceTimersByTimeAsync(110);
    stock.value = 'sh600519';
    await vi.advanceTimersByTimeAsync(110);
    expect(state.data.value?.day).toBe(2);
    finish({ day: 1 });
    await vi.advanceTimersByTimeAsync(1);
    expect(state.data.value?.day).toBe(2);
    stock.value = undefined;
    await vi.advanceTimersByTimeAsync(60000);
    expect(state.data.value).toBeUndefined();
    expect(invoke).toHaveBeenCalledTimes(2);
    scope.stop();
  });
});

describe('分时与板块走势联动', () => {
  it('按分时主图原点与实际柱宽对齐，午休合并，缩放后不漂移', () => {
    for (const width of [284, 512]) for (const step of [1, 5]) {
      const axis = { left: 604, width, bar: width * step / 240, step };
      for (const tick of sessionTicks(width, axis.bar, step).slice(1, -1)) {
        expect(minuteX(axis, tick.value)).toBeCloseTo(axis.left + tick.coord);
      }
      for (const m of [0, 60, 120, 121, 180, 240]) {
        expect(minuteAt(axis, minuteX(axis, m))).toBe(m);
      }
      const delayed = { ...axis, first: step };
      expect(minuteX(delayed, step)).toBeCloseTo(axis.left + axis.bar / 2);
      expect(minuteAt(delayed, minuteX(delayed, 240))).toBe(240);
    }
  });

  it('切换联动来源时旧图离开事件不清除新光标', () => {
    const link = createBoardAxis();
    link.cursor.value = { source: 'minute', minute: 121 };
    link.clear('board');
    expect(link.cursor.value.minute).toBe(121);
    link.clear('minute');
    expect(link.cursor.value).toBeUndefined();
  });

  it('较昨增减额保留正负号、单位和缺失状态', () => {
    expect([2569770498, -120000, null, 0].map(v => formatCapitalDelta(v, { compact: true, fallback: '—' })))
      .toEqual(['+25.7亿', '-12万', '—', '持平']);
  });
});

it('隐藏时取消行情请求，恢复时只加载当前目标', async () => {
  vi.useFakeTimers();
  const doc = { hidden: false, addEventListener: vi.fn(), removeEventListener: vi.fn() };
  vi.stubGlobal('document', doc);
  const fetch = vi.fn(async (_stock?: string, _refresh?: boolean, _pin?: [string, boolean], _signal?: AbortSignal) =>
    new Promise<never>(() => {}));
  const scope = effectScope();
  scope.run(() => useBoardPolling(() => 'sz300750', { fetch }));
  await vi.advanceTimersByTimeAsync(110);
  const change = doc.addEventListener.mock.calls[0][1];
  doc.hidden = true;
  change();
  expect(fetch.mock.calls[0][3]?.aborted).toBe(true);
  await vi.advanceTimersByTimeAsync(120000);
  expect(fetch).toHaveBeenCalledTimes(1);
  doc.hidden = false;
  change();
  expect(fetch).toHaveBeenCalledTimes(2);
  scope.stop();
  expect(fetch.mock.calls[1][3]?.aborted).toBe(true);
});
