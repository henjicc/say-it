use crate::prelude::*;
use crate::state::{
    FloatingOrbGlassMaterial, FloatingOrbPosition, FloatingOrbPostInjectionAction,
    FloatingOrbSettings, MouseGestureMode, RuntimeState,
};
use enigo::{Button, Coordinate, Direction, Enigo, Mouse, Settings as EnigoSettings};
use sayit_overlay_core::geom::PxRect;
use sayit_overlay_core::look::Look;
use sayit_overlay_core::orb::OrbExecutionMode;
use sayit_overlay_core::orb_menu::{self, OrbMenuView};
#[cfg(any(windows, target_os = "macos", test))]
use sayit_overlay_core::look::{Theme, Tone};
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const FLOATING_ORB_LABEL: &str = "floating-orb";
pub(crate) const FLOATING_ORB_MENU_LABEL: &str = "floating-orb-menu";
const DEFAULT_MARGIN: f64 = 24.0;
const MIN_VISIBLE_EDGE: i32 = 16;
/// 悬浮球实际像素尺寸的安全下限，保证在极小屏幕上依然清晰可点。
const ORB_SIZE_PX_MIN: f64 = 28.0;
/// 相对大小设置的取值范围（整数百分比 15% ~ 100%）。
const ORB_SIZE_PERCENT_MIN: u16 = 15;
const ORB_SIZE_PERCENT_MAX: u16 = 100;
/// 相对大小 15% ~ 100% 非线性等比映射到的屏幕短边占比区间（最小 2.5%，最大屏幕短边 1/3）。
const ORB_SCREEN_RATIO_MIN: f64 = 0.025;
const ORB_SCREEN_RATIO_MAX: f64 = 1.0 / 3.0;
/// 旧版 schema（v5 及以前）存储的屏幕短边十分之一百分比范围（2.5% ~ 8.0%）。
const LEGACY_ORB_SIZE_TENTHS_MIN: u16 = 25;
const LEGACY_ORB_SIZE_TENTHS_MAX: u16 = 80;
const ORB_OPACITY_MIN: u8 = 40;
const ORB_OPACITY_MAX: u8 = 100;
const ORB_GLASS_TINT_MAX: u8 = 40;
const ORB_GLASS_BORDER_MAX: u8 = 30;
const ORB_MENU_WIDTH: f64 = 280.0;
const ORB_MENU_HEIGHT: f64 = 318.0;
const ORB_MENU_GAP: f64 = 8.0;
const ORB_MAIN_REOPEN_SUPPRESSION_MS: u64 = 1500;
/// 听写完成后，允许点击悬浮球快捷发送回车的时间窗口；悬浮球在此期间保持
/// 显示"已完成，可点击发送回车"的状态，超时后才自动回到 idle。
pub(crate) const ORB_SUBMIT_ENTER_WINDOW_MS: u64 = 5000;
/// 发送回车的耗时超过这个阈值才展示"正在发送"loading 态，绝大多数
/// 几十毫秒内完成的情况不会再强制闪一下加载动画。
const ORB_SUBMIT_ENTER_SPINNER_DELAY_MS: u64 = 150;
/// 手势唤出、等待点击的悬浮球：指针停在球上（含拖动中）一直保留，
/// 离开超过这个时长才收起。
const ORB_ARMED_LEAVE_DISMISS_MS: u64 = 2000;
const ORB_ARMED_POLL_MS: u64 = 100;
/// 悬浮球发送回车后短暂展示“已发送回车”反馈，500ms 后切回语音图标（临时球原地待命，常驻球回空闲）以便点击续录。
const ORB_SUBMITTED_FEEDBACK_MS: u64 = 500;
/// 悬浮球刚在某窗口成功注入/回车后的同窗续录免点击窗口：期间再次点常驻球不再转发模拟点击，防止把长文本光标点到中间。
const ORB_RECENT_INJECTED_TARGET_WINDOW: Duration = Duration::from_secs(60);
const ORB_MOVE_DURATION_MS: u64 = 200;
const ORB_MOVE_FRAME_MS: u64 = 16;
const ORB_REPOSITION_SETTLE_MS: u64 = 16;
const ORB_REPOSITION_MAX_CHECKS: usize = 4;

fn normalized_orb_size_percent(size_percent: u16) -> u16 {
    size_percent.clamp(ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX)
}

fn normalized_orb_opacity(opacity: u8) -> u8 {
    opacity.clamp(ORB_OPACITY_MIN, ORB_OPACITY_MAX)
}

#[cfg(any(windows, target_os = "macos", test))]
fn system_is_dark() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::macos_native::system_is_dark()
    }
    #[cfg(windows)]
    {
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|key| key.get_value::<u32, _>("AppsUseLightTheme"))
            .is_ok_and(|value| value == 0)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

#[cfg(any(windows, target_os = "macos", test))]
fn rgb_is_light(rgb: [u8; 3]) -> bool {
    let channel = |c: u8| {
        let v = f64::from(c) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2]);
    let black_contrast = (luminance + 0.05) / 0.05;
    let white_contrast = 1.05 / (luminance + 0.05);
    black_contrast >= white_contrast
}

#[cfg(any(windows, target_os = "macos", test))]
fn theme_from_json_with_system_dark(value: &serde_json::Value, system_dark: bool) -> Theme {
    let raw_tone = value.get("tone").and_then(Value::as_str);
    let follow_system = raw_tone == Some("system");
    let tone = match raw_tone {
        Some("dark") => Tone::Dark,
        Some("system") => {
            if system_dark {
                Tone::Dark
            } else {
                Tone::Light
            }
        }
        _ => Tone::Light,
    };
    let default_bg = if follow_system {
        if tone == Tone::Light {
            [248, 249, 251]
        } else {
            [18, 18, 18]
        }
    } else if tone == Tone::Light {
        [246, 248, 251]
    } else {
        [17, 19, 24]
    };
    Theme {
        tone,
        accent: Theme::parse_hex_rgb(value.get("accent").and_then(Value::as_str))
            .unwrap_or(Theme::DEFAULT.accent),
        custom_background: (value.get("backgroundMode").and_then(Value::as_str) == Some("custom"))
            .then(|| {
                let parsed = Theme::parse_hex_rgb(value.get("background").and_then(Value::as_str));
                match parsed {
                    Some(rgb) if !follow_system || rgb_is_light(rgb) == (tone == Tone::Light) => {
                        rgb
                    }
                    _ => default_bg,
                }
            }),
    }
}

#[cfg(any(windows, target_os = "macos", test))]
fn theme_from_json(value: &serde_json::Value) -> Theme {
    theme_from_json_with_system_dark(value, system_is_dark())
}

#[cfg(windows)]
fn current_theme_glass_tint_rgb(app: &tauri::AppHandle) -> (u8, u8, u8) {
    app.state::<RuntimeState>()
        .app_settings
        .lock()
        .map(|settings| theme_from_json(&settings.theme).glass_tint_rgb())
        .unwrap_or_else(|_| Theme::DEFAULT.glass_tint_rgb())
        .into()
}

/// 参考边长：显示器逻辑分辨率（物理分辨率 / 缩放比例）中较短的一边。
/// 用较短边而非宽或对角线，是为了在竖屏/超宽屏等极端长宽比下也不会
/// 让悬浮球显得过大或过小，效果类似 CSS 的 vmin 单位。
fn monitor_reference_extent(monitor: Option<&tauri::Monitor>) -> f64 {
    monitor
        .map(|monitor| {
            let scale = monitor.scale_factor().max(0.1);
            let size = monitor.size();
            (size.width as f64 / scale).min(size.height as f64 / scale)
        })
        .unwrap_or(1080.0)
}

/// 将 15..=100 的相对大小刻度按等比指数曲线映射为屏幕短边占比：
/// 每 +1% 按恒定倍率平滑放大，小尺寸区细腻微调、大尺寸区可顺滑拉至屏幕短边 1/3。
fn orb_screen_ratio(size_percent: u16) -> f64 {
    let clamped = normalized_orb_size_percent(size_percent);
    let progress = f64::from(clamped - ORB_SIZE_PERCENT_MIN)
        / f64::from(ORB_SIZE_PERCENT_MAX - ORB_SIZE_PERCENT_MIN);
    ORB_SCREEN_RATIO_MIN * (ORB_SCREEN_RATIO_MAX / ORB_SCREEN_RATIO_MIN).powf(progress)
}

/// 将 v5 及以前的「屏幕短边十分之一百分比」（25..=80，如 30 表示 3.0%）
/// 迁移到新版 15..=100 非线性相对刻度，使老用户升级后视觉大小基本不变。
pub(crate) fn migrate_legacy_orb_size_percent(legacy_value: u16) -> u16 {
    const _: () = assert!(
        crate::state::DEFAULT_FLOATING_ORB_SIZE_PERCENT < LEGACY_ORB_SIZE_TENTHS_MIN
    );
    // 旧版合法存储区间为 25..=80；若旧配置缺失 floating_orb 字段，反序列化时会填入
    // 落在旧区间以下的新版默认值（< 25），直接按新刻度规范化保留，避免被夹持到 25 再折算成 15。
    if legacy_value < LEGACY_ORB_SIZE_TENTHS_MIN {
        return normalized_orb_size_percent(legacy_value);
    }
    let ratio = (f64::from(
        legacy_value.clamp(LEGACY_ORB_SIZE_TENTHS_MIN, LEGACY_ORB_SIZE_TENTHS_MAX),
    ) / 1000.0)
        .clamp(ORB_SCREEN_RATIO_MIN, ORB_SCREEN_RATIO_MAX);
    let progress = (ratio / ORB_SCREEN_RATIO_MIN).ln()
        / (ORB_SCREEN_RATIO_MAX / ORB_SCREEN_RATIO_MIN).ln();
    let mapped = f64::from(ORB_SIZE_PERCENT_MIN)
        + progress * f64::from(ORB_SIZE_PERCENT_MAX - ORB_SIZE_PERCENT_MIN);
    normalized_orb_size_percent(mapped.round() as u16)
}

/// 把相对大小百分比按非线性曲线换算为当前显示器下的逻辑像素边长，
/// 下限保底 28 DIP，上限仅约束不超过当前显示器短边。
fn orb_window_extent(size_percent: u16, monitor: Option<&tauri::Monitor>) -> f64 {
    let reference = monitor_reference_extent(monitor);
    let max_extent = reference.max(ORB_SIZE_PX_MIN);
    let extent = (reference * orb_screen_ratio(size_percent)).clamp(ORB_SIZE_PX_MIN, max_extent);
    #[cfg(windows)]
    let extent = windows_orb_extent(
        extent,
        monitor.map_or(1.0, |monitor| monitor.scale_factor()),
        max_extent,
    );
    extent
}

#[cfg(windows)]
fn windows_orb_extent(extent: f64, scale: f64, max_extent: f64) -> f64 {
    // 同时对齐 CSS 和物理像素，而不是只取整 DIP：150% 下 65 DIP 会变成
    // 98px 窗口，但 WebView2 的绘制区域会向上取到 99px，裁掉右侧和底部。
    // 在目标值邻域内选最近的双重整数尺寸（150% 为偶数 DIP，125% 为 4 的倍数）。
    let min_dip = ORB_SIZE_PX_MIN as u32;
    let max_dip = max_extent.floor().max(ORB_SIZE_PX_MIN) as u32;
    let center = extent.round().clamp(ORB_SIZE_PX_MIN, max_extent) as u32;
    let low = center.saturating_sub(20).max(min_dip);
    let high = center.saturating_add(20).min(max_dip);
    (low..=high)
        .map(f64::from)
        .filter(|logical| {
            let physical = logical * scale;
            (physical - physical.round()).abs() < 1e-6
        })
        .min_by(|a, b| (a - extent).abs().total_cmp(&(b - extent).abs()))
        .unwrap_or_else(|| extent.round().clamp(ORB_SIZE_PX_MIN, f64::from(max_dip)))
}

fn any_existing_window(app: &tauri::AppHandle) -> Option<tauri::WebviewWindow> {
    app.get_webview_window("main")
        .or_else(|| app.webview_windows().into_values().next())
}

/// 悬浮球窗口尚未创建时（首次显示前），借用其它已存在窗口查询主显示器，
/// 仅用于给出一个合理的初始尺寸；实际所在显示器会在定位后重新校正。
fn primary_monitor_for(app: &tauri::AppHandle) -> Option<tauri::Monitor> {
    let window = any_existing_window(app)?;
    window
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| window.current_monitor().ok().flatten())
}

fn window_monitor_for_sizing(window: &tauri::WebviewWindow) -> Option<tauri::Monitor> {
    window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())
}

fn current_settings(app: &tauri::AppHandle) -> FloatingOrbSettings {
    app.state::<RuntimeState>()
        .floating_orb
        .lock()
        .map(|settings| {
            let mut settings = settings.clone();
            settings.size_percent = normalized_orb_size_percent(settings.size_percent);
            settings.opacity = normalized_orb_opacity(settings.opacity);
            settings.glass_tint = settings.glass_tint.min(ORB_GLASS_TINT_MAX);
            settings.glass_border = settings.glass_border.min(ORB_GLASS_BORDER_MAX);
            settings
        })
        .unwrap_or_default()
}

#[cfg(any(target_os = "macos", test))]
fn css_native_look(theme: Theme, settings: &FloatingOrbSettings) -> Look {
    use sayit_overlay_core::look::{Glass, GlassMaterial, Profile};
    Look {
        profile: Profile::Css,
        theme,
        glass: settings.glass_enabled.then(|| Glass {
            material: match settings.glass_material {
                FloatingOrbGlassMaterial::UnderWindow => GlassMaterial::UnderWindow,
                FloatingOrbGlassMaterial::Content => GlassMaterial::Content,
                FloatingOrbGlassMaterial::Sidebar => GlassMaterial::Sidebar,
            },
            tint_percent: settings.glass_tint,
            border_percent: settings.glass_border,
        }),
        locale: crate::i18n::overlay_locale(),
    }
}

