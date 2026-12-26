use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension, Result as SqliteResult};

use super::v14_types::{V14LiveTrackPoint, V14MarketSnapshot};

/// Lightweight independent SQLite database (`v14-market.db`) storing a ~160-trading-day
/// rolling window of full-market A-share bars, ETF bars, latest 2-quarter PIT fundamentals,
/// recent events, computed daily snapshots, and rolling out-of-sample live track points.
///
/// Kept separate from `quant-desktop.db` so bulk market sync never contends with live
/// quote / watchlist / position reads.
pub struct V14MarketDb {
    conn: Mutex<Connection>,
}

impl V14MarketDb {
    pub fn open(path: &Path) -> SqliteResult<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        Self::init_conn(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> SqliteResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_conn(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn init_conn(conn: &Connection) -> SqliteResult<()> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -16000;

             CREATE TABLE IF NOT EXISTS v14_meta (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS stock_meta (
                 code     TEXT PRIMARY KEY,
                 name     TEXT NOT NULL DEFAULT '',
                 industry TEXT NOT NULL DEFAULT '',
                 board    TEXT NOT NULL DEFAULT ''
             );

             CREATE TABLE IF NOT EXISTS daily_bars (
                 code          TEXT NOT NULL,
                 date          TEXT NOT NULL,
                 open          REAL NOT NULL,
                 close         REAL NOT NULL,
                 volume        REAL NOT NULL,
                 turnover      REAL NOT NULL,
                 turnover_rate REAL NOT NULL DEFAULT 0.0,
                 PRIMARY KEY (code, date)
             );
             CREATE INDEX IF NOT EXISTS idx_v14_db_date ON daily_bars(date);

             CREATE TABLE IF NOT EXISTS etf_bars (
                 code   TEXT NOT NULL,
                 date   TEXT NOT NULL,
                 open   REAL NOT NULL,
                 close  REAL NOT NULL,
                 PRIMARY KEY (code, date)
             );

             CREATE TABLE IF NOT EXISTS pit_financials_ext (
                 code         TEXT NOT NULL,
                 report_date  TEXT NOT NULL,
                 notice_date  TEXT NOT NULL,
                 roe          REAL,
                 profit_yoy   REAL,
                 rev_yoy      REAL,
                 eps          REAL,
                 deduct_eps   REAL,
                 bps          REAL,
                 ocf_ps       REAL,
                 gross_margin REAL,
                 div_yield    REAL,
                 PRIMARY KEY (code, report_date)
             );

             CREATE TABLE IF NOT EXISTS pit_balance (
                 code        TEXT NOT NULL,
                 report_date TEXT NOT NULL,
                 notice_date TEXT NOT NULL,
                 ar_yoy      REAL,
                 ap_yoy      REAL,
                 PRIMARY KEY (code, report_date)
             );

             CREATE TABLE IF NOT EXISTS pit_unlock (
                 code        TEXT NOT NULL,
                 free_date   TEXT NOT NULL,
                 total_ratio REAL,
                 PRIMARY KEY (code, free_date)
             );

             CREATE TABLE IF NOT EXISTS pit_forecasts (
                 code         TEXT NOT NULL,
                 report_date  TEXT NOT NULL,
                 notice_date  TEXT NOT NULL,
                 predict_type TEXT,
                 amp_low      REAL,
                 amp_high     REAL,
                 PRIMARY KEY (code, report_date, notice_date)
             );

             CREATE TABLE IF NOT EXISTS pit_holders (
                 code        TEXT NOT NULL,
                 notice_date TEXT NOT NULL,
                 ratio_pct   REAL,
                 PRIMARY KEY (code, notice_date)
             );

             CREATE TABLE IF NOT EXISTS pit_buybacks (
                 code          TEXT NOT NULL,
                 notice_date   TEXT NOT NULL,
                 plan_pct_low  REAL,
                 plan_pct_high REAL,
                 PRIMARY KEY (code, notice_date)
             );

             CREATE TABLE IF NOT EXISTS pit_insider (
                 code         TEXT NOT NULL,
                 notice_date  TEXT NOT NULL,
                 src          TEXT NOT NULL,
                 direction    INTEGER NOT NULL,
                 change_ratio REAL NOT NULL,
                 change_amt   REAL NOT NULL,
                 PRIMARY KEY (code, notice_date, src, direction, change_amt)
             );

             CREATE TABLE IF NOT EXISTS pit_analyst_reports (
                 code          TEXT NOT NULL,
                 publish_date  TEXT NOT NULL,
                 rating_change INTEGER NOT NULL,
                 eps_next      REAL,
                 PRIMARY KEY (code, publish_date, rating_change, eps_next)
             );

             CREATE TABLE IF NOT EXISTS pit_orghold (
                 code        TEXT NOT NULL,
                 report_date TEXT NOT NULL,
                 notice_date TEXT NOT NULL,
                 org_num     INTEGER,
                 PRIMARY KEY (code, report_date)
             );

             CREATE TABLE IF NOT EXISTS pit_margin (
                 code       TEXT NOT NULL,
                 trade_date TEXT NOT NULL,
                 rzye       REAL,
                 rzyezb     REAL,
                 PRIMARY KEY (code, trade_date)
             );

             CREATE TABLE IF NOT EXISTS v14_snapshots (
                 as_of_date   TEXT PRIMARY KEY,
                 payload_json TEXT NOT NULL,
                 updated_at   TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS v14_live_track (
                 date         TEXT PRIMARY KEY,
                 payload_json TEXT NOT NULL
             );",
        )?;
        Ok(())
    }

    pub fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> SqliteResult<T>) -> SqliteResult<T> {
        let guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }

    pub fn with_conn_mut<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> SqliteResult<T>,
    ) -> SqliteResult<T> {
        let mut guard = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }

