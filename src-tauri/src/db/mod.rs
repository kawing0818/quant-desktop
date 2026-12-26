use rusqlite::{Connection, Result as SqliteResult, params};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// 首个分组的名称。老用户升级后其全部自选落进这个分组。
pub const DEFAULT_GROUP_NAME: &str = "自选股";

/// 分组名称长度上限 —— 与前端输入框 maxlength 一致，避免超长名撑破分组标签栏。
pub const GROUP_NAME_MAX_LEN: usize = 20;

/// 编译期受约束的设置键句柄，防止调用 `get_setting`/`set_setting`/`delete_setting` 时误传裸字符串字面量。
/// 唯一允许动态字符串写入的入口是前端 IPC 命令 `set_setting_raw`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SettingKey(&'static str);

impl SettingKey {
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl std::fmt::Display for SettingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl PartialEq<&str> for SettingKey {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl PartialEq<SettingKey> for &str {
    fn eq(&self, other: &SettingKey) -> bool {
        *self == other.0
    }
}

impl PartialEq<SettingKey> for String {
    fn eq(&self, other: &SettingKey) -> bool {
        self.as_str() == other.0
    }
}

impl PartialEq<SettingKey> for &String {
    fn eq(&self, other: &SettingKey) -> bool {
        self.as_str() == other.0
    }
}

/// `settings` 表里所有键名的单一出处（强类型 `SettingKey`，编译期杜绝拼错键名）。
pub mod keys {
    use super::SettingKey;

    // ── 用户可见配置(设置页能改的) ──
    pub const ACTIVE_DATASOURCE: SettingKey = SettingKey("active_datasource");
    pub const THEME: SettingKey = SettingKey("theme");
    pub const AUTO_LAUNCH: SettingKey = SettingKey("auto_launch");
    /// 静默启动：启动程序时不打开主界面，仅在系统托盘（及已开启的行情条）后台运行。默认 "1"。
    pub const SILENT_START: SettingKey = SettingKey("silent_start");
    pub const INDEX_CODES: SettingKey = SettingKey("index_codes");
    pub const BOARD_TREND_POOL: SettingKey = SettingKey("board_trend_pool");
    pub const TICKER_BOARD_EXPANDED: SettingKey = SettingKey("ticker_board_expanded");
    pub const MARKET_OVERVIEW_VISIBLE: SettingKey = SettingKey("market_overview_visible");
    pub const SECTOR_TOP_N: SettingKey = SettingKey("sector_top_n");
    pub const TICKER_VISIBLE: SettingKey = SettingKey("ticker_visible");
    pub const TICKER_TRANSPARENT: SettingKey = SettingKey("ticker_transparent");
    /// 行情条底板：`solid` 实心 / `translucent` 半透明 / `clear` 无底板（故意不进 DEFAULT_SETTINGS）。
    pub const TICKER_PLATE_MODE: SettingKey = SettingKey("ticker_plate_mode");
    pub const TICKER_PLATE_OPACITY: SettingKey = SettingKey("ticker_plate_opacity");
    pub const TICKER_CLICK_WAKES: SettingKey = SettingKey("ticker_click_wakes");
    pub const TICKER_ITEMS_PER_PAGE: SettingKey = SettingKey("ticker_items_per_page");
    pub const TICKER_CHART_MODE: SettingKey = SettingKey("ticker_chart_mode");
    pub const TICKER_CHART_STYLE: SettingKey = SettingKey("ticker_chart_style");
    pub const TICKER_KEEP_IN_SCREEN: SettingKey = SettingKey("ticker_keep_in_screen");
    pub const TICKER_HOTKEY: SettingKey = SettingKey("ticker_hotkey");
    pub const TICKER_SHOW_INDICES: SettingKey = SettingKey("ticker_show_indices");
    pub const TICKER_SHOW_OVERVIEW: SettingKey = SettingKey("ticker_show_overview");
    pub const TICKER_HOVER_DETAIL: SettingKey = SettingKey("ticker_hover_detail");
    pub const TICKER_HOVER_DETAIL_DUAL: SettingKey = SettingKey("ticker_hover_detail_dual");
    pub const TICKER_SHOW_TURNOVER_DELTA: SettingKey = SettingKey("ticker_show_turnover_delta");
    pub const TICKER_NEARBY_MA_MODE: SettingKey = SettingKey("ticker_nearby_ma_mode");
    pub const TICKER_NEARBY_MA_THRESHOLD: SettingKey = SettingKey("ticker_nearby_ma_threshold");
    pub const TICKER_SIGNAL_MODE: SettingKey = SettingKey("ticker_signal_mode");
    pub const TICKER_SIGNAL_ALERT_MODE: SettingKey = SettingKey("ticker_signal_alert_mode");
    pub const TICKER_SORT_MODE: SettingKey = SettingKey("ticker_sort_mode");
    pub const TICKER_GROUP_MODE: SettingKey = SettingKey("ticker_group_mode");
    pub const TICKER_WIDTH_MODE: SettingKey = SettingKey("ticker_width_mode");
    pub const WATCHLIST_COLUMNS: SettingKey = SettingKey("watchlist_columns");
    pub const WATCHLIST_DEFAULT_SORT: SettingKey = SettingKey("watchlist_default_sort");
    pub const COLOR_SCHEME: SettingKey = SettingKey("color_scheme");
    pub const MINUTE_SHOW_NEARBY_MA: SettingKey = SettingKey("minute_show_nearby_ma");
    pub const MINUTE_SHOW_COMPARE_AVG5: SettingKey = SettingKey("minute_show_compare_avg5");
    pub const CHART_COMPARE_MARKET_MODE: SettingKey = SettingKey("chart_compare_market_mode");
    pub const CHART_OVERLAY_MARKET: SettingKey = SettingKey("chart_overlay_market");
    pub const BOSS_KEY: SettingKey = SettingKey("boss_key");

    // ── 窗口几何:不在设置页里,由窗口 move/resize/close 事件自动持久化 ──
    pub const WINDOW_X: SettingKey = SettingKey("window_x");
    pub const WINDOW_Y: SettingKey = SettingKey("window_y");
    pub const WINDOW_WIDTH: SettingKey = SettingKey("window_width");
    pub const WINDOW_HEIGHT: SettingKey = SettingKey("window_height");
    pub const WINDOW_MAXIMIZED: SettingKey = SettingKey("window_maximized");
    pub const TICKER_X: SettingKey = SettingKey("ticker_x");
    pub const TICKER_Y: SettingKey = SettingKey("ticker_y");
    /// 行情条窗口的逻辑高度（运行时状态，不进 DEFAULT_SETTINGS）。
    pub const TICKER_HEIGHT: SettingKey = SettingKey("ticker_height");
    /// 一次性迁移的完成标记（必须不存在才触发迁移，不进 DEFAULT_SETTINGS）。
    pub const GROUPS_MIGRATED: SettingKey = SettingKey("groups_migrated");

    // ── 云端账号同步状态: 内部键, 不在 `DEFAULT_SETTINGS` 里 ──
    pub const SYNC_SERVER_URL: SettingKey = SettingKey("sync_server_url");
    pub const SYNC_USERNAME: SettingKey = SettingKey("sync_username");
    pub const SYNC_ACCESS_TOKEN: SettingKey = SettingKey("sync_access_token");
    pub const SYNC_REFRESH_TOKEN: SettingKey = SettingKey("sync_refresh_token");
    pub const SYNC_VERSION: SettingKey = SettingKey("sync_version");
    pub const SYNC_AUTO_ENABLED: SettingKey = SettingKey("sync_auto_enabled");
    pub const SYNC_LAST_AT: SettingKey = SettingKey("sync_last_at");
}

/// 指数区默认勾选的指数(JSON 数组,顺序即顶栏展示顺序)。
/// 与 `crate::datasource::DEFAULT_INDEX_CODES` 是同一份数据的两种写法,
/// 由 `default_index_codes_match_datasource` 测试保证不会漂移。
const DEFAULT_INDEX_CODES_JSON: &str =
    r#"["s_sh000001","s_sz399001","s_sz399006","s_sh000688","s_sh000698","s_sh000905","s_sh000680"]"#;

/// 自选表默认展示的列(JSON 数组,顺序即列顺序)。
/// 不含 `ticker_enabled` —— 行情条播报开关已收归设置页,不再是表格列。
const DEFAULT_WATCHLIST_COLUMNS_JSON: &str =
    r#"["code","name","price","change_pct","signal","position","change","volume","turnover","turnover_rate"]"#;

pub struct Database {
    conn: Mutex<Connection>,
    read_conn: Mutex<Connection>,
}

impl Database {
    /// Open or create database, enable WAL mode with dedicated read-only connection,
    /// and auto-run migrations and defaults.
    pub fn open(app_dir: PathBuf) -> SqliteResult<Self> {
        if let Err(e) = std::fs::create_dir_all(&app_dir) {
            log::warn!("Failed to create app data dir {:?}: {}", app_dir, e);
        }
        let db_path = app_dir.join("quant-desktop.db");
        let conn = Connection::open(&db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -8000;",
        )?;
        Self::migrate_conn(&conn)?;
        Self::migrate_watchlist_codes_conn(&conn)?;
        Self::migrate_watch_groups_conn(&conn)?;
        Self::init_defaults_conn(&conn)?;

        let read_conn = Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        read_conn.execute_batch(
            "PRAGMA query_only = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -8000;",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
            read_conn: Mutex::new(read_conn),
        })
    }

    // ── Lock-free helpers ──
    //
    // 公开的 CRUD 方法各自 `lock()` 一次。任何**已在持锁状态下**执行的逻辑都必须
    // 走下面这几个接收 `&Connection` 的版本 —— `std::sync::Mutex` 不可重入，
    // 在持锁线程里再调 `self.get_setting()` 会直接死锁(不是报错，是挂住)。

    fn get_setting_conn(conn: &Connection, key: &str) -> SqliteResult<Option<String>> {
        let mut stmt = conn.prepare_cached("SELECT value FROM settings WHERE key = ?1")?;
        let mut rows = stmt.query_map(params![key], |row| row.get::<_, String>(0))?;
        match rows.next() {
            Some(Ok(v)) => Ok(Some(v)),
            _ => Ok(None),
        }
    }

    fn set_setting_conn(conn: &Connection, key: &str, value: &str) -> SqliteResult<()> {
        let mut stmt = conn.prepare_cached(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        )?;
        stmt.execute(params![key, value])?;
        Ok(())
    }

    /// 某张表是否存在指定列。SQLite 没有 `ADD COLUMN IF NOT EXISTS`，重复 ADD 会
    /// 报 "duplicate column name"，所以每次升级都必须先探测。
    fn column_exists(conn: &Connection, table: &str, column: &str) -> SqliteResult<bool> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", table))?;
        let found = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<SqliteResult<Vec<_>>>()?
            .iter()
            .any(|c| c == column);
        Ok(found)
    }

