import { minuteAt, type createBoardAxis } from './boardAxis';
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
import type { BenchmarkIntradayOverlay, KLineData, MinuteData, VolumeCompareData } from '@/types';
import {
  alignIndependentMarketCurve,
  formatSignedExcess,
} from '@/utils/boardStrength';
import { useSettingsStore } from '@/stores/settings';
import { hexToRgba } from '@/utils/color';
import { formatCapitalDelta, formatPriceWithCommas, formatVolumeCompact, getQuotePrecision } from '@/utils/format';
import { mapMinuteBars, sessionKeyOf, sessionPrevClose, sessionUpdate, visibleMinuteBars } from '@/utils/minuteBars';
import {
  MINUTE_Y_AXIS_GAP,
  cnPriceLimitRate,
  inferBarMinutes,
  minuteAxisLayout,
  tradingMinutesOfDay,
  percentText,
  sessionFits,
  sessionTicks,
  symmetricMinuteRange,
  symmetricPriceTicks,
  type MinutePriceRange,
} from '@/utils/minuteAxis';
import {
  chooseMiniTagAnchorX,
  chooseMiniTagDesiredY,
  computeDailyMAs,
  expandRangeWithNearbyMAs,
  extractPriorDailyCloses,
  isMaInPriceRange,
  isPointerNearRect,
  layoutNearbyMaPills,
  nearbyMaPeriodsFor,
  selectNearbyMAs,
  type DailyMaLevel,
  type MiniTagRect,
  type NearbyMaPair,
} from '@/utils/nearbyMa';
import {
  buildCostLineDisplay,
  costLineColor,
  expandRangeWithCostLine,
  type CostLineDisplay,
} from '@/utils/costLine';
import { minuteSubPaneHeights, subPaneHeight } from '@/utils/paneSize';
import {
  attachVolumeCompare,
  calcCompareAxisBounds,
  filterSubPaneTicks,
  type VolumeCompareFields,
} from '@/utils/volumeCompare';
import {
  computeHourlyVolumes,
  formatHourlyChangePct,
  hourlyPartitionCoords,
  type HourlyVolumeSlot,
} from '@/utils/hourlyVolume';
import {
  clearDailyKlineCache,
  fetchDailyKlineCached,
  invalidateDailyKlineCache,
  readFreshDailyKlineCache,
} from '@/utils/dailyKlineCache';
import { useChartCore } from './useChartCore';

const CANDLE_PANE = 'candle_pane';
/** 均价线指标名 — 注册一次，所有分时图共用 */
const AVG_PRICE_INDICATOR = 'MINUTE_AVG_PRICE';
/** 分时图上下最近日线均线叠加指标（仅在设置开启时挂载） */
const NEARBY_MA_INDICATOR = 'MINUTE_NEARBY_MA';
/** 分时图持仓成本水平参考线叠加指标（有录入持仓成本时挂载） */
const POSITION_COST_INDICATOR = 'MINUTE_POSITION_COST';
/** 分时图大盘/板块对照曲线叠加指标（按需开启时挂载） */
const BENCH_OVERLAY_INDICATOR = 'MINUTE_BENCH_OVERLAY';
/** 成交量副图 pane — 与 K 线的 sub_indicator_pane 分开，互不干扰 */
const VOLUME_PANE_ID = 'minute_volume_pane';
/** 成交量副图上的 4 小时分区线与每小时成交量叠加指标 */
const HOURLY_VOL_INDICATOR = 'MINUTE_HOURLY_VOL';
/** 今昨成交比副图 pane — 排在成交量副图下方 */
const COMPARE_PANE_ID = 'minute_volume_compare_pane';
const COMPARE_CUM_INDICATOR = 'VOL_COMPARE_CUM';
const COMPARE_RATIO_INDICATOR = 'VOL_COMPARE_RATIO';
const COMPARE_CUM_AXIS_ID = 'minute_compare_cum';
const COMPARE_RATIO_AXIS_ID = 'minute_compare_ratio';

/** 供单测在用例间清理共享日 K 缓存 */
export function clearMinuteNearbyMaCache() {
  clearDailyKlineCache();
}

function dailyCacheKey(datasource: string, market: string, code: string): string {
  return `${datasource}:${market}:${code}`;
}

export interface NearbyMaDisplayItem {
  side: 'upper' | 'lower';
  period: number;
  label: string;
  colorIndex: number;
  value: number;
  priceText: string;
  pctText: string;
  /** 是否在当前分时纵轴可视范围内（false 表示超出扩展上限，不在画布内画线，改由顶部信息条以 ↑/↓ 提示） */
  inRange: boolean;
}

export interface NearbyMaDisplay {
  upper: NearbyMaDisplayItem | null;
  lower: NearbyMaDisplayItem | null;
}

interface NearbyMaExtendData {
  upper: DailyMaLevel | null;
  lower: DailyMaLevel | null;
  prevClose: number;
  lineColors: string[];
  isDark: boolean;
  tagBg: string;
  upperFaded: boolean;
  lowerFaded: boolean;
  emphasizedSide: 'upper' | 'lower' | null;
  /** draw 回调写回本帧实际绘制的极简短标矩形，供十字光标靠近淡出判定使用 */
  tagRects: { upper: MiniTagRect | null; lower: MiniTagRect | null };
}

interface PositionCostExtendData {
  costPrice: number;
  label: string;
  color: string;
  isDark: boolean;
  tagBg: string;
  faded: boolean;
  emphasized: boolean;
  tagRect: { value: MiniTagRect | null };
  /** 上一帧胶囊横坐标，画布内让开分时曲线后保持住，避免每轮刷新左右跳 */
  anchorX?: { value: number | null };
  /** 右侧最近均线短标（上一帧矩形）。与成本线几乎同高时，胶囊不能滑进去叠在一起 */
  avoidTagRects?: { upper: MiniTagRect | null; lower: MiniTagRect | null };
}

interface MinuteBenchOverlayExtendData {
  overlays: BenchmarkIntradayOverlay[];
  prevClose: number;
  stockHalfSpan: number;
  isDark: boolean;
  tagBg: string;
  crosshairIndex: number | null;
}

function drawRoundedRect(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
) {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.arcTo(x + w, y, x + w, y + h, radius);
  ctx.arcTo(x + w, y + h, x, y + h, radius);
  ctx.arcTo(x, y + h, x, y, radius);
  ctx.arcTo(x, y, x + w, y, radius);
  ctx.closePath();
}

/** 收集落入水平像素区间 `[xStart, xEnd]` 内的曲线采样点 Y（价格线 + 均价/领先线），用于短标避让。 */
function collectCurveYs(
  dataList: readonly KCLineData[],
  xAxis: { convertFromPixel?: (pixel: number) => number } | undefined,
  yAxis: { convertToPixel: (value: number) => number },
  xStart: number,
  xEnd: number,
): number[] {
  if (dataList.length === 0 || !xAxis?.convertFromPixel) return [];
  const rawStart = xAxis.convertFromPixel(xStart);
  const rawEnd = xAxis.convertFromPixel(xEnd);
  if (!Number.isFinite(rawStart) || !Number.isFinite(rawEnd)) return [];
  const lo = Math.max(0, Math.floor(Math.min(rawStart, rawEnd)));
  const hi = Math.min(dataList.length - 1, Math.ceil(Math.max(rawStart, rawEnd)));
  if (lo > hi) return [];
  const ys: number[] = [];
  for (let i = lo; i <= hi; i++) {
    const bar = dataList[i];
    if (!bar) continue;
    if (Number.isFinite(bar.close)) {
      const py = yAxis.convertToPixel(bar.close);
      if (Number.isFinite(py)) ys.push(py);
    }
    const avg = (bar as { avgPrice?: unknown }).avgPrice;
    if (typeof avg === 'number' && Number.isFinite(avg)) {
      const py = yAxis.convertToPixel(avg);
      if (Number.isFinite(py)) ys.push(py);
    }
  }
  return ys;
}

/** 在主图绘制全宽水平虚线参考线（像素对齐 0.5px）。 */
function drawHorizontalRefLine(
  ctx: CanvasRenderingContext2D,
  left: number,
  width: number,
  rawY: number,
  color: string,
  alpha: number,
  lineWidth: number,
  dash: number[],
) {
  const lineY = Math.round(rawY) + 0.5;
  ctx.save();
  ctx.strokeStyle = hexToRgba(color, alpha);
  ctx.lineWidth = lineWidth;
  ctx.setLineDash(dash);
  ctx.beginPath();
  ctx.moveTo(left, lineY);
  ctx.lineTo(left + width, lineY);
  ctx.stroke();
  ctx.restore();
}

/** 在参考线旁绘制圆角标签胶囊（可选描边），供最近均线与持仓成本共用。 */
function drawRefTagPill(
  ctx: CanvasRenderingContext2D,
  opts: {
    x: number;
    y: number;
    width: number;
    height: number;
    radius: number;
    padX: number;
    text: string;
    color: string;
    bg: string;
    alpha: number;
    borderAlpha?: number;
  },
) {
  ctx.save();
  ctx.globalAlpha = opts.alpha;
  drawRoundedRect(ctx, opts.x, opts.y, opts.width, opts.height, opts.radius);
  ctx.fillStyle = opts.bg;
  ctx.fill();
  if (opts.borderAlpha !== undefined) {
    ctx.lineWidth = 1;
    ctx.strokeStyle = hexToRgba(opts.color, opts.borderAlpha);
    ctx.stroke();
  }
  ctx.fillStyle = opts.color;
  ctx.textAlign = 'left';
  ctx.textBaseline = 'middle';
  ctx.fillText(opts.text, opts.x + opts.padX, opts.y + opts.height / 2 + 0.5);
  ctx.restore();
}

interface HourlyVolExtendData {
  slots: HourlyVolumeSlot[];
  barMinutes: number;
  textColor: string;
  upColor: string;
  downColor: string;
  neutralColor: string;
  dividerColor: string;
  badgeBg: string;
  badgeBorder: string;
}

interface CompareThemePalette {
  todayColor: string;
  prevColor: string;
  avg5Color: string;
  ratioColor: string;
  upColor: string;
  downColor: string;
  neutralColor: string;
  baselineColor: string;
}

interface CompareCumResult {
  todayVol?: number;
  prevVol?: number;
  avg5Vol?: number;
  ratio?: number | null;
  delta?: number | null;
}

interface CompareRatioResult {
  ratio?: number;
}

