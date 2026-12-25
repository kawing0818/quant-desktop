pub use quant_core::domain;
pub mod db;
pub use quant_core::datasource;
pub mod cache;
pub mod commands;
/// Linux 启动后端（Wayland → XWayland），见模块内说明。
#[cfg(target_os = "linux")]
mod linux_backend;
pub mod hotkey;
pub mod import;
pub mod events;
pub mod logging;
pub mod sync;
pub mod strategy;
mod window_bounds;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use simplelog::{CombinedLogger, WriteLogger, TermLogger, TerminalMode, ColorChoice};
use tauri::{
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager,
};
use db::{keys, Database};
use datasource::DataSourceManager;
use cache::QuoteCache;

/// Windows-only utility: add WS_EX_TOOLWINDOW to a window's extended style.
/// This permanently hides the window from the taskbar (survives Explorer
/// restarts), unlike the COM-based ITaskbarList::DeleteTab approach used by
/// Tauri's `set_skip_taskbar`.
#[cfg(target_os = "windows")]
mod windows_util {
    use std::ffi::c_void;
    type HWND = *mut c_void;

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x80;
    /// tao 在建窗时给所有顶层窗口（Parent::None）都置了这个位
    /// （`WindowFlags::ON_TASKBAR`），`skip_taskbar` 只删任务栏标签、
    /// 不清它。留着它会与 TOOLWINDOW 冲突，所以下面一并清掉。
    const WS_EX_APPWINDOW: isize = 0x40000;

    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    extern "system" {
        fn GetCursorPos(lpPoint: *mut POINT) -> i32;
        fn GetWindowRect(hwnd: HWND, lpRect: *mut RECT) -> i32;
        fn GetWindowLongPtrW(hwnd: HWND, nIndex: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: HWND, nIndex: i32, dwNewLong: isize) -> isize;
        fn SetWindowPos(
            hwnd: HWND,
            hwndInsertAfter: HWND,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            uFlags: u32,
        ) -> i32;
    }

    /// Check whether the physical OS mouse cursor currently lies inside `hwnd`
    /// (expanded by `margin` pixels to bridge thin transparent borders).
    pub unsafe fn cursor_in_window(hwnd: isize, margin: i32) -> bool {
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        if GetCursorPos(&mut pt) == 0 || GetWindowRect(hwnd as HWND, &mut rc) == 0 {
            return false;
        }
        pt.x >= rc.left - margin
            && pt.x <= rc.right + margin
            && pt.y >= rc.top - margin
            && pt.y <= rc.bottom + margin
    }

    /// Set WS_EX_TOOLWINDOW (and clear WS_EX_APPWINDOW) on a window identified
    /// by its raw HWND. Idempotent — skips if the style is already right.
    pub unsafe fn set_tool_window(hwnd: isize) {
        let hwnd_ptr = hwnd as HWND;
        let ex_style = GetWindowLongPtrW(hwnd_ptr, GWL_EXSTYLE);
        if ex_style == 0 {
            log::warn!("[ticker] GetWindowLongPtrW returned 0 — skipping WS_EX_TOOLWINDOW");
            return;
        }
        let desired = (ex_style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
        if ex_style == desired {
            return; // already applied
        }
        SetWindowLongPtrW(hwnd_ptr, GWL_EXSTYLE, desired);
        SetWindowPos(
            hwnd_ptr,
            std::ptr::null_mut(),
            0, 0, 0, 0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        log::info!("[ticker] WS_EX_TOOLWINDOW applied — permanently hidden from taskbar");
    }
}

/// Apply WS_EX_TOOLWINDOW to a Tauri window so it stays hidden from the
/// Windows taskbar even after Explorer restarts.  No-op on non-Windows.
///
/// **必须在 `show()`/`hide()`/`set_always_on_top()` 等改变窗口标志的调用之后
/// 执行**：tao 的 `WindowFlags::apply_diff` 会用自己那份 flag 集合重写整个
/// `GWL_EXSTYLE`，既抹掉这里加的 WS_EX_TOOLWINDOW，又把建窗时的
/// WS_EX_APPWINDOW 写回来。启动路径曾经把本函数放在 `show()` 之前，结果
/// 每次启动都悄悄丢失工具窗口样式 —— 平时看不出来，Explorer 重启后行情条
/// 就回到任务栏里，还能被右键「关闭窗口」连带关掉。
fn apply_tool_window_style(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::HasWindowHandle;
        if let Ok(handle) = window.window_handle() {
            if let raw_window_handle::RawWindowHandle::Win32(h) = handle.as_raw() {
                unsafe {
                    windows_util::set_tool_window(h.hwnd.get() as isize);
                }
            }
        }
    }
    let _ = window; // suppress unused warning on non-Windows
}

fn cursor_in_window_rect(window: &tauri::WebviewWindow, margin: i32) -> bool {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::HasWindowHandle;
        if let Ok(handle) = window.window_handle() {
            if let raw_window_handle::RawWindowHandle::Win32(h) = handle.as_raw() {
                return unsafe { windows_util::cursor_in_window(h.hwnd.get() as isize, margin) };
            }
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, margin);
        false
    }
}

fn cursor_in_ticker_or_detail(app: &tauri::AppHandle, detail_visible: bool) -> bool {
    if let Some(ticker) = app.get_webview_window("ticker") {
        if ticker.is_visible().unwrap_or(false) && cursor_in_window_rect(&ticker, 4) {
            return true;
        }
    }
    if detail_visible {
        if let Some(popup) = app.get_webview_window("ticker-detail") {
            if popup.is_visible().unwrap_or(false) && cursor_in_window_rect(&popup, 4) {
                return true;
            }
        }
    }
    false
}

/// 直接向 xdg-desktop-portal 读系统配色方案（Linux 专用）。
///
/// 为什么不复用 `window.theme()`：窗口被 pin 过之后它返回的是 pin 值；而解 pin
/// （`set_theme(None)`）在 Linux 上会把进程级 GTK 偏好强制改成浅色，WebKitGTK
/// 会先按浅色重绘一帧 —— 这就是切换「跟随系统」时闪白的根因（issue #37）。
/// 所以必须在碰 GTK 之前把系统值读出来，之后只做一次 `set_theme(Some(..))`。
///
/// 与 tao 的 `platform_impl/linux/portal.rs` 是同一条 D-Bus 调用。dbus 已经在
/// 依赖树里（tao 的 `dbus` feature，tauri 默认开启），这里只是直接依赖它。
///
/// 返回 `None` 表示 portal 不可用（无 xdg-desktop-portal / dbus 连不上），
/// 调用方退回 tao 的旧路径。
#[cfg(target_os = "linux")]
fn linux_portal_theme() -> Option<tauri::Theme> {
    use dbus::arg::Variant;
    use dbus::blocking::Connection;
    use std::time::Duration;

    let connection = Connection::new_session().ok()?;
    let proxy = connection.with_proxy(
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        Duration::from_secs(2),
    );
    let result: (Variant<Variant<u32>>,) = proxy
        .method_call(
            "org.freedesktop.portal.Settings",
            "Read",
            ("org.freedesktop.appearance", "color-scheme"),
        )
        .ok()?;

    Some(match result.0 .0 .0 {
        1 => tauri::Theme::Dark,
        2 => tauri::Theme::Light,
        _ => tauri::Theme::Light, // 0 = 无偏好
    })
}

/// 把主题同步到窗口的标题栏。
///
/// `<html data-theme>` 只管网页内容 —— **标题栏是操作系统画的**，两者互不相干，
/// 所以不显式告诉窗口的话，暗色主题下标题栏会照旧是白的。tao 收到 theme 后会调
/// `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)`（见 tao 的
/// platform_impl/windows/dark_mode.rs），Windows 10 1809+ 生效；macOS 走 NSWindow
/// 的 appearance；其余平台是空操作。所以这一个调用就是「标题栏跟随主题」的全部。
///
/// 传进来的 `theme` 是**模式**（"dark" / "light" / "system"），不是解析好的主题：
/// "system" 要传 `None` 给 tao，表示「这个窗口不表态、由系统定」。这一条是
/// 「跟随系统」整个功能的支点，不能简化成传解析后的值：
///
/// - tao 一旦被显式设过主题（`preferred_theme.is_some()`），就会**忽略系统主题的
///   变化**（见 tao 的 event_loop::update_theme，来自系统设置变更时直接 return），
///   tauri-runtime-wry 也就不会再往 WebView 转发，WebView2 的
///   `PreferredColorScheme` 于是停在应用自己的主题上；
/// - 而 `prefers-color-scheme` 正是由它决定的，于是前端读 `matchMedia` 读到的是
///   **应用自己的主题**而不是系统的，系统切换时那个媒体查询也不动。
///
/// 合起来就是：显式主题会把 webview 的深浅判定一起钉死。所以「跟随系统」必须真的
/// 把窗口交还给系统（`None`），前端那条 `matchMedia` 订阅才有意义。
///
/// ⚠ **Linux/GTK 是例外**：tao 把 `set_theme(None)` 实现成
/// `set_gtk_application_prefer_dark_theme(false)`（见 tao 的
/// platform_impl/linux/event_loop.rs），也就是**强制浅色**，而不是解 pin 交还给
/// 系统；而 WebKitGTK 的 `prefers-color-scheme` 读的正是这个 GTK 设置。更糟的是
/// 它是**进程级**的：建窗时 tao 从 xdg-desktop-portal 读到的系统偏好会被这里一句
/// `None` 覆盖掉，症状就是深色桌面上应用永远浅色（issue #35）。所以 Linux 的
/// system 模式必须**绕开 `set_theme(None)`**：先用 [`linux_portal_theme`] 直接读
/// portal 的系统值，再 `set_theme(Some(..))` 设回去。先解 pin 再读的话，GTK 会被
/// 强制改成浅色，WebKitGTK 先按浅色重绘一帧，深色桌面上就是切换「跟随系统」时
/// 闪一下白（issue #37）。
///
/// 只作用于 main：ticker 是 `decorations: false`，根本没有标题栏可画。Windows 上
/// 窗口主题是每窗口独立的，ticker 的 matchMedia 永远是系统真值；Linux 上 GTK 设置
/// 是进程级的、会跟着一起被 pin，但 ticker 的主题由自己的 `themeMode` 解析，
/// 不依赖那里的系统值。
///
/// 启动时必须在 `main.show()` **之前**调。窗口是先 show 出来、webview 才加载完的，
/// 若等前端跑到这里才变色，暗色主题下会先闪一帧白色标题栏。设置页的开关走
/// `commands::window::set_window_theme`，两边共用这一份实现。
pub fn set_app_theme(app: &tauri::AppHandle, theme: &str) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;
    // 只有 "dark"/"light" 是显式的；"system" 与缺键、手改坏的值一律交给系统 ——
    // 与 DEFAULT_SETTINGS 里 theme 的默认值、以及前端 parseThemeMode 的兜底一致。
    // 三处分家的话症状是「库里写的是跟随系统，界面上却按亮色渲染」。
    let theme = match theme {
        "dark" => Some(tauri::Theme::Dark),
        "light" => Some(tauri::Theme::Light),
        _ => None,
    };

    #[cfg(target_os = "linux")]
    {
        use std::sync::atomic::Ordering;

        if theme.is_none() {
            // 见函数头注释：tao 的 None 在 Linux 上是「强制浅色」，不是「跟随系统」。
            // 没 pin 过就什么都不用做：建窗时 tao 已经按 portal 把 GTK 偏好设好了，
            // 这里再 set_theme(None) 只会把它改回浅色（issue #35）。
            if !THEME_PINNED.swap(false, Ordering::Relaxed) {
                return Ok(());
            }

            // 先直接读 portal，再一次性设回去。**不要先 set_theme(None)**：
            // 那会把进程级 GTK 偏好强制改成浅色，WebKitGTK 先按浅色重绘一帧，
            // 再被下面这句设回深色 —— 深色桌面上就是切换「跟随系统」时闪一下白
            // （issue #37）。这条路径不经过 None，`preferred_theme` 会停在系统值
            // 上；它只影响 `window.theme()` 的返回值，而系统主题变化由 tao 的
            // portal 监听直接改 GTK，不看 `preferred_theme`，所以没有副作用。
            if let Some(system) = linux_portal_theme() {
                log::debug!("Linux: system theme resolved to {system:?}");
                if let Err(e) = window.set_theme(Some(system)) {
                    THEME_PINNED.store(true, Ordering::Relaxed);
                    return Err(e.to_string());
                }
                return Ok(());
            }

            // portal 不可用（无 xdg-desktop-portal / dbus 连不上）：退回 tao 的
            // 旧路径（解 pin → 读 portal → 设回去）。这条路径会经过「强制浅色」，
            // 可能闪一下，但没有别的信息来源。
            log::debug!("Linux: portal theme unavailable, falling back to tao");
            let result = window
                .set_theme(None)
                .and_then(|_| window.theme())
                .and_then(|system| {
                    log::debug!("Linux: system theme resolved to {system:?} (tao fallback)");
                    window.set_theme(Some(system))
                });
            if let Err(e) = result {
                // 恢复标志让下次切到 system 重试：否则 GTK 可能停在强制浅色上，
                // 而这里以为已经交还给系统了。
                THEME_PINNED.store(true, Ordering::Relaxed);
                return Err(e.to_string());
            }
            return Ok(());
        }

        // 显式主题：记下本进程 pin 过，切回 system 时才知道要去问 portal。
        THEME_PINNED.store(true, Ordering::Relaxed);
    }

    window.set_theme(theme).map_err(|e| e.to_string())
}

