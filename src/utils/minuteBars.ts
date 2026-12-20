// src/utils/minuteBars.ts

import type { KLineData as KCLineData } from 'klinecharts';
import type { MinuteData } from '@/types';
import { inferBarMinutes } from './minuteAxis';

/**
 * 分时图数据整形：MinuteData → 图表 bar。
 *
 * 两个约束决定了这里不能直接用接口返回的原始序列：
 *
 * 1. **接口返回的是滚动窗口，不是一个交易日。** 腾讯 mkline 的 `,,242`、新浪的
 *    `datalen=240&scale=5` 都是「最近 N 根」，盘中任意时刻都跨着上一个交易日
 *    （实测 2026-09-24 09:56 拉腾讯 242 根：9-23 有 213 根、9-24 只有 29 根）。
 *    分时图只画一个交易日，所以按日期切出最后一根所在的那个交易日；不切的话图上
 *    会画出「今天的下午」——那其实是昨日下午，日期自然也就跟着错。
 *
 * 2. **日期必须来自数据本身。** 早先的实现把每根 bar 都补上本机当天，于是周末查到
 *    的周五行情、盘前查到的昨日行情，统统被标成了今天。数据源已经给出带日期的
 *    时间戳（腾讯 `202609230958`、新浪 `2026-09-23 09:35:00`，适配器统一成
 *    `YYYY-MM-DD HH:mm`），照用即可。
 */

/** 数据源时间戳：`2026-09-23 09:58`（适配器统一后的格式） */
const WITH_DATE = /^(\d{4})-(\d{2})-(\d{2})[ T](\d{2}):(\d{2})/;
/** 只有时刻的旧格式：`09:58`（后端旧版本） */
const TIME_ONLY = /^(\d{1,2}):(\d{2})$/;
/** 只有时刻的旧格式：`0958`（后端旧版本） */
const HHMM = /^(\d{2})(\d{2})$/;

/** 64 项本地自然日零点缓存：无夏令时切换日直接用 `midnight + (h * 60 + mi) * 60_000` 算时间戳。 */
const DAY_MIDNIGHT_CACHE_MAX = 64;
const dayMidnightCache = new Map<number, number | null>();

function pad(n: number): string {
  return String(n).padStart(2, '0');
}

function parse2(s: string, offset: number): number {
  const a = s.charCodeAt(offset) - 48;
  const b = s.charCodeAt(offset + 1) - 48;
  return a >= 0 && a <= 9 && b >= 0 && b <= 9 ? a * 10 + b : -1;
}

function parse4(s: string, offset: number): number {
  const a = s.charCodeAt(offset) - 48;
  const b = s.charCodeAt(offset + 1) - 48;
  const c = s.charCodeAt(offset + 2) - 48;
  const d = s.charCodeAt(offset + 3) - 48;
  return a >= 0 && a <= 9 && b >= 0 && b <= 9 && c >= 0 && c <= 9 && d >= 0 && d <= 9
    ? a * 1000 + b * 100 + c * 10 + d
    : -1;
}

function dayMidnightMs(y: number, mo: number, d: number, dayNum: number): number | null {
  const cached = dayMidnightCache.get(dayNum);
  if (cached !== undefined) return cached;
  const start = new Date(y, mo - 1, d, 0, 0);
  const end = new Date(y, mo - 1, d, 23, 59);
  const startMs = start.getTime();
  const nextStartMs = new Date(y, mo - 1, d + 1, 0, 0).getTime();
  const value =
    start.getTimezoneOffset() === end.getTimezoneOffset() && nextStartMs - startMs === 86_400_000
      ? startMs
      : null;
  if (dayMidnightCache.size >= DAY_MIDNIGHT_CACHE_MAX) {
    const oldest = dayMidnightCache.keys().next().value;
    if (oldest !== undefined) dayMidnightCache.delete(oldest);
  }
  dayMidnightCache.set(dayNum, value);
  return value;
}

// 模块级解析暂存（JS 单线程），避免每根 bar 分配中间对象。
let pY = 0;
let pMo = 0;
let pD = 0;
let pH = 0;
let pMi = 0;
let pDay = 0;

/**
 * 解析分时时间戳并写入模块级暂存变量 `pY/pMo/pD/pH/pMi/pDay`。
 * 标准 `YYYY-MM-DD HH:MM` / `YYYY-MM-DDTHH:MM` 走无正则 ASCII 解析；旧格式保留正则兜底。
 */
