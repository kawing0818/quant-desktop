use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{Datelike, FixedOffset, NaiveTime, Weekday};
use quant_core::datasource::market_clock::{beijing_now, beijing_now_iso, MarketSession};
use quant_core::domain::{sym_key, SyncPayload, SyncWatchGroup, SyncWatchItem};
use quant_core::strategy::{
    build_action_plan, build_history_response, record_executions, skip_candidate_for_date,
    supports_position, sync_and_compute_v14, StockPosition, V14Config, V14DashboardResponse,
    V14LedgerEntry, V14LiveTrackPoint, V14MarketDb, V14MarketSnapshot, V14SyncProgress, V14Tier,
    V14UserState,
};
use serde::{Deserialize, Serialize};

use crate::auth::{json_error, AuthUser};
use crate::market_api::{default_market, fetch_quotes_cached, SymbolQuery};
use crate::state::AppState;

pub const V14_WATCH_GROUP_NAME: &str = "V14策略持仓";

/// Server-side V14 All-Weather strategy service:
/// - Maintains lightweight `v14-market.db` (150-day rolling window)
/// - Precomputes daily full-market `V14MarketSnapshot` at 15:25 UTC+8 Mon–Fri
/// - Serves `/api/v14/snapshot` (~250 KB) in < 0.3s to desktop & mobile clients
/// - Records permanent post-launch out-of-sample `V14LiveTrackPoint` daily.
pub struct ServerV14Service {
    v14_db: Arc<V14MarketDb>,
    latest_snapshot: RwLock<Option<V14MarketSnapshot>>,
    progress: RwLock<Option<V14SyncProgress>>,
    sync_lock: tokio::sync::Mutex<()>,
}

