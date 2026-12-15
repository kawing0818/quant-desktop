<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { X } from '@lucide/vue';
import type { LiveSignal, StockPosition } from '@/types';
import { formatCode, formatPrice, getQuotePrecision } from '@/utils/format';
import { formatSignedPct, isEligibleAShare } from '@/utils/strategyFormat';
import { mobileApi } from './api';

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

const costInput = ref('');
const qtyInput = ref('');
const stopInput = ref('');
const targetInput = ref('');
const saving = ref(false);
const errorMsg = ref('');

const precision = computed(() =>
  props.target
    ? getQuotePrecision(
        props.target.code,
        props.target.price ?? props.target.position?.cost_price ?? 10,
      )
    : 2,
);

const isStrategyEligible = computed(() =>
  props.target ? isEligibleAShare(props.target.code, props.target.market) : false,
);

watch(
  () => [props.open, props.target?.code, props.target?.market] as const,
  ([visible]) => {
    errorMsg.value = '';
    if (!visible || !props.target) return;
    const pos = props.target.position;
    if (pos) {
      costInput.value = String(pos.cost_price);
      qtyInput.value = pos.quantity != null && pos.quantity > 0 ? String(pos.quantity) : '';
      stopInput.value = pos.stop_loss_pct != null && pos.stop_loss_pct > 0 ? String(pos.stop_loss_pct) : '';
      targetInput.value = pos.take_profit_pct != null && pos.take_profit_pct > 0 ? String(pos.take_profit_pct) : '';
    } else {
      const p = props.target.price;
      costInput.value = p != null && Number.isFinite(p) && p > 0 ? p.toFixed(precision.value) : '';
      qtyInput.value = '';
      stopInput.value = '';
      targetInput.value = '';
    }
  },
  { immediate: true },
);

function parsePosNum(raw: string): number | null {
  const n = Number(raw.trim());
  return raw.trim() !== '' && Number.isFinite(n) && n > 0 ? n : null;
}

const parsedCost = computed(() => parsePosNum(costInput.value));
const parsedStop = computed(() => parsePosNum(stopInput.value));
const parsedTarget = computed(() => parsePosNum(targetInput.value));

const previewPnlPct = computed<number | null>(() => {
  const c = parsedCost.value;
  const p = props.target?.price;
  if (!c || !p || !Number.isFinite(p) || p <= 0) return null;
  return ((p - c) / c) * 100;
});

const previewStopPrice = computed<number | null>(() => {
  const c = parsedCost.value;
  const sl = parsedStop.value;
  return c && sl ? c * (1 - sl / 100) : null;
});

const previewTargetPrice = computed<number | null>(() => {
  const c = parsedCost.value;
  const tp = parsedTarget.value;
  return c && tp ? c * (1 + tp / 100) : null;
});

async function handleSave() {
  if (!props.target) return;
  const cost = parsedCost.value;
  if (cost == null) {
    errorMsg.value = '请输入有效的持仓成本价（大于 0）';
    return;
  }
  saving.value = true;
  errorMsg.value = '';
  try {
    const res = await mobileApi.upsertPosition({
      code: props.target.code,
      market: props.target.market,
      costPrice: cost,
      quantity: parsePosNum(qtyInput.value),
      stopLossPct: parsedStop.value,
      takeProfitPct: parsedTarget.value,
    });
    emit('saved', {
      code: props.target.code,
      market: props.target.market,
      position: res.position,
      signal: res.signal,
    });
    emit('close');
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '保存持仓失败';
  } finally {
    saving.value = false;
  }
}

