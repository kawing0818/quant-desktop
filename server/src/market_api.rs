use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use quant_core::datasource::board_trends::{a_share, ServerPools, ServerTrends};
use quant_core::datasource::hist_minute::{
    attach_historical_volume_compare, fetch_historical_minute, is_hist_minute_complete,
    is_trade_date_closed, should_archive_hist_minute, should_prefer_refetched_hist_minute,
};
use quant_core::datasource::market::clamp_top_n;
use quant_core::datasource::market_clock::{
    beijing_now, beijing_today_dash, current_radar_timing, MarketSession,
};
use quant_core::datasource::{cn_category, DEFAULT_INDEX_CODES, INDEX_POOL_NAMES};
use quant_core::domain::{
    sym_key, BenchmarkIntradayCurve, HistoricalMinuteData, IndexQuote, KLineData, MarketOverview,
    MarketSummary, MinuteData, Quote, StockStrengthRadar, SyncPayload, VolumeCompareData,
};
use quant_core::strategy::{
    is_strategy_eligible, trim_stale_last_close, LiveSignal, MarketRegime, StockPosition,
    NEARBY_MA_PERIODS,
};
use serde::{Deserialize, Serialize};

use crate::auth::{json_error, AuthUser};
use crate::state::AppState;
use crate::strategy_api::{
    collect_intraday_snapshots, load_user_sync_payload, normalize_strategy_preference,
    refresh_signal_minutes, strategy_volume_ratios,
    parse_strategy_preference,
};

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radar: Option<StockStrengthRadar>,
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
    pub ticker_group_mode: String,
    pub ticker_items_per_page: u32,
    pub sector_top_n: usize,
    pub minute_show_nearby_ma: bool,
    pub minute_show_compare_avg5: bool,
    pub chart_compare_market_mode: String,
    pub chart_overlay_market: bool,
    pub ticker_strength_radar: bool,
    pub strategy_preference: String,
}

pub type MobileOverview = MarketSummary;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zz1000_regime: Option<MarketRegime>,
    pub benchmark_regimes: HashMap<String, MarketRegime>,
    pub items: Vec<MobileTickerItem>,
    pub groups: Vec<MobileWatchGroup>,
}

// ── Query Parameters ──

