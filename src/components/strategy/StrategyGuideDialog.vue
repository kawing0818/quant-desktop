<script setup lang="ts">
import { ref, watch } from 'vue';
import { NModal } from 'naive-ui';
import { X } from '@lucide/vue';
import type { StrategyId } from '@/types';
import { STRATEGY_LOGIC_DOCS } from '@/utils/strategyFormat';

const props = defineProps<{
  show: boolean;
  focusStrategy?: StrategyId | null;
}>();

const emit = defineEmits<{
  'update:show': [val: boolean];
}>();

type GuideTab = 'strategies' | 'engine';
const activeTab = ref<GuideTab>('strategies');

watch(
  () => [props.show, props.focusStrategy] as const,
  ([visible, focus]) => {
    if (visible && focus) {
      activeTab.value = 'strategies';
    }
  },
);

function close() {
  emit('update:show', false);
}
</script>

<template>
  <NModal
    :show="show"
    :mask-closable="true"
    @update:show="emit('update:show', $event)"
  >
    <div
      class="guide-dialog"
      role="dialog"
      aria-modal="true"
      aria-label="A 股波段策略逻辑与风控说明"
    >
      <header class="guide-header">
        <div class="guide-header-top">
          <h2 class="guide-title">A 股波段策略逻辑与风控说明</h2>
          <button
            type="button"
            class="guide-close-btn"
            aria-label="关闭说明"
            title="关闭 (Esc)"
            @click="close"
          >
            <X :size="15" aria-hidden="true" />
          </button>
        </div>

        <div class="guide-tabs" role="tablist">
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'strategies'"
            class="guide-tab"
            :class="{ active: activeTab === 'strategies' }"
            @click="activeTab = 'strategies'"
          >
            4 套波段策略规则
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="activeTab === 'engine'"
            class="guide-tab"
            :class="{ active: activeTab === 'engine' }"
            @click="activeTab = 'engine'"
          >
            回测口径 · 置信度 · 盘中实时风控
          </button>
        </div>
      </header>

      <!-- Tab 1: 3 套策略明细 -->
      <div v-if="activeTab === 'strategies'" class="guide-body">
        <p class="guide-lead">
          所有策略均采用低自由度规则（无参数暴力拟合），指标计算严格仅读取当日及历史数据（零未来函数），每只股票独立验证后自动挑选样本外表现最稳健的一套作为首选策略。
        </p>

        <div class="strategy-cards">
          <article
            v-for="doc in STRATEGY_LOGIC_DOCS"
            :key="doc.id"
            class="doc-card"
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
                <dt>环境前提</dt>
                <dd>{{ doc.premise }}</dd>
              </div>
              <div class="rule-row">
                <dt class="buy-dt">买点触发</dt>
                <dd>{{ doc.entry }}</dd>
              </div>
              <div class="rule-row">
                <dt class="watch-dt">临近买点</dt>
                <dd>{{ doc.near }}</dd>
              </div>
              <div class="rule-row">
                <dt class="stop-dt">止损纪律</dt>
                <dd>{{ doc.stopLoss }}</dd>
              </div>
              <div class="rule-row">
                <dt class="sell-dt">止盈退出</dt>
                <dd>{{ doc.takeProfit }}</dd>
              </div>
            </dl>
          </article>
        </div>
      </div>

      <!-- Tab 2: 回测、置信度与实时引擎 -->
      <div v-else class="guide-body">
        <div class="engine-grid">
          <section class="engine-block">
            <h3 class="block-title">1. 标的池与大盘基准状态机</h3>
            <ul class="block-list">
              <li><strong>严格仅分析 A 股个股</strong>：仅纳入 <code>GP-A</code>，自动排除 ETF、LOF、指数、B 股及港美股。</li>
              <li><strong>板块自动匹配大盘基准</strong>：沪深主板 → 上证指数，创业板 → 创业板指，科创板 → 科创50，北交所 → 北证50。</li>
              <li><strong>三态环境</strong>：指数站上 MA20 且 MA20 走平/向上为<strong>多头</strong>；跌破 MA20 且向下（或双破 MA20/MA60）为<strong>弱势</strong>；其余为<strong>震荡</strong>。</li>
            </ul>
          </section>

          <section class="engine-block">
            <h3 class="block-title">2. 严格 A 股 T+1 回测与摩擦成本</h3>
            <ul class="block-list">
              <li><strong>数据区间</strong>：拉取近 360 根前复权日 K，前 65 根用于 MA60/布林带预热，近 1 年（最多 242 交易日）进入评估。</li>
              <li><strong>真实交易约束</strong>：严格遵守 <strong>T+1</strong>（买入当日不可卖）；涨停封死不买入；一字跌停自动顺延至打开日卖出。</li>
              <li><strong>双边真实成本</strong>：每笔平仓统一扣除 <strong>0.30%</strong> 综合成本（买/卖各万 2.5 佣金 + 卖出万 5 印花税 + 双边 0.20% 滑点）。</li>
            </ul>
          </section>

          <section class="engine-block">
            <h3 class="block-title">3. Walk-Forward 样本外验证与双轨置信度</h3>
            <ul class="block-list">
              <li><strong>样本切分</strong>：保留完整 1 年（前 2/3 样本内、后 1/3 样本外）防幸存者偏差，并额外展示「当前趋势段 &amp; 有效验证均线」作为眼下趋势成色参考。</li>
              <li><strong class="up">高置信（双轨任一达标）</strong>：① 短打高胜率轨：≥ 6 笔、胜率 ≥ 60%、盈亏比 ≥ 1.2、期望 &gt; 0 且样本外 ≥ 2 笔（胜率 ≥ 50%、期望 &gt; 0）；② 趋势高盈亏比轨（均线波段 / 放量突破）：有效 ≥ 3 笔、胜率 ≥ 35%、均盈/均亏 ≥ 2.0、PF ≥ 1.8、期望 ≥ +2.0% 且样本外为正。</li>
              <li><strong class="accent">中置信（双轨任一达标）</strong>：① 短打轨：≥ 4 笔、胜率 ≥ 55%、期望 &gt; 0 且样本外未恶化；② 趋势轨：有效 ≥ 2 笔、胜率 ≥ 28%、PF ≥ 1.35、期望 ≥ +0.8% 且样本外 ≥ 0（在途大赚波段纳入样本外参考）。</li>
              <li><strong>弱/不适用</strong>：未达门槛时系统<strong>拒绝硬推买点</strong>，但已录入持仓的标的仍保留止损/风控卖出提示。</li>
            </ul>
          </section>

          <section class="engine-block">
            <h3 class="block-title">4. 盘中 2 秒实时融合与防闪烁</h3>
            <ul class="block-list">
              <li><strong>在途 K 线合成</strong>：每次 2 秒实时报价更新时，与历史日 K 内存合成今日在途 K 线，结合 30 秒级同分钟量比实时判定。</li>
              <li><strong>大盘冰点降级</strong>：全市场上涨家数占比 <strong>&lt; 25%</strong> 时，买点自动降级为「临买观察」，避免逆大势硬买。</li>
              <li><strong>分时 VWAP 防追高</strong>：对候选买点抽检当日分时均价，现价高于分时均价 <strong>+3.5%</strong> 以上时降级提示「等待回踩」。</li>
              <li><strong>防闪烁与持仓融合</strong>：由观望切入强买/卖需连续 <strong>3 轮（约 6 秒）</strong>确认并带冷却期；录入持仓成本后，自定义止损/止盈与策略 ATR 风控共同生效（止损最高优先级）。</li>
            </ul>
          </section>
        </div>
      </div>

      <footer class="guide-footer">
        <span class="guide-disclaimer">提示：量化模型基于历史统计与纪律化风控，不构成投资建议，请结合仓位控制理性决策。</span>
        <button type="button" class="btn btn-primary" @click="close">我知道了</button>
      </footer>
    </div>
  </NModal>
