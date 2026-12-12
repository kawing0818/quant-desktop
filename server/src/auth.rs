use axum::extract::{FromRequestParts, State};
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use chrono::{Duration as ChronoDuration, Utc};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::state::AppState;

const ACCESS_TOKEN_TTL_SECS: i64 = 2 * 3600; // 2 hours
const REFRESH_TOKEN_TTL_DAYS: i64 = 30; // 30 days

#[derive(Debug, Serialize)]
pub struct ErrorBody {
    pub error: String,
}

pub fn json_error(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(ErrorBody { error: msg.into() })).into_response()
}

#[derive(Debug, Serialize, Deserialize)]
struct AccessClaims {
    sub: i64,
    username: String,
    exp: usize,
    iat: usize,
}

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: i64,
    #[allow(dead_code)]
    pub username: String,
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let Some(auth_header) = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
        else {
            return Err(json_error(StatusCode::UNAUTHORIZED, "缺少身份验证令牌"));
        };

        let Some(token) = auth_header.strip_prefix("Bearer ").map(|s| s.trim()) else {
            return Err(json_error(StatusCode::UNAUTHORIZED, "令牌格式无效"));
        };

        let data = decode::<AccessClaims>(
            token,
            &DecodingKey::from_secret(state.jwt_secret.as_bytes()),
            &Validation::default(),
        )
        .map_err(|_| json_error(StatusCode::UNAUTHORIZED, "令牌已过期或无效"))?;

        Ok(AuthUser {
            user_id: data.claims.sub,
            username: data.claims.username,
        })
    }
}

#[derive(Debug, Deserialize)]
pub struct RegisterReq {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub device_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LoginReq {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub device_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RefreshReq {
    pub refresh_token: String,
}

#[derive(Debug, Deserialize)]
pub struct LogoutReq {
    pub refresh_token: String,
}

#[derive(Debug, Serialize)]
pub struct UserInfo {
    pub id: i64,
    pub username: String,
}

#[derive(Debug, Serialize)]
pub struct AuthTokensResp {
    pub access_token: String,
    pub refresh_token: String,
    pub user: UserInfo,
}

#[derive(Debug, Serialize)]
pub struct RefreshResp {
    pub access_token: String,
    pub refresh_token: String,
}

fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("密码加密失败: {}", e))
}

fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn issue_access_token(user_id: i64, username: &str, secret: &str) -> Result<String, String> {
    let now = Utc::now().timestamp();
    let claims = AccessClaims {
        sub: user_id,
        username: username.to_string(),
        iat: now as usize,
        exp: (now + ACCESS_TOKEN_TTL_SECS) as usize,
    };
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(|e| format!("签发令牌失败: {}", e))
}

fn generate_refresh_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn hash_refresh_token(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn generate_random_secret() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> Response {
    if !state.allow_registration {
        return json_error(StatusCode::FORBIDDEN, "服务器已关闭新用户注册");
    }

    let username = req.username.trim();
    if username.len() < 2 || username.len() > 32 {
        return json_error(StatusCode::BAD_REQUEST, "用户名长度需在 2–32 个字符之间");
    }
    if req.password.len() < 6 || req.password.len() > 128 {
        return json_error(StatusCode::BAD_REQUEST, "密码长度需在 6–128 个字符之间");
    }

    match state.db.find_user_by_username(username) {
        Ok(Some(_)) => return json_error(StatusCode::CONFLICT, "用户名已存在"),
        Ok(None) => {}
        Err(e) => {
            tracing::error!("register db lookup failed: {}", e);
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "数据库错误");
        }
    }

    let hash = match hash_password(&req.password) {
        Ok(h) => h,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let user = match state.db.create_user(username, &hash) {
        Ok(u) => u,
        Err(e) => {
            tracing::error!("create_user failed: {}", e);
            return json_error(StatusCode::CONFLICT, "创建用户失败");
        }
    };

    let access_token = match issue_access_token(user.id, &user.username, &state.jwt_secret) {
        Ok(t) => t,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let refresh_token = generate_refresh_token();
    let token_hash = hash_refresh_token(&refresh_token);
    let expires_at = (Utc::now() + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS)).timestamp();
    let device_name = req
        .device_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown");

    if let Err(e) = state
        .db
        .insert_refresh_token(user.id, &token_hash, device_name, expires_at)
    {
        tracing::error!("insert_refresh_token failed: {}", e);
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "保存登录会话失败");
    }

    (
        StatusCode::CREATED,
        Json(AuthTokensResp {
            access_token,
            refresh_token,
            user: UserInfo {
                id: user.id,
                username: user.username,
            },
        }),
    )
        .into_response()
}

