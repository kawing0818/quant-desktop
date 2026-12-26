// window_bounds.rs — 行情条位置边界管理。
//
// 边界是「显示器工作区」而不是显示器矩形：Windows 任务栏、macOS 菜单栏/Dock、
// Linux 面板都会让 `work_area` 小于 `size`，按工作区钳制就同时解决了遮挡问题。
// 多显示器之间允许窗口骑在交界上，只要矩形被**所有工作区的并集**完整覆盖 ——
// 这是「能顺利跨屏」与「整条永远可见」之间的平衡。
//
// 本模块只管几何与调用时机；平台差异只在「从哪拿工作区」和「什么时候调用」。

use crate::db::{keys, Database};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkArea {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// 工作区右下角的默认边距（物理像素）。
const DEFAULT_MARGIN: i32 = 10;

/// Ticker window default dimensions (logical pixels — keep in sync with
/// `tauri.conf.json` → `app.windows[ticker]` and `SPARKLINE_CANVAS_WIDTH`;
/// the frontend no longer carries a width constant).
///
/// 宽度按内容配平：内边距 16 + 文字列 108 + 图前间距 8 + 分时图 88 = 220。
/// 文字列（名称 / 价格 + 涨跌）吃掉剩余宽度；再窄会截长名称、再把涨跌条挤出
/// 右缘，再宽只会在文字与图之间多出一块空白。
///
/// The ticker's height is only a first-launch fallback: the frontend measures the
/// real content height, calls `set_ticker_size`, and persists it to the internal
/// `ticker_height` setting (see `useTickerWindowHeight.ts`). Startup and
/// `set_ticker_visible` restore that saved height before restoring the window
/// position, so the bottom-edge anchor never mistakes a size change for a move.
///
/// Consumers needing *physical* pixels (e.g. `window_bounds` sizing) must
/// multiply by the relevant monitor's `scale_factor()` — the raw value
/// undersizes the window at DPI ≠ 100%.
pub const TICKER_WIDTH_NARROW: u32 = 248;
pub const TICKER_WIDTH_COMFORT: u32 = 324;
pub const TICKER_WIDTH: u32 = 324;
const _: () = assert!(TICKER_WIDTH == TICKER_WIDTH_COMFORT);
pub const TICKER_HEIGHT: u32 = 40;
/// 行情条窗口逻辑高度上限（兼容最多 20 条 + 迷你分时 + 均线副行 + 市场概览）。
pub const TICKER_HEIGHT_MAX: u32 = 1200;

/// 按宽度档位解析行情条逻辑宽度：仅 `"narrow"` 用窄版 248px，其余（含缺键/坏值）默认舒适版 324px。
pub(crate) fn ticker_width_for_mode(raw: Option<&str>) -> u32 {
    match raw {
        Some("narrow") => TICKER_WIDTH_NARROW,
        _ => TICKER_WIDTH_COMFORT,
    }
}

/// 从数据库读取 `ticker_width_mode` 并解析为行情条逻辑宽度。
pub(crate) fn ticker_width_for_db(db: &Database) -> u32 {
    let raw = db.get_setting(keys::TICKER_WIDTH_MODE).ok().flatten();
    ticker_width_for_mode(raw.as_deref())
}

pub(crate) fn work_area_of(monitor: &tauri::Monitor) -> WorkArea {
    let wa = monitor.work_area();
    WorkArea {
        x: wa.position.x,
        y: wa.position.y,
        w: wa.size.width,
        h: wa.size.height,
    }
}

/// 当前所有显示器的工作区。取不到时返回空表，调用方必须把空表当成「无法判定」。
pub(crate) fn work_areas(window: &tauri::WebviewWindow) -> Vec<WorkArea> {
    match window.available_monitors() {
        Ok(monitors) => monitors.iter().map(work_area_of).collect(),
        Err(e) => {
            log::warn!("[bounds] 读取显示器列表失败: {e}");
            Vec::new()
        }
    }
}

/// 主窗口最小合法客户区尺寸（物理像素），低于此值视为异常存档（如最小化缩略尺寸）。
pub(crate) const MAIN_MIN_WIDTH: u32 = 400;
pub(crate) const MAIN_MIN_HEIGHT: u32 = 300;

/// 恢复主窗口几何的决策结果（纯数据，便于单测）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MainWindowPlan {
    /// 物理像素的客户区尺寸；`None` 表示使用 `tauri.conf.json` 默认逻辑尺寸。
    pub size: Option<(u32, u32)>,
    /// 物理像素的窗口外框左上角；`None` 表示居中显示。
    pub position: Option<(i32, i32)>,
    /// 恢复位置与尺寸后是否最大化。
    pub maximized: bool,
}

/// 判断主窗口位置在所有显示器工作区内是否可达，并返回水平重叠最大的宿主工作区。
///
/// 与行情条不同，主窗口允许贴边或轻微探出屏幕，只要顶部标题栏仍落在某块工作区
/// 纵向可用区间内且水平有足够抓手（>= min(w, 120)px）即可，避免副屏负坐标或
/// Windows 贴左边的 `-7px` 隐形边框被误判为越界。
fn find_host_work_area(
    pos: (i32, i32),
    size: (u32, u32),
    areas: &[WorkArea],
) -> Option<WorkArea> {
    let x = pos.0 as i64;
    let y = pos.1 as i64;
    let w = size.0.max(MAIN_MIN_WIDTH) as i64;
    let min_h_overlap = w.min(120);

    let mut best: Option<(WorkArea, i64)> = None;
    for &a in areas {
        let ax = a.x as i64;
        let ay = a.y as i64;
        let aw = a.w as i64;
        let ah = a.h as i64;

        let h_overlap = (x + w).min(ax + aw) - x.max(ax);
        if h_overlap < min_h_overlap {
            continue;
        }
        // 允许 Windows 顶部隐形边框最多越界 16px，同时要求标题栏未沉到任务栏下方。
        if y < ay - 16 || y > ay + ah - 40 {
            continue;
        }
        if best.map_or(true, |(_, best_ov)| h_overlap > best_ov) {
            best = Some((a, h_overlap));
        }
    }
    best.map(|(a, _)| a)
}

/// 决定主窗口启动首次显示时要应用的尺寸、位置与最大化状态。
///
/// - 按**所有显示器工作区**校验位置（支持左/右/上/下副屏及负坐标）；
/// - 位置失效（如拔掉副屏或最小化残留 `-32000`）时退回居中，但仍保留合法尺寸；
/// - 存档尺寸大于宿主工作区（如换小屏或老版本 `outer_size` 残留）时夹到工作区上限，
///   而不是整组丢弃重置为默认值。
pub(crate) fn resolve_main_window_geometry(
    saved_size: Option<(u32, u32)>,
    saved_pos: Option<(i32, i32)>,
    was_maximized: bool,
    areas: &[WorkArea],
    primary: Option<WorkArea>,
) -> MainWindowPlan {
    let valid_size = saved_size.filter(|&(w, h)| w >= MAIN_MIN_WIDTH && h >= MAIN_MIN_HEIGHT);

    if areas.is_empty() {
        let position = saved_pos.filter(|&(x, y)| x.abs() < 30_000 && y.abs() < 30_000);
        return MainWindowPlan {
            size: valid_size,
            position,
            maximized: was_maximized,
        };
    }

    let probe_size = valid_size.unwrap_or((1388, 1009));
    let host = saved_pos.and_then(|pos| find_host_work_area(pos, probe_size, areas));
    let (position, target_area) = match (saved_pos, host) {
        (Some(pos), Some(area)) => (Some(pos), area),
        _ => (None, primary.unwrap_or(areas[0])),
    };

    let size = valid_size.map(|(w, h)| {
        let clamped_w = w.min(target_area.w).max(MAIN_MIN_WIDTH.min(target_area.w));
        let clamped_h = h.min(target_area.h).max(MAIN_MIN_HEIGHT.min(target_area.h));
        (clamped_w, clamped_h)
    });

    MainWindowPlan {
        size,
        position,
        maximized: was_maximized,
    }
}