type MinuteBarWithCompare = KCLineData & VolumeCompareFields;

/**
 * 均价线指标：价格类指标（series: 'price'），画在 candle pane 上，与价格线共用纵轴。
 * 同时负责绘制原型风格的 4 小时竖向浅虚线、最新价蓝圆点及十字查价圆点。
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
  draw: (params) => {
    const { ctx, chart, bounding, xAxis, yAxis, indicator } = params;
    const dataList = chart.getDataList?.() ?? [];
    if (dataList.length === 0) return false;
    const ext = (indicator.extendData ?? {}) as {
      accentColor?: string;
      dividerColor?: string;
      ringColor?: string;
      crosshairIndex?: number | null;
      barMinutes?: number;
    };

    // 1. 4 小时竖向浅虚线（10:30 / 11:30-13:00 / 14:00），贯穿主图对齐成交量副图
    const barMinutes = ext.barMinutes ?? 1;
    const barSpace = chart.getBarSpace?.()?.bar ?? 0;
    if (barSpace > 0 && sessionFits(bounding.width, barMinutes)) {
      const { dividers } = hourlyPartitionCoords(0, bounding.width, barSpace, barMinutes);
      ctx.save();
      ctx.strokeStyle = ext.dividerColor ?? 'rgba(148, 163, 184, 0.16)';
      ctx.lineWidth = 1;
      ctx.setLineDash([3, 3]);
      for (const x of dividers) {
        const lx = Math.round(x) + 0.5;
        ctx.beginPath();
        ctx.moveTo(lx, bounding.top + 4);
        ctx.lineTo(lx, bounding.top + bounding.height);
        ctx.stroke();
      }
      ctx.restore();
    }

    // 2. 最新价端点圆点 + 十字光标焦点圆点（与原型保持一致）
    const accent = ext.accentColor ?? '#2563eb';
    const lastIdx = dataList.length - 1;
    const lastBar = dataList[lastIdx];
    if (lastBar && Number.isFinite(lastBar.close)) {
      const lx = xAxis.convertToPixel(lastIdx);
      const ly = yAxis.convertToPixel(lastBar.close);
      if (Number.isFinite(lx) && Number.isFinite(ly)) {
        ctx.save();
        ctx.beginPath();
        ctx.arc(lx, ly, 2.8, 0, Math.PI * 2);
        ctx.fillStyle = accent;
        ctx.fill();
        ctx.restore();
      }
    }

    const chIdx = ext.crosshairIndex;
    if (typeof chIdx === 'number' && chIdx >= 0 && chIdx < dataList.length) {
      const bar = dataList[chIdx];
      if (bar && Number.isFinite(bar.close)) {
        const cx = xAxis.convertToPixel(chIdx);
        const cy = yAxis.convertToPixel(bar.close);
        if (Number.isFinite(cx) && Number.isFinite(cy)) {
          ctx.save();
          ctx.beginPath();
          ctx.arc(cx, cy, 4, 0, Math.PI * 2);
          ctx.fillStyle = accent;
          ctx.fill();
          ctx.lineWidth = 1.4;
          ctx.strokeStyle = ext.ringColor ?? '#ffffff';
          ctx.stroke();
          ctx.restore();
        }
      }
    }
    return false;
  },
});

/**
 * 分时图「上下最近日线均线」水平参考线指标（画在 candle pane 上）。
 *
 * 完整读数（价格 + 涨跌幅 + 超界 ↑/↓ 提示）已移至图表上方独立信息条，画布内只保留极简元素：
 * - 在当前纵轴可视范围内的均线画全宽水平虚线 + 右侧贴边极简周期短标（如 `MA10`，~28px 宽）；
 * - 短标按覆盖区间的实际曲线坐标自动选贴在线上或线下，并用轻透明底不糊住曲线；
 * - 十字光标靠近短标时自动淡出（仅在进出容差区边沿触发重绘），悬停顶部信息条则反向高亮对应虚线；
 * - 超出纵轴范围的均线不再在画布内贴浮标，避免无虚线时额外遮挡。
 */
registerIndicator<Record<string, never>, unknown, NearbyMaExtendData>({
  name: NEARBY_MA_INDICATOR,
  shortName: '',
  series: 'price',
  figures: [],
  calc: () => [],
  createTooltipDataSource: () => ({
    name: '',
    calcParamsText: '',
    features: [],
    legends: [],
  }),
  draw: (params: IndicatorDrawParams<Record<string, never>, unknown, NearbyMaExtendData>) => {
    const { ctx, chart, bounding, xAxis, yAxis, indicator } = params;
    const data = indicator.extendData;
    if (!data || (!data.upper && !data.lower)) {
      if (data?.tagRects) {
        data.tagRects.upper = null;
        data.tagRects.lower = null;
      }
      return true;
    }

    const precision = chart.getSymbol()?.pricePrecision ?? 2;
    // 顶部避开蜡烛 tooltip 栏（约 20px），虚线与短标都不穿字
    const topLineLimit = bounding.top + 20;
    const bottomLineLimit = bounding.top + bounding.height - 4;
    const topTagLimit = bounding.top + 20;
    const bottomTagLimit = bounding.top + bounding.height - 4;
    const TAG_H = 13;
    const TAG_PAD_X = 4;
    const TAG_RADIUS = 3;

    ctx.save();
    ctx.font = '600 9.5px "JetBrains Mono", "Cascadia Code", Consolas, Menlo, monospace';

    // 右侧留白避开 inside 价格刻度：优先量真实刻度文本宽度，兜底按样本价估算
    const ticks = yAxis.getTicks?.() ?? [];
    let maxTickW = 0;
    for (const tick of ticks) {
      if (tick.text) {
        maxTickW = Math.max(maxTickW, ctx.measureText(tick.text).width);
      }
    }
    if (maxTickW <= 0) {
      const samplePrice = Math.max(data.prevClose, data.upper?.value ?? 0, data.lower?.value ?? 0);
      const sampleStr = samplePrice > 0
        ? formatPriceWithCommas(samplePrice, precision)
        : '0.00';
      maxTickW = ctx.measureText(sampleStr).width;
    }
    const rightInset = Math.max(36, Math.ceil(maxTickW) + 10);

    const dataList = chart.getDataList?.() ?? [];

    type PreparedLine = {
      side: 'upper' | 'lower';
      rawY: number;
      color: string;
      text: string;
      width: number;
      tagX: number;
      desiredY: number;
    };

    const prepare = (level: DailyMaLevel | null, side: 'upper' | 'lower'): PreparedLine | null => {
      if (!level || !Number.isFinite(level.value) || level.value <= 0) return null;
      const rawY = yAxis.convertToPixel(level.value);
      if (!Number.isFinite(rawY)) return null;
      // 超出可视纵轴的均线仅在图表上方信息条以 ↑/↓ 展示，画布内不贴浮标
      if (rawY < topLineLimit || rawY > bottomLineLimit) return null;

      const color = data.lineColors[level.colorIndex] ?? '#8b949e';
      const text = level.label;
      const width = Math.ceil(ctx.measureText(text).width) + TAG_PAD_X * 2;
      const tagX = Math.max(
        bounding.left + 44,
        Math.round(bounding.left + bounding.width - rightInset - width),
      );
      const curveYs = collectCurveYs(dataList, xAxis, yAxis, tagX - 3, tagX + width + 3);
      const desiredY = chooseMiniTagDesiredY({
        lineY: rawY,
        preferredSide: side === 'upper' ? 'above' : 'below',
        tagHeight: TAG_H,
        lineGap: 2,
        minY: topTagLimit,
        maxBottomY: bottomTagLimit,
        curveYs,
      });
      return { side, rawY, color, text, width, tagX, desiredY };
    };

    const upperItem = prepare(data.upper, 'upper');
    const lowerItem = prepare(data.lower, 'lower');
    const items = [upperItem, lowerItem].filter((it): it is PreparedLine => it !== null);
    data.tagRects.upper = null;
    data.tagRects.lower = null;

    if (items.length === 0) {
      ctx.restore();
      return true;
    }

    const layout = layoutNearbyMaPills({
      upperDesiredY: upperItem?.desiredY ?? null,
      lowerDesiredY: lowerItem?.desiredY ?? null,
      pillHeight: TAG_H,
      minY: topTagLimit,
      maxBottomY: bottomTagLimit,
      gap: 2,
    });

    // 1. 先画水平虚线
    for (const item of items) {
      const isEmphasized = data.emphasizedSide === item.side;
      const isDimmed = data.emphasizedSide !== null && !isEmphasized;
      const lineAlpha = isEmphasized
        ? 0.98
        : isDimmed
          ? (data.isDark ? 0.3 : 0.32)
          : (data.isDark ? 0.76 : 0.82);

      drawHorizontalRefLine(
        ctx,
        bounding.left,
        bounding.width,
        item.rawY,
        item.color,
        lineAlpha,
        isEmphasized ? 1.6 : 1,
        isEmphasized ? [5, 3] : [4, 3],
      );
    }

    // 2. 再画贴边极简周期短标（仅 MA10 等，轻透明底无重框；十字光标靠近时淡出）
    for (const item of items) {
      const tagY = item.side === 'upper' ? layout.upperY : layout.lowerY;
      if (tagY === null) continue;
      const py = Math.round(tagY);
      data.tagRects[item.side] = { x: item.tagX, y: py, width: item.width, height: TAG_H };

      const isFaded = item.side === 'upper' ? data.upperFaded : data.lowerFaded;
      const isEmphasized = data.emphasizedSide === item.side;
      const isDimmed = data.emphasizedSide !== null && !isEmphasized;
      const tagAlpha = isEmphasized ? 1 : isFaded ? 0.14 : isDimmed ? 0.38 : 0.92;

      drawRefTagPill(ctx, {
        x: item.tagX,
        y: py,
        width: item.width,
        height: TAG_H,
        radius: TAG_RADIUS,
        padX: TAG_PAD_X,
        text: item.text,
        color: item.color,
        bg: data.tagBg,
        alpha: tagAlpha,
        borderAlpha: isEmphasized ? 0.75 : undefined,
      });
    }

    ctx.restore();
    return true;
  },
});

