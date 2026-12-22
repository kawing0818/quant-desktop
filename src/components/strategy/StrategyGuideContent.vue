<script setup lang="ts">
import { ref, watch } from 'vue';
import type { StrategyId } from '@/types';
import { STRATEGY_ENGINE_DOCS, STRATEGY_LOGIC_DOCS } from '@/utils/strategyFormat';

const props = withDefaults(
  defineProps<{
    focusStrategy?: StrategyId | null;
    density?: 'desktop' | 'mobile';
    open?: boolean;
  }>(),
  {
    focusStrategy: null,
    density: 'desktop',
    open: true,
  },
);

const activeTab = ref<'strategies' | 'engine'>('strategies');

watch(
  () => [props.open, props.focusStrategy] as const,
  ([visible, focus]) => {
    if (visible && focus) activeTab.value = 'strategies';
  },
);
</script>

<template>
  <div class="sg-root" :class="`density-${density}`">
    <div class="sg-tabs" role="tablist">
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'strategies'"
        class="sg-tab"
        :class="{ active: activeTab === 'strategies' }"
        @click="activeTab = 'strategies'"
      >
        4 套波段策略规则
      </button>
      <button
        type="button"
        role="tab"
        :aria-selected="activeTab === 'engine'"
        class="sg-tab"
        :class="{ active: activeTab === 'engine' }"
        @click="activeTab = 'engine'"
      >
        回测口径 · 置信度 · 盘中实时风控
      </button>
    </div>

    <div class="sg-body">
      <template v-if="activeTab === 'strategies'">
        <p class="sg-lead">
          所有策略均采用低自由度规则（无参数暴力拟合），指标计算严格仅读取当日及历史数据（零未来函数），每只 A 股及场内 ETF 独立回测近 2.5 年（约 750 根日 K）并结合经验贝叶斯收缩与强弱/行业共振评分，自动挑选符合当前偏好（均衡 / 偏高胜率 / 偏高盈亏比）的首选策略。
        </p>

        <div class="sg-cards">
          <article
            v-for="doc in STRATEGY_LOGIC_DOCS"
            :key="doc.id"
            class="sg-card"
            :class="{ highlighted: focusStrategy === doc.id }"
          >
            <header class="doc-head">
              <div class="doc-title-row">
                <h3 class="doc-name">{{ doc.name }}</h3>
                <span class="doc-tag">{{ doc.tag }}</span>
                <span v-if="focusStrategy === doc.id" class="doc-current">当前查看</span>
              </div>
              <span class="doc-holding">{{ doc.holding }}</span>
            </header>
            <p class="doc-scene">{{ doc.scene }}</p>
            <dl class="doc-rules">
              <div class="rule-row">
                <dt>{{ density === 'mobile' ? '前提' : '环境前提' }}</dt>
                <dd>{{ doc.premise }}</dd>
              </div>
              <div class="rule-row">
                <dt class="buy-dt">{{ density === 'mobile' ? '买点' : '买点触发' }}</dt>
                <dd>{{ doc.entry }}</dd>
              </div>
              <div class="rule-row">
                <dt class="watch-dt">{{ density === 'mobile' ? '临买' : '临近买点' }}</dt>
                <dd>{{ doc.near }}</dd>
              </div>
              <div class="rule-row">
                <dt class="stop-dt">{{ density === 'mobile' ? '止损' : '止损纪律' }}</dt>
                <dd>{{ doc.stopLoss }}</dd>
              </div>
              <div class="rule-row">
                <dt class="sell-dt">{{ density === 'mobile' ? '退出' : '止盈退出' }}</dt>
                <dd>{{ doc.takeProfit }}</dd>
              </div>
            </dl>
          </article>
        </div>
      </template>

      <div v-else class="sg-engine-grid">
        <section v-for="sec in STRATEGY_ENGINE_DOCS" :key="sec.title" class="sg-card">
          <h3 class="block-title">{{ sec.title }}</h3>
          <ul class="block-list">
            <li v-for="(item, idx) in sec.items" :key="idx">
              <strong v-if="item.lead" :class="item.leadTone">{{ item.lead }}：</strong>{{ item.body }}
            </li>
          </ul>
        </section>
      </div>
    </div>
  </div>
</template>

<style scoped>
.sg-root {
  --sg-pad-x: 20px;
  --sg-pad-y: 14px;
  --sg-tab-h: 26px;
  --sg-tab-radius: var(--radius-sm);
  --sg-tab-flex: 0 0 auto;
  --sg-card-pad: 11px 13px;
  --sg-dt-w: 64px;
  --sg-engine-cols: 1fr 1fr;
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}

.sg-root.density-mobile {
  --sg-pad-x: 14px;
  --sg-pad-y: 12px;
  --sg-tab-h: 30px;
  --sg-tab-radius: var(--radius-md);
  --sg-tab-flex: 1 1 0;
  --sg-card-pad: 10px 12px;
  --sg-dt-w: 36px;
  --sg-engine-cols: 1fr;
}

.sg-tabs {
  flex-shrink: 0;
  display: flex;
  gap: 8px;
  padding: 0 var(--sg-pad-x) 10px;
  border-bottom: 1px solid var(--color-border-0);
}

.density-mobile .sg-tabs {
  gap: 6px;
}

.sg-tab {
  flex: var(--sg-tab-flex);
  height: var(--sg-tab-h);
  padding: 0 12px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--sg-tab-radius);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 12px;
  font-family: var(--font-sans);
  cursor: pointer;
}

.sg-tab:hover {
  color: var(--color-text-primary);
  background: var(--color-surface-1);
}

.sg-tab.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.sg-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: var(--sg-pad-y) var(--sg-pad-x);
}

.sg-lead {
  margin: 0 0 12px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--color-text-secondary);
}

.sg-cards {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.sg-engine-grid {
  display: grid;
  grid-template-columns: var(--sg-engine-cols);
  gap: 10px;
}

.sg-card {
  padding: var(--sg-card-pad);
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
}

.sg-card.highlighted {
  border-color: var(--color-accent);
  box-shadow: inset 3px 0 0 var(--color-accent);
}

.doc-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 6px 8px;
  margin-bottom: 4px;
}

.doc-title-row {
  display: inline-flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px 8px;
}

.doc-name {
  margin: 0;
  font-size: 13.5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

.doc-tag {
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 10.5px;
}

.doc-current {
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-accent);
  color: #fff;
  font-size: 10.5px;
  font-weight: var(--font-weight-medium);
}

.doc-holding {
  font-size: 10.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}

.doc-scene {
  margin: 0 0 8px;
  font-size: 11.5px;
  color: var(--color-text-secondary);
}

.doc-rules {
  margin: 0;
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.rule-row {
  display: grid;
  grid-template-columns: var(--sg-dt-w) 1fr;
  gap: 8px;
  font-size: 11.5px;
  line-height: 1.5;
}

.rule-row dt {
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-secondary);
}
.rule-row dt.buy-dt { color: var(--color-up); }
.rule-row dt.watch-dt { color: var(--color-warning); }
.rule-row dt.stop-dt { color: var(--color-down); }
.rule-row dt.sell-dt { color: var(--color-accent); }

.rule-row dd {
  margin: 0;
  color: var(--color-text-primary);
}

.block-title {
  margin: 0 0 6px;
  font-size: 12.5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}

.block-list {
  margin: 0;
  padding-left: 16px;
  display: flex;
  flex-direction: column;
  gap: 5px;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--color-text-secondary);
}

.block-list strong { color: var(--color-text-primary); }
.block-list strong.up { color: var(--color-up); }
.block-list strong.accent { color: var(--color-accent); }
</style>