pub(crate) fn native_look(app: &tauri::AppHandle) -> Look {
    #[cfg(any(windows, target_os = "macos"))]
    let theme = app
        .state::<RuntimeState>()
        .app_settings
        .lock()
        .map(|settings| theme_from_json(&settings.theme))
        .unwrap_or(Theme::DEFAULT);
    #[cfg(target_os = "macos")]
    {
        css_native_look(theme, &current_settings(app))
    }
    #[cfg(windows)]
    {
        Look {
            profile: sayit_overlay_core::look::Profile::WindowsLegacy,
            theme,
            glass: None,
            locale: crate::i18n::overlay_locale(),
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = app;
        Look::WINDOWS_LEGACY
    }
}

fn apply_native_glass(
    window: &tauri::WebviewWindow,
    enabled: bool,
    radius: f64,
    material: FloatingOrbGlassMaterial,
    tint: u8,
) {
    #[cfg(target_os = "macos")]
    {
        let _ = tint;
        let _ = window_vibrancy::clear_vibrancy(window);
        if enabled {
            let material = if window.label() == "main" {
                // 主窗口需要的是整个窗口背后的系统模糊，侧栏材质用于整窗时会产生
                // 过强的乳白/灰色覆盖，看起来更像普通半透明层。
                window_vibrancy::NSVisualEffectMaterial::UnderWindowBackground
            } else {
                match material {
                    FloatingOrbGlassMaterial::UnderWindow => {
                        window_vibrancy::NSVisualEffectMaterial::UnderWindowBackground
                    }
                    FloatingOrbGlassMaterial::Content => {
                        window_vibrancy::NSVisualEffectMaterial::ContentBackground
                    }
                    FloatingOrbGlassMaterial::Sidebar => {
                        window_vibrancy::NSVisualEffectMaterial::Sidebar
                    }
                }
            };
            if let Err(error) = window_vibrancy::apply_vibrancy(
                window,
                material,
                Some(window_vibrancy::NSVisualEffectState::Active),
                Some(radius),
            ) {
                eprintln!("[floating-orb] macOS 毛玻璃不可用: {error}");
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = material;
        let _ = window_vibrancy::clear_blur(window);
        let _ = window_vibrancy::clear_acrylic(window);
        let _ = window_vibrancy::clear_mica(window);
        if enabled {
            let tint_alpha = ((tint.min(ORB_GLASS_TINT_MAX) as u16 * 255) / 100) as u8;
            let (red, green, blue) = current_theme_glass_tint_rgb(window.app_handle());
            if let Err(error) =
                window_vibrancy::apply_acrylic(window, Some((red, green, blue, tint_alpha)))
            {
                eprintln!("[floating-orb] Windows Acrylic 不可用: {error}");
            }
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = (window, enabled, radius, material, tint);
}

fn native_glass_radius(window: &tauri::WebviewWindow, settings: &FloatingOrbSettings) -> f64 {
    match window.label() {
        FLOATING_ORB_LABEL => {
            orb_window_extent(
                settings.size_percent,
                window_monitor_for_sizing(window).as_ref(),
            ) / 2.0
        }
        FLOATING_ORB_MENU_LABEL => 14.0,
        "dictation-indicator" | "assistant-answer" => 16.0,
        _ => 0.0,
    }
}

pub(crate) fn sync_system_glass_window(window: &tauri::WebviewWindow) {
    let settings = current_settings(window.app_handle());
    apply_native_glass(
        window,
        settings.glass_enabled,
        native_glass_radius(window, &settings),
        settings.glass_material,
        settings.glass_tint,
    );
}

pub(crate) fn sync_system_glass_windows(app: &tauri::AppHandle) {
    crate::desktop::native_common::native_overlay_set_look(native_look(app));
    for label in [
        "main",
        FLOATING_ORB_LABEL,
        FLOATING_ORB_MENU_LABEL,
        "dictation-indicator",
        "assistant-answer",
        crate::desktop::context_debug::CONTEXT_DEBUG_WINDOW_LABEL,
    ] {
        if let Some(window) = app.get_webview_window(label) {
            sync_system_glass_window(&window);
        }
    }
}

fn native_glass_appearance_changed(
    previous: &FloatingOrbSettings,
    current: &FloatingOrbSettings,
) -> bool {
    previous.glass_enabled != current.glass_enabled
        || (current.glass_enabled
            && ((cfg!(target_os = "macos") && previous.glass_material != current.glass_material)
                || (cfg!(windows) && previous.glass_tint != current.glass_tint)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MonitorRect {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl MonitorRect {
    fn from_monitor(monitor: &tauri::Monitor) -> Self {
        let area = monitor.work_area();
        Self {
            x: area.position.x,
            y: area.position.y,
            width: area.size.width,
            height: area.size.height,
        }
    }

    fn px_rect(self) -> PxRect {
        PxRect::new(self.x, self.y, self.width as i32, self.height as i32)
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x
            && y >= self.y
            && x < self.x.saturating_add_unsigned(self.width)
            && y < self.y.saturating_add_unsigned(self.height)
    }

    fn distance_squared(&self, x: i32, y: i32) -> i64 {
        let center_x = self.x as i64 + self.width as i64 / 2;
        let center_y = self.y as i64 + self.height as i64 / 2;
        let dx = center_x - x as i64;
        let dy = center_y - y as i64;
        dx * dx + dy * dy
    }
}

fn monitor_for_window(
    position: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
    monitors: &[MonitorRect],
) -> Option<MonitorRect> {
    let center_x = position.x.saturating_add((size.width / 2) as i32);
    let center_y = position.y.saturating_add((size.height / 2) as i32);
    monitors
        .iter()
        .copied()
        .find(|monitor| monitor.contains(center_x, center_y))
        .or_else(|| {
            monitors
                .iter()
                .copied()
                .min_by_key(|monitor| monitor.distance_squared(center_x, center_y))
        })
}

fn clamp_orb_position(
    position: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
    monitors: &[MonitorRect],
) -> tauri::PhysicalPosition<i32> {
    let Some(monitor) = monitor_for_window(position, size, monitors) else {
        return position;
    };
    let min_x = monitor
        .x
        .saturating_sub(size.width as i32)
        .saturating_add(MIN_VISIBLE_EDGE);
    let max_x = monitor
        .x
        .saturating_add_unsigned(monitor.width)
        .saturating_sub(MIN_VISIBLE_EDGE);
    let min_y = monitor
        .y
        .saturating_sub(size.height as i32)
        .saturating_add(MIN_VISIBLE_EDGE);
    let max_y = monitor
        .y
        .saturating_add_unsigned(monitor.height)
        .saturating_sub(MIN_VISIBLE_EDGE);
    tauri::PhysicalPosition::new(
        position.x.clamp(min_x, max_x),
        position.y.clamp(min_y, max_y),
    )
}

fn position_is_on_a_monitor(
    position: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
    monitors: &[MonitorRect],
) -> bool {
    let right = position.x.saturating_add_unsigned(size.width);
    let bottom = position.y.saturating_add_unsigned(size.height);
    monitors.iter().any(|monitor| {
        let monitor_right = monitor.x.saturating_add_unsigned(monitor.width);
        let monitor_bottom = monitor.y.saturating_add_unsigned(monitor.height);
        let visible_width = right
            .min(monitor_right)
            .saturating_sub(position.x.max(monitor.x));
        let visible_height = bottom
            .min(monitor_bottom)
            .saturating_sub(position.y.max(monitor.y));
        visible_width >= MIN_VISIBLE_EDGE && visible_height >= MIN_VISIBLE_EDGE
    })
}

fn resolve_idle_position(
    saved: Option<tauri::PhysicalPosition<i32>>,
    fallback: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
    monitors: &[MonitorRect],
) -> tauri::PhysicalPosition<i32> {
    let position = saved
        .filter(|position| position_is_on_a_monitor(*position, size, monitors))
        .unwrap_or(fallback);
    clamp_orb_position(position, size, monitors)
}

/// 这次位置变化要不要写回配置。
///
/// 悬浮球的位置只有用户拖出来的那一个才算数；其余移动都是从它**推导**出来的
/// （回退默认位、夹持回可见区、缩放后重新居中）。显示器临时缺失时
/// `resolve_idle_position` 会退回主屏默认位，而这个 set_position 同样会触发
/// `WindowEvent::Moved`；若照写不误，用户摆在那块屏上的位置就被回退值永久覆盖，
/// 插回显示器也再也找不回来了。
fn should_persist_orb_position(
    saved: Option<tauri::PhysicalPosition<i32>>,
    size: tauri::PhysicalSize<u32>,
    monitors: &[MonitorRect],
    dragged_by_user: bool,
) -> bool {
    if dragged_by_user {
        return true;
    }
    // 已保存的位置还在某块屏上：当前位置是它本人或它的夹持结果，写回无害。
    saved.is_none_or(|saved| position_is_on_a_monitor(saved, size, monitors))
}

fn resolve_menu_position(
    orb_position: tauri::PhysicalPosition<i32>,
    orb_size: tauri::PhysicalSize<u32>,
    menu_size: tauri::PhysicalSize<u32>,
    gap: i32,
    monitors: &[MonitorRect],
) -> tauri::PhysicalPosition<i32> {
    let work = monitor_for_window(orb_position, orb_size, monitors)
        .map(MonitorRect::px_rect)
        .unwrap_or_default();
    let orb = PxRect::new(
        orb_position.x,
        orb_position.y,
        orb_size.width as i32,
        orb_size.height as i32,
    );
    let (x, y) = orb_menu::place(
        orb,
        (menu_size.width as i32, menu_size.height as i32),
        gap,
        work,
    );
    tauri::PhysicalPosition::new(x, y)
}

fn point_is_inside_window(
    point: tauri::PhysicalPosition<f64>,
    position: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
) -> bool {
    point.x >= position.x as f64
        && point.y >= position.y as f64
        && point.x < position.x as f64 + size.width as f64
        && point.y < position.y as f64 + size.height as f64
}

fn ease_out_cubic(progress: f64) -> f64 {
    let progress = progress.clamp(0.0, 1.0);
    1.0 - (1.0 - progress).powi(3)
}

fn interpolate_orb_position(
    start: tauri::PhysicalPosition<i32>,
    target: tauri::PhysicalPosition<i32>,
    progress: f64,
) -> tauri::PhysicalPosition<i32> {
    let progress = ease_out_cubic(progress);
    let interpolate = |start: i32, target: i32| {
        (start as f64 + (target as f64 - start as f64) * progress).round() as i32
    };
    tauri::PhysicalPosition::new(
        interpolate(start.x, target.x),
        interpolate(start.y, target.y),
    )
}

pub(crate) fn is_cursor_over_floating_orb(app: &tauri::AppHandle) -> bool {
    // 原生悬浮球没有 WebView 窗口，直接按真实指针位置与原生窗口矩形判断。
    if use_native_orb() {
        return crate::desktop::native_orb::native_orb_cursor_over();
    }
    let Some(window) = app.get_webview_window(FLOATING_ORB_LABEL) else {
        return false;
    };
    if !window.is_visible().unwrap_or(false) {
        return false;
    }
    #[cfg(target_os = "macos")]
    if window
        .ns_window()
        .ok()
        .is_some_and(crate::macos_native::floating_orb_owns_pointer_event)
    {
        return true;
    }
    let (Ok(cursor), Ok(position), Ok(size)) = (
        app.cursor_position(),
        window.outer_position(),
        window.outer_size(),
    ) else {
        return false;
    };
    point_is_inside_window(cursor, position, size)
}

/// 悬浮球在其它应用处于前台时（这正是它存在的意义）不会收到窗口本地的
/// mouseMoved/mouseEntered/mouseExited 事件——macOS 只把这类持续追踪事件
/// 派发给当前前台应用的窗口，跟是否设置 acceptsMouseMovedEvents 无关；
/// 只有 mouseDown/mouseUp 这类离散点击事件会照常送达。这就是 CSS
/// `:hover` 平时完全不生效、只有按住拖动时才短暂"生效"、松手后又永远
/// 卡住不清除的根本原因。这里改成用 cursor_position() 轮询真实指针
/// 位置（不依赖任何事件订阅，不受前台应用状态影响），只在悬停状态
/// 发生变化时才发一次事件，前端据此切换一个 class 来驱动视觉效果，
/// 不再依赖原生 :hover。
const ORB_HOVER_POLL_INTERVAL_MS: u64 = 60;

fn cursor_is_over_floating_orb_now(app: &tauri::AppHandle, window: &tauri::WebviewWindow) -> bool {
    if !window.is_visible().unwrap_or(false) {
        return false;
    }
    let (Ok(cursor), Ok(position), Ok(size)) = (
        app.cursor_position(),
        window.outer_position(),
        window.outer_size(),
    ) else {
        return false;
    };
    point_is_inside_window(cursor, position, size)
}

pub(crate) fn start_floating_orb_hover_watcher(app: tauri::AppHandle) {
    // 原生悬浮球用 WM_MOUSEMOVE + TrackMouseEvent 拿到真实悬停，不需要轮询。
    if use_native_orb() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let mut hovering = false;
        loop {
            sleep(Duration::from_millis(ORB_HOVER_POLL_INTERVAL_MS)).await;
            let Some(window) = app.get_webview_window(FLOATING_ORB_LABEL) else {
                hovering = false;
                continue;
            };
            let now_hovering = cursor_is_over_floating_orb_now(&app, &window);
            if now_hovering != hovering {
                hovering = now_hovering;
                let _ = window.emit("floating-orb-hover", hovering);
            }
        }
    });
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn reopen_suppression_is_active(deadline_ms: u64, current_ms: u64) -> bool {
    deadline_ms > current_ms
}

fn should_suppress_reopen_event(
    cursor_over_orb: bool,
    pointer_over_dock: bool,
    suppression_active: bool,
) -> bool {
    // 指针仍在悬浮球上时一定是悬浮球交互；否则 Dock 命中优先视为用户
    // 主动打开，不能被拖拽后的延迟抑制期误伤。
    cursor_over_orb || (!pointer_over_dock && suppression_active)
}

pub(crate) fn mark_floating_orb_interaction(app: &tauri::AppHandle) {
    app.state::<RuntimeState>()
        .floating_orb_runtime
        .suppress_main_reopen_until_ms
        .store(
            now_millis().saturating_add(ORB_MAIN_REOPEN_SUPPRESSION_MS),
            Ordering::Release,
        );
}

pub(crate) fn should_suppress_main_reopen(app: &tauri::AppHandle) -> bool {
    let cursor_over_orb = is_cursor_over_floating_orb(app);
    #[cfg(target_os = "macos")]
    let pointer_over_dock = crate::macos_native::pointer_is_over_dock();
    #[cfg(not(target_os = "macos"))]
    let pointer_over_dock = false;
    let deadline_ms = app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .suppress_main_reopen_until_ms
        .load(Ordering::Acquire);
    should_suppress_reopen_event(
        cursor_over_orb,
        pointer_over_dock,
        reopen_suppression_is_active(deadline_ms, now_millis()),
    )
}

fn monitor_rects(window: &tauri::WebviewWindow) -> Vec<MonitorRect> {
    window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(MonitorRect::from_monitor)
        .collect()
}

/// 不依赖具体窗口的显示器列表，原生悬浮球（没有 WebviewWindow）与
/// 菜单定位都走这里。
fn app_monitor_rects(app: &tauri::AppHandle) -> Vec<MonitorRect> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(MonitorRect::from_monitor)
        .collect()
}

/// 原生小窗口记住的左上角是否仍落在某块显示器上（至少露出一小块）。
pub(crate) fn origin_is_on_a_monitor(app: &tauri::AppHandle, x: i32, y: i32) -> bool {
    let edge = MIN_VISIBLE_EDGE as u32;
    position_is_on_a_monitor(
        tauri::PhysicalPosition::new(x, y),
        tauri::PhysicalSize::new(edge, edge),
        &app_monitor_rects(app),
    )
}

/// 包含指定点的显示器；不在任何显示器内时取中心距离最近的一块。
fn monitor_at_point(monitors: &[tauri::Monitor], x: i32, y: i32) -> Option<&tauri::Monitor> {
    monitors
        .iter()
        .find(|monitor| MonitorRect::from_monitor(monitor).contains(x, y))
        .or_else(|| {
            monitors
                .iter()
                .min_by_key(|monitor| MonitorRect::from_monitor(monitor).distance_squared(x, y))
        })
}

fn default_position(
    app: &tauri::AppHandle,
    monitor: Option<&tauri::Monitor>,
) -> tauri::PhysicalPosition<i32> {
    let Some(monitor) = monitor else {
        return tauri::PhysicalPosition::new(24, 120);
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let size = (orb_window_extent(current_settings(app).size_percent, Some(monitor)) * scale)
        .round() as i32;
    let margin = (DEFAULT_MARGIN * scale).round() as i32;
    tauri::PhysicalPosition::new(
        area.position
            .x
            .saturating_add_unsigned(area.size.width)
            .saturating_sub(size)
            .saturating_sub(margin),
        area.position
            .y
            .saturating_add_unsigned(area.size.height / 2)
            .saturating_sub(size / 2),
    )
}

fn saved_position(app: &tauri::AppHandle) -> Option<tauri::PhysicalPosition<i32>> {
    app.state::<RuntimeState>()
        .floating_orb
        .lock()
        .ok()
        .and_then(|settings| settings.position)
        .map(|position| tauri::PhysicalPosition::new(position.x, position.y))
}

fn resolved_idle_position(window: &tauri::WebviewWindow) -> tauri::PhysicalPosition<i32> {
    let scale = window.scale_factor().unwrap_or(1.0);
    let extent = orb_window_extent(
        current_settings(window.app_handle()).size_percent,
        window_monitor_for_sizing(window).as_ref(),
    );
    let size = tauri::PhysicalSize::new(
        (extent * scale).round() as u32,
        (extent * scale).round() as u32,
    );
    let monitor = window
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| window.current_monitor().ok().flatten());
    resolve_idle_position(
        saved_position(window.app_handle()),
        default_position(window.app_handle(), monitor.as_ref()),
        size,
        &monitor_rects(window),
    )
}

/// 原生悬浮球（没有 WebviewWindow）的归位/初始矩形，单位为 DesktopPx。
/// 沿用 saved→monitor→clamp 的同一套数学。
fn native_idle_rect(app: &tauri::AppHandle, settings: &FloatingOrbSettings) -> (i32, i32, i32) {
    let monitors = app.available_monitors().unwrap_or_default();
    let rects: Vec<MonitorRect> = monitors.iter().map(MonitorRect::from_monitor).collect();
    let saved = saved_position(app);
    // 已保存位置所在的显示器优先；否则主显示器（available_monitors 里按
    // 工作区原点匹配），再退任意一块。
    let monitor = saved
        .and_then(|position| {
            monitors
                .iter()
                .find(|monitor| MonitorRect::from_monitor(monitor).contains(position.x, position.y))
        })
        .or_else(|| {
            let primary = app.primary_monitor().ok().flatten()?;
            let origin = primary.work_area().position;
            monitors
                .iter()
                .find(|monitor| monitor.work_area().position == origin)
        })
        .or_else(|| monitors.first());
    let extent = orb_window_extent(settings.size_percent, monitor);
    let scale = monitor.map_or(1.0, |monitor| monitor.scale_factor());
    let size = (extent * scale).round().max(1.0) as u32;
    let size = tauri::PhysicalSize::new(size, size);
    let position = resolve_idle_position(saved, default_position(app, monitor), size, &rects);
    (position.x, position.y, size.width as i32)
}

/// 悬浮球窗口后端开关：SAYIT_NATIVE_ORB=0 回退 WebView，其它已设置值启用
/// 原生窗口；未设置时取平台默认（Windows 与 macOS 均开启）。
fn use_native_orb() -> bool {
    crate::desktop::native_orb::native_orb_enabled()
}

/// 悬浮球的窗口后端：原生窗口或 Tauri WebView。
/// 业务代码只面对 OrbUi；原生侧没有 WebviewWindow，窗口操作经命令队列
/// 投递到原生 UI 线程（见 native_orb.rs）。
#[derive(Clone)]
enum OrbUi {
    Native,
    Webview(tauri::WebviewWindow),
}

impl OrbUi {
    /// 已存在的悬浮球窗口；原生模式以原生 UI 线程是否已启动为准。
    fn current(app: &tauri::AppHandle) -> Option<Self> {
        if use_native_orb() {
            return crate::desktop::native_orb::native_orb_started().then_some(Self::Native);
        }
        app.get_webview_window(FLOATING_ORB_LABEL)
            .map(Self::Webview)
    }

    /// 懒创建：确保窗口存在并返回。原生模式首次调用会启动原生 UI 线程。
    fn ensure(app: &tauri::AppHandle) -> Result<Self, String> {
        if use_native_orb() {
            ensure_native_orb(app)?;
            return Ok(Self::Native);
        }
        ensure_floating_orb_window(app).map(Self::Webview)
    }

    fn show(&self) -> Result<(), String> {
        match self {
            Self::Native => {
                crate::desktop::native_orb::native_orb_show();
                Ok(())
            }
            Self::Webview(window) => window.show().map_err(|error| format!("显示悬浮球失败：{error}")),
        }
    }

    fn hide(&self) -> Result<(), String> {
        match self {
            Self::Native => {
                crate::desktop::native_orb::native_orb_hide();
                Ok(())
            }
            Self::Webview(window) => window.hide().map_err(|error| format!("隐藏悬浮球失败：{error}")),
        }
    }

    /// interactive=false 等价于 WebView 的 set_ignore_cursor_events(true)。
    fn set_interactive(&self, interactive: bool) -> Result<(), String> {
        match self {
            Self::Native => {
                crate::desktop::native_orb::native_orb_set_interactive(interactive);
                Ok(())
            }
            Self::Webview(window) => window
                .set_ignore_cursor_events(!interactive)
                .map_err(|error| format!("切换悬浮球交互失败：{error}")),
        }
    }

    fn outer_position(&self) -> Result<tauri::PhysicalPosition<i32>, String> {
        match self {
            Self::Native => crate::desktop::native_orb::native_orb_rect()
                .map(|(x, y, _)| tauri::PhysicalPosition::new(x, y))
                .ok_or_else(|| "原生悬浮球位置不可用".to_string()),
            Self::Webview(window) => window
                .outer_position()
                .map_err(|error| format!("读取悬浮球位置失败：{error}")),
        }
    }

    fn outer_size(&self) -> Result<tauri::PhysicalSize<u32>, String> {
        match self {
            Self::Native => crate::desktop::native_orb::native_orb_rect()
                .map(|(_, _, size)| tauri::PhysicalSize::new(size as u32, size as u32))
                .ok_or_else(|| "原生悬浮球尺寸不可用".to_string()),
            Self::Webview(window) => window
                .outer_size()
                .map_err(|error| format!("读取悬浮球尺寸失败：{error}")),
        }
    }

    fn is_visible(&self) -> bool {
        match self {
            Self::Native => crate::desktop::native_orb::native_orb_is_visible(),
            Self::Webview(window) => window.is_visible().unwrap_or(false),
        }
    }

    fn set_position(&self, position: tauri::PhysicalPosition<i32>) -> Result<(), String> {
        match self {
            Self::Native => {
                crate::desktop::native_orb::native_orb_move_to(position.x, position.y);
                Ok(())
            }
            Self::Webview(window) => window
                .set_position(position)
                .map_err(|error| format!("移动悬浮球失败：{error}")),
        }
    }

    fn scale_factor(&self, app: &tauri::AppHandle) -> f64 {
        match self {
            Self::Native => {
                let monitors = app.available_monitors().unwrap_or_default();
                crate::desktop::native_orb::native_orb_rect()
                    .and_then(|(x, y, size)| {
                        monitor_at_point(&monitors, x + size / 2, y + size / 2)
                    })
                    .or_else(|| monitors.first())
                    .map_or(1.0, |monitor| monitor.scale_factor())
            }
            Self::Webview(window) => window.scale_factor().unwrap_or(1.0),
        }
    }

    /// outer_size 读取失败时的估算尺寸（按当前设置与所在显示器缩放计算）。
    fn estimated_size(&self, app: &tauri::AppHandle) -> tauri::PhysicalSize<u32> {
        let extent = match self {
            Self::Native => {
                let (_, _, size) = native_idle_rect(app, &current_settings(app));
                return tauri::PhysicalSize::new(size as u32, size as u32);
            }
            Self::Webview(window) => orb_window_extent(
                current_settings(app).size_percent,
                window_monitor_for_sizing(window).as_ref(),
            ),
        };
        let scale = self.scale_factor(app);
        let size = (extent * scale).round() as u32;
        tauri::PhysicalSize::new(size, size)
    }

    fn resize_to_percent(&self, app: &tauri::AppHandle, size_percent: u16) -> Result<(), String> {
        match self {
            Self::Native => resize_native_orb(app, size_percent),
            Self::Webview(window) => resize_floating_orb_window(window, size_percent),
        }
    }
}

/// 原生悬浮球的懒创建：启动原生 UI 线程并按当前设置配置矩形/透明度。
/// 与 WebView 路径一样，瞬时（鼠标手势）模式下创建后先不显示。
fn ensure_native_orb(app: &tauri::AppHandle) -> Result<(), String> {
    use crate::desktop::native_orb as orb;
    orb::native_orb_attach(app);
    crate::desktop::native_common::native_overlay_set_look(native_look(app));
    if !orb::native_orb_started() {
        let settings = current_settings(app);
        let (x, y, size) = native_idle_rect(app, &settings);
        orb::native_orb_configure(x, y, size, settings.opacity);
    }
    if !app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .transient
        .load(Ordering::Acquire)
    {
        orb::native_orb_show();
    }
    emit_config(app, &current_settings(app));
    Ok(())
}

/// 原生悬浮球调整尺寸：与 WebView 路径一样围绕中心缩放并夹持回可见区。
fn resize_native_orb(app: &tauri::AppHandle, size_percent: u16) -> Result<(), String> {
    use crate::desktop::native_orb as orb;
    let Some((x, y, size)) = orb::native_orb_rect() else {
        return Ok(());
    };
    let monitors = app.available_monitors().unwrap_or_default();
    let monitor = monitor_at_point(&monitors, x + size / 2, y + size / 2);
    let extent = orb_window_extent(size_percent, monitor);
    let scale = monitor.map_or(1.0, |monitor| monitor.scale_factor());
    // Windows 的 windows_orb_extent 保证 extent * scale 是整数；macOS 依赖 round() 取整。
    let new_size = (extent * scale).round().max(1.0) as i32;
    if new_size == size {
        return Ok(());
    }
    let center_x = x as f64 + size as f64 / 2.0;
    let center_y = y as f64 + size as f64 / 2.0;
    let position = tauri::PhysicalPosition::new(
        (center_x - new_size as f64 / 2.0).round() as i32,
        (center_y - new_size as f64 / 2.0).round() as i32,
    );
    let position = clamp_orb_position(
        position,
        tauri::PhysicalSize::new(new_size as u32, new_size as u32),
        &monitors
            .iter()
            .map(MonitorRect::from_monitor)
            .collect::<Vec<_>>(),
    );
    orb::native_orb_set_rect(position.x, position.y, new_size);
    Ok(())
}

/// 原生悬浮球开始拖拽（原生窗口过程调用）：抑制主窗口重开并标记
/// 「这次位置变化是用户亲手拖出来的」。
pub(crate) fn native_orb_drag_started(app: &tauri::AppHandle) {
    crate::desktop::native_orb_menu::native_orb_menu_hide();
    mark_floating_orb_interaction(app);
    app.state::<RuntimeState>()
        .floating_orb_runtime
        .dragged_by_user
        .store(true, Ordering::Release);
}

/// 原生悬浮球拖拽结束（系统移动循环返回后）：按调度持久化最终位置。
/// WebView 路径靠 Tauri 窗口 Moved 事件触发同一个调度，原生窗口没有
/// 这个事件，拖拽结束时主动调。
pub(crate) fn native_orb_drag_finished(app: &tauri::AppHandle) {
    schedule_remember_floating_orb_position(app.clone());
}

pub(crate) fn ensure_floating_orb_window(
    app: &tauri::AppHandle,
) -> Result<tauri::WebviewWindow, String> {
    if let Some(window) = app.get_webview_window(FLOATING_ORB_LABEL) {
        return Ok(window);
    }
    let settings = current_settings(app);
    let initial_monitor = primary_monitor_for(app);
    let extent = orb_window_extent(settings.size_percent, initial_monitor.as_ref());
    let builder = WebviewWindowBuilder::new(
        app,
        FLOATING_ORB_LABEL,
        WebviewUrl::App("floating-orb.html".into()),
    )
    .title(crate::i18n::tr3("语音输入悬浮球", "語音輸入懸浮球", "Voice Floating Orb"))
    .inner_size(extent, extent)
    .resizable(false)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .theme(current_window_theme(app))
    .focusable(false)
    .focused(false)
    .visible(false)
    .shadow(false)
    .transparent(true)
    .visible_on_all_workspaces(true);
    // 无边框仍保留 Windows 的默认最小跟踪宽度；只设 inner_size/resizable
    // 会把小圆窗撑成胶囊。显式覆盖最小尺寸，并移除无意义的最大/最小化按钮。
    #[cfg(windows)]
    let builder = builder
        .scroll_bar_style(tauri::webview::ScrollBarStyle::FluentOverlay)
        .min_inner_size(ORB_SIZE_PX_MIN, ORB_SIZE_PX_MIN)
        .maximizable(false)
        .minimizable(false);
    let window = builder
        .build()
        .map_err(|error| format!("创建悬浮球窗口失败：{error}"))?;
    #[cfg(target_os = "macos")]
    if let Err(error) = window
        .ns_window()
        .map_err(|error| format!("读取 macOS 悬浮球窗口失败：{error}"))
        .and_then(|window| crate::macos_native::configure_floating_orb_window(window, true))
    {
        let _ = window.destroy();
        return Err(error);
    }
    apply_native_glass(
        &window,
        settings.glass_enabled,
        extent / 2.0,
        settings.glass_material,
        settings.glass_tint,
    );
    let position = resolved_idle_position(&window);
    window
        .set_position(position)
        .map_err(|error| format!("定位悬浮球失败：{error}"))?;
    // 定位后所在的显示器可能与创建时用于估算初始尺寸的显示器不同（例如上次
    // 会话把悬浮球留在副屏），这里按实际所在显示器重新校正一次大小，
    // 确保百分比大小在不同屏幕上呈现一致的相对视觉尺寸。
    let _ = resize_floating_orb_window(&window, settings.size_percent);
    if !app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .transient
        .load(Ordering::Acquire)
    {
        window
            .show()
            .map_err(|error| format!("显示悬浮球失败：{error}"))?;
    }
    emit_config(app, &settings);
    Ok(window)
}

fn resize_floating_orb_window(
    window: &tauri::WebviewWindow,
    size_percent: u16,
) -> Result<(), String> {
    let extent = orb_window_extent(size_percent, window_monitor_for_sizing(window).as_ref());
    let old_size = window
        .outer_size()
        .map_err(|error| format!("读取悬浮球尺寸失败：{error}"))?;
    let old_position = window
        .outer_position()
        .map_err(|error| format!("读取悬浮球位置失败：{error}"))?;
    // 先用浮点算出中心点，最后统一取整一次；如果分两步各自做整数除法
    // （差值 / 2 再相加），奇数差值会被截断，反复缩放会让偏差累积成
    // 明显的位置漂移，而不是稳定地围绕中心缩放。
    let center_x = old_position.x as f64 + old_size.width as f64 / 2.0;
    let center_y = old_position.y as f64 + old_size.height as f64 / 2.0;
    window
        .set_size(tauri::LogicalSize::new(extent, extent))
        .map_err(|error| format!("调整悬浮球尺寸失败：{error}"))?;
    // 逻辑尺寸换算成物理像素时的取整方式因平台而异，不一定和我们自己算的
    // 一致；用 set_size 之后 OS 实际报告的尺寸来居中，而不是我们自己算的
    // 理论值，否则每次取整偏差都会朝同一方向，反复调整就会累积成明显的
    // 位置漂移。若实际尺寸和调整前完全一样（例如只是重新应用了一遍相同的
    // 设置），直接跳过重新定位，避免无意义的抖动。
    let actual_size = window
        .outer_size()
        .map_err(|error| format!("读取悬浮球尺寸失败：{error}"))?;
    if actual_size == old_size {
        return Ok(());
    }
    let position = tauri::PhysicalPosition::new(
        (center_x - actual_size.width as f64 / 2.0).round() as i32,
        (center_y - actual_size.height as f64 / 2.0).round() as i32,
    );
    let position = clamp_orb_position(position, actual_size, &monitor_rects(window));
    window
        .set_position(position)
        .map_err(|error| format!("调整悬浮球位置失败：{error}"))
}

fn config_payload(settings: &FloatingOrbSettings) -> serde_json::Value {
    json!({
        "enabled": settings.enabled,
        "position": settings.position,
        "autoEnter": settings.auto_enter,
        "sizePercent": normalized_orb_size_percent(settings.size_percent),
        "opacity": normalized_orb_opacity(settings.opacity),
        "glassEnabled": settings.glass_enabled,
        "glassMaterial": settings.glass_material,
        "glassTint": settings.glass_tint.min(ORB_GLASS_TINT_MAX),
        "glassBorder": settings.glass_border.min(ORB_GLASS_BORDER_MAX),
    })
}

fn emit_config(app: &tauri::AppHandle, settings: &FloatingOrbSettings) {
    // 配置是跨窗口状态：只广播一次，主窗口也必须同步菜单中的修改。
    let _ = app.emit("floating-orb-config", config_payload(settings));
    crate::desktop::native_orb_menu::native_orb_menu_update(orb_menu_view_for_app(
        app, settings, None,
    ));
}

pub(crate) fn orb_execution_mode(
    mode: crate::application::execution_mode::ExecutionMode,
) -> OrbExecutionMode {
    match mode {
        crate::application::execution_mode::ExecutionMode::Custom => OrbExecutionMode::Custom,
        crate::application::execution_mode::ExecutionMode::Local => OrbExecutionMode::Local,
        crate::application::execution_mode::ExecutionMode::Cloud => OrbExecutionMode::Cloud,
    }
}

pub(crate) fn execution_mode_from_orb(
    mode: OrbExecutionMode,
) -> crate::application::execution_mode::ExecutionMode {
    match mode {
        OrbExecutionMode::Custom => crate::application::execution_mode::ExecutionMode::Custom,
        OrbExecutionMode::Local => crate::application::execution_mode::ExecutionMode::Local,
        OrbExecutionMode::Cloud => crate::application::execution_mode::ExecutionMode::Cloud,
    }
}

pub(crate) fn sync_execution_mode(
    app: &tauri::AppHandle,
    mode: crate::application::execution_mode::ExecutionMode,
) {
    let orb_mode = orb_execution_mode(mode);
    crate::desktop::native_orb::native_orb_set_execution_mode(orb_mode);
    let settings = current_settings(app);
    crate::desktop::native_orb_menu::native_orb_menu_update(orb_menu_view(
        &settings, orb_mode, None,
    ));
}

pub(crate) fn orb_menu_view_for_app(
    app: &tauri::AppHandle,
    settings: &FloatingOrbSettings,
    error: Option<String>,
) -> OrbMenuView {
    let mode = crate::application::execution_mode::current_mode(&app.state::<RuntimeState>());
    orb_menu_view(settings, orb_execution_mode(mode), error)
}

/// 原生设置面板的快照；取值范围只在这里给出。
pub(crate) fn orb_menu_view(
    settings: &FloatingOrbSettings,
    execution_mode: OrbExecutionMode,
    error: Option<String>,
) -> OrbMenuView {
    OrbMenuView {
        size_percent: normalized_orb_size_percent(settings.size_percent),
        size_range: (ORB_SIZE_PERCENT_MIN, ORB_SIZE_PERCENT_MAX),
        opacity: normalized_orb_opacity(settings.opacity),
        opacity_range: (ORB_OPACITY_MIN, ORB_OPACITY_MAX),
        auto_enter: settings.auto_enter,
        execution_mode,
        error,
    }
}

pub(crate) fn floating_orb_settings(app: &tauri::AppHandle) -> FloatingOrbSettings {
    current_settings(app)
}

fn apply_floating_orb_config(app: &tauri::AppHandle, ui: &OrbUi) -> Result<(), String> {
    let settings = current_settings(app);
    ui.resize_to_percent(app, settings.size_percent)?;
    match ui {
        OrbUi::Native => {
            crate::desktop::native_common::native_overlay_set_look(native_look(app));
            crate::desktop::native_orb::native_orb_set_opacity(settings.opacity);
        }
        OrbUi::Webview(window) => apply_native_glass(
            window,
            settings.glass_enabled,
            orb_window_extent(
                settings.size_percent,
                window_monitor_for_sizing(window).as_ref(),
            ) / 2.0,
            settings.glass_material,
            settings.glass_tint,
        ),
    }
    emit_config(app, &settings);
    Ok(())
}

/// 原生悬浮球回到设置里记住的位置和大小。
pub(crate) fn restore_native_orb_rect(app: &tauri::AppHandle) {
    let (x, y, size) = native_idle_rect(app, &current_settings(app));
    crate::desktop::native_orb::native_orb_set_rect(x, y, size);
}

/// 按当前设置的大小、位置和外观显示悬浮球并恢复可交互；不看「启用」开关。
pub(crate) fn present_floating_orb(app: &tauri::AppHandle) -> Result<(), String> {
    let ui = OrbUi::ensure(app)?;
    if let OrbUi::Webview(window) = &ui {
        #[cfg(not(target_os = "macos"))]
        let _ = window.set_always_on_top(true);
        #[cfg(target_os = "macos")]
        if let Ok(ns_window) = window.ns_window() {
            let _ = crate::macos_native::configure_floating_orb_window(ns_window, true);
        }
    }
    apply_floating_orb_config(app, &ui)?;
    ui.set_interactive(true)
        .map_err(|error| format!("恢复悬浮球交互失败：{error}"))?;
    ui.show()
}

pub(crate) fn sync_floating_orb_window(app: &tauri::AppHandle) -> Result<(), String> {
    let enabled = app
        .state::<RuntimeState>()
        .floating_orb
        .lock()
        .map_err(|_| "悬浮球配置锁失败".to_string())?
        .enabled;
    if enabled {
        present_floating_orb(app)
    } else {
        if let Some(menu) = app.get_webview_window(FLOATING_ORB_MENU_LABEL) {
            let _ = dismiss_floating_orb_menu_window(&menu);
        }
        crate::desktop::native_orb_menu::native_orb_menu_hide();
        let runtime = &app.state::<RuntimeState>().floating_orb_runtime;
        if runtime.armed.swap(false, Ordering::AcqRel) {
            runtime.armed_generation.fetch_add(1, Ordering::AcqRel);
            runtime.transition_generation.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut target) = runtime.armed_target.lock() {
                *target = None;
            }
            runtime.transient.store(false, Ordering::Release);
            emit_state(app, "idle", None);
            crate::desktop::mouse_gesture::resume_detection(app);
        }
        if use_native_orb() {
            if !app
                .state::<RuntimeState>()
                .floating_orb_runtime
                .transient
                .load(Ordering::Acquire)
            {
                crate::desktop::native_orb::native_orb_set_interactive(false);
                crate::desktop::native_orb::native_orb_hide();
            }
            return Ok(());
        }
        if let Some(window) = app.get_webview_window(FLOATING_ORB_LABEL) {
            // macOS 上悬浮球的 NSWindow 在创建后会改造成 nonactivating panel。
            // 运行期间销毁这个仍由 Tauri/Tao 持有的 WebView 窗口可能让 Objective-C
            // 异常跨过 Rust 边界并直接终止进程。普通关闭只隐藏并复用窗口。
            if !app
                .state::<RuntimeState>()
                .floating_orb_runtime
                .transient
                .load(Ordering::Acquire)
            {
                let _ = window.set_ignore_cursor_events(true);
                window
                    .hide()
                    .map_err(|error| format!("隐藏悬浮球失败：{error}"))?;
            }
        }
        Ok(())
    }
}

// Windows 的窗口操作不能在 WebView2 同步 IPC 回调中重入事件循环。
// 仅切换命令派发线程，macOS 保留原来的调用方式。
#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub(crate) fn set_floating_orb_enabled(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<FloatingOrbSettings, String> {
    if !enabled && crate::application::dictation::is_floating_orb_active(&app) {
        return Err("请先结束当前悬浮球语音输入".into());
    }
    let state = app.state::<RuntimeState>();
    let previous = {
        let mut settings = state
            .floating_orb
            .lock()
            .map_err(|_| "悬浮球配置锁失败".to_string())?;
        let previous = settings.clone();
        settings.enabled = enabled;
        previous
    };
    if let Err(error) = crate::persistence::save_persisted_state(&app, &state)
        .and_then(|_| sync_floating_orb_window(&app))
    {
        if let Ok(mut settings) = state.floating_orb.lock() {
            *settings = previous.clone();
        }
        let _ = crate::persistence::save_persisted_state(&app, &state);
        let _ = sync_floating_orb_window(&app);
        emit_config(&app, &previous);
        return Err(error);
    }
    crate::application::contract::next_revision(&state.snapshot_revision);
    let settings = state
        .floating_orb
        .lock()
        .map(|settings| settings.clone())
        .map_err(|_| "悬浮球配置锁失败".to_string())?;
    emit_config(&app, &settings);
    Ok(settings)
}

#[tauri::command]
pub(crate) fn get_floating_orb_settings(
    app: tauri::AppHandle,
) -> Result<FloatingOrbSettings, String> {
    Ok(current_settings(&app))
}

#[tauri::command]
pub(crate) fn set_floating_orb_auto_enter(
    app: tauri::AppHandle,
    enabled: bool,
) -> Result<FloatingOrbSettings, String> {
    let state = app.state::<RuntimeState>();
    {
        let mut settings = state
            .floating_orb
            .lock()
            .map_err(|_| "悬浮球配置锁失败".to_string())?;
        settings.auto_enter = enabled;
    }
    crate::persistence::save_persisted_state(&app, &state)?;
    crate::application::contract::next_revision(&state.snapshot_revision);
    let settings = state
        .floating_orb
        .lock()
        .map(|settings| settings.clone())
        .map_err(|_| "悬浮球配置锁失败".to_string())?;
    emit_config(&app, &settings);
    Ok(settings)
}

pub(crate) fn floating_orb_auto_enter_enabled(app: &tauri::AppHandle) -> bool {
    app.state::<RuntimeState>()
        .floating_orb
        .lock()
        .map(|settings| settings.auto_enter)
        .unwrap_or(false)
}

#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub(crate) fn set_floating_orb_appearance(
    app: tauri::AppHandle,
    size_percent: u16,
    opacity: u8,
    glass_enabled: bool,
    glass_material: FloatingOrbGlassMaterial,
    glass_tint: u8,
    glass_border: u8,
) -> Result<FloatingOrbSettings, String> {
    let state = app.state::<RuntimeState>();
    let previous = {
        let mut settings = state
            .floating_orb
            .lock()
            .map_err(|_| "悬浮球配置锁失败".to_string())?;
        let previous = settings.clone();
        settings.size_percent = normalized_orb_size_percent(size_percent);
        settings.opacity = normalized_orb_opacity(opacity);
        settings.glass_enabled = glass_enabled;
        settings.glass_material = glass_material;
        settings.glass_tint = glass_tint.min(ORB_GLASS_TINT_MAX);
        settings.glass_border = glass_border.min(ORB_GLASS_BORDER_MAX);
        previous
    };
    let current = current_settings(&app);
    let size_changed = previous.size_percent != current.size_percent;
    let result = if let Some(ui) = OrbUi::current(&app) {
        // 大小没变时（例如只是拖动不透明度/毛玻璃滑杆）完全跳过 resize，
        // 不去重新触发一次"逻辑尺寸 -> 物理像素"的换算和居中定位，
        // 避免和大小无关的设置也悄悄挪动悬浮球的位置。
        let resize_result = if size_changed {
            ui.resize_to_percent(&app, current.size_percent)
        } else {
            Ok(())
        };
        resize_result.map(|_| match &ui {
            OrbUi::Native => {
                crate::desktop::native_orb::native_orb_set_opacity(current.opacity)
            }
            OrbUi::Webview(window) => {
                if native_glass_appearance_changed(&previous, &current)
                    || (current.glass_enabled && size_changed)
                {
                    apply_native_glass(
                        window,
                        current.glass_enabled,
                        orb_window_extent(
                            current.size_percent,
                            window_monitor_for_sizing(window).as_ref(),
                        ) / 2.0,
                        current.glass_material,
                        current.glass_tint,
                    );
                }
            }
        })
    } else {
        Ok(())
    };
    if let Err(error) = result {
        if let Ok(mut settings) = state.floating_orb.lock() {
            *settings = previous.clone();
        }
        if let Some(ui) = OrbUi::current(&app) {
            let _ = apply_floating_orb_config(&app, &ui);
        }
        return Err(error);
    }
    if native_glass_appearance_changed(&previous, &current) {
        sync_system_glass_windows(&app);
    } else {
        crate::desktop::native_common::native_overlay_set_look(native_look(&app));
    }
    emit_config(&app, &current);
    crate::application::contract::next_revision(&state.snapshot_revision);
    schedule_persist_floating_orb_appearance(app);
    Ok(current)
}

fn ensure_floating_orb_menu_window(app: &tauri::AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(window) = app.get_webview_window(FLOATING_ORB_MENU_LABEL) {
        return Ok(window);
    }
    let builder = WebviewWindowBuilder::new(
        app,
        FLOATING_ORB_MENU_LABEL,
        WebviewUrl::App("floating-orb-menu.html".into()),
    )
    .title(crate::i18n::tr3("悬浮球设置", "懸浮球設定", "Floating Orb Settings"))
    .inner_size(ORB_MENU_WIDTH, ORB_MENU_HEIGHT)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .theme(current_window_theme(app))
    .focusable(true)
    .focused(false)
    .visible(false)
    // Windows 的原生阴影会给无边框窗口附加 1px 白边；菜单圆角由透明 WebView
    // 内的面板绘制，不能开启这层矩形原生边框。其他平台保留现有阴影。
    .shadow(!cfg!(windows))
    .transparent(true)
    .visible_on_all_workspaces(true);
    #[cfg(windows)]
    let builder = builder.scroll_bar_style(tauri::webview::ScrollBarStyle::FluentOverlay);
    let window = builder
        .build()
        .map_err(|error| format!("创建悬浮球设置面板失败：{error}"))?;
    #[cfg(target_os = "macos")]
    if let Err(error) = window
        .ns_window()
        .map_err(|error| format!("读取 macOS 悬浮球设置窗口失败：{error}"))
        .and_then(|window| crate::macos_native::configure_floating_orb_window(window, false))
    {
        let _ = window.destroy();
        return Err(error);
    }
    let settings = current_settings(app);
    apply_native_glass(
        &window,
        settings.glass_enabled,
        14.0,
        settings.glass_material,
        settings.glass_tint,
    );
    Ok(window)
}

fn window_theme(value: &serde_json::Value) -> Option<tauri::Theme> {
    match value.get("tone").and_then(serde_json::Value::as_str) {
        Some("dark") => Some(tauri::Theme::Dark),
        Some("system") => None,
        _ => Some(tauri::Theme::Light),
    }
}

pub(crate) fn current_window_theme(app: &tauri::AppHandle) -> Option<tauri::Theme> {
    app.state::<RuntimeState>()
        .app_settings
        .lock()
        .ok()
        .and_then(|settings| window_theme(&settings.theme))
}

pub(crate) fn sync_floating_orb_theme(app: &tauri::AppHandle, value: &serde_json::Value) {
    let theme = window_theme(value);
    for label in [
        "main",
        FLOATING_ORB_LABEL,
        FLOATING_ORB_MENU_LABEL,
        "dictation-indicator",
        "assistant-answer",
        crate::desktop::context_debug::CONTEXT_DEBUG_WINDOW_LABEL,
    ] {
        if let Some(window) = app.get_webview_window(label) {
            if let Err(error) = window.set_theme(theme) {
                eprintln!("[theme] 同步窗口主题失败: {error}");
            }
        }
    }
    sync_system_glass_windows(app);
}

fn resize_and_position_floating_orb_menu(
    app: &tauri::AppHandle,
    menu: &tauri::WebviewWindow,
) -> Result<(), String> {
    let ui = OrbUi::current(app).ok_or_else(|| "悬浮球窗口不存在".to_string())?;
    menu.set_size(tauri::LogicalSize::new(ORB_MENU_WIDTH, ORB_MENU_HEIGHT))
        .map_err(|error| format!("调整悬浮球设置面板尺寸失败：{error}"))?;
    let scale = ui.scale_factor(app);
    let menu_size = tauri::PhysicalSize::new(
        (ORB_MENU_WIDTH * scale).round() as u32,
        (ORB_MENU_HEIGHT * scale).round() as u32,
    );
    let position = resolve_menu_position(
        ui.outer_position()?,
        ui.outer_size()?,
        menu_size,
        (ORB_MENU_GAP * scale).round() as i32,
        &app_monitor_rects(app),
    );
    menu.set_position(position)
        .map_err(|error| format!("定位悬浮球设置面板失败：{error}"))
}

#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub(crate) fn show_floating_orb_menu(app: tauri::AppHandle) -> Result<(), String> {
    if use_native_orb() {
        return show_native_orb_menu(&app);
    }
    let menu = ensure_floating_orb_menu_window(&app)?;
    let settings = current_settings(&app);
    apply_native_glass(
        &menu,
        settings.glass_enabled,
        14.0,
        settings.glass_material,
        settings.glass_tint,
    );
    resize_and_position_floating_orb_menu(&app, &menu)?;
    menu.show()
        .map_err(|error| format!("显示悬浮球设置面板失败：{error}"))?;
    menu.set_focus()
        .map_err(|error| format!("激活悬浮球设置面板失败：{error}"))?;
    emit_config(&app, &settings);
    Ok(())
}

/// 原生悬浮球配原生设置面板：贴在球旁边，放在球所在屏的工作区里。
fn show_native_orb_menu(app: &tauri::AppHandle) -> Result<(), String> {
    let (x, y, size) = crate::desktop::native_orb::native_orb_rect()
        .ok_or_else(|| "悬浮球窗口不存在".to_string())?;
    let work = monitor_for_window(
        tauri::PhysicalPosition::new(x, y),
        tauri::PhysicalSize::new(size as u32, size as u32),
        &app_monitor_rects(app),
    )
    .map(MonitorRect::px_rect)
    .unwrap_or_default();
    crate::desktop::native_orb_menu::native_orb_menu_show(
        app,
        orb_menu_view_for_app(app, &current_settings(app), None),
        PxRect::new(x, y, size, size),
        work,
    );
    Ok(())
}

/// 关闭菜单窗口。菜单 WebView 闲时也要占一个渲染进程，Windows 上改为按需
/// 销毁、下次打开由 ensure 重建；macOS 的悬浮球窗口被改造成 panel，运行期间
/// 销毁有跨 FFI 崩溃风险（见 sync_floating_orb_window），保持隐藏复用。
fn dismiss_floating_orb_menu_window(menu: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(windows)]
    {
        menu.destroy()
            .map_err(|error| format!("销毁悬浮球设置面板失败：{error}"))
    }
    #[cfg(not(windows))]
    {
        menu.hide()
            .map_err(|error| format!("隐藏悬浮球设置面板失败：{error}"))
    }
}

// Windows 上窗口销毁不能发生在 WebView2 同步 IPC 回调里（菜单自己会调这个
// 命令），与 show 一样切到异步派发；失焦自动隐藏走的是 Tauri 事件循环回调，
// 直接调用销毁是安全的。
#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
pub(crate) fn hide_floating_orb_menu(app: tauri::AppHandle) -> Result<(), String> {
    crate::desktop::native_orb_menu::native_orb_menu_hide();
    if let Some(menu) = app.get_webview_window(FLOATING_ORB_MENU_LABEL) {
        dismiss_floating_orb_menu_window(&menu)?;
    }
    Ok(())
}

fn is_floating_orb_menu_visible(app: &tauri::AppHandle) -> bool {
    if use_native_orb() {
        return crate::desktop::native_orb_menu::native_orb_menu_is_visible();
    }
    app.get_webview_window(FLOATING_ORB_MENU_LABEL)
        .is_some_and(|window| window.is_visible().unwrap_or(false))
}

fn floating_orb_open_main_window_inner(app: tauri::AppHandle) -> Result<(), String> {
    hide_floating_orb_menu(app.clone())?;
    crate::desktop::ensure_main_window(&app)
}

#[tauri::command]
pub(crate) async fn floating_orb_open_main_window(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(move || floating_orb_open_main_window_inner(app))
            .await
            .map_err(|error| format!("打开主窗口任务失败：{error}"))?
    }
    #[cfg(not(windows))]
    {
        floating_orb_open_main_window_inner(app)
    }
}

fn persist_current_position(app: &tauri::AppHandle) -> Result<(), String> {
    if use_native_orb() {
        let Some((x, y, size)) = crate::desktop::native_orb::native_orb_rect() else {
            return Ok(());
        };
        let size = tauri::PhysicalSize::new(size as u32, size as u32);
        let monitors = app_monitor_rects(app);
        let position = clamp_orb_position(tauri::PhysicalPosition::new(x, y), size, &monitors);
        if position.x != x || position.y != y {
            crate::desktop::native_orb::native_orb_move_to(position.x, position.y);
        }
        return persist_orb_position(app, position, size);
    }
    let Some(window) = app.get_webview_window(FLOATING_ORB_LABEL) else {
        return Ok(());
    };
    let size = window
        .outer_size()
        .map_err(|error| format!("读取悬浮球尺寸失败：{error}"))?;
    let position = clamp_orb_position(
        window
            .outer_position()
            .map_err(|error| format!("读取悬浮球位置失败：{error}"))?,
        size,
        &monitor_rects(&window),
    );
    if window.outer_position().ok() != Some(position) {
        let _ = window.set_position(position);
    }
    persist_orb_position(app, position, size)
}

/// 位置持久化的共享尾部：用户拖拽必写回；程序性移动只在已保存位置仍然
/// 有效时写回（见 should_persist_orb_position 的说明）。
fn persist_orb_position(
    app: &tauri::AppHandle,
    position: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
) -> Result<(), String> {
    let state = app.state::<RuntimeState>();
    let dragged_by_user = state
        .floating_orb_runtime
        .dragged_by_user
        .swap(false, Ordering::AcqRel);
    if !should_persist_orb_position(
        saved_position(app),
        size,
        &app_monitor_rects(app),
        dragged_by_user,
    ) {
        return Ok(());
    }
    {
        let mut settings = state
            .floating_orb
            .lock()
            .map_err(|_| "悬浮球配置锁失败".to_string())?;
        settings.position = Some(FloatingOrbPosition {
            x: position.x,
            y: position.y,
        });
    }
    crate::persistence::save_persisted_state(app, &state)
}

pub(crate) fn schedule_remember_floating_orb_position(app: tauri::AppHandle) {
    mark_floating_orb_interaction(&app);
    let state = app.state::<RuntimeState>();
    // 手势唤出的临时悬浮球用完会回到常驻位置，拖它只是临时挪开，不记成常驻位置。
    if state.floating_orb_runtime.transient.load(Ordering::Acquire) {
        state
            .floating_orb_runtime
            .dragged_by_user
            .store(false, Ordering::Release);
        return;
    }
    let generation = state
        .floating_orb_runtime
        .placement_generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    tauri::async_runtime::spawn(async move {
        sleep(Duration::from_millis(250)).await;
        let state = app.state::<RuntimeState>();
        if state
            .floating_orb_runtime
            .placement_generation
            .load(Ordering::Acquire)
            == generation
        {
            let _ = persist_current_position(&app);
        }
    });
}

#[tauri::command]
pub(crate) fn floating_orb_start_dragging(app: tauri::AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window(FLOATING_ORB_LABEL)
        .ok_or_else(|| "悬浮球窗口不存在".to_string())?;
    mark_floating_orb_interaction(&app);
    // 拖拽是悬浮球唯一的用户摆位入口（窗口无边框，没有系统标题栏可拖）。
    app.state::<RuntimeState>()
        .floating_orb_runtime
        .dragged_by_user
        .store(true, Ordering::Release);
    let result = window
        .start_dragging()
        .map_err(|error| format!("拖动悬浮球失败：{error}"));
    // macOS 的原生拖拽可能阻塞到鼠标松开；返回后重新计时，覆盖随后才派发的 Reopen。
    mark_floating_orb_interaction(&app);
    result
}

fn schedule_persist_floating_orb_appearance(app: tauri::AppHandle) {
    let state = app.state::<RuntimeState>();
    let generation = state
        .floating_orb_runtime
        .appearance_generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    tauri::async_runtime::spawn(async move {
        sleep(Duration::from_millis(250)).await;
        let state = app.state::<RuntimeState>();
        if state
            .floating_orb_runtime
            .appearance_generation
            .load(Ordering::Acquire)
            == generation
        {
            if let Err(error) = crate::persistence::save_persisted_state(&app, &state) {
                eprintln!("[floating-orb] 保存悬浮球外观失败: {error}");
            }
        }
    });
}

fn emit_state(app: &tauri::AppHandle, phase: &str, message: Option<&str>) {
    let state = app.state::<RuntimeState>();
    let runtime = &state.floating_orb_runtime;
    runtime
        .error_visible
        .store(phase == "error", Ordering::Release);
    let can_submit = runtime
        .post_injection_action
        .lock()
        .ok()
        .and_then(|action| *action)
        .is_some_and(|action| submit_enter_is_available(action.expires_at, Instant::now()));
    let transient = runtime.transient.load(Ordering::Acquire);
    if use_native_orb() {
        crate::desktop::native_orb::native_orb_set_state(phase, transient, can_submit);
        return;
    }
    if let Some(window) = app.get_webview_window(FLOATING_ORB_LABEL) {
        let _ = window.emit(
            "floating-orb-state",
            json!({
                "phase": phase,
                "message": message,
                "transient": transient,
                "canSubmit": can_submit,
            }),
        );
    }
}

fn submit_enter_is_available(expires_at: Instant, now: Instant) -> bool {
    expires_at > now
}

/// 识别、智能处理与刚结束的短暂反馈态均接收指针：可随时右键取消/收起、拖走或一键开始下一次识别。
/// 悬浮球不抢焦点，不影响随后的输出。
fn orb_accepts_pointer_events(phase: &str, _can_submit: bool) -> bool {
    matches!(
        phase,
        "idle"
            | "armed"
            | "recording"
            | "processing"
            | "smartProcessing"
            | "success"
            | "submitted"
            | "fallback"
            | "cancelled"
            | "error"
    )
}

async fn cursor_location() -> Option<(i32, i32)> {
    tauri::async_runtime::spawn_blocking(|| {
        Enigo::new(&EnigoSettings::default())
            .ok()
            .and_then(|enigo| enigo.location().ok())
    })
    .await
    .ok()
    .flatten()
}

async fn forward_click(position: (i32, i32)) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut enigo = Enigo::new(&EnigoSettings::default())
            .map_err(|error| format!("初始化鼠标模拟失败：{error}"))?;
        enigo
            .move_mouse(position.0, position.1, Coordinate::Abs)
            .map_err(|error| format!("恢复点击坐标失败：{error}"))?;
        enigo
            .button(Button::Left, Direction::Click)
            .map_err(|error| format!("模拟点击失败：{error}"))
    })
    .await
    .map_err(|error| format!("模拟点击任务失败：{error}"))?
}

