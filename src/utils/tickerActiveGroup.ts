import type { StockStage } from '@/types';
import type { TickerGroupMode } from './prefs';
import { TICKER_STAGE_TABS } from './strategyFormat';

/** 行情条「买卖点」虚拟视图。 */
export const TICKER_SIGNALS_GROUP_ID = -1;
/** 行情条「持仓」虚拟视图。 */
export const TICKER_POSITIONS_GROUP_ID = -2;
/** 行情条策略自动分队虚拟视图（避开 -3..-10 以兼容历史校验）。 */
export const TICKER_STAGE_PULLBACK_READY_ID = -11;
export const TICKER_STAGE_WAIT_B_WAVE_ID = -12;
export const TICKER_STAGE_WAIT_PULLBACK_ID = -13;
export const TICKER_STAGE_TREND_BROKEN_ID = -14;

const STAGE_TO_ID: Record<StockStage, number> = {
  pullback_ready: TICKER_STAGE_PULLBACK_READY_ID,
  wait_b_wave: TICKER_STAGE_WAIT_B_WAVE_ID,
  wait_pullback: TICKER_STAGE_WAIT_PULLBACK_ID,
  trend_broken: TICKER_STAGE_TREND_BROKEN_ID,
};

const ID_TO_STAGE: Record<number, StockStage> = {
  [TICKER_STAGE_PULLBACK_READY_ID]: 'pullback_ready',
  [TICKER_STAGE_WAIT_B_WAVE_ID]: 'wait_b_wave',
  [TICKER_STAGE_WAIT_PULLBACK_ID]: 'wait_pullback',
  [TICKER_STAGE_TREND_BROKEN_ID]: 'trend_broken',
};

export function stageToTickerGroupId(stage: StockStage): number {
  return STAGE_TO_ID[stage];
}

export function tickerGroupIdToStage(groupId: number): StockStage | null {
  return ID_TO_STAGE[groupId] ?? null;
}

export function isTickerStageGroupId(groupId: number): boolean {
  return tickerGroupIdToStage(groupId) !== null;
}

export function isTickerVirtualGroupId(groupId: number): boolean {
  return (
    groupId === TICKER_SIGNALS_GROUP_ID ||
    groupId === TICKER_POSITIONS_GROUP_ID ||
    isTickerStageGroupId(groupId)
  );
}

/** 行情条可记住的分组：实体分组正整数，或买卖点 / 持仓 / 策略分队虚拟视图。 */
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

/** 按固定优先级挑选第一个非空策略分队，全空时默认停在「盯买」。 */
export function resolveTickerStageFallbackGroupId(
  stageCounts: Partial<Record<StockStage, number>>,
): number {
  for (const tab of TICKER_STAGE_TABS) {
    if ((stageCounts[tab.stage] ?? 0) > 0) {
      return stageToTickerGroupId(tab.stage);
    }
  }
  return TICKER_STAGE_PULLBACK_READY_ID;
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

/** 在策略分队与手动分组模式之间解析当前激活的 groupId，保留 ⚡ 与 持仓。 */
export function resolveTickerGroupIdForMode(options: {
  mode: TickerGroupMode;
  saved: number | null;
  current: number;
  groupIds: readonly number[];
  defaultGroupId: number;
  hasPositions: boolean;
  positionsReady: boolean;
  stageCounts?: Partial<Record<StockStage, number>>;
}): number {
  const {
    mode,
    saved,
    current,
    groupIds,
    defaultGroupId,
    hasPositions,
    positionsReady,
    stageCounts,
  } = options;
  const fallbackManual = resolveTickerFallbackGroupId(groupIds, defaultGroupId);
  const fallbackStage = resolveTickerStageFallbackGroupId(stageCounts ?? {});
  const modeFallback = mode === 'stage' ? fallbackStage : fallbackManual;

  if (current === TICKER_SIGNALS_GROUP_ID) return TICKER_SIGNALS_GROUP_ID;

  if (current === TICKER_POSITIONS_GROUP_ID) {
    if (hasPositions || !positionsReady) return TICKER_POSITIONS_GROUP_ID;
    if (mode === 'group' && saved !== null && saved > 0 && groupIds.includes(saved)) {
      return saved;
    }
    return modeFallback;
  }

  if (mode === 'stage') {
    if (isTickerStageGroupId(current)) return current;
    if (current === 0 && saved !== null) {
      if (saved === TICKER_SIGNALS_GROUP_ID) return TICKER_SIGNALS_GROUP_ID;
      if (saved === TICKER_POSITIONS_GROUP_ID && (hasPositions || !positionsReady)) {
        return TICKER_POSITIONS_GROUP_ID;
      }
      if (isTickerStageGroupId(saved)) return saved;
    }
    return fallbackStage;
  }

  if (current > 0 && groupIds.includes(current)) return current;
  if (current === 0 && saved !== null) {
    if (saved === TICKER_SIGNALS_GROUP_ID) return TICKER_SIGNALS_GROUP_ID;
    if (saved === TICKER_POSITIONS_GROUP_ID && (hasPositions || !positionsReady)) {
      return TICKER_POSITIONS_GROUP_ID;
    }
    if (saved > 0 && groupIds.includes(saved)) return saved;
  }
  if (saved !== null && saved > 0 && groupIds.includes(saved)) return saved;
  return fallbackManual;
}