pub async fn login(State(state): State<AppState>, Json(req): Json<LoginReq>) -> Response {
    let username = req.username.trim();
    let user = match state.db.find_user_by_username(username) {
        Ok(Some(u)) => u,
        Ok(None) => return json_error(StatusCode::UNAUTHORIZED, "用户名或密码错误"),
        Err(e) => {
            tracing::error!("login db error: {}", e);
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "数据库错误");
        }
    };

    if !verify_password(&req.password, &user.password_hash) {
        return json_error(StatusCode::UNAUTHORIZED, "用户名或密码错误");
    }

    let access_token = match issue_access_token(user.id, &user.username, &state.jwt_secret) {
        Ok(t) => t,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let refresh_token = generate_refresh_token();
    let token_hash = hash_refresh_token(&refresh_token);
    let expires_at = (Utc::now() + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS)).timestamp();
    let device_name = req
        .device_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown");

    if let Err(e) = state
        .db
        .insert_refresh_token(user.id, &token_hash, device_name, expires_at)
    {
        tracing::error!("insert_refresh_token failed: {}", e);
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "保存登录会话失败");
    }

    (
        StatusCode::OK,
        Json(AuthTokensResp {
            access_token,
            refresh_token,
            user: UserInfo {
                id: user.id,
                username: user.username,
            },
        }),
    )
        .into_response()
}

pub async fn refresh(State(state): State<AppState>, Json(req): Json<RefreshReq>) -> Response {
    let raw = req.refresh_token.trim();
    if raw.is_empty() {
        return json_error(StatusCode::UNAUTHORIZED, "缺少刷新令牌");
    }

    let token_hash = hash_refresh_token(raw);
    let row = match state.db.find_refresh_token(&token_hash) {
        Ok(Some(r)) => r,
        Ok(None) => return json_error(StatusCode::UNAUTHORIZED, "刷新令牌无效"),
        Err(e) => {
            tracing::error!("refresh lookup failed: {}", e);
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "数据库错误");
        }
    };

    let now = Utc::now().timestamp();
    if row.revoked || row.expires_at <= now {
        return json_error(StatusCode::UNAUTHORIZED, "刷新令牌已失效，请重新登录");
    }

    let user = match state.db.find_user_by_id(row.user_id) {
        Ok(Some(u)) => u,
        Ok(None) => return json_error(StatusCode::UNAUTHORIZED, "用户不存在"),
        Err(e) => {
            tracing::error!("refresh user lookup failed: {}", e);
            return json_error(StatusCode::INTERNAL_SERVER_ERROR, "数据库错误");
        }
    };

    // Rotate refresh token: revoke old and issue new
    if let Err(e) = state.db.revoke_refresh_token_by_id(row.id) {
        tracing::error!("revoke old refresh token failed: {}", e);
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "刷新令牌失败");
    }

    let access_token = match issue_access_token(user.id, &user.username, &state.jwt_secret) {
        Ok(t) => t,
        Err(e) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let new_refresh = generate_refresh_token();
    let new_hash = hash_refresh_token(&new_refresh);
    let expires_at = (Utc::now() + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS)).timestamp();

    if let Err(e) = state
        .db
        .insert_refresh_token(user.id, &new_hash, &row.device_name, expires_at)
    {
        tracing::error!("insert rotated refresh token failed: {}", e);
        return json_error(StatusCode::INTERNAL_SERVER_ERROR, "保存刷新令牌失败");
    }

    (
        StatusCode::OK,
        Json(RefreshResp {
            access_token,
            refresh_token: new_refresh,
        }),
    )
        .into_response()
}

pub async fn logout(State(state): State<AppState>, Json(req): Json<LogoutReq>) -> Response {
    let raw = req.refresh_token.trim();
    if !raw.is_empty() {
        let hash = hash_refresh_token(raw);
        let _ = state.db.revoke_refresh_token_by_hash(&hash);
    }
    (StatusCode::OK, Json(serde_json::json!({ "ok": true }))).into_response()
}
