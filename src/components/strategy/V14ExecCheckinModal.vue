<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { NCard, NModal } from 'naive-ui';
import { X } from '@lucide/vue';
import type { V14LedgerEntry, V14TradeOrder } from '@/types';
import { formatYuan } from '@/utils/strategyFormat';

interface EditableFill {
  checked: boolean;
  order_id: string;
  action: 'buy' | 'sell';
  engine: 'stock' | 'parking_bond' | 'all_weather_etf';
  tranche_id?: string | null;
  code: string;
  name: string;
  shares: number;
  price: number;
  note: string;
}

const props = defineProps<{
  show: boolean;
  asOfDate: string;
  orders: readonly V14TradeOrder[];
  submitting?: boolean;
}>();

const emit = defineEmits<{
  close: [];
  submit: [payload: { entries: V14LedgerEntry[]; syncWatchlist: boolean }];
}>();

const fills = ref<EditableFill[]>([]);
const syncToWatch = ref(true);

watch(
  () => [props.show, props.orders] as const,
  ([visible, orders]) => {
    if (!visible) return;
    fills.value = orders.map((o) => ({
      checked: true,
      order_id: o.order_id,
      action: o.action,
      engine: o.engine,
      tranche_id: o.tranche_id ?? null,
      code: o.code,
      name: o.name,
      shares: o.shares,
      price: Number(o.ref_price.toFixed(3)),
      note: o.reason,
    }));
  },
  { immediate: true },
);

const chosenFills = computed(() =>
  fills.value.filter((f) => f.checked && f.shares > 0 && f.price > 0),
);

const totals = computed(() => {
  let sell = 0;
  let buy = 0;
  for (const f of chosenFills.value) {
    const amt = f.shares * f.price;
    if (f.action === 'sell') sell += amt;
    else buy += amt;
  }
  return { sell, buy, count: chosenFills.value.length };
});

function engineTag(f: EditableFill): string {
  if (f.engine === 'stock') return `${f.tranche_id ?? ''}仓`;
  return f.engine === 'parking_bond' ? '国债' : 'ETF';
}

function handleSubmit() {
  if (chosenFills.value.length === 0 || props.submitting) return;
  const entries: V14LedgerEntry[] = chosenFills.value.map((f) => {
    const amount = f.shares * f.price;
    const feeRate = f.engine === 'stock' ? (f.action === 'sell' ? 0.0007 : 0.0002) : 0.0001;
    return {
      id: `${props.asOfDate}-${f.order_id}-${Math.random().toString(36).slice(2, 6)}`,
      date: props.asOfDate,
      action: f.action,
      engine: f.engine,
      tranche_id: f.tranche_id ?? null,
      code: f.code,
      name: f.name,
      shares: Math.round(f.shares),
      price: f.price,
      amount,
      fee: Number((amount * feeRate).toFixed(2)),
      note: f.note,
    };
  });
  emit('submit', { entries, syncWatchlist: syncToWatch.value });
}
</script>

