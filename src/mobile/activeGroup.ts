export function normalizeSavedMobileGroupName(raw: string | null | undefined): string {
  const name = raw?.trim() ?? '';
  return name === '__signals__' || name === '__positions__' || name.startsWith('__stage:') ? '' : name;
}

export function resolveMobileActiveGroupName(options: {
  groupNames: readonly string[];
  current: string;
  saved: string;
}): string {
  const { groupNames, current } = options;
  const saved = normalizeSavedMobileGroupName(options.saved);
  for (const name of [saved, current]) {
    if (groupNames.includes(name)) return name;
  }
  return groupNames[0] ?? current;
}
