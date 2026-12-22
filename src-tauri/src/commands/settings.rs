use tauri::State;
use tauri::Manager;
use std::collections::HashMap;
use std::sync::Arc;
use crate::db::Database;
use crate::datasource::DataSourceManager;
use crate::PortableMode;

#[tauri::command]
pub fn get_settings(db: State<'_, Arc<Database>>) -> Result<HashMap<String, String>, String> {
    let pairs = db.get_all_settings().map_err(|e| {
        log::warn!("[settings] get_settings failed: {}", e);
        e.to_string()
    })?;
    Ok(pairs.into_iter().collect())
}

#[tauri::command]
pub fn set_setting(
    app: tauri::AppHandle,
    db: State<'_, Arc<Database>>,
    key: String,
    value: String,
) -> Result<(), String> {
    db.set_setting(&key, &value).map_err(|e| {
        // 只记键名不记值：值是 JSON 串，落进日志既冗长又可能被用户当成配置泄露。
        log::warn!("[settings] set_setting('{}') failed: {}", key, e);
        e.to_string()
    })?;

    // Win32 拖拽钩子跑在原生回调里、读不到库，需要把开关镜像过去。
    crate::window_bounds::on_setting_changed(&key, &value);

    // 重新打开「限制在屏幕内」时立刻把停在屏幕外的行情条拉回来 —— 否则开关
    // 看起来没生效，要等用户下一次拖动或重新显示行情条。
    if key == crate::db::keys::TICKER_KEEP_IN_SCREEN && value != "0" {
        if let Some(window) = app.get_webview_window("ticker") {
            crate::window_bounds::clamp_and_save(&window, &db);
        }
    }
    if key == crate::db::keys::STRATEGY_PREFERENCE {
        crate::strategy::notify_preference_changed(&app, &value);
    } else if key == crate::db::keys::CHART_COMPARE_MARKET_MODE {
        crate::strategy::notify_market_mode_changed(&app, &value);
    }
    Ok(())
}

/// 设置老板键（设置页 → 通用）。空串表示取消。
///
/// 没有走 `set_setting`：改热键不只是写一行库 —— 还要把旧键注销、新键注册
/// 上去，而注册会失败（组合键已被别的程序占着），用户需要看到这个失败。
///
/// 顺序是「先注册、成功了再落库」，两条失败路径都**回滚到旧键**：
/// - 注册失败：`hotkey::apply` 内部是先注销全部再注册，新键注册不上时旧键
///   已经没了 —— 不回滚的话，用户试着换一个已被占用的键，代价是连原来能用
///   的那个也一起丢掉。
/// - 落库失败（DB 锁 / IO）：此时 OS 里已经在响应新键，而库与界面显示的都
///   还是旧键 —— 不回滚的话两边会分家到下次重启。
enum HotkeySlot {
    BossKey,
    TickerHotkey,
}

fn update_hotkey(
    app: &tauri::AppHandle,
    db: &Database,
    slot: HotkeySlot,
    accelerator: &str,
) -> Result<(), String> {
    let boss_prev = db
        .get_setting(crate::db::keys::BOSS_KEY)
        .ok()
        .flatten()
        .unwrap_or_default();
    let ticker_prev = db
        .get_setting(crate::db::keys::TICKER_HOTKEY)
        .ok()
        .flatten()
        .unwrap_or_default();

    let (key, label, conflict_msg, next_boss, next_ticker) = match slot {
        HotkeySlot::BossKey => (
            crate::db::keys::BOSS_KEY,
            "boss key",
            "该快捷键已被行情条快捷键占用",
            accelerator,
            ticker_prev.as_str(),
        ),
        HotkeySlot::TickerHotkey => (
            crate::db::keys::TICKER_HOTKEY,
            "ticker hotkey",
            "该快捷键已被老板键占用",
            boss_prev.as_str(),
            accelerator,
        ),
    };

    if let Err(e) = crate::hotkey::sync(app, next_boss, next_ticker, conflict_msg) {
        log::warn!("[hotkey] failed to apply {} '{}': {}", label, accelerator, e);
        rollback_hotkeys(app, &boss_prev, &ticker_prev);
        return Err(e);
    }

    if let Err(e) = db.set_setting(key, accelerator) {
        log::warn!("[hotkey] failed to persist {}: {}", label, e);
        rollback_hotkeys(app, &boss_prev, &ticker_prev);
        return Err(e.to_string());
    }

    if accelerator.trim().is_empty() {
        log::info!("[hotkey] {} cleared", label);
    } else {
        log::info!("[hotkey] {} set: {}", label, accelerator);
    }
    Ok(())
}