impl ServerV14Service {
    pub fn new(v14_db_path: Option<&Path>) -> Self {
        let v14_db = match v14_db_path {
            Some(p) => V14MarketDb::open(p).expect("Failed to open v14-market.db for quant-server"),
            None => V14MarketDb::open_in_memory().expect("Failed to open in-memory v14-market.db"),
        };
        let latest = v14_db.latest_snapshot().ok().flatten();
        Self {
            v14_db: Arc::new(v14_db),
            latest_snapshot: RwLock::new(latest),
            progress: RwLock::new(None),
            sync_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn latest_snapshot(&self) -> Option<V14MarketSnapshot> {
        self.latest_snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn progress(&self) -> Option<V14SyncProgress> {
        self.progress
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn is_syncing(&self) -> bool {
        self.progress().is_some_and(|p| p.syncing)
    }

    pub fn list_live_track(&self) -> Vec<V14LiveTrackPoint> {
        self.v14_db.list_live_track().unwrap_or_default()
    }

    /// Accept a client-computed (e.g. desktop local Rust) `V14MarketSnapshot` when
    /// the server has no snapshot yet or the incoming snapshot is newer.
    pub fn ingest_client_snapshot(&self, snap: V14MarketSnapshot) -> Result<bool, String> {
        let date = snap.as_of_date.trim();
        if date.len() != 10
            || !date
                .bytes()
                .enumerate()
                .all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
        {
            return Err("快照日期格式无效（需 YYYY-MM-DD）".into());
        }
        if snap.universe_count == 0
            || (snap.top_all.is_empty() && snap.top_no688.is_empty())
            || snap.thermometer.score > 100
        {
            return Err("快照内容不完整，拒绝写入".into());
        }

        let mut guard = self
            .latest_snapshot
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.as_ref() {
            if !snap.is_newer_than(existing) {
                return Ok(false);
            }
        }

        self.v14_db
            .save_snapshot(&snap)
            .map_err(|e| format!("保存 V14 快照失败: {e}"))?;
        *guard = Some(snap.clone());
        drop(guard);

        self.append_live_track_point(&snap);
        let mut prog = self.progress.write().unwrap_or_else(|e| e.into_inner());
        if prog.as_ref().is_some_and(|p| !p.syncing) {
            *prog = None;
        }
        Ok(true)
    }

    /// Run a full incremental sync + 30m smart-money refinement and store the daily snapshot.
    pub async fn sync_now(&self) -> Result<V14MarketSnapshot, String> {
        let _guard = self.sync_lock.lock().await;
        let db = Arc::clone(&self.v14_db);
        let result = sync_and_compute_v14(&db, true, "server", |prog| {
            *self.progress.write().unwrap_or_else(|e| e.into_inner()) = Some(prog);
        })
        .await;

        match result {
            Ok(snap) => {
                *self
                    .latest_snapshot
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = Some(snap.clone());
                self.append_live_track_point(&snap);
                *self.progress.write().unwrap_or_else(|e| e.into_inner()) = None;
                Ok(snap)
            }
            Err(e) => {
                *self.progress.write().unwrap_or_else(|e| e.into_inner()) = Some(V14SyncProgress {
                    syncing: false,
                    stage: "error".into(),
                    done: 0,
                    total: 0,
                    message: e.clone(),
                });
                Err(e)
            }
        }
    }

    /// Append a permanent post-launch out-of-sample live tracking record after daily precompute,
    /// compounding real day-over-day strategy & benchmark returns from the previous daily snapshot.
    fn append_live_track_point(&self, snap: &V14MarketSnapshot) {
        let prev_track = self.list_live_track();
        if prev_track.iter().any(|p| p.date == snap.as_of_date) {
            return;
        }
        let prev_pt = prev_track.last();
        let prev_snap = self
            .v14_db
            .previous_snapshot(&snap.as_of_date)
            .ok()
            .flatten();

        let db_close = |table: &str, code: &str, dt: &str| -> Option<f64> {
            let sql = if table == "etf_bars" {
                "SELECT close FROM etf_bars WHERE code = ?1 AND date = ?2"
            } else {
                "SELECT close FROM daily_bars WHERE code = ?1 AND date = ?2"
            };
            self.v14_db
                .with_conn(|conn| {
                    let mut stmt = conn.prepare(sql)?;
                    let mut rows = stmt.query(rusqlite::params![code, dt])?;
                    if let Some(r) = rows.next()? {
                        Ok(r.get::<_, f64>(0).ok().filter(|v| v.is_finite() && *v > 0.0))
                    } else {
                        Ok(None)
                    }
                })
                .ok()
                .flatten()
        };

        let index_ret = |code: &str, p_snap: &V14MarketSnapshot| -> f64 {
            let p0 = p_snap
                .index_closes
                .get(code)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .or_else(|| db_close("daily_bars", code, &p_snap.as_of_date));
            let p1 = snap
                .index_closes
                .get(code)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .or_else(|| db_close("daily_bars", code, &snap.as_of_date));
            match (p0, p1) {
                (Some(a), Some(b)) if a > 0.0 => (b / a - 1.0).clamp(-0.15, 0.15),
                _ => 0.0,
            }
        };

        let asset_ret = |table: &str, code: &str, p_snap: &V14MarketSnapshot, fallback_p0: f64| -> Option<f64> {
            let p0 = p_snap
                .ref_prices
                .get(code)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .or_else(|| db_close(table, code, &p_snap.as_of_date))
                .or_else(|| (fallback_p0.is_finite() && fallback_p0 > 0.0).then_some(fallback_p0));
            let p1 = snap
                .ref_prices
                .get(code)
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .or_else(|| db_close(table, code, &snap.as_of_date));
            match (p0, p1) {
                (Some(a), Some(b)) if a > 0.0 => Some((b / a - 1.0).clamp(-0.25, 0.25)),
                _ => None,
            }
        };

        let (r_e1_no688, r_e1_all, r_e2_dom6, r_e2_g10, r_hs300, r_zz1000) =
            if let Some(ref ps) = prev_snap {
                let r_bond = asset_ret("etf_bars", "sh511260", ps, ps.bond_etf.price).unwrap_or(0.0);
                let prev_eq_w = (ps.thermometer.target_equity_pct as f64 / 100.0).clamp(0.0, 1.0);
                let tk = if ps.thermometer.attack_mode { 8 } else { 12 };

                let basket_ret = |cands: &[quant_core::strategy::V14StockCandidate]| -> f64 {
                    let mut sum = 0.0;
                    let mut cnt = 0usize;
                    for c in cands.iter().take(tk) {
                        if let Some(r) = asset_ret("daily_bars", &c.code, ps, c.price) {
                            sum += r;
                            cnt += 1;
                        }
                    }
                    if cnt > 0 { sum / cnt as f64 } else { 0.0 }
                };

                let etf_pool_ret = |pool: &[quant_core::strategy::V14EtfItem]| -> f64 {
                    let mut sum = 0.0;
                    let mut w_used = 0.0;
                    for e in pool {
                        if e.target_weight <= 0.0 {
                            continue;
                        }
                        let r = asset_ret("etf_bars", &e.code, ps, e.price).unwrap_or(0.0);
                        sum += e.target_weight * r;
                        w_used += e.target_weight;
                    }
                    if w_used < 1.0 {
                        sum += (1.0 - w_used) * r_bond;
                    }
                    sum
                };

                let r1_no688 = prev_eq_w * basket_ret(&ps.top_no688) + (1.0 - prev_eq_w) * r_bond;
                let r1_all = prev_eq_w * basket_ret(&ps.top_all) + (1.0 - prev_eq_w) * r_bond;
                let r2_dom6 = etf_pool_ret(&ps.etf_dom6);
                let r2_g10 = etf_pool_ret(&ps.etf_g10);
                let rhs = index_ret("sh000300", ps);
                let rzz = index_ret("sh000852", ps);
                (r1_no688, r1_all, r2_dom6, r2_g10, rhs, rzz)
            } else {
                (0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
            };

        let round5 = |v: f64| (v * 100_000.0).round() / 100_000.0;
        let prev_navs = prev_pt
            .map(|p| p.nav_by_series.clone())
            .unwrap_or_default();
        let mut nav_by_series = BTreeMap::new();
        for tier in [
            V14Tier::D5Dom60,
            V14Tier::D0dBond,
            V14Tier::D2G70,
            V14Tier::D3G60,
            V14Tier::D4G50,
            V14Tier::D6Dom50,
        ] {
            let r_e2 = if tier.uses_global_etf() { r_e2_g10 } else { r_e2_dom6 };
            for ex in [true, false] {
                let k = format!("{}_{}", tier.as_key(), if ex { "no688" } else { "all" });
                let base_v = prev_navs.get(&k).copied().unwrap_or(1.0);
                let r_e1 = if ex { r_e1_no688 } else { r_e1_all };
                let r_day = tier.stock_engine_weight() * r_e1 + tier.etf_engine_weight() * r_e2;
                nav_by_series.insert(k, round5((base_v * (1.0 + r_day)).max(0.0001)));
            }
        }
        let hs300_base = prev_pt.map(|p| p.hs300_nav).unwrap_or(1.0);
        let zz1000_base = prev_pt.map(|p| p.zz1000_nav).unwrap_or(1.0);
        let pt = V14LiveTrackPoint {
            date: snap.as_of_date.clone(),
            thermo_score: snap.thermometer.score,
            target_equity_pct: snap.thermometer.target_equity_pct,
            nav_by_series,
            hs300_nav: round5((hs300_base * (1.0 + r_hs300)).max(0.0001)),
            zz1000_nav: round5((zz1000_base * (1.0 + r_zz1000)).max(0.0001)),
        };
        let _ = self.v14_db.upsert_live_track(&pt);
    }
}

/// Spawn daily post-close V14 full-market precompute task (15:25 UTC+8 Mon–Fri).
pub fn spawn_daily_v14_precompute(state: AppState) {
    tokio::spawn(async move {
        let target_time = NaiveTime::from_hms_opt(15, 25, 0).expect("valid 15:25");
        loop {
            let now = beijing_now();
            let wait = duration_until_next_weekday_time(now, target_time);
            tracing::info!(
                "[v14-scheduler] next post-close full-market precompute in {}s",
                wait.as_secs()
            );
            tokio::time::sleep(wait).await;

            let run_now = beijing_now();
            if matches!(run_now.weekday(), Weekday::Sat | Weekday::Sun) {
                continue;
            }
            tracing::info!("[v14-scheduler] starting 15:25 V14 full-market sync & compute...");
            match state.v14_service.sync_now().await {
                Ok(snap) => {
                    tracing::info!(
                        "[v14-scheduler] completed {} (universe={}, thermo={}/100, target_eq={}%)",
                        snap.as_of_date,
                        snap.universe_count,
                        snap.thermometer.score,
                        snap.thermometer.target_equity_pct
                    );
                }
                Err(e) => {
                    tracing::warn!("[v14-scheduler] daily precompute failed: {}", e);
                }
            }
            tokio::time::sleep(Duration::from_secs(65)).await;
        }
    });
}

fn duration_until_next_weekday_time(
    now: chrono::DateTime<FixedOffset>,
    target_time: NaiveTime,
) -> Duration {
    let mut candidate_date = now.date_naive();
    if now.time() >= target_time {
        candidate_date = candidate_date.succ_opt().unwrap_or(candidate_date);
    }
    while matches!(candidate_date.weekday(), Weekday::Sat | Weekday::Sun) {
        candidate_date = candidate_date.succ_opt().unwrap_or(candidate_date);
    }
    let candidate_dt = candidate_date
        .and_time(target_time)
        .and_local_timezone(*now.offset())
        .single()
        .unwrap_or(now);
    let secs = (candidate_dt.timestamp() - now.timestamp()).max(60) as u64;
    Duration::from_secs(secs)
}

// ── Shared User SyncPayload Helper ──

pub(crate) fn load_user_sync_payload(state: &AppState, user_id: i64) -> SyncPayload {
    state
        .db
        .get_sync_snapshot(user_id)
        .ok()
        .flatten()
        .and_then(|row| serde_json::from_str::<serde_json::Value>(&row.payload_json).ok())
        .map(|val| SyncPayload::from_json_value_compat(&val))
        .unwrap_or_default()
}

async fn fetch_live_prices_for_v14(
    state: &AppState,
    user_state: &V14UserState,
    snap: &V14MarketSnapshot,
) -> HashMap<String, f64> {
    let mut codes: Vec<String> = Vec::new();
    for tr in &user_state.tranches {
        for h in &tr.holdings {
            codes.push(h.code.clone());
        }
    }
    for h in user_state
        .etf_holdings
        .iter()
        .chain(user_state.parking_holdings.iter())
    {
        codes.push(h.code.clone());
    }
    for s in snap.top_no688.iter().take(12).chain(snap.top_all.iter().take(12)) {
        codes.push(s.code.clone());
    }
    for e in snap.etf_g10.iter().chain(snap.etf_dom6.iter()) {
        codes.push(e.code.clone());
    }
    codes.sort();
    codes.dedup();
    if codes.is_empty() {
        return HashMap::new();
    }
    let session = MarketSession::current();
    let quotes = fetch_quotes_cached(state, "CN", &codes, session).await;
    let mut map = HashMap::with_capacity(quotes.len());
    for q in quotes.iter() {
        if q.price.is_finite() && q.price > 0.0 {
            map.insert(q.code.clone(), q.price);
        }
    }
    map
}

/// Sync all active V14 holdings into the user's `V14策略持仓` watch group and `positions` list.
/// Aggregates duplicate codes (e.g. `sh511260` across parking + ETF or multi-tranche stocks) by
/// summing shares and weighted-average cost; clears `V14策略持仓` when holdings are empty.
fn sync_v14_holdings_into_payload(payload: &mut SyncPayload, v14: &V14UserState) {
    let mut order: Vec<String> = Vec::new();
    let mut agg: HashMap<String, (String, u64, f64, String)> = HashMap::new();
    let mut push_holding = |h: &quant_core::strategy::V14Holding| {
        if h.shares == 0 {
            return;
        }
        if let Some(entry) = agg.get_mut(&h.code) {
            let old_val = entry.1 as f64 * entry.2;
            let new_val = h.shares as f64 * h.cost_price;
            entry.1 += h.shares;
            entry.2 = ((old_val + new_val) / entry.1.max(1) as f64 * 100.0).round() / 100.0;
            if !h.entry_date.is_empty() && (entry.3.is_empty() || h.entry_date < entry.3) {
                entry.3 = h.entry_date.clone();
            }
        } else {
            order.push(h.code.clone());
            agg.insert(
                h.code.clone(),
                (h.name.clone(), h.shares, h.cost_price, h.entry_date.clone()),
            );
        }
    };
    for tr in &v14.tranches {
        for h in &tr.holdings {
            push_holding(h);
        }
    }
    for h in v14.etf_holdings.iter().chain(v14.parking_holdings.iter()) {
        push_holding(h);
    }

    let held: Vec<(String, String, u64, f64, String)> = order
        .into_iter()
        .filter_map(|code| {
            agg.remove(&code)
                .map(|(name, shares, cost, dt)| (code, name, shares, cost, dt))
        })
        .collect();

    if held.is_empty() {
        if let Some(grp) = payload
            .watchlist
            .groups
            .iter_mut()
            .find(|g| g.name == V14_WATCH_GROUP_NAME)
        {
            grp.members.clear();
        }
        return;
    }

    // Ensure items exist in watchlist
    for (code, name, _, _, _) in &held {
        if !payload
            .watchlist
            .items
            .iter()
            .any(|i| i.code == *code && i.market == "CN")
        {
            payload.watchlist.items.push(SyncWatchItem {
                code: code.clone(),
                market: "CN".to_string(),
                name: name.clone(),
            });
        }
    }

    // Ensure `V14策略持仓` watch group exists and mirrors active holdings
    let members: Vec<(String, String)> = held
        .iter()
        .map(|(code, _, _, _, _)| (code.clone(), "CN".to_string()))
        .collect();
    if let Some(grp) = payload
        .watchlist
        .groups
        .iter_mut()
        .find(|g| g.name == V14_WATCH_GROUP_NAME)
    {
        grp.members = members;
    } else {
        let next_order = payload
            .watchlist
            .groups
            .iter()
            .map(|g| g.sort_order)
            .max()
            .unwrap_or(-1)
            + 1;
        payload.watchlist.groups.push(SyncWatchGroup {
            name: V14_WATCH_GROUP_NAME.to_string(),
            sort_order: next_order,
            members,
        });
    }

    // Upsert cost/quantity into positions
    let positions = payload.positions.get_or_insert_with(Vec::new);
    let now = beijing_now_iso();
    for (code, _, shares, cost_price, entry_date) in held {
        if let Some(pos) = positions
            .iter_mut()
            .find(|p| p.code == code && p.market == "CN")
        {
            pos.cost_price = cost_price;
            pos.quantity = Some(shares as f64);
            pos.entry_date = Some(entry_date);
            pos.updated_at = now.clone();
        } else if let Ok(pos) = StockPosition::validated_new(
            code,
            "CN".to_string(),
            cost_price,
            Some(shares as f64),
            None,
            None,
            None,
            now.clone(),
        ) {
            if let Ok(tracked) = pos.with_tracking(Some(entry_date), None, false) {
                positions.push(tracked);
            }
        }
    }
}

// ── V14 REST Endpoints ──

/// `GET /api/v14/snapshot` — returns latest precomputed full-market V14 snapshot (~250 KB, < 0.3s).
pub async fn v14_get_snapshot(State(state): State<AppState>, _user: AuthUser) -> Response {
    let snap = state.v14_service.latest_snapshot();
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "snapshot": snap,
            "syncing": state.v14_service.is_syncing(),
            "progress": state.v14_service.progress(),
        })),
    )
        .into_response()
}

/// `PUT /api/v14/snapshot` — accepts a desktop-computed full-market V14 snapshot
/// so mobile & other logged-in clients can read it immediately when the server
/// has not yet produced a newer one.
pub async fn v14_put_snapshot(
    State(state): State<AppState>,
    _user: AuthUser,
    Json(snap): Json<V14MarketSnapshot>,
) -> Response {
    let incoming_date = snap.as_of_date.clone();
    match state.v14_service.ingest_client_snapshot(snap) {
        Ok(accepted) => {
            let current_date = state
                .v14_service
                .latest_snapshot()
                .map(|s| s.as_of_date)
                .unwrap_or(incoming_date);
            if accepted {
                tracing::info!(
                    "[v14-sync] accepted desktop-uploaded V14 snapshot (as_of={})",
                    current_date
                );
            }
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "accepted": accepted,
                    "as_of_date": current_date,
                })),
            )
                .into_response()
        }
        Err(msg) => json_error(StatusCode::BAD_REQUEST, &msg),
    }
}

