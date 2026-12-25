// src/utils/format.ts
import type { MarketSummaryLike } from '@/types';

/**
 * 根据价格的实际小数位数返回合适的显示精度。
 * 规则：如果 price 的小数点后第3位有值（price * 100 的余数 > 0.001），
 *       则用 3 位小数；否则用 2 位。
 * 覆盖：普通股票（2位）、ETF < 1（3位）、可转债 ≥ 1 但精度为 3 位
 */
export function getPricePrecision(price: number): number {
  if (price == null || isNaN(price) || price === 0) return 2;
  const absPrice = Math.abs(price);
  const remainder = Math.abs(absPrice * 100 - Math.round(absPrice * 100));
  return remainder > 0.001 ? 3 : 2;
}

/**
 * 格式化「较昨日同期」的成交额增量。输入单位是元，输出到亿：
 * `+1234亿` / `-987亿`，不足 1 亿按「持平」。
 *
 * 符号必须留在文字里：界面会按应用配色给数字上色（放量=涨色、缩量=跌色，
 * 随「红涨绿跌 / 红跌绿涨」设置翻转），但颜色不是唯一信号 —— 色觉障碍读不出，
 * 而且「持平」不该靠某一种颜色来表达。
 */
export function formatTurnoverDelta(delta: number | null | undefined, fallback = ''): string {
  if (delta == null || isNaN(delta)) return fallback;
  const yi = Math.round(Math.abs(delta) / 1e8);
  if (yi === 0) return '持平';
  return `${delta > 0 ? '+' : '-'}${yi}亿`;
}

/**
 * 格式化单只标的（个股/ETF/指数）的「较昨日同期」放量/缩量资金。输入单位为元。
 *
 * 与全市场口径的 `formatTurnoverDelta`（以亿为单位取整）不同，单只标的的增减跨度
 * 从几十万到上百亿不等，按量级自适应到「亿 / 万」，不足 1 万显示「持平」。
 * 符号（`+` / `-`）始终保留在文字中，不单靠颜色区分方向。
 */
export function formatCapitalDelta(
  delta: number | null | undefined,
  options?: { compact?: boolean; fallback?: string },
): string {
  const fallback = options?.fallback ?? '';
  const compact = options?.compact ?? false;
  if (delta == null || !Number.isFinite(delta)) return fallback;
  const abs = Math.abs(delta);
  if (abs < 1e4) return '持平';
  const sign = delta > 0 ? '+' : '-';
  if (abs >= 1e8) {
    const yi = abs / 1e8;
    if (yi >= 100) return `${sign}${Math.round(yi)}亿`;
    if (yi >= 10 || compact) return `${sign}${yi.toFixed(1)}亿`;
    return `${sign}${yi.toFixed(2)}亿`;
  }
  const wan = abs / 1e4;
  if (wan >= 100 || compact) return `${sign}${Math.round(wan)}万`;
  return `${sign}${wan.toFixed(1)}万`;
}

/**
 * 紧凑成交量刻度格式化（输入为股，输出为手 / 万 / 亿），用于副图右轴刻度与单行图例。
 */
export function formatVolumeCompact(shares: number | null | undefined): string {
  if (shares == null || !Number.isFinite(shares) || shares <= 0) return '0';
  const shou = shares / 100;
  if (shou >= 1e8) return `${(shou / 1e8).toFixed(2)}亿`;
  if (shou >= 1e4) {
    const wan = shou / 1e4;
    return wan >= 100 ? `${Math.round(wan)}万` : `${wan.toFixed(1)}万`;
  }
  return `${Math.round(shou)}手`;
}

/**
 * 指数代码去掉数据源的 `s_` 前缀：`s_sh000001` → `sh000001`。
 *
 * 只去 `s_`，交易所前缀**保留** —— 指数代码跨市场会重号（`sh000001` 上证指数
 * 与 `sz000001` 平安银行），而这里从来拼着名称显示，保留 `sh`/`sz` 只是让人
 * 一眼看出是哪个市场，`s_` 则是腾讯/新浪接口的标记，没有阅读价值。
 */
export function formatIndexCode(code: string): string {
  return code.replace(/^s_/, '');
}

/**
 * 格式化价格字符串
 *
 * `precision` 显式给出时优先（自选表的 ETF/LOF 要固定 3 位，见 getQuotePrecision）；
 * 否则按数值本身自适配。
 */
export function formatPrice(
  price: number | null | undefined,
  fallback = '--',
  precision?: number,
): string {
  if (price == null || isNaN(price)) return fallback;
  return price.toFixed(precision ?? getPricePrecision(price));
}

