use crate::application::window_lifecycle::EnsureMainWindowAction;
use crate::prelude::*;
use crate::state::*;

const MAIN_WINDOW_LABEL: &str = "main";
const MIN_VISIBLE_EDGE: i32 = 96;
const MAIN_MIN_LOGICAL_WIDTH: f64 = 400.0;
const MAIN_MIN_LOGICAL_HEIGHT: f64 = 360.0;
const INITIAL_PREFERRED_MIN_WIDTH: f64 = 920.0;
const INITIAL_PREFERRED_MAX_WIDTH: f64 = 1120.0;
const INITIAL_PREFERRED_MIN_HEIGHT: f64 = 620.0;
const INITIAL_PREFERRED_MAX_HEIGHT: f64 = 760.0;
const INITIAL_WORK_AREA_MARGIN: f64 = 48.0;
const INITIAL_WORK_WIDTH_RATIO: f64 = 0.72;
const INITIAL_WORK_HEIGHT_RATIO: f64 = 0.78;

/// 按当前显示器可用工作区的逻辑尺寸计算首次打开的舒适窗口大小：
/// 既保证内容舒展可读，又不会在高缩放笔记本或小屏上超出屏幕和任务栏。
pub(crate) fn compute_initial_main_window_size(
    work_width_logical: f64,
    work_height_logical: f64,
) -> (f64, f64) {
    let max_width = (work_width_logical - INITIAL_WORK_AREA_MARGIN).max(MAIN_MIN_LOGICAL_WIDTH);
    let max_height = (work_height_logical - INITIAL_WORK_AREA_MARGIN).max(MAIN_MIN_LOGICAL_HEIGHT);
    let width = (work_width_logical * INITIAL_WORK_WIDTH_RATIO)
        .clamp(INITIAL_PREFERRED_MIN_WIDTH, INITIAL_PREFERRED_MAX_WIDTH)
        .min(max_width)
        .max(MAIN_MIN_LOGICAL_WIDTH)
        .round();
    let height = (work_height_logical * INITIAL_WORK_HEIGHT_RATIO)
        .clamp(INITIAL_PREFERRED_MIN_HEIGHT, INITIAL_PREFERRED_MAX_HEIGHT)
        .min(max_height)
        .max(MAIN_MIN_LOGICAL_HEIGHT)
        .round();
    (width, height)
}

