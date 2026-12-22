/** 跨分组「买卖点」虚拟视图。 */
export const MOBILE_SIGNALS_GROUP = '__signals__';
/** 跨分组「持仓」虚拟视图。 */
export const MOBILE_POSITIONS_GROUP = '__positions__';

export function isMobileVirtualGroup(name: string): boolean {
  return name === MOBILE_SIGNALS_GROUP || name === MOBILE_POSITIONS_GROUP;
}

/** 读出上次视图：实体分组名，或买卖点 / 持仓虚拟视图。 */
export function normalizeSavedMobileGroupName(raw: string | null | undefined): string {
  return raw?.trim() ?? '';
}

/**
 * 启动或分组列表变化时解析当前应展示的分组。
 *
 * 优先恢复本机记下的上次视图（含买卖点 / 持仓）。行情尚未带回真实分组时，
 * 前端会临时合成「自选股」，若此时把选中项改成该兜底名，真实列表到达后
 * 「自选股」仍然有效，就会把上次分组冲掉。只要保存的名字还在当前列表里，
 * 就继续用它。持仓视图在确认已无持仓后，回落到第一个实体分组。
 */
export function resolveMobileActiveGroupName(options: {
  groupNames: readonly string[];
  current: string;
  saved: string;
  hasPositions: boolean;
}): string {
  const { groupNames, current, hasPositions } = options;
  const saved = normalizeSavedMobileGroupName(options.saved);
  if (groupNames.length === 0) return current;

  if (saved === MOBILE_SIGNALS_GROUP) return MOBILE_SIGNALS_GROUP;
  if (saved === MOBILE_POSITIONS_GROUP) {
    return hasPositions ? MOBILE_POSITIONS_GROUP : (groupNames[0] ?? current);
  }

  if (current === MOBILE_SIGNALS_GROUP) return current;
  if (current === MOBILE_POSITIONS_GROUP) {
    if (hasPositions) return current;
    if (saved && groupNames.includes(saved)) return saved;
    return groupNames[0] ?? current;
  }

  if (saved && groupNames.includes(saved)) return saved;
  if (groupNames.includes(current)) return current;
  return groupNames[0] ?? current;
}
