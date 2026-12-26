<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { NCard, NModal } from 'naive-ui';
import { Check, Sparkles, X } from '@lucide/vue';
import type { V14Config, V14SeriesSummary, V14Tier } from '@/types';
import {
  formatV14CapitalCompact,
  V14_CAPITAL_PRESETS,
  V14_TIER_OPTIONS,
} from '@/utils/strategyFormat';

const props = defineProps<{
  show: boolean;
  config: V14Config;
  summaries?: readonly V14SeriesSummary[];
  saving?: boolean;
}>();

const emit = defineEmits<{
  close: [];
  save: [next: V14Config];
}>();

const draftTier = ref<V14Tier>('d5_dom60');
const draftCapital = ref<number>(100000);
const draftExclude688 = ref<boolean>(true);
const draftExcludeBj = ref<boolean>(true);
const draftIntraday30m = ref<boolean>(true);
const capitalError = ref('');

watch(
  () => [props.show, props.config] as const,
  ([visible, cfg]) => {
    if (!visible) return;
    draftTier.value = cfg.tier;
    draftCapital.value = Math.max(10000, Math.round(cfg.total_capital || 100000));
    draftExclude688.value = cfg.exclude_star_688;
    draftExcludeBj.value = cfg.exclude_bj;
    draftIntraday30m.value = cfg.enable_intraday_30m;
    capitalError.value = '';
  },
  { immediate: true },
);

const summaryByTier = computed(() => {
  const map = new Map<string, V14SeriesSummary>();
  for (const s of props.summaries ?? []) {
    if (s.exclude_688 === draftExclude688.value) {
      map.set(s.tier, s);
    }
  }
  return map;
});

function pickCapital(val: number) {
  draftCapital.value = val;
  capitalError.value = '';
}

function handleSave() {
  const cap = Math.round(Number(draftCapital.value));
  if (!Number.isFinite(cap) || cap < 10000) {
    capitalError.value = '策略总本金至少为 10,000 元';
    return;
  }
  capitalError.value = '';
  emit('save', {
    ...props.config,
    tier: draftTier.value,
    total_capital: cap,
    exclude_star_688: draftExclude688.value,
    exclude_bj: draftExcludeBj.value,
    enable_intraday_30m: draftIntraday30m.value,
  });
}
</script>

