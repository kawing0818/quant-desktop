<script setup lang="ts">
import { X } from '@lucide/vue';
import type { LiveSignal, StockPosition } from '@/types';
import { usePositionForm } from '@/composables/usePositionForm';
import { formatCode, formatPrice } from '@/utils/format';
import { formatSignedPct, pctToneClass } from '@/utils/strategyFormat';
import { mobileApi } from './api';
import MobileSheet from './MobileSheet.vue';

export interface MobilePositionTarget {
  code: string;
  market: string;
  name: string;
  price?: number | null;
  position?: StockPosition | null;
  signal?: LiveSignal | null;
}

const props = defineProps<{
  open: boolean;
  target: MobilePositionTarget | null;
}>();

const emit = defineEmits<{
  close: [];
  saved: [payload: { code: string; market: string; position: StockPosition | null; signal: LiveSignal | null }];
}>();

const form = usePositionForm({
  open: () => props.open,
  target: () => props.target,
  getPosition: () => props.target?.position ?? null,
  getPrice: () => props.target?.price ?? null,
  getSignal: () => props.target?.signal ?? null,
  onSave: async (payload) => {
    const res = await mobileApi.upsertPosition(payload);
    emit('saved', {
      code: payload.code,
      market: payload.market,
      position: res.position,
      signal: res.signal,
    });
    emit('close');
  },
  onClear: async (t) => {
    const res = await mobileApi.deletePosition(t.code, t.market);
    emit('saved', {
      code: t.code,
      market: t.market,
      position: null,
      signal: res.signal,
    });
    emit('close');
  },
});

function parseInput(e: Event): number | null {
  const raw = (e.target as HTMLInputElement).value.trim();
  if (!raw) return null;
  const n = Number(raw);
  return Number.isFinite(n) ? n : null;
}
</script>

<template>
  <MobileSheet
    :open="open && Boolean(target)"
    label="持仓与风控设置"
    :z-index="420"
    :closable="!form.saving.value"
    @close="emit('close')"
  >
    <template #header>
      <header v-if="target" class="pos-head">
        <div class="pos-title-wrap">
          <h3 class="pos-title">持仓风控 · {{ target.name }}</h3>
          <span class="pos-code tabular-nums">{{ formatCode(target.code) }}</span>
        </div>
        <button type="button" class="pos-close" aria-label="关闭" @click="emit('close')">
          <X :size="16" />
        </button>
      </header>
    </template>

    <template v-if="target">
      <div class="pos-quote-strip tabular-nums">
        <span>
          现价 <strong>{{ formatPrice(form.currentPrice.value, '--', form.precision.value) }}</strong>
        </span>
        <span v-if="form.previewPnlPct.value !== null">
          浮盈亏
          <strong :class="pctToneClass(form.previewPnlPct.value)">
            {{ formatSignedPct(form.previewPnlPct.value, 2) }}
          </strong>
        </span>
        <span v-if="form.autoNStopPrice.value !== null" class="pos-ref">
          自动N字止损 {{ form.autoNStopPrice.value.toFixed(form.precision.value) }}
        </span>
      </div>

      <div v-if="form.errorMsg.value" class="pos-error" role="alert">{{ form.errorMsg.value }}</div>

      <form class="pos-form" @submit.prevent="form.handleSave">
        <div class="pos-grid">
          <label class="pos-field">
            <span class="pos-label">持仓成本价（元）<em class="req">*</em></span>
            <input
              :value="form.costPrice.value ?? ''"
              type="number"
              inputmode="decimal"
              step="any"
              min="0.001"
              placeholder="例如 18.60"
              class="pos-input tabular-nums"
              required
              @input="form.costPrice.value = parseInput($event)"
            />
          </label>

          <label class="pos-field">
            <span class="pos-label">持仓股数（可选）</span>
            <input
              :value="form.quantity.value ?? ''"
              type="number"
              inputmode="numeric"
              step="100"
              min="0"
              placeholder="留空不计"
              class="pos-input tabular-nums"
              @input="form.quantity.value = parseInput($event)"
            />
          </label>
        </div>

        <div v-if="form.isStrategyEligible.value" class="pos-grid">
          <label class="pos-field">
            <span class="pos-label">买入日期（可选）</span>
            <input v-model="form.entryDate.value" type="date" :max="form.today.value" class="pos-input tabular-nums" />
          </label>
          <label class="pos-confirm">
            <input v-model="form.partialTpDone.value" type="checkbox" />
            已止盈减仓 4 成
          </label>
        </div>

        <div class="pos-field">
          <div class="pos-label-row">
            <span class="pos-label">N字止损价（元，优先于百分比止损）</span>
            <button
              v-if="form.autoNStopPrice.value !== null"
              type="button"
              class="pos-fill-btn tabular-nums"
              @click="form.fillAutoNStop()"
            >
              一键填入 {{ form.autoNStopPrice.value.toFixed(form.precision.value) }}
            </button>
          </div>
          <input
            :value="form.stopLossPrice.value ?? ''"
            type="number"
            inputmode="decimal"
            step="any"
            min="0.001"
            :placeholder="form.autoNStopPrice.value !== null ? `留空按自动 ${form.autoNStopPrice.value.toFixed(form.precision.value)}` : '留空按买入日计算'"
            class="pos-input tabular-nums"
            @input="form.stopLossPrice.value = parseInput($event)"
          />
        </div>

        <div class="pos-grid">
          <label class="pos-field">
            <span class="pos-label">自定义止损 (%)</span>
            <input
              :value="form.stopLossPct.value ?? ''"
              type="number"
              inputmode="decimal"
              step="0.5"
              min="0.5"
              max="30"
              placeholder="无N字价时生效"
              class="pos-input tabular-nums"
              @input="form.stopLossPct.value = parseInput($event)"
            />
            <span v-if="form.previewStopPrice.value !== null" class="pos-sub tabular-nums">
              触发约 {{ form.previewStopPrice.value.toFixed(form.precision.value) }}
            </span>
          </label>

          <label class="pos-field">
            <span class="pos-label">自定义止盈 (%)</span>
            <input
              :value="form.takeProfitPct.value ?? ''"
              type="number"
              inputmode="decimal"
              step="1"
              min="1"
              max="100"
              placeholder="默认破MA10退出"
              class="pos-input tabular-nums"
              @input="form.takeProfitPct.value = parseInput($event)"
            />
            <span v-if="form.previewTargetPrice.value !== null" class="pos-sub tabular-nums">
              目标约 {{ form.previewTargetPrice.value.toFixed(form.precision.value) }}
            </span>
          </label>
        </div>

        <p class="pos-hint">
          <template v-if="form.isStrategyEligible.value">
            手动止损价优先，其次为止损百分比。自动止损固定在买入时的结构低点，补录用买入日日线。无低点时按成本回撤 10%（ETF 6%）提示。缺买入日期时暂停 5 日和均线退出判断。
          </template>
          <template v-else>
            保存后会实时写入云端并同步到桌面端，行情条与分时 / 全周期 K 线图将自动展示浮盈亏与成本线。
          </template>
        </p>

        <footer class="pos-foot">
          <button
            v-if="form.existing.value"
            type="button"
            class="m-btn m-btn-danger"
            :disabled="form.saving.value"
            @click="form.handleClear"
          >
            清除持仓
          </button>
          <span class="foot-spacer" />
          <button type="button" class="m-btn m-btn-ghost" :disabled="form.saving.value" @click="emit('close')">
            取消
          </button>
          <button type="submit" class="m-btn m-btn-primary" :disabled="form.saving.value">
            {{ form.saving.value ? '保存中…' : '保存持仓' }}
          </button>
        </footer>
      </form>
    </template>
  </MobileSheet>