/// `POST /api/v14/sync` — triggers server-side incremental sync & precomputation.
pub async fn v14_trigger_sync(State(state): State<AppState>, _user: AuthUser) -> Response {
    if state.v14_service.is_syncing() {
        return (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({
                "syncing": true,
                "progress": state.v14_service.progress(),
            })),
        )
            .into_response();
    }
    let st = state.clone();
    tokio::spawn(async move {
        if let Err(e) = st.v14_service.sync_now().await {
            tracing::warn!("[v14-sync] manual trigger failed: {}", e);
        }
    });
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "syncing": true,
            "progress": state.v14_service.progress(),
        })),
    )
        .into_response()
}

/// `GET /api/v14/dashboard` — unified V14 dashboard payload for mobile PWA & desktop.
pub async fn v14_dashboard(State(state): State<AppState>, user: AuthUser) -> Response {
    let payload = load_user_sync_payload(&state, user.user_id);
    let user_state = payload.v14_state.unwrap_or_default();
    let snap = state.v14_service.latest_snapshot();
    let action_plan = match &snap {
        Some(s) => {
            let live = fetch_live_prices_for_v14(&state, &user_state, s).await;
            Some(build_action_plan(&user_state, s, &live))
        }
        None => None,
    };
    let resp = V14DashboardResponse {
        snapshot: snap,
        user_state,
        action_plan,
        syncing: state.v14_service.is_syncing(),
        progress: state.v14_service.progress(),
    };
    (StatusCode::OK, Json(resp)).into_response()
}

