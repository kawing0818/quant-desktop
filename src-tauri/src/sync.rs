use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::db::{keys, Database, DEFAULT_GROUP_NAME};

/// Explicit whitelist of cross-device settings eligible for cloud sync.
///
/// Device-local keys (`WINDOW_*`, `TICKER_X/Y/HEIGHT`, `TICKER_VISIBLE`,
/// `AUTO_LAUNCH`, `SILENT_START`, `BOSS_KEY`, `TICKER_HOTKEY`, `GROUPS_MIGRATED`,
/// `SYNC_*`) must NEVER appear here.
pub const SYNCABLE_SETTING_KEYS: &[&str] = &[
    keys::ACTIVE_DATASOURCE,
    keys::THEME,
    keys::INDEX_CODES,
    keys::MARKET_OVERVIEW_VISIBLE,
    keys::SECTOR_TOP_N,
    keys::TICKER_TRANSPARENT,
    keys::TICKER_PLATE_MODE,
    keys::TICKER_PLATE_OPACITY,
    keys::TICKER_CLICK_WAKES,
    keys::TICKER_ITEMS_PER_PAGE,
    keys::TICKER_ROTATE_SECONDS,
    keys::TICKER_CHART_MODE,
    keys::TICKER_CHART_STYLE,
    keys::TICKER_KEEP_IN_SCREEN,
    keys::TICKER_SHOW_INDICES,
    keys::TICKER_SHOW_OVERVIEW,
    keys::TICKER_HOVER_DETAIL,
    keys::TICKER_HOVER_DETAIL_DUAL,
    keys::TICKER_SHOW_TURNOVER_DELTA,
    keys::TICKER_NEARBY_MA_MODE,
    keys::TICKER_NEARBY_MA_THRESHOLD,
    keys::TICKER_SIGNAL_MODE,
    keys::TICKER_SIGNAL_ALERT_MODE,
    keys::TICKER_SORT_MODE,
    keys::WATCHLIST_COLUMNS,
    keys::WATCHLIST_DEFAULT_SORT,
    keys::COLOR_SCHEME,
    keys::MINUTE_SHOW_NEARBY_MA,
    keys::MINUTE_SHOW_COMPARE_AVG5,
];

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWatchItem {
    pub code: String,
    pub market: String,
    pub name: String,
    pub ticker_enabled: bool,
    pub ticker_order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWatchGroup {
    pub name: String,
    pub sort_order: i32,
    /// Ordered list of `(code, market)` pairs belonging to this group.
    pub members: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncWatchlist {
    #[serde(default)]
    pub items: Vec<SyncWatchItem>,
    #[serde(default)]
    pub groups: Vec<SyncWatchGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncPosition {
    pub code: String,
    pub market: String,
    pub cost_price: f64,
    #[serde(default)]
    pub quantity: Option<f64>,
    #[serde(default)]
    pub stop_loss_pct: Option<f64>,
    #[serde(default)]
    pub take_profit_pct: Option<f64>,
    #[serde(default)]
    pub updated_at: String,
}

/// Cloud sync snapshot payload.
///
/// JSON layout matches `server/src/market_api.rs` (`/watchlist/items` + `/settings` + `/positions`)
/// and `server/src/archiver.rs` (`/watchlist/items`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SyncPayload {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub watchlist: SyncWatchlist,
    #[serde(default)]
    pub settings: HashMap<String, String>,
    /// 个股持仓成本与止盈止损配置（旧版快照缺此字段时为 `None`，拉取时不覆盖本地持仓）。
    #[serde(default)]
    pub positions: Option<Vec<SyncPosition>>,
}

/// Normalize and validate a sync server base URL (must be `http://` or `https://`).
pub fn normalize_server_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("请输入服务器地址".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err("服务器地址必须以 http:// 或 https:// 开头".to_string());
    }
    Ok(trimmed.to_string())
}

/// Export local watchlist, groups, memberships, and syncable settings atomically.
pub fn export_sync_payload(db: &Database) -> Result<SyncPayload, String> {
    db.with_connection(|conn| {
        let mut items_by_id: HashMap<i64, (String, String)> = HashMap::new();
        let items: Vec<SyncWatchItem> = {
            let mut stmt = conn.prepare(
                "SELECT id, code, market, name, ticker_enabled, ticker_order
                 FROM watchlist ORDER BY ticker_order ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                let id: i64 = row.get(0)?;
                let code: String = row.get(1)?;
                let market: String = row.get(2)?;
                let name: String = row.get(3)?;
                let ticker_enabled: bool = row.get(4)?;
                let ticker_order: i32 = row.get(5)?;
                Ok((
                    id,
                    SyncWatchItem {
                        code,
                        market,
                        name,
                        ticker_enabled,
                        ticker_order,
                    },
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (id, item) = row?;
                items_by_id.insert(id, (item.code.clone(), item.market.clone()));
                out.push(item);
            }
            out
        };

        let mut group_members: HashMap<i64, Vec<(String, String)>> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT group_id, watch_id FROM watch_group_members
                 ORDER BY group_id ASC, sort_order ASC, watch_id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (gid, wid) = row?;
                if let Some(pair) = items_by_id.get(&wid) {
                    group_members.entry(gid).or_default().push(pair.clone());
                }
            }
        }

        let groups: Vec<SyncWatchGroup> = {
            let mut stmt = conn.prepare(
                "SELECT id, name, sort_order FROM watch_groups
                 ORDER BY sort_order ASC, id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i32>(2)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (gid, name, sort_order) = row?;
                let members = group_members.remove(&gid).unwrap_or_default();
                out.push(SyncWatchGroup {
                    name,
                    sort_order,
                    members,
                });
            }
            out
        };

        let syncable_set: HashSet<&str> = SYNCABLE_SETTING_KEYS.iter().copied().collect();
        let mut settings = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (k, v) = row?;
                if syncable_set.contains(k.as_str()) {
                    settings.insert(k, v);
                }
            }
        }

        let positions: Vec<SyncPosition> = {
            let mut stmt = conn.prepare(
                "SELECT code, market, cost_price, quantity, stop_loss_pct, take_profit_pct, updated_at
                 FROM positions ORDER BY market ASC, code ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(SyncPosition {
                    code: row.get(0)?,
                    market: row.get(1)?,
                    cost_price: row.get(2)?,
                    quantity: row.get(3)?,
                    stop_loss_pct: row.get(4)?,
                    take_profit_pct: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            out
        };

        Ok(SyncPayload {
            schema_version: 1,
            watchlist: SyncWatchlist { items, groups },
            settings,
            positions: Some(positions),
        })
    })
    .map_err(|e| format!("导出本地同步数据失败: {}", e))
}

/// Atomically apply a remote `SyncPayload` into the local SQLite database.
///
/// Rewrites `watchlist`, `watch_groups`, `watch_group_members`, and updates ONLY
/// keys present in `SYNCABLE_SETTING_KEYS`. Device-local settings are untouched.
/// Returns the list of `(key, value)` settings that were applied.
pub fn apply_sync_payload(
    db: &Database,
    payload: &SyncPayload,
) -> Result<Vec<(String, String)>, String> {
    let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();

    db.with_connection(|conn| {
        let tx = conn.transaction()?;

        tx.execute("DELETE FROM watch_group_members", [])?;
        tx.execute("DELETE FROM watch_groups", [])?;
        tx.execute("DELETE FROM watchlist", [])?;

        let mut id_by_key: HashMap<(String, String), i64> = HashMap::new();
        let mut ordered_ids: Vec<i64> = Vec::with_capacity(payload.watchlist.items.len());
        for item in &payload.watchlist.items {
            let code = item.code.trim();
            if code.is_empty() {
                continue;
            }
            let market = if item.market.trim().is_empty() {
                "CN"
            } else {
                item.market.trim()
            };
            let key = (code.to_string(), market.to_string());
            if id_by_key.contains_key(&key) {
                continue;
            }
            tx.execute(
                "INSERT INTO watchlist (code, market, name, added_at, ticker_enabled, ticker_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    code,
                    market,
                    item.name,
                    &now,
                    item.ticker_enabled,
                    item.ticker_order,
                ],
            )?;
            let wid = tx.last_insert_rowid();
            id_by_key.insert(key, wid);
            ordered_ids.push(wid);
        }

        let mut assigned_ids: HashSet<i64> = HashSet::new();
        let mut first_group_id: Option<i64> = None;

        if payload.watchlist.groups.is_empty() {
            tx.execute(
                "INSERT INTO watch_groups (name, sort_order, created_at) VALUES (?1, 0, ?2)",
                params![DEFAULT_GROUP_NAME, &now],
            )?;
            let gid = tx.last_insert_rowid();
            first_group_id = Some(gid);
        } else {
            let mut sorted_groups = payload.watchlist.groups.clone();
            sorted_groups.sort_by_key(|g| g.sort_order);
            for (idx, group) in sorted_groups.iter().enumerate() {
                let name = if group.name.trim().is_empty() {
                    DEFAULT_GROUP_NAME
                } else {
                    group.name.trim()
                };
                tx.execute(
                    "INSERT INTO watch_groups (name, sort_order, created_at) VALUES (?1, ?2, ?3)",
                    params![name, idx as i32, &now],
                )?;
                let gid = tx.last_insert_rowid();
                if first_group_id.is_none() {
                    first_group_id = Some(gid);
                }
                for (m_idx, (code, market)) in group.members.iter().enumerate() {
                    let key = (code.trim().to_string(), market.trim().to_string());
                    if let Some(&wid) = id_by_key.get(&key) {
                        tx.execute(
                            "INSERT OR IGNORE INTO watch_group_members (group_id, watch_id, sort_order)
                             VALUES (?1, ?2, ?3)",
                            params![gid, wid, m_idx as i32],
                        )?;
                        assigned_ids.insert(wid);
                    }
                }
            }
        }

        // Ensure no imported stock is left orphaned outside all groups.
        if let Some(default_gid) = first_group_id {
            let mut next_sort: i32 = tx.query_row(
                "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM watch_group_members WHERE group_id = ?1",
                params![default_gid],
                |row| row.get(0),
            )?;
            for wid in ordered_ids {
                if !assigned_ids.contains(&wid) {
                    tx.execute(
                        "INSERT OR IGNORE INTO watch_group_members (group_id, watch_id, sort_order)
                         VALUES (?1, ?2, ?3)",
                        params![default_gid, wid, next_sort],
                    )?;
                    next_sort += 1;
                }
            }
        }

        // Apply only whitelisted cross-device settings.
        let mut applied_settings = Vec::new();
        for &key in SYNCABLE_SETTING_KEYS {
            if let Some(val) = payload.settings.get(key) {
                tx.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                    params![key, val],
                )?;
                applied_settings.push((key.to_string(), val.clone()));
            }
        }

        // Apply synced stock positions only when the snapshot carries the `positions` field.
        if let Some(ref positions) = payload.positions {
            tx.execute("DELETE FROM positions", [])?;
            for pos in positions {
                let code = pos.code.trim();
                if code.is_empty() || !pos.cost_price.is_finite() || pos.cost_price <= 0.0 {
                    continue;
                }
                let market = if pos.market.trim().is_empty() {
                    "CN"
                } else {
                    pos.market.trim()
                };
                let updated = if pos.updated_at.trim().is_empty() {
                    now.as_str()
                } else {
                    pos.updated_at.trim()
                };
                tx.execute(
                    "INSERT OR REPLACE INTO positions
                     (code, market, cost_price, quantity, stop_loss_pct, take_profit_pct, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        code,
                        market,
                        pos.cost_price,
                        pos.quantity,
                        pos.stop_loss_pct,
                        pos.take_profit_pct,
                        updated,
                    ],
                )?;
            }
        }

        tx.commit()?;
        Ok(applied_settings)
    })
    .map_err(|e| format!("应用云端同步数据失败: {}", e))
}

