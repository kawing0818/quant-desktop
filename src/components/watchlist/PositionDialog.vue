<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { NModal, NCard, NInputNumber, useMessage } from 'naive-ui';
import { useStrategyStore } from '@/stores/strategy';
import { useQuoteStore } from '@/stores/quote';
import { formatCode, formatPrice, getQuotePrecision } from '@/utils/format';
import { formatSignedPct, isEligibleAShare } from '@/utils/strategyFormat';

export interface PositionDialogTarget {
  code: string;
  market: string;
  name: string;
}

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

const costPrice = ref<number | null>(null);
const quantity = ref<number | null>(null);
const stopLossPct = ref<number | null>(null);
const takeProfitPct = ref<number | null>(null);
const saving = ref(false);

const existing = computed(() =>
  props.target ? strategyStore.getPosition(props.target.code, props.target.market) : undefined,
);

const quote = computed(() =>
  props.target ? quoteStore.getQuote(props.target.code, props.target.market) : undefined,
);

const signal = computed(() =>
  props.target ? strategyStore.getSignal(props.target.code, props.target.market) : undefined,
);

const precision = computed(() =>
  props.target
    ? getQuotePrecision(props.target.code, quote.value?.price ?? existing.value?.cost_price ?? 10)
    : 2,
);

const priceStep = computed(() => (precision.value >= 3 ? 0.001 : 0.01));

const isStrategyEligible = computed(() =>
  props.target ? isEligibleAShare(props.target.code, props.target.market) : false,
);

watch(
  () => [props.show, props.target?.code, props.target?.market] as const,
  ([visible]) => {
    if (!visible || !props.target) return;
    const pos = strategyStore.getPosition(props.target.code, props.target.market);
    if (pos) {
      costPrice.value = pos.cost_price;
      quantity.value = pos.quantity != null && pos.quantity > 0 ? pos.quantity : null;
      stopLossPct.value = pos.stop_loss_pct ?? null;
      takeProfitPct.value = pos.take_profit_pct ?? null;
    } else {
      costPrice.value = quote.value && quote.value.price > 0 ? Number(quote.value.price.toFixed(precision.value)) : null;
      quantity.value = null;
      stopLossPct.value = null;
      takeProfitPct.value = null;
    }
  },
  { immediate: true },
);

const previewPnlPct = computed<number | null>(() => {
  const c = costPrice.value;
  const p = quote.value?.price;
  if (!c || c <= 0 || !p || p <= 0) return null;
  return ((p - c) / c) * 100;
});

const previewStopPrice = computed<number | null>(() => {
  const c = costPrice.value;
  const sl = stopLossPct.value;
  if (!c || c <= 0 || !sl || sl <= 0) return null;
  return c * (1 - sl / 100);
});

const previewTargetPrice = computed<number | null>(() => {
  const c = costPrice.value;
  const tp = takeProfitPct.value;
  if (!c || c <= 0 || !tp || tp <= 0) return null;
  return c * (1 + tp / 100);
});

function close() {
  emit('update:show', false);
}

async function handleSave() {
  if (!props.target) return;
  if (costPrice.value == null || !Number.isFinite(costPrice.value) || costPrice.value <= 0) {
    message.warning('请输入有效的持仓成本价（大于 0）');
    return;
  }
  saving.value = true;
  try {
    await strategyStore.savePosition({
      code: props.target.code,
      market: props.target.market,
      costPrice: costPrice.value,
      quantity: quantity.value != null && quantity.value > 0 ? Math.round(quantity.value) : null,
      stopLossPct: stopLossPct.value != null && stopLossPct.value > 0 ? stopLossPct.value : null,
      takeProfitPct: takeProfitPct.value != null && takeProfitPct.value > 0 ? takeProfitPct.value : null,
    });
    message.success(`已保存 ${props.target.name} 持仓配置`);
    emit('saved');
    close();
  } catch (e) {
    message.error(`保存失败: ${String(e).slice(0, 80)}`);
  } finally {
    saving.value = false;
  }
}