#[derive(Debug, Deserialize)]
pub(crate) struct SymbolQuery {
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

#[derive(Debug, Deserialize)]
pub struct BenchmarkIdQuery {
    pub id: String,
    #[serde(default)]
    pub date: Option<String>,
}

fn default_direction() -> String {
    "up".to_string()
}

pub(crate) fn default_market() -> String {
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

fn intraday_ttl(session: MarketSession) -> Duration {
    if session.is_trading() {
        Duration::from_secs(5)
    } else {
        match session {
            MarketSession::PreOpen => Duration::from_secs(15),
            MarketSession::LunchBreak => Duration::from_secs(30),
            _ => Duration::from_secs(120),
        }
    }
}

fn kline_ttl(session: MarketSession) -> Duration {
    if session.is_trading() {
        Duration::from_secs(30)
    } else {
        match session {
            MarketSession::PreOpen | MarketSession::LunchBreak => Duration::from_secs(120),
            _ => Duration::from_secs(300),
        }
    }
}

fn normalize_archive_symbol(code: &str, market: &str) -> String {
    let trimmed = code.trim();
    let stripped = trimmed.strip_prefix("s_").unwrap_or(trimmed);
    format!("{}:{}", market.trim().to_uppercase(), stripped)
}

// ── Sync Payload Extraction ──

#[derive(Debug, Clone)]
struct ParsedUserFeedPrefs {
    settings: MobileTickerSettings,
    ticker_show_indices: bool,
    index_codes: Vec<String>,
    ticker_nearby_ma_threshold: f64,
    watch_groups: Vec<MobileWatchGroup>,
}

fn parse_user_feed_prefs(payload: &SyncPayload) -> ParsedUserFeedPrefs {
    let get_str = |k: &str| -> Option<&str> { payload.settings.get(k).map(String::as_str) };

    let theme = match get_str("theme") {
        Some("dark") => "dark",
        Some("light") => "light",
        _ => "system",
    }
    .to_string();

    let color_scheme = match get_str("color_scheme") {
        Some("us") => "us",
        _ => "cn",
    }
    .to_string();

    let ticker_chart_enabled = match get_str("ticker_chart_mode") {
        Some("off") | None => false,
        Some(_) => true,
    };

    let ticker_chart_style = match get_str("ticker_chart_style") {
        Some("plain") => "plain",
        _ => "axis",
    }
    .to_string();

    let ticker_show_overview = get_str("ticker_show_overview") == Some("1");
    let ticker_show_turnover_delta = get_str("ticker_show_turnover_delta") == Some("1");
    let ticker_show_indices = get_str("ticker_show_indices") == Some("1");
    let minute_show_nearby_ma = get_str("minute_show_nearby_ma") != Some("0");
    let minute_show_compare_avg5 = get_str("minute_show_compare_avg5") != Some("0");
    let chart_compare_market_mode = match get_str("chart_compare_market_mode") {
        Some("weighted") => "weighted",
        _ => "leading",
    }
    .to_string();
    let chart_overlay_market = get_str("chart_overlay_market") == Some("1");
    let ticker_strength_radar = get_str("ticker_strength_radar") != Some("0");
    let strategy_preference = get_str("strategy_preference")
        .map(normalize_strategy_preference)
        .unwrap_or("balanced")
        .to_string();

    let ticker_nearby_ma_mode = match get_str("ticker_nearby_ma_mode") {
        Some("nearby") => "nearby",
        Some("always") => "always",
        _ => "off",
    }
    .to_string();

    let ticker_signal_mode = match get_str("ticker_signal_mode") {
        Some("off") => "off",
        Some("always") => "always",
        _ => "active",
    }
    .to_string();

    let ticker_signal_alert_mode = match get_str("ticker_signal_alert_mode") {
        Some("off") => "off",
        Some("actionable") => "actionable",
        _ => "strong",
    }
    .to_string();

    let ticker_group_mode = match get_str("ticker_group_mode") {
        Some("group") => "group",
        _ => "stage",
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

    let sector_top_n = get_str("sector_top_n")
        .and_then(|s| s.parse::<usize>().ok())
        .map(clamp_top_n)
        .unwrap_or(5);

    let index_codes: Vec<String> = get_str("index_codes")
        .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_INDEX_CODES.iter().map(|s| (*s).to_string()).collect());

    let watch_items = &payload.watchlist.items;
    let known_stock_keys: std::collections::HashSet<String> = watch_items
        .iter()
        .map(|it| format!("stock:{}", sym_key(&it.market, &it.code)))
        .collect();

    let mut parsed_groups: Vec<(i32, usize, MobileWatchGroup)> = payload
        .watchlist
        .groups
        .iter()
        .enumerate()
        .map(|(idx, g)| {
            let keys: Vec<String> = g
                .members
                .iter()
                .filter_map(|(code, market)| {
                    let key = format!("stock:{}", sym_key(market, code));
                    known_stock_keys.contains(&key).then_some(key)
                })
                .collect();
            (g.sort_order, idx, MobileWatchGroup { name: g.name.clone(), keys })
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
                .map(|it| format!("stock:{}", sym_key(&it.market, &it.code)))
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
            ticker_group_mode,
            ticker_items_per_page,
            sector_top_n,
            minute_show_nearby_ma,
            minute_show_compare_avg5,
            chart_compare_market_mode,
            chart_overlay_market,
            ticker_strength_radar,
            strategy_preference,
        },
        ticker_show_indices,
        index_codes,
        ticker_nearby_ma_threshold,
        watch_groups,
    }
}

// ── Nearby MA Computation (mirrors src/utils/nearbyMa.ts) ──

fn is_index_ticker_item(code: &str, is_index: bool) -> bool {
    if is_index {
        return true;
    }
    let stripped = code.strip_prefix("s_").unwrap_or(code);
    cn_category(stripped) == "ZS"
}

fn compute_nearby_ma_from_sums(
    sums: [Option<f64>; 6],
    current_price: f64,
    mode: &str,
    threshold_pct: f64,
) -> Option<MobileNearbyMa> {
    if mode == "off" || !current_price.is_finite() || current_price <= 0.0 {
        return None;
    }

    let mut best: Option<(u32, usize, f64, f64)> = None; // (period, color_idx, value, abs_price_diff)
    for (color_idx, (&period, prior_sum)) in NEARBY_MA_PERIODS.iter().zip(sums.iter()).enumerate()
    {
        let Some(ps) = prior_sum else {
            continue;
        };
        let value = (current_price + ps) / period as f64;
        if !value.is_finite() || value <= 0.0 {
            continue;
        }
        let diff = (value - current_price).abs();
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

    // Zero-allocation fast path when `daily_bars` is already strictly ascending,
    // unique, strictly `< today_bj`, and all closes are finite positive values.
    let mut is_clean = true;
    let mut prev_day: Option<&str> = None;
    for bar in daily_bars {
        if bar.date.len() < 10 || !bar.close.is_finite() || bar.close <= 0.0 {
            is_clean = false;
            break;
        }
        let day = &bar.date[..10];
        if day >= today_bj {
            is_clean = false;
            break;
        }
        if let Some(pd) = prev_day {
            if pd >= day {
                is_clean = false;
                break;
            }
        }
        prev_day = Some(day);
    }

    let sums: [Option<f64>; 6] = if is_clean {
        let mut effective_len = daily_bars.len();
        if let Some(pc) = prev_close {
            if effective_len >= 2 && pc.is_finite() && pc > 0.0 {
                let last_close = daily_bars[effective_len - 1].close;
                let second_last = daily_bars[effective_len - 2].close;
                let err_last = (last_close - pc).abs();
                let err_second = (second_last - pc).abs();
                if err_second <= pc * 0.001 && err_last > err_second {
                    effective_len -= 1;
                }
            }
        }
        let mut s = [None; 6];
        for (idx, &period) in NEARBY_MA_PERIODS.iter().enumerate() {
            let need = (period as usize).saturating_sub(1);
            if effective_len >= need {
                s[idx] = Some(
                    daily_bars[effective_len - need..effective_len]
                        .iter()
                        .map(|b| b.close)
                        .sum(),
                );
            }
        }
        s
    } else {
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

        if let Some(pc) = prev_close {
            trim_stale_last_close(&mut prior, |c| *c, pc);
        }

        let mut s = [None; 6];
        for (idx, &period) in NEARBY_MA_PERIODS.iter().enumerate() {
            let need = (period as usize).saturating_sub(1);
            if prior.len() >= need {
                s[idx] = Some(prior[prior.len() - need..].iter().sum());
            }
        }
        s
    };

    compute_nearby_ma_from_sums(sums, current_price, mode, threshold_pct)
}

// ── Cached Upstream Fetch Helpers ──

async fn fetch_indices_cached(state: &AppState, session: MarketSession) -> Arc<Vec<IndexQuote>> {
    let key = "indices:all";
    if let Some(cached) = state.market_cache.get_arc::<Vec<IndexQuote>>(key) {
        return cached;
    }
    let Some(source) = state.ds_manager.active_source() else {
        return Arc::new(Vec::new());
    };
    match source.fetch_indices().await {
        Ok(list) if !list.is_empty() => {
            let arc = Arc::new(list);
            state.market_cache.set_arc(
                key.to_string(),
                Duration::from_secs(session.recommended_interval()),
                Arc::clone(&arc),
            );
            arc
        }
        _ => Arc::new(Vec::new()),
    }
}

pub(crate) async fn fetch_quotes_cached(
    state: &AppState,
    market: &str,
    codes: &[String],
    session: MarketSession,
) -> Arc<Vec<Quote>> {
    if codes.is_empty() {
        return Arc::new(Vec::new());
    }
    let mut sorted = codes.to_vec();
    sorted.sort();
    sorted.dedup();
    let key = format!("quotes:{}:{}", market, sorted.join(","));
    if let Some(cached) = state.market_cache.get_arc::<Vec<Quote>>(&key) {
        return cached;
    }
    let Some(source) = state.ds_manager.active_source() else {
        return Arc::new(Vec::new());
    };
    match source.fetch_realtime(&sorted, market).await {
        Ok(list) if !list.is_empty() => {
            let arc = Arc::new(list);
            state.market_cache.set_arc(
                key,
                Duration::from_secs(session.recommended_interval()),
                Arc::clone(&arc),
            );
            arc
        }
        _ => Arc::new(Vec::new()),
    }
}

async fn fetch_intraday_cached(
    state: &AppState,
    code: &str,
    market: &str,
    session: MarketSession,
    include_leading: bool,
) -> Arc<Vec<MinuteData>> {
    let want_leading =
        include_leading && quant_core::datasource::leading::is_cn_index(code, market);
    let key = if want_leading {
        format!("intraday_lead:{}:{}", market, code)
    } else {
        format!("intraday:{}:{}", market, code)
    };
    if let Some(cached) = state.market_cache.get_arc::<Vec<MinuteData>>(&key) {
        return cached;
    }

    let fetch_bars = state
        .ds_manager
        .fetch_minute_with_fallback(code, market, |_, _, _| {});

    let fetch_leading = async {
        if !want_leading {
            return None;
        }
        state
            .leading_client
            .fetch_leading(code, market)
            .await
            .ok()
            .flatten()
    };

    let (mut data, leading_curve) = tokio::join!(fetch_bars, fetch_leading);
    if data.is_empty() {
        return Arc::new(data);
    }
    if let Some(curve) = leading_curve {
        quant_core::datasource::leading::attach_leading_prices(&mut data, &curve);
    }
    let arc = Arc::new(data);
    state
        .market_cache
        .set_arc(key, intraday_ttl(session), Arc::clone(&arc));
    arc
}

async fn fetch_kline_cached(
    state: &AppState,
    code: &str,
    market: &str,
    period: &str,
    end_date: Option<&str>,
    count: Option<u32>,
    session: MarketSession,
) -> Arc<Vec<KLineData>> {
    let key = format!(
        "kline:{}:{}:{}:{}:{}",
        market,
        code,
        period,
        end_date.unwrap_or(""),
        count.unwrap_or(120)
    );
    if let Some(cached) = state.market_cache.get_arc::<Vec<KLineData>>(&key) {
        return cached;
    }
    let data = state
        .ds_manager
        .fetch_kline_with_fallback(code, market, period, end_date, count, 2, |_, _, _| {})
        .await;
    let arc = Arc::new(data);
    if !arc.is_empty() {
        state
            .market_cache
            .set_arc(key, kline_ttl(session), Arc::clone(&arc));
    }
    arc
}

async fn fetch_overview_summary_cached(
    state: &AppState,
    session: MarketSession,
) -> Option<MobileOverview> {
    let max_age = Duration::from_secs(session.overview_interval());
    Some(
        state
            .overview_client
            .fetch_summary_cached(max_age, |_, _| {})
            .await,
    )
}

// ── Route Handlers ──

pub async fn ticker_feed(State(state): State<AppState>, user: AuthUser) -> Response {
    let session = MarketSession::current();
    let payload = load_user_sync_payload(&state, user.user_id);
    let prefs = parse_user_feed_prefs(&payload);

    // Group stock codes by market for batch quote fetching
    let mut by_market: HashMap<String, Vec<String>> = HashMap::new();
    for item in &payload.watchlist.items {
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
            Arc::new(Vec::new())
        }
    };
    let quotes_fut = async {
        let mut map: HashMap<String, Quote> = HashMap::new();
        for (mkt, codes) in &by_market {
            let fetched = fetch_quotes_cached(&state, mkt, codes, session).await;
            for q in fetched.iter() {
                map.insert(format!("{}:{}", q.market, q.code), q.clone());
            }
        }
        map
    };

    let (overview, indices_list, quote_map) = tokio::join!(overview_fut, indices_fut, quotes_fut);

    let index_map: HashMap<&str, &IndexQuote> = indices_list
        .iter()
        .map(|idx| (idx.code.as_str(), idx))
        .collect();
    let index_name_map: HashMap<&str, &str> = INDEX_POOL_NAMES.iter().copied().collect();

    let mut items: Vec<MobileTickerItem> = Vec::new();

    if prefs.ticker_show_indices {
        for raw_code in &prefs.index_codes {
            let normalized = raw_code.strip_prefix("s_").unwrap_or(raw_code).to_string();
            let q = index_map
                .get(normalized.as_str())
                .or_else(|| index_map.get(raw_code.as_str()))
                .copied();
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
                radar: None,
            });
        }
    }