<template>
  <NModal
    :show="show"
    :mask-closable="!submitting"
    @update:show="!$event && !submitting && emit('close')"
  >
    <NCard class="exec-modal" size="small" :bordered="true" role="dialog" aria-modal="true">
      <template #header>
        <div class="exec-head">
          <div>
            <h3 class="exec-title">确认成交打卡</h3>
            <p class="exec-sub">按券商实际成交价与股数微调后确认，将自动记入账本并云同步</p>
          </div>
          <button
            type="button"
            class="exec-close"
            aria-label="关闭打卡弹窗"
            :disabled="submitting"
            @click="emit('close')"
          >
            <X :size="16" aria-hidden="true" />
          </button>
        </div>
      </template>

      <div class="exec-body">
        <div class="exec-summary tabular-nums">
          <span>已勾选 <b>{{ totals.count }}</b> 笔</span>
          <span v-if="totals.sell > 0" class="sum-sell">回笼 {{ formatYuan(totals.sell) }}</span>
          <span v-if="totals.buy > 0" class="sum-buy">买入 {{ formatYuan(totals.buy) }}</span>
        </div>

        <div class="exec-list tabular-nums">
          <div
            v-for="f in fills"
            :key="f.order_id"
            class="exec-row"
            :class="{ unchecked: !f.checked }"
          >
            <input v-model="f.checked" type="checkbox" class="exec-chk" />
            <span class="side-pill" :class="f.action">{{ f.action === 'buy' ? '买' : '卖' }}</span>
            <span class="eng-pill">{{ engineTag(f) }}</span>
            <div class="exec-name">
              <strong>{{ f.name }}</strong>
              <small>{{ f.code }}</small>
            </div>
            <label class="exec-field">
              <span>股数</span>
              <input v-model.number="f.shares" type="number" step="100" min="0" />
            </label>
            <label class="exec-field">
              <span>成交价</span>
              <input v-model.number="f.price" type="number" step="0.01" min="0.001" />
            </label>
            <span class="exec-amt">{{ formatYuan(f.shares * f.price) }}</span>
          </div>
        </div>

        <label class="sync-wl-opt">
          <input v-model="syncToWatch" type="checkbox" />
          <span>同时同步持仓至「V14策略持仓」自选分组并更新 K 线成本线</span>
        </label>
      </div>

      <template #footer>
        <div class="exec-foot">
          <button type="button" class="btn btn-ghost" :disabled="submitting" @click="emit('close')">
            取消
          </button>
          <button
            type="button"
            class="btn-primary"
            :disabled="submitting || totals.count === 0"
            @click="handleSubmit"
          >
            {{ submitting ? '写入中…' : `确认记入 ${totals.count} 笔成交` }}
          </button>
        </div>
      </template>
    </NCard>
  </NModal>
</template>

<style scoped>
.exec-modal {
  width: 640px;
  max-width: calc(100vw - 24px);
}

.exec-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 10px;
}

.exec-title {
  margin: 0;
  font-size: 15px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.exec-sub {
  margin: 3px 0 0;
  font-size: 12px;
  font-weight: 400;
  color: var(--color-text-tertiary);
}

.exec-close {
  width: 28px;
  height: 28px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--color-text-tertiary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}
.exec-close:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.exec-body {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.exec-summary {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 8px 12px;
  border-radius: 8px;
  background: var(--color-surface-2);
  font-size: 12px;
  color: var(--color-text-secondary);
}
.exec-summary b { color: var(--color-text-primary); font-family: var(--font-mono); }
.sum-sell { color: var(--color-down); font-weight: 600; font-family: var(--font-mono); }
.sum-buy { color: var(--color-up); font-weight: 600; font-family: var(--font-mono); }

.exec-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  max-height: 320px;
  overflow-y: auto;
}

.exec-row {
  display: grid;
  grid-template-columns: 18px 26px 40px minmax(110px, 1fr) 108px 112px 76px;
  align-items: center;
  gap: 8px;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  font-size: 12px;
  transition: opacity var(--transition-fast);
}
.exec-row.unchecked { opacity: 0.48; }

.exec-chk {
  margin: 0;
  cursor: pointer;
}

.side-pill {
  text-align: center;
  padding: 2px 0;
  border-radius: 4px;
  font-size: 11px;
  font-weight: 700;
}
.side-pill.buy { background: var(--color-up-bg); color: var(--color-up); }
.side-pill.sell { background: var(--color-down-bg); color: var(--color-down); }

.eng-pill {
  text-align: center;
  padding: 1px 4px;
  border-radius: 4px;
  background: var(--color-surface-1);
  color: var(--color-text-secondary);
  font-size: 10.5px;
}

.exec-name {
  display: flex;
  flex-direction: column;
  min-width: 0;
}
.exec-name strong {
  font-size: 12.5px;
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.exec-name small {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--color-text-tertiary);
}

.exec-field {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--color-text-tertiary);
}
.exec-field input {
  width: 68px;
  height: 26px;
  padding: 0 6px;
  border-radius: 5px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-family: var(--font-mono);
  font-size: 12px;
  outline: none;
}
.exec-field input:focus {
  border-color: var(--color-accent);
}

.exec-amt {
  text-align: right;
  font-family: var(--font-mono);
  font-weight: 600;
  color: var(--color-text-primary);
}

.sync-wl-opt {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: 12px;
  color: var(--color-text-secondary);
  cursor: pointer;
}

.exec-foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

.btn-primary {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  height: 30px;
  padding: 0 16px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-accent);
  color: #fff;
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}
.btn-primary:hover:not(:disabled) { filter: brightness(1.06); }
.btn-primary:disabled { opacity: 0.55; cursor: not-allowed; }
</style>
