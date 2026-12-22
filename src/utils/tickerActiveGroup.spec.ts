import { describe, expect, it } from 'vitest';
import {
  TICKER_POSITIONS_GROUP_ID,
  TICKER_SIGNALS_GROUP_ID,
  TICKER_STAGE_PULLBACK_READY_ID,
  TICKER_STAGE_TREND_BROKEN_ID,
  TICKER_STAGE_WAIT_B_WAVE_ID,
  TICKER_STAGE_WAIT_PULLBACK_ID,
  isTickerActiveGroupIdWritable,
  isTickerStageGroupId,
  parseTickerActiveGroupId,
  resolveTickerGroupIdForMode,
  resolveTickerInitialGroupId,
  resolveTickerStageFallbackGroupId,
  stageToTickerGroupId,
  tickerGroupIdToStage,
} from './tickerActiveGroup';

describe('parseTickerActiveGroupId', () => {
  it('接受实体分组、买卖点 / 持仓与策略分队虚拟视图，其余回落 null', () => {
    expect(parseTickerActiveGroupId('3')).toBe(3);
    expect(parseTickerActiveGroupId('-1')).toBe(TICKER_SIGNALS_GROUP_ID);
    expect(parseTickerActiveGroupId('-2')).toBe(TICKER_POSITIONS_GROUP_ID);
    expect(parseTickerActiveGroupId('-11')).toBe(TICKER_STAGE_PULLBACK_READY_ID);
    expect(parseTickerActiveGroupId('-12')).toBe(TICKER_STAGE_WAIT_B_WAVE_ID);
    expect(parseTickerActiveGroupId('-13')).toBe(TICKER_STAGE_WAIT_PULLBACK_ID);
    expect(parseTickerActiveGroupId('-14')).toBe(TICKER_STAGE_TREND_BROKEN_ID);
    expect(parseTickerActiveGroupId('0')).toBeNull();
    expect(parseTickerActiveGroupId('-3')).toBeNull();
    expect(parseTickerActiveGroupId('abc')).toBeNull();
    expect(parseTickerActiveGroupId(undefined)).toBeNull();
  });
});

describe('isTickerActiveGroupIdWritable', () => {
  it('只写入正整数分组或合法虚拟视图', () => {
    expect(isTickerActiveGroupIdWritable(5)).toBe(true);
    expect(isTickerActiveGroupIdWritable(TICKER_SIGNALS_GROUP_ID)).toBe(true);
    expect(isTickerActiveGroupIdWritable(TICKER_POSITIONS_GROUP_ID)).toBe(true);
    expect(isTickerActiveGroupIdWritable(TICKER_STAGE_PULLBACK_READY_ID)).toBe(true);
    expect(isTickerActiveGroupIdWritable(TICKER_STAGE_TREND_BROKEN_ID)).toBe(true);
    expect(isTickerActiveGroupIdWritable(0)).toBe(false);
    expect(isTickerActiveGroupIdWritable(-3)).toBe(false);
  });
});

describe('stage virtual group helpers', () => {
  it('stage 与虚拟 ID 双向映射准确', () => {
    expect(stageToTickerGroupId('pullback_ready')).toBe(-11);
    expect(stageToTickerGroupId('wait_b_wave')).toBe(-12);
    expect(stageToTickerGroupId('wait_pullback')).toBe(-13);
    expect(stageToTickerGroupId('trend_broken')).toBe(-14);
    expect(tickerGroupIdToStage(-11)).toBe('pullback_ready');
    expect(tickerGroupIdToStage(-14)).toBe('trend_broken');
    expect(tickerGroupIdToStage(-1)).toBeNull();
    expect(isTickerStageGroupId(-12)).toBe(true);
    expect(isTickerStageGroupId(-2)).toBe(false);
    expect(isTickerStageGroupId(1)).toBe(false);
  });

  it('resolveTickerStageFallbackGroupId 挑选首个非空分队，全空回落盯买', () => {
    expect(resolveTickerStageFallbackGroupId({})).toBe(TICKER_STAGE_PULLBACK_READY_ID);
    expect(
      resolveTickerStageFallbackGroupId({ pullback_ready: 0, wait_b_wave: 2, wait_pullback: 5 }),
    ).toBe(TICKER_STAGE_WAIT_B_WAVE_ID);
    expect(
      resolveTickerStageFallbackGroupId({ pullback_ready: 1, wait_b_wave: 3 }),
    ).toBe(TICKER_STAGE_PULLBACK_READY_ID);
  });
});