/// Linux 上本进程上一次是否把 GTK 主题 pin 成了显式值。
///
/// 启动时没 pin 过就什么都不用做：tao 建窗时已经按 portal 把 GTK 偏好设好了，
/// 这里再动它反而会出问题（旧实现里那句 `set_theme(None)` 会强制浅色，见 #35）。
/// 切成显式主题时置位，切回 system 时据此决定要不要去问 portal。只在 Linux 编译。
#[cfg(target_os = "linux")]
static THEME_PINNED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Runtime flag indicating whether the app is in portable mode
/// (triggered by the presence of `portable.dat` next to the executable).
#[derive(Debug, Clone, Copy)]
pub struct PortableMode(pub bool);

/// 主窗口首次显示前的几何恢复状态。
///
/// 静默启动时主窗口保持隐藏，不能在 `setup` 里恢复位置/大小/最大化状态
/// （Windows 下 `maximize()` 走 `SW_SHOWMAXIMIZED` 会把隐藏窗口直接显出来；
/// macOS 也要求先 `show()` 再设几何）。推迟到 `show_main_window` 首次真正
/// 显示时执行一次，后续显示直接沿用当前窗口几何。
pub struct MainWindowState {
    geometry_restored: std::sync::atomic::AtomicBool,
}

impl MainWindowState {
    pub fn new() -> Self {
        Self {
            geometry_restored: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

/// 解析静默启动配置：只有 `"0"` 表示关闭（启动时打开主界面），缺键或坏值均按默认开启。
fn parse_silent_start(raw: Option<&str>) -> bool {
    raw.map(|v| v != "0").unwrap_or(true)
}

fn should_silent_start(db: &Database) -> bool {
    let raw = db.get_setting(keys::SILENT_START).ok().flatten();
    parse_silent_start(raw.as_deref())
}

/// 行情条悬停详情浮窗的目标标的。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TickerDetailTarget {
    pub kind: String,
    pub code: String,
    pub market: String,
    pub name: String,
}

/// 行情条原生右键菜单的上下文目标，弹出时暂存在 App State 供菜单事件回调取用。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TickerContextTarget {
    pub code: String,
    pub market: String,
    pub name: String,
    pub watch_id: Option<i64>,
    pub group_id: Option<i64>,
    pub has_position: bool,
    pub supports_position: bool,
    pub is_eligible_a_share: bool,
    pub can_move_top: bool,
    pub can_remove_from_group: bool,
    pub is_only_group: bool,
}

pub struct TickerContextState {
    pub target: std::sync::Mutex<Option<TickerContextTarget>>,
}

impl TickerContextState {
    pub fn new() -> Self {
        Self {
            target: std::sync::Mutex::new(None),
        }
    }
}

/// 悬浮详情窗（`ticker-detail`）的跨窗口协调状态。
///
/// 两个独立 webview（`ticker` 与 `ticker-detail`）之间用 Rust 侧的原子代次号
/// 协调延时关闭，避免移过两窗之间 6px 间隙时闪烁或竞态。
pub struct TickerDetailState {
    pub target: std::sync::Mutex<Option<TickerDetailTarget>>,
    pub visible: std::sync::atomic::AtomicBool,
    pub pinned: std::sync::atomic::AtomicBool,
    pub hide_generation: AtomicU64,
    /// 上一次应用到 `ticker-detail` 的逻辑尺寸（宽 × 高），用于在双图/单图切换时按需调整尺寸。
    pub last_size: std::sync::Mutex<(u32, u32)>,
    /// 串行化窗口懒创建与显示，避免首次建窗期间连续悬停触发重复建窗。
    pub op_lock: tokio::sync::Mutex<()>,
}

impl TickerDetailState {
    pub fn new() -> Self {
        Self {
            target: std::sync::Mutex::new(None),
            visible: std::sync::atomic::AtomicBool::new(false),
            pinned: std::sync::atomic::AtomicBool::new(false),
            hide_generation: AtomicU64::new(0),
            last_size: std::sync::Mutex::new((0, 0)),
            op_lock: tokio::sync::Mutex::new(()),
        }
    }
}

/// 悬浮详情窗逻辑尺寸（宽 × 高）：双图模式（左日K + 右分时）、单图模式与市场概览详情模式。
pub const TICKER_DETAIL_DUAL_WIDTH: u32 = 1160;
pub const TICKER_DETAIL_DUAL_HEIGHT: u32 = 500;
pub const TICKER_DETAIL_SINGLE_WIDTH: u32 = 560;
pub const TICKER_DETAIL_SINGLE_HEIGHT: u32 = 468;
pub const TICKER_DETAIL_OVERVIEW_WIDTH: u32 = 780;
pub const TICKER_DETAIL_OVERVIEW_HEIGHT_COMPACT: u32 = 468;
pub const TICKER_DETAIL_OVERVIEW_HEIGHT_EXPANDED: u32 = 520;

/// 解析浮窗双图开关：仅 `"0"` 为单图，缺键或坏值均按默认双图。
fn parse_ticker_detail_dual(raw: Option<&str>) -> bool {
    raw.map(|v| v != "0").unwrap_or(true)
}

fn ticker_detail_size_for(dual: bool) -> (u32, u32) {
    if dual {
        (TICKER_DETAIL_DUAL_WIDTH, TICKER_DETAIL_DUAL_HEIGHT)
    } else {
        (TICKER_DETAIL_SINGLE_WIDTH, TICKER_DETAIL_SINGLE_HEIGHT)
    }
}

fn ticker_detail_overview_size(top_n: usize) -> (u32, u32) {
    if top_n <= 5 {
        (TICKER_DETAIL_OVERVIEW_WIDTH, TICKER_DETAIL_OVERVIEW_HEIGHT_COMPACT)
    } else {
        (TICKER_DETAIL_OVERVIEW_WIDTH, TICKER_DETAIL_OVERVIEW_HEIGHT_EXPANDED)
    }
}

fn stock_detail_size(target: &TickerDetailTarget, dual: bool, expanded: bool) -> (u32, u32) {
    let (w, h) = ticker_detail_size_for(dual);
    if target.kind == "stock" && target.market.eq_ignore_ascii_case("CN")
        && datasource::board_trends::a_share(&target.code)
    {
        (w, h + if expanded { 220 } else { 36 })
    } else {
        (w, h)
    }
}

fn ticker_detail_size_for_target(target: &TickerDetailTarget, db: &Database) -> (u32, u32) {
    if target.kind == "overview" {
        let top_n = db
            .get_setting(keys::SECTOR_TOP_N)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(5);
        ticker_detail_overview_size(top_n)
    } else {
        let expanded = db.get_setting(keys::TICKER_BOARD_EXPANDED).ok().flatten().as_deref() == Some("1");
        stock_detail_size(target, should_ticker_detail_dual(db), expanded)
    }
}

fn should_ticker_detail_dual(db: &Database) -> bool {
    let raw = db
        .get_setting(keys::TICKER_HOVER_DETAIL_DUAL)
        .ok()
        .flatten();
    parse_ticker_detail_dual(raw.as_deref())
}

/// 统一调整 `ticker-detail` 尺寸并相对行情条定位：
/// - 变大时先定位再放大，避免旧位置放大瞬间右/下边缘越出屏幕；
/// - 变小时先缩小再定位，避免缩小时在旧宽坐标闪一帧。
fn apply_ticker_detail_geometry(
    app: &tauri::AppHandle,
    popup: &tauri::WebviewWindow,
    state: &TickerDetailState,
    target_size: (u32, u32),
    always_reposition: bool,
    align_top: bool,
) {
    let prev_size = {
        let mut guard = state.last_size.lock().unwrap_or_else(|e| e.into_inner());
        let prev = *guard;
        *guard = target_size;
        prev
    };
    let size_changed = prev_size != target_size;
    let growing = target_size.0 > prev_size.0 || target_size.1 > prev_size.1;
    let ticker = app.get_webview_window("ticker");

    if size_changed && growing {
        if let Some(ref ticker) = ticker {
            window_bounds::position_popover_near(ticker, popup, target_size, align_top);
        }
        set_ticker_size(popup, target_size.0, target_size.1);
    } else {
        if size_changed {
            set_ticker_size(popup, target_size.0, target_size.1);
        }
        if size_changed || always_reposition {
            if let Some(ref ticker) = ticker {
                window_bounds::position_popover_near(ticker, popup, target_size, align_top);
            }
        }
    }
}

/// 动态切换悬浮详情窗单/双图尺寸并重新定位。
pub fn resize_ticker_detail(app: &tauri::AppHandle, dual: bool, expanded: bool) -> Result<(), String> {
    let state = app.state::<Arc<TickerDetailState>>();
    let target = state.target.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(target) = target.filter(|t| t.kind != "overview") else { return Ok(()) };
    let target_size = window_bounds::fit_popover(app, stock_detail_size(&target, dual, expanded));
    if let Some(popup) = app.get_webview_window("ticker-detail") {
        apply_ticker_detail_geometry(app, &popup, &state, target_size, true, false);
    } else {
        let mut guard = state.last_size.lock().unwrap_or_else(|e| e.into_inner());
        *guard = target_size;
    }
    Ok(())
}

/// 懒创建（首次悬停）并显示/更新 `ticker-detail` 悬浮窗。
///
/// 必须经由 `async` 命令在后台线程调用：Windows 上若在同步命令（主线程）里
/// 调用 `WebviewWindowBuilder::build()`，会与主线程消息循环自锁并卡死全部 IPC。
pub async fn show_ticker_detail(
    app: &tauri::AppHandle,
    target: TickerDetailTarget,
) -> Result<(), String> {
    let state = app.state::<Arc<TickerDetailState>>().inner().clone();
    // 取消任何在途的延时隐藏，并记下本次展示代次；若建窗期间指针已移出或开始拖拽，
    // hide/schedule_hide 会递增代次号，建完后直接放弃弹出。
    let my_gen = state.hide_generation.fetch_add(1, Ordering::SeqCst) + 1;
    {
        let mut guard = state.target.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(target.clone());
    }

    let _op_guard = state.op_lock.lock().await;
    if state.hide_generation.load(Ordering::SeqCst) != my_gen {
        return Ok(());
    }

    let db = app.state::<Arc<Database>>();
    let target_size = window_bounds::fit_popover(app, ticker_detail_size_for_target(&target, &db));

    let (popup, newly_created) = if let Some(existing) = app.get_webview_window("ticker-detail") {
        (existing, false)
    } else {
        let app_handle = app.clone();
        let (init_w, init_h) = target_size;
        // WebviewWindowBuilder::build 会阻塞等待主线程建好 WebView2，丢进 blocking 池。
        let win = tauri::async_runtime::spawn_blocking(move || {
            tauri::WebviewWindowBuilder::new(
                &app_handle,
                "ticker-detail",
                tauri::WebviewUrl::App("ticker-detail.html".into()),
            )
            .title("QuantDesktop Detail")
            .inner_size(init_w as f64, init_h as f64)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .focused(false)
            .visible(false)
            .transparent(true)
            .disable_drag_drop_handler()
            .build()
            .map_err(|e| format!("Failed to create ticker-detail window: {}", e))
        })
        .await
        .map_err(|e| format!("Failed to join ticker-detail builder task: {}", e))??;

        #[cfg(target_os = "windows")]
        {
            let _ = win.set_shadow(false);
        }
        set_ticker_size(&win, target_size.0, target_size.1);
        {
            let mut guard = state.last_size.lock().unwrap_or_else(|e| e.into_inner());
            *guard = target_size;
        }
        (win, true)
    };

    if state.hide_generation.load(Ordering::SeqCst) != my_gen {
        return Ok(());
    }

    let align_top = target.kind == "overview";
    if newly_created {
        if let Some(ticker) = app.get_webview_window("ticker") {
            window_bounds::position_popover_near(&ticker, &popup, target_size, align_top);
        }
    } else {
        apply_ticker_detail_geometry(app, &popup, &state, target_size, true, align_top);
    }

    let was_visible = state.visible.swap(true, Ordering::SeqCst);
    if !was_visible {
        // 必须走 `popup.show()` 而非裸调 Win32 `ShowWindow`：tao 内部用
        // `WindowFlags::VISIBLE` 跟踪显隐，绕过它后下一次改窗口标志（如置顶）
        // 会按旧标志把窗口重新藏掉。先临时 `set_focusable(false)`（Windows 下
        // 加 `WS_EX_NOACTIVATE`）不抢占其他软件焦点，show 后再恢复可聚焦并在主线程队列
        // 尾部补 `WS_EX_TOOLWINDOW`。
        let _ = popup.set_focusable(false);
        popup.show().map_err(|e| e.to_string())?;
        let _ = popup.set_always_on_top(true);
        let _ = popup.set_skip_taskbar(true);
        let _ = popup.set_focusable(true);
        let popup_for_style = popup.clone();
        let _ = app.run_on_main_thread(move || {
            apply_tool_window_style(&popup_for_style);
        });
        events::emit_or_warn(app, "ticker-detail-visibility", true);
    }
    events::emit_or_warn(app, "ticker-detail-target", &target);
    Ok(())
}

/// 同步悬浮详情窗钉住状态（钉住期间移出行情条也不会触发自动隐藏）。
pub fn set_ticker_detail_pinned(app: &tauri::AppHandle, pinned: bool) {
    let state = app.state::<Arc<TickerDetailState>>();
    state.pinned.store(pinned, Ordering::SeqCst);
    if pinned {
        state.hide_generation.fetch_add(1, Ordering::SeqCst);
    }
}

/// 取消尚未触发的延时隐藏（指针移入浮窗时调用）。
pub fn cancel_hide_ticker_detail(app: &tauri::AppHandle) {
    let state = app.state::<Arc<TickerDetailState>>();
    state.hide_generation.fetch_add(1, Ordering::SeqCst);
}

/// 延时隐藏悬浮详情窗：若 `delay_ms` 内没有新的 show / cancel，则检查物理光标是否
/// 仍停留在行情条或浮窗内（屏蔽 Windows 透明/resize 触发的伪 `mouseleave`），
/// 确认已移出两窗后再真正隐藏。
pub fn schedule_hide_ticker_detail(app: &tauri::AppHandle, delay_ms: u64) {
    let state = app.state::<Arc<TickerDetailState>>().inner().clone();
    if state.pinned.load(Ordering::SeqCst) {
        return;
    }
    let gen = state.hide_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let handle = app.clone();
    let delay = delay_ms.clamp(50, 2000);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        loop {
            if state.hide_generation.load(Ordering::SeqCst) != gen {
                return;
            }
            let is_visible = state.visible.load(Ordering::SeqCst);
            if state.pinned.load(Ordering::SeqCst) || !is_visible {
                return;
            }
            if !cursor_in_ticker_or_detail(&handle, is_visible) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(220)).await;
        }
        if state.hide_generation.load(Ordering::SeqCst) != gen {
            return;
        }
        hide_ticker_detail_now(&handle);
    });
}

