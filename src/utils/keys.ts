// src/utils/keys.ts
// Shared injection keys for cross-component coordination

export const CLEAR_INDEX_DETAIL_KEY = Symbol('clearIndexDetail');

export interface OpenStrategyTarget {
  code: string;
  market: string;
}

export const OPEN_STRATEGY_PAGE_KEY = Symbol('openStrategyPage');
