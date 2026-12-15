<script setup lang="ts">
import { computed, onMounted, onUnmounted } from 'vue';
import { useMarketStore } from '@/stores/market';
import { formatAmount, formatTurnoverDelta } from '@/utils/format';
import { ChevronDown } from '@lucide/vue';
import MarketOverviewSectors from './MarketOverviewSectors.vue';

const market = useMarketStore();

const turnoverText = computed(() => formatAmount(market.overview?.turnover));
/** 较昨日同期的增量：后端拿不到（盘前 / 休市 / 接口异常）时是 null，整块隐藏 */
const turnoverDelta = computed(() => market.overview?.turnover_delta ?? null);
const turnoverDeltaText = computed(() => formatTurnoverDelta(turnoverDelta.value));
/** 盘中预计全天成交额：盘前 / 15:00 收盘后 / 休市 / 接口异常时是 null，整块隐藏 */
const estimatedTurnover = computed(() => market.overview?.estimated_turnover ?? null);
const estimatedTurnoverText = computed(() =>
  estimatedTurnover.value != null && estimatedTurnover.value > 0
    ? formatAmount(estimatedTurnover.value, '')
    : '',
);
const up = computed(() => market.overview?.up ?? 0);
const down = computed(() => market.overview?.down ?? 0);
const flat = computed(() => market.overview?.flat ?? 0);
const breadthAvailable = computed(() => up.value + down.value + flat.value > 0);

function toggleExpand() {
  market.setExpanded(!market.expanded);
}

onMounted(() => {
  // 无论展开与否都要轮询:折叠时标题栏的成交额/涨跌家数依赖它。
  // startRefresh 内部会先立即拉一次,再按后端 market_clock 的时段间隔排期。
  void market.startRefresh();
});

onUnmounted(() => {
  market.stopRefresh();
});
</script>

<template>
  <section class="market-overview" aria-label="市场概览">
    <!-- 收起态/标题栏 —— 始终显示 -->
    <button
      class="overview-header"
      type="button"
      :aria-expanded="market.expanded"
      @click="toggleExpand"
    >
      <span class="header-title">
        <ChevronDown
          class="chevron"
          :class="{ 'chevron-expanded': market.expanded }"
          :size="10"
          aria-hidden="true"
        />
        市场概览
      </span>

      <span class="header-right">
        <span class="turnover">
          <span class="turnover-label">两市成交额</span>
          <span class="turnover-value tabular-nums">{{ turnoverText }}</span>
          <!-- 较昨日同一时点：正=放量、负=缩量。颜色取涨跌令牌（--color-up /
               --color-down），于是跟着「红涨绿跌 / 红跌绿涨」设置自动翻转 -->
          <span v-if="turnoverDelta !== null" class="turnover-delta">
            <span class="turnover-delta-label">较昨同期</span>
            <span
              class="turnover-delta-value tabular-nums"
              :class="{ 'is-up': turnoverDelta > 0, 'is-down': turnoverDelta < 0 }"
            >{{ turnoverDeltaText }}</span>
          </span>
          <!-- 盘中按近 4 个交易日同分钟累计占比推算的全天预计成交额 -->
          <span
            v-if="estimatedTurnoverText"
            class="turnover-estimated"
            title="按近 4 个交易日同分钟累计成交占比推算的全天预计成交额"
          >
            <span class="turnover-estimated-label">预计成交额</span>
            <span class="turnover-estimated-value tabular-nums">{{ estimatedTurnoverText }}</span>
          </span>
        </span>

        <span v-if="breadthAvailable" class="breadth">
          <span class="breadth-counts tabular-nums">
            <span class="up">涨 {{ up }}</span>
            <span class="flat">平 {{ flat }}</span>
            <span class="down">跌 {{ down }}</span>
          </span>
          <span
            class="breadth-bar"
            role="img"
            :aria-label="`上涨${up}家，下跌${down}家，平盘${flat}家`"
          >
            <span class="bar-up" :style="{ flex: up }"></span>
            <span class="bar-flat" :style="{ flex: flat }"></span>
            <span class="bar-down" :style="{ flex: down }"></span>
          </span>
        </span>
        <span v-else class="breadth-missing tabular-nums">--</span>
      </span>
    </button>

    <!-- 展开态 body -->
    <div v-if="market.expanded" class="overview-body">
      <MarketOverviewSectors />
    </div>
  </section>