fn apply_initial_main_window_placement(window: &tauri::WebviewWindow) {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else {
        let _ = window.center();
        return;
    };
    let scale = monitor.scale_factor();
    if !scale.is_finite() || scale <= 0.0 {
        let _ = window.center();
        return;
    }
    let work = monitor.work_area();
    let work_w = work.size.width as f64 / scale;
    let work_h = work.size.height as f64 / scale;
    let (logical_w, logical_h) = compute_initial_main_window_size(work_w, work_h);
    let _ = window.set_size(tauri::LogicalSize::new(logical_w, logical_h));

    let phys_w = (logical_w * scale).round() as i32;
    let phys_h = (logical_h * scale).round() as i32;
    let x = work.position.x + ((work.size.width as i32 - phys_w) / 2).max(0);
    let y = work.position.y + ((work.size.height as i32 - phys_h) / 2).max(0);
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MonitorBounds {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

pub(crate) fn is_normal_window_position(position: tauri::PhysicalPosition<i32>) -> bool {
    position.x > -10000 && position.y > -10000
}

fn placement_is_visible(
    position: tauri::PhysicalPosition<i32>,
    monitors: &[MonitorBounds],
) -> bool {
    monitors.iter().any(|monitor| {
        let right = monitor.x.saturating_add_unsigned(monitor.width);
        let bottom = monitor.y.saturating_add_unsigned(monitor.height);
        position.x < right
            && position.y < bottom
            && position.x.saturating_add(MIN_VISIBLE_EDGE) > monitor.x
            && position.y.saturating_add(MIN_VISIBLE_EDGE) > monitor.y
    })
}

/// 只记录非最小化时的正常内容区尺寸；最大化时保留最近一次正常尺寸，单独记录最大化标记。
pub(crate) fn remember_main_window_placement(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
        return;
    };
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let state = app.state::<RuntimeState>();
    let Ok(mut placement) = state.main_window_placement.lock() else {
        return;
    };
    if maximized {
        if let Some(value) = placement.as_mut() {
            value.maximized = true;
        }
        return;
    }

    let (Ok(position), Ok(size), Ok(scale)) = (
        window.outer_position(),
        window.inner_size(),
        window.scale_factor(),
    ) else {
        return;
    };
    if !is_normal_window_position(position) || scale <= 0.0 {
        return;
    }
    *placement = Some(MainWindowPlacement {
        position,
        size: tauri::LogicalSize::new(size.width as f64 / scale, size.height as f64 / scale),
        maximized: false,
    });
}

fn saved_placement(app: &tauri::AppHandle) -> Option<MainWindowPlacement> {
    app.state::<RuntimeState>()
        .main_window_placement
        .lock()
        .ok()
        .and_then(|value| *value)
}

fn restore_main_window_placement(window: &tauri::WebviewWindow) -> bool {
    let Some(placement) = saved_placement(window.app_handle()) else {
        apply_initial_main_window_placement(window);
        return false;
    };
    let monitors = window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|monitor| MonitorBounds {
            x: monitor.position().x,
            y: monitor.position().y,
            width: monitor.size().width,
            height: monitor.size().height,
        })
        .collect::<Vec<_>>();

    let _ = window.set_size(placement.size);
    if placement_is_visible(placement.position, &monitors) {
        let _ = window.set_position(placement.position);
    } else {
        let _ = window.center();
    }
    placement.maximized
}

fn reveal_main_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    let maximized = restore_main_window_placement(window);
    if let Err(error) = window.set_skip_taskbar(false) {
        dlog!("[window] 恢复主窗口任务栏显示失败: {error}");
    }
    if let Err(error) = window.unminimize() {
        dlog!("[window] 取消主窗口最小化失败: {error}");
    }
    window
        .show()
        .map_err(|error| format!("显示主窗口失败: {error}"))?;
    if maximized {
        if let Err(error) = window.maximize() {
            dlog!("[window] 恢复主窗口最大化失败: {error}");
        }
    }
    window
        .set_focus()
        .map_err(|error| format!("激活主窗口失败: {error}"))
}

pub(crate) fn register_initial_main_window(
    app: &tauri::AppHandle,
    should_open: bool,
) -> Result<(), String> {
    // 静默启动保持完全无 WebView；普通启动复用托盘/单实例的按需创建入口。
    // 仍兼容显式提供预创建窗口的配置，避免 ready 握手先于 setup 时丢失状态。
    if app.get_webview_window(MAIN_WINDOW_LABEL).is_none() {
        return if should_open {
            ensure_main_window(app)
        } else {
            Ok(())
        };
    }
    let should_reveal = app
        .state::<RuntimeState>()
        .main_window_lifecycle
        .lock()
        .map_err(|_| "主窗口生命周期锁已损坏".to_string())?
        .register_initial_window(should_open);
    if should_reveal {
        let window = app
            .get_webview_window(MAIN_WINDOW_LABEL)
            .ok_or_else(|| "已就绪的主窗口不存在".to_string())?;
        reveal_main_window(&window)?;
    }
    Ok(())
}