async function handleClear() {
  if (!props.target) return;
  saving.value = true;
  errorMsg.value = '';
  try {
    const res = await mobileApi.deletePosition(props.target.code, props.target.market);
    emit('saved', {
      code: props.target.code,
      market: props.target.market,
      position: null,
      signal: res.signal,
    });
    emit('close');
  } catch (e) {
    errorMsg.value = e instanceof Error ? e.message : '清除持仓失败';
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <Teleport to="body">
    <Transition name="sheet-fade">
      <div v-if="open && target" class="pos-backdrop" @click.self="emit('close')">
        <div class="pos-sheet" role="dialog" aria-modal="true" aria-label="持仓与风控设置">
          <div class="sheet-handle" aria-hidden="true" />
          <header class="pos-head">
            <div class="pos-title-wrap">
              <h3 class="pos-title">持仓风控 · {{ target.name }}</h3>
              <span class="pos-code tabular-nums">{{ formatCode(target.code) }}</span>
            </div>
            <button type="button" class="pos-close" aria-label="关闭" @click="emit('close')">
              <X :size="16" />
            </button>
          </header>

          <div class="pos-quote-strip tabular-nums">
            <span>
              现价
              <strong>{{ formatPrice(target.price, '--', precision) }}</strong>
            </span>
            <span v-if="previewPnlPct !== null">
              浮盈亏
              <strong :class="previewPnlPct >= 0 ? 'up' : 'down'">
                {{ formatSignedPct(previewPnlPct, 2) }}
              </strong>
            </span>
            <span v-if="target.signal?.stop_loss_price" class="pos-ref">
              策略参考止损 {{ target.signal.stop_loss_price.toFixed(precision) }}
            </span>
          </div>

          <div v-if="errorMsg" class="pos-error" role="alert">{{ errorMsg }}</div>

          <form class="pos-form" @submit.prevent="handleSave">
            <div class="pos-grid">
              <label class="pos-field">
                <span class="pos-label">持仓成本价（元）<em class="req">*</em></span>
                <input
                  v-model="costInput"
                  type="number"
                  inputmode="decimal"
                  step="any"
                  min="0.001"
                  placeholder="例如 18.60"
                  class="pos-input tabular-nums"
                  required
                />
              </label>

              <label class="pos-field">
                <span class="pos-label">持仓股数（可选）</span>
                <input
                  v-model="qtyInput"
                  type="number"
                  inputmode="numeric"
                  step="100"
                  min="0"
                  placeholder="留空不计"
                  class="pos-input tabular-nums"
                />
              </label>
            </div>

            <div class="pos-grid">
              <label class="pos-field">
                <span class="pos-label">自定义止损 (%)</span>
                <input
                  v-model="stopInput"
                  type="number"
                  inputmode="decimal"
                  step="0.5"
                  min="0.5"
                  max="30"
                  placeholder="默认 ATR 止损"
                  class="pos-input tabular-nums"
                />
                <span v-if="previewStopPrice !== null" class="pos-sub tabular-nums">
                  触发约 {{ previewStopPrice.toFixed(precision) }}
                </span>
              </label>

              <label class="pos-field">
                <span class="pos-label">自定义止盈 (%)</span>
                <input
                  v-model="targetInput"
                  type="number"
                  inputmode="decimal"
                  step="1"
                  min="1"
                  max="100"
                  placeholder="默认动态止盈"
                  class="pos-input tabular-nums"
                />
                <span v-if="previewTargetPrice !== null" class="pos-sub tabular-nums">
                  目标约 {{ previewTargetPrice.toFixed(precision) }}
                </span>
              </label>
            </div>

            <p class="pos-hint">
              <template v-if="isStrategyEligible">
                保存后会实时写入云端并同步到桌面端，分时与全周期 K 线图自动绘制成本线，并结合自定义或 ATR 规则跟踪止损止盈。
              </template>
              <template v-else>
                保存后会实时写入云端并同步到桌面端，行情条与分时 / 全周期 K 线图将自动展示浮盈亏与成本线。
              </template>
            </p>

            <footer class="pos-foot">
              <button
                v-if="target.position"
                type="button"
                class="m-btn m-btn-danger"
                :disabled="saving"
                @click="handleClear"
              >
                清除持仓
              </button>
              <span class="foot-spacer" />
              <button type="button" class="m-btn m-btn-ghost" :disabled="saving" @click="emit('close')">
                取消
              </button>
              <button type="submit" class="m-btn m-btn-primary" :disabled="saving">
                {{ saving ? '保存中…' : '保存持仓' }}
              </button>
            </footer>
          </form>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.pos-backdrop {
  position: fixed;
  inset: 0;
  z-index: 420;
  background: rgba(0, 0, 0, 0.56);
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
}
.pos-sheet {
  background: var(--color-surface-1);
  border-top: 1px solid var(--color-border-1);
  border-radius: 16px 16px 0 0;
  padding: 8px 14px calc(14px + env(safe-area-inset-bottom, 0px));
  display: flex;
  flex-direction: column;
  gap: 10px;
  box-shadow: var(--shadow-md);
}
.sheet-handle {
  width: 36px;
  height: 4px;
  border-radius: 2px;
  background: var(--color-border-1);
  margin: 0 auto 2px;
}
.pos-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.pos-title-wrap {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  min-width: 0;
}
.pos-title {
  margin: 0;
  font-size: 15px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.pos-code {
  font-size: 11.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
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
.pos-quote-strip strong {
  color: var(--color-text-primary);
  font-family: var(--font-mono);
  margin-left: 3px;
}
.pos-quote-strip strong.up { color: var(--color-up); }
.pos-quote-strip strong.down { color: var(--color-down); }
.pos-ref {
  margin-left: auto;
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
.pos-error {
  padding: 7px 10px;
  border-radius: var(--radius-md);
  background: var(--color-error-bg);
  border: 1px solid var(--color-error-border);
  color: var(--color-error);
  font-size: 12px;
}
.pos-form {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.pos-grid {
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
  font-size: 12px;
  color: var(--color-text-secondary);
}
.req {
  color: var(--color-up);
  font-style: normal;
  margin-left: 2px;
}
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
.pos-input:focus {
  border-color: var(--color-accent);
}
.pos-sub {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
.pos-hint {
  margin: 0;
  font-size: 11px;
  line-height: 1.5;
  color: var(--color-text-tertiary);
}
.pos-foot {
  display: flex;
  align-items: center;
  gap: 8px;
  padding-top: 4px;
}
.foot-spacer {
  flex: 1;
}
.m-btn {
  height: 34px;
  padding: 0 14px;
  border-radius: var(--radius-md);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  white-space: nowrap;
}
.m-btn:disabled {
  opacity: 0.55;
  cursor: not-allowed;
}
.m-btn-ghost {
  border: 1px solid var(--color-border-1);
  background: transparent;
  color: var(--color-text-secondary);
}
.m-btn-primary {
  border: none;
  background: var(--color-accent);
  color: #ffffff;
}
.m-btn-danger {
  border: none;
  background: var(--color-danger-solid, var(--color-down));
  color: #ffffff;
}
.sheet-fade-enter-active,
.sheet-fade-leave-active {
  transition: opacity 160ms ease;
}
.sheet-fade-enter-active .pos-sheet,
.sheet-fade-leave-active .pos-sheet {
  transition: transform 180ms ease;
}
.sheet-fade-enter-from,
.sheet-fade-leave-to {
  opacity: 0;
}
.sheet-fade-enter-from .pos-sheet,
.sheet-fade-leave-to .pos-sheet {
  transform: translateY(100%);
}
</style>
