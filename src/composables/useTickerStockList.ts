import { computed, ref, useTemplateRef, watch, type Ref } from 'vue';
import { useSettingsStore } from '@/stores/settings';
import { computeFixedStockListHeight } from '@/utils/tickerScroll';

/** 桌面行情条和设置预览共用固定视口。内容变化只影响滚动范围。 */
export function useTickerStockList(isWatch: Ref<boolean>, indexCount: Ref<number>) {
  const settings = useSettingsStore();
  const stockListEl = useTemplateRef<HTMLElement>('stockListEl');
  const stockInnerEl = useTemplateRef<HTMLElement>('stockInnerEl');
  const isStockOverflowing = ref(false);
  const indicesExpanded = ref(false);
  const watchDelta = ref(false);
  const hoverKey = ref('');
  watch(isWatch, () => { hoverKey.value = ''; });
  watch(() => settings.tickerShowTurnoverDelta, () => { watchDelta.value = false; });
  const stockListFixedHeight = computed(() => computeFixedStockListHeight({
    rows: settings.tickerItemsPerPage,
    showChart: settings.tickerChartEnabled,
    nearbyMaMode: settings.tickerNearbyMaMode,
    foldedIndices: indicesExpanded.value ? 0 : indexCount.value,
  }));
  const stockListStyle = computed(() => {
    const height = stockListFixedHeight.value;
    if (height === null) return undefined;
    // 盯盘始终按整行均分，避免自选有分时图或均线时露出半行。
    const rows = Math.max(1, Math.floor(height / 18));
    return { height: `${height}px`, '--watch-row-height': `${height / rows}px` };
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
    stockListEl, stockInnerEl, stockListFixedHeight, stockListStyle, isStockOverflowing,
    indicesExpanded, watchDelta, hoverKey,
  };
}
