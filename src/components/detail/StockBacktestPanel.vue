<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { ChevronDown } from '@lucide/vue';
import { NSwitch } from 'naive-ui';
import type { HistoricalMinuteTradeContext, StockStrategyProfile, StrategyTradeRecord } from '@/types';
import { formatBacktestPanelData } from '@/utils/strategyFormat';

const props = withDefaults(defineProps<{
  profile: StockStrategyProfile | null;
  precision: number;
  layout?: 'sidebar' | 'mobile' | 'inline';
  activeEntryDate?: string | null;
  showCloseToChart?: boolean;
}>(), { layout: 'inline' });
const showSignals = defineModel<boolean>('showSignals', { required: true });
const emit = defineEmits<{
  jumpTrade: [trade: StrategyTradeRecord];
  viewMinute: [payload: { date: string; tradeContext?: HistoricalMinuteTradeContext }];
  backToChart: [];
}>();
const data = computed(() => formatBacktestPanelData(props.profile, props.precision));
const inline = computed(() => props.layout === 'inline');
const expandedEntryDate = ref<string | null>(null);
watch(() => props.profile?.code, () => { expandedEntryDate.value = null; });

function toggle(trade: StrategyTradeRecord) {
  expandedEntryDate.value = expandedEntryDate.value === trade.entry_date ? null : trade.entry_date;
  if (props.layout !== 'mobile') emit('jumpTrade', trade);
}
function minute(trade: StrategyTradeRecord, focusSide: 'entry' | 'exit') {
  emit('viewMinute', {
    date: focusSide === 'entry' ? trade.entry_date : trade.exit_date,
    tradeContext: { trade, focusSide },
  });
}
</script>

<template>
  <section class="backtest tabular-nums" :class="layout" aria-label="个股历史回测">
    <header>
      <strong title="日线收盘口径 · 含 T+1 与成本">近 2.5 年实测</strong>
      <small v-if="profile && data.sampleLow">样本偏少</small>
      <label>K线标买卖点 <NSwitch v-model:value="showSignals" size="small" aria-label="K线标买卖点" /></label>
      <button v-if="showCloseToChart" type="button" @click="emit('backToChart')">返回图表</button>
    </header>
    <div v-if="profile" class="metrics">
      <span>触发次数<b>{{ data.tradeCount }}</b></span>
      <span>历史胜率<b>{{ data.winRateText }}</b></span>
      <span>盈亏比<b>{{ data.profitFactorText }}</b></span>
      <span>单笔均收益<b :class="data.avgReturnTone">{{ data.avgReturnText }}</b></span>
    </div>
    <div :key="profile?.code" class="bt-scroll">
      <p v-if="!profile">暂无回测明细</p>
      <p v-else-if="!data.tradeCount">近 2.5 年未触发新规则买点（趋势或位置未达门槛）</p>
      <p v-else-if="!data.rows.length">暂无逐笔明细</p>
      <component v-else :is="inline ? 'table' : 'div'">
        <thead v-if="inline">
          <tr><th>触发日期</th><th>结构</th><th>环境</th><th>入场 → 退出</th><th>结果</th><th>分时</th></tr>
        </thead>
        <component :is="inline ? 'tbody' : 'div'">
          <template v-for="row in data.rows" :key="row.entryDate">
            <tr v-if="inline" class="trade" @click="toggle(row.trade)" :title="row.entryReason">
              <td><button type="button" :aria-expanded="expandedEntryDate === row.entryDate">{{ row.entryDate }}</button></td>
              <td>{{ row.setupLabel || '--' }}</td><td>{{ row.regimeLabel }}</td>
              <td>{{ row.entryPriceText }} → {{ row.exitPriceText }}</td>
              <td :class="{ up: row.returnPct > 0, down: row.returnPct < 0 }">{{ row.returnText }}</td>
              <td><button type="button" @click.stop="minute(row.trade, 'entry')">分时</button></td>
            </tr>
            <button v-else type="button" class="card" :class="{ active: activeEntryDate === row.entryDate }"
              :aria-expanded="expandedEntryDate === row.entryDate" @click="toggle(row.trade)">
              <span class="headline">
                <time>{{ row.entryDate }}</time>
                <span class="chip">{{ row.setupLabel || '--' }}</span>
                <span class="chip">{{ row.regimeLabel }}</span>
                <b :class="{ up: row.returnPct > 0, down: row.returnPct < 0 }">{{ row.returnText }}</b>
                <ChevronDown :size="14" />
              </span>
              <span>{{ row.entryPriceText }} → {{ row.exitPriceText }} · 持有 {{ row.holdingDays }} 天 · {{ row.exitNote }}</span>
            </button>
            <component :is="inline ? 'tr' : 'div'" v-if="expandedEntryDate === row.entryDate" class="bt-detail-row">
              <component :is="inline ? 'td' : 'div'" :colspan="inline ? 6 : undefined" class="rules">
                <div class="meta">
                  <span>初始止损 {{ row.initialStopText }}</span><span>期间最高 {{ row.peakReturnText }}</span>
                  <span>退出日期 {{ row.exitDate }}</span>
                </div>
                <strong>买入命中规则</strong>
                <ul><li v-for="rule in row.entryRules" :key="rule">{{ rule }}</li></ul>
                <strong>退出与过程</strong>
                <ul><li v-for="rule in row.exitRules" :key="rule">{{ rule }}</li></ul>
                <div class="actions">
                  <button type="button" @click="emit('jumpTrade', row.trade)">定位K线</button>
                  <button type="button" @click="minute(row.trade, 'entry')">入场分时</button>
                  <button type="button" @click="minute(row.trade, 'exit')">退出分时</button>
                </div>
                <footer>日线收盘口径实测 · 点「分时」可回放当日分时策略命中</footer>
              </component>
            </component>
          </template>
        </component>
      </component>
    </div>
  </section>
