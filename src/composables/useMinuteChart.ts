import { ref, watch, onUnmounted, type Ref, type MaybeRef, unref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { registerIndicator } from 'klinecharts';
import type {
  AxisCreateRangeParams,
  AxisCreateTicksParams,
  AxisRange,
  AxisTick,
  KLineData as KCLineData,
  DataLoader,
  IndicatorCreateTooltipDataSourceParams,
  IndicatorDrawParams,
  YAxisOverride,
} from 'klinecharts';
import type { MinuteData, VolumeCompareData } from '@/types';
import { useSettingsStore } from '@/stores/settings';
import { hexToRgba } from '@/utils/color';
import { formatCapitalDelta, formatVolumeCompact } from '@/utils/format';
import { mapMinuteBars, sessionKeyOf, sessionPrevClose, sessionUpdate, visibleMinuteBars } from '@/utils/minuteBars';
import { adaptiveRange, inferBarMinutes, minuteAxisLayout, percentText, sessionFits, sessionTicks } from '@/utils/minuteAxis';
import { minuteSubPaneHeights, subPaneHeight } from '@/utils/paneSize';
import { attachVolumeCompare, calcCompareAxisBounds, type VolumeCompareFields } from '@/utils/volumeCompare';
import { useChartCore } from './useChartCore';

const CANDLE_PANE = 'candle_pane';
/** 均价线指标名 — 注册一次，所有分时图共用 */
const AVG_PRICE_INDICATOR = 'MINUTE_AVG_PRICE';
/** 成交量副图 pane — 与 K 线的 sub_indicator_pane 分开，互不干扰 */
const VOLUME_PANE_ID = 'minute_volume_pane';
/** 今昨成交比副图 pane — 排在成交量副图下方 */
const COMPARE_PANE_ID = 'minute_volume_compare_pane';
const COMPARE_CUM_INDICATOR = 'VOL_COMPARE_CUM';
const COMPARE_RATIO_INDICATOR = 'VOL_COMPARE_RATIO';
const COMPARE_RATIO_AXIS_ID = 'minute_compare_ratio';

interface CompareThemePalette {
  todayColor: string;
  prevColor: string;
  ratioColor: string;
  upColor: string;
  downColor: string;
  neutralColor: string;
  baselineColor: string;
}

interface CompareCumResult {
  todayVol?: number;
  prevVol?: number;
  ratio?: number | null;
  delta?: number | null;
}

interface CompareRatioResult {
  ratio?: number;
}

type MinuteBarWithCompare = KCLineData & VolumeCompareFields;

/**
 * 均价线指标：价格类指标（series: 'price'），画在 candle pane 上，与价格线共用纵轴。
 *
 * VWAP 不在这里算：`MinuteData.avg_price` 在两个适配器里都只是 bar 的开盘价（见
 * minuteBars.cumulativeAvgPrices 的注释），真正的当日累计均价在前端一次算好放在
 * bar 的 `avgPrice` 上 —— 这里只负责把算好的值喂给 klinecharts。
 */
registerIndicator({
  name: AVG_PRICE_INDICATOR,
  shortName: '',
  series: 'price',
  figures: [{ key: 'avgPrice', type: 'line' }],
  calc: (dataList) =>
    dataList.map((bar) => ({
      avgPrice: typeof bar.avgPrice === 'number' ? bar.avgPrice : bar.close,
    })),
});

/**
 * 今昨累计成交量曲线（右轴）：今累计（蓝线）+ 昨累计（橙线），并汇总展示单行联动图例。
 */
registerIndicator<CompareCumResult, unknown, CompareThemePalette>({
  name: COMPARE_CUM_INDICATOR,
  shortName: '今昨成交比',
  precision: 0,
  figures: [
    { key: 'todayVol', title: '今: ', type: 'line' },
    { key: 'prevVol', title: '昨: ', type: 'line' },
  ],
  calc: (dataList) =>
    dataList.map((raw) => {
      const bar = raw as MinuteBarWithCompare;
      return {
        todayVol: typeof bar.vcTodayVol === 'number' ? bar.vcTodayVol : undefined,
        prevVol: typeof bar.vcPrevVol === 'number' ? bar.vcPrevVol : undefined,
        ratio: bar.vcRatio ?? null,
        delta: bar.vcTurnoverDelta ?? null,
      };
    }),
  createTooltipDataSource: (params: IndicatorCreateTooltipDataSourceParams<CompareCumResult>) => {
    const { indicator, crosshair } = params;
    const palette = (indicator.extendData ?? {}) as Partial<CompareThemePalette>;
    const todayColor = palette.todayColor ?? '#3b82f6';
    const prevColor = palette.prevColor ?? '#f59e0b';
    const ratioColor = palette.ratioColor ?? '#e6edf3';
    const upColor = palette.upColor ?? '#f85149';
    const downColor = palette.downColor ?? '#3fb950';
    const neutralColor = palette.neutralColor ?? '#8b949e';

    const result = indicator.result;
    let idx = crosshair.dataIndex;
    if (idx == null || idx < 0 || idx >= result.length) {
      idx = result.length - 1;
    }
    const item = idx >= 0 ? result[idx] : undefined;

    if (!item || (item.todayVol == null && item.prevVol == null)) {
      return { name: '今昨成交比', calcParamsText: '', features: [], legends: [] };
    }

    const legends = [
      {
        title: { text: '今 ', color: todayColor },
        value: { text: formatVolumeCompact(item.todayVol), color: todayColor },
      },
      {
        title: { text: '昨 ', color: prevColor },
        value: { text: formatVolumeCompact(item.prevVol), color: prevColor },
      },
    ];

    if (item.ratio != null && Number.isFinite(item.ratio)) {
      const arrow = item.ratio > 1 ? ' ↑' : item.ratio < 1 ? ' ↓' : '';
      const rColor = item.ratio > 1 ? upColor : item.ratio < 1 ? downColor : ratioColor;
      legends.push({
        title: { text: '比 ', color: neutralColor },
        value: { text: `${item.ratio.toFixed(3)}${arrow}`, color: rColor },
      });
    }

    if (item.delta != null && Number.isFinite(item.delta)) {
      const dColor = item.delta > 0 ? upColor : item.delta < 0 ? downColor : neutralColor;
      legends.push({
        title: { text: '较昨 ', color: neutralColor },
        value: { text: formatCapitalDelta(item.delta), color: dColor },
      });
    }

    return {
      name: '今昨成交比',
      calcParamsText: '',
      features: [],
      legends,
    };
  },
});

/**
 * 今/昨成交量比值曲线（左轴，与累计量叠在同一副图）：带 `1.000` 虚线基准线，图例置空避免重复行。
 */
registerIndicator<CompareRatioResult, unknown, CompareThemePalette>({
  name: COMPARE_RATIO_INDICATOR,
  shortName: '',
  precision: 3,
  figures: [{ key: 'ratio', title: '', type: 'line' }],
  calc: (dataList) =>
    dataList.map((raw) => {
      const bar = raw as MinuteBarWithCompare;
      return {
        ratio: typeof bar.vcRatio === 'number' && Number.isFinite(bar.vcRatio) ? bar.vcRatio : undefined,
      };
    }),
  createTooltipDataSource: () => ({
    name: '',
    calcParamsText: '',
    features: [],
    legends: [],
  }),
  draw: (params: IndicatorDrawParams<CompareRatioResult, unknown, CompareThemePalette>) => {
    const { ctx, bounding, yAxis, indicator } = params;
    const y = yAxis.convertToPixel(1.0);
    if (Number.isFinite(y) && y >= bounding.top && y <= bounding.top + bounding.height) {
      const palette = (indicator.extendData ?? {}) as Partial<CompareThemePalette>;
      ctx.save();
      ctx.strokeStyle = palette.baselineColor ?? 'rgba(139, 148, 158, 0.5)';
      ctx.lineWidth = 1;
      ctx.setLineDash([4, 3]);
      ctx.beginPath();
      ctx.moveTo(bounding.left, Math.round(y) + 0.5);
      ctx.lineTo(bounding.left + bounding.width, Math.round(y) + 0.5);
      ctx.stroke();
      ctx.restore();
    }
    // 返回 false：保留 klinecharts 自身绘制比值折线
    return false;
  },
});

/**
 * 分时图 composable — 仅用于 MinuteChart 组件。
 * 不含 K 线副图指标、K 线懒加载等逻辑，与 K 线图表完全隔离。
 * 数据映射（bar 构造 + 只取当前交易日）见 @/utils/minuteBars；
 * 坐标轴（横轴固定一个交易日、纵轴自适应但保留 0% 基准）见 @/utils/minuteAxis；
 * 今昨成交比副图对齐与双轴上界见 @/utils/volumeCompare。
 */
export function useMinuteChart(options: {
  chartRef: Ref<HTMLElement | null>;
  code: MaybeRef<string>;
  market: MaybeRef<string>;
  name?: MaybeRef<string>;
  /**
   * 兜底昨收（实时行情的 `price - change`）。正常从分时数据里算（见 sessionPrevClose），
   * 只有窗口里没有上一交易日时（新股首日）才用得上；都拿不到就退回 klinecharts 默认纵轴。
   */
  prevClose?: MaybeRef<number | undefined>;
  /** 今昨成交比数据（由外层 useVolumeCompare 传入，异步到达时自动挂上双副图） */
  volumeCompare?: MaybeRef<VolumeCompareData | null | undefined>;
}) {
  const settings = useSettingsStore();
  const { chart, loading, error, periodToKlinecharts, syncPrecision, themeColors, volIndicatorConfig, initChartCore, disposeChart: coreDispose } = useChartCore(options);

  let abortController: AbortController | null = null;
  let refreshTimer: ReturnType<typeof setInterval> | null = null;

  /**
   * 数据代次：每次 `loadData` 自增。图表和 klineData 跨标的重用，切股时
   * 上一只股票的增量请求可能还在路上；回来后代次对不上就丢掉，避免把旧
   * 标的的 bar / 昨收写进新标的。
   */
  let dataEpoch = 0;

  /** subscribeBar 回调引用，增量推送数据到图表避免全量重绘导致的抖动 */
  let barSubscriber: ((bar: KCLineData) => void) | null = null;

  // ---- 数据加载器 ----

  /** 原始分时 bar（不含今昨对比字段），便于 volumeCompare 异步更新时重新挂载 */
  let rawBars: KCLineData[] = [];
  const klineData = ref<MinuteBarWithCompare[]>([]);

  const dataLoader: DataLoader = {
    getBars: async (params) => {
      if (params.type === 'init') {
        params.callback(klineData.value, { forward: false, backward: false });
      } else if (params.type === 'forward') {
        params.callback([], { forward: false, backward: false });
      } else {
        params.callback([], { forward: false, backward: false });
      }
    },
    subscribeBar: ({ callback }) => {
      barSubscriber = callback;
    },
    unsubscribeBar: () => {
      barSubscriber = null;
    },
  };

  // ---- 今昨成交比副图状态 ----

  let compareAttached = false;
  let compareMaxCumVol = 0;
  let compareMaxRatio = 0;

  function comparePalette(): CompareThemePalette {
    const colors = themeColors();
    const isLight = settings.theme === 'light';
    return {
      todayColor: isLight ? '#2563eb' : '#58a6ff',
      prevColor: isLight ? '#d97706' : '#f59e0b',
      ratioColor: isLight ? '#1f2937' : '#e6edf3',
      upColor: colors.up,
      downColor: colors.down,
      neutralColor: colors.noChange,
      baselineColor: isLight ? 'rgba(100, 116, 139, 0.5)' : 'rgba(139, 148, 158, 0.5)',
    };
  }

  function compareCumIndicatorConfig() {
    const p = comparePalette();
    return {
      name: COMPARE_CUM_INDICATOR,
      paneId: COMPARE_PANE_ID,
      extendData: p,
      styles: {
        lines: [
          { color: p.todayColor, size: 1.3 },
          { color: p.prevColor, size: 1.2 },
        ],
      },
    };
  }

  function compareRatioIndicatorConfig() {
    const p = comparePalette();
    return {
      name: COMPARE_RATIO_INDICATOR,
      paneId: COMPARE_PANE_ID,
      yAxisId: COMPARE_RATIO_AXIS_ID,
      extendData: p,
      styles: {
        lines: [{ color: p.ratioColor, size: 1.4 }],
      },
    };
  }

  /** 将 `rawBars` 与当前 `volumeCompare` 合并并更新 `klineData` 与对比状态 */
  function rebuildAttachedBars(): { attached: boolean; maxCumVol: number; maxRatio: number } {
    const attached = attachVolumeCompare(rawBars, unref(options.volumeCompare));
    klineData.value = attached.bars;
    compareAttached = attached.attached;
    compareMaxCumVol = attached.maxCumVol;
    compareMaxRatio = attached.maxRatio;
    return {
      attached: attached.attached,
      maxCumVol: attached.maxCumVol,
      maxRatio: attached.maxRatio,
    };
  }

  /** 装/卸今昨成交比副图并同步双 Y 轴区间 */
  function syncComparePane() {
    const c = chart.value;
    if (!c) return;

    const existing = c.getIndicators({ paneId: COMPARE_PANE_ID });
    if (!compareAttached) {
      if (existing.length > 0) {
        c.removeIndicator({ paneId: COMPARE_PANE_ID });
        applySubPaneHeights(true);
      }
      return;
    }

    const totalHeight = options.chartRef.value?.clientHeight ?? 0;
    const { compareHeight } = minuteSubPaneHeights(totalHeight);
    const { cumMax, ratioMax } = calcCompareAxisBounds(compareMaxCumVol, compareMaxRatio);

    if (c.getIndicators({ paneId: COMPARE_PANE_ID, name: COMPARE_CUM_INDICATOR }).length === 0) {
      c.createIndicator(compareCumIndicatorConfig() as any, false);
      c.setPaneOptions({
        id: COMPARE_PANE_ID,
        order: 2,
        height: compareHeight,
      });
    } else {
      c.overrideIndicator(compareCumIndicatorConfig() as any);
    }

    // 右轴：今/昨累计成交量（股 → 紧凑手/万/亿）
    c.overrideYAxis({
      paneId: COMPARE_PANE_ID,
      position: 'right',
      inside: true,
      gap: { top: 0.06, bottom: 0.02 },
      createRange: (): AxisRange => ({
        from: 0,
        to: cumMax,
        range: cumMax,
        realFrom: 0,
        realTo: cumMax,
        realRange: cumMax,
        displayFrom: 0,
        displayTo: cumMax,
        displayRange: cumMax,
      }),
      displayValueToText: (value: number) => formatVolumeCompact(value),
    } as YAxisOverride & { displayValueToText: (value: number) => string });

    // 左轴：今/昨比值（3 位小数，覆盖 1.000 基准线）
    const ratioAxis: YAxisOverride & {
      displayValueToText: (value: number) => string;
    } = {
      id: COMPARE_RATIO_AXIS_ID,
      paneId: COMPARE_PANE_ID,
      position: 'left',
      inside: true,
      gap: { top: 0.06, bottom: 0.02 },
      createRange: (): AxisRange => ({
        from: 0,
        to: ratioMax,
        range: ratioMax,
        realFrom: 0,
        realTo: ratioMax,
        realRange: ratioMax,
        displayFrom: 0,
        displayTo: ratioMax,
        displayRange: ratioMax,
      }),
      displayValueToText: (value: number) => value.toFixed(3),
    };
    c.createYAxis(ratioAxis);

    if (c.getIndicators({ paneId: COMPARE_PANE_ID, name: COMPARE_RATIO_INDICATOR }).length === 0) {
      c.createIndicator(compareRatioIndicatorConfig() as any, true);
    } else {
      c.overrideIndicator(compareRatioIndicatorConfig() as any);
    }

    applySubPaneHeights(true);
  }

  // ---- 横轴：固定一个交易日 ----

  let resizeObserver: ResizeObserver | null = null;
  /** 图里装的是哪个交易日的数据（由 sessionKeyOf 得出），用来判断刷新该重挂还是追加 */
  let renderedSession: string | null = null;

  function applySessionAxis() {
    const c = chart.value;
    const bars = klineData.value;
    if (!c || bars.length === 0) return;
    const width = c.getSize('candle_pane', 'main')?.width ?? 0;
    if (!(width > 0)) return;

    const layout = minuteAxisLayout(width, bars);
    if (!sessionFits(width, layout.barMinutes)) return;

    c.setBarSpace(layout.barSpace);
    const offset = Math.max(0, width - bars.length * c.getBarSpace().bar);
    c.setOffsetRightDistance(offset);
  }

  function markRenderedSession() {
    const last = klineData.value[klineData.value.length - 1];
    renderedSession = last ? sessionKeyOf(last.timestamp) : null;
  }

  function minuteAxisTicks(params: AxisCreateTicksParams): AxisTick[] {
    const c = chart.value;
    if (!c) return params.defaultTicks;
    if (klineData.value.length === 0) return params.defaultTicks;
    const barMinutes = inferBarMinutes(klineData.value);
    if (!sessionFits(params.bounding.width, barMinutes)) return params.defaultTicks;
    const ticks = sessionTicks(params.bounding.width, c.getBarSpace().bar, barMinutes);
    return ticks.length > 0 ? ticks : params.defaultTicks;
  }

  function observeResize() {
    const el = options.chartRef.value;
    if (!el || typeof ResizeObserver === 'undefined') return;
    resizeObserver?.disconnect();
    resizeObserver = new ResizeObserver(() => {
      requestAnimationFrame(() => {
        applySubPaneHeights();
        applySessionAxis();
      });
    });
    resizeObserver.observe(el);
  }

  // ---- 纵轴：价格 + 涨跌幅双刻度 ----

  const PERCENT_AXIS_ID = 'minute_percent';
  const BASELINE_OVERLAY_ID = 'minute_prev_close';

  let dataPrevClose: number | null = null;
  let installedPrevClose = 0;

  function prevCloseValue(): number {
    const value = dataPrevClose ?? Number(unref(options.prevClose ?? 0));
    return value > 0 ? value : 0;
  }

  function applyPriceScale(force = false) {
    const c = chart.value;
    if (!c) return;
    const prev = prevCloseValue();

    if (prev <= 0) {
      if (installedPrevClose > 0) {
        c.removeYAxis({ id: PERCENT_AXIS_ID });
        c.removeOverlay({ id: BASELINE_OVERLAY_ID });
        installedPrevClose = 0;
      }
      return;
    }
    if (!force && prev === installedPrevClose) return;
    installedPrevClose = prev;

    const percentAxis: YAxisOverride & {
      displayValueToText: (value: number, precision: number) => string;
    } = {
      id: PERCENT_AXIS_ID,
      paneId: CANDLE_PANE,
      position: 'left',
      inside: true,
      displayValueToText: (value: number) => percentText(value, prevCloseValue()),
    };
    c.createYAxis(percentAxis);

    c.overrideYAxis({
      paneId: CANDLE_PANE,
      gap: { top: 0.05, bottom: 0.05 },
      createRange: (params: AxisCreateRangeParams): AxisRange => {
        const base = prevCloseValue();
        if (base <= 0) return params.defaultRange;
        const { from, to } = adaptiveRange(klineData.value, base);
        return {
          from, to, range: to - from,
          realFrom: from, realTo: to, realRange: to - from,
          displayFrom: from, displayTo: to, displayRange: to - from,
        };
      },
    });

    c.removeOverlay({ id: BASELINE_OVERLAY_ID });
    c.createOverlay({
      id: BASELINE_OVERLAY_ID,
      name: 'horizontalStraightLine',
      paneId: CANDLE_PANE,
      points: [{ timestamp: klineData.value[klineData.value.length - 1]?.timestamp ?? Date.now(), value: prev }],
      lock: true,
      needDefaultPointFigure: false,
      needDefaultXAxisFigure: false,
      needDefaultYAxisFigure: false,
      styles: { line: { style: 'dashed', color: 'rgba(139,148,158,0.55)', size: 1 } },
    });
  }

  // ---- 主图：价格线配色 + 均价线 + 副图高度 ----

  let installedLineColor = '';

  function minuteLineColor(colors: ReturnType<typeof themeColors>): string {
    const prev = prevCloseValue();
    const last = klineData.value[klineData.value.length - 1];
    if (prev <= 0 || !last || !Number.isFinite(last.close)) return colors.lineColor;
    if (last.close > prev) return colors.up;
    if (last.close < prev) return colors.down;
    return colors.noChange;
  }

  function applyMinuteLineStyle(force = false) {
    const c = chart.value;
    if (!c) return;
    const color = minuteLineColor(themeColors());
    if (!force && color === installedLineColor) return;
    installedLineColor = color;
    c.setStyles({
      candle: {
        area: {
          lineSize: 1.5,
          lineColor: color,
          backgroundColor: [
            { offset: 0, color: hexToRgba(color, 0.02) },
            { offset: 1, color: hexToRgba(color, 0.18) },
          ],
        },
      },
    });
  }

  let appliedVolumePaneHeight = -1;
  let appliedComparePaneHeight = -1;

  /**
   * 同步分时副图高度：
   * - 有今昨成交比副图时，两块副图按 `minuteSubPaneHeights` 分配，主图仍保住 55%+ 高度；
   * - 无对比数据时（新股首日 / 接口降级），成交量副图退回单副图口径 `subPaneHeight`。
   */
  function applySubPaneHeights(force = false) {
    const c = chart.value;
    if (!c) return;
    const totalHeight = options.chartRef.value?.clientHeight ?? 0;

    if (compareAttached) {
      const { volHeight, compareHeight } = minuteSubPaneHeights(totalHeight);
      if (force || volHeight !== appliedVolumePaneHeight) {
        appliedVolumePaneHeight = volHeight;
        c.setPaneOptions({ id: VOLUME_PANE_ID, height: volHeight });
      }
      if (force || compareHeight !== appliedComparePaneHeight) {
        appliedComparePaneHeight = compareHeight;
        c.setPaneOptions({ id: COMPARE_PANE_ID, height: compareHeight });
      }
    } else {
      const volHeight = subPaneHeight(totalHeight);
      appliedComparePaneHeight = -1;
      if (force || volHeight !== appliedVolumePaneHeight) {
        appliedVolumePaneHeight = volHeight;
        c.setPaneOptions({ id: VOLUME_PANE_ID, height: volHeight });
      }
    }
  }

  function syncMinuteIndicators() {
    const c = chart.value;
    if (!c) return;
    if (c.getIndicators({ paneId: CANDLE_PANE, name: AVG_PRICE_INDICATOR }).length === 0) {
      c.createIndicator({
        name: AVG_PRICE_INDICATOR,
        paneId: CANDLE_PANE,
        shortName: '',
        styles: { lines: [{ color: themeColors().avgLineColor, size: 1 }] },
      } as any, true);
    }
    if (c.getIndicators({ paneId: VOLUME_PANE_ID }).length === 0) {
      c.createIndicator(volIndicatorConfig(VOLUME_PANE_ID, []) as any, false);
      c.setPaneOptions({
        id: VOLUME_PANE_ID,
        order: 1,
      });
    }
    applySubPaneHeights(true);
  }

  function applyMinuteThemeStyles() {
    const c = chart.value;
    if (!c) return;
    applyMinuteLineStyle(true);
    c.overrideIndicator({
      name: AVG_PRICE_INDICATOR,
      paneId: CANDLE_PANE,
      styles: { lines: [{ color: themeColors().avgLineColor, size: 1 }] },
    } as any);
    if (c.getIndicators({ paneId: VOLUME_PANE_ID }).length > 0) {
      c.overrideIndicator(volIndicatorConfig(VOLUME_PANE_ID, []) as any);
    }
    if (c.getIndicators({ paneId: COMPARE_PANE_ID }).length > 0) {
      c.overrideIndicator(compareCumIndicatorConfig() as any);
      c.overrideIndicator(compareRatioIndicatorConfig() as any);
    }
  }

  watch(() => [settings.theme, settings.colorScheme], applyMinuteThemeStyles);

  if (options.prevClose) {
    watch(() => unref(options.prevClose), () => {
      applyPriceScale();
      applyMinuteLineStyle();
    });
  }

  // 今昨对比数据异步到达或 15s 刷新后，重挂对比字段并同步第二副图
  if (options.volumeCompare) {
    watch(() => unref(options.volumeCompare), () => {
      if (!chart.value || rawBars.length === 0) return;
      rebuildAttachedBars();
      syncComparePane();
      chart.value.setDataLoader(dataLoader);
      markRenderedSession();
      applySessionAxis();
    });
  }

  // ---- 自动刷新 ----

  function startAutoRefresh() {
    stopAutoRefresh();

    refreshTimer = setInterval(async () => {
      if (loading.value) return;
      const epoch = dataEpoch;
      try {
        const data = await invoke<MinuteData[]>('get_intraday', {
          code: unref(options.code),
          market: unref(options.market),
        });
        if (epoch !== dataEpoch) return;
        const validBars = visibleMinuteBars(mapMinuteBars(data));
        if (validBars.length === 0) return;

        const reset = sessionUpdate(renderedSession, validBars) === 'reset';
        rawBars = validBars;
        const prevCompareAttached = compareAttached;
        rebuildAttachedBars();
        dataPrevClose = sessionPrevClose(data);

        const newLast = klineData.value[klineData.value.length - 1];
        if (chart.value && (reset || !barSubscriber || compareAttached !== prevCompareAttached)) {
          syncComparePane();
          chart.value.setDataLoader(dataLoader);
          markRenderedSession();
        } else if (barSubscriber && newLast) {
          barSubscriber(newLast);
          if (compareAttached) syncComparePane();
        }
        applySessionAxis();
        applyPriceScale(reset);
        applyMinuteLineStyle();
      } catch (e) {
        console.error('[useMinuteChart] incremental update failed:', e);
      }
    }, 5000);
  }

  function stopAutoRefresh() {
    if (refreshTimer !== null) {
      clearInterval(refreshTimer);
      refreshTimer = null;
    }
  }

  // ---- 数据加载 ----

  async function loadData() {
    stopAutoRefresh();
    dataEpoch += 1;
    if (abortController) {
      abortController.abort();
    }
    abortController = new AbortController();
    const { signal } = abortController;

    loading.value = true;
    error.value = '';

    try {
      const data = await invoke<MinuteData[]>('get_intraday', {
        code: unref(options.code),
        market: unref(options.market),
      });
      if (signal.aborted) return;

      if (data.length) {
        rawBars = visibleMinuteBars(mapMinuteBars(data));
        dataPrevClose = sessionPrevClose(data);
      } else {
        rawBars = [];
        dataPrevClose = null;
      }
      rebuildAttachedBars();

      if (signal.aborted) return;
      if (chart.value) {
        chart.value.setSymbol({ ticker: unref(options.code), name: unref(options.name) || unref(options.code) });
        chart.value.setPeriod(periodToKlinecharts('minute'));
        syncComparePane();
        chart.value.setDataLoader(dataLoader);
        syncPrecision(klineData.value);
        markRenderedSession();
        applySessionAxis();
        applyPriceScale(true);
        applyMinuteLineStyle(true);
      }
      startAutoRefresh();
    } catch (e) {
      if (signal.aborted) return;
      error.value = `加载数据失败: ${String(e).slice(0, 160)}`;
      console.error('[useMinuteChart] loadData failed:', e);
    } finally {
      if (!signal.aborted) {
        loading.value = false;
      }
    }
  }

  // ---- 初始化 ----

  function initChart() {
    initChartCore('minute');
    if (!chart.value) return;
    chart.value.overrideXAxis({ createTicks: minuteAxisTicks });
    chart.value.setScrollEnabled(false);
    chart.value.setZoomEnabled(false);
    syncMinuteIndicators();
    applyMinuteLineStyle(true);
    applyPriceScale();
    observeResize();
  }

  function disposeChart() {
    stopAutoRefresh();
    barSubscriber = null;
    resizeObserver?.disconnect();
    resizeObserver = null;
    if (abortController) {
      abortController.abort();
      abortController = null;
    }
    coreDispose();
  }

  onUnmounted(() => disposeChart());

  return {
    loading,
    error,
    initChart,
    loadData,
    disposeChart,
  };
}