/// `PUT /api/v14/config` — update user's V14 strategy tier, capital & account switches.
pub async fn v14_update_config(
    State(state): State<AppState>,
    user: AuthUser,
    Json(cfg): Json<V14Config>,
) -> Response {
    if !cfg.total_capital.is_finite() || cfg.total_capital < 10_000.0 {
        return json_error(StatusCode::BAD_REQUEST, "策略总本金至少为 10,000 元");
    }
    let res = state.db.mutate_v14_state(user.user_id, |payload| {
        let v14 = payload.v14_state.get_or_insert_with(V14UserState::default);
        let has_holdings = v14.tranches.iter().any(|t| !t.holdings.is_empty())
            || !v14.etf_holdings.is_empty()
            || !v14.parking_holdings.is_empty();
        if !has_holdings {
            v14.cash_balance = cfg.total_capital;
        }
        v14.config = cfg;
        v14.updated_at = beijing_now_iso();
        Ok(v14.clone())
    });
    match res {
        Ok((version, user_state)) => {
            let snap = state.v14_service.latest_snapshot();
            let action_plan = match &snap {
                Some(s) => {
                    let live = fetch_live_prices_for_v14(&state, &user_state, s).await;
                    Some(build_action_plan(&user_state, s, &live))
                }
                None => None,
            };
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "version": version,
                    "user_state": user_state,
                    "action_plan": action_plan,
                })),
            )
                .into_response()
        }
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