</template>

<style scoped>
.backtest {
  display: flex; flex-direction: column; overflow: hidden; min-height: 0; min-width: 0;
  color: var(--color-text-secondary); font-size: 12px;
}
.sidebar, .mobile { flex: 1; container-type: inline-size; }
.inline {
  max-height: min(215px, 32vh);
  margin-bottom: 4px;
  padding: 4px 8px;
  border: 1px solid var(--color-border-0);
  border-radius: 6px;
}
header, label, .headline, .actions, .meta { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
header { flex-shrink: 0; padding: 4px 0; font-size: 11px; }
label { margin-left: auto; white-space: nowrap; }
small { color: var(--color-warning); font-size: inherit; }
.metrics {
  flex-shrink: 0; display: grid; grid-template-columns: repeat(4, minmax(0, 1fr));
  background: var(--color-surface-2); border-radius: 6px; padding: 5px 0; gap: 4px 0; margin-bottom: 4px;
}
.metrics span { text-align: center; white-space: nowrap; font-size: 11px; }
.metrics b { display: block; font-size: 13px; color: var(--color-text-primary); }
@container (max-width: 330px) { .metrics { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
.bt-scroll { flex: 1 1 auto; min-height: 0; overflow-y: auto; overscroll-behavior: contain; }
button { border: 0; background: transparent; cursor: pointer; color: var(--color-accent); font: inherit; padding: 3px; }
.card {
  white-space: normal;
  display: block; width: 100%; text-align: left; box-sizing: border-box; padding: 9px 6px;
  color: inherit; border-bottom: 1px solid var(--color-border-0); overflow-wrap: anywhere;
}
.headline { margin-bottom: 5px; color: var(--color-text-primary); gap: 4px; }
.headline svg { flex-shrink: 0; transition: transform 140ms ease; }
time, b { font-family: var(--font-mono); }
.headline b { margin-left: auto; font-size: 13px; }
.chip, .meta span { padding: 2px 4px; font-size: 11px; background: var(--color-surface-2); border-radius: 4px; }
.card[aria-expanded="true"] svg { transform: rotate(180deg); }
.card.active, .card[aria-expanded="true"], .trade:hover, .card:hover { background: var(--color-accent-dim); }
table { width: 100%; border-collapse: collapse; font-size: 11px; text-align: left; }
thead th {
  position: sticky; top: 0; z-index: 2; background: var(--color-surface-1);
  padding: 4px 6px; font-weight: 500; color: var(--color-text-tertiary);
  border-bottom: 1px solid var(--color-border-0);
}
.trade { cursor: pointer; white-space: nowrap; }
.trade td { padding: 4px 6px; border-bottom: 1px solid var(--color-border-0); }
.rules { padding: 8px; line-height: 1.6; overflow-wrap: anywhere; }
.meta { margin-bottom: 6px; }
ul { margin: 2px 0 6px; padding-left: 16px; }
.actions button, header button { background: var(--color-accent-dim); border-radius: 4px; padding: 5px 7px; }
footer { margin-top: 6px; color: var(--color-text-tertiary); font-size: 10px; }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
</style>
