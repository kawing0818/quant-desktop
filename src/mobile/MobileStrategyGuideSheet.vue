<script setup lang="ts">
import { ref } from 'vue';
import { X } from '@lucide/vue';
import { STRATEGY_LOGIC_DOCS } from '@/utils/strategyFormat';

defineProps<{
  open: boolean;
}>();

const emit = defineEmits<{
  close: [];
}>();

const activeTab = ref<'strategies' | 'engine'>('strategies');
</script>

<template>
  <Teleport to="body">
    <Transition name="sheet-fade">
      <div v-if="open" class="guide-backdrop" @click.self="emit('close')">
        <div class="guide-sheet" role="dialog" aria-modal="true" aria-label="策略逻辑与风控说明">
          <div class="sheet-handle" aria-hidden="true" />
          <header class="guide-head">
            <div class="guide-head-top">
              <h3 class="guide-title">策略逻辑与风控说明</h3>
              <button type="button" class="guide-close" aria-label="关闭" @click="emit('close')">
                <X :size="16" />
              </button>
            </div>
            <div class="guide-tabs" role="tablist">
              <button
                type="button"
                role="tab"
                class="guide-tab"
                :class="{ active: activeTab === 'strategies' }"
                :aria-selected="activeTab === 'strategies'"
                @click="activeTab = 'strategies'"
              >
                4 套波段策略规则
              </button>
              <button
                type="button"
                role="tab"
                class="guide-tab"
                :class="{ active: activeTab === 'engine' }"
                :aria-selected="activeTab === 'engine'"
                @click="activeTab = 'engine'"
              >
                回测口径 · 置信度 · 实时风控
              </button>
            </div>
          </header>

          <div v-if="activeTab === 'strategies'" class="guide-body">
            <p class="guide-lead">
              所有策略均采用低自由度规则、零未来函数，每只 A 股独立回测 1 年后自动挑选样本外表现最稳健的一套作为首选策略。
            </p>
            <article v-for="doc in STRATEGY_LOGIC_DOCS" :key="doc.id" class="doc-card">
              <div class="doc-head">
                <span class="doc-name">{{ doc.name }}</span>
                <span class="doc-tag">{{ doc.tag }}</span>
                <span class="doc-holding">{{ doc.holding }}</span>
              </div>
              <p class="doc-scene">{{ doc.scene }}</p>
              <dl class="doc-rules">
                <div class="rule-row">
                  <dt>前提</dt>
                  <dd>{{ doc.premise }}</dd>
                </div>
                <div class="rule-row">
                  <dt class="buy-dt">买点</dt>
                  <dd>{{ doc.entry }}</dd>
                </div>
                <div class="rule-row">
                  <dt class="watch-dt">临买</dt>
                  <dd>{{ doc.near }}</dd>
                </div>
                <div class="rule-row">
                  <dt class="stop-dt">止损</dt>
                  <dd>{{ doc.stopLoss }}</dd>
                </div>
                <div class="rule-row">
                  <dt class="sell-dt">退出</dt>
                  <dd>{{ doc.takeProfit }}</dd>
                </div>
              </dl>
            </article>
          </div>

          <div v-else class="guide-body">
            <section class="engine-block">
              <h4>1. 标的池与大盘基准</h4>
              <ul>
                <li>严格仅分析 A 股个股（<code>GP-A</code>），自动排除 ETF / LOF / 指数 / B 股 / 港美股。</li>
                <li>按板块匹配上证 / 创业板 / 科创50 / 北证50 判断日线多头、震荡、弱势环境。</li>
              </ul>
            </section>
            <section class="engine-block">
              <h4>2. 严格 A 股 T+1 回测</h4>
              <ul>
                <li>近 360 根前复权日 K（65 根预热 + 近 1 年 242 交易日评估），遵守 T+1、涨停不买、跌停顺延卖出。</li>
                <li>每笔平仓统一扣除 <strong>0.30%</strong> 综合摩擦成本（佣金 + 印花税 + 滑点）。</li>
              </ul>
            </section>
            <section class="engine-block">
              <h4>3. Walk-Forward 样本外与双轨置信度</h4>
              <ul>
                <li>保留完整 1 年评估（前 2/3 样本内、后 1/3 样本外）防幸存者偏差，并附带「当前趋势段 &amp; 有效均线」诊断。</li>
                <li><strong>高置信</strong>：短打轨 ≥6 笔/胜率 ≥60%/PF ≥1.2 且样本外达标；或趋势波段轨 ≥3 笔/胜率 ≥35%/盈亏比 ≥2.0/PF ≥1.8/期望 ≥+2% 且样本外为正。</li>
                <li><strong>中置信</strong>：短打轨 ≥4 笔/胜率 ≥55%；或趋势轨 ≥2 笔/胜率 ≥28%/PF ≥1.35/期望 ≥+0.8%；<strong>弱/不适用</strong>拒绝硬推买点。</li>
              </ul>
            </section>
            <section class="engine-block">
              <h4>4. 盘中实时融合与防闪烁</h4>
              <ul>
                <li>实时报价内存合成当日在途 K 线；全市场上涨占比 &lt;25% 冰点降级买点；现价高于分时均价 +3.5% 防追高降级。</li>
                <li>强信号切换需连续 3 轮确认并带冷却期；录入持仓后与桌面端云同步，自定义止损与 ATR 风控同步生效。</li>
              </ul>
            </section>
          </div>

          <footer class="guide-foot">
            <span class="guide-note">模型仅供纪律化辅助参考，不构成投资建议。</span>
            <button type="button" class="guide-ok" @click="emit('close')">我知道了</button>
          </footer>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.guide-backdrop {
  position: fixed;
  inset: 0;
  z-index: 430;
  background: rgba(0, 0, 0, 0.58);
  display: flex;
  flex-direction: column;
  justify-content: flex-end;
}
.guide-sheet {
  background: var(--color-surface-0);
  border-top: 1px solid var(--color-border-1);
  border-radius: 16px 16px 0 0;
  height: 86dvh;
  max-height: 86dvh;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  box-shadow: var(--shadow-md);
}
.sheet-handle {
  width: 36px;
  height: 4px;
  border-radius: 2px;
  background: var(--color-border-1);
  margin: 7px auto 2px;
  flex-shrink: 0;
}
.guide-head {
  flex-shrink: 0;
  padding: 4px 14px 10px;
  border-bottom: 1px solid var(--color-border-0);
}
.guide-head-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
}
.guide-title {
  margin: 0;
  font-size: 15px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.guide-close {
  width: 28px;
  height: 28px;
  border-radius: var(--radius-full);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}
.guide-tabs {
  display: flex;
  gap: 6px;
}
.guide-tab {
  flex: 1;
  height: 30px;
  border-radius: var(--radius-md);
  border: 1px solid var(--color-border-1);
  background: transparent;
  color: var(--color-text-secondary);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}
.guide-tab.active {
  border-color: var(--color-accent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-weight: 600;
}
.guide-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 12px 14px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.guide-lead {
  margin: 0;
  font-size: 12px;
  line-height: 1.5;
  color: var(--color-text-secondary);
}
.doc-card,
.engine-block {
  padding: 10px 12px;
  border-radius: var(--radius-md);
  background: var(--color-surface-1);
  border: 1px solid var(--color-border-0);
}
.doc-head {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 4px;
}
.doc-name {
  font-size: 13.5px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.doc-tag {
  padding: 1px 6px;
  border-radius: var(--radius-sm);
  background: var(--color-surface-2);
  color: var(--color-text-secondary);
  font-size: 10.5px;
}
.doc-holding {
  margin-left: auto;
  font-size: 10.5px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
}
.doc-scene {
  margin: 0 0 7px;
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
  grid-template-columns: 36px 1fr;
  gap: 6px;
  font-size: 11.5px;
  line-height: 1.5;
}
.rule-row dt {
  font-weight: 700;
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
.engine-block h4 {
  margin: 0 0 6px;
  font-size: 13px;
  font-weight: 700;
  color: var(--color-text-primary);
}
.engine-block ul {
  margin: 0;
  padding-left: 16px;
  display: flex;
  flex-direction: column;
  gap: 5px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--color-text-secondary);
}
.engine-block strong {
  color: var(--color-text-primary);
}
.engine-block code {
  padding: 0 4px;
  border-radius: 3px;
  background: var(--color-surface-2);
  font-family: var(--font-mono);
  font-size: 11px;
}
.guide-foot {
  flex-shrink: 0;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 14px calc(12px + env(safe-area-inset-bottom, 0px));
  border-top: 1px solid var(--color-border-0);
  background: var(--color-surface-1);
}
.guide-note {
  font-size: 11px;
  color: var(--color-text-tertiary);
}
.guide-ok {
  flex-shrink: 0;
  height: 32px;
  padding: 0 14px;
  border: none;
  border-radius: var(--radius-md);
  background: var(--color-accent);
  color: #ffffff;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
}
.sheet-fade-enter-active,
.sheet-fade-leave-active {
  transition: opacity 160ms ease;
}
.sheet-fade-enter-active .guide-sheet,
.sheet-fade-leave-active .guide-sheet {
  transition: transform 180ms ease;
}
.sheet-fade-enter-from,
.sheet-fade-leave-to {
  opacity: 0;
}
.sheet-fade-enter-from .guide-sheet,
.sheet-fade-leave-to .guide-sheet {
  transform: translateY(100%);
}
</style>
