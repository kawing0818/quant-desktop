// src/utils/volumeCompare.ts
import type { VolumeCompareData } from '@/types';

const CST_OFFSET_MS = 8 * 3600 * 1000;

/** 挂到每根分时 bar 上的今昨成交对比字段。 */
export interface VolumeCompareFields {
  vcTodayVol?: number;
  vcPrevVol?: number;
  vcAvg5Vol?: number;
  vcRatio?: number | null;
  vcTurnoverDelta?: number | null;
}

export interface AttachedVolumeCompare<T> {
  /** 是否成功对齐到了对应交易日的对比数据（日期不匹配或无数据时为 false） */
  attached: boolean;
  bars: Array<T & VolumeCompareFields>;
  /** 今昨累计成交量的全局最大值（股），用于右轴范围 */
  maxCumVol: number;
  /** 今/昨比值的全局最大值，用于左轴范围 */
  maxRatio: number;
}

/** 将 UTC 毫秒时间戳转换为北京时间（UTC+8）的 `YYYY-MM-DD`。 */
export function extractBeijingDate(timestampMs: number): string {
  const d = new Date(timestampMs + CST_OFFSET_MS);
  const y = d.getUTCFullYear();
  const m = String(d.getUTCMonth() + 1).padStart(2, '0');
  const day = String(d.getUTCDate()).padStart(2, '0');
  return `${y}-${m}-${day}`;
}

/** 将 UTC 毫秒时间戳转换为北京时间（UTC+8）的 `HHMM` 整数（如 `930`、`1459`）。 */
export function extractBeijingHHMM(timestampMs: number): number {
  const d = new Date(timestampMs + CST_OFFSET_MS);
  return d.getUTCHours() * 100 + d.getUTCMinutes();
}

/**
 * 将后端返回的「今昨成交比」分时序列按 `<= hhmm` 挂载到前端分时 bar 上。
 *
 * - 校验交易日是否一致：分时主图若走新浪备用源且交易日与腾讯对比日错位，不强行拼合；
 * - 双指针按 `<= hhmm` 对齐：同时兼容腾讯 1 分钟分时与新浪 5 分钟分时；
 * - 昨日同期累计量为 0 时比值置 `null`（不产出 Infinity / NaN）。
 */
export function attachVolumeCompare<T extends { timestamp: number }>(
  bars: T[],
  compare: VolumeCompareData | null | undefined,
  options?: { showAvg5?: boolean },
): AttachedVolumeCompare<T> {
  const showAvg5 = options?.showAvg5 ?? true;
  if (!bars.length || !compare || !compare.points.length) {
    return { attached: false, bars: bars.map((b) => ({ ...b })), maxCumVol: 0, maxRatio: 0 };
  }

  const barDate = extractBeijingDate(bars[0].timestamp);
  if (barDate !== compare.date) {
    return { attached: false, bars: bars.map((b) => ({ ...b })), maxCumVol: 0, maxRatio: 0 };
  }

  const pts = compare.points;
  let ptr = 0;
  let maxCumVol = 0;
  let maxRatio = 0;
  let matchedCount = 0;

  const out: Array<T & VolumeCompareFields> = bars.map((bar) => {
    const hhmm = extractBeijingHHMM(bar.timestamp);
    while (ptr + 1 < pts.length && pts[ptr + 1].hhmm <= hhmm) {
      ptr += 1;
    }
    if (pts[ptr].hhmm > hhmm) {
      return { ...bar };
    }
    const p = pts[ptr];
    matchedCount += 1;
    const vcTodayVol = p.today_volume;
    const vcPrevVol = p.prev_volume;
    const vcAvg5Vol =
      showAvg5 && typeof p.avg5_volume === 'number' && Number.isFinite(p.avg5_volume)
        ? p.avg5_volume
        : undefined;
    const vcRatio = vcPrevVol > 0 ? vcTodayVol / vcPrevVol : null;
    const vcTurnoverDelta =
      p.today_turnover != null && p.prev_turnover != null
        ? p.today_turnover - p.prev_turnover
        : null;

    if (vcTodayVol > maxCumVol) maxCumVol = vcTodayVol;
    if (vcPrevVol > maxCumVol) maxCumVol = vcPrevVol;
    if (vcAvg5Vol !== undefined && vcAvg5Vol > maxCumVol) maxCumVol = vcAvg5Vol;
    if (vcRatio != null && vcRatio > maxRatio) maxRatio = vcRatio;

    return {
      ...bar,
      vcTodayVol,
      vcPrevVol,
      vcAvg5Vol,
      vcRatio,
      vcTurnoverDelta,
    };
  });

  return {
    attached: matchedCount > 0,
    bars: out,
    maxCumVol,
    maxRatio,
  };
}

/**
 * 计算今昨成交比双 Y 轴的合理上界：
 * - 右轴（累计成交量）：`[0, maxCumVol * 1.05]`，顶部留 5% 呼吸感；
 * - 左轴（今/昨比值）：`[0, max(maxRatio * 1.08, 1.2)]`，保证 1.000 基准线始终位于视野内。
 */
export function calcCompareAxisBounds(maxCumVol: number, maxRatio: number): {
  cumMax: number;
  ratioMax: number;
} {
  const cumMax = maxCumVol > 0 ? maxCumVol * 1.05 : 100;
  const ratioMax = Math.max(maxRatio > 0 ? maxRatio * 1.08 : 1.2, 1.2);
  return { cumMax, ratioMax };
}
