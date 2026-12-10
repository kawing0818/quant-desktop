//! 全局快捷键。
//!
//! 目前有两个：
//! - 老板键（`boss_key`）：按下即隐藏主窗口（只藏不切，不碰行情条）。
//! - 行情条快捷键（`ticker_hotkey`）：按下切换行情条显示/隐藏。
//!
//! 注册放在 Rust 侧而不是用配套的 JS 插件：全局快捷键要在主窗口已经隐藏、
//! 整个应用没有任何焦点的时候仍然响应，而那正是 webview 里的 JS 拿不到执行
//! 时机的情形。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::db::{keys, Database};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HotkeyAction {
    BossKey,
    ToggleTicker,
}

static REGISTERED: OnceLock<Mutex<HashMap<u32, HotkeyAction>>> = OnceLock::new();

fn registry() -> &'static Mutex<HashMap<u32, HotkeyAction>> {
    REGISTERED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn parse_shortcut(accelerator: &str) -> Result<Option<Shortcut>, String> {
    let trimmed = accelerator.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    // Shortcut 的字符串语法是 '+'-分隔的修饰键 + 主键（见 global-hotkey 的
    // parse_hotkey）："Ctrl+Shift+KeyH"、"Alt+F4"、"F5" 都认，主键必须写在最后。
    // 具体的词表在 src/utils/hotkey.ts 里有一份，录制端与解析端必须对齐。
    Shortcut::try_from(trimmed)
        .map(Some)
        .map_err(|_| format!("无法识别的快捷键：{}", trimmed))
}

/// 校验两个热键是否撞成同一个按键（按 `Shortcut::id()` 比较，忽略空格/大小写差异）。
pub(crate) fn check_conflict(
    boss_key: &str,
    ticker_hotkey: &str,
    conflict_message: &str,
) -> Result<(Option<Shortcut>, Option<Shortcut>), String> {
    let boss = parse_shortcut(boss_key)?;
    let ticker = parse_shortcut(ticker_hotkey)?;
    if let (Some(b), Some(t)) = (boss, ticker) {
        if b.id() == t.id() {
            return Err(conflict_message.to_string());
        }
    }
    Ok((boss, ticker))
}

/// 按给定的两个配置值同步全部全局快捷键（空串 = 不设）。
///
/// **先全部注销、再统一注册**：改键时若只加不减，旧键会继续响应，而设置页上
/// 已经看不到它了 —— 用户既关不掉也查不到那个全局热键。两键同时重注也避免
/// 改一个键时把另一个键误删。
pub fn sync(
    app: &AppHandle,
    boss_key: &str,
    ticker_hotkey: &str,
    conflict_message: &str,
) -> Result<(), String> {
    let (boss, ticker) = check_conflict(boss_key, ticker_hotkey, conflict_message)?;

    let shortcuts = app.global_shortcut();
    shortcuts.unregister_all().map_err(|e| e.to_string())?;

    let mut next_map = HashMap::new();
    if let Some(sc) = boss {
        shortcuts
            .register(sc)
            .map_err(|e| format!("注册快捷键失败（可能已被其他程序占用）：{}", e))?;
        next_map.insert(sc.id(), HotkeyAction::BossKey);
    }
    if let Some(sc) = ticker {
        shortcuts
            .register(sc)
            .map_err(|e| format!("注册快捷键失败（可能已被其他程序占用）：{}", e))?;
        next_map.insert(sc.id(), HotkeyAction::ToggleTicker);
    }

    let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    *guard = next_map;
    Ok(())
}

