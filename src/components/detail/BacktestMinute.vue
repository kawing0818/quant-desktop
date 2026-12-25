<script setup lang="ts">
import { computed } from 'vue';
import { ChevronDown, ChevronUp, Maximize2, Minimize2 } from '@lucide/vue';
import type { DailyBarItem, DailyBarSelection } from '@/types';
import { useHistoricalMinute, formatSourceBadge } from '@/composables/useHistoricalMinute';
import { useMarketRhythmOverlay } from '@/composables/useMarketRhythmOverlay';
import { evaluateHistoricalIntradayReplay, matchTradeDay } from '@/utils/intradayReplay';
import { formatSignedPct, type formatBacktestPanelData } from '@/utils/strategyFormat';
import MinuteChart from './MinuteChart.vue';

const props = defineProps<{
  code: string;
  market: string;
  name: string;
  precision: number;
  side: 'entry' | 'exit';
  row: ReturnType<typeof formatBacktestPanelData>['rows'][number];
  days: DailyBarItem[] | null;
  selectedDay?: DailyBarSelection;
  expanded: boolean;
  visible: boolean;
}>();
const emit = defineEmits<{ expand: []; resetDay: [] }>();
const details = defineModel<boolean>('details', { required: true });
const replayOpen = defineModel<boolean>('replayOpen', { required: true });
const entry = computed(() => props.side === 'entry');
const tradeDate = computed(() => (entry.value ? props.row.entryDate : props.row.exitDate));
const price = computed(() => (entry.value ? props.row.entryPriceText : props.row.exitPriceText));
const date = computed(() => props.selectedDay?.date ?? tradeDate.value);
const history = computed(() => props.selectedDay?.historyDays ?? props.days ?? []);
const bar = computed(() => props.selectedDay ?? history.value.find((d) => d.date === date.value));
const { data, loading, error, prevClose, dailyBars, retry } = useHistoricalMinute(
  props,
  computed(() => (props.days === null && !props.selectedDay ? undefined : date.value)),
  history,
);
const { intradayBenchmarks } = useMarketRhythmOverlay({
  code: computed(() => props.code),
  market: computed(() => props.market),
  enabled: computed(() => props.visible),
  isMinute: true,
  date,
});
const change = computed(() =>
  prevClose.value && bar.value ? (bar.value.close / prevClose.value - 1) * 100 : undefined,
);
const replay = computed(
  () =>
    data.value &&
    evaluateHistoricalIntradayReplay({
      data: data.value,
      date: date.value,
      precision: props.precision,
      tradeContext: matchTradeDay({ trade: props.row.trade, focusSide: props.side }, date.value),
    }),
);
const notes = computed(() => {
  const result = replay.value;
  if (!result) return [];
  const shown = result.badges.slice(0, 2).map((b) => b.text);
  return result.details.filter((line) => !shown.includes(line));
});
</script>
<template>
  <section class="leg">
    <header>
      <b class="badge">{{ selectedDay ? 'K' : entry ? 'B' : 'S' }}</b>
      <strong>{{ selectedDay ? '当日分时' : entry ? '入场分时' : '退出分时' }}</strong>
      <span class="date">{{ date.replaceAll('-', '/') }}</span>
      <b class="price">{{ selectedDay ? selectedDay.close.toFixed(precision) : price }}</b>
      <span
        v-if="change != null"
        class="delta"
        :class="{ up: change > 0, down: change < 0 }"
        title="当日收盘涨跌幅"
      >
        {{ formatSignedPct(change) }}
      </span>
      <button v-if="selectedDay" class="blue" @click="emit('resetDay')">回入场日</button>
      <button class="zoom" @click="emit('expand')" :title="expanded ? '还原布局' : '放大分时'">
        <component :is="expanded ? Minimize2 : Maximize2" :size="14" />
      </button>
    </header>
    <div class="stage">
      <MinuteChart
        v-if="visible && data?.bars.length"
        :key="date"
        :name="name"
        :code="code"
        :market="market"
        :prev-close="prevClose"
        :historical-bars="data.bars"
        :historical-daily-bars="dailyBars"
        :volume-compare="data.volume_compare ?? null"
        :overlay-benchmarks="intradayBenchmarks"
      />
      <div v-else-if="visible" class="state">
        <template v-if="loading || days === null">加载历史分时…</template>
        <template v-else>
          {{ error || '该交易日暂无分时数据' }}
          <button class="blue" @click="retry">重试</button>
        </template>
      </div>
    </div>
    <div class="replay">
      <template v-if="replay && data">
        <button
          class="replayToggle"
          :aria-expanded="replayOpen"
          @click="replayOpen = !replayOpen"
          :title="formatSourceBadge(data).text + ' · ' + replay.scopeNote"
        >
          <strong>{{ replay.isApproximate ? data.interval_minutes + '分钟近似' : '分时复盘' }}</strong>
          <span class="findings">
            <span v-for="b in replay.badges.slice(0, 2)" :key="b.text" :class="b.tone">{{ b.text }}</span>
          </span>
          <span class="switchReplay">
            {{ replayOpen ? '收起' : '明细' }}
            <component :is="replayOpen ? ChevronUp : ChevronDown" :size="13" />
          </span>
        </button>
        <div v-if="replayOpen" class="notes">
          <div v-for="line in notes" :key="line">{{ line }}</div>
          <small>{{ formatSourceBadge(data).text }} · {{ replay.scopeNote }}</small>
        </div>
      </template>
    </div>
    <div class="rules">
      <button
        class="ruleHead"
        :aria-expanded="details"
        @click="details = !details"
        title="同时展开或收起日线买卖原因"
      >
        <strong>{{ entry ? '日线买入原因' : '日线卖出原因' }}</strong>
        <span class="decision" :title="entry ? row.entryReason : row.exitNote">
          {{ entry ? row.setupLabel || row.entryReason : row.exitNote }}
        </span>
        <span class="fill">{{ tradeDate.slice(5).replace('-', '/') }} · {{ price }}</span>
        <component :is="details ? ChevronDown : ChevronUp" :size="14" />
      </button>
      <ul v-if="details" class="facts">
        <li v-for="(rule, i) in entry ? row.entryRules : row.exitRules" :key="i">{{ rule }}</li>
      </ul>
    </div>
  </section>
