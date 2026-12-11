<script setup lang="ts">
// 行情条悬停详情浮窗（560×380 独立窗口）。
//
// 紧凑图表卡：顶部精简标题（名称/代码/实时现价/涨跌幅/关闭）+ 周期切换 +
// K 线主副图指标切换 + 分时/K 线图表本体。窗口隐藏时卸载图表组件，彻底停掉
// 5s/30s 轮询；再次从隐藏打开时重置回分时图，连续在多行间滑动时保留当前周期。
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { NConfigProvider, darkTheme, lightTheme } from 'naive-ui';
import { X } from '@lucide/vue';

import type { PeriodType, SubIndicatorType, MainOverlayType } from '@/types';
import { useSettingsStore } from '@/stores/settings';
import { useQuoteStore } from '@/stores/quote';
import { useMinuteKUnavailable } from '@/composables/minutePeriod';
import { useEscapeKey } from '@/composables/useEscapeKey';
import { useVolumeCompare } from '@/composables/useVolumeCompare';
import { buildNaiveThemeOverrides } from '@/utils/naiveTheme';
import { cnCategory, formatCapitalDelta, formatCode, formatIndexCode, formatPrice, getQuotePrecision } from '@/utils/format';
import MarketTag from '@/components/watchlist/MarketTag.vue';
import ChartSwitcher from '@/components/detail/ChartSwitcher.vue';
import MainOverlaySwitcher from '@/components/detail/MainOverlaySwitcher.vue';
import SubIndicatorSwitcher from '@/components/detail/SubIndicatorSwitcher.vue';
import MinuteMaToggle from '@/components/detail/MinuteMaToggle.vue';
import MinuteChart from '@/components/detail/MinuteChart.vue';
import KLineChart from '@/components/detail/KLineChart.vue';

interface TickerDetailTarget {
  kind: 'index' | 'stock';
  code: string;
  market: string;
  name: string;
}

const settings = useSettingsStore();
const quoteStore = useQuoteStore();

const target = ref<TickerDetailTarget | null>(null);
const visible = ref(false);

const activePeriod = ref<PeriodType>('minute');
const activeSubIndicator = ref<SubIndicatorType>('VOL');
const activeMainOverlay = ref<MainOverlayType>('MA');

useMinuteKUnavailable(activePeriod);
useEscapeKey(() => closeNow());

const themeOverrides = computed(() => buildNaiveThemeOverrides(settings.theme === 'dark'));

watch(
  () => settings.colorScheme,
  (v) => {
    settings.applyColorScheme(v);
  },
  { immediate: true },
);

const liveInfo = computed(() => {
  const t = target.value;
  if (!t) return null;
  if (t.kind === 'index') {
    const idx = quoteStore.indices.find((i) => i.code === t.code);
    if (!idx) return null;
    return {
      price: idx.price,
      change: idx.change,
      changePct: idx.change_pct,
      prevClose: idx.price - idx.change,
      precision: 2,
    };
  }
  const q = quoteStore.getQuote(t.code, t.market);
  if (!q) return null;
  return {
    price: q.price,
    change: q.change,
    changePct: q.change_pct,
    prevClose: q.price - q.change,
    precision: getQuotePrecision(t.code, q.price),
  };
});

const displayCode = computed(() => {
  const t = target.value;
  if (!t) return '';
  return t.kind === 'index' ? formatIndexCode(t.code) : formatCode(t.code);
});

const isUp = computed(() => (liveInfo.value?.changePct ?? 0) >= 0);

// 浮窗隐藏时传空 code/market，停掉 15s 轮询
const { data: volumeCompare } = useVolumeCompare({
  code: computed(() => (visible.value && target.value ? target.value.code : '')),
  market: computed(() => (visible.value && target.value ? target.value.market : '')),
});

const compareBadge = computed(() => {
  const vc = volumeCompare.value;
  if (!vc) return null;
  const deltaText = formatCapitalDelta(vc.latest_turnover_delta, { compact: true });
  const ratio = vc.latest_volume_ratio;
  if (!deltaText && ratio == null) return null;
  const text = deltaText ? `较昨 ${deltaText}` : `比 ${ratio!.toFixed(2)}x`;
  const dir =
    vc.latest_turnover_delta != null
      ? vc.latest_turnover_delta > 0
        ? 'up'
        : vc.latest_turnover_delta < 0
          ? 'down'
          : ''
      : ratio != null
        ? ratio > 1
          ? 'up'
          : ratio < 1
            ? 'down'
            : ''
        : '';
  return { text, dir };
});

function onMouseEnter() {
  void invoke('cancel_hide_ticker_detail').catch(() => {});
}

function onMouseLeave() {
  void invoke('schedule_hide_ticker_detail', { delayMs: 250 }).catch(() => {});
}

function closeNow() {
  void invoke('hide_ticker_detail_now').catch(() => {});
}

let unlistenTarget: UnlistenFn | null = null;
let unlistenVis: UnlistenFn | null = null;
let unlistenSettings: UnlistenFn | null = null;
let unlistenDatasource: UnlistenFn | null = null;