function parseMinuteTime(time: string, base: Date): boolean {
  if (typeof time !== 'string') return false;
  if (time.length >= 16) {
    const sep = time.charCodeAt(10);
    if (
      time.charCodeAt(4) === 45 &&
      time.charCodeAt(7) === 45 &&
      (sep === 32 || sep === 84) &&
      time.charCodeAt(13) === 58
    ) {
      const y = parse4(time, 0);
      const mo = parse2(time, 5);
      const d = parse2(time, 8);
      const h = parse2(time, 11);
      const mi = parse2(time, 14);
      if (y >= 0 && mo >= 0 && d >= 0 && h >= 0 && mi >= 0) {
        pY = y;
        pMo = mo;
        pD = d;
        pH = h;
        pMi = mi;
        pDay = y * 10000 + mo * 100 + d;
        return true;
      }
    }
  }
  const m = WITH_DATE.exec(time);
  if (m) {
    pY = Number(m[1]);
    pMo = Number(m[2]);
    pD = Number(m[3]);
    pH = Number(m[4]);
    pMi = Number(m[5]);
    pDay = pY * 10000 + pMo * 100 + pD;
    return true;
  }
  const t = TIME_ONLY.exec(time) ?? HHMM.exec(time);
  if (!t) return false;
  pY = base.getFullYear();
  pMo = base.getMonth() + 1;
  pD = base.getDate();
  pH = Number(t[1]);
  pMi = Number(t[2]);
  pDay = pY * 10000 + pMo * 100 + pD;
  return true;
}

function parsedTimestamp(): number {
  if (pH >= 0 && pH < 24 && pMi >= 0 && pMi < 60 && pMo >= 1 && pMo <= 12 && pD >= 1 && pD <= 31) {
    const midnight = dayMidnightMs(pY, pMo, pD, pDay);
    if (midnight !== null) {
      return midnight + (pH * 60 + pMi) * 60_000;
    }
  }
  return new Date(pY, pMo - 1, pD, pH, pMi).getTime();
}

function applySessionAvgPricesInPlace(bars: KCLineData[], hasLeading: boolean): void {
  if (hasLeading) {
    let firstValidLeading: number | undefined;
    for (let i = 0; i < bars.length; i++) {
      const lp = (bars[i] as KCLineData & { leadingPrice?: number }).leadingPrice;
      if (lp !== undefined) {
        firstValidLeading = lp;
        break;
      }
    }
    if (firstValidLeading !== undefined) {
      let lastLeading = firstValidLeading;
      for (let i = 0; i < bars.length; i++) {
        const bar = bars[i] as KCLineData & { leadingPrice?: number };
        if (bar.leadingPrice !== undefined) {
          lastLeading = bar.leadingPrice;
        }
        bar.avgPrice = lastLeading;
        bar.leadingPrice = lastLeading;
      }
      return;
    }
  }

  let amount = 0;
  let volume = 0;
  for (let i = 0; i < bars.length; i++) {
    const bar = bars[i];
    const high = Number.isFinite(bar.high) ? bar.high : bar.close;
    const low = Number.isFinite(bar.low) ? bar.low : bar.close;
    const typical = (high + low + bar.close) / 3;
    const vol = Number.isFinite(bar.volume) ? (bar.volume as number) : 0;
    amount += typical * vol;
    volume += vol;
    bar.avgPrice = volume > 0 ? amount / volume : bar.close;
  }
}

/**
 * 分时均价（当日累计 VWAP）。
 *
 * 后端 `MinuteData.avg_price` 目前并不是真的均价：腾讯 mkline 没有这个字段，新浪的
 * 5 分钟 K 线也没有，两个适配器都拿 bar 的 `open` 顶上（见 tencent.rs / sina.rs）。
 * 直接画会得到一条和价格线几乎重合的伪均价线，所以在这里自己累计：
 * `Σ(典型价 × 成交量) / Σ成交量`，典型价取 `(high + low + close) / 3`。
 *
 * 传入的必须是**同一个交易日**、按时间升序的 bar（mapMinuteBars 的输出即是），
 * 累计结果才对得上「从开盘到现在」的均价。成交量为 0 的 bar（停牌、缺数据）
 * 不贡献成交额，均价保持上一根的累计值；累计成交量仍为 0（首根就没有成交）
 * 时退回该根收盘价，避免把均价画成 0。
 */
export function cumulativeAvgPrices(
  bars: readonly { high?: number; low?: number; close: number; volume?: number }[],
): number[] {
  let amount = 0;
  let volume = 0;
  return bars.map((bar) => {
    const high = Number.isFinite(bar.high) ? (bar.high as number) : bar.close;
    const low = Number.isFinite(bar.low) ? (bar.low as number) : bar.close;
    const typical = (high + low + bar.close) / 3;
    const vol = Number.isFinite(bar.volume) ? (bar.volume as number) : 0;
    amount += typical * vol;
    volume += vol;
    return volume > 0 ? amount / volume : bar.close;
  });
}

