use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;

use chrono::Utc;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use quant_core::domain::{HistoricalMinuteData, KLineData, MinuteData};
use quant_core::strategy::{StockPosition, StockStrategyProfile};
use rusqlite::{params, Connection, OptionalExtension, Result as SqliteResult};

#[derive(Debug, Clone)]
pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
}

#[derive(Debug, Clone)]
pub struct RefreshTokenRow {
    pub id: i64,
    pub user_id: i64,
    pub device_name: String,
    pub expires_at: i64,
    pub revoked: bool,
}

#[derive(Debug, Clone)]
pub struct SyncSnapshotRow {
    pub version: i64,
    pub payload_json: String,
    pub updated_at: String,
}

#[derive(Debug)]
pub enum SyncUpdateError {
    Conflict(SyncSnapshotRow),
    Db(rusqlite::Error),
}

pub struct ServerDb {
    conn: Mutex<Connection>,
}

impl ServerDb {
    pub fn open(path: &Path) -> SqliteResult<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        Self::init_conn(conn)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> SqliteResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_conn(conn)
    }

    fn init_conn(conn: Connection) -> SqliteResult<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;

             CREATE TABLE IF NOT EXISTS server_meta (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS users (
                 id            INTEGER PRIMARY KEY AUTOINCREMENT,
                 username      TEXT UNIQUE NOT NULL,
                 password_hash TEXT NOT NULL,
                 created_at    TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS refresh_tokens (
                 id          INTEGER PRIMARY KEY AUTOINCREMENT,
                 user_id     INTEGER NOT NULL,
                 token_hash  TEXT UNIQUE NOT NULL,
                 device_name TEXT NOT NULL,
                 expires_at  INTEGER NOT NULL,
                 revoked     INTEGER NOT NULL DEFAULT 0,
                 FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
             );

             CREATE TABLE IF NOT EXISTS user_sync_state (
                 user_id      INTEGER PRIMARY KEY,
                 version      INTEGER NOT NULL DEFAULT 0,
                 payload_json TEXT NOT NULL,
                 updated_at   TEXT NOT NULL,
                 FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE CASCADE
             );

             CREATE TABLE IF NOT EXISTS hist_minute_archive (
                 symbol       TEXT NOT NULL,
                 trade_date   TEXT NOT NULL,
                 prev_close   REAL,
                 interval_min INTEGER NOT NULL,
                 source       TEXT NOT NULL,
                 bars_zlib    BLOB NOT NULL,
                 created_at   TEXT NOT NULL,
                 PRIMARY KEY (symbol, trade_date, interval_min)
             );

             CREATE TABLE IF NOT EXISTS strategy_daily_kline_cache (
                 code            TEXT NOT NULL,
                 market          TEXT NOT NULL DEFAULT 'CN',
                 bars_json       TEXT NOT NULL,
                 last_bar_date   TEXT NOT NULL,
                 updated_at      TEXT NOT NULL,
                 PRIMARY KEY (code, market)
             );

             CREATE TABLE IF NOT EXISTS strategy_profiles_cache (
                 code            TEXT NOT NULL,
                 market          TEXT NOT NULL DEFAULT 'CN',
                 payload_json    TEXT NOT NULL,
                 updated_at      TEXT NOT NULL,
                 PRIMARY KEY (code, market)
             );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn get_meta(&self, key: &str) -> SqliteResult<Option<String>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(
            "SELECT value FROM server_meta WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO server_meta (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    // ── Users ──

    pub fn create_user(&self, username: &str, password_hash: &str) -> SqliteResult<UserRow> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO users (username, password_hash, created_at) VALUES (?1, ?2, ?3)",
            params![username, password_hash, now],
        )?;
        let id = conn.last_insert_rowid();
        Ok(UserRow {
            id,
            username: username.to_string(),
            password_hash: password_hash.to_string(),
        })
    }

    pub fn find_user_by_username(&self, username: &str) -> SqliteResult<Option<UserRow>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(
            "SELECT id, username, password_hash FROM users WHERE username = ?1",
            params![username],
            |row| {
                Ok(UserRow {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    password_hash: row.get(2)?,
                })
            },
        )
        .optional()
    }

    pub fn find_user_by_id(&self, user_id: i64) -> SqliteResult<Option<UserRow>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(
            "SELECT id, username, password_hash FROM users WHERE id = ?1",
            params![user_id],
            |row| {
                Ok(UserRow {
                    id: row.get(0)?,
                    username: row.get(1)?,
                    password_hash: row.get(2)?,
                })
            },
        )
        .optional()
    }

    // ── Refresh Tokens ──

    pub fn insert_refresh_token(
        &self,
        user_id: i64,
        token_hash: &str,
        device_name: &str,
        expires_at: i64,
    ) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT INTO refresh_tokens (user_id, token_hash, device_name, expires_at, revoked)
             VALUES (?1, ?2, ?3, ?4, 0)",
            params![user_id, token_hash, device_name, expires_at],
        )?;
        Ok(())
    }

    pub fn find_refresh_token(&self, token_hash: &str) -> SqliteResult<Option<RefreshTokenRow>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(
            "SELECT id, user_id, device_name, expires_at, revoked
             FROM refresh_tokens WHERE token_hash = ?1",
            params![token_hash],
            |row| {
                Ok(RefreshTokenRow {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    device_name: row.get(2)?,
                    expires_at: row.get(3)?,
                    revoked: row.get::<_, i64>(4)? != 0,
                })
            },
        )
        .optional()
    }

    pub fn revoke_refresh_token_by_id(&self, id: i64) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "UPDATE refresh_tokens SET revoked = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn revoke_refresh_token_by_hash(&self, token_hash: &str) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "UPDATE refresh_tokens SET revoked = 1 WHERE token_hash = ?1",
            params![token_hash],
        )?;
        Ok(())
    }

    // ── Sync State ──

    pub fn get_sync_snapshot(&self, user_id: i64) -> SqliteResult<Option<SyncSnapshotRow>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row(
            "SELECT version, payload_json, updated_at FROM user_sync_state WHERE user_id = ?1",
            params![user_id],
            |row| {
                Ok(SyncSnapshotRow {
                    version: row.get(0)?,
                    payload_json: row.get(1)?,
                    updated_at: row.get(2)?,
                })
            },
        )
        .optional()
    }

    /// Atomic compare-and-swap update of `user_sync_state`.
    /// Checks `base_version == current_version` (where absent row has `current_version = 0`).
    pub fn put_sync_snapshot(
        &self,
        user_id: i64,
        base_version: i64,
        payload_json: &str,
    ) -> Result<(i64, String), SyncUpdateError> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction().map_err(SyncUpdateError::Db)?;

        let current: Option<SyncSnapshotRow> = tx
            .query_row(
                "SELECT version, payload_json, updated_at FROM user_sync_state WHERE user_id = ?1",
                params![user_id],
                |row| {
                    Ok(SyncSnapshotRow {
                        version: row.get(0)?,
                        payload_json: row.get(1)?,
                        updated_at: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(SyncUpdateError::Db)?;

        let current_version = current.as_ref().map(|r| r.version).unwrap_or(0);
        if base_version != current_version {
            let conflict = current.unwrap_or_else(|| SyncSnapshotRow {
                version: 0,
                payload_json: "null".to_string(),
                updated_at: String::new(),
            });
            return Err(SyncUpdateError::Conflict(conflict));
        }

        let new_version = current_version + 1;
        let now = Utc::now().to_rfc3339();
        tx.execute(
            "INSERT INTO user_sync_state (user_id, version, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(user_id) DO UPDATE SET
               version = excluded.version,
               payload_json = excluded.payload_json,
               updated_at = excluded.updated_at",
            params![user_id, new_version, payload_json, now],
        )
        .map_err(SyncUpdateError::Db)?;

        tx.commit().map_err(SyncUpdateError::Db)?;
        Ok((new_version, now))
    }

    /// Return all `payload_json` strings across all users (used by the post-close archiver).
    pub fn list_all_sync_payloads(&self) -> SqliteResult<Vec<String>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare("SELECT payload_json FROM user_sync_state")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<SqliteResult<Vec<_>>>()?;
        Ok(rows)
    }

    // ── Historical Minute Archive ──

    pub fn get_archived_hist_minute(
        &self,
        symbol: &str,
        code: &str,
        market: &str,
        trade_date: &str,
    ) -> SqliteResult<Option<HistoricalMinuteData>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        // Prefer 1-min over 5-min (`ORDER BY interval_min ASC`)
        let row: Option<(Option<f64>, u32, String, Vec<u8>)> = conn
            .query_row(
                "SELECT prev_close, interval_min, source, bars_zlib
                 FROM hist_minute_archive
                 WHERE symbol = ?1 AND trade_date = ?2
                 ORDER BY interval_min ASC
                 LIMIT 1",
                params![symbol, trade_date],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;

        let Some((prev_close, interval_minutes, _orig_source, blob)) = row else {
            return Ok(None);
        };

        let mut decoder = ZlibDecoder::new(blob.as_slice());
        let mut json_bytes = Vec::new();
        if decoder.read_to_end(&mut json_bytes).is_err() {
            return Ok(None);
        }
        let Ok(bars) = serde_json::from_slice::<Vec<MinuteData>>(&json_bytes) else {
            return Ok(None);
        };
        if bars.is_empty() {
            return Ok(None);
        }

        Ok(Some(HistoricalMinuteData {
            code: code.to_string(),
            market: market.to_string(),
            date: trade_date.to_string(),
            prev_close,
            interval_minutes,
            source: "archive".to_string(),
            bars,
            volume_compare: None,
        }))
    }

    pub fn store_archived_hist_minute(
        &self,
        symbol: &str,
        data: &HistoricalMinuteData,
    ) -> SqliteResult<()> {
        let json_bytes = match serde_json::to_vec(&data.bars) {
            Ok(b) => b,
            Err(_) => return Ok(()),
        };
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        if encoder.write_all(&json_bytes).is_err() {
            return Ok(());
        }
        let Ok(compressed) = encoder.finish() else {
            return Ok(());
        };
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO hist_minute_archive
             (symbol, trade_date, prev_close, interval_min, source, bars_zlib, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                symbol,
                data.date,
                data.prev_close,
                data.interval_minutes,
                data.source,
                compressed,
                now
            ],
        )?;
        Ok(())
    }

    // ── Strategy Daily K-line & Profile Shared Cache ──

    pub fn get_all_strategy_daily_klines(&self) -> SqliteResult<Vec<(String, String, Vec<KLineData>, String)>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT code, market, bars_json, updated_at FROM strategy_daily_kline_cache",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (code, market, json, updated_at) = row?;
            if let Ok(bars) = serde_json::from_str::<Vec<KLineData>>(&json) {
                if !bars.is_empty() {
                    out.push((code, market, bars, updated_at));
                }
            }
        }
        Ok(out)
    }

    pub fn upsert_strategy_daily_kline(
        &self,
        code: &str,
        market: &str,
        bars: &[KLineData],
        updated_day_bj: &str,
    ) -> SqliteResult<()> {
        let Ok(bars_json) = serde_json::to_string(bars) else {
            return Ok(());
        };
        let last_bar_date = bars
            .last()
            .map(|b| quant_core::strategy::day_key(&b.date).to_string())
            .unwrap_or_default();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO strategy_daily_kline_cache
             (code, market, bars_json, last_bar_date, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![code, market, bars_json, last_bar_date, updated_day_bj],
        )?;
        Ok(())
    }

    pub fn get_all_strategy_profiles(&self) -> SqliteResult<Vec<(StockStrategyProfile, String)>> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare(
            "SELECT payload_json, updated_at FROM strategy_profiles_cache",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (json, updated_at) = row?;
            if let Ok(profile) = serde_json::from_str::<StockStrategyProfile>(&json) {
                out.push((profile, updated_at));
            }
        }
        Ok(out)
    }

    pub fn upsert_strategy_profile(
        &self,
        profile: &StockStrategyProfile,
        updated_day_bj: &str,
    ) -> SqliteResult<()> {
        let Ok(json) = serde_json::to_string(profile) else {
            return Ok(());
        };
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO strategy_profiles_cache
             (code, market, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![profile.code, profile.market, json, updated_day_bj],
        )?;
        Ok(())
    }

    /// Atomically upsert or remove a stock position inside `user_sync_state.payload_json`
    /// and increment `version` so desktop auto-sync pulls mobile edits seamlessly.
    pub fn mutate_user_position(
        &self,
        user_id: i64,
        code: &str,
        market: &str,
        upsert: Option<StockPosition>,
    ) -> SqliteResult<(i64, Vec<StockPosition>)> {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;

        let current: Option<(i64, String)> = tx
            .query_row(
                "SELECT version, payload_json FROM user_sync_state WHERE user_id = ?1",
                params![user_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;

        let (current_version, mut payload_val) = match current {
            Some((v, raw)) => {
                let parsed = serde_json::from_str::<serde_json::Value>(&raw).unwrap_or_else(|_| {
                    serde_json::json!({
                        "schema_version": 1,
                        "watchlist": { "items": [], "groups": [] },
                        "settings": {},
                        "positions": []
                    })
                });
                (v, parsed)
            }
            None => (
                0,
                serde_json::json!({
                    "schema_version": 1,
                    "watchlist": { "items": [], "groups": [] },
                    "settings": {},
                    "positions": []
                }),
            ),
        };

        if !payload_val.is_object() {
            payload_val = serde_json::json!({
                "schema_version": 1,
                "watchlist": { "items": [], "groups": [] },
                "settings": {},
                "positions": []
            });
        }

        let mut positions: Vec<StockPosition> = payload_val
            .get("positions")
            .and_then(|v| serde_json::from_value::<Vec<StockPosition>>(v.clone()).ok())
            .unwrap_or_default();

        positions.retain(|p| !(p.code == code && p.market.eq_ignore_ascii_case(market)));
        if let Some(pos) = upsert {
            positions.push(pos);
        }
        positions.sort_by(|a, b| a.market.cmp(&b.market).then_with(|| a.code.cmp(&b.code)));

        if let Some(obj) = payload_val.as_object_mut() {
            obj.insert(
                "positions".to_string(),
                serde_json::to_value(&positions).unwrap_or_else(|_| serde_json::json!([])),
            );
        }

        let payload_json = serde_json::to_string(&payload_val).unwrap_or_else(|_| "{}".to_string());
        let new_version = current_version + 1;
        let now = Utc::now().to_rfc3339();

        tx.execute(
            "INSERT INTO user_sync_state (user_id, version, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(user_id) DO UPDATE SET
               version = excluded.version,
               payload_json = excluded.payload_json,
               updated_at = excluded.updated_at",
            params![user_id, new_version, payload_json, now],
        )?;

        tx.commit()?;
        Ok((new_version, positions))
    }
}