</template>

<style scoped>
.pos-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.pos-title-wrap { display: inline-flex; align-items: baseline; gap: 6px; min-width: 0; }
.pos-title { margin: 0; font-size: 15px; font-weight: 700; color: var(--color-text-primary); }
.pos-code { font-size: 11.5px; font-family: var(--font-mono); color: var(--color-text-tertiary); }
.pos-close {
  width: 28px;
  height: 28px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}
.pos-quote-strip {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 7px 10px;
  border-radius: var(--radius-md);
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
  font-size: 12px;
  color: var(--color-text-secondary);
}
.pos-quote-strip strong { color: var(--color-text-primary); font-family: var(--font-mono); margin-left: 3px; }
.pos-quote-strip strong.up { color: var(--color-up); }
.pos-quote-strip strong.down { color: var(--color-down); }
.pos-ref { margin-left: auto; font-size: 11px; font-family: var(--font-mono); color: var(--color-text-tertiary); }
.pos-error {
  padding: 7px 10px;
  border-radius: var(--radius-md);
  background: var(--color-error-bg);
  border: 1px solid var(--color-error-border);
  color: var(--color-error);
  font-size: 12px;
}
.pos-confirm { display: flex; align-items: center; gap: 5px; font-size: 12px; cursor: pointer; }
.pos-confirm input { accent-color: var(--color-accent); }
.pos-form { display: flex; flex-direction: column; gap: 10px; }
.pos-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
.pos-grid .pos-input { box-sizing: border-box; min-width: 0; width: 100%; }
.pos-field { display: flex; flex-direction: column; gap: 4px; }
.pos-label { font-size: 12px; color: var(--color-text-secondary); }
.pos-label-row { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
.pos-fill-btn {
  border: none;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  border-radius: var(--radius-sm);
  padding: 2px 7px;
  font-size: 11px;
  font-weight: 600;
  font-family: var(--font-mono);
  cursor: pointer;
}
.req { color: var(--color-up); font-style: normal; margin-left: 2px; }
.pos-input {
  height: 36px;
  padding: 0 10px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-size: 14px;
  font-family: var(--font-mono);
  outline: none;
}
.pos-input:focus { border-color: var(--color-accent); }
.pos-sub { font-size: 11px; font-family: var(--font-mono); color: var(--color-text-tertiary); }
.pos-hint { margin: 0; font-size: 11px; line-height: 1.5; color: var(--color-text-tertiary); }
.pos-foot { display: flex; align-items: center; gap: 8px; padding-top: 4px; }
.foot-spacer { flex: 1; }
.m-btn {
  height: 34px;
  padding: 0 14px;
  border-radius: var(--radius-md);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  white-space: nowrap;
}
.m-btn:disabled { opacity: 0.55; cursor: not-allowed; }
.m-btn-ghost { border: 1px solid var(--color-border-1); background: transparent; color: var(--color-text-secondary); }
.m-btn-primary { border: none; background: var(--color-accent); color: #ffffff; }
.m-btn-danger { border: none; background: var(--color-danger-solid, var(--color-down)); color: #ffffff; }
</style>