<template>
  <NModal
    :show="show"
    :mask-closable="!saving"
    @update:show="!$event && !saving && emit('close')"
  >
    <NCard class="cfg-modal" size="small" :bordered="true" role="dialog" aria-modal="true">
      <template #header>
        <div class="cfg-head">
          <div>
            <h3 class="cfg-title">策略方案与参数</h3>
            <p class="cfg-subtitle">低频基础配置收口在此，修改后将自动重算今日指令并云同步</p>
          </div>
          <button
            type="button"
            class="cfg-close"
            aria-label="关闭配置"
            :disabled="saving"
            @click="emit('close')"
          >
            <X :size="16" aria-hidden="true" />
          </button>
        </div>
      </template>

      <div class="cfg-body">
        <!-- 1. Tier Selection -->
        <section class="cfg-sec">
          <div class="cfg-sec-head">
            <span class="cfg-sec-label">选择配置方案</span>
            <span class="cfg-sec-hint">国内方案无 QDII 溢价风险，适合大多数 A 股账户</span>
          </div>
          <div class="tier-grid" role="radiogroup" aria-label="策略配置档位">
            <button
              v-for="t in V14_TIER_OPTIONS"
              :key="t.key"
              type="button"
              role="radio"
              class="tier-card"
              :class="{ active: draftTier === t.key }"
              :aria-checked="draftTier === t.key"
              @click="draftTier = t.key"
            >
              <div class="tc-top">
                <div class="tc-title-wrap">
                  <span class="tc-title">{{ t.title }}</span>
                  <span class="tc-code">{{ t.code }}</span>
                  <span v-if="t.recommended" class="tc-rec">
                    <Sparkles :size="10" aria-hidden="true" />
                    推荐
                  </span>
                </div>
                <span class="tc-check" :class="{ checked: draftTier === t.key }" aria-hidden="true">
                  <Check v-if="draftTier === t.key" :size="11" />
                </span>
              </div>
              <div class="tc-split">{{ t.split }}</div>
              <div class="tc-foot tabular-nums">
                <template v-if="summaryByTier.get(t.key)">
                  <span class="tc-stat up">
                    年化 +{{ summaryByTier.get(t.key)!.cagr_pct.toFixed(1) }}%
                  </span>
                  <span class="tc-sep">·</span>
                  <span class="tc-stat down">
                    回撤 {{ summaryByTier.get(t.key)!.max_dd_pct.toFixed(1) }}%
                  </span>
                </template>
                <span v-else class="tc-highlight">{{ t.highlight }}</span>
              </div>
            </button>
          </div>
        </section>

        <!-- 2. Capital -->
        <section class="cfg-sec">
          <div class="cfg-sec-head">
            <span class="cfg-sec-label">策略总本金</span>
            <span class="cfg-sec-hint">用于按 100 股整手计算每笔买卖股数</span>
          </div>
          <div class="cap-row">
            <label class="cap-field tabular-nums">
              <span class="cap-prefix">¥</span>
              <input
                v-model.number="draftCapital"
                type="number"
                min="10000"
                step="10000"
                class="cap-num-input"
                @input="capitalError = ''"
              />
              <span class="cap-suffix">元</span>
            </label>
            <div class="cap-presets">
              <button
                v-for="preset in V14_CAPITAL_PRESETS"
                :key="preset"
                type="button"
                class="cap-preset-btn tabular-nums"
                :class="{ active: Math.round(draftCapital) === preset }"
                @click="pickCapital(preset)"
              >
                {{ formatV14CapitalCompact(preset) }}
              </button>
            </div>
          </div>
          <p v-if="capitalError" class="cap-error">{{ capitalError }}</p>
        </section>

        <!-- 3. Account Permissions & Refinement -->
        <section class="cfg-sec">
          <div class="cfg-sec-head">
            <span class="cfg-sec-label">账户权限与精排</span>
          </div>
          <div class="toggle-list">
            <button
              type="button"
              role="switch"
              class="toggle-row"
              :aria-checked="draftExclude688"
              @click="draftExclude688 = !draftExclude688"
            >
              <div class="tg-text">
                <span class="tg-name">排除科创板 (688)</span>
                <span class="tg-desc">普通账户未开通科创板权限时保持开启，历史回测将同步切换口径</span>
              </div>
              <span class="tg-switch" :class="{ on: draftExclude688 }" aria-hidden="true">
                <span class="tg-thumb" />
              </span>
            </button>

            <button
              type="button"
              role="switch"
              class="toggle-row"
              :aria-checked="draftExcludeBj"
              @click="draftExcludeBj = !draftExcludeBj"
            >
              <div class="tg-text">
                <span class="tg-name">排除北交所</span>
                <span class="tg-desc">规避低流动性或未开通北交所交易权限的标的</span>
              </div>
              <span class="tg-switch" :class="{ on: draftExcludeBj }" aria-hidden="true">
                <span class="tg-thumb" />
              </span>
            </button>

            <button
              type="button"
              role="switch"
              class="toggle-row"
              :aria-checked="draftIntraday30m"
              @click="draftIntraday30m = !draftIntraday30m"
            >
              <div class="tg-text">
                <span class="tg-name">30 分钟聪明钱精排</span>
                <span class="tg-desc">结合尾盘量价异动对候选池二次排序，降低追高损耗</span>
              </div>
              <span class="tg-switch" :class="{ on: draftIntraday30m }" aria-hidden="true">
                <span class="tg-thumb" />
              </span>
            </button>
          </div>
        </section>
      </div>

      <template #footer>
        <div class="cfg-foot">
          <button type="button" class="btn btn-ghost" :disabled="saving" @click="emit('close')">
            取消
          </button>
          <button type="button" class="btn-primary" :disabled="saving" @click="handleSave">
            {{ saving ? '保存中…' : '保存配置' }}
          </button>
        </div>
      </template>
    </NCard>
  </NModal>
</template>

<style scoped>
.cfg-modal {
  width: 680px;
  max-width: calc(100vw - 28px);
}

.cfg-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
}

.cfg-title {
  margin: 0;
  font-size: 15px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.cfg-subtitle {
  margin: 3px 0 0;
  font-size: 12px;
  font-weight: 400;
  color: var(--color-text-tertiary);
}

.cfg-close {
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
.cfg-close:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.cfg-body {
  display: flex;
  flex-direction: column;
  gap: 18px;
  padding: 4px 0;
}

.cfg-sec {
  display: flex;
  flex-direction: column;
  gap: 9px;
}

.cfg-sec-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}

.cfg-sec-label {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--color-text-primary);
}