/** 时间戳所属的交易日 `YYYY-MM-DD`（与 stamp 同口径：按本机时区还原出的那一天） */
export function sessionKeyOf(timestamp: number): string {
  const d = new Date(timestamp);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

export interface ParsedMinuteSession {
  bars: KCLineData[];
  prevClose: number | null;
}

/**
 * 单次扫描同时产出所画交易日的 `bars` 与昨收 `prevClose`：
 * 1. 从尾部逆扫定位最后一根有效 bar 所属交易日与紧邻上一交易日末根收盘价（跳过更早日期的解析）；
 * 2. 仅解析最后一个交易日的 bar，严格递增时间戳走零 Map、零排序快路径，原地累计均价或回填领先线；
 * 3. 若遇重复或乱序时间戳，无缝退回 `Map` 去重 + 排序 + 原地重算均价/领先线。
 */
export function parseMinuteSession(
  data: MinuteData[],
  base: Date = new Date(),
): ParsedMinuteSession {
  const len = data.length;
  if (len === 0) return { bars: [], prevClose: null };

  // 1. 逆扫找最后一根有效 bar 及其交易日
  let lastIdx = -1;
  let lastDay = 0;
  for (let i = len - 1; i >= 0; i--) {
    if (parseMinuteTime(data[i].time, base)) {
      lastIdx = i;
      lastDay = pDay;
      break;
    }
  }
  if (lastIdx < 0) return { bars: [], prevClose: null };

  // 2. 继续逆扫找紧邻上一交易日收盘价，同时定出当前交易日起点
  let prevClose: number | null = null;
  let sessionStart = 0;
  for (let i = lastIdx - 1; i >= 0; i--) {
    if (parseMinuteTime(data[i].time, base) && pDay !== lastDay) {
      prevClose = data[i].price;
      sessionStart = i + 1;
      break;
    }
  }

  // 3. 仅解析当前交易日 bar，严格递增快路径直接原地 push + 累计均价
  const out: KCLineData[] = [];
  let byTs: Map<number, KCLineData> | null = null;
  let prevTs = Number.NEGATIVE_INFINITY;
  let hasLeading = false;
  let amount = 0;
  let totalVol = 0;

  for (let i = sessionStart; i <= lastIdx; i++) {
    const d = data[i];
    if (!parseMinuteTime(d.time, base)) continue;
    const timestamp = parsedTimestamp();
    const price = d.price;
    const open = d.open ?? price;
    const high = d.high ?? price;
    const low = d.low ?? price;
    const volume = d.volume;
    const leadingPrice =
      typeof d.leading_price === 'number' && Number.isFinite(d.leading_price) && d.leading_price > 0
        ? d.leading_price
        : undefined;
    if (leadingPrice !== undefined) hasLeading = true;

    const bar: KCLineData & { leadingPrice?: number } = {
      timestamp,
      open,
      high,
      low,
      close: price,
      volume,
    };
    if (leadingPrice !== undefined) {
      bar.leadingPrice = leadingPrice;
    }

    if (byTs !== null) {
      byTs.set(timestamp, bar);
    } else if (timestamp > prevTs) {
      const h = Number.isFinite(high) ? high : price;
      const l = Number.isFinite(low) ? low : price;
      const vol = Number.isFinite(volume) ? (volume as number) : 0;
      amount += ((h + l + price) / 3) * vol;
      totalVol += vol;
      bar.avgPrice = totalVol > 0 ? amount / totalVol : price;
      out.push(bar);
      prevTs = timestamp;
    } else {
      // 遇重复或乱序时间戳：退回 Map 去重保后者
      byTs = new Map<number, KCLineData>();
      for (let k = 0; k < out.length; k++) {
        byTs.set(out[k].timestamp, out[k]);
      }
      byTs.set(timestamp, bar);
    }
  }

  if (byTs !== null) {
    const ordered = [...byTs.values()].sort((a, b) => a.timestamp - b.timestamp);
    applySessionAvgPricesInPlace(ordered, hasLeading);
    return { bars: ordered, prevClose };
  }

  // 若存在有效指数领先指标，整条黄线统一使用领先指标并补齐偶发缺口，绝不与 VWAP 混拼
  if (hasLeading) {
    applySessionAvgPricesInPlace(out, true);
  }
  return { bars: out, prevClose };
}

/**
 * 分时图 bar：只保留数据里最后一个交易日，按时间升序、时间戳去重，并补上当日累计均价
 * （`avgPrice`，见 cumulativeAvgPrices）。
 * @param base 时间戳缺日期时的基准日（默认当前时间），仅为兼容旧后端存在。
 */
export function mapMinuteBars(data: MinuteData[], base: Date = new Date()): KCLineData[] {
  return parseMinuteSession(data, base).bars;
}

/**
 * 所画交易日的昨收 —— 窗口里紧邻它前面那根 bar 的收盘价，也就是上一个交易日的收盘。
 *
 * 纵轴的 0%（涨跌幅刻度与自适应区间的锚点）是相对**画出来那一天**说的：盘前窗口里画的是
 * 昨日行情，
 * 这时实时行情的 `price - change` 说的是今日昨收，两者差着昨日一整个涨跌幅，曲线会被推到
 * 中心线一侧。所以基准优先从数据里取。
 *
 * 窗口里没有上一交易日时（新股上市首日）返回 null，调用方再退回实时行情。
 */
export function sessionPrevClose(data: MinuteData[], base: Date = new Date()): number | null {
  const len = data.length;
  if (len === 0) return null;

  let lastIdx = -1;
  let lastDay = 0;
  for (let i = len - 1; i >= 0; i--) {
    if (parseMinuteTime(data[i].time, base)) {
      lastIdx = i;
      lastDay = pDay;
      break;
    }
  }
  if (lastIdx < 0) return null;

  for (let i = lastIdx - 1; i >= 0; i--) {
    if (parseMinuteTime(data[i].time, base) && pDay !== lastDay) {
      return data[i].price;
    }
  }
  return null;
}

/** 增量刷新要怎么落到图表上 */
export type SessionUpdate = 'reset' | 'append';

/**
 * 判断本次刷新该整份重挂（reset）还是增量推送（append）。
 *
 * 交易日变了必须重挂：图表的增量回调（subscribeBar → `_addData(data, 'update')`）只会
 * 「时间戳比最后一根大就追加」，上一个交易日的 240 根会留在图里 —— 画出来正是「昨天的下午」
 * 接着今天的早盘，也就是分时图最初那个日期错乱。图里装的是哪一天记不住时也重挂。
 */
export function sessionUpdate(
  renderedSession: string | null,
  bars: readonly { timestamp: number }[],
): SessionUpdate {
  if (bars.length === 0) return 'append';
  if (renderedSession === null) return 'reset';
  return sessionKeyOf(bars[bars.length - 1].timestamp) === renderedSession ? 'append' : 'reset';
}

/** 数据源时区（北京时间 UTC+8，见 src-tauri/src/datasource/market_clock.rs）相对 UTC 的偏移 */
const SOURCE_OFFSET_MINUTES = 8 * 60;

/**
 * 与 bar 时间戳同一口径的「现在」。
 *
 * bar 的时间戳是「数据源给的钟点按**本机**时区拼出来的」（见 stamp），拿它直接和 Date.now()
 * 比就掺进了时差：本机在 UTC+8 以西时，标着 09:35 的那根会被当成还没到的一点，整段会话都
 * 被判成未来、被过期过滤整批丢掉。这里把当下换算到数据源钟点上再按同一口径拼时间戳。
 */
export function beijingNow(now: number = Date.now()): number {
  const local = new Date(now);
  const shifted = new Date(now + (SOURCE_OFFSET_MINUTES + local.getTimezoneOffset()) * 60_000);
  return new Date(
    shifted.getFullYear(), shifted.getMonth(), shifted.getDate(),
    shifted.getHours(), shifted.getMinutes(),
  ).getTime();
}

/**
 * 过滤「明显还没走到」的 bar，但保留数据源返回的**进行中分钟**。
 *
 * 数据源的最后一根是当前这一分钟（腾讯 m1）或当前 5 分钟块（新浪备用源），
 * 标签都是块终点，比 `beijingNow()` 晚 1~5 分钟。一并丢掉的话，分时图要等整块
 * 走完才动 —— 5s 轮询也白搭。这里按数据自身的中位跨度留出未来余量，并把余量
 * 夹在 1~5 分钟：两个数据源都能放行进行中的那根，明显更远的未来 bar 仍然丢弃。
 *
 * 首次加载与 5s 增量刷新必须共用这一条：两处口径不一致时会出现「图里有一根、
 * klineData 里没有」，纵轴区间与横轴排版都会漏算进行中的那根。
 */
export function visibleMinuteBars<T extends { timestamp: number }>(
  bars: readonly T[],
  now: number = beijingNow(),
): T[] {
  if (bars.length === 0) return [];
  // 中位跨度：腾讯 1 分钟、新浪 5 分钟；样本不足时 inferBarMinutes 返回 1
  const intervalMinutes = Math.min(5, Math.max(1, inferBarMinutes(bars)));
  const boundary = now + intervalMinutes * 60_000;
  return bars.filter((bar) => bar.timestamp <= boundary);
}
