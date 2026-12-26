mod archiver;
mod auth;
mod config;
mod db;
mod market_api;
mod state;
mod strategy_api;
mod sync_api;

use std::path::Path;
use std::sync::Arc;

use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use tower_http::cors::{Any, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};
use tracing_subscriber::EnvFilter;

use crate::config::ServerConfig;
use crate::db::ServerDb;
use crate::state::AppState;

async fn health() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
        })),
    )
}

pub fn build_router(state: AppState, static_dir: &Path) -> Router {
    let fallback_index = static_dir.join("mobile.html");
    let static_service = ServeDir::new(static_dir).fallback(ServeFile::new(fallback_index));

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/api/health", get(health))
        // Auth
        .route("/api/auth/register", post(auth::register))
        .route("/api/auth/login", post(auth::login))
        .route("/api/auth/refresh", post(auth::refresh))
        .route("/api/auth/logout", post(auth::logout))
        // Sync
        .route(
            "/api/sync/snapshot",
            get(sync_api::get_snapshot).put(sync_api::put_snapshot),
        )
        // Mobile Ticker Feed & Market Proxy
        .route("/api/ticker/feed", get(market_api::ticker_feed))
        .route("/api/market/board-trends", post(market_api::board_trends))
        .route("/api/market/overview", get(market_api::market_overview))
        .route("/api/market/sparkline", get(market_api::market_sparkline))
        .route("/api/market/intraday", get(market_api::market_intraday))
        .route("/api/market/kline", get(market_api::market_kline))
        .route(
            "/api/market/volume-compare",
            get(market_api::market_volume_compare),
        )
        .route(
            "/api/market/hist-minute",
            get(market_api::market_hist_minute),
        )
        .route(
            "/api/market/benchmark-intraday",
            get(market_api::market_benchmark_intraday),
        )
        .route("/api/market/search", get(market_api::market_search))
        .route("/api/watchlist/add", post(market_api::watchlist_add))
        .route("/api/watchlist/group", put(market_api::watchlist_group_member))
        .route("/api/watchlist/item", delete(market_api::watchlist_remove))
        // A-share & ETF Strategy Backtest, Live Signals & Positions
        .route("/api/strategy/overview", get(strategy_api::strategy_overview))
        .route("/api/strategy/refresh", post(strategy_api::strategy_refresh))
        .route("/api/strategy/detail", get(strategy_api::strategy_detail))
        .route(
            "/api/strategy/position",
            put(strategy_api::upsert_position).delete(strategy_api::delete_position),
        )
        .fallback_service(static_service)
        .layer(cors)
        .with_state(state)
}

