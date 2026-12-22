// src/utils/boardStrength.ts — 波段强弱雷达（历史自适应 + 分板块基准 + 盘中四时段）与独立振幅比例大盘分时曲线
import type {
  BenchmarkIntradayCurve,
  MarketCompareMode,
  RadarLiveContext,
  RadarPhase,
  StockStrengthRadar,
  StrengthRadarKind,
  StrengthRadarTone,
} from '@/types';
import { cnCategory } from './format';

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
  tentative?: boolean;
}

export interface LiveRadarQuoteInput {
  price?: number | null;
  high?: number | null;
  low?: number | null;
  volume?: number | null;
  volume_ratio?: number | null;
  vwap?: number | null;
}

export interface LiveRadarTiming {
  phase: RadarPhase;
  allow_sector_lag: boolean;
  vol_progress: number;
}

export interface EvaluateLiveRadarOptions {
  liveQuote?: LiveRadarQuoteInput | null;
  previousKind?: StrengthRadarKind | null;
  timing?: LiveRadarTiming | null;
  marketUp?: number;
  marketDown?: number;
}

const BEIJING_OFFSET_MS = 8 * 60 * 60 * 1000;
const EARLY_PHASE_MULT = 1.35;
const HYSTERESIS_FACTOR = 0.78;
export const RADAR_DEFAULT_DEBOUNCE_MS = 45_000;

const EMPIRICAL_VOL_PROGRESS_KNOTS: ReadonlyArray<[number, number]> = [
  [0, 0.05],
  [15, 0.253],
  [30, 0.374],
  [45, 0.458],
  [60, 0.524],
  [90, 0.615],
  [120, 0.688],
  [135, 0.736],
  [150, 0.774],
  [180, 0.839],
  [210, 0.899],
  [225, 0.937],
  [240, 1.0],
];

function isFiniteNum(v: number | null | undefined): v is number {
  return typeof v === 'number' && Number.isFinite(v);
}

function cleanPct(v: number | null | undefined): number | null {
  return isFiniteNum(v) ? v : null;
}

