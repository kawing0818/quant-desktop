use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::auth::{json_error, AuthUser};
use crate::db::SyncUpdateError;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct SnapshotGetResp {
    pub version: i64,
    pub updated_at: Option<String>,
    pub payload: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct SnapshotPutReq {
    pub base_version: i64,
    pub payload: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct SnapshotPutOkResp {
    pub version: i64,
    pub updated_at: String,
}

#[derive(Debug, Serialize)]
pub struct SnapshotConflictResp {
    pub version: i64,
    pub updated_at: String,
    pub payload: serde_json::Value,
}

pub async fn get_snapshot(State(state): State<AppState>, user: AuthUser) -> Response {
    match state.db.get_sync_snapshot(user.user_id) {
        Ok(Some(row)) => {
            let payload = serde_json::from_str::<serde_json::Value>(&row.payload_json).ok();
            (
                StatusCode::OK,
                Json(SnapshotGetResp {
                    version: row.version,
                    updated_at: Some(row.updated_at),
                    payload,
                }),
            )
                .into_response()
        }
        Ok(None) => (
            StatusCode::OK,
            Json(SnapshotGetResp {
                version: 0,
                updated_at: None,
                payload: None,
            }),
        )
            .into_response(),
        Err(e) => {
            tracing::error!("get_sync_snapshot failed for user {}: {}", user.user_id, e);
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "读取同步状态失败")
        }
    }
}

pub async fn put_snapshot(
    State(state): State<AppState>,
    user: AuthUser,
    Json(req): Json<SnapshotPutReq>,
) -> Response {
    let payload_json = match serde_json::to_string(&req.payload) {
        Ok(s) => s,
        Err(e) => return json_error(StatusCode::BAD_REQUEST, format!("无效的同步载荷: {}", e)),
    };

    match state
        .db
        .put_sync_snapshot(user.user_id, req.base_version, &payload_json)
    {
        Ok((version, updated_at)) => (
            StatusCode::OK,
            Json(SnapshotPutOkResp {
                version,
                updated_at,
            }),
        )
            .into_response(),
        Err(SyncUpdateError::Conflict(current)) => {
            let payload = serde_json::from_str::<serde_json::Value>(&current.payload_json)
                .unwrap_or(serde_json::Value::Null);
            (
                StatusCode::CONFLICT,
                Json(SnapshotConflictResp {
                    version: current.version,
                    updated_at: current.updated_at,
                    payload,
                }),
            )
                .into_response()
        }
        Err(SyncUpdateError::Db(e)) => {
            tracing::error!("put_sync_snapshot failed for user {}: {}", user.user_id, e);
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "保存同步状态失败")
        }
    }
}