// ── HTTP Client Helpers ──

fn sync_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .expect("Failed to build sync HTTP client")
    })
}

fn device_name() -> String {
    let os = std::env::consts::OS;
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Desktop".to_string());
    format!("QuantDesktop ({} - {})", host, os)
}

#[derive(Debug, Deserialize)]
struct ErrorBody {
    error: String,
}

async fn parse_error_response(resp: reqwest::Response) -> String {
    let status = resp.status();
    if let Ok(text) = resp.text().await {
        if let Ok(body) = serde_json::from_str::<ErrorBody>(&text) {
            if !body.error.trim().is_empty() {
                return body.error;
            }
        }
        if !text.trim().is_empty() && text.len() < 200 {
            return format!("HTTP {}: {}", status.as_u16(), text.trim());
        }
    }
    format!("请求失败 (HTTP {})", status.as_u16())
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthUserInfo {
    #[allow(dead_code)]
    pub id: i64,
    pub username: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthTokensResp {
    pub access_token: String,
    pub refresh_token: String,
    pub user: AuthUserInfo,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RefreshTokensResp {
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteSnapshot {
    pub version: i64,
    pub updated_at: Option<String>,
    pub payload: Option<SyncPayload>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PushOkResp {
    pub version: i64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PushConflictResp {
    pub version: i64,
    pub updated_at: String,
    #[allow(dead_code)]
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone)]
pub enum PushOutcome {
    Ok(PushOkResp),
    Conflict(PushConflictResp),
}

pub async fn register(
    server_url: &str,
    username: &str,
    password: &str,
) -> Result<AuthTokensResp, String> {
    let base = normalize_server_url(server_url)?;
    let url = format!("{}/api/auth/register", base);
    let resp = sync_client()
        .post(&url)
        .json(&serde_json::json!({
            "username": username.trim(),
            "password": password,
            "device_name": device_name(),
        }))
        .send()
        .await
        .map_err(|e| format!("无法连接服务器: {}", e))?;

    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }
    resp.json::<AuthTokensResp>()
        .await
        .map_err(|e| format!("解析注册响应失败: {}", e))
}

pub async fn login(
    server_url: &str,
    username: &str,
    password: &str,
) -> Result<AuthTokensResp, String> {
    let base = normalize_server_url(server_url)?;
    let url = format!("{}/api/auth/login", base);
    let resp = sync_client()
        .post(&url)
        .json(&serde_json::json!({
            "username": username.trim(),
            "password": password,
            "device_name": device_name(),
        }))
        .send()
        .await
        .map_err(|e| format!("无法连接服务器: {}", e))?;

    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }
    resp.json::<AuthTokensResp>()
        .await
        .map_err(|e| format!("解析登录响应失败: {}", e))
}

pub async fn refresh(server_url: &str, refresh_token: &str) -> Result<RefreshTokensResp, String> {
    let base = normalize_server_url(server_url)?;
    let url = format!("{}/api/auth/refresh", base);
    let resp = sync_client()
        .post(&url)
        .json(&serde_json::json!({ "refresh_token": refresh_token }))
        .send()
        .await
        .map_err(|e| format!("刷新令牌网络失败: {}", e))?;

    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }
    resp.json::<RefreshTokensResp>()
        .await
        .map_err(|e| format!("解析刷新响应失败: {}", e))
}

pub async fn logout(server_url: &str, refresh_token: &str) {
    let Ok(base) = normalize_server_url(server_url) else {
        return;
    };
    let url = format!("{}/api/auth/logout", base);
    let _ = sync_client()
        .post(&url)
        .json(&serde_json::json!({ "refresh_token": refresh_token }))
        .send()
        .await;
}

fn read_auth_creds(db: &Database) -> Result<(String, String, Option<String>), String> {
    let server_url = db
        .get_setting(keys::SYNC_SERVER_URL)
        .ok()
        .flatten()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "尚未配置同步服务器".to_string())?;
    let access_token = db
        .get_setting(keys::SYNC_ACCESS_TOKEN)
        .ok()
        .flatten()
        .unwrap_or_default();
    let refresh_token = db
        .get_setting(keys::SYNC_REFRESH_TOKEN)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());
    if access_token.trim().is_empty() && refresh_token.is_none() {
        return Err("尚未登录同步账号".to_string());
    }
    Ok((server_url, access_token, refresh_token))
}