async function handleClear() {
  if (!props.target) return;
  saving.value = true;
  try {
    await strategyStore.removePosition(props.target.code, props.target.market);
    message.success(`已清除 ${props.target.name} 持仓记录`);
    emit('saved');
    close();
  } catch (e) {
    message.error(`清除失败: ${String(e).slice(0, 80)}`);
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <NModal
    :show="show"
    :mask-closable="true"
    @update:show="emit('update:show', $event)"
  >
    <NCard
      class="position-card"
      :bordered="true"
      size="small"
      role="dialog"
      aria-modal="true"
      :title="target ? `持仓与风控 · ${target.name} (${formatCode(target.code)})` : '持仓设置'"
    >
      <div class="pos-quote-bar tabular-nums" v-if="target">
        <span>
          最新价：
          <strong>{{ quote ? formatPrice(quote.price, '--', precision) : '--' }}</strong>
        </span>
        <span v-if="previewPnlPct !== null">
          预计浮盈亏：
          <strong :class="previewPnlPct >= 0 ? 'up' : 'down'">
            {{ formatSignedPct(previewPnlPct, 2) }}
          </strong>
        </span>
        <span v-if="signal?.stop_loss_price" class="pos-hint-chip">
          策略参考止损 {{ signal.stop_loss_price.toFixed(precision) }}
        </span>
      </div>

      <div class="pos-form">
        <div class="pos-field">
          <label class="pos-label">持仓成本价（元）<span class="req">*</span></label>
          <NInputNumber
            v-model:value="costPrice"
            :min="0.001"
            :step="priceStep"
            :precision="precision"
            placeholder="例如 18.60"
            size="small"
            style="width: 100%"
          />
        </div>

        <div class="pos-field">
          <label class="pos-label">持仓股数（可选，仅作参考）</label>
          <NInputNumber
            v-model:value="quantity"
            :min="0"
            :step="100"
            :precision="0"
            placeholder="留空不计股数"
            size="small"
            style="width: 100%"
          />
        </div>

        <div class="pos-row-2">
          <div class="pos-field">
            <label class="pos-label">自定义止损 (%)</label>
            <NInputNumber
              v-model:value="stopLossPct"
              :min="0.5"
              :max="30"
              :step="0.5"
              :precision="1"
              placeholder="默认用 ATR 止损"
              size="small"
              clearable
              style="width: 100%"
            />
            <span v-if="previewStopPrice !== null" class="field-sub tabular-nums">
              触发价约 {{ previewStopPrice.toFixed(precision) }}
            </span>
          </div>

          <div class="pos-field">
            <label class="pos-label">自定义止盈 (%)</label>
            <NInputNumber
              v-model:value="takeProfitPct"
              :min="1"
              :max="100"
              :step="1"
              :precision="1"
              placeholder="默认动态止盈"
              size="small"
              clearable
              style="width: 100%"
            />
            <span v-if="previewTargetPrice !== null" class="field-sub tabular-nums">
              目标价约 {{ previewTargetPrice.toFixed(precision) }}
            </span>
          </div>
        </div>

        <p class="pos-note">
          <template v-if="isStrategyEligible">
            录入持仓后，将在行情条、自选表及分时 / 全周期 K 线图中自动展示浮盈亏与成本线，并融合自定义或 ATR 动态止盈/止损触发卖出提示。
          </template>
          <template v-else>
            录入持仓后，将在行情条、自选表及分时 / 全周期 K 线图中自动跟踪浮盈亏并叠加成本线（波段策略卖点仅针对 A 股个股生效）。
          </template>
        </p>
      </div>

      <template #footer>
        <div class="pos-footer">
          <button
            v-if="existing"
            class="btn btn-danger"
            :disabled="saving"
            @click="handleClear"
          >
            清除持仓
          </button>
          <span class="footer-spacer" />
          <button class="btn btn-ghost" :disabled="saving" @click="close">取消</button>
          <button class="btn btn-primary" :disabled="saving" @click="handleSave">
            {{ saving ? '保存中…' : '保存持仓' }}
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
.btn-primary:hover {
  filter: brightness(1.12);
}
.btn:disabled {
  opacity: 0.6;
  cursor: not-allowed;
}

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
.pos-quote-bar strong {
  color: var(--color-text-primary);
  font-family: var(--font-mono);
}
.pos-quote-bar strong.up { color: var(--color-up); }
.pos-quote-bar strong.down { color: var(--color-down); }
.pos-hint-chip {
  margin-left: auto;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
}
.pos-form {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.pos-row-2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.pos-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.pos-label {
  font-size: var(--text-xs);
  color: var(--color-text-secondary);
}
.req {
  color: var(--color-up);
  margin-left: 2px;
}
.field-sub {
  font-size: 11px;
  color: var(--color-text-tertiary);
  font-family: var(--font-mono);
}
.pos-note {
  margin: 2px 0 0;
  font-size: 11px;
  line-height: 1.5;
  color: var(--color-text-tertiary);
}
.pos-footer {
  display: flex;
  align-items: center;
  gap: 8px;
}
.footer-spacer {
  flex: 1;
}
</style>
