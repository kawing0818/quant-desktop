// src/utils/strategyFormat.ts — V14 全天候双核策略与持仓成本格式化工具
import type {
  StockPosition,
  V14ActionPlan,
  V14Config,
  V14MarketSnapshot,
  V14PlanStatus,
  V14Thermometer,
  V14Tier,
  V14TradeOrder,
  V14UserState,
} from '@/types';
import { cnCategory, formatIndexCode } from './format';

export interface MarketThermometerDisplay {
  label: string;
  guidance: string;
  compact: string;
  tone: 'bull' | 'neutral' | 'bear';
}

export type BadgeTone = 'risk' | 'buy' | 'alt' | 'near' | 'quiet';

export interface CompactTickerBadge {
  text: string;
  tone: Exclude<BadgeTone, 'quiet'>;
  title?: string;
}

export interface WatchSignalSubrow {
  label: string;
  tone: Exclude<BadgeTone, 'quiet'>;
  rightText: string;
  shortTag: string;
  title: string;
}

export interface V14TierOption {
  key: V14Tier;
  code: string;
  title: string;
  shortLabel: string;
  label: string;
  split: string;
  highlight: string;
  desc: string;
  domesticOnly: boolean;
  recommended?: boolean;
}

export interface V14HoldingRow {
  group: string;
  engine: 'stock' | 'all_weather_etf' | 'parking_bond';
  code: string;
  name: string;
  shares: number;
  costPrice: number;
  refPrice: number;
  marketValue: number;
  pnlPct: number;
  pnlYuan: number;
  entryDate: string;
}

export interface V14OrderSummary {
  sellCount: number;
  buyCount: number;
  sellTotal: number;
  buyTotal: number;
}

export interface V14TickerActionBanner {
  badge: string;
  text: string;
  countText: string;
  tone: 'danger' | 'warn' | 'info';
}

/** 根据 V14 持仓分仓归属与突发排雷告警生成紧凑微标（看盘表、行情条与手机端共用）。 */
export function formatV14StockBadge(
  tranche: string | null | undefined,
  alerts: readonly string[] | null | undefined,
): CompactTickerBadge | null {
  if (alerts && alerts.length > 0) {
    return {
      text: '突雷',
      tone: 'risk',
      title: `V14 排雷预警：${alerts.join('；')}`,
    };
  }
  if (tranche) {
    const label = tranche === 'ETF' || tranche === '国债' ? `V14·${tranche}` : `V14·${tranche}仓`;
    return {
      text: label,
      tone: 'near',
      title: `V14 策略持仓（${label}）`,
    };
  }
  return null;
}

export const V14_TIER_OPTIONS: ReadonlyArray<V14TierOption> = [
  {
    key: 'd5_dom60',
    code: 'D5',
    title: '均衡双核',
    shortLabel: '均衡双核 D5',
    label: '均衡双核 D5（推荐）',
    split: '60% 股票 + 40% 国内商品ETF',
    highlight: '零 QDII 溢价 · 历史回撤约 -8.9%',
    desc: '60% V14(国债) + 40% 纯国内6只商品全天候 · 零QDII溢价坑 · 回撤约-8.9%',
    domesticOnly: true,
    recommended: true,
  },
  {
    key: 'd0d_bond',
    code: 'D0d',
    title: '纯股进攻',
    shortLabel: '纯股进攻 D0d',
    label: '纯股进攻单核 D0d',
    split: '100% 股票 + 国债避险',
    highlight: '冲高复利 · 纯国内资产',
    desc: '100% V14(国债避险) · 冲高复利 · 零海外QDII',
    domesticOnly: true,
  },
  {
    key: 'd6_dom50',
    code: 'D6',
    title: '国内极稳',
    shortLabel: '国内极稳 D6',
    label: '国内极稳双核 D6',
    split: '50% 股票 + 50% 国内商品ETF',
    highlight: '个位数极低回撤 · 零 QDII',
    desc: '50% V14(国债) + 50% 纯国内6只商品全天候 · 最低个位数回撤',
    domesticOnly: true,
  },
  {
    key: 'd2_g70',
    code: 'D2',
    title: '全球偏攻',
    shortLabel: '全球偏攻 D2',
    label: '偏攻全球双核 D2',
    split: '70% 股票 + 30% 全球ETF',
    highlight: '偏进攻跨市场风险平价',
    desc: '70% V14(国债) + 30% 全球+商品10只风险平价',
    domesticOnly: false,
  },
  {
    key: 'd3_g60',
    code: 'D3',
    title: '全球平衡',
    shortLabel: '全球平衡 D3',
    label: '平衡全球双核 D3',
    split: '60% 股票 + 40% 全球ETF',
    highlight: '攻守兼备跨市场分散',
    desc: '60% V14(国债) + 40% 全球+商品10只风险平价',
    domesticOnly: false,
  },
  {
    key: 'd4_g50',
    code: 'D4',
    title: '全球极稳',
    shortLabel: '全球极稳 D4',
    label: '极稳全球双核 D4',
    split: '50% 股票 + 50% 全球ETF',
    highlight: '最高夏普 · 跨市场稳健复利',
    desc: '50% V14(国债) + 50% 全球+商品10只风险平价 · 最高夏普',
    domesticOnly: false,
  },
];