fn read_saved_position(db: &Database) -> Option<(i32, i32)> {
    let x = db.get_setting(keys::TICKER_X).ok().flatten()?;
    let y = db.get_setting(keys::TICKER_Y).ok().flatten()?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// 设置值解析：只有 "0" 关闭，缺键与坏值都按开启。
///
/// 拆出来是为了能测「缺键」这一条 —— `Database::open` 会用 `init_defaults`
/// 把新键写进库，直接拿库测永远走不到 `None` 分支。
fn keep_in_screen_value(raw: Option<&str>) -> bool {
    raw.map(|v| v != "0").unwrap_or(true)
}

/// 是否把行情条限制在工作区内（设置项 `ticker_keep_in_screen`）。
///
/// 缺键/坏值按「限制」处理：这是 1.7.2 起的默认行为，不能让旧库因为读不到
/// 这个新键而突然允许把行情条拖丢。前端 `parseBool(..., true)` 的口径一致。
pub(crate) fn keep_in_screen(db: &Database) -> bool {
    let raw = db.get_setting(keys::TICKER_KEEP_IN_SCREEN).ok().flatten();
    keep_in_screen_value(raw.as_deref())
}

/// Win32 拖拽钩子的运行时开关。
///
/// 钩子跑在 UI 线程的模态移动循环里、每帧触发，不能在里面查 SQLite；启动时由
/// `install_move_clamp` 写入，设置变更时由 `on_setting_changed` 同步。
#[cfg(target_os = "windows")]
static MOVE_CLAMP_ENABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);

/// 设置变更时的运行时同步。
///
/// 只有 Win32 拖拽钩子需要镜像（它读不到库）；启动/显示时的恢复与去抖落库都
/// 直接读库，非 Windows 平台这里因此是空操作。
pub(crate) fn on_setting_changed(key: &str, value: &str) {
    #[cfg(target_os = "windows")]
    if key == keys::TICKER_KEEP_IN_SCREEN {
        MOVE_CLAMP_ENABLED.store(
            value != "0",
            std::sync::atomic::Ordering::Relaxed,
        );
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (key, value);
    }
}

fn save_position(db: &Database, pos: (i32, i32)) {
    if let Err(e) = db.set_setting(keys::TICKER_X, &pos.0.to_string()) {
        log::warn!("[bounds] 保存 ticker_x 失败: {e}");
    }
    if let Err(e) = db.set_setting(keys::TICKER_Y, &pos.1.to_string()) {
        log::warn!("[bounds] 保存 ticker_y 失败: {e}");
    }
}

/// 在物理坐标系里找离 `point` 最近的显示器，返回它的缩放系数。
///
/// 不用 `WebviewWindow::monitor_from_point`：tao 在 Windows 上按物理像素解释
/// 该点，在 macOS/Linux 上按逻辑像素解释（tao 的 monitor position 是逻辑坐标
/// 乘 scale_factor 得到的物理值），跨平台口径不一致。这里统一用
/// `Monitor::position()/size()` 的物理矩形自己算距离。
fn nearest_monitor_scale(window: &tauri::WebviewWindow, point: (i32, i32)) -> Option<f64> {
    let monitors = window.available_monitors().ok()?;
    monitors
        .iter()
        .map(|m| {
            let pos = m.position();
            let size = m.size();
            let dx = axis_distance(
                point.0 as i64,
                pos.x as i64,
                pos.x as i64 + size.width as i64,
            );
            let dy = axis_distance(
                point.1 as i64,
                pos.y as i64,
                pos.y as i64 + size.height as i64,
            );
            (m.scale_factor(), dx * dx + dy * dy)
        })
        .min_by(|a, b| a.1.cmp(&b.1))
        .map(|(scale, _)| scale)
}

fn axis_distance(value: i64, lo: i64, hi: i64) -> i64 {
    if value < lo {
        lo - value
    } else if value > hi {
        value - hi
    } else {
        0
    }
}

/// 恢复目标：优先钳制存档；没有存档或存档不可用时退回主屏工作区右下角。
///
/// `keep_in_screen == false` 时原样恢复存档（允许停在屏幕外），没有存档才走
/// 默认右下角。拆成纯函数是为了可测：这是 `restore_ticker_position` 里唯一的
/// 决策分支。
fn resolve_restore_target(
    saved: Option<(i32, i32)>,
    size: (u32, u32),
    areas: &[WorkArea],
    primary: Option<WorkArea>,
    keep_in_screen: bool,
) -> Option<(i32, i32)> {
    if !keep_in_screen {
        if let Some(pos) = saved {
            return Some(pos);
        }
    }
    if areas.is_empty() {
        return None;
    }
    if let Some(pos) = saved {
        if let Some(clamped) = clamp_rect(pos, size, areas) {
            return Some(clamped);
        }
    }
    let area = primary.or_else(|| areas.first().copied())?;
    Some(bottom_right_in(&area, size, DEFAULT_MARGIN))
}

/// 启动 / 显示行情条时的位置恢复（唯一入口）。
///
/// 存档越界（显示器被拔掉、分辨率变化、负坐标布局变化）时钳回工作区并集；
/// 完全不可用时退回主显示器工作区右下角。位置确实变化时写回库，避免下次
/// 显示继续拿一个非法存档来校验。
pub(crate) fn restore_ticker_position(
    window: &tauri::WebviewWindow,
    db: &Database,
    logical_height: u32,
) {
    let saved = read_saved_position(db);
    let keep = keep_in_screen(db);

    let areas = work_areas(window);
    // 关闭「限制在屏幕内」且已有存档时，不需要工作区信息也能恢复 —— 存档
    // 本身就是物理坐标，原样设回去即可。只有缺存档、要算默认右下角时才依赖显示器。
    if areas.is_empty() && (keep || saved.is_none()) {
        log::warn!("[bounds] 读不到显示器信息，保持行情条当前位置");
        return;
    }

    // 物理尺寸必须按「目标显示器」的缩放算：启动时窗口还在默认位置（通常是
    // 主屏），用 window.scale_factor() 会把 220 逻辑像素按错误的 DPI 折算，
    // 在混合缩放的多屏布局里把贴着边界的存档往内挤一截，且挤完还会写回库。
    // 目标显示器由存档坐标在物理坐标系里最近的那块决定；没有存档时用主屏
    // （默认位置就在主屏右下角）。
    let scale = saved
        .and_then(|p| nearest_monitor_scale(window, p))
        .or_else(|| {
            window
                .primary_monitor()
                .ok()
                .flatten()
                .map(|m| m.scale_factor())
        })
        .or_else(|| {
            window
                .current_monitor()
                .ok()
                .flatten()
                .map(|m| m.scale_factor())
        })
        .unwrap_or_else(|| window.scale_factor().unwrap_or(1.0));
    let logical_width = ticker_width_for_db(db);
    let size = (
        (logical_width as f64 * scale).round().max(1.0) as u32,
        (logical_height as f64 * scale).round().max(1.0) as u32,
    );

    let primary = window
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| work_area_of(&m));
    let Some(target) = resolve_restore_target(saved, size, &areas, primary, keep) else {
        return;
    };

    if saved != Some(target) {
        log::info!("[bounds] 行情条位置 {:?} -> {:?}", saved, target);
    }
    if let Err(e) = window.set_position(tauri::PhysicalPosition::new(target.0, target.1)) {
        log::warn!("[bounds] 设置行情条位置失败: {e}");
        return;
    }
    // 只在位置确实变化时写库：显示一次就写两行 SQLite 没有必要，也和
    // `clamp_and_save` 的去重口径保持一致。
    if saved != Some(target) {
        save_position(db, target);
    }
}