/// 立即隐藏悬浮详情窗（拖拽开始、行情条隐藏、按 Esc 或点击关闭时调用）。
pub fn hide_ticker_detail_now(app: &tauri::AppHandle) {
    let state = app.state::<Arc<TickerDetailState>>();
    state.hide_generation.fetch_add(1, Ordering::SeqCst);
    state.pinned.store(false, Ordering::SeqCst);
    let was_visible = state.visible.swap(false, Ordering::SeqCst);
    if let Some(popup) = app.get_webview_window("ticker-detail") {
        let _ = popup.hide();
    }
    if was_visible {
        events::emit_or_warn(app, "ticker-detail-visibility", false);
    }
}

#[derive(Clone, serde::Serialize)]
struct OpenMainStockPayload {
    code: String,
    market: String,
}

/// 处理行情条原生右键菜单（`ticker_ctx_*`）的点击事件。
fn handle_ticker_context_menu_event(app: &tauri::AppHandle, menu_id: &str) {
    if !menu_id.starts_with("ticker_ctx_") {
        return;
    }
    let target = {
        let state = app.state::<Arc<TickerContextState>>();
        let guard = state.target.lock().unwrap_or_else(|e| e.into_inner());
        guard.clone()
    };
    let Some(t) = target else {
        return;
    };

    match menu_id {
        "ticker_ctx_position" => {
            if let Err(e) = crate::commands::window::open_position_in_main(
                app.clone(),
                t.code.clone(),
                t.market.clone(),
                t.name.clone(),
            ) {
                log::warn!("[ticker-menu] open position editor failed: {}", e);
            }
        }
        "ticker_ctx_clear_position" => {
            let engine = app.state::<Arc<strategy::StrategyEngine>>();
            if let Err(e) = engine.delete_position(app, &t.code, &t.market) {
                log::warn!("[ticker-menu] delete_position failed: {}", e);
            } else {
                events::emit_or_warn(app, "request-auto-sync", ());
            }
        }
        "ticker_ctx_detail" => {
            let handle = app.clone();
            let detail_target = TickerDetailTarget {
                kind: "stock".to_string(),
                code: t.code,
                market: t.market,
                name: t.name,
            };
            tauri::async_runtime::spawn(async move {
                if let Err(e) = show_ticker_detail(&handle, detail_target).await {
                    log::warn!("[ticker-menu] open detail popover failed: {}", e);
                }
            });
        }
        "ticker_ctx_strategy" => {
            hide_ticker_detail_now(app);
            if let Err(e) = show_main_window(app) {
                log::warn!("[ticker-menu] show_main_window(strategy) failed: {}", e);
            }
            events::emit_or_warn(
                app,
                "open-strategy",
                OpenMainStockPayload {
                    code: t.code,
                    market: t.market,
                },
            );
        }
        "ticker_ctx_main_detail" => {
            hide_ticker_detail_now(app);
            if let Err(e) = show_main_window(app) {
                log::warn!("[ticker-menu] show_main_window(detail) failed: {}", e);
            }
            events::emit_or_warn(
                app,
                "open-stock-detail",
                OpenMainStockPayload {
                    code: t.code,
                    market: t.market,
                },
            );
        }
        "ticker_ctx_move_top" => {
            if let (Some(group_id), Some(watch_id)) = (t.group_id, t.watch_id) {
                let db = app.state::<Arc<Database>>();
                if let Err(e) = db.move_group_member_top(group_id, watch_id) {
                    log::warn!("[ticker-menu] move_group_member_top failed: {}", e);
                } else {
                    events::emit_or_warn(app, "watchlist-changed", ());
                    events::emit_or_warn(app, "request-auto-sync", ());
                }
            }
        }
        "ticker_ctx_remove_group" => {
            if let (Some(group_id), Some(watch_id)) = (t.group_id, t.watch_id) {
                let db = app.state::<Arc<Database>>();
                match db.remove_watch_from_group(group_id, watch_id) {
                    Ok(deleted) => {
                        events::emit_or_warn(app, "watchlist-changed", ());
                        events::emit_or_warn(app, "request-auto-sync", ());
                        if deleted {
                            strategy::notify_watchlist_changed(app);
                            log::info!(
                                "[ticker-menu] removed watch {} from last group {} — deleted",
                                watch_id, group_id
                            );
                        }
                    }
                    Err(e) => {
                        log::warn!("[ticker-menu] remove_watch_from_group failed: {}", e);
                    }
                }
            }
        }
        _ => {}
    }
}

