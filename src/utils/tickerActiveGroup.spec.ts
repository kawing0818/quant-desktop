import { describe, expect, it } from 'vitest';
import {
  TICKER_POSITIONS_GROUP_ID,
  TICKER_SIGNALS_GROUP_ID,
  isTickerActiveGroupIdWritable,
  parseTickerActiveGroupId,
  resolveTickerInitialGroupId,
} from './tickerActiveGroup';

describe('parseTickerActiveGroupId', () => {
  it('接受实体分组与买卖点 / 持仓虚拟视图，其余回落 null', () => {
    expect(parseTickerActiveGroupId('3')).toBe(3);
    expect(parseTickerActiveGroupId('-1')).toBe(TICKER_SIGNALS_GROUP_ID);
    expect(parseTickerActiveGroupId('-2')).toBe(TICKER_POSITIONS_GROUP_ID);
    expect(parseTickerActiveGroupId('0')).toBeNull();
    expect(parseTickerActiveGroupId('-3')).toBeNull();
    expect(parseTickerActiveGroupId('abc')).toBeNull();
    expect(parseTickerActiveGroupId(undefined)).toBeNull();
  });
});

describe('isTickerActiveGroupIdWritable', () => {
  it('只写入正整数分组或两个虚拟视图', () => {
    expect(isTickerActiveGroupIdWritable(5)).toBe(true);
    expect(isTickerActiveGroupIdWritable(TICKER_SIGNALS_GROUP_ID)).toBe(true);
    expect(isTickerActiveGroupIdWritable(TICKER_POSITIONS_GROUP_ID)).toBe(true);
    expect(isTickerActiveGroupIdWritable(0)).toBe(false);
    expect(isTickerActiveGroupIdWritable(-3)).toBe(false);
  });
});

describe('resolveTickerInitialGroupId', () => {
  it('恢复上次实体分组，以及买卖点 / 持仓虚拟视图', () => {
    expect(resolveTickerInitialGroupId(2, [1, 2], 1)).toBe(2);
    expect(resolveTickerInitialGroupId(TICKER_SIGNALS_GROUP_ID, [1, 2], 1)).toBe(
      TICKER_SIGNALS_GROUP_ID,
    );
    expect(resolveTickerInitialGroupId(TICKER_POSITIONS_GROUP_ID, [1, 2], 1)).toBe(
      TICKER_POSITIONS_GROUP_ID,
    );
  });

  it('保存的实体分组已删除时回落默认分组', () => {
    expect(resolveTickerInitialGroupId(9, [1, 2], 1)).toBe(1);
    expect(resolveTickerInitialGroupId(null, [1, 2], 1)).toBe(1);
  });
});