/// 把当前窗口钳回工作区并落库；返回落库后的位置。幂等。
///
/// 关闭「限制在屏幕内」时不做钳制，但仍保存当前位置 —— 允许拖出屏幕不等于
/// 不记忆位置，否则每次重启都会跳回默认右下角。
///
/// 保存前先读库比较，避免「钳制触发 Moved → 再钳制」这轮重复写。
pub(crate) fn clamp_and_save(
    window: &tauri::WebviewWindow,
    db: &Database,
) -> Option<(i32, i32)> {
    let pos = window.outer_position().ok()?;
    let current = (pos.x, pos.y);
    let target = if keep_in_screen(db) {
        let size = window.outer_size().ok()?;
        let areas = work_areas(window);
        if areas.is_empty() {
            return None;
        }
        clamp_rect(current, (size.width, size.height), &areas)?
    } else {
        current
    };
    if target != current {
        if let Err(e) = window.set_position(tauri::PhysicalPosition::new(target.0, target.1)) {
            log::warn!("[bounds] 钳制行情条位置失败: {e}");
            return None;
        }
        log::debug!("[bounds] 行情条位置 {:?} -> {:?}", current, target);
    }
    if read_saved_position(db) != Some(target) {
        save_position(db, target);
    }
    Some(target)
}

#[derive(Debug, Clone, Copy)]
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

fn area_rect(a: &WorkArea) -> Rect {
    Rect {
        x: a.x as i64,
        y: a.y as i64,
        w: a.w as i64,
        h: a.h as i64,
    }
}

/// 把窗口矩形钳回「所有工作区的并集」内，返回位移最小的左上角。
///
/// 已完整可见时原样返回（包括骑在两块相邻显示器交界上的情况）；
/// 没有任何可行解（没有显示器，或窗口比所有工作区都大）时：
/// - 没有显示器 → `None`；
/// - 窗口过大 → 返回重叠面积最大者的左上角，至少锚在可见区域。
pub(crate) fn clamp_rect(
    pos: (i32, i32),
    size: (u32, u32),
    areas: &[WorkArea],
) -> Option<(i32, i32)> {
    if areas.is_empty() {
        return None;
    }
    let rect = Rect {
        x: pos.0 as i64,
        y: pos.1 as i64,
        w: size.0 as i64,
        h: size.1 as i64,
    };
    if rect.w <= 0 || rect.h <= 0 {
        return Some(pos);
    }
    if covered(rect, areas) {
        return Some(pos);
    }

    // 最小修正一定发生在某条显示器边界上：把候选位移限制为「0 或与某条边对齐」。
    let mut xs = vec![rect.x];
    let mut ys = vec![rect.y];
    for a in areas {
        let r = area_rect(a);
        xs.push(r.x);
        xs.push(r.x + r.w - rect.w);
        ys.push(r.y);
        ys.push(r.y + r.h - rect.h);
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();

    let mut best: Option<((i32, i32), i64)> = None;
    for &x in &xs {
        for &y in &ys {
            let candidate = Rect { x, y, ..rect };
            if !covered(candidate, areas) {
                continue;
            }
            let dx = x - rect.x;
            let dy = y - rect.y;
            let cost = dx * dx + dy * dy;
            if best.map_or(true, |(_, c)| cost < c) {
                best = Some(((x as i32, y as i32), cost));
            }
        }
    }
    if let Some((p, _)) = best {
        return Some(p);
    }

    let mut best_overlap = 0i64;
    let mut fallback = (areas[0].x, areas[0].y);
    for a in areas {
        let overlap = overlap_area(rect, a);
        if overlap > best_overlap {
            best_overlap = overlap;
            fallback = (a.x, a.y);
        }
    }
    Some(fallback)
}

/// 精确判断矩形是否被工作区并集完整覆盖。
///
/// 按所有 x 边界切成条带，每个条带内任取一点检查 y 区间的并集是否覆盖
/// `[top, bottom]` —— 条带内每块工作区要么整段覆盖、要么完全不覆盖，所以
/// 取条带左端点就足够，不需要采样。
fn covered(rect: Rect, areas: &[WorkArea]) -> bool {
    let left = rect.x;
    let right = rect.x + rect.w;
    let top = rect.y;
    let bottom = rect.y + rect.h;

    let mut xs = vec![left, right];
    for a in areas {
        let r = area_rect(a);
        if r.x + r.w > left && r.x < right {
            xs.push(r.x.clamp(left, right));
            xs.push((r.x + r.w).clamp(left, right));
        }
    }
    xs.sort_unstable();
    xs.dedup();

    for pair in xs.windows(2) {
        let strip_left = pair[0];
        if pair[1] <= strip_left {
            continue;
        }
        let mut spans: Vec<(i64, i64)> = areas
            .iter()
            .map(area_rect)
            .filter(|r| r.x <= strip_left && strip_left < r.x + r.w)
            .map(|r| (r.y, r.y + r.h))
            .collect();
        if spans.is_empty() {
            return false;
        }
        spans.sort_unstable();
        // cursor 式区间合并：从 top 开始逐段向前推进。完全落在 cursor 之下的
        // span 跳过；只在下一次起点已超过 cursor（且尚未到 bottom）时才是空洞。
        // 先判断 cursor >= bottom 再检查间隙，已覆盖的矩形不会被上方无关 span 判死。
        let mut cursor = top;
        for &(span_top, span_bottom) in &spans {
            if cursor >= bottom {
                break;
            }
            if span_bottom <= cursor {
                continue;
            }
            if span_top > cursor {
                return false;
            }
            cursor = cursor.max(span_bottom);
        }
        if cursor < bottom {
            return false;
        }
    }
    true
}

fn overlap_area(rect: Rect, a: &WorkArea) -> i64 {
    let r = area_rect(a);
    let left = rect.x.max(r.x);
    let right = (rect.x + rect.w).min(r.x + r.w);
    let top = rect.y.max(r.y);
    let bottom = (rect.y + rect.h).min(r.y + r.h);
    if right <= left || bottom <= top {
        0
    } else {
        (right - left) * (bottom - top)
    }
}

/// 工作区右下角、向内留 `margin` 的默认位置（首启与存档全失效时用）。
fn bottom_right_in(area: &WorkArea, size: (u32, u32), margin: i32) -> (i32, i32) {
    let max_x = area.x as i64 + area.w as i64 - size.0 as i64;
    let max_y = area.y as i64 + area.h as i64 - size.1 as i64;
    (
        (max_x - margin as i64).max(area.x as i64) as i32,
        (max_y - margin as i64).max(area.y as i64) as i32,
    )
}

/// 悬浮详情窗相对锚点窗口（行情条）的智能定位（物理像素）。
///
/// - 竖条行情条（高度 >= 120px）：优先贴在行情条**左侧**（靠右停靠时）或**右侧**（靠左停靠时），
///   与行情条底缘对齐，视线与鼠标横移最短；两侧都放不下时再退回上方 / 下方。
/// - 极矮单行条（高度 < 120px）：沿用上方 → 下方 → 左侧 → 右侧优先级。
/// 每个方向都先按锚点对齐并沿垂直轴夹入所在工作区，只要整块浮窗被工作区并集
/// 完整覆盖即采用 —— 保证不遮挡行情条、也不超出屏幕或钻进任务栏。
#[cfg(test)]
pub(crate) fn resolve_popover_position(
    anchor_pos: (i32, i32),
    anchor_size: (u32, u32),
    popup_size: (u32, u32),
    areas: &[WorkArea],
    gap: i32,
) -> Option<(i32, i32)> {
    resolve_popover_position_aligned(anchor_pos, anchor_size, popup_size, areas, gap, false)
}

pub(crate) fn resolve_popover_position_aligned(
    anchor_pos: (i32, i32),
    anchor_size: (u32, u32),
    popup_size: (u32, u32),
    areas: &[WorkArea],
    gap: i32,
    align_top: bool,
) -> Option<(i32, i32)> {
    if areas.is_empty() {
        return None;
    }
    let ax = anchor_pos.0 as i64;
    let ay = anchor_pos.1 as i64;
    let aw = anchor_size.0 as i64;
    let ah = anchor_size.1 as i64;
    let pw = popup_size.0 as i64;
    let ph = popup_size.1 as i64;
    let g = gap as i64;

    // 找包含锚点中心（或离它最近）的工作区，用作水平/垂直对齐的参考边界。
    let cx = ax + aw / 2;
    let cy = ay + ah / 2;
    let host = areas
        .iter()
        .min_by_key(|a| {
            let dx = axis_distance(cx, a.x as i64, a.x as i64 + a.w as i64);
            let dy = axis_distance(cy, a.y as i64, a.y as i64 + a.h as i64);
            dx * dx + dy * dy
        })
        .copied()?;

    let host_right = host.x as i64 + host.w as i64;
    let host_bottom = host.y as i64 + host.h as i64;

    // 上/下摆放时优先与锚点右缘对齐（默认右下角时视觉最稳），再夹进工作区水平范围。
    let align_x = (ax + aw - pw).clamp(host.x as i64, (host_right - pw).max(host.x as i64));
    // 左/右摆放时：市场概览位于行情条顶部，优先与锚点顶缘对齐；个股默认与锚点底缘对齐。
    let preferred_y = if align_top { ay } else { ay + ah - ph };
    let align_y = preferred_y.clamp(host.y as i64, (host_bottom - ph).max(host.y as i64));

    let left_pos = (ax - pw - g, align_y);
    let right_pos = (ax + aw + g, align_y);
    let above_pos = (align_x, ay - ph - g);
    let below_pos = (align_x, ay + ah + g);

    let prefer_side = ah >= 120;
    let host_mid_x = host.x as i64 + host.w as i64 / 2;
    let candidates = if prefer_side {
        if cx >= host_mid_x {
            [left_pos, right_pos, above_pos, below_pos]
        } else {
            [right_pos, left_pos, above_pos, below_pos]
        }
    } else {
        [above_pos, below_pos, left_pos, right_pos]
    };

    for (x, y) in candidates {
        let rect = Rect { x, y, w: pw, h: ph };
        if covered(rect, areas) {
            return Some((x as i32, y as i32));
        }
    }

    // 四个方向都放不下（极小屏幕等）：退回最小位移钳制。
    let fallback = candidates[0];
    clamp_rect((fallback.0 as i32, fallback.1 as i32), popup_size, areas)
}

/// 悬浮详情窗动态对齐行情条高度的策略规格（逻辑像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PopoverSizeSpec {
    Dual { board_expanded: bool },
    Single { board_expanded: bool },
    Overview { default_height: u32 },
}