/// 处理行情条排序菜单（`ticker_sort_*`）的点击，把模式交回行情条窗口落库。
fn handle_ticker_sort_menu_event(app: &tauri::AppHandle, menu_id: &str) {
    let Some(mode) = crate::commands::window::ticker_sort_mode_from_menu_id(menu_id) else {
        return;
    };
    if let Err(e) = app.emit_to("ticker", "ticker-sort-selected", mode) {
        log::warn!("Failed to emit ticker-sort-selected: {}", e);
    }
}

/// 恢复主窗口上次保存的位置、大小与最大化状态（仅在首次真正显示时调用一次）。
fn restore_main_window_geometry(
    app: &tauri::AppHandle,
    main: &tauri::WebviewWindow,
    db: &Database,
) {
    // tauri.conf.json 中的 width/height 是逻辑像素，兜底时必须以 LogicalSize 应用。
    let (default_w, default_h) = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .map(|w| (w.width, w.height))
        .unwrap_or((1388.0, 1009.0));

    let saved_size = db
        .get_setting(keys::WINDOW_WIDTH)
        .ok()
        .flatten()
        .zip(db.get_setting(keys::WINDOW_HEIGHT).ok().flatten())
        .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)));

    let saved_pos = db
        .get_setting(keys::WINDOW_X)
        .ok()
        .flatten()
        .zip(db.get_setting(keys::WINDOW_Y).ok().flatten())
        .and_then(|(x, y)| Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?)));

    let was_max = db
        .get_setting(keys::WINDOW_MAXIMIZED)
        .ok()
        .flatten()
        .map(|v| v == "1")
        .unwrap_or(false);

    let areas = window_bounds::work_areas(main);
    let primary = main
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| window_bounds::work_area_of(&m));

    let plan = window_bounds::resolve_main_window_geometry(
        saved_size,
        saved_pos,
        was_max,
        &areas,
        primary,
    );

    log::info!(
        "[window] 恢复主窗口几何: saved_pos={:?} saved_size={:?} was_max={} -> {:?}",
        saved_pos,
        saved_size,
        was_max,
        plan
    );

    // 有目标位置时先移到目标显示器再设尺寸，避免跨不同 DPI 屏幕移动时
    // Windows WM_DPICHANGED 把刚设好的物理尺寸二次缩放。
    if let Some((x, y)) = plan.position {
        let _ = main.set_position(tauri::PhysicalPosition::new(x, y));
    }

    match plan.size {
        Some((w, h)) => {
            let _ = main.set_size(tauri::PhysicalSize::new(w, h));
        }
        None => {
            let _ = main.set_size(tauri::LogicalSize::new(default_w, default_h));
        }
    }

    if plan.position.is_none() {
        let _ = main.center();
    }

    if plan.maximized {
        let _ = main.maximize();
    }
}

/// 持久化主窗口的当前几何（位置、客户区尺寸与最大化状态）。
///
/// `CloseRequested` 与 `Moved`/`Resized` 去抖共用这一份实现，避免两处口径漂移：
/// - 隐藏或最小化时跳过（Windows 最小化时 `outer_position` 为 `(-32000, -32000)`）；
/// - 最大化时只更新 `window_maximized = "1"`，不覆写常规窗口的 `window_x/y/width/height`；
/// - 尺寸统一保存 `inner_size()`，与恢复时的 `set_size(PhysicalSize)` 口径对称
///   （若存 `outer_size()`，每次重启都会多加一圈标题栏和边框）。
fn save_main_window_geometry(main: &tauri::WebviewWindow, db: &Database) {
    if !main.is_visible().unwrap_or(false) || main.is_minimized().unwrap_or(false) {
        return;
    }

    let is_max = main.is_maximized().unwrap_or(false);
    if let Err(e) = db.set_setting(keys::WINDOW_MAXIMIZED, if is_max { "1" } else { "0" }) {
        log::warn!("Failed to save window_maximized: {}", e);
    }
    if is_max {
        return;
    }

    if let Ok(pos) = main.outer_position() {
        if let Err(e) = db.set_setting(keys::WINDOW_X, &pos.x.to_string()) {
            log::warn!("Failed to save window_x: {}", e);
        }
        if let Err(e) = db.set_setting(keys::WINDOW_Y, &pos.y.to_string()) {
            log::warn!("Failed to save window_y: {}", e);
        }
    }
    if let Ok(size) = main.inner_size() {
        if size.width >= window_bounds::MAIN_MIN_WIDTH
            && size.height >= window_bounds::MAIN_MIN_HEIGHT
        {
            if let Err(e) = db.set_setting(keys::WINDOW_WIDTH, &size.width.to_string()) {
                log::warn!("Failed to save window_width: {}", e);
            }
            if let Err(e) = db.set_setting(keys::WINDOW_HEIGHT, &size.height.to_string()) {
                log::warn!("Failed to save window_height: {}", e);
            }
        }
    }
}

/// 把主窗口显示出来并聚焦 —— 启动（非静默时）、托盘(菜单项与左键)和行情条的
/// `show_main_window` 命令共用这一份实现。
///
/// **`show()` 不会退出最小化**：Windows 上它走 `SW_SHOW`，对最小化的窗口
/// 只是「在当前大小和位置显示」，窗口照旧缩在任务栏里，后面的 `set_focus()`
/// 于是聚焦了一个最小化的窗口 —— 用户看到的是任务栏图标闪一下，界面不出来。
/// 恢复最小化要显式 `unminimize()`(走 `SW_RESTORE`)。行情条点一下打不开主
/// 窗口、托盘「显示主界面」没反应，都是漏了这一步的症状，所以这几处必须共用。
///
/// 顺序也有依赖：先 `show()`（窗口可能是隐藏的，且 macOS 要求先 show 再设几何）
/// → 首次显示时恢复几何 → `unminimize()` → `set_focus()`，均经 tao 的
/// `execute_in_thread` 排到窗口线程，FIFO 保证了这个顺序。
pub fn show_main_window(app: &tauri::AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;
    window.show().map_err(|e| e.to_string())?;
    let first_show = !app
        .state::<MainWindowState>()
        .geometry_restored
        .swap(true, Ordering::SeqCst);
    if first_show {
        let db = app.state::<Arc<Database>>();
        restore_main_window_geometry(app, &window, &db);
    }
    // is_minimized() 读的是真实的 IsIconic(hwnd) 而非缓存的标志位，
    // 所以紧跟在异步的 show() 后面判断也不会读到过期状态。
    if window.is_minimized().map_err(|e| e.to_string())? {
        window.unminimize().map_err(|e| e.to_string())?;
    }
    window.set_focus().map_err(|e| e.to_string())?;
    Ok(())
}

/// 设行情条窗口尺寸，并把尺寸钉成「不可由用户/WM 改」。
///
/// 三步的顺序都是必需的，两两之间各有一个坑：
///
/// 1. **先清 min/max 提示**：Linux/GTK 下非 resizable 窗口的尺寸提示会被
///    `gtk_window_compute_hints()` 钉成同一个值（MAX_SIZE = MIN_SIZE），且那是
///    **建窗时**的值 —— 不清掉，改高度就会被旧的 max 夹住：窗口只能撑大、收不回
///    内容高度，行情条底部永久多出一截。
/// 2. **改完再钉回同一个值**：这才是「锁尺寸」的落实处。不能只靠
///    `set_resizable(false)` —— GNOME/Mutter 实测仍能给这种无边框窗口提供缩放
///    手势；而此前放开 `set_resizable(true)` 更是直接把拖拽改大小打开了。
///    WM 看到 min == max 就不给缩放手柄、边缘拖拽也无效。
/// 3. 三步都在同一个调用里做完，用户手势插不进「已清提示、还没钉回去」的中间态。
///
/// 行情条所有改尺寸的路径都必须走这里：启动、显示（`set_ticker_visible`）、以及
/// 前端按内容量出的高度（`commands::window::set_ticker_size`）。非 Linux 上钉
/// min/max 同样是禁止缩放的标准做法，三个平台的行为因此一致。
pub(crate) fn set_ticker_size(window: &tauri::WebviewWindow, width: u32, height: u32) {
    let size: tauri::Size = tauri::LogicalSize::new(width as f64, height as f64).into();
    let _ = window.set_min_size(None::<tauri::Size>);
    let _ = window.set_max_size(None::<tauri::Size>);
    let _ = window.set_size(size);
    let _ = window.set_min_size(Some(size));
    let _ = window.set_max_size(Some(size));
}

/// 行情条窗口的持久化高度（逻辑像素）。
///
/// 行情条高度由前端按内容测量（见 `useTickerWindowHeight`），配置里的
/// `TICKER_HEIGHT` 只是首启兜底。启动/显示时必须**先**按这里的高度设尺寸，
/// 再恢复 `ticker_y`：若先以 40px 建窗、等前端量完再长高，前端把「40 → 内容
/// 高度」的差当成一次位移来锚定下边缘，而保存的 y 来自上一次会话的最终高度，
/// 结果就是每次重启都向上漂移同样的距离。
fn saved_ticker_height(db: &Database) -> u32 {
    db.get_setting(keys::TICKER_HEIGHT)
        .ok()
        .flatten()
        .and_then(|v| v.parse::<u32>().ok())
        .map(|h| h.clamp(24, crate::window_bounds::TICKER_HEIGHT_MAX))
        .unwrap_or(crate::window_bounds::TICKER_HEIGHT)
}

