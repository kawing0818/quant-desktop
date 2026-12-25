<script setup lang="ts">
import { computed, ref, shallowRef, watch, onMounted, onBeforeUnmount, nextTick } from 'vue';
import {
  Search,
  ArrowDown,
  ArrowUp,
  ArrowUpDown,
  LocateFixed,
  Maximize2,
  Minimize2,
  X,
  Keyboard,
  ChevronsRight,
  RefreshCw,
} from '@lucide/vue';
import KLineChart from './KLineChart.vue';
import BacktestMinute from './BacktestMinute.vue';
import MainOverlaySwitcher from './MainOverlaySwitcher.vue';
import SubIndicatorSwitcher from './SubIndicatorSwitcher.vue';
import MinuteSettingToggle from './MinuteSettingToggle.vue';
import { useWatchlistStore } from '@/stores/watchlist';
import { useStrategyStore } from '@/stores/strategy';
import { useQuoteStore } from '@/stores/quote';
import { useSettingsStore } from '@/stores/settings';
import { formatCode, getQuotePrecision, cnCategory } from '@/utils/format';
import { formatBacktestPanelData, formatSignedPct, isStrategyEligible } from '@/utils/strategyFormat';
import type { DailyBarSelection, DailyBarItem, MainOverlayType, SubIndicatorType } from '@/types';

const props = defineProps<{ initialId: number }>();
const emit = defineEmits<{ close: [] }>();
const watchlist = useWatchlistStore();
const strategy = useStrategyStore();
const quotes = useQuoteStore();
const settings = useSettingsStore();
const search = ref<HTMLInputElement>();
const root = ref<HTMLElement>();
const pair = ref<HTMLElement>();
const chart = ref<InstanceType<typeof KLineChart>>();
const ma = ref<MainOverlayType>('MA');
const sub = ref<SubIndicatorType>('VOL');
const signals = ref(true);
const day = shallowRef<DailyBarSelection>();
const historyDays = shallowRef<DailyBarItem[] | null>(null);
const latest = ref(false);
const message = ref('');
const details = ref(true);
const replayOpen = ref(false);
type Focus = '' | 'entry' | 'exit' | 'k';
const focus = ref<Focus>('');
const selectedId = ref(props.initialId);
watch(
  () => props.initialId,
  (id) => {
    if (id !== selectedId.value) {
      selectedId.value = id;
      filterIndex.value = 0;
      selectedDate.value = '';
    }
  },
);
const selectedDate = ref('');
const query = ref('');
const filterIndex = ref(0);
const cols = [
  ['name', '标的'],
  ['count', '笔数'],
  ['win', '胜率'],
  ['avg', '单笔均收益'],
  ['ratio', '盈亏比'],
] as const;
type SortKey = (typeof cols)[number][0];
const sort = ref<SortKey>();
const order = ref(-1);
const symbols = computed(() =>
  watchlist.items
    .filter((x) => isStrategyEligible(x.code, x.market))
    .map((item) => {
      const profile = strategy.getProfile(item.code, item.market);
      const count = profile?.trade_count;
      return {
        ...item,
        profile,
        count,
        win: count ? profile?.win_rate : undefined,
        avg: count ? profile?.expectancy_pct : undefined,
        ratio: count ? profile?.profit_factor : undefined,
      };
    }),
);
const stock = computed(
  () =>
    symbols.value.find((x) => x.id === selectedId.value) ??
    symbols.value.find((x) => x.count) ??
    symbols.value[0],
);
const canOverlayMarket = computed(() =>
  Boolean(stock.value && isStrategyEligible(stock.value.code, stock.value.market)),
);
const marketModeShortLabel = computed(() =>
  settings.chartCompareMarketMode === 'weighted' ? '加权' : '领先',
);

function toggleOverlayMarket() {
  void settings.setChartOverlayMarket(!settings.chartOverlayMarket);
}

