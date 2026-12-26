import { ref, watch, onUnmounted, type Ref, type MaybeRef, unref } from 'vue';
import { init, dispose } from 'klinecharts';
import type {
  AxisRange,
  CandleBarColorCallback,
  CandleTooltipLegendsCustomCallback,
  Chart,
  CompareColorCallback,
  KLineData as KCLineData,
  NeighborData,
  Nullable,
  Period,
} from 'klinecharts';
import type { PeriodType } from '@/types';
import { useSettingsStore } from '@/stores/settings';
import { formatPriceWithCommas, formatVolumeCompact, getPricePrecision } from '@/utils/format';
import { hexToRgba } from '@/utils/color';
import { percentText } from '@/utils/minuteAxis';
import { minuteKSpan } from './minutePeriod';

/**
 * K 线右侧独立纵轴固定宽度（px）。
 * 避免 VOL（如 `56M`）、KDJ/RSI（如 `100.00`）与 MACD（4 位小数负数如 `-0.0800`）
 * 在 `yAxis.size: 'auto'` 下反复改变纵轴宽度、触发主图 canvas 尺寸重设与整图左右闪动。
 */
export const KLINE_Y_AXIS_WIDTH = 62;

/**
 * 分时图例的时间。bar 时间戳按数据源钟点在本机时区拼出（见 minuteBars.stamp），
 * 直接读本地时分就是图上的钟点。当天只留 `HH:mm`；看别的交易日时带上日期。
 */
function minuteLegendTime(timestamp: number | undefined, now: Date = new Date()): string {
  if (timestamp == null || !Number.isFinite(timestamp)) return '--';
  const d = new Date(timestamp);
  const clock = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
  if (
    d.getFullYear() === now.getFullYear()
    && d.getMonth() === now.getMonth()
    && d.getDate() === now.getDate()
  ) {
    return clock;
  }
  const mo = String(d.getMonth() + 1).padStart(2, '0');
  const day = String(d.getDate()).padStart(2, '0');
  return `${d.getFullYear()}-${mo}-${day} ${clock}`;
}

export interface CandlePalette {
  up: string;
  down: string;
  noChange: string;
}

/**
 * 计算单根 K 线（及 OHLC 指标）的涨跌色：
 * - 常规阴阳线以「收盘 vs 开盘」判定（收 > 开 为阳线，收 < 开 为阴线），
 *   与 A 股主流看盘软件及成交量柱（VOL）口径一致，避免高开低走但收盘高于昨收的假阴线被画红。
 * - 收 == 开（十字星、一字涨停/跌停板）退回「收盘 vs 昨收」区分方向，
 *   避免一字板被画成灰色；与昨收仍相等或无前一根时取平盘色。
 */
export function resolveCandleColor(
  data: NeighborData<Nullable<KCLineData>>,
  palette: CandlePalette,
): string {
  const current = data.current;
  if (!current) return palette.noChange;
  if (current.close > current.open) return palette.up;
  if (current.close < current.open) return palette.down;
  const prevClose = data.prev?.close;
  if (prevClose != null) {
    if (current.close > prevClose) return palette.up;
    if (current.close < prevClose) return palette.down;
  }
  return palette.noChange;
}

function makeCandleBarStyle(palette: CandlePalette): CandleBarColorCallback {
  return (data) => {
    const color = resolveCandleColor(data, palette);
    return { color, borderColor: color, wickColor: color };
  };
}

function makeOhlcColorCallback(palette: CandlePalette): CompareColorCallback {
  return (data) => resolveCandleColor(data, palette);
}

/** 构造 klinecharts Y 轴所需的全等 9 字段 AxisRange 对象。 */
export function makeAxisRange(from: number, to: number): AxisRange {
  const range = to - from;
  return {
    from, to, range,
    realFrom: from, realTo: to, realRange: range,
    displayFrom: from, displayTo: to, displayRange: range,
  };
}

