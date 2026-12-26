use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use chrono::{Datelike, NaiveTime, Weekday};
use serde::Deserialize;
use tauri::{AppHandle, Manager};

use crate::cache::QuoteCache;
use crate::datasource::market_clock::{beijing_now, beijing_now_iso};
use crate::db::{keys, Database};
use crate::domain::sym_key;
use crate::events::emit_or_warn;
use crate::sync;

use quant_core::strategy::{
    build_action_plan, build_history_response, record_executions, skip_candidate_for_date,
    supports_position, sync_and_compute_v14, StockPosition, V14Config, V14DashboardResponse,
    V14HistoryResponse, V14LedgerEntry, V14LiveTrackPoint, V14MarketDb, V14MarketSnapshot,
    V14PlanStatus, V14SyncProgress, V14Tier, V14UserState,
};

/// Desktop V14 All-Weather strategy service + user position cost store.
///
/// Hybrid fast sync:
/// - When logged into cloud sync (`SYNC_SERVER_URL`), pulls the server's precomputed
///   `/api/v14/snapshot` (~250 KB) in ~0.3s and caches it in local `v14-market.db`.
/// - When offline / unlogged-in / `force_local == true`, runs pure-Rust incremental
///   `sync_and_compute_v14` directly against local `v14-market.db` with progress events.
pub struct StrategyEngine {
    db: Arc<Database>,
    v14_db: Arc<V14MarketDb>,
    quote_cache: Arc<QuoteCache>,
    latest_snapshot: RwLock<Option<V14MarketSnapshot>>,
    progress: RwLock<Option<V14SyncProgress>>,
    positions: Mutex<HashMap<String, StockPosition>>,
    sync_lock: tokio::sync::Mutex<()>,
    reconcile_lock: tokio::sync::Mutex<()>,
}

#[derive(Debug, Deserialize)]
struct CloudSnapshotResp {
    snapshot: Option<V14MarketSnapshot>,
}

