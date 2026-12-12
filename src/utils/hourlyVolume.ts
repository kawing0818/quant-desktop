// src/utils/hourlyVolume.ts
import type { VolumeCompareData, VolumeComparePoint } from '@/types';
import { sessionKeyOf } from './minuteBars';

/** A 股标准 4 个 1 小时交易时段定义（共 240 分钟）。 */
export interface TradingHourDef {
  index: 0 | 1 | 2 | 3;
  /** 交易日分钟轴上的起止（0–240） */
  startMinute: number;
  endMinute: number;
  /** 落入本小时段的 bar / 对比点 HHMM 闭区间 */
  startHhmm: number;
  endHhmm: number;
  /** 上一时段结束时的 HHMM；首小时为 null（累计基准为 0） */
  prevEndHhmm: number | null;
  label: string;
}

export const TRADING_HOUR_DEFS: readonly TradingHourDef[] = [
  { index: 0, startMinute: 0, endMinute: 60, startHhmm: 930, endHhmm: 1030, prevEndHhmm: null, label: '09:30-10:30' },
  { index: 1, startMinute: 60, endMinute: 120, startHhmm: 1031, endHhmm: 1130, prevEndHhmm: 1030, label: '10:30-11:30' },
  { index: 2, startMinute: 120, endMinute: 180, startHhmm: 1300, endHhmm: 1400, prevEndHhmm: 1130, label: '13:00-14:00' },
  { index: 3, startMinute: 180, endMinute: 240, startHhmm: 1401, endHhmm: 1500, prevEndHhmm: 1400, label: '14:00-15:00' },
];

export interface HourlyVolumeSlot {
  index: 0 | 1 | 2 | 3;
  startMinute: number;
  endMinute: number;
  label: string;
  /** 本小时段是否已经开始；未到时段为 false，画布上留空 */
  started: boolean;
  /** 本小时段是否正在进行中（最新 bar 落在本时段且未到时段终点） */
  inProgress: boolean;
  /** 本小时合计成交量（股）；未到时段为 null */
  volume: number | null;
  /**
   * 较昨日同小时（已进行到同一分钟）成交量变化百分比：
   * `+18.4` 表示放量 18.4%，`-12.3` 表示缩量 12.3%；无对比数据或昨日同小时为 0 时为 null。
   */
  changePct: number | null;
}

export interface HourlyChangePctDisplay {
  text: string;
  tone: 'up' | 'down' | 'neutral';
}

/**
 * 与 `minuteBars.ts` / `minuteAxis.ts` 保持同一口径：
 * bar 的 timestamp 是数据源时刻按本机时区构造的，读 `getHours()*100 + getMinutes()`
 * 可在任意运行环境（UTC+8 或 CI UTC）准确还原 `HHMM`。
 */
function barLocalHHMM(timestampMs: number): number {
  const d = new Date(timestampMs);
  return d.getHours() * 100 + d.getMinutes();
}

/** 将 HHMM 归入 4 个小时段索引 0..3。 */
export function hourSlotIndexOf(hhmm: number): 0 | 1 | 2 | 3 {
  if (hhmm <= 1030) return 0;
  if (hhmm <= 1130) return 1;
  if (hhmm <= 1400) return 2;
  return 3;
}

/** 在按 hhmm 升序排列的对比点里找 `<= maxHhmm` 的最后一个点。 */
function lastPointAtOrBefore(
  points: readonly VolumeComparePoint[],
  maxHhmm: number,
): VolumeComparePoint | null {
  let lo = 0;
  let hi = points.length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid].hhmm <= maxHhmm) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans >= 0 ? points[ans] : null;
}

/**
 * 汇总分时图 4 个 1 小时交易段的成交量，并在有同交易日「今昨成交比」数据时
 * 计算较昨日同小时（截至同一分钟）的增减百分比。
 *
 * - 未到的时段返回 `started: false, volume: null, changePct: null`（图上留空）；
 * - 进行中的小时按同一分钟口径比较（如 10:50 时比较今日 10:30–10:50 与昨日 10:30–10:50），
 *   避免拿半小时量去比昨日整小时量造成恒为大幅缩量的误判；
 * - 有同日 `volumeCompare` 时优先从其累计序列求差，保证 4 小时之和严格等于下方
 *   「今昨成交比」的今日累计量，且与 `changePct` 同源；无对比数据或 15s 轮询尚未追上
 *   新进入的小时时，平滑回退到分时 bar 成交量累加。
 */