describe('resolveTickerInitialGroupId', () => {
  it('恢复上次实体分组，以及买卖点 / 持仓 / 策略分队虚拟视图', () => {
    expect(resolveTickerInitialGroupId(2, [1, 2], 1)).toBe(2);
    expect(resolveTickerInitialGroupId(TICKER_SIGNALS_GROUP_ID, [1, 2], 1)).toBe(
      TICKER_SIGNALS_GROUP_ID,
    );
    expect(resolveTickerInitialGroupId(TICKER_POSITIONS_GROUP_ID, [1, 2], 1)).toBe(
      TICKER_POSITIONS_GROUP_ID,
    );
    expect(resolveTickerInitialGroupId(TICKER_STAGE_WAIT_PULLBACK_ID, [1, 2], 1)).toBe(
      TICKER_STAGE_WAIT_PULLBACK_ID,
    );
  });

  it('保存的实体分组已删除时回落默认分组', () => {
    expect(resolveTickerInitialGroupId(9, [1, 2], 1)).toBe(1);
    expect(resolveTickerInitialGroupId(null, [1, 2], 1)).toBe(1);
  });
});

describe('resolveTickerGroupIdForMode', () => {
  it('stage 模式恢复已存分队，否则选首个非空分队；手动切回 group 时回落实体分组', () => {
    expect(
      resolveTickerGroupIdForMode({
        mode: 'stage',
        saved: TICKER_STAGE_WAIT_B_WAVE_ID,
        current: 0,
        groupIds: [1, 2],
        defaultGroupId: 1,
        hasPositions: false,
        positionsReady: true,
        stageCounts: { pullback_ready: 2 },
      }),
    ).toBe(TICKER_STAGE_WAIT_B_WAVE_ID);

    expect(
      resolveTickerGroupIdForMode({
        mode: 'stage',
        saved: 2,
        current: 2,
        groupIds: [1, 2],
        defaultGroupId: 1,
        hasPositions: false,
        positionsReady: true,
        stageCounts: { pullback_ready: 0, wait_pullback: 4 },
      }),
    ).toBe(TICKER_STAGE_WAIT_PULLBACK_ID);

    expect(
      resolveTickerGroupIdForMode({
        mode: 'group',
        saved: TICKER_STAGE_WAIT_PULLBACK_ID,
        current: TICKER_STAGE_WAIT_PULLBACK_ID,
        groupIds: [1, 2],
        defaultGroupId: 1,
        hasPositions: false,
        positionsReady: true,
      }),
    ).toBe(1);
  });

  it('两种模式均保留 ⚡ 与有效 持仓；持仓清空后回到对应模式默认项', () => {
    expect(
      resolveTickerGroupIdForMode({
        mode: 'stage',
        saved: TICKER_SIGNALS_GROUP_ID,
        current: 0,
        groupIds: [1, 2],
        defaultGroupId: 1,
        hasPositions: false,
        positionsReady: true,
        stageCounts: { wait_b_wave: 1 },
      }),
    ).toBe(TICKER_SIGNALS_GROUP_ID);

    expect(
      resolveTickerGroupIdForMode({
        mode: 'stage',
        saved: TICKER_POSITIONS_GROUP_ID,
        current: TICKER_POSITIONS_GROUP_ID,
        groupIds: [1, 2],
        defaultGroupId: 1,
        hasPositions: false,
        positionsReady: false,
        stageCounts: { wait_b_wave: 1 },
      }),
    ).toBe(TICKER_POSITIONS_GROUP_ID);

    expect(
      resolveTickerGroupIdForMode({
        mode: 'stage',
        saved: TICKER_POSITIONS_GROUP_ID,
        current: TICKER_POSITIONS_GROUP_ID,
        groupIds: [1, 2],
        defaultGroupId: 1,
        hasPositions: false,
        positionsReady: true,
        stageCounts: { wait_b_wave: 1 },
      }),
    ).toBe(TICKER_STAGE_WAIT_B_WAVE_ID);
  });
});
