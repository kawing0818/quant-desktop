use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::datasource::DataSourceManager;
use crate::db::{keys, Database};
use crate::events;
use crate::sync::{self, PushOutcome, SyncPayload};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStatus {
    pub logged_in: bool,
    pub server_url: String,
    pub username: String,
    pub version: i64,
    pub auto_sync: bool,
    pub last_sync_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncResult {
    /// `"pulled"` | `"pushed"` | `"up_to_date"` | `"conflict"`
    pub status: String,
    pub version: i64,
    pub remote_version: Option<i64>,
    pub remote_updated_at: Option<String>,
    pub last_sync_at: Option<String>,
}

fn now_iso() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn read_local_version(db: &Database) -> i64 {
    db.get_setting(keys::SYNC_VERSION)
        .ok()
        .flatten()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0)
}

fn apply_and_notify(
    app: &AppHandle,
    db: &Database,
    ds_manager: &DataSourceManager,
    payload: &SyncPayload,
    new_version: i64,
) -> Result<String, String> {
    let applied_settings = sync::apply_sync_payload(db, payload)?;
    let last_at = now_iso();
    let _ = db.set_setting(keys::SYNC_VERSION, &new_version.to_string());
    let _ = db.set_setting(keys::SYNC_LAST_AT, &last_at);

    // Emit watchlist-changed so main & ticker windows reload
    events::emit_or_warn(app, "watchlist-changed", ());
    crate::strategy::notify_watchlist_changed(app);
    crate::strategy::notify_positions_reloaded(app);

    // Emit settings-changed for each applied cross-device setting
    for (key, value) in &applied_settings {
        if key == keys::ACTIVE_DATASOURCE {
            if let Err(e) = ds_manager.set_active(value) {
                log::warn!("[sync] Failed to switch datasource to '{}': {}", value, e);
            } else {
                events::emit_or_warn(
                    app,
                    "datasource-changed",
                    serde_json::json!({ "datasource": value }),
                );
            }
        }
        events::emit_or_warn(
            app,
            "settings-changed",
            serde_json::json!({ "key": key, "value": value }),
        );
    }

    Ok(last_at)
}

#[tauri::command]
pub fn sync_get_status(db: State<'_, Arc<Database>>) -> Result<SyncStatus, String> {
    let server_url = db
        .get_setting(keys::SYNC_SERVER_URL)
        .ok()
        .flatten()
        .unwrap_or_default();
    let username = db
        .get_setting(keys::SYNC_USERNAME)
        .ok()
        .flatten()
        .unwrap_or_default();
    let access_token = db
        .get_setting(keys::SYNC_ACCESS_TOKEN)
        .ok()
        .flatten()
        .unwrap_or_default();
    let refresh_token = db
        .get_setting(keys::SYNC_REFRESH_TOKEN)
        .ok()
        .flatten()
        .unwrap_or_default();
    let version = read_local_version(&db);
    let auto_sync = db
        .get_setting(keys::SYNC_AUTO_ENABLED)
        .ok()
        .flatten()
        .map(|v| v != "0")
        .unwrap_or(true);
    let last_sync_at = db
        .get_setting(keys::SYNC_LAST_AT)
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty());

    let logged_in = !server_url.trim().is_empty()
        && !username.trim().is_empty()
        && (!access_token.trim().is_empty() || !refresh_token.trim().is_empty());

    Ok(SyncStatus {
        logged_in,
        server_url,
        username,
        version,
        auto_sync,
        last_sync_at,
    })
}

#[tauri::command]
pub async fn sync_login(
    server_url: String,
    username: String,
    password: String,
    db: State<'_, Arc<Database>>,
    ds_manager: State<'_, Arc<DataSourceManager>>,
    app: AppHandle,
) -> Result<SyncResult, String> {
    let normalized = sync::normalize_server_url(&server_url)?;
    let auth = sync::login(&normalized, &username, &password).await?;

    db.set_setting(keys::SYNC_SERVER_URL, &normalized)
        .map_err(|e| e.to_string())?;
    db.set_setting(keys::SYNC_USERNAME, &auth.user.username)
        .map_err(|e| e.to_string())?;
    db.set_setting(keys::SYNC_ACCESS_TOKEN, &auth.access_token)
        .map_err(|e| e.to_string())?;
    db.set_setting(keys::SYNC_REFRESH_TOKEN, &auth.refresh_token)
        .map_err(|e| e.to_string())?;
    if db.get_setting(keys::SYNC_AUTO_ENABLED).ok().flatten().is_none() {
        let _ = db.set_setting(keys::SYNC_AUTO_ENABLED, "1");
    }

    log::info!("[sync] Logged in as '{}' on {}", auth.user.username, normalized);

    let remote = sync::fetch_remote_snapshot(&db).await?;
    if remote.version > 0 {
        if let Some(payload) = remote.payload {
            let last_at = apply_and_notify(&app, &db, &ds_manager, &payload, remote.version)?;
            return Ok(SyncResult {
                status: "pulled".to_string(),
                version: remote.version,
                remote_version: Some(remote.version),
                remote_updated_at: remote.updated_at,
                last_sync_at: Some(last_at),
            });
        }
    }

    // Remote has no snapshot yet — push local state as version 1
    let local_payload = sync::export_sync_payload(&db)?;
    match sync::push_remote_snapshot(&db, remote.version, &local_payload).await? {
        PushOutcome::Ok(ok) => {
            let last_at = now_iso();
            let _ = db.set_setting(keys::SYNC_VERSION, &ok.version.to_string());
            let _ = db.set_setting(keys::SYNC_LAST_AT, &last_at);
            Ok(SyncResult {
                status: "pushed".to_string(),
                version: ok.version,
                remote_version: Some(ok.version),
                remote_updated_at: Some(ok.updated_at),
                last_sync_at: Some(last_at),
            })
        }
        PushOutcome::Conflict(conflict) => Ok(SyncResult {
            status: "conflict".to_string(),
            version: read_local_version(&db),
            remote_version: Some(conflict.version),
            remote_updated_at: Some(conflict.updated_at),
            last_sync_at: db.get_setting(keys::SYNC_LAST_AT).ok().flatten(),
        }),
    }
}