/** 创建或覆写指定窗格内的指标实例（已存在则 override，否则 create）。 */
export function upsertIndicator(
  c: Chart,
  config: { name: string; paneId: string; [key: string]: unknown },
  isStack: boolean,
): boolean {
  const exists = c.getIndicators({ paneId: config.paneId, name: config.name }).length > 0;
  if (exists) {
    c.overrideIndicator(config as any);
  } else {
    c.createIndicator(config as any, isStack);
  }
  return !exists;
}

/** 将主图（candle_pane）横坐标像素映射到 K 线索引与时间戳。 */
export function convertCandlePixelX(
  c: Chart | null,
  x: number,
): { dataIndex: number | null; timestamp: number | null } {
  if (!c || !Number.isFinite(x)) {
    return { dataIndex: null, timestamp: null };
  }
  const raw = (c as unknown as {
    convertFromPixel?: (
      coord: { x: number; y?: number },
      filter?: { paneId?: string },
    ) => { dataIndex?: number; timestamp?: number } | Array<{ dataIndex?: number; timestamp?: number }>;
  }).convertFromPixel?.({ x }, { paneId: 'candle_pane' });
  const pt = Array.isArray(raw) ? raw[0] : raw;
  if (!pt || typeof pt !== 'object') {
    return { dataIndex: null, timestamp: null };
  }
  return {
    dataIndex: typeof pt.dataIndex === 'number' && Number.isFinite(pt.dataIndex) ? pt.dataIndex : null,
    timestamp: typeof pt.timestamp === 'number' && Number.isFinite(pt.timestamp) ? pt.timestamp : null,
  };
}

/**
 * 图表核心 — 创建/销毁、样式主题、精度自适应等公共逻辑。
 * K 线图和分时图共用，各自在上层 composable 中补充数据加载和自动刷新。
 */