</template>

<style scoped>
.market-overview {
  flex-shrink: 0;
  border-bottom: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
}

/* ── 标题栏 ── */
.overview-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-4);
  width: 100%;
  padding: var(--space-2) var(--space-4);
  background: none;
  border: none;
  cursor: pointer;
  font-family: var(--font-sans);
  color: var(--color-text-primary);
  transition: background var(--transition-fast);
}
.overview-header:hover {
  background: var(--color-bg-elevated);
}
.overview-header:focus-visible {
  outline: 2px solid var(--color-accent);
  outline-offset: -2px;
}

.header-title {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--text-sm);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  flex-shrink: 0;
}
/* 折叠 ▶ / 展开 ▼ —— 常见展开指示方向。原先基础态是 ▼、展开转 90° 成 ◀,
   两个方向都不符合习惯,默认折叠后尤其容易误读。 */
.chevron {
  color: var(--color-text-tertiary);
  transition: transform var(--transition-fast);
  transform: rotate(-90deg);
}
.chevron-expanded {
  transform: rotate(0deg);
}

.header-right {
  display: inline-flex;
  align-items: center;
  gap: var(--space-5);
  flex-shrink: 0;
}

/* 成交额 —— 视觉重心 */
.turnover {
  display: inline-flex;
  align-items: baseline;
  gap: var(--space-2);
}
.turnover-label {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}
.turnover-value {
  font-size: var(--text-md);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

/* 较昨日同期 —— 与成交额同排但降一级：主数字仍是成交额本身。
   颜色只落在数字上，且取涨跌令牌：放量用「涨」色、缩量用「跌」色，
   设置里切「红涨绿跌 / 红跌绿涨」时这里跟着翻，不另立一套语义。
   符号仍留在文字里 —— 颜色不是唯一信号（色觉障碍、红绿色弱都读不出）。 */
.turnover-delta {
  display: inline-flex;
  align-items: baseline;
  gap: var(--space-1);
  font-size: var(--text-xs);
  white-space: nowrap;
}
.turnover-delta-label {
  color: var(--color-text-tertiary);
}
.turnover-delta-value {
  color: var(--color-text-secondary);
}
.turnover-delta-value.is-up {
  color: var(--color-up);
}
.turnover-delta-value.is-down {
  color: var(--color-down);
}

/* 预计全天成交额 —— 与「较昨同期」同级，只在盘中（含午休）显示 */
.turnover-estimated {
  display: inline-flex;
  align-items: baseline;
  gap: var(--space-1);
  margin-left: var(--space-1);
  font-size: var(--text-xs);
  white-space: nowrap;
}
.turnover-estimated-label {
  color: var(--color-text-tertiary);
}
.turnover-estimated-value {
  color: var(--color-text-secondary);
  font-weight: var(--font-weight-medium);
}

/* 涨跌分布条 */
.breadth {
  display: inline-flex;
  align-items: center;
  gap: var(--space-3);
}
.breadth-counts {
  display: inline-flex;
  gap: var(--space-2);
  font-size: var(--text-xs);
  white-space: nowrap;
}
.breadth-bar {
  display: flex;
  width: 150px;
  height: 6px;
  border-radius: var(--radius-full);
  overflow: hidden;
  background: var(--color-surface-2);
}
.bar-up { background: var(--color-up); }
.bar-flat { background: var(--color-text-tertiary); }
.bar-down { background: var(--color-down); }

.breadth-missing {
  font-size: var(--text-xs);
  color: var(--color-text-tertiary);
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }
.flat { color: var(--color-text-tertiary); }

/* ── 展开体 ── */
.overview-body {
  padding: var(--space-2) var(--space-4);
}
</style>