#[tauri::command]
pub async fn sync_register(
    server_url: String,
    username: String,
    password: String,
    db: State<'_, Arc<Database>>,
) -> Result<SyncResult, String> {
    let normalized = sync::normalize_server_url(&server_url)?;
    let auth = sync::register(&normalized, &username, &password).await?;

    db.set_setting(keys::SYNC_SERVER_URL, &normalized)
        .map_err(|e| e.to_string())?;
    db.set_setting(keys::SYNC_USERNAME, &auth.user.username)
        .map_err(|e| e.to_string())?;
    db.set_setting(keys::SYNC_ACCESS_TOKEN, &auth.access_token)
        .map_err(|e| e.to_string())?;
    db.set_setting(keys::SYNC_REFRESH_TOKEN, &auth.refresh_token)
        .map_err(|e| e.to_string())?;
    let _ = db.set_setting(keys::SYNC_AUTO_ENABLED, "1");

    log::info!("[sync] Registered '{}' on {}", auth.user.username, normalized);

    let local_payload = sync::export_sync_payload(&db)?;
    match sync::push_remote_snapshot(&db, 0, &local_payload).await? {
        PushOutcome::Ok(ok) => {
            let last_at = now_iso();
            let _ = db.set_setting(keys::SYNC_VERSION, &ok.version.to_string());
            let _ = db.set_setting(keys::SYNC_LAST_AT, &last_at);
            Ok(SyncResult {
                status: "pushed".to_string(),
                version: ok.version,
                remote_version: Some(ok.version),
                remote_updated_at: Some(ok.updated_at),
                last_sync_at: Some(last_at),
            })
        }
        PushOutcome::Conflict(conflict) => Ok(SyncResult {
            status: "conflict".to_string(),
            version: 0,
            remote_version: Some(conflict.version),
            remote_updated_at: Some(conflict.updated_at),
            last_sync_at: None,
        }),
    }
}

#[tauri::command]
pub async fn sync_logout(db: State<'_, Arc<Database>>) -> Result<(), String> {
    let server_url = db.get_setting(keys::SYNC_SERVER_URL).ok().flatten();
    let refresh_token = db.get_setting(keys::SYNC_REFRESH_TOKEN).ok().flatten();
    if let (Some(url), Some(rt)) = (server_url, refresh_token) {
        if !url.trim().is_empty() && !rt.trim().is_empty() {
            sync::logout(&url, &rt).await;
        }
    }

    let _ = db.delete_setting(keys::SYNC_USERNAME);
    let _ = db.delete_setting(keys::SYNC_ACCESS_TOKEN);
    let _ = db.delete_setting(keys::SYNC_REFRESH_TOKEN);
    let _ = db.delete_setting(keys::SYNC_VERSION);
    let _ = db.delete_setting(keys::SYNC_LAST_AT);

    log::info!("[sync] Logged out");
    Ok(())
}