.cfg-sec-hint {
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.tier-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
}

.tier-card {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 5px;
  padding: 11px 12px;
  border-radius: 9px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  text-align: left;
  cursor: pointer;
  transition: border-color var(--transition-fast), background var(--transition-fast);
}

.tier-card:hover {
  border-color: var(--color-border-1);
  background: var(--color-bg-elevated);
}

.tier-card.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
}

.tc-top {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.tc-title-wrap {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
}

.tc-title {
  font-size: 13px;
  font-weight: 700;
  color: var(--color-text-primary);
}

.tc-code {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  padding: 0 4px;
  border-radius: 4px;
  background: var(--color-surface-1);
}

.tc-rec {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--color-up-bg);
  color: var(--color-up);
  font-size: 10px;
  font-weight: 700;
}

.tc-check {
  width: 16px;
  height: 16px;
  border-radius: 50%;
  border: 1px solid var(--color-border-1);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  color: #fff;
}

.tc-check.checked {
  border-color: var(--color-accent);
  background: var(--color-accent);
}

.tc-split {
  font-size: 11.5px;
  color: var(--color-text-secondary);
}

.tc-foot {
  display: flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.tc-stat {
  font-family: var(--font-mono);
  font-weight: 600;
}
.tc-sep { color: var(--color-text-tertiary); }
.tc-highlight { font-size: 11px; color: var(--color-text-tertiary); }

.cap-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 10px;
}

.cap-field {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 36px;
  padding: 0 12px;
  border-radius: 8px;
  border: 1px solid var(--color-border-1);
  background: var(--color-surface-0);
  flex: 1;
  min-width: 180px;
}
.cap-field:focus-within {
  border-color: var(--color-accent);
}

.cap-prefix,
.cap-suffix {
  font-size: 12.5px;
  color: var(--color-text-tertiary);
}

.cap-num-input {
  flex: 1;
  min-width: 0;
  border: none;
  background: transparent;
  color: var(--color-text-primary);
  font-family: var(--font-mono);
  font-size: 15px;
  font-weight: 700;
  outline: none;
}

.cap-presets {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.cap-preset-btn {
  height: 36px;
  padding: 0 12px;
  border-radius: 8px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
}
.cap-preset-btn:hover {
  border-color: var(--color-border-1);
  color: var(--color-text-primary);
}
.cap-preset-btn.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
}

.cap-error {
  margin: 0;
  font-size: 11.5px;
  color: var(--color-error);
}

.toggle-list {
  display: flex;
  flex-direction: column;
  border: 1px solid var(--color-border-0);
  border-radius: 9px;
  overflow: hidden;
  background: var(--color-surface-2);
}

.toggle-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 14px;
  padding: 10px 13px;
  border: none;
  border-bottom: 1px solid var(--color-border-0);
  background: transparent;
  text-align: left;
  cursor: pointer;
  transition: background var(--transition-fast);
}
.toggle-row:last-child { border-bottom: none; }
.toggle-row:hover { background: var(--color-bg-elevated); }

.tg-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.tg-name {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--color-text-primary);
}

.tg-desc {
  font-size: 11px;
  color: var(--color-text-tertiary);
}

.tg-switch {
  width: 34px;
  height: 20px;
  border-radius: 99px;
  background: var(--color-border-1);
  position: relative;
  flex-shrink: 0;
  transition: background var(--transition-fast);
}
.tg-switch.on {
  background: var(--color-accent);
}

.tg-thumb {
  position: absolute;
  top: 2px;
  left: 2px;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: #fff;
  transition: transform var(--transition-fast);
  box-shadow: 0 1px 2px rgba(0, 0, 0, 0.25);
}
.tg-switch.on .tg-thumb {
  transform: translateX(14px);
}

.cfg-foot {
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
  font-family: var(--font-sans);
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}
.btn-primary:hover:not(:disabled) {
  filter: brightness(1.06);
}
.btn-primary:disabled {
  opacity: 0.55;
  cursor: not-allowed;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }

@media (max-width: 640px) {
  .tier-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}
</style>