export const V14_CAPITAL_PRESETS: ReadonlyArray<number> = [50000, 100000, 200000, 500000];

export function v14TierMeta(tier: V14Tier): V14TierOption {
  return V14_TIER_OPTIONS.find((t) => t.key === tier) ?? V14_TIER_OPTIONS[0];
}

/** 将本金格式化为简洁标签（如 100000 -> "10万"，15500 -> "¥15,500"）。 */
export function formatV14CapitalCompact(yuan: number | null | undefined): string {
  if (yuan == null || !Number.isFinite(yuan) || yuan <= 0) return '--';
  if (yuan >= 10000 && yuan % 1000 === 0) {
    const wan = yuan / 10000;
    return `${Number.isInteger(wan) ? wan.toFixed(0) : wan.toFixed(1)}万`;
  }
  return formatYuan(yuan);
}

/** 生成策略顶栏「方案配置胶囊」的一行摘要（桌面与手机共用）。 */
export function v14ConfigSummaryText(config: V14Config): string {
  const tier = v14TierMeta(config.tier);
  const parts = [`${tier.title} ${tier.code}`, formatV14CapitalCompact(config.total_capital)];
  if (config.exclude_star_688) parts.push('不含688');
  return parts.join(' · ');
}

/** 汇总买卖指令笔数与预估成交总额。 */
export function summarizeV14Orders(orders: readonly V14TradeOrder[] | null | undefined): V14OrderSummary {
  const out: V14OrderSummary = { sellCount: 0, buyCount: 0, sellTotal: 0, buyTotal: 0 };
  if (!orders) return out;
  for (const o of orders) {
    if (o.action === 'sell') {
      out.sellCount += 1;
      out.sellTotal += o.est_amount;
    } else {
      out.buyCount += 1;
      out.buyTotal += o.est_amount;
    }
  }
  return out;
}

/** 构造实盘持仓明细列表（桌面账本与手机账本共用同一口径）。 */
export function buildV14HoldingsRows(
  userState: V14UserState | null | undefined,
  snapshot: V14MarketSnapshot | null | undefined,
): V14HoldingRow[] {
  if (!userState) return [];
  const refPriceOf = (code: string, fallback: number): number => {
    const p = snapshot?.ref_prices?.[code];
    return p != null && Number.isFinite(p) && p > 0 ? p : fallback;
  };
  const out: V14HoldingRow[] = [];
  const pushRow = (
    group: string,
    engine: V14HoldingRow['engine'],
    h: { code: string; name: string; shares: number; cost_price: number; entry_date: string },
  ) => {
    const rp = refPriceOf(h.code, h.cost_price);
    const mv = rp * h.shares;
    const costVal = h.cost_price * h.shares;
    const pnlPct = h.cost_price > 0 ? ((rp - h.cost_price) / h.cost_price) * 100 : 0;
    out.push({
      group,
      engine,
      code: h.code,
      name: h.name,
      shares: h.shares,
      costPrice: h.cost_price,
      refPrice: rp,
      marketValue: mv,
      pnlPct,
      pnlYuan: mv - costVal,
      entryDate: h.entry_date,
    });
  };
  for (const tr of userState.tranches) {
    for (const h of tr.holdings) pushRow(`${tr.id}仓`, 'stock', h);
  }
  for (const h of userState.etf_holdings) {
    pushRow('全天候ETF', 'all_weather_etf', h);
  }
  for (const h of userState.parking_holdings) {
    pushRow('国债避险', 'parking_bond', h);
  }
  return out;
}