#[derive(Clone, Copy, Debug)]
enum FocusedTargetEditability {
    Editable(crate::active_app_context::ActivationTarget),
    NotEditable,
    Unknown,
}

impl FocusedTargetEditability {
    fn editable_target(self) -> Option<crate::active_app_context::ActivationTarget> {
        match self {
            Self::Editable(target) => Some(target),
            Self::NotEditable | Self::Unknown => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Editable(_) => "editable",
            Self::NotEditable => "notEditable",
            Self::Unknown => "unknown",
        }
    }
}

async fn probe_focused_target_editability(
    target: Option<crate::active_app_context::ActivationTarget>,
) -> FocusedTargetEditability {
    let Some(target) = target else {
        return FocusedTargetEditability::Unknown;
    };
    let task = tauri::async_runtime::spawn_blocking(move || {
        crate::active_app_context::focused_target_editability(target)
    });
    match tokio::time::timeout(Duration::from_millis(180), task).await {
        Ok(Ok(Ok(Some(true)))) => FocusedTargetEditability::Editable(target),
        Ok(Ok(Ok(Some(false)))) => FocusedTargetEditability::NotEditable,
        _ => FocusedTargetEditability::Unknown,
    }
}

fn should_forward_orb_click(
    focus_editability: FocusedTargetEditability,
    current_target: Option<crate::active_app_context::ActivationTarget>,
    recent_injected: Option<crate::state::RecentFloatingOrbTarget>,
    now: Instant,
) -> bool {
    match focus_editability {
        FocusedTargetEditability::Editable(_) => false,
        // 明确焦点不在输入框内时（如刚点过窗口空白处或切到空输入框未聚焦），
        // 即便短期内在同窗口注入过，也转发点击激活输入框，避免无法上屏。
        FocusedTargetEditability::NotEditable => true,
        // 自绘控件或探针超时无法判断时，仅短期同窗续录跳过转发点击，防把光标点进已有文本中间。
        FocusedTargetEditability::Unknown => {
            if let (Some(current), Some(recent)) = (current_target, recent_injected) {
                if now.saturating_duration_since(recent.at) <= ORB_RECENT_INJECTED_TARGET_WINDOW
                    && crate::active_app_context::same_activation_target(current, recent.target)
                {
                    return false;
                }
            }
            true
        }
    }
}

