// src/utils/tickerSort.ts — 双端行情条共享的排序模式、可用性判定、稳定排序与冻结重排

export const TICKER_SORT_MODES = [
  'default',
  'change_desc',
  'change_asc',
  'volume_desc',
  'volume_asc',
  'ma',
] as const;

export type TickerSortMode = (typeof TICKER_SORT_MODES)[number];

export interface TickerSortMetrics {
  changePct: number | null;
  volumeRatio: number | null;
  ma: { level: 1 | 2; absDistancePct: number } | null;
}

export interface TickerSortAvailability {
  ma: boolean;
  volume: boolean;
}

export const TICKER_SORT_LABELS: Record<TickerSortMode, { menu: string; short: string }> = {
  default: { menu: '默认顺序', short: '' },
  change_desc: { menu: '涨幅从高到低', short: '涨↓' },
  change_asc: { menu: '跌幅从高到低', short: '跌↓' },
  volume_desc: { menu: '放量优先', short: '放量' },
  volume_asc: { menu: '缩量优先', short: '缩量' },
  ma: { menu: '均线警示优先', short: 'MA' },
};

/** 非法或缺失值回退为 `default`。 */
export function parseTickerSortMode(raw: string | null | undefined): TickerSortMode {
  return (TICKER_SORT_MODES as readonly string[]).includes(raw ?? '')
    ? (raw as TickerSortMode)
    : 'default';
}

/** 依赖的显示开关关闭时，对应排序模式不可用。 */
export function isTickerSortAvailable(
  mode: TickerSortMode,
  availability: TickerSortAvailability,
): boolean {
  if (mode === 'ma') return availability.ma;
  if (mode === 'volume_desc' || mode === 'volume_asc') return availability.volume;
  return true;
}

/** 当前模式不可用时自动退回 `default`。 */
export function effectiveTickerSortMode(
  mode: TickerSortMode,
  availability: TickerSortAvailability,
): TickerSortMode {
  return isTickerSortAvailable(mode, availability) ? mode : 'default';
}

const MA_LEVEL_WEIGHT = 1_000_000;

function extractSortKey(mode: TickerSortMode, metrics: TickerSortMetrics): number | null {
  switch (mode) {
    case 'change_desc':
    case 'change_asc': {
      const v = metrics.changePct;
      return v !== null && Number.isFinite(v) ? v : null;
    }
    case 'volume_desc':
    case 'volume_asc': {
      const v = metrics.volumeRatio;
      return v !== null && Number.isFinite(v) ? v : null;
    }
    case 'ma': {
      const ma = metrics.ma;
      if (!ma || !Number.isFinite(ma.absDistancePct)) return null;
      return (2 - ma.level) * MA_LEVEL_WEIGHT + Math.abs(ma.absDistancePct);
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
 * - `ma` 模式：触线(L2) 优先于常规(L1)，同级按 `|乖离|` 从小到大。
 */
export function sortTickerItems<T>(
  items: readonly T[],
  mode: TickerSortMode,
  getMetrics: (item: T) => TickerSortMetrics,
): T[] {
  if (mode === 'default' || items.length <= 1) {
    return [...items];
  }

  const descending = mode === 'change_desc' || mode === 'volume_desc';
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