/// 托盘、单实例和其他显式打开路径共用的幂等入口。
pub(crate) fn ensure_main_window(app: &tauri::AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Err(error) = app.set_dock_visibility(true) {
        dlog!("[window] 恢复 macOS Dock 图标失败: {error}");
    }
    let existing = app.get_webview_window(MAIN_WINDOW_LABEL);
    let action = {
        let state = app.state::<RuntimeState>();
        let mut lifecycle = state
            .main_window_lifecycle
            .lock()
            .map_err(|_| "主窗口生命周期锁已损坏".to_string())?;
        lifecycle.request_open(existing.is_some())
    };

    match action {
        EnsureMainWindowAction::ShowExisting => {
            if let Some(window) = existing {
                reveal_main_window(&window)
            } else {
                // 窗口在状态检查后消失；下一次点击可以重新创建。
                let state = app.state::<RuntimeState>();
                if let Ok(mut lifecycle) = state.main_window_lifecycle.lock() {
                    let _ = lifecycle.close_completed();
                }
                Err("主窗口已在打开过程中被销毁，请重试".into())
            }
        }
        EnsureMainWindowAction::AwaitReady => Ok(()),
        EnsureMainWindowAction::Create { generation } => {
            let result = (|| {
                let config = app
                    .config()
                    .app
                    .windows
                    .iter()
                    .find(|config| config.label == MAIN_WINDOW_LABEL)
                    .cloned()
                    .ok_or_else(|| "Tauri 配置中缺少 main 窗口".to_string())?;
                let builder = WebviewWindowBuilder::from_config(app, &config)
                    .map_err(|error| format!("{}{error}", crate::i18n::tr3("读取主窗口配置失败: ", "讀取主視窗設定失敗：", "Failed to read main window config: ")))?
                    .title(crate::i18n::app_brand())
                    .theme(crate::desktop::floating_orb::current_window_theme(app))
                    .visible(false);
                #[cfg(windows)]
                let builder = builder.scroll_bar_style(tauri::webview::ScrollBarStyle::FluentOverlay);
                builder
                    .build()
                    .map_err(|error| format!("创建主窗口失败: {error}"))
            })();
            match result {
                Ok(window) => {
                    crate::desktop::floating_orb::sync_system_glass_window(&window);
                    let _ = restore_main_window_placement(&window);
                    Ok(())
                }
                Err(error) => {
                    if let Ok(mut lifecycle) =
                        app.state::<RuntimeState>().main_window_lifecycle.lock()
                    {
                        lifecycle.creation_failed(generation);
                    }
                    Err(error)
                }
            }
        }
    }
}

pub(crate) const OPEN_MAIN_VIEW_EVENT: &str = "open-main-view";