    for entry in &payload.watchlist.items {
        let qkey = sym_key(&entry.market, &entry.code);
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
            radar: None,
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
    let today_bj = beijing_today_dash();
    if prefs.settings.ticker_nearby_ma_mode != "off" && !items.is_empty() {
        let candidates: Vec<(usize, &str, &str, Option<f64>)> = items
            .iter()
            .enumerate()
            .filter(|(_, it)| !is_index_ticker_item(&it.code, it.kind == "index") && it.price.is_some())
            .map(|(idx, it)| (idx, it.code.as_str(), it.market.as_str(), it.prev_close))
            .collect();

        let precomputed = state
            .strategy_engine
            .get_nearby_ma_prior_sums(&candidates, &today_bj);

        let mut ma_misses: Vec<(usize, String, String)> = Vec::new();
        for (idx, sums_opt) in precomputed {
            if let Some(sums) = sums_opt {
                let it = &mut items[idx];
                if let Some(price) = it.price {
                    it.nearby_ma = compute_nearby_ma_from_sums(
                        sums,
                        price,
                        &prefs.settings.ticker_nearby_ma_mode,
                        prefs.ticker_nearby_ma_threshold,
                    );
                }
                continue;
            }
            let kline_key = format!("kline:{}:{}:daily::130", items[idx].market, items[idx].code);
            if let Some(bars) = state.market_cache.get_arc::<Vec<KLineData>>(&kline_key) {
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
            } else {
                ma_misses.push((idx, items[idx].code.clone(), items[idx].market.clone()));
            }
        }

        if !ma_misses.is_empty() {
            let mut ma_futs = Vec::with_capacity(ma_misses.len());
            for (idx, code, market) in ma_misses {
                let st = state.clone();
                ma_futs.push((
                    idx,
                    tokio::spawn(async move {
                        fetch_kline_cached(&st, &code, &market, "daily", None, Some(130), session)
                            .await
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
    }

    // Unified strategy live signals (A-shares + CN ETFs, with objective strength context) + positions
    let positions = payload.positions.unwrap_or_default();
    let positions_map: HashMap<String, StockPosition> = positions
        .into_iter()
        .map(|p| (sym_key(&p.market, &p.code), p))
        .collect();

    let strategy_entries: Vec<(String, String, String)> = items
        .iter()
        .filter(|it| it.kind == "stock" && is_strategy_eligible(&it.code, &it.market))
        .map(|it| (it.code.clone(), it.market.clone(), it.name.clone()))
        .collect();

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
    for it in &items {
        if it.kind != "stock" {
            continue;
        }
        if let Some(vr) = it.volume_ratio {
            volume_ratios.insert(sym_key(&it.market, &it.code), vr);
        }
    }
    if !prefs.settings.ticker_show_turnover_delta && session.is_trading() {
        let pairs: Vec<_> = strategy_entries
            .iter()
            .map(|(code, market, _)| (code.clone(), market.clone()))
            .collect();
        volume_ratios = strategy_volume_ratios(&state, &pairs).await;
    }
    let intraday_map = collect_intraday_snapshots(
        &state,
        items
            .iter()
            .filter(|it| it.kind == "stock")
            .map(|it| (it.code.clone(), it.market.clone())),
        &volume_ratios,
        &today_bj,
    );

    if !strategy_entries.is_empty() {
        let strategy_pairs: Vec<(String, String)> = strategy_entries
            .iter()
            .map(|(code, market, _)| (code.clone(), market.clone()))
            .collect();
        let live_strength_quotes = state
            .strategy_engine
            .get_fresh_live_strength_quotes(
                &state,
                &strategy_pairs,
                &prefs.settings.chart_compare_market_mode,
            )
            .await;
        let user_pref = parse_strategy_preference(&prefs.settings.strategy_preference);

        state
            .strategy_engine
            .ensure_warmup_background(&state, strategy_entries.clone());

        let live_signals = state.strategy_engine.evaluate_live_signals_for_user(
            user.user_id,
            &strategy_entries,
            &quote_map,
            &positions_map,
            market_up,
            market_down,
            &volume_ratios,
            &intraday_map,
            user_pref,
            &live_strength_quotes,
            current_radar_timing(),
            false,
        );

        refresh_signal_minutes(&state, &live_signals);

        for it in &mut items {
            if it.kind != "stock" {
                continue;
            }
            let sk = sym_key(&it.market, &it.code);
            it.signal = live_signals.get(&sk).cloned();
        }
    }

    // Attach positions to all non-index stock items (including ETF/LOF/HK/US),
    // independent of whether any strategy-eligible entries exist.
    for it in &mut items {
        if it.kind != "stock" {
            continue;
        }
        let sk = sym_key(&it.market, &it.code);
        it.position = positions_map.get(&sk).cloned();
    }

    let benchmark_regimes = state.strategy_engine.get_benchmark_regimes();
    let zz1000_regime = benchmark_regimes.get("sh000852").copied();

    let feed = MobileTickerFeed {
        session: session_label(session).to_string(),
        recommended_interval_ms: session.recommended_interval() * 1000,
        server_time: Utc::now().timestamp_millis(),
        settings: prefs.settings,
        overview,
        zz1000_regime,
        benchmark_regimes,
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

    if let Some(cached) = state.market_cache.get_arc::<MarketOverview>(&cache_key) {
        return (StatusCode::OK, Json(&*cached)).into_response();
    }

    let overview = state
        .overview_client
        .fetch_overview(direction, top_n, |section, e| {
            tracing::warn!("market_overview {} failed: {}", section, e);
        })
        .await;

    let ttl = Duration::from_secs(session.overview_interval().min(60));
    let arc = Arc::new(overview);
    state.market_cache.set_arc(cache_key, ttl, Arc::clone(&arc));

    (StatusCode::OK, Json(&*arc)).into_response()
}

pub async fn market_sparkline(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<SymbolQuery>,
) -> Response {
    let session = MarketSession::current();
    let bars = fetch_intraday_cached(&state, &q.code, &q.market, session, false).await;
    (StatusCode::OK, Json(&*bars)).into_response()
}

pub async fn market_intraday(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<SymbolQuery>,
) -> Response {
    let session = MarketSession::current();
    let bars = fetch_intraday_cached(&state, &q.code, &q.market, session, true).await;
    (StatusCode::OK, Json(&*bars)).into_response()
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
    (StatusCode::OK, Json(&*bars)).into_response()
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
    let now = beijing_now();
    let date_closed = is_trade_date_closed(date, now);
    let paid = state.paid_hist.is_configured().then_some(&state.paid_hist);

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

    // 1. Fetch target day. Archive is only consulted for closed sessions; incomplete
    // closed-day rows self-heal from upstream instead of being served forever.
    let mut target = if date_closed {
        match state
            .db
            .get_archived_hist_minute(&archive_symbol, &q.code, &q.market, date)
        {
            Ok(Some(mut archived)) => {
                if archived.prev_close.is_none() {
                    archived.prev_close = q.prev_close.filter(|v| v.is_finite() && *v > 0.0);
                }
                if is_hist_minute_complete(&archived.bars) {
                    archived
                } else {
                    tracing::info!(
                        "archived hist-minute incomplete for {} {} ({} bars), attempting repair",
                        archive_symbol,
                        date,
                        archived.bars.len()
                    );
                    match fetch_historical_minute(
                        &q.code,
                        &q.market,
                        date,
                        q.prev_close.or(archived.prev_close),
                        paid,
                    )
                    .await
                    {
                        Ok(Some(fresh))
                            if should_prefer_refetched_hist_minute(&archived, &fresh) =>
                        {
                            if should_archive_hist_minute(&fresh, now) {
                                if let Err(e) =
                                    state.db.store_archived_hist_minute(&archive_symbol, &fresh)
                                {
                                    tracing::warn!(
                                        "failed to store repaired hist-minute archive for {} {}: {}",
                                        archive_symbol,
                                        date,
                                        e
                                    );
                                }
                            }
                            fresh
                        }
                        _ => archived,
                    }
                }
            }
            _ => match fetch_historical_minute(&q.code, &q.market, date, q.prev_close, paid).await {
                Ok(Some(data)) => {
                    if should_archive_hist_minute(&data, now) {
                        if let Err(e) = state.db.store_archived_hist_minute(&archive_symbol, &data) {
                            tracing::warn!(
                                "failed to store hist-minute archive for {} {}: {}",
                                archive_symbol,
                                date,
                                e
                            );
                        }
                    }
                    data
                }
                Ok(None) => {
                    return (StatusCode::OK, Json(None::<HistoricalMinuteData>)).into_response()
                }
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
            },
        }
    } else {
        match fetch_historical_minute(&q.code, &q.market, date, q.prev_close, paid).await {
            Ok(Some(data)) => data,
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
    };

    // 2. Attach historical 今昨成交比 (+ 5日均量) checking SQLite archive first, fetching missing via TDX batch
    if !prior_dates.is_empty() {
        let mut archived_priors: Vec<(String, Vec<MinuteData>)> =
            Vec::with_capacity(prior_dates.len());
        for pd in &prior_dates {
            if let Ok(Some(archived_prior)) = state
                .db
                .get_archived_hist_minute(&archive_symbol, &q.code, &q.market, pd)
            {
                if is_hist_minute_complete(&archived_prior.bars) {
                    archived_priors.push((archived_prior.date, archived_prior.bars));
                }
            }
        }
        let fetched_priors = attach_historical_volume_compare(
            &mut target,
            &q.code,
            &q.market,
            &prior_dates,
            archived_priors,
        )
        .await;
        for (_, item) in fetched_priors {
            if should_archive_hist_minute(&item, now) {
                let _ = state.db.store_archived_hist_minute(&archive_symbol, &item);
            }
        }
    }

    (StatusCode::OK, Json(Some(target))).into_response()
}

pub async fn market_benchmark_intraday(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<BenchmarkIdQuery>,
) -> Response {
    match state
        .board_client
        .fetch_market_intraday(&q.id, &state.leading_client, q.date.as_deref())
        .await
    {
        Ok(curve) => (StatusCode::OK, Json(curve)).into_response(),
        Err(e) => {
            tracing::warn!("benchmark_intraday failed ({}): {}", q.id, e);
            (StatusCode::OK, Json(None::<BenchmarkIntradayCurve>)).into_response()
        }
    }
}


#[derive(Default)]
pub struct BoardCache {
    client: ServerTrends,
    pools: Option<ServerPools>,
    saved: Option<ServerPools>,
}

const BOARD_POOLS: &str = "board_trend_pools";

impl BoardCache {
    fn restore(&mut self, state: &AppState) -> Result<(), String> {
        if self.pools.is_none() {
            let raw = state.db.get_meta(BOARD_POOLS).map_err(|e| e.to_string())?;
            let pools = raw.as_deref().map(serde_json::from_str::<ServerPools>)
                .transpose().map_err(|e| e.to_string())?.unwrap_or_default();
            self.saved = Some(pools.clone());
            self.pools = Some(pools);
        }
        Ok(())
    }

    fn save(&mut self, state: &AppState) -> Result<(), String> {
        if self.pools != self.saved {
            let raw = serde_json::to_string(&self.pools).map_err(|e| e.to_string())?;
            state.db.set_meta(BOARD_POOLS, &raw).map_err(|e| e.to_string())?;
            self.saved.clone_from(&self.pools);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct BoardRequest {
    stock: Option<String>,
    #[serde(default)]
    refresh: bool,
    pin: Option<(String, bool)>,
}

pub async fn board_trends(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<BoardRequest>,
) -> Response {
    if req.stock.as_deref().is_some_and(|s| !a_share(s)) {
        return json_error(StatusCode::BAD_REQUEST, "仅支持 A 股关联板块");
    }
    let Ok(mut guard) = tokio::time::timeout(Duration::from_secs(8), state.board_trends.lock()).await else {
        return json_error(StatusCode::SERVICE_UNAVAILABLE, "板块行情繁忙，请稍后重试");
    };
    let cache = &mut *guard;
    if let Err(err) = cache.restore(&state) {
        tracing::warn!("board pool read failed: {err}");
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "板块设置读取失败");
    }
    let result = cache.client.snapshot(cache.pools.as_mut().unwrap(), user.user_id,
        req.stock.as_deref(), req.refresh, req.pin).await;
    if let Err(err) = cache.save(&state) {
        tracing::warn!("board pool write failed: {err}");
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "板块设置保存失败");
    }
    match result {
        Ok(data) => ([("cache-control", "private, no-store")], Json(data)).into_response(),
        Err(err) => json_error(StatusCode::BAD_REQUEST, &err),
    }
}

pub fn spawn_board_tracker(state: AppState) {
    tokio::spawn(async move {
        loop {
            if MarketSession::current().is_trading() {
                let mut guard = state.board_trends.lock().await;
                let cache = &mut *guard;
                if let Err(err) = cache.restore(&state) {
                    tracing::warn!("board pool read failed: {err}");
                } else {
                    cache.client.track(cache.pools.as_mut().unwrap()).await;
                    if let Err(err) = cache.save(&state) {
                        tracing::warn!("board pool write failed: {err}");
                    }
                }
            }
            let ms = Utc::now().timestamp_millis().rem_euclid(30_000);
            tokio::time::sleep(Duration::from_millis((30_000 - ms) as u64)).await;
        }
    });
}

// ── Mobile Stock Search & Add to Watchlist ──

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub keyword: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MobileSearchStockResult {
    pub code: String,
    pub market: String,
    pub name: String,
    pub category: String,
    pub price: Option<f64>,
    pub change_pct: Option<f64>,
}

pub async fn market_search(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(q): Query<SearchQuery>,
) -> Response {
    let keyword = q.keyword.trim();
    if keyword.is_empty() {
        return (StatusCode::OK, Json(Vec::<MobileSearchStockResult>::new())).into_response();
    }

    let mut candidates = quant_core::datasource::search::search_cn(&state.ds_manager, keyword).await;
    candidates.truncate(15);

    let cn_codes: Vec<String> = candidates
        .iter()
        .filter(|c| c.market.eq_ignore_ascii_case("CN"))
        .map(|c| c.code.clone())
        .collect();

    let session = MarketSession::current();
    let quote_map: HashMap<String, Quote> = if !cn_codes.is_empty() {
        fetch_quotes_cached(&state, "CN", &cn_codes, session)
            .await
            .iter()
            .map(|q| (sym_key(&q.market, &q.code), q.clone()))
            .collect()
    } else {
        HashMap::new()
    };

    let results: Vec<MobileSearchStockResult> = candidates
        .into_iter()
        .map(|c| {
            let quote = quote_map.get(&sym_key(&c.market, &c.code));
            MobileSearchStockResult {
                code: c.code,
                market: c.market,
                name: c.name,
                category: c.category,
                price: quote.map(|q| q.price),
                change_pct: quote.map(|q| q.change_pct),
            }
        })
        .collect();

    (StatusCode::OK, Json(results)).into_response()
}

#[derive(Debug, Deserialize)]
pub struct AddWatchlistRequest {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
    pub name: String,
    #[serde(default)]
    pub group_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AddWatchlistResponse {
    pub version: i64,
    pub added: bool,
    pub code: String,
    pub market: String,
    pub name: String,
    pub group_name: String,
}

pub async fn watchlist_add(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<AddWatchlistRequest>,
) -> Response {
    let code = req.code.trim();
    let market = if req.market.trim().is_empty() {
        "CN"
    } else {
        req.market.trim()
    };
    let name = req.name.trim();
    if code.is_empty() || name.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "股票代码与名称不能为空");
    }

    match state.db.mutate_user_watchlist_add(
        user.user_id,
        code,
        market,
        name,
        req.group_name.as_deref(),
    ) {
        Ok((version, added, resolved_group)) => (
            StatusCode::OK,
            Json(AddWatchlistResponse {
                version,
                added,
                code: code.to_string(),
                market: market.to_string(),
                name: name.to_string(),
                group_name: resolved_group,
            }),
        )
            .into_response(),
        Err(e) => {
            tracing::error!("watchlist_add failed: {}", e);
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "添加自选失败")
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct WatchlistGroupMemberRequest {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
    pub group_name: String,
    pub member: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WatchlistGroupMemberResponse {
    pub version: i64,
    pub changed: bool,
    pub groups: Vec<String>,
}

pub async fn watchlist_group_member(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<WatchlistGroupMemberRequest>,
) -> Response {
    let code = req.code.trim();
    let market = if req.market.trim().is_empty() {
        "CN"
    } else {
        req.market.trim()
    };
    let group_name = req.group_name.trim();
    if code.is_empty() || group_name.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "股票代码与分组名不能为空");
    }

    match state.db.mutate_user_watchlist_group_member(
        user.user_id,
        code,
        market,
        group_name,
        req.member,
    ) {
        Ok((version, changed, groups)) => (
            StatusCode::OK,
            Json(WatchlistGroupMemberResponse {
                version,
                changed,
                groups,
            }),
        )
            .into_response(),
        Err(msg) => json_error(StatusCode::BAD_REQUEST, &msg),
    }
}

#[derive(Debug, Deserialize)]
pub struct RemoveWatchlistQuery {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RemoveWatchlistResponse {
    pub version: i64,
    pub removed: bool,
}

pub async fn watchlist_remove(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<RemoveWatchlistQuery>,
) -> Response {
    let code = q.code.trim();
    let market = if q.market.trim().is_empty() {
        "CN"
    } else {
        q.market.trim()
    };
    if code.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "股票代码不能为空");
    }

    match state
        .db
        .mutate_user_watchlist_remove(user.user_id, code, market)
    {
        Ok((version, removed)) => (
            StatusCode::OK,
            Json(RemoveWatchlistResponse { version, removed }),
        )
            .into_response(),
        Err(e) => {
            tracing::error!("watchlist_remove failed: {}", e);
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "移出自选失败")
        }
    }
}