function toggleOverlayMarketMode() {
  const next = settings.chartCompareMarketMode === 'leading' ? 'weighted' : 'leading';
  void settings.setChartCompareMarketMode(next);
}
const rows = computed(() => {
  const key = sort.value;
  const q = query.value.toLowerCase().trim();
  const list = symbols.value.filter((x) => (x.name + x.code).toLowerCase().includes(q));
  if (!key) return list;
  return list.sort((a, b) => {
    if (key === 'name') return order.value * a.name.localeCompare(b.name, 'zh');
    const av = a[key],
      bv = b[key];
    if (av == null || bv == null) return Number(av == null) - Number(bv == null);
    return order.value * (av - bv);
  });
});
const precision = computed(() => (stock.value ? getQuotePrecision(stock.value.code) : 2));
const quote = computed(() => stock.value && quotes.getQuote(stock.value.code, stock.value.market));
const trades = computed(() => formatBacktestPanelData(stock.value?.profile, precision.value).rows);
const labels = computed(() => [
  '全部 ' + trades.value.length,
  '盈利 ' + trades.value.filter((x) => x.returnPct > 0).length,
  '亏损 ' + trades.value.filter((x) => x.returnPct < 0).length,
]);
const filtered = computed(() =>
  trades.value.filter(
    (x) => !filterIndex.value || (filterIndex.value === 1 ? x.returnPct > 0 : x.returnPct < 0),
  ),
);
const row = computed(
  () => filtered.value.find((x) => x.entryDate === selectedDate.value) ?? filtered.value[0],
);
const tradeKey = computed(() => [stock.value?.id, row.value?.entryDate, row.value?.exitDate].join('/'));
const emptyText = computed(() => {
  if (!stock.value) return '暂无可回测的自选股票或 ETF';
  if (!stock.value.profile)
    return strategy.loading
      ? '正在读取回测数据…'
      : strategy.analyzing
        ? '策略分析中…'
        : strategy.error || '该标的暂无回测数据';
  return trades.value.length ? '该筛选条件下暂无交易' : '回测期内没有已完成的交易';
});
function tone(v?: number) {
  return !v ? '' : v > 0 ? 'up' : 'down';
}
function reveal() {
  root.value?.querySelectorAll<HTMLElement>('.scroll .activeRow').forEach((el) => {
    const box = el.parentElement!;
    const a = el.getBoundingClientRect(),
      b = box.getBoundingClientRect();
    if (a.top < b.top) box.scrollTop += a.top - b.top;
    else if (a.bottom > b.bottom) box.scrollTop += a.bottom - b.bottom;
  });
}
function sortBy(k: SortKey) {
  if (sort.value === k && order.value === 1) sort.value = undefined;
  else {
    order.value = sort.value === k ? 1 : -1;
    sort.value = k;
  }
  nextTick(reveal);
}
function pick(id: number) {
  if (stock.value?.id === id) {
    selectedId.value = id;
    return;
  }
  selectedId.value = id;
  filterIndex.value = 0;
  selectedDate.value = '';
  nextTick(reveal);
}
function trade(date: string) {
  if (row.value?.entryDate === date) void locate();
  day.value = undefined;
  selectedDate.value = date;
  nextTick(reveal);
}
function step(direction: number, byStock: boolean) {
  if (byStock) {
    const i = rows.value.findIndex((x) => x.id === stock.value?.id);
    const x = rows.value[i < 0 ? 0 : i + direction];
    if (x) pick(x.id);
  } else {
    const x = filtered.value[filtered.value.findIndex((t) => t === row.value) + direction];
    if (x) trade(x.entryDate);
  }
}
let request = 0;
async function locate() {
  const current = row.value;
  const view = chart.value;
  if (!view || !current) return;
  const token = ++request;
  message.value = '';
  latest.value = false;
  const ok = await view.scrollToDate(current.entryDate, current.exitDate);
  if (token !== request) return;
  if (!ok) message.value = '日 K 不完整，无法定位该交易';
}
function jump() {
  request++;
  latest.value = true;
  message.value = '';
  chart.value?.scrollToLatest();
}
function position() {
  if (latest.value) jump();
  else void locate();
}
async function loadDays() {
  const key = tradeKey.value;
  const current = row.value;
  const view = chart.value;
  if (!view || !current) return;
  const selected = await view.getDailyBar(current.entryDate);
  if (key !== tradeKey.value || view !== chart.value) return;
  historyDays.value = selected?.historyDays ?? [];
}
function chartReady() {
  // 日 K 首次失败后，图内重试成功时补齐均线与交易定位。
  if (historyDays.value?.length === 0) {
    void loadDays();
    position();
  }
}
watch(
  tradeKey,
  async (_, __, cleanup) => {
    let stale = false;
    cleanup(() => {
      stale = true;
    });
    request++;
    latest.value = false;
    day.value = undefined;
    historyDays.value = null;
    message.value = '';
    await nextTick();
    if (stale) return;
    if (pair.value) pair.value.scrollTop = 0;
    reveal();
    await loadDays();
    if (!stale && !latest.value) void locate();
  },
  { immediate: true },
);
function selectDay(selection: DailyBarSelection) {
  if (!row.value) return;
  day.value = [row.value.entryDate, row.value.exitDate].includes(selection.date) ? undefined : selection;
  if (focus.value === 'k') focus.value = '';
  if (pair.value) pair.value.scrollTop = 0;
}
function expand(k: Focus) {
  focus.value = focus.value === k ? '' : k;
  nextTick(() => requestAnimationFrame(position));
}
function onKey(e: KeyboardEvent) {
  if (
    e.isComposing ||
    e.metaKey ||
    e.altKey ||
    e.ctrlKey ||
    e.defaultPrevented ||
    document.querySelector('.n-modal,[role="dialog"],.switcher-menu')
  )
    return;
  if (e.target === search.value) {
    if (e.key === 'Escape') {
      query.value = '';
      search.value?.blur();
    } else if (e.key === 'Enter' && rows.value.length) {
      pick(rows.value[0].id);
      search.value?.blur();
    } else return;
  } else if (e.key === 'Escape') {
    if (focus.value) expand('');
    else if (day.value) day.value = undefined;
    else emit('close');
  } else if (e.key === '/') search.value?.focus();
  else if ((e.key === 'Home' || e.key === 'End') && row.value) {
    if (focus.value !== 'k') focus.value = '';
    nextTick(e.key === 'End' ? jump : locate);
  } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') step(e.key === 'ArrowUp' ? -1 : 1, true);
  else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') step(e.key === 'ArrowLeft' ? -1 : 1, false);
  else return;
  e.preventDefault();
  e.stopImmediatePropagation();
}
onMounted(() => {
  window.addEventListener('keydown', onKey, true);
  root.value?.focus({ preventScroll: true });
  if (!strategy.overview && !strategy.loading) void strategy.fetchOverview();
});
onBeforeUnmount(() => {
  request++;
  window.removeEventListener('keydown', onKey, true);
});
</script>
<template>
  <main ref="root" class="desk tabular-nums" tabindex="-1" aria-label="历史回测">
    <aside class="bt-left">
      <section class="symbols">
        <header>
          <strong>历史回测</strong>
          <span class="muted">近 2.5 年</span>
          <label class="find">
            <Search :size="14" />
            <input ref="search" v-model="query" placeholder="名称 / 代码" aria-label="搜索标的" />
            <button v-if="query" aria-label="清空搜索" @click="query = ''"><X :size="13" /></button>
            <kbd v-else>/</kbd>
          </label>
        </header>
        <div class="srow headings">
          <button v-for="[k, name] in cols" :key="k" :class="{ blue: sort === k }" @click="sortBy(k)">
            {{ k === 'name' ? '自选 ' + rows.length : name }}
            <component :is="sort === k ? (order === 1 ? ArrowUp : ArrowDown) : ArrowUpDown" :size="11" />
          </button>
        </div>
        <div class="scroll">
          <button
            v-for="x in rows"
            class="srow line"
            :class="{ activeRow: stock?.id === x.id }"
            @click="pick(x.id)"
            :aria-pressed="stock?.id === x.id"
            :key="x.id"
            :title="x.name"
          >
            <span>
              <b>{{ x.name }}</b>
              <small>{{ formatCode(x.code) }}</small>
            </span>
            <span>{{ x.count ?? '—' }}</span>
            <span>{{ x.win == null ? '—' : x.win.toFixed(1) + '%' }}</span>
            <b :class="tone(x.avg)">{{ formatSignedPct(x.avg) }}</b>
            <span>{{ x.ratio?.toFixed(2) ?? '—' }}</span>
          </button>
          <div v-if="!rows.length" class="empty">
            {{ query ? '没有匹配的标的' : emptyText }}
            <button v-if="query" class="blue" @click="query = ''">清空搜索</button>
          </div>
        </div>
      </section>
      <section class="trades">
        <header>
          <strong>{{ stock?.name ?? '自选' }}</strong>
          <span class="muted">交易记录</span>
          <div class="filters">
            <button
              v-for="(label, n) in labels"
              @click="filterIndex = n"
              :aria-pressed="n === filterIndex"
              :key="n"
            >
              {{ label }}
            </button>
          </div>
        </header>
        <div class="trow headings">
          <span>入场日期</span>
          <span>形态</span>
          <span>持有</span>
          <span>净收益</span>
        </div>
        <div class="scroll">
          <button
            class="trow line"
            :title="x.entryReason"
            v-for="x in filtered"
            :key="x.entryDate"
            :class="{ activeRow: x === row }"
            @click="trade(x.entryDate)"
            :aria-pressed="x === row"
          >
            <span>{{ x.entryDate.replaceAll('-', '/') }}</span>
            <span>{{ x.setupLabel || x.entryReason }}</span>
            <span>{{ x.trade.holding_days }} 天</span>
            <b :class="tone(x.returnPct)">{{ x.returnText }}</b>
          </button>
          <div v-if="!filtered.length" class="empty">{{ emptyText }}</div>
        </div>
      </section>
    </aside>
    <section v-if="stock && row" class="detail" :class="focus ? 'focus' + focus : ''">
      <header class="summary">
        <strong>{{ stock.name }}</strong>
        <span class="muted code">{{ formatCode(stock.code) }}</span>
        <span class="setup-badge">{{ row.setupLabel || row.entryReason }} · {{ row.regimeLabel }}</span>
        <span>持有 <b>{{ row.trade.holding_days }}</b> 天</span>
        <span class="stats">
          初始止损
          <b style="color: var(--ink)">{{ row.initialStopText }}</b>
        </span>
        <span class="stats">
          最高浮盈
          <b class="up">{{ row.peakReturnText }}</b>
        </span>
        <span class="gain">
          净收益
          <b :class="tone(row.returnPct)">{{ row.returnText }}</b>
        </span>
      </header>
      <div class="daily">
        <div class="toolbar">
          <strong>日 K</strong>
          <span v-if="latest" class="muted interval">最新日 K</span>
          <span v-else class="muted interval">
            {{ row.entryDate.replaceAll('-', '/') }} – {{ row.exitDate.replaceAll('-', '/') }}
          </span>
          <MainOverlaySwitcher v-model="ma" compact />
          <i></i>
          <SubIndicatorSwitcher v-model="sub" compact />
          <button class="flag" :class="{ on: signals }" @click="signals = !signals" :aria-pressed="signals">
            买卖点
          </button>
          <div class="jump">
            <button :class="{ chosen: !latest }" title="回到选中交易的买卖区间（Home）" @click="locate">
              <LocateFixed :size="14" />
              定位交易
            </button>
            <button :class="{ chosen: latest }" title="回到最新日 K（End）" @click="jump">
              <ChevronsRight :size="15" />
              回到最新
            </button>
          </div>
          <button @click="expand('k')" title="放大或还原日 K">
            <component :is="focus === 'k' ? Minimize2 : Maximize2" :size="15" />
          </button>
        </div>
        <span v-if="message" role="status" class="warn">{{ message }}</span>
        <KLineChart
          :key="stock.id"
          ref="chart"
          :daily-count="750"
          review
          :live-quote="
            quote
              ? {
                  price: quote.price,
                  open: quote.open,
                  high: quote.high,
                  low: quote.low,
                  volume: quote.volume,
                }
              : null
          "
          :code="stock.code"
          :name="stock.name"
          :market="stock.market"
          period="daily"
          :main-overlay="ma"
          :sub-indicator="sub"
          :strategy-trades="[row.trade]"
          :show-signals="signals"
          @ready="chartReady"
          @select-day="selectDay"
        />
      </div>
      <div class="pair" ref="pair" tabindex="0" aria-label="交易分时与买卖原因">
        <BacktestMinute
          v-for="side in ['entry', 'exit'] as const"
          :key="stock.id + side"
          :side="side"
          :code="stock.code"
          :market="stock.market"
          :name="stock.name"
          :row="row"
          :precision="precision"
          :days="historyDays"
          :selected-day="side === 'entry' ? day : undefined"
          :expanded="focus === side"
          :visible="!focus || focus === side"
          v-model:details="details"
          v-model:replay-open="replayOpen"
          @reset-day="day = undefined"
          @expand="expand(side)"
        />
      </div>
    </section>
    <section v-else class="no-detail">
      <strong>{{ stock?.name }}</strong>
      <p>{{ emptyText }}</p>
      <button
        v-if="stock && !trades.length && !strategy.loading"
        class="blue"
        :disabled="strategy.analyzing"
        @click="strategy.refreshAnalysis(stock.code, stock.market)"
      >
        <RefreshCw :size="14" />
        {{ strategy.analyzing ? '分析中…' : '重新分析' }}
      </button>
    </section>
    <footer>
      <span>
        日线模拟 · T+1 · 双边成本
        {{ stock && cnCategory(stock.code) === 'ETF' ? '0.15%' : '0.30%' }}　分时仅供复盘
      </span>
      <span class="keys">
        <Keyboard :size="15" />
        ↑ ↓ 换股　← → 换交易　双击日 K 看分时　Esc 返回
      </span>
      <div class="controls">
        <span>分时</span>
        <MinuteSettingToggle kind="nearby-ma" compact />
        <MinuteSettingToggle kind="compare-avg5" compact />
        <button
          v-if="canOverlayMarket"
          type="button"
          class="overlayBtn"
          :class="{ active: settings.chartOverlayMarket }"
          :aria-pressed="settings.chartOverlayMarket"
          title="按独立振幅比例叠加当日大盘走势"
          @click="toggleOverlayMarket"
        >
          大盘线
        </button>
        <button
          v-if="canOverlayMarket && settings.chartOverlayMarket"
          type="button"
          class="overlayBtn active"
          title="点击切换上证领先 / 上证加权"
          @click="toggleOverlayMarketMode"
        >
          {{ marketModeShortLabel }}
        </button>
      </div>
    </footer>
  </main>
