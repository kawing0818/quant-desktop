/** 行情条「买卖点」虚拟视图。 */
export const TICKER_SIGNALS_GROUP_ID = -1;
/** 行情条「持仓」虚拟视图。 */
export const TICKER_POSITIONS_GROUP_ID = -2;

export function isTickerVirtualGroupId(groupId: number): boolean {
  return groupId === TICKER_SIGNALS_GROUP_ID || groupId === TICKER_POSITIONS_GROUP_ID;
}

/** 行情条可记住的分组：实体分组正整数，或买卖点 / 持仓虚拟视图。 */
export function parseTickerActiveGroupId(raw: string | null | undefined): number | null {
  if (!raw) return null;
  const n = Number.parseInt(raw, 10);
  if (!Number.isInteger(n)) return null;
  return n > 0 || isTickerVirtualGroupId(n) ? n : null;
}

export function isTickerActiveGroupIdWritable(groupId: number): boolean {
  return Number.isInteger(groupId) && (groupId > 0 || isTickerVirtualGroupId(groupId));
}

export function resolveTickerFallbackGroupId(
  groupIds: readonly number[],
  defaultGroupId: number,
): number {
  if (groupIds.includes(defaultGroupId)) return defaultGroupId;
  return groupIds[0] ?? 0;
}

/** 启动时恢复上次视图；持仓是否还在要等持仓列表就绪后再判定。 */
export function resolveTickerInitialGroupId(
  saved: number | null,
  groupIds: readonly number[],
  defaultGroupId: number,
): number {
  if (saved !== null && isTickerVirtualGroupId(saved)) return saved;
  if (saved !== null && groupIds.includes(saved)) return saved;
  return resolveTickerFallbackGroupId(groupIds, defaultGroupId);
}
