<script setup lang="ts">
import { useMarketStore } from '@/stores/market';
import { desktopBoards } from '@/composables/useBoardTrends';
import BoardOverview from './BoardOverview.vue';

defineProps<{ stock?: string; expanded?: boolean; popover?: boolean; dual?: boolean }>();
defineEmits<{ toggle: [] }>();
const market = useMarketStore();
</script>

<template>
  <BoardOverview :stock="stock" :expanded="stock ? expanded : true" :popover="popover" :dual="dual"
    :source="desktopBoards" :overview="market.overview" :loading="market.loading" :rank-error="market.error"
    @direction="market.setDirection" @toggle="$emit('toggle')" />
</template>