function cleanPos(v: number | null | undefined): number | null {
  return isFiniteNum(v) && v > 0 ? v : null;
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

/** Piecewise-linear empirical A-share cumulative volume progress curve (mirrors Rust `empirical_volume_progress`). */
export function empiricalVolumeProgress(minutesElapsed: number): number {
  if (minutesElapsed <= 0) return EMPIRICAL_VOL_PROGRESS_KNOTS[0][1];
  if (minutesElapsed >= 240) return 1.0;
  for (let i = 0; i < EMPIRICAL_VOL_PROGRESS_KNOTS.length - 1; i += 1) {
    const [x0, y0] = EMPIRICAL_VOL_PROGRESS_KNOTS[i];
    const [x1, y1] = EMPIRICAL_VOL_PROGRESS_KNOTS[i + 1];
    if (minutesElapsed >= x0 && minutesElapsed <= x1) {
      return y0 + ((y1 - y0) * (minutesElapsed - x0)) / (x1 - x0);
    }
  }
  return 1.0;
}

/** Classify a Beijing wall-clock time (UTC+8) into radar phase timing (mirrors Rust `radar_phase_at`). */
export function radarPhaseAt(weekdayUtc: number, hour: number, minute: number): LiveRadarTiming {
  if (weekdayUtc === 0 || weekdayUtc === 6) {
    return { phase: 'closed', allow_sector_lag: true, vol_progress: 1.0 };
  }
  const hm = hour * 60 + minute;
  if (hm < 9 * 60 + 30 || hm >= 15 * 60) {
    return { phase: 'closed', allow_sector_lag: true, vol_progress: 1.0 };
  }
  if (hm < 10 * 60) {
    return {
      phase: 'early',
      allow_sector_lag: false,
      vol_progress: empiricalVolumeProgress(hm - (9 * 60 + 30)),
    };
  }
  if (hm < 11 * 60 + 30) {
    return {
      phase: 'intraday',
      allow_sector_lag: hm >= 10 * 60 + 30,
      vol_progress: empiricalVolumeProgress(hm - (9 * 60 + 30)),
    };
  }
  if (hm < 13 * 60) {
    return {
      phase: 'intraday',
      allow_sector_lag: true,
      vol_progress: empiricalVolumeProgress(120),
    };
  }
  if (hm < 14 * 60 + 30) {
    return {
      phase: 'intraday',
      allow_sector_lag: true,
      vol_progress: empiricalVolumeProgress(120 + (hm - 13 * 60)),
    };
  }
  return {
    phase: 'late',
    allow_sector_lag: true,
    vol_progress: empiricalVolumeProgress(120 + (hm - 13 * 60)),
  };
}

/** Current Swing Strength Radar session timing in Beijing time (UTC+8). */
export function getCurrentRadarTiming(nowMs: number = Date.now()): LiveRadarTiming {
  const bj = new Date(nowMs + BEIJING_OFFSET_MS);
  return radarPhaseAt(bj.getUTCDay(), bj.getUTCHours(), bj.getUTCMinutes());
}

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

/** Map a canonical CN symbol to its benchmark index code (mirrors Rust `benchmark_for_radar`). */
export function benchmarkForRadar(code: string): string {
  const canonical = normalizeCnCode(code);
  if (canonical.startsWith('sh588') || canonical.startsWith('sh68')) return 'sh000688';
  if (canonical.startsWith('sz30')) return 'sz399006';
  if (canonical.startsWith('bj')) return 'bj899050';
  return 'sh000001';
}

function benchmarkDisplayName(benchCode: string, usedLeading: boolean): [string, string] {
  if (benchCode === 'sz399006') {
    return usedLeading ? ['创业板领先', '创领先'] : ['创业板指', '创业板'];
  }
  if (benchCode === 'sh000688') {
    return usedLeading ? ['科创50领先', '科领先'] : ['科创50', '科创50'];
  }
  if (benchCode === 'bj899050') {
    return usedLeading ? ['北证50领先', '北领先'] : ['北证50', '北证50'];
  }
  return usedLeading ? ['上证领先', '领先'] : ['上证加权', '加权'];
}

function boardFallbackScale(canonicalCode: string): number {
  if (canonicalCode.startsWith('bj')) return 1.75;
  if (canonicalCode.startsWith('sz30') || canonicalCode.startsWith('sh68')) return 1.45;
  if (cnCategory(canonicalCode) !== 'GP-A') return 0.75;
  return 1.0;
}

function phasePrefix(phase: RadarPhase): string {
  switch (phase) {
    case 'early':
      return '[盘初观察·待确认] ';
    case 'intraday':
      return '[盘中实时] ';
    case 'late':
      return '[尾盘确认] ';
    case 'closed':
    default:
      return '[收盘确认] ';
  }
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

/**
 * 结合实时个股报价与分板块基准实时涨跌幅，即时重算波段强弱雷达（无需等待 30s 轮询）。
 * 判定优先级、历史自适应阈值、时段门控与滞回严格镜像 Rust 侧 `evaluate_strength_radar`。
 */
export function evaluateLiveStrengthRadar(
  radar: StockStrengthRadar | null | undefined,
  liveStockPct: number | null | undefined,
  marketMode: MarketCompareMode,
  liveBenchmarkPctOrMap:
    | number
    | null
    | undefined
    | Record<string, number | null | undefined>,
  options?: EvaluateLiveRadarOptions,
): StockStrengthRadar | null {
  if (!radar) return null;

  const canonical = normalizeCnCode(radar.code);
  const benchCode = radar.benchmark_code?.trim() || benchmarkForRadar(canonical);
  const indName = radar.industry_name?.trim() ? radar.industry_name.trim() : null;

  const s1 = cleanPct(liveStockPct) ?? cleanPct(radar.stock_d1);
  const s5 = cleanPct(radar.stock_d5);
  const s20 = cleanPct(radar.stock_d20);
  const m5 = cleanPct(radar.market_d5);
  const m20 = cleanPct(radar.market_d20);
  const i1 = cleanPct(radar.industry_d1);
  const i5 = cleanPct(radar.industry_d5);
  const i20 = cleanPct(radar.industry_d20);

  let liveBenchWeightedPct: number | null = null;
  if (typeof liveBenchmarkPctOrMap === 'number') {
    liveBenchWeightedPct = benchCode === 'sh000001' ? cleanPct(liveBenchmarkPctOrMap) : null;
  } else if (liveBenchmarkPctOrMap && typeof liveBenchmarkPctOrMap === 'object') {
    liveBenchWeightedPct = cleanPct(liveBenchmarkPctOrMap[benchCode]);
  }

  let m1: number | null;
  let usedLeading: boolean;
  if (marketMode === 'weighted') {
    m1 = liveBenchWeightedPct ?? (!radar.used_leading ? cleanPct(radar.market_d1) : null);
    usedLeading = false;
  } else if (radar.used_leading && cleanPct(radar.market_d1) !== null) {
    m1 = cleanPct(radar.market_d1);
    usedLeading = true;
  } else {
    m1 = liveBenchWeightedPct ?? cleanPct(radar.market_d1);
    usedLeading = false;
  }

  const [benchName, benchShortTag] = benchmarkDisplayName(benchCode, usedLeading);
  const baseCtx = radar.live_ctx ?? null;
  const timing: LiveRadarTiming = options?.timing ?? {
    phase: baseCtx?.phase ?? radar.phase ?? 'closed',
    allow_sector_lag: baseCtx?.allow_sector_lag ?? true,
    vol_progress: baseCtx?.vol_progress ?? 1.0,
  };
  const phase: RadarPhase = timing.phase;
  const allowSectorLag = timing.allow_sector_lag;
  const volProgress =
    isFiniteNum(timing.vol_progress) && timing.vol_progress > 0
      ? Math.min(1.0, Math.max(0.01, timing.vol_progress))
      : 1.0;
  const phaseMult = phase === 'early' ? EARLY_PHASE_MULT : 1.0;
  const previousKind = options?.previousKind ?? null;
  const hFor = (cand: StrengthRadarKind): number =>
    (phase === 'intraday' || phase === 'late') && previousKind === cand
      ? HYSTERESIS_FACTOR
      : 1.0;

  const scale = boardFallbackScale(canonical);
  const prefix = phasePrefix(phase);
  const baseline = radar.baseline ?? null;
  const liveQ = options?.liveQuote ?? null;

  const livePrice = cleanPos(liveQ?.price) ?? cleanPos(baseCtx?.price);
  const liveHigh = cleanPos(liveQ?.high) ?? cleanPos(baseCtx?.high);
  const liveLow = cleanPos(liveQ?.low) ?? cleanPos(baseCtx?.low);
  const liveVol = cleanPos(liveQ?.volume) ?? cleanPos(baseCtx?.volume);
  const liveVwap = cleanPos(liveQ?.vwap) ?? cleanPos(baseCtx?.vwap);
  const explicitVr = cleanPos(liveQ?.volume_ratio) ?? cleanPos(baseCtx?.volume_ratio);

  let barPos: number | null = null;
  if (livePrice !== null && liveHigh !== null && liveLow !== null && liveHigh > liveLow) {
    barPos = Math.min(1.0, Math.max(0.0, (livePrice - liveLow) / (liveHigh - liveLow)));
  } else if (isFiniteNum(baseCtx?.bar_pos)) {
    barPos = Math.min(1.0, Math.max(0.0, baseCtx.bar_pos));
  }

  const aboveVwap: boolean | null =
    livePrice !== null && liveVwap !== null ? livePrice >= liveVwap : null;

  let effVr: number | null = explicitVr;
  if (effVr === null && baseline && cleanPos(baseline.vol_ma5) !== null && liveVol !== null) {
    const denom = baseline.vol_ma5! * volProgress;
    if (denom > 0) {
      const proj = liveVol / denom;
      if (Number.isFinite(proj) && proj > 0) effVr = proj;
    }
  }

  const betaForAlpha = baseline ? baseline.beta : 1.0;
  const alphaD1 = s1 !== null && m1 !== null ? s1 - betaForAlpha * m1 : null;

  const marketUp = options?.marketUp ?? baseCtx?.market_up ?? 0;
  const marketDown = options?.marketDown ?? baseCtx?.market_down ?? 0;
  const breadthTotal = marketUp + marketDown;
  const breadthWeak = breadthTotal >= 500 && marketDown / breadthTotal >= 0.7;

  const storedCtx: RadarLiveContext = {
    phase,
    allow_sector_lag: allowSectorLag,
    vol_progress: volProgress,
    volume_ratio: explicitVr,
    vwap: liveVwap,
    bar_pos: barPos,
    price: livePrice,
    high: liveHigh,
    low: liveLow,
    volume: liveVol,
    market_up: marketUp,
    market_down: marketDown,
  };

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
    phase,
    benchmark_code: benchCode,
    benchmark_name: benchName,
    baseline,
    live_ctx: storedCtx,
    volume_ratio: effVr,
    alpha_d1: alphaD1,
  });

  // 1. counter_strong (逆势抗跌, priority 6, tone 'up')
  if (s1 !== null && m1 !== null) {
    const h = hFor('counter_strong');
    const candleOk =
      (barPos === null || barPos >= 0.35 * h) &&
      !(phase !== 'closed' && aboveVwap === false && (barPos ?? 0.5) < 0.5);

    let hit: { val: number; isAlpha: boolean } | null = null;
    if (baseline) {
      const mWeak =
        m1 <= -Math.max(0.8, 0.9 * baseline.sigma_market) * phaseMult * h ||
        (breadthWeak && m1 <= -0.3 * h);
      const alpha1 = s1 - baseline.beta * m1;
      const alphaOk = alpha1 >= Math.max(1.0, 1.1 * baseline.sigma_alpha) * phaseMult * h;
      const holdOk = s1 >= -Math.max(0.4, 0.25 * baseline.atr_pct);
      const indOk =
        i1 === null ||
        s1 - i1 >= -Math.max(0.5, 0.5 * (baseline.sigma_ex_industry ?? 1.0));
      if (mWeak && alphaOk && holdOk && indOk && candleOk) {
        hit = { val: alpha1, isAlpha: true };
      }
    } else {
      const mWeak = m1 <= -0.8 * phaseMult * h || (breadthWeak && m1 <= -0.3);
      const holdOk = s1 >= -0.3 * scale;
      const exM1 = s1 - m1;
      const exOk = exM1 >= 1.2 * scale * phaseMult * h;
      const indOk = i1 === null || s1 - i1 >= -0.5 * scale;
      if (mWeak && holdOk && exOk && indOk && candleOk) {
        hit = { val: exM1, isAlpha: false };
      }
    }

    if (hit) {
      const indNote = indName && i1 !== null ? `，${indName} ${fmtPlusPct(i1, 2)}` : '';
      const metricText = hit.isAlpha
        ? `α${fmtPlusPct(hit.val, 1)}`
        : `超额${fmtPlusPct(hit.val, 1)}`;
      const diffNote = hit.isAlpha
        ? `β校准α ${fmtPlusPct(hit.val, 2)}`
        : `逆势跑赢 ${fmtPlusPct(hit.val, 2)}`;
      return make(
        'counter_strong',
        '逆势抗跌',
        'up',
        benchShortTag,
        metricText,
        `${prefix}${benchName} ${fmtPlusPct(m1, 2)}，个股 ${fmtPlusPct(s1, 2)}（${diffNote}）${indNote}`,
        6,
      );
    }
  }

  // 2. strong_pullback (1A split: Confirmed priority 5 '回踩企稳' vs Watch priority 2 '回调观察')
  let pullbackWatch: { shortTag: string; metricText: string; reason: string } | null = null;
  if (phase !== 'early' && s1 !== null) {
    const h = hFor('strong_pullback');
    const distReject = effVr !== null && effVr >= 1.5 && barPos !== null && barPos < 0.35 && s1 <= -1.0;

    let prereq: { win: 20 | 5; exM: number; exI: number | null } | null = null;
    if (!distReject) {
      if (baseline) {
        const effPrice =
          livePrice ??
          (cleanPos(baseline.prev_close) !== null
            ? baseline.prev_close! * (1 + s1 / 100)
            : null);
        const trendOk =
          baseline.ma20 == null ||
          effPrice === null ||
          (effPrice >= baseline.ma20 * 0.995 && (baseline.ma20_slope_pct ?? 0) >= -0.8);
        const bandLo = -Math.min(5.5, Math.max(1.5, 1.1 * baseline.atr_pct));
        const bandHi = Math.min(0.8, Math.max(0.3, 0.35 * baseline.atr_pct));
        if (trendOk && s1 >= bandLo && s1 <= bandHi) {
          if (s20 !== null && m20 !== null) {
            const exM20 = s20 - m20;
            const exI20 = i20 !== null ? s20 - i20 : null;
            const thrEx = Math.max(3.5, baseline.rs20_p75 ?? 5.0) * h;
            const thrS = Math.max(2.0, baseline.sigma_stock) * h;
            if (exM20 >= thrEx && s20 >= thrS && (exI20 === null || exI20 >= 2.0 * h)) {
              prereq = { win: 20, exM: exM20, exI: exI20 };
            }
          }
          if (!prereq && s5 !== null && m5 !== null) {
            const exM5 = s5 - m5;
            const exI5 = i5 !== null ? s5 - i5 : null;
            const thrEx = Math.max(2.5, baseline.rs5_p78 ?? 3.5) * h;
            const thrS = Math.max(1.5, 0.8 * baseline.sigma_stock) * h;
            if (exM5 >= thrEx && s5 >= thrS && (exI5 === null || exI5 >= 1.5 * h)) {
              prereq = { win: 5, exM: exM5, exI: exI5 };
            }
          }
        }
      } else if (s1 >= -4.5 * scale && s1 <= 0.4 * scale) {
        if (s20 !== null && m20 !== null) {
          const exM20 = s20 - m20;
          const exI20 = i20 !== null ? s20 - i20 : null;
          if (
            exM20 >= 5.0 * scale * h &&
            (exI20 ?? exM20) >= 2.5 * scale * h &&
            s20 >= 3.0 * scale * h
          ) {
            prereq = { win: 20, exM: exM20, exI: exI20 };
          }
        }
        if (!prereq && s5 !== null && m5 !== null) {
          const exM5 = s5 - m5;
          const exI5 = i5 !== null ? s5 - i5 : null;
          if (
            exM5 >= 3.5 * scale * h &&
            (exI5 ?? exM5) >= 2.0 * scale * h &&
            s5 >= 2.0 * scale * h
          ) {
            prereq = { win: 5, exM: exM5, exI: exI5 };
          }
        }
      }
    }

    if (prereq) {
      const shortTag = indName ?? '波段';
      const metricText = `${prereq.win}日${fmtPlusPct(prereq.exM, 1)}`;
      const indPart =
        indName && prereq.exI !== null ? `、跑赢${indName} ${fmtPlusPct(prereq.exI, 1)}` : '';
      const atrOr2 = baseline ? baseline.atr_pct : 2.0;
      const volHealthy = effVr === null || effVr <= 1.35;
      const hasIntradayConfirm =
        (aboveVwap === true && (barPos ?? 0.55) >= 0.45) ||
        (barPos !== null && barPos >= 0.55 && s1 >= -0.5 * atrOr2);
      const vrNote = effVr !== null ? `，量比${effVr.toFixed(2)}` : '';

      if (volHealthy && hasIntradayConfirm) {
        const confirmNote = aboveVwap === true ? '站上均价承接确认' : '下影收复承接确认';
        return make(
          'strong_pullback',
          '回踩企稳',
          'opportunity',
          shortTag,
          metricText,
          `${prefix}近${prereq.win}日跑赢${benchName} ${fmtPlusPct(prereq.exM, 1)}${indPart}，今日 ${fmtPlusPct(s1, 1)}（${confirmNote}${vrNote}）`,
          5,
        );
      }
      if (effVr === null || effVr <= 1.45) {
        pullbackWatch = {
          shortTag,
          metricText,
          reason: `${prefix}近${prereq.win}日跑赢${benchName} ${fmtPlusPct(prereq.exM, 1)}${indPart}，今日回落 ${fmtPlusPct(s1, 1)}（暂未企稳确认${vrNote}）`,
        };
      }
    }
  }

  // 3. sector_lag (强板掉队, priority 4, tone 'down')
  if (allowSectorLag && indName && i1 !== null && s1 !== null) {
    const h = hFor('sector_lag');
    const exI1 = s1 - i1;
    let hit = false;
    if (baseline) {
      const corrOk = baseline.ind_corr == null || baseline.ind_corr >= 0.35;
      const iStrong = i1 >= Math.max(1.8, 1.2 * (baseline.sigma_industry ?? 1.0)) * h;
      const lagDeep = exI1 <= -Math.max(1.8, 1.1 * (baseline.sigma_ex_industry ?? 1.0)) * h;
      const sWeak =
        s1 <= Math.min(0.5, 0.3 * baseline.atr_pct) && (aboveVwap !== true || s1 <= 0.0);
      hit = corrOk && iStrong && lagDeep && sWeak;
    } else {
      hit = i1 >= 2.0 * h && exI1 <= -2.0 * scale * h && s1 <= 0.5 * scale;
    }
    if (hit) {
      return make(
        'sector_lag',
        '强板掉队',
        'down',
        indName,
        `板${fmtPlusPct(i1, 1)}`,
        `${prefix}主行业 ${indName} 大涨 ${fmtPlusPct(i1, 2)}，个股 ${fmtPlusPct(s1, 2)}（跑输 ${fmtPlusPct(exI1, 2)}），注意掉队风险`,
        4,
      );
    }
  }

  // 4. sector_lead (主线共振, priority 3, tone 'up')
  if (indName && i1 !== null && s1 !== null && m1 !== null) {
    const h = hFor('sector_lead');
    const exI1 = s1 - i1;
    let hit = false;
    if (baseline) {
      const iOk = i1 >= Math.max(1.3, 0.9 * (baseline.sigma_industry ?? 1.0)) * phaseMult * h;
      const sOk = s1 >= Math.max(2.0, 0.8 * baseline.atr_pct) * phaseMult * h;
      const exIOk = exI1 >= Math.max(1.0, 0.8 * (baseline.sigma_ex_industry ?? 1.0)) * h;
      const alpha1 = s1 - baseline.beta * m1;
      const alphaOk = alpha1 >= Math.max(1.5, 1.1 * baseline.sigma_alpha) * phaseMult * h;
      const volOk = effVr === null || effVr >= 1.15 * h;
      const candleOk =
        (barPos === null || barPos >= 0.55 * h) && !(phase !== 'closed' && aboveVwap === false);
      hit = iOk && sOk && exIOk && alphaOk && volOk && candleOk;
    } else {
      const exM1 = s1 - m1;
      hit =
        i1 >= 1.5 * phaseMult * h &&
        s1 >= 2.5 * scale * phaseMult * h &&
        exI1 >= 1.0 * scale * h &&
        exM1 >= 1.5 * scale * phaseMult * h;
    }
    if (hit) {
      const vrNote = effVr !== null ? `，量比${effVr.toFixed(2)}` : '';
      return make(
        'sector_lead',
        '主线共振',
        'up',
        indName,
        `板${fmtPlusPct(i1, 1)}`,
        `${prefix}主行业 ${indName} 走强 ${fmtPlusPct(i1, 2)}，个股领涨 ${fmtPlusPct(s1, 2)}（超额 ${fmtPlusPct(exI1, 2)}${vrNote}），板块共振走强`,
        3,
      );
    }
  }

  // 2b. strong_pullback unconfirmed intraday watch (回调观察, priority 2, tone 'neutral')
  if (pullbackWatch) {
    return make(
      'strong_pullback',
      '回调观察',
      'neutral',
      pullbackWatch.shortTag,
      pullbackWatch.metricText,
      pullbackWatch.reason,
      2,
    );
  }

  // 5. sustained_weak (持续偏弱, priority 1, tone 'weak')
  if (s1 !== null && s5 !== null && s20 !== null && m5 !== null && m20 !== null) {
    const h = hFor('sustained_weak');
    const exM5 = s5 - m5;
    const exM20 = s20 - m20;
    let hit = false;
    if (baseline) {
      const effPrice =
        livePrice ??
        (cleanPos(baseline.prev_close) !== null
          ? baseline.prev_close! * (1 + s1 / 100)
          : null);
      const belowMa20 = baseline.ma20 == null || effPrice === null || effPrice < baseline.ma20;
      const thr20 = Math.min(-4.0, baseline.rs20_p20 ?? -5.0) * h;
      const ex20Ok = exM20 <= thr20 && exM20 <= -1.6 * baseline.sigma_stock * h;
      const ex5Ok = exM5 <= -Math.max(2.0, 0.9 * baseline.sigma_stock) * h;
      const s1Ok = s1 <= Math.min(1.0, 0.4 * baseline.atr_pct);
      const indWeak =
        (baseline.ind_corr ?? 1.0) >= 0.35
          ? (i5 === null || s5 - i5 <= -1.5 * h) && (i20 === null || s20 - i20 <= -3.0 * h)
          : true;
      hit = belowMa20 && ex20Ok && ex5Ok && s1Ok && indWeak;
    } else {
      const indWeak =
        (i5 === null || s5 - i5 <= -1.5 * scale * h) &&
        (i20 === null || s20 - i20 <= -3.0 * scale * h);
      hit = exM5 <= -2.5 * scale * h && exM20 <= -5.0 * scale * h && s1 <= 1.0 * scale && indWeak;
    }
    if (hit) {
      const shortTag = indName ?? '弱势';
      const tail =
        effVr !== null && effVr >= 1.3
          ? '放量走弱/超跌，防盲目追空、等右侧企稳'
          : '缩量持续跑输，弱势格局暂观望';
      const reason =
        indName && i5 !== null && i20 !== null
          ? `${prefix}近5日跑输${benchName} ${fmtPlusPct(exM5, 1)}（跑输${indName} ${fmtPlusPct(s5 - i5, 1)}），近20日跑输${benchName} ${fmtPlusPct(exM20, 1)}（跑输${indName} ${fmtPlusPct(s20 - i20, 1)}），${tail}`
          : `${prefix}近5日跑输${benchName} ${fmtPlusPct(exM5, 1)}，近20日跑输${benchName} ${fmtPlusPct(exM20, 1)}，${tail}`;
      return make('sustained_weak', '持续偏弱', 'weak', shortTag, `20日${fmtPlusPct(exM20, 1)}`, reason, 1);
    }
  }

  // 6. quiet
  return make(null, '', '', '', '', '', 0);
}

