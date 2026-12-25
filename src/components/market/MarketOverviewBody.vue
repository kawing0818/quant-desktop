<script setup lang="ts">
import type { MarketDirection } from '@/types';
import { useMarketStore } from '@/stores/market';
import { desktopBoards } from '@/composables/useBoardTrends';
import BoardOverview from './BoardOverview.vue';

defineProps<{
  stock?: string;
  expanded?: boolean;
  popover?: boolean;
  dual?: boolean;
  trendOnly?: boolean;
  fullHeight?: boolean;
  activeTab?: 'trend' | MarketDirection;
  hideTabs?: boolean;
}>();
defineEmits<{
  toggle: [];
  'update:activeTab': ['trend' | MarketDirection];
}>();
const market = useMarketStore();
</script>

<template>
  <BoardOverview :stock="stock" :expanded="stock ? expanded : true" :popover="popover" :dual="dual"
    :trend-only="trendOnly" :full-height="fullHeight" :active-tab="activeTab" :hide-tabs="hideTabs"
    :source="desktopBoards" :overview="market.overview" :loading="market.loading" :rank-error="market.error"
    @direction="market.setDirection" @toggle="$emit('toggle')" @update:active-tab="$emit('update:activeTab', $event)" />
</template>
