// src/utils/boardStrength.ts — 独立振幅比例大盘分时曲线对齐与基准指数映射
import type { BenchmarkIntradayCurve } from '@/types';

export interface AlignedIntradayPoint {
  pct: number;
  mappedPrice: number;
}

function isFiniteNum(v: number | null | undefined): v is number {
  return typeof v === 'number' && Number.isFinite(v);
}

function pad2(n: number): string {
  return String(n).padStart(2, '0');
}

/** 格式化为与 `minuteBars.ts` 同口径的本地日期键 `YYYY-MM-DD`。 */
function localDateKey(timestampMs: number): string {
  const d = new Date(timestampMs);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

/** 格式化为与 `BenchmarkIntradayCurve.points` 同口径的本地分时键 `YYYY-MM-DD HH:mm`。 */
function localMinuteKey(timestampMs: number): string {
  const d = new Date(timestampMs);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

/** 格式化带符号百分比（0 -> `0.00%`，空值 -> `--`）。 */
export function formatSignedPct(v: number | null | undefined, digits = 2): string {
  if (!isFiniteNum(v)) return '--';
  const rounded = Number(v.toFixed(digits));
  if (Object.is(rounded, -0) || rounded === 0) {
    return `${(0).toFixed(digits)}%`;
  }
  const sign = rounded > 0 ? '+' : '';
  return `${sign}${rounded.toFixed(digits)}%`;
}

export const formatSignedExcess = formatSignedPct;

/** Normalize a CN code to exchange-prefixed lowercase (`sh`/`sz`/`bj` + 6 digits) when possible. */
function normalizeCnCode(code: string): string {
  const s = code.trim().replace(/^s_/, '');
  if (s.startsWith('sh') || s.startsWith('sz') || s.startsWith('bj')) return s;
  if (/^\d{6}$/.test(s)) {
    const pfx = s.startsWith('6') || s.startsWith('5') || s.startsWith('9') ? 'sh' : 'sz';
    return `${pfx}${s}`;
  }
  return s;
}

const CHINEXT_ETFS = new Set(['sz159915', 'sz159949', 'sz159977', 'sz159952']);

/** Map a canonical CN symbol to its benchmark index code (mirrors Rust `universe.rs::benchmark_index_for`). */
export function benchmarkForRadar(code: string): string {
  const canonical = normalizeCnCode(code);
  if (canonical.startsWith('sh588') || canonical.startsWith('sh68')) return 'sh000688';
  if (canonical.startsWith('sz30') || CHINEXT_ETFS.has(canonical)) return 'sz399006';
  if (canonical.startsWith('bj')) return 'bj899050';
  return 'sh000001';
}

/**
 * 按独立振幅比例将大盘当日分时涨跌幅曲线对齐到个股分时 `bars`。
 */
export function alignIndependentMarketCurve(
  bars: readonly { timestamp: number }[],
  prevClose: number,
  stockHalfSpan: number,
  curve: BenchmarkIntradayCurve,
  fillRatio = 0.68,
  minSpanPct = 0.5,
): Array<AlignedIntradayPoint | null> {
  if (
    bars.length === 0 ||
    !(prevClose > 0) ||
    !(stockHalfSpan > 0) ||
    !Number.isFinite(stockHalfSpan) ||
    curve.points.length === 0 ||
    !curve.date
  ) {
    return bars.map(() => null);
  }

  const exact = new Map<string, number>();
  const sortedKeys: string[] = [];
  const sortedVals: number[] = [];
  let maxAbsPct = 0;

  for (const [rawTime, rawPct] of curve.points) {
    if (!rawTime || !isFiniteNum(rawPct)) continue;
    const key = rawTime.slice(0, 16);
    if (!key.startsWith(curve.date)) continue;
    exact.set(key, rawPct);
    if (sortedKeys.length === 0 || key > sortedKeys[sortedKeys.length - 1]) {
      sortedKeys.push(key);
      sortedVals.push(rawPct);
    } else {
      const idx = sortedKeys.indexOf(key);
      if (idx >= 0) {
        sortedVals[idx] = rawPct;
      } else {
        sortedKeys.push(key);
        sortedVals.push(rawPct);
        let j = sortedKeys.length - 1;
        while (j > 0 && sortedKeys[j] < sortedKeys[j - 1]) {
          [sortedKeys[j], sortedKeys[j - 1]] = [sortedKeys[j - 1], sortedKeys[j]];
          [sortedVals[j], sortedVals[j - 1]] = [sortedVals[j - 1], sortedVals[j]];
          j -= 1;
        }
      }
    }
  }

  if (sortedKeys.length === 0) {
    return bars.map(() => null);
  }

  for (const val of sortedVals) {
    const abs = Math.abs(val);
    if (abs > maxAbsPct) maxAbsPct = abs;
  }
  const safeMinSpan = minSpanPct > 0 ? minSpanPct : 0.5;
  const effectiveSpanPct = Math.max(maxAbsPct, safeMinSpan);
  const scaleFactor = (stockHalfSpan * fillRatio) / effectiveSpanPct;

  const findPrecedingPct = (targetKey: string): number | null => {
    let lo = 0;
    let hi = sortedKeys.length - 1;
    let best = -1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (sortedKeys[mid] <= targetKey) {
        best = mid;
        lo = mid + 1;
      } else {
        hi = mid - 1;
      }
    }
    return best >= 0 ? sortedVals[best] : null;
  };

  return bars.map((bar) => {
    if (!isFiniteNum(bar.timestamp)) return null;
    if (localDateKey(bar.timestamp) !== curve.date) return null;
    const key = localMinuteKey(bar.timestamp);
    const pct = exact.get(key) ?? findPrecedingPct(key);
    if (!isFiniteNum(pct)) return null;
    return {
      pct,
      mappedPrice: prevClose + pct * scaleFactor,
    };
  });
}
