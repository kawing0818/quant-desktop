import { computed, ref, watch } from 'vue';
import type { LiveSignal, StockPosition } from '@/types';
import { beijingTodayString } from '@/utils/klineLive';
import { getQuotePrecision } from '@/utils/format';
import { calcPositionPnlPct, isStrategyEligible as checkStrategyEligible } from '@/utils/strategyFormat';

export interface PositionFormTarget {
  code: string;
  market: string;
  name: string;
}

export interface PositionSavePayload {
  code: string;
  market: string;
  name: string;
  costPrice: number;
  quantity: number | null;
  stopLossPct: number | null;
  takeProfitPct: number | null;
  stopLossPrice: number | null;
  entryDate: string | null;
  autoStopPrice: number | null;
  partialTpDone: boolean;
}

export function usePositionForm(options: {
  open: () => boolean;
  target: () => PositionFormTarget | null;
  getPosition: (target: PositionFormTarget) => StockPosition | null | undefined;
  getPrice: (target: PositionFormTarget) => number | null | undefined;
  getSignal?: (target: PositionFormTarget) => LiveSignal | null | undefined;
  onSave: (payload: PositionSavePayload) => Promise<void>;
  onClear: (target: PositionFormTarget) => Promise<void>;
  onInvalid?: (message: string) => void;
}) {
  const costPrice = ref<number | null>(null);
  const quantity = ref<number | null>(null);
  const stopLossPrice = ref<number | null>(null);
  const stopLossPct = ref<number | null>(null);
  const takeProfitPct = ref<number | null>(null);
  const today = ref(beijingTodayString());
  const entryDate = ref('');
  const partialTpDone = ref(false);
  const saving = ref(false);
  const errorMsg = ref('');

  const existing = computed(() => {
    const t = options.target();
    return t ? (options.getPosition(t) ?? null) : null;
  });

  const currentPrice = computed(() => {
    const t = options.target();
    return t ? (options.getPrice(t) ?? null) : null;
  });

  const signal = computed(() => {
    const t = options.target();
    return t && options.getSignal ? (options.getSignal(t) ?? null) : null;
  });

  const autoNStopPrice = computed<number | null>(() => {
    const pos = existing.value;
    if (pos && (pos.entry_date ?? '') !== entryDate.value) return null;
    if (!entryDate.value) return pos?.auto_stop_price ?? null;
    if (!pos && entryDate.value !== today.value) return null;
    // Never replace the entry snapshot with a later lower low, even after cost edits.
    const raw = pos?.auto_stop_price ?? (signal.value?.has_position === Boolean(pos)
      ? signal.value?.n_stop_price : null);
    return raw != null && Number.isFinite(raw) && raw > 0 ? raw : null;
  });

  const precision = computed(() => {
    const t = options.target();
    return t
      ? getQuotePrecision(t.code, currentPrice.value ?? existing.value?.cost_price ?? 10)
      : 2;
  });

  const priceStep = computed(() => (precision.value >= 3 ? 0.001 : 0.01));

  const isStrategyEligible = computed(() => {
    const t = options.target();
    return t ? checkStrategyEligible(t.code, t.market) : false;
  });

  watch(
    () => {
      const t = options.target();
      return [options.open(), t?.code, t?.market] as const;
    },
    ([visible]) => {
      errorMsg.value = '';
      const t = options.target();
      if (!visible || !t) return;
      const pos = options.getPosition(t);
      today.value = beijingTodayString();
      entryDate.value = pos ? pos.entry_date ?? '' : isStrategyEligible.value ? today.value : '';
      partialTpDone.value = pos?.partial_tp_done ?? false;
      if (pos) {
        costPrice.value = pos.cost_price;
        quantity.value = pos.quantity != null && pos.quantity > 0 ? pos.quantity : null;
        stopLossPrice.value =
          pos.stop_loss_price != null && pos.stop_loss_price > 0 ? pos.stop_loss_price : null;
        stopLossPct.value = pos.stop_loss_pct != null && pos.stop_loss_pct > 0 ? pos.stop_loss_pct : null;
        takeProfitPct.value = pos.take_profit_pct != null && pos.take_profit_pct > 0 ? pos.take_profit_pct : null;
      } else {
        const p = options.getPrice(t);
        costPrice.value =
          p != null && Number.isFinite(p) && p > 0 ? Number(p.toFixed(precision.value)) : null;
        quantity.value = null;
        stopLossPrice.value = null;
        stopLossPct.value = null;
        takeProfitPct.value = null;
      }
    },
    { immediate: true },
  );

  function fillAutoNStop() {
    if (autoNStopPrice.value != null) {
      stopLossPrice.value = Number(autoNStopPrice.value.toFixed(precision.value));
    }
  }

  const previewPnlPct = computed<number | null>(() =>
    calcPositionPnlPct(currentPrice.value, costPrice.value),
  );

  const previewStopPrice = computed<number | null>(() => {
    const c = costPrice.value;
    const sl = stopLossPct.value;
    return c && c > 0 && sl && sl > 0 ? c * (1 - sl / 100) : null;
  });

  const previewTargetPrice = computed<number | null>(() => {
    const c = costPrice.value;
    const tp = takeProfitPct.value;
    return c && c > 0 && tp && tp > 0 ? c * (1 + tp / 100) : null;
  });

  function positiveOrNull(v: number | null): number | null {
    return v != null && Number.isFinite(v) && v > 0 ? v : null;
  }

  async function handleSave(): Promise<boolean> {
    const t = options.target();
    if (!t) return false;
    const cost = positiveOrNull(costPrice.value);
    if (cost == null) {
      const msg = '请输入有效的持仓成本价（大于 0）';
      errorMsg.value = msg;
      options.onInvalid?.(msg);
      return false;
    }
    if (entryDate.value && entryDate.value > beijingTodayString()) {
      errorMsg.value = '买入日期不能晚于今天';
      options.onInvalid?.(errorMsg.value);
      return false;
    }
    saving.value = true;
    errorMsg.value = '';
    try {
      const qty = positiveOrNull(quantity.value);
      await options.onSave({
        code: t.code,
        market: t.market,
        name: t.name,
        costPrice: cost,
        quantity: qty != null ? Math.round(qty) : null,
        stopLossPct: positiveOrNull(stopLossPct.value),
        takeProfitPct: positiveOrNull(takeProfitPct.value),
        stopLossPrice: positiveOrNull(stopLossPrice.value),
        entryDate: entryDate.value || null,
        autoStopPrice: autoNStopPrice.value,
        partialTpDone: partialTpDone.value,
      });
      return true;
    } catch (e) {
      errorMsg.value = e instanceof Error ? e.message : String(e).slice(0, 80);
      return false;
    } finally {
      saving.value = false;
    }
  }

  async function handleClear(): Promise<boolean> {
    const t = options.target();
    if (!t) return false;
    saving.value = true;
    errorMsg.value = '';
    try {
      await options.onClear(t);
      return true;
    } catch (e) {
      errorMsg.value = e instanceof Error ? e.message : String(e).slice(0, 80);
      return false;
    } finally {
      saving.value = false;
    }
  }

  return {
    costPrice,
    today,
    entryDate,
    partialTpDone,
    quantity,
    stopLossPrice,
    stopLossPct,
    takeProfitPct,
    saving,
    errorMsg,
    existing,
    currentPrice,
    signal,
    autoNStopPrice,
    precision,
    priceStep,
    isStrategyEligible,
    previewPnlPct,
    previewStopPrice,
    previewTargetPrice,
    fillAutoNStop,
    handleSave,
    handleClear,
  };
}