pub(crate) fn record_floating_orb_injected_target(
    app: &tauri::AppHandle,
    target: crate::active_app_context::ActivationTarget,
) {
    if let Ok(mut slot) = app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .recent_injected_target
        .lock()
    {
        *slot = Some(crate::state::RecentFloatingOrbTarget {
            target,
            at: Instant::now(),
        });
    }
}

async fn animate_orb_window_to(
    app: &tauri::AppHandle,
    ui: &OrbUi,
    target: tauri::PhysicalPosition<i32>,
    generation: u64,
) -> Result<bool, String> {
    let start = ui
        .outer_position()
        .map_err(|error| format!("读取悬浮球动画起点失败：{error}"))?;
    if start == target {
        return Ok(true);
    }
    if matches!(ui, OrbUi::Native) {
        // 原生悬浮球由底层 VSync 帧时钟以 60fps+ 驱动位移动画，避开 Windows 15.6ms 定时器量化。
        crate::desktop::native_orb::native_orb_animate_to(
            target.x,
            target.y,
            ORB_MOVE_DURATION_MS as u32,
        );
        let started = Instant::now();
        let total = Duration::from_millis(ORB_MOVE_DURATION_MS);
        while started.elapsed() < total {
            if app
                .state::<RuntimeState>()
                .floating_orb_runtime
                .transition_generation
                .load(Ordering::Acquire)
                != generation
            {
                return Ok(false);
            }
            let remaining = total.saturating_sub(started.elapsed());
            sleep(remaining.min(Duration::from_millis(20))).await;
        }
        return Ok(app
            .state::<RuntimeState>()
            .floating_orb_runtime
            .transition_generation
            .load(Ordering::Acquire)
            == generation);
    }
    let frame_count = ORB_MOVE_DURATION_MS.div_ceil(ORB_MOVE_FRAME_MS).max(1);
    for frame in 1..=frame_count {
        if app
            .state::<RuntimeState>()
            .floating_orb_runtime
            .transition_generation
            .load(Ordering::Acquire)
            != generation
        {
            return Ok(false);
        }
        let progress = frame as f64 / frame_count as f64;
        ui.set_position(interpolate_orb_position(start, target, progress))?;
        if frame < frame_count {
            sleep(Duration::from_millis(ORB_MOVE_FRAME_MS)).await;
        }
    }
    Ok(true)
}

