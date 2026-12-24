import { computed, ref, shallowRef, watch, type Ref } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import type { DailyBarItem, HistoricalMinuteData, KLineData } from '@/types';

export function formatSourceBadge(info: HistoricalMinuteData): { text: string; degraded: boolean } {
  const interval = `${info.interval_minutes}分钟`;
  switch (info.source) {
    case 'archive':
      return { text: `${interval} · 云端归档`, degraded: info.interval_minutes > 1 };
    case 'tencent':
      return { text: `${interval} · 腾讯`, degraded: info.interval_minutes > 1 };
    case 'tdx':
      return { text: `${interval} · 通达信`, degraded: info.interval_minutes > 1 };
    case 'tdx_5m':
      return { text: '5分钟降级 · 通达信', degraded: true };
    case 'mairui':
      return { text: `${interval} · 麦蕊`, degraded: info.interval_minutes > 1 };
    case 'tushare':
      return { text: `${interval} · Tushare`, degraded: info.interval_minutes > 1 };
    default:
      return { text: `${interval} · ${info.source}`, degraded: info.interval_minutes > 1 };
  }
}

// 盘口和回测共用同一分时请求与日线口径；切股、切日、卸载时丢弃迟到的响应。
export function useHistoricalMinute(
  symbol: { code: string; market: string },
  date: Readonly<Ref<string | undefined>>,
  days: Readonly<Ref<DailyBarItem[]>>,
) {
  const data = shallowRef<HistoricalMinuteData | null>(null);
  const loading = ref(false);
  const error = ref('');
  const attempt = ref(0);
  const index = computed(() => days.value.findIndex((day) => day.date === date.value));
  const dailyBars = computed<KLineData[]>(() =>
    days.value.slice(0, index.value + 1).map((day) => ({ ...day, turnover: 0 })),
  );
  const prevClose = computed(() => {
    const close = data.value?.prev_close;
    return close && close > 0 ? close : days.value[index.value]?.prevClose;
  });

  watch(
    [() => symbol.code, () => symbol.market, date, attempt],
    async ([code, market, day], _, cleanup) => {
      let stale = false;
      cleanup(() => {
        stale = true;
      });
      data.value = null;
      error.value = '';
      loading.value = Boolean(code && market && day);
      if (!loading.value) return;
      const i = index.value;
      const priorDates =
        i > 0
          ? days.value
              .slice(Math.max(0, i - 4), i)
              .map((d) => d.date)
              .reverse()
          : undefined;
      try {
        const result = await invoke<HistoricalMinuteData | null>('get_historical_intraday', {
          code,
          market,
          date: day,
          prevCloseHint: days.value[i]?.prevClose,
          priorDates,
        });
        if (!stale && result?.date === day) data.value = result;
      } catch (e) {
        if (!stale) error.value = '加载历史分时失败: ' + String(e).slice(0, 160);
      } finally {
        if (!stale) loading.value = false;
      }
    },
    { immediate: true },
  );
  return {
    data,
    loading,
    error,
    dailyBars,
    prevClose,
    retry: () => {
      attempt.value++;
    },
  };
}