/** 仅在今日存在待处理指令或突发排雷时，生成悬浮行情条与概览浮窗的极简提醒条。 */
export function formatV14TickerAction(plan: V14ActionPlan | null | undefined): V14TickerActionBanner | null {
  if (!plan || plan.status === 'rest') return null;
  if (plan.risk_alerts.length > 0) {
    return {
      badge: '突雷',
      text: `${plan.risk_alerts[0].name}等 ${plan.risk_alerts.length} 只持仓告警`,
      countText: `${plan.risk_alerts.length}项`,
      tone: 'danger',
    };
  }
  if (plan.orders.length === 0) return null;
  const meta = v14PlanStatusMeta(plan.status);
  const tone = meta.tone === 'danger' ? 'danger' : meta.tone === 'info' ? 'info' : 'warn';
  const shortText =
    plan.status === 'initial_build'
      ? '首次建仓待执行'
      : plan.status === 'brake_defense'
        ? `防守降仓至 ${plan.target_equity_pct.toFixed(0)}%`
        : plan.status === 'etf_rebalance'
          ? '全天候 ETF 再平衡'
          : plan.due_tranches.length > 0
            ? `${plan.due_tranches.join('/')}仓例行轮换`
            : meta.badge;
  return {
    badge: 'V14',
    text: shortText,
    countText: `${plan.orders.length}笔`,
    tone,
  };
}

export function formatV14Thermometer(
  thermo: V14Thermometer | null | undefined,
): MarketThermometerDisplay {
  if (!thermo) {
    return {
      label: '待同步',
      guidance: '同步全市场数据后展示 6 档温度计',
      compact: 'V14 · 待同步',
      tone: 'neutral',
    };
  }
  const tone: 'bull' | 'neutral' | 'bear' =
    thermo.tone === 'bull' || thermo.tone === 'ice'
      ? 'bull'
      : thermo.tone === 'defense'
        ? 'bear'
        : 'neutral';
  return {
    label: `${thermo.regime_label} ${thermo.score}分`,
    guidance: `目标股仓 ${thermo.target_equity_pct}% · ${thermo.cap_mode_desc}`,
    compact: `${thermo.regime_label} · 股仓${thermo.target_equity_pct}%`,
    tone,
  };
}

export function v14PlanStatusMeta(status: V14PlanStatus) {
  switch (status) {
    case 'risk_alert':
      return { badge: '突发排雷告警', tone: 'danger' as const };
    case 'brake_defense':
      return { badge: '大盘防守刹车', tone: 'danger' as const };
    case 'routine_rotate':
      return { badge: '例行分仓轮换', tone: 'warn' as const };
    case 'etf_rebalance':
      return { badge: '双周 ETF 再平衡', tone: 'warn' as const };
    case 'initial_build':
      return { badge: '首次建仓引导', tone: 'info' as const };
    default:
      return { badge: '今日安心躺平', tone: 'ok' as const };
  }
}

/** 打开东财个股公告页的直达链接（买前 5 秒肉眼瞄一眼公告，零黑盒）。 */
export function eastmoneyNoticeUrl(code: string): string {
  const digits = code.replace(/^(sh|sz|bj)/i, '');
  return `https://data.eastmoney.com/notices/stock/${digits}.html`;
}

export function formatYuan(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v)) return '--';
  if (Math.abs(v) >= 1e4) {
    return `¥${v.toLocaleString('zh-CN', { maximumFractionDigits: 0 })}`;
  }
  return `¥${v.toLocaleString('zh-CN', { minimumFractionDigits: 0, maximumFractionDigits: 2 })}`;
}

/** 是否为 CN A 股个股或场内 ETF（排除指数/LOF/B股/港美股）。 */
export function isStrategyEligible(code: string, market: string): boolean {
  if (market.toUpperCase() !== 'CN') return false;
  const cat = cnCategory(code);
  return cat === 'GP-A' || cat === 'ETF';
}

/** 是否支持录入持仓成本与展示图表成本线（仅排除指数）。 */
export function supportsPosition(
  code: string,
  market: string,
  kind?: 'index' | 'stock',
): boolean {
  if (kind === 'index') return false;
  const trimmed = code.trim();
  if (!trimmed) return false;
  if (market.toUpperCase() === 'CN' && cnCategory(formatIndexCode(trimmed)) === 'ZS') {
    return false;
  }
  return true;
}

