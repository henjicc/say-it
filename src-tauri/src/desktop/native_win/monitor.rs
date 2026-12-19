//! Monitor identity is pinned for one dictation. Geometry can change during that time.
use crate::active_app_context::ActivationTarget;
use sayit_overlay_core::geom::PxRect;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowThreadProcessId};

#[derive(Clone, Copy, Default)]
pub(crate) enum Monitor {
    #[default]
    Primary,
    Device(isize),
    #[cfg(test)]
    Offscreen(PxRect, u32),
}

impl Monitor {
    pub(crate) fn for_input(target: Option<ActivationTarget>) -> Self {
        if let Some(target) = target {
            if let Some(monitor) = Self::for_target(target) {
                return monitor;
            }
            if let Some((x, y)) = target.cursor_position {
                return Self::at_point(x, y);
            }
        }
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) }.is_ok() {
            Self::at_point(point.x, point.y)
        } else {
            Self::default()
        }
    }

    fn for_target(target: ActivationTarget) -> Option<Self> {
        let hwnd = HWND(target.window_handle as *mut _);
        let mut pid = 0;
        if unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) } == 0
            || pid != target.process_id
        {
            return None;
        }
        if let Some((x, y)) = target.caret_screen_point() {
            let caret = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) };
            if !caret.is_invalid() {
                return Some(Self::Device(caret.0 as isize));
            }
        }
        let window = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        (!window.is_invalid()).then_some(Self::Device(window.0 as isize))
    }

    pub(crate) fn at_point(x: i32, y: i32) -> Self {
        Self::Device(
            unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) }.0 as isize,
        )
    }

    pub(crate) fn work_and_dpi(self) -> (PxRect, Option<u32>) {
        let mut monitor = match self {
            Self::Primary => HMONITOR::default(),
            Self::Device(raw) => HMONITOR(raw as *mut _),
            #[cfg(test)]
            Self::Offscreen(work, dpi) => return (work, Some(dpi)),
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // A disconnected monitor handle is no longer valid. Query the current primary
        // monitor so the new work area and scale always come from the same display.
        if monitor.is_invalid() || !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            monitor = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
            if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
                return (PxRect::new(0, 0, 1920, 1040), None);
            }
        }
        let rect = info.rcWork;
        let work = PxRect::new(
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        );
        #[cfg(test)]
        if let Some(dpi) = super::test_seams::dpi() {
            return (work, Some(dpi));
        }
        let (mut x, mut y) = (0, 0);
        let dpi = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        (work, (dpi.is_ok() && x >= 96).then_some(x))
    }
}
