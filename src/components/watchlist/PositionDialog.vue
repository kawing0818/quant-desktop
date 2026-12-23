<script setup lang="ts">
import { NModal, NCard, NInputNumber, useMessage } from 'naive-ui';
import { useStrategyStore } from '@/stores/strategy';
import { useQuoteStore } from '@/stores/quote';
import { usePositionForm, type PositionFormTarget } from '@/composables/usePositionForm';
import { formatCode, formatPrice } from '@/utils/format';
import { formatSignedPct, pctToneClass } from '@/utils/strategyFormat';

export type PositionDialogTarget = PositionFormTarget;

const props = defineProps<{
  show: boolean;
  target: PositionDialogTarget | null;
}>();

const emit = defineEmits<{
  'update:show': [val: boolean];
  saved: [];
}>();

const strategyStore = useStrategyStore();
const quoteStore = useQuoteStore();
const message = useMessage();

function close() {
  emit('update:show', false);
}

const form = usePositionForm({
  open: () => props.show,
  target: () => props.target,
  getPosition: (t) => strategyStore.getPosition(t.code, t.market),
  getPrice: (t) => quoteStore.getQuote(t.code, t.market)?.price,
  getSignal: (t) => strategyStore.getSignal(t.code, t.market),
  onInvalid: (msg) => message.warning(msg),
  onSave: async (payload) => {
    await strategyStore.savePosition(payload);
    message.success(`已保存 ${payload.name} 持仓配置`);
    emit('saved');
    close();
  },
  onClear: async (t) => {
    await strategyStore.removePosition(t.code, t.market);
    message.success(`已清除 ${t.name} 持仓记录`);
    emit('saved');
    close();
  },
});

async function onSaveClick() {
  const ok = await form.handleSave();
  if (!ok && form.errorMsg.value && form.costPrice.value != null && form.costPrice.value > 0) {
    message.error(`保存失败: ${form.errorMsg.value.slice(0, 80)}`);
  }
}

async function onClearClick() {
  const ok = await form.handleClear();
  if (!ok && form.errorMsg.value) {
    message.error(`清除失败: ${form.errorMsg.value.slice(0, 80)}`);
  }
}
</script>

<template>
  <NModal :show="show" :mask-closable="true" @update:show="emit('update:show', $event)">
    <NCard
      class="position-card"
      :bordered="true"
      size="small"
      role="dialog"
      aria-modal="true"
      :title="target ? `持仓与风控 · ${target.name} (${formatCode(target.code)})` : '持仓设置'"
    >
      <div v-if="target" class="pos-quote-bar tabular-nums">
        <span>
          最新价：<strong>{{ formatPrice(form.currentPrice.value, '--', form.precision.value) }}</strong>
        </span>
        <span v-if="form.previewPnlPct.value !== null">
          预计浮盈亏：
          <strong :class="pctToneClass(form.previewPnlPct.value)">
            {{ formatSignedPct(form.previewPnlPct.value, 2) }}
          </strong>
        </span>
        <span v-if="form.autoNStopPrice.value !== null" class="pos-hint-chip">
          自动N字止损 {{ form.autoNStopPrice.value.toFixed(form.precision.value) }}
        </span>
      </div>

      <div class="pos-form">
        <div v-if="form.isStrategyEligible.value" class="pos-row-2">
          <label class="pos-field">
            <span class="pos-label">买入日期（可选）</span>
            <input v-model="form.entryDate.value" type="date" :max="form.today.value" class="pos-date tabular-nums" />
          </label>
          <label class="pos-confirm">
            <input v-model="form.partialTpDone.value" type="checkbox" />
            已止盈减仓 4 成
          </label>
        </div>

        <div class="pos-field">
          <label class="pos-label">持仓成本价（元）<span class="req">*</span></label>
          <NInputNumber
            v-model:value="form.costPrice.value"
            :min="0.001"
            :step="form.priceStep.value"
            :precision="form.precision.value"
            placeholder="例如 18.60"
            size="small"
            style="width: 100%"
          />
        </div>

        <div class="pos-row-2">
          <div class="pos-field">
            <label class="pos-label">持仓股数（可选）</label>
            <NInputNumber
              v-model:value="form.quantity.value"
              :min="0"
              :step="100"
              :precision="0"
              placeholder="留空不计股数"
              size="small"
              style="width: 100%"
            />
          </div>

          <div class="pos-field">
            <div class="pos-label-row">
              <label class="pos-label">N字止损价（元）</label>
              <button
                v-if="form.autoNStopPrice.value !== null"
                type="button"
                class="pos-fill-btn tabular-nums"
                @click="form.fillAutoNStop()"
              >
                填入 {{ form.autoNStopPrice.value.toFixed(form.precision.value) }}
              </button>
            </div>
            <NInputNumber
              v-model:value="form.stopLossPrice.value"
              :min="0.001"
              :step="form.priceStep.value"
              :precision="form.precision.value"
              :placeholder="form.autoNStopPrice.value !== null ? `自动 ${form.autoNStopPrice.value.toFixed(form.precision.value)}` : '留空按买入日计算'"
              size="small"
              clearable
              style="width: 100%"
            />
          </div>
        </div>

        <div class="pos-row-2">
          <div class="pos-field">
            <label class="pos-label">自定义止损 (%)</label>
            <NInputNumber
              v-model:value="form.stopLossPct.value"
              :min="0.5"
              :max="30"
              :step="0.5"
              :precision="1"
              placeholder="无N字价时生效"
              size="small"
              clearable
              style="width: 100%"
            />
            <span v-if="form.previewStopPrice.value !== null" class="field-sub tabular-nums">
              触发价约 {{ form.previewStopPrice.value.toFixed(form.precision.value) }}
            </span>
          </div>

          <div class="pos-field">
            <label class="pos-label">自定义止盈 (%)</label>
            <NInputNumber
              v-model:value="form.takeProfitPct.value"
              :min="1"
              :max="100"
              :step="1"
              :precision="1"
              placeholder="默认破MA10退出"
              size="small"
              clearable
              style="width: 100%"
            />
            <span v-if="form.previewTargetPrice.value !== null" class="field-sub tabular-nums">
              目标价约 {{ form.previewTargetPrice.value.toFixed(form.precision.value) }}
            </span>
          </div>
        </div>

        <p class="pos-note">
          <template v-if="form.isStrategyEligible.value">
            手动止损价优先，其次为止损百分比。自动止损固定在买入时的结构低点，补录用买入日日线。无低点时按成本回撤 10%（ETF 6%）提示。缺买入日期时暂停 5 日和均线退出判断。
          </template>
          <template v-else>
            录入持仓后，将在行情条、自选表及分时 / 全周期 K 线图中自动跟踪浮盈亏并叠加成本线。
          </template>
        </p>
      </div>

      <template #footer>
        <div class="pos-footer">
          <button
            v-if="form.existing.value"
            class="btn btn-danger"
            :disabled="form.saving.value"
            @click="onClearClick"
          >
            清除持仓
          </button>
          <span class="footer-spacer" />
          <button class="btn btn-ghost" :disabled="form.saving.value" @click="close">取消</button>
          <button class="btn btn-primary" :disabled="form.saving.value" @click="onSaveClick">
            {{ form.saving.value ? '保存中…' : '保存持仓' }}
          </button>
        </div>
      </template>
    </NCard>
  </NModal>
