export const MOBILE_POSITIONS_GROUP = '__positions__';

export function normalizeSavedMobileGroupName(raw: string | null | undefined): string {
  const name = raw?.trim() ?? '';
  return name === '__signals__' || name.startsWith('__stage:') ? '' : name;
}

export function resolveMobileActiveGroupName(options: {
  groupNames: readonly string[];
  current: string;
  saved: string;
  hasPositions: boolean;
}): string {
  const { groupNames, current, hasPositions } = options;
  const saved = normalizeSavedMobileGroupName(options.saved);
  // 首次响应前的临时「自选股」不能覆盖已保存的分组。
  for (const name of [saved, current]) {
    if (name === MOBILE_POSITIONS_GROUP ? hasPositions : groupNames.includes(name)) return name;
  }
  return groupNames[0] ?? current;
}