/**
 * 分时图「持仓成本线」叠加指标（画在 candle_pane 上，有持仓成本时启用）：
 * - 在成本价落入可视纵轴区间内时画整行橙色虚线 + 紧凑胶囊（`成本 18.60`）；
 * - 胶囊默认靠左，躲开左侧涨跌幅刻度；这一段分时价线或均价线会穿过胶囊时，
 *   沿虚线向右挪到最近的空隙（早盘通常落在当前价右侧还没走出的空白），左侧重新空出后再回来；
 * - 与右侧最近均线短标左右错开；十字光标靠近时自动淡出，悬停成本芯片时高亮整条参考线。
 */
registerIndicator<Record<string, never>, unknown, PositionCostExtendData>({
  name: POSITION_COST_INDICATOR,
  shortName: '',
  series: 'price',
  figures: [],
  calc: () => [],
  createTooltipDataSource: () => ({
    name: '',
    calcParamsText: '',
    features: [],
    legends: [],
  }),
  draw: (params: IndicatorDrawParams<Record<string, never>, unknown, PositionCostExtendData>) => {
    const { ctx, chart, bounding, xAxis, yAxis, indicator } = params;
    const data = indicator.extendData;
    if (!data || !Number.isFinite(data.costPrice) || data.costPrice <= 0) return true;

    const topLineLimit = bounding.top + 20;
    const bottomLineLimit = bounding.top + bounding.height - 4;
    const rawY = yAxis.convertToPixel(data.costPrice);
    if (!Number.isFinite(rawY) || rawY < topLineLimit || rawY > bottomLineLimit) {
      data.tagRect.value = null;
      return true;
    }

    const TAG_H = 14;
    const TAG_PAD_X = 5;
    const TAG_RADIUS = 3;

    ctx.save();
    ctx.font = '600 9.5px "JetBrains Mono", "Cascadia Code", Consolas, Menlo, monospace';

    // 1. 水平虚线（略粗于最近均线，确保在价格线与均价线之间一眼可辨）
    drawHorizontalRefLine(
      ctx,
      bounding.left,
      bounding.width,
      rawY,
      data.color,
      data.emphasized ? 1 : (data.isDark ? 0.86 : 0.92),
      data.emphasized ? 1.8 : 1.25,
      data.emphasized ? [7, 3] : [6, 3],
    );

    // 2. 胶囊默认靠左（避让左侧 inside 涨跌幅刻度）。这段被分时价线/均价线穿过时，
    //    沿成本线向右找最近的空隙；右侧同高的均线短标留给 MA，避免两枚胶囊叠在一起。
    const leftInset = Math.max(48, Math.ceil(ctx.measureText('+10.00%').width) + 12);
    const width = Math.ceil(ctx.measureText(data.label).width) + TAG_PAD_X * 2;
    const axisMaxX = Math.round(bounding.left + bounding.width - width - 48);
    const homeX = Math.round(
      Math.min(Math.max(bounding.left + leftInset, bounding.left + 8), Math.max(axisMaxX, bounding.left + 8)),
    );
    let maxTagX = axisMaxX;
    const bandTop = rawY - TAG_H - 6;
    const bandBottom = rawY + TAG_H + 6;
    const obstacles = [data.avoidTagRects?.upper, data.avoidTagRects?.lower];
    for (const rect of obstacles) {
      if (!rect || !(rect.width > 0) || !Number.isFinite(rect.x) || !Number.isFinite(rect.y)) continue;
      if (rect.y + rect.height < bandTop || rect.y > bandBottom) continue;
      maxTagX = Math.min(maxTagX, Math.round(rect.x - 8 - width));
    }
    if (maxTagX < homeX) maxTagX = homeX;

    const dataList = chart.getDataList?.() ?? [];
    const tagX = chooseMiniTagAnchorX({
      preferredX: homeX,
      minX: homeX,
      maxX: Math.max(homeX, maxTagX),
      lastAnchorX: data.anchorX?.value ?? null,
      lineY: rawY,
      preferredSide: 'above',
      tagHeight: TAG_H,
      lineGap: 2,
      minY: topLineLimit,
      maxBottomY: bottomLineLimit,
      curveYsAt: (x) => collectCurveYs(dataList, xAxis, yAxis, x - 3, x + width + 3),
    });
    if (data.anchorX) data.anchorX.value = tagX;

    const desiredY = chooseMiniTagDesiredY({
      lineY: rawY,
      preferredSide: 'above',
      tagHeight: TAG_H,
      lineGap: 2,
      minY: topLineLimit,
      maxBottomY: bottomLineLimit,
      curveYs: collectCurveYs(dataList, xAxis, yAxis, tagX - 3, tagX + width + 3),
    });
    const py = Math.round(desiredY);
    data.tagRect.value = { x: tagX, y: py, width, height: TAG_H };

    drawRefTagPill(ctx, {
      x: tagX,
      y: py,
      width,
      height: TAG_H,
      radius: TAG_RADIUS,
      padX: TAG_PAD_X,
      text: data.label,
      color: data.color,
      bg: data.tagBg,
      alpha: data.emphasized ? 1 : data.faded ? 0.14 : 0.96,
      borderAlpha: data.emphasized ? 0.85 : undefined,
    });

    ctx.restore();
    return true;
  },
});

/**
 * 分时图「大盘线」独立振幅比例节奏对照叠加指标（画在 candle_pane 上，按需开启）：
 * - 严格以 `prevClose` 为 0% 中轴对齐；
 * - 按大盘自身当日最大振幅缩放至个股半画布的 68%（最小跨度 0.5% 保底），永不拉伸个股 Y 轴；
 * - 曲线裁剪在 `[bounding.top + 20, bounding.top + bounding.height - 4]` 内；
 * - 在左上安全区（避开顶部主价格图例与左侧 % 刻度）绘制紧凑胶囊展示当前十字光标或最新基准涨幅。
 */
registerIndicator<Record<string, never>, unknown, MinuteBenchOverlayExtendData>({
  name: BENCH_OVERLAY_INDICATOR,
  shortName: '',
  series: 'price',
  figures: [],
  calc: () => [],
  createTooltipDataSource: () => ({
    name: '',
    calcParamsText: '',
    features: [],
    legends: [],
  }),
  draw: (params: IndicatorDrawParams<Record<string, never>, unknown, MinuteBenchOverlayExtendData>) => {
    const { ctx, chart, bounding, xAxis, yAxis, indicator } = params;
    const data = indicator.extendData;
    if (!data || data.overlays.length === 0 || !(data.prevClose > 0)) return true;

    const dataList = chart.getDataList?.() ?? [];
    if (dataList.length === 0) return true;

    const topLimit = bounding.top + 20;
    const bottomLimit = bounding.top + bounding.height - 4;
    if (bottomLimit <= topLimit) return true;

    let effectiveHalfSpan = data.stockHalfSpan;
    if (!(effectiveHalfSpan > 0) || !Number.isFinite(effectiveHalfSpan)) {
      const topVal = yAxis.convertFromPixel?.(bounding.top);
      const botVal = yAxis.convertFromPixel?.(bounding.top + bounding.height);
      if (typeof topVal === 'number' && typeof botVal === 'number' && Number.isFinite(topVal) && Number.isFinite(botVal)) {
        effectiveHalfSpan = Math.max(Math.abs(topVal - data.prevClose), Math.abs(botVal - data.prevClose));
      }
    }
    if (!(effectiveHalfSpan > 0) || !Number.isFinite(effectiveHalfSpan)) return true;

    const marketColor = data.isDark ? '#fb923c' : '#ea580c';
    const legendItems: Array<{ color: string; text: string }> = [];

    // 1. 裁剪后绘制独立比例叠加折线
    ctx.save();
    ctx.beginPath();
    ctx.rect(bounding.left, topLimit, bounding.width, bottomLimit - topLimit);
    ctx.clip();

    for (const ov of data.overlays) {
      const aligned = alignIndependentMarketCurve(
        dataList,
        data.prevClose,
        effectiveHalfSpan,
        ov.curve,
        0.68,
        0.5,
      );

      ctx.strokeStyle = hexToRgba(marketColor, 0.85);
      ctx.lineWidth = 1.3;
      ctx.setLineDash([4, 2]);
      ctx.beginPath();

      let started = false;
      let lastValidIdx = -1;
      for (let i = 0; i < aligned.length; i++) {
        const pt = aligned[i];
        if (!pt || !Number.isFinite(pt.mappedPrice)) {
          started = false;
          continue;
        }
        const x = xAxis.convertToPixel(i);
        const y = yAxis.convertToPixel(pt.mappedPrice);
        if (!Number.isFinite(x) || !Number.isFinite(y)) {
          started = false;
          continue;
        }
        if (!started) {
          ctx.moveTo(x, y);
          started = true;
        } else {
          ctx.lineTo(x, y);
        }
        lastValidIdx = i;
      }
      ctx.stroke();

      // 仅绘制独立比例大盘对比曲线（图例已上提至分时图头部信息条，不再在主图曲线上方叠加遮挡胶囊）
      if (lastValidIdx >= 0) {
        const pt = aligned[lastValidIdx];
        if (pt) {
          legendItems.push({
            color: marketColor,
            text: `${ov.label} ${formatSignedExcess(pt.pct)}`,
          });
        }
      }
    }
    ctx.restore();
    void legendItems;

    return true;
  },
});

/**
 * 今昨累计成交量曲线（右轴）：今累计（蓝线）+ 昨累计（橙线）+ 近 5 日均量（紫虚线），并汇总展示单行联动图例。
 */