export function computeHourlyVolumes(
  bars: readonly { timestamp: number; volume?: number }[],
  volumeCompare?: VolumeCompareData | null,
): HourlyVolumeSlot[] {
  if (bars.length === 0) {
    return TRADING_HOUR_DEFS.map((def) => ({
      index: def.index,
      startMinute: def.startMinute,
      endMinute: def.endMinute,
      label: def.label,
      started: false,
      inProgress: false,
      volume: null,
      changePct: null,
    }));
  }

  const barSums = [0, 0, 0, 0];
  const barCounts = [0, 0, 0, 0];
  let latestBarHhmm = -1;

  for (const bar of bars) {
    const hhmm = barLocalHHMM(bar.timestamp);
    if (hhmm > latestBarHhmm) latestBarHhmm = hhmm;
    const idx = hourSlotIndexOf(hhmm);
    barCounts[idx] += 1;
    const vol = typeof bar.volume === 'number' && Number.isFinite(bar.volume) && bar.volume > 0
      ? bar.volume
      : 0;
    barSums[idx] += vol;
  }

  const barDate = sessionKeyOf(bars[0].timestamp);
  const comparePts =
    volumeCompare && volumeCompare.points.length > 0 && volumeCompare.date === barDate
      ? volumeCompare.points
      : null;

  return TRADING_HOUR_DEFS.map((def) => {
    const started = barCounts[def.index] > 0 || latestBarHhmm >= def.startHhmm;
    if (!started) {
      return {
        index: def.index,
        startMinute: def.startMinute,
        endMinute: def.endMinute,
        label: def.label,
        started: false,
        inProgress: false,
        volume: null,
        changePct: null,
      };
    }

    const inProgress = latestBarHhmm < def.endHhmm;

    if (comparePts) {
      const basePt = def.prevEndHhmm !== null ? lastPointAtOrBefore(comparePts, def.prevEndHhmm) : null;
      const baseToday = basePt ? basePt.today_volume : 0;
      const basePrev = basePt ? basePt.prev_volume : 0;
      const endPt = lastPointAtOrBefore(comparePts, def.endHhmm);

      if (endPt && endPt.hhmm >= def.startHhmm) {
        const todayVol = Math.max(0, endPt.today_volume - baseToday);
        const prevVol = Math.max(0, endPt.prev_volume - basePrev);

        // 13:00 整点分时快照常尚未产生午盘成交（todayVol === 0），而 5s 分时 bar 已拿到 13:01 时，
        // 避免在 15s 对比轮询追上前短暂把第 3 小时显示成 0。
        if (endPt.hhmm === 1300 && todayVol === 0 && barSums[def.index] > 0) {
          return {
            index: def.index,
            startMinute: def.startMinute,
            endMinute: def.endMinute,
            label: def.label,
            started: true,
            inProgress,
            volume: barSums[def.index],
            changePct: null,
          };
        }

        const changePct = prevVol > 0 ? ((todayVol - prevVol) / prevVol) * 100 : null;
        return {
          index: def.index,
          startMinute: def.startMinute,
          endMinute: def.endMinute,
          label: def.label,
          started: true,
          inProgress,
          volume: todayVol,
          changePct,
        };
      }
    }

    return {
      index: def.index,
      startMinute: def.startMinute,
      endMinute: def.endMinute,
      label: def.label,
      started: true,
      inProgress,
      volume: barSums[def.index],
      changePct: null,
    };
  });
}

/**
 * 格式化较昨日同小时变化百分比（取整到整数百分比）：
 * - `+18%`（放量，up 色）
 * - `-12%`（缩量，down 色）
 * - `0%`（持平，neutral 色；避免出现 `-0%` 或 `+0%`）
 */
export function formatHourlyChangePct(pct: number | null | undefined): HourlyChangePctDisplay | null {
  if (pct == null || !Number.isFinite(pct)) return null;
  const rounded = Math.round(pct);
  if (rounded === 0) return { text: '0%', tone: 'neutral' };
  if (rounded > 0) return { text: `+${rounded}%`, tone: 'up' };
  return { text: `${rounded}%`, tone: 'down' };
}

/**
 * 计算 4 个小时分区在画布上的精确横向边界（像素），与分时横轴格子对齐：
 * - `bounds`: 5 个端点 `[x0, x1, x2, x3, x4]`，第 `i` 小时段区间为 `[bounds[i], bounds[i+1]]`
 * - `dividers`: 3 条内部竖向分区线 `[x1, x2, x3]`（对应 10:30、11:30/13:00、14:00）
 */
export function hourlyPartitionCoords(
  plotLeft: number,
  plotWidth: number,
  barSpace: number,
  barMinutes: number,
): { bounds: [number, number, number, number, number]; dividers: [number, number, number] } {
  const xAt = (minute: number) =>
    plotLeft + Math.min(plotWidth, Math.max(0, barSpace * (minute / barMinutes)));
  const x0 = plotLeft;
  const x1 = xAt(60);
  const x2 = xAt(120);
  const x3 = xAt(180);
  const x4 = plotLeft + plotWidth;
  return {
    bounds: [x0, x1, x2, x3, x4],
    dividers: [x1, x2, x3],
  };
}