</template>

<style scoped>
.guide-dialog {
  display: flex;
  flex-direction: column;
  width: 780px;
  max-width: calc(100vw - 48px);
  max-height: calc(100vh - 64px);
  background: var(--color-surface-0);
  border: 1px solid var(--color-border-0);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-md);
  font-family: var(--font-sans);
  overflow: hidden;
}

.guide-header {
  flex-shrink: 0;
  padding: 14px 20px 12px;
  border-bottom: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
}
.guide-header-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 10px;
}
.guide-title {
  margin: 0;
  font-size: 14.5px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
}
.guide-close-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
}
.guide-close-btn:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.guide-tabs {
  display: flex;
  gap: 8px;
}
.guide-tab {
  height: 26px;
  padding: 0 12px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 12px;
  font-family: var(--font-sans);
  cursor: pointer;
}
.guide-tab:hover {
  color: var(--color-text-primary);
  border-color: var(--color-border-1);
  background: var(--color-surface-1);
}
.guide-tab.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: var(--font-weight-semibold);
}

.guide-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 14px 20px;
}
.guide-lead {
  margin: 0 0 12px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--color-text-secondary);
}
.strategy-cards {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.doc-card {
  padding: 11px 13px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
}
.doc-card.highlighted {
  border-color: var(--color-accent);
  box-shadow: inset 3px 0 0 var(--color-accent);
}
.doc-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 4px;
}
.doc-title-row {
  display: inline-flex;
  align-items: center;
  gap: 8px;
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
  font-size: 11px;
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
  font-size: 11px;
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
  grid-template-columns: 64px 1fr;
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

.engine-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
}
.engine-block {
  padding: 11px 13px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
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
.block-list strong {
  color: var(--color-text-primary);
}
.block-list strong.up { color: var(--color-up); }
.block-list strong.accent { color: var(--color-accent); }
.block-list code {
  padding: 0 4px;
  border-radius: 3px;
  background: var(--color-surface-2);
  font-family: var(--font-mono);
  font-size: 11px;
}

.guide-footer {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 12px 20px;
  border-top: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
}
.guide-disclaimer {
  font-size: 11.5px;
  line-height: 1.4;
  color: var(--color-text-tertiary);
}
.btn-primary {
  flex-shrink: 0;
  white-space: nowrap;
  border: 1px solid transparent;
  background: var(--color-accent);
  color: #fff;
}
.btn-primary:hover {
  filter: brightness(1.1);
}
</style>