interface DebounceEntry {
  confirmed: StockStrengthRadar;
  pendingStateKey: string | null;
  pendingSinceMs: number;
}

function radarStateKey(radar: StockStrengthRadar): string {
  return `${radar.kind ?? 'none'}:${radar.label}`;
}

/**
 * Pure per-symbol state transition debouncer:
 * - Commits immediately on cold start or during `late` / `closed` phases.
 * - During `intraday` / `early`, requires sustained confirmation (`confirmMs`, default 45s)
 *   before committing a new state transition.
 */
export class RadarDebounceTracker {
  private entries = new Map<string, DebounceEntry>();

  confirmedKind(key: string): StrengthRadarKind | null {
    return this.entries.get(key)?.confirmed.kind ?? null;
  }

  stabilize(
    key: string,
    candidate: StockStrengthRadar | null,
    nowMs: number = Date.now(),
    confirmMs: number = RADAR_DEFAULT_DEBOUNCE_MS,
  ): StockStrengthRadar | null {
    if (!candidate) return null;
    const phase = candidate.phase ?? candidate.live_ctx?.phase ?? 'closed';
    const existing = this.entries.get(key);
    if (!existing || phase === 'late' || phase === 'closed' || confirmMs <= 0) {
      this.entries.set(key, {
        confirmed: candidate,
        pendingStateKey: null,
        pendingSinceMs: 0,
      });
      return candidate;
    }

    const candKey = radarStateKey(candidate);
    if (candKey === radarStateKey(existing.confirmed)) {
      existing.confirmed = candidate;
      existing.pendingStateKey = null;
      existing.pendingSinceMs = 0;
      return candidate;
    }

    if (existing.pendingStateKey !== candKey) {
      existing.pendingStateKey = candKey;
      existing.pendingSinceMs = nowMs;
      return existing.confirmed;
    }

    if (nowMs - existing.pendingSinceMs >= confirmMs) {
      existing.confirmed = candidate;
      existing.pendingStateKey = null;
      existing.pendingSinceMs = 0;
      return candidate;
    }

    return existing.confirmed;
  }

  remove(key: string): void {
    this.entries.delete(key);
  }

  clear(): void {
    this.entries.clear();
  }
}

/** 转为桌面行情条/移动端共用的雷达副行数据结构；无异动时返回 `null`。 */
export function formatTickerRadarRow(
  radar: StockStrengthRadar | null | undefined,
): TickerRadarRowData | null {
  if (!radar || !radar.kind || !radar.tone) return null;
  const tentative = radar.phase === 'early';
  return {
    kind: radar.kind,
    label: radar.label,
    shortTag: radar.short_tag,
    metricText: radar.metric_text,
    tone: radar.tone,
    title: radar.reason,
    ...(tentative ? { tentative: true } : {}),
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
      tiebreak = cleanPct(radar.alpha_d1) ?? (s1 !== null && m1 !== null ? s1 - m1 : 0);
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