</template>
<style scoped>
.desk {
  --paper: var(--color-surface-0);
  --mut: var(--color-text-secondary);
  --ink: var(--color-text-primary);
  --rule: var(--color-border-0);
  --subtle: var(--color-surface-2);
  --blue: var(--color-accent);
  --selected: var(--color-accent-dim);
  --edge: 12px;
  --top: 46px;
  font: 12.5px/1.45 var(--font-sans);
  font-variant-numeric: tabular-nums;
  flex: 1;
  min-height: 0;
  display: grid;
  grid-template-columns: 356px minmax(0, 1fr);
  grid-template-rows: minmax(0, 1fr) 32px;
  color: var(--ink);
  background: var(--color-surface-0);
  outline: none;
  overflow: hidden;
}
button,
input {
  font: inherit;
  color: inherit;
  background: none;
  border: 0;
  outline-offset: -2px;
  padding: 0;
}
button {
  cursor: pointer;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  justify-content: center;
  white-space: nowrap;
}
b,
strong {
  font-weight: 600;
}
strong {
  font-size: 13.5px;
}
i {
  height: 14px;
  width: 1px;
  background: var(--rule);
}
.muted,
small,
.date,
.stats,
.gain {
  color: var(--mut);
  font-size: 11.5px;
}
.setup-badge {
  display: inline-flex;
  align-items: center;
  padding: 1px 7px;
  border-radius: 5px;
  font-size: 10.5px;
  font-weight: 600;
  line-height: 16px;
  background: var(--color-accent-dim);
  color: var(--color-accent);
}
.blue,
.activeRow span:first-child {
  color: var(--blue);
}
.up {
  color: var(--color-up);
}
.down {
  color: var(--color-down);
}
.bt-left {
  grid-row: 1;
  grid-column: 1;
  display: grid;
  grid-template-rows: 54% 46%;
  background: var(--color-surface-1);
  border-right: 1px solid var(--color-border-0);
  min-height: 0;
  overflow: hidden;
}
.symbols,
.trades {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  overflow: hidden;
  background: transparent;
}
.trades {
  border-top: 1px solid var(--color-border-0);
}
.detail {
  grid-row: 1;
  grid-column: 2;
  display: grid;
  grid-template-rows: var(--top) minmax(220px, 0.9fr) minmax(220px, 1.1fr);
  min-width: 0;
  min-height: 0;
  background: var(--color-surface-0);
}
.daily {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
  margin: 10px 12px 8px;
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
  border-radius: 10px;
  box-shadow: var(--shadow-sm);
  overflow: hidden;
}
header,
.toolbar,
footer,
.keys,
.controls,
.find,
.gain {
  display: flex;
  align-items: center;
  gap: 8px;
  white-space: nowrap;
}
header,
.toolbar,
footer {
  padding: 0 var(--edge);
}
.symbols header,
.trades header {
  flex: none;
  height: 40px;
  border-bottom: 1px solid var(--color-border-0);
}
.summary {
  flex: none;
  height: var(--top);
  padding: 0 16px;
  gap: 14px;
  background: var(--color-surface-1);
  border-bottom: 1px solid var(--color-border-0);
}
.symbols header strong {
  font-size: 13.5px;
}
.summary strong {
  font-size: 15px;
}
.find {
  margin-left: auto;
  padding: 0 8px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  height: 26px;
  border-radius: 6px;
  color: var(--mut);
  gap: 5px;
}
.find:focus-within {
  border-color: var(--blue);
}
.find input {
  width: 96px;
  min-width: 0;
  font-size: 11.5px;
  outline: 0;
  color: var(--ink);
}
.find kbd {
  font-size: 10.5px;
  padding: 0 4px;
  border-radius: 3px;
  border: 1px solid var(--rule);
}
.scroll {
  overflow: auto;
  flex: 1;
  min-height: 0;
}
.srow,
.trow {
  display: grid;
  align-items: center;
  gap: 4px;
  width: 100%;
  padding: 0 var(--edge);
  text-align: right;
  grid-template-columns: minmax(0, 1.3fr) 38px 54px 66px 46px;
}
.headings {
  background: var(--color-surface-2);
  color: var(--mut);
  height: 28px;
  font-size: 11px;
  flex: none;
  border-bottom: 1px solid var(--color-border-0);
}
.headings button {
  justify-content: flex-end;
  gap: 2px;
  height: 100%;
}
.headings button:first-child {
  justify-content: flex-start;
}
.headings button:hover {
  color: var(--blue);
}
.headings button:not(.blue) svg {
  opacity: 0.48;
}
.line {
  min-height: 44px;
  padding-top: 6px;
  padding-bottom: 6px;
  border-bottom: 1px solid var(--color-border-0);
  font-size: 12px;
  transition: background var(--transition-fast);
}
.line:hover {
  background: var(--color-bg-elevated);
}
.line.activeRow {
  box-shadow: inset 3px 0 0 var(--color-accent);
  background: var(--color-accent-dim);
}
.srow > :first-child,
.trow > :first-child {
  text-align: left;
}
.line small {
  display: block;
  font-size: 10.5px;
  line-height: 1.2;
}
.trow {
  grid-template-columns: 82px minmax(0, 1fr) 44px 64px;
}
.trow > :nth-child(2) {
  text-align: left;
  padding-left: 6px;
}
.trow.line {
  min-height: 35px;
  padding-top: 5px;
  padding-bottom: 5px;
}
.filters {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 2px;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  border-radius: 7px;
  padding: 2px;
}
.filters button {
  padding: 2px 7px;
  font-size: 11px;
  color: var(--color-text-tertiary);
  border-radius: 5px;
  transition: background var(--transition-fast), color var(--transition-fast);
}
.filters button:hover {
  color: var(--color-text-secondary);
}
.filters button[aria-pressed='true'] {
  color: var(--color-accent);
  background: var(--color-surface-1);
  box-shadow: var(--shadow-sm);
  font-weight: 600;
}
.empty {
  padding: 30px;
  text-align: center;
}
.summary .code {
  margin-left: -6px;
}
.stats b {
  margin-left: 3px;
}
.gain {
  margin-left: auto;
  gap: 6px;
}
.gain b {
  font-size: 18px;
}
.toolbar {
  height: 38px;
  flex: none;
  gap: 8px;
  border-bottom: 1px solid var(--color-border-0);
}
.flag {
  padding: 3px 8px;
  border-radius: 6px;
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--mut);
  font-size: 11.5px;
}
.flag.on {
  color: var(--blue);
  border-color: color-mix(in srgb, var(--color-accent) 40%, transparent);
  background: var(--selected);
  font-weight: 600;
}
.toolbar > button:last-child {
  width: 24px;
  height: 24px;
  border-radius: 6px;
  color: var(--mut);
}
.toolbar > button:last-child:hover {
  background: var(--color-surface-2);
}
.toolbar button:hover {
  color: var(--blue);
}
.jump {
  display: inline-flex;
  align-items: center;
  gap: 2px;
  margin-left: auto;
  flex: none;
  background: var(--color-surface-2);
  border: 1px solid var(--color-border-0);
  padding: 2px;
  border-radius: 7px;
}
.jump button {
  color: var(--color-text-tertiary);
  font-size: 11.5px;
  padding: 2px 8px;
  line-height: 1.45;
  border-radius: 5px;
  transition: background var(--transition-fast), color var(--transition-fast);
}
.jump button.chosen {
  color: var(--color-accent);
  box-shadow: var(--shadow-sm);
  background: var(--color-surface-1);
  font-weight: 600;
}
.jump button:hover {
  color: var(--color-accent);
}

