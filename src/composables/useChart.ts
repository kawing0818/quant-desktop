import { isFocusSignal } from '@/utils/strategyFormat';
import { computed, ref, watch, onUnmounted, type Ref, type MaybeRef, unref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { registerOverlay, type KLineData as KCLineData, type DataLoader, type IndicatorCreateTooltipDataSourceCallback } from 'klinecharts';
import type {
  DailyBarItem,
  DailyBarSelection,
  KLineData,
  LiveSignal,
  PeriodType,
  StrategyTradeRecord,
  SubIndicatorType,
  MainOverlayType,
} from '@/types';
import { useSettingsStore } from '@/stores/settings';
import { subPaneHeight } from '@/utils/paneSize';
import { DAILY_MA_PERIODS } from '@/utils/nearbyMa';
import { fetchDailyKlineFresh } from '@/utils/dailyKlineCache';
import { formatBeijingDate, mergeLiveQuoteIntoLastBar, type LiveKlineQuote } from '@/utils/klineLive';
import { hexToRgba } from '@/utils/color';
import {
  costLineColor,
  formatCostLevelLabel,
  resolvePriceLevelTagX,
} from '@/utils/costLine';
import { minuteKSpan } from './minutePeriod';
import { useChartCore } from './useChartCore';

export type { DailyBarItem, DailyBarSelection, LiveKlineQuote };

/** 固定副图 pane ID — 切换指标时复用同一个子窗格 */
const SUB_PANE_ID = 'sub_indicator_pane';
/** 策略买卖点与参考价位 overlay 分组 ID，切股/切周期/开关时按组一键清理 */
const STRATEGY_OVERLAY_GROUP = 'quant_strategy_overlay';
/** 持仓成本线独立 overlay 分组 ID：与策略开关解耦，在所有 K 线周期常驻 */
const POSITION_COST_OVERLAY_GROUP = 'quant_position_cost_overlay';
/** 十字光标焦点高亮 overlay 分组 ID：悬停时在当前 K 线收盘价绘制圆点与柔和列底色 */
const CROSSHAIR_FOCUS_OVERLAY_GROUP = 'quant_crosshair_focus_overlay';

interface CrosshairFocusExt {
  dotColor: string;
  colFill: string;
  ringColor: string;
}

interface SignalMarkerExt {
  side: 'buy' | 'sell';
  label: string;
  color: string;
  textColor: string;
  stagger: number;
  review?: boolean;
}

interface PriceLevelExt {
  label: string;
  color: string;
  /** 标签左侧起点像素（默认 6；当成本/止损/关键价位贴近时向右错开防遮挡） */
  xOffset?: number;
  /** 视觉强调（持仓成本线使用更清晰的虚线与更高对比度胶囊） */
  emphasized?: boolean;
  /** 超出当前纵轴可见区间时是否贴顶/贴底显示 ↑/↓ 提示胶囊（持仓成本线开启，止损/关键隐藏） */
  pinOutOfRange?: boolean;
  /** 高对比度胶囊底色（未传时回退到色值半透明底） */
  tagBg?: string;
  /** 右侧 Y 轴锚定实心价格标签（强调参考线在可视区间内时展示） */
  axisPriceText?: string;
}

let strategyOverlaysRegistered = false;

// 十字线行情占一行，均线图例在窄图上换行，顶部还需留出卖点标记的位置。
function reviewTopGap(width: number) {
  return width < 500 ? 64 : 52;
}

function ensureStrategyOverlaysRegistered() {
  if (strategyOverlaysRegistered) return;
  if (typeof registerOverlay !== 'function') return;
  strategyOverlaysRegistered = true;

  registerOverlay<{ fill: string }>({
    name: 'quantTradeSpan',
    totalStep: 3,
    needDefaultPointFigure: false,
    needDefaultXAxisFigure: false,
    needDefaultYAxisFigure: false,
    createPointFigures: ({ coordinates, bounding, overlay, chart }) => {
      const barSpace = chart.getBarSpace();
      const [entry, exit] = coordinates;
      if (!entry || !exit) return [];
      const x = Math.max(0, entry.x - barSpace.bar / 2);
      const right = Math.min(bounding.width, exit.x + barSpace.bar / 2);
      return right > x ? [{
        type: 'rect', attrs: { x, y: 0, width: right - x, height: bounding.height },
        styles: { style: 'fill', color: overlay.extendData.fill }, ignoreEvent: true,
      }] : [];
    },
  });

  registerOverlay<CrosshairFocusExt>({
    name: 'quantCrosshairFocus',
    totalStep: 2,
    needDefaultPointFigure: false,
    needDefaultXAxisFigure: false,
    needDefaultYAxisFigure: false,
    createPointFigures: ({ coordinates, bounding, overlay, chart }) => {
      const pt = coordinates[0];
      const ext = overlay.extendData;
      if (!pt || !ext) return [];
      if (pt.x < 0 || pt.x > bounding.width || pt.y < 0 || pt.y > bounding.height) return [];
      const barW = Math.max(4, (chart?.getBarSpace?.()?.bar ?? 8) * 0.86);
      return [
        {
          type: 'rect',
          attrs: { x: pt.x - barW / 2, y: 0, width: barW, height: bounding.height },
          styles: { style: 'fill', color: ext.colFill },
          ignoreEvent: true,
        },
        {
          type: 'circle',
          attrs: { x: pt.x, y: pt.y, r: 4 },
          styles: {
            style: 'stroke_fill',
            color: ext.dotColor,
            borderColor: ext.ringColor,
            borderSize: 1.4,
          },
          ignoreEvent: true,
        },
      ];
    },
  });

  registerOverlay<SignalMarkerExt>({
    name: 'quantSignalMarker',
    totalStep: 2,
    needDefaultPointFigure: false,
    needDefaultXAxisFigure: false,
    needDefaultYAxisFigure: false,
    createPointFigures: ({ coordinates, bounding, overlay }) => {
      const pt = coordinates[0];
      const ext = overlay.extendData;
      if (!pt || !ext) return [];
      // 滚出当前视口范围的历史 K 线不绘制，避免离屏标记堆叠在左右边缘
      if (pt.x < 4 || pt.x > bounding.width - 4 || pt.y < 0 || pt.y > bounding.height) {
        return [];
      }
      const isBuy = ext.side === 'buy';
      const staggerPx = ext.stagger * 18;
      // 单字母 B/S 使用原型风格圆形徽标；带收益率文字（S +9.8%）保留胶囊样式
      if (ext.label.length <= 2) {
        const cy = isBuy
          ? Math.min(bounding.height - 11, pt.y + 12 + staggerPx)
          : Math.max(ext.review ? reviewTopGap(bounding.width) : bounding.width < 460 ? 58 : 48, pt.y - 12 - staggerPx);
        return [
          {
            type: 'circle',
            attrs: { x: pt.x, y: cy, r: 7.5 },
            styles: { style: 'fill', color: ext.color },
            ignoreEvent: true,
          },
          {
            type: 'text',
            attrs: { x: pt.x, y: cy + 0.5, text: ext.label, align: 'center', baseline: 'middle' },
            styles: {
              style: 'fill',
              color: ext.textColor,
              size: 9.5,
              weight: 700,
            },
            ignoreEvent: true,
          },
        ];
      }
      // 文字气泡跟随箭头中心，仅在紧贴左右边界时微调避免文字被裁半
      const halfW = Math.max(10, ext.label.length * 3.3 + 5);
      const minX = halfW + 2;
      const maxX = Math.max(minX, bounding.width - halfW - 2);
      const textX = Math.max(minX, Math.min(maxX, pt.x));
      // 卖点气泡避开顶部 OHLC + MA 图例行
      const tipY = isBuy
        ? Math.min(bounding.height - 22, pt.y + 4 + staggerPx)
        : Math.max(ext.review ? reviewTopGap(bounding.width) : bounding.width < 460 ? 60 : 50, pt.y - 4 - staggerPx);
      const baseY = isBuy ? tipY + 5 : tipY - 5;
      return [
        {
          type: 'polygon',
          attrs: {
            coordinates: [
              { x: pt.x, y: tipY },
              { x: pt.x - 3.5, y: baseY },
              { x: pt.x + 3.5, y: baseY },
            ],
          },
          styles: { style: 'fill', color: ext.color },
          ignoreEvent: true,
        },
        {
          type: 'text',
          attrs: {
            x: textX,
            y: isBuy ? baseY + 2 : baseY - 2,
            text: ext.label,
            align: 'center',
            baseline: isBuy ? 'top' : 'bottom',
          },
          styles: {
            style: 'fill',
            color: ext.textColor,
            backgroundColor: ext.color,
            borderRadius: 4,
            paddingLeft: 4,
            paddingRight: 4,
            paddingTop: 1,
            paddingBottom: 1,
            size: 10,
            weight: 600,
          },
          ignoreEvent: true,
        },
      ];
    },
  });

  registerOverlay<PriceLevelExt>({
    name: 'quantPriceLevel',
    totalStep: 2,
    needDefaultPointFigure: false,
    needDefaultXAxisFigure: false,
    needDefaultYAxisFigure: false,
    createYAxisFigures: ({ coordinates, bounding, overlay }) => {
      const pt = coordinates[0];
      const ext = overlay.extendData;
      if (!pt || !ext || !ext.emphasized || !ext.axisPriceText) return [];
      if (pt.y < 8 || pt.y > bounding.height - 8) return [];
      return [
        {
          type: 'text',
          attrs: {
            x: 4,
            y: pt.y,
            text: ext.axisPriceText,
            align: 'left',
            baseline: 'middle',
          },
          styles: {
            style: 'fill',
            color: '#ffffff',
            backgroundColor: ext.color,
            borderRadius: 4,
            paddingLeft: 5,
            paddingRight: 5,
            paddingTop: 2,
            paddingBottom: 2,
            size: 10,
            weight: 600,
          },
          ignoreEvent: true,
        },
      ];
    },
    createPointFigures: ({ coordinates, bounding, overlay }) => {
      const pt = coordinates[0];
      const ext = overlay.extendData;
      if (!pt || !ext) return [];
      const tagX = ext.xOffset ?? 6;
      const topLimit = bounding.width < 460 ? 48 : 36;
      const bottomLimit = bounding.height - 8;

      const makeTextFigure = (
        y: number,
        text: string,
        baseline: 'top' | 'bottom',
        bgAlpha: number,
      ) => ({
        type: 'text',
        attrs: { x: tagX, y, text, align: 'left', baseline },
        styles: {
          style: 'fill',
          color: ext.color,
          backgroundColor: ext.tagBg ?? hexToRgba(ext.color, bgAlpha),
          borderSize: 0,
          borderRadius: 3,
          paddingLeft: 4,
          paddingRight: 4,
          paddingTop: 1,
          paddingBottom: 1,
          size: 10,
          weight: 600,
        },
        ignoreEvent: true,
      });

      // 超出当前纵轴可见价格区间时：
      // - 止损/关键保持隐藏（避免误导）；
      // - 持仓成本线（pinOutOfRange）改为贴顶/贴底展示带 ↑/↓ 箭头的紧凑胶囊，方便随时感知浮盈亏位置。
      if (pt.y < topLimit || pt.y > bottomLimit) {
        if (!ext.pinOutOfRange) return [];
        const isAbove = pt.y < topLimit;
        return [
          makeTextFigure(
            isAbove ? topLimit + 2 : Math.max(topLimit + 16, bottomLimit),
            `${isAbove ? '↑' : '↓'} ${ext.label}`,
            isAbove ? 'top' : 'bottom',
            0.14,
          ),
        ];
      }

      // 独立右侧 Y 轴时虚线可贯穿整个主图宽；橙色实心价签通过 createYAxisFigures 绘制在右侧纵轴上
      const lineEndX = Math.max(80, bounding.width - 2);
      const putBelow = pt.y < topLimit + 18;
      const emphasized = Boolean(ext.emphasized);
      return [
        {
          type: 'line',
          attrs: {
            coordinates: [
              { x: 4, y: pt.y },
              { x: lineEndX, y: pt.y },
            ],
          },
          styles: {
            style: 'dashed',
            color: hexToRgba(ext.color, emphasized ? 0.84 : 0.48),
            size: emphasized ? 1.25 : 1,
            dashedValue: emphasized ? [5, 3] : [3, 4],
          },
          ignoreEvent: true,
        },
        makeTextFigure(
          putBelow ? pt.y + 2 : pt.y - 2,
          ext.label,
          putBelow ? 'top' : 'bottom',
          emphasized ? 0.14 : 0.09,
        ),
      ];
    },
  });
}

/**
 * K 线图 composable — 用于日/周/月 K 及分钟 K 线图。
 * 含历史数据懒加载、MA 主图叠加、副图指标切换等逻辑。
 */
export function useChart(options: {
  chartRef: Ref<HTMLElement | null>;
  review?: boolean;
  code: MaybeRef<string>;
  market: MaybeRef<string>;
  name?: MaybeRef<string>;
  subIndicator?: MaybeRef<SubIndicatorType>;
  mainOverlay?: MaybeRef<MainOverlayType>;
  /** 盘中实时报价快照：实时刷新日/周/月 K 今日在途最后一根柱子，与分时图保持同频 */
  liveQuote?: MaybeRef<LiveKlineQuote | null | undefined>;
  /** 历史模拟交易记录（日 K 开启买卖点标注时在主图绘制 B/S 标记） */
  strategyTrades?: MaybeRef<StrategyTradeRecord[] | undefined>;
  /** 当前实时策略信号（用于在日 K 主图叠加参考止损/关键价虚线） */
  liveSignal?: MaybeRef<LiveSignal | null | undefined>;
  /** 可选持仓成本价（在日 K 主图叠加参考成本虚线） */
  positionCost?: MaybeRef<number | null | undefined>;
  /** 是否显示日 K 买卖点标注 */
  showSignals?: MaybeRef<boolean | undefined>;
  /** 日 K 主加载条数（未传时走数据源默认 200 根，策略工作台传 750 覆盖近 2.5 年） */
  dailyCount?: MaybeRef<number | undefined>;
  /** 仅主加载完成时触发。向前翻页时保留用户所在位置。 */
  onDataLoaded?: () => void;
  /** 日 K 模式下双击 K 线柱时回调，用于打开该交易日的历史分时图 */
  onSelectDailyBar?: (sel: DailyBarSelection) => void;
}) {
  const settings = useSettingsStore();
  const { chart, loading, error, currentPeriod, themeColors, volIndicatorConfig, periodToKlinecharts, syncPrecision: syncPrecisionCore, initChartCore, disposeChart: disposeChartCore, reapplyStyles } = useChartCore(options);

  let abortController: AbortController | null = null;
  let refreshTimer: ReturnType<typeof setInterval> | null = null;
  let pendingLoadPromise: Promise<void> | null = null;
  let pendingForwardPromise: Promise<KCLineData[]> | null = null;
  let pendingForwardEpoch = -1;

  /**
   * 数据代次：每次 `loadData` 自增，异步请求回来时对不上就整批丢掉。
   *
   * 图表实例与 `allData` 都是跨标的复用的。切股时，上一只股票的 forward /
   * 增量请求可能还在路上：它回来后会往 `allData` 里 prepend 旧标的的历史，
   * 再通过旧 loader 的 callback 把同一段数据 prepend 进图表 —— 症状是切换后
   * 多出一段本不属于该股的历史（例如新标的 2010 年上市，图上却从 2000 年
   * 开始）。abortController 只覆盖主请求，覆盖不到 forward/增量，所以这里
   * 再加一道代次闸门。
   */
  let dataEpoch = 0;
  /**
   * 上一次 `loadData` 的目标（code:market:period）。
   * 换股/换周期时先停掉旧的增量定时器；同一目标的周期重载（新浪每轮全量拉）
   * 不能停，否则一次失败会把自动刷新永久关掉。
   */
  let lastLoadKey = '';

  // 累积全部已加载的 K 线数据（初始 + 历次懒加载），按时间升序
  const allData = ref<KCLineData[]>([]);
  // 标记是否还有更多历史数据可加载
  const hasMoreForward = ref(true);

  /** subscribeBar 回调引用，增量推送数据到图表避免全量重绘导致的抖动 */
  let barSubscriber: ((bar: KCLineData) => void) | null = null;

  // ---- 日 K 双击/双击触控选日（查看历史单日分时） ----

  let hoveredBarIndex: number | null = null;
  let hoveredTimestamp: number | null = null;
  const hoveredDay = ref<DailyBarItem | null>(null);
  let crosshairSubscribed = false;
  let rangeSubscribed = false;
  let lastFocusTimestamp: number | null = null;
  const visibleBarCount = ref(56);
  const viewModified = ref(false);
  let defaultBarSpace = 0;
  let defaultVisibleCount = 56;
  let userInteractedView = false;
  let suppressViewTrackUntil = 0;
  let dblclickEl: HTMLElement | null = null;
  let touchDownX = 0;
  let touchDownY = 0;
  let touchDownActive = false;
  let lastTapTime = 0;
  let lastTapX = 0;
  let lastTapY = 0;

  function buildHistoryDays(list: KCLineData[]): DailyBarItem[] {
    return list.map((b, i) => ({
      date: formatBeijingDate(b.timestamp),
      prevClose: i > 0 ? list[i - 1].close : undefined,
      open: b.open,
      high: b.high,
      low: b.low,
      close: b.close,
      volume: b.volume ?? 0,
    }));
  }

  function toDailyBarItem(list: KCLineData[], idx: number): DailyBarItem | null {
    if (idx < 0 || idx >= list.length) return null;
    const b = list[idx];
    return {
      date: formatBeijingDate(b.timestamp),
      prevClose: idx > 0 ? list[idx - 1].close : undefined,
      open: b.open,
      high: b.high,
      low: b.low,
      close: b.close,
      volume: b.volume ?? 0,
    };
  }

  /**
   * 通过 klinecharts 的 `convertFromPixel` 将蜡烛窗格横坐标 `x` 映射为 K 线索引/时间戳。
   * klinecharts v10 的 `onCrosshairChange` 回调只传原始 `{ x, y, paneId }`，并不含
   * `dataIndex` / `kLineData` / `timestamp`，必须借此换算才能定位到具体日期。
   */
  function resolvePointFromPixelX(x: number): { dataIndex: number | null; timestamp: number | null } {
    if (!chart.value || !Number.isFinite(x)) {
      return { dataIndex: null, timestamp: null };
    }
    const raw = (chart.value as unknown as {
      convertFromPixel?: (
        coord: { x: number; y?: number },
        filter?: { paneId?: string },
      ) => { dataIndex?: number; timestamp?: number } | Array<{ dataIndex?: number; timestamp?: number }>;
    }).convertFromPixel?.({ x }, { paneId: 'candle_pane' });
    const pt = Array.isArray(raw) ? raw[0] : raw;
    if (!pt || typeof pt !== 'object') {
      return { dataIndex: null, timestamp: null };
    }
    const dataIndex = typeof pt.dataIndex === 'number' && Number.isFinite(pt.dataIndex)
      ? pt.dataIndex
      : null;
    const timestamp = typeof pt.timestamp === 'number' && Number.isFinite(pt.timestamp)
      ? pt.timestamp
      : null;
    return { dataIndex, timestamp };
  }

  function resolveIndexFromClientX(clientX: number): number {
    const list = allData.value;
    if (list.length === 0 || !chart.value) return -1;
    const candleDom = (chart.value as unknown as {
      getDom?: (paneId?: string, position?: string) => HTMLElement | null;
    }).getDom?.('candle_pane', 'main') ?? options.chartRef.value;
    if (!candleDom) return -1;
    const rect = candleDom.getBoundingClientRect();
    if (rect.width <= 0 || clientX < rect.left || clientX > rect.right) {
      return -1;
    }
    const localX = clientX - rect.left;
    const pt = resolvePointFromPixelX(localX);
    if (pt.timestamp !== null) {
      const byTs = list.findIndex((b) => b.timestamp === pt.timestamp);
      if (byTs >= 0) return byTs;
    }
    if (pt.dataIndex !== null && pt.dataIndex >= 0 && pt.dataIndex < list.length) {
      return pt.dataIndex;
    }
    return -1;
  }

  function syncHoveredDay() {
    if (currentPeriod.value !== 'daily') {
      hoveredDay.value = null;
      return;
    }
    const idx = resolveHoveredBarIndex();
    if (idx >= 0) {
      hoveredDay.value = toDailyBarItem(allData.value, idx);
    } else if (allData.value.length > 0) {
      hoveredDay.value = toDailyBarItem(allData.value, allData.value.length - 1);
    } else {
      hoveredDay.value = null;
    }
  }

  function syncCrosshairFocusOverlay(idx: number) {
    if (!chart.value) return;
    const ch = chart.value as unknown as {
      removeOverlay?: (filter?: { groupId?: string }) => boolean;
      createOverlay?: (value: unknown) => unknown;
    };
    const bar = idx >= 0 && idx < allData.value.length ? allData.value[idx] : null;
    const ts = bar?.timestamp ?? null;
    if (ts === lastFocusTimestamp) return;
    lastFocusTimestamp = ts;
    ch.removeOverlay?.({ groupId: CROSSHAIR_FOCUS_OVERLAY_GROUP });
    if (!bar || !ch.createOverlay) return;
    ensureStrategyOverlaysRegistered();
    const colors = themeColors();
    const prev = idx > 0 ? allData.value[idx - 1] : null;
    const isUp = bar.close > bar.open || (bar.close === bar.open && (prev ? bar.close >= prev.close : true));
    ch.createOverlay([
      {
        name: 'quantCrosshairFocus',
        groupId: CROSSHAIR_FOCUS_OVERLAY_GROUP,
        paneId: 'candle_pane',
        lock: true,
        points: [{ timestamp: bar.timestamp, value: bar.close }],
        extendData: {
          dotColor: isUp ? colors.up : colors.down,
          colFill: hexToRgba(colors.lineColor, settings.theme === 'dark' ? 0.08 : 0.065),
          ringColor: settings.theme === 'dark' ? '#161b22' : '#ffffff',
        } satisfies CrosshairFocusExt,
      },
    ]);
  }

  function handleChartMouseLeave() {
    hoveredBarIndex = null;
    hoveredTimestamp = null;
    syncCrosshairFocusOverlay(-1);
    syncHoveredDay();
  }

  function readCurrentBarSpace(): number {
    if (!chart.value) return 0;
    const raw = (chart.value as unknown as {
      getBarSpace?: () => { bar?: number } | number;
    }).getBarSpace?.();
    if (typeof raw === 'number' && Number.isFinite(raw) && raw > 0) return raw;
    if (raw && typeof raw === 'object' && typeof raw.bar === 'number' && Number.isFinite(raw.bar) && raw.bar > 0) {
      return raw.bar;
    }
    return 0;
  }

  function updateVisibleViewState() {
    if (!chart.value || options.review || allData.value.length === 0) {
      viewModified.value = false;
      userInteractedView = false;
      return;
    }
    const ch = chart.value as unknown as {
      getVisibleRange?: () => { from: number; to: number; realFrom?: number; realTo?: number };
    };
    const range = ch.getVisibleRange?.();
    if (!range || !Number.isFinite(range.from) || !Number.isFinite(range.to) || range.to <= range.from) {
      return;
    }
    const count = Math.max(1, Math.round(range.to - range.from));
    visibleBarCount.value = count;
    if (!userInteractedView || Date.now() < suppressViewTrackUntil) {
      viewModified.value = false;
      return;
    }
    const pannedLeft = range.to < allData.value.length - 2;
    const curSpace = readCurrentBarSpace();
    const zoomed =
      defaultBarSpace > 0 &&
      curSpace > 0 &&
      Math.abs(curSpace - defaultBarSpace) / defaultBarSpace > 0.03;
    const modified = pannedLeft || zoomed;
    viewModified.value = modified;
    if (!modified) {
      userInteractedView = false;
    }
  }

  function handleUserViewInteraction() {
    if (!chart.value || loading.value || options.review || allData.value.length === 0) return;
    if (Date.now() < suppressViewTrackUntil) return;
    if (defaultBarSpace <= 0) {
      defaultBarSpace = readCurrentBarSpace();
    }
    userInteractedView = true;
    updateVisibleViewState();
  }

  function zoomBy(scale: number) {
    if (!chart.value) return;
    suppressViewTrackUntil = 0;
    if (defaultBarSpace <= 0) {
      defaultBarSpace = readCurrentBarSpace();
    }
    chart.value.zoomAtCoordinate(scale);
    if (!options.review && allData.value.length > 0) {
      userInteractedView = true;
      updateVisibleViewState();
    }
  }

  function resetView() {
    if (!chart.value) return;
    suppressViewTrackUntil = Date.now() + 340;
    userInteractedView = false;
    viewModified.value = false;
    if (defaultBarSpace > 0) {
      chart.value.setBarSpace(defaultBarSpace);
    }
    scrollToLatest();
    const ch = chart.value as unknown as {
      getVisibleRange?: () => { from: number; to: number };
    };
    const range = ch.getVisibleRange?.();
    if (range && Number.isFinite(range.to - range.from) && range.to > range.from) {
      visibleBarCount.value = Math.max(1, Math.round(range.to - range.from));
    } else {
      visibleBarCount.value = defaultVisibleCount;
    }
  }

  function handleCrosshairChange(data: unknown) {
    const ch = data as {
      x?: number;
      paneId?: string;
      dataIndex?: number;
      realDataIndex?: number;
      kLineData?: KCLineData;
      timestamp?: number;
    } | null | undefined;
    if (!ch || ch.paneId === '') {
      hoveredBarIndex = null;
      hoveredTimestamp = null;
      syncCrosshairFocusOverlay(-1);
      syncHoveredDay();
      return;
    }

    if (typeof ch.dataIndex === 'number' && ch.dataIndex >= 0) {
      hoveredBarIndex = ch.dataIndex;
      hoveredTimestamp = ch.kLineData?.timestamp ?? ch.timestamp ?? null;
    } else if (typeof ch.realDataIndex === 'number' && ch.realDataIndex >= 0) {
      hoveredBarIndex = ch.realDataIndex;
      hoveredTimestamp = ch.kLineData?.timestamp ?? ch.timestamp ?? null;
    } else if (typeof ch.kLineData?.timestamp === 'number' || typeof ch.timestamp === 'number') {
      hoveredBarIndex = null;
      hoveredTimestamp = ch.kLineData?.timestamp ?? ch.timestamp ?? null;
    } else if (typeof ch.x === 'number') {
      const pt = resolvePointFromPixelX(ch.x);
      hoveredBarIndex = pt.dataIndex !== null && pt.dataIndex >= 0 ? pt.dataIndex : null;
      hoveredTimestamp = pt.timestamp;
    } else {
      hoveredBarIndex = null;
      hoveredTimestamp = null;
    }
    syncCrosshairFocusOverlay(resolveHoveredBarIndex());
    syncHoveredDay();
  }

  function resolveHoveredBarIndex(): number {
    const list = allData.value;
    if (list.length === 0) return -1;
    if (hoveredTimestamp !== null) {
      const byTs = list.findIndex((b) => b.timestamp === hoveredTimestamp);
      if (byTs >= 0) return byTs;
    }
    if (hoveredBarIndex !== null && hoveredBarIndex >= 0 && hoveredBarIndex < list.length) {
      return hoveredBarIndex;
    }
    return -1;
  }

  function selectionByIndex(idx: number): DailyBarSelection | null {
    const list = allData.value;
    if (currentPeriod.value !== 'daily' || idx < 0 || idx >= list.length) return null;
    const historyDays = buildHistoryDays(list);
    return { ...historyDays[idx], historyDays };
  }

  function emitSelectionByIndex(idx: number) {
    const day = selectionByIndex(idx);
    if (day) options.onSelectDailyBar?.(day);
  }

  /** 等待主加载完成并在目标日期早于已加载最早日 K 时自动前向翻页补齐历史数据。 */
  async function ensureDateLoaded(targetDate: string): Promise<boolean> {
    while (pendingLoadPromise) {
      const p = pendingLoadPromise;
      await p;
      if (pendingLoadPromise === p) break;
    }
    if (!chart.value || currentPeriod.value !== 'daily') return false;
    const epoch = dataEpoch;
    if (allData.value.some((b) => formatBeijingDate(b.timestamp) === targetDate)) {
      return true;
    }

    let prependedAny = false;
    if (hasMoreForward.value && allData.value.length > 0) {
      const earliestDate = formatBeijingDate(allData.value[0].timestamp);
      if (targetDate >= earliestDate) {
        return false;
      }
      const targetMs = new Date(`${targetDate}T00:00:00+08:00`).getTime();
      const targetTs = Number.isFinite(targetMs) ? targetMs : new Date(targetDate).getTime();
      for (let page = 0; page < 6; page++) {
        if (!hasMoreForward.value || allData.value.length === 0) break;
        const curEarliest = allData.value[0];
        if (targetDate >= formatBeijingDate(curEarliest.timestamp)) break;
        const diffDays = Math.max(1, Math.ceil((curEarliest.timestamp - targetTs) / 86_400_000));
        const reqCount = Math.min(800, Math.max(200, Math.ceil(diffDays * 0.72) + 80));
        const added = await loadMoreHistory(reqCount);
        if (epoch !== dataEpoch || !chart.value || currentPeriod.value !== 'daily') {
          return false;
        }
        if (added.length === 0) break;
        prependedAny = true;
        if (allData.value.some((b) => formatBeijingDate(b.timestamp) === targetDate)) {
          break;
        }
      }
    }

    if (prependedAny && chart.value && epoch === dataEpoch && currentPeriod.value === 'daily') {
      const ch = chart.value as unknown as { resetData?: () => void };
      if (typeof ch.resetData === 'function') {
        ch.resetData();
      } else {
        chart.value.setDataLoader(dataLoader);
      }
      syncPrecisionCore(allData.value);
      syncStrategyOverlays();
      syncPositionCostOverlay(true);
    }

    return allData.value.some((b) => formatBeijingDate(b.timestamp) === targetDate);
  }

  // 分时按钮先取得日线快照，由调用方核对当前交易，避免切换期间打开旧日期。
  async function getDailyBar(date: string): Promise<DailyBarSelection | null> {
    const epoch = dataEpoch;
    if (!await ensureDateLoaded(date) || epoch !== dataEpoch) return null;
    return selectionByIndex(allData.value.findIndex((b) => formatBeijingDate(b.timestamp) === date));
  }

  async function selectDailyBar(date?: string): Promise<boolean> {
    if (date) {
      const day = await getDailyBar(date);
      if (day) options.onSelectDailyBar?.(day);
      return !!day;
    }
    if (pendingLoadPromise) await pendingLoadPromise;
    if (currentPeriod.value !== 'daily') return false;
    const list = allData.value;
    if (list.length === 0) return false;
    const idx = resolveHoveredBarIndex();
    emitSelectionByIndex(idx >= 0 ? idx : list.length - 1);
    return true;
  }

  let focusRequest = 0;
  let showLatestMa = false;

  /**
   * 将日 K 视图平滑居中滚动到指定日期（或一笔交易的起止中点），
   * 避免 klinecharts 默认的 `scrollToTimestamp` 把目标 K 线贴在最右侧边缘。
   */
  async function scrollToDate(date: string, endDate?: string): Promise<boolean> {
    const request = ++focusRequest;
    showLatestMa = false;
    if (pendingLoadPromise) {
      await pendingLoadPromise;
    }
    if (!chart.value || currentPeriod.value !== 'daily') return false;
    const epoch = dataEpoch;
    await ensureDateLoaded(date);
    if (request !== focusRequest || epoch !== dataEpoch || !chart.value || currentPeriod.value !== 'daily') return false;

    const ch = chart.value as unknown as {
      getDataList?: () => KCLineData[];
      getVisibleRange?: () => { from: number; to: number };
      getBarSpace?: () => { bar: number };
      getSize?: (paneId?: string, pos?: string) => { width: number } | null;
      scrollToDataIndex?: (index: number, animationDuration?: number) => void;
      scrollToTimestamp?: (timestamp: number, animationDuration?: number) => void;
    };
    const fromChart = ch.getDataList?.();
    const list =
      fromChart &&
      fromChart.length > 0 &&
      fromChart.some((b) => formatBeijingDate(b.timestamp) === date)
        ? fromChart
        : allData.value;
    if (!list || list.length === 0) return false;

    const startIdx = list.findIndex((b) => formatBeijingDate(b.timestamp) === date);
    if (startIdx < 0) return false;

    const endIdx = endDate
      ? list.findIndex((b) => formatBeijingDate(b.timestamp) === endDate)
      : -1;
    if (options.review && endDate && endIdx < 0) return false;
    const centerIdx = endIdx >= 0 ? Math.round((startIdx + endIdx) / 2) : startIdx;

    // 计算当前视口可见 K 线根数的一半：scrollToDataIndex 会把传入索引放到视口最右侧，
    // 所以传入 centerIdx + halfSpan 恰好把目标交易居中显示。
    let visibleBars = 0;
    const range = ch.getVisibleRange?.();
    if (range && Number.isFinite(range.to - range.from) && range.to > range.from) {
      visibleBars = range.to - range.from;
    } else {
      const barSpace = ch.getBarSpace?.()?.bar ?? 0;
      const paneWidth = ch.getSize?.('candle_pane', 'main')?.width ?? 0;
      if (barSpace > 0 && paneWidth > 0) {
        visibleBars = paneWidth / barSpace;
      }
    }
    // 回测只看一笔。按交易跨度给两侧留出行情，快速连点时不叠加滚动动画。
    if (options.review) {
      const width = ch.getSize?.('candle_pane', 'main')?.width ?? 0;
      if (width > 0) {
        const count = Math.max(32, Math.min(64, Math.round(width / 11)), endIdx - startIdx + 12);
        chart.value.setBarSpace(width / count);
        visibleBars = width / chart.value.getBarSpace().bar;
      }
    }
    const halfSpan = visibleBars > 2 ? Math.floor(visibleBars / 2) : 25;
    const rightEdgeIdx = Math.min(list.length - 1 + (options.review ? 2 : 0), centerIdx + halfSpan);
    const duration = options.review ? 0 : 240;

    if (typeof ch.scrollToDataIndex === 'function') {
      ch.scrollToDataIndex(rightEdgeIdx, duration);
    } else {
      ch.scrollToTimestamp?.(list[Math.min(rightEdgeIdx, list.length - 1)].timestamp, duration);
    }
    if (!options.review && rightEdgeIdx < list.length - 2) {
      suppressViewTrackUntil = 0;
      userInteractedView = true;
      viewModified.value = true;
    }
    return true;
  }

  /** 将 K 线视图平滑复位到最新交易日（右端实时位置）。 */
  function scrollToLatest() {
    focusRequest++;
    showLatestMa = true;
    if (!chart.value) return;
    suppressViewTrackUntil = Date.now() + 340;
    const ch = chart.value as unknown as {
      scrollToRealTime?: (animationDuration?: number) => void;
      scrollToDataIndex?: (index: number, animationDuration?: number) => void;
    };
    const duration = options.review ? 0 : 240;
    if (typeof ch.scrollToRealTime === 'function') {
      ch.scrollToRealTime(duration);
    } else if (allData.value.length > 0) {
      ch.scrollToDataIndex?.(allData.value.length - 1, duration);
    }
    const curSpace = readCurrentBarSpace();
    const stillZoomed =
      defaultBarSpace > 0 &&
      curSpace > 0 &&
      Math.abs(curSpace - defaultBarSpace) / defaultBarSpace > 0.03;
    if (!stillZoomed) {
      userInteractedView = false;
      viewModified.value = false;
    }
  }

  function handleChartDblClick(e: MouseEvent) {
    if (!options.onSelectDailyBar) return;
    if (currentPeriod.value !== 'daily') return;
    const byPixel = resolveIndexFromClientX(e.clientX);
    const idx = byPixel >= 0 ? byPixel : resolveHoveredBarIndex();
    emitSelectionByIndex(idx);
  }

  function updateHoveredIndexFromClientX(clientX: number): number {
    const byPixel = resolveIndexFromClientX(clientX);
    if (byPixel >= 0) {
      hoveredBarIndex = byPixel;
      hoveredTimestamp = allData.value[byPixel]?.timestamp ?? null;
      syncHoveredDay();
    }
    return byPixel;
  }

  function handleChartTouchStart(e: TouchEvent) {
    if (currentPeriod.value !== 'daily') {
      touchDownActive = false;
      return;
    }
    const touch = e.touches?.[0];
    if (!touch || e.touches.length !== 1) {
      touchDownActive = false;
      return;
    }
    touchDownActive = true;
    touchDownX = touch.clientX;
    touchDownY = touch.clientY;
    updateHoveredIndexFromClientX(touch.clientX);
  }

  function handleChartTouchEnd(e: TouchEvent) {
    if (currentPeriod.value !== 'daily') return;
    const touch = e.changedTouches?.[0];
    if (!touch || e.touches.length > 0) return;
    const isTap =
      !touchDownActive ||
      Math.abs(touch.clientX - touchDownX) + Math.abs(touch.clientY - touchDownY) <= 18;
    touchDownActive = false;
    if (!isTap) return;

    const byPixel = updateHoveredIndexFromClientX(touch.clientX);
    if (!options.onSelectDailyBar) return;

    const now = Date.now();
    const dx = Math.abs(touch.clientX - lastTapX);
    const dy = Math.abs(touch.clientY - lastTapY);
    if (now - lastTapTime <= 320 && dx + dy <= 28) {
      lastTapTime = 0;
      const idx = byPixel >= 0 ? byPixel : resolveHoveredBarIndex();
      emitSelectionByIndex(idx);
    } else {
      lastTapTime = now;
      lastTapX = touch.clientX;
      lastTapY = touch.clientY;
    }
  }

  function attachDailySelectListeners() {
    if (chart.value && !crosshairSubscribed) {
      chart.value.subscribeAction('onCrosshairChange', handleCrosshairChange);
      crosshairSubscribed = true;
    }
    if (chart.value && !rangeSubscribed) {
      chart.value.subscribeAction('onVisibleRangeChange', updateVisibleViewState);
      chart.value.subscribeAction('onZoom', handleUserViewInteraction);
      chart.value.subscribeAction('onScroll', handleUserViewInteraction);
      rangeSubscribed = true;
    }
    const el = options.chartRef.value;
    if (el && dblclickEl !== el) {
      dblclickEl?.removeEventListener('dblclick', handleChartDblClick);
      dblclickEl?.removeEventListener('touchstart', handleChartTouchStart);
      dblclickEl?.removeEventListener('touchend', handleChartTouchEnd);
      dblclickEl?.removeEventListener('mouseleave', handleChartMouseLeave);
      el.addEventListener('dblclick', handleChartDblClick);
      el.addEventListener('touchstart', handleChartTouchStart, { passive: true });
      el.addEventListener('touchend', handleChartTouchEnd, { passive: true });
      el.addEventListener('mouseleave', handleChartMouseLeave);
      dblclickEl = el;
    }
  }

  function detachDailySelectListeners() {
    if (crosshairSubscribed && chart.value) {
      chart.value.unsubscribeAction('onCrosshairChange', handleCrosshairChange);
      crosshairSubscribed = false;
    }
    if (rangeSubscribed && chart.value) {
      chart.value.unsubscribeAction('onVisibleRangeChange', updateVisibleViewState);
      chart.value.unsubscribeAction('onZoom', handleUserViewInteraction);
      chart.value.unsubscribeAction('onScroll', handleUserViewInteraction);
      rangeSubscribed = false;
    }
    if (dblclickEl) {
      dblclickEl.removeEventListener('dblclick', handleChartDblClick);
      dblclickEl.removeEventListener('touchstart', handleChartTouchStart);
      dblclickEl.removeEventListener('touchend', handleChartTouchEnd);
      dblclickEl.removeEventListener('mouseleave', handleChartMouseLeave);
      dblclickEl = null;
    }
    lastFocusTimestamp = null;
    hoveredBarIndex = null;
    hoveredTimestamp = null;
    hoveredDay.value = null;
    touchDownActive = false;
    lastTapTime = 0;
  }

  // ---- 日期格式化 ----

  function formatDate(ts: number): string {
    const d = new Date(ts);
    const y = d.getFullYear();
    const m = String(d.getMonth() + 1).padStart(2, '0');
    const day = String(d.getDate()).padStart(2, '0');
    return `${y}-${m}-${day}`;
  }

  // ---- 数据映射 ----

  function mapKLineToChart(data: KLineData[]): KCLineData[] {
    return data.map((d) => {
      const ts = new Date(d.date).getTime();
      return {
        timestamp: isNaN(ts) ? 0 : ts,
        open: d.open,
        high: d.high,
        low: d.low,
        close: d.close,
        volume: d.volume,
      };
    });
  }

  // ---- 懒加载历史数据 ----

  function loadMoreHistory(countOverride?: number): Promise<KCLineData[]> {
    const epoch = dataEpoch;
    if (!hasMoreForward.value) return Promise.resolve([]);
    if (pendingForwardPromise && pendingForwardEpoch === epoch) {
      return pendingForwardPromise;
    }
    if (loading.value) return Promise.resolve([]);
    // 分钟 K 不做前向加载：腾讯 mkline 不按 end_date 翻页，传了也返回最近一段，
    // 前向结果会与已有数据整段重叠；再 prepend 进图表就是两端重复的 K 线。
    if (minuteKSpan(currentPeriod.value) !== null) {
      hasMoreForward.value = false;
      return Promise.resolve([]);
    }
    const rawCount = typeof countOverride === 'number' && Number.isFinite(countOverride)
      ? Math.round(countOverride)
      : 200;
    const count = Math.min(800, Math.max(200, rawCount));

    loading.value = true;
    let task: Promise<KCLineData[]> | null = null;
    task = (async () => {
      try {
        const earliest = allData.value[0];
        const endDate = earliest ? formatDate(earliest.timestamp - 86_400_000) : undefined;
        const data = await invoke<KLineData[]>('get_kline', {
          code: unref(options.code),
          market: unref(options.market),
          period: currentPeriod.value,
          endDate,
          count,
        });
        // 切股/切周期后旧请求才回来：直接丢弃，既不改 allData，也不把翻页结果
        // 交回给旧 loader 的 callback（否则会 prepend 到新标的的图上）。
        if (epoch !== dataEpoch) return [];
        const newBars = mapKLineToChart(data);
        let uniqueBars: KCLineData[] = [];
        if (newBars.length > 0) {
          const existing = new Set(allData.value.map((d) => d.timestamp));
          uniqueBars = newBars.filter((d) => !existing.has(d.timestamp));
          if (uniqueBars.length > 0) {
            allData.value = [
              ...uniqueBars.sort((a, b) => a.timestamp - b.timestamp),
              ...allData.value,
            ];
          }
        }
        klineData.value = allData.value;
        hasMoreForward.value = uniqueBars.length > 0 && newBars.length >= 100;
        // 只把去重后的 bar 交给图表：forward 是 prepend，重复项会直接叠进图里。
        return uniqueBars;
      } catch (e) {
        console.error('[useChart] forward load failed:', e);
        return [];
      } finally {
        // 旧代次的请求不能把新代次的 loading / pending 清掉
        if (epoch === dataEpoch) loading.value = false;
        if (task && pendingForwardPromise === task) {
          pendingForwardPromise = null;
          pendingForwardEpoch = -1;
        }
      }
    })();

    pendingForwardPromise = task;
    pendingForwardEpoch = epoch;
    return task;
  }

  // ---- 数据加载器 ----

  const klineData = ref<KCLineData[]>([]);

  let lastCostOverlaySig = '';

  /**
   * 同步 K 线主图上的「持仓成本线」：
   * - 与 `showSignals` 策略开关完全解耦，在日/周/月/分钟所有 K 线周期常驻；
   * - 采用独立琥珀橙强调色与 `[6, 3]` 虚线，并在胶囊中实时展示盈亏百分比；
   * - 滚出可视纵轴区间时自动贴顶/贴底展示 `↑`/`↓` 提示。
   */
  function syncPositionCostOverlay(force = false) {
    if (!chart.value) return;
    const ch = chart.value as unknown as {
      removeOverlay?: (filter?: { groupId?: string }) => boolean;
      createOverlay?: (value: unknown) => unknown;
    };

    const posCost = unref(options.positionCost);
    const list = allData.value;
    if (
      posCost == null ||
      !Number.isFinite(posCost) ||
      posCost <= 0 ||
      list.length === 0 ||
      !ch.createOverlay
    ) {
      if (lastCostOverlaySig !== '' || force) {
        ch.removeOverlay?.({ groupId: POSITION_COST_OVERLAY_GROUP });
        lastCostOverlaySig = '';
      }
      return;
    }

    ensureStrategyOverlaysRegistered();
    const precision = chart.value.getSymbol()?.pricePrecision ?? 2;
    const livePrice = unref(options.liveQuote)?.price;
    const latestPrice =
      typeof livePrice === 'number' && Number.isFinite(livePrice) && livePrice > 0
        ? livePrice
        : list[list.length - 1]?.close ?? null;
    const anchorBar = list[Math.max(0, list.length - 30)];
    const label = formatCostLevelLabel(posCost, latestPrice, precision);
    const color = costLineColor(settings.theme);
    const tagBg = settings.theme === 'dark' ? 'rgba(22, 27, 34, 0.88)' : 'rgba(255, 255, 255, 0.92)';
    const sig = `${currentPeriod.value}|${anchorBar.timestamp}|${label}|${color}`;

    if (!force && sig === lastCostOverlaySig) return;
    lastCostOverlaySig = sig;

    ch.removeOverlay?.({ groupId: POSITION_COST_OVERLAY_GROUP });
    ch.createOverlay([
      {
        name: 'quantPriceLevel',
        groupId: POSITION_COST_OVERLAY_GROUP,
        paneId: 'candle_pane',
        lock: true,
        points: [{ timestamp: anchorBar.timestamp, value: posCost }],
        extendData: {
          label,
          color,
          xOffset: 6,
          emphasized: true,
          pinOutOfRange: true,
          tagBg,
          axisPriceText: posCost.toFixed(precision),
        } satisfies PriceLevelExt,
      },
    ]);
  }

  /**
   * 日线实时参考位独立于历史 B/S 开关。
   * （持仓成本线由 `syncPositionCostOverlay` 独立维护，不受此开关与周期限制。）
   */
  function syncStrategyOverlays() {
    if (!chart.value) return;
    const ch = chart.value as unknown as {
      removeOverlay?: (filter?: { groupId?: string }) => boolean;
      createOverlay?: (value: unknown) => unknown;
    };
    ch.removeOverlay?.({ groupId: STRATEGY_OVERLAY_GROUP });

    if (currentPeriod.value !== 'daily') return;
    const list = allData.value;
    if (list.length === 0 || !ch.createOverlay) return;

    ensureStrategyOverlaysRegistered();
    const colors = themeColors();

    const overlays: unknown[] = [];
    if (unref(options.showSignals)) {
      const dateToBar = new Map<string, { bar: KCLineData; idx: number }>();
      for (let i = 0; i < list.length; i++) {
        dateToBar.set(formatBeijingDate(list[i].timestamp), { bar: list[i], idx: i });
      }

      const trades = unref(options.strategyTrades) ?? [];
      let lastBuyIdx = -99;
      let lastSellIdx = -99;

      for (const t of trades) {
        const entry = dateToBar.get(t.entry_date);
        const exit = dateToBar.get(t.exit_date);
        if (options.review && entry && exit) {
          overlays.push({
            name: 'quantTradeSpan', groupId: STRATEGY_OVERLAY_GROUP, paneId: 'candle_pane', lock: true,
            points: [entry, exit].map(({ bar }) => ({ timestamp: bar.timestamp, value: bar.close })),
            extendData: { fill: hexToRgba(colors.lineColor, 0.06) },
          });
        }
        if (entry) {
          const stagger = entry.idx - lastBuyIdx <= 3 ? 1 : 0;
          lastBuyIdx = entry.idx;
          overlays.push({
            name: 'quantSignalMarker',
            groupId: STRATEGY_OVERLAY_GROUP,
            paneId: 'candle_pane',
            lock: true,
            points: [{ timestamp: entry.bar.timestamp, value: entry.bar.low }],
            extendData: {
              side: 'buy',
              label: 'B',
              color: colors.up,
              textColor: '#ffffff',
              stagger,
            } satisfies SignalMarkerExt,
          });
        }

        if (exit) {
          const stagger = exit.idx - lastSellIdx <= 3 ? 1 : 0;
          lastSellIdx = exit.idx;
          const retSign = t.return_pct >= 0 ? '+' : '';
          overlays.push({
            name: 'quantSignalMarker',
            groupId: STRATEGY_OVERLAY_GROUP,
            paneId: 'candle_pane',
            lock: true,
            points: [{ timestamp: exit.bar.timestamp, value: exit.bar.high }],
            extendData: {
              side: 'sell',
              review: options.review,
              label: options.review ? 'S' : `S ${retSign}${t.return_pct.toFixed(1)}%`,
              color: !options.review && t.return_pct >= 0 ? colors.lineColor : colors.down,
              textColor: '#ffffff',
              stagger,
            } satisfies SignalMarkerExt,
          });
        }
      }
    }

    // 关键位 / 失效位水平虚线（锚定在最近约 30 根 K 线右侧；与持仓成本价贴近时自动向右错开胶囊）
    const anchorBar = list[Math.max(0, list.length - 30)];
    const sig = unref(options.liveSignal);
    const posCost = unref(options.positionCost);
    const precision = chart.value.getSymbol()?.pricePrecision ?? 2;

    const placedPrices: number[] = [];
    if (typeof posCost === 'number' && Number.isFinite(posCost) && posCost > 0) {
      placedPrices.push(posCost);
    }

    const tagBg = settings.theme === 'dark' ? 'rgba(22, 27, 34, 0.88)' : 'rgba(255, 255, 255, 0.92)';
    const addLevel = (price: number | null | undefined, label: string, color: string) => {
      if (price == null || !Number.isFinite(price) || price <= 0) return;
      const xOffset = resolvePriceLevelTagX(price, placedPrices, { closeRatio: 0.09, stepPx: 122 });
      placedPrices.push(price);
      overlays.push({
        name: 'quantPriceLevel',
        groupId: STRATEGY_OVERLAY_GROUP,
        paneId: 'candle_pane',
        lock: true,
        points: [{ timestamp: anchorBar.timestamp, value: price }],
        extendData: {
          label: `${label} ${price.toFixed(precision)}`,
          color,
          xOffset,
          tagBg,
        } satisfies PriceLevelExt,
      });
    };

    if (sig && (sig.has_position || isFocusSignal(sig))) {
      const stop = sig.invalidation_price ?? sig.stop_loss_price;
      addLevel(stop, sig.has_position ? '止损' : '失效', colors.down);
      const key = sig.key_level_price;
      if (key != null && (stop == null || Math.abs(key - stop) > 1e-4)) {
        addLevel(key, sig.key_level_label ?? '关键位', colors.lineColor);
      }
    }

    if (overlays.length > 0) {
      ch.createOverlay(overlays);
    }
  }

  const dataLoader: DataLoader = {
    getBars: async (params) => {
      if (params.type === 'init') {
        params.callback(allData.value, {
          forward: hasMoreForward.value,
          backward: false,
        });
        syncStrategyOverlays();
        syncPositionCostOverlay(true);
      } else if (params.type === 'forward') {
        const epoch = dataEpoch;
        if (!hasMoreForward.value) {
          params.callback([], { forward: false, backward: false });
          return;
        }
        const newBars = await loadMoreHistory();
        // 请求属于旧标的：连 callback 都不能调 —— 它会 prepend 到当前图表。
        // 旧图表实例的 _loading 会被切股时的 setSymbol/setDataLoader 重置，不用收尾。
        if (epoch !== dataEpoch) return;
        params.callback(newBars, {
          forward: hasMoreForward.value,
          backward: false,
        });
        syncStrategyOverlays();
        syncPositionCostOverlay();
      } else {
        params.callback([], {
          forward: hasMoreForward.value,
          backward: false,
        });
      }
    },
    subscribeBar: ({ callback }) => {
      barSubscriber = callback;
    },
    unsubscribeBar: () => {
      barSubscriber = null;
    },
  };

  // ---- 自动刷新 ----

  function getRefreshInterval(period: PeriodType): number {
    const span = minuteKSpan(period);
    if (span !== null) return span <= 5 ? 8000 : 20000;
    switch (period) {
      case 'daily':  return 30000;
      case 'weekly': return 60000;
      case 'monthly':return 60000;
      default:       return 30000;
    }
  }

  function startAutoRefresh(period: PeriodType) {
    stopAutoRefresh();

    // Sina doesn't support incremental refresh; use old full-reload behavior
    if (settings.activeDatasource === 'sina') {
      const interval = getRefreshInterval(period);
      refreshTimer = setInterval(() => {
        if (!loading.value) {
          loadData(period);
        }
      }, interval);
      return;
    }

    // K-line: incremental refresh
    const interval = getRefreshInterval(period);
    refreshTimer = setInterval(async () => {
      if (loading.value) return;
      const epoch = dataEpoch;
      try {
        const data = await invoke<KLineData[]>('get_kline', {
          code: unref(options.code),
          market: unref(options.market),
          period: period,
          count: 10,
        });
        // 切股/切周期后旧定时器的请求才回来：丢弃，别把旧标的的最新几根
        // 合并进新标的的 allData，更别推给新图表。
        if (epoch !== dataEpoch || period !== currentPeriod.value) return;
        const newBars = mapKLineToChart(data);
        if (newBars.length > 0) {
          const prevLastTs = allData.value.length > 0
            ? allData.value[allData.value.length - 1].timestamp
            : Number.NEGATIVE_INFINITY;
          const map = new Map(allData.value.map((d) => [d.timestamp, d]));
          for (const bar of newBars) {
            map.set(bar.timestamp, bar);
          }
          const sorted = [...map.values()].sort((a, b) => a.timestamp - b.timestamp);
          const liveMerged = mergeLiveQuoteIntoLastBar(sorted, period, unref(options.liveQuote));
          if (liveMerged) {
            sorted[sorted.length - 1] = liveMerged;
          }
          allData.value = sorted;
          klineData.value = allData.value;
          syncHoveredDay();
          if (barSubscriber) {
            const tailBars = sorted.filter((b) => b.timestamp >= prevLastTs);
            for (const bar of tailBars) {
              barSubscriber(bar);
            }
          } else if (chart.value) {
            chart.value.setDataLoader(dataLoader);
          }
          syncPositionCostOverlay();
        }
      } catch (e) {
        console.error('[useChart] incremental update failed:', e);
      }
    }, interval);
  }

  function stopAutoRefresh() {
    if (refreshTimer !== null) {
      clearInterval(refreshTimer);
      refreshTimer = null;
    }
  }

  // ---- 副图指标 ----

  /**
   * 副图高度。klinecharts 的 pane 高度是**固定像素**，主图吃掉剩余空间；
   * 默认 100px 在小视口下会占到图区三分之一以上，喧宾夺主。口径见 utils/paneSize
   * （分时图的成交量副图共用同一份，切周期时高度不跳）。
   */
  function currentSubPaneHeight(): number {
    const height = options.chartRef.value?.clientHeight ?? 0;
    if (options.review && height) return Math.min(72, Math.max(48, Math.round(height * 0.23)));
    return subPaneHeight(height);
  }

  function applySubPaneHeight() {
    if (!chart.value) return;
    chart.value.setPaneOptions({ id: SUB_PANE_ID, height: currentSubPaneHeight() });
    // klinecharts 默认 offsetRightDistance=80px，窄屏手机上会在右侧留出近 1/4 空白；
    // 收紧为 12px（窄屏）/ 24px（宽屏），让最新 K 线贴近右侧纵轴且留 1–2 根呼吸感。
    const totalWidth = options.chartRef.value?.clientWidth ?? 0;
    const isNarrow = totalWidth > 0 && totalWidth < 460;
    const rightOffset = totalWidth > 0 && totalWidth < 500 ? 12 : 24;
    // 设置右侧边距会把可见区重置到最新日，复盘时保留选中交易。
    if (!options.review) chart.value.setOffsetRightDistance(rightOffset);
    // 主图顶部按像素留白，保证最高价蜡烛与高点标注始终落在 OHLC + MA 两行图例下方；
    // 副图顶部同样留出图例行安全区，避免量柱/指标线顶到图例文字。
    chart.value.overrideYAxis({
      paneId: 'candle_pane',
      gap: options.review ? { top: reviewTopGap(totalWidth), bottom: 24 } : { top: isNarrow ? 68 : 52, bottom: 14 },
    });
    chart.value.overrideYAxis({
      paneId: SUB_PANE_ID,
      gap: { top: 20, bottom: 4 },
    });
  }

  /** 图区高度随详情面板/窗口变化时同步副图比例（不监听会一直停留在初始像素值） */
  let paneResizeObserver: ResizeObserver | null = null;

  function observePaneResize() {
    const el = options.chartRef.value;
    if (!el || typeof ResizeObserver === 'undefined' || paneResizeObserver) return;
    paneResizeObserver = new ResizeObserver(() => {
      // 等 klinecharts 自己的 ResizeObserver 先按新高度排完，下一帧再改副图
      requestAnimationFrame(applySubPaneHeight);
    });
    paneResizeObserver.observe(el);
  }

  function syncSubIndicator(name: SubIndicatorType) {
    if (!chart.value) return;
    // v10：createIndicator(value, isStack?)，paneId 须写入 value 内；同一 paneId 且 isStack=false 会替换旧指标。
    // VOL 需带自定义外观（v10 overrideIndicator 仅对已存在指标生效，故在创建时一次性传入）。
    const create = name === 'VOL' ? volIndicatorConfig(SUB_PANE_ID) : { name, paneId: SUB_PANE_ID };
    chart.value.createIndicator(create as any);
    // 切换指标可能重建 pane（回到默认 100px），每次创建后都按当前图高再定一次
    applySubPaneHeight();
  }

  // ---- 主图叠加指标 ----

  /** 主图叠加的指标名集合 — 切换时用于移除另一个 */
  const MAIN_OVERLAY_NAMES: MainOverlayType[] = ['MA', 'BOLL'];

  // 无十字线时图表默认取最新日，复盘则要看当前这笔交易的入场日。
  const entryIndex = computed(() => {
    const date = unref(options.strategyTrades)?.[0]?.entry_date;
    return date ? allData.value.findIndex(bar => formatBeijingDate(bar.timestamp) === date) : -1;
  });
  const reviewMaTooltip: IndicatorCreateTooltipDataSourceCallback<unknown> = ({ chart, indicator, crosshair }) => {
    const index = crosshair.paneId ? crosshair.dataIndex
      : showLatestMa ? indicator.result.length - 1 : entryIndex.value;
    const values = indicator.result[index ?? -1] as Record<string, number> | undefined;
    const colors = chart.getStyles().indicator.lines;
    return {
      name: crosshair.paneId ? '' : showLatestMa ? '最新日' : '入场日',
      calcParamsText: '',
      features: [],
      legends: indicator.figures.map(({ key }, i) => {
        const color = colors[i].color;
        return {
          title: { text: `MA${DAILY_MA_PERIODS[i]} `, color },
          value: { text: values?.[key]?.toFixed(indicator.precision) ?? '--', color },
        };
      }),
    };
  };

  /**
   * 同步主图叠加指标（MA / BOLL）。
   * 二者均为价格类指标（series: 'price'），叠加在蜡烛 pane（candle_pane）上，而非副图窗格。
   * isStack=true 表示叠加，避免替换主图；切换时先移除另一个再确保当前指标存在。
   */
  function syncMainOverlay(name: MainOverlayType) {
    if (!chart.value) return;
    for (const other of MAIN_OVERLAY_NAMES) {
      if (other !== name) {
        chart.value.removeIndicator({ paneId: 'candle_pane', name: other });
      }
    }
    const existing = chart.value.getIndicators({ paneId: 'candle_pane', name });
    if (existing.length === 0) {
      const config = name === 'MA'
        ? {
            name, shortName: '', calcParams: [...DAILY_MA_PERIODS], paneId: 'candle_pane',
            ...(options.review && { createTooltipDataSource: reviewMaTooltip }),
          }
        : { name, paneId: 'candle_pane' };
      chart.value.createIndicator(config, true);
    }
  }

  // ---- 数据加载 ----

  function loadData(period: PeriodType): Promise<void> {
    const loadKey = `${unref(options.code)}:${unref(options.market)}:${period}`;
    if (loadKey !== lastLoadKey) {
      // 换股/换周期：旧定时器必须立刻停。新标的加载失败时 catch 不会走到
      // startAutoRefresh，旧定时器却会用新代码拉数据、推进仍显示旧标的的图表。
      stopAutoRefresh();
      lastLoadKey = loadKey;
    }
    // 先换代号：从这一刻起，旧标的的 forward/增量请求回来都会被丢掉。
    dataEpoch += 1;
    pendingForwardPromise = null;
    pendingForwardEpoch = -1;
    if (abortController) {
      abortController.abort();
    }
    abortController = new AbortController();
    const { signal } = abortController;

    loading.value = true;
    error.value = '';

    // 重置累积数据和分页状态（切换股票/周期时重新开始）
    allData.value = [];
    hasMoreForward.value = true;
    hoveredBarIndex = null;
    hoveredTimestamp = null;
    hoveredDay.value = null;

    let task: Promise<void> | null = null;
    task = (async () => {
      try {
        const code = unref(options.code);
        const market = unref(options.market);
        const data = period === 'daily'
          ? await fetchDailyKlineFresh(
              settings.activeDatasource,
              code,
              market,
              unref(options.dailyCount),
            )
          : await invoke<KLineData[]>('get_kline', {
              code,
              market,
              period: period,
            });
        if (signal.aborted) return;

        if (data.length) {
          const mapped = mapKLineToChart(data).sort((a, b) => a.timestamp - b.timestamp);
          const liveMerged = mergeLiveQuoteIntoLastBar(mapped, period, unref(options.liveQuote));
          if (liveMerged) {
            mapped[mapped.length - 1] = liveMerged;
          }
          allData.value = mapped;
          const isSina = settings.activeDatasource === 'sina';
          // 分钟 K 不做前向加载：mkline 不按 end_date 翻页，见 loadMoreHistory。
          hasMoreForward.value = !isSina && minuteKSpan(period) === null;
          klineData.value = mapped;
          syncHoveredDay();
        } else {
          // 空响应也要清掉上一只股票的数据：syncPrecision 还会读 klineData，
          // 留着旧精度会让新标的（比如 ETF 3 位 vs 股票 2 位）显示错。
          klineData.value = [];
          hasMoreForward.value = false;
          hoveredDay.value = null;
        }

        if (signal.aborted) return;
        if (chart.value) {
          chart.value.setSymbol({ ticker: unref(options.code), name: unref(options.name) || unref(options.code) });
          chart.value.setPeriod(periodToKlinecharts(period));
          chart.value.setDataLoader(dataLoader);
          applySubPaneHeight();
          if (!options.review && allData.value.length > 0) {
            suppressViewTrackUntil = Date.now() + 340;
            userInteractedView = false;
            viewModified.value = false;
            const paneW = (chart.value as unknown as {
              getSize?: (paneId?: string, pos?: string) => { width: number } | null;
            }).getSize?.('candle_pane', 'main')?.width ?? (options.chartRef.value?.clientWidth ? options.chartRef.value.clientWidth - 60 : 0);
            if (paneW > 120) {
              const targetCount = Math.min(allData.value.length, 56);
              const space = Math.max(4, Math.min(18, paneW / Math.max(24, targetCount)));
              chart.value.setBarSpace(space);
              defaultBarSpace = readCurrentBarSpace() || space;
              defaultVisibleCount = Math.round(paneW / defaultBarSpace);
              visibleBarCount.value = defaultVisibleCount;
            } else {
              defaultBarSpace = readCurrentBarSpace();
            }
          } else {
            userInteractedView = false;
            viewModified.value = false;
          }
          syncPrecisionCore(klineData.value);
          syncStrategyOverlays();
          syncPositionCostOverlay(true);
        }
        startAutoRefresh(period);
        options.onDataLoaded?.();
      } catch (e) {
        if (signal.aborted) return;
        // 加载失败后不再前向翻页：hasMoreForward 在开头被重置为 true，而错误
        // 遮罩后面仍是旧图表；旧 loader 补一次 forward 会把最近一段 prepend 进去。
        hasMoreForward.value = false;
        error.value = `加载数据失败: ${String(e).slice(0, 160)}`;
        console.error('[useChart] loadData failed:', e);
      } finally {
        if (!signal.aborted) {
          loading.value = false;
        }
        if (task && pendingLoadPromise === task) {
          pendingLoadPromise = null;
        }
      }
    })();

    pendingLoadPromise = task;
    return task;
  }

  // ---- 初始化 ----

  function initChart(period: PeriodType) {
    const isNew = initChartCore(period);

    if (isNew) {
      // 首次创建副图指标（VOL 自定义外观在 volIndicatorConfig 中一次性传入）
      if (options.subIndicator) {
        syncSubIndicator(unref(options.subIndicator)!);
      }
    }

    if (!chart.value) return;
    observePaneResize();
    attachDailySelectListeners();

    if (period !== 'minute') {
      // 叠加主图指标（MA/BOLL）到蜡烛 pane
      syncMainOverlay(unref(options.mainOverlay) ?? 'MA');

      // 周期切换后确保副图指标还在
      if (options.subIndicator) {
        const currentSub = unref(options.subIndicator)!;
        const existingSub = chart.value.getIndicators({ paneId: SUB_PANE_ID });
        if (existingSub.length === 0 || existingSub[0]?.name !== currentSub) {
          syncSubIndicator(currentSub);
        }
      }
      applySubPaneHeight();
    }
  }

  function disposeChart() {
    stopAutoRefresh();
    detachDailySelectListeners();
    barSubscriber = null;
    lastCostOverlaySig = '';
    pendingLoadPromise = null;
    pendingForwardPromise = null;
    pendingForwardEpoch = -1;
    paneResizeObserver?.disconnect();
    paneResizeObserver = null;
    if (abortController) {
      abortController.abort();
      abortController = null;
    }
    disposeChartCore();
  }

  // 组件卸载时彻底释放定时器、在途请求、监听与图表实例（与 useMinuteChart 一致）
  onUnmounted(() => disposeChart());

  // ---- 主题/副图监听 ----

  // 主题或涨跌配色变化：全局样式之外，VOL 的量柱配色是创建指标时的实例级
  // styles（见 volIndicatorConfig 注释），setStyles 压不到已存在的 VOL，
  // 须用 overrideIndicator 重新传入，否则量柱停留在旧配色
  watch(() => [settings.theme, settings.colorScheme], () => {
    reapplyStyles();
    if (chart.value && unref(options.subIndicator) === 'VOL') {
      chart.value.overrideIndicator(volIndicatorConfig(SUB_PANE_ID) as any);
    }
    syncStrategyOverlays();
    syncPositionCostOverlay(true);
  });

  if (options.showSignals || options.strategyTrades || options.liveSignal || options.positionCost) {
    watch(
      () => [
        Boolean(unref(options.showSignals)),
        (unref(options.strategyTrades) ?? [])
          .map((t) => `${t.setup ?? ''}:${t.entry_date}:${t.exit_date}:${t.return_pct}`)
          .join('|'),
        unref(options.liveSignal)?.kind ?? '',
        unref(options.liveSignal)?.stop_loss_price ?? null,
        unref(options.liveSignal)?.attention_tier,
        unref(options.liveSignal)?.has_position,
        unref(options.liveSignal)?.radar_status,
        unref(options.liveSignal)?.key_level_price,
        unref(options.liveSignal)?.key_level_label,
        unref(options.liveSignal)?.invalidation_price,
        unref(options.positionCost) ?? null,
      ],
      () => {
        syncStrategyOverlays();
      },
    );
  }

  if (options.positionCost !== undefined) {
    watch(
      () => unref(options.positionCost) ?? null,
      () => {
        syncPositionCostOverlay(true);
      },
    );
  }

  if (options.subIndicator) {
    watch(() => unref(options.subIndicator)!, (newVal) => {
      syncSubIndicator(newVal);
    });
  }

  if (options.mainOverlay) {
    watch(() => unref(options.mainOverlay)!, (newVal) => {
      syncMainOverlay(newVal);
    });
  }

  if (options.liveQuote) {
    watch(
      () => {
        const q = unref(options.liveQuote);
        return q ? `${q.price}|${q.open ?? ''}|${q.high ?? ''}|${q.low ?? ''}|${q.volume ?? ''}` : '';
      },
      () => {
        if (loading.value || allData.value.length === 0) return;
        const updated = mergeLiveQuoteIntoLastBar(
          allData.value,
          currentPeriod.value,
          unref(options.liveQuote),
        );
        if (updated) {
          allData.value = [...allData.value.slice(0, -1), updated];
          klineData.value = allData.value;
          syncHoveredDay();
          if (barSubscriber) {
            barSubscriber(updated);
          }
        }
        syncPositionCostOverlay();
      },
    );
  }

  return {
    chart,
    loading,
    error,
    klineData,
    hoveredDay,
    visibleBarCount,
    viewModified,
    getDailyBar,
    selectDailyBar,
    scrollToDate,
    scrollToLatest,
    resetView,
    zoomBy,
    initChart,
    loadData,
    disposeChart,
  };
}