fn resolve_jwt_secret(cfg: &ServerConfig, db: &ServerDb) -> String {
    if let Some(secret) = cfg.jwt_secret.clone() {
        return secret;
    }
    if let Ok(Some(saved)) = db.get_meta("jwt_secret") {
        tracing::warn!("JWT_SECRET not set in env — using persisted auto-generated secret from DB");
        return saved;
    }
    let generated = auth::generate_random_hex(32);
    if let Err(e) = db.set_meta("jwt_secret", &generated) {
        tracing::warn!("Failed to persist auto-generated JWT secret: {}", e);
    }
    tracing::warn!(
        "JWT_SECRET not set — auto-generated and persisted to DB. Set JWT_SECRET in production!"
    );
    generated
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cfg = ServerConfig::from_env();
    let db = Arc::new(
        ServerDb::open(&cfg.db_path).expect("Failed to open SQLite database for quant-server"),
    );
    let jwt_secret = resolve_jwt_secret(&cfg, &db);

    let state = AppState::new(
        db,
        jwt_secret,
        cfg.allow_registration,
        cfg.paid_hist.clone(),
    );

    market_api::spawn_board_tracker(state.clone());
    if cfg.archive_enabled {
        archiver::spawn_daily_archiver(state.clone());
    }

    let app = build_router(state, &cfg.static_dir);
    let listener = tokio::net::TcpListener::bind(&cfg.bind_addr)
        .await
        .expect("Failed to bind TCP listener");

    tracing::info!(
        "quant-server v{} listening on {} (static_dir={:?}, registration={}, archive={})",
        env!("CARGO_PKG_VERSION"),
        cfg.bind_addr,
        cfg.static_dir,
        cfg.allow_registration,
        cfg.archive_enabled
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("Server exited with error");
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("Shutdown signal received, stopping server...");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Method, Request};
    use http_body_util::BodyExt;
    use quant_core::datasource::hist_minute::PaidHistConfig;
    use quant_core::domain::{HistoricalMinuteData, MinuteData};
    use serde_json::{json, Value};
    use tower::ServiceExt;

    fn test_app(allow_registration: bool) -> (Router, AppState) {
        let db = Arc::new(ServerDb::open_in_memory().unwrap());
        let state = AppState::new(
            db,
            "test-secret-key-1234567890".to_string(),
            allow_registration,
            PaidHistConfig::default(),
        );
        let router = build_router(state.clone(), Path::new("./dist-mobile"));
        (router, state)
    }

    async fn send_req(
        app: &Router,
        method: Method,
        uri: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        let req = match body {
            Some(v) => b
                .header("content-type", "application/json")
                .body(Body::from(v.to_string()))
                .unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let val = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, val)
    }

    async fn register_token(app: &Router, username: &str) -> String {
        let (st, j) = send_req(
            app,
            Method::POST,
            "/api/auth/register",
            None,
            Some(json!({"username": username, "password": "password123"})),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        j["access_token"].as_str().unwrap().to_string()
    }

    fn minute_bar(time: &str, price: f64, volume: u64) -> MinuteData {
        MinuteData {
            time: time.to_string(),
            price,
            open: price,
            high: price,
            low: price,
            volume,
            avg_price: price,
            leading_price: None,
        }
    }

    #[tokio::test]
    async fn board_trends_requires_authentication() {
        let (app, _) = test_app(true);
        let (st, _) = send_req(&app, Method::POST, "/api/market/board-trends", None, Some(json!({}))).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let (app, _) = test_app(true);
        let (st, j) = send_req(&app, Method::GET, "/api/health", None, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(j["status"], "ok");
    }

    #[tokio::test]
    async fn auth_register_login_refresh_and_logout_flow() {
        let (app, _) = test_app(true);

        let (st, reg) = send_req(
            &app,
            Method::POST,
            "/api/auth/register",
            None,
            Some(json!({"username": "alice", "password": "password123", "device_name": "Desktop"})),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert!(reg["access_token"].as_str().is_some());
        let rt1 = reg["refresh_token"].as_str().unwrap().to_string();
        assert_eq!(reg["user"]["username"], "alice");

        let (st, _) = send_req(
            &app,
            Method::POST,
            "/api/auth/login",
            None,
            Some(json!({"username": "alice", "password": "wrong"})),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        let (st, refreshed) = send_req(
            &app,
            Method::POST,
            "/api/auth/refresh",
            None,
            Some(json!({"refresh_token": rt1})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let rt2 = refreshed["refresh_token"].as_str().unwrap().to_string();
        assert_ne!(rt1, rt2);

        // Reusing rotated rt1 must fail
        let (st, _) = send_req(&app, Method::POST, "/api/auth/refresh", None, Some(json!({"refresh_token": rt1}))).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        let (st, _) = send_req(&app, Method::POST, "/api/auth/logout", None, Some(json!({"refresh_token": rt2}))).await;
        assert_eq!(st, StatusCode::OK);

        // Refresh with revoked rt2 fails
        let (st, _) = send_req(&app, Method::POST, "/api/auth/refresh", None, Some(json!({"refresh_token": rt2}))).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn sync_snapshot_cas_and_conflict_409() {
        let (app, _) = test_app(true);
        let token = register_token(&app, "bob").await;

        let (st, j0) = send_req(&app, Method::GET, "/api/sync/snapshot", Some(&token), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(j0["version"], 0);
        assert!(j0["payload"].is_null());

        let (st, j1) = send_req(
            &app,
            Method::PUT,
            "/api/sync/snapshot",
            Some(&token),
            Some(json!({"base_version": 0, "payload": {"settings": {"theme": "dark"}}})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(j1["version"], 1);

        // Stale PUT returns 409 Conflict with current server payload
        let (st, jc) = send_req(
            &app,
            Method::PUT,
            "/api/sync/snapshot",
            Some(&token),
            Some(json!({"base_version": 0, "payload": {"settings": {"theme": "light"}}})),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(jc["version"], 1);
        assert_eq!(jc["payload"]["settings"]["theme"], "dark");
    }

    #[tokio::test]
    async fn hist_minute_archive_roundtrip_serves_compressed_bars() {
        let (app, state) = test_app(true);
        let sample = HistoricalMinuteData {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            date: "2026-12-01".to_string(),
            prev_close: Some(1500.0),
            interval_minutes: 1,
            source: "tencent".to_string(),
            bars: vec![
                minute_bar("2026-12-01 09:30", 1505.0, 1000),
                minute_bar("2026-12-01 15:00", 1510.0, 800),
            ],
            volume_compare: None,
        };
        state.db.store_archived_hist_minute("CN:sh600519", &sample).unwrap();

        let token = register_token(&app, "carol").await;
        let (st, j) = send_req(
            &app,
            Method::GET,
            "/api/market/hist-minute?code=sh600519&market=CN&date=2026-12-01",
            Some(&token),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(j["source"], "archive");
        assert_eq!(j["date"], "2026-12-01");
        assert_eq!(j["bars"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn hist_minute_archive_write_guards_reject_in_progress_and_incomplete() {
        use chrono::{FixedOffset, TimeZone};
        use quant_core::datasource::hist_minute::{
            is_hist_minute_complete, is_trade_date_closed, should_archive_hist_minute,
        };

        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        let morning = tz.with_ymd_and_hms(2026, 12, 22, 11, 22, 0).unwrap();
        let ready = tz.with_ymd_and_hms(2026, 12, 22, 15, 5, 0).unwrap();

        assert!(!is_trade_date_closed("2026-12-22", morning));
        assert!(!is_trade_date_closed("2026-12-23", morning));
        assert!(is_trade_date_closed("2026-12-01", morning));

        let incomplete = HistoricalMinuteData {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            date: "2026-12-01".to_string(),
            prev_close: Some(1500.0),
            interval_minutes: 1,
            source: "tencent".to_string(),
            bars: vec![minute_bar("2026-12-01 11:22", 1505.0, 1000)],
            volume_compare: None,
        };
        assert!(!is_hist_minute_complete(&incomplete.bars));
        assert!(!should_archive_hist_minute(&incomplete, morning));

        let today_complete = HistoricalMinuteData {
            date: "2026-12-22".to_string(),
            bars: vec![
                minute_bar("2026-12-22 09:30", 1505.0, 1000),
                minute_bar("2026-12-22 15:00", 1510.0, 800),
            ],
            ..incomplete
        };
        assert!(!should_archive_hist_minute(&today_complete, morning));
        assert!(should_archive_hist_minute(&today_complete, ready));
    }

    #[tokio::test]
    async fn strategy_position_crud_updates_sync_snapshot_allows_etf_and_rejects_index() {
        let (app, _) = test_app(true);
        let token = register_token(&app, "dave").await;

        let (st, _) = send_req(
            &app,
            Method::PUT,
            "/api/sync/snapshot",
            Some(&token),
            Some(json!({
                "base_version": 0,
                "payload": {
                    "schema_version": 1,
                    "watchlist": {"items": [{"code": "sh600519", "market": "CN", "name": "贵州茅台"}], "groups": []},
                    "settings": {"theme": "dark", "ticker_signal_mode": "active"}
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        // Index position rejected with 400
        let (st, _) = send_req(
            &app,
            Method::PUT,
            "/api/strategy/position",
            Some(&token),
            Some(json!({"code": "sh000001", "market": "CN", "cost_price": 3200.0})),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // Valid A-share position upserts & bumps version to 2
        let (st, ok_json) = send_req(
            &app,
            Method::PUT,
            "/api/strategy/position",
            Some(&token),
            Some(json!({"code": "sh600519", "market": "CN", "cost_price": 1500.0, "quantity": 100.0, "stop_loss_pct": 5.0})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(ok_json["version"], 2);
        assert_eq!(ok_json["position"]["code"], "sh600519");

        // Sync snapshot preserves watchlist & settings AND contains the new position
        let (_, snap) = send_req(&app, Method::GET, "/api/sync/snapshot", Some(&token), None).await;
        assert_eq!(snap["version"], 2);
        assert_eq!(snap["payload"]["settings"]["theme"], "dark");
        assert_eq!(snap["payload"]["watchlist"]["items"][0]["code"], "sh600519");
        assert_eq!(snap["payload"]["positions"][0]["cost_price"], 1500.0);

        let (st, del) = send_req(&app, Method::DELETE, "/api/strategy/position?code=sh600519&market=CN", Some(&token), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(del["version"], 3);

        // ETF & LOF positions succeed; LOF/HK/US return null profile/signal without network
        let (st, etf) = send_req(
            &app,
            Method::PUT,
            "/api/strategy/position",
            Some(&token),
            Some(json!({"code": "sh510300", "market": "CN", "cost_price": 3.852})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(etf["version"], 4);

        let (st, lof) = send_req(
            &app,
            Method::PUT,
            "/api/strategy/position",
            Some(&token),
            Some(json!({"code": "sz161725", "market": "CN", "cost_price": 1.125})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(lof["version"], 5);

        let (st, lof_detail) = send_req(&app, Method::GET, "/api/strategy/detail?code=sz161725&market=CN", Some(&token), None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(lof_detail["profile"].is_null());
        assert!(lof_detail["signal"].is_null());
        assert_eq!(lof_detail["position"]["cost_price"], 1.125);

        for (code, market) in [("00700", "HK"), ("AAPL", "US")] {
            let (st, detail) = send_req(&app, Method::GET, &format!("/api/strategy/detail?code={code}&market={market}"), Some(&token), None).await;
            assert_eq!(st, StatusCode::OK);
            assert!(detail["profile"].is_null());
            assert!(detail["signal"].is_null());
        }
    }

    #[tokio::test]
    async fn watchlist_add_updates_sync_snapshot_and_group_membership() {
        let (app, _) = test_app(true);
        let token = register_token(&app, "frank").await;

        let (st, _) = send_req(
            &app,
            Method::PUT,
            "/api/sync/snapshot",
            Some(&token),
            Some(json!({
                "base_version": 0,
                "payload": {
                    "schema_version": 1,
                    "watchlist": {
                        "items": [{"code": "sh600519", "market": "CN", "name": "贵州茅台"}],
                        "groups": [
                            {"name": "主线趋势", "sort_order": 0, "members": [["sh600519", "CN"]]},
                            {"name": "核心ETF", "sort_order": 1, "members": []}
                        ]
                    },
                    "settings": {"theme": "dark"}
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let add_body = json!({"code": "sh512480", "market": "CN", "name": "半导体ETF", "group_name": "核心ETF"});
        let (st, j1) = send_req(&app, Method::POST, "/api/watchlist/add", Some(&token), Some(add_body.clone())).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(j1["version"], 2);
        assert_eq!(j1["added"], true);
        assert_eq!(j1["group_name"], "核心ETF");

        // Idempotent duplicate add
        let (st, j2) = send_req(&app, Method::POST, "/api/watchlist/add", Some(&token), Some(add_body)).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(j2["version"], 2);
        assert_eq!(j2["added"], false);

        let (_, js) = send_req(&app, Method::GET, "/api/sync/snapshot", Some(&token), None).await;
        assert_eq!(js["version"], 2);
        assert_eq!(js["payload"]["watchlist"]["items"].as_array().unwrap().len(), 2);
        assert_eq!(js["payload"]["watchlist"]["groups"][1]["members"][0][0], "sh512480");

        let (st, jga) = send_req(
            &app,
            Method::PUT,
            "/api/watchlist/group",
            Some(&token),
            Some(json!({"code": "sh512480", "market": "CN", "group_name": "主线趋势", "member": true})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(jga["version"], 3);
        assert_eq!(jga["changed"], true);
        assert_eq!(jga["groups"].as_array().unwrap().len(), 2);

        let (st, jgr) = send_req(
            &app,
            Method::PUT,
            "/api/watchlist/group",
            Some(&token),
            Some(json!({"code": "sh512480", "market": "CN", "group_name": "核心ETF", "member": false})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(jgr["version"], 4);
        assert_eq!(jgr["groups"], json!(["主线趋势"]));

        // Removing from last group rejected with 400
        let (st, _) = send_req(
            &app,
            Method::PUT,
            "/api/watchlist/group",
            Some(&token),
            Some(json!({"code": "sh512480", "market": "CN", "group_name": "主线趋势", "member": false})),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        let (st, jrm) = send_req(&app, Method::DELETE, "/api/watchlist/item?code=sh512480&market=CN", Some(&token), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(jrm["version"], 5);
        assert_eq!(jrm["removed"], true);
    }
}