/** 固定精度 + 千分位价格文本（与 klinecharts `thousandSeparator` 口径一致）。 */
export function formatPriceWithCommas(value: number, precision: number): string {
  return value.toFixed(precision).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
}

const BEIJING_OFFSET_MS = 8 * 60 * 60 * 1000;

/** 将 UTC 毫秒时间戳转换为北京时间（UTC+8）的 `YYYY-MM-DD`。 */
export function formatBeijingDate(tsMs: number): string {
  const bj = new Date(tsMs + BEIJING_OFFSET_MS);
  const y = bj.getUTCFullYear();
  const m = String(bj.getUTCMonth() + 1).padStart(2, '0');
  const day = String(bj.getUTCDate()).padStart(2, '0');
  return `${y}-${m}-${day}`;
}

/**
 * 报价显示精度 —— 按**标的类别**而不是数值决定。
 *
 * ETF/LOF 的最小变动价位是 0.001，必须固定 3 位：1.230 这类整分价格按数值判断
 * 只会得到 2 位，同一只 ETF 的精度会在盘中随价格跳变。其余标的沿用
 * getPricePrecision 的值自适配（可转债 3 位、股票 2 位）。
 *
 * @param code 带交易所前缀的代码（sh588760 / sz159929）
 * @param value 值自适配时参考的数值；涨跌额用涨跌额本身
 */
export function getQuotePrecision(code: string, value?: number): number {
  const category = cnCategory(code);
  if (category === 'ETF' || category === 'LOF') return 3;
  return getPricePrecision(value ?? 0);
}

/**
 * 去掉代码的交易所前缀用于展示（sz000852 → 000852）。
 * 无前缀的代码（HK/US 等）原样返回。
 */
export function formatCode(code: string): string {
  if (code.startsWith('sh') || code.startsWith('sz') || code.startsWith('bj')) {
    return code.slice(2);
  }
  return code;
}

/**
 * 根据完整代码和证券类别生成市场标签（「沪A」「深A」「沪指」「深指」「ETF」等）。
 * category 取值：GP-A / GP-B / ETF / LOF / ZS（指数）。
 */
export function marketTag(code: string, category: string): string {
  const isSh = code.startsWith('sh');
  const isSz = code.startsWith('sz');
  const isBj = code.startsWith('bj');
  switch (category) {
    case 'ZS': return isSh ? '沪指' : isSz ? '深指' : isBj ? '北指' : '指数';
    case 'ETF': return 'ETF';
    case 'LOF': return 'LOF';
    case 'GP-B': return isSh ? '沪B' : isSz ? '深B' : 'B股';
    case 'GP-A': return isSh ? (code.startsWith('sh688') ? '科创' : '沪A') : isSz ? '深A' : isBj ? '北A' : 'A股';
    default: return '';
  }
}

/**
 * 从完整代码推导证券类别（与 Rust 端 `cn_category` 保持一致）：
 * sh 0xxxxx → 指数；sh 5xxxxx → ETF；sh 6xxxxx → A股；sh 9xxxxx → B股
 * sz 399xxx → 指数；sz 159xxx → ETF；sz 16xxxx → LOF；sz 2xxxxx → B股；其余 → A股
 * bj 899xxx → 指数；其余 bj → 北交所 A股
 */
export function cnCategory(code: string): string {
  if (code.startsWith('sh')) {
    const n = code.slice(2);
    if (n.startsWith('0')) return 'ZS';
    if (n.startsWith('5')) return 'ETF';
    if (n.startsWith('9')) return 'GP-B';
    return 'GP-A';
  }
  if (code.startsWith('sz')) {
    const n = code.slice(2);
    if (n.startsWith('39')) return 'ZS';
    if (n.startsWith('159')) return 'ETF';
    if (n.startsWith('16')) return 'LOF';
    if (n.startsWith('2')) return 'GP-B';
    return 'GP-A';
  }
  if (code.startsWith('bj')) {
    const n = code.slice(2);
    if (n.startsWith('899')) return 'ZS';
    return 'GP-A';
  }
  return '';
}

/**
 * 格式化金额（输入为元，输出为 万亿/亿/万/元）。
 * 用于成交额等大额金额的展示。
 * Display: ≥ 1万亿 → "1.84万亿"; ≥ 1亿 → "884.20亿"; ≥ 1万 → "12.34万"; 其余 → "1234元"
 */
