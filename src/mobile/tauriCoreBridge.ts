/**
 * Mobile PWA bridge replacing `@tauri-apps/api/core` at bundle time (see `vite.mobile.config.ts`).
 *
 * Allows the mobile PWA to mount the exact desktop chart components (`MinuteChart`,
 * `KLineChart`, `HistoricalMinuteDialog`) and composables (`useMinuteChart`, `useChart`,
 * `useVolumeCompare`, `dailyKlineCache`) with zero Tauri runtime dependencies.
 */
import { mobileApi } from './api';

export async function invoke<T = unknown>(
  cmd: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  switch (cmd) {
    case 'get_intraday': {
      const code = String(args.code ?? '');
      const market = String(args.market ?? 'CN');
      return (await mobileApi.fetchIntraday(code, market)) as T;
    }
    case 'get_kline': {
      const code = String(args.code ?? '');
      const market = String(args.market ?? 'CN');
      const period = String(args.period ?? 'daily');
      const count = typeof args.count === 'number' && args.count > 0 ? args.count : 200;
      const endDate = typeof args.endDate === 'string' && args.endDate ? args.endDate : undefined;
      return (await mobileApi.fetchKline(code, market, period, count, endDate)) as T;
    }
    case 'get_volume_compare': {
      const code = String(args.code ?? '');
      const market = String(args.market ?? 'CN');
      return (await mobileApi.fetchVolumeCompare(code, market)) as T;
    }
    case 'get_historical_intraday': {
      const code = String(args.code ?? '');
      const market = String(args.market ?? 'CN');
      const date = String(args.date ?? '');
      const prevCloseHint =
        typeof args.prevCloseHint === 'number' && Number.isFinite(args.prevCloseHint)
          ? args.prevCloseHint
          : undefined;
      const priorDates = Array.isArray(args.priorDates)
        ? args.priorDates.filter((d): d is string => typeof d === 'string' && d.length > 0)
        : undefined;
      return (await mobileApi.fetchHistMinute(code, market, date, prevCloseHint, priorDates)) as T;
    }
    case 'get_benchmark_intraday': {
      const id = String(args.id ?? '');
      const date = typeof args.date === 'string' && args.date ? args.date : undefined;
      return (await mobileApi.fetchBenchmarkIntraday(id, date)) as T;
    }
    default:
      console.warn(`[mobile-bridge] unhandled invoke command: ${cmd}`);
      return null as T;
  }
}
