use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Emitter, Manager};
use crate::datasource::market_clock::MarketSession;
use crate::domain::{sym_key, IndexQuote, Quote};

/// Quote cache (in-memory + SQLite dual-write)
pub struct QuoteCache {
    quotes: Mutex<HashMap<String, Quote>>,
    indices: Mutex<Vec<IndexQuote>>,
    db: Arc<crate::db::Database>,
}

impl QuoteCache {
    pub fn new(db: Arc<crate::db::Database>) -> Self {
        Self {
            quotes: Mutex::new(HashMap::new()),
            indices: Mutex::new(Vec::new()),
            db,
        }
    }

    /// Restore cache from SQLite (called on startup)
    pub fn restore_from_db(&self) {
        let cached = match self.db.get_cached_quotes() {
            Ok(cached) => cached,
            Err(e) => {
                log::warn!("Failed to restore quote cache from DB: {}", e);
                return;
            }
        };
        let count = cached.len();
        {
            let mut quotes = self.quotes.lock().unwrap_or_else(|e| e.into_inner());
            for q in cached {
                quotes.insert(sym_key(&q.market, &q.code), q);
            }
        }
        if count > 0 {
            log::info!("Restored {} cached quotes from DB", count);
        }
    }

    pub fn update_quotes_memory(&self, quotes: &[Quote]) {
        let mut cache = self.quotes.lock().unwrap_or_else(|e| e.into_inner());
        for q in quotes {
            cache.insert(sym_key(&q.market, &q.code), q.clone());
        }
    }

    pub fn persist_quotes(&self, quotes: &[Quote]) {
        if let Err(e) = self.db.cache_quotes(quotes) {
            log::warn!("Failed to persist quotes to DB: {}", e);
        }
    }

    pub fn get_all_quotes(&self) -> Vec<Quote> {
        let cache = self.quotes.lock().unwrap_or_else(|e| e.into_inner());
        cache.values().cloned().collect()
    }

    pub fn update_indices(&self, indices: Vec<IndexQuote>) {
        *self.indices.lock().unwrap_or_else(|e| e.into_inner()) = indices;
    }

    pub fn get_indices(&self) -> Vec<IndexQuote> {
        self.indices.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Snapshot `(price, volume, turnover)` per symbol for price-change & DB-write detection.
    fn get_quote_fingerprints(&self) -> HashMap<String, (f64, u64, f64)> {
        let cache = self.quotes.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .iter()
            .map(|(k, v)| (k.clone(), (v.price, v.volume, v.turnover)))
            .collect()
    }
}

// ── Adaptive polling constants ──

const PROBE_COUNT: u32 = 3;
const PROBE_INTERVAL: u64 = 2;
const STREAK_THRESHOLD: u32 = 10;
const IDLE_INTERVAL: u64 = 30;
const PRICE_CHANGE_EPSILON: f64 = 0.001;

/// Adaptive polling state machine — detects holidays via price stasis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PollingState {
    Probing { remaining: u32 },
    Normal { unchanged_streak: u32 },
    Idle,
}

impl PollingState {
    fn new() -> Self {
        Self::Probing { remaining: PROBE_COUNT }
    }

    fn on_session_enter(&mut self) {
        *self = Self::Probing { remaining: PROBE_COUNT };
    }

    fn update(&mut self, prices_changed: bool, session: MarketSession) -> u64 {
        match self {
            Self::Probing { remaining } => {
                if prices_changed {
                    log::info!("Probe detected price change — market is open");
                    *self = Self::Normal { unchanged_streak: 0 };
                    return session.recommended_interval();
                }
                *remaining -= 1;
                if *remaining == 0 {
                    log::info!("All probes returned no price change — switching to idle (holiday/closure)");
                    *self = Self::Idle;
                    return IDLE_INTERVAL;
                }
                PROBE_INTERVAL
            }
            Self::Normal { unchanged_streak } => {
                if prices_changed {
                    *unchanged_streak = 0;
                } else {
                    *unchanged_streak += 1;
                    if *unchanged_streak >= STREAK_THRESHOLD {
                        log::info!(
                            "{} consecutive polls with no price change — switching to idle",
                            *unchanged_streak
                        );
                        *self = Self::Idle;
                        return IDLE_INTERVAL;
                    }
                }
                session.recommended_interval()
            }
            Self::Idle => {
                if prices_changed {
                    log::info!("Price change detected in idle mode — resuming normal polling");
                    *self = Self::Normal { unchanged_streak: 0 };
                    return session.recommended_interval();
                }
                IDLE_INTERVAL
            }
        }
    }
}