#[derive(Debug, Deserialize)]
pub struct V14ExecuteReq {
    pub as_of_date: String,
    pub entries: Vec<V14LedgerEntry>,
    #[serde(default = "default_true_srv")]
    pub sync_to_watchlist: bool,
}

fn default_true_srv() -> bool {
    true
}

/// `POST /api/v14/execute` — record confirmed real trades into V14 ledger & sync snapshot.
pub async fn v14_execute(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<V14ExecuteReq>,
) -> Response {
    if req.entries.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, "成交记录不能为空");
    }
    let snap = state.v14_service.latest_snapshot();
    let live = match &snap {
        Some(s) => {
            let cur = load_user_sync_payload(&state, user.user_id)
                .v14_state
                .unwrap_or_default();
            fetch_live_prices_for_v14(&state, &cur, s).await
        }
        None => HashMap::new(),
    };

    let res = state.db.mutate_v14_state(user.user_id, |payload| {
        let v14 = payload.v14_state.get_or_insert_with(V14UserState::default);
        record_executions(v14, &req.as_of_date, &req.entries, snap.as_ref(), &live);
        let cloned = v14.clone();
        if req.sync_to_watchlist {
            sync_v14_holdings_into_payload(payload, &cloned);
        }
        Ok(cloned)
    });

    match res {
        Ok((version, user_state)) => {
            let action_plan = snap
                .as_ref()
                .map(|s| build_action_plan(&user_state, s, &live));
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "version": version,
                    "user_state": user_state,
                    "action_plan": action_plan,
                })),
            )
                .into_response()
        }
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

