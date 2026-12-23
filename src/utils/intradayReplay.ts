import type { HistoricalMinuteData, HistoricalMinuteTradeContext, DailyBarSelection, KLineData } from '@/types';

export function selectHistoryDay(bars: KLineData[], date: string): DailyBarSelection | null {
  const historyDays = bars.map((bar, i) => ({
    ...bar, date: bar.date.slice(0, 10), prevClose: bars[i - 1]?.close,
  }));
  const day = historyDays.find(b => b.date === date);
  return day ? { ...day, historyDays } : null;
}

export function matchTradeDay(ctx: HistoricalMinuteTradeContext | null | undefined, date?: string): HistoricalMinuteTradeContext | null {
  if (!ctx || !date) return null;
  if (date === ctx.trade.entry_date) return { trade: ctx.trade, focusSide: 'entry' };
  if (date === ctx.trade.exit_date) return { trade: ctx.trade, focusSide: 'exit' };
  return null;
}

type Tone = 'good' | 'warn' | 'risk' | 'neutral';
const timeWindow = (t: number) => t < 940 ? '早盘观察' : t <= 1130 ? '上午确认' : t < 1415 ? '午后慎追' : '尾盘确认';

export function evaluateHistoricalIntradayReplay({ data, date, tradeContext, precision }: {
  data: HistoricalMinuteData;
  date: string;
  tradeContext?: HistoricalMinuteTradeContext | null;
  precision: number;
}) {
  const interval = Math.max(1, data.interval_minutes || 1);
  const dated = data.bars.some(b => /^\d{4}-\d\d-\d\d/.test(b.time));
  const bars = data.bars.filter(b => (!dated || b.time.slice(0, 10) === date)
    && Number.isFinite(b.price) && b.price > 0 && /(?:^|[ T])\d\d:\d\d/.test(b.time));
  if (!bars.length) return null;

  const compare = data.volume_compare?.date === date ? data.volume_compare : null;
  const ratios = new Map(compare?.points?.filter(p => p.prev_volume > 0)
    .map(p => [p.hhmm, p.today_volume / p.prev_volume]));
  const trade = tradeContext?.focusSide === 'exit' ? tradeContext.trade : null;
  const stop = trade?.initial_stop_price ?? (trade?.exit_reason === 'stop_loss' ? trade.exit_price : null);
  const volumes = [0];
  let amount = 0, volume = 0, high = 0, low = Infinity, peakIndex = 0, lowIndex = 0;
  let above = 0, below = 0, surge = 0, vwap = 0;
  let first = '', actionable = '', window = '', fade = '', touched = '', trap = '', dump = '';
  const radius = Math.floor(15 / interval);
  for (const [i, bar] of bars.entries()) {
    const time = bar.time.match(/(?:^|[ T])(\d\d:\d\d)/)![1];
    const t = Number(time.replace(':', ''));
    const price = bar.price;
    const vol = Math.max(0, bar.volume || 0);
    volume += vol;
    volumes.push(volume);
    amount += price * vol;
    vwap = volume ? amount / volume : bar.avg_price > 0 ? bar.avg_price : price;
    const h = Math.max(price, bar.high || price);
    const l = bar.low > 0 ? Math.min(bar.low, price) : price;
    if (h > high) { high = h; peakIndex = i; }
    if (l <= low) { low = l; lowIndex = i; }
    above = price >= vwap * 0.999 ? above + interval : 0;
    below = price < vwap * 0.998 ? below + interval : 0;
    if (above >= 5 && high > low && (price - low) / (high - low) >= 0.55) {
      if (!first) { first = time; window = timeWindow(t); }
      if (!actionable && ((t >= 940 && t <= 1130) || t >= 1415)) actionable = time;
    }
    // Only a prior bar's surge can precede a fade.
    if (!fade && surge >= 3 && below >= 5 && t >= 950) fade = time;
    surge = Math.max(surge, (h - vwap) * 100 / vwap);
    if (!touched && stop != null && ((bar.open > 0 && bar.open <= stop) || l <= stop)) touched = time;

    const ratio = ratios.get(t) ?? (i === bars.length - 1 ? compare?.latest_volume_ratio : null) ?? 0;
    const peakVolume = volumes[Math.min(i, peakIndex + radius) + 1] - volumes[Math.max(0, peakIndex - radius)];
    if (!trap && data.prev_close && data.prev_close > 0 && high >= data.prev_close * 1.02 && price <= high * 0.98
      && (ratio >= 1.25 || (volume > 0 && peakVolume >= volume * 0.16))) trap = time;
    if (!dump && t >= 1415 && (i - lowIndex) * interval < 45 && price <= low * 1.003 && ratio >= 1.15) dump = time;
  }

  const badges: { text: string; tone: Tone }[] = [];
  const details: string[] = [];
  function add(text: string, tone: Tone) {
    badges.push({ text, tone });
    details.push(text);
  }
  if (trade) {
    add(fade ? fade + ' 触发冲高减仓条件' : '未触发冲高减仓条件', fade ? 'warn' : 'neutral');
    if (stop != null) {
      const kind = trade.initial_stop_price != null ? '初始止损' : '止损成交价';
      add((touched ? touched + ' 触及' : '未触及') + kind + ' ' + stop.toFixed(precision), touched ? 'risk' : 'neutral');
    }
    details.push('冲高减仓需先高于均价至少 3%，随后连续 5 分钟低于均价的 99.8%，且时间不早于 09:50。');
  } else {
    add(actionable ? actionable + ' 满足分时确认' : first ? '仅' + window + '时段达标' : '全天未满足分时均价确认',
      actionable ? 'good' : 'warn');
    if (first) details.push('首次达标 ' + first + ' · ' + window);
    details.push('连续 5 分钟站在均价的 99.9% 以上，且位于当日已走出区间的 55% 以上。');
    if (trap) add(trap + ' 冲高回落陷阱', 'risk');
    if (dump) add(dump + ' 尾盘破低放量', 'risk');
  }
  const closeVsVwapPct = (bars[bars.length - 1].price / vwap - 1) * 100;
  add(closeVsVwapPct === 0 ? '收盘持平均价' :
    (closeVsVwapPct > 0 ? '收盘高于均价 +' : '收盘低于均价 ') + closeVsVwapPct.toFixed(1) + '%',
    closeVsVwapPct > 0 ? 'good' : closeVsVwapPct < 0 ? 'warn' : 'neutral');
  return {
    badges, details, closeVsVwapPct,
    granularityLabel: interval === 1 ? '1分钟精准复盘' : interval + '分钟近似参考',
    isApproximate: interval > 1,
    scopeNote: '日线回测不含分时过滤，此栏按实时分时规则回放检验',
  };
}