/// 竖条行情条下浮窗常规态对齐高度的安全区间（逻辑像素）。
/// 低于 420px 会把分时三联图（主图 + 成交量 + 今昨成交比）压扁；高于 620px 则显得过高。
pub(crate) const POPOVER_ALIGN_MIN_HEIGHT: u32 = 420;
pub(crate) const POPOVER_ALIGN_MAX_HEIGHT: u32 = 620;
/// A 股展开「关联板块走势」时在对齐高度基础上追加的高度（逻辑像素）。
pub(crate) const POPOVER_BOARD_EXPANDED_DELTA: u32 = 220;
/// 双图/单图随高度温和收敛时的宽度下限与比例：
/// 双图下限 980px 保证单侧图宽 > 460px，避免触发日 K 顶部均线图例换行；
/// 单图下限 520px 保证顶栏与单行分时卡头不裁切。
pub(crate) const POPOVER_DUAL_MIN_WIDTH: u32 = 980;
pub(crate) const POPOVER_SINGLE_MIN_WIDTH: u32 = 520;
const POPOVER_DUAL_ASPECT: f64 = 2.18;
const POPOVER_SINGLE_ASPECT: f64 = 1.18;

/// 按行情条逻辑高度计算浮窗目标逻辑尺寸（纯函数，便于单测）。
///
/// - 竖条行情条（高度 >= 120px）：常规态对齐行情条高度并夹在 `[420, 620]`，宽度随基线高度温和联动，
///   展开板块时保持同宽并向下/上追加 `POPOVER_BOARD_EXPANDED_DELTA`，避免切换板块时宽度跳动。
/// - 极矮单行条（高度 < 120px，浮窗摆在上方/下方）或拿不到锚点：沿用默认尺寸。
pub(crate) fn align_popover_size(
    spec: PopoverSizeSpec,
    anchor_logical_h: Option<u32>,
) -> (u32, u32) {
    let side_by_side_h = anchor_logical_h.filter(|&h| h >= 120);
    match (spec, side_by_side_h) {
        (PopoverSizeSpec::Dual { board_expanded }, Some(ah)) => {
            let base_h = ah.clamp(POPOVER_ALIGN_MIN_HEIGHT, POPOVER_ALIGN_MAX_HEIGHT);
            let width = ((base_h as f64 * POPOVER_DUAL_ASPECT).round() as u32)
                .clamp(POPOVER_DUAL_MIN_WIDTH, crate::TICKER_DETAIL_DUAL_WIDTH);
            let height = base_h + if board_expanded { POPOVER_BOARD_EXPANDED_DELTA } else { 0 };
            (width, height)
        }
        (PopoverSizeSpec::Single { board_expanded }, Some(ah)) => {
            let base_h = ah.clamp(POPOVER_ALIGN_MIN_HEIGHT, POPOVER_ALIGN_MAX_HEIGHT);
            let width = ((base_h as f64 * POPOVER_SINGLE_ASPECT).round() as u32)
                .clamp(POPOVER_SINGLE_MIN_WIDTH, crate::TICKER_DETAIL_SINGLE_WIDTH);
            let height = base_h + if board_expanded { POPOVER_BOARD_EXPANDED_DELTA } else { 0 };
            (width, height)
        }
        (PopoverSizeSpec::Overview { .. }, Some(ah)) => {
            let base_h = ah.clamp(POPOVER_ALIGN_MIN_HEIGHT, POPOVER_ALIGN_MAX_HEIGHT);
            (crate::TICKER_DETAIL_OVERVIEW_WIDTH, base_h)
        }
        (PopoverSizeSpec::Dual { board_expanded }, None) => (
            crate::TICKER_DETAIL_DUAL_WIDTH,
            crate::TICKER_DETAIL_DUAL_HEIGHT
                + if board_expanded { POPOVER_BOARD_EXPANDED_DELTA } else { 0 },
        ),
        (PopoverSizeSpec::Single { board_expanded }, None) => (
            crate::TICKER_DETAIL_SINGLE_WIDTH,
            crate::TICKER_DETAIL_SINGLE_HEIGHT
                + if board_expanded { POPOVER_BOARD_EXPANDED_DELTA } else { 0 },
        ),
        (PopoverSizeSpec::Overview { default_height }, None) => {
            (crate::TICKER_DETAIL_OVERVIEW_WIDTH, default_height)
        }
    }
}

/// 结合锚点逻辑高度与工作区可用空间收敛最终浮窗逻辑尺寸（纯函数，便于单测）。
pub(crate) fn clamp_popover_to_work_area(
    spec: PopoverSizeSpec,
    anchor_logical_h: u32,
    work_w: u32,
    work_h: u32,
    max_side: u32,
    max_vertical: u32,
) -> (u32, u32) {
    let requested = align_popover_size(spec, Some(anchor_logical_h));
    if anchor_logical_h >= 120 {
        // 侧边空间足以舒适展示浮窗时按侧边可用宽收敛，避免因宽出几十像素被迫跳到上方
        let fit_w = if max_side >= 480 {
            requested.0.min(max_side).min(work_w)
        } else {
            requested.0.min(work_w)
        };
        // 对齐到行情条本身高度时只需不超过工作区高度，避免因固定 -8px 留白把已完全可见的对齐高度砍短几像素
        let height_limit = if requested.1 <= anchor_logical_h {
            work_h.max(320)
        } else {
            work_h.saturating_sub(8).max(320)
        };
        let fit_h = requested.1.min(height_limit);
        return (fit_w, fit_h);
    }

    let limit = if max_vertical >= 480 {
        max_vertical.min(work_h)
    } else {
        work_h
    };
    (requested.0.min(work_w), requested.1.min(limit))
}