#[derive(Debug, Deserialize)]
pub struct V14SkipReq {
    pub as_of_date: String,
    pub code: String,
}

/// `POST /api/v14/skip` — skip a candidate for today and substitute the next-ranked stock.
pub async fn v14_skip(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<V14SkipReq>,
) -> Response {
    let res = state.db.mutate_v14_state(user.user_id, |payload| {
        let v14 = payload.v14_state.get_or_insert_with(V14UserState::default);
        skip_candidate_for_date(v14, &req.as_of_date, req.code.trim());
        Ok(v14.clone())
    });
    match res {
        Ok((version, user_state)) => {
            let snap = state.v14_service.latest_snapshot();
            let action_plan = match &snap {
                Some(s) => {
                    let live = fetch_live_prices_for_v14(&state, &user_state, s).await;
                    Some(build_action_plan(&user_state, s, &live))
                }
                None => None,
            };
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "version": version,
                    "user_state": user_state,
                    "action_plan": action_plan,
                })),
            )
                .into_response()
        }
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

/// `POST /api/v14/reset-ledger` — reset tranches, ETF holdings & execution ledger cleanly.
pub async fn v14_reset_ledger(State(state): State<AppState>, user: AuthUser) -> Response {
    let res = state.db.mutate_v14_state(user.user_id, |payload| {
        let prev_cfg = payload
            .v14_state
            .as_ref()
            .map(|s| s.config.clone())
            .unwrap_or_default();
        let mut fresh = V14UserState::default();
        fresh.config = V14Config {
            start_date: None,
            ..prev_cfg
        };
        fresh.cash_balance = fresh.config.total_capital;
        fresh.updated_at = beijing_now_iso();
        payload.v14_state = Some(fresh.clone());
        Ok(fresh)
    });
    match res {
        Ok((version, user_state)) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "version": version,
                "user_state": user_state,
            })),
        )
            .into_response(),
        Err(e) => json_error(StatusCode::INTERNAL_SERVER_ERROR, &e),
    }
}

#[derive(Debug, Deserialize)]
pub struct V14HistoryQuery {
    #[serde(default)]
    pub tier: Option<V14Tier>,
    #[serde(default)]
    pub exclude_688: Option<bool>,
}

/// `GET /api/v14/history` — sealed 6-year backtest baseline + server rolling out-of-sample track.
pub async fn v14_history(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<V14HistoryQuery>,
) -> Response {
    let cfg = load_user_sync_payload(&state, user.user_id)
        .v14_state
        .map(|s| s.config)
        .unwrap_or_default();
    let tier = q.tier.unwrap_or(cfg.tier);
    let exclude_688 = q.exclude_688.unwrap_or(cfg.exclude_star_688);
    let live_track = state.v14_service.list_live_track();
    let resp = build_history_response(tier, exclude_688, live_track);
    (StatusCode::OK, Json(resp)).into_response()
}

// ── Preserved User Position Cost / Stop-Loss Endpoints ──

#[derive(Debug, Deserialize)]
pub struct UpsertPositionReq {
    pub code: String,
    #[serde(default = "default_market")]
    pub market: String,
    pub cost_price: f64,
    #[serde(default)]
    pub quantity: Option<f64>,
    #[serde(default)]
    pub stop_loss_pct: Option<f64>,
    #[serde(default)]
    pub take_profit_pct: Option<f64>,
    #[serde(default)]
    pub stop_loss_price: Option<f64>,
    #[serde(default)]
    pub entry_date: Option<String>,
    #[serde(default)]
    pub auto_stop_price: Option<f64>,
    #[serde(default)]
    pub partial_tp_done: bool,
}

#[derive(Debug, Serialize)]
pub struct PositionMutateResp {
    pub version: i64,
    pub position: Option<StockPosition>,
}

fn normalize_symbol(code: &str, market: &str) -> (String, String) {
    let code = code.trim().to_string();
    let m = market.trim();
    let market = if m.is_empty() { "CN" } else { m }.to_string();
    (code, market)
}

pub async fn upsert_position(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<UpsertPositionReq>,
) -> Response {
    let (code, market) = normalize_symbol(&req.code, &req.market);
    if !supports_position(&code, &market) {
        return json_error(StatusCode::BAD_REQUEST, "指数不支持记录持仓成本");
    }
    let pos = match StockPosition::validated_new(
        code,
        market,
        req.cost_price,
        req.quantity,
        req.stop_loss_pct,
        req.take_profit_pct,
        req.stop_loss_price,
        beijing_now_iso(),
    )
    .and_then(|p| p.with_tracking(req.entry_date, req.auto_stop_price, req.partial_tp_done))
    {
        Ok(p) => p,
        Err(msg) => return json_error(StatusCode::BAD_REQUEST, &msg),
    };

    let (version, _) = match state
        .db
        .mutate_user_position(user.user_id, &pos.code, &pos.market, Some(pos.clone()))
    {
        Ok(v) => v,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &format!("保存持仓失败: {e}")),
    };

    (
        StatusCode::OK,
        Json(PositionMutateResp {
            version,
            position: Some(pos),
        }),
    )
        .into_response()
}