#[tauri::command]
pub fn set_boss_key(
    app: tauri::AppHandle,
    db: State<'_, Arc<Database>>,
    accelerator: String,
) -> Result<(), String> {
    update_hotkey(&app, &db, HotkeySlot::BossKey, &accelerator)
}

/// 设置行情条显隐快捷键（设置页 → 行情条）。空串表示取消。
///
/// 与 `set_boss_key` 同样的「冲突校验 → 注册 → 落库 → 失败双键回滚」语义。
#[tauri::command]
pub fn set_ticker_hotkey(
    app: tauri::AppHandle,
    db: State<'_, Arc<Database>>,
    accelerator: String,
) -> Result<(), String> {
    update_hotkey(&app, &db, HotkeySlot::TickerHotkey, &accelerator)
}

/// 把 OS 侧的全部热键还原成库里记的那一组（失败路径共用）。
/// 回滚本身失败只能记日志 —— 此时 OS 与库已经分家，但命令会带着原始错误
/// 返回，设置页会显示失败，用户改一次键就会重试。
fn rollback_hotkeys(app: &tauri::AppHandle, boss_key: &str, ticker_hotkey: &str) {
    if let Err(rollback) = crate::hotkey::sync(app, boss_key, ticker_hotkey, "快捷键冲突") {
        log::warn!("[hotkey] Failed to restore previous hotkeys: {}", rollback);
    }
}

#[tauri::command]
pub fn switch_datasource(
    manager: State<'_, Arc<DataSourceManager>>,
    db: State<'_, Arc<Database>>,
    name: String,
) -> Result<(), String> {
    // Persist to DB first so a restart doesn't revert to the old source.
    // 键名取自 db::keys —— 这里和 lib.rs 的启动恢复是同一个键的两端，
    // 任一处拼错都会表现为"切换了数据源但重启后变回去"。
    db.set_setting(crate::db::keys::ACTIVE_DATASOURCE, &name)
        .map_err(|e| {
            log::warn!("[settings] failed to persist datasource '{}': {}", name, e);
            e.to_string()
        })?;
    manager.set_active(&name)
}

#[tauri::command]
pub fn list_datasources(manager: State<'_, Arc<DataSourceManager>>) -> Vec<(String, String)> {
    manager
        .list_sources()
        .into_iter()
        .map(|(id, name)| (id.to_string(), name.to_string()))
        .collect()
}

/// 指数候选池 (代码, 中文名)，供设置页列出可勾选的指数。
///
/// 名字在后端写死一份的原因见 `datasource::INDEX_POOL_NAMES` 的注释 ——
/// 前端再抄一份字面量迟早会与候选池漂移。
#[tauri::command]
pub fn list_index_pool() -> Vec<(String, String)> {
    crate::datasource::INDEX_POOL_NAMES
        .iter()
        .map(|(code, name)| (code.to_string(), name.to_string()))
        .collect()
}

/// Query whether the app is running in portable mode (portable.dat next to exe).
#[tauri::command]
pub fn get_portable_mode(portable: State<'_, PortableMode>) -> bool {
    portable.0
}

/// Whether this is a Microsoft Store build. Store builds disable the built-in
/// updater (the Store distributes updates itself); the frontend uses this to
/// choose *which* update UI to show, not whether to show one — the About page
/// swaps the in-app check button for a Store link, and only the status bar
/// hides its button outright.
#[tauri::command]
pub fn is_store_build() -> bool {
    cfg!(feature = "store")
}
