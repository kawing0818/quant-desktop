// src/utils/keys.ts
// Shared injection keys and layout navigation types for cross-component coordination

export const CLEAR_INDEX_DETAIL_KEY = Symbol('clearIndexDetail');

export interface OpenStrategyTarget {
  code: string;
  market: string;
}

export type DesktopWorkspace = 'watch' | 'market' | 'backtest' | 'settings';

export type SettingsSectionKey =
  | 'index'
  | 'market'
  | 'watchlist'
  | 'ticker'
  | 'general'
  | 'sync'
  | 'about';
