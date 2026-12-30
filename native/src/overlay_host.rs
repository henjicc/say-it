//! 跨平台原生悬浮窗宿主分发层：Windows 走 `native_win::host`（Direct2D），
//! macOS 走 `sayit_overlay_macos`（CoreGraphics / NSPanel），共用同一套 `sayit_overlay_core` 模型。

#[cfg(windows)]
pub(crate) use crate::native_win::host::{post, post_if_started, set_look};
#[cfg(target_os = "macos")]
pub(crate) use sayit_overlay_macos::{post, post_if_started, set_look};

use sayit_overlay_core::{geom::PxRect, window::PlacementAnchor};

pub(crate) fn start() {
    #[cfg(target_os = "macos")]
    sayit_overlay_macos::start();
}

#[cfg(target_os = "macos")]
pub(crate) fn raise_visible_panels() {
    sayit_overlay_macos::raise_visible_panels();
}

pub(crate) fn recent_nonactivating_interaction() -> bool {
    #[cfg(target_os = "macos")]
    {
        sayit_overlay_macos::recent_nonactivating_interaction()
            && !crate::macos_native::pointer_is_over_dock()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub(crate) fn cursor_anchor() -> Option<PlacementAnchor> {
    #[cfg(windows)]
    {
        use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt) }
            .ok()
            .map(|_| PlacementAnchor::new(pt.x, pt.y))
    }
    #[cfg(target_os = "macos")]
    {
        sayit_overlay_macos::cursor_anchor()
    }
}

pub(crate) fn cursor_pos() -> Option<(i32, i32)> {
    cursor_anchor().map(|a| a.px)
}

pub(crate) fn monitor_metrics_for_anchor(anchor: PlacementAnchor) -> (PxRect, PxRect, u32) {
    #[cfg(windows)]
    {
        monitor_metrics_at(anchor.px.0, anchor.px.1)
    }
    #[cfg(target_os = "macos")]
    {
        sayit_overlay_macos::monitor_metrics_for_anchor(anchor)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn quartz_to_desktop_px(x: f64, y: f64) -> (i32, i32) {
    sayit_overlay_macos::quartz_to_desktop_px(x, y)
}

pub(crate) fn monitor_metrics_at(x: i32, y: i32) -> (PxRect, PxRect, u32) {
    #[cfg(windows)]
    {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
            },
            UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut dpi = 96u32;
        let mut dpi_y = 96u32;
        unsafe {
            let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
                let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
                let w = info.rcWork;
                let m = info.rcMonitor;
                return (
                    PxRect::new(w.left, w.top, w.right - w.left, w.bottom - w.top),
                    PxRect::new(m.left, m.top, m.right - m.left, m.bottom - m.top),
                    dpi.max(96),
                );
            }
        }
        (
            PxRect::new(0, 0, 1920, 1080),
            PxRect::new(0, 0, 1920, 1080),
            96,
        )
    }
    #[cfg(target_os = "macos")]
    {
        sayit_overlay_macos::monitor_metrics_at(x, y)
    }
}

pub(crate) fn primary_monitor_metrics() -> (PxRect, PxRect, u32) {
    #[cfg(windows)]
    {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
            },
            UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut dpi = 96u32;
        let mut dpi_y = 96u32;
        unsafe {
            let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
                let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
                let w = info.rcWork;
                let m = info.rcMonitor;
                return (
                    PxRect::new(w.left, w.top, w.right - w.left, w.bottom - w.top),
                    PxRect::new(m.left, m.top, m.right - m.left, m.bottom - m.top),
                    dpi.max(96),
                );
            }
        }
        (
            PxRect::new(0, 0, 1920, 1080),
            PxRect::new(0, 0, 1920, 1080),
            96,
        )
    }
    #[cfg(target_os = "macos")]
    {
        sayit_overlay_macos::primary_monitor_metrics()
    }
}

pub(crate) fn point_on_any_monitor(x: i32, y: i32) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::{
            Foundation::POINT,
            Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
        };
        unsafe { !MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL).is_invalid() }
    }
    #[cfg(target_os = "macos")]
    {
        sayit_overlay_macos::point_on_any_monitor(x, y)
    }
}

pub(crate) fn all_monitor_rects() -> Vec<PxRect> {
    #[cfg(windows)]
    {
        use windows::Win32::{
            Foundation::{BOOL, LPARAM, RECT},
            Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
        };
        unsafe extern "system" fn cb(
            hmon: HMONITOR,
            _hdc: HDC,
            _rc: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let out = unsafe { &mut *(lparam.0 as *mut Vec<PxRect>) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(hmon, &mut info).as_bool() } {
                let m = info.rcMonitor;
                out.push(PxRect::new(
                    m.left,
                    m.top,
                    m.right - m.left,
                    m.bottom - m.top,
                ));
            }
            BOOL(1)
        }
        let mut rects = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(cb),
                LPARAM((&raw mut rects) as isize),
            );
        }
        rects
    }
    #[cfg(target_os = "macos")]
    {
        sayit_overlay_macos::all_monitor_rects()
    }
}
