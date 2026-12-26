// src/utils/tickerSort.ts — 三端列表共享的排序模式、列头快速循环、可用性判定、稳定排序与冻结重排

export const TICKER_SORT_MODES = [
  'default',
  'change_desc',
  'change_asc',
  'price_desc',
  'price_asc',
  'volume_desc',
  'volume_asc',
  'ma_desc',
  'ma_asc',
  'position_desc',
  'position_asc',
] as const;

export type TickerSortMode = (typeof TICKER_SORT_MODES)[number];
export type TickerQuickSortField = 'change' | 'price' | 'volume';

export interface TickerSortMetrics {
  changePct: number | null;
  price?: number | null;
  volumeRatio: number | null;
  /** 当前触发警示的那条均线周期（MA5=5 … MA120=120）。没有警示为 null。 */
  maPeriod: number | null;
  /** 持仓浮盈亏百分比；无持仓或未开启持仓显示时为 null。 */
  positionPnlPct?: number | null;
}

export interface TickerSortAvailability {
  ma: boolean;
  volume: boolean;
  position?: boolean;
}

export const TICKER_SORT_LABELS: Record<TickerSortMode, { menu: string; short: string; compact: string }> = {
  default: { menu: '默认顺序', short: '', compact: '' },
  change_desc: { menu: '涨幅从高到低', short: '涨↓', compact: '涨↓' },
  change_asc: { menu: '跌幅从高到低', short: '跌↓', compact: '跌↓' },
  price_desc: { menu: '现价从高到低', short: '价↓', compact: '价↓' },
  price_asc: { menu: '现价从低到高', short: '价↑', compact: '价↑' },
  volume_desc: { menu: '放量优先', short: '放量', compact: '量↓' },
  volume_asc: { menu: '缩量优先', short: '缩量', compact: '量↑' },
  ma_desc: { menu: '均线从高到低', short: 'MA↓', compact: 'MA↓' },
  ma_asc: { menu: '均线从低到高', short: 'MA↑', compact: 'MA↑' },
  position_desc: { menu: '持仓浮盈优先', short: '盈↓', compact: '盈↓' },
  position_asc: { menu: '持仓浮亏优先', short: '亏↓', compact: '亏↓' },
};

/** 点击列头字段的统一三态循环：降序 → 升序 → 默认。 */
export function cycleTickerFieldSort(
  current: TickerSortMode,
  field: TickerQuickSortField,
): TickerSortMode {
  if (field === 'change') {
    return current === 'change_desc'
      ? 'change_asc'
      : current === 'change_asc'
        ? 'default'
        : 'change_desc';
  }
  if (field === 'price') {
    return current === 'price_desc'
      ? 'price_asc'
      : current === 'price_asc'
        ? 'default'
        : 'price_desc';
  }
  return current === 'volume_desc'
    ? 'volume_asc'
    : current === 'volume_asc'
      ? 'default'
      : 'volume_desc';
}

/** 非法或缺失值回退为 `default`。旧值 `ma` 按「均线从高到低」读。 */
export function parseTickerSortMode(raw: string | null | undefined): TickerSortMode {
  if (raw === 'ma') return 'ma_desc';
  return (TICKER_SORT_MODES as readonly string[]).includes(raw ?? '')
    ? (raw as TickerSortMode)
    : 'default';
}

/** 依赖的显示开关关闭时，对应排序模式不可用。 */
export function isTickerSortAvailable(
  mode: TickerSortMode,
  availability: TickerSortAvailability,
): boolean {
  if (mode === 'ma_desc' || mode === 'ma_asc') return availability.ma;
  if (mode === 'volume_desc' || mode === 'volume_asc') return availability.volume;
  if (mode === 'position_desc' || mode === 'position_asc') return availability.position ?? true;
  return true;
}

/** 当前模式不可用时自动退回 `default`。 */
export function effectiveTickerSortMode(
  mode: TickerSortMode,
  availability: TickerSortAvailability,
): TickerSortMode {
  return isTickerSortAvailable(mode, availability) ? mode : 'default';
}

function extractSortKey(mode: TickerSortMode, metrics: TickerSortMetrics): number | null {
  switch (mode) {
    case 'change_desc':
    case 'change_asc': {
      const v = metrics.changePct;
      return v !== null && Number.isFinite(v) ? v : null;
    }
    case 'price_desc':
    case 'price_asc': {
      const v = metrics.price ?? null;
      return v !== null && Number.isFinite(v) ? v : null;
    }
    case 'volume_desc':
    case 'volume_asc': {
      const v = metrics.volumeRatio;
      return v !== null && Number.isFinite(v) ? v : null;
    }
    case 'ma_desc':
    case 'ma_asc': {
      const v = metrics.maPeriod;
      return v !== null && Number.isFinite(v) ? v : null;
    }
    case 'position_desc':
    case 'position_asc': {
      const v = metrics.positionPnlPct ?? null;
      return v !== null && Number.isFinite(v) ? v : null;
    }
    default:
      return null;
  }
}

/**
 * 稳定排序：
 * - `default` 原样返回浅拷贝；
 * - 无数据（null / 非有限数）在升序与降序下都排在最后；
 * - 数值相同时保持原先后顺序；
 * - 均线模式按当前警示均线的周期排：`ma_desc` 为 MA120→MA5，`ma_asc` 相反；没触发的排最后。
 */
export function sortTickerItems<T>(
  items: readonly T[],
  mode: TickerSortMode,
  getMetrics: (item: T) => TickerSortMetrics,
): T[] {
  if (mode === 'default' || items.length <= 1) {
    return [...items];
  }

  const descending =
    mode === 'change_desc'
    || mode === 'price_desc'
    || mode === 'volume_desc'
    || mode === 'ma_desc'
    || mode === 'position_desc';
  const keyed = items.map((item, idx) => ({
    item,
    idx,
    key: extractSortKey(mode, getMetrics(item)),
  }));

  keyed.sort((a, b) => {
    if (a.key === null && b.key === null) return a.idx - b.idx;
    if (a.key === null) return 1;
    if (b.key === null) return -1;
    const diff = descending ? b.key - a.key : a.key - b.key;
    return diff !== 0 ? diff : a.idx - b.idx;
  });

  return keyed.map((entry) => entry.item);
}

/**
 * 悬停/按住冻结：按快照里的 key 顺序重排，消失的标的自动移除，新出现的标的按当前排序顺序追加到末尾。
 */
export function applyFrozenOrder<T extends { key: string }>(
  items: readonly T[],
  frozenKeys: readonly string[],
): T[] {
  if (items.length === 0) return [];
  if (frozenKeys.length === 0) return [...items];

  const byKey = new Map<string, T>();
  for (const item of items) {
    byKey.set(item.key, item);
  }

  const result: T[] = [];
  const placed = new Set<string>();

  for (const key of frozenKeys) {
    if (placed.has(key)) continue;
    const found = byKey.get(key);
    if (found) {
      result.push(found);
      placed.add(key);
    }
  }

  for (const item of items) {
    if (!placed.has(item.key)) {
      result.push(item);
      placed.add(item.key);
    }
  }

  return result;
}
