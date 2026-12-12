import { describe, expect, it } from 'vitest';
import { computeCappedListHeight } from './tickerScroll';

describe('computeCappedListHeight', () => {
  it('条目数未超过上限时返回 null（不封顶，窗口紧贴内容）', () => {
    expect(computeCappedListHeight([], 2)).toBeNull();
    expect(computeCappedListHeight([18], 2)).toBeNull();
    expect(computeCappedListHeight([18, 36], 2)).toBeNull();
  });

  it('条目数超过上限时返回第 maxRows 条的底边向上取整高度', () => {
    // 含变高行（如某些行展开了均线副行或分时线）
    expect(computeCappedListHeight([18, 52.4, 70, 88], 2)).toBe(53);
    expect(computeCappedListHeight([34, 72, 110, 148], 3)).toBe(110);
  });

  it('非法上限或无效高度返回 null', () => {
    expect(computeCappedListHeight([18, 36, 54], 0)).toBeNull();
    expect(computeCappedListHeight([18, 0, 54], 2)).toBeNull();
    expect(computeCappedListHeight([18, Number.NaN, 54], 2)).toBeNull();
  });
});