/// 显示/隐藏行情条窗口，并把可见性落盘到 `ticker_visible`。
///
/// 托盘菜单的「显示/隐藏行情条」与设置页的 `set_ticker_visible` 命令共用这一份
/// 实现。显示时要补的几步(always_on_top / skip_taskbar / WS_EX_TOOLWINDOW /
/// 位置还原)一旦各写一份，迟早会漏掉一处 —— 而漏掉的症状(窗口跑进任务栏、
/// 或出现在屏幕外)在改动另一处时根本看不出来。
///
/// 顺序有依赖:Windows 上 `set_skip_taskbar` 走 ITaskbarList::DeleteTab，
/// 要求窗口已经真正显示过才生效；`apply_tool_window_style` 又必须在
/// show/置顶之后（tao 改窗口标志时会重写 GWL_EXSTYLE），所以这两步都放在
/// 所有窗口标志调整之后。
pub fn set_ticker_visible(
    app: &tauri::AppHandle,
    db: &Database,
    visible: bool,
) -> Result<(), String> {
    let window = app
        .get_webview_window("ticker")
        .ok_or_else(|| "Ticker window not found".to_string())?;

    if !visible {
        hide_ticker_detail_now(app);
        window.hide().map_err(|e| e.to_string())?;
        let _ = db.set_setting(keys::TICKER_VISIBLE, "0");
        events::emit_or_warn(app, "ticker-visibility-changed", false);
        return Ok(());
    }

    // 先按上次内容高度设尺寸，再 show / 恢复位置：位置是按「最终高度」存下的，
    // 用配置里的 40px 建窗会让前端的长高补偿把窗口一路往上推（见
    // saved_ticker_height 的注释）。
    let height = saved_ticker_height(db);
    set_ticker_size(&window, window_bounds::ticker_width_for_db(db), height);

    window.show().map_err(|e| e.to_string())?;
    let _ = window.set_always_on_top(true);
    let _ = window.set_skip_taskbar(true);
    apply_tool_window_style(&window);

    // 位置恢复与边界校验只有一个入口：显示器工作区并集钳制。
    // 负坐标扩展屏、任务栏与拔屏后的回退都在 window_bounds 里处理。
    window_bounds::restore_ticker_position(&window, db, height);

    let _ = db.set_setting(keys::TICKER_VISIBLE, "1");
    events::emit_or_warn(app, "ticker-visibility-changed", true);
    Ok(())
}