impl StrategyEngine {
    pub fn new(db: Arc<Database>, app_dir: PathBuf, quote_cache: Arc<QuoteCache>) -> Self {
        let v14_path = app_dir.join("v14-market.db");
        let v14_db = V14MarketDb::open(&v14_path).unwrap_or_else(|e| {
            log::warn!(
                "[v14] Failed to open {:?} ({}), falling back to in-memory DB",
                v14_path,
                e
            );
            V14MarketDb::open_in_memory().expect("open in-memory v14 db")
        });
        Self {
            db,
            v14_db: Arc::new(v14_db),
            quote_cache,
            latest_snapshot: RwLock::new(None),
            progress: RwLock::new(None),
            positions: Mutex::new(HashMap::new()),
            sync_lock: tokio::sync::Mutex::new(()),
            reconcile_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn restore_from_db(&self) {
        if let Ok(list) = self.db.get_all_positions() {
            let mut guard = self.positions.lock().unwrap_or_else(|e| e.into_inner());
            guard.clear();
            for p in list {
                guard.insert(sym_key(&p.market, &p.code), p);
            }
        }
        if let Ok(Some(snap)) = self.v14_db.latest_snapshot() {
            *self
                .latest_snapshot
                .write()
                .unwrap_or_else(|e| e.into_inner()) = Some(snap);
        }
    }

    fn live_price_map(&self) -> HashMap<String, f64> {
        let mut out = HashMap::new();
        for q in self.quote_cache.get_all_quotes() {
            if q.market == "CN" && q.price.is_finite() && q.price > 0.0 {
                out.insert(q.code, q.price);
            }
        }
        out
    }

    pub fn get_dashboard(&self) -> V14DashboardResponse {
        let user_state = self.db.get_v14_user_state().unwrap_or_default();
        let snap = self
            .latest_snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let live = self.live_price_map();
        let action_plan = snap.as_ref().map(|s| build_action_plan(&user_state, s, &live));
        let progress = self
            .progress
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let syncing = progress.as_ref().is_some_and(|p| p.syncing);
        V14DashboardResponse {
            snapshot: snap,
            user_state,
            action_plan,
            syncing,
            progress,
        }
    }

    fn has_cloud_sync_creds(&self) -> bool {
        let has_url = self
            .db
            .get_setting(keys::SYNC_SERVER_URL)
            .ok()
            .flatten()
            .is_some_and(|s| !s.trim().is_empty());
        if !has_url {
            return false;
        }
        let has_access = self
            .db
            .get_setting(keys::SYNC_ACCESS_TOKEN)
            .ok()
            .flatten()
            .is_some_and(|s| !s.trim().is_empty());
        let has_refresh = self
            .db
            .get_setting(keys::SYNC_REFRESH_TOKEN)
            .ok()
            .flatten()
            .is_some_and(|s| !s.trim().is_empty());
        has_access || has_refresh
    }

    /// Fetch latest cloud V14 snapshot (returns `Some(opt)` when the server replied 200,
    /// or `None` if unauthenticated / unreachable / error).
    async fn fetch_cloud_snapshot_status(&self) -> Option<Option<V14MarketSnapshot>> {
        if !self.has_cloud_sync_creds() {
            return None;
        }
        let resp = sync::authed_request_with_refresh(
            &self.db,
            reqwest::Method::GET,
            "/api/v14/snapshot",
            None,
            "拉取云端 V14 快照失败",
        )
        .await
        .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body = resp.json::<CloudSnapshotResp>().await.ok()?;
        Some(body.snapshot)
    }

    async fn try_pull_cloud_snapshot(&self) -> Option<V14MarketSnapshot> {
        self.fetch_cloud_snapshot_status().await.flatten()
    }

    async fn try_push_cloud_snapshot(&self, snap: &V14MarketSnapshot) -> bool {
        if !self.has_cloud_sync_creds() {
            return false;
        }
        let Ok(body) = serde_json::to_value(snap) else {
            return false;
        };
        match sync::authed_request_with_refresh(
            &self.db,
            reqwest::Method::PUT,
            "/api/v14/snapshot",
            Some(&body),
            "上传本地 V14 快照到云端失败",
        )
        .await
        {
            Ok(resp) if resp.status().is_success() => {
                log::info!(
                    "[v14] Pushed local V14 snapshot ({}) to cloud server",
                    snap.as_of_date
                );
                true
            }
            Ok(resp) => {
                log::warn!(
                    "[v14] Cloud server rejected V14 snapshot push with HTTP {}",
                    resp.status()
                );
                false
            }
            Err(e) => {
                log::warn!("[v14] Failed to push V14 snapshot to cloud: {}", e);
                false
            }
        }
    }

    async fn try_pull_cloud_live_track(&self) -> Option<Vec<V14LiveTrackPoint>> {
        if !self.has_cloud_sync_creds() {
            return None;
        }
        let resp = sync::authed_request_with_refresh(
            &self.db,
            reqwest::Method::GET,
            "/api/v14/history",
            None,
            "拉取云端 V14 跟踪曲线失败",
        )
        .await
        .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let hist = resp.json::<V14HistoryResponse>().await.ok()?;
        Some(hist.live_track)
    }

    /// 双向对齐本地与云端 V14 全市场快照：
    /// - 云端更新 → 拉取到本地并通知 UI；
    /// - 本地更新或云端尚无快照 → 自动上传本地快照到云端，供移动端实时查看。
    pub async fn reconcile_cloud_snapshot(&self, app_handle: &AppHandle) {
        let Ok(_guard) = self.reconcile_lock.try_lock() else {
            return;
        };
        let Some(cloud_opt) = self.fetch_cloud_snapshot_status().await else {
            return;
        };
        let local_opt = self
            .latest_snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        match (cloud_opt, local_opt) {
            (Some(cloud), None) => {
                let _ = self.v14_db.save_snapshot(&cloud);
                *self
                    .latest_snapshot
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = Some(cloud);
                if let Some(track) = self.try_pull_cloud_live_track().await {
                    for pt in track {
                        let _ = self.v14_db.upsert_live_track(&pt);
                    }
                }
                emit_or_warn(app_handle, "v14-updated", ());
            }
            (Some(cloud), Some(local)) if cloud.is_newer_than(&local) => {
                let _ = self.v14_db.save_snapshot(&cloud);
                *self
                    .latest_snapshot
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = Some(cloud);
                if let Some(track) = self.try_pull_cloud_live_track().await {
                    for pt in track {
                        let _ = self.v14_db.upsert_live_track(&pt);
                    }
                }
                emit_or_warn(app_handle, "v14-updated", ());
            }
            (None, Some(local)) => {
                self.try_push_cloud_snapshot(&local).await;
            }
            (Some(cloud), Some(local)) if local.is_newer_than(&cloud) => {
                self.try_push_cloud_snapshot(&local).await;
            }
            _ => {}
        }
    }

    fn is_cloud_snapshot_fresh(as_of_date: &str) -> bool {
        let Ok(cloud_d) = chrono::NaiveDate::parse_from_str(as_of_date.trim(), "%Y-%m-%d") else {
            return false;
        };
        let now = beijing_now();
        let today = now.date_naive();
        let close_cutoff = NaiveTime::from_hms_opt(15, 25, 0).expect("valid 15:25");
        let mut expected = if !matches!(now.weekday(), Weekday::Sat | Weekday::Sun)
            && now.time() >= close_cutoff
        {
            today
        } else {
            today - chrono::Duration::days(1)
        };
        while matches!(expected.weekday(), Weekday::Sat | Weekday::Sun) {
            expected -= chrono::Duration::days(1);
        }
        cloud_d >= expected
    }

    pub async fn sync_market(
        self: &Arc<Self>,
        app_handle: &AppHandle,
        force_local: bool,
    ) -> Result<V14MarketSnapshot, String> {
        let _guard = self.sync_lock.lock().await;

        if !force_local {
            let prog = V14SyncProgress {
                syncing: true,
                stage: "cloud".into(),
                done: 1,
                total: 2,
                message: "正在从云端同步今日全市场 V14 快照…".into(),
            };
            *self.progress.write().unwrap_or_else(|e| e.into_inner()) = Some(prog.clone());
            emit_or_warn(app_handle, "v14-sync-progress", &prog);

            let local_snap = self
                .latest_snapshot
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();

            if let Some(cloud_snap) = self.try_pull_cloud_snapshot().await {
                let local_is_newer = local_snap
                    .as_ref()
                    .is_some_and(|l| l.is_newer_than(&cloud_snap));
                let cloud_is_fresh = Self::is_cloud_snapshot_fresh(&cloud_snap.as_of_date);
                if !local_is_newer && cloud_is_fresh {
                    let _ = self.v14_db.save_snapshot(&cloud_snap);
                    *self
                        .latest_snapshot
                        .write()
                        .unwrap_or_else(|e| e.into_inner()) = Some(cloud_snap.clone());
                    if let Some(track) = self.try_pull_cloud_live_track().await {
                        for pt in track {
                            let _ = self.v14_db.upsert_live_track(&pt);
                        }
                    }
                    let done_p = V14SyncProgress {
                        syncing: false,
                        stage: "done".into(),
                        done: 2,
                        total: 2,
                        message: format!("云端秒同步完成（截至 {}）", cloud_snap.as_of_date),
                    };
                    *self.progress.write().unwrap_or_else(|e| e.into_inner()) = None;
                    emit_or_warn(app_handle, "v14-sync-progress", &done_p);
                    emit_or_warn(app_handle, "v14-updated", ());
                    return Ok(cloud_snap);
                } else if !cloud_is_fresh {
                    log::info!(
                        "[v14] Cloud snapshot ({}) is stale relative to latest closed weekday; falling back to local sync",
                        cloud_snap.as_of_date
                    );
                }
            }
        }

        let user_cfg = self.db.get_v14_user_state().unwrap_or_default().config;
        let db = Arc::clone(&self.v14_db);
        let app_c = app_handle.clone();
        let result = sync_and_compute_v14(&db, user_cfg.enable_intraday_30m, "local", |p| {
            *self.progress.write().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
            emit_or_warn(&app_c, "v14-sync-progress", &p);
        })
        .await;

        match result {
            Ok(snap) => {
                *self
                    .latest_snapshot
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = Some(snap.clone());
                *self.progress.write().unwrap_or_else(|e| e.into_inner()) = None;
                emit_or_warn(app_handle, "v14-updated", ());
                let eng_push = Arc::clone(self);
                let snap_push = snap.clone();
                tauri::async_runtime::spawn(async move {
                    eng_push.try_push_cloud_snapshot(&snap_push).await;
                });
                Ok(snap)
            }
            Err(e) => {
                let err_p = V14SyncProgress {
                    syncing: false,
                    stage: "error".into(),
                    done: 0,
                    total: 0,
                    message: e.clone(),
                };
                *self.progress.write().unwrap_or_else(|e| e.into_inner()) = Some(err_p.clone());
                emit_or_warn(app_handle, "v14-sync-progress", &err_p);
                Err(e)
            }
        }
    }

    pub fn update_config(
        &self,
        app_handle: &AppHandle,
        cfg: V14Config,
    ) -> Result<V14DashboardResponse, String> {
        if !cfg.total_capital.is_finite() || cfg.total_capital < 10_000.0 {
            return Err("策略总本金至少为 10,000 元".to_string());
        }
        let mut state = self.db.get_v14_user_state().unwrap_or_default();
        let has_holdings = state.tranches.iter().any(|t| !t.holdings.is_empty())
            || !state.etf_holdings.is_empty()
            || !state.parking_holdings.is_empty();
        if !has_holdings {
            state.cash_balance = cfg.total_capital;
        }
        state.config = cfg;
        state.updated_at = beijing_now_iso();
        self.db
            .save_v14_user_state(&state)
            .map_err(|e| format!("保存策略配置失败: {e}"))?;
        emit_or_warn(app_handle, "v14-updated", ());
        emit_or_warn(app_handle, "request-auto-sync", ());
        Ok(self.get_dashboard())
    }

    pub fn record_executions(
        &self,
        app_handle: &AppHandle,
        as_of_date: String,
        entries: Vec<V14LedgerEntry>,
        sync_to_watchlist: bool,
    ) -> Result<V14DashboardResponse, String> {
        if entries.is_empty() {
            return Err("成交记录不能为空".to_string());
        }
        let mut state = self.db.get_v14_user_state().unwrap_or_default();
        let snap = self
            .latest_snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let live = self.live_price_map();
        record_executions(&mut state, &as_of_date, &entries, snap.as_ref(), &live);
        self.db
            .save_v14_user_state(&state)
            .map_err(|e| format!("写入实盘账本失败: {e}"))?;

        if sync_to_watchlist {
            let _ = self.db.sync_v14_holdings_to_watchlist(&state);
            self.reload_positions_from_db(app_handle);
            emit_or_warn(app_handle, "watchlist-changed", ());
        }
        emit_or_warn(app_handle, "v14-updated", ());
        emit_or_warn(app_handle, "request-auto-sync", ());
        Ok(self.get_dashboard())
    }

    pub fn skip_candidate(
        &self,
        app_handle: &AppHandle,
        as_of_date: String,
        code: String,
    ) -> Result<V14DashboardResponse, String> {
        let mut state = self.db.get_v14_user_state().unwrap_or_default();
        skip_candidate_for_date(&mut state, &as_of_date, code.trim());
        self.db
            .save_v14_user_state(&state)
            .map_err(|e| format!("保存跳过标的失败: {e}"))?;
        emit_or_warn(app_handle, "v14-updated", ());
        emit_or_warn(app_handle, "request-auto-sync", ());
        Ok(self.get_dashboard())
    }

    pub fn sync_holdings_to_watchlist(&self, app_handle: &AppHandle) -> Result<usize, String> {
        let state = self.db.get_v14_user_state().unwrap_or_default();
        let n = self
            .db
            .sync_v14_holdings_to_watchlist(&state)
            .map_err(|e| format!("同步到自选分组失败: {e}"))?;
        self.reload_positions_from_db(app_handle);
        emit_or_warn(app_handle, "watchlist-changed", ());
        emit_or_warn(app_handle, "request-auto-sync", ());
        Ok(n)
    }

    pub fn reset_ledger(&self, app_handle: &AppHandle) -> Result<V14DashboardResponse, String> {
        let prev_cfg = self.db.get_v14_user_state().unwrap_or_default().config;
        let mut fresh = V14UserState::default();
        fresh.config = V14Config {
            start_date: None,
            ..prev_cfg
        };
        fresh.cash_balance = fresh.config.total_capital;
        fresh.updated_at = beijing_now_iso();
        self.db
            .save_v14_user_state(&fresh)
            .map_err(|e| format!("重置实盘账本失败: {e}"))?;
        emit_or_warn(app_handle, "v14-updated", ());
        emit_or_warn(app_handle, "request-auto-sync", ());
        Ok(self.get_dashboard())
    }

    pub fn get_history(&self, tier: Option<V14Tier>, exclude_688: Option<bool>) -> V14HistoryResponse {
        let cfg = self.db.get_v14_user_state().unwrap_or_default().config;
        let t = tier.unwrap_or(cfg.tier);
        let ex = exclude_688.unwrap_or(cfg.exclude_star_688);
        let live_track = self.v14_db.list_live_track().unwrap_or_default();
        build_history_response(t, ex, live_track)
    }

    // ── Background Tasks: Silent Cloud Pull, 14:35 Action Reminder & 15:28 Post-Close Refresh ──

    pub fn spawn_background_tasks(self: Arc<Self>, app_handle: AppHandle) {
        // 1. Startup silent cloud reconcile (3s delay, never blocks first paint):
        //    pulls newer cloud snapshot OR uploads newer local snapshot so mobile gets it immediately.
        let eng_boot = Arc::clone(&self);
        let app_boot = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            eng_boot.reconcile_cloud_snapshot(&app_boot).await;
        });

        // 2. Weekday 14:35 reminder & 15:28 post-close sync loop
        let eng_sched = Arc::clone(&self);
        let app_sched = app_handle;
        tauri::async_runtime::spawn(async move {
            let mut last_reminded_day = String::new();
            let mut last_synced_day = String::new();
            let remind_t = NaiveTime::from_hms_opt(14, 35, 0).unwrap();
            let remind_end = NaiveTime::from_hms_opt(14, 52, 0).unwrap();
            let sync_t = NaiveTime::from_hms_opt(15, 28, 0).unwrap();

            loop {
                tokio::time::sleep(Duration::from_secs(45)).await;
                let now = beijing_now();
                if matches!(now.weekday(), Weekday::Sat | Weekday::Sun) {
                    continue;
                }
                let day = now.format("%Y-%m-%d").to_string();
                let cur_t = now.time();

                // 14:35 reminder ONLY if today actually has orders or risk alerts
                if cur_t >= remind_t && cur_t <= remind_end && last_reminded_day != day {
                    last_reminded_day = day.clone();
                    let dash = eng_sched.get_dashboard();
                    if let Some(plan) = dash.action_plan {
                        if !matches!(plan.status, V14PlanStatus::Rest)
                            && (!plan.orders.is_empty() || !plan.risk_alerts.is_empty())
                        {
                            emit_or_warn(&app_sched, "v14-action-reminder", &plan);
                        }
                    }
                }

                // 15:28 post-close cloud pull (or local incremental sync if already bootstrapped)
                if cur_t >= sync_t && last_synced_day != day {
                    last_synced_day = day;
                    let has_local = eng_sched
                        .latest_snapshot
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_some();
                    if has_local {
                        let _ = eng_sched.sync_market(&app_sched, false).await;
                    } else if let Some(cloud_snap) = eng_sched.try_pull_cloud_snapshot().await {
                        let _ = eng_sched.v14_db.save_snapshot(&cloud_snap);
                        *eng_sched
                            .latest_snapshot
                            .write()
                            .unwrap_or_else(|e| e.into_inner()) = Some(cloud_snap);
                        emit_or_warn(&app_sched, "v14-updated", ());
                    }
                }
            }
        });
    }