async fn refresh_and_persist(
    db: &Database,
    server_url: &str,
    refresh_token: &str,
) -> Result<String, String> {
    let refreshed = refresh(server_url, refresh_token)
        .await
        .map_err(|e| format!("登录会话已过期，请重新登录 ({})", e))?;
    let _ = db.set_setting(keys::SYNC_ACCESS_TOKEN, &refreshed.access_token);
    let _ = db.set_setting(keys::SYNC_REFRESH_TOKEN, &refreshed.refresh_token);
    Ok(refreshed.access_token)
}

/// `GET /api/sync/snapshot`, automatically refreshing access token once on 401.
pub async fn fetch_remote_snapshot(db: &Database) -> Result<RemoteSnapshot, String> {
    let (server_url, mut access_token, refresh_token) = read_auth_creds(db)?;
    let url = format!("{}/api/sync/snapshot", server_url);

    if access_token.trim().is_empty() {
        if let Some(ref rt) = refresh_token {
            access_token = refresh_and_persist(db, &server_url, rt).await?;
        }
    }

    let mut resp = sync_client()
        .get(&url)
        .bearer_auth(&access_token)
        .send()
        .await
        .map_err(|e| format!("获取云端快照失败: {}", e))?;

    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        if let Some(ref rt) = refresh_token {
            let new_token = refresh_and_persist(db, &server_url, rt).await?;
            resp = sync_client()
                .get(&url)
                .bearer_auth(&new_token)
                .send()
                .await
                .map_err(|e| format!("获取云端快照失败: {}", e))?;
        }
    }

    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }

    resp.json::<RemoteSnapshot>()
        .await
        .map_err(|e| format!("解析云端快照失败: {}", e))
}