#[tauri::command]
pub fn sync_set_auto(enabled: bool, db: State<'_, Arc<Database>>) -> Result<(), String> {
    db.set_setting(keys::SYNC_AUTO_ENABLED, if enabled { "1" } else { "0" })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn sync_now(
    prefer_push: Option<bool>,
    db: State<'_, Arc<Database>>,
    ds_manager: State<'_, Arc<DataSourceManager>>,
    app: AppHandle,
) -> Result<SyncResult, String> {
    let local_version = read_local_version(&db);
    let local_payload = sync::export_sync_payload(&db)?;
    let remote = sync::fetch_remote_snapshot(&db).await?;

    if remote.version > local_version {
        if remote.payload.as_ref() == Some(&local_payload) {
            let last_at = now_iso();
            let _ = db.set_setting(keys::SYNC_VERSION, &remote.version.to_string());
            let _ = db.set_setting(keys::SYNC_LAST_AT, &last_at);
            return Ok(SyncResult {
                status: "up_to_date".to_string(),
                version: remote.version,
                remote_version: Some(remote.version),
                remote_updated_at: remote.updated_at,
                last_sync_at: Some(last_at),
            });
        }

        if prefer_push.unwrap_or(false) && local_version > 0 {
            // Auto-push after local edit while remote also advanced -> let server return 409 conflict
            match sync::push_remote_snapshot(&db, local_version, &local_payload).await? {
                PushOutcome::Ok(ok) => {
                    let last_at = now_iso();
                    let _ = db.set_setting(keys::SYNC_VERSION, &ok.version.to_string());
                    let _ = db.set_setting(keys::SYNC_LAST_AT, &last_at);
                    return Ok(SyncResult {
                        status: "pushed".to_string(),
                        version: ok.version,
                        remote_version: Some(ok.version),
                        remote_updated_at: Some(ok.updated_at),
                        last_sync_at: Some(last_at),
                    });
                }
                PushOutcome::Conflict(conflict) => {
                    return Ok(SyncResult {
                        status: "conflict".to_string(),
                        version: local_version,
                        remote_version: Some(conflict.version),
                        remote_updated_at: Some(conflict.updated_at),
                        last_sync_at: db.get_setting(keys::SYNC_LAST_AT).ok().flatten(),
                    });
                }
            }
        }

        if let Some(payload) = remote.payload {
            let last_at = apply_and_notify(&app, &db, &ds_manager, &payload, remote.version)?;
            return Ok(SyncResult {
                status: "pulled".to_string(),
                version: remote.version,
                remote_version: Some(remote.version),
                remote_updated_at: remote.updated_at,
                last_sync_at: Some(last_at),
            });
        }
    }

    // Remote is at same version (or reset to smaller version): check if content already matches
    if remote.version == local_version
        && remote.version > 0
        && remote.payload.as_ref() == Some(&local_payload)
    {
        let last_at = now_iso();
        let _ = db.set_setting(keys::SYNC_LAST_AT, &last_at);
        return Ok(SyncResult {
            status: "up_to_date".to_string(),
            version: local_version,
            remote_version: Some(remote.version),
            remote_updated_at: remote.updated_at,
            last_sync_at: Some(last_at),
        });
    }

    let base_version = if remote.version < local_version {
        remote.version
    } else {
        local_version
    };
    match sync::push_remote_snapshot(&db, base_version, &local_payload).await? {
        PushOutcome::Ok(ok) => {
            let last_at = now_iso();
            let _ = db.set_setting(keys::SYNC_VERSION, &ok.version.to_string());
            let _ = db.set_setting(keys::SYNC_LAST_AT, &last_at);
            Ok(SyncResult {
                status: "pushed".to_string(),
                version: ok.version,
                remote_version: Some(ok.version),
                remote_updated_at: Some(ok.updated_at),
                last_sync_at: Some(last_at),
            })
        }
        PushOutcome::Conflict(conflict) => Ok(SyncResult {
            status: "conflict".to_string(),
            version: local_version,
            remote_version: Some(conflict.version),
            remote_updated_at: Some(conflict.updated_at),
            last_sync_at: db.get_setting(keys::SYNC_LAST_AT).ok().flatten(),
        }),
    }
}

#[tauri::command]
pub async fn sync_pull_overwrite(
    db: State<'_, Arc<Database>>,
    ds_manager: State<'_, Arc<DataSourceManager>>,
    app: AppHandle,
) -> Result<SyncResult, String> {
    let remote = sync::fetch_remote_snapshot(&db).await?;
    let Some(payload) = remote.payload else {
        return Err("云端尚无同步数据".to_string());
    };
    let last_at = apply_and_notify(&app, &db, &ds_manager, &payload, remote.version)?;
    Ok(SyncResult {
        status: "pulled".to_string(),
        version: remote.version,
        remote_version: Some(remote.version),
        remote_updated_at: remote.updated_at,
        last_sync_at: Some(last_at),
    })
}

#[tauri::command]
pub async fn sync_push_overwrite(db: State<'_, Arc<Database>>) -> Result<SyncResult, String> {
    let remote = sync::fetch_remote_snapshot(&db).await?;
    let local_payload = sync::export_sync_payload(&db)?;
    match sync::push_remote_snapshot(&db, remote.version, &local_payload).await? {
        PushOutcome::Ok(ok) => {
            let last_at = now_iso();
            let _ = db.set_setting(keys::SYNC_VERSION, &ok.version.to_string());
            let _ = db.set_setting(keys::SYNC_LAST_AT, &last_at);
            Ok(SyncResult {
                status: "pushed".to_string(),
                version: ok.version,
                remote_version: Some(ok.version),
                remote_updated_at: Some(ok.updated_at),
                last_sync_at: Some(last_at),
            })
        }
        PushOutcome::Conflict(conflict) => Ok(SyncResult {
            status: "conflict".to_string(),
            version: read_local_version(&db),
            remote_version: Some(conflict.version),
            remote_updated_at: Some(conflict.updated_at),
            last_sync_at: db.get_setting(keys::SYNC_LAST_AT).ok().flatten(),
        }),
    }
}