.no-detail {
  grid-row: 1;
  grid-column: 2;
  background: var(--color-surface-0);
  text-align: center;
  align-content: center;
  color: var(--mut);
  padding: 20px;
}
.summary > span:nth-child(4),
.summary strong,
.trades strong,
.line span,
.line span b {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.line span b {
  display: block;
}
.summary > span:not(:nth-child(4)) {
  flex: none;
}
.warn {
  color: var(--color-warning);
  padding: 4px var(--edge) 0;
}
.kline-chart {
  margin: 4px 8px 6px;
}
/* 两侧共享四行高度与滚动位置，图内不再嵌套独立滚动区。 */
.pair {
  container-type: inline-size;
  display: grid;
  min-height: 0;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  grid-template-rows: auto minmax(210px, 1fr) auto auto;
  column-gap: 10px;
  row-gap: 0;
  padding: 0 12px 10px;
  overflow: auto;
  overscroll-behavior: contain;
}
.pair:focus-visible {
  outline: 1px solid var(--blue);
  outline-offset: -1px;
}
:is(.scroll, .pair)::-webkit-scrollbar {
  width: 6px;
  height: 6px;
}
:is(.scroll, .pair)::-webkit-scrollbar-button {
  display: none;
  width: 0;
  height: 0;
}
:is(.scroll, .pair)::-webkit-scrollbar-track {
  background: transparent;
}
:is(.scroll, .pair)::-webkit-scrollbar-thumb {
  background: color-mix(in srgb, var(--mut) 28%, transparent);
  border-radius: 8px;
}
:is(.scroll, .pair):hover::-webkit-scrollbar-thumb {
  background: color-mix(in srgb, var(--mut) 52%, transparent);
}
.focusk .pair,
.focusentry .daily,
.focusexit .daily,
.focusentry .pair > :last-child,
.focusexit .pair > :first-child {
  display: none;
}
.detail:is(.focusk, .focusentry, .focusexit) {
  grid-template-rows: var(--top) minmax(0, 1fr);
}
:is(.focusentry, .focusexit) .pair {
  grid-template-columns: 1fr;
  padding-top: 10px;
}
footer {
  grid-row: 2;
  grid-column: 1 / -1;
  border-top: 1px solid var(--color-border-0);
  color: var(--color-text-tertiary);
  font-size: 11px;
  gap: 14px;
  padding: 0 14px;
  background: var(--color-surface-1);
}
.keys {
  margin-left: auto;
  gap: 6px;
}
.controls {
  margin-left: auto;
  gap: 7px;
}
.overlayBtn {
  padding: 2px 7px;
  border: 1px solid var(--rule);
  border-radius: 4px;
  color: var(--mut);
}
.overlayBtn.active {
  border-color: rgba(251, 146, 60, 0.45);
  color: #fb923c;
  background: rgba(251, 146, 60, 0.12);
}
@media (max-width: 1280px) {
  .summary {
    gap: 10px;
  }
  .summary .code {
    margin-left: -4px;
  }
  .filters button {
    padding: 2px 6px;
  }
  .toolbar {
    gap: 6px;
  }
  .interval {
    display: none;
  }
}
@media (max-width: 1180px) {
  .stats,
  .jump svg,
  .keys {
    display: none;
  }
  .desk {
    grid-template-columns: 300px minmax(0, 1fr);
    --edge: 9px;
  }
  .jump button {
    padding: 2px 6px;
  }
  .find input {
    width: 68px;
  }
  .srow {
    grid-template-columns: minmax(0, 1.3fr) 32px 46px 56px 40px;
  }
  .trow {
    grid-template-columns: 72px minmax(0, 1fr) 38px 56px;
  }
}
@media (max-height: 830px) {
  .desk {
    --top: 42px;
  }
  .toolbar {
    height: 34px;
  }
  .detail {
    grid-template-rows: var(--top) minmax(200px, 0.8fr) minmax(0, 1.2fr);
  }
  .pair {
    grid-template-rows: auto minmax(195px, 1fr) auto auto;
  }
}
@media (max-width: 970px) {
  .desk {
    --top: 42px;
    grid-template-columns: 1fr;
    grid-template-rows: clamp(200px, 27vh, 295px) minmax(720px, 1fr) 32px;
    overflow: auto;
  }
  .bt-left {
    grid-row: 1;
    grid-column: 1;
    grid-template-rows: 1fr;
    grid-template-columns: 52% 48%;
    border-right: 0;
    border-bottom: 1px solid var(--color-border-0);
  }
  .trades {
    border-top: 0;
    border-left: 1px solid var(--color-border-0);
  }
  .detail,
  .no-detail {
    grid-row: 2;
    grid-column: 1;
  }
  footer {
    grid-row: 3;
    grid-column: 1;
  }
  .trades .muted {
    display: none;
  }
  .gain b {
    font-size: 16px;
  }
}
@media (max-width: 685px) {
  .desk {
    grid-template-columns: 1fr;
    grid-template-rows: 380px 800px 36px;
  }
  .bt-left {
    grid-template-columns: 1fr;
    grid-template-rows: 200px 180px;
  }
  .trades {
    border-left: 0;
    border-top: 1px solid var(--color-border-0);
  }
  .pair {
    grid-template-columns: repeat(2, minmax(300px, 1fr));
  }
  .toolbar {
    height: auto;
    flex-wrap: wrap;
    padding-top: 4px;
    padding-bottom: 4px;
  }
  .summary .code,
  .controls > span,
  footer > span {
    display: none;
  }
  .toolbar i {
    display: none;
  }
}
</style>
