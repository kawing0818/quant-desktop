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

/// 唤出主窗口并直达 V14 策略工作区（供行情条行动提示条与悬停浮窗快捷跳转）。
#[tauri::command]
pub fn open_strategy_in_main(
    app: tauri::AppHandle,
    code: Option<String>,
    market: Option<String>,
) -> Result<(), String> {
    crate::hide_ticker_detail_now(&app);
    crate::show_main_window(&app).map_err(|e| {
        log::warn!("[window] open_strategy_in_main show_main_window failed: {}", e);
        e
    })?;
    crate::events::emit_or_warn(
        &app,
        "open-strategy",
        OpenStrategyPayload {
            code: code.unwrap_or_default(),
            market: market.unwrap_or_else(|| "CN".to_string()),
        },
    );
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
            MenuItemBuilder::with_id("ticker_ctx_strategy", "打开 V14 策略驾驶舱")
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