onMounted(async () => {
  try {
    await settings.fetchSettings();
    settings.applyColorScheme(settings.colorScheme);
    await quoteStore.startListening();

    unlistenTarget = await listen<TickerDetailTarget>('ticker-detail-target', (event) => {
      target.value = event.payload;
    });
    unlistenVis = await listen<boolean>('ticker-detail-visibility', (event) => {
      visible.value = event.payload;
      if (!event.payload) {
        activePeriod.value = 'minute';
      }
    });
    unlistenSettings = await listen<{ key: string; value: string }>('settings-changed', (event) => {
      settings.applyRemoteSetting(event.payload.key, event.payload.value);
    });
    unlistenDatasource = await listen<{ datasource: string }>('datasource-changed', (event) => {
      settings.activeDatasource = event.payload.datasource;
    });

    // 主动拉取一次当前目标与可见状态：消除首次懒创建窗口时 Rust 先 emit、
    // webview 后挂载导致的事件错过。
    const [initialTarget, initialVis] = await invoke<[TickerDetailTarget | null, boolean]>(
      'get_ticker_detail_target',
    );
    if (initialTarget) target.value = initialTarget;
    visible.value = initialVis;
  } catch (e) {
    console.error('[TickerDetailApp] init failed:', e);
  }
});

onUnmounted(() => {
  unlistenTarget?.();
  unlistenVis?.();
  unlistenSettings?.();
  unlistenDatasource?.();
  quoteStore.stopListening();
});
</script>

<template>
  <NConfigProvider :theme="settings.theme === 'dark' ? darkTheme : lightTheme" :theme-overrides="themeOverrides">
    <div
      class="detail-popover"
      @mouseenter="onMouseEnter"
      @mouseleave="onMouseLeave"
    >
      <template v-if="target">
        <header class="popover-header">
          <div class="popover-title">
            <span v-if="target.kind === 'index'" class="index-badge">指数</span>
            <MarketTag v-else :code="target.code" :category="cnCategory(target.code)" />
            <span class="popover-name">{{ target.name }}</span>
            <span class="popover-code tabular-nums">{{ displayCode }}</span>
          </div>

          <div class="popover-right">
            <div v-if="liveInfo" class="popover-quote tabular-nums" :class="isUp ? 'up' : 'down'">
              <span class="q-price">{{ formatPrice(liveInfo.price, '--', liveInfo.precision) }}</span>
              <span class="q-change">{{ isUp ? '+' : '' }}{{ formatPrice(liveInfo.change, '--', liveInfo.precision) }}</span>
              <span class="q-pct">{{ isUp ? '+' : '' }}{{ liveInfo.changePct.toFixed(2) }}%</span>
            </div>
            <button
              type="button"
              class="popover-close"
              aria-label="关闭图表"
              @click="closeNow"
            >
              <X :size="14" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div class="popover-toolbar">
          <div class="toolbar-group">
            <ChartSwitcher v-model="activePeriod" />
            <MinuteMaToggle v-if="activePeriod === 'minute'" />
            <MainOverlaySwitcher
              v-else
              v-model="activeMainOverlay"
            />
          </div>
          <span
            v-if="activePeriod === 'minute' && compareBadge"
            class="compare-badge tabular-nums"
            :class="compareBadge.dir"
          >
            {{ compareBadge.text }}
          </span>
          <SubIndicatorSwitcher
            v-if="activePeriod !== 'minute'"
            v-model="activeSubIndicator"
          />
        </div>

        <div class="popover-chart">
          <MinuteChart
            v-if="visible && activePeriod === 'minute'"
            :code="target.code"
            :market="target.market"
            :name="target.name"
            :prev-close="liveInfo?.prevClose"
            :volume-compare="volumeCompare"
          />
          <KLineChart
            v-else-if="visible"
            :code="target.code"
            :market="target.market"
            :name="target.name"
            :period="activePeriod"
            :sub-indicator="activeSubIndicator"
            :main-overlay="activeMainOverlay"
          />
        </div>
      </template>
    </div>
  </NConfigProvider>
</template>

<style scoped>
.detail-popover {
  display: flex;
  flex-direction: column;
  height: 100%;
  padding: 10px 12px;
  box-sizing: border-box;
  gap: 8px;
  background: var(--color-surface-1);
  color: var(--color-text-primary);
  user-select: none;
}

.popover-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-shrink: 0;
}

.popover-title {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.index-badge {
  display: inline-flex;
  align-items: center;
  padding: 0 4px;
  height: 16px;
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 10px;
  font-weight: var(--font-weight-medium);
  flex-shrink: 0;
}

.popover-name {
  font-size: 14px;
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.popover-code {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--color-text-tertiary);
  flex-shrink: 0;
}

.popover-right {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  flex-shrink: 0;
}

.popover-quote {
  display: inline-flex;
  align-items: baseline;
  gap: 6px;
  font-family: var(--font-mono);
}

.q-price {
  font-size: 14px;
  font-weight: var(--font-weight-semibold);
}

.q-change,
.q-pct {
  font-size: 11px;
}

.up { color: var(--color-up); }
.down { color: var(--color-down); }

.popover-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.popover-close:hover {
  background: var(--color-surface-2);
  color: var(--color-text-primary);
}

.popover-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-shrink: 0;
}

.toolbar-group {
  display: flex;
  align-items: center;
  gap: 8px;
}

.compare-badge {
  font-size: 11px;
  font-family: var(--font-mono);
  font-weight: var(--font-weight-medium);
  color: var(--color-text-secondary);
  white-space: nowrap;
}
.compare-badge.up { color: var(--color-up); }
.compare-badge.down { color: var(--color-down); }

.popover-chart {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}
</style>