export function positionToUpsertPayload(
  pos: StockPosition,
  override?: { code?: string; market?: string },
) {
  return {
    code: override?.code ?? pos.code,
    market: override?.market ?? pos.market,
    costPrice: pos.cost_price,
    quantity: pos.quantity ?? null,
    stopLossPct: pos.stop_loss_pct ?? null,
    takeProfitPct: pos.take_profit_pct ?? null,
    stopLossPrice: pos.stop_loss_price ?? null,
    entryDate: pos.entry_date ?? null,
    autoStopPrice: pos.auto_stop_price ?? null,
    partialTpDone: pos.partial_tp_done ?? false,
  };
}

export function calcPositionPnlPct(
  price: number | null | undefined,
  costPrice: number | null | undefined,
): number | null {
  if (
    price == null ||
    costPrice == null ||
    !Number.isFinite(price) ||
    !Number.isFinite(costPrice) ||
    price <= 0 ||
    costPrice <= 0
  ) {
    return null;
  }
  return ((price - costPrice) / costPrice) * 100;
}

export interface TickerPositionDisplay {
  costText: string;
  pnlText: string;
  tone: 'up' | 'down' | 'flat';
}

export function formatTickerPositionDisplay(
  costPrice: number | null | undefined,
  currentPrice: number | null | undefined,
  precision: number,
): TickerPositionDisplay | null {
  if (costPrice == null || !Number.isFinite(costPrice) || !(costPrice > 0)) {
    return null;
  }
  const pnl = calcPositionPnlPct(currentPrice, costPrice);
  const tone: 'up' | 'down' | 'flat' =
    pnl === null || Math.abs(pnl) < 1e-6 ? 'flat' : pnl > 0 ? 'up' : 'down';
  return {
    costText: costPrice.toFixed(precision),
    pnlText: pnl !== null ? formatSignedPct(pnl, 1) : '--',
    tone,
  };
}

export function formatSignedPct(v: number | null | undefined, digits = 2): string {
  if (v == null || !Number.isFinite(v)) return '--';
  const sign = v > 0 ? '+' : '';
  return `${sign}${v.toFixed(digits)}%`;
}

export function sortItemsByPosition<T extends { code: string; market: string; kind?: 'index' | 'stock' }>(
  items: readonly T[],
  hasPosition: (code: string, market?: string) => boolean,
): T[] {
  const seen = new Set<string>();
  const matched: T[] = [];
  for (const item of items) {
    if (!supportsPosition(item.code, item.market, item.kind)) continue;
    const key = `${item.market}:${item.code}`;
    if (seen.has(key)) continue;
    seen.add(key);
    if (hasPosition(item.code, item.market)) {
      matched.push(item);
    }
  }
  return matched;
}

export function pctToneClass(v: number | null | undefined): 'up' | 'down' | 'flat' {
  if (v == null || !Number.isFinite(v) || Math.abs(v) < 1e-6) return 'flat';
  return v > 0 ? 'up' : 'down';
}

/**
 * 解析成交打卡的实际交易日期（北京时间 YYYY-MM-DD）：
 * 盘中 14:40–14:50 按昨收快照下单时，自动记账到「今日」而非昨天快照日；
 * 周末或快照已是今日时，沿用快照日期。
 */
export function resolveV14ExecutionDate(snapshotDate?: string | null, now = new Date()): string {
  const bjMs = now.getTime() + 8 * 3600 * 1000;
  const bj = new Date(bjMs);
  const dow = bj.getUTCDay(); // 0=Sun, 6=Sat
  const todayStr = `${bj.getUTCFullYear()}-${String(bj.getUTCMonth() + 1).padStart(2, '0')}-${String(
    bj.getUTCDate(),
  ).padStart(2, '0')}`;
  const isWeekday = dow >= 1 && dow <= 5;
  if (snapshotDate && /^\d{4}-\d{2}-\d{2}$/.test(snapshotDate)) {
    if (isWeekday && todayStr > snapshotDate) {
      return todayStr;
    }
    return snapshotDate;
  }
  return todayStr;
}

/** 估算券商真实手续费与印花税（与后端 `record_executions` 口径一致）。 */
export function estimateV14OrderFee(
  engine: 'stock' | 'parking_bond' | 'all_weather_etf',
  action: 'buy' | 'sell',
  amount: number,
): number {
  if (!Number.isFinite(amount) || amount <= 0) return 0;
  if (engine === 'stock') {
    const comm = Math.max(5, amount * 0.00025);
    const stamp = action === 'sell' ? amount * 0.0005 : 0;
    return Number((comm + stamp).toFixed(2));
  }
  return Number(Math.max(1, amount * 0.0002).toFixed(2));
}