/// Build the logger set for `app_dir`: terminal output plus a log file in the
/// data directory.
///
/// Neither the log file nor the data directory is essential to the app running,
/// so both failures degrade to a terminal-only logger instead of panicking. A
/// Store build writes through MSIX file-system virtualization, and a panic
/// during `setup` is a silent crash — no window, and no log explaining why.
///
/// 文件用追加模式、超过 2MB 先轮转，时间戳用本机时区 —— 三者都是「事后能查」
/// 的前提，具体见 `logging` 模块。
fn build_loggers(app_dir: &std::path::Path) -> Vec<Box<dyn simplelog::SharedLogger>> {
    let level = logging::requested_level();
    let config = logging::config();
    let mut loggers: Vec<Box<dyn simplelog::SharedLogger>> = vec![TermLogger::new(
        level,
        config.clone(),
        TerminalMode::Mixed,
        ColorChoice::Auto,
    )];

    match logging::open_log_file(app_dir) {
        Ok(log_file) => {
            loggers.push(WriteLogger::new(level, config, log_file));
        }
        // Not `log::warn!` — the logger is what we are still building.
        Err(e) => eprintln!("QuantDesktop: file logging disabled, {app_dir:?} unusable: {e}"),
    }

    loggers
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 必须最先做：GTK 初始化后后端就定了，切不了。Wayland 会话里行情条的
    // 「置顶」只能靠 XWayland（详见 linux_backend 模块说明）。
    #[cfg(target_os = "linux")]
    linux_backend::ensure_x11_backend();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        // 原生「另存为」对话框：自选导入模板让用户自己挑目录。
        .plugin(tauri_plugin_dialog::init())
        // Registry Run-key autostart (macOS: LaunchAgent). Store builds on
        // Windows don't use this — their autostart goes through the packaged
        // StartupTask API instead (see commands/autostart.rs); the plugin stays
        // registered for the remaining build configurations.
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None::<Vec<&str>>,
        ))
        // 全局快捷键(老板键)。注册的值在下面的 setup 里从库里读 —— 插件本身
        // 只是把事件循环和 handler 支起来，注册/注销都由 hotkey::apply 负责。
        .plugin(hotkey::plugin());

    // Store builds skip the built-in updater — the Microsoft Store distributes
    // updates itself, so the updater plugin is not registered at all.
    #[cfg(not(feature = "store"))]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .setup(|app| {
            // 先装 panic hook：setup 里任何 `expect` 都要在日志文件里留下证据。
            // release 包是 GUI 进程，stderr 不可见，否则崩溃看起来就是「双击没反应」。
            logging::install_panic_hook();

            // Data directory:
            // - Portable mode (portable.dat exists next to exe) → <exe_dir>/data/
            // - Normal mode → %APPDATA%/quant-desktop/
            //
            // 取不到系统数据目录时退回临时目录而不是 panic：日志得有地方落，
            // 应用也还能起来；真正的警告在 logger 就绪后补记。
            let mut data_dir_fallback = false;
            let (app_dir, is_portable) = std::env::current_exe()
                .ok()
                .and_then(|exe| {
                    let marker = exe.with_file_name("portable.dat");
                    marker.exists().then(|| {
                        let dir = exe.parent()
                            .map(|p| p.join("data"))
                            .unwrap_or_else(|| std::path::PathBuf::from("data"));
                        (dir, true)
                    })
                })
                .unwrap_or_else(|| {
                    let dir = dirs::data_dir()
                        .unwrap_or_else(|| {
                            data_dir_fallback = true;
                            std::env::temp_dir()
                        })
                        .join("quant-desktop");
                    (dir, false)
                });

            // Initialize logger — writes to both stderr (dev) and quant-desktop.log (file).
            // Every step degrades instead of panicking; see build_loggers.
            if let Err(e) = CombinedLogger::init(build_loggers(&app_dir)) {
                eprintln!("QuantDesktop: logger already initialized: {e}");
            }
            log::info!("QuantDesktop v{} starting", env!("CARGO_PKG_VERSION"));
            log::info!(
                "Data directory: {:?} (portable: {})",
                app_dir, is_portable
            );
            log::info!(
                "Log level: {:?} (override with {})",
                logging::requested_level(),
                logging::LEVEL_ENV
            );
            // 置顶依赖 X11：把实际后端和判定依据记下来，出问题一眼能查。
            #[cfg(target_os = "linux")]
            log::info!("{}", linux_backend::backend_summary());
            if data_dir_fallback {
                log::warn!(
                    "System data directory unavailable — using {:?}",
                    app_dir
                );
            }

            let db = Arc::new(Database::open(app_dir).expect("Failed to open database"));
            log::info!("Database opened successfully");

            // Initialize data source manager (Sina registered first as default)
            let mut ds_manager = DataSourceManager::new();
            ds_manager.register(Box::new(
                crate::datasource::tencent::TencentAdapter::new(),
            ));
            ds_manager.register(Box::new(
                crate::datasource::sina::SinaAdapter::new(),
            ));

            // Restore last used data source from settings.
            // Use set_active_initial to avoid triggering a duplicate wakeup fetch
            // on startup (the scheduler's main loop handles the first fetch).
            if let Ok(Some(active)) = db.get_setting(keys::ACTIVE_DATASOURCE) {
                match ds_manager.set_active_initial(&active) {
                    Ok(()) => log::info!("Restored data source: {}", active),
                    Err(e) => log::warn!("Failed to restore data source '{}': {}", active, e),
                }
            }

            let ds_manager = Arc::new(ds_manager);

            // Initialize cache and restore from SQLite
            let cache = Arc::new(QuoteCache::new(db.clone()));
            cache.restore_from_db();
            log::info!("Quote cache initialized");

            let market_client = Arc::new(
                crate::datasource::market::MarketOverviewClient::new(),
            );
            let volume_client = Arc::new(
                crate::datasource::volume_compare::VolumeCompareClient::new(),
            );
            let leading_client = Arc::new(
                crate::datasource::leading::IndexLeadingClient::new(),
            );
            let board_client = Arc::new(
                quant_core::datasource::board_strength::StockBoardClient::new(),
            );
            let strategy_engine = Arc::new(crate::strategy::StrategyEngine::new(
                db.clone(),
                ds_manager.clone(),
                cache.clone(),
                market_client.clone(),
                volume_client.clone(),
                board_client.clone(),
                leading_client.clone(),
            ));
            strategy_engine.restore_from_db();

            // Manage state
            app.manage(db.clone());
            app.manage(ds_manager.clone());
            app.manage(cache.clone());
            app.manage(market_client);
            app.manage(tokio::sync::Mutex::new(datasource::board_trends::BoardTrends::default()));
            app.manage(volume_client);
            app.manage(strategy_engine.clone());
            app.manage(leading_client);
            app.manage(board_client);
            app.manage(Arc::new(TickerDetailState::new()));
            app.manage(Arc::new(TickerContextState::new()));
            app.manage(MainWindowState::new());
            app.manage(PortableMode(is_portable));

            // 行情条原生右键弹出菜单事件处理（window.popup_menu 走 app 级菜单事件总线）
            app.on_menu_event(|app, event| {
                let menu_id = event.id().as_ref();
                handle_ticker_context_menu_event(app, menu_id);
                handle_ticker_sort_menu_event(app, menu_id);
            });

            // 启动顺序：托盘 → 主窗口 show → 代理探测 → 调度器 → 行情条 → 老板键。
            // 代理探测（本机实测 ~265ms）与调度器启动都不影响首屏，故意放在
            // main.show() 之后；但两者之间顺序有依赖 —— `detect_and_set_proxy`
            // 必须在 `Scheduler::spawn` 之前完成，否则调度器的首个请求可能读到
            // 尚未设置的代理环境变量。

            // ── System Tray ──
            let show_item = MenuItemBuilder::with_id("show", "显示主界面").build(app)?;
            let settings_item = MenuItemBuilder::with_id("settings", "设置").build(app)?;
            let toggle_ticker = MenuItemBuilder::with_id("toggle_ticker", "显示/隐藏行情条").build(app)?;
            let quit_item = MenuItemBuilder::with_id("quit", "退出").build(app)?;

            // 「设置」放在分隔线之下、「检查更新」之后：线上面是两条窗口操作，
            // 线下面都是应用级操作（检查更新 / 设置 / 退出）—— 分组按这个分，
            // 而不是按菜单项的创建顺序。
            let menu = MenuBuilder::new(app)
                .item(&show_item)
                .item(&toggle_ticker)
                .separator();

            // Portable mode and Store builds both skip the "check update" tray
            // item: portable updates are user-managed (download & replace the
            // zip), and Store updates are handled by the Microsoft Store itself.
            #[cfg(not(feature = "store"))]
            let menu = if is_portable {
                menu
            } else {
                let check_update_item =
                    MenuItemBuilder::with_id("check_update", "检查更新").build(app)?;
                menu.item(&check_update_item)
            };

            let menu = menu.item(&settings_item).item(&quit_item).build()?;

            let _tray = TrayIconBuilder::new()
                .icon(
                    app.default_window_icon()
                        .cloned()
                        .expect("Default window icon not embedded — check tauri.conf.json icons config"),
                )
                .tooltip("QuantDesktop")
                .menu(&menu)
                // 左键只切换主窗口，菜单留给右键。tray-icon 在 Windows 上的默认值是
                // `menu_on_left_click = true`：每次 WM_LBUTTONUP 之后都会先派发
                // click 事件、再 TrackPopupMenu。于是关窗口那一次会「窗口隐藏了、
                // 菜单留在屏幕上」；显示那次看起来正常，只是因为 show_main_window
                // 把窗口拉到前台顺带把菜单顶掉了。Linux(gtk) 忽略这个开关，不受影响。
                .show_menu_on_left_click(false)
                .on_menu_event({
                    move |app, event| {
                    match event.id().as_ref() {
                        "show" => {
                            if let Err(e) = show_main_window(app) {
                                log::warn!("Failed to show main window: {}", e);
                            }
                        }
                        "settings" => {
                            // 先把窗口恢复出来再发事件：设置页要有个窗口承载，
                            // 而窗口若是最小化的，事件到了也看不见。
                            if let Err(e) = show_main_window(app) {
                                log::warn!("Failed to show main window for settings: {}", e);
                            }
                            // 主窗口的 webview 是常驻的(隐藏不等于卸载)，AppLayout
                            // 挂载时就注册了监听，所以隐藏状态下这次 emit 也收得到。
                            events::emit_or_warn(app, "open-settings", ());
                        }
                        "toggle_ticker" => {
                            hotkey::toggle_ticker_window(app);
                        }
                        #[cfg(not(feature = "store"))]
                        "check_update" => {
                            // Portable mode: the "check update" tray item is hidden,
                            // but guard here as a safety net.
                            if app.state::<PortableMode>().0 {
                                log::info!("[updater] Tray check_update ignored — portable mode");
                                return;
                            }
                            let handle = app.clone();
                            tauri::async_runtime::spawn(async move {
                                match crate::commands::updater::do_check_update(&handle).await
                                {
                                    Ok(Some(info)) => {
                                        events::emit_or_warn(&handle, "update-available", &info);
                                    }
                                    Ok(None) => {
                                        log::info!("[updater] Manual check: already up to date");
                                        events::emit_or_warn(
                                            &handle,
                                            "update-check-complete",
                                            "up-to-date",
                                        );
                                    }
                                    Err(e) => {
                                        log::warn!("[updater] Manual check failed: {}", e);
                                        events::emit_or_warn(
                                            &handle,
                                            "update-check-complete",
                                            "error",
                                        );
                                    }
                                }
                            });
                        }
                        "quit" => {
                            if let Some(w) = app.get_webview_window("main") { let _ = w.close(); }
                            if let Some(w) = app.get_webview_window("ticker") { let _ = w.close(); }
                            if let Some(w) = app.get_webview_window("ticker-detail") { let _ = w.close(); }
                            let handle = app.clone();
                            tauri::async_runtime::spawn(async move {
                                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                                handle.exit(0);
                            });
                        }
                        _ => {}
                    }
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            // 最小化的窗口在 Win32 眼里仍然是 visible(WS_VISIBLE
                            // 还在)，只判 is_visible() 会落进「隐藏」分支 —— 用户
                            // 点托盘本想把窗口叫回来，窗口反倒不见了。
                            let minimized = window.is_minimized().unwrap_or(false);
                            if window.is_visible().unwrap_or(false) && !minimized {
                                let _ = window.hide();
                            } else if let Err(e) = show_main_window(app) {
                                log::warn!("Failed to show main window: {}", e);
                            }
                        }
                    }
                })
                .build(app)?;

            // Main window: hide on close, save/restore position and size
            if let Some(main) = app.get_webview_window("main") {
                let main_clone = main.clone();
                let db_clone = db.clone();
                // Debounced geometry save: Moved/Resized fire on every pixel
                // during drag, but we only persist once the user stops moving
                // the window for 800ms (drag-end behaviour).  This avoids
                // hundreds of DB writes during a single resize/move gesture.
                let save_counter = Arc::new(AtomicU64::new(0));
                let _ = main.on_window_event(move |event| {
                    match event {
                        tauri::WindowEvent::CloseRequested { api, .. } => {
                            api.prevent_close();
                            save_main_window_geometry(&main_clone, &db_clone);
                            let _ = main_clone.hide();
                        }
                        tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
                            if main_clone.is_minimized().unwrap_or(false)
                                || !main_clone.is_visible().unwrap_or(false)
                            {
                                return;
                            }
                            // fetch_add returns the PREVIOUS value, so +1 to get
                            // the value WE just set (checked by the debounce task).
                            let count = save_counter.fetch_add(1, Ordering::SeqCst) + 1;
                            let main = main_clone.clone();
                            let db = db_clone.clone();
                            let counter = save_counter.clone();
                            tauri::async_runtime::spawn(async move {
                                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                                // If counter changed, another event fired during
                                // the wait — the user is still dragging, skip.
                                if counter.load(Ordering::SeqCst) != count {
                                    return;
                                }
                                // 醒来后再次检查可见/最小化/最大化状态，避免最小化期间
                                // 把 Windows 的 (-32000, -32000) 或最大化尺寸写进库里。
                                save_main_window_geometry(&main, &db);
                            });
                        }
                        _ => {}
                    }
                });

                // 标题栏要先于 show 上色：窗口是先 show 出来、webview 才加载完的，
                // 等前端跑起来再变色会先闪一帧白条（见 set_app_theme）。
                // 读不到键时按「跟随系统」——与 DEFAULT_SETTINGS 的默认值一致，
                // 也是 set_app_theme 对未知值的归类。
                let theme = db
                    .get_setting(keys::THEME)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "system".to_string());
                if let Err(e) = set_app_theme(app.handle(), &theme) {
                    log::warn!("Failed to apply window theme at startup: {e}");
                }

                // 静默启动时保持主窗口隐藏（tauri.conf.json 中 visible: false），
                // 几何恢复推迟到首次 show_main_window 时执行（见 MainWindowState）。
                if should_silent_start(&db) {
                    log::info!("Silent start enabled — main window remains hidden");
                } else if let Err(e) = show_main_window(app.handle()) {
                    log::warn!("Failed to show main window at startup: {e}");
                }
            }

            // Detect local proxy (Clash/V2Ray) for updater downloads.
            // Store builds have no updater, so this is compiled out.
            // 放在 logger 之后：探测结果本身就要记日志，之前它在日志里永远是空的。
            #[cfg(not(feature = "store"))]
            detect_and_set_proxy();

            // Start background polling.
            //
            // 没有「基准轮询间隔」这个参数：节奏完全由 market_clock(交易时段) 与
            // 自适应状态机(probe → normal → idle) 决定。历史上曾传过一个
            // refresh_interval 设置值，但 Scheduler 从未引用它 —— 一个在设置表里、
            // 在启动流程里读写、却对行为毫无影响的死键，已连同 `init_defaults` 里的
            // 默认值一起删除。老库里残留的那行无害，不需要清理。
            crate::cache::Scheduler::spawn(
                ds_manager,
                cache,
                db.clone(),
                app.handle().clone(),
            );

            // 启动策略回测增量同步与盘中辅助上下文刷新（延迟 1.5s，不阻塞首屏与首次行情）
            strategy_engine.spawn_background_tasks(app.handle().clone());
            commands::market::spawn_board_tracker(app.handle().clone());

            // Ticker window: save position on move (clamped), restore on startup
            if let Some(ticker) = app.get_webview_window("ticker") {
                let _ = ticker.set_always_on_top(true);

                // Linux/GTK 曾经在这里 `set_resizable(true)`：非 resizable 窗口的
                // min/max 提示会被 GTK 钉成建窗时的同一个值
                // (gtk_window_compute_hints() 里 MAX_SIZE = MIN_SIZE)，之后
                // set_size 只能撑大、收不回去，行情条底部永久多出一截。
                //
                // 现在不需要了：改尺寸一律走 `set_ticker_size`，它「先清提示 →
                // 改尺寸 → 把新尺寸钉回 min/max」。清掉那一步就是上面那个坑的解法，
                // 而钉回去那一步同时把「用户/WM 能拖大拖小」彻底关掉 —— resizable
                // 留着 true 的话，GNOME/Mutter 仍会给这种无边框窗口提供缩放手势
                // （用户实测能拖动大小），锁尺寸必须靠这里两个条件一起成立。
                //
                // 顺序依赖：这一步之后才是首次 set_ticker_size（见下）。

                // Windows：无边框窗口开着原生阴影时，DWM 会在窗口最顶上留 1px
                // 白边（tao 在 Win10 上把 top inset 设成 0，白边正好压在客户区
                // 第一行后面）。底板在 body 上时它被不透明画布盖住，看不出；
                // 现在圆角处的画布是透明的，左上/右上角就会露出这条白边。
                // 行情条的圆角由页面自己画，不需要原生阴影，直接关掉。
                #[cfg(target_os = "windows")]
                {
                    let _ = ticker.set_shadow(false);
                    // 关掉原生阴影后，WM_NCCALCSIZE 不再扣掉 shadow insets，客户区
                    // 会比设定值多出左右/下的一圈。尺寸在下面统一设，必须在
                    // set_shadow(false) 之后，否则会被这圈 inset 覆盖。
                }

                // 先按上次的内容高度建窗，再恢复位置（见 saved_ticker_height）。
                // 顺序有依赖：Windows 上必须在 set_shadow(false) 之后（否则
                // outer 尺寸会多出一圈 inset）。尺寸与 min/max 提示一起在
                // `set_ticker_size` 里落地 —— GTK 那个「旧 max 夹住新高度」的坑
                // 由它「先清提示」解决，所以这里不再需要放开 resizable。
                let initial_ticker_height = saved_ticker_height(&db);
                set_ticker_size(
                    &ticker,
                    window_bounds::ticker_width_for_db(&db),
                    initial_ticker_height,
                );

                // 位置恢复与边界校验只有一个入口（工作区并集钳制）。
                window_bounds::restore_ticker_position(
                    &ticker,
                    &db,
                    initial_ticker_height,
                );

                // 位置/尺寸变化后去抖钳制并落库：macOS/Linux 靠它完成实际钳制，
                // Windows 的拖拽由 WM_MOVING 实时处理，这里负责落库与键盘移动兜底。
                window_bounds::spawn_settle_worker(ticker.clone(), db.clone());

                #[cfg(target_os = "windows")]
                window_bounds::install_move_clamp(&ticker, &db);

                // Restore visibility from last session (config starts hidden).
                // Default to visible unless the user explicitly hid the ticker.
                let ticker_hidden = db
                    .get_setting(keys::TICKER_VISIBLE)
                    .ok()
                    .flatten()
                    .map(|v| v == "0")
                    .unwrap_or(false);
                if ticker_hidden {
                    let _ = ticker.hide();
                } else {
                    let _ = ticker.show();
                }

                // Remove ticker from taskbar at both levels:
                //   set_skip_taskbar  → ITaskbarList::DeleteTab (immediate, one-shot)
                //   apply_tool_window → WS_EX_TOOLWINDOW (survives Explorer restart)
                //
                // 顺序不能反：`show()`/`hide()` 会让 tao 重写 GWL_EXSTYLE，
                // 把新增的工具窗口样式抹掉（见 apply_tool_window_style 的注释）；
                // 而 set_skip_taskbar 走 DeleteTab，要求窗口已经显示过才有效。
                // 所以两句都排在可见性恢复之后。
                if !ticker_hidden {
                    let _ = ticker.set_skip_taskbar(true);
                }
                apply_tool_window_style(&ticker);
            }

            // 老板键：库里存了值才注册。放在窗口都就绪之后，让「按下去要藏的
            // 那个窗口」确定存在。
            hotkey::register_from_db(app.handle());

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::quote::get_quotes,
            commands::quote::get_indices,
            commands::quote::get_depth,
            commands::quote::get_intraday,
            commands::quote::get_kline,
            commands::quote::get_volume_compare,
            commands::quote::get_ticker_turnover_deltas,
            commands::quote::get_historical_intraday,
            commands::watchlist::get_watchlist,
            commands::watchlist::add_watch,
            commands::watchlist::remove_watch,
            commands::watchlist::remove_watch_from_group,
            commands::watchlist::set_watch_groups,
            commands::watchlist::batch_update_watch_groups,
            commands::watchlist::batch_remove_watches,
            commands::watchlist::move_group_member_top,
            commands::watchlist::move_group_member_up,
            commands::watchlist::move_group_member_down,
            commands::watchlist::reorder_group_members,
            commands::watchlist::add_watch_group,
            commands::watchlist::rename_watch_group,
            commands::watchlist::delete_watch_group,
            commands::watchlist::reorder_watch_groups,
            commands::watchlist::search_stocks,
            commands::import::import_watchlist,
            commands::import::save_import_template,
            commands::import::read_spreadsheet,
            commands::settings::get_settings,
            commands::settings::set_setting,
            commands::settings::set_boss_key,
            commands::settings::set_ticker_hotkey,
            commands::settings::switch_datasource,
            commands::settings::list_datasources,
            commands::settings::list_index_pool,
            commands::settings::get_portable_mode,
            commands::settings::is_store_build,
            commands::autostart::get_autostart,
            commands::autostart::set_autostart,
            commands::market::get_market_overview,
            commands::market::get_board_trends,
            commands::market::get_market_summary,
            commands::market::get_overview_interval,
            commands::market::get_benchmark_intraday,
            commands::window::show_main_window,
            commands::window::set_ticker_visible,
            commands::window::set_ticker_size,
            commands::window::set_window_theme,
            commands::window::show_ticker_detail,
            commands::window::resize_ticker_detail,
            commands::window::set_ticker_detail_pinned,
            commands::window::schedule_hide_ticker_detail,
            commands::window::cancel_hide_ticker_detail,
            commands::window::hide_ticker_detail_now,
            commands::window::get_ticker_detail_target,
            commands::window::open_strategy_in_main,
            commands::window::open_stock_detail_in_main,
            commands::window::open_position_in_main,
            commands::window::show_ticker_context_menu,
            commands::window::show_ticker_sort_menu,
            commands::updater::check_update,
            commands::updater::install_update,
            commands::updater::is_trading_session,
            commands::log::log_event,
            commands::sync::sync_get_status,
            commands::sync::sync_login,
            commands::sync::sync_register,
            commands::sync::sync_logout,
            commands::sync::sync_set_auto,
            commands::sync::sync_now,
            commands::sync::sync_pull_overwrite,
            commands::sync::sync_push_overwrite,
            commands::strategy::get_strategy_profiles,
            commands::strategy::refresh_strategy_analysis,
            commands::strategy::get_live_signals,
            commands::strategy::get_stock_strategy_detail,
            commands::strategy::get_positions,
            commands::strategy::upsert_position,
            commands::strategy::delete_position,
        ])
        .run(tauri::generate_context!())
        .expect("Failed to start application");
}