</template>
<style scoped>
.leg {
  display: grid;
  grid-row: 1/-1;
  grid-template-rows: subgrid;
  min-width: 0;
  min-height: 0;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 10px;
  box-shadow: var(--shadow-sm);
  overflow: hidden;
}
header,
button,
.switchReplay {
  display: flex;
  align-items: center;
  gap: 7px;
  white-space: nowrap;
}
header {
  padding: 0 var(--edge);
  min-height: 38px;
}
strong {
  font-weight: 600;
  font-size: 13px;
}
button {
  padding: 0;
  font: inherit;
  background: none;
  border: 0;
  cursor: pointer;
  color: inherit;
}
.badge {
  display: inline-block;
  width: 17px;
  line-height: 17px;
  border-radius: 4px;
  text-align: center;
  color: white;
  background: var(--color-up);
  font-size: 11px;
}
.leg + .leg .badge {
  background: var(--color-down);
}
.price {
  font-size: 14px;
}
.date,
small,
.fill,
.state {
  color: var(--mut);
}
.blue,
.switchReplay,
button:hover strong,
.zoom:hover {
  color: var(--blue);
}
.delta,
.date,
.blue,
.replay,
.rules {
  font-size: 12px;
}
.up,
.decision {
  color: var(--color-up);
}
.down,
.leg + .leg .decision {
  color: var(--color-down);
}
.zoom {
  margin-left: auto;
  padding: 4px;
  color: var(--mut);
}
.stage {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  margin: 0 10px 6px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  border-radius: 7px;
  overflow: hidden;
}
.state {
  margin: auto;
  text-align: center;
  overflow-wrap: anywhere;
  padding: 12px;
}
.state button {
  display: inline;
}
.rules,
.replay {
  margin: 0 var(--edge);
  border-top: 1px solid var(--rule);
}
.replay:empty {
  border: 0;
}
.ruleHead,
.replayToggle {
  width: 100%;
  min-height: 33px;
  padding: 5px 0;
  text-align: left;
}
.findings {
  display: flex;
  flex-wrap: wrap;
  gap: 1px 12px;
  color: var(--mut);
  white-space: normal;
}
.findings span:first-child {
  color: var(--ink);
}
.findings .good:first-child {
  color: var(--blue);
}
.findings .risk,
.findings .warn:first-child {
  color: var(--color-warning);
}
.switchReplay,
.fill {
  margin-left: auto;
  gap: 3px;
}
.notes,
.facts {
  line-height: 1.65;
  padding: 0 0 9px;
  margin: 0;
  overflow-wrap: anywhere;
}
.facts {
  padding-left: 15px;
}
.facts li::marker {
  color: var(--mut);
}
.decision {
  overflow: hidden;
  text-overflow: ellipsis;
}
@container (max-width: 842px) {
  .delta {
    display: none;
  }
  .findings {
    flex-direction: column;
  }
  .date {
    font-size: 11px;
  }
  .price {
    font-size: 12px;
  }
}
@container (max-width: 670px) {
  header,
  .ruleHead,
  .replayToggle {
    gap: 4px;
  }
  .price:has(+ .delta + .blue) {
    display: none;
  }
  strong {
    font-size: 12px;
  }
}
@container (min-width: 1080px) {
  .rules,
  .replay,
  .date {
    font-size: 13px;
  }
  strong {
    font-size: 14px;
  }
}
</style>