pub async fn delete_position(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<SymbolQuery>,
) -> Response {
    let (code, market) = normalize_symbol(&q.code, &q.market);
    let (version, _) = match state.db.mutate_user_position(user.user_id, &code, &market, None) {
        Ok(v) => v,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, &format!("清除持仓失败: {e}")),
    };
    (
        StatusCode::OK,
        Json(PositionMutateResp {
            version,
            position: None,
        }),
    )
        .into_response()
}

/// Mobile ticker feed badge summary derived from V14 snapshot & user state.
#[derive(Debug, Clone, Serialize)]
pub struct V14FeedBadge {
    pub as_of_date: String,
    pub status: String,
    pub headline: String,
    pub order_count: usize,
    pub alert_count: usize,
    pub has_action: bool,
    pub tier_label: String,
}

/// Build per-stock V14 tranche tag map & feed badge without triggering any extra upstream calls.
pub fn derive_v14_feed_context(
    state: &AppState,
    payload: &SyncPayload,
    quote_prices: &HashMap<String, f64>,
) -> (
    Option<quant_core::strategy::V14Thermometer>,
    Option<V14FeedBadge>,
    HashMap<String, String>,
    HashMap<String, Vec<String>>,
) {
    let Some(snap) = state.v14_service.latest_snapshot() else {
        return (None, None, HashMap::new(), HashMap::new());
    };
    let user_state = payload.v14_state.clone().unwrap_or_default();
    let plan = build_action_plan(&user_state, &snap, quote_prices);
    let mut tranche_map: HashMap<String, String> = HashMap::new();
    for tr in &user_state.tranches {
        for h in &tr.holdings {
            tranche_map.insert(sym_key("CN", &h.code), tr.id.clone());
        }
    }
    for h in &user_state.etf_holdings {
        tranche_map.insert(sym_key("CN", &h.code), "ETF".to_string());
    }
    for h in &user_state.parking_holdings {
        tranche_map.insert(sym_key("CN", &h.code), "国债".to_string());
    }
    let mut alerts_map: HashMap<String, Vec<String>> = HashMap::new();
    for (code, warns) in &snap.market_alerts {
        alerts_map.insert(sym_key("CN", code), warns.clone());
    }
    let status_str = serde_json::to_value(plan.status)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_else(|| "rest".to_string());
    let has_action = !plan.orders.is_empty() || !plan.risk_alerts.is_empty();
    let badge = V14FeedBadge {
        as_of_date: snap.as_of_date.clone(),
        status: status_str,
        headline: plan.headline.clone(),
        order_count: plan.orders.len(),
        alert_count: plan.risk_alerts.len(),
        has_action,
        tier_label: user_state.config.tier.display_name().to_string(),
    };
    (Some(snap.thermometer), Some(badge), tranche_map, alerts_map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quant_core::strategy::{
        V14EtfItem, V14FactorBreakdown, V14Holding, V14ShieldStatus, V14StockCandidate,
        V14Thermometer,
    };

    fn sample_snap(date: &str, stk_px: f64, gold_px: f64, bond_px: f64, hs300: f64, zz1000: f64) -> V14MarketSnapshot {
        let cand = V14StockCandidate {
            rank: 1,
            code: "sh600368".into(),
            name: "五洲交通".into(),
            industry: "铁路公路".into(),
            price: stk_px,
            fmc_yi: 25.0,
            score: 90.0,
            pb: Some(1.1),
            div_yield: Some(3.0),
            amt20_wan: 3000.0,
            r5_pct: 1.0,
            r20_pct: 2.0,
            tags: vec![],
            shields: V14ShieldStatus {
                non_st: true,
                profit_positive: true,
                ocf_healthy: true,
                no_bad_forecast: true,
                no_major_unlock_30d: true,
                no_heavy_insider_sell: true,
                warnings: vec![],
            },
            factors: V14FactorBreakdown {
                amihud_cold_pct: 80.0,
                overnight_smart_pct: 80.0,
                industry_anti_crowd_pct: 70.0,
                industry_overnight_pct: 70.0,
                chain_working_cap_pct: None,
                commodity_boost: 0.0,
                unlock_pre_ratio_pct: 0.0,
                buyback_pct: 0.0,
                holder_chg_pct: None,
                eps_rev_pct: None,
                intraday_30m_boost: None,
            },
        };
        let gold = V14EtfItem {
            code: "sh518880".into(),
            name: "黄金ETF".into(),
            category: "commodity".into(),
            price: gold_px,
            r20_pct: 2.0,
            r60_pct: 5.0,
            above_ma20: true,
            trending: true,
            r2_trend_score: 0.2,
            vol20_pct: 1.0,
            target_weight: 0.5,
        };
        let bond = V14EtfItem {
            code: "sh511260".into(),
            name: "十年国债ETF".into(),
            category: "bond".into(),
            price: bond_px,
            r20_pct: 0.3,
            r60_pct: 1.0,
            above_ma20: true,
            trending: true,
            r2_trend_score: 0.05,
            vol20_pct: 0.2,
            target_weight: 0.5,
        };
        V14MarketSnapshot {
            as_of_date: date.into(),
            updated_at: format!("{date}T15:25:00"),
            source: "test".into(),
            universe_count: 5000,
            eligible_all_count: 1500,
            eligible_no688_count: 1300,
            intraday_30m_applied: false,
            thermometer: V14Thermometer {
                score: 80,
                regime_label: "强势进攻".into(),
                tone: "bull".into(),
                target_equity_pct: 100,
                attack_mode: true,
                small_cap_ok: true,
                breadth_ma20_pct: 60.0,
                breadth_up_pct: 60.0,
                zz1000_above_ma20: true,
                zz1000_above_ma60: true,
                sh_above_ma60: true,
                cap_mode_desc: "小盘".into(),
                parking_etf_code: "sh511260".into(),
                parking_etf_name: "十年国债ETF".into(),
                guidance: "ok".into(),
            },
            top_all: vec![cand.clone()],
            top_no688: vec![cand],
            etf_dom6: vec![gold.clone(), bond.clone()],
            etf_g10: vec![gold, bond.clone()],
            bond_etf: bond,
            market_alerts: HashMap::new(),
            keep_ranks_all: HashMap::new(),
            keep_ranks_no688: HashMap::new(),
            ref_prices: HashMap::from([
                ("sh600368".into(), stk_px),
                ("sh518880".into(), gold_px),
                ("sh511260".into(), bond_px),
            ]),
            index_closes: HashMap::from([
                ("sh000300".into(), hs300),
                ("sh000852".into(), zz1000),
            ]),
        }
    }

    #[test]
    fn live_track_compounds_real_day_over_day_returns() {
        let svc = ServerV14Service::new(None);
        // Day 1: baseline 1.0
        let s1 = sample_snap("2026-12-24", 10.0, 5.0, 130.0, 4000.0, 6000.0);
        assert!(svc.ingest_client_snapshot(s1).unwrap());
        // Day 2: stock +5%, gold +2%, bond +0%, HS300 +1%, ZZ1000 +2%
        // D5 (60% stock + 40% ETF(50% gold + 50% bond)): 0.60*0.05 + 0.40*(0.5*0.02 + 0) = +3.4%
        let s2 = sample_snap("2026-12-25", 10.5, 5.1, 130.0, 4040.0, 6120.0);
        assert!(svc.ingest_client_snapshot(s2).unwrap());

        let pts = svc.list_live_track();
        assert_eq!(pts.len(), 2);
        assert!((pts[0].nav_by_series["d5_dom60_no688"] - 1.0).abs() < 1e-6);
        assert!((pts[1].nav_by_series["d5_dom60_no688"] - 1.034).abs() < 1e-4);
        assert!((pts[1].nav_by_series["d0d_bond_no688"] - 1.05).abs() < 1e-4);
        assert!((pts[1].hs300_nav - 1.01).abs() < 1e-4);
        assert!((pts[1].zz1000_nav - 1.02).abs() < 1e-4);
    }

    #[test]
    fn sync_v14_holdings_aggregates_duplicates_and_clears_when_empty() {
        let mut payload = SyncPayload::default();
        let mut v14 = V14UserState::default();
        v14.etf_holdings.push(V14Holding {
            code: "sh511260".into(),
            name: "十年国债ETF".into(),
            shares: 100,
            cost_price: 130.0,
            entry_date: "2026-12-20".into(),
        });
        v14.parking_holdings.push(V14Holding {
            code: "sh511260".into(),
            name: "十年国债ETF".into(),
            shares: 200,
            cost_price: 133.0,
            entry_date: "2026-12-25".into(),
        });
        sync_v14_holdings_into_payload(&mut payload, &v14);
        let grp = payload
            .watchlist
            .groups
            .iter()
            .find(|g| g.name == V14_WATCH_GROUP_NAME)
            .expect("group must exist");
        assert_eq!(grp.members.len(), 1);
        let pos = payload
            .positions
            .as_ref()
            .unwrap()
            .iter()
            .find(|p| p.code == "sh511260")
            .expect("position must exist");
        assert_eq!(pos.quantity, Some(300.0));
        assert!((pos.cost_price - 132.0).abs() < 1e-6);
        assert_eq!(pos.entry_date.as_deref(), Some("2026-12-20"));

        // Clearing all holdings must clear V14策略持仓 members!
        v14.etf_holdings.clear();
        v14.parking_holdings.clear();
        sync_v14_holdings_into_payload(&mut payload, &v14);
        let grp2 = payload
            .watchlist
            .groups
            .iter()
            .find(|g| g.name == V14_WATCH_GROUP_NAME)
            .unwrap();
        assert!(grp2.members.is_empty());
    }
}