async fn place_hidden_orb_at(
    app: &tauri::AppHandle,
    ui: &OrbUi,
    target: tauri::PhysicalPosition<i32>,
    generation: u64,
) -> Result<bool, String> {
    ui.set_position(target)
        .map_err(|error| format!("定位手势悬浮球失败：{error}"))?;
    // macOS 会把窗口位置更新排进主事件循环。若紧接着 show，系统可能先用隐藏前
    // 的旧 frame 合成一帧，再跳到新坐标。保持内容不可见，等待 frame 真正落位。
    // Windows 原生窗口的 SetWindowPos 即时生效，不需要这轮等待。
    if let OrbUi::Webview(window) = ui {
        for _ in 0..ORB_REPOSITION_MAX_CHECKS {
            if app
                .state::<RuntimeState>()
                .floating_orb_runtime
                .transition_generation
                .load(Ordering::Acquire)
                != generation
            {
                return Ok(false);
            }
            sleep(Duration::from_millis(ORB_REPOSITION_SETTLE_MS)).await;
            if window.outer_position().ok() == Some(target) {
                break;
            }
        }
    }
    ui.show()
        .map_err(|error| format!("显示手势悬浮球失败：{error}"))?;
    if matches!(ui, OrbUi::Webview(_)) {
        // 先让 WebView 透明的定位态完成一帧合成，随后前端再切到 armed/recording 做出现动画。
        sleep(Duration::from_millis(ORB_REPOSITION_SETTLE_MS)).await;
    }
    Ok(true)
}

async fn return_to_idle(
    app: tauri::AppHandle,
    delay_ms: u64,
    message_phase: &'static str,
    message: String,
) {
    let generation = app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .transition_generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    emit_state(&app, message_phase, Some(&message));
    sleep(Duration::from_millis(delay_ms)).await;
    let state = app.state::<RuntimeState>();
    if state
        .floating_orb_runtime
        .transition_generation
        .load(Ordering::Acquire)
        != generation
    {
        return;
    }
    let Some(ui) = OrbUi::current(&app) else {
        crate::desktop::mouse_gesture::resume_detection(&app);
        return;
    };
    if let Ok(mut action) = state.floating_orb_runtime.post_injection_action.lock() {
        *action = None;
    }
    state
        .floating_orb_runtime
        .armed
        .store(false, Ordering::Release);
    if let Ok(mut target) = state.floating_orb_runtime.armed_target.lock() {
        *target = None;
    }
    if state.floating_orb_runtime.transient.load(Ordering::Acquire) {
        let enabled = state
            .floating_orb
            .lock()
            .map(|settings| settings.enabled)
            .unwrap_or(false);
        if enabled {
            let _ = ui.set_interactive(false);
            let _ = ui.show();
            let target = match &ui {
                OrbUi::Native => {
                    let (x, y, _) = native_idle_rect(&app, &current_settings(&app));
                    tauri::PhysicalPosition::new(x, y)
                }
                OrbUi::Webview(window) => resolved_idle_position(window),
            };
            match animate_orb_window_to(&app, &ui, target, generation).await {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => {
                    eprintln!("[floating-orb] 归位动画失败: {error}");
                    let _ = ui.set_position(target);
                }
            }
            if state
                .floating_orb_runtime
                .transition_generation
                .load(Ordering::Acquire)
                != generation
            {
                return;
            }
            state
                .floating_orb_runtime
                .transient
                .store(false, Ordering::Release);
            let _ = ui.set_interactive(true);
            emit_state(&app, "idle", None);
        } else {
            let _ = ui.hide();
            state
                .floating_orb_runtime
                .transient
                .store(false, Ordering::Release);
            // 窗口复用不销毁：若隐藏后"始终显示"被重新打开，会直接 show() 这个
            // 仍持有旧 phase/ignore_cursor_events 的实例，必须在这里同步重置，
            // 否则悬浮球会卡在隐藏前的最后状态（例如"勾"）且无法交互。
            let _ = ui.set_interactive(true);
            emit_state(&app, "idle", None);
        }
    } else {
        let _ = ui.set_interactive(true);
        emit_state(&app, "idle", None);
    }
    crate::desktop::mouse_gesture::resume_detection(&app);
}

