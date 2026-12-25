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
        // A-share & ETF Strategy Backtest, Live Signals, Preference & Positions
        .route("/api/strategy/overview", get(strategy_api::strategy_overview))
        .route("/api/strategy/refresh", post(strategy_api::strategy_refresh))
        .route("/api/strategy/detail", get(strategy_api::strategy_detail))
        .route("/api/strategy/preference", put(strategy_api::set_preference))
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

    async fn read_json(res: axum::response::Response) -> serde_json::Value {
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn board_trends_requires_authentication() {
        let (app, _) = test_app(true);
        let res = app.oneshot(Request::builder()
            .method(Method::POST)
            .uri("/api/market/board-trends")
            .header("content-type", "application/json")
            .body(Body::from("{}")).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let (app, _) = test_app(true);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let json = read_json(res).await;
        assert_eq!(json["status"], "ok");
    }

    #[tokio::test]
    async fn auth_register_login_refresh_and_logout_flow() {
        let (app, _) = test_app(true);

        // Register
        let reg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "username": "alice",
                            "password": "password123",
                            "device_name": "Desktop"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reg_res.status(), StatusCode::CREATED);
        let reg_json = read_json(reg_res).await;
        assert!(reg_json["access_token"].as_str().is_some());
        let rt1 = reg_json["refresh_token"].as_str().unwrap().to_string();
        assert_eq!(reg_json["user"]["username"], "alice");

        // Login with wrong password fails
        let bad_login = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"username": "alice", "password": "wrong"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_login.status(), StatusCode::UNAUTHORIZED);

        // Refresh rotates token
        let ref_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/refresh")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"refresh_token": rt1}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ref_res.status(), StatusCode::OK);
        let ref_json = read_json(ref_res).await;
        let rt2 = ref_json["refresh_token"].as_str().unwrap().to_string();
        assert_ne!(rt1, rt2);

        // Reusing rotated rt1 must fail
        let replay = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/refresh")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"refresh_token": rt1}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);

        // Logout revokes rt2
        let logout_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/logout")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"refresh_token": rt2}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(logout_res.status(), StatusCode::OK);

        // Refresh with revoked rt2 fails
        let after_logout = app
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/refresh")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"refresh_token": rt2}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn sync_snapshot_cas_and_conflict_409() {
        let (app, _) = test_app(true);

        // Register user
        let reg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"username": "bob", "password": "password123"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let token = read_json(reg_res).await["access_token"]
            .as_str()
            .unwrap()
            .to_string();

        // Initial GET returns version 0, payload null
        let get0 = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/sync/snapshot")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get0.status(), StatusCode::OK);
        let j0 = read_json(get0).await;
        assert_eq!(j0["version"], 0);
        assert!(j0["payload"].is_null());

        // First PUT with base_version 0 succeeds -> version 1
        let put1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/sync/snapshot")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "base_version": 0,
                            "payload": { "settings": { "theme": "dark" } }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put1.status(), StatusCode::OK);
        let j1 = read_json(put1).await;
        assert_eq!(j1["version"], 1);

        // Stale PUT with base_version 0 returns 409 Conflict with current server payload
        let conflict = app
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/sync/snapshot")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "base_version": 0,
                            "payload": { "settings": { "theme": "light" } }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
        let jc = read_json(conflict).await;
        assert_eq!(jc["version"], 1);
        assert_eq!(jc["payload"]["settings"]["theme"], "dark");
    }

    #[tokio::test]
    async fn hist_minute_archive_roundtrip_serves_compressed_bars() {
        let (app, state) = test_app(true);

        // Seed archive directly
        let sample = HistoricalMinuteData {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            date: "2026-12-01".to_string(),
            prev_close: Some(1500.0),
            interval_minutes: 1,
            source: "tencent".to_string(),
            bars: vec![
                MinuteData {
                    time: "2026-12-01 09:30".to_string(),
                    price: 1505.0,
                    open: 1505.0,
                    high: 1505.0,
                    low: 1505.0,
                    volume: 1000,
                    avg_price: 1505.0,
                    leading_price: None,
                },
                MinuteData {
                    time: "2026-12-01 15:00".to_string(),
                    price: 1510.0,
                    open: 1510.0,
                    high: 1510.0,
                    low: 1510.0,
                    volume: 800,
                    avg_price: 1510.0,
                    leading_price: None,
                },
            ],
            volume_compare: None,
        };
        state
            .db
            .store_archived_hist_minute("CN:sh600519", &sample)
            .unwrap();

        // Register & query /api/market/hist-minute
        let reg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"username": "carol", "password": "password123"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let token = read_json(reg_res).await["access_token"]
            .as_str()
            .unwrap()
            .to_string();

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/market/hist-minute?code=sh600519&market=CN&date=2026-12-01")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let json = read_json(res).await;
        assert_eq!(json["source"], "archive");
        assert_eq!(json["date"], "2026-12-01");
        assert_eq!(json["bars"].as_array().unwrap().len(), 2);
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
            bars: vec![MinuteData {
                time: "2026-12-01 11:22".to_string(),
                price: 1505.0,
                open: 1505.0,
                high: 1505.0,
                low: 1505.0,
                volume: 1000,
                avg_price: 1505.0,
                leading_price: None,
            }],
            volume_compare: None,
        };
        assert!(!is_hist_minute_complete(&incomplete.bars));
        assert!(!should_archive_hist_minute(&incomplete, morning));

        let today_complete = HistoricalMinuteData {
            date: "2026-12-22".to_string(),
            bars: vec![
                MinuteData {
                    time: "2026-12-22 09:30".to_string(),
                    price: 1505.0,
                    open: 1505.0,
                    high: 1505.0,
                    low: 1505.0,
                    volume: 1000,
                    avg_price: 1505.0,
                    leading_price: None,
                },
                MinuteData {
                    time: "2026-12-22 15:00".to_string(),
                    price: 1510.0,
                    open: 1510.0,
                    high: 1510.0,
                    low: 1510.0,
                    volume: 800,
                    avg_price: 1510.0,
                    leading_price: None,
                },
            ],
            ..incomplete.clone()
        };
        assert!(!should_archive_hist_minute(&today_complete, morning));
        assert!(should_archive_hist_minute(&today_complete, ready));
    }

    #[tokio::test]
    async fn strategy_position_crud_updates_sync_snapshot_allows_etf_and_rejects_index() {
        let (app, _) = test_app(true);

        let reg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"username": "dave", "password": "password123"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let token = read_json(reg_res).await["access_token"]
            .as_str()
            .unwrap()
            .to_string();

        // Seed initial sync snapshot with watchlist & settings
        let put_init = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/sync/snapshot")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "base_version": 0,
                            "payload": {
                                "schema_version": 1,
                                "watchlist": {
                                    "items": [{"code": "sh600519", "market": "CN", "name": "贵州茅台"}],
                                    "groups": []
                                },
                                "settings": {"theme": "dark", "ticker_signal_mode": "active"}
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_init.status(), StatusCode::OK);

        // Index position must be rejected with 400
        let bad_index = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/strategy/position")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sh000001",
                            "market": "CN",
                            "cost_price": 3200.0
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_index.status(), StatusCode::BAD_REQUEST);

        // Valid A-share position upserts cleanly & bumps snapshot version to 2
        let ok_pos = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/strategy/position")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sh600519",
                            "market": "CN",
                            "cost_price": 1500.0,
                            "quantity": 100.0,
                            "stop_loss_pct": 5.0
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_pos.status(), StatusCode::OK);
        let ok_json = read_json(ok_pos).await;
        assert_eq!(ok_json["version"], 2);
        assert_eq!(ok_json["position"]["code"], "sh600519");

        // Sync snapshot preserves watchlist & settings AND contains the new position
        let snap = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/sync/snapshot")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let snap_json = read_json(snap).await;
        assert_eq!(snap_json["version"], 2);
        assert_eq!(snap_json["payload"]["settings"]["theme"], "dark");
        assert_eq!(
            snap_json["payload"]["watchlist"]["items"][0]["code"],
            "sh600519"
        );
        assert_eq!(
            snap_json["payload"]["positions"][0]["cost_price"],
            1500.0
        );

        // Delete position bumps snapshot version to 3 and clears positions array
        let del_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri("/api/strategy/position?code=sh600519&market=CN")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(del_res.status(), StatusCode::OK);
        assert_eq!(read_json(del_res).await["version"], 3);

        // ETF position is supported (3-decimal cost); CN ETFs are now strategy-eligible
        let ok_etf = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/strategy/position")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sh510300",
                            "market": "CN",
                            "cost_price": 3.852
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_etf.status(), StatusCode::OK);
        assert_eq!(read_json(ok_etf).await["version"], 4);

        // LOF / HK / US remain position-capable non-strategy symbols returning null profile without network
        let ok_lof = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/strategy/position")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sz161725",
                            "market": "CN",
                            "cost_price": 1.125
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_lof.status(), StatusCode::OK);
        assert_eq!(read_json(ok_lof).await["version"], 5);

        let lof_detail = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/strategy/detail?code=sz161725&market=CN")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(lof_detail.status(), StatusCode::OK);
        let lof_json = read_json(lof_detail).await;
        assert!(lof_json["profile"].is_null());
        assert!(lof_json["signal"].is_null());
        assert_eq!(lof_json["position"]["cost_price"], 1.125);

        for (code, market) in [("00700", "HK"), ("AAPL", "US")] {
            let detail = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/strategy/detail?code={code}&market={market}"))
                        .header("authorization", format!("Bearer {}", token))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(detail.status(), StatusCode::OK);
            let json = read_json(detail).await;
            assert!(json["profile"].is_null());
            assert!(json["signal"].is_null());
        }
    }

    #[tokio::test]
    async fn strategy_preference_endpoint_returns_benign_balanced_noop() {
        let (app, _) = test_app(true);

        let reg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"username": "eve", "password": "password123"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let token = read_json(reg_res).await["access_token"]
            .as_str()
            .unwrap()
            .to_string();

        let r1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/strategy/preference")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"preference": "win_rate"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::OK);
        let j1 = read_json(r1).await;
        assert_eq!(j1["preference"], "balanced");
        assert_eq!(j1["overview"]["preference"], "balanced");
    }

    #[tokio::test]
    async fn watchlist_add_updates_sync_snapshot_and_group_membership() {
        let (app, _) = test_app(true);

        let reg_res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/auth/register")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"username": "frank", "password": "password123"})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let token = read_json(reg_res).await["access_token"]
            .as_str()
            .unwrap()
            .to_string();

        // Seed initial snapshot with two groups
        let put_init = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/sync/snapshot")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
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
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(put_init.status(), StatusCode::OK);

        // Add new stock into 核心ETF
        let add1 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/watchlist/add")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sh512480",
                            "market": "CN",
                            "name": "半导体ETF",
                            "group_name": "核心ETF"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(add1.status(), StatusCode::OK);
        let j1 = read_json(add1).await;
        assert_eq!(j1["version"], 2);
        assert_eq!(j1["added"], true);
        assert_eq!(j1["group_name"], "核心ETF");

        // Adding same stock to same group again is idempotent
        let add2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/watchlist/add")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sh512480",
                            "market": "CN",
                            "name": "半导体ETF",
                            "group_name": "核心ETF"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(add2.status(), StatusCode::OK);
        let j2 = read_json(add2).await;
        assert_eq!(j2["version"], 2);
        assert_eq!(j2["added"], false);

        // Snapshot reflects new item and group membership
        let snap = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/sync/snapshot")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let js = read_json(snap).await;
        assert_eq!(js["version"], 2);
        assert_eq!(js["payload"]["watchlist"]["items"].as_array().unwrap().len(), 2);
        assert_eq!(
            js["payload"]["watchlist"]["groups"][1]["members"][0][0],
            "sh512480"
        );

        // Toggle sh512480 into 主线趋势 as well
        let grp_add = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/watchlist/group")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sh512480",
                            "market": "CN",
                            "group_name": "主线趋势",
                            "member": true
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(grp_add.status(), StatusCode::OK);
        let jga = read_json(grp_add).await;
        assert_eq!(jga["version"], 3);
        assert_eq!(jga["changed"], true);
        assert_eq!(jga["groups"].as_array().unwrap().len(), 2);

        // Removing from 核心ETF succeeds because 主线趋势 remains
        let grp_rm = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/watchlist/group")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sh512480",
                            "market": "CN",
                            "group_name": "核心ETF",
                            "member": false
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(grp_rm.status(), StatusCode::OK);
        let jgr = read_json(grp_rm).await;
        assert_eq!(jgr["version"], 4);
        assert_eq!(jgr["groups"], serde_json::json!(["主线趋势"]));

        // Removing from last group is rejected with 400
        let grp_last = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri("/api/watchlist/group")
                    .header("authorization", format!("Bearer {}", token))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "code": "sh512480",
                            "market": "CN",
                            "group_name": "主线趋势",
                            "member": false
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(grp_last.status(), StatusCode::BAD_REQUEST);

        // Remove sh512480 completely from watchlist
        let rm = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri("/api/watchlist/item?code=sh512480&market=CN")
                    .header("authorization", format!("Bearer {}", token))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rm.status(), StatusCode::OK);
        let jrm = read_json(rm).await;
        assert_eq!(jrm["version"], 5);
        assert_eq!(jrm["removed"], true);
    }
}