    // ── Preserved User Position Cost / Stop-Loss Methods ──

    pub fn get_positions(&self) -> Vec<StockPosition> {
        let mut list: Vec<StockPosition> = self
            .positions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        list.sort_by(|a, b| a.market.cmp(&b.market).then_with(|| a.code.cmp(&b.code)));
        list
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_position(
        &self,
        app_handle: &AppHandle,
        code: String,
        market: String,
        cost_price: f64,
        quantity: Option<f64>,
        stop_loss_pct: Option<f64>,
        take_profit_pct: Option<f64>,
        stop_loss_price: Option<f64>,
        entry_date: Option<String>,
        auto_stop_price: Option<f64>,
        partial_tp_done: Option<bool>,
    ) -> Result<StockPosition, String> {
        if !supports_position(&code, &market) {
            return Err("指数不支持记录持仓成本".to_string());
        }
        let pos = StockPosition::validated_new(
            code,
            market,
            cost_price,
            quantity,
            stop_loss_pct,
            take_profit_pct,
            stop_loss_price,
            beijing_now_iso(),
        )?
        .with_tracking(entry_date, auto_stop_price, partial_tp_done.unwrap_or(false))?;

        self.db
            .upsert_position(&pos)
            .map_err(|e| format!("保存持仓失败: {e}"))?;
        self.positions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(sym_key(&pos.market, &pos.code), pos.clone());
        emit_or_warn(app_handle, "positions-changed", ());
        Ok(pos)
    }

    pub fn delete_position(
        &self,
        app_handle: &AppHandle,
        code: &str,
        market: &str,
    ) -> Result<(), String> {
        self.db
            .delete_position(code, market)
            .map_err(|e| format!("清除持仓失败: {e}"))?;
        self.positions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&sym_key(market, code));
        emit_or_warn(app_handle, "positions-changed", ());
        Ok(())
    }

    pub fn reload_positions_from_db(&self, app_handle: &AppHandle) {
        if let Ok(list) = self.db.get_all_positions() {
            let mut guard = self.positions.lock().unwrap_or_else(|e| e.into_inner());
            guard.clear();
            for p in list {
                guard.insert(sym_key(&p.market, &p.code), p);
            }
        }
        emit_or_warn(app_handle, "positions-changed", ());
        emit_or_warn(app_handle, "v14-updated", ());
    }
}

pub fn notify_watchlist_changed(_app_handle: &AppHandle) {}

pub fn notify_positions_reloaded(app_handle: &AppHandle) {
    if let Some(engine) = app_handle.try_state::<Arc<StrategyEngine>>() {
        engine.reload_positions_from_db(app_handle);
    }
}

pub fn trigger_cloud_snapshot_reconcile(app_handle: &AppHandle) {
    if let Some(engine) = app_handle.try_state::<Arc<StrategyEngine>>() {
        let eng = Arc::clone(&engine);
        let app = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            eng.reconcile_cloud_snapshot(&app).await;
        });
    }
}