/// Compare fetched quotes against cached `(price, volume, turnover)` snapshots.
/// Returns `(prices_changed, any_data_changed)`.
fn diff_quotes(
    before: &HashMap<String, (f64, u64, f64)>,
    quotes: &[Quote],
) -> (bool, bool) {
    if before.is_empty() || before.len() != quotes.len() {
        return (true, true);
    }
    let mut prices_changed = false;
    let mut data_changed = false;
    for q in quotes {
        let key = sym_key(&q.market, &q.code);
        match before.get(&key) {
            Some(&(prev_price, prev_vol, prev_turnover)) => {
                if (prev_price - q.price).abs() > PRICE_CHANGE_EPSILON {
                    return (true, true);
                }
                if prev_vol != q.volume || (prev_turnover - q.turnover).abs() > 1.0 {
                    data_changed = true;
                }
            }
            None => {
                prices_changed = true;
                data_changed = true;
                break;
            }
        }
    }
    (prices_changed, data_changed)
}

/// Background polling scheduler
pub struct Scheduler;

impl Scheduler {
    /// Spawn the global single-loop polling task with `tokio::select!` wakeup support.
    /// Each fetch runs in a child task so a panic in one cycle never kills the scheduler.
    pub fn spawn(
        data_manager: Arc<crate::datasource::DataSourceManager>,
        cache: Arc<QuoteCache>,
        db: Arc<crate::db::Database>,
        app_handle: tauri::AppHandle,
    ) {
        tauri::async_runtime::spawn(async move {
            let mut last_session = MarketSession::current();
            let mut state = PollingState::new();
            let mut force = false;

            loop {
                let session = MarketSession::current();
                if session != last_session {
                    if matches!(
                        (last_session, session),
                        (MarketSession::PreOpen, MarketSession::MorningTrade)
                            | (MarketSession::LunchBreak, MarketSession::AfternoonTrade)
                    ) {
                        state.on_session_enter();
                        log::info!("Entering trading session ({:?}), starting probe", session);
                    }
                    last_session = session;
                    if let Err(e) = app_handle.emit(
                        "market-session-changed",
                        serde_json::json!({
                            "session": session.name(),
                            "interval_secs": session.recommended_interval(),
                            "overview_interval_secs": session.overview_interval(),
                        }),
                    ) {
                        log::warn!("Failed to emit market-session-changed: {}", e);
                    }
                }

                let dm = data_manager.clone();
                let c = cache.clone();
                let d = db.clone();
                let ah = app_handle.clone();
                let outcome = match tauri::async_runtime::spawn(async move {
                    Self::fetch_once(&dm, &c, &d, &ah, force).await
                })
                .await
                {
                    Ok(res) => res,
                    Err(join_err) => {
                        log::warn!("Polling fetch task panicked: {}", join_err);
                        None
                    }
                };

                let new_interval = match (outcome, session.is_trading()) {
                    (Some(prices_changed), true) => state.update(prices_changed, session),
                    _ => session.recommended_interval(),
                };

                // Sleep full duration unless woken early by a datasource switch.
                force = tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(new_interval)) => false,
                    _ = data_manager.wakeup.notified() => true,
                };
            }
        });
    }

    /// Run one fetch cycle. Returns `Some(prices_changed)` when quotes were fetched,
    /// or `None` when watchlist is empty or the fetch failed.
    async fn fetch_once(
        manager: &crate::datasource::DataSourceManager,
        cache: &Arc<QuoteCache>,
        db: &Arc<crate::db::Database>,
        app_handle: &tauri::AppHandle,
        force: bool,
    ) -> Option<bool> {
        let session = MarketSession::current();

        let db_for_codes = db.clone();
        let codes = match tokio::task::spawn_blocking(move || db_for_codes.get_watch_codes()).await
        {
            Ok(Ok(c)) if !c.is_empty() => c,
            Ok(Ok(_)) => {
                Self::fetch_and_emit_indices(manager, cache, app_handle).await;
                return None;
            }
            Ok(Err(e)) => {
                log::warn!("Failed to read watchlist from DB: {}", e);
                Self::fetch_and_emit_indices(manager, cache, app_handle).await;
                return None;
            }
            Err(join_err) => {
                log::warn!("spawn_blocking join error for get_watch_codes: {}", join_err);
                Self::fetch_and_emit_indices(manager, cache, app_handle).await;
                return None;
            }
        };

        let cn_codes: Vec<String> = codes
            .into_iter()
            .filter_map(|(code, market)| (market == "CN").then_some(code))
            .collect();

        if session == MarketSession::Closed && !force {
            let cached = cache.get_all_quotes();
            if !cached.is_empty()
                && cn_codes
                    .iter()
                    .all(|code| cached.iter().any(|q| q.code == *code && q.market == "CN"))
            {
                if let Err(e) = app_handle.emit("quotes-updated", &cached) {
                    log::warn!("Failed to emit quotes-updated (cached): {}", e);
                }
            }
        }

        if !cn_codes.is_empty() {
            if let Some(source) = manager.active_source() {
                let before = cache.get_quote_fingerprints();
                match source.fetch_realtime(&cn_codes, "CN").await {
                    Ok(quotes) => {
                        let (prices_changed, data_changed) = diff_quotes(&before, &quotes);
                        cache.update_quotes_memory(&quotes);
                        if let Err(e) = app_handle.emit("quotes-updated", &quotes) {
                            log::warn!("Failed to emit quotes-updated: {}", e);
                        }
                        if let Some(engine) =
                            app_handle.try_state::<Arc<crate::strategy::StrategyEngine>>()
                        {
                            engine.inner().clone().on_quotes_updated(app_handle, false);
                        }
                        if data_changed {
                            let cache_for_persist = cache.clone();
                            let quotes_for_db = quotes.to_vec();
                            tokio::task::spawn_blocking(move || {
                                cache_for_persist.persist_quotes(&quotes_for_db);
                            });
                        }
                        Self::fetch_and_emit_indices(manager, cache, app_handle).await;
                        return Some(prices_changed);
                    }
                    Err(e) => {
                        crate::logging::warn_throttled("scheduler.quotes", || {
                            format!("Quote fetch failed (will retry): {}", e)
                        });
                        let cached = cache.get_all_quotes();
                        if !cached.is_empty() {
                            if let Err(err) = app_handle.emit("quotes-updated", &cached) {
                                log::warn!("Failed to emit quotes-updated (fallback): {}", err);
                            }
                        }
                        Self::fetch_and_emit_indices(manager, cache, app_handle).await;
                        return None;
                    }
                }
            }
        }

        Self::fetch_and_emit_indices(manager, cache, app_handle).await;
        None
    }

    async fn fetch_and_emit_indices(
        manager: &crate::datasource::DataSourceManager,
        cache: &Arc<QuoteCache>,
        app_handle: &tauri::AppHandle,
    ) {
        if let Some(source) = manager.active_source() {
            match source.fetch_indices().await {
                Ok(fresh) => {
                    let prev = cache.get_indices();
                    let changed = prev.len() != fresh.len()
                        || !fresh.iter().zip(&prev).all(|(n, p)| {
                            n.code == p.code
                                && n.price == p.price
                                && n.change == p.change
                                && n.change_pct == p.change_pct
                        });
                    cache.update_indices(fresh);
                    if changed {
                        let current = cache.get_indices();
                        if let Err(e) = app_handle.emit("indices-updated", &current) {
                            log::warn!("Failed to emit indices-updated: {}", e);
                        }
                    } else {
                        log::debug!("Indices unchanged, skipping emit");
                    }
                }
                Err(e) => crate::logging::warn_throttled("scheduler.indices", || {
                    format!("Index fetch failed: {}", e)
                }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(code: &str, price: f64, volume: u64, turnover: f64) -> Quote {
        Quote {
            code: code.to_string(),
            market: "CN".to_string(),
            name: code.to_string(),
            price,
            change: 0.0,
            change_pct: 0.0,
            open: price,
            high: price,
            low: price,
            volume,
            turnover,
            turnover_rate: None,
            timestamp: 0,
        }
    }

    #[test]
    fn polling_state_probes_detects_holiday_and_resumes_on_change() {
        let mut s = PollingState::new();
        assert_eq!(s.update(false, MarketSession::MorningTrade), PROBE_INTERVAL);
        assert_eq!(s.update(false, MarketSession::MorningTrade), PROBE_INTERVAL);
        assert_eq!(s.update(false, MarketSession::MorningTrade), IDLE_INTERVAL);
        assert_eq!(s, PollingState::Idle);

        // Stays idle without change, resumes immediately on price change
        assert_eq!(s.update(false, MarketSession::MorningTrade), IDLE_INTERVAL);
        assert_eq!(
            s.update(true, MarketSession::MorningTrade),
            MarketSession::MorningTrade.recommended_interval()
        );
        assert_eq!(s, PollingState::Normal { unchanged_streak: 0 });

        // Transitions to idle after STREAK_THRESHOLD unchanged polls
        for _ in 0..STREAK_THRESHOLD - 1 {
            assert_eq!(
                s.update(false, MarketSession::AfternoonTrade),
                MarketSession::AfternoonTrade.recommended_interval()
            );
        }
        assert_eq!(s.update(false, MarketSession::AfternoonTrade), IDLE_INTERVAL);
        assert_eq!(s, PollingState::Idle);

        // Session enter resets to probing
        s.on_session_enter();
        assert_eq!(s, PollingState::Probing { remaining: PROBE_COUNT });
    }

    #[test]
    fn diff_quotes_respects_price_epsilon_and_volume_changes() {
        let mut before = HashMap::new();
        before.insert("CN:sh600519".to_string(), (1500.0, 1000, 1_500_000.0));

        // Floating-point jitter within epsilon -> unchanged
        let same = vec![quote("sh600519", 1500.0004, 1000, 1_500_000.0)];
        assert_eq!(diff_quotes(&before, &same), (false, false));

        // Same price but higher volume -> price unchanged, DB write needed
        let vol_up = vec![quote("sh600519", 1500.0, 1200, 1_800_000.0)];
        assert_eq!(diff_quotes(&before, &vol_up), (false, true));

        // Price moved past epsilon -> both true
        let moved = vec![quote("sh600519", 1500.01, 1000, 1_500_000.0)];
        assert_eq!(diff_quotes(&before, &moved), (true, true));

        // Watchlist size changed -> both true
        assert_eq!(diff_quotes(&HashMap::new(), &same), (true, true));
    }
}
