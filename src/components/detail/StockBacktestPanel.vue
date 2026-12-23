<script setup lang="ts">
import { computed } from 'vue';
import { NSwitch } from 'naive-ui';
import type { StockStrategyProfile, StrategyTradeRecord } from '@/types';
import { formatBacktestPanelData } from '@/utils/strategyFormat';

const props = defineProps<{
  profile: StockStrategyProfile | null;
  precision: number;
}>();
const showSignals = defineModel<boolean>('showSignals', { required: true });
const emit = defineEmits<{
  jumpTrade: [trade: StrategyTradeRecord];
  viewMinute: [date: string];
}>();
const data = computed(() => formatBacktestPanelData(props.profile, props.precision));
</script>

<template>
  <section class="backtest tabular-nums" aria-label="个股历史回测">
    <header>
      <span>近 2.5 年新规则历史实测（日线收盘口径 · 含 T+1 与成本）</span>
      <small v-if="profile && data.sampleLow">样本偏少 · 仅供参考</small>
      <label>K线标历史买卖点 <NSwitch v-model:value="showSignals" size="small" aria-label="K线标历史买卖点" /></label>
    </header>
    <p v-if="!profile">暂无回测明细</p>
    <p v-else-if="!data.tradeCount">近 2.5 年该标的未触发新规则买点（趋势或位置未达门槛）</p>
    <template v-else>
      <div class="metrics">
        <span>触发次数 <b>{{ data.tradeCount }}</b></span>
        <span>历史胜率 <b>{{ data.winRateText }}</b></span>
        <span>盈亏比 <b>{{ data.profitFactorText }}</b></span>
        <span>单笔均收益 <b :class="data.avgReturnTone">{{ data.avgReturnText }}</b></span>
      </div>
      <table v-if="data.rows.length">
        <thead>
          <tr><th>触发日期</th><th>结构</th><th>环境</th><th>入场 → 退出</th><th>结果</th><th>分时</th></tr>
        </thead>
        <tbody>
          <tr v-for="row in data.rows" :key="row.entryDate"
            :title="row.exitDate + ' 退出 · 持有 ' + row.holdingDays + ' 天 · ' + row.exitNote"
            @click="emit('jumpTrade', row.trade)">
            <td><button :aria-label="'定位交易 ' + row.entryDate">{{ row.entryDate }}</button></td>
            <td>{{ row.setupLabel || '--' }}</td>
            <td>{{ row.regimeLabel }}</td>
            <td>{{ row.entryPriceText }} → {{ row.exitPriceText }}</td>
            <td :class="{ up: row.returnPct > 0, down: row.returnPct < 0 }">{{ row.returnText }}</td>
            <td><button class="minute" :aria-label="row.entryDate + ' 分时'"
              @click.stop="emit('viewMinute', row.entryDate)">分时</button></td>
          </tr>
        </tbody>
      </table>
      <p v-else>暂无逐笔明细</p>
    </template>
  </section>
</template>

<style scoped>
.backtest {
  max-height: min(185px, 25vh);
  overflow: auto;
  overscroll-behavior: contain;
  padding: 4px 8px;
  margin-bottom: 4px;
  border: 1px solid var(--color-border);
  border-radius: 6px;
  color: var(--color-text-secondary);
  font-size: 12px;
}
header, label, .metrics { display: flex; gap: 6px; align-items: center; }
header { flex-wrap: wrap; font-size: 11px; }
label { margin-left: auto; white-space: nowrap; }
small { color: var(--color-warning); font-size: inherit; }
.metrics { margin: 5px 0; }
.metrics span {
  flex: 1;
  padding: 4px 6px;
  background: var(--color-surface-2);
  border-radius: 4px;
}
b { margin-left: 4px; color: var(--color-text-primary); }
.up { color: var(--color-up); }
.down { color: var(--color-down); }
table { width: 100%; text-align: left; border-collapse: collapse; white-space: nowrap; }
th, td { padding: 3px 6px; border-bottom: 1px solid var(--color-border); }
th { font-weight: 500; color: var(--color-text-tertiary); }
tbody tr { cursor: pointer; }
tbody tr:hover { background: var(--color-accent-dim); }
button { border: 0; padding: 0; background: transparent; color: inherit; cursor: pointer; }
.minute, button:hover { color: var(--color-accent); }
p { margin: 10px; text-align: center; }
</style>
