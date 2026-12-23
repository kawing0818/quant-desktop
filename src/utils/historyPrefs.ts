import type { PeriodType } from '@/types';

export type HistoryScope = 'desktop' | 'mobile' | 'popover';
export interface HistoryViewPrefs {
  historyOpen: boolean;
  showSignals: boolean;
  signalsTouched: boolean;
  lastPeriod?: PeriodType;
}

type StorageLike = Pick<Storage, 'getItem' | 'setItem'>;
const key = (scope: HistoryScope) => 'quant.history.' + scope;
const periods: PeriodType[] = ['minute', '1min', '5min', '15min', '30min', '60min', 'daily', 'weekly', 'monthly'];

export function loadHistoryPrefs(scope: HistoryScope, storage?: StorageLike): HistoryViewPrefs {
  try {
    const raw = JSON.parse((storage ?? localStorage).getItem(key(scope)) ?? '{}');
    return {
      historyOpen: raw.historyOpen === true,
      signalsTouched: raw.signalsTouched === true,
      showSignals: raw.showSignals === true,
      lastPeriod: periods.includes(raw.lastPeriod) ? raw.lastPeriod : undefined,
    };
  } catch {
    return { historyOpen: false, signalsTouched: false, showSignals: false };
  }
}

export function saveHistoryPrefs(scope: HistoryScope, patch: Partial<HistoryViewPrefs>, storage?: StorageLike) {
  try {
    (storage ?? localStorage).setItem(key(scope), JSON.stringify({ ...loadHistoryPrefs(scope, storage), ...patch }));
  } catch { /* Storage is optional in private browsing. */ }
}

export function applyHistoryToggle(current: HistoryViewPrefs, nextOpen: boolean): HistoryViewPrefs {
  return { ...current, historyOpen: nextOpen, showSignals: nextOpen && !current.signalsTouched || current.showSignals };
}
