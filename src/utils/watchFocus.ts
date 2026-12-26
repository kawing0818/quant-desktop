// src/utils/watchFocus.ts — 三端「盯盘」虚拟分组统一成员归集与优先级排序

export interface WatchFocusSignals {
  hasAlert: boolean;
  hasV14Tranche: boolean;
  hasPosition: boolean;
}

/**
 * 「盯盘」默认优先级权重：
 * 突发排雷预警 (1000) > V14 策略持仓 (500) > 普通已录持仓 (100) > 非盯盘标的 (0)。
 */
export function watchFocusPriorityScore(signals: WatchFocusSignals): number {
  if (signals.hasAlert) return 1000;
  if (signals.hasV14Tranche) return 500;
  if (signals.hasPosition) return 100;
  return 0;
}

/**
 * 桌面主界面、桌面行情条与移动端共用的「盯盘」虚拟分组归集：
 * - 按 `getKey` 去重，保留首次出现顺序（通常为自选分组顺序）；
 * - 收录所有满足「突发排雷预警 ∪ V14 策略持仓 ∪ 已录持仓」的标的；
 * - 默认按优先级降序排列，同级保持原有先后顺序稳定。
 */
export function selectWatchFocusItems<T>(
  orderedItems: readonly T[],
  getKey: (item: T) => string,
  getSignals: (item: T) => WatchFocusSignals,
): T[] {
  const seen = new Set<string>();
  const scored: Array<{ item: T; score: number; idx: number }> = [];

  for (let i = 0; i < orderedItems.length; i++) {
    const item = orderedItems[i];
    const key = getKey(item);
    if (seen.has(key)) continue;
    seen.add(key);
    const score = watchFocusPriorityScore(getSignals(item));
    if (score > 0) {
      scored.push({ item, score, idx: i });
    }
  }

  scored.sort((a, b) => (b.score !== a.score ? b.score - a.score : a.idx - b.idx));
  return scored.map((entry) => entry.item);
}