pub(crate) fn complete_floating_orb(
    app: tauri::AppHandle,
    phase: &'static str,
    message: String,
    delay_ms: u64,
) {
    if let Some(ui) = OrbUi::current(&app) {
        let can_submit = phase == "success"
            && app
                .state::<RuntimeState>()
                .floating_orb_runtime
                .post_injection_action
                .lock()
                .ok()
                .and_then(|action| *action)
                .is_some_and(|action| submit_enter_is_available(action.expires_at, Instant::now()));
        let _ = ui.set_interactive(orb_accepts_pointer_events(phase, can_submit));
    }
    tauri::async_runtime::spawn(return_to_idle(app, delay_ms, phase, message));
}

pub(crate) fn set_floating_orb_phase(app: &tauri::AppHandle, phase: &str, message: &str) {
    if let Some(ui) = OrbUi::current(app) {
        let interactive = orb_accepts_pointer_events(phase, false);
        let _ = ui.set_interactive(interactive);
        emit_state(app, phase, Some(message));
    }
}

pub(crate) fn arm_floating_orb_submit_enter(
    app: &tauri::AppHandle,
    target: crate::active_app_context::ActivationTarget,
) {
    let expires_at = Instant::now() + Duration::from_millis(ORB_SUBMIT_ENTER_WINDOW_MS);
    if let Ok(mut action) = app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .post_injection_action
        .lock()
    {
        *action = Some(FloatingOrbPostInjectionAction { target, expires_at });
    }
    let timeout_app = app.clone();
    tauri::async_runtime::spawn(async move {
        sleep(Duration::from_millis(ORB_SUBMIT_ENTER_WINDOW_MS)).await;
        let expired = timeout_app
            .state::<RuntimeState>()
            .floating_orb_runtime
            .post_injection_action
            .lock()
            .map(|mut action| {
                if action.is_some_and(|value| value.expires_at == expires_at) {
                    *action = None;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if expired {
            if let Some(ui) = OrbUi::current(&timeout_app) {
                let _ = ui.set_interactive(orb_accepts_pointer_events("success", false));
            }
            emit_state(&timeout_app, "success", Some("已完成并复制"));
        }
    });
}

fn transient_orb_position(
    app: &tauri::AppHandle,
    ui: &OrbUi,
    fallback: (i32, i32),
) -> tauri::PhysicalPosition<i32> {
    let cursor = app
        .cursor_position()
        .ok()
        .map(|value| (value.x.round() as i32, value.y.round() as i32))
        .unwrap_or(fallback);
    let size = ui.outer_size().unwrap_or_else(|_| ui.estimated_size(app));
    clamp_orb_position(
        tauri::PhysicalPosition::new(
            cursor.0.saturating_sub((size.width / 2) as i32),
            cursor.1.saturating_sub((size.height / 2) as i32),
        ),
        size,
        &app_monitor_rects(app),
    )
}

/// 临时悬浮球仍在屏幕可见时（无论常驻球是否开启），新位置手势唤醒应平滑飞过去而非先隐再跳。
fn should_animate_transient_orb_move(was_visible: bool) -> bool {
    was_visible
}

/// 待命态下只有指针仍停在悬浮球上时忽略重复手势；移到新位置再次触发手势时允许球平滑移过去。
fn should_ignore_mouse_gesture_while_armed(armed: bool, cursor_over_orb: bool) -> bool {
    armed && cursor_over_orb
}

async fn prepare_transient_orb(
    app: &tauri::AppHandle,
    position: (i32, i32),
    initial_phase: &str,
    initial_message: Option<&str>,
    initial_interactive: bool,
) -> Result<OrbUi, String> {
    let _ = hide_floating_orb_menu(app.clone());
    let state = app.state::<RuntimeState>();
    state
        .floating_orb_runtime
        .transient
        .store(true, Ordering::Release);
    state
        .floating_orb_runtime
        .armed
        .store(false, Ordering::Release);
    state
        .floating_orb_runtime
        .armed_generation
        .fetch_add(1, Ordering::AcqRel);
    let generation = state
        .floating_orb_runtime
        .transition_generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    if let Ok(mut action) = state.floating_orb_runtime.post_injection_action.lock() {
        *action = None;
    }
    let ui = OrbUi::ensure(app)?;
    let target = transient_orb_position(app, &ui, position);
    let was_visible = ui.is_visible();
    if should_animate_transient_orb_move(was_visible) {
        let _ = ui.set_interactive(false);
        emit_state(app, "moving", None);
        if !animate_orb_window_to(app, &ui, target, generation).await? {
            return Err("悬浮球移动已被新的操作替代".into());
        }
    } else if matches!(ui, OrbUi::Native) {
        // 原生窗口隐藏时一次性摆好位置、目标状态与交互属性再 Show，避免显现后再改穿透态导致光标二段跳变。
        ui.set_position(target)
            .map_err(|error| format!("定位手势悬浮球失败：{error}"))?;
        emit_state(app, initial_phase, initial_message);
        let _ = ui.set_interactive(initial_interactive);
        ui.show()
            .map_err(|error| format!("显示手势悬浮球失败：{error}"))?;
    } else {
        let _ = ui.set_interactive(false);
        let _ = ui.hide();
        emit_state(app, "positioning", None);
        if !place_hidden_orb_at(app, &ui, target, generation).await? {
            return Err("悬浮球定位已被新的操作替代".into());
        }
    }
    Ok(ui)
}

async fn start_mouse_gesture_dictation(
    app: tauri::AppHandle,
    target: Option<crate::active_app_context::ActivationTarget>,
) -> Result<(), String> {
    let target_confirmed = target.is_some();
    app.state::<RuntimeState>()
        .floating_orb_runtime
        .armed
        .store(false, Ordering::Release);
    set_floating_orb_phase(&app, "recording", "聆听中…");
    crate::application::dictation::start_from_mouse_gesture(app, target, target_confirmed).await
}

/// 手势唤出待命球只要指针停在球上、正在拖动或右键设置面板仍打开，就视为使用中不触发自动收起。
fn is_armed_orb_engaged(cursor_over_orb: bool, dragging: bool, menu_visible: bool) -> bool {
    cursor_over_orb || dragging || menu_visible
}

/// 将已经可见的临时悬浮球原地切入待命态（鼠标停留或打开菜单期间常驻，离开 2s 自动收起，单击直接开始下一轮语音输入）。
fn arm_transient_orb_in_place(
    app: &tauri::AppHandle,
    ui: &OrbUi,
    target: Option<crate::active_app_context::ActivationTarget>,
) {
    let state = app.state::<RuntimeState>();
    state
        .floating_orb_runtime
        .armed
        .store(true, Ordering::Release);
    if let Ok(mut current) = state.floating_orb_runtime.armed_target.lock() {
        *current = target;
    }
    let generation = state
        .floating_orb_runtime
        .armed_generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    let _ = ui.set_interactive(true);
    emit_state(app, "armed", Some("点击开始语音输入"));
    let watch_app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut last_engaged = Instant::now();
        loop {
            sleep(Duration::from_millis(ORB_ARMED_POLL_MS)).await;
            let state = watch_app.state::<RuntimeState>();
            let runtime = &state.floating_orb_runtime;
            if runtime.armed_generation.load(Ordering::Acquire) != generation
                || !runtime.armed.load(Ordering::Acquire)
            {
                return;
            }
            // 拖动期间原生悬浮球的矩形要到松手才更新，指针判定会落空；打开右键菜单时指针会移到面板上，均算作停留。
            if is_armed_orb_engaged(
                is_cursor_over_floating_orb(&watch_app),
                runtime.dragged_by_user.load(Ordering::Acquire),
                is_floating_orb_menu_visible(&watch_app),
            ) {
                last_engaged = Instant::now();
            } else if last_engaged.elapsed() >= Duration::from_millis(ORB_ARMED_LEAVE_DISMISS_MS) {
                if runtime.armed.swap(false, Ordering::AcqRel) {
                    complete_floating_orb(watch_app, "idle", String::new(), 0);
                }
                return;
            }
        }
    });
}

async fn show_mouse_gesture_armed(
    app: tauri::AppHandle,
    position: (i32, i32),
) -> Result<(), String> {
    crate::desktop::native_test::end();
    if app.state::<RuntimeState>().audio_session.is_busy()
        || crate::application::dictation::is_active(&app)
    {
        prepare_transient_orb(&app, position, "busy", Some("当前有其他音频任务"), false).await?;
        complete_floating_orb(app, "busy", "当前有其他音频任务".into(), 1500);
        return Ok(());
    }
    // 连击本身已经把焦点交给了用户点击的位置。这里只冻结外部窗口，不再依赖
    // 浏览器/Electron 对 contenteditable 并不稳定的 AX 可编辑性声明。
    let target = crate::active_app_context::activation_target();
    let ui = prepare_transient_orb(&app, position, "armed", Some("点击开始语音输入"), true).await?;
    arm_transient_orb_in_place(&app, &ui, target);
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum MouseGestureTrigger {
    Shake,
    RapidClick {
        input_only: bool,
        cursor_is_ibeam: bool,
    },
}

async fn handle_mouse_gesture(
    app: tauri::AppHandle,
    position: (i32, i32),
    mode: MouseGestureMode,
    trigger: MouseGestureTrigger,
) -> Result<(), String> {
    crate::desktop::native_test::end();
    let is_armed = app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .armed
        .load(Ordering::Acquire);
    if should_ignore_mouse_gesture_while_armed(is_armed, is_cursor_over_floating_orb(&app)) {
        return Ok(());
    }
    if mode == MouseGestureMode::Direct
        && crate::application::dictation::is_mouse_gesture_recording(&app)
    {
        return floating_orb_stop(app).await;
    }
    // 录音中的确认模式以及任意处理阶段都忽略手势，避免临时球覆盖当前状态。
    if crate::application::dictation::is_active(&app) {
        return Ok(());
    }
    if let MouseGestureTrigger::RapidClick {
        input_only: true,
        cursor_is_ibeam,
    } = trigger
    {
        let target = crate::active_app_context::activation_target();
        let task = tauri::async_runtime::spawn_blocking(move || {
            crate::active_app_context::target_accepts_rapid_click_input(
                target,
                position,
                cursor_is_ibeam,
            )
        });
        let accepted = match tokio::time::timeout(Duration::from_millis(250), task).await {
            Ok(Ok(accepted)) => accepted,
            _ => tauri::async_runtime::spawn_blocking(move || {
                crate::active_app_context::rapid_click_timeout_fallback(cursor_is_ibeam)
            })
            .await
            .unwrap_or(cursor_is_ibeam),
        };
        if !accepted {
            return Ok(());
        }
    }
    if app.state::<RuntimeState>().audio_session.is_busy() {
        prepare_transient_orb(&app, position, "busy", Some("当前有其他音频任务"), false).await?;
        complete_floating_orb(app, "busy", "当前有其他音频任务".into(), 1500);
        return Ok(());
    }
    if mode == MouseGestureMode::Confirm {
        return show_mouse_gesture_armed(app, position).await;
    }
    let target = crate::active_app_context::activation_target();
    prepare_transient_orb(&app, position, "recording", Some("聆听中…"), true).await?;
    start_mouse_gesture_dictation(app, target).await
}

pub(crate) fn request_mouse_gesture(
    app: tauri::AppHandle,
    position: (i32, i32),
    mode: MouseGestureMode,
    trigger: MouseGestureTrigger,
) {
    tauri::async_runtime::spawn(async move {
        if let Err(error) = handle_mouse_gesture(app.clone(), position, mode, trigger).await {
            complete_floating_orb(app, "error", error, 3000);
        }
    });
}

pub(crate) fn emit_floating_orb_cue(app: &tauri::AppHandle, which: &str, kind: &str) {
    if use_native_orb() {
        // 原生悬浮球没有 WebView 可播提示音，回退到主窗口；主窗口不存在
        // （如 -cc-switch 模式）时直接丢弃。
        if app.get_webview_window("main").is_some() {
            let _ = app.emit_to(
                "main",
                "dictation-play-cue",
                json!({ "which": which, "kind": kind }),
            );
        }
        return;
    }
    if app.get_webview_window(FLOATING_ORB_LABEL).is_some() {
        // Tauri 的 window.emit 仍是全局广播；隐藏指示器也会收到并再播一次。
        let _ = app.emit_to(
            FLOATING_ORB_LABEL,
            "dictation-indicator-play-cue",
            json!({ "which": which, "kind": kind }),
        );
    }
}

pub(crate) fn emit_floating_orb_waveform(app: &tauri::AppHandle, level: f32, peaks: Vec<f32>) {
    if use_native_orb() {
        crate::desktop::native_orb::native_orb_set_waveform(level, peaks);
        return;
    }
    if app.get_webview_window(FLOATING_ORB_LABEL).is_some() {
        let _ = app.emit_to(
            FLOATING_ORB_LABEL,
            "dictation-indicator-waveform",
            json!({ "active": true, "level": level, "peaks": peaks }),
        );
    }
}

#[tauri::command]
pub(crate) async fn floating_orb_activate(app: tauri::AppHandle) -> Result<(), String> {
    let _ = hide_floating_orb_menu(app.clone());
    let runtime = &app.state::<RuntimeState>().floating_orb_runtime;
    let was_armed = runtime.armed.swap(false, Ordering::AcqRel);
    let is_transient = runtime.transient.load(Ordering::Acquire);
    if was_armed || is_transient {
        if app.state::<RuntimeState>().audio_session.is_busy()
            || crate::application::dictation::is_active(&app)
        {
            return Ok(());
        }
        runtime.armed_generation.fetch_add(1, Ordering::AcqRel);
        runtime.transition_generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut action) = runtime.post_injection_action.lock() {
            *action = None;
        }
        let armed_target = runtime
            .armed_target
            .lock()
            .map_err(|_| "手势目标状态锁失败".to_string())?
            .take();
        let current = crate::active_app_context::activation_target();
        let target = match (armed_target, current) {
            (Some(armed), Some(current))
                if crate::active_app_context::same_activation_target(armed, current) =>
            {
                Some(armed)
            }
            // 非激活悬浮球在部分 macOS 版本上仍会让前台应用查询短暂返回本应用，
            // activation_target 因而是 None。原窗口仍存在时继续使用刚冻结的目标。
            (Some(armed), None) if crate::active_app_context::app_identity(armed).is_some() => {
                Some(armed)
            }
            (_, Some(current)) => Some(current),
            _ => None,
        };
        return start_mouse_gesture_dictation(app, target).await;
    }
    let enabled = app
        .state::<RuntimeState>()
        .floating_orb
        .lock()
        .map_err(|_| "悬浮球配置锁失败".to_string())?
        .enabled;
    if !enabled {
        return Err("悬浮球未启用".into());
    }
    if app.state::<RuntimeState>().audio_session.is_busy()
        || crate::application::dictation::is_active(&app)
    {
        emit_state(&app, "busy", Some("当前有其他音频任务"));
        let busy_app = app.clone();
        tauri::async_runtime::spawn(async move {
            sleep(Duration::from_millis(1500)).await;
            emit_state(&busy_app, "idle", None);
        });
        return Ok(());
    }
    if let Ok(mut action) = runtime.post_injection_action.lock() {
        *action = None;
    }
    persist_current_position(&app)?;
    let ui = OrbUi::ensure(&app)?;
    app.state::<RuntimeState>()
        .floating_orb_runtime
        .transition_generation
        .fetch_add(1, Ordering::AcqRel);
    let current_target = crate::active_app_context::activation_target();
    let recent_injected = runtime
        .recent_injected_target
        .lock()
        .ok()
        .and_then(|slot| *slot);
    let editable_check_started = Instant::now();
    let focus_editability = probe_focused_target_editability(current_target).await;
    let editable_check_ms = editable_check_started.elapsed().as_millis() as u64;
    let need_forward_click = should_forward_orb_click(
        focus_editability,
        current_target,
        recent_injected,
        Instant::now(),
    );
    let (target, target_confirmed) = if need_forward_click {
        let _ = ui.set_interactive(false);
        emit_state(&app, "moving", None);
        let click_position = cursor_location().await;
        sleep(Duration::from_millis(16)).await;
        let forwarded = match click_position {
            Some(position) => forward_click(position).await.is_ok(),
            None => false,
        };
        sleep(Duration::from_millis(80)).await;
        let _ = ui.set_interactive(true);
        let target = forwarded
            .then(crate::active_app_context::activation_target)
            .flatten();
        (target, forwarded && target.is_some())
    } else {
        (focus_editability.editable_target().or(current_target), true)
    };
    // 目标捕获是首次注入失败的主要嫌疑点（UIA 冷启动可能超 180ms 配额）；
    // 记录下来以便从诊断日志区分「捕获丢失」与「注入失败」。
    crate::application::diagnostics::event(
        "info",
        "orb.activateTarget",
        json!({
            "editableCheckMs": editable_check_ms,
            "focusEditability": focus_editability.as_str(),
            "alreadyFocusedEditable": focus_editability.editable_target().is_some(),
            "skippedViaRecentTarget": matches!(focus_editability, FocusedTargetEditability::Unknown) && !need_forward_click,
            "targetCaptured": target.is_some(),
            "targetConfirmed": target_confirmed,
        }),
    );
    emit_state(&app, "recording", Some("聆听中…"));
    if let Err(error) = crate::application::dictation::start_from_floating_orb(
        app.clone(),
        target,
        target_confirmed,
    )
    .await
    {
        complete_floating_orb(app, "error", error.clone(), 3000);
        return Err(error);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn floating_orb_stop(app: tauri::AppHandle) -> Result<(), String> {
    if OrbUi::current(&app).is_none() {
        return Ok(());
    }
    emit_state(&app, "processing", Some("识别中…"));
    crate::application::dictation::stop_from_floating_orb(app).await
}

#[tauri::command]
pub(crate) async fn floating_orb_cancel(app: tauri::AppHandle) -> Result<(), String> {
    crate::application::dictation::cancel_from_floating_orb(app).await
}

/// 只撤销悬浮球的错误反馈，不取消听写会话或改写历史记录。
#[tauri::command]
pub(crate) async fn floating_orb_dismiss_error(app: tauri::AppHandle) -> Result<(), String> {
    if app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .error_visible
        .swap(false, Ordering::AcqRel)
    {
        // 复用归位逻辑并使原来的延迟复位失效；已自动复位/进入新状态的请求不再生效。
        return_to_idle(app, 0, "idle", String::new()).await;
    }
    Ok(())
}

/// 临时悬浮球在快捷回车窗口内右键时，先放弃回车并原地退回麦克风待命态以便续录；
/// 其它识别收尾反馈态（或常驻球）右键则直接收起/归位。
fn should_rearm_transient_on_dismiss_submit(transient: bool, had_active_submit: bool) -> bool {
    transient && had_active_submit
}

/// 听写完成、悬浮球正显示"可点击发送回车"时，右键放弃回车：
/// - 临时悬浮球原地切回待命态（麦克风图标，左键可直接续录，右键可打开设置面板，移开 2s 自动收起）；
/// - 常驻悬浮球直接回到 idle（麦克风图标）；
/// - 临时悬浮球在其它识别收尾反馈态右键时立即关闭/归位。
#[tauri::command]
pub(crate) fn floating_orb_dismiss_submit_enter(app: tauri::AppHandle) -> Result<(), String> {
    let runtime = &app.state::<RuntimeState>().floating_orb_runtime;
    let pending_submit = runtime
        .post_injection_action
        .lock()
        .ok()
        .and_then(|mut action| action.take())
        .filter(|action| submit_enter_is_available(action.expires_at, Instant::now()));
    let transient = runtime.transient.load(Ordering::Acquire);
    if should_rearm_transient_on_dismiss_submit(transient, pending_submit.is_some()) {
        if let Some(ui) = OrbUi::current(&app) {
            // 取消挂起的 5s 自动归位任务，避免待命期间被旧定时器收起。
            runtime.transition_generation.fetch_add(1, Ordering::AcqRel);
            arm_transient_orb_in_place(&app, &ui, pending_submit.map(|action| action.target));
            return Ok(());
        }
    }
    runtime.armed.store(false, Ordering::Release);
    runtime.armed_generation.fetch_add(1, Ordering::AcqRel);
    complete_floating_orb(app, "idle", String::new(), 0);
    Ok(())
}

async fn send_return_key(
    target: crate::active_app_context::ActivationTarget,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        {
            crate::macos_native::press_return(target.process_id)
        }
        #[cfg(not(target_os = "macos"))]
        {
            use enigo::{Direction, Enigo, Key, Keyboard, Settings};
            let _ = target;
            let mut enigo = Enigo::new(&Settings {
                windows_dw_extra_info: Some(crate::hotkey::INTERNAL_EXTRA_INFO),
                ..Settings::default()
            })
            .map_err(|error| format!("初始化键盘模拟失败：{error}"))?;
            enigo
                .key(Key::Return, Direction::Click)
                .map_err(|error| format!("模拟回车失败：{error}"))
        }
    })
    .await
    .map_err(|error| format!("模拟回车任务失败：{error}"))?
}

fn validate_submit_enter_target(
    expected: crate::active_app_context::ActivationTarget,
    current: Option<crate::active_app_context::ActivationTarget>,
    sensitive: Option<bool>,
) -> Result<crate::active_app_context::ActivationTarget, String> {
    if sensitive == Some(true) {
        return Err("安全输入框不发送回车".into());
    }
    if current.is_some_and(|current| {
        !crate::active_app_context::same_activation_target(current, expected)
    }) {
        return Err("当前输入目标已变化".into());
    }
    // 点击非激活悬浮球后，macOS 的前台应用查询可能短暂只看到本应用，此时
    // activation_target 返回 None。仍向刚完成注入且窗口尚存在的冻结目标定向投递。
    Ok(expected)
}

async fn perform_floating_orb_submit_enter(
    target: crate::active_app_context::ActivationTarget,
) -> Result<(), String> {
    if crate::active_app_context::app_identity(target).is_none() {
        return Err("原输入目标已关闭".to_string());
    }
    let current = crate::active_app_context::activation_target();
    // 点击非激活悬浮球时，macOS 可能暂时无法返回前台外部窗口。文本注入前已经
    // 完成过安全输入框检查；此时不再对失去前台可见性的目标重复做 AX 探测，
    // 否则会把“无法读取焦点控件”误判成回车失败。
    let sensitive = current
        .filter(|current| crate::active_app_context::same_activation_target(*current, target))
        .map(crate::active_app_context::target_is_sensitive)
        .transpose()?;
    let target = validate_submit_enter_target(target, current, sensitive)?;
    send_return_key(target).await
}

/// 发送回车前的互斥等待 + 目标校验 + 按键模拟通常在几十毫秒内就能完成，
/// 大多数情况下用户根本感知不到延迟。之前不管快慢都会先把悬浮球切到
/// "submitting" 加载态，导致这个操作看起来"每次点击都要转一下圈"；
/// 这里改成只有真的超过 ORB_SUBMIT_ENTER_SPINNER_DELAY_MS 还没完成时，
/// 才展示加载态，绝大多数瞬间完成的情况就不会再闪一下动画。
async fn submit_enter_with_delayed_feedback(
    app: &tauri::AppHandle,
    target: crate::active_app_context::ActivationTarget,
) -> Result<(), String> {
    let work = async {
        // 等待悬浮球的鼠标事件完全结束，再向仍持有焦点的目标发送按键。
        sleep(Duration::from_millis(40)).await;
        perform_floating_orb_submit_enter(target).await?;
        // 文字已经发出去，没有选区的「选区编辑」不能再改它。
        crate::application::assistant::forget_delivery(&app.state::<RuntimeState>());
        Ok(())
    };
    tokio::pin!(work);
    tokio::select! {
        result = &mut work => result,
        _ = sleep(Duration::from_millis(ORB_SUBMIT_ENTER_SPINNER_DELAY_MS)) => {
            emit_state(app, "submitting", Some("正在发送回车…"));
            work.await
        }
    }
}

/// 发送回车成功后的统一收尾：
/// - 记住刚才的输入目标与同窗续录记录；
/// - 展示 500ms「已发送回车」反馈（期间忽略连点，不切穿透以免光标闪烁或丢悬停），
///   随后切回语音图标（临时球原地待命，常驻球回空闲）方便直接点击续录。
fn complete_submitted_floating_orb(
    app: tauri::AppHandle,
    target: crate::active_app_context::ActivationTarget,
) {
    record_floating_orb_injected_target(&app, target);
    let runtime = &app.state::<RuntimeState>().floating_orb_runtime;
    if let Ok(mut current) = runtime.armed_target.lock() {
        *current = Some(target);
    }
    if !runtime.transient.load(Ordering::Acquire) {
        complete_floating_orb(
            app,
            "submitted",
            "已发送回车".into(),
            ORB_SUBMITTED_FEEDBACK_MS,
        );
        return;
    }
    let generation = runtime
        .transition_generation
        .fetch_add(1, Ordering::AcqRel)
        + 1;
    emit_state(&app, "submitted", Some("已发送回车"));
    tauri::async_runtime::spawn(async move {
        sleep(Duration::from_millis(ORB_SUBMITTED_FEEDBACK_MS)).await;
        let state = app.state::<RuntimeState>();
        if state
            .floating_orb_runtime
            .transition_generation
            .load(Ordering::Acquire)
            != generation
            || !state.floating_orb_runtime.transient.load(Ordering::Acquire)
        {
            return;
        }
        if let Some(ui) = OrbUi::current(&app) {
            arm_transient_orb_in_place(&app, &ui, Some(target));
        }
    });
}

#[tauri::command]
pub(crate) async fn floating_orb_submit_enter(app: tauri::AppHandle) -> Result<(), String> {
    let action = app
        .state::<RuntimeState>()
        .floating_orb_runtime
        .post_injection_action
        .lock()
        .map_err(|_| "快捷回车状态锁失败".to_string())?
        .take()
        .ok_or_else(|| "快捷回车窗口已结束".to_string())?;
    if !submit_enter_is_available(action.expires_at, Instant::now()) {
        return Err("快捷回车窗口已结束".into());
    }
    let result = submit_enter_with_delayed_feedback(&app, action.target).await;
    match result {
        Ok(()) => {
            complete_submitted_floating_orb(app, action.target);
            Ok(())
        }
        Err(error) => {
            eprintln!("[floating-orb] 快捷回车未发送: {error}");
            complete_floating_orb(app, "error", format!("未发送回车：{error}"), 1500);
            Err(error)
        }
    }
}

/// 听写完成后若已开启"自动回车"，跳过手动点击确认，直接模拟回车发送。
pub(crate) fn auto_submit_floating_orb_enter(
    app: tauri::AppHandle,
    target: crate::active_app_context::ActivationTarget,
) {
    tauri::async_runtime::spawn(async move {
        crate::application::final_draft::mark_auto_enter(&app);
        match submit_enter_with_delayed_feedback(&app, target).await {
            Ok(()) => complete_submitted_floating_orb(app, target),
            Err(error) => {
                eprintln!("[floating-orb] 自动回车未发送: {error}");
                complete_floating_orb(app, "error", format!("未发送回车：{error}"), 1500);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orb_takes_pointer_while_dictating_but_not_during_automatic_or_passing_phases() {
        assert!(orb_accepts_pointer_events("error", false));
        assert!(orb_accepts_pointer_events("error", true));
        for phase in [
            "idle",
            "armed",
            "recording",
            "processing",
            "smartProcessing",
            "success",
            "submitted",
            "fallback",
            "cancelled",
        ] {
            assert!(orb_accepts_pointer_events(phase, false), "{phase}");
        }
        assert!(orb_accepts_pointer_events("success", true));
        for phase in ["submitting", "moving", "positioning", "busy"] {
            assert!(!orb_accepts_pointer_events(phase, true), "{phase}");
        }
    }

    #[test]
    fn config_event_projects_full_settings_including_menu_switches() {
        let settings = FloatingOrbSettings {
            enabled: false,
            auto_enter: true,
            ..FloatingOrbSettings::default()
        };
        let payload = config_payload(&settings);
        assert_eq!(payload["enabled"], false);
        assert_eq!(payload["autoEnter"], true);
        let projected: FloatingOrbSettings = serde_json::from_value(payload).unwrap();
        assert_eq!(projected.enabled, settings.enabled);
        assert_eq!(projected.auto_enter, settings.auto_enter);
        assert_eq!(projected.size_percent, settings.size_percent);
        assert_eq!(projected.opacity, settings.opacity);
    }

    #[test]
    fn appearance_values_are_clamped_to_slider_ranges() {
        assert_eq!(normalized_orb_size_percent(45), 45);
        assert_eq!(normalized_orb_size_percent(10), ORB_SIZE_PERCENT_MIN);
        assert_eq!(normalized_orb_size_percent(500), ORB_SIZE_PERCENT_MAX);
        assert_eq!(normalized_orb_opacity(85), 85);
        assert_eq!(normalized_orb_opacity(20), ORB_OPACITY_MIN);
        assert_eq!(normalized_orb_opacity(120), ORB_OPACITY_MAX);
        // 非线性等比曲线：前半段增量温和，后半段可平滑拉至屏幕短边 1/3（无 72px 硬上限）。
        let small_step = orb_screen_ratio(25) - orb_screen_ratio(15);
        let large_step = orb_screen_ratio(100) - orb_screen_ratio(90);
        assert!(large_step > small_step * 4.0);
        assert!((orb_screen_ratio(ORB_SIZE_PERCENT_MIN) - ORB_SCREEN_RATIO_MIN).abs() < 1e-9);
        assert!((orb_screen_ratio(ORB_SIZE_PERCENT_MAX) - ORB_SCREEN_RATIO_MAX).abs() < 1e-9);
    }

    #[cfg(windows)]
    #[test]
    fn windows_orb_extent_does_not_round_a_css_circle_outside_its_window() {
        let max_extent = 1080.0;
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0] {
            for percent in ORB_SIZE_PERCENT_MIN..=ORB_SIZE_PERCENT_MAX {
                let raw = (max_extent * orb_screen_ratio(percent)).clamp(ORB_SIZE_PX_MIN, max_extent);
                let extent = windows_orb_extent(raw, scale, max_extent);
                assert_eq!(extent.fract(), 0.0);
                assert!((ORB_SIZE_PX_MIN..=max_extent).contains(&extent));
                let physical = tauri::LogicalSize::new(extent, extent).to_physical::<u32>(scale);
                assert_eq!(physical.width as f64, extent * scale);
                assert_eq!(physical.height, physical.width);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_fractional_scale_avoids_the_reported_98px_viewport() {
        assert_eq!(windows_orb_extent(64.8, 1.5, 1080.0), 64.0);
        assert_eq!(windows_orb_extent(48.6, 1.25, 1080.0), 48.0);
        assert_eq!(windows_orb_extent(360.0, 1.5, 1080.0), 360.0);
    }

    #[test]
    fn orb_extent_reaches_one_third_screen_without_72px_cap_and_migrates_legacy_sizes() {
        // 无显示器信息时回退到 1080 逻辑短边：最大 100% 对应 1/3 屏高（360 DIP），最小保底 28 DIP。
        assert_eq!(orb_window_extent(ORB_SIZE_PERCENT_MAX, None), 360.0);
        assert_eq!(orb_window_extent(ORB_SIZE_PERCENT_MIN, None), ORB_SIZE_PX_MIN);
        assert!(orb_window_extent(60, None) > 72.0);
        // 旧版 25..=80（2.5%..=8.0%）映射到新版 15..=100 后屏占比基本一致。
        assert_eq!(migrate_legacy_orb_size_percent(25), 15);
        assert_eq!(migrate_legacy_orb_size_percent(30), 21);
        assert_eq!(migrate_legacy_orb_size_percent(45), 34);
        assert_eq!(migrate_legacy_orb_size_percent(80), 53);
        // 缺失旧字段由 serde 填入的新默认值保持不变。
        assert_eq!(
            migrate_legacy_orb_size_percent(crate::state::DEFAULT_FLOATING_ORB_SIZE_PERCENT),
            crate::state::DEFAULT_FLOATING_ORB_SIZE_PERCENT
        );
    }

    #[test]
    fn window_theme_follows_the_persisted_tone() {
        assert!(matches!(
            window_theme(&serde_json::json!({"tone": "light"})),
            Some(tauri::Theme::Light)
        ));
        assert!(matches!(
            window_theme(&serde_json::json!({"tone": "dark"})),
            Some(tauri::Theme::Dark)
        ));
        assert!(window_theme(&serde_json::json!({"tone": "system"})).is_none());
    }

    #[test]
    fn system_tone_tracks_os_appearance_and_guards_mismatched_custom_background() {
        let payload = serde_json::json!({
            "tone": "system",
            "accent": "#2563EB",
            "backgroundMode": "custom",
            "background": "#F8F9FB"
        });
        assert_eq!(
            theme_from_json_with_system_dark(&payload, false),
            Theme {
                tone: Tone::Light,
                accent: [37, 99, 235],
                custom_background: Some([248, 249, 251]),
            }
        );
        assert_eq!(
            theme_from_json_with_system_dark(&payload, true),
            Theme {
                tone: Tone::Dark,
                accent: [37, 99, 235],
                custom_background: Some([18, 18, 18]),
            }
        );
    }

    #[test]
    fn theme_json_preserves_defaults_and_custom_background_fallback() {
        assert_eq!(theme_from_json(&serde_json::json!({})), Theme::DEFAULT);
        for value in ["#中abc", "#中", "#中中", "#ａｂｃ", "", "#"] {
            assert_eq!(
                theme_from_json(&json!({
                    "accent": value, "backgroundMode": "custom", "background": value
                })),
                Theme {
                    custom_background: Some([246, 248, 251]),
                    ..Theme::DEFAULT
                },
                "{value:?}"
            );
        }
        assert_eq!(
            theme_from_json(&serde_json::json!({
                "tone": "light", "accent": " #FF4013 ",
                "backgroundMode": "custom", "background": "221a18"
            })),
            Theme {
                tone: Tone::Light,
                accent: [255, 64, 19],
                custom_background: Some([34, 26, 24]),
            }
        );
        assert_eq!(
            theme_from_json(&serde_json::json!({
                "tone": "dark", "accent": "invalid",
                "backgroundMode": "custom", "background": "bad"
            })),
            Theme {
                tone: Tone::Dark,
                custom_background: Some([17, 19, 24]),
                ..Theme::DEFAULT
            }
        );
        assert_eq!(
            theme_from_json(&serde_json::json!({
                "tone": "unknown", "accent": false,
                "backgroundMode": "custom", "background": "bad"
            })),
            Theme {
                custom_background: Some([246, 248, 251]),
                ..Theme::DEFAULT
            }
        );
    }

    // 独立对照 JSON 解析、默认值与混合浮点运算顺序。
    fn legacy_theme_colors(value: &Value) -> ([u8; 3], [u8; 3]) {
        fn parse(value: Option<&str>) -> Option<(u8, u8, u8)> {
            let value = value?.trim();
            let value = value.strip_prefix('#').unwrap_or(value);
            if value.len() != 6 {
                return None;
            }
            Some((
                u8::from_str_radix(&value[0..2], 16).ok()?,
                u8::from_str_radix(&value[2..4], 16).ok()?,
                u8::from_str_radix(&value[4..6], 16).ok()?,
            ))
        }
        fn mix(from: (u8, u8, u8), to: (u8, u8, u8), amount: f32) -> (u8, u8, u8) {
            let mix =
                |from: u8, to: u8| (from as f32 + (to as f32 - from as f32) * amount).round() as u8;
            (mix(from.0, to.0), mix(from.1, to.1), mix(from.2, to.2))
        }
        let accent = parse(value.get("accent").and_then(Value::as_str)).unwrap_or((37, 99, 235));
        let light = value.get("tone").and_then(Value::as_str) != Some("dark");
        let custom = value.get("backgroundMode").and_then(Value::as_str) == Some("custom");
        let background = if custom {
            parse(value.get("background").and_then(Value::as_str)).unwrap_or(if light {
                (246, 248, 251)
            } else {
                (17, 19, 24)
            })
        } else {
            mix(
                accent,
                if light { (244, 247, 251) } else { (7, 10, 16) },
                0.98,
            )
        };
        let base = if custom {
            background
        } else if light {
            (248, 250, 252)
        } else {
            (5, 7, 11)
        };
        let tint = mix(accent, base, if light { 0.98 } else { 0.97 });
        (background.into(), tint.into())
    }

    #[test]
    fn core_theme_matches_legacy_acrylic_for_json_variants() {
        for tone in [Value::Null, json!("dark"), json!("light"), json!("unknown")] {
            for accent in [
                Value::Null,
                json!(false),
                json!("invalid"),
                json!("#FF4013"),
                json!(" #aBcDeF "),
                json!("000000"),
                json!("#FFFFFF"),
            ] {
                for mode in [Value::Null, json!("followAccent"), json!("custom")] {
                    for background in [
                        Value::Null,
                        json!(42),
                        json!("bad"),
                        json!("#221A18"),
                        json!("#000000"),
                        json!("ffffff"),
                    ] {
                        let value = json!({
                            "tone": tone, "accent": accent,
                            "backgroundMode": mode, "background": background
                        });
                        let theme = theme_from_json(&value);
                        assert_eq!(
                            (theme.background_rgb(), theme.glass_tint_rgb()),
                            legacy_theme_colors(&value),
                            "{value}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn css_native_look_projects_theme_and_all_glass_materials() {
        use sayit_overlay_core::look::{Glass, GlassMaterial, Profile};
        let theme = theme_from_json(&json!({"tone": "light", "accent": "#FF4013"}));
        for (material, expected) in [
            (
                FloatingOrbGlassMaterial::UnderWindow,
                GlassMaterial::UnderWindow,
            ),
            (FloatingOrbGlassMaterial::Content, GlassMaterial::Content),
            (FloatingOrbGlassMaterial::Sidebar, GlassMaterial::Sidebar),
        ] {
            let mut settings = FloatingOrbSettings {
                glass_enabled: true,
                glass_material: material,
                glass_tint: 17,
                glass_border: 23,
                ..FloatingOrbSettings::default()
            };
            assert_eq!(
                css_native_look(theme, &settings),
                Look {
                    profile: Profile::Css,
                    theme,
                    glass: Some(Glass {
                        material: expected,
                        tint_percent: 17,
                        border_percent: 23
                    }),
                    locale: crate::i18n::overlay_locale(),
                }
            );
            settings.glass_enabled = false;
            assert_eq!(css_native_look(theme, &settings).glass, None);
        }
    }

    #[test]
    fn focused_editable_or_recent_same_target_skips_forwarded_pointer_click() {
        let target = crate::active_app_context::ActivationTarget {
            window_handle: 42,
            process_id: 7,
            cursor_position: None,
        };
        let other = crate::active_app_context::ActivationTarget {
            window_handle: 99,
            process_id: 8,
            cursor_position: None,
        };
        let now = Instant::now();
        let recent = crate::state::RecentFloatingOrbTarget { target, at: now };

        assert!(!should_forward_orb_click(
            FocusedTargetEditability::Editable(target),
            Some(target),
            None,
            now
        ));
        assert!(should_forward_orb_click(
            FocusedTargetEditability::Unknown,
            Some(target),
            None,
            now
        ));
        // 明确焦点不在输入框内时，即使短期内在同窗口注入过，也要转发点击激活输入框。
        assert!(should_forward_orb_click(
            FocusedTargetEditability::NotEditable,
            Some(target),
            Some(recent),
            now + Duration::from_secs(10),
        ));
        // 同窗口刚完成注入且无障碍无法判断可编辑时，跳过转发点击以免把光标挪进已有文本中间。
        assert!(!should_forward_orb_click(
            FocusedTargetEditability::Unknown,
            Some(target),
            Some(recent),
            now + Duration::from_secs(10),
        ));
        // 换了前台窗口或超过免点击时间窗口后恢复转发点击。
        assert!(should_forward_orb_click(
            FocusedTargetEditability::Unknown,
            Some(other),
            Some(recent),
            now + Duration::from_secs(10),
        ));
        assert!(should_forward_orb_click(
            FocusedTargetEditability::Unknown,
            Some(target),
            Some(recent),
            now + ORB_RECENT_INJECTED_TARGET_WINDOW + Duration::from_secs(1),
        ));
    }

    #[test]
    fn transient_orb_right_click_rearms_from_submit_then_dismisses() {
        assert!(should_rearm_transient_on_dismiss_submit(true, true));
        assert!(!should_rearm_transient_on_dismiss_submit(true, false));
        assert!(!should_rearm_transient_on_dismiss_submit(false, true));
        assert!(!should_rearm_transient_on_dismiss_submit(false, false));
    }

    #[test]
    fn transient_orb_animates_whenever_visible_and_retriggers_away_from_armed_orb() {
        assert!(should_animate_transient_orb_move(true));
        assert!(!should_animate_transient_orb_move(false));
        assert!(should_ignore_mouse_gesture_while_armed(true, true));
        assert!(!should_ignore_mouse_gesture_while_armed(true, false));
        assert!(!should_ignore_mouse_gesture_while_armed(false, true));
    }

    #[test]
    fn armed_orb_stays_visible_while_hovered_dragged_or_menu_open() {
        assert!(is_armed_orb_engaged(true, false, false));
        assert!(is_armed_orb_engaged(false, true, false));
        assert!(is_armed_orb_engaged(false, false, true));
        assert!(!is_armed_orb_engaged(false, false, false));
    }

    #[test]
    fn menu_prefers_the_right_side_and_flips_at_the_screen_edge() {
        let monitors = [MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        assert_eq!(
            resolve_menu_position(
                tauri::PhysicalPosition::new(200, 400),
                tauri::PhysicalSize::new(64, 64),
                tauri::PhysicalSize::new(280, 286),
                8,
                &monitors,
            ),
            tauri::PhysicalPosition::new(272, 289)
        );
        assert_eq!(
            resolve_menu_position(
                tauri::PhysicalPosition::new(1840, 900),
                tauri::PhysicalSize::new(64, 64),
                tauri::PhysicalSize::new(280, 444),
                8,
                &monitors,
            ),
            tauri::PhysicalPosition::new(1552, 636)
        );
    }

    #[test]
    fn cursor_hit_test_uses_the_orb_window_bounds() {
        let position = tauri::PhysicalPosition::new(-120, 80);
        let size = tauri::PhysicalSize::new(48, 48);
        assert!(point_is_inside_window(
            tauri::PhysicalPosition::new(-100.0, 100.0),
            position,
            size,
        ));
        assert!(!point_is_inside_window(
            tauri::PhysicalPosition::new(-72.0, 100.0),
            position,
            size,
        ));
    }

    #[test]
    fn orb_animation_uses_an_ease_out_curve_and_reaches_the_target() {
        let start = tauri::PhysicalPosition::new(-100, 20);
        let target = tauri::PhysicalPosition::new(300, 220);
        assert_eq!(interpolate_orb_position(start, target, 0.0), start);
        assert_eq!(interpolate_orb_position(start, target, 1.0), target);
        let halfway = interpolate_orb_position(start, target, 0.5);
        assert!(halfway.x > 100);
        assert!(halfway.y > 120);
    }

    #[test]
    fn reopen_suppression_expires_after_the_drag_window() {
        assert!(reopen_suppression_is_active(2_500, 1_000));
        assert!(!reopen_suppression_is_active(2_500, 2_500));
        assert!(!reopen_suppression_is_active(2_500, 3_000));
    }

    #[test]
    fn dock_click_bypasses_drag_reopen_suppression() {
        assert!(!should_suppress_reopen_event(false, true, true));
        assert!(should_suppress_reopen_event(true, true, true));
        assert!(should_suppress_reopen_event(false, false, true));
        assert!(!should_suppress_reopen_event(false, false, false));
    }

    #[test]
    fn clamp_preserves_negative_secondary_monitor_coordinates() {
        let monitors = [MonitorRect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        assert_eq!(
            clamp_orb_position(
                tauri::PhysicalPosition::new(-1800, 100),
                tauri::PhysicalSize::new(56, 56),
                &monitors,
            ),
            tauri::PhysicalPosition::new(-1800, 100)
        );
    }

    #[test]
    fn clamp_keeps_an_edge_visible() {
        let monitors = [MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        assert_eq!(
            clamp_orb_position(
                tauri::PhysicalPosition::new(3000, 2000),
                tauri::PhysicalSize::new(56, 56),
                &monitors,
            ),
            tauri::PhysicalPosition::new(1904, 1064)
        );
    }

    /// 显示器临时缺失时的回退位置不得反写进配置。
    ///
    /// `resolve_idle_position` 退回主屏默认位后的 `set_position` 同样会触发
    /// `WindowEvent::Moved` → `persist_current_position`。以前这里无条件写回：副屏拔掉
    /// 一次，用户摆在副屏上的悬浮球位置就永久没了，插回去也不会回到原处。
    #[test]
    fn fallback_position_from_a_missing_monitor_is_not_written_back() {
        let monitors = [MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        let size = tauri::PhysicalSize::new(56, 56);
        // 保存的位置在已经不存在的左侧副屏上。
        assert!(!should_persist_orb_position(
            Some(tauri::PhysicalPosition::new(-1700, 240)),
            size,
            &monitors,
            false,
        ));
    }

    /// 同一种状态下，用户亲手拖出来的位置仍然要存。
    #[test]
    fn a_user_drag_still_persists_even_while_a_monitor_is_missing() {
        let monitors = [MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        assert!(should_persist_orb_position(
            Some(tauri::PhysicalPosition::new(-1700, 240)),
            tauri::PhysicalSize::new(56, 56),
            &monitors,
            true,
        ));
    }

    /// 保存的位置还在屏上（或还没存过）时，程序性移动照旧写回：
    /// 缩放重新居中、夹持回可见区都依赖这条。
    #[test]
    fn derived_moves_are_written_back_while_the_saved_position_is_valid() {
        let monitors = [MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        let size = tauri::PhysicalSize::new(56, 56);
        assert!(should_persist_orb_position(
            Some(tauri::PhysicalPosition::new(1840, 512)),
            size,
            &monitors,
            false,
        ));
        assert!(should_persist_orb_position(None, size, &monitors, false));
    }

    #[test]
    fn disconnected_monitor_position_falls_back_to_primary_default() {
        let monitors = [MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        assert_eq!(
            resolve_idle_position(
                Some(tauri::PhysicalPosition::new(-1700, 240)),
                tauri::PhysicalPosition::new(1840, 512),
                tauri::PhysicalSize::new(56, 56),
                &monitors,
            ),
            tauri::PhysicalPosition::new(1840, 512)
        );
    }

    #[test]
    fn submit_enter_window_expires_at_the_deadline() {
        let now = Instant::now();
        assert!(submit_enter_is_available(
            now + Duration::from_millis(1000),
            now
        ));
        assert!(!submit_enter_is_available(now, now));
        assert!(!submit_enter_is_available(
            now,
            now + Duration::from_millis(1)
        ));
    }

    #[test]
    fn submit_enter_reuses_a_matching_non_sensitive_target() {
        let target = crate::active_app_context::ActivationTarget {
            window_handle: 42,
            process_id: 7,
            cursor_position: None,
        };
        assert!(validate_submit_enter_target(target, Some(target), Some(false)).is_ok());
        assert!(validate_submit_enter_target(target, Some(target), Some(true)).is_err());
        assert_eq!(
            validate_submit_enter_target(target, None, None)
                .unwrap()
                .process_id,
            target.process_id
        );
        assert!(validate_submit_enter_target(
            target,
            Some(crate::active_app_context::ActivationTarget {
                window_handle: 99,
                ..target
            }),
            Some(false),
        )
        .is_err());
    }
}
