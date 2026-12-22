<script setup lang="ts">
import type { StrategyEvalResult, StrategyId } from '@/types';
import { formatProfitFactor, formatSignedPct, pctToneClass } from '@/utils/strategyFormat';

withDefaults(
  defineProps<{
    strategies: readonly StrategyEvalResult[];
    bestStrategy: StrategyId;
    activeStrategy?: StrategyId | null;
    density?: 'desktop' | 'mobile';
  }>(),
  {
    activeStrategy: null,
    density: 'desktop',
  },
);

const emit = defineEmits<{
  select: [id: StrategyId];
}>();
</script>

<template>
  <table class="strategy-cmp-table tabular-nums" :class="`density-${density}`">
    <thead>
      <tr>
        <th>策略</th>
        <th class="num">笔数</th>
        <th class="num">{{ density === 'mobile' ? '胜率' : '2.5年胜率' }}</th>
        <th v-if="density === 'desktop'" class="num">收缩</th>
        <th class="num">样本外</th>
        <th class="num">盈亏比</th>
        <th v-if="density === 'desktop'" class="num">期望</th>
        <th class="num">累计</th>
        <th v-if="density === 'desktop'" class="num">回撤</th>
      </tr>
    </thead>
    <tbody>
      <tr
        v-for="cand in strategies"
        :key="cand.strategy"
        :class="{ viewing: cand.strategy === activeStrategy }"
        :title="density === 'desktop' ? '点击切换查看该策略的逐笔模拟交易及日 K 买卖点' : undefined"
        @click="emit('select', cand.strategy)"
      >
        <td>
          {{ cand.strategy_name }}
          <span v-if="cand.strategy === bestStrategy" class="cmp-best-tag">首选</span>
          <span
            v-else-if="density === 'desktop' && cand.strategy === activeStrategy"
            class="cmp-viewing-tag"
          >
            查看中
          </span>
        </td>
        <td class="num">{{ cand.trade_count }}</td>
        <td class="num">
          {{ cand.trade_count > 0 ? `${cand.win_rate.toFixed(density === 'mobile' ? 0 : 1)}%` : '--' }}
        </td>
        <td v-if="density === 'desktop'" class="num" :title="cand.eval_days ? `评估 ${cand.eval_days} 日（经验贝叶斯收缩）` : '经验贝叶斯收缩胜率'">
          {{ cand.trade_count > 0 && cand.shrunk_win_rate != null ? `${cand.shrunk_win_rate.toFixed(1)}%` : '--' }}
        </td>
        <td class="num">
          <template v-if="cand.oos_trade_count > 0">
            {{ cand.oos_win_rate.toFixed(0) }}%{{ density === 'desktop' ? ` (${cand.oos_trade_count})` : '' }}
          </template>
          <template v-else>--</template>
        </td>
        <td class="num">{{ cand.trade_count > 0 ? formatProfitFactor(cand.profit_factor) : '--' }}</td>
        <td v-if="density === 'desktop'" class="num" :class="cand.trade_count > 0 ? pctToneClass(cand.expectancy_pct) : ''">
          {{ cand.trade_count > 0 ? formatSignedPct(cand.expectancy_pct, 1) : '--' }}
        </td>
        <td class="num" :class="cand.trade_count > 0 ? pctToneClass(cand.total_return_pct) : ''">
          {{ cand.trade_count > 0 ? formatSignedPct(cand.total_return_pct, 1) : '--' }}
        </td>
        <td v-if="density === 'desktop'" class="num down">
          {{ cand.max_drawdown_pct > 0 ? `-${cand.max_drawdown_pct.toFixed(1)}%` : '0%' }}
        </td>
      </tr>
    </tbody>
  </table>
</template>

<style scoped>
.strategy-cmp-table {
  --cmp-pad: 4px 6px;
  --cmp-head-bg: var(--color-surface-1);
  --cmp-table-bg: var(--color-surface-0);
  width: 100%;
  border-collapse: collapse;
  font-size: 11px;
  background: var(--cmp-table-bg);
}

.strategy-cmp-table.density-mobile {
  --cmp-pad: 5px 4px;
  --cmp-head-bg: transparent;
  --cmp-table-bg: transparent;
}

.strategy-cmp-table th {
  position: sticky;
  top: 0;
  z-index: 1;
  padding: var(--cmp-pad);
  text-align: left;
  font-weight: var(--font-weight-medium);
  font-size: 10.5px;
  color: var(--color-text-tertiary);
  background: var(--cmp-head-bg);
  border-bottom: 1px solid var(--color-border-0);
  white-space: nowrap;
}

.strategy-cmp-table td {
  padding: var(--cmp-pad);
  border-bottom: 1px solid var(--color-border-0);
  color: var(--color-text-primary);
  white-space: nowrap;
}

.strategy-cmp-table th.num,
.strategy-cmp-table td.num {
  text-align: right;
  font-family: var(--font-mono);
}

.strategy-cmp-table tbody tr {
  cursor: pointer;
  transition: background var(--transition-fast);
}

.strategy-cmp-table tbody tr:hover td {
  background: var(--color-surface-1);
}

.strategy-cmp-table tbody tr.viewing td {
  background: var(--color-accent-dim);
}

.density-desktop tbody tr.viewing td:first-child {
  box-shadow: inset 2px 0 0 var(--color-accent);
}

.cmp-best-tag {
  margin-left: 4px;
  padding: 0 4px;
  border-radius: 3px;
  background: var(--color-accent);
  color: #fff;
  font-size: 9.5px;
}

.cmp-viewing-tag {
  margin-left: 4px;
  padding: 0 4px;
  border-radius: 3px;
  border: 1px solid var(--color-accent);
  color: var(--color-accent);
  font-size: 9.5px;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }
</style>
