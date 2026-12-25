use tauri::Manager;
use tauri::State;
use std::sync::Arc;
use crate::db::Database;

/// 恢复并聚焦主窗口(行情条点击、托盘菜单)。
///
/// 与托盘菜单的两处入口共用 `crate::show_main_window` —— 关键是其中
/// `unminimize()` 那一步： `show()` 单独用对最小化的窗口无效，漏掉的话
/// 症状是「点了没反应」，而另一处照旧正常，改动时看不出来。
#[tauri::command]
pub fn show_main_window(app: tauri::AppHandle) -> Result<(), String> {
    crate::show_main_window(&app).map_err(|e| {
        log::warn!("[window] show_main_window failed: {}", e);
        e
    })
}

/// 显示/隐藏行情条窗口(设置页「显示行情条」开关)。
///
/// 实现与托盘菜单的「显示/隐藏行情条」共用 `crate::set_ticker_visible` ——
/// 显示时要补的 always_on_top / skip_taskbar / WS_EX_TOOLWINDOW / 位置还原
/// 几步一旦各写一份，迟早会漏掉一处，而漏掉的症状(窗口跑进任务栏、或出现在
/// 屏幕外)在改动另一处时看不出来。
#[tauri::command]
pub fn set_ticker_visible(
    app: tauri::AppHandle,
    db: State<'_, Arc<Database>>,
    visible: bool,
) -> Result<(), String> {
    crate::set_ticker_visible(&app, &db, visible).map_err(|e| {
        log::warn!("[window] set_ticker_visible({}) failed: {}", visible, e);
        e
    })
}

/// 按内容高度调整行情条窗口，并把尺寸钉成不可缩放。
///
/// 前端 `useTickerWindowHeight` 量到内容高度后调这里，而不是直接用
/// `setSize`：钉 min/max 提示的三步（清 → 改 → 钉回）必须和改尺寸**原子地**
/// 成一组，中间被 WM 的手势插一步就可能把尺寸锁死在旧值上。实现单点在
/// `crate::set_ticker_size`，与启动/显示路径共用一份。
#[tauri::command]
pub fn set_ticker_size(
    app: tauri::AppHandle,
    db: State<'_, Arc<Database>>,
    height: u32,
    width_mode: Option<String>,
) -> Result<(), String> {
    let window = app
        .get_webview_window("ticker")
        .ok_or_else(|| "Ticker window not found".to_string())?;
    let width = width_mode
        .as_deref()
        .map(|m| crate::window_bounds::ticker_width_for_mode(Some(m)))
        .unwrap_or_else(|| crate::window_bounds::ticker_width_for_db(&db));
    crate::set_ticker_size(
        &window,
        width,
        height.clamp(24, crate::window_bounds::TICKER_HEIGHT_MAX),
    );
    Ok(())
}

/// 同步窗口标题栏的主题（设置页与状态栏的主题开关）。
///
/// 与启动时那次调用共用 `crate::set_app_theme`：要做的判断完全一样，而各写一份的话
/// 漏掉的那处症状是「启动时标题栏是对的、切换主题后不跟」，正好不容易被发现。
#[tauri::command]
pub fn set_window_theme(app: tauri::AppHandle, theme: String) -> Result<(), String> {
    crate::set_app_theme(&app, &theme).map_err(|e| {
        log::warn!("[window] set_window_theme({}) failed: {}", theme, e);
        e
    })
}

/// 显示/更新行情条悬停详情浮窗。
///
/// **必须是 `async` 命令**：Windows 上在同步 `#[tauri::command]` 里调
/// `WebviewWindowBuilder::build()` 会与主线程消息循环自锁（主线程等建窗
/// 完成、建窗又派发回主线程执行），不仅浮窗出不来，整条同步 IPC 都会卡死。
#[tauri::command]
pub async fn show_ticker_detail(
    app: tauri::AppHandle,
    target: crate::TickerDetailTarget,
) -> Result<(), String> {
    crate::show_ticker_detail(&app, target).await.map_err(|e| {
        log::warn!("[window] show_ticker_detail failed: {}", e);
        e
    })
}

/// 悬浮详情窗单/双图切换时按新尺寸重设大小并相对行情条重新定位。
#[tauri::command]
pub fn resize_ticker_detail(app: tauri::AppHandle, dual: bool, expanded: bool) -> Result<(), String> {
    crate::resize_ticker_detail(&app, dual, expanded).map_err(|e| {
        log::warn!("[window] resize_ticker_detail({}) failed: {}", dual, e);
        e
    })
}

