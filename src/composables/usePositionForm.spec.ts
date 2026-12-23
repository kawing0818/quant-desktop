import { effectScope } from 'vue';
import { afterEach, describe, expect, it } from 'vitest';
import type { LiveSignal, StockPosition } from '@/types';
import { beijingTodayString } from '@/utils/klineLive';
import { usePositionForm, type PositionSavePayload } from './usePositionForm';

describe('持仓跟踪', () => {
  const target = { code: 'sh600519', market: 'CN', name: '测试股' };
  const legacy = { ...target, cost_price: 100, updated_at: '2025-05-20' };
  const scopes: ReturnType<typeof effectScope>[] = [];
  afterEach(() => {
    for (const scope of scopes.splice(0)) scope.stop();
  });

  function setup(position?: StockPosition) {
    const saved: PositionSavePayload[] = [];
    const scope = effectScope();
    scopes.push(scope);
    const form = scope.run(() => usePositionForm({
      target: () => target,
      open: () => true,
      getPrice: () => 100,
      getPosition: () => position,
      getSignal: () => ({ has_position: Boolean(position), n_stop_price: position ? 90 : 95 } as LiveSignal),
      onSave: async (payload) => { saved.push(payload); },
      onClear: async () => {},
    }))!;
    return { form, saved };
  }

  it('当日新仓保存当时的结构低点，补录历史交易不套用今天的低点', async () => {
    const { form, saved } = setup();
    expect(await form.handleSave()).toBe(true);
    expect(saved[0]).toMatchObject({
      entryDate: beijingTodayString(), autoStopPrice: 95, partialTpDone: false,
    });
    form.entryDate.value = '2025-05-06';
    await form.handleSave();
    expect(saved[1]).toMatchObject({ entryDate: '2025-05-06', autoStopPrice: null });
  });

  it('改成本和确认止盈保留原买入日和止损快照，改日期则重新计算', async () => {
    const { form, saved } = setup({ ...legacy, entry_date: '2025-05-06', auto_stop_price: 97 });
    form.costPrice.value = 101;
    form.partialTpDone.value = true;
    await form.handleSave();
    expect(saved[0]).toMatchObject({
      entryDate: '2025-05-06', autoStopPrice: 97, partialTpDone: true, costPrice: 101,
    });
    form.entryDate.value = '2025-05-07';
    expect(form.autoNStopPrice.value).toBeNull();
  });

  it('旧持仓不把修改日期当作买入日，拒绝未来日期', async () => {
    const { form, saved } = setup(legacy);
    expect(form.entryDate.value).toBe('');
    expect(form.autoNStopPrice.value).toBeNull();
    form.entryDate.value = '2099-01-01';
    expect(await form.handleSave()).toBe(false);
    expect(saved).toHaveLength(0);
  });
});