/// Auto-detect local proxy (Clash/V2Ray) and set env vars for updater downloads.
///
/// # Safety
///
/// `std::env::set_var` is NOT thread-safe per Rust's documentation. Call this only
/// from `setup` on the main thread, and keep it BEFORE `Scheduler::spawn` and before
/// the updater's first request (which builds its own proxy-aware client).
///
/// 共享的行情 HTTP client 用 `.no_proxy()` 构建（见 `datasource::shared_client`），
/// 不读这些环境变量，所以把它挪到 `main.show()` 之后是安全的。不要再让行情适配器
/// 在构造时初始化共享 client —— 那会把「代理设置」与「client 构造顺序」重新绑定。
#[cfg(not(feature = "store"))]
fn detect_and_set_proxy() {
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    // Skip if proxy already set
    if std::env::var("HTTPS_PROXY").is_ok()
        || std::env::var("HTTP_PROXY").is_ok()
        || std::env::var("https_proxy").is_ok()
        || std::env::var("http_proxy").is_ok()
    {
        return;
    }

    // 端口按优先级排列。**并行**探测：逐个 connect_timeout 在「端口被防火墙静默
    // 丢弃」的机器上每个都要等满超时 —— 实测 Win10 无代理时 7 个端口串起来是 8 秒。
    // 本地回环上有代理时连接是毫秒级的，150ms 足够区分。
    const PORTS: [u16; 7] = [7890, 10809, 10808, 7891, 1080, 8118, 8080];
    let detected = std::thread::scope(|scope| {
        let handles: Vec<_> = PORTS
            .iter()
            .map(|&port| {
                scope.spawn(move || {
                    let addr = SocketAddr::from(([127, 0, 0, 1], port));
                    TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok()
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(PORTS)
            .find_map(|(handle, port)| handle.join().ok().filter(|ok| *ok).map(|_| port))
    });

    if let Some(port) = detected {
        let proxy = format!("http://127.0.0.1:{}", port);
        std::env::set_var("HTTPS_PROXY", &proxy);
        std::env::set_var("HTTP_PROXY", &proxy);
        // Exclude domestic stock APIs from proxy
        std::env::set_var(
            "NO_PROXY",
            "sinajs.cn,sina.com.cn,gtimg.cn,gu.qq.com,qq.com,eastmoney.com,cls.cn,localhost,127.0.0.1",
        );
        log::info!("[proxy] {} (stock APIs excluded)", proxy);
        return;
    }
    log::info!("[proxy] No local proxy detected");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    /// Unique temp path; no `tempfile` dependency, matching db/mod.rs.
    fn temp_path(tag: &str) -> PathBuf {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "qd-logger-{}-{}-{}-{}",
            tag,
            std::process::id(),
            nanos,
            seq
        ))
    }

    #[test]
    fn writes_to_log_file_when_app_dir_is_writable() {
        let dir = temp_path("ok");
        let loggers = build_loggers(&dir);
        assert_eq!(loggers.len(), 2, "a writable app dir gets file + terminal loggers");
        assert!(
            dir.join("quant-desktop.log").exists(),
            "the log file should have been created"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 建目录或建日志文件失败时必须降级为仅 stderr，而不是 panic：store 构建
    /// 经 MSIX 文件系统虚拟化写盘，启动期 panic 是没有窗口、也没有日志可查的静默崩溃。
    #[test]
    fn falls_back_to_terminal_logger_when_app_dir_is_unwritable() {
        // A path whose parent is a regular file can never be created as a directory.
        let blocker = temp_path("blocked");
        std::fs::write(&blocker, b"not a directory").unwrap();
        let loggers = build_loggers(&blocker.join("data"));
        assert_eq!(loggers.len(), 1, "an unusable app dir must degrade, not panic");
        std::fs::remove_file(&blocker).ok();
    }

    /// 行情条启动高度：没存过时用配置兜底，坏值/越界值必须夹到可用范围。
    /// 这里读错会让窗口以错误高度建出来，前端的长高补偿把行情条往上推。
    #[test]
    fn saved_ticker_height_defaults_and_clamps() {
        let dir = temp_path("ticker-height");
        let db = Database::open(dir.clone()).unwrap();

        assert_eq!(
            saved_ticker_height(&db),
            crate::window_bounds::TICKER_HEIGHT,
            "首次启动没有持久化高度时用配置兜底"
        );

        db.set_setting(keys::TICKER_HEIGHT, "5").unwrap();
        assert_eq!(saved_ticker_height(&db), 24, "过小夹到下限");

        db.set_setting(keys::TICKER_HEIGHT, "9999").unwrap();
        assert_eq!(
            saved_ticker_height(&db),
            crate::window_bounds::TICKER_HEIGHT_MAX,
            "过大夹到上限"
        );

        db.set_setting(keys::TICKER_HEIGHT, "not-a-number").unwrap();
        assert_eq!(
            saved_ticker_height(&db),
            crate::window_bounds::TICKER_HEIGHT,
            "坏值退回配置兜底"
        );

        db.set_setting(keys::TICKER_HEIGHT, "99").unwrap();
        assert_eq!(saved_ticker_height(&db), 99);

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_silent_start_defaults_on_for_missing_and_bad_values() {
        assert!(parse_silent_start(None), "缺键按默认开启");
        assert!(parse_silent_start(Some("1")));
        assert!(!parse_silent_start(Some("0")));
        assert!(parse_silent_start(Some("bogus")), "坏值退回默认开启");
    }

    #[test]
    fn should_silent_start_reads_setting_from_db() {
        let dir = temp_path("silent-start");
        let db = Database::open(dir.clone()).unwrap();

        assert!(should_silent_start(&db), "新库默认开启静默启动");

        db.set_setting(keys::SILENT_START, "0").unwrap();
        assert!(!should_silent_start(&db));

        db.set_setting(keys::SILENT_START, "1").unwrap();
        assert!(should_silent_start(&db));

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stock_boards_only_extend_a_share_popovers() {
        let mut target = TickerDetailTarget {
            kind: "stock".into(), code: "sz300750".into(), market: "CN".into(), name: String::new(),
        };
        for dual in [false, true] {
            let (w, h) = ticker_detail_size_for(dual);
            assert_eq!(stock_detail_size(&target, dual, true), (w, h + 220));
            assert_eq!(stock_detail_size(&target, dual, false), (w, h + 36));
        }
        target.kind = "index".into();
        assert_eq!(stock_detail_size(&target, true, true), ticker_detail_size_for(true));
        target.kind = "stock".into();
        target.code = "sh510300".into();
        assert_eq!(stock_detail_size(&target, false, true), ticker_detail_size_for(false));
    }

    #[test]
    fn parse_ticker_detail_dual_defaults_on_for_missing_and_bad_values() {
        assert!(parse_ticker_detail_dual(None), "缺键按默认双图");
        assert!(parse_ticker_detail_dual(Some("1")));
        assert!(!parse_ticker_detail_dual(Some("0")));
        assert!(parse_ticker_detail_dual(Some("bogus")), "坏值退回默认双图");
        assert_eq!(
            ticker_detail_size_for(true),
            (TICKER_DETAIL_DUAL_WIDTH, TICKER_DETAIL_DUAL_HEIGHT)
        );
        assert_eq!(
            ticker_detail_size_for(false),
            (TICKER_DETAIL_SINGLE_WIDTH, TICKER_DETAIL_SINGLE_HEIGHT)
        );
        assert_eq!(
            ticker_detail_overview_size(5),
            (
                TICKER_DETAIL_OVERVIEW_WIDTH,
                TICKER_DETAIL_OVERVIEW_HEIGHT_COMPACT
            )
        );
        assert_eq!(
            ticker_detail_overview_size(10),
            (
                TICKER_DETAIL_OVERVIEW_WIDTH,
                TICKER_DETAIL_OVERVIEW_HEIGHT_EXPANDED
            )
        );
    }

    #[test]
    fn should_ticker_detail_dual_reads_setting_from_db() {
        let dir = temp_path("ticker-detail-dual");
        let db = Database::open(dir.clone()).unwrap();

        assert!(should_ticker_detail_dual(&db), "新库默认启用双图浮窗");

        db.set_setting(keys::TICKER_HOVER_DETAIL_DUAL, "0").unwrap();
        assert!(!should_ticker_detail_dual(&db));

        db.set_setting(keys::TICKER_HOVER_DETAIL_DUAL, "1").unwrap();
        assert!(should_ticker_detail_dual(&db));

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod repo_invariants {
    use std::path::{Path, PathBuf};

    fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let entries = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", dir.display()));
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    fn strip_test_module(src: &str) -> &str {
        let mut offset = 0;
        for line in src.split_inclusive('\n') {
            let trimmed = line.trim_start();
            if trimmed.starts_with("#[cfg(test)]") || trimmed.starts_with("#[cfg(all(test,") {
                return &src[..offset];
            }
            offset += line.len();
        }
        src
    }

    /// Strip `//` and nested `/* ... */` comments while preserving string literals.
    /// When `mask_strings` is true, string literal contents are replaced with spaces
    /// (keeping quotes intact) so code-pattern scans never match text inside logs.
    fn scan_rust_code(src: &str, mask_strings: bool) -> String {
        let bytes = src.as_bytes();
        let mut out = String::with_capacity(src.len());
        let mut i = 0;

        while i < bytes.len() {
            let b = bytes[i];
            let next = bytes.get(i + 1).copied();

            // Line comment
            if b == b'/' && next == Some(b'/') {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            // Block comment (supports nesting)
            if b == b'/' && next == Some(b'*') {
                i += 2;
                let mut depth = 1usize;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        if bytes[i] == b'\n' {
                            out.push('\n');
                        }
                        i += 1;
                    }
                }
                continue;
            }
            // Raw string literal: r"..." or r#"..."# (including br"...")
            if b == b'r'
                && (i == 0
                    || !matches!(bytes[i - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_')
                    || bytes[i - 1] == b'b')
            {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] == b'#' {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'"') {
                    let hashes = j - (i + 1);
                    let closing: Vec<u8> = std::iter::once(b'"')
                        .chain(std::iter::repeat(b'#').take(hashes))
                        .collect();
                    if mask_strings {
                        out.push('r');
                        for _ in 0..hashes {
                            out.push('#');
                        }
                        out.push('"');
                    } else {
                        out.push_str(&src[i..=j]);
                    }
                    i = j + 1;
                    while i < bytes.len() {
                        if bytes[i..].starts_with(&closing) {
                            if mask_strings {
                                out.push('"');
                                for _ in 0..hashes {
                                    out.push('#');
                                }
                            } else {
                                out.push_str(&src[i..i + closing.len()]);
                            }
                            i += closing.len();
                            break;
                        }
                        let ch = src[i..].chars().next().unwrap();
                        if !mask_strings || ch == '\n' {
                            out.push(ch);
                        } else {
                            out.push(' ');
                        }
                        i += ch.len_utf8();
                    }
                    continue;
                }
            }
            // Normal string literal
            if b == b'"' {
                out.push('"');
                i += 1;
                while i < bytes.len() {
                    let ch = src[i..].chars().next().unwrap();
                    if ch == '\\' {
                        let esc_len = ch.len_utf8();
                        if let Some(escaped) = src[i + esc_len..].chars().next() {
                            if mask_strings {
                                out.push_str(if escaped == '\n' { "\n" } else { "  " });
                            } else {
                                out.push(ch);
                                out.push(escaped);
                            }
                            i += esc_len + escaped.len_utf8();
                            continue;
                        }
                    }
                    if ch == '"' {
                        out.push('"');
                        i += 1;
                        break;
                    }
                    if !mask_strings || ch == '\n' {
                        out.push(ch);
                    } else {
                        out.push(' ');
                    }
                    i += ch.len_utf8();
                }
                continue;
            }
            // Character literal (ignore lifetimes like 'a / 'static)
            if b == b'\'' {
                let rest = &src[i..];
                let mut chars = rest.chars();
                chars.next(); // opening '
                if let Some(c1) = chars.next() {
                    if c1 == '\\' {
                        if let Some(c2) = chars.next() {
                            if chars.next() == Some('\'') {
                                let len = 1 + c1.len_utf8() + c2.len_utf8() + 1;
                                out.push_str(&src[i..i + len]);
                                i += len;
                                continue;
                            }
                        }
                    } else if chars.next() == Some('\'') {
                        let len = 1 + c1.len_utf8() + 1;
                        out.push_str(&src[i..i + len]);
                        i += len;
                        continue;
                    }
                }
            }

            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    fn has_raw_setting_key_call(code_without_comments_or_strings: &str) -> bool {
        let targets = ["get_setting", "set_setting", "delete_setting"];
        let bytes = code_without_comments_or_strings.as_bytes();
        for target in targets {
            let mut search_from = 0;
            while let Some(rel_idx) = code_without_comments_or_strings[search_from..].find(target) {
                let start = search_from + rel_idx;
                let end = start + target.len();
                let prev_is_ident = start > 0
                    && matches!(
                        bytes[start - 1],
                        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_'
                    );
                if !prev_is_ident {
                    let mut j = end;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if bytes.get(j) == Some(&b'(') {
                        j += 1;
                        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if bytes.get(j) == Some(&b'"') {
                            return true;
                        }
                    }
                }
                search_from = end;
            }
        }
        false
    }

    #[test]
    fn settings_calls_use_db_keys_constants() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        files.sort();

        let mut offenders = Vec::new();
        for file in files {
            let raw = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", file.display()));
            let non_test = strip_test_module(&raw);
            let code = scan_rust_code(non_test, true);
            if has_raw_setting_key_call(&code) {
                let rel = file.strip_prefix(&src_dir).unwrap_or(&file);
                offenders.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        assert!(
            offenders.is_empty(),
            "raw string literal passed to get_setting/set_setting/delete_setting in: {:?}",
            offenders
        );
    }

    #[test]
    fn ticker_bounds_only_use_window_bounds() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        files.sort();

        for file in files {
            let rel = file
                .strip_prefix(&src_dir)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            let raw = std::fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", file.display()));
            let non_test = strip_test_module(&raw);
            let code = scan_rust_code(non_test, true);
            let count = code.matches(".primary_monitor()").count();
            if count == 0 {
                continue;
            }
            if rel == "lib.rs" {
                assert!(
                    count <= 1,
                    "lib.rs must call .primary_monitor() at most once (found {count})"
                );
            } else {
                assert_eq!(
                    rel, "window_bounds.rs",
                    ".primary_monitor() is only allowed in window_bounds.rs and lib.rs (found {count} in {rel})"
                );
            }
        }
    }

    #[test]
    fn switch_datasource_persists_before_switching() {
        let settings_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/commands/settings.rs");
        let raw = std::fs::read_to_string(&settings_path).unwrap();
        let code = scan_rust_code(&raw, false);
        let fn_start = code
            .find("pub fn switch_datasource")
            .expect("switch_datasource not found");
        let rest = &code[fn_start..];
        let fn_body = rest
            .find("\n#[tauri::command]")
            .map(|end| &rest[..end])
            .unwrap_or(rest);

        let persist_idx = fn_body
            .find("db.set_setting(crate::db::keys::ACTIVE_DATASOURCE")
            .expect("switch_datasource must persist ACTIVE_DATASOURCE via db::keys");
        let switch_idx = fn_body
            .find("manager.set_active(")
            .expect("switch_datasource must call manager.set_active(");
        assert!(
            persist_idx < switch_idx,
            "switch_datasource must persist ACTIVE_DATASOURCE before switching manager"
        );
    }

    #[test]
    fn linux_backend_fallback_list_and_startup_order() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let linux_raw = std::fs::read_to_string(manifest_dir.join("src/linux_backend.rs")).unwrap();
        let linux_code = scan_rust_code(strip_test_module(&linux_raw), false);
        assert!(
            linux_code.contains(r#".env("GDK_BACKEND", "x11,wayland")"#),
            "linux_backend.rs must set GDK_BACKEND to \"x11,wayland\""
        );
        assert!(
            !linux_code.contains(r#".env("GDK_BACKEND", "x11")"#),
            "linux_backend.rs must not set bare GDK_BACKEND=\"x11\""
        );

        let lib_raw = std::fs::read_to_string(manifest_dir.join("src/lib.rs")).unwrap();
        let lib_code = scan_rust_code(strip_test_module(&lib_raw), false);
        let run_start = lib_code.find("pub fn run()").expect("pub fn run() not found");
        let run_body = &lib_code[run_start..];
        let backend_idx = run_body
            .find("linux_backend::")
            .expect("run() must call linux_backend:: before Tauri Builder");
        let builder_idx = run_body
            .find("tauri::Builder::default()")
            .expect("tauri::Builder::default() not found in run()");
        assert!(
            backend_idx < builder_idx,
            "linux_backend:: must be called before tauri::Builder::default() in run()"
        );
    }

    #[test]
    fn tauri_conf_ticker_width_matches_constant() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("failed to parse tauri.conf.json");
        let windows = conf["app"]["windows"]
            .as_array()
            .expect("app.windows must be an array");
        let ticker = windows
            .iter()
            .find(|w| w["label"].as_str() == Some("ticker"))
            .expect("ticker window missing from tauri.conf.json");
        assert_eq!(
            ticker["width"].as_u64(),
            Some(crate::window_bounds::TICKER_WIDTH as u64),
            "ticker window width in tauri.conf.json must match window_bounds::TICKER_WIDTH"
        );
    }
}