/// 按行情条当前高度、所在屏幕工作区与 DPI 计算并收敛浮窗逻辑尺寸。
pub(crate) fn fit_popover(app: &tauri::AppHandle, spec: PopoverSizeSpec) -> (u32, u32) {
    use tauri::Manager;
    let fallback = align_popover_size(spec, None);
    let Some(anchor) = app.get_webview_window("ticker") else { return fallback };
    let (Ok(pos), Ok(size)) = (anchor.outer_position(), anchor.outer_size()) else { return fallback };
    let center = (pos.x + size.width as i32 / 2, pos.y + size.height as i32 / 2);
    let scale = nearest_monitor_scale(&anchor, center)
        .unwrap_or_else(|| anchor.scale_factor().unwrap_or(1.0));
    let areas = work_areas(&anchor);
    let Some(area) = areas.iter().min_by_key(|a| {
        let dx = axis_distance(center.0 as i64, a.x as i64, a.x as i64 + a.w as i64);
        let dy = axis_distance(center.1 as i64, a.y as i64, a.y as i64 + a.h as i64);
        dx * dx + dy * dy
    }) else { return fallback };

    let work_w = (area.w as f64 / scale).floor() as u32;
    let work_h = (area.h as f64 / scale).floor() as u32;
    // 用 round 还原逻辑高度，确保在 125%/150%/175% DPI 下再乘回 scale 时与行情条物理高度严丝合缝。
    let anchor_logical_h = (size.height as f64 / scale).round().max(1.0) as u32;
    let left_space = ((pos.x - area.x).max(0) as f64 / scale - 8.0).floor().max(0.0) as u32;
    let right_space = ((area.x + area.w as i32 - pos.x - size.width as i32).max(0) as f64 / scale - 8.0)
        .floor()
        .max(0.0) as u32;
    let above = pos.y - area.y;
    let below = area.h as i32 - above - size.height as i32;
    let max_vertical = (above.max(below) as f64 / scale - 6.0).floor().max(0.0) as u32;

    clamp_popover_to_work_area(
        spec,
        anchor_logical_h,
        work_w,
        work_h,
        left_space.max(right_space),
        max_vertical,
    )
}

/// 把悬浮详情窗摆放到行情条旁边（按锚点所在显示器的缩放换算物理尺寸）。
pub(crate) fn position_popover_near(
    anchor: &tauri::WebviewWindow,
    popup: &tauri::WebviewWindow,
    logical_size: (u32, u32),
    align_top: bool,
) {
    let Ok(pos) = anchor.outer_position() else {
        return;
    };
    let Ok(size) = anchor.outer_size() else {
        return;
    };
    let areas = work_areas(anchor);
    if areas.is_empty() {
        return;
    }
    let center = (pos.x + size.width as i32 / 2, pos.y + size.height as i32 / 2);
    let scale = nearest_monitor_scale(anchor, center)
        .unwrap_or_else(|| anchor.scale_factor().unwrap_or(1.0));
    let popup_phys = (
        (logical_size.0 as f64 * scale).round().max(1.0) as u32,
        (logical_size.1 as f64 * scale).round().max(1.0) as u32,
    );
    let gap = (6.0 * scale).round() as i32;
    if let Some((x, y)) = resolve_popover_position_aligned(
        (pos.x, pos.y),
        (size.width, size.height),
        popup_phys,
        &areas,
        gap,
        align_top,
    ) {
        let _ = popup.set_position(tauri::PhysicalPosition::new(x, y));
    }
}

/// 停止移动多久后才认为手势结束（毫秒）。
///
/// X11/macOS 拿不到可靠的「拖拽结束」信号，只能靠静默判定。阈值太短会在
/// 拖拽中途贴边，太长则松手后回弹有明显的滞后感；200ms 是两者的折中。
const SETTLE_DELAY: Duration = Duration::from_millis(200);

/// 监听行情条的移动与改尺寸，静默 200ms 后钳制并落库（基于 tokio 定时 + 代际序号去抖，
/// 不再为偶发拖拽常驻一条空闲 OS 线程）。
///
/// Windows 的拖拽已由 `WM_MOVING` 实时修正，这里只负责落库；macOS/Linux
/// 的实际钳制由它完成。监听 `Resized` 是因为高度随内容变化：前端把下边缘
/// 钉住，长高可能把窗口顶进任务栏，而这条路径没有 Moved 事件。
pub(crate) fn spawn_settle_worker(window: tauri::WebviewWindow, db: Arc<Database>) {
    let gen = Arc::new(AtomicU64::new(0));
    let win_cb = window.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_)
        ) {
            let token = gen.fetch_add(1, Ordering::Relaxed) + 1;
            let gen_wait = gen.clone();
            let win_wait = win_cb.clone();
            let db_wait = db.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(SETTLE_DELAY).await;
                if gen_wait.load(Ordering::Relaxed) == token {
                    if let Some(pos) = clamp_and_save(&win_wait, &db_wait) {
                        log::debug!("[bounds] 行情条位置已收敛于 {:?}", pos);
                    }
                }
            });
        }
    });
}