    fn migrate_conn(conn: &Connection) -> SqliteResult<()> {
        conn.execute_batch(
            // watchlist 是**全局股票池**:一只股票只入池一次(UNIQUE(code, market)),
            // 分组归属走 watch_group_members 多对多表，因此池表本身不再带分组信息。
            //
            // `sort_order` 是 1.5.x 遗留的全局排序,多归属下同一只股票在不同分组
            // 位置不同，全局序号没有意义 —— 组内顺序已挪到关联表。老库该列仍在
            // (SQLite 删列要重建表)，但本文件不再读写它。
            "CREATE TABLE IF NOT EXISTS watchlist (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                code        TEXT NOT NULL,
                market      TEXT NOT NULL DEFAULT 'CN',
                name        TEXT NOT NULL,
                added_at    TEXT NOT NULL,
                UNIQUE(code, market)
            );
            CREATE TABLE IF NOT EXISTS watch_groups (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                name        TEXT NOT NULL,
                sort_order  INTEGER NOT NULL DEFAULT 0,
                created_at  TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS watch_group_members (
                group_id    INTEGER NOT NULL,
                watch_id    INTEGER NOT NULL,
                sort_order  INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (group_id, watch_id)
            );
            CREATE INDEX IF NOT EXISTS idx_wgm_watch ON watch_group_members(watch_id);
            CREATE TABLE IF NOT EXISTS settings (
                key         TEXT PRIMARY KEY,
                value       TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS quote_cache (
                code        TEXT NOT NULL,
                market      TEXT NOT NULL DEFAULT 'CN',
                data        TEXT NOT NULL,
                cached_at   TEXT NOT NULL,
                PRIMARY KEY (code, market)
            );
            CREATE TABLE IF NOT EXISTS daily_kline_cache (
                code        TEXT NOT NULL,
                market      TEXT NOT NULL DEFAULT 'CN',
                date        TEXT NOT NULL,
                open        REAL NOT NULL,
                high        REAL NOT NULL,
                low         REAL NOT NULL,
                close       REAL NOT NULL,
                volume      INTEGER NOT NULL,
                turnover    REAL NOT NULL,
                PRIMARY KEY (code, market, date)
            );
            CREATE INDEX IF NOT EXISTS idx_dkc_sym_date ON daily_kline_cache(code, market, date);
            CREATE TABLE IF NOT EXISTS positions (
                code            TEXT NOT NULL,
                market          TEXT NOT NULL DEFAULT 'CN',
                cost_price      REAL NOT NULL,
                quantity        REAL,
                stop_loss_pct   REAL,
                take_profit_pct REAL,
                stop_loss_price REAL,
                entry_date TEXT,
                auto_stop_price REAL,
                partial_tp_done INTEGER NOT NULL DEFAULT 0,
                updated_at      TEXT NOT NULL,
                PRIMARY KEY (code, market)
            );
            CREATE TABLE IF NOT EXISTS v14_user_state (
                id           INTEGER PRIMARY KEY CHECK (id = 1),
                payload_json TEXT NOT NULL,
                updated_at   TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS stock_industry_cache (
                code          TEXT NOT NULL,
                market        TEXT NOT NULL DEFAULT 'CN',
                industry_code TEXT NOT NULL,
                industry_name TEXT NOT NULL,
                updated_at    INTEGER NOT NULL,
                PRIMARY KEY (code, market)
            );"
        )?;
        // Existing dates remain unknown until the user supplies an entry date.
        for (name, ty) in [
            ("stop_loss_price", "REAL"),
            ("entry_date", "TEXT"),
            ("auto_stop_price", "REAL"),
            ("partial_tp_done", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !Self::column_exists(conn, "positions", name)? {
                conn.execute(&format!("ALTER TABLE positions ADD COLUMN {name} {ty}"), [])?;
            }
        }
        Ok(())
    }

    /// 幂等迁移:保证「至少有一个分组」，并把老库的全局自选顺序一次性搬进默认分组的关联表。
    ///
    /// 多归属模型:`watchlist` 是全局股票池,`watch_group_members` 是 (分组, 股票)
    /// 多对多关联,组内顺序存在关联表的 `sort_order` 上。同一只股票可以在多个分组
    /// 里各占一个不同位置 —— 这正是它不能沿用 watchlist 单一 sort_order 的原因。
    ///
    /// 幂等性来自三点:
    /// - `CREATE TABLE IF NOT EXISTS` 对已有库是空操作(在 `migrate` 里);
    /// - 默认分组只在「表里一条都没有」时插入,不会每次启动追加一个「自选股」;
    /// - 关联表的灌入由 `groups_migrated` 设置键守住,只跑一次。
    ///   用设置键而不是「关联表为空」判断:用户完全可能合法地把所有股票移出所有分组
    ///   (此时池表仍有行)，按空表判断会导致下次启动被原样灌回。
    ///
    /// 老用户的观感:全部自选落进「自选股」且顺序不变。
    fn migrate_watch_groups_conn(conn: &Connection) -> SqliteResult<()> {
        // 老库(≤1.5.x)才有这一列;新装库没有，下面的排序要跳过。
        let has_legacy_sort = Self::column_exists(conn, "watchlist", "sort_order")?;

        let group_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM watch_groups", [], |row| row.get(0))?;
        if group_count == 0 {
            let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
            conn.execute(
                "INSERT INTO watch_groups (name, sort_order, created_at) VALUES (?1, 0, ?2)",
                params![DEFAULT_GROUP_NAME, now],
            )?;
            log::info!("Migration: created default watch group '{}'", DEFAULT_GROUP_NAME);
        }

        if Self::get_setting_conn(conn, keys::GROUPS_MIGRATED.as_str())?.is_some() {
            return Ok(());
        }

        let default_gid: i64 = conn.query_row(
            "SELECT id FROM watch_groups ORDER BY sort_order ASC, id ASC LIMIT 1",
            [],
            |row| row.get(0),
        )?;

        // 老库按遗留的全局 sort_order 还原顺序，新装库(空表)则无所谓。
        let order_clause = if has_legacy_sort {
            "ORDER BY sort_order ASC, id ASC"
        } else {
            "ORDER BY id ASC"
        };
        let watch_ids: Vec<i64> = {
            let mut stmt =
                conn.prepare(&format!("SELECT id FROM watchlist {}", order_clause))?;
            // 先绑定再 collect:直接把 collect 当块尾表达式的话，MappedRows 这个
            // 临时值会活到块尾，晚于 stmt 被 drop，触发 E0597。
            let rows = stmt.query_map([], |row| row.get(0))?;
            rows.collect::<SqliteResult<Vec<_>>>()?
        };

        let tx = conn.unchecked_transaction()?;
        for (seq, wid) in watch_ids.iter().enumerate() {
            tx.execute(
                "INSERT OR IGNORE INTO watch_group_members (group_id, watch_id, sort_order)
                 VALUES (?1, ?2, ?3)",
                params![default_gid, wid, seq as i32],
            )?;
        }
        Self::set_setting_conn(&tx, keys::GROUPS_MIGRATED.as_str(), "1")?;
        tx.commit()?;

        if !watch_ids.is_empty() {
            log::info!(
                "Migration: seeded {} watchlist row(s) into default group {}",
                watch_ids.len(),
                default_gid
            );
        }
        Ok(())
    }

    /// One-time data migration: prefix bare 6-digit CN watchlist codes with their
    /// exchange (`sh`/`sz`). Historical rows stored the bare code (e.g. "600519"),
    /// which is ambiguous when a code is shared between an index and a stock —
    /// e.g. 000852 is both sh000852 (中证1000 index) and sz000852 (石化机械 stock).
    /// The quote pipeline now keys on the full symbol, so legacy rows are upgraded.
    ///
    /// Idempotent: a full symbol already carries the sh/sz prefix (length 8) and is
    /// left untouched. The quote_cache is cleared because it holds serialized quotes
    /// keyed by the old bare code; it repopulates on the next poll.
    fn migrate_watchlist_codes_conn(conn: &Connection) -> SqliteResult<()> {
        let mut stmt = conn.prepare("SELECT id, code FROM watchlist WHERE market = 'CN'")?;
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<SqliteResult<_>>()?;
        drop(stmt);

        let mut migrated = false;
        for (id, code) in rows {
            if code.starts_with("sh") || code.starts_with("sz") {
                continue;
            }
            if code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()) {
                let prefix = if code.starts_with('6')
                    || code.starts_with('5')
                    || code.starts_with('9')
                {
                    "sh"
                } else {
                    "sz"
                };
                let full = format!("{}{}", prefix, code);
                conn.execute(
                    "UPDATE watchlist SET code = ?1 WHERE id = ?2",
                    params![full, id],
                )?;
                migrated = true;
            }
        }
        // Only clear the cache when legacy codes were actually rewritten. The
        // cache keys change from bare to full code, so stale entries are invalid;
        // but clearing it on every launch would defeat startup cache restoration.
        if migrated {
            conn.execute("DELETE FROM quote_cache", [])?;
        }
        Ok(())
    }

    /// 首启写入的默认设置。
    ///
    /// key 一律取自 `keys` —— 字符串字面量拼错时 `get_setting` 返回 `None`，
    /// 调用方按 `unwrap_or` 静默走兜底值，没有编译错误、没有日志、没有任何症状，
    /// 只是配置一直不生效。
    ///
    /// 值只在 key 不存在时写入，所以用户改过的设置不会被启动流程覆盖。
    /// 与前端 `src/stores/settings.ts` 的 `DEFAULTS` / `src/utils/prefs.ts` 的
    /// 兜底值对应，由 `default_settings_keys_are_pinned` 守住键名。
    pub const DEFAULT_SETTINGS: &[(SettingKey, &str)] = &[
        (keys::ACTIVE_DATASOURCE, "tencent"),
        // 三态：dark / light / system。"system" = 跟随系统（Windows 的「默认应用模式」），
        // 是首启默认 —— 系统深色下默认给亮色，透明行情条上的文字会落在深色桌面上
        // 看不清（issue #27）。只在键不存在时写入，所以老用户库里的 light/dark 不受影响。
        (keys::THEME, "system"),
        (keys::TICKER_VISIBLE, "1"),
        (keys::AUTO_LAUNCH, "false"),
        // 静默启动：默认开 —— 启动程序时不弹出主界面，只进系统托盘与已开启的行情条，
        // 需要看盘时从托盘图标或点击行情条唤出。
        (keys::SILENT_START, "1"),
        // 指数区:默认显示原有的 7 个,顺序即此处的顺序
        (keys::INDEX_CODES, DEFAULT_INDEX_CODES_JSON),
        // 市场概览
        (keys::MARKET_OVERVIEW_VISIBLE, "1"),
        (keys::SECTOR_TOP_N, "5"),
        // 行情条
        (keys::TICKER_TRANSPARENT, "0"),
        // 半透明底板的浓度。模式键 ticker_plate_mode 不在这张表里，见该键的注释。
        (keys::TICKER_PLATE_OPACITY, "60"),
        (keys::TICKER_CLICK_WAKES, "1"),
        (keys::TICKER_ITEMS_PER_PAGE, "2"),
        // 行情条迷你分时线开关：默认 off（关）—— 新装先保持紧凑的一行三段，
        // 需要时在设置页打开。历史版本存过 price / limit / both，前端按开处理，
        // 不迁移数据。
        (keys::TICKER_CHART_MODE, "off"),
        // 行情条分时线的画法。默认带 x 轴线与刻度：格子只有 88px 宽，没有轴线时
        // 「横轴是一整个交易日」只能靠午间那段断口猜。
        (keys::TICKER_CHART_STYLE, "axis"),
        // 默认限制在屏幕内：这是 1.7.2 起的行为，也是「不会拖丢」的兜底。
        // 关闭后允许把行情条拖出工作区（半隐藏/完全移出），位置照常记住。
        (keys::TICKER_KEEP_IN_SCREEN, "1"),
        // 行情条全局显隐快捷键：默认不设，避免未经确认抢占系统组合键。
        (keys::TICKER_HOTKEY, ""),
        // 行情条默认只播自选股，指数与市场概览按需开启。
        (keys::TICKER_SHOW_INDICES, "0"),
        (keys::TICKER_SHOW_OVERVIEW, "0"),
        // 悬停股票/指数默认弹出紧凑图表浮窗，默认左右并排双图（分时 + 日K）。
        (keys::TICKER_HOVER_DETAIL, "1"),
        (keys::TICKER_HOVER_DETAIL_DUAL, "1"),
        // 行情条默认不显示单标的放量/缩量资金，按需开启以节省非必要请求。
        (keys::TICKER_SHOW_TURNOVER_DELTA, "0"),
        // 行情条最近日线均线警示：默认关闭，按需开启「仅靠近时 / 始终显示」；默认警示阈值 2%。
        (keys::TICKER_NEARBY_MA_MODE, "off"),
        (keys::TICKER_NEARBY_MA_THRESHOLD, "2"),
        // 行情条实时买卖点信号：默认 active（仅买卖点与临近买点时显示），可切 off / always。
        (keys::TICKER_SIGNAL_MODE, "active"),
        // 盘中新出买卖点提醒：默认 strong（仅强买点/卖点/破位止损），可切 off / actionable。
        (keys::TICKER_SIGNAL_ALERT_MODE, "strong"),
        // 行情条排序：默认保持分组顺序。只在键不存在时写入，老用户已选过的模式不会被盖掉。
        (keys::TICKER_SORT_MODE, "default"),
        // 行情条分组视图模式：默认策略自动分队（stage），可切手动自选分组（group）。
        (keys::TICKER_GROUP_MODE, "stage"),
        // 行情条宽度档位：默认舒适宽（comfort = 324px），可切紧凑窄（narrow = 248px）。
        (keys::TICKER_WIDTH_MODE, "comfort"),
        // 自选列表
        (keys::WATCHLIST_COLUMNS, DEFAULT_WATCHLIST_COLUMNS_JSON),
        (keys::WATCHLIST_DEFAULT_SORT, ""),
        (keys::COLOR_SCHEME, "cn"),
        // 分时图默认不叠加日线均线，按需开启以节省额外日 K 请求并保持分时图简洁。
        (keys::MINUTE_SHOW_NEARBY_MA, "0"),
        // 分时图「今昨成交比」副图默认显示近 5 日均量曲线，保持既有行为；关闭后右轴仅按今/昨量缩放。
        (keys::MINUTE_SHOW_COMPARE_AVG5, "1"),
        // 大盘对照默认配置
        (keys::CHART_COMPARE_MARKET_MODE, "leading"),
        (keys::CHART_OVERLAY_MARKET, "0"),
        // 通用。默认不占用任何全局热键:注册一个用户没要的组合键会去抢别的软件
        // 已经在用的键,而失败的提示用户根本看不到(设置页没开)。空串 = 不注册。
        (keys::BOSS_KEY, ""),
    ];

    fn init_defaults_conn(conn: &Connection) -> SqliteResult<()> {
        let tx = conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            )?;
            for (k, v) in Self::DEFAULT_SETTINGS {
                stmt.execute(params![k.as_str(), v])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // ── Watchlist pool ──

    fn get_watchlist_conn(conn: &Connection) -> SqliteResult<Vec<WatchItem>> {
        let mut stmt = conn.prepare_cached(
            "SELECT id, code, market, name, added_at
             FROM watchlist ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(WatchItem {
                id: row.get(0)?,
                code: row.get(1)?,
                market: row.get(2)?,
                name: row.get(3)?,
                added_at: row.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// 全局股票池。分组归属不在这个结构里 —— 见 `get_watchlist_snapshot`。
    pub fn get_watchlist(&self) -> SqliteResult<Vec<WatchItem>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::get_watchlist_conn(&conn)
    }

    /// 一次 IPC 返回自选表需要的全部状态:股票池 + 分组(含组内有序成员 id) + 默认分组。
    ///
    /// 合并成一个命令而不是两个:分组标签栏切换必须**瞬时**,如果分组与成员分开拉,
    /// 切分组时要么再往返一次、要么在本地拼接出中间态。一次拿全，前端切换分组就是
    /// 纯本地过滤。
    pub fn get_watchlist_snapshot(&self) -> SqliteResult<WatchlistSnapshot> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.unchecked_transaction()?;
        let items = Self::get_watchlist_conn(&tx)?;
        let mut groups = Self::get_watch_groups_conn(&tx)?;

        let mut members: HashMap<i64, Vec<i64>> = HashMap::new();
        {
            let mut stmt = tx.prepare_cached(
                "SELECT group_id, watch_id FROM watch_group_members
                 ORDER BY group_id ASC, sort_order ASC, watch_id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (gid, wid) = row?;
                members.entry(gid).or_default().push(wid);
            }
        }
        tx.commit()?;
        for g in &mut groups {
            g.watch_ids = members.remove(&g.id).unwrap_or_default();
        }

        let default_group_id = groups.first().map(|g| g.id).unwrap_or(0);
        Ok(WatchlistSnapshot {
            items,
            groups,
            default_group_id,
        })
    }

    /// 全部现存分组 id。用来挡住「往不存在的分组里加股票」。
    fn all_group_ids(conn: &Connection) -> SqliteResult<std::collections::HashSet<i64>> {
        let mut stmt = conn.prepare("SELECT id FROM watch_groups")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<SqliteResult<std::collections::HashSet<_>>>()
    }

    /// 池中全部自选 id。批量操作先按这份集合丢掉已经不存在的 watch_id。
    fn all_watch_ids(conn: &Connection) -> SqliteResult<std::collections::HashSet<i64>> {
        let mut stmt = conn.prepare("SELECT id FROM watchlist")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<SqliteResult<std::collections::HashSet<_>>>()
    }

    /// 往分组里插入一只自选。已在组内则 IGNORE，保持原有 `sort_order`。
    fn insert_group_member_ignore(
        conn: &Connection,
        group_id: i64,
        watch_id: i64,
    ) -> SqliteResult<usize> {
        let next_sort: i32 = conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM watch_group_members WHERE group_id = ?1",
            params![group_id],
            |row| row.get(0),
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO watch_group_members (group_id, watch_id, sort_order)
             VALUES (?1, ?2, ?3)",
            params![group_id, watch_id, next_sort],
        )
    }

    /// 默认分组 id —— 展示顺序最靠前的那个。迁移保证了它一定存在。
    fn default_group_id(conn: &Connection) -> SqliteResult<i64> {
        conn.query_row(
            "SELECT id FROM watch_groups ORDER BY sort_order ASC, id ASC LIMIT 1",
            [],
            |row| row.get(0),
        )
    }

    /// 新增自选:股票入池(已在池中则复用) + 加入给定的每个分组。
    ///
    /// 多归属是常态,添加时勾多个分组就是一次入库。已在其它分组也能直接加入,不做
    /// 任何移动;重复加入同一分组是空操作(`INSERT OR IGNORE`),不会把它从原位置
    /// 挪到队尾。
    ///
    /// 空切片、或所有 id 都已不存在时落到默认分组 —— 与 `set_watch_groups` 拒绝
    /// 空集合不同:这里是在建一只新自选,总得给它一个落点,而默认分组是界面上永远
    /// 存在的那个。不存在的 id 逐个剔除,而不是照单写入:SQLite 默认不启用外键约束,
    /// 写进去就是一条指向虚空分组的关联 —— 那只股票在池子里、却不在任何分组里，
    /// 界面上没有任何入口能再看到或删掉它。
    pub fn add_watch(
        &self,
        code: &str,
        market: &str,
        name: &str,
        group_ids: &[i64],
    ) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let alive = Self::all_group_ids(&conn)?;
        let mut gids: Vec<i64> = Vec::new();
        for id in group_ids {
            if !alive.contains(id) {
                log::warn!("add_watch: group {} does not exist, skipping it", id);
            } else if !gids.contains(id) {
                gids.push(*id);
            }
        }
        if gids.is_empty() {
            gids.push(Self::default_group_id(&conn)?);
        }
        let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO watchlist
                (code, market, name, added_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(code, market) DO NOTHING",
            params![code, market, name, now],
        )?;
        let watch_id: i64 = tx.query_row(
            "SELECT id FROM watchlist WHERE code = ?1 AND market = ?2",
            params![code, market],
            |row| row.get(0),
        )?;
        for &gid in &gids {
            Self::insert_group_member_ignore(&tx, gid, watch_id)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 彻底删除自选:解除全部分组关联并从池中移除。
    pub fn remove_watch(&self, code: &str, market: &str) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM watch_group_members WHERE watch_id IN
                (SELECT id FROM watchlist WHERE code = ?1 AND market = ?2)",
            params![code, market],
        )?;
        tx.execute(
            "DELETE FROM watchlist WHERE code = ?1 AND market = ?2",
            params![code, market],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 把一只自选移出某个分组。
    ///
    /// 若它因此在**所有**分组里都不存在了，就顺手从池中删掉并返回 true ——
    /// 留一个不属于任何分组的股票会让它在界面上无处可见，等于数据还在但用户
    /// 找不回来。返回 true 时前端的菜单文案本来就是「删除自选」而非「从本组移除」，
    /// 所以这个行为对用户是可预期的。
    pub fn remove_watch_from_group(&self, group_id: i64, watch_id: i64) -> SqliteResult<bool> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM watch_group_members WHERE group_id = ?1 AND watch_id = ?2",
            params![group_id, watch_id],
        )?;
        let remaining: i64 = tx.query_row(
            "SELECT COUNT(*) FROM watch_group_members WHERE watch_id = ?1",
            params![watch_id],
            |row| row.get(0),
        )?;
        if remaining == 0 {
            tx.execute("DELETE FROM watchlist WHERE id = ?1", params![watch_id])?;
        }
        tx.commit()?;
        Ok(remaining == 0)
    }

    /// 全量覆盖一只自选的分组归属(右键「添加到分组」多选提交)。
    ///
    /// 空集合会被拒绝而不是解释成「删除」:勾选框全清空是个很容易误触的状态，
    /// 静默删数据代价太大。真要删走「删除自选」。
    ///
    /// 不存在的分组 id 会被剔除 —— 菜单是打开时生成的快照,期间分组可能已被删除。
    /// 剔除后若一个都不剩,按空集合处理(同样的拒绝,而不是写出一只隐形股票)。
    pub fn set_watch_groups(&self, watch_id: i64, group_ids: &[i64]) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let alive = Self::all_group_ids(&conn)?;
        let group_ids: Vec<i64> = group_ids
            .iter()
            .copied()
            .filter(|id| alive.contains(id))
            .collect();

        if group_ids.is_empty() {
            return Err(rusqlite::Error::InvalidParameterName(
                "至少要属于一个分组，如需删除请用「删除自选」".into(),
            ));
        }
        let tx = conn.unchecked_transaction()?;

        // 先删掉不在目标集合里的关联。删完再补，避免「先补后删」把刚加上的又抹掉。
        let placeholders = group_ids
            .iter()
            .map(|_| "?")
            .collect::<Vec<_>>()
            .join(",");
        {
            let mut sql = format!(
                "DELETE FROM watch_group_members WHERE watch_id = ? AND group_id NOT IN ({})",
                placeholders
            );
            let mut args: Vec<&dyn rusqlite::ToSql> = vec![&watch_id];
            for g in &group_ids {
                args.push(g);
            }
            tx.execute(&mut sql, args.as_slice())?;
        }

        for &gid in &group_ids {
            Self::insert_group_member_ignore(&tx, gid, watch_id)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 批量调整分组归属。一次事务内完成，调用方拿到影响面计数后再决定怎么提示。
    ///
    /// 已经不存在的 watch_id / 分组 id 会被丢掉，而不是让整批失败 —— 菜单或勾选
    /// 是打开时的快照，期间分组或自选可能已被别处删掉。过滤后若一只都不剩，
    /// 返回空结果，不当成参数错误。
    pub fn batch_update_watch_groups(
        &self,
        watch_ids: &[i64],
        action: BatchGroupAction,
        from_group_id: Option<i64>,
        target_group_ids: &[i64],
    ) -> SqliteResult<BatchGroupResult> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let alive_watches = Self::all_watch_ids(&conn)?;
        let mut seen_watch = std::collections::HashSet::new();
        let mut wids: Vec<i64> = Vec::new();
        for &wid in watch_ids {
            if seen_watch.insert(wid) && alive_watches.contains(&wid) {
                wids.push(wid);
            }
        }
        if wids.is_empty() {
            return Ok(BatchGroupResult::default());
        }

        let alive_groups = Self::all_group_ids(&conn)?;
        let mut targets: Vec<i64> = Vec::new();
        for &gid in target_group_ids {
            if alive_groups.contains(&gid) && !targets.contains(&gid) {
                targets.push(gid);
            }
        }

        match action {
            BatchGroupAction::Move => {
                if from_group_id.is_none() {
                    return Err(rusqlite::Error::InvalidParameterName(
                        "移动分组需要指定来源分组".into(),
                    ));
                }
                if targets.is_empty() {
                    return Err(rusqlite::Error::InvalidParameterName(
                        "请至少选择一个有效目标分组".into(),
                    ));
                }
            }
            BatchGroupAction::Add => {
                if targets.is_empty() {
                    return Err(rusqlite::Error::InvalidParameterName(
                        "请至少选择一个有效目标分组".into(),
                    ));
                }
            }
            BatchGroupAction::Set => {
                if targets.is_empty() {
                    return Err(rusqlite::Error::InvalidParameterName(
                        "至少要属于一个分组，如需删除请用「删除自选」".into(),
                    ));
                }
            }
            BatchGroupAction::RemoveFromGroup => {
                if from_group_id.is_none() {
                    return Err(rusqlite::Error::InvalidParameterName(
                        "移出分组需要指定来源分组".into(),
                    ));
                }
            }
        }

        let tx = conn.unchecked_transaction()?;
        let mut result = BatchGroupResult::default();

        match action {
            BatchGroupAction::Move => {
                let from_gid = from_group_id.unwrap();
                for &wid in &wids {
                    let mut changed = false;
                    for &tgid in &targets {
                        if Self::insert_group_member_ignore(&tx, tgid, wid)? > 0 {
                            changed = true;
                        }
                    }
                    if !targets.contains(&from_gid) {
                        let removed = tx.execute(
                            "DELETE FROM watch_group_members WHERE group_id = ?1 AND watch_id = ?2",
                            params![from_gid, wid],
                        )?;
                        if removed > 0 {
                            changed = true;
                        }
                    }
                    if changed {
                        result.affected += 1;
                    } else {
                        result.unchanged += 1;
                    }
                }
            }
            BatchGroupAction::Add => {
                for &wid in &wids {
                    let mut changed = false;
                    for &tgid in &targets {
                        if Self::insert_group_member_ignore(&tx, tgid, wid)? > 0 {
                            changed = true;
                        }
                    }
                    if changed {
                        result.affected += 1;
                    } else {
                        result.unchanged += 1;
                    }
                }
            }
            BatchGroupAction::Set => {
                let placeholders = targets.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                for &wid in &wids {
                    let mut changed = false;
                    {
                        let mut sql = format!(
                            "DELETE FROM watch_group_members WHERE watch_id = ? AND group_id NOT IN ({})",
                            placeholders
                        );
                        let mut args: Vec<&dyn rusqlite::ToSql> = vec![&wid];
                        for g in &targets {
                            args.push(g);
                        }
                        if tx.execute(&mut sql, args.as_slice())? > 0 {
                            changed = true;
                        }
                    }
                    for &tgid in &targets {
                        if Self::insert_group_member_ignore(&tx, tgid, wid)? > 0 {
                            changed = true;
                        }
                    }
                    if changed {
                        result.affected += 1;
                    } else {
                        result.unchanged += 1;
                    }
                }
            }
            BatchGroupAction::RemoveFromGroup => {
                let from_gid = from_group_id.unwrap();
                for &wid in &wids {
                    let exists: bool = tx.query_row(
                        "SELECT EXISTS(
                            SELECT 1 FROM watch_group_members
                            WHERE group_id = ?1 AND watch_id = ?2
                         )",
                        params![from_gid, wid],
                        |row| row.get(0),
                    )?;
                    if !exists {
                        result.unchanged += 1;
                        continue;
                    }
                    let count: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM watch_group_members m
                         INNER JOIN watch_groups g ON g.id = m.group_id
                         WHERE m.watch_id = ?1",
                        params![wid],
                        |row| row.get(0),
                    )?;
                    if count <= 1 {
                        result.skipped_only_group += 1;
                        continue;
                    }
                    tx.execute(
                        "DELETE FROM watch_group_members WHERE group_id = ?1 AND watch_id = ?2",
                        params![from_gid, wid],
                    )?;
                    result.affected += 1;
                }
            }
        }

        tx.commit()?;
        Ok(result)
    }

    /// 批量彻底删除自选：先清掉全部分组关联，再从池中移除。
    /// 未知或重复的 id 会被忽略，返回实际删掉的池表行数。
    pub fn batch_remove_watches(&self, watch_ids: &[i64]) -> SqliteResult<usize> {
        let mut seen = std::collections::HashSet::new();
        let mut wids: Vec<i64> = Vec::new();
        for &wid in watch_ids {
            if seen.insert(wid) {
                wids.push(wid);
            }
        }
        if wids.is_empty() {
            return Ok(0);
        }

        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.unchecked_transaction()?;
        let mut deleted = 0usize;
        for &wid in &wids {
            tx.execute(
                "DELETE FROM watch_group_members WHERE watch_id = ?1",
                params![wid],
            )?;
            deleted += tx.execute("DELETE FROM watchlist WHERE id = ?1", params![wid])?;
        }
        tx.commit()?;
        Ok(deleted)
    }

    // ── 组内排序 ──

    fn group_member_ids(conn: &Connection, group_id: i64) -> SqliteResult<Vec<i64>> {
        let mut stmt = conn.prepare(
            "SELECT watch_id FROM watch_group_members WHERE group_id = ?1
             ORDER BY sort_order ASC, watch_id ASC",
        )?;
        let rows = stmt.query_map(params![group_id], |row| row.get(0))?;
        rows.collect::<SqliteResult<Vec<_>>>()
    }

    /// 重排某个分组内的自选顺序。
    pub fn reorder_group_members(&self, group_id: i64, watch_ids: &[i64]) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.unchecked_transaction()?;
        for (i, wid) in watch_ids.iter().enumerate() {
            tx.execute(
                "UPDATE watch_group_members SET sort_order = ?1
                 WHERE group_id = ?2 AND watch_id = ?3",
                params![i as i32, group_id, wid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 组内上移/下移/置顶 —— 三者共用一个实现。
    ///
    /// 必须在**组内**重排:沿用全局自选顺序的话，上移会让股票跨过分组边界跑到
    /// 别的分组的前面去(单归属时代 sort_order 是全局的，这个坑更隐蔽)。
    fn move_group_member(&self, group_id: i64, watch_id: i64, mode: MoveMode) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut ids = Self::group_member_ids(&conn, group_id)?;
        let Some(pos) = ids.iter().position(|&x| x == watch_id) else {
            return Ok(());
        };
        match mode {
            MoveMode::Top => {
                ids.remove(pos);
                ids.insert(0, watch_id);
            }
            MoveMode::Up => {
                if pos == 0 {
                    return Ok(());
                }
                ids.swap(pos - 1, pos);
            }
            MoveMode::Down => {
                if pos + 1 >= ids.len() {
                    return Ok(());
                }
                ids.swap(pos, pos + 1);
            }
        }
        let tx = conn.unchecked_transaction()?;
        for (i, wid) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE watch_group_members SET sort_order = ?1
                 WHERE group_id = ?2 AND watch_id = ?3",
                params![i as i32, group_id, wid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn move_group_member_top(&self, group_id: i64, watch_id: i64) -> SqliteResult<()> {
        self.move_group_member(group_id, watch_id, MoveMode::Top)
    }
    pub fn move_group_member_up(&self, group_id: i64, watch_id: i64) -> SqliteResult<()> {
        self.move_group_member(group_id, watch_id, MoveMode::Up)
    }
    pub fn move_group_member_down(&self, group_id: i64, watch_id: i64) -> SqliteResult<()> {
        self.move_group_member(group_id, watch_id, MoveMode::Down)
    }

    /// 调度器用:池中全部 (code, market)。顺序对批量请求没有影响。
    pub fn get_watch_codes(&self) -> SqliteResult<Vec<(String, String)>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached("SELECT code, market FROM watchlist ORDER BY id ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect()
    }

    // ── Watch Groups ──

    fn get_watch_groups_conn(conn: &Connection) -> SqliteResult<Vec<WatchGroup>> {
        let mut stmt = conn.prepare_cached(
            "SELECT id, name, sort_order, created_at FROM watch_groups
             ORDER BY sort_order ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(WatchGroup {
                id: row.get(0)?,
                name: row.get(1)?,
                sort_order: row.get(2)?,
                created_at: row.get(3)?,
                watch_ids: Vec::new(),
            })
        })?;
        rows.collect()
    }

    fn validate_group_name(name: &str) -> SqliteResult<&str> {
        let name = name.trim();
        if name.is_empty() {
            return Err(rusqlite::Error::InvalidParameterName("分组名不能为空".into()));
        }
        if name.chars().count() > GROUP_NAME_MAX_LEN {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "分组名不能超过 {} 个字符",
                GROUP_NAME_MAX_LEN
            )));
        }
        Ok(name)
    }

    /// 新建分组,追加到末尾。返回完整分组行,前端无需再拉一次列表。
    pub fn add_watch_group(&self, name: &str) -> SqliteResult<WatchGroup> {
        let name = Self::validate_group_name(name)?.to_string();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let next: i32 = conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM watch_groups",
            [],
            |row| row.get(0),
        )?;
        let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        conn.execute(
            "INSERT INTO watch_groups (name, sort_order, created_at) VALUES (?1, ?2, ?3)",
            params![name, next, now],
        )?;
        Ok(WatchGroup {
            id: conn.last_insert_rowid(),
            name,
            sort_order: next,
            created_at: now,
            watch_ids: Vec::new(),
        })
    }