/// 打开主窗口并切到指定页面（前端页面键，如 `history`）。主窗口已在时直接通知它；
/// 正在新建时页面还没开始监听，所以先记下来，由前端加载后通过 `take_pending_main_view` 取走。
pub(crate) fn open_main_view(app: &tauri::AppHandle, view: &str) -> Result<(), String> {
    *app.state::<RuntimeState>()
        .pending_main_view
        .lock()
        .map_err(|_| "主窗口页面请求锁已损坏".to_string())? = Some(view.to_string());
    ensure_main_window(app)?;
    app.emit(OPEN_MAIN_VIEW_EVENT, view).map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn take_pending_main_view(state: tauri::State<'_, RuntimeState>) -> Result<Option<String>, String> {
    Ok(state
        .pending_main_view
        .lock()
        .map_err(|_| "主窗口页面请求锁已损坏".to_string())?
        .take())
}

#[tauri::command]
pub(crate) fn main_window_ready(window: tauri::WebviewWindow) -> Result<(), String> {
    if window.label() != MAIN_WINDOW_LABEL {
        return Err("只有主窗口可以完成主窗口 ready 握手".into());
    }
    let should_show = {
        let state = window.state::<RuntimeState>();
        let mut lifecycle = state
            .main_window_lifecycle
            .lock()
            .map_err(|_| "主窗口生命周期锁已损坏".to_string())?;
        lifecycle.mark_ready()
    };
    if should_show {
        // 平台配置中的初始 main 窗口不是由 `ensure_main_window` 创建；WebView ready
        // 后再同步一次，确保原生毛玻璃视图挂在最终的内容视图层级中。
        crate::desktop::floating_orb::sync_system_glass_window(&window);
        reveal_main_window(&window)?;
    }
    Ok(())
}

/// 保存窗口位置后真正销毁 WebView。该函数不触碰任何后台业务服务。
pub(crate) fn destroy_main_window(app: &tauri::AppHandle) -> Result<(), String> {
    let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
        if let Ok(mut lifecycle) = app.state::<RuntimeState>().main_window_lifecycle.lock() {
            let _ = lifecycle.close_completed();
        }
        return Ok(());
    };
    remember_main_window_placement(app);
    crate::desktop::backend_mic::release_legacy_backend_mic_async(app);
    if let Ok(mut lifecycle) = app.state::<RuntimeState>().main_window_lifecycle.lock() {
        lifecycle.begin_close();
    }
    match window.destroy() {
        Ok(()) => {
            // 主窗口关掉后只留菜单栏图标；`ensure_main_window` 重新打开时恢复 Dock 图标。
            #[cfg(target_os = "macos")]
            if let Err(error) = app.set_dock_visibility(false) {
                dlog!("[window] 隐藏 macOS Dock 图标失败: {error}");
            }
            let reopen_requested = app
                .state::<RuntimeState>()
                .main_window_lifecycle
                .lock()
                .map(|mut lifecycle| lifecycle.close_completed())
                .unwrap_or(false);
            if reopen_requested {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::task::yield_now().await;
                    if let Err(error) = ensure_main_window(&app) {
                        eprintln!("[window] 重放关闭期间的打开请求失败: {error}");
                    }
                });
            }
            crate::application::idle_reclaim::request(app);
            Ok(())
        }
        Err(error) => {
            // 销毁失败时回退到旧 hide 语义，确保用户仍能从托盘恢复。
            let _ = window.set_skip_taskbar(true);
            let _ = window.hide();
            let reopen_requested = app
                .state::<RuntimeState>()
                .main_window_lifecycle
                .lock()
                .map(|mut lifecycle| lifecycle.close_failed_hidden())
                .unwrap_or(false);
            if reopen_requested {
                let _ = reveal_main_window(&window);
            }
            Err(format!("销毁主窗口失败，已回退为隐藏: {error}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_accepts_negative_coordinates_on_secondary_monitor() {
        let monitors = [
            MonitorBounds {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            MonitorBounds {
                x: -2560,
                y: 0,
                width: 2560,
                height: 1440,
            },
        ];
        assert!(placement_is_visible(
            tauri::PhysicalPosition::new(-2200, 120),
            &monitors
        ));
    }

    #[test]
    fn placement_rejects_disconnected_monitor_but_keeps_partially_visible_window() {
        let monitors = [MonitorBounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        assert!(!placement_is_visible(
            tauri::PhysicalPosition::new(2600, 80),
            &monitors
        ));
        assert!(placement_is_visible(
            tauri::PhysicalPosition::new(-50, 80),
            &monitors
        ));
    }

    #[test]
    fn initial_window_size_adapts_comfortably_across_screens_and_dpi() {
        // 1920x1080 @ 100%（扣除任务栏逻辑工作区约 1920x1040）与 4K 大屏：收敛到舒适上限
        assert_eq!(compute_initial_main_window_size(1920.0, 1040.0), (1120.0, 760.0));
        assert_eq!(compute_initial_main_window_size(2560.0, 1400.0), (1120.0, 760.0));

        // 1920x1080 @ 150% 缩放轻薄本（逻辑工作区约 1280x680）：完整落在屏幕内且留出边距
        let (laptop_w, laptop_h) = compute_initial_main_window_size(1280.0, 680.0);
        assert!(laptop_w <= 1280.0 - INITIAL_WORK_AREA_MARGIN);
        assert!(laptop_h <= 680.0 - INITIAL_WORK_AREA_MARGIN);
        assert!(laptop_w >= 920.0 && laptop_h >= 620.0);

        // 极小屏幕兜底：不超出工作区且不低于最小尺寸
        assert_eq!(compute_initial_main_window_size(800.0, 600.0), (752.0, 552.0));
    }
}