export function formatAmount(amount: number | null | undefined, fallback = '--'): string {
  if (amount == null || isNaN(amount) || amount <= 0) return fallback;
  if (amount >= 1e12) return (amount / 1e12).toFixed(2) + '万亿';
  if (amount >= 1e8) return (amount / 1e8).toFixed(2) + '亿';
  if (amount >= 1e4) return (amount / 1e4).toFixed(2) + '万';
  return amount.toFixed(0) + '元';
}

/**
 * 紧凑金额格式化（用于 220px 行情条顶部两行市场概览，减少小数位视觉噪音）。
 * Display: ≥ 1万亿 → "1.34万亿"; ≥ 1000亿 → "9465亿"; 100–999亿 → "884.2亿"; 1–99亿 → "56.78亿"
 */
export function formatCompactAmount(amount: number | null | undefined, fallback = '--'): string {
  if (amount == null || !Number.isFinite(amount) || amount <= 0) return fallback;
  const yi = amount / 1e8;
  if (amount >= 1e12 || Math.round(yi) >= 10000) {
    return (amount / 1e12).toFixed(2) + '万亿';
  }
  if (yi >= 999.95) {
    return Math.round(yi) + '亿';
  }
  if (yi >= 100) {
    return yi.toFixed(1) + '亿';
  }
  if (yi >= 1) {
    return yi.toFixed(2) + '亿';
  }
  if (amount >= 1e4) {
    return Math.round(amount / 1e4) + '万';
  }
  return amount.toFixed(0) + '元';
}

/**
 * 格式化成交量（输入为股，输出为手/万手/亿手）
 * Stock and index volume are normalized to shares (股) by data source adapters.
 * Display: < 1万手 → "1234手"; ≥ 1万手 → "12.34万手";
 *          ≥ 100万手 → "1234万手"; ≥ 1亿手 → "12.34亿手"
 */
export function formatVolume(volume: number | null | undefined, fallback = '--'): string {
  if (volume == null || isNaN(volume)) return fallback;
  const shou = volume / 100; // 股 → 手
  if (shou >= 10000) {
    const wan = shou / 10000;
    if (wan >= 10000) return (wan / 10000).toFixed(2) + '亿手';
    if (wan >= 100) return wan.toFixed(0) + '万手';
    return wan.toFixed(2) + '万手';
  }
  if (shou > 0) return shou.toFixed(0) + '手';
  return '0手';
}

export interface MarketSummaryMetrics {
  turnoverText: string;
  fullTurnoverText: string;
  delta: number | null;
  deltaText: string;
  deltaClass: 'up' | 'down' | 'flat';
  estimatedText: string;
  up: number;
  flat: number;
  down: number;
  totalCount: number;
  breadthAvailable: boolean;
  upPct: string;
  flatPct: string;
  downPct: string;
}

/**
 * 统一计算市场概览条 / 概览头 / 概览浮窗的格式化指标。
 * `deltaClass` 统一按 `formatTurnoverDelta` 的文案判定（`'持平'` 视为中性），消除桌面与手机端阈值漂移。
 */
export function formatMarketSummaryMetrics(
  summary: MarketSummaryLike | null | undefined,
  options?: { compact?: boolean },
): MarketSummaryMetrics {
  const fmt = options?.compact ? formatCompactAmount : formatAmount;
  const turnoverText = fmt(summary?.turnover);
  const fullTurnoverText = formatAmount(summary?.turnover);
  const delta = summary?.turnover_delta ?? null;
  const deltaText = formatTurnoverDelta(delta);
  const deltaClass: 'up' | 'down' | 'flat' =
    delta == null || !deltaText || deltaText === '持平'
      ? 'flat'
      : delta > 0
        ? 'up'
        : delta < 0
          ? 'down'
          : 'flat';
  const est = summary?.estimated_turnover;
  const estimatedText = est != null && est > 0 ? fmt(est, '') : '';
  const up = summary?.up ?? 0;
  const flat = summary?.flat ?? 0;
  const down = summary?.down ?? 0;
  const totalCount = up + flat + down;
  const pct = (n: number) =>
    totalCount > 0 ? `${((n / totalCount) * 100).toFixed(1)}%` : '0%';
  return {
    turnoverText,
    fullTurnoverText,
    delta,
    deltaText,
    deltaClass,
    estimatedText,
    up,
    flat,
    down,
    totalCount,
    breadthAvailable: totalCount > 0,
    upPct: pct(up),
    flatPct: pct(flat),
    downPct: pct(down),
  };
}
