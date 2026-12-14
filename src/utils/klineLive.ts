import type { KLineData as KCLineData } from 'klinecharts';
import type { PeriodType } from '@/types';

/** 实时报价快照（用于盘中同步日/周/月 K 最后一根在途柱，免等 30s 轮询）。 */
export interface LiveKlineQuote {
  price: number;
  open?: number;
  high?: number;
  low?: number;
  volume?: number;
}

const BEIJING_OFFSET_MS = 8 * 60 * 60 * 1000;

export function formatBeijingDate(ts: number): string {
  const bj = new Date(ts + BEIJING_OFFSET_MS);
  const y = bj.getUTCFullYear();
  const m = String(bj.getUTCMonth() + 1).padStart(2, '0');
  const day = String(bj.getUTCDate()).padStart(2, '0');
  return `${y}-${m}-${day}`;
}

export function beijingTodayString(nowMs: number = Date.now()): string {
  return formatBeijingDate(nowMs);
}

function isPositiveFinite(v: number | undefined | null): v is number {
  return typeof v === 'number' && Number.isFinite(v) && v > 0;
}

/**
 * 用实时报价原地补齐「今日在途」日/周/月 K 的最后一根柱子。
 *
 * 仅当最后一根柱子的北京日期就是 `todayBeijing` 时才更新，保证：
 * - 周末、节假日、盘前集合竞价前绝不凭空造出假 K 线；
 * - 日 K 同步开/高/低/收/量，周/月 K 只同步收/高/低（保留周/月开盘价与累计量）；
 * - 数值完全未变时返回 `null`，避免无意义的 canvas 重绘。
 */
export function mergeLiveQuoteIntoLastBar(
  bars: readonly KCLineData[],
  period: PeriodType,
  liveQuote: LiveKlineQuote | null | undefined,
  todayBeijing: string = beijingTodayString(),
): KCLineData | null {
  if (period !== 'daily' && period !== 'weekly' && period !== 'monthly') {
    return null;
  }
  if (bars.length === 0 || !liveQuote || !isPositiveFinite(liveQuote.price)) {
    return null;
  }

  const last = bars[bars.length - 1];
  if (formatBeijingDate(last.timestamp) !== todayBeijing) {
    return null;
  }

  const price = liveQuote.price;
  const open = period === 'daily' && isPositiveFinite(liveQuote.open)
    ? liveQuote.open
    : last.open;
  const highCandidate = isPositiveFinite(liveQuote.high) ? liveQuote.high : price;
  const lowCandidate = isPositiveFinite(liveQuote.low) ? liveQuote.low : price;
  const high = Math.max(last.high, highCandidate, price);
  const low = Math.min(last.low, lowCandidate, price);
  const volume = period === 'daily' && isPositiveFinite(liveQuote.volume)
    ? Math.max(last.volume ?? 0, liveQuote.volume)
    : last.volume;

  if (
    open === last.open &&
    high === last.high &&
    low === last.low &&
    price === last.close &&
    volume === last.volume
  ) {
    return null;
  }

  return {
    ...last,
    open,
    high,
    low,
    close: price,
    volume,
  };
}