/// 同步悬浮详情窗钉住状态。
#[tauri::command]
pub fn set_ticker_detail_pinned(app: tauri::AppHandle, pinned: bool) {
    crate::set_ticker_detail_pinned(&app, pinned);
}

/// 延时隐藏悬浮详情窗（供指针跨出行情条/浮窗时留出移入间隙）。
#[tauri::command]
pub fn schedule_hide_ticker_detail(app: tauri::AppHandle, delay_ms: u64) {
    crate::schedule_hide_ticker_detail(&app, delay_ms);
}

/// 取消尚未触发的延时隐藏（指针进入浮窗时调用）。
#[tauri::command]
pub fn cancel_hide_ticker_detail(app: tauri::AppHandle) {
    crate::cancel_hide_ticker_detail(&app);
}

/// 立即隐藏悬浮详情窗。
#[tauri::command]
pub fn hide_ticker_detail_now(app: tauri::AppHandle) {
    crate::hide_ticker_detail_now(&app);
}

/// 浮窗首次挂载后主动拉取当前目标与可见状态，消除懒创建时的事件竞态。
#[tauri::command]
pub fn get_ticker_detail_target(
    state: State<'_, Arc<crate::TickerDetailState>>,
) -> (Option<crate::TickerDetailTarget>, bool) {
    let target = state
        .target
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let visible = state.visible.load(std::sync::atomic::Ordering::SeqCst);
    (target, visible)
}

#[derive(Clone, serde::Serialize)]
struct OpenStrategyPayload {
    code: String,
    market: String,
}

/// 唤出主窗口并直达「波段策略」工作台中的指定标的（供行情条悬停浮窗一键查看回测详情）。
#[tauri::command]
pub fn open_strategy_in_main(
    app: tauri::AppHandle,
    code: String,
    market: String,
) -> Result<(), String> {
    crate::hide_ticker_detail_now(&app);
    crate::show_main_window(&app).map_err(|e| {
        log::warn!("[window] open_strategy_in_main show_main_window failed: {}", e);
        e
    })?;
    crate::events::emit_or_warn(&app, "open-strategy", OpenStrategyPayload { code, market });
    Ok(())
}

/// 唤出主窗口并直达主界面的个股详情抽屉（供行情条悬停浮窗「主窗」按钮一键跳转）。
#[tauri::command]
pub fn open_stock_detail_in_main(
    app: tauri::AppHandle,
    code: String,
    market: String,
) -> Result<(), String> {
    crate::hide_ticker_detail_now(&app);
    crate::show_main_window(&app).map_err(|e| {
        log::warn!("[window] open_stock_detail_in_main show_main_window failed: {}", e);
        e
    })?;
    crate::events::emit_or_warn(&app, "open-stock-detail", OpenStrategyPayload { code, market });
    Ok(())
}

#[derive(Clone, serde::Serialize)]
struct OpenPositionPayload {
    code: String,
    market: String,
    name: String,
}

/// 唤出主窗口并打开「持仓成本」编辑框。
///
/// 不走行情条悬浮图表：那扇窗跟悬停绑定，鼠标一离开或浮窗还没标成可见，
/// 编辑框就会被清掉。主窗口的编辑框不参与这套显隐。
#[tauri::command]
pub fn open_position_in_main(
    app: tauri::AppHandle,
    code: String,
    market: String,
    name: String,
) -> Result<(), String> {
    crate::hide_ticker_detail_now(&app);
    crate::show_main_window(&app).map_err(|e| {
        log::warn!("[window] open_position_in_main show_main_window failed: {}", e);
        e
    })?;
    crate::events::emit_or_warn(
        &app,
        "open-position-editor",
        OpenPositionPayload { code, market, name },
    );
    Ok(())
}

/// 行情条是 `WS_EX_TOOLWINDOW`，自己往往不是前台窗口。
/// 这种情况下 `TrackPopupMenu` 能画出菜单，但点选会直接关掉、不返回命令。
/// 把行情条所在线程接到当前前台线程上再 `SetForegroundWindow`，并保持到菜单关闭。
#[cfg(target_os = "windows")]
struct TickerForegroundAttach {
    window_thread: u32,
    foreground_thread: u32,
}