export function useChartCore(options: {
  chartRef: Ref<HTMLElement | null>;
  review?: boolean;
  code: MaybeRef<string>;
  market: MaybeRef<string>;
  name?: MaybeRef<string>;
  /** 可选昨收读取器（分时图用于给指数领先指标附带涨跌幅%） */
  getPrevClose?: () => number;
}) {
  const settings = useSettingsStore();

  const chart = ref<Chart | null>(null);
  const loading = ref(false);
  const error = ref('');
  const currentPeriod = ref<PeriodType>('minute');

  // ---- 主题颜色 ----

  function themeColors() {
    const isDark = settings.theme === 'dark';
    // 涨跌语义色读 CSS 令牌：variables.css 是唯一事实源 —— 主题（dark/light）
    // × 涨跌配色（cn/us）四种组合全在级联里定好，这里不用自己维护组合矩阵。
    // 图表画在 canvas 上读不了 var()，只能解析成字面值；读不到时回落 cn
    // 红涨绿跌，别让整块图表没颜色。
    const rootStyle = getComputedStyle(document.documentElement);
    const up = rootStyle.getPropertyValue('--color-up').trim() || '#f85149';
    const down = rootStyle.getPropertyValue('--color-down').trim() || '#3fb950';
    const noChange = '#8b949e';
    const sansFont = rootStyle.getPropertyValue('--font-sans').trim()
      || '-apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif';
    const monoFont = rootStyle.getPropertyValue('--font-mono').trim()
      || '"JetBrains Mono", "Cascadia Code", Consolas, Menlo, monospace';
    // 多条均线配色。MA5/10/20/30/60/120 按顺序取前六个；分时均价线固定取第 2 个（与 MA10 同色），
    // 两张图的黄线含义对得上。前三个色槽同时服务于 VOL/BOLL/MACD/KDJ/RSI，保持不变。
    const lineColors = isDark
      ? ['#e2e8f0', '#f59e0b', '#e879f9', '#60a5fa', '#34d399', '#2dd4bf']
      : ['#334155', '#b45309', '#a21caf', '#2563eb', '#15803d', '#0f766e'];
    const accent = rootStyle.getPropertyValue('--color-accent').trim() || (isDark ? '#4c8dff' : '#2563eb');
    return {
      up,
      down,
      noChange,
      sansFont,
      monoFont,
      lineColor: accent,
      avgLineColor: isDark ? '#f59e0b' : '#b45309',
      gridHColor: isDark ? 'rgba(255,255,255,0.055)' : 'rgba(15,23,42,0.065)',
      gridVColor: isDark ? 'rgba(255,255,255,0.03)' : 'rgba(15,23,42,0.04)',
      axisColor: isDark ? 'rgba(255,255,255,0.08)' : 'rgba(15,23,42,0.09)',
      tickColor: isDark ? '#8b949e' : '#64748b',
      tooltipBg: isDark ? 'rgba(22,27,34,0.95)' : 'rgba(255,255,255,0.96)',
      tooltipText: isDark ? '#e2e8f0' : '#0f172a',
      separatorColor: isDark ? 'rgba(255,255,255,0.08)' : 'rgba(15,23,42,0.09)',
      crosshairLine: isDark ? 'rgba(148,163,184,0.65)' : 'rgba(100,116,139,0.58)',
      crosshairBg: accent,
      crosshairText: '#ffffff',
      // 副图指标配色 — 柱子跟随涨跌令牌（含配色方案），透明度随深/浅主题微调
      indicatorBarUp: hexToRgba(up, isDark ? 0.7 : 0.72),
      indicatorBarDown: hexToRgba(down, isDark ? 0.7 : 0.72),
      indicatorBarNoChange: hexToRgba(noChange, 0.6),
      // 量比柱低透明度
      volumeBarUp: hexToRgba(up, isDark ? 0.56 : 0.6),
      volumeBarDown: hexToRgba(down, isDark ? 0.56 : 0.6),
      volumeBarNoChange: hexToRgba(noChange, isDark ? 0.45 : 0.5),
      lineColors,
    };
  }

  // ---- 样式应用 ----

  /**
   * 成交量指标（VOL）的实例配置。K 线与分时图的成交量副图共用同一套外观。
   * 注意：不覆盖内置 `figures` —— v10 内置 VOL 的 volume 柱用 styles 回调从
   * `indicator.styles.bars[0]` 取色，静态 figure 会丢掉取色逻辑导致柱子不显示；
   * 只通过 `styles.bars[0]` 传柱子配色，保留内置 figures/calc。
   * 分时图传 `calcParams: []`（只要量柱，不要均量线），K 线用默认的 [5, 10, 20]。
   */
  function volIndicatorConfig(
    paneId: string,
    calcParams: number[] = [5, 10, 20],
    options?: { shareVolumeText?: boolean },
  ) {
    const colors = themeColors();
    return {
      name: 'VOL',
      paneId,
      shortName: '成交量',
      calcParams,
      // 分时副图图例与主图「量」、每小时胶囊、今昨成交比同一口径（股 → 手/万手），
      // 替换内置的 `VOLUME: 166K`。
      ...(options?.shareVolumeText
        ? {
            createTooltipDataSource: (params: {
              indicator: { result?: Array<{ volume?: number }> };
              crosshair?: { dataIndex?: number };
            }) => {
              const result = params.indicator.result ?? [];
              let idx = params.crosshair?.dataIndex ?? -1;
              if (idx < 0 || idx >= result.length) idx = result.length - 1;
              const volume = result[idx]?.volume;
              const text = typeof volume === 'number' && Number.isFinite(volume)
                ? formatVolumeCompact(volume)
                : '--';
              return {
                name: '',
                calcParamsText: '',
                features: [],
                legends: [{ title: '成交量 ', value: text }],
              };
            },
          }
        : {}),
      styles: {
        bars: [
          { upColor: colors.volumeBarUp, downColor: colors.volumeBarDown, noChangeColor: colors.volumeBarNoChange },
        ],
      },
    };
  }

  function tooltipMetrics() {
    const width = options.chartRef.value?.clientWidth ?? 0;
    const isNarrow = width > 0 && width < 460;
    return {
      tipSize: isNarrow ? 9.5 : 10,
      tipGap: isNarrow ? 4 : 6,
    };
  }

  function applyChartStyles() {
    if (!chart.value) return;
    const c = themeColors();
    const { tipSize, tipGap } = tooltipMetrics();

    chart.value.setStyles({
      grid: {
        show: true,
        horizontal: { show: true, style: 'solid', color: c.gridHColor, size: 1 },
        vertical: { show: false, color: c.gridVColor, size: 1, dashedValue: [2, 2] },
      },
      candle: {
        type: 'area',
        bar: makeCandleBarStyle(c),
        area: { lineSize: 1.65, lineColor: c.lineColor },
        tooltip: {
          showRule: 'follow_cross',
          offsetLeft: 6,
          offsetTop: 3,
          offsetRight: 8,
          offsetBottom: 2,
          // 分时折线只画每分钟收盘价，悬停十字时展示这一分钟现价、涨跌幅、均价与成交量；
          // 空闲时保持主图区洁净（对照原型，不与价格曲线和刻度叠字）。
          legend: {
            size: tipSize,
            family: c.monoFont,
            weight: 'normal',
            color: c.tooltipText,
            marginLeft: 0,
            marginRight: tipGap,
            marginTop: 1,
            marginBottom: 1,
            template: ((data) => {
              const current = data.current as (KCLineData & { leadingPrice?: number; volume?: number }) | undefined;
              const precision = chart.value?.getSymbol()?.pricePrecision ?? 2;
              const prev = options.getPrevClose?.() ?? 0;
              const isLeading =
                typeof current?.leadingPrice === 'number' && Number.isFinite(current.leadingPrice);
              const avgValue = current?.avgPrice;
              let avg = typeof avgValue === 'number' && Number.isFinite(avgValue)
                ? formatPriceWithCommas(avgValue, precision)
                : '--';
              if (isLeading && typeof avgValue === 'number' && Number.isFinite(avgValue)) {
                const pct = prev > 0 ? percentText(avgValue, prev) : '';
                if (pct) avg = `${avg} (${pct})`;
              }

              const close = current?.close;
              const hasClose = typeof close === 'number' && Number.isFinite(close);
              let priceText = hasClose ? formatPriceWithCommas(close, precision) : '--';
              let priceColor = c.tooltipText;
              if (hasClose && prev > 0) {
                const pct = percentText(close, prev);
                if (pct) priceText = `${priceText} (${pct})`;
                if (close > prev) priceColor = c.up;
                else if (close < prev) priceColor = c.down;
                else priceColor = c.noChange;
              }

              const vol = current?.volume;
              const volText = typeof vol === 'number' && Number.isFinite(vol)
                ? formatVolumeCompact(vol)
                : '--';

              return [
                { title: '时间 ', value: minuteLegendTime(current?.timestamp) },
                { title: '价 ', value: { text: priceText, color: priceColor } },
                {
                  title: { text: isLeading ? '领先 ' : '均价 ', color: c.avgLineColor },
                  value: { text: avg, color: c.avgLineColor },
                },
                { title: '量 ', value: volText },
              ];
            }) as CandleTooltipLegendsCustomCallback,
          },
          title: { show: false },
          rect: { position: 'pointer', paddingLeft: 8, paddingTop: 4, paddingRight: 8, paddingBottom: 4, offsetLeft: 12, offsetTop: 8, offsetRight: 0, offsetBottom: 0, borderRadius: 4, borderSize: 0, color: c.tooltipBg },
        },
        priceMark: {
          high: { show: false },
          low: { show: false },
          last: { show: false, upColor: c.up, downColor: c.down, noChangeColor: c.noChange, extendTexts: [] },
        },
      },
      indicator: {
        ohlc: makeOhlcColorCallback(c),
        bars: [
          { upColor: c.indicatorBarUp, downColor: c.indicatorBarDown, noChangeColor: c.indicatorBarNoChange },
        ],
        lines: c.lineColors.map(color => ({ style: 'solid', smooth: false, size: 1.1, color })),
        lastValueMark: { show: false },
        tooltip: {
          showRule: 'always',
          offsetLeft: 6,
          offsetTop: 2,
          offsetRight: 8,
          offsetBottom: 2,
          title: {
            show: true,
            showName: true,
            showParams: false,
            size: tipSize,
            family: c.monoFont,
            weight: 'normal',
            color: c.tickColor,
            marginLeft: 0,
            marginRight: 6,
            marginTop: 1,
            marginBottom: 1,
          },
          legend: {
            size: tipSize,
            family: c.monoFont,
            weight: 'normal',
            color: c.tooltipText,
            marginLeft: 0,
            marginRight: tipGap,
            marginTop: 1,
            marginBottom: 1,
          },
        },
      },
      xAxis: {
        show: true,
        size: 20,
        axisLine: { show: true, color: c.axisColor, size: 1 },
        tickLine: { show: false },
        tickText: { size: 10, color: c.tickColor, family: c.monoFont, marginStart: 4, marginEnd: 4 },
      },
      yAxis: {
        show: true,
        // K 线独立右侧纵轴使用固定宽度防切指标闪动；分时图 inside: true 不占主图宽度，保持 auto。
        size: currentPeriod.value === 'minute' ? 'auto' : KLINE_Y_AXIS_WIDTH,
        axisLine: { show: false },
        tickLine: { show: false },
        tickText: { size: 10, color: c.tickColor, family: c.monoFont },
      },
      separator: { size: 1, color: c.separatorColor, fill: false, activeBackgroundColor: 'rgba(255,255,255,0.02)' },
      crosshair: {
        show: true,
        horizontal: {
          show: true,
          line: { show: true, style: 'dashed', dashedValue: [3, 3], color: c.crosshairLine, size: 1 },
          text: { show: true, size: 10, weight: 600, color: c.crosshairText, family: c.monoFont, backgroundColor: c.crosshairBg, borderRadius: 4, paddingLeft: 5, paddingTop: 2, paddingRight: 5, paddingBottom: 2 } as any,
        },
        vertical: {
          show: true,
          line: { show: true, style: 'dashed', dashedValue: [3, 3], color: c.crosshairLine, size: 1 },
          text: { show: true, size: 10, weight: 600, color: c.crosshairText, family: c.monoFont, backgroundColor: c.crosshairBg, borderRadius: 4, paddingLeft: 6, paddingTop: 2, paddingRight: 6, paddingBottom: 2 } as any,
        },
      },
    });
  }

  function applyCandlestickStyles() {
    if (!chart.value) return;
    const c = themeColors();
    const { tipSize, tipGap } = tooltipMetrics();

    chart.value.setStyles({
      candle: {
        type: 'candle_solid',
        bar: makeCandleBarStyle(c),
        area: { lineSize: 1.5, lineColor: '#58a6ff' },
        tooltip: {
          offsetLeft: 6,
          offsetTop: 4,
          offsetRight: 8,
          offsetBottom: 2,
          showRule: options.review ? 'follow_cross' : 'always',
          legend: {
            size: tipSize,
            family: c.monoFont,
            weight: 'normal',
            color: c.tooltipText,
            marginLeft: 0,
            marginRight: tipGap,
            marginTop: 1,
            marginBottom: 1,
            template: [
              { title: '', value: '{time}' },
              { title: '开', value: '{open}' },
              { title: '高', value: '{high}' },
              { title: '低', value: '{low}' },
              { title: '收', value: '{close}' },
              { title: '幅', value: '{change}' },
              { title: '量', value: '{volume}' },
            ],
          },
          title: { show: false },
          rect: { position: 'pointer', paddingLeft: 8, paddingTop: 4, paddingRight: 8, paddingBottom: 4, offsetLeft: 12, offsetTop: 8, offsetRight: 0, offsetBottom: 0, borderRadius: 4, borderSize: 0, color: c.tooltipBg },
        },
        priceMark: {
          // 可视范围内的最高/最低价标识：klinecharts 按当前视口重算，滚动、缩放后
          // 自动跟着换位置。颜色跟纵轴刻度一致，不借用涨跌色 —— 最高点不一定是
          // 上涨那根，染成红/绿会被误读成方向。
          high: { show: true, color: c.tickColor, textSize: 9.5, textFamily: c.monoFont },
          low: { show: true, color: c.tickColor, textSize: 9.5, textFamily: c.monoFont },
          last: { show: false, upColor: c.up, downColor: c.down, noChangeColor: c.noChange, extendTexts: [] },
        },
      },
    });
  }

  function reapplyStyles() {
    applyChartStyles();
    if (currentPeriod.value !== 'minute') {
      applyCandlestickStyles();
    }
  }

  // ---- 工具 ----

  /** 将自定义 PeriodType 映射为 klinecharts Period 对象 */
  function periodToKlinecharts(period: PeriodType): Period {
    const span = minuteKSpan(period);
    if (span !== null) return { type: 'minute', span };
    switch (period) {
      case 'minute': return { type: 'minute', span: 1 };
      case 'weekly': return { type: 'week', span: 1 };
      case 'monthly': return { type: 'month', span: 1 };
      default: return { type: 'day', span: 1 };
    }
  }

  /**
   * 根据 K 线数据自适应价格精度。
   * 扫描最近 10 根 K 线的 OHLC 值（共 40 个价格点）来检测价格的小数位数，
   * 避免单点采样（仅收盘价）在第三位小数为零时误判精度，导致 ETF/可转债等显示错误。
   */
  function syncPrecision(klineData: KCLineData[]) {
    if (!chart.value || klineData.length === 0) return;
    let precision = 2;
    const barsToCheck = klineData.slice(-10);
    for (const bar of barsToCheck) {
      for (const val of [bar.open, bar.high, bar.low, bar.close]) {
        if (val != null && !isNaN(val) && val !== 0 && getPricePrecision(val) === 3) {
          precision = 3;
          break;
        }
      }
      if (precision === 3) break;
    }
    const last = klineData[klineData.length - 1];
    if (last.close != null && !isNaN(last.close) && last.close !== 0) {
      chart.value.setSymbol({
        ticker: unref(options.code),
        name: unref(options.name) || unref(options.code),
        pricePrecision: precision,
        volumePrecision: 0,
      });
    }
  }

  // ---- 生命周期 ----

  function initChartCore(period: PeriodType): boolean {
    if (!options.chartRef.value) return false;

    const isNew = !chart.value;
    if (isNew) {
      // K 线使用独立右侧价格纵轴（inside: false）彻底避免刻度与蜡烛/量柱重叠；
      // 分时图保持 inside: true 全宽绘制，对齐原型视觉布局。
      chart.value = init(options.chartRef.value, {
        locale: 'zh-CN',
        layout: { yAxis: { inside: period === 'minute' } },
      });
      if (!chart.value) {
        error.value = '图表初始化失败';
        return false;
      }
    }

    if (!chart.value) return false;

    currentPeriod.value = period;
    applyChartStyles();
    if (period !== 'minute') {
      applyCandlestickStyles();
    }
    return isNew;
  }

  let resizeObserver: ResizeObserver | null = null;

  function observeResize(onResize: () => void, opts?: { once?: boolean }) {
    const el = options.chartRef.value;
    if (!el || typeof ResizeObserver === 'undefined') return;
    if (opts?.once && resizeObserver) return;
    resizeObserver?.disconnect();
    resizeObserver = new ResizeObserver(() => {
      requestAnimationFrame(onResize);
    });
    resizeObserver.observe(el);
  }

  function disposeChart() {
    resizeObserver?.disconnect();
    resizeObserver = null;
    if (chart.value) {
      dispose(chart.value);
      chart.value = null;
    }
  }

  // 主题或涨跌配色变化时重设样式：图表画在 canvas 上，令牌在 CSS 里翻转后
  // 不会自动生效，必须重新 setStyles
  watch(() => [settings.theme, settings.colorScheme], () => {
    reapplyStyles();
  });

  onUnmounted(() => {
    disposeChart();
  });

  return {
    chart,
    loading,
    error,
    currentPeriod,
    themeColors,
    volIndicatorConfig,
    applyChartStyles,
    applyCandlestickStyles,
    reapplyStyles,
    periodToKlinecharts,
    syncPrecision,
    observeResize,
    initChartCore,
    disposeChart,
  };
}