/// `PUT /api/sync/snapshot`, automatically refreshing access token once on 401
/// and returning `PushOutcome::Conflict` on `409 Conflict`.
pub async fn push_remote_snapshot(
    db: &Database,
    base_version: i64,
    payload: &SyncPayload,
) -> Result<PushOutcome, String> {
    let (server_url, mut access_token, refresh_token) = read_auth_creds(db)?;
    let url = format!("{}/api/sync/snapshot", server_url);
    let body = serde_json::json!({
        "base_version": base_version,
        "payload": payload,
    });

    if access_token.trim().is_empty() {
        if let Some(ref rt) = refresh_token {
            access_token = refresh_and_persist(db, &server_url, rt).await?;
        }
    }

    let mut resp = sync_client()
        .put(&url)
        .bearer_auth(&access_token)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("上传同步数据失败: {}", e))?;

    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        if let Some(ref rt) = refresh_token {
            let new_token = refresh_and_persist(db, &server_url, rt).await?;
            resp = sync_client()
                .put(&url)
                .bearer_auth(&new_token)
                .json(&body)
                .send()
                .await
                .map_err(|e| format!("上传同步数据失败: {}", e))?;
        }
    }

    if resp.status() == reqwest::StatusCode::CONFLICT {
        let conflict = resp
            .json::<PushConflictResp>()
            .await
            .map_err(|e| format!("解析同步冲突响应失败: {}", e))?;
        return Ok(PushOutcome::Conflict(conflict));
    }

    if !resp.status().is_success() {
        return Err(parse_error_response(resp).await);
    }

    let ok = resp
        .json::<PushOkResp>()
        .await
        .map_err(|e| format!("解析上传响应失败: {}", e))?;
    Ok(PushOutcome::Ok(ok))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_db(tag: &str) -> (Database, PathBuf) {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "qd-sync-{}-{}-{}-{}",
            tag,
            std::process::id(),
            nanos,
            seq
        ));
        let db = Database::open(dir.clone()).unwrap();
        (db, dir)
    }

    #[test]
    fn syncable_keys_exclude_device_local_and_sync_credentials() {
        let forbidden = [
            keys::WINDOW_X,
            keys::WINDOW_Y,
            keys::WINDOW_WIDTH,
            keys::WINDOW_HEIGHT,
            keys::WINDOW_MAXIMIZED,
            keys::TICKER_X,
            keys::TICKER_Y,
            keys::TICKER_HEIGHT,
            keys::TICKER_VISIBLE,
            keys::AUTO_LAUNCH,
            keys::SILENT_START,
            keys::BOSS_KEY,
            keys::TICKER_HOTKEY,
            keys::GROUPS_MIGRATED,
            keys::SYNC_SERVER_URL,
            keys::SYNC_USERNAME,
            keys::SYNC_ACCESS_TOKEN,
            keys::SYNC_REFRESH_TOKEN,
            keys::SYNC_VERSION,
            keys::SYNC_AUTO_ENABLED,
            keys::SYNC_LAST_AT,
        ];
        for key in forbidden {
            assert!(
                !SYNCABLE_SETTING_KEYS.contains(&key),
                "device-local or internal key '{}' must not be in SYNCABLE_SETTING_KEYS",
                key
            );
        }
        // Ensure no duplicate keys
        let set: HashSet<&str> = SYNCABLE_SETTING_KEYS.iter().copied().collect();
        assert_eq!(set.len(), SYNCABLE_SETTING_KEYS.len());
    }

    #[test]
    fn export_and_apply_preserves_watchlist_groups_order_and_device_local_settings() {
        let (src_db, src_dir) = temp_db("src");
        let (dst_db, dst_dir) = temp_db("dst");

        // Populate source DB with multiple groups, multi-membership, ordering, and settings
        let snap0 = src_db.get_watchlist_snapshot().unwrap();
        let default_gid = snap0.default_group_id;
        let tech_group = src_db.add_watch_group("科技").unwrap();

        src_db
            .add_watch("sh600519", "CN", "贵州茅台", &[default_gid])
            .unwrap();
        src_db
            .add_watch("sz000001", "CN", "平安银行", &[default_gid, tech_group.id])
            .unwrap();
        src_db
            .add_watch("sz300750", "CN", "宁德时代", &[tech_group.id])
            .unwrap();

        let snap1 = src_db.get_watchlist_snapshot().unwrap();
        let id_of = |code: &str| snap1.items.iter().find(|i| i.code == code).unwrap().id;
        let id_maotai = id_of("sh600519");
        let id_pingan = id_of("sz000001");
        let id_catl = id_of("sz300750");

        // Custom ticker_enabled & ticker_order
        src_db.set_watch_ticker_enabled(id_pingan, false).unwrap();
        src_db
            .reorder_ticker(&[id_catl, id_maotai, id_pingan])
            .unwrap();

        // Custom member order in tech_group: catl before pingan
        src_db
            .reorder_group_members(tech_group.id, &[id_catl, id_pingan])
            .unwrap();
        // Custom group order: tech_group before default_gid
        src_db
            .reorder_watch_groups(&[tech_group.id, default_gid])
            .unwrap();

        // Syncable stock position on source
        src_db
            .upsert_position(&quant_core::strategy::StockPosition {
                code: "sh600519".to_string(),
                market: "CN".to_string(),
                cost_price: 1480.5,
                quantity: Some(200.0),
                stop_loss_pct: Some(5.0),
                take_profit_pct: Some(12.0),
                updated_at: "2026-12-14T15:00:00".to_string(),
            })
            .unwrap();

        // Cross-device settings + device-local settings on source
        src_db.set_setting(keys::THEME, "dark").unwrap();
        src_db.set_setting(keys::COLOR_SCHEME, "us").unwrap();
        src_db.set_setting(keys::WINDOW_X, "100").unwrap();
        src_db.set_setting(keys::BOSS_KEY, "Ctrl+Alt+KeyB").unwrap();
        src_db
            .set_setting(keys::SYNC_ACCESS_TOKEN, "secret-token")
            .unwrap();

        // Destination DB has its own device-local settings
        dst_db.set_setting(keys::WINDOW_X, "999").unwrap();
        dst_db.set_setting(keys::BOSS_KEY, "Alt+KeyH").unwrap();
        dst_db.set_setting(keys::AUTO_LAUNCH, "true").unwrap();
        dst_db
            .set_setting(keys::SYNC_ACCESS_TOKEN, "dst-token")
            .unwrap();

        // Export from source -> verify JSON structure matches server expectations
        let payload = export_sync_payload(&src_db).unwrap();
        let json_val = serde_json::to_value(&payload).unwrap();
        assert!(json_val.pointer("/watchlist/items").unwrap().is_array());
        assert!(!payload.settings.contains_key(keys::WINDOW_X));
        assert!(!payload.settings.contains_key(keys::BOSS_KEY));
        assert!(!payload.settings.contains_key(keys::SYNC_ACCESS_TOKEN));
        assert_eq!(payload.settings.get(keys::THEME).map(String::as_str), Some("dark"));
        assert_eq!(payload.settings.get(keys::COLOR_SCHEME).map(String::as_str), Some("us"));

        // Apply to destination DB
        let applied = apply_sync_payload(&dst_db, &payload).unwrap();
        assert!(applied.iter().any(|(k, v)| k == keys::THEME && v == "dark"));
        assert!(applied.iter().any(|(k, v)| k == keys::COLOR_SCHEME && v == "us"));

        // Verify watchlist & groups & member ordering in destination
        let dst_snap = dst_db.get_watchlist_snapshot().unwrap();
        assert_eq!(dst_snap.items.len(), 3);
        assert_eq!(dst_snap.groups.len(), 2);
        assert_eq!(dst_snap.groups[0].name, "科技");
        assert_eq!(dst_snap.groups[1].name, DEFAULT_GROUP_NAME);

        let dst_code = |wid: i64| {
            dst_snap
                .items
                .iter()
                .find(|i| i.id == wid)
                .unwrap()
                .code
                .clone()
        };
        let tech_codes: Vec<String> = dst_snap.groups[0]
            .watch_ids
            .iter()
            .map(|&id| dst_code(id))
            .collect();
        assert_eq!(tech_codes, vec!["sz300750", "sz000001"]);

        let default_codes: Vec<String> = dst_snap.groups[1]
            .watch_ids
            .iter()
            .map(|&id| dst_code(id))
            .collect();
        assert_eq!(default_codes, vec!["sh600519", "sz000001"]);

        // Verify ticker_enabled & ticker_order preserved
        let dst_pingan = dst_snap.items.iter().find(|i| i.code == "sz000001").unwrap();
        let dst_catl = dst_snap.items.iter().find(|i| i.code == "sz300750").unwrap();
        let dst_maotai = dst_snap.items.iter().find(|i| i.code == "sh600519").unwrap();
        assert!(!dst_pingan.ticker_enabled);
        assert!(dst_catl.ticker_enabled);
        assert!(dst_catl.ticker_order < dst_maotai.ticker_order);

        // Verify synced positions transferred intact
        let dst_positions = dst_db.get_all_positions().unwrap();
        assert_eq!(dst_positions.len(), 1);
        assert_eq!(dst_positions[0].code, "sh600519");
        assert!((dst_positions[0].cost_price - 1480.5).abs() < 1e-6);
        assert_eq!(dst_positions[0].stop_loss_pct, Some(5.0));

        // Legacy snapshot without `positions` key preserves local positions
        let mut legacy = payload.clone();
        legacy.positions = None;
        apply_sync_payload(&dst_db, &legacy).unwrap();
        assert_eq!(dst_db.get_all_positions().unwrap().len(), 1);

        // Verify synced settings updated
        assert_eq!(dst_db.get_setting(keys::THEME).unwrap().as_deref(), Some("dark"));
        assert_eq!(dst_db.get_setting(keys::COLOR_SCHEME).unwrap().as_deref(), Some("us"));

        // Verify device-local settings in destination are completely untouched
        assert_eq!(dst_db.get_setting(keys::WINDOW_X).unwrap().as_deref(), Some("999"));
        assert_eq!(dst_db.get_setting(keys::BOSS_KEY).unwrap().as_deref(), Some("Alt+KeyH"));
        assert_eq!(dst_db.get_setting(keys::AUTO_LAUNCH).unwrap().as_deref(), Some("true"));
        assert_eq!(
            dst_db.get_setting(keys::SYNC_ACCESS_TOKEN).unwrap().as_deref(),
            Some("dst-token")
        );

        drop(src_db);
        drop(dst_db);
        std::fs::remove_dir_all(&src_dir).ok();
        std::fs::remove_dir_all(&dst_dir).ok();
    }
}