    pub fn get_meta(&self, key: &str) -> SqliteResult<Option<String>> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT value FROM v14_meta WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
        })
    }

    pub fn set_meta(&self, key: &str, value: &str) -> SqliteResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO v14_meta (key, value) VALUES (?1, ?2)",
                params![key, value],
            )?;
            Ok(())
        })
    }

    pub fn latest_snapshot(&self) -> SqliteResult<Option<V14MarketSnapshot>> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT payload_json FROM v14_snapshots ORDER BY as_of_date DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(raw.and_then(|s| serde_json::from_str::<V14MarketSnapshot>(&s).ok()))
        })
    }

    pub fn previous_snapshot(&self, before_date: &str) -> SqliteResult<Option<V14MarketSnapshot>> {
        self.with_conn(|conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT payload_json FROM v14_snapshots WHERE as_of_date < ?1 ORDER BY as_of_date DESC LIMIT 1",
                    params![before_date],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(raw.and_then(|s| serde_json::from_str::<V14MarketSnapshot>(&s).ok()))
        })
    }

    pub fn save_snapshot(&self, snap: &V14MarketSnapshot) -> SqliteResult<()> {
        let json = serde_json::to_string(snap).unwrap_or_default();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO v14_snapshots (as_of_date, payload_json, updated_at)
                 VALUES (?1, ?2, ?3)",
                params![snap.as_of_date, json, snap.updated_at],
            )?;
            // Keep latest 60 daily snapshots so disk usage stays tiny.
            conn.execute(
                "DELETE FROM v14_snapshots WHERE as_of_date NOT IN (
                     SELECT as_of_date FROM v14_snapshots ORDER BY as_of_date DESC LIMIT 60
                 )",
                [],
            )?;
            Ok(())
        })
    }

    pub fn list_live_track(&self) -> SqliteResult<Vec<V14LiveTrackPoint>> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT payload_json FROM v14_live_track ORDER BY date ASC")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for row in rows {
                if let Ok(json) = row {
                    if let Ok(pt) = serde_json::from_str::<V14LiveTrackPoint>(&json) {
                        out.push(pt);
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn upsert_live_track(&self, pt: &V14LiveTrackPoint) -> SqliteResult<()> {
        let json = serde_json::to_string(pt).unwrap_or_default();
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO v14_live_track (date, payload_json) VALUES (?1, ?2)",
                params![pt.date, json],
            )?;
            Ok(())
        })
    }

    /// Return bar counts per stock code (used to determine which symbols need initial 150-day backfill).
    pub fn stock_bar_counts(&self) -> SqliteResult<HashMap<String, usize>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT code, COUNT(*) FROM daily_bars
                 WHERE code NOT IN ('sh000001','sh000300','sh000852')
                 GROUP BY code",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as usize))
            })?;
            let mut out = HashMap::new();
            for r in rows {
                let (c, n) = r?;
                out.insert(c, n);
            }
            Ok(out)
        })
    }

    /// Keep only the most recent `keep_days` trading dates in `daily_bars` and `etf_bars`.
    pub fn prune_old_bars(&self, keep_days: usize) -> SqliteResult<usize> {
        self.with_conn(|conn| {
            let cutoff: Option<String> = conn
                .query_row(
                    "SELECT date FROM (
                         SELECT date FROM daily_bars WHERE code = 'sh000001'
                         ORDER BY date DESC LIMIT ?1
                     ) ORDER BY date ASC LIMIT 1",
                    params![keep_days as i64],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(cutoff) = cutoff else {
                return Ok(0);
            };
            let n1 = conn.execute("DELETE FROM daily_bars WHERE date < ?1", params![cutoff])?;
            let n2 = conn.execute("DELETE FROM etf_bars WHERE date < ?1", params![cutoff])?;
            Ok(n1 + n2)
        })
    }
}
