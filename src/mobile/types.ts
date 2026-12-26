import type {
  MarketCompareMode,
  StockPosition,
  V14Thermometer,
} from '@/types';
import type { TickerGroupMode, TickerSignalAlertMode, TickerSignalMode } from '@/utils/prefs';

export type MarketSession =
  | 'PreOpen'
  | 'MorningTrade'
  | 'LunchBreak'
  | 'AfternoonTrade'
  | 'Closed';

export interface MobileNearbyMa {
  period: number;
  label: string;
  value: number;
  color_index: number;
  distance_pct: number;
  alert_level: number;
}

export interface V14FeedBadge {
  as_of_date: string;
  status: string;
  headline: string;
  order_count: number;
  alert_count: number;
  has_action: boolean;
  tier_label: string;
}

export interface MobileTickerItem {
  key: string;
  kind: 'index' | 'stock';
  code: string;
  market: string;
  name: string;
  price: number | null;
  change: number | null;
  change_pct: number | null;
  prev_close: number | null;
  quote_time: number | null;
  turnover_delta?: number | null;
  volume_ratio?: number | null;
  nearby_ma?: MobileNearbyMa | null;
  position?: StockPosition | null;
  v14_tranche?: string | null;
  v14_alerts?: string[];
}

export interface MobileTickerSettings {
  theme: 'system' | 'dark' | 'light';
  color_scheme: 'cn' | 'us';
  ticker_chart_enabled: boolean;
  ticker_chart_style: 'axis' | 'plain';
  ticker_show_overview: boolean;
  ticker_show_turnover_delta: boolean;
  ticker_nearby_ma_mode: 'off' | 'nearby' | 'always';
  ticker_nearby_ma_threshold?: number;
  ticker_signal_mode?: TickerSignalMode;
  ticker_signal_alert_mode?: TickerSignalAlertMode;
  ticker_group_mode?: TickerGroupMode;
  ticker_items_per_page: number;
  sector_top_n?: number;
  minute_show_nearby_ma?: boolean;
  minute_show_compare_avg5?: boolean;
  chart_compare_market_mode?: MarketCompareMode;
  chart_overlay_market?: boolean;
}

export interface MobileOverview {
  turnover: number;
  turnover_delta: number | null;
  estimated_turnover?: number | null;
  up: number;
  down: number;
  flat: number;
}

export interface MobileWatchGroup {
  name: string;
  keys: string[];
}

export interface MobileTickerFeed {
  session: MarketSession;
  recommended_interval_ms: number;
  server_time: number;
  settings: MobileTickerSettings;
  overview?: MobileOverview | null;
  v14_thermometer?: V14Thermometer | null;
  v14_badge?: V14FeedBadge | null;
  items: MobileTickerItem[];
  groups?: MobileWatchGroup[];
}

export interface AuthUser {
  id: string | number;
  username: string;
}

export interface AuthLoginResponse {
  access_token: string;
  refresh_token: string;
  user: AuthUser;
}

export interface AuthRefreshResponse {
  access_token: string;
  refresh_token: string;
}

export interface MobilePositionMutateResponse {
  version: number;
  position: StockPosition | null;
}

export interface MobileSearchStockResult {
  code: string;
  market: string;
  name: string;
  category: string;
  price?: number | null;
  change_pct?: number | null;
}

export interface MobileWatchlistAddResponse {
  version: number;
  added: boolean;
  code: string;
  market: string;
  name: string;
  group_name: string;
}

export interface MobileWatchlistGroupMemberResponse {
  version: number;
  changed: boolean;
  groups: string[];
}

export interface MobileWatchlistRemoveResponse {
  version: number;
  removed: boolean;
}