#[cfg(target_os = "windows")]
impl TickerForegroundAttach {
    fn acquire(window: &tauri::WebviewWindow) -> Option<Self> {
        use std::ffi::c_void;
        type HWND = *mut c_void;
        type DWORD = u32;
        extern "system" {
            fn GetForegroundWindow() -> HWND;
            fn GetWindowThreadProcessId(hwnd: HWND, process_id: *mut DWORD) -> DWORD;
            fn AttachThreadInput(id_attach: DWORD, id_attach_to: DWORD, attach: i32) -> i32;
            fn SetForegroundWindow(hwnd: HWND) -> i32;
        }
        let raw = window.hwnd().ok()?;
        let hwnd = raw.0 as HWND;
        unsafe {
            let foreground = GetForegroundWindow();
            let foreground_thread = GetWindowThreadProcessId(foreground, std::ptr::null_mut());
            let window_thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
            if foreground_thread == 0 || window_thread == 0 {
                let _ = SetForegroundWindow(hwnd);
                return None;
            }
            let attached = foreground_thread != window_thread
                && AttachThreadInput(window_thread, foreground_thread, 1) != 0;
            let _ = SetForegroundWindow(hwnd);
            attached.then_some(Self {
                window_thread,
                foreground_thread,
            })
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for TickerForegroundAttach {
    fn drop(&mut self) {
        extern "system" {
            fn AttachThreadInput(id_attach: u32, id_attach_to: u32, attach: i32) -> i32;
        }
        unsafe {
            let _ = AttachThreadInput(self.window_thread, self.foreground_thread, 0);
        }
    }
}

/// 在行情条上弹出原生操作系统右键菜单（不依赖 webview 视口尺寸，220px 窄条也不会裁切）。
#[tauri::command]
pub fn show_ticker_context_menu(
    app: tauri::AppHandle,
    ctx_state: State<'_, Arc<crate::TickerContextState>>,
    target: crate::TickerContextTarget,
) -> Result<(), String> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder};

    crate::hide_ticker_detail_now(&app);

    let window = app
        .get_webview_window("ticker")
        .ok_or_else(|| "Ticker window not found".to_string())?;

    let mut builder = MenuBuilder::new(&app);

    if target.supports_position {
        let pos_label = if target.has_position {
            "编辑持仓成本..."
        } else {
            "设置持仓成本..."
        };
        let pos_item = MenuItemBuilder::with_id("ticker_ctx_position", pos_label)
            .build(&app)
            .map_err(|e| e.to_string())?;
        builder = builder.item(&pos_item);

        if target.has_position {
            let clear_item = MenuItemBuilder::with_id("ticker_ctx_clear_position", "清除持仓")
                .build(&app)
                .map_err(|e| e.to_string())?;
            builder = builder.item(&clear_item);
        }
        builder = builder.separator();
    }

    let detail_item = MenuItemBuilder::with_id("ticker_ctx_detail", "打开图表浮窗")
        .build(&app)
        .map_err(|e| e.to_string())?;
    builder = builder.item(&detail_item);

    if target.is_eligible_a_share {
        let strategy_item =
            MenuItemBuilder::with_id("ticker_ctx_strategy", "在主界面查看策略详情")
                .build(&app)
                .map_err(|e| e.to_string())?;
        builder = builder.item(&strategy_item);
    }

    let main_detail_item = MenuItemBuilder::with_id("ticker_ctx_main_detail", "在主界面查看详情")
        .build(&app)
        .map_err(|e| e.to_string())?;
    builder = builder.item(&main_detail_item);

    if target.can_move_top || target.can_remove_from_group {
        builder = builder.separator();
        if target.can_move_top {
            let top_item = MenuItemBuilder::with_id("ticker_ctx_move_top", "置顶到本组顶部")
                .build(&app)
                .map_err(|e| e.to_string())?;
            builder = builder.item(&top_item);
        }
        if target.can_remove_from_group {
            let remove_label = if target.is_only_group {
                "从自选删除"
            } else {
                "从本组移除"
            };
            let remove_item = MenuItemBuilder::with_id("ticker_ctx_remove_group", remove_label)
                .build(&app)
                .map_err(|e| e.to_string())?;
            builder = builder.item(&remove_item);
        }
    }

    let menu = builder.build().map_err(|e| e.to_string())?;
    {
        let mut guard = ctx_state.target.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(target);
    }

    #[cfg(target_os = "windows")]
    let _foreground = TickerForegroundAttach::acquire(&window);
    let _ = window.set_focus();

    window.popup_menu(&menu).map_err(|e| {
        log::warn!("[window] show_ticker_context_menu failed: {}", e);
        e.to_string()
    })
}

/// 行情条排序菜单的一项。文案与 `src/utils/tickerSort.ts` 的 `TICKER_SORT_LABELS` 对齐。
struct TickerSortMenuDef {
    id: &'static str,
    mode: &'static str,
    label: &'static str,
    separator_before: bool,
    gate: TickerSortGate,
}

#[derive(Clone, Copy)]
enum TickerSortGate {
    Always,
    Volume,
    Ma,
}

const VOLUME_SORT_HINT: &str = "（需在设置中开启增缩量）";
const MA_SORT_HINT: &str = "（需在设置中开启均线警示）";

/// 默认顺序 | 涨跌幅 | 量比 | 均线。分隔线画在后三组的第一项前面。
const TICKER_SORT_MENU_DEFS: &[TickerSortMenuDef] = &[
    TickerSortMenuDef {
        id: "ticker_sort_default",
        mode: "default",
        label: "默认顺序",
        separator_before: false,
        gate: TickerSortGate::Always,
    },
    TickerSortMenuDef {
        id: "ticker_sort_change_desc",
        mode: "change_desc",
        label: "涨幅从高到低",
        separator_before: true,
        gate: TickerSortGate::Always,
    },
    TickerSortMenuDef {
        id: "ticker_sort_change_asc",
        mode: "change_asc",
        label: "跌幅从高到低",
        separator_before: false,
        gate: TickerSortGate::Always,
    },
    TickerSortMenuDef {
        id: "ticker_sort_volume_desc",
        mode: "volume_desc",
        label: "放量优先",
        separator_before: true,
        gate: TickerSortGate::Volume,
    },
    TickerSortMenuDef {
        id: "ticker_sort_volume_asc",
        mode: "volume_asc",
        label: "缩量优先",
        separator_before: false,
        gate: TickerSortGate::Volume,
    },
    TickerSortMenuDef {
        id: "ticker_sort_ma_desc",
        mode: "ma_desc",
        label: "均线从高到低",
        separator_before: true,
        gate: TickerSortGate::Ma,
    },
    TickerSortMenuDef {
        id: "ticker_sort_ma_asc",
        mode: "ma_asc",
        label: "均线从低到高",
        separator_before: false,
        gate: TickerSortGate::Ma,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TickerSortMenuItem {
    pub id: &'static str,
    pub mode: &'static str,
    pub label: String,
    pub enabled: bool,
    pub checked: bool,
    pub separator_before: bool,
}

pub(crate) fn ticker_sort_menu_items(
    current: &str,
    ma_available: bool,
    volume_available: bool,
) -> Vec<TickerSortMenuItem> {
    TICKER_SORT_MENU_DEFS
        .iter()
        .map(|def| {
            let enabled = match def.gate {
                TickerSortGate::Always => true,
                TickerSortGate::Volume => volume_available,
                TickerSortGate::Ma => ma_available,
            };
            let label = if enabled {
                def.label.to_string()
            } else {
                let hint = match def.gate {
                    TickerSortGate::Volume => VOLUME_SORT_HINT,
                    TickerSortGate::Ma => MA_SORT_HINT,
                    TickerSortGate::Always => "",
                };
                format!("{}{}", def.label, hint)
            };
            TickerSortMenuItem {
                id: def.id,
                mode: def.mode,
                label,
                enabled,
                checked: def.mode == current,
                separator_before: def.separator_before,
            }
        })
        .collect()
}

/// 菜单 id → 排序模式。不是排序菜单的 id 返回 `None`，避免把右键菜单或托盘 id 写进设置。
pub(crate) fn ticker_sort_mode_from_menu_id(menu_id: &str) -> Option<&'static str> {
    TICKER_SORT_MENU_DEFS
        .iter()
        .find(|def| def.id == menu_id)
        .map(|def| def.mode)
}

/// 在行情条上弹出排序方式的原生菜单。
///
/// 行情条窗口高度按内容钉死，HTML 下拉会被裁掉，所以和右键菜单走同一条 `popup_menu`。
/// 依赖的显示开关关着时对应项置灰，不为了排序额外拉数据。
#[tauri::command]
pub fn show_ticker_sort_menu(
    app: tauri::AppHandle,
    current: String,
    ma_available: bool,
    volume_available: bool,
) -> Result<(), String> {
    use tauri::menu::{CheckMenuItemBuilder, MenuBuilder};

    crate::hide_ticker_detail_now(&app);

    let window = app
        .get_webview_window("ticker")
        .ok_or_else(|| "Ticker window not found".to_string())?;

    let specs = ticker_sort_menu_items(&current, ma_available, volume_available);
    let mut built = Vec::with_capacity(specs.len());
    for spec in &specs {
        // `CheckMenuItemBuilder::with_id` 默认就是勾上的，必须显式写 checked。
        let item = CheckMenuItemBuilder::with_id(spec.id, &spec.label)
            .enabled(spec.enabled)
            .checked(spec.checked)
            .build(&app)
            .map_err(|e| e.to_string())?;
        built.push(item);
    }

    let mut builder = MenuBuilder::new(&app);
    for (spec, item) in specs.iter().zip(built.iter()) {
        if spec.separator_before {
            builder = builder.separator();
        }
        builder = builder.item(item);
    }
    let menu = builder.build().map_err(|e| e.to_string())?;

    #[cfg(target_os = "windows")]
    let _foreground = TickerForegroundAttach::acquire(&window);
    let _ = window.set_focus();

    window.popup_menu(&menu).map_err(|e| {
        log::warn!("[window] show_ticker_sort_menu failed: {}", e);
        e.to_string()
    })
}

#[cfg(test)]
mod ticker_sort_menu_tests {
    use super::{ticker_sort_menu_items, ticker_sort_mode_from_menu_id};

    #[test]
    fn menu_lists_modes_with_group_separators() {
        let items = ticker_sort_menu_items("default", true, true);
        let ids: Vec<_> = items.iter().map(|item| item.id).collect();
        assert_eq!(
            ids,
            vec![
                "ticker_sort_default",
                "ticker_sort_change_desc",
                "ticker_sort_change_asc",
                "ticker_sort_volume_desc",
                "ticker_sort_volume_asc",
                "ticker_sort_ma_desc",
                "ticker_sort_ma_asc",
            ]
        );
        let labels: Vec<_> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "默认顺序",
                "涨幅从高到低",
                "跌幅从高到低",
                "放量优先",
                "缩量优先",
                "均线从高到低",
                "均线从低到高",
            ]
        );
        let seps: Vec<_> = items.iter().map(|item| item.separator_before).collect();
        assert_eq!(seps, vec![false, true, false, true, false, true, false]);
        assert!(items.iter().all(|item| item.enabled));
        assert_eq!(
            items
                .iter()
                .filter(|item| item.checked)
                .map(|item| item.mode)
                .collect::<Vec<_>>(),
            vec!["default"]
        );
    }

