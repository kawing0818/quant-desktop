use std::collections::HashMap;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{FixedOffset, Utc};
use quant_core::datasource::hist_minute::fetch_historical_minute;
use quant_core::datasource::market::{clamp_top_n, reconcile_estimated_turnover};
use quant_core::datasource::market_clock::MarketSession;
use quant_core::datasource::{cn_category, DEFAULT_INDEX_CODES, INDEX_POOL_NAMES};
use quant_core::domain::{
    HistoricalMinuteData, IndexQuote, KLineData, MarketOverview, MarketSummary, MinuteData, Quote,
    VolumeCompareData,
};
use quant_core::strategy::{is_eligible_a_share, LiveSignal, StockPosition};
use serde::{Deserialize, Serialize};

use crate::auth::{json_error, AuthUser};
use crate::state::AppState;
use crate::strategy_api::{compute_vwap_from_bars, extract_user_positions, sym_key};

// ── Mobile Ticker Feed Types (matches src/mobile/types.ts) ──

#[derive(Debug, Clone, Serialize)]
pub struct MobileNearbyMa {
    pub period: u32,
    pub label: String,
    pub value: f64,
    pub color_index: usize,
    pub distance_pct: f64,
    pub alert_level: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct MobileTickerItem {
    pub key: String,
    pub kind: String, // "index" | "stock"
    pub code: String,
    pub market: String,
    pub name: String,
    pub price: Option<f64>,
    pub change: Option<f64>,
    pub change_pct: Option<f64>,
    pub prev_close: Option<f64>,
    pub quote_time: Option<i64>,
    pub turnover_delta: Option<f64>,
    pub volume_ratio: Option<f64>,
    pub nearby_ma: Option<MobileNearbyMa>,
    pub signal: Option<LiveSignal>,
    pub position: Option<StockPosition>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MobileTickerSettings {
    pub theme: String,
    pub color_scheme: String,
    pub ticker_chart_enabled: bool,
    pub ticker_chart_style: String,
    pub ticker_show_overview: bool,
    pub ticker_show_turnover_delta: bool,
    pub ticker_nearby_ma_mode: String,
    pub ticker_signal_mode: String,
    pub ticker_signal_alert_mode: String,
    pub ticker_items_per_page: u32,
    pub ticker_rotate_seconds: u32,
    pub sector_top_n: usize,
    pub minute_show_nearby_ma: bool,
    pub minute_show_compare_avg5: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MobileOverview {
    pub turnover: f64,
    pub turnover_delta: Option<f64>,
    pub estimated_turnover: Option<f64>,
    pub up: u32,
    pub down: u32,
    pub flat: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct MobileWatchGroup {
    pub name: String,
    /// Ordered stock item keys (`"stock:{market}:{code}"`) belonging to this group.
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MobileTickerFeed {
    pub session: String,
    pub recommended_interval_ms: u64,
    pub server_time: i64,
    pub settings: MobileTickerSettings,
    pub overview: Option<MobileOverview>,
    pub items: Vec<MobileTickerItem>,
    pub groups: Vec<MobileWatchGroup>,
}

// ── Query Parameters ──

#[derive(Debug, Deserialize)]
pub struct SymbolQuery {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
}

#[derive(Debug, Deserialize)]
pub struct KlineQuery {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
    #[serde(default = "default_period")]
    pub period: String,
    #[serde(default)]
    pub end_date: Option<String>,
    #[serde(default)]
    pub count: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct HistMinuteQuery {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
    pub date: String,
    #[serde(default)]
    pub prev_close: Option<f64>,
    #[serde(default)]
    pub prior_dates: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct OverviewQuery {
    #[serde(default = "default_direction")]
    pub direction: String,
    #[serde(default)]
    pub top_n: Option<usize>,
}

fn default_direction() -> String {
    "up".to_string()
}

fn default_market() -> String {
    "CN".to_string()
}

fn default_period() -> String {
    "daily".to_string()
}

fn session_label(session: MarketSession) -> &'static str {
    match session {
        MarketSession::PreOpen => "PreOpen",
        MarketSession::MorningTrade => "MorningTrade",
        MarketSession::LunchBreak => "LunchBreak",
        MarketSession::AfternoonTrade => "AfternoonTrade",
        MarketSession::Closed => "Closed",
    }
}

fn quote_ttl(session: MarketSession) -> Duration {
    match session {
        MarketSession::MorningTrade | MarketSession::AfternoonTrade => Duration::from_secs(2),
        MarketSession::PreOpen => Duration::from_secs(5),
        MarketSession::LunchBreak => Duration::from_secs(10),
        MarketSession::Closed => Duration::from_secs(30),
    }
}

fn intraday_ttl(session: MarketSession) -> Duration {
    match session {
        MarketSession::MorningTrade | MarketSession::AfternoonTrade => Duration::from_secs(5),
        MarketSession::PreOpen => Duration::from_secs(15),
        MarketSession::LunchBreak => Duration::from_secs(30),
        MarketSession::Closed => Duration::from_secs(120),
    }
}

fn kline_ttl(session: MarketSession) -> Duration {
    match session {
        MarketSession::MorningTrade | MarketSession::AfternoonTrade => Duration::from_secs(30),
        MarketSession::PreOpen | MarketSession::LunchBreak => Duration::from_secs(120),
        MarketSession::Closed => Duration::from_secs(300),
    }
}

fn beijing_today_dash() -> String {
    let offset = FixedOffset::east_opt(8 * 3600).expect("UTC+8 valid");
    Utc::now().with_timezone(&offset).format("%Y-%m-%d").to_string()
}

fn normalize_archive_symbol(code: &str, market: &str) -> String {
    let trimmed = code.trim();
    let stripped = trimmed.strip_prefix("s_").unwrap_or(trimmed);
    format!("{}:{}", market.trim().to_uppercase(), stripped)
}

// ── Sync Payload Extraction ──

#[derive(Debug, Clone)]
struct SyncWatchEntry {
    code: String,
    market: String,
    name: String,
    ticker_order: i32,
}

#[derive(Debug, Clone)]
struct ParsedUserFeedPrefs {
    settings: MobileTickerSettings,
    ticker_show_indices: bool,
    index_codes: Vec<String>,
    ticker_nearby_ma_threshold: f64,
    watch_items: Vec<SyncWatchEntry>,
    watch_groups: Vec<MobileWatchGroup>,
}

fn parse_user_feed_prefs(payload: Option<&serde_json::Value>) -> ParsedUserFeedPrefs {
    let settings_map = payload
        .and_then(|p| p.get("settings"))
        .and_then(|s| s.as_object());

    let get_str = |k: &str| -> Option<String> {
        settings_map
            .and_then(|m| m.get(k))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    };

    let theme = match get_str("theme").as_deref() {
        Some("dark") => "dark",
        Some("light") => "light",
        _ => "system",
    }
    .to_string();

    let color_scheme = match get_str("color_scheme").as_deref() {
        Some("us") => "us",
        _ => "cn",
    }
    .to_string();

    let ticker_chart_enabled = match get_str("ticker_chart_mode").as_deref() {
        Some("off") | None => false,
        Some(_) => true,
    };

    let ticker_chart_style = match get_str("ticker_chart_style").as_deref() {
        Some("plain") => "plain",
        _ => "axis",
    }
    .to_string();

    let ticker_show_overview = get_str("ticker_show_overview").as_deref() == Some("1");
    let ticker_show_turnover_delta = get_str("ticker_show_turnover_delta").as_deref() == Some("1");
    let ticker_show_indices = get_str("ticker_show_indices").as_deref() == Some("1");
    let minute_show_nearby_ma = get_str("minute_show_nearby_ma").as_deref() != Some("0");
    let minute_show_compare_avg5 = get_str("minute_show_compare_avg5").as_deref() != Some("0");

    let ticker_nearby_ma_mode = match get_str("ticker_nearby_ma_mode").as_deref() {
        Some("nearby") => "nearby",
        Some("always") => "always",
        _ => "off",
    }
    .to_string();

    let ticker_signal_mode = match get_str("ticker_signal_mode").as_deref() {
        Some("off") => "off",
        Some("always") => "always",
        _ => "active",
    }
    .to_string();

    let ticker_signal_alert_mode = match get_str("ticker_signal_alert_mode").as_deref() {
        Some("off") => "off",
        Some("actionable") => "actionable",
        _ => "strong",
    }
    .to_string();

    let ticker_nearby_ma_threshold = get_str("ticker_nearby_ma_threshold")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(2.0);

    let ticker_items_per_page = get_str("ticker_items_per_page")
        .and_then(|s| s.parse::<u32>().ok())
        .map(|n| n.clamp(1, 20))
        .unwrap_or(2);

    let ticker_rotate_seconds = get_str("ticker_rotate_seconds")
        .and_then(|s| s.parse::<u32>().ok())
        .map(|n| n.clamp(1, 60))
        .unwrap_or(3);

    let sector_top_n = get_str("sector_top_n")
        .and_then(|s| s.parse::<usize>().ok())
        .map(clamp_top_n)
        .unwrap_or(5);

    let index_codes: Vec<String> = get_str("index_codes")
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_INDEX_CODES.iter().map(|s| (*s).to_string()).collect());

    let raw_items = payload
        .and_then(|p| {
            p.pointer("/watchlist/items")
                .or_else(|| p.get("items"))
                .and_then(|v| v.as_array())
        })
        .cloned()
        .unwrap_or_default();

    let mut watch_items: Vec<SyncWatchEntry> = raw_items
        .into_iter()
        .filter_map(|v| {
            let code = v.get("code")?.as_str()?.trim().to_string();
            if code.is_empty() {
                return None;
            }
            let market = v
                .get("market")
                .and_then(|m| m.as_str())
                .unwrap_or("CN")
                .to_string();
            let name = v
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or(&code)
                .to_string();
            let ticker_order = v
                .get("ticker_order")
                .and_then(|n| n.as_i64())
                .unwrap_or(0) as i32;
            Some(SyncWatchEntry {
                code,
                market,
                name,
                ticker_order,
            })
        })
        .collect();

    watch_items.sort_by_key(|item| item.ticker_order);

    let known_stock_keys: std::collections::HashSet<String> = watch_items
        .iter()
        .map(|it| format!("stock:{}:{}", it.market, it.code))
        .collect();

    let raw_groups = payload
        .and_then(|p| {
            p.pointer("/watchlist/groups")
                .or_else(|| p.get("groups"))
                .and_then(|v| v.as_array())
        })
        .cloned()
        .unwrap_or_default();

    let mut parsed_groups: Vec<(i32, usize, MobileWatchGroup)> = raw_groups
        .into_iter()
        .enumerate()
        .filter_map(|(idx, g)| {
            let name = g.get("name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let sort_order = g.get("sort_order").and_then(|n| n.as_i64()).unwrap_or(idx as i64) as i32;
            let keys: Vec<String> = g
                .get("members")
                .and_then(|m| m.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|pair| {
                            let tuple = pair.as_array()?;
                            let code = tuple.first()?.as_str()?.trim();
                            let market = tuple.get(1).and_then(|m| m.as_str()).unwrap_or("CN").trim();
                            if code.is_empty() {
                                return None;
                            }
                            let key = format!("stock:{}:{}", market, code);
                            known_stock_keys.contains(&key).then_some(key)
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some((sort_order, idx, MobileWatchGroup { name, keys }))
        })
        .collect();

    parsed_groups.sort_by_key(|(order, idx, _)| (*order, *idx));
    let mut watch_groups: Vec<MobileWatchGroup> =
        parsed_groups.into_iter().map(|(_, _, g)| g).collect();

    // 兼容历史快照（无 groups 字段时回落为单一默认分组）
    if watch_groups.is_empty() && !watch_items.is_empty() {
        watch_groups.push(MobileWatchGroup {
            name: "自选股".to_string(),
            keys: watch_items
                .iter()
                .map(|it| format!("stock:{}:{}", it.market, it.code))
                .collect(),
        });
    }

    ParsedUserFeedPrefs {
        settings: MobileTickerSettings {
            theme,
            color_scheme,
            ticker_chart_enabled,
            ticker_chart_style,
            ticker_show_overview,
            ticker_show_turnover_delta,
            ticker_nearby_ma_mode,
            ticker_signal_mode,
            ticker_signal_alert_mode,
            ticker_items_per_page,
            ticker_rotate_seconds,
            sector_top_n,
            minute_show_nearby_ma,
            minute_show_compare_avg5,
        },
        ticker_show_indices,
        index_codes,
        ticker_nearby_ma_threshold,
        watch_items,
        watch_groups,
    }
}

// ── Nearby MA Computation (mirrors src/utils/nearbyMa.ts) ──

const DAILY_MA_PERIODS: &[u32] = &[5, 10, 20, 30, 60, 120];

fn is_index_ticker_item(code: &str, is_index: bool) -> bool {
    if is_index {
        return true;
    }
    let stripped = code.strip_prefix("s_").unwrap_or(code);
    cn_category(stripped) == "ZS"
}

fn compute_nearby_ma(
    daily_bars: &[KLineData],
    today_bj: &str,
    current_price: f64,
    prev_close: Option<f64>,
    code: &str,
    is_index: bool,
    mode: &str,
    threshold_pct: f64,
) -> Option<MobileNearbyMa> {
    if mode == "off"
        || is_index_ticker_item(code, is_index)
        || !current_price.is_finite()
        || current_price <= 0.0
        || daily_bars.is_empty()
    {
        return None;
    }

    let mut by_day: HashMap<String, f64> = HashMap::new();
    for bar in daily_bars {
        if bar.date.len() < 10 {
            continue;
        }
        let day = &bar.date[..10];
        if day >= today_bj {
            continue;
        }
        if bar.close.is_finite() && bar.close > 0.0 {
            by_day.insert(day.to_string(), bar.close);
        }
    }
    let mut entries: Vec<(String, f64)> = by_day.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut prior: Vec<f64> = entries.into_iter().map(|(_, c)| c).collect();

    if prior.len() >= 2 {
        if let Some(pc) = prev_close.filter(|v| v.is_finite() && *v > 0.0) {
            let last_close = prior[prior.len() - 1];
            let second_last = prior[prior.len() - 2];
            let err_last = (last_close - pc).abs();
            let err_second = (second_last - pc).abs();
            if err_second <= pc * 0.001 && err_last > err_second {
                prior.pop();
            }
        }
    }

    let mut best: Option<(u32, usize, f64, f64)> = None; // (period, color_idx, value, abs_price_diff)
    for &period in DAILY_MA_PERIODS {
        let need = (period as usize).saturating_sub(1);
        if prior.len() < need {
            continue;
        }
        let sum: f64 = current_price + prior[prior.len() - need..].iter().sum::<f64>();
        let value = sum / period as f64;
        if !value.is_finite() || value <= 0.0 {
            continue;
        }
        let diff = (value - current_price).abs();
        let color_idx = DAILY_MA_PERIODS
            .iter()
            .position(|&p| p == period)
            .unwrap_or(0);
        match best {
            Some((bp, _, _, bd)) if diff > bd || (diff == bd && period >= bp) => {}
            _ => best = Some((period, color_idx, value, diff)),
        }
    }

    let (period, color_index, value, _) = best?;
    let distance_pct = ((current_price - value) / value) * 100.0;
    let abs_dist = distance_pct.abs();
    let near = if threshold_pct.is_finite() && threshold_pct > 0.0 {
        threshold_pct
    } else {
        2.0
    };
    let touch = near / 2.0;
    let eps = 1e-9;

    if mode == "nearby" && abs_dist > near + eps {
        return None;
    }

    let alert_level = if abs_dist <= touch + eps { 2 } else { 1 };
    Some(MobileNearbyMa {
        period,
        label: format!("MA{}", period),
        value,
        color_index,
        distance_pct,
        alert_level,
    })
}

// ── Cached Upstream Fetch Helpers ──

async fn fetch_indices_cached(state: &AppState, session: MarketSession) -> Vec<IndexQuote> {
    let key = "indices:all";
    if let Some(cached) = state.market_cache.get::<Vec<IndexQuote>>(key) {
        return cached;
    }
    let Some(source) = state.ds_manager.active_source() else {
        return Vec::new();
    };
    match source.fetch_indices().await {
        Ok(list) if !list.is_empty() => {
            state
                .market_cache
                .set(key.to_string(), quote_ttl(session), &list);
            list
        }
        _ => Vec::new(),
    }
}

async fn fetch_quotes_cached(
    state: &AppState,
    market: &str,
    codes: &[String],
    session: MarketSession,
) -> Vec<Quote> {
    if codes.is_empty() {
        return Vec::new();
    }
    let mut sorted = codes.to_vec();
    sorted.sort();
    sorted.dedup();
    let key = format!("quotes:{}:{}", market, sorted.join(","));
    if let Some(cached) = state.market_cache.get::<Vec<Quote>>(&key) {
        return cached;
    }
    let Some(source) = state.ds_manager.active_source() else {
        return Vec::new();
    };
    match source.fetch_realtime(&sorted, market).await {
        Ok(list) if !list.is_empty() => {
            state.market_cache.set(key, quote_ttl(session), &list);
            list
        }
        _ => Vec::new(),
    }
}

async fn fetch_intraday_cached(
    state: &AppState,
    code: &str,
    market: &str,
    session: MarketSession,
    include_leading: bool,
) -> Vec<MinuteData> {
    let want_leading = include_leading && quant_core::datasource::leading::is_cn_index(code, market);
    let key = if want_leading {
        format!("intraday_lead:{}:{}", market, code)
    } else {
        format!("intraday:{}:{}", market, code)
    };
    if let Some(cached) = state.market_cache.get::<Vec<MinuteData>>(&key) {
        return cached;
    }

    let fetch_bars = async {
        let active_name = state.ds_manager.active_name();
        if let Some(source) = state.ds_manager.get_source(&active_name) {
            if let Ok(data) = source.fetch_minute_data(code, market).await {
                if !data.is_empty() {
                    return data;
                }
            }
        }
        for (name, source) in state.ds_manager.all_sources() {
            if name == active_name {
                continue;
            }
            if let Ok(data) = source.fetch_minute_data(code, market).await {
                if !data.is_empty() {
                    return data;
                }
            }
        }
        Vec::new()
    };

    let fetch_leading = async {
        if !want_leading {
            return None;
        }
        state.leading_client.fetch_leading(code, market).await.ok().flatten()
    };

    let (mut data, leading_curve) = tokio::join!(fetch_bars, fetch_leading);
    if data.is_empty() {
        return data;
    }
    if let Some(curve) = leading_curve {
        quant_core::datasource::leading::attach_leading_prices(&mut data, &curve);
    }
    state.market_cache.set(key, intraday_ttl(session), &data);
    data
}

async fn fetch_kline_cached(
    state: &AppState,
    code: &str,
    market: &str,
    period: &str,
    end_date: Option<&str>,
    count: Option<u32>,
    session: MarketSession,
) -> Vec<KLineData> {
    let key = format!(
        "kline:{}:{}:{}:{}:{}",
        market,
        code,
        period,
        end_date.unwrap_or(""),
        count.unwrap_or(120)
    );
    if let Some(cached) = state.market_cache.get::<Vec<KLineData>>(&key) {
        return cached;
    }
    let active_name = state.ds_manager.active_name();
    let mut active_res = Vec::new();
    if let Some(source) = state.ds_manager.get_source(&active_name) {
        if let Ok(data) = source.fetch_kline(code, market, period, end_date, count).await {
            active_res = data;
            if active_res.len() >= 2 {
                state.market_cache.set(key, kline_ttl(session), &active_res);
                return active_res;
            }
        }
    }
    for (name, source) in state.ds_manager.all_sources() {
        if name == active_name {
            continue;
        }
        if let Ok(data) = source.fetch_kline(code, market, period, end_date, count).await {
            if !data.is_empty() {
                state.market_cache.set(key, kline_ttl(session), &data);
                return data;
            }
        }
    }
    active_res
}

async fn fetch_overview_summary_cached(
    state: &AppState,
    session: MarketSession,
) -> Option<MobileOverview> {
    let max_age = Duration::from_secs(session.overview_interval());
    if let Some(summary) = state.overview_client.cached_summary(max_age) {
        return Some(MobileOverview {
            turnover: summary.turnover,
            turnover_delta: summary.turnover_delta,
            estimated_turnover: summary.estimated_turnover,
            up: summary.up,
            down: summary.down,
            flat: summary.flat,
        });
    }
    let (turnover_res, breadth_res, metrics) = tokio::join!(
        state.overview_client.fetch_total_turnover(),
        state.overview_client.fetch_market_breadth(),
        state.overview_client.fetch_turnover_metrics(),
    );
    let turnover = turnover_res.unwrap_or(0.0);
    let (up, down, flat) = breadth_res.unwrap_or((0, 0, 0));
    let turnover_delta = metrics.delta;
    let estimated_turnover = reconcile_estimated_turnover(metrics.estimated, turnover);
    let summary = MarketSummary {
        turnover,
        turnover_delta,
        estimated_turnover,
        up,
        down,
        flat,
    };
    state.overview_client.store_summary(summary.clone());
    Some(MobileOverview {
        turnover: summary.turnover,
        turnover_delta: summary.turnover_delta,
        estimated_turnover: summary.estimated_turnover,
        up: summary.up,
        down: summary.down,
        flat: summary.flat,
    })
}

// ── Route Handlers ──

pub async fn ticker_feed(State(state): State<AppState>, user: AuthUser) -> Response {
    let session = MarketSession::current();
    let payload_val = state
        .db
        .get_sync_snapshot(user.user_id)
        .ok()
        .flatten()
        .and_then(|row| serde_json::from_str::<serde_json::Value>(&row.payload_json).ok());

    let prefs = parse_user_feed_prefs(payload_val.as_ref());

    // Group stock codes by market for batch quote fetching
    let mut by_market: HashMap<String, Vec<String>> = HashMap::new();
    for item in &prefs.watch_items {
        by_market
            .entry(item.market.clone())
            .or_default()
            .push(item.code.clone());
    }

    // Fetch quotes, indices, overview concurrently
    let overview_fut = async {
        if prefs.settings.ticker_show_overview {
            fetch_overview_summary_cached(&state, session).await
        } else {
            None
        }
    };
    let indices_fut = async {
        if prefs.ticker_show_indices {
            fetch_indices_cached(&state, session).await
        } else {
            Vec::new()
        }
    };
    let quotes_fut = async {
        let mut map: HashMap<String, Quote> = HashMap::new();
        for (mkt, codes) in &by_market {
            let fetched = fetch_quotes_cached(&state, mkt, codes, session).await;
            for q in fetched {
                map.insert(format!("{}:{}", q.market, q.code), q);
            }
        }
        map
    };

    let (overview, indices_list, quote_map) = tokio::join!(overview_fut, indices_fut, quotes_fut);

    let index_map: HashMap<String, IndexQuote> = indices_list
        .into_iter()
        .map(|idx| (idx.code.clone(), idx))
        .collect();
    let index_name_map: HashMap<&str, &str> = INDEX_POOL_NAMES.iter().copied().collect();

    let mut items: Vec<MobileTickerItem> = Vec::new();

    if prefs.ticker_show_indices {
        for raw_code in &prefs.index_codes {
            let normalized = raw_code.strip_prefix("s_").unwrap_or(raw_code).to_string();
            let q = index_map.get(&normalized).or_else(|| index_map.get(raw_code));
            let name = q
                .map(|x| x.name.clone())
                .or_else(|| index_name_map.get(raw_code.as_str()).map(|s| (*s).to_string()))
                .unwrap_or_else(|| normalized.clone());
            let prev_close = q.map(|x| x.price - x.change).filter(|v| v.is_finite() && *v > 0.0);
            items.push(MobileTickerItem {
                key: format!("index:CN:{}", normalized),
                kind: "index".to_string(),
                code: normalized,
                market: "CN".to_string(),
                name,
                price: q.map(|x| x.price),
                change: q.map(|x| x.change),
                change_pct: q.map(|x| x.change_pct),
                prev_close,
                quote_time: None,
                turnover_delta: None,
                volume_ratio: None,
                nearby_ma: None,
                signal: None,
                position: None,
            });
        }
    }

    for entry in &prefs.watch_items {
        let qkey = format!("{}:{}", entry.market, entry.code);
        let q = quote_map.get(&qkey);
        let prev_close = q.map(|x| x.price - x.change).filter(|v| v.is_finite() && *v > 0.0);
        items.push(MobileTickerItem {
            key: format!("stock:{}:{}", entry.market, entry.code),
            kind: "stock".to_string(),
            code: entry.code.clone(),
            market: entry.market.clone(),
            name: q.map(|x| x.name.clone()).unwrap_or_else(|| entry.name.clone()),
            price: q.map(|x| x.price),
            change: q.map(|x| x.change),
            change_pct: q.map(|x| x.change_pct),
            prev_close,
            quote_time: q.map(|x| x.timestamp),
            turnover_delta: None,
            volume_ratio: None,
            nearby_ma: None,
            signal: None,
            position: None,
        });
    }

    // Optional: turnover deltas
    if prefs.settings.ticker_show_turnover_delta && !items.is_empty() {
        let symbols: Vec<(String, String)> = items
            .iter()
            .map(|it| (it.code.clone(), it.market.clone()))
            .collect();
        let deltas = state.volume_compare_client.fetch_ticker_deltas(symbols).await;
        for it in &mut items {
            let k = format!("{}:{}", it.market, it.code);
            if let Some(d) = deltas.get(&k) {
                it.turnover_delta = d.turnover_delta;
                it.volume_ratio = d.volume_ratio;
            }
        }
    }

    // Optional: nearby daily MA (指数不在行情条展示均线警示，跳过日 K 拉取)
    if prefs.settings.ticker_nearby_ma_mode != "off" && !items.is_empty() {
        let today_bj = beijing_today_dash();
        let mut ma_futs = Vec::with_capacity(items.len());
        for (idx, it) in items.iter().enumerate() {
            if is_index_ticker_item(&it.code, it.kind == "index") {
                continue;
            }
            let st = state.clone();
            let code = it.code.clone();
            let market = it.market.clone();
            ma_futs.push((
                idx,
                tokio::spawn(async move {
                    fetch_kline_cached(&st, &code, &market, "daily", None, Some(130), session).await
                }),
            ));
        }
        for (idx, handle) in ma_futs {
            if let Ok(bars) = handle.await {
                let it = &mut items[idx];
                if let Some(price) = it.price {
                    it.nearby_ma = compute_nearby_ma(
                        &bars,
                        &today_bj,
                        price,
                        it.prev_close,
                        &it.code,
                        it.kind == "index",
                        &prefs.settings.ticker_nearby_ma_mode,
                        prefs.ticker_nearby_ma_threshold,
                    );
                }
            }
        }
    }

    // Strategy live signals + positions for eligible A-shares (non-blocking warmup)
    let positions = extract_user_positions(payload_val.as_ref());
    let positions_map: HashMap<String, StockPosition> = positions
        .into_iter()
        .map(|p| (sym_key(&p.market, &p.code), p))
        .collect();

    let a_share_entries: Vec<(String, String, String)> = items
        .iter()
        .filter(|it| it.kind == "stock" && is_eligible_a_share(&it.code, &it.market))
        .map(|it| (it.code.clone(), it.market.clone(), it.name.clone()))
        .collect();

    if !a_share_entries.is_empty() {
        state
            .strategy_engine
            .ensure_warmup_background(&state, a_share_entries.clone());

        let (market_up, market_down) = overview
            .as_ref()
            .map(|o| (o.up, o.down))
            .or_else(|| {
                state
                    .overview_client
                    .cached_summary(Duration::from_secs(session.overview_interval().max(60)))
                    .map(|s| (s.up, s.down))
            })
            .unwrap_or((0, 0));

        let mut volume_ratios: HashMap<String, f64> = HashMap::new();
        let mut vwap_map: HashMap<String, f64> = HashMap::new();
        for it in &items {
            if it.kind != "stock" {
                continue;
            }
            let sk = sym_key(&it.market, &it.code);
            if let Some(vr) = it.volume_ratio {
                volume_ratios.insert(sk.clone(), vr);
            }
            let ik = format!("intraday:{}:{}", it.market, it.code);
            if let Some(bars) = state.market_cache.get::<Vec<MinuteData>>(&ik) {
                if let Some(v) = compute_vwap_from_bars(&bars) {
                    vwap_map.insert(sk, v);
                }
            }
        }

        let live_signals = state.strategy_engine.evaluate_live_signals_for_user(
            user.user_id,
            &a_share_entries,
            &quote_map,
            &positions_map,
            market_up,
            market_down,
            &volume_ratios,
            &vwap_map,
            false,
        );

        for it in &mut items {
            if it.kind != "stock" {
                continue;
            }
            let sk = sym_key(&it.market, &it.code);
            it.signal = live_signals.get(&sk).cloned();
        }
    }

    // Attach positions to all non-index stock items (including ETF/LOF/HK/US),
    // independent of whether any A-share strategy entries exist.
    for it in &mut items {
        if it.kind != "stock" {
            continue;
        }
        let sk = sym_key(&it.market, &it.code);
        it.position = positions_map.get(&sk).cloned();
    }

    let feed = MobileTickerFeed {
        session: session_label(session).to_string(),
        recommended_interval_ms: session.recommended_interval() * 1000,
        server_time: Utc::now().timestamp_millis(),
        settings: prefs.settings,
        overview,
        items,
        groups: prefs.watch_groups,
    };

    (StatusCode::OK, Json(feed)).into_response()
}

pub async fn market_overview(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<OverviewQuery>,
) -> Response {
    let direction = if q.direction == "down" { "down" } else { "up" };
    let top_n = clamp_top_n(q.top_n.unwrap_or(5));
    let session = MarketSession::current();
    let cache_key = format!("overview:{}:{}", direction, top_n);

    if let Some(cached) = state.market_cache.get::<MarketOverview>(&cache_key) {
        return (StatusCode::OK, Json(cached)).into_response();
    }

    let (turnover_res, breadth_res, industry_res, concept_res, metrics) = tokio::join!(
        state.overview_client.fetch_total_turnover(),
        state.overview_client.fetch_market_breadth(),
        state
            .overview_client
            .fetch_sector_ranking("m:90+t:2", direction, top_n),
        state
            .overview_client
            .fetch_concept_ranking(direction, top_n),
        state.overview_client.fetch_turnover_metrics(),
    );

    let turnover = turnover_res.unwrap_or_else(|e| {
        tracing::warn!("market_overview turnover failed: {}", e);
        0.0
    });
    let turnover_delta = metrics.delta;
    let estimated_turnover = reconcile_estimated_turnover(metrics.estimated, turnover);
    let (up, down, flat) = breadth_res.unwrap_or_else(|e| {
        tracing::warn!("market_overview breadth failed: {}", e);
        (0, 0, 0)
    });
    let industry = industry_res.unwrap_or_else(|e| {
        tracing::warn!("market_overview industry failed: {}", e);
        Vec::new()
    });
    let concept = concept_res.unwrap_or_else(|e| {
        tracing::warn!("market_overview concept failed: {}", e);
        Vec::new()
    });

    state.overview_client.store_summary(MarketSummary {
        turnover,
        turnover_delta,
        estimated_turnover,
        up,
        down,
        flat,
    });

    let overview = MarketOverview {
        turnover,
        turnover_delta,
        estimated_turnover,
        up,
        down,
        flat,
        industry,
        concept,
    };

    let ttl = Duration::from_secs(session.overview_interval().min(60));
    state.market_cache.set(cache_key, ttl, &overview);

    (StatusCode::OK, Json(overview)).into_response()
}

pub async fn market_sparkline(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<SymbolQuery>,
) -> Response {
    let session = MarketSession::current();
    let bars = fetch_intraday_cached(&state, &q.code, &q.market, session, false).await;
    (StatusCode::OK, Json(bars)).into_response()
}

pub async fn market_intraday(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<SymbolQuery>,
) -> Response {
    let session = MarketSession::current();
    let bars = fetch_intraday_cached(&state, &q.code, &q.market, session, true).await;
    (StatusCode::OK, Json(bars)).into_response()
}

pub async fn market_kline(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<KlineQuery>,
) -> Response {
    let session = MarketSession::current();
    let bars = fetch_kline_cached(
        &state,
        &q.code,
        &q.market,
        &q.period,
        q.end_date.as_deref(),
        q.count,
        session,
    )
    .await;
    (StatusCode::OK, Json(bars)).into_response()
}

pub async fn market_volume_compare(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<SymbolQuery>,
) -> Response {
    match state
        .volume_compare_client
        .fetch_volume_compare(&q.code, &q.market)
        .await
    {
        Ok(data) => (StatusCode::OK, Json(data)).into_response(),
        Err(e) => {
            tracing::warn!("volume_compare failed ({}:{}): {}", q.market, q.code, e);
            (StatusCode::OK, Json(None::<VolumeCompareData>)).into_response()
        }
    }
}

pub async fn market_hist_minute(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<HistMinuteQuery>,
) -> Response {
    let date = q.date.trim();
    if date.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "缺少日期参数 date");
    }

    let archive_symbol = normalize_archive_symbol(&q.code, &q.market);

    // Parse up to 4 prior trading dates (comma-separated "YYYY-MM-DD,...") for historical 今昨成交比 + 5日均量
    let prior_dates: Vec<String> = q
        .prior_dates
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| s.len() == 10 && s.as_str() < date)
        .take(4)
        .collect();

    // 1. Fetch target day (SQLite archive first, otherwise multi-tier chain + read-through cache)
    let mut target = match state
        .db
        .get_archived_hist_minute(&archive_symbol, &q.code, &q.market, date)
    {
        Ok(Some(mut archived)) => {
            if archived.prev_close.is_none() {
                archived.prev_close = q.prev_close.filter(|v| v.is_finite() && *v > 0.0);
            }
            archived
        }
        _ => {
            let paid = state.paid_hist.is_configured().then_some(&state.paid_hist);
            match fetch_historical_minute(&q.code, &q.market, date, q.prev_close, paid).await {
                Ok(Some(data)) => {
                    if let Err(e) = state.db.store_archived_hist_minute(&archive_symbol, &data) {
                        tracing::warn!(
                            "failed to store hist-minute archive for {} {}: {}",
                            archive_symbol,
                            date,
                            e
                        );
                    }
                    data
                }
                Ok(None) => return (StatusCode::OK, Json(None::<HistoricalMinuteData>)).into_response(),
                Err(e) => {
                    tracing::warn!(
                        "hist-minute fetch failed for {}:{} {}: {}",
                        q.market,
                        q.code,
                        date,
                        e
                    );
                    return (StatusCode::OK, Json(None::<HistoricalMinuteData>)).into_response();
                }
            }
        }
    };

    // 2. Attach historical 今昨成交比 (+ 5日均量) when prior_dates are provided and not already complete
    if !prior_dates.is_empty()
        && !quant_core::datasource::hist_minute::volume_compare_is_complete(
            &target.volume_compare,
            prior_dates.len(),
        )
    {
        let mut prior_bars: Vec<(String, Vec<MinuteData>)> = Vec::with_capacity(prior_dates.len());
        let mut missing_dates: Vec<String> = Vec::new();

        for pd in &prior_dates {
            match state
                .db
                .get_archived_hist_minute(&archive_symbol, &q.code, &q.market, pd)
            {
                Ok(Some(archived_prior)) if !archived_prior.bars.is_empty() => {
                    prior_bars.push((archived_prior.date, archived_prior.bars));
                }
                _ => missing_dates.push(pd.clone()),
            }
        }

        if !missing_dates.is_empty() {
            if let Ok(batch) = quant_core::datasource::tdx::fetch_tdx_history_minutes_batch(
                &q.code,
                &q.market,
                &missing_dates,
            )
            .await
            {
                for (d, item) in batch {
                    let _ = state.db.store_archived_hist_minute(&archive_symbol, &item);
                    prior_bars.push((d, item.bars));
                }
            }
        }

        if let Some(built) = quant_core::datasource::volume_compare::build_compare_from_minute_bars(
            &q.code,
            &target.date,
            &target.bars,
            &prior_bars,
        ) {
            let should_upgrade = target.volume_compare.is_none()
                || built.points.last().and_then(|p| p.avg5_volume).is_some();
            if should_upgrade {
                target.volume_compare = Some(built);
            }
        }
    }

    (StatusCode::OK, Json(Some(target))).into_response()
}
