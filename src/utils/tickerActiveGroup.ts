import type { TickerGroupMode } from './prefs';

export const TICKER_SIGNALS_GROUP_ID = -1;
export const TICKER_POSITIONS_GROUP_ID = -2;

export function isTickerActiveGroupIdWritable(id: number): boolean {
  return Number.isSafeInteger(id) && (id > 0 || id === TICKER_SIGNALS_GROUP_ID);
}

export function parseTickerActiveGroupId(raw: string | null | undefined): number | null {
  const id = Number(raw);
  if ([TICKER_POSITIONS_GROUP_ID, -11, -12, -13, -14].includes(id)) return TICKER_SIGNALS_GROUP_ID;
  return isTickerActiveGroupIdWritable(id) ? id : null;
}

export function resolveTickerGroupIdForMode(options: {
  mode: TickerGroupMode;
  saved: number | null;
  current: number;
  groupIds: readonly number[];
  hasPositions?: boolean;
  positionsReady?: boolean;
}): number {
  const { mode, current, saved, groupIds } = options;
  if (!current && mode === 'stage') return TICKER_SIGNALS_GROUP_ID;
  const id = current || saved;
  return id && id > 0 && groupIds.includes(id) ? id : TICKER_SIGNALS_GROUP_ID;
}