    #[test]
    fn unavailable_modes_are_disabled_checked_and_hinted() {
        let items = ticker_sort_menu_items("volume_asc", false, false);
        let volume_desc = items.iter().find(|item| item.mode == "volume_desc").unwrap();
        let volume_asc = items.iter().find(|item| item.mode == "volume_asc").unwrap();
        let ma_desc = items.iter().find(|item| item.mode == "ma_desc").unwrap();
        let ma_asc = items.iter().find(|item| item.mode == "ma_asc").unwrap();
        let change = items.iter().find(|item| item.mode == "change_desc").unwrap();

        assert!(!volume_desc.enabled);
        assert!(!volume_desc.checked);
        assert_eq!(volume_desc.label, "放量优先（需在设置中开启增缩量）");
        assert!(!volume_asc.enabled);
        assert!(volume_asc.checked);
        assert_eq!(volume_asc.label, "缩量优先（需在设置中开启增缩量）");
        assert!(!ma_desc.enabled);
        assert!(!ma_desc.checked);
        assert_eq!(ma_desc.label, "均线从高到低（需在设置中开启均线警示）");
        assert!(!ma_asc.enabled);
        assert_eq!(ma_asc.label, "均线从低到高（需在设置中开启均线警示）");
        assert!(change.enabled);
        assert_eq!(change.label, "涨幅从高到低");
    }

    #[test]
    fn unknown_current_checks_nothing_and_foreign_ids_are_ignored() {
        let items = ticker_sort_menu_items("bogus", true, true);
        assert!(items.iter().all(|item| !item.checked));
        assert_eq!(ticker_sort_mode_from_menu_id("ticker_sort_ma_desc"), Some("ma_desc"));
        assert_eq!(ticker_sort_mode_from_menu_id("ticker_sort_ma"), None);
        assert_eq!(
            ticker_sort_mode_from_menu_id("ticker_sort_volume_desc"),
            Some("volume_desc")
        );
        assert_eq!(ticker_sort_mode_from_menu_id("ticker_ctx_move_top"), None);
        assert_eq!(ticker_sort_mode_from_menu_id("ticker_sort_bogus"), None);
        assert_eq!(ticker_sort_mode_from_menu_id("show"), None);
    }
}
