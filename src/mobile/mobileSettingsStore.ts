/**
 * Mobile PWA reactive settings bridge replacing `@/stores/settings` at bundle time
 * (see `vite.mobile.config.ts`).
 *
 * Exposes the exact subset of reactive properties and toggles consumed by desktop chart
 * composables (`useChartCore`, `useChart`, `useMinuteChart`, `useMarketRhythmOverlay`)
 * and toolbar controls (`MinuteSettingToggle`, `DetailChartPane`) with zero Pinia / Tauri overhead.
 */
import { reactive } from 'vue';
import type { MarketCompareMode } from '@/types';

interface MobileChartSettingsState {
  theme: 'dark' | 'light';
  colorScheme: 'cn' | 'us';
  activeDatasource: string;
  minuteShowNearbyMa: boolean;
  minuteShowCompareAvg5: boolean;
  chartCompareMarketMode: MarketCompareMode;
  chartOverlayMarket: boolean;
  tickerStrengthRadar: boolean;
  setMinuteShowNearbyMa: (enabled: boolean) => Promise<void>;
  setMinuteShowCompareAvg5: (enabled: boolean) => Promise<void>;
  setChartCompareMarketMode: (mode: MarketCompareMode) => Promise<void>;
  setChartOverlayMarket: (enabled: boolean) => Promise<void>;
  setTickerStrengthRadar: (enabled: boolean) => Promise<void>;
}

const state: MobileChartSettingsState = reactive({
  theme: 'dark',
  colorScheme: 'cn',
  activeDatasource: 'tencent',
  minuteShowNearbyMa: true,
  minuteShowCompareAvg5: true,
  chartCompareMarketMode: 'leading',
  chartOverlayMarket: false,
  tickerStrengthRadar: true,
  async setMinuteShowNearbyMa(enabled: boolean) {
    state.minuteShowNearbyMa = enabled;
    localNearbyMaOverride = enabled;
  },
  async setMinuteShowCompareAvg5(enabled: boolean) {
    state.minuteShowCompareAvg5 = enabled;
    localCompareAvg5Override = enabled;
  },
  async setChartCompareMarketMode(mode: MarketCompareMode) {
    state.chartCompareMarketMode = mode;
    localMarketModeOverride = mode;
  },
  async setChartOverlayMarket(enabled: boolean) {
    state.chartOverlayMarket = enabled;
    localOverlayMarketOverride = enabled;
  },
  async setTickerStrengthRadar(enabled: boolean) {
    state.tickerStrengthRadar = enabled;
    localStrengthRadarOverride = enabled;
  },
});

let lastSyncedNearbyMa: boolean | undefined;
let lastSyncedCompareAvg5: boolean | undefined;
let lastSyncedMarketMode: MarketCompareMode | undefined;
let lastSyncedOverlayMarket: boolean | undefined;
let lastSyncedStrengthRadar: boolean | undefined;

let localNearbyMaOverride: boolean | null = null;
let localCompareAvg5Override: boolean | null = null;
let localMarketModeOverride: MarketCompareMode | null = null;
let localOverlayMarketOverride: boolean | null = null;
let localStrengthRadarOverride: boolean | null = null;

/**
 * Syncs theme, color scheme, and chart toggle preferences from `MobileApp` into the
 * shared chart store. Local mobile toggles stay sticky across 3s feed polls until the
 * synced desktop setting itself changes.
 */
export function syncMobileChartSettings(next: {
  theme: 'dark' | 'light';
  colorScheme: 'cn' | 'us';
  minuteShowNearbyMa?: boolean;
  minuteShowCompareAvg5?: boolean;
  chartCompareMarketMode?: MarketCompareMode;
  chartOverlayMarket?: boolean;
  tickerStrengthRadar?: boolean;
}): void {
  state.theme = next.theme;
  state.colorScheme = next.colorScheme;

  if (next.minuteShowNearbyMa !== undefined) {
    if (lastSyncedNearbyMa !== next.minuteShowNearbyMa) {
      lastSyncedNearbyMa = next.minuteShowNearbyMa;
      localNearbyMaOverride = null;
    }
    state.minuteShowNearbyMa = localNearbyMaOverride ?? next.minuteShowNearbyMa;
  }

  if (next.minuteShowCompareAvg5 !== undefined) {
    if (lastSyncedCompareAvg5 !== next.minuteShowCompareAvg5) {
      lastSyncedCompareAvg5 = next.minuteShowCompareAvg5;
      localCompareAvg5Override = null;
    }
    state.minuteShowCompareAvg5 = localCompareAvg5Override ?? next.minuteShowCompareAvg5;
  }

  if (next.chartCompareMarketMode !== undefined) {
    if (lastSyncedMarketMode !== next.chartCompareMarketMode) {
      lastSyncedMarketMode = next.chartCompareMarketMode;
      localMarketModeOverride = null;
    }
    state.chartCompareMarketMode = localMarketModeOverride ?? next.chartCompareMarketMode;
  }

  if (next.chartOverlayMarket !== undefined) {
    if (lastSyncedOverlayMarket !== next.chartOverlayMarket) {
      lastSyncedOverlayMarket = next.chartOverlayMarket;
      localOverlayMarketOverride = null;
    }
    state.chartOverlayMarket = localOverlayMarketOverride ?? next.chartOverlayMarket;
  }

  if (next.tickerStrengthRadar !== undefined) {
    if (lastSyncedStrengthRadar !== next.tickerStrengthRadar) {
      lastSyncedStrengthRadar = next.tickerStrengthRadar;
      localStrengthRadarOverride = null;
    }
    state.tickerStrengthRadar = localStrengthRadarOverride ?? next.tickerStrengthRadar;
  }
}

export function useSettingsStore(): MobileChartSettingsState {
  return state;
}
