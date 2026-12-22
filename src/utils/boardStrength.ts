// src/utils/boardStrength.ts — 波段强弱雷达（5 态）与独立振幅比例大盘分时曲线纯逻辑
import type {
  BenchmarkIntradayCurve,
  MarketCompareMode,
  StockStrengthRadar,
  StrengthRadarKind,
  StrengthRadarTone,
} from '@/types';

export interface AlignedIntradayPoint {
  pct: number;
  mappedPrice: number;
}

export interface TickerRadarRowData {
  kind: StrengthRadarKind;
  label: string;
  shortTag: string;
  metricText: string;
  tone: Exclude<StrengthRadarTone, ''>;
  title: string;
}

function isFiniteNum(v: number | null | undefined): v is number {
  return typeof v === 'number' && Number.isFinite(v);
}

function cleanPct(v: number | null | undefined): number | null {
  return isFiniteNum(v) ? v : null;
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

/** 与 Rust `{v:+.digits}` 对齐的正负号百分比文本（0 -> `+0.00%`）。 */
function fmtPlusPct(v: number, digits: number): string {
  const rounded = Number(v.toFixed(digits));
  const safe = Object.is(rounded, -0) ? 0 : rounded;
  return `${safe >= 0 ? '+' : ''}${safe.toFixed(digits)}%`;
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

/**
 * 按独立振幅比例将大盘当日分时涨跌幅曲线对齐到个股分时 `bars`：
 * - 仅匹配 `curve.date` 同一交易日，非当日 bar 返回 `null`；
 * - 优先精确匹配 `YYYY-MM-DD HH:mm`，若分钟略微领先则二分沿用最近更早点位；
 * - 以 `prevClose` 为 0% 严格中轴，`effectiveSpanPct = max(maxAbsPct, minSpanPct)`；
 * - `mappedPrice = prevClose + (pct / effectiveSpanPct) * (stockHalfSpan * fillRatio)`；
 * - 永不拉伸个股 Y 轴；当 `maxAbsPct >= minSpanPct` 时曲线严格落在 `±fillRatio * stockHalfSpan` 内。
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

/**
 * 结合实时个股涨跌幅与上证加权实时涨跌幅，即时重算波段强弱雷达（无需等待 30s 轮询）。
 * 判定优先级与阈值严格镜像 Rust 侧 `evaluate_strength_radar`。
 */
export function evaluateLiveStrengthRadar(
  radar: StockStrengthRadar | null | undefined,
  liveStockPct: number | null | undefined,
  marketMode: MarketCompareMode,
  liveWeightedMarketPct: number | null | undefined,
): StockStrengthRadar | null {
  if (!radar) return null;

  const indName = radar.industry_name?.trim() ? radar.industry_name.trim() : null;
  const s1 = cleanPct(liveStockPct) ?? cleanPct(radar.stock_d1);
  const s5 = cleanPct(radar.stock_d5);
  const s20 = cleanPct(radar.stock_d20);
  const m5 = cleanPct(radar.market_d5);
  const m20 = cleanPct(radar.market_d20);
  const i1 = cleanPct(radar.industry_d1);
  const i5 = cleanPct(radar.industry_d5);
  const i20 = cleanPct(radar.industry_d20);

  let m1: number | null;
  let usedLeading: boolean;
  if (marketMode === 'weighted') {
    m1 = cleanPct(liveWeightedMarketPct) ?? (!radar.used_leading ? cleanPct(radar.market_d1) : null);
    usedLeading = false;
  } else if (radar.used_leading && cleanPct(radar.market_d1) !== null) {
    m1 = cleanPct(radar.market_d1);
    usedLeading = true;
  } else {
    m1 = cleanPct(liveWeightedMarketPct) ?? cleanPct(radar.market_d1);
    usedLeading = false;
  }

  const make = (
    kind: StrengthRadarKind | null,
    label: string,
    tone: StrengthRadarTone,
    shortTag: string,
    metricText: string,
    reason: string,
    priority: number,
  ): StockStrengthRadar => ({
    code: radar.code,
    market: radar.market,
    kind,
    label,
    tone,
    short_tag: shortTag,
    metric_text: metricText,
    reason,
    priority,
    industry_name: indName,
    used_leading: usedLeading,
    market_d1: m1,
    market_d5: m5,
    market_d20: m20,
    industry_d1: i1,
    industry_d5: i5,
    industry_d20: i20,
    stock_d1: s1,
    stock_d5: s5,
    stock_d20: s20,
  });

  // 1. counter_strong (逆势抗跌, priority 5)
  if (s1 !== null && m1 !== null) {
    const indOk = i1 === null || s1 - i1 >= -0.5;
    const exM1 = s1 - m1;
    if (m1 <= -0.8 && s1 >= -0.3 && exM1 >= 1.2 && indOk) {
      const benchName = usedLeading ? '上证领先' : '上证加权';
      const shortTag = usedLeading ? '领先' : '加权';
      const indNote = indName && i1 !== null ? `，${indName} ${fmtPlusPct(i1, 2)}` : '';
      return make(
        'counter_strong',
        '逆势抗跌',
        'up',
        shortTag,
        `超额${fmtPlusPct(exM1, 1)}`,
        `${benchName} ${fmtPlusPct(m1, 2)}，个股 ${fmtPlusPct(s1, 2)}（逆势跑赢 ${fmtPlusPct(exM1, 2)}）${indNote}`,
        5,
      );
    }
  }

  // 2. strong_pullback (强势回踩, priority 4)
  if (s1 !== null && s1 >= -4.5 && s1 <= 0.3) {
    if (s20 !== null && m20 !== null) {
      const exM20 = s20 - m20;
      const exI20 = i20 !== null ? s20 - i20 : null;
      const exI20OrM20 = exI20 ?? exM20;
      if (exM20 >= 5.0 && exI20OrM20 >= 2.5 && s20 >= 3.0) {
        const shortTag = indName ?? '波段';
        const action = s1 <= 0 ? '温和回踩' : '浅幅整理';
        const reason =
          indName && exI20 !== null
            ? `近20日跑赢大盘 ${fmtPlusPct(exM20, 1)}、跑赢${indName} ${fmtPlusPct(exI20, 1)}，今日${action} ${fmtPlusPct(s1, 1)}`
            : `近20日跑赢大盘 ${fmtPlusPct(exM20, 1)}，今日${action} ${fmtPlusPct(s1, 1)}`;
        return make(
          'strong_pullback',
          '强势回踩',
          'opportunity',
          shortTag,
          `20日${fmtPlusPct(exM20, 1)}`,
          reason,
          4,
        );
      }
    }

    if (s5 !== null && m5 !== null) {
      const exM5 = s5 - m5;
      const exI5 = i5 !== null ? s5 - i5 : null;
      const exI5OrM5 = exI5 ?? exM5;
      if (exM5 >= 3.5 && exI5OrM5 >= 2.0 && s5 >= 2.0) {
        const shortTag = indName ?? '波段';
        const action = s1 <= 0 ? '温和回踩' : '浅幅整理';
        const reason =
          indName && exI5 !== null
            ? `近5日跑赢大盘 ${fmtPlusPct(exM5, 1)}、跑赢${indName} ${fmtPlusPct(exI5, 1)}，今日${action} ${fmtPlusPct(s1, 1)}`
            : `近5日跑赢大盘 ${fmtPlusPct(exM5, 1)}，今日${action} ${fmtPlusPct(s1, 1)}`;
        return make(
          'strong_pullback',
          '强势回踩',
          'opportunity',
          shortTag,
          `5日${fmtPlusPct(exM5, 1)}`,
          reason,
          4,
        );
      }
    }
  }

  // 3. sector_lag (强板掉队, priority 3)
  if (indName && i1 !== null && s1 !== null) {
    const exI1 = s1 - i1;
    if (i1 >= 2.0 && exI1 <= -2.0 && s1 <= 0.5) {
      return make(
        'sector_lag',
        '强板掉队',
        'down',
        indName,
        `板${fmtPlusPct(i1, 1)}`,
        `主行业 ${indName} 大涨 ${fmtPlusPct(i1, 2)}，个股 ${fmtPlusPct(s1, 2)}（跑输 ${fmtPlusPct(exI1, 2)}），注意杂毛掉队风险`,
        3,
      );
    }
  }

  // 4. sector_lead (主线共振, priority 2)
  if (indName && i1 !== null && s1 !== null && m1 !== null) {
    const exI1 = s1 - i1;
    const exM1 = s1 - m1;
    if (i1 >= 1.5 && s1 >= 2.5 && exI1 >= 1.0 && exM1 >= 1.5) {
      return make(
        'sector_lead',
        '主线共振',
        'up',
        indName,
        `板${fmtPlusPct(i1, 1)}`,
        `主行业 ${indName} 走强 ${fmtPlusPct(i1, 2)}，个股领涨 ${fmtPlusPct(s1, 2)}（超额 ${fmtPlusPct(exI1, 2)}），板块共振走强`,
        2,
      );
    }
  }

  // 5. sustained_weak (持续偏弱, priority 1)
  if (s1 !== null && s5 !== null && s20 !== null && m5 !== null && m20 !== null) {
    const exM5 = s5 - m5;
    const exM20 = s20 - m20;
    const indWeak =
      (i5 === null || s5 - i5 <= -1.5) &&
      (i20 === null || s20 - i20 <= -3.0);
    if (exM5 <= -2.5 && exM20 <= -5.0 && s1 <= 1.0 && indWeak) {
      const shortTag = indName ?? '弱势';
      const reason =
        indName && i5 !== null && i20 !== null
          ? `近5日跑输大盘 ${fmtPlusPct(exM5, 1)}（跑输${indName} ${fmtPlusPct(s5 - i5, 1)}），近20日跑输大盘 ${fmtPlusPct(exM20, 1)}（跑输${indName} ${fmtPlusPct(s20 - i20, 1)}），弱势格局慎盲目抄底`
          : `近5日跑输大盘 ${fmtPlusPct(exM5, 1)}，近20日跑输大盘 ${fmtPlusPct(exM20, 1)}，弱势格局慎盲目抄底`;
      return make(
        'sustained_weak',
        '持续偏弱',
        'weak',
        shortTag,
        `20日${fmtPlusPct(exM20, 1)}`,
        reason,
        1,
      );
    }
  }

  // 6. quiet
  return make(null, '', '', '', '', '', 0);
}

/** 转为桌面行情条/移动端共用的雷达副行数据结构；无异动时返回 `null`。 */
export function formatTickerRadarRow(
  radar: StockStrengthRadar | null | undefined,
): TickerRadarRowData | null {
  if (!radar || !radar.kind || !radar.tone) return null;
  return {
    kind: radar.kind,
    label: radar.label,
    shortTag: radar.short_tag,
    metricText: radar.metric_text,
    tone: radar.tone,
    title: radar.reason,
  };
}

/** 自选表强弱列确定性排序分：`priority * 1000 + tiebreak_excess`。 */
export function radarSortScore(radar: StockStrengthRadar | null | undefined): number {
  if (!radar) return -1000;
  const s1 = cleanPct(radar.stock_d1);
  const m1 = cleanPct(radar.market_d1);
  const i1 = cleanPct(radar.industry_d1);
  const s5 = cleanPct(radar.stock_d5);
  const m5 = cleanPct(radar.market_d5);
  const s20 = cleanPct(radar.stock_d20);
  const m20 = cleanPct(radar.market_d20);

  let tiebreak = 0;
  switch (radar.kind) {
    case 'counter_strong':
      tiebreak = s1 !== null && m1 !== null ? s1 - m1 : 0;
      break;
    case 'strong_pullback':
      tiebreak =
        s20 !== null && m20 !== null
          ? s20 - m20
          : s5 !== null && m5 !== null
            ? s5 - m5
            : 0;
      break;
    case 'sector_lag':
      // 掉队越深越值得关注（abs 越大排序靠前）
      tiebreak = i1 !== null && s1 !== null ? i1 - s1 : 0;
      break;
    case 'sector_lead':
      tiebreak = i1 !== null && s1 !== null ? s1 - i1 : 0;
      break;
    case 'sustained_weak':
      tiebreak = s20 !== null && m20 !== null ? s20 - m20 : 0;
      break;
    default:
      tiebreak = s1 !== null && m1 !== null ? s1 - m1 : -500;
      break;
  }

  return radar.priority * 1000 + tiebreak;
}