/// 启动时按库里存的值注册一次。
///
/// 两键独立注册：其中一个组合键被别的程序占着时只记 warning，不影响另一个
/// 键生效，也不拦住应用启动。
pub fn register_from_db(app: &AppHandle) {
    let db = app.state::<Arc<Database>>();
    let boss_raw = match db.get_setting(keys::BOSS_KEY) {
        Ok(Some(v)) => v,
        Ok(None) => String::new(),
        Err(e) => {
            log::warn!("Failed to read {}: {}", keys::BOSS_KEY, e);
            String::new()
        }
    };
    let ticker_raw = match db.get_setting(keys::TICKER_HOTKEY) {
        Ok(Some(v)) => v,
        Ok(None) => String::new(),
        Err(e) => {
            log::warn!("Failed to read {}: {}", keys::TICKER_HOTKEY, e);
            String::new()
        }
    };

    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();
    let mut map = HashMap::new();

    if let Ok(Some(sc)) = parse_shortcut(&boss_raw) {
        match shortcuts.register(sc) {
            Ok(()) => {
                map.insert(sc.id(), HotkeyAction::BossKey);
                log::info!("[hotkey] Boss key registered: {}", boss_raw.trim());
            }
            Err(e) => log::warn!("[hotkey] Failed to register boss key '{}': {}", boss_raw, e),
        }
    } else if !boss_raw.trim().is_empty() {
        log::warn!("[hotkey] Invalid boss key in db: '{}'", boss_raw);
    }

    if let Ok(Some(sc)) = parse_shortcut(&ticker_raw) {
        if map.contains_key(&sc.id()) {
            log::warn!(
                "[hotkey] Ticker hotkey '{}' conflicts with boss key — skipping",
                ticker_raw
            );
        } else {
            match shortcuts.register(sc) {
                Ok(()) => {
                    map.insert(sc.id(), HotkeyAction::ToggleTicker);
                    log::info!("[hotkey] Ticker hotkey registered: {}", ticker_raw.trim());
                }
                Err(e) => log::warn!(
                    "[hotkey] Failed to register ticker hotkey '{}': {}",
                    ticker_raw,
                    e
                ),
            }
        }
    } else if !ticker_raw.trim().is_empty() {
        log::warn!("[hotkey] Invalid ticker hotkey in db: '{}'", ticker_raw);
    }

    let mut guard = registry().lock().unwrap_or_else(|e| e.into_inner());
    *guard = map;
}

/// 老板键的动作：藏起主窗口，不碰行情条。
///
/// 只藏不切 —— 恢复走托盘图标或点一下行情条。做成来回切的键，在「人真的站在
/// 身后」的那一刻就有被按亮的风险，而那一秒正是这个键唯一存在的理由。
/// 行情条也不动：这是一次临时躲避，不是把配置改掉（`ticker_visible` 不参与）。
pub fn hide_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if let Err(e) = window.hide() {
        log::warn!("[hotkey] Failed to hide main window: {}", e);
    }
}

/// 切换行情条显隐（全局快捷键与托盘菜单共用）。
pub fn toggle_ticker_window(app: &AppHandle) {
    let db = app.state::<Arc<Database>>();
    let was_visible = app
        .get_webview_window("ticker")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if let Err(e) = crate::set_ticker_visible(app, &db, !was_visible) {
        log::warn!("[hotkey] Failed to toggle ticker window: {}", e);
    }
}

/// 构造插件。handler 收所有已注册的热键，按 `Shortcut::id()` 路由到对应动作。
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            // 只认按下：按下和释放各触发一次的话，按住不放会重复执行。
            if event.state != ShortcutState::Pressed {
                return;
            }
            let action = {
                let guard = registry().lock().unwrap_or_else(|e| e.into_inner());
                guard.get(&shortcut.id()).copied()
            };
            match action {
                Some(HotkeyAction::BossKey) => hide_main_window(app),
                Some(HotkeyAction::ToggleTicker) => toggle_ticker_window(app),
                None => {}
            }
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_empty_and_distinct_hotkeys() {
        let (b, t) = check_conflict("", "", "conflict").unwrap();
        assert!(b.is_none());
        assert!(t.is_none());

        let (b, t) = check_conflict("Ctrl+Shift+KeyH", "Ctrl+Shift+KeyT", "conflict").unwrap();
        assert!(b.is_some());
        assert!(t.is_some());
        assert_ne!(b.unwrap().id(), t.unwrap().id());
    }

    #[test]
    fn rejects_identical_hotkeys_as_conflict() {
        let err = check_conflict("Alt+KeyT", "Alt+KeyT", "该快捷键已被老板键占用").unwrap_err();
        assert_eq!(err, "该快捷键已被老板键占用");
    }

    #[test]
    fn rejects_unparseable_accelerator() {
        assert!(check_conflict("NotARealKey", "", "conflict").is_err());
        assert!(check_conflict("", "NotARealKey", "conflict").is_err());
    }
}
