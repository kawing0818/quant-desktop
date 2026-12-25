import { computed, ref, useTemplateRef, watch, type Ref } from 'vue';
import { useSettingsStore } from '@/stores/settings';
import { computeFixedStockListHeight } from '@/utils/tickerScroll';

/** 桌面行情条和设置预览共用固定视口。内容变化只影响滚动范围。 */
export function useTickerStockList(indexCount: Ref<number>) {
  const settings = useSettingsStore();
  const stockListEl = useTemplateRef<HTMLElement>('stockListEl');
  const stockInnerEl = useTemplateRef<HTMLElement>('stockInnerEl');
  const isStockOverflowing = ref(false);
  const indicesExpanded = ref(false);

  const hasMeta = computed(() =>
    settings.tickerShowTurnoverDelta
    || settings.tickerNearbyMaMode !== 'off'
    || settings.tickerSignalMode !== 'off',
  );

  const stockListFixedHeight = computed(() => computeFixedStockListHeight({
    rows: settings.tickerItemsPerPage,
    showChart: settings.tickerChartEnabled,
    nearbyMaMode: settings.tickerNearbyMaMode,
    widthMode: settings.tickerWidthMode,
    hasMeta: hasMeta.value,
    foldedIndices: indicesExpanded.value ? 0 : indexCount.value,
  }));

  const stockListStyle = computed(() => {
    const height = stockListFixedHeight.value;
    if (height === null) return undefined;
    return { height: `${height}px` };
  });

  watch([stockListEl, stockInnerEl], ([list, inner], _, onCleanup) => {
    if (!list || !inner) {
      isStockOverflowing.value = false;
      return;
    }
    const measure = () => {
      isStockOverflowing.value = inner.offsetHeight > list.clientHeight;
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(list);
    observer.observe(inner);
    onCleanup(() => observer.disconnect());
  }, { flush: 'post' });

  return {
    stockListEl,
    stockInnerEl,
    stockListFixedHeight,
    stockListStyle,
    isStockOverflowing,
    indicesExpanded,
  };
}
