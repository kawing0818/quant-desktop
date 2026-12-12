/**
 * Mobile PWA reactive settings bridge replacing `@/stores/settings` at bundle time
 * (see `vite.mobile.config.ts`).
 *
 * Exposes the exact subset of reactive properties and toggles consumed by desktop chart
 * composables (`useChartCore`, `useChart`, `useMinuteChart`) and toolbar controls
 * (`MinuteMaToggle`, `CompareAvg5Toggle`) with zero Pinia / Tauri overhead.
 */
import { reactive } from 'vue';

interface MobileChartSettingsState {
  theme: 'dark' | 'light';
  colorScheme: 'cn' | 'us';
  activeDatasource: string;
  minuteShowNearbyMa: boolean;
  minuteShowCompareAvg5: boolean;
  setMinuteShowNearbyMa: (enabled: boolean) => Promise<void>;
  setMinuteShowCompareAvg5: (enabled: boolean) => Promise<void>;
}

const state: MobileChartSettingsState = reactive({
  theme: 'dark',
  colorScheme: 'cn',
  activeDatasource: 'tencent',
  minuteShowNearbyMa: true,
  minuteShowCompareAvg5: true,
  async setMinuteShowNearbyMa(enabled: boolean) {
    state.minuteShowNearbyMa = enabled;
    localNearbyMaOverride = enabled;
  },
  async setMinuteShowCompareAvg5(enabled: boolean) {
    state.minuteShowCompareAvg5 = enabled;
    localCompareAvg5Override = enabled;
  },
});

let lastSyncedNearbyMa: boolean | undefined;
let lastSyncedCompareAvg5: boolean | undefined;
let localNearbyMaOverride: boolean | null = null;
let localCompareAvg5Override: boolean | null = null;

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
}

export function useSettingsStore(): MobileChartSettingsState {
  return state;
}