</template>

<style scoped>
.btn-primary {
  border: 1px solid transparent;
  background: var(--color-accent);
  color: #fff;
}
.btn-primary:hover { filter: brightness(1.12); }
.btn:disabled { opacity: 0.6; cursor: not-allowed; }
.position-card {
  width: 420px;
  max-width: calc(100vw - 24px);
  max-height: calc(100vh - 24px);
  overflow: auto;
}
.pos-quote-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
  padding: 6px 10px;
  margin-bottom: 12px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  font-size: var(--text-xs);
  color: var(--color-text-secondary);
}
.pos-quote-bar strong { color: var(--color-text-primary); font-family: var(--font-mono); }
.pos-quote-bar strong.up { color: var(--color-up); }
.pos-quote-bar strong.down { color: var(--color-down); }
.pos-hint-chip { margin-left: auto; color: var(--color-text-tertiary); font-family: var(--font-mono); }
.pos-confirm { display: flex; align-items: center; gap: 5px; font-size: 12px; cursor: pointer; }
.pos-confirm input { accent-color: var(--color-accent); }
.pos-date { box-sizing: border-box; min-width: 0; width: 100%; height: 28px; background: transparent; color: inherit; font: inherit; border: 1px solid var(--color-border-1); border-radius: 4px; padding: 0 6px; }
.pos-form { display: flex; flex-direction: column; gap: 10px; }
.pos-row-2 { display: grid; grid-template-columns: 1fr 1fr; gap: 10px; }
.pos-field { display: flex; flex-direction: column; gap: 4px; }
.pos-label { font-size: var(--text-xs); color: var(--color-text-secondary); }
.pos-label-row { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
.pos-fill-btn {
  border: none;
  background: var(--color-accent-dim);
  color: var(--color-accent);
  border-radius: 3px;
  padding: 0 5px;
  font-size: 10.5px;
  font-family: var(--font-mono);
  cursor: pointer;
}
.pos-fill-btn:hover { filter: brightness(1.08); }
.req { color: var(--color-up); margin-left: 2px; }
.field-sub { font-size: 11px; color: var(--color-text-tertiary); font-family: var(--font-mono); }
.pos-note { margin: 2px 0 0; font-size: 11px; line-height: 1.5; color: var(--color-text-tertiary); }
.pos-footer { display: flex; align-items: center; gap: 8px; }
.footer-spacer { flex: 1; }
</style>