registerIndicator<CompareCumResult, unknown, CompareThemePalette>({
  name: COMPARE_CUM_INDICATOR,
  shortName: '',
  precision: 0,
  figures: [
    { key: 'todayVol', title: '今: ', type: 'line' },
    { key: 'prevVol', title: '昨: ', type: 'line' },
    { key: 'avg5Vol', title: '5均: ', type: 'line' },
  ],
  calc: (dataList) =>
    dataList.map((raw) => {
      const bar = raw as MinuteBarWithCompare;
      return {
        todayVol: typeof bar.vcTodayVol === 'number' ? bar.vcTodayVol : undefined,
        prevVol: typeof bar.vcPrevVol === 'number' ? bar.vcPrevVol : undefined,
        avg5Vol: typeof bar.vcAvg5Vol === 'number' ? bar.vcAvg5Vol : undefined,
        ratio: bar.vcRatio ?? null,
        delta: bar.vcTurnoverDelta ?? null,
      };
    }),
  createTooltipDataSource: (params: IndicatorCreateTooltipDataSourceParams<CompareCumResult>) => {
    const { indicator, crosshair } = params;
    const palette = (indicator.extendData ?? {}) as Partial<CompareThemePalette>;
    const todayColor = palette.todayColor ?? '#3b82f6';
    const prevColor = palette.prevColor ?? '#f59e0b';
    const avg5Color = palette.avg5Color ?? '#a78bfa';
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
      return { name: '今昨比', calcParamsText: '', features: [], legends: [] };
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

    if (item.avg5Vol != null && Number.isFinite(item.avg5Vol)) {
      legends.push({
        title: { text: '5均 ', color: avg5Color },
        value: { text: formatVolumeCompact(item.avg5Vol), color: avg5Color },
      });
    }

    if (item.ratio != null && Number.isFinite(item.ratio)) {
      const arrow = item.ratio > 1 ? '↑' : item.ratio < 1 ? '↓' : '';
      const rColor = item.ratio > 1 ? upColor : item.ratio < 1 ? downColor : ratioColor;
      legends.push({
        title: { text: '比 ', color: neutralColor },
        value: { text: `${item.ratio.toFixed(2)}${arrow}`, color: rColor },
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
      name: '',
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
    // klinecharts 每个 pane 拥有独立的本地画布坐标系 (0..width, 0..height)；
    // bounding.top/left 是 pane 在整图中的布局偏移，绘图时不得加上。
    const y = yAxis.convertToPixel(1.0);
    if (Number.isFinite(y) && y >= 0 && y <= bounding.height) {
      const palette = (indicator.extendData ?? {}) as Partial<CompareThemePalette>;
      ctx.save();
      ctx.strokeStyle = palette.baselineColor ?? 'rgba(139, 148, 158, 0.5)';
      ctx.lineWidth = 1;
      ctx.setLineDash([4, 3]);
      ctx.beginPath();
      ctx.moveTo(0, Math.round(y) + 0.5);
      ctx.lineTo(bounding.width, Math.round(y) + 0.5);
      ctx.stroke();
      ctx.restore();
    }
    // 返回 false：保留 klinecharts 自身绘制比值折线
    return false;
  },
});

/**
 * 成交量副图「每小时成交量」叠加指标（画在 minute_volume_pane 上，零额外高度）：
 * - 按 A 股 4 个 1 小时交易段（09:30–10:30 / 10:30–11:30 / 13:00–14:00 / 14:00–15:00）
 *   画竖向分区虚线；
 * - 在每个已开始时段顶部居中标注该小时合计成交量 + 较昨同小时变化%（未到时段留空）；
 * - 统一排在左上角「成交量 VOLUME」图例下方一行，各宽度与矮浮窗均不与图例重叠。
 */
registerIndicator<Record<string, never>, unknown, HourlyVolExtendData>({
  name: HOURLY_VOL_INDICATOR,
  shortName: '',
  series: 'volume',
  figures: [],
  calc: () => [],
  createTooltipDataSource: () => ({
    name: '',
    calcParamsText: '',
    features: [],
    legends: [],
  }),
  draw: (params: IndicatorDrawParams<Record<string, never>, unknown, HourlyVolExtendData>) => {
    const { ctx, chart, bounding, indicator } = params;
    const data = indicator.extendData;
    if (!data || !sessionFits(bounding.width, data.barMinutes)) return true;

    const barSpace = chart.getBarSpace().bar;
    if (!(barSpace > 0)) return true;

    // 副图 pane 各自在本地画布 (0, 0) → (bounding.width, bounding.height) 上绘制，
    // 不能叠加 bounding.top / bounding.left（那是 pane 在整图容器中的偏移）。
    const { bounds, dividers } = hourlyPartitionCoords(
      0,
      bounding.width,
      barSpace,
      data.barMinutes,
    );

    ctx.save();

    // 1. 竖向小时分区虚线（10:30 / 11:30-13:00 / 14:00）
    ctx.strokeStyle = data.dividerColor;
    ctx.lineWidth = 1;
    ctx.setLineDash([3, 3]);
    for (const x of dividers) {
      const lineX = Math.round(x) + 0.5;
      ctx.beginPath();
      ctx.moveTo(lineX, 0);
      ctx.lineTo(lineX, bounding.height);
      ctx.stroke();
    }
    ctx.setLineDash([]);

    // 2. 每小时成交量 + 较昨同小时% 胶囊标注（排在左上角 VOL 图例行 10..22px 下方，四段同高对齐）
    const compactH = bounding.height < 54;
    const PILL_H = compactH ? 13 : 14;
    const PILL_PAD_X = 4;
    const PILL_RADIUS = 3;
    const GAP_X = 4;
    const pillTopOffset = compactH ? 18 : 20;
    const pillY = Math.round(
      Math.min(pillTopOffset, Math.max(2, bounding.height - PILL_H - 2)),
    );

    ctx.font = '10px "JetBrains Mono", "Cascadia Code", Consolas, Menlo, monospace';
    ctx.textBaseline = 'middle';
    ctx.textAlign = 'left';

    for (const slot of data.slots) {
      if (!slot.started || slot.volume === null) continue;

      const slotLeft = bounds[slot.index];
      const slotRight = bounds[slot.index + 1];
      const slotWidth = slotRight - slotLeft;
      if (slotWidth < 28) continue;

      const volText = formatVolumeCompact(slot.volume);
      const pct = formatHourlyChangePct(slot.changePct);
      const volW = ctx.measureText(volText).width;
      const pctW = pct ? ctx.measureText(pct.text).width : 0;
      const fullPillW = Math.ceil(volW + (pct ? GAP_X + pctW : 0)) + PILL_PAD_X * 2;
      const volOnlyPillW = Math.ceil(volW) + PILL_PAD_X * 2;

      let showPct = Boolean(pct);
      let pillW = fullPillW;
      if (fullPillW > slotWidth - 4) {
        if (volOnlyPillW <= slotWidth - 4) {
          showPct = false;
          pillW = volOnlyPillW;
        } else {
          continue;
        }
      }

      // 末段（14:00–15:00）空间充足时略微左让，避开右侧 inside Y 轴刻度文字
      const rightReserve = slot.index === 3 && slotWidth - 36 - 4 >= pillW ? 36 : 0;
      const effectiveRight = slotRight - rightReserve;
      const rawX = (slotLeft + effectiveRight - pillW) / 2;
      const pillX = Math.round(Math.min(Math.max(rawX, slotLeft + 2), effectiveRight - pillW - 2));

      drawRoundedRect(ctx, pillX + 0.5, pillY + 0.5, pillW - 1, PILL_H - 1, PILL_RADIUS);
      ctx.fillStyle = data.badgeBg;
      ctx.fill();

      const textY = pillY + PILL_H / 2 + 0.5;
      const textX = pillX + PILL_PAD_X;
      ctx.fillStyle = data.textColor;
      ctx.fillText(volText, textX, textY);

      if (showPct && pct) {
        ctx.fillStyle =
          pct.tone === 'up'
            ? data.upColor
            : pct.tone === 'down'
              ? data.downColor
              : data.neutralColor;
        ctx.fillText(pct.text, textX + volW + GAP_X, textY);
      }
    }

    ctx.restore();
    return true;
  },
});

/**
 * 分时图 composable — 仅用于 MinuteChart 组件。
 * 不含 K 线副图指标、K 线懒加载等逻辑，与 K 线图表完全隔离。
 * 数据映射（bar 构造 + 只取当前交易日）见 @/utils/minuteBars；
 * 坐标轴（横轴固定一个交易日、纵轴 0% 居中对称 + 逼近涨跌停吸附 + 0% 锚定刻度）见 @/utils/minuteAxis；
 * 今昨成交比副图对齐与双轴上界见 @/utils/volumeCompare。
 */
export function useMinuteChart(options: {
  chartRef: Ref<HTMLElement | null>;
  boardLink?: ReturnType<typeof createBoardAxis>;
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
  /**
   * 历史只读模式：传入该交易日的分钟 bar（`null` 表示历史模式下暂无数据/加载中，`undefined` 表示实时模式）。
   * 开启后不调用 `get_intraday`、不启 5s 定时器、也不按当前墙钟截断 bar；
   * 若同时传入 `historicalDailyBars` 或 `volumeCompare`，仍完整展示当日历史「最近均线」「每小时同比」「今昨成交比」。
   */
  historicalBars?: MaybeRef<MinuteData[] | null | undefined>;
  /** 历史模式下的日 K 线列表（用于还原该历史交易日当时的 MA5/10/20/30/60/120 最近均线） */
  historicalDailyBars?: MaybeRef<KLineData[] | null | undefined>;
  /** 持仓成本价（仅实时模式生效；> 0 时在主图绘制水平橙色成本虚线并在顶部条展示实时盈亏） */
  positionCost?: MaybeRef<number | null | undefined>;
  /** 叠加的大盘/板块分时涨跌幅对照曲线（按需开启时传入，历史分时传入对应交易日曲线） */
  overlayBenchmarks?: MaybeRef<BenchmarkIntradayOverlay[] | undefined>;
}) {
  const settings = useSettingsStore();
  const { chart, loading, error, periodToKlinecharts, syncPrecision, themeColors, volIndicatorConfig, initChartCore, disposeChart: coreDispose } = useChartCore({
    ...options,
    getPrevClose: () => prevCloseValue(),
  });

  const isHistoricalMode = () =>
    options.historicalBars !== undefined && unref(options.historicalBars) !== undefined;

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
      avg5Color: isLight ? '#7c3aed' : '#a78bfa',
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
      yAxisId: COMPARE_CUM_AXIS_ID,
      extendData: p,
      styles: {
        lines: [
          { color: p.todayColor, size: 1.3, style: 'solid' },
          { color: p.prevColor, size: 1.2, style: 'solid' },
          { color: p.avg5Color, size: 1.2, style: 'dashed', dashedValue: [4, 3] },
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
    const attached = attachVolumeCompare(rawBars, unref(options.volumeCompare), {
      showAvg5: settings.minuteShowCompareAvg5,
    });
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

    // 右轴：今/昨累计成交量（股 → 紧凑手/万/亿）；与原型保持一致，右轴不画与曲线重叠的刻度字
    // （今/昨/比/较昨已完整显示在副图顶栏，左轴保留清晰的 2.000/1.200/0.400 比值刻度）。
    c.overrideYAxis({
      id: COMPARE_CUM_AXIS_ID,
      paneId: COMPARE_PANE_ID,
      position: 'right',
      inside: true,
      gap: { top: 0.36, bottom: 0.04 },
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
      createTicks: () => [],
      displayValueToText: (value: number) => formatVolumeCompact(value),
    } as YAxisOverride & { displayValueToText: (value: number) => string });

    // 左轴：今/昨比值（3 位小数，覆盖 1.000 基准线）；同样避开顶部图例行
    // klinecharts 的 createYAxis 对已存在 id 直接跳过，二次刷新需改用 overrideYAxis 才能同步新 ratioMax
    const ratioAxis: YAxisOverride & {
      displayValueToText: (value: number) => string;
    } = {
      id: COMPARE_RATIO_AXIS_ID,
      paneId: COMPARE_PANE_ID,
      position: 'left',
      inside: true,
      gap: { top: 0.36, bottom: 0.04 },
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
      createTicks: (params: AxisCreateTicksParams) =>
        filterSubPaneTicks(params.defaultTicks, params.bounding.height, {
          topSafePx: 20,
          bottomSafePx: 6,
        }),
      displayValueToText: (value: number) => value.toFixed(3),
    };
    const existingRatioAxes = c.getYAxes({ paneId: COMPARE_PANE_ID, id: COMPARE_RATIO_AXIS_ID }) ?? [];
    if (existingRatioAxes.length === 0) {
      c.createYAxis(ratioAxis);
    } else {
      c.overrideYAxis(ratioAxis);
    }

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
    if (!sessionFits(width, layout.barMinutes)) {
      if (options.boardLink) options.boardLink.axis.value = undefined;
      return;
    }

    c.setBarSpace(layout.barSpace);
    const offset = Math.max(0, width - bars.length * c.getBarSpace().bar);
    c.setOffsetRightDistance(offset);
    if (options.boardLink) {
      const main = c.getDom('candle_pane', 'main');
      if (main) {
        options.boardLink.axis.value = {
          main, left: main.getBoundingClientRect().left, width,
          first: tradingMinutesOfDay(new Date(bars[0].timestamp)),
          shift: Math.max(0, bars.length * c.getBarSpace().bar - width),
          bar: c.getBarSpace().bar, step: layout.barMinutes,
        };
      }
    }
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

  // ---- 纵轴：价格 + 涨跌幅双刻度 & 上下最近日线均线 ----

  const PERCENT_AXIS_ID = 'minute_percent';
  const BASELINE_OVERLAY_ID = 'minute_prev_close';

  let dataPrevClose: number | null = null;
  let installedPrevClose = 0;

  let dailyBarsForCurrent: KLineData[] = [];
  let dailyBarsLoadedKey = '';
  let currentNearbyMAs: NearbyMaPair = { upper: null, lower: null };
  let lastRenderedMaSig = '';

  const nearbyMaDisplay = ref<NearbyMaDisplay>({ upper: null, lower: null });
  const miniTagRects: { upper: MiniTagRect | null; lower: MiniTagRect | null } = {
    upper: null,
    lower: null,
  };
  let upperTagFaded = false;
  let lowerTagFaded = false;
  let emphasizedMaSide: 'upper' | 'lower' | null = null;
  const costDisplay = ref<CostLineDisplay | null>(null);
  const costTagRect: { value: MiniTagRect | null } = { value: null };
  const costTagAnchor: { value: number | null } = { value: null };
  let costTagFaded = false;
  let emphasizedCost = false;
  let lastRenderedCostSig = '';
  let benchCrosshairIndex: number | null = null;
  let minuteCrosshairIndex: number | null = null;
  let lastRenderedBenchSig = '';
  let crosshairSubscribed = false;
  let hoverBoundEl: HTMLElement | null = null;

  function prevCloseValue(): number {
    const value = dataPrevClose ?? Number(unref(options.prevClose ?? 0));
    return value > 0 ? value : 0;
  }

  function positionCostValue(): number | null {
    if (isHistoricalMode()) return null;
    const raw = unref(options.positionCost);
    return typeof raw === 'number' && Number.isFinite(raw) && raw > 0 ? raw : null;
  }

  function resolvePricePrecision(): number {
    const fromChart = chart.value?.getSymbol()?.pricePrecision;
    if (typeof fromChart === 'number' && Number.isFinite(fromChart)) return fromChart;
    const lastClose = rawBars[rawBars.length - 1]?.close;
    return getQuotePrecision(unref(options.code), lastClose);
  }

  function clearNearbyMaInteraction() {
    miniTagRects.upper = null;
    miniTagRects.lower = null;
    upperTagFaded = false;
    lowerTagFaded = false;
    emphasizedMaSide = null;
  }

  function clearPositionCostInteraction() {
    costTagRect.value = null;
    costTagAnchor.value = null;
    costTagFaded = false;
    emphasizedCost = false;
  }

  function formatAxisPrice(value: number, precision: number): string {
    return formatPriceWithCommas(value, precision);
  }

  /**
   * 单点计算分时主图纵轴区间（createRange、createTicks 与顶部最近均线/持仓成本 inRange 共用，
   * 保证左右刻度、水平网格与画布内虚线/超界提示口径严格一致）。
   */
  function resolveMinutePriceRange(prev: number): MinutePriceRange {
    const limitRate = cnPriceLimitRate(
      unref(options.code),
      unref(options.market),
      unref(options.name),
    );
    const baseRange = symmetricMinuteRange(klineData.value, prev, { limitRate });
    let from = baseRange.from;
    let to = baseRange.to;
    if (settings.minuteShowNearbyMa) {
      const expanded = expandRangeWithNearbyMAs({ from, to }, prev, currentNearbyMAs, {
        limitRate: baseRange.limitRate,
      });
      from = expanded.from;
      to = expanded.to;
    }
    const cost = positionCostValue();
    if (cost !== null) {
      const expanded = expandRangeWithCostLine({ from, to }, prev, cost, {
        limitRate: baseRange.limitRate,
      });
      from = expanded.from;
      to = expanded.to;
    }
    const halfSpan = Math.max(to - prev, prev - from, baseRange.halfSpan);
    return {
      ...baseRange,
      from,
      to,
      halfSpan,
    };
  }

  function updateCostDisplay() {
    const cost = positionCostValue();
    if (cost === null) {
      if (costDisplay.value !== null) costDisplay.value = null;
      return;
    }
    const prev = prevCloseValue();
    const lastClose = rawBars[rawBars.length - 1]?.close;
    const currentPrice =
      typeof lastClose === 'number' && Number.isFinite(lastClose) && lastClose > 0
        ? lastClose
        : prev > 0
          ? prev
          : null;
    const precision = resolvePricePrecision();
    const expandedRange =
      prev > 0 && klineData.value.length > 0 ? resolveMinutePriceRange(prev) : null;
    costDisplay.value = buildCostLineDisplay({
      costPrice: cost,
      currentPrice,
      precision,
      range: expandedRange,
    });
  }

  function positionCostSignature(cost: number, label: string): string {
    return `${cost.toFixed(4)}|${label}|${settings.theme}|${costTagFaded ? 1 : 0}|${emphasizedCost ? 1 : 0}`;
  }

  function syncPositionCostIndicator(forceAxisRefresh = false) {
    updateCostDisplay();
    const c = chart.value;
    if (!c) return;

    const cost = positionCostValue();
    const existing = c.getIndicators({ paneId: CANDLE_PANE, name: POSITION_COST_INDICATOR });
    if (cost === null) {
      lastRenderedCostSig = '';
      clearPositionCostInteraction();
      if (existing.length > 0) {
        c.removeIndicator({ paneId: CANDLE_PANE, name: POSITION_COST_INDICATOR });
      }
      if (forceAxisRefresh || existing.length > 0) {
        applyPriceScale(true);
        if (settings.minuteShowNearbyMa) updateNearbyMaDisplay();
      }
      return;
    }

    const precision = resolvePricePrecision();
    const label = `成本 ${cost.toFixed(precision)}`;
    const sig = positionCostSignature(cost, label);
    if (!forceAxisRefresh && existing.length > 0 && sig === lastRenderedCostSig) {
      return;
    }
    lastRenderedCostSig = sig;

    const isDark = settings.theme === 'dark';
    const extendData: PositionCostExtendData = {
      costPrice: cost,
      label,
      color: costLineColor(settings.theme),
      isDark,
      tagBg: isDark ? 'rgba(22, 27, 34, 0.78)' : 'rgba(255, 255, 255, 0.86)',
      faded: costTagFaded,
      emphasized: emphasizedCost,
      tagRect: costTagRect,
      anchorX: costTagAnchor,
      avoidTagRects: miniTagRects,
    };

    if (existing.length === 0) {
      c.createIndicator({
        name: POSITION_COST_INDICATOR,
        paneId: CANDLE_PANE,
        extendData,
      } as any, true);
    } else {
      c.overrideIndicator({
        name: POSITION_COST_INDICATOR,
        paneId: CANDLE_PANE,
        extendData,
      } as any);
    }

    if (forceAxisRefresh) {
      applyPriceScale(true);
      if (settings.minuteShowNearbyMa) updateNearbyMaDisplay();
    }
  }

  function activeBenchOverlays(): BenchmarkIntradayOverlay[] {
    const list = unref(options.overlayBenchmarks);
    return Array.isArray(list) ? list.filter((ov) => ov.curve.points.length > 0) : [];
  }

  function benchOverlaySignature(overlays: BenchmarkIntradayOverlay[], stockHalfSpan: number): string {
    if (overlays.length === 0) return '';
    const parts = overlays.map((ov) => {
      const last = ov.curve.points[ov.curve.points.length - 1];
      return `${ov.id}:${ov.label}:${ov.kind}:${ov.curve.date}:${ov.curve.points.length}:${last?.[0] ?? ''}:${last?.[1] ?? ''}`;
    });
    return `${parts.join('|')}|${prevCloseValue().toFixed(4)}|${stockHalfSpan.toFixed(6)}|${settings.theme}|${settings.colorScheme}|${benchCrosshairIndex ?? -1}`;
  }

  function syncBenchOverlayIndicator(forceRefresh = false) {
    const c = chart.value;
    if (!c) return;
    const overlays = activeBenchOverlays();
    const prev = prevCloseValue();
    const existing = c.getIndicators({ paneId: CANDLE_PANE, name: BENCH_OVERLAY_INDICATOR });

    if (overlays.length === 0 || !(prev > 0)) {
      lastRenderedBenchSig = '';
      if (existing.length > 0) {
        c.removeIndicator({ paneId: CANDLE_PANE, name: BENCH_OVERLAY_INDICATOR });
      }
      return;
    }

    const stockHalfSpan = klineData.value.length > 0 ? resolveMinutePriceRange(prev).halfSpan : 0;
    const sig = benchOverlaySignature(overlays, stockHalfSpan);
    if (!forceRefresh && existing.length > 0 && sig === lastRenderedBenchSig) {
      return;
    }
    lastRenderedBenchSig = sig;

    const isDark = settings.theme === 'dark';
    const extendData: MinuteBenchOverlayExtendData = {
      overlays,
      prevClose: prev,
      stockHalfSpan,
      isDark,
      tagBg: isDark ? 'rgba(22, 27, 34, 0.82)' : 'rgba(255, 255, 255, 0.90)',
      crosshairIndex: benchCrosshairIndex,
    };

    if (existing.length === 0) {
      c.createIndicator({
        name: BENCH_OVERLAY_INDICATOR,
        paneId: CANDLE_PANE,
        extendData,
      } as any, true);
    } else {
      c.overrideIndicator({
        name: BENCH_OVERLAY_INDICATOR,
        paneId: CANDLE_PANE,
        extendData,
      } as any);
    }
  }

  function updateNearbyMaDisplay() {
    if (!settings.minuteShowNearbyMa || (!currentNearbyMAs.upper && !currentNearbyMAs.lower)) {
      if (nearbyMaDisplay.value.upper !== null || nearbyMaDisplay.value.lower !== null) {
        nearbyMaDisplay.value = { upper: null, lower: null };
      }
      return;
    }

    const prev = prevCloseValue();
    const precision = resolvePricePrecision();
    const expandedRange = prev > 0 && klineData.value.length > 0
      ? resolveMinutePriceRange(prev)
      : null;

    const toDisplay = (
      level: DailyMaLevel | null,
      side: 'upper' | 'lower',
    ): NearbyMaDisplayItem | null => {
      if (!level || !Number.isFinite(level.value) || level.value <= 0) return null;
      return {
        side,
        period: level.period,
        label: level.label,
        colorIndex: level.colorIndex,
        value: level.value,
        priceText: level.value.toFixed(precision),
        pctText: prev > 0 ? percentText(level.value, prev, 2) : '',
        inRange: expandedRange ? isMaInPriceRange(level, expandedRange) : true,
      };
    };

    nearbyMaDisplay.value = {
      upper: toDisplay(currentNearbyMAs.upper, 'upper'),
      lower: toDisplay(currentNearbyMAs.lower, 'lower'),
    };
  }

  function updateTagFade(nextUpper: boolean, nextLower: boolean, nextCost: boolean) {
    const maChanged = nextUpper !== upperTagFaded || nextLower !== lowerTagFaded;
    const costChanged = nextCost !== costTagFaded;
    if (!maChanged && !costChanged) return;
    upperTagFaded = nextUpper;
    lowerTagFaded = nextLower;
    costTagFaded = nextCost;
    if (maChanged && settings.minuteShowNearbyMa && (currentNearbyMAs.upper || currentNearbyMAs.lower)) {
      syncNearbyMaIndicator();
    }
    if (costChanged && positionCostValue() !== null) {
      syncPositionCostIndicator();
    }
  }

  function handleCrosshairChange(payload: unknown) {
    const cr = payload as { x?: number; y?: number; paneId?: string } | null | undefined;
    const link = options.boardLink;
    const axis = link?.axis.value;
    if (link && axis && cr?.paneId && typeof cr.x === 'number' && Number.isFinite(cr.x)) {
      const index = Math.max(0, Math.ceil((cr.x + (axis.shift ?? 0)) / axis.bar) - 1);
      const bar = klineData.value[index];
      const minute = bar ? tradingMinutesOfDay(new Date(bar.timestamp)) : minuteAt(axis, axis.left + cr.x);
      link.cursor.value = { source: 'minute', minute };
    } else {
      link?.clear('minute');
    }
    if (cr && cr.paneId === CANDLE_PANE && typeof cr.x === 'number' && chart.value) {
      const raw = (chart.value as unknown as {
        convertFromPixel?: (
          coord: { x: number; y?: number },
          filter?: { paneId?: string },
        ) => { dataIndex?: number } | Array<{ dataIndex?: number }>;
      }).convertFromPixel?.({ x: cr.x }, { paneId: CANDLE_PANE });
      const pt = Array.isArray(raw) ? raw[0] : raw;
      const nextIdx =
        pt && typeof pt.dataIndex === 'number' && Number.isFinite(pt.dataIndex) && pt.dataIndex >= 0
          ? pt.dataIndex
          : null;
      if (nextIdx !== minuteCrosshairIndex) {
        minuteCrosshairIndex = nextIdx;
        syncAvgPriceOverlay();
      }
      if (activeBenchOverlays().length > 0 && nextIdx !== benchCrosshairIndex) {
        benchCrosshairIndex = nextIdx;
        syncBenchOverlayIndicator();
      }
    } else {
      if (minuteCrosshairIndex !== null) {
        minuteCrosshairIndex = null;
        syncAvgPriceOverlay();
      }
      if (benchCrosshairIndex !== null && activeBenchOverlays().length > 0) {
        benchCrosshairIndex = null;
        syncBenchOverlayIndicator();
      }
    }

    const hasMa = settings.minuteShowNearbyMa && (currentNearbyMAs.upper || currentNearbyMAs.lower);
    const hasCost = positionCostValue() !== null;
    if (!hasMa && !hasCost) {
      updateTagFade(false, false, false);
      return;
    }
    if (!cr || cr.paneId !== CANDLE_PANE || typeof cr.x !== 'number' || typeof cr.y !== 'number') {
      updateTagFade(false, false, false);
      return;
    }
    const pt = { x: cr.x, y: cr.y };
    updateTagFade(
      hasMa ? isPointerNearRect(pt, miniTagRects.upper) : false,
      hasMa ? isPointerNearRect(pt, miniTagRects.lower) : false,
      hasCost ? isPointerNearRect(pt, costTagRect.value) : false,
    );
  }

  function handleChartMouseLeave() {
    options.boardLink?.clear('minute');
    updateTagFade(false, false, false);
    if (minuteCrosshairIndex !== null) {
      minuteCrosshairIndex = null;
      syncAvgPriceOverlay();
    }
    if (benchCrosshairIndex !== null) {
      benchCrosshairIndex = null;
      if (activeBenchOverlays().length > 0) {
        syncBenchOverlayIndicator();
      }
    }
  }

  function setHoveredNearbyMa(side: 'upper' | 'lower' | null) {
    if (emphasizedMaSide === side) return;
    emphasizedMaSide = side;
    if (settings.minuteShowNearbyMa && (currentNearbyMAs.upper || currentNearbyMAs.lower)) {
      syncNearbyMaIndicator();
    }
  }

  function setHoveredPositionCost(active: boolean) {
    if (emphasizedCost === active) return;
    emphasizedCost = active;
    if (positionCostValue() !== null) {
      syncPositionCostIndicator();
    }
  }

  function attachNearbyMaHoverListeners() {
    if (chart.value && !crosshairSubscribed) {
      chart.value.subscribeAction('onCrosshairChange', handleCrosshairChange);
      crosshairSubscribed = true;
    }
    const el = options.chartRef.value;
    if (el && hoverBoundEl !== el) {
      hoverBoundEl?.removeEventListener('mouseleave', handleChartMouseLeave);
      el.addEventListener('mouseleave', handleChartMouseLeave);
      hoverBoundEl = el;
    }
  }

  function detachNearbyMaHoverListeners() {
    if (crosshairSubscribed && chart.value) {
      chart.value.unsubscribeAction('onCrosshairChange', handleCrosshairChange);
      crosshairSubscribed = false;
    }
    if (hoverBoundEl) {
      hoverBoundEl.removeEventListener('mouseleave', handleChartMouseLeave);
      hoverBoundEl = null;
    }
    clearNearbyMaInteraction();
    clearPositionCostInteraction();
  }

  function recomputeNearbyMAs() {
    if (!settings.minuteShowNearbyMa || rawBars.length === 0 || dailyBarsForCurrent.length === 0) {
      currentNearbyMAs = { upper: null, lower: null };
      return;
    }
    const lastBar = rawBars[rawBars.length - 1];
    const sessionDate = sessionKeyOf(lastBar.timestamp);
    const priorCloses = extractPriorDailyCloses(dailyBarsForCurrent, sessionDate);
    const levels = computeDailyMAs(
      priorCloses,
      lastBar.close,
      nearbyMaPeriodsFor(unref(options.code)),
    );
    currentNearbyMAs = selectNearbyMAs(levels, lastBar.close);
  }

  function nearbyMaSignature(): string {
    const u = currentNearbyMAs.upper
      ? `${currentNearbyMAs.upper.period}:${currentNearbyMAs.upper.value.toFixed(4)}`
      : '-';
    const l = currentNearbyMAs.lower
      ? `${currentNearbyMAs.lower.period}:${currentNearbyMAs.lower.value.toFixed(4)}`
      : '-';
    return `${u}|${l}|${prevCloseValue().toFixed(4)}|${settings.theme}|${settings.colorScheme}|${upperTagFaded ? 1 : 0}${lowerTagFaded ? 1 : 0}|${emphasizedMaSide ?? '-'}`;
  }

  function syncNearbyMaIndicator(forceAxisRefresh = false) {
    updateNearbyMaDisplay();

    const c = chart.value;
    if (!c) return;
    const hasLevels = currentNearbyMAs.upper !== null || currentNearbyMAs.lower !== null;
    const shouldShow = settings.minuteShowNearbyMa && hasLevels;
    const existing = c.getIndicators({ paneId: CANDLE_PANE, name: NEARBY_MA_INDICATOR });

    if (!shouldShow) {
      lastRenderedMaSig = '';
      clearNearbyMaInteraction();
      if (existing.length > 0) {
        c.removeIndicator({ paneId: CANDLE_PANE, name: NEARBY_MA_INDICATOR });
      }
      if (forceAxisRefresh || existing.length > 0) {
        applyPriceScale(true);
      }
      return;
    }

    const sig = nearbyMaSignature();
    if (!forceAxisRefresh && existing.length > 0 && sig === lastRenderedMaSig) {
      return;
    }
    lastRenderedMaSig = sig;

    const colors = themeColors();
    const isDark = settings.theme === 'dark';
    const extendData: NearbyMaExtendData = {
      upper: currentNearbyMAs.upper,
      lower: currentNearbyMAs.lower,
      prevClose: prevCloseValue(),
      lineColors: colors.lineColors,
      isDark,
      tagBg: isDark ? 'rgba(22, 27, 34, 0.62)' : 'rgba(255, 255, 255, 0.68)',
      upperFaded: upperTagFaded,
      lowerFaded: lowerTagFaded,
      emphasizedSide: emphasizedMaSide,
      tagRects: miniTagRects,
    };

    if (existing.length === 0) {
      c.createIndicator({
        name: NEARBY_MA_INDICATOR,
        paneId: CANDLE_PANE,
        extendData,
      } as any, true);
    } else {
      c.overrideIndicator({
        name: NEARBY_MA_INDICATOR,
        paneId: CANDLE_PANE,
        extendData,
      } as any);
    }

    if (forceAxisRefresh) {
      applyPriceScale(true);
    }
  }

  async function ensureDailyBarsLoaded(epoch: number, forceRefetch = false) {
    if (!settings.minuteShowNearbyMa) return;
    const code = unref(options.code);
    const market = unref(options.market);
    if (!code || !market) return;

    const ds = settings.activeDatasource;
    const key = dailyCacheKey(ds, market, code);
    if (forceRefetch) {
      invalidateDailyKlineCache(ds, code, market);
    }
    if (!forceRefetch && dailyBarsLoadedKey === key && dailyBarsForCurrent.length > 0) {
      recomputeNearbyMAs();
      syncNearbyMaIndicator(true);
      return;
    }

    try {
      const bars = await fetchDailyKlineCached(ds, code, market);
      if (epoch !== dataEpoch || !settings.minuteShowNearbyMa) return;
      dailyBarsForCurrent = bars;
      dailyBarsLoadedKey = key;
      recomputeNearbyMAs();
      syncNearbyMaIndicator(true);
    } catch (e) {
      if (epoch !== dataEpoch) return;
      console.warn('[useMinuteChart] daily kline fetch for nearby MA failed:', e);
    }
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

    const buildAnchoredTicks = (
      params: AxisCreateTicksParams,
      formatValue: (value: number) => string,
    ): AxisTick[] => {
      const base = prevCloseValue();
      if (base <= 0) return params.defaultTicks;
      const { halfSpan } = resolveMinutePriceRange(base);
      const ticks = symmetricPriceTicks({
        prevClose: base,
        halfSpan,
        realFrom: params.range.realFrom,
        realRange: params.range.realRange,
        height: params.bounding.height,
        formatValue,
      });
      // 高主图最多保留 5 档对称刻度，避免出现 9 档密排遮挡分时价格线
      const cleanTicks = ticks.length === 9
        ? [ticks[0], ticks[2], ticks[4], ticks[6], ticks[8]]
        : ticks;
      return cleanTicks.length > 0 ? cleanTicks : params.defaultTicks;
    };

    const minutePriceTicks = (params: AxisCreateTicksParams): AxisTick[] => {
      const precision = resolvePricePrecision();
      return buildAnchoredTicks(params, (v) => formatAxisPrice(v, precision));
    };

    const minutePercentTicks = (params: AxisCreateTicksParams): AxisTick[] =>
      buildAnchoredTicks(params, (v) => percentText(v, prevCloseValue()));

    c.overrideYAxis({
      paneId: CANDLE_PANE,
      gap: { top: MINUTE_Y_AXIS_GAP.top, bottom: MINUTE_Y_AXIS_GAP.bottom },
      createRange: (params: AxisCreateRangeParams): AxisRange => {
        const base = prevCloseValue();
        if (base <= 0) return params.defaultRange;
        const { from, to } = resolveMinutePriceRange(base);
        return {
          from, to, range: to - from,
          realFrom: from, realTo: to, realRange: to - from,
          displayFrom: from, displayTo: to, displayRange: to - from,
        };
      },
      createTicks: minutePriceTicks,
    });

    // 显式指定 id 覆盖左轴刻度文本为涨跌幅%，保留上面同步写入的 gap 与 createRange
    c.overrideYAxis({
      id: PERCENT_AXIS_ID,
      paneId: CANDLE_PANE,
      createTicks: minutePercentTicks,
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

    if (activeBenchOverlays().length > 0) {
      syncBenchOverlayIndicator();
    }
  }

  // ---- 主图：价格线配色（与原型一致使用主题蓝曲线 + 轻渐变）+ 均价线 + 副图高度 ----

  let installedLineColor = '';

  function minuteLineColor(colors: ReturnType<typeof themeColors>): string {
    return colors.lineColor;
  }

  function avgPriceExtendData() {
    const colors = themeColors();
    const isDark = settings.theme === 'dark';
    return {
      accentColor: colors.lineColor,
      dividerColor: isDark ? 'rgba(201, 209, 217, 0.14)' : 'rgba(15, 23, 42, 0.08)',
      ringColor: isDark ? '#161b22' : '#ffffff',
      crosshairIndex: minuteCrosshairIndex,
      barMinutes: rawBars.length > 0 ? inferBarMinutes(rawBars) : 1,
    };
  }

  function syncAvgPriceOverlay() {
    const c = chart.value;
    if (!c) return;
    if (c.getIndicators({ paneId: CANDLE_PANE, name: AVG_PRICE_INDICATOR }).length === 0) return;
    c.overrideIndicator({
      name: AVG_PRICE_INDICATOR,
      paneId: CANDLE_PANE,
      extendData: avgPriceExtendData(),
      styles: { lines: [{ color: themeColors().avgLineColor, size: 1.25 }] },
    } as any);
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
          lineSize: 1.65,
          lineColor: color,
          backgroundColor: [
            { offset: 0, color: hexToRgba(color, 0.01) },
            { offset: 1, color: hexToRgba(color, 0.17) },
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

  let lastRenderedHourlySig = '';

  function hourlyVolumeSignature(slots: HourlyVolumeSlot[], barMinutes: number): string {
    const body = slots
      .map((s) => `${s.started ? 1 : 0}:${s.volume ?? '-'}:${s.changePct === null ? '-' : s.changePct.toFixed(4)}`)
      .join('|');
    return `${barMinutes}|${body}|${settings.theme}|${settings.colorScheme}`;
  }

  function syncHourlyVolumeIndicator(force = false) {
    const c = chart.value;
    if (!c) return;
    const existing = c.getIndicators({ paneId: VOLUME_PANE_ID, name: HOURLY_VOL_INDICATOR });

    if (rawBars.length === 0) {
      lastRenderedHourlySig = '';
      if (existing.length > 0) {
        c.removeIndicator({ paneId: VOLUME_PANE_ID, name: HOURLY_VOL_INDICATOR });
      }
      return;
    }

    const barMinutes = inferBarMinutes(rawBars);
    const slots = computeHourlyVolumes(rawBars, unref(options.volumeCompare));
    const sig = hourlyVolumeSignature(slots, barMinutes);
    if (!force && existing.length > 0 && sig === lastRenderedHourlySig) return;
    lastRenderedHourlySig = sig;

    const colors = themeColors();
    const isDark = settings.theme === 'dark';
    const extendData: HourlyVolExtendData = {
      slots,
      barMinutes,
      textColor: isDark ? '#c9d1d9' : '#24292f',
      upColor: colors.up,
      downColor: colors.down,
      neutralColor: colors.noChange,
      dividerColor: isDark ? 'rgba(201, 209, 217, 0.22)' : 'rgba(31, 35, 40, 0.18)',
      badgeBg: isDark ? 'rgba(22, 27, 34, 0.84)' : 'rgba(255, 255, 255, 0.88)',
      badgeBorder: isDark ? 'rgba(139, 148, 158, 0.28)' : 'rgba(31, 35, 40, 0.14)',
    };

    if (existing.length === 0) {
      c.createIndicator({
        name: HOURLY_VOL_INDICATOR,
        paneId: VOLUME_PANE_ID,
        extendData,
      } as any, true);
    } else {
      c.overrideIndicator({
        name: HOURLY_VOL_INDICATOR,
        paneId: VOLUME_PANE_ID,
        extendData,
      } as any);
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
        extendData: avgPriceExtendData(),
        styles: { lines: [{ color: themeColors().avgLineColor, size: 1.25 }] },
      } as any, true);
    }
    if (c.getIndicators({ paneId: VOLUME_PANE_ID, name: 'VOL' }).length === 0) {
      c.createIndicator(volIndicatorConfig(VOLUME_PANE_ID, [], { shareVolumeText: true }) as any, false);
      c.setPaneOptions({
        id: VOLUME_PANE_ID,
        order: 1,
      });
      // 顶部留白容纳「成交量」图例 + 每小时成交量胶囊行，底部贴零轴不浪费高度；
      // 刻度统一按「手/万」口径并避让顶部胶囊行。
      c.overrideYAxis({
        paneId: VOLUME_PANE_ID,
        gap: { top: 0.45, bottom: 0.02 },
        createTicks: (params: AxisCreateTicksParams) =>
          filterSubPaneTicks(params.defaultTicks, params.bounding.height, {
            topSafePx: Math.min(34, Math.round(params.bounding.height * 0.48)),
            bottomSafePx: 6,
          }),
        displayValueToText: (value: number) => formatVolumeCompact(value),
      } as YAxisOverride & { displayValueToText: (value: number) => string });
    }
    applySubPaneHeights(true);
  }

  function applyMinuteThemeStyles() {
    const c = chart.value;
    if (!c) return;
    applyMinuteLineStyle(true);
    syncAvgPriceOverlay();
    if (c.getIndicators({ paneId: VOLUME_PANE_ID, name: 'VOL' }).length > 0) {
      c.overrideIndicator(volIndicatorConfig(VOLUME_PANE_ID, [], { shareVolumeText: true }) as any);
    }
    if (c.getIndicators({ paneId: COMPARE_PANE_ID }).length > 0) {
      c.overrideIndicator(compareCumIndicatorConfig() as any);
      c.overrideIndicator(compareRatioIndicatorConfig() as any);
    }
    syncHourlyVolumeIndicator(true);
    syncNearbyMaIndicator();
    syncPositionCostIndicator();
    syncBenchOverlayIndicator();
  }

  watch(() => [settings.theme, settings.colorScheme], applyMinuteThemeStyles);

  watch(() => settings.minuteShowNearbyMa, (enabled) => {
    if (!chart.value) return;
    if (enabled) {
      if (rawBars.length > 0) {
        if (isHistoricalMode()) {
          const histDaily = unref(options.historicalDailyBars);
          dailyBarsForCurrent = histDaily && histDaily.length > 0 ? histDaily : [];
          recomputeNearbyMAs();
          syncNearbyMaIndicator(true);
          return;
        }
        void ensureDailyBarsLoaded(dataEpoch);
      }
    } else {
      currentNearbyMAs = { upper: null, lower: null };
      syncNearbyMaIndicator(true);
      updateCostDisplay();
    }
  });

  watch(() => settings.activeDatasource, () => {
    if (isHistoricalMode() || !settings.minuteShowNearbyMa || !chart.value || rawBars.length === 0) return;
    void ensureDailyBarsLoaded(dataEpoch);
  });

  if (options.prevClose) {
    watch(() => unref(options.prevClose), () => {
      applyPriceScale();
      applyMinuteLineStyle();
      if (settings.minuteShowNearbyMa) {
        syncNearbyMaIndicator();
      }
      syncPositionCostIndicator();
    });
  }

  if (options.positionCost !== undefined) {
    watch(() => unref(options.positionCost), () => {
      syncPositionCostIndicator(true);
    });
  }

  if (options.overlayBenchmarks !== undefined) {
    watch(
      () => {
        const list = activeBenchOverlays();
        return list
          .map((ov) => {
            const last = ov.curve.points[ov.curve.points.length - 1];
            return `${ov.id}:${ov.label}:${ov.kind}:${ov.curve.date}:${ov.curve.points.length}:${last?.[0] ?? ''}:${last?.[1] ?? ''}`;
          })
          .join('|');
      },
      () => {
        syncBenchOverlayIndicator(true);
      },
    );
  }

  if (options.historicalBars !== undefined) {
    watch(() => unref(options.historicalBars), (next) => {
      if (next === undefined) return;
      applyHistoricalBars();
    });
  }

  if (options.historicalDailyBars !== undefined) {
    watch(() => unref(options.historicalDailyBars), (next) => {
      if (!isHistoricalMode() || !chart.value || rawBars.length === 0) return;
      dailyBarsForCurrent = next && next.length > 0 ? next : [];
      recomputeNearbyMAs();
      syncNearbyMaIndicator(true);
    });
  }

  // 今昨对比数据异步到达或 15s 刷新后，重挂对比字段、更新每小时较昨%并同步第二副图
  if (options.volumeCompare) {
    watch(() => unref(options.volumeCompare), () => {
      if (!chart.value || rawBars.length === 0) return;
      rebuildAttachedBars();
      syncComparePane();
      chart.value.setDataLoader(dataLoader);
      markRenderedSession();
      applySessionAxis();
      syncHourlyVolumeIndicator();
    });
  }

  // 切换「今昨成交比显示 5 日均线」时仅在本地重挂字段并同步右轴，不触发网络重拉
  watch(() => settings.minuteShowCompareAvg5, () => {
    if (!chart.value || rawBars.length === 0 || !unref(options.volumeCompare)) return;
    rebuildAttachedBars();
    syncComparePane();
    chart.value.setDataLoader(dataLoader);
    markRenderedSession();
    applySessionAxis();
  });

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
        const hasLeading = (bars: readonly KCLineData[]) =>
          bars.some((b) => typeof (b as KCLineData & { leadingPrice?: number }).leadingPrice === 'number');
        const prevLeadingAttached = hasLeading(rawBars);
        const nextLeadingAttached = hasLeading(validBars);
        const prevLast = rawBars[rawBars.length - 1];
        const prevLastLeadingCorrected =
          nextLeadingAttached &&
          prevLast !== undefined &&
          validBars.length > rawBars.length &&
          validBars.find((b) => b.timestamp === prevLast.timestamp)?.avgPrice !== prevLast.avgPrice;
        const leadingReload = nextLeadingAttached !== prevLeadingAttached || prevLastLeadingCorrected;

        rawBars = validBars;
        const prevCompareAttached = compareAttached;
        rebuildAttachedBars();
        dataPrevClose = sessionPrevClose(data);
        // 在推入新 bar 触发纵轴重算之前先更新最近均线，保证 createRange/createTicks 首帧即看到最新均线
        if (settings.minuteShowNearbyMa && !reset && dailyBarsForCurrent.length > 0) {
          recomputeNearbyMAs();
        }

        const newLast = klineData.value[klineData.value.length - 1];
        if (chart.value && (reset || !barSubscriber || compareAttached !== prevCompareAttached || leadingReload)) {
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
        syncHourlyVolumeIndicator();
        syncPositionCostIndicator();
        syncBenchOverlayIndicator();
        if (settings.minuteShowNearbyMa) {
          if (reset) {
            void ensureDailyBarsLoaded(epoch, true);
          } else if (dailyBarsForCurrent.length > 0) {
            syncNearbyMaIndicator();
          } else {
            void ensureDailyBarsLoaded(epoch);
          }
        }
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

  function resetOverlayState(clearCostDisplay = false) {
    dailyBarsForCurrent = [];
    dailyBarsLoadedKey = '';
    currentNearbyMAs = { upper: null, lower: null };
    clearNearbyMaInteraction();
    clearPositionCostInteraction();
    nearbyMaDisplay.value = { upper: null, lower: null };
    if (clearCostDisplay) costDisplay.value = null;
    lastRenderedMaSig = '';
    lastRenderedCostSig = '';
    lastRenderedHourlySig = '';
    lastRenderedBenchSig = '';
    benchCrosshairIndex = null;
  }

  function renderSessionBars(code: string, forceNearbyMaSync: boolean) {
    if (!chart.value) return;
    chart.value.setSymbol({ ticker: code, name: unref(options.name) || code });
    chart.value.setPeriod(periodToKlinecharts('minute'));
    syncComparePane();
    chart.value.setDataLoader(dataLoader);
    syncPrecision(klineData.value);
    markRenderedSession();
    applySessionAxis();
    applyPriceScale(true);
    applyMinuteLineStyle(true);
    syncAvgPriceOverlay();
    syncHourlyVolumeIndicator(true);
    syncNearbyMaIndicator(forceNearbyMaSync);
    syncPositionCostIndicator();
    syncBenchOverlayIndicator(true);
  }

  /** 历史只读模式：直接将外部传入的该日分钟序列渲染到图表，不发 IPC、不截断、不启定时器 */
  function applyHistoricalBars() {
    stopAutoRefresh();
    dataEpoch += 1;
    if (abortController) {
      abortController.abort();
      abortController = null;
    }
    loading.value = false;
    error.value = '';

    const bars = unref(options.historicalBars) ?? [];
    rawBars = bars.length > 0 ? mapMinuteBars(bars) : [];
    dataPrevClose = bars.length > 0 ? sessionPrevClose(bars) : null;
    rebuildAttachedBars();

    const histDaily = unref(options.historicalDailyBars);
    resetOverlayState(true);
    dailyBarsForCurrent = histDaily && histDaily.length > 0 ? histDaily : [];
    if (settings.minuteShowNearbyMa && rawBars.length > 0 && dailyBarsForCurrent.length > 0) {
      recomputeNearbyMAs();
    }

    renderSessionBars(unref(options.code), true);
  }

  async function loadData() {
    if (isHistoricalMode()) {
      applyHistoricalBars();
      return;
    }
    stopAutoRefresh();
    dataEpoch += 1;
    const epoch = dataEpoch;
    if (abortController) {
      abortController.abort();
    }
    abortController = new AbortController();
    const { signal } = abortController;

    loading.value = true;
    error.value = '';

    const code = unref(options.code);
    const market = unref(options.market);
    const ds = settings.activeDatasource;
    const targetDailyKey = dailyCacheKey(ds, market, code);

    // 切股先清空上一只标的的均线与成本交互状态，避免旧参考线闪在新标的分时图上
    resetOverlayState();

    // 开启「最近均线」时与分时并行拉日 K，不拖慢分时图首帧呈现
    const cachedDaily = settings.minuteShowNearbyMa ? readFreshDailyKlineCache(ds, code, market) : null;
    const dailyPromise = settings.minuteShowNearbyMa && !cachedDaily
      ? fetchDailyKlineCached(ds, code, market).catch((e) => {
          console.warn('[useMinuteChart] daily kline fetch for nearby MA failed:', e);
          return [] as KLineData[];
        })
      : null;

    try {
      const data = await invoke<MinuteData[]>('get_intraday', {
        code,
        market,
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

      if (cachedDaily && settings.minuteShowNearbyMa) {
        dailyBarsForCurrent = cachedDaily;
        dailyBarsLoadedKey = targetDailyKey;
        recomputeNearbyMAs();
      }

      if (signal.aborted) return;
      renderSessionBars(code, false);

      if (dailyPromise) {
        void dailyPromise.then((bars) => {
          if (epoch !== dataEpoch || !settings.minuteShowNearbyMa || !chart.value || rawBars.length === 0) {
            return;
          }
          dailyBarsForCurrent = bars;
          dailyBarsLoadedKey = targetDailyKey;
          recomputeNearbyMAs();
          syncNearbyMaIndicator(true);
          updateCostDisplay();
        });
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
    lastRenderedMaSig = '';
    lastRenderedCostSig = '';
    lastRenderedHourlySig = '';
    chart.value.overrideXAxis({ createTicks: minuteAxisTicks });
    chart.value.setScrollEnabled(false);
    chart.value.setZoomEnabled(false);
    syncMinuteIndicators();
    applyMinuteLineStyle(true);
    applyPriceScale();
    syncPositionCostIndicator();
    syncBenchOverlayIndicator();
    attachNearbyMaHoverListeners();
    observeResize();
  }

  function disposeChart() {
    if (options.boardLink) {
      options.boardLink.axis.value = undefined;
      options.boardLink.clear();
    }
    stopAutoRefresh();
    barSubscriber = null;
    lastRenderedMaSig = '';
    lastRenderedCostSig = '';
    lastRenderedHourlySig = '';
    lastRenderedBenchSig = '';
    benchCrosshairIndex = null;
    detachNearbyMaHoverListeners();
    nearbyMaDisplay.value = { upper: null, lower: null };
    costDisplay.value = null;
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
    nearbyMaDisplay,
    setHoveredNearbyMa,
    costDisplay,
    setHoveredPositionCost,
    initChart,
    loadData,
    disposeChart,
  };
}
