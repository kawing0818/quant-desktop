export const MOBILE_WATCH_GROUP_KEY = '__watch__';

export function normalizeSavedMobileGroupName(raw: string | null | undefined): string {
  const name = raw?.trim() ?? '';
  if (
    name === MOBILE_WATCH_GROUP_KEY
    || name === '__signals__'
    || name === '__positions__'
    || name.startsWith('__stage:')
  ) {
    return MOBILE_WATCH_GROUP_KEY;
  }
  return name;
}

export function resolveMobileActiveGroupName(options: {
  groupNames: readonly string[];
  current: string;
  saved: string;
}): string {
  const { groupNames } = options;
  const valid = new Set<string>([MOBILE_WATCH_GROUP_KEY, ...groupNames]);
  const saved = normalizeSavedMobileGroupName(options.saved);
  const current = normalizeSavedMobileGroupName(options.current);
  for (const name of [current, saved]) {
    if (name && valid.has(name)) return name;
  }
  return MOBILE_WATCH_GROUP_KEY;
}