/// 给行情条挂 Win32 移动子类：拖拽过程中直接修正系统给出的候选矩形。
///
/// 只在 Windows 编译。Windows 的任务栏是 topmost 且行情条刻意不抢焦点，
/// 靠 z 序压不过它，所以拖到任务栏附近时必须实时停住，不能等松手再弹回。
/// 设置里关掉「限制在屏幕内」后钩子保留但不再修正（见 `MOVE_CLAMP_ENABLED`）。
#[cfg(target_os = "windows")]
pub(crate) fn install_move_clamp(window: &tauri::WebviewWindow, db: &Database) {
    win32::install(window, keep_in_screen(db));
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::{clamp_rect, WorkArea};
    use std::ffi::c_void;

    type HWND = *mut c_void;
    type HMONITOR = *mut c_void;

    const WM_MOVING: u32 = 0x0216;
    const WM_NCDESTROY: u32 = 0x0082;
    const SUBCLASS_ID: usize = 0x5144_5442; // "QDTB"

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct MONITORINFO {
        cb_size: u32,
        rc_monitor: RECT,
        rc_work: RECT,
        flags: u32,
    }

    type MonitorEnumProc =
        unsafe extern "system" fn(HMONITOR, *mut c_void, *mut RECT, isize) -> i32;
    type SubclassProc =
        unsafe extern "system" fn(HWND, u32, usize, isize, usize, usize) -> isize;

    #[link(name = "user32")]
    extern "system" {
        fn EnumDisplayMonitors(
            hdc: *mut c_void,
            clip: *const RECT,
            callback: MonitorEnumProc,
            data: isize,
        ) -> i32;
        fn GetMonitorInfoW(monitor: HMONITOR, info: *mut MONITORINFO) -> i32;
    }

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(
            hwnd: HWND,
            callback: SubclassProc,
            id: usize,
            ref_data: usize,
        ) -> i32;
        fn RemoveWindowSubclass(hwnd: HWND, callback: SubclassProc, id: usize) -> i32;
        fn DefSubclassProc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize;
    }

    unsafe extern "system" fn collect_area(
        monitor: HMONITOR,
        _hdc: *mut c_void,
        _rect: *mut RECT,
        data: isize,
    ) -> i32 {
        let out = &mut *(data as *mut Vec<WorkArea>);
        let mut info = MONITORINFO {
            cb_size: std::mem::size_of::<MONITORINFO>() as u32,
            rc_monitor: RECT::default(),
            rc_work: RECT::default(),
            flags: 0,
        };
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            out.push(WorkArea {
                x: info.rc_work.left,
                y: info.rc_work.top,
                w: (info.rc_work.right - info.rc_work.left).max(0) as u32,
                h: (info.rc_work.bottom - info.rc_work.top).max(0) as u32,
            });
        }
        1 // 继续枚举
    }

    /// WM_MOVING 每帧触发、运行在 UI 线程的模态移动循环里；这里不复用上面的
    /// Tauri 版 `work_areas(window)`：那会走事件循环转发与等待，在原生回调里
    /// 既没必要也不安全。两者都只产出工作区矩形，边界规则完全相同。
    ///
    /// 枚举失败时返回空表，实时钳制退化为 no-op（松手后的去抖 worker 仍会钳制）。
    fn work_areas() -> Vec<WorkArea> {
        let mut areas: Vec<WorkArea> = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                collect_area,
                &mut areas as *mut Vec<WorkArea> as isize,
            );
        }
        areas
    }

    unsafe extern "system" fn ticker_move_proc(
        hwnd: HWND,
        msg: u32,
        wparam: usize,
        lparam: isize,
        id: usize,
        _ref_data: usize,
    ) -> isize {
        if msg == WM_MOVING && lparam != 0 {
            let rect = &mut *(lparam as *mut RECT);
            if super::MOVE_CLAMP_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
                let size = (
                    (rect.right - rect.left).max(0) as u32,
                    (rect.bottom - rect.top).max(0) as u32,
                );
                if let Some((x, y)) = clamp_rect((rect.left, rect.top), size, &work_areas()) {
                    let dx = x - rect.left;
                    let dy = y - rect.top;
                    if dx != 0 || dy != 0 {
                        rect.left += dx;
                        rect.right += dx;
                        rect.top += dy;
                        rect.bottom += dy;
                    }
                }
            }
            // 修改后的 RECT 交给系统继续处理；tao 不处理 WM_MOVING，链式安全。
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, ticker_move_proc, id);
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }

    pub(super) fn install(window: &tauri::WebviewWindow, enabled: bool) {
        super::MOVE_CLAMP_ENABLED.store(enabled, std::sync::atomic::Ordering::Relaxed);
        let Some(hwnd) = crate::win32_hwnd(window) else {
            log::warn!("[bounds] 取不到行情条 Win32 窗口句柄，拖拽实时钳制未启用");
            return;
        };
        let ok = unsafe { SetWindowSubclass(hwnd as HWND, ticker_move_proc, SUBCLASS_ID, 0) };
        if ok == 0 {
            log::warn!("[bounds] SetWindowSubclass 失败，拖拽实时钳制未启用");
        } else {
            log::info!("[bounds] 行情条拖拽实时钳制已安装（WM_MOVING）");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{keys, Database};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn area(x: i32, y: i32, w: u32, h: u32) -> WorkArea {
        WorkArea { x, y, w, h }
    }

    const SIZE: (u32, u32) = (220, 40);

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_db(tag: &str) -> (std::path::PathBuf, Database) {
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "qd-bounds-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        let db = Database::open(dir.clone()).unwrap();
        (dir, db)
    }

    #[test]
    fn ticker_width_for_mode_resolves_narrow_comfort_and_fallback() {
        assert_eq!(ticker_width_for_mode(Some("narrow")), TICKER_WIDTH_NARROW);
        assert_eq!(ticker_width_for_mode(Some("comfort")), TICKER_WIDTH_COMFORT);
        assert_eq!(ticker_width_for_mode(None), TICKER_WIDTH_COMFORT);
        assert_eq!(ticker_width_for_mode(Some("")), TICKER_WIDTH_COMFORT);
        assert_eq!(ticker_width_for_mode(Some("bogus")), TICKER_WIDTH_COMFORT);
    }

    #[test]
    fn ticker_width_for_db_reads_setting_and_defaults_to_comfort() {
        let (dir, db) = temp_db("width-mode");
        assert_eq!(ticker_width_for_db(&db), TICKER_WIDTH_COMFORT);

        db.set_setting(keys::TICKER_WIDTH_MODE, "narrow").unwrap();
        assert_eq!(ticker_width_for_db(&db), TICKER_WIDTH_NARROW);

        db.set_setting(keys::TICKER_WIDTH_MODE, "invalid").unwrap();
        assert_eq!(ticker_width_for_db(&db), TICKER_WIDTH_COMFORT);

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn saved_position_round_trips_and_bad_values_are_ignored() {
        let (dir, db) = temp_db("position");

        assert_eq!(read_saved_position(&db), None, "没有存档时应返回 None");

        save_position(&db, (-1900, 120));
        assert_eq!(
            read_saved_position(&db),
            Some((-1900, 120)),
            "负坐标扩展屏的位置必须原样读回"
        );

        db.set_setting(keys::TICKER_X, "oops").unwrap();
        assert_eq!(read_saved_position(&db), None, "坏值视为没有存档");

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn fully_visible_position_is_unchanged() {
        let areas = [area(0, 0, 1920, 1040)];
        assert_eq!(clamp_rect((100, 100), SIZE, &areas), Some((100, 100)));
    }

    #[test]
    fn clamps_at_each_edge_of_a_single_work_area() {
        let areas = [area(0, 0, 1920, 1040)];
        assert_eq!(clamp_rect((-50, 100), SIZE, &areas), Some((0, 100)));
        assert_eq!(clamp_rect((1800, 100), SIZE, &areas), Some((1700, 100)));
        assert_eq!(clamp_rect((100, -50), SIZE, &areas), Some((100, 0)));
        assert_eq!(clamp_rect((100, 1030), SIZE, &areas), Some((100, 1000)));
    }

    #[test]
    fn taskbar_offsets_shrink_the_work_area() {
        // 任务栏在底部
        let areas = [area(0, 0, 1920, 1000)];
        assert_eq!(clamp_rect((100, 1010), SIZE, &areas), Some((100, 960)));

        // 任务栏在左侧
        let areas = [area(60, 0, 1860, 1040)];
        assert_eq!(clamp_rect((10, 100), SIZE, &areas), Some((60, 100)));

        // 任务栏在顶部
        let areas = [area(0, 40, 1920, 1000)];
        assert_eq!(clamp_rect((100, 10), SIZE, &areas), Some((100, 40)));
    }

    #[test]
    fn left_secondary_monitor_with_negative_coords_is_kept() {
        let areas = [area(0, 0, 1920, 1040), area(-1920, 0, 1920, 1040)];
        assert_eq!(clamp_rect((-1900, 100), SIZE, &areas), Some((-1900, 100)));
        assert_eq!(clamp_rect((-2000, 100), SIZE, &areas), Some((-1920, 100)));
    }

    #[test]
    fn right_secondary_monitor_is_kept() {
        let areas = [area(0, 0, 1920, 1040), area(1920, 0, 1920, 1040)];
        assert_eq!(clamp_rect((2200, 100), SIZE, &areas), Some((2200, 100)));
        assert_eq!(clamp_rect((3700, 100), SIZE, &areas), Some((3620, 100)));
    }

    #[test]
    fn straddling_adjacent_monitors_is_allowed() {
        let areas = [area(0, 0, 1920, 1040), area(1920, 0, 1920, 1040)];
        // 1800..2020 跨在交界上，但每个像素都在某块工作区内
        assert_eq!(clamp_rect((1800, 100), SIZE, &areas), Some((1800, 100)));
    }

    #[test]
    fn straddling_offset_monitors_uses_the_smallest_correction() {
        // B 比 A 低 100px：交界处 x>=1920 且 y<100 的区域是空洞。
        // 往下挪 50px 比往回挪 100px 更近，所以应选 (1800, 100)。
        let areas = [area(0, 0, 1920, 1040), area(1920, 100, 1920, 940)];
        assert_eq!(clamp_rect((1800, 50), SIZE, &areas), Some((1800, 100)));
    }

    #[test]
    fn gap_between_monitors_is_not_visible_area() {
        let areas = [area(0, 0, 1000, 1000), area(1200, 0, 1000, 1000)];
        // 900..1120 有 120px 落在 1000..1200 的空洞里
        assert_eq!(clamp_rect((900, 100), SIZE, &areas), Some((780, 100)));
    }

    #[test]
    fn stacked_monitors_with_gap_keep_window_in_place() {
        // 上下叠放、x 区间相同但 y 之间有 120px 空洞（1080..1200）。
        let areas = [area(0, 0, 1920, 1080), area(0, 1200, 1920, 1080)];

        // 整条落在上屏内：必须原样返回，不能因为下方 span 与上方 span 的间隙被判死。
        assert_eq!(clamp_rect((100, 1300), SIZE, &areas), Some((100, 1300)));

        // 整条落在空洞里（1100..1140）：必须被拉回某块屏内，且落点完整可见。
        // 往上 60px（到 1040）比往下 100px（到 1200）更近。
        assert_eq!(clamp_rect((100, 1100), SIZE, &areas), Some((100, 1040)));
    }

    #[test]
    fn no_monitors_returns_none() {
        assert_eq!(clamp_rect((0, 0), SIZE, &[]), None);
    }

    #[test]
    fn oversized_window_falls_back_to_area_origin() {
        let areas = [area(0, 0, 100, 100)];
        assert_eq!(clamp_rect((500, 500), (220, 40), &areas), Some((0, 0)));
    }

    #[test]
    fn bottom_right_default_stays_inside_with_margin() {
        let a = area(0, 0, 1920, 1040);
        assert_eq!(bottom_right_in(&a, SIZE, 10), (1690, 990));
    }

    #[test]
    fn left_above_monitor_with_negative_y_is_kept() {
        let areas = [area(0, 0, 1920, 1040), area(0, -1080, 1920, 1080)];
        assert_eq!(clamp_rect((100, -1000), SIZE, &areas), Some((100, -1000)));
        assert_eq!(clamp_rect((100, -1100), SIZE, &areas), Some((100, -1080)));
    }

    #[test]
    fn taskbar_on_the_right_shrinks_the_work_area() {
        let areas = [area(0, 0, 1860, 1040)];
        assert_eq!(clamp_rect((1800, 100), SIZE, &areas), Some((1640, 100)));
    }

    #[test]
    fn restore_target_prefers_saved_and_clamps_out_of_bounds() {
        let areas = [area(0, 0, 1920, 1040)];
        assert_eq!(
            resolve_restore_target(Some((100, 100)), SIZE, &areas, None, true),
            Some((100, 100))
        );
        assert_eq!(
            resolve_restore_target(Some((-100, 100)), SIZE, &areas, None, true),
            Some((0, 100))
        );
    }

    #[test]
    fn restore_target_keeps_saved_position_when_bounds_disabled() {
        let areas = [area(0, 0, 1920, 1040)];
        // 允许移出屏幕：越界存档原样恢复，不能偷偷钳回来
        assert_eq!(
            resolve_restore_target(Some((-500, -300)), SIZE, &areas, None, false),
            Some((-500, -300))
        );
        // 没有存档时仍要落到屏内的默认位置
        assert_eq!(
            resolve_restore_target(None, SIZE, &areas, Some(areas[0]), false),
            Some((1690, 990))
        );
    }

    #[test]
    fn restore_target_without_save_uses_primary_bottom_right() {
        let primary = area(0, 0, 1920, 1040);
        let areas = [primary, area(1920, 0, 1920, 1040)];
        assert_eq!(
            resolve_restore_target(None, SIZE, &areas, Some(primary), true),
            Some((1690, 990))
        );
    }

    #[test]
    fn restore_target_without_monitors_is_none() {
        assert_eq!(resolve_restore_target(Some((0, 0)), SIZE, &[], None, true), None);
        // 关闭限制时，没有显示器信息也能原样恢复存档
        assert_eq!(
            resolve_restore_target(Some((0, 0)), SIZE, &[], None, false),
            Some((0, 0))
        );
    }

    #[test]
    fn keep_in_screen_defaults_on_when_key_is_missing_or_bad() {
        // `Database::open` 会通过 init_defaults 写入默认值，所以缺键分支只能
        // 直接测解析函数，不能拿库测。
        assert!(keep_in_screen_value(None), "缺键（1.7.3 之前的老库）按限制处理");
        assert!(keep_in_screen_value(Some("1")));
        assert!(!keep_in_screen_value(Some("0")));
        assert!(keep_in_screen_value(Some("bogus")), "坏值退回默认的「限制」");
    }

    #[test]
    fn keep_in_screen_reads_the_setting_from_db() {
        let (dir, db) = temp_db("keep-in-screen");
        assert!(keep_in_screen(&db), "默认值 \"1\" = 限制");

        db.set_setting(keys::TICKER_KEEP_IN_SCREEN, "0").unwrap();
        assert!(!keep_in_screen(&db));

        drop(db);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn popover_prefers_above_anchor_aligned_right() {
        let areas = [area(0, 0, 1920, 1040)];
        // 行情条在默认右下角 (1690, 990) 大小 220×40，浮窗 560×380，间距 6
        let pos = resolve_popover_position((1690, 990), (220, 40), (560, 380), &areas, 6);
        assert_eq!(pos, Some((1350, 604)));
    }

    #[test]
    fn popover_falls_back_below_when_anchor_near_top() {
        let areas = [area(0, 0, 1920, 1040)];
        // 行情条贴近顶边 (1690, 10)，上方空间不够 380，应落到下方
        let pos = resolve_popover_position((1690, 10), (220, 40), (560, 380), &areas, 6);
        assert_eq!(pos, Some((1350, 56)));
    }

    #[test]
    fn popover_falls_back_left_or_right_when_vertical_space_tight() {
        // 矮屏 1920×420：行情条在中间 y=200，上下都装不下 380px，左右放得下
        let areas = [area(0, 0, 1920, 420)];
        let left = resolve_popover_position((1600, 200), (220, 40), (560, 380), &areas, 6);
        assert_eq!(left, Some((1034, 0)));

        let right = resolve_popover_position((20, 200), (220, 40), (560, 380), &areas, 6);
        assert_eq!(right, Some((246, 0)));
    }

    #[test]
    fn popover_clamps_horizontally_when_anchor_at_left_edge() {
        let areas = [area(0, 0, 1920, 1040)];
        // 行情条在左下角 (10, 990)，右对齐会出左边界，应夹回 x=0
        let pos = resolve_popover_position((10, 990), (220, 40), (560, 380), &areas, 6);
        assert_eq!(pos, Some((0, 604)));
    }

    #[test]
    fn popover_returns_none_without_monitors() {
        assert_eq!(
            resolve_popover_position((100, 100), (220, 40), (560, 380), &[], 6),
            None
        );
    }

    #[test]
    fn popover_dual_1160x500_aligns_right_and_stays_inside_work_area() {
        let areas = [area(0, 0, 1920, 1040)];
        // 默认右下角：右缘与行情条右缘 (1910) 对齐 -> x = 1910 - 1160 = 750，上方 y = 990 - 500 - 6 = 484
        let pos = resolve_popover_position((1690, 990), (220, 40), (1160, 500), &areas, 6);
        assert_eq!(pos, Some((750, 484)));

        // 行情条在左边缘：1160px 宽浮窗夹回 x = 0，不会越出左边界
        let left_edge = resolve_popover_position((10, 990), (220, 40), (1160, 500), &areas, 6);
        assert_eq!(left_edge, Some((0, 484)));
    }

    #[test]
    fn popover_prefers_left_or_right_beside_tall_vertical_ticker() {
        let areas = [area(0, 0, 1920, 1040)];
        // 竖条行情条贴在右下角 (1586, 580) 大小 324×450，双图浮窗 1160×500 应紧贴其左侧底缘对齐
        let left_beside = resolve_popover_position((1586, 580), (324, 450), (1160, 500), &areas, 6);
        assert_eq!(left_beside, Some((420, 530)));

        // 竖条行情条贴在左下角 (10, 580) 大小 324×450，浮窗应紧贴其右侧底缘对齐
        let right_beside = resolve_popover_position((10, 580), (324, 450), (1160, 500), &areas, 6);
        assert_eq!(right_beside, Some((340, 530)));
    }

    #[test]
    fn main_window_restores_normal_and_left_snapped_positions() {
        let primary = area(0, 0, 1920, 1040);
        let areas = [primary];

        assert_eq!(
            resolve_main_window_geometry(Some((1200, 800)), Some((150, 80)), false, &areas, Some(primary)),
            MainWindowPlan {
                size: Some((1200, 800)),
                position: Some((150, 80)),
                maximized: false,
            }
        );

        // Windows 贴左边时外框 x 约为 -7px，应原样保留而不是夹成 0
        assert_eq!(
            resolve_main_window_geometry(Some((960, 1040)), Some((-7, 0)), false, &areas, Some(primary)),
            MainWindowPlan {
                size: Some((960, 1040)),
                position: Some((-7, 0)),
                maximized: false,
            }
        );
    }

    #[test]
    fn main_window_restores_on_secondary_monitors_including_negative_coords() {
        let primary = area(0, 0, 1920, 1040);
        let left = area(-1920, 0, 1920, 1040);
        let right_4k = area(1920, 0, 3840, 2100);
        let areas = [primary, left, right_4k];

        // 左侧负坐标副屏
        assert_eq!(
            resolve_main_window_geometry(Some((1400, 900)), Some((-1700, 60)), false, &areas, Some(primary)),
            MainWindowPlan {
                size: Some((1400, 900)),
                position: Some((-1700, 60)),
                maximized: false,
            }
        );

        // 右侧 4K 副屏：窗口比主屏更大，但落在 4K 副屏内，尺寸与位置都应原样保留
        assert_eq!(
            resolve_main_window_geometry(Some((2400, 1500)), Some((2100, 120)), true, &areas, Some(primary)),
            MainWindowPlan {
                size: Some((2400, 1500)),
                position: Some((2100, 120)),
                maximized: true,
            }
        );
    }

    #[test]
    fn main_window_unplugged_monitor_or_minimized_coords_keeps_clamped_size() {
        let primary = area(0, 0, 1920, 1040);
        let areas = [primary];

        // 拔掉副屏后位置失效 → 居中，但保留合法尺寸并按主屏工作区钳制
        assert_eq!(
            resolve_main_window_geometry(Some((2200, 900)), Some((2100, 100)), false, &areas, Some(primary)),
            MainWindowPlan {
                size: Some((1920, 900)),
                position: None,
                maximized: false,
            }
        );

        // Windows 最小化残留 (-32000, -32000) → 居中，保留合法尺寸
        assert_eq!(
            resolve_main_window_geometry(Some((1280, 820)), Some((-32000, -32000)), false, &areas, Some(primary)),
            MainWindowPlan {
                size: Some((1280, 820)),
                position: None,
                maximized: false,
            }
        );
    }

    #[test]
    fn main_window_rejects_too_small_size_and_clamps_oversized_legacy_size() {
        let primary = area(0, 0, 1920, 1040);
        let areas = [primary];

        // 异常小尺寸退回默认尺寸（None），但位置合法仍保留
        assert_eq!(
            resolve_main_window_geometry(Some((160, 28)), Some((100, 100)), false, &areas, Some(primary)),
            MainWindowPlan {
                size: None,
                position: Some((100, 100)),
                maximized: false,
            }
        );

        // 老版本 outer_size 残留（1936×1056 略超 1920×1040）夹到工作区上限，不丢弃
        assert_eq!(
            resolve_main_window_geometry(Some((1936, 1056)), Some((0, 0)), false, &areas, Some(primary)),
            MainWindowPlan {
                size: Some((1920, 1040)),
                position: Some((0, 0)),
                maximized: false,
            }
        );
    }

    #[test]
    fn main_window_without_monitors_keeps_sane_saved_geometry() {
        assert_eq!(
            resolve_main_window_geometry(Some((1200, 800)), Some((100, 80)), false, &[], None),
            MainWindowPlan {
                size: Some((1200, 800)),
                position: Some((100, 80)),
                maximized: false,
            }
        );
        // 即使拿不到显示器列表，也过滤掉 Windows 最小化 (-32000, -32000)
        assert_eq!(
            resolve_main_window_geometry(Some((1200, 800)), Some((-32000, -32000)), false, &[], None),
            MainWindowPlan {
                size: Some((1200, 800)),
                position: None,
                maximized: false,
            }
        );
    }

    #[test]
    fn popover_overview_aligns_top_with_tall_ticker() {
        let areas = [area(0, 0, 1920, 1040)];
        // 靠右高竖条行情条：市场概览位于顶部，align_top=true 时应与行情条顶缘对齐
        let pos = resolve_popover_position_aligned((1640, 320), (260, 620), (780, 468), &areas, 6, true);
        assert_eq!(pos, Some((1640 - 780 - 6, 320)));
        // 普通个股（align_top=false）仍与底缘对齐
        let pos_bottom = resolve_popover_position_aligned((1640, 320), (260, 620), (780, 468), &areas, 6, false);
        assert_eq!(pos_bottom, Some((1640 - 780 - 6, 320 + 620 - 468)));
    }

    #[test]
    fn align_popover_size_matches_ticker_height_within_safe_range_and_scales_width() {
        // 行情条高 462px：收起态上下严丝合缝对齐，宽度温和联动到 ~1007px（双图）/ 545px（单图）
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Dual { board_expanded: false }, Some(462)),
            (1007, 462)
        );
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Dual { board_expanded: true }, Some(462)),
            (1007, 462 + POPOVER_BOARD_EXPANDED_DELTA)
        );
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Single { board_expanded: false }, Some(462)),
            (545, 462)
        );
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Overview { default_height: 468 }, Some(462)),
            (crate::TICKER_DETAIL_OVERVIEW_WIDTH, 462)
        );

        // 极矮竖条（如最小 1 行档 280px）：保底 420px，双图宽不低于 980px
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Dual { board_expanded: false }, Some(280)),
            (POPOVER_DUAL_MIN_WIDTH, POPOVER_ALIGN_MIN_HEIGHT)
        );
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Single { board_expanded: false }, Some(280)),
            (POPOVER_SINGLE_MIN_WIDTH, POPOVER_ALIGN_MIN_HEIGHT)
        );

        // 极高竖条（如 12 条档 760px）：封顶 620px，宽封顶到默认最大宽度
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Dual { board_expanded: false }, Some(760)),
            (crate::TICKER_DETAIL_DUAL_WIDTH, POPOVER_ALIGN_MAX_HEIGHT)
        );
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Single { board_expanded: false }, Some(760)),
            (crate::TICKER_DETAIL_SINGLE_WIDTH, POPOVER_ALIGN_MAX_HEIGHT)
        );
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Overview { default_height: 520 }, Some(760)),
            (crate::TICKER_DETAIL_OVERVIEW_WIDTH, POPOVER_ALIGN_MAX_HEIGHT)
        );

        // 极矮单行条（< 120px，上下摆放）或拿不到锚点：沿用默认尺寸
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Dual { board_expanded: false }, Some(40)),
            (crate::TICKER_DETAIL_DUAL_WIDTH, crate::TICKER_DETAIL_DUAL_HEIGHT)
        );
        assert_eq!(
            align_popover_size(PopoverSizeSpec::Overview { default_height: 520 }, None),
            (crate::TICKER_DETAIL_OVERVIEW_WIDTH, 520)
        );
    }

    #[test]
    fn clamp_popover_to_work_area_preserves_aligned_height_and_respects_side_space() {
        // 正常桌面空间：严格保持 1007×462
        assert_eq!(
            clamp_popover_to_work_area(
                PopoverSizeSpec::Dual { board_expanded: false },
                462,
                1920,
                1040,
                1500,
                400,
            ),
            (1007, 462)
        );
        // 紧贴工作区高度（如 1366×768@150% work_h=466）：已对齐行情条高度时不因 -8px 留白多砍高度
        assert_eq!(
            clamp_popover_to_work_area(
                PopoverSizeSpec::Dual { board_expanded: false },
                462,
                910,
                466,
                640,
                0,
            ),
            (640, 462)
        );
        // 展开板块超过工作区高度时仍钳回 work_h - 8
        assert_eq!(
            clamp_popover_to_work_area(
                PopoverSizeSpec::Dual { board_expanded: true },
                462,
                1920,
                650,
                1500,
                180,
            ),
            (1007, 642)
        );
    }
}