    pub fn rename_watch_group(&self, id: i64, name: &str) -> SqliteResult<()> {
        let name = Self::validate_group_name(name)?.to_string();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let clash = conn
            .query_row(
                "SELECT 1 FROM watch_groups WHERE name = ?1 AND id != ?2",
                params![name, id],
                |_| Ok(()),
            )
            .is_ok();
        if clash {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "已存在名为「{}」的分组",
                name
            )));
        }
        conn.execute(
            "UPDATE watch_groups SET name = ?1 WHERE id = ?2",
            params![name, id],
        )?;
        Ok(())
    }

    /// 删除分组。**不删自选**,只解除该分组的关联;
    /// 因此变成「不属于任何分组」的股票会被并入默认分组(展示顺序最靠前的那个)。
    ///
    /// 为什么不是「连同自选一起删」:自选是用户积累的资产,删分组通常是想整理标签
    /// 而不是丢数据。为什么只救孤儿而不是把整组都并过去:还留在其它分组里的股票
    /// 本来就有地方可去，多塞一个「自选股」反而是多余的噪音。
    ///
    /// 返回被救回的孤儿数量，供 UI 在确认/提示里说明影响面。
    /// 最后一个分组不允许删 —— 没有分组可归属的话整个自选表就无处安放了。
    pub fn delete_watch_group(&self, id: i64) -> SqliteResult<usize> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let total: i64 =
            conn.query_row("SELECT COUNT(*) FROM watch_groups", [], |row| row.get(0))?;
        if total <= 1 {
            return Err(rusqlite::Error::InvalidParameterName(
                "至少需要保留一个分组".into(),
            ));
        }
        let fallback: i64 = conn.query_row(
            "SELECT id FROM watch_groups WHERE id != ?1 ORDER BY sort_order ASC, id ASC LIMIT 1",
            params![id],
            |row| row.get(0),
        )?;

        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM watch_group_members WHERE group_id = ?1",
            params![id],
        )?;
        // 关联删完后的孤儿 = 池中存在、但关联表里已无任何行的股票
        let orphans: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT w.id FROM watchlist w
                 WHERE NOT EXISTS (
                     SELECT 1 FROM watch_group_members m WHERE m.watch_id = w.id
                 )
                 ORDER BY w.id ASC",
            )?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            rows.collect::<SqliteResult<Vec<_>>>()?
        };
        let mut next_sort: i32 = tx.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM watch_group_members WHERE group_id = ?1",
            params![fallback],
            |row| row.get(0),
        )?;
        for wid in &orphans {
            tx.execute(
                "INSERT OR IGNORE INTO watch_group_members (group_id, watch_id, sort_order)
                 VALUES (?1, ?2, ?3)",
                params![fallback, wid, next_sort],
            )?;
            next_sort += 1;
        }
        tx.execute("DELETE FROM watch_groups WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(orphans.len())
    }

    pub fn reorder_watch_groups(&self, ids: &[i64]) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.unchecked_transaction()?;
        for (i, id) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE watch_groups SET sort_order = ?1 WHERE id = ?2",
                params![i as i32, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // ── Settings CRUD ──

    pub fn get_setting(&self, key: SettingKey) -> SqliteResult<Option<String>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::get_setting_conn(&conn, key.as_str())
    }

    pub fn set_setting(&self, key: SettingKey, value: &str) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::set_setting_conn(&conn, key.as_str(), value)
    }

    /// 动态键写入入口，仅限前端 `set_setting` IPC 命令调用。
    pub fn set_setting_raw(&self, key: &str, value: &str) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::set_setting_conn(&conn, key, value)
    }

    pub fn delete_setting(&self, key: SettingKey) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute("DELETE FROM settings WHERE key = ?1", params![key.as_str()])?;
        Ok(())
    }

    /// Run a closure with exclusive access to the underlying SQLite connection.
    /// Used by `crate::sync` for atomic snapshot export/import transactions
    /// without re-entering the mutex.
    pub fn with_connection<F, T>(&self, f: F) -> SqliteResult<T>
    where
        F: FnOnce(&mut Connection) -> SqliteResult<T>,
    {
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut conn)
    }

    pub fn get_all_settings(&self) -> SqliteResult<Vec<(String, String)>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached("SELECT key, value FROM settings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect()
    }

    // ── Quote Cache ──

    pub fn cache_quotes(&self, quotes: &[crate::domain::Quote]) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let mut buf = Vec::with_capacity(256);
        // Wrap all INSERTs in a single transaction for better performance.
        // SAFETY: `unchecked_transaction` is safe here because:
        // - The connection is protected by a Mutex (no concurrent access).
        // - The loop below only executes INSERT/REPLACE (no reads that depend
        //   on uncommitted state within this transaction).
        // - If this function is refactored to remove the Mutex, replace with
        //   a regular `transaction()` to avoid data races.
        let tx = conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO quote_cache (code, market, data, cached_at)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for q in quotes {
                buf.clear();
                if let Err(e) = serde_json::to_writer(&mut buf, q) {
                    log::warn!(
                        "Failed to serialize quote {}:{} for cache: {}",
                        q.market, q.code, e
                    );
                    continue;
                }
                if buf.is_empty() {
                    continue;
                }
                let data = std::str::from_utf8(&buf).unwrap_or_default();
                if data.is_empty() {
                    continue;
                }
                stmt.execute(params![q.code, q.market, data, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_cached_quotes(&self) -> SqliteResult<Vec<crate::domain::Quote>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached("SELECT data FROM quote_cache")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut quotes = Vec::new();
        for row in rows {
            if let Ok(data) = row {
                match serde_json::from_str::<crate::domain::Quote>(&data) {
                    Ok(quote) => quotes.push(quote),
                    Err(e) => log::warn!(
                        "Failed to deserialize cached quote (skipping): {}",
                        e
                    ),
                }
            }
        }
        Ok(quotes)
    }

    // ── Daily K-Line Cache (1 年前复权日 K 本地持久化) ──

    pub fn upsert_daily_klines(
        &self,
        code: &str,
        market: &str,
        bars: &[crate::domain::KLineData],
    ) -> SqliteResult<()> {
        if bars.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO daily_kline_cache
                 (code, market, date, open, high, low, close, volume, turnover)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for b in bars {
                let day = quant_core::strategy::day_key(&b.date);
                if day.is_empty() || !b.close.is_finite() || b.close <= 0.0 {
                    continue;
                }
                stmt.execute(params![
                    code,
                    market,
                    day,
                    b.open,
                    b.high,
                    b.low,
                    b.close,
                    b.volume as i64,
                    b.turnover,
                ])?;
            }
        }
        // 只保留最近 850 根已完成日 K（足够覆盖 2.5 年 625 交易日 + 125 根指标预热与增量缓冲）
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM daily_kline_cache WHERE code = ?1 AND market = ?2",
            params![code, market],
            |r| r.get(0),
        )?;
        if count > 850 {
            tx.execute(
                "DELETE FROM daily_kline_cache
                 WHERE code = ?1 AND market = ?2 AND date < (
                     SELECT date FROM daily_kline_cache
                     WHERE code = ?1 AND market = ?2
                     ORDER BY date DESC LIMIT 1 OFFSET 849
                 )",
                params![code, market],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_daily_klines(
        &self,
        code: &str,
        market: &str,
    ) -> SqliteResult<Vec<crate::domain::KLineData>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT date, open, high, low, close, volume, turnover
             FROM daily_kline_cache
             WHERE code = ?1 AND market = ?2
             ORDER BY date ASC",
        )?;
        let rows = stmt.query_map(params![code, market], |row| {
            let vol_i64: i64 = row.get(5)?;
            Ok(crate::domain::KLineData {
                date: row.get(0)?,
                open: row.get(1)?,
                high: row.get(2)?,
                low: row.get(3)?,
                close: row.get(4)?,
                volume: vol_i64.max(0) as u64,
                turnover: row.get(6)?,
            })
        })?;
        rows.collect()
    }

    /// 批量读取全部本地日 K 缓存（启动恢复专用：单次顺序扫描主键 B-tree，按 sym_key 分组）。
    pub fn get_all_daily_klines(
        &self,
    ) -> SqliteResult<HashMap<String, Vec<crate::domain::KLineData>>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT code, market, date, open, high, low, close, volume, turnover
             FROM daily_kline_cache
             ORDER BY code ASC, market ASC, date ASC",
        )?;
        let mut out: HashMap<String, Vec<crate::domain::KLineData>> = HashMap::new();
        let mut cur_code = String::new();
        let mut cur_market = String::new();
        let mut cur_bars: Vec<crate::domain::KLineData> = Vec::new();
        let mut has_current = false;

        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let code_str = row.get_ref(0)?.as_str().unwrap_or_default();
            let market_str = row.get_ref(1)?.as_str().unwrap_or_default();

            if !has_current || code_str != cur_code || market_str != cur_market {
                if has_current {
                    let key = crate::domain::sym_key(&cur_market, &cur_code);
                    out.insert(key, std::mem::take(&mut cur_bars));
                }
                cur_code.clear();
                cur_code.push_str(code_str);
                cur_market.clear();
                cur_market.push_str(market_str);
                cur_bars.reserve(750);
                has_current = true;
            }

            let vol_i64: i64 = row.get(7)?;
            cur_bars.push(crate::domain::KLineData {
                date: row.get(2)?,
                open: row.get(3)?,
                high: row.get(4)?,
                low: row.get(5)?,
                close: row.get(6)?,
                volume: vol_i64.max(0) as u64,
                turnover: row.get(8)?,
            });
        }
        if has_current {
            let key = crate::domain::sym_key(&cur_market, &cur_code);
            out.insert(key, cur_bars);
        }
        Ok(out)
    }

    /// 批量聚合所有标的的日 K 缓存条数与最新日期（仅走主键/覆盖索引，避免拉取全部 K 线行）。
    pub fn get_daily_kline_freshness(&self) -> SqliteResult<HashMap<String, (usize, String)>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT code, market, COUNT(*), MAX(date)
             FROM daily_kline_cache
             GROUP BY code, market",
        )?;
        let mut out = HashMap::new();
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let code: String = row.get(0)?;
            let market: String = row.get(1)?;
            let count: i64 = row.get(2)?;
            let max_date: Option<String> = row.get(3)?;
            if let Some(d) = max_date {
                out.insert(crate::domain::sym_key(&market, &code), (count.max(0) as usize, d));
            }
        }
        Ok(out)
    }

    /// 单标的日 K 缓存条数与最新日期（仅走覆盖索引）。
    pub fn get_daily_kline_freshness_one(
        &self,
        code: &str,
        market: &str,
    ) -> SqliteResult<(usize, Option<String>)> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT COUNT(*), MAX(date)
             FROM daily_kline_cache
             WHERE code = ?1 AND market = ?2",
        )?;
        let (count, max_date): (i64, Option<String>) =
            stmt.query_row(params![code, market], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok((count.max(0) as usize, max_date))
    }

    // ── V14 All-Weather Strategy User State ──

    pub(crate) fn read_v14_user_state_conn(
        conn: &Connection,
    ) -> SqliteResult<Option<quant_core::strategy::V14UserState>> {
        let mut stmt = conn.prepare_cached("SELECT payload_json FROM v14_user_state WHERE id = 1")?;
        let mut rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        match rows.next() {
            Some(Ok(json)) => Ok(serde_json::from_str(&json).ok()),
            _ => Ok(None),
        }
    }

    pub(crate) fn save_v14_user_state_conn(
        conn: &Connection,
        state: &quant_core::strategy::V14UserState,
    ) -> SqliteResult<()> {
        let json = serde_json::to_string(state).unwrap_or_default();
        conn.execute(
            "INSERT OR REPLACE INTO v14_user_state (id, payload_json, updated_at) VALUES (1, ?1, ?2)",
            params![json, state.updated_at],
        )?;
        Ok(())
    }

    pub fn get_v14_user_state(&self) -> SqliteResult<quant_core::strategy::V14UserState> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Self::read_v14_user_state_conn(&conn)?.unwrap_or_default())
    }

    pub fn save_v14_user_state(
        &self,
        state: &quant_core::strategy::V14UserState,
    ) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::save_v14_user_state_conn(&conn, state)
    }

    /// Sync all active V14 holdings into the dedicated `V14策略持仓` watch group and `positions` table.
    /// Aggregates duplicate codes (e.g. `sh511260` across parking + ETF or multi-tranche stocks) by
    /// summing shares and computing weighted-average cost; clears `V14策略持仓` when holdings are empty.
    pub fn sync_v14_holdings_to_watchlist(
        &self,
        state: &quant_core::strategy::V14UserState,
    ) -> SqliteResult<usize> {
        let mut order: Vec<String> = Vec::new();
        let mut agg: std::collections::HashMap<String, (String, u64, f64, String)> =
            std::collections::HashMap::new();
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
        for tr in &state.tranches {
            for h in &tr.holdings {
                push_holding(h);
            }
        }
        for h in state
            .etf_holdings
            .iter()
            .chain(state.parking_holdings.iter())
        {
            push_holding(h);
        }

        let held: Vec<(String, String, u64, f64, String)> = order
            .into_iter()
            .filter_map(|code| {
                agg.remove(&code)
                    .map(|(name, shares, cost, dt)| (code, name, shares, cost, dt))
            })
            .collect();

        let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.transaction()?;

        if held.is_empty() {
            if let Ok(group_id) = tx.query_row(
                "SELECT id FROM watch_groups WHERE name = 'V14策略持仓' LIMIT 1",
                [],
                |r| r.get::<_, i64>(0),
            ) {
                tx.execute(
                    "DELETE FROM watch_group_members WHERE group_id = ?1",
                    params![group_id],
                )?;
            }
            tx.commit()?;
            return Ok(0);
        }

        // Find or create `V14策略持仓` group
        let group_id: i64 = match tx.query_row(
            "SELECT id FROM watch_groups WHERE name = 'V14策略持仓' LIMIT 1",
            [],
            |r| r.get::<_, i64>(0),
        ) {
            Ok(id) => id,
            Err(_) => {
                let next_order: i32 = tx
                    .query_row(
                        "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM watch_groups",
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                tx.execute(
                    "INSERT INTO watch_groups (name, sort_order, created_at) VALUES ('V14策略持仓', ?1, ?2)",
                    params![next_order, &now],
                )?;
                tx.last_insert_rowid()
            }
        };

        tx.execute(
            "DELETE FROM watch_group_members WHERE group_id = ?1",
            params![group_id],
        )?;

        for (idx, (code, name, shares, cost_price, entry_date)) in held.iter().enumerate() {
            tx.execute(
                "INSERT OR IGNORE INTO watchlist (code, market, name, added_at) VALUES (?1, 'CN', ?2, ?3)",
                params![code, name, &now],
            )?;
            let wid: i64 = tx.query_row(
                "SELECT id FROM watchlist WHERE code = ?1 AND market = 'CN'",
                params![code],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO watch_group_members (group_id, watch_id, sort_order) VALUES (?1, ?2, ?3)",
                params![group_id, wid, idx as i32],
            )?;
            if let Ok(pos) = quant_core::strategy::StockPosition::validated_new(
                code.clone(),
                "CN".to_string(),
                *cost_price,
                Some(*shares as f64),
                None,
                None,
                None,
                now.clone(),
            ) {
                let tracked = pos
                    .with_tracking(Some(entry_date.clone()), None, false)
                    .unwrap_or_else(|_| quant_core::strategy::StockPosition {
                        code: code.clone(),
                        market: "CN".to_string(),
                        cost_price: *cost_price,
                        quantity: Some(*shares as f64),
                        stop_loss_pct: None,
                        take_profit_pct: None,
                        stop_loss_price: None,
                        entry_date: None,
                        auto_stop_price: None,
                        partial_tp_done: false,
                        updated_at: now.clone(),
                    });
                Self::upsert_position_conn(&tx, &tracked)?;
            }
        }

        tx.commit()?;
        Ok(held.len())
    }

    // ── Positions (可选持仓成本与自定义止盈止损) ──

    pub(crate) fn upsert_position_conn(
        conn: &Connection,
        pos: &quant_core::strategy::StockPosition,
    ) -> SqliteResult<()> {
        conn.execute(
            "INSERT OR REPLACE INTO positions
             (code, market, cost_price, quantity, stop_loss_pct, take_profit_pct, stop_loss_price, updated_at, entry_date, auto_stop_price, partial_tp_done)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                pos.code,
                pos.market,
                pos.cost_price,
                pos.quantity,
                pos.stop_loss_pct,
                pos.take_profit_pct,
                pos.stop_loss_price,
                pos.updated_at,
                pos.entry_date,
                pos.auto_stop_price,
                pos.partial_tp_done,
            ],
        )?;
        Ok(())
    }

    pub(crate) fn read_positions_conn(
        conn: &Connection,
        order_by: &str,
    ) -> SqliteResult<Vec<quant_core::strategy::StockPosition>> {
        let sql = format!(
            "SELECT code, market, cost_price, quantity, stop_loss_pct, take_profit_pct, stop_loss_price, updated_at, entry_date, auto_stop_price, partial_tp_done
             FROM positions ORDER BY {}",
            order_by
        );
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map([], |row| {
            Ok(quant_core::strategy::StockPosition {
                code: row.get(0)?,
                market: row.get(1)?,
                cost_price: row.get(2)?,
                quantity: row.get(3)?,
                stop_loss_pct: row.get(4)?,
                take_profit_pct: row.get(5)?,
                stop_loss_price: row.get(6)?,
                updated_at: row.get(7)?,
                entry_date: row.get(8)?,
                auto_stop_price: row.get(9)?,
                partial_tp_done: row.get(10)?,
            })
        })?;
        rows.collect()
    }

    pub fn upsert_position(
        &self,
        pos: &quant_core::strategy::StockPosition,
    ) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::upsert_position_conn(&conn, pos)
    }

    pub fn get_all_positions(&self) -> SqliteResult<Vec<quant_core::strategy::StockPosition>> {
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        Self::read_positions_conn(&conn, "updated_at DESC")
    }

    pub fn delete_position(&self, code: &str, market: &str) -> SqliteResult<()> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "DELETE FROM positions WHERE code = ?1 AND market = ?2",
            params![code, market],
        )?;
        Ok(())
    }

    // ── Stock Primary Industry Cache ──

    pub fn get_stock_industry_map(
        &self,
        max_age_secs: i64,
    ) -> SqliteResult<HashMap<String, (String, String)>> {
        let cutoff = chrono::Utc::now().timestamp() - max_age_secs.max(0);
        let conn = self.read_conn.lock().unwrap_or_else(|e| e.into_inner());
        let mut stmt = conn.prepare_cached(
            "SELECT code, market, industry_code, industry_name
             FROM stock_industry_cache
             WHERE updated_at >= ?1",
        )?;
        let rows = stmt.query_map(params![cutoff], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (code, market, industry_code, industry_name) = row?;
            out.insert(
                crate::domain::sym_key(&market, &code),
                (industry_code, industry_name),
            );
        }
        Ok(out)
    }

    pub fn upsert_stock_industry_batch(
        &self,
        entries: &[(String, String, String, String)],
    ) -> SqliteResult<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let tx = conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO stock_industry_cache
                 (code, market, industry_code, industry_name, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (code, market, industry_code, industry_name) in entries {
                stmt.execute(params![code, market, industry_code, industry_name, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
enum MoveMode {
    Top,
    Up,
    Down,
}

/// 批量调整自选分组归属的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchGroupAction {
    Move,
    Add,
    Set,
    RemoveFromGroup,
}

/// 批量分组调整的影响面。前端据此拼提示，而不是只看成功/失败。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct BatchGroupResult {
    pub affected: usize,
    pub unchanged: usize,
    pub skipped_only_group: usize,
}

pub use crate::domain::{WatchGroup, WatchItem, WatchlistSnapshot};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    /// 每个测试用独立的临时 app 目录，避免共享数据库文件互相干扰。
    /// 不加 `tempfile` 依赖，用进程 id + 纳秒 + 自增序号保证唯一。
    fn temp_app_dir(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "qd-test-{}-{}-{}-{}",
            tag,
            std::process::id(),
            nanos,
            seq
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 写入一份 1.5.x schema 的数据库(watchlist 无 ticker_enabled / ticker_order，
    /// 且带遗留的全局 sort_order)，用于模拟「用户从旧版本升级上来」的路径。
    fn seed_legacy_db(dir: &Path) {
        let conn = Connection::open(dir.join("quant-desktop.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE watchlist (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                code        TEXT NOT NULL,
                market      TEXT NOT NULL DEFAULT 'CN',
                name        TEXT NOT NULL,
                sort_order  INTEGER DEFAULT 0,
                added_at    TEXT NOT NULL,
                UNIQUE(code, market)
            );
            INSERT INTO watchlist (code, market, name, sort_order, added_at)
            VALUES ('sh600519', 'CN', '贵州茅台', 1, '2026-01-01T00:00:00'),
                   ('sz000001', 'CN', '平安银行', 0, '2026-01-01T00:00:00');",
        )
        .unwrap();
    }

    /// 便捷断言：某只自选当前所属的分组名集合(已排序)。
    fn group_names_of(db: &Database, watch_id: i64) -> Vec<String> {
        let snap = db.get_watchlist_snapshot().unwrap();
        let mut names: Vec<String> = snap
            .groups
            .iter()
            .filter(|g| g.watch_ids.contains(&watch_id))
            .map(|g| g.name.clone())
            .collect();
        names.sort();
        names
    }

    fn watch_id_of(db: &Database, code: &str) -> i64 {
        db.get_watchlist()
            .unwrap()
            .into_iter()
            .find(|w| w.code == code)
            .unwrap_or_else(|| panic!("watchlist should contain {}", code))
            .id
    }

    // ── 迁移 ──

    #[test]
    fn fresh_db_add_watch_joins_default_group() {
        let dir = temp_app_dir("fresh");
        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[gid]).unwrap();

        let items = db.get_watchlist().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(
            group_names_of(&db, items[0].id),
            vec![DEFAULT_GROUP_NAME.to_string()],
            "新增自选应落在默认分组"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn legacy_db_migrates_into_default_group_preserving_order() {
        let dir = temp_app_dir("legacy");
        seed_legacy_db(&dir);

        let db = Database::open(dir.clone()).unwrap();
        let snap = db.get_watchlist_snapshot().unwrap();
        assert_eq!(snap.items.len(), 2, "迁移不应丢失历史自选");
        assert_eq!(snap.groups.len(), 1);
        let g = &snap.groups[0];
        assert_eq!(g.name, DEFAULT_GROUP_NAME);
        assert_eq!(g.watch_ids.len(), 2, "历史自选应全部落进默认分组");

        // 遗留 sort_order 为 平安银行(0) < 贵州茅台(1)，组内顺序必须照搬
        let pingan = watch_id_of(&db, "sz000001");
        let maotai = watch_id_of(&db, "sh600519");
        assert_eq!(
            g.watch_ids,
            vec![pingan, maotai],
            "组内顺序应沿用历史的全局 sort_order"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn legacy_db_with_ticker_columns_remains_readable_and_writable() {
        let dir = temp_app_dir("legacy-ticker-cols");
        {
            let conn = Connection::open(dir.join("quant-desktop.db")).unwrap();
            conn.execute_batch(
                "CREATE TABLE watchlist (
                    id          INTEGER PRIMARY KEY AUTOINCREMENT,
                    code        TEXT NOT NULL,
                    market      TEXT NOT NULL DEFAULT 'CN',
                    name        TEXT NOT NULL,
                    added_at    TEXT NOT NULL,
                    ticker_enabled INTEGER NOT NULL DEFAULT 1,
                    ticker_order INTEGER NOT NULL DEFAULT 0,
                    UNIQUE(code, market)
                );
                INSERT INTO watchlist (code, market, name, added_at, ticker_enabled, ticker_order)
                VALUES ('sh600519', 'CN', '贵州茅台', '2026-01-01T00:00:00', 0, 7);",
            )
            .unwrap();
        }

        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        db.add_watch("sz000001", "CN", "平安银行", &[gid]).unwrap();
        let codes: Vec<String> = db.get_watchlist().unwrap().into_iter().map(|i| i.code).collect();
        assert_eq!(codes, vec!["sh600519", "sz000001"]);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn legacy_positions_keep_manual_stop_without_guessing_entry_date() {
        let dir = temp_app_dir("positions-v5");
        let conn = Connection::open(dir.join("quant-desktop.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE positions (
                code TEXT, market TEXT, cost_price REAL, quantity REAL, stop_loss_pct REAL,
                take_profit_pct REAL, stop_loss_price REAL, updated_at TEXT,
                PRIMARY KEY (code, market)
            );
            INSERT INTO positions VALUES
              ('sh600519', 'CN', 1500, 100, NULL, NULL, 1430, '2026-12-21T15:00:00');",
        )
        .unwrap();
        drop(conn);
        for _ in 0..2 {
            let db = Database::open(dir.clone()).unwrap();
            let positions = db.get_all_positions().unwrap();
            assert_eq!(positions.len(), 1);
            let pos = &positions[0];
            assert_eq!(pos.stop_loss_price, Some(1430.0));
            assert_eq!(pos.entry_date, None);
            assert_eq!(pos.auto_stop_price, None);
            assert!(!pos.partial_tp_done);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn migrations_are_idempotent() {
        let dir = temp_app_dir("idem");
        seed_legacy_db(&dir);

        // 第一次打开触发 ALTER TABLE + 分组灌入
        {
            let _db = Database::open(dir.clone()).unwrap();
        }
        // 第二次打开列与分组均已存在，不应报 duplicate column / 多出一个「自选股」
        let db = Database::open(dir.clone()).unwrap();
        let snap = db.get_watchlist_snapshot().unwrap();
        assert_eq!(snap.groups.len(), 1, "重复启动不应追加默认分组");
        assert_eq!(snap.groups[0].watch_ids.len(), 2);
        assert_eq!(db.get_watchlist().unwrap().len(), 2);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    /// 用户把所有股票移出所有分组后，池表仍有行；此时重启不应把关联灌回来。
    /// 这正是用 `groups_migrated` 设置键而不是「关联表为空」判断的原因。
    #[test]
    fn emptied_memberships_are_not_reseeded_on_restart() {
        let dir = temp_app_dir("reseed");
        let gid = {
            let db = Database::open(dir.clone()).unwrap();
            let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
            db.add_watch("sh600519", "CN", "贵州茅台", &[gid]).unwrap();
            let wid = watch_id_of(&db, "sh600519");
            // 移出唯一分组 => 整只股票被删除
            assert!(db.remove_watch_from_group(gid, wid).unwrap());
            assert!(db.get_watchlist().unwrap().is_empty());
            gid
        };

        let db = Database::open(dir.clone()).unwrap();
        let snap = db.get_watchlist_snapshot().unwrap();
        assert!(snap.items.is_empty(), "重启不应把已清空的自选灌回来");
        assert!(snap.groups[0].watch_ids.is_empty());
        assert_eq!(snap.groups[0].id, gid);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    // ── 多归属 ──

    #[test]
    fn same_stock_can_belong_to_multiple_groups() {
        let dir = temp_app_dir("multi");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sz300750", "CN", "宁德时代", &[g1]).unwrap();
        let wid = watch_id_of(&db, "sz300750");
        db.set_watch_groups(wid, &[g1, g2]).unwrap();

        assert_eq!(
            group_names_of(&db, wid),
            vec!["科技".to_string(), DEFAULT_GROUP_NAME.to_string()]
        );
        assert_eq!(db.get_watchlist().unwrap().len(), 1, "多归属不应产生重复池行");

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn adding_to_another_group_does_not_move_it() {
        let dir = temp_app_dir("nomove");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sz300750", "CN", "宁德时代", &[g1]).unwrap();
        // 再加一次到另一个分组:多归属下应当"两边都在"，而不是搬走
        db.add_watch("sz300750", "CN", "宁德时代", &[g2]).unwrap();

        let wid = watch_id_of(&db, "sz300750");
        assert_eq!(group_names_of(&db, wid).len(), 2);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn adding_twice_to_same_group_keeps_position() {
        let dir = temp_app_dir("dup");
        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        for code in ["sh600519", "sz000001"] {
            db.add_watch(code, "CN", code, &[gid]).unwrap();
        }
        db.move_group_member_down(gid, watch_id_of(&db, "sh600519"))
            .unwrap();
        let before = db.get_watchlist_snapshot().unwrap().groups[0].watch_ids.clone();

        db.add_watch("sh600519", "CN", "贵州茅台", &[gid]).unwrap();
        let after = db.get_watchlist_snapshot().unwrap().groups[0].watch_ids.clone();
        assert_eq!(after, before, "重复加入同一分组不应把它挪到队尾");

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn removing_from_one_group_keeps_it_in_others() {
        let dir = temp_app_dir("partial");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sz300750", "CN", "宁德时代", &[g1]).unwrap();
        let wid = watch_id_of(&db, "sz300750");
        db.set_watch_groups(wid, &[g1, g2]).unwrap();

        let deleted = db.remove_watch_from_group(g2, wid).unwrap();
        assert!(!deleted, "还有其它分组时不应删除股票本体");
        assert_eq!(group_names_of(&db, wid), vec![DEFAULT_GROUP_NAME.to_string()]);
        assert_eq!(db.get_watchlist().unwrap().len(), 1);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn removing_from_last_group_deletes_the_stock() {
        let dir = temp_app_dir("orphan");
        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        db.add_watch("sz300750", "CN", "宁德时代", &[gid]).unwrap();
        let wid = watch_id_of(&db, "sz300750");

        let deleted = db.remove_watch_from_group(gid, wid).unwrap();
        assert!(deleted, "移出最后一个分组时应当连股票本体一起删掉");
        assert!(
            db.get_watchlist().unwrap().is_empty(),
            "不应留下不属于任何分组的孤儿行"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn set_watch_groups_rejects_empty_selection() {
        let dir = temp_app_dir("empty-set");
        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        db.add_watch("sz300750", "CN", "宁德时代", &[gid]).unwrap();
        let wid = watch_id_of(&db, "sz300750");

        assert!(
            db.set_watch_groups(wid, &[]).is_err(),
            "清空全部分组应被拒绝，而不是静默删除股票"
        );
        assert_eq!(db.get_watchlist().unwrap().len(), 1);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn set_watch_groups_removes_membership_not_in_list() {
        let dir = temp_app_dir("overwrite");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sz300750", "CN", "宁德时代", &[g1]).unwrap();
        let wid = watch_id_of(&db, "sz300750");
        db.set_watch_groups(wid, &[g1, g2]).unwrap();

        // 全量覆盖为只剩「科技」
        db.set_watch_groups(wid, &[g2]).unwrap();
        assert_eq!(group_names_of(&db, wid), vec!["科技".to_string()]);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    // ── 分组 CRUD ──

    #[test]
    fn delete_group_moves_only_orphans_to_default() {
        let dir = temp_app_dir("delgroup");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[g2]).unwrap(); // 仅科技
        db.add_watch("sz300750", "CN", "宁德时代", &[g1]).unwrap(); // 自选股 + 科技
        let both = watch_id_of(&db, "sz300750");
        db.set_watch_groups(both, &[g1, g2]).unwrap();

        let rescued = db.delete_watch_group(g2).unwrap();
        assert_eq!(rescued, 1, "只有仅在该分组的那只应被救回");
        assert_eq!(
            group_names_of(&db, watch_id_of(&db, "sh600519")),
            vec![DEFAULT_GROUP_NAME.to_string()],
            "孤儿应并入默认分组"
        );
        assert_eq!(
            group_names_of(&db, both),
            vec![DEFAULT_GROUP_NAME.to_string()],
            "本来就在默认分组的股票不应被重复塞进去"
        );
        assert_eq!(db.get_watchlist().unwrap().len(), 2, "删分组不应删掉自选");

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn cannot_delete_the_last_group() {
        let dir = temp_app_dir("lastgroup");
        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        assert!(db.delete_watch_group(gid).is_err());
        assert_eq!(db.get_watchlist_snapshot().unwrap().groups.len(), 1);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn group_name_is_validated() {
        let dir = temp_app_dir("names");
        let db = Database::open(dir.clone()).unwrap();
        assert!(db.add_watch_group("  ").is_err(), "空名应被拒绝");
        assert!(
            db.add_watch_group(&"长".repeat(GROUP_NAME_MAX_LEN + 1)).is_err(),
            "超长名应被拒绝"
        );
        let g = db.add_watch_group(" 科技 ").unwrap();
        assert_eq!(g.name, "科技", "名称应去除首尾空白");

        assert!(
            db.add_watch_group("银行").is_ok(),
            "同名不同分组是允许的"
        );
        assert!(
            db.rename_watch_group(g.id, "银行").is_err(),
            "重命名撞上已有分组名应被拒绝"
        );
        assert!(db.rename_watch_group(g.id, "银行 ").is_err());
        assert!(
            db.rename_watch_group(g.id, "科技2").is_ok(),
            "重命名成自己以外的名字应成功"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn group_member_reorder_is_scoped_to_the_group() {
        let dir = temp_app_dir("scope");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[g1]).unwrap();
        db.add_watch("sz000001", "CN", "平安银行", &[g1]).unwrap();
        db.add_watch("sz300750", "CN", "宁德时代", &[g2]).unwrap();
        let third = watch_id_of(&db, "sz300750");

        // 置顶第三个分组里的股票，不应扰动 g1 的组内顺序
        let g1_before = db.get_watchlist_snapshot().unwrap().groups[0].watch_ids.clone();
        db.move_group_member_top(g1, third).unwrap();
        let snap = db.get_watchlist_snapshot().unwrap();
        assert_eq!(
            snap.groups[0].watch_ids, g1_before,
            "操作别组的股票不应改动本组顺序"
        );
        assert_eq!(
            snap.groups.iter().find(|g| g.id == g2).unwrap().watch_ids,
            vec![third],
            "该股票本就不在 g1，操作应是 no-op"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn group_member_move_up_down_and_top() {
        let dir = temp_app_dir("sort");
        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        for code in ["a", "b", "c"] {
            db.add_watch(code, "CN", code, &[gid]).unwrap();
        }
        let (a, b, c) = (
            watch_id_of(&db, "a"),
            watch_id_of(&db, "b"),
            watch_id_of(&db, "c"),
        );
        let order = |db: &Database| db.get_watchlist_snapshot().unwrap().groups[0].watch_ids.clone();
        assert_eq!(order(&db), vec![a, b, c]);

        db.move_group_member_up(gid, a).unwrap();
        assert_eq!(order(&db), vec![a, b, c], "队首上移应是 no-op");

        db.move_group_member_up(gid, b).unwrap();
        assert_eq!(order(&db), vec![b, a, c]);

        db.move_group_member_down(gid, c).unwrap();
        assert_eq!(order(&db), vec![b, a, c], "队尾下移应是 no-op");

        db.move_group_member_top(gid, c).unwrap();
        assert_eq!(order(&db), vec![c, b, a]);

        db.reorder_group_members(gid, &[a, b, c]).unwrap();
        assert_eq!(order(&db), vec![a, b, c]);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn groups_can_be_reordered() {
        let dir = temp_app_dir("gorder");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        let g3 = db.add_watch_group("银行").unwrap().id;

        db.reorder_watch_groups(&[g3, g1, g2]).unwrap();
        let ids: Vec<i64> = db
            .get_watchlist_snapshot()
            .unwrap()
            .groups
            .iter()
            .map(|g| g.id)
            .collect();
        assert_eq!(ids, vec![g3, g1, g2]);
        assert_eq!(
            db.get_watchlist_snapshot().unwrap().default_group_id,
            g3,
            "默认分组 = 展示顺序最靠前的那个，排序后应随之改变"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    /// 不存在的分组 id 必须被挡住：SQLite 默认不启用外键约束，照单写进去就会留下
    /// 一条指向虚空分组的关联 —— 那只股票在池子里、却不在任何分组里，界面上没有
    /// 任何入口能再看到或删掉它。
    #[test]
    fn add_watch_falls_back_to_default_when_group_is_missing() {
        let dir = temp_app_dir("badgroup");
        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[9999]).unwrap();

        let wid = watch_id_of(&db, "sh600519");
        assert_eq!(
            group_names_of(&db, wid),
            vec![DEFAULT_GROUP_NAME.to_string()],
            "分组不存在时应落到默认分组，而不是留下隐形股票"
        );
        let snap = db.get_watchlist_snapshot().unwrap();
        assert_eq!(snap.groups[0].id, gid);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    /// 添加对话框可以一次勾多个分组：一次入库要同时写进每条关联，
    /// 且重复/陈旧的 id 不能变成第二条关联或第二只股票。
    #[test]
    fn add_watch_can_join_multiple_groups_at_once() {
        let dir = temp_app_dir("multi-group-add");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;

        db.add_watch("sz300750", "CN", "宁德时代", &[g1, g2, g2, 9999]).unwrap();

        let wid = watch_id_of(&db, "sz300750");
        assert_eq!(
            group_names_of(&db, wid),
            vec!["科技".to_string(), DEFAULT_GROUP_NAME.to_string()],
            "勾选的每个有效分组都应有归属"
        );
        assert_eq!(db.get_watchlist().unwrap().len(), 1, "多分组归属不应在池里留下重复行");

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn set_watch_groups_drops_unknown_group_ids() {
        let dir = temp_app_dir("stale-groups");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sz300750", "CN", "宁德时代", &[g2]).unwrap();
        let wid = watch_id_of(&db, "sz300750");
        assert_eq!(group_names_of(&db, wid), vec!["科技".to_string()]);

        // 模拟「菜单打开期间分组被删」：提交里混进一个已不存在的 id
        db.set_watch_groups(wid, &[g1, 9999]).unwrap();
        assert_eq!(
            group_names_of(&db, wid),
            vec![DEFAULT_GROUP_NAME.to_string()],
            "陈旧 id 应被剔除，剩下的有效分组照常生效"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn set_watch_groups_rejects_all_unknown_ids() {
        let dir = temp_app_dir("all-stale");
        let db = Database::open(dir.clone()).unwrap();
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        db.add_watch("sz300750", "CN", "宁德时代", &[gid]).unwrap();
        let wid = watch_id_of(&db, "sz300750");

        assert!(
            db.set_watch_groups(wid, &[9999, 8888]).is_err(),
            "剔除后一个不剩应按空集合拒绝，而不是把股票变成隐形行"
        );
        assert_eq!(group_names_of(&db, wid), vec![DEFAULT_GROUP_NAME.to_string()]);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn remove_watch_from_foreign_group_is_noop() {
        let dir = temp_app_dir("foreign");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sz300750", "CN", "宁德时代", &[g1]).unwrap();
        let wid = watch_id_of(&db, "sz300750");

        // 它不在 g2 里，从 g2 移除应当是空操作，且**不能**把它当孤儿删掉
        let deleted = db.remove_watch_from_group(g2, wid).unwrap();
        assert!(!deleted, "不在该分组时不应触发孤儿删除");
        assert_eq!(db.get_watchlist().unwrap().len(), 1);
        assert_eq!(group_names_of(&db, wid), vec![DEFAULT_GROUP_NAME.to_string()]);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn delete_group_without_orphans_rescues_nothing() {
        let dir = temp_app_dir("no-orphan");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sz300750", "CN", "宁德时代", &[g1]).unwrap();
        let wid = watch_id_of(&db, "sz300750");
        db.set_watch_groups(wid, &[g1, g2]).unwrap();

        let rescued = db.delete_watch_group(g2).unwrap();
        assert_eq!(rescued, 0, "股票还在默认分组里，不该被当成孤儿再塞一次");
        assert_eq!(group_names_of(&db, wid), vec![DEFAULT_GROUP_NAME.to_string()]);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn rename_group_to_its_own_name_is_allowed() {
        let dir = temp_app_dir("self-rename");
        let db = Database::open(dir.clone()).unwrap();
        let g = db.add_watch_group("科技").unwrap();
        assert!(
            db.rename_watch_group(g.id, "科技").is_ok(),
            "重命名成自己当前的名字应允许（否则前端失焦提交会莫名报错）"
        );
        assert_eq!(db.get_watchlist_snapshot().unwrap().groups[1].name, "科技");

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn remove_watch_clears_all_memberships() {        let dir = temp_app_dir("purge");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sz300750", "CN", "宁德时代", &[g1]).unwrap();
        let wid = watch_id_of(&db, "sz300750");
        db.set_watch_groups(wid, &[g1, g2]).unwrap();

        db.remove_watch("sz300750", "CN").unwrap();
        let snap = db.get_watchlist_snapshot().unwrap();
        assert!(snap.items.is_empty());
        assert!(
            snap.groups.iter().all(|g| g.watch_ids.is_empty()),
            "彻底删除应清掉全部关联，不留悬空 watch_id"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn default_index_codes_match_datasource() {
        // 两处字面量必须同步:db 的默认设置是 JSON 字符串，datasource 的是 &[&str]。
        // 用测试而不是 const 引用，是因为 JSON 字面量没法在 const 上下文里拼出来。
        let parsed: Vec<String> = serde_json::from_str(DEFAULT_INDEX_CODES_JSON)
            .expect("默认指数列表应是合法 JSON 数组");
        let expected: Vec<String> = crate::datasource::DEFAULT_INDEX_CODES
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(parsed, expected);

        for code in &parsed {
            assert!(
                crate::datasource::INDEX_CODES.split(',').any(|c| c == code),
                "默认勾选的 {} 必须存在于指数候选池中",
                code
            );
        }
    }

    /// `DEFAULT_SETTINGS` 的键名是**前后端之间的线格式**：前端
    /// `stores/settings.ts` / `utils/prefs.ts` 按这些字符串取值。
    ///
    /// 改动常量的**值**（例如把 `sector_top_n` 改成 `sector_topN`）不会影响 Rust
    /// 编译，前端也不会报错 —— `parseCount` 读不到就退回默认值，症状是「设置页改得
    /// 动，看盘界面不生效」。这里把线格式钉死。
    #[test]
    fn default_settings_keys_are_pinned() {
        let keys: Vec<&str> = Database::DEFAULT_SETTINGS
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            vec![
                "active_datasource",
                "theme",
                "ticker_visible",
                "auto_launch",
                "silent_start",
                "index_codes",
                "market_overview_visible",
                "sector_top_n",
                "ticker_transparent",
                "ticker_plate_opacity",
                "ticker_click_wakes",
                "ticker_items_per_page",
                "ticker_chart_mode",
                "ticker_chart_style",
                "ticker_keep_in_screen",
                "ticker_hotkey",
                "ticker_show_indices",
                "ticker_show_overview",
                "ticker_hover_detail",
                "ticker_hover_detail_dual",
                "ticker_show_turnover_delta",
                "ticker_nearby_ma_mode",
                "ticker_nearby_ma_threshold",
                "ticker_signal_mode",
                "ticker_signal_alert_mode",
                "ticker_sort_mode",
                "ticker_group_mode",
                "ticker_width_mode",
                "watchlist_columns",
                "watchlist_default_sort",
                "color_scheme",
                "minute_show_nearby_ma",
                "minute_show_compare_avg5",
                "chart_compare_market_mode",
                "chart_overlay_market",
                "boss_key",
            ]
        );
    }

    #[test]
    fn default_settings_invariants_and_wire_formats() {
        let mut seen = std::collections::HashSet::new();
        for (k, _) in Database::DEFAULT_SETTINGS {
            assert!(seen.insert(*k), "默认设置里 {} 出现了两次，后者会覆盖前者", k);
        }
        // 内部缺键触发键严禁进默认值表
        for omitted in [keys::GROUPS_MIGRATED, keys::TICKER_PLATE_MODE] {
            assert!(
                !Database::DEFAULT_SETTINGS.iter().any(|(k, _)| *k == omitted),
                "把 {} 写进默认值会破坏缺键触发/回退语义",
                omitted
            );
        }
        let default_of = |key: SettingKey| {
            Database::DEFAULT_SETTINGS
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| *v)
                .unwrap_or_else(|| panic!("{} 不在默认值表里", key))
        };
        for key in [
            keys::SILENT_START,
            keys::MARKET_OVERVIEW_VISIBLE,
            keys::TICKER_VISIBLE,
            keys::TICKER_TRANSPARENT,
            keys::TICKER_CLICK_WAKES,
            keys::TICKER_KEEP_IN_SCREEN,
            keys::TICKER_SHOW_INDICES,
            keys::TICKER_SHOW_OVERVIEW,
            keys::TICKER_HOVER_DETAIL,
            keys::TICKER_HOVER_DETAIL_DUAL,
            keys::TICKER_SHOW_TURNOVER_DELTA,
            keys::MINUTE_SHOW_NEARBY_MA,
            keys::MINUTE_SHOW_COMPARE_AVG5,
            keys::CHART_OVERLAY_MARKET,
        ] {
            let v = default_of(key);
            assert!(v == "0" || v == "1", "{} 的默认值 {:?} 应为 \"0\" 或 \"1\"", key, v);
        }
        for key in [
            keys::SECTOR_TOP_N,
            keys::TICKER_ITEMS_PER_PAGE,
            keys::TICKER_PLATE_OPACITY,
            keys::TICKER_NEARBY_MA_THRESHOLD,
        ] {
            let v = default_of(key);
            assert!(v.parse::<u32>().is_ok(), "{} 的默认值 {:?} 应是正整数", key, v);
        }
        for (key, expected) in [
            (keys::TICKER_PLATE_OPACITY, "60"),
            (keys::TICKER_CHART_MODE, "off"),
            (keys::TICKER_SORT_MODE, "default"),
            (keys::TICKER_GROUP_MODE, "stage"),
            (keys::TICKER_WIDTH_MODE, "comfort"),
            (keys::TICKER_CHART_STYLE, "axis"),
            (keys::SILENT_START, "1"),
        ] {
            assert_eq!(default_of(key), expected, "{} 默认值不匹配", key);
        }
    }

    #[test]
    fn default_watchlist_columns_exclude_ticker_toggle() {        let parsed: Vec<String> = serde_json::from_str(DEFAULT_WATCHLIST_COLUMNS_JSON)
            .expect("默认列应是合法 JSON 数组");
        assert!(
            !parsed.iter().any(|c| c == "ticker_enabled"),
            "行情条播报开关已收归设置页，不应再是表格列"
        );
        assert!(
            !parsed.iter().any(|c| c == "strength_radar"),
            "波段强弱提示已合并进统一 signal 列，不应再单独作为默认列"
        );
        assert!(parsed.contains(&"signal".to_string()));
        assert!(parsed.contains(&"code".to_string()));
        assert!(parsed.contains(&"name".to_string()));
    }

    #[test]
    fn strategy_tables_roundtrip_and_idempotent() {
        let dir = temp_app_dir("strategy-tables");
        let db = Database::open(dir.clone()).unwrap();

        // daily_kline_cache
        let bars = vec![
            crate::domain::KLineData {
                date: "2026-01-02".to_string(),
                open: 10.0,
                high: 10.5,
                low: 9.8,
                close: 10.2,
                volume: 120_000,
                turnover: 1_224_000.0,
            },
            crate::domain::KLineData {
                date: "2026-01-03".to_string(),
                open: 10.2,
                high: 10.8,
                low: 10.1,
                close: 10.6,
                volume: 150_000,
                turnover: 1_590_000.0,
            },
        ];
        db.upsert_daily_klines("sh600519", "CN", &bars).unwrap();
        let loaded_bars = db.get_daily_klines("sh600519", "CN").unwrap();
        assert_eq!(loaded_bars.len(), 2);
        assert_eq!(loaded_bars[1].date, "2026-01-03");

        // positions
        let pos = quant_core::strategy::StockPosition {
            code: "sh600519".to_string(),
            market: "CN".to_string(),
            cost_price: 1450.5,
            quantity: Some(100.0),
            stop_loss_pct: Some(5.0),
            take_profit_pct: Some(15.0),
            stop_loss_price: Some(1388.0),
            entry_date: Some("2025-12-01".into()),
            auto_stop_price: Some(1400.0),
            partial_tp_done: true,
            updated_at: "2026-01-03T10:00:00".to_string(),
        };
        db.upsert_position(&pos).unwrap();
        let all_pos = db.get_all_positions().unwrap();
        assert_eq!(all_pos.len(), 1);
        assert!((all_pos[0].cost_price - 1450.5).abs() < 1e-6);
        assert_eq!(all_pos[0], pos);
        db.delete_position("sh600519", "CN").unwrap();
        assert!(db.get_all_positions().unwrap().is_empty());

        // v14_user_state roundtrip
        let mut v14 = quant_core::strategy::V14UserState::default();
        v14.config.total_capital = 250_000.0;
        v14.updated_at = "2026-12-25T15:30:00".to_string();
        db.save_v14_user_state(&v14).unwrap();
        let loaded_v14 = db.get_v14_user_state().unwrap();
        assert!((loaded_v14.config.total_capital - 250_000.0).abs() < 1e-6);

        // 默认 ticker_signal_mode 为 active，ticker_signal_alert_mode 为 strong
        assert_eq!(
            db.get_setting(keys::TICKER_SIGNAL_MODE).unwrap().as_deref(),
            Some("active")
        );
        assert_eq!(
            db.get_setting(keys::TICKER_SIGNAL_ALERT_MODE).unwrap().as_deref(),
            Some("strong")
        );

        // 重复打开幂等
        drop(db);
        let db2 = Database::open(dir.clone()).unwrap();
        assert_eq!(db2.get_daily_klines("sh600519", "CN").unwrap().len(), 2);
        drop(db2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn wal_read_after_write_batch_freshness_and_trim() {
        let dir = temp_app_dir("wal-rw-batch");
        let db = Database::open(dir.clone()).unwrap();

        // 1. Verify WAL mode is active
        let mode: String = db
            .with_connection(|c| c.query_row("PRAGMA journal_mode", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");

        // 2. Settings write -> immediate read on read_conn
        db.set_setting(keys::THEME, "dark").unwrap();
        assert_eq!(db.get_setting(keys::THEME).unwrap().as_deref(), Some("dark"));
        // init_defaults_conn must not overwrite existing user values
        db.with_connection(|c| Database::init_defaults_conn(c)).unwrap();
        assert_eq!(db.get_setting(keys::THEME).unwrap().as_deref(), Some("dark"));

        // 3. Watchlist write -> atomic snapshot on read_conn
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("测试组").unwrap().id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[g1, g2]).unwrap();
        let snap = db.get_watchlist_snapshot().unwrap();
        assert_eq!(snap.items.len(), 1);
        assert_eq!(snap.groups.len(), 2);
        assert_eq!(snap.groups[0].watch_ids.len(), 1);
        assert_eq!(snap.groups[1].watch_ids.len(), 1);

        // 4. Daily klines > 850 bars trim + batch + freshness queries
        let base_date = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let bars_880: Vec<crate::domain::KLineData> = (0..880)
            .map(|i| {
                let d = base_date + chrono::Duration::days(i);
                let p = 10.0 + i as f64 * 0.1;
                crate::domain::KLineData {
                    date: d.format("%Y-%m-%d").to_string(),
                    open: p,
                    high: p + 0.5,
                    low: p - 0.5,
                    close: p + 0.1,
                    volume: 1000 + i as u64,
                    turnover: p * 1000.0,
                }
            })
            .collect();
        db.upsert_daily_klines("sh600519", "CN", &bars_880).unwrap();
        let expected_first = bars_880[30].date.clone();
        let expected_last = bars_880[879].date.clone();

        let small_bars = &bars_880[870..];
        db.upsert_daily_klines("sz000001", "CN", small_bars).unwrap();
        db.upsert_daily_klines("BK0475", "IND", small_bars).unwrap();

        let loaded = db.get_daily_klines("sh600519", "CN").unwrap();
        assert_eq!(loaded.len(), 850, "应仅保留最新 850 根日 K");
        assert_eq!(loaded.first().unwrap().date, expected_first);
        assert_eq!(loaded.last().unwrap().date, expected_last);

        let all = db.get_all_daily_klines().unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all.get("CN:sh600519").unwrap().len(), 850);
        assert_eq!(all.get("CN:sz000001").unwrap().len(), 10);
        assert_eq!(all.get("IND:BK0475").unwrap().len(), 10);
        assert_eq!(
            all.get("CN:sh600519").unwrap().first().unwrap().date,
            expected_first
        );

        let freshness = db.get_daily_kline_freshness().unwrap();
        assert_eq!(
            freshness.get("CN:sh600519"),
            Some(&(850usize, expected_last.clone()))
        );
        assert_eq!(
            freshness.get("CN:sz000001"),
            Some(&(10usize, expected_last.clone()))
        );
        assert_eq!(
            freshness.get("IND:BK0475"),
            Some(&(10usize, expected_last.clone()))
        );

        assert_eq!(
            db.get_daily_kline_freshness_one("sh600519", "CN").unwrap(),
            (850usize, Some(expected_last))
        );
        assert_eq!(
            db.get_daily_kline_freshness_one("sh699999", "CN").unwrap(),
            (0usize, None)
        );

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn wal_concurrent_writer_and_reader_succeed_without_busy() {
        use std::sync::Arc;
        use std::thread;

        let dir = temp_app_dir("wal-concurrent");
        let db = Arc::new(Database::open(dir.clone()).unwrap());
        let gid = db.get_watchlist_snapshot().unwrap().default_group_id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[gid]).unwrap();

        let quotes: Vec<crate::domain::Quote> = (0..50)
            .map(|i| crate::domain::Quote {
                code: format!("sh{:06}", 600000 + i),
                market: "CN".to_string(),
                name: format!("股{}", i),
                price: 10.0 + i as f64 * 0.2,
                change: 0.1,
                change_pct: 1.0,
                open: 10.0,
                high: 10.5,
                low: 9.9,
                volume: 100_000,
                turnover: 1_000_000.0,
                turnover_rate: Some(1.5),
                timestamp: 1_765_000_000,
            })
            .collect();

        let db_w = Arc::clone(&db);
        let q_w = quotes.clone();
        let writer = thread::spawn(move || {
            for i in 0..40 {
                db_w.cache_quotes(&q_w).unwrap();
                let val = if i % 2 == 0 { "dark" } else { "light" };
                db_w.set_setting(keys::THEME, val).unwrap();
            }
        });

        let db_r = Arc::clone(&db);
        let reader = thread::spawn(move || {
            for _ in 0..80 {
                let snap = db_r.get_watchlist_snapshot().unwrap();
                assert_eq!(snap.items.len(), 1);
                let theme = db_r.get_setting(keys::THEME).unwrap();
                assert!(theme.is_some());
                let _ = db_r.get_cached_quotes().unwrap();
            }
        });

        writer.join().expect("writer should finish without error");
        reader.join().expect("reader should finish without error");

        assert_eq!(db.get_cached_quotes().unwrap().len(), 50);

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stock_industry_cache_roundtrip_and_expiry() {
        let dir = temp_app_dir("industry-cache");
        let db = Database::open(dir.clone()).unwrap();

        let entries = vec![
            (
                "sh600519".to_string(),
                "CN".to_string(),
                "BK1277".to_string(),
                "白酒".to_string(),
            ),
            (
                "sz300750".to_string(),
                "CN".to_string(),
                "BK1033".to_string(),
                "电池".to_string(),
            ),
        ];
        db.upsert_stock_industry_batch(&entries).unwrap();

        let loaded = db.get_stock_industry_map(86_400).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(
            loaded.get("CN:sh600519"),
            Some(&("BK1277".to_string(), "白酒".to_string()))
        );
        assert_eq!(
            loaded.get("CN:sz300750"),
            Some(&("BK1033".to_string(), "电池".to_string()))
        );

        // Mark sh600519 stale (2 days old) and verify max_age_secs=86400 filters it out
        let two_days_ago = chrono::Utc::now().timestamp() - 2 * 86_400;
        db.with_connection(|conn| {
            conn.execute(
                "UPDATE stock_industry_cache SET updated_at = ?1 WHERE code = 'sh600519' AND market = 'CN'",
                params![two_days_ago],
            )?;
            Ok(())
        })
        .unwrap();

        let filtered = db.get_stock_industry_map(86_400).unwrap();
        assert_eq!(filtered.len(), 1);
        assert!(!filtered.contains_key("CN:sh600519"));
        assert!(filtered.contains_key("CN:sz300750"));

        // Overwrite with fresh value restores visibility
        db.upsert_stock_industry_batch(&[(
            "sh600519".to_string(),
            "CN".to_string(),
            "BK1277".to_string(),
            "白酒".to_string(),
        )])
        .unwrap();
        assert_eq!(db.get_stock_industry_map(86_400).unwrap().len(), 2);

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn group_watch_ids(db: &Database, gid: i64) -> Vec<i64> {
        db.get_watchlist_snapshot()
            .unwrap()
            .groups
            .into_iter()
            .find(|g| g.id == gid)
            .unwrap_or_else(|| panic!("group {} should exist", gid))
            .watch_ids
    }

    // ── 批量分组 ──

    #[test]
    fn batch_move_preserves_unrelated_groups_and_existing_target_order() {
        let dir = temp_app_dir("batch-move");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        let g3 = db.add_watch_group("长线").unwrap().id;

        db.add_watch("sh600519", "CN", "贵州茅台", &[g1, g3]).unwrap();
        db.add_watch("sz000001", "CN", "平安银行", &[g2]).unwrap();
        db.add_watch("sz300750", "CN", "宁德时代", &[g1, g2]).unwrap();
        let maotai = watch_id_of(&db, "sh600519");
        let pingan = watch_id_of(&db, "sz000001");
        let catl = watch_id_of(&db, "sz300750");

        // 宁德时代已在科技组，且排在平安银行后面；移动时不得把它挪到队尾之外的新位置
        // —— IGNORE 必须保住它原来的 sort_order。
        assert_eq!(group_watch_ids(&db, g2), vec![pingan, catl]);

        let res = db
            .batch_update_watch_groups(&[maotai, catl], BatchGroupAction::Move, Some(g1), &[g2])
            .unwrap();
        assert_eq!(res.affected, 2);
        assert_eq!(res.unchanged, 0);

        assert_eq!(
            group_names_of(&db, maotai),
            vec!["科技".to_string(), "长线".to_string()],
            "移动只离开来源分组，其它归属必须保留"
        );
        assert_eq!(group_names_of(&db, catl), vec!["科技".to_string()]);
        assert_eq!(
            group_watch_ids(&db, g2),
            vec![pingan, catl, maotai],
            "已在目标分组的股票应保持原有组内顺序"
        );
        assert!(!group_watch_ids(&db, g1).contains(&maotai));
        assert!(!group_watch_ids(&db, g1).contains(&catl));

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn batch_move_onto_same_group_is_noop() {
        let dir = temp_app_dir("batch-move-same");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[g1]).unwrap();
        db.add_watch("sz000001", "CN", "平安银行", &[g1]).unwrap();
        let ids = vec![watch_id_of(&db, "sh600519"), watch_id_of(&db, "sz000001")];

        let res = db
            .batch_update_watch_groups(&ids, BatchGroupAction::Move, Some(g1), &[g1])
            .unwrap();
        assert_eq!(res.affected, 0);
        assert_eq!(res.unchanged, 2);
        assert_eq!(group_watch_ids(&db, g1), ids);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn batch_add_joins_groups_without_leaving_origin() {
        let dir = temp_app_dir("batch-add");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        let g3 = db.add_watch_group("长线").unwrap().id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[g1]).unwrap();
        db.add_watch("sz000001", "CN", "平安银行", &[g1, g2]).unwrap();
        let maotai = watch_id_of(&db, "sh600519");
        let pingan = watch_id_of(&db, "sz000001");

        let res = db
            .batch_update_watch_groups(&[maotai, pingan], BatchGroupAction::Add, None, &[g2, g3])
            .unwrap();
        assert_eq!(res.affected, 2, "茅台新进两组，平安新进长线，都应算 affected");
        assert_eq!(res.unchanged, 0);

        assert_eq!(
            group_names_of(&db, maotai),
            vec!["科技".to_string(), "自选股".to_string(), "长线".to_string()]
        );
        assert_eq!(
            group_names_of(&db, pingan),
            vec!["科技".to_string(), "自选股".to_string(), "长线".to_string()]
        );

        let again = db
            .batch_update_watch_groups(&[maotai, pingan], BatchGroupAction::Add, None, &[g2, g3])
            .unwrap();
        assert_eq!(again.affected, 0);
        assert_eq!(again.unchanged, 2, "已经在目标分组里应计 unchanged");

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn batch_set_overwrites_memberships_and_rejects_empty_targets() {
        let dir = temp_app_dir("batch-set");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        let g3 = db.add_watch_group("长线").unwrap().id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[g1, g2]).unwrap();
        db.add_watch("sz000001", "CN", "平安银行", &[g1]).unwrap();
        let maotai = watch_id_of(&db, "sh600519");
        let pingan = watch_id_of(&db, "sz000001");

        let res = db
            .batch_update_watch_groups(&[maotai, pingan], BatchGroupAction::Set, None, &[g2, g3])
            .unwrap();
        assert_eq!(res.affected, 2);
        assert_eq!(group_names_of(&db, maotai), vec!["科技".to_string(), "长线".to_string()]);
        assert_eq!(group_names_of(&db, pingan), vec!["科技".to_string(), "长线".to_string()]);

        assert!(
            db.batch_update_watch_groups(&[maotai], BatchGroupAction::Set, None, &[])
                .is_err(),
            "空目标集合应被拒绝"
        );
        assert!(
            db.batch_update_watch_groups(&[maotai], BatchGroupAction::Set, None, &[9999, 8888])
                .is_err(),
            "全部失效的目标分组应被拒绝"
        );
        assert_eq!(
            group_names_of(&db, maotai),
            vec!["科技".to_string(), "长线".to_string()],
            "被拒绝的 set 不得改动现有归属"
        );

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn batch_remove_from_group_protects_only_group_stocks() {
        let dir = temp_app_dir("batch-rm-grp");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[g1, g2]).unwrap();
        db.add_watch("sz000001", "CN", "平安银行", &[g1]).unwrap();
        db.add_watch("sz300750", "CN", "宁德时代", &[g2]).unwrap();
        let maotai = watch_id_of(&db, "sh600519");
        let pingan = watch_id_of(&db, "sz000001");
        let catl = watch_id_of(&db, "sz300750");

        let res = db
            .batch_update_watch_groups(
                &[maotai, pingan, catl],
                BatchGroupAction::RemoveFromGroup,
                Some(g1),
                &[],
            )
            .unwrap();
        assert_eq!(res.affected, 1, "只有多归属的茅台应被移出默认分组");
        assert_eq!(res.skipped_only_group, 1, "仅属于默认分组的平安应被保护");
        assert_eq!(res.unchanged, 1, "宁德时代本来就不在默认分组");

        assert_eq!(group_names_of(&db, maotai), vec!["科技".to_string()]);
        assert_eq!(group_names_of(&db, pingan), vec![DEFAULT_GROUP_NAME.to_string()]);
        assert_eq!(db.get_watchlist().unwrap().len(), 3, "保护路径不得删掉股票");

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }

    #[test]
    fn batch_remove_watches_clears_memberships_and_ignores_unknown_ids() {
        let dir = temp_app_dir("batch-rm-watch");
        let db = Database::open(dir.clone()).unwrap();
        let g1 = db.get_watchlist_snapshot().unwrap().default_group_id;
        let g2 = db.add_watch_group("科技").unwrap().id;
        db.add_watch("sh600519", "CN", "贵州茅台", &[g1, g2]).unwrap();
        db.add_watch("sz000001", "CN", "平安银行", &[g1]).unwrap();
        let maotai = watch_id_of(&db, "sh600519");
        let pingan = watch_id_of(&db, "sz000001");

        let deleted = db
            .batch_remove_watches(&[maotai, maotai, 9999, pingan])
            .unwrap();
        assert_eq!(deleted, 2);
        assert!(db.get_watchlist().unwrap().is_empty());
        let snap = db.get_watchlist_snapshot().unwrap();
        assert!(snap.groups.iter().all(|g| g.watch_ids.is_empty()));

        assert_eq!(db.batch_remove_watches(&[]).unwrap(), 0);
        assert_eq!(db.batch_remove_watches(&[12345]).unwrap(), 0);

        drop(db);
        std::fs::remove_dir_all(&dir).expect("临时测试目录应可清理");
    }
}
