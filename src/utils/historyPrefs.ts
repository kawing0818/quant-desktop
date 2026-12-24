import type { PeriodType } from '@/types';

export type HistoryScope = 'desktop' | 'mobile' | 'popover';
export interface HistoryViewPrefs {
  showSignals: boolean;
  lastPeriod?: PeriodType;
}

type StorageLike = Pick<Storage, 'getItem' | 'setItem'>;
const key = (scope: HistoryScope) => 'quant.history.' + scope;
const periods: PeriodType[] = ['minute', '1min', '5min', '15min', '30min', '60min', 'daily', 'weekly', 'monthly'];

export function loadHistoryPrefs(scope: HistoryScope, storage?: StorageLike): HistoryViewPrefs {
  try {
    const raw = JSON.parse((storage ?? localStorage).getItem(key(scope)) ?? '{}');
    return {
      showSignals: raw.showSignals === true,
      lastPeriod: periods.includes(raw.lastPeriod) ? raw.lastPeriod : undefined,
    };
  } catch {
    return { showSignals: false };
  }
}

export function saveHistoryPrefs(scope: HistoryScope, patch: Partial<HistoryViewPrefs>, storage?: StorageLike) {
  try {
    (storage ?? localStorage).setItem(key(scope), JSON.stringify({ ...loadHistoryPrefs(scope, storage), ...patch }));
  } catch { /* Storage is optional in private browsing. */ }
}
