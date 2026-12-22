import type { StockStage } from '@/types';
import type { TickerGroupMode } from '@/utils/prefs';
import { TICKER_STAGE_TABS } from '@/utils/strategyFormat';

/** 跨分组「买卖点」虚拟视图。 */
export const MOBILE_SIGNALS_GROUP = '__signals__';
/** 跨分组「持仓」虚拟视图。 */
export const MOBILE_POSITIONS_GROUP = '__positions__';
/** 策略自动分队虚拟视图。 */
export const MOBILE_STAGE_PULLBACK_READY = '__stage:pullback_ready__';
export const MOBILE_STAGE_WAIT_B_WAVE = '__stage:wait_b_wave__';
export const MOBILE_STAGE_WAIT_PULLBACK = '__stage:wait_pullback__';
export const MOBILE_STAGE_TREND_BROKEN = '__stage:trend_broken__';

const STAGE_TO_MOBILE: Record<StockStage, string> = {
  pullback_ready: MOBILE_STAGE_PULLBACK_READY,
  wait_b_wave: MOBILE_STAGE_WAIT_B_WAVE,
  wait_pullback: MOBILE_STAGE_WAIT_PULLBACK,
  trend_broken: MOBILE_STAGE_TREND_BROKEN,
};

const MOBILE_TO_STAGE: Record<string, StockStage> = {
  [MOBILE_STAGE_PULLBACK_READY]: 'pullback_ready',
  [MOBILE_STAGE_WAIT_B_WAVE]: 'wait_b_wave',
  [MOBILE_STAGE_WAIT_PULLBACK]: 'wait_pullback',
  [MOBILE_STAGE_TREND_BROKEN]: 'trend_broken',
};

export function stageToMobileGroup(stage: StockStage): string {
  return STAGE_TO_MOBILE[stage];
}

export function mobileGroupToStage(name: string): StockStage | null {
  return MOBILE_TO_STAGE[name] ?? null;
}

export function isMobileStageGroup(name: string): boolean {
  return mobileGroupToStage(name) !== null;
}

export function isMobileVirtualGroup(name: string): boolean {
  return (
    name === MOBILE_SIGNALS_GROUP ||
    name === MOBILE_POSITIONS_GROUP ||
    isMobileStageGroup(name)
  );
}

/** 按固定优先级挑选第一个非空策略分队，全空时默认停在「盯买」。 */
export function resolveMobileStageFallbackGroup(
  stageCounts: Partial<Record<StockStage, number>>,
): string {
  for (const tab of TICKER_STAGE_TABS) {
    if ((stageCounts[tab.stage] ?? 0) > 0) {
      return stageToMobileGroup(tab.stage);
    }
  }
  return MOBILE_STAGE_PULLBACK_READY;
}

/** 读出上次视图：实体分组名，或买卖点 / 持仓 / 策略分队虚拟视图。 */
export function normalizeSavedMobileGroupName(raw: string | null | undefined): string {
  return raw?.trim() ?? '';
}

/**
 * 启动、分组列表变化或切换「策略分队 ↔ 自选分组」时解析当前应展示的视图。
 *
 * 优先恢复本机记下的上次视图（含买卖点 / 持仓 / 分队）。行情尚未带回真实分组时，
 * 前端会临时合成「自选股」，若此时把选中项改成该兜底名，真实列表到达后
 * 「自选股」仍然有效，就会把上次分组冲掉。只要保存的名字还在当前列表里，
 * 就继续用它。持仓视图在确认已无持仓后，回落到当前模式下的默认视图。
 */
export function resolveMobileActiveGroupName(options: {
  groupNames: readonly string[];
  current: string;
  saved: string;
  hasPositions: boolean;
  groupMode?: TickerGroupMode;
  stageCounts?: Partial<Record<StockStage, number>>;
}): string {
  const { groupNames, current, hasPositions, stageCounts } = options;
  const groupMode = options.groupMode ?? 'group';
  const saved = normalizeSavedMobileGroupName(options.saved);
  if (groupNames.length === 0) return current;

  if (groupMode === 'stage') {
    const stageFallback = resolveMobileStageFallbackGroup(stageCounts ?? {});
    if (current === MOBILE_SIGNALS_GROUP) return current;
    if (current === MOBILE_POSITIONS_GROUP) {
      if (hasPositions) return current;
      return isMobileStageGroup(saved) ? saved : stageFallback;
    }
    if (isMobileStageGroup(current)) return current;
    if (saved === MOBILE_SIGNALS_GROUP) return MOBILE_SIGNALS_GROUP;
    if (saved === MOBILE_POSITIONS_GROUP) {
      return hasPositions ? MOBILE_POSITIONS_GROUP : stageFallback;
    }
    if (isMobileStageGroup(saved)) return saved;
    return stageFallback;
  }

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
