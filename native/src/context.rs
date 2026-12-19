use crate::{
    application::{ExecutionMode, Preferences, Service},
    smart_prompt::ACTIVE_APP_CONTEXT_PLACEHOLDER,
};

#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/blocked.rs"]
mod blocked;
#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/redact.rs"]
mod redact;
#[cfg(windows)]
mod model {
    pub(crate) const DEFAULT_MAX_CAPTURE_SIDE: u32 = 1_600;
}
#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/cursor_overlay.rs"]
mod cursor_overlay;
#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/screen_capture.rs"]
#[allow(dead_code)]
mod screen_capture;

// 授权只随当前进程和已确认的服务生效。任务只持有开始时的授权，不持有屏幕文字。
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Permission {
    #[default]
    Off,
    Local,
    Online(Service),
}

impl Preferences {
    pub fn context_enabled(&self) -> bool {
        match &self.read_context {
            Permission::Off => false,
            Permission::Local => {
                self.execution != ExecutionMode::Cloud && self.dictation_route().is_none()
            }
            Permission::Online(service) => self
                .dictation_service()
                .is_some_and(|current| current.same_target(service)),
        }
    }
    pub fn clear_context_access(&mut self) {
        self.read_context = Permission::Off;
        self.allow_unredacted = false;
    }
    pub fn clear_polish_access(&mut self) {
        self.polish_consent = None;
        self.clear_context_access();
    }
    pub(crate) fn wants_window_text(&self) -> bool {
        if !self.polish || !self.context_enabled() {
            return false;
        }
        let item = self.polish_templates.current();
        if self.dictation_service().is_some() {
            item.prompt.contains(ACTIVE_APP_CONTEXT_PLACEHOLDER)
                && item.prompt.contains(crate::smart_prompt::TEXT_PLACEHOLDER)
        } else {
            crate::polish::local(item)
        }
    }
}

#[cfg(windows)]
pub(crate) fn sensitive(app: &str) -> bool {
    app.trim().is_empty() || blocked::is_blocked_app_name(app, &[])
}

#[cfg(windows)]
fn resolve_window_pid_and_name(hwnd: windows::Win32::Foundation::HWND) -> (u32, String) {
    use windows::Win32::{
        Foundation::{BOOL, HWND, LPARAM},
        UI::WindowsAndMessaging::{EnumChildWindows, GetClassNameW, GetWindowThreadProcessId},
    };
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let name = (pid != 0)
        .then(|| crate::process::process_name(pid))
        .flatten()
        .unwrap_or_default();
    if !name.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
        return (pid, name);
    }
    // UWP 宿主窗口为 ApplicationFrameHost.exe，通过枚举子 CoreWindow 解析真实应用 PID。
    struct ChildProbe {
        host_pid: u32,
        real_pid: u32,
    }
    unsafe extern "system" fn find_core(child: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut ChildProbe) };
        let mut cpid = 0u32;
        unsafe { GetWindowThreadProcessId(child, Some(&mut cpid)) };
        if cpid == 0 || cpid == state.host_pid {
            return BOOL(1);
        }
        let mut cls = [0u16; 64];
        let len = unsafe { GetClassNameW(child, &mut cls) };
        let class_name = String::from_utf16_lossy(&cls[..len.max(0) as usize]);
        if class_name == "Windows.UI.Core.CoreWindow" {
            state.real_pid = cpid;
            return BOOL(0);
        }
        if state.real_pid == 0 {
            state.real_pid = cpid;
        }
        BOOL(1)
    }
    let mut probe = ChildProbe {
        host_pid: pid,
        real_pid: 0,
    };
    unsafe {
        let _ = EnumChildWindows(hwnd, Some(find_core), LPARAM((&raw mut probe) as isize));
    }
    if probe.real_pid != 0 {
        let real_name = crate::process::process_name(probe.real_pid).unwrap_or_default();
        return (probe.real_pid, real_name);
    }
    (pid, String::new())
}

#[cfg(windows)]
pub(crate) fn is_sensitive_hwnd(window_handle: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    if window_handle == 0 {
        return true;
    }
    let (_, name) = resolve_window_pid_and_name(HWND(window_handle as *mut _));
    sensitive(&name)
}

#[cfg(windows)]
pub(crate) fn top_external_window() -> Option<(isize, Option<String>)> {
    use windows::Win32::{
        Foundation::{BOOL, HWND, LPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        UI::WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW, GetWindowRect,
            GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_TOOLWINDOW,
        },
    };
    struct State {
        own_pid: u32,
        found: Option<(isize, Option<String>)>,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut State) };
        if !unsafe { IsWindowVisible(hwnd).as_bool() } || unsafe { IsIconic(hwnd).as_bool() } {
            return BOOL(1);
        }
        let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        let _ = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if cloaked != 0 {
            return BOOL(1);
        }
        let mut rect = windows::Win32::Foundation::RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err()
            || rect.right - rect.left < 80
            || rect.bottom - rect.top < 60
        {
            return BOOL(1);
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 || pid == state.own_pid {
            return BOOL(1);
        }
        let (_, name) = resolve_window_pid_and_name(hwnd);
        if name.eq_ignore_ascii_case("ShellExperienceHost.exe")
            || name.eq_ignore_ascii_case("SearchHost.exe")
            || name.eq_ignore_ascii_case("StartMenuExperienceHost.exe")
        {
            return BOOL(1);
        }
        if name.eq_ignore_ascii_case("explorer.exe") {
            let mut class = [0u16; 64];
            let len = unsafe { GetClassNameW(hwnd, &mut class) };
            let cls = String::from_utf16_lossy(&class[..len.max(0) as usize]);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return BOOL(1);
            }
        }
        state.found = Some((hwnd.0 as isize, (!name.is_empty()).then_some(name)));
        BOOL(0)
    }
    let mut state = State {
        own_pid: std::process::id(),
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(callback), LPARAM((&raw mut state) as isize));
    }
    state.found
}

/// 检查目标窗口当前是否处于密码输入框；COM/UIA/UIPI 不可核验时按 fail-closed 返回 `true`（拦截截图）。
#[cfg(windows)]
fn target_is_password_or_unverifiable(
    hwnd: windows::Win32::Foundation::HWND,
    target_pid: u32,
) -> bool {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation2};
    use windows::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    };
    if target_pid == 0 {
        return true;
    }
    let init_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let result = (|| -> Option<bool> {
        let client = unsafe {
            CoCreateInstance::<_, IUIAutomation2>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .ok()?
        };
        let _ = unsafe { client.SetTransactionTimeout(300) };
        let _ = unsafe { client.SetConnectionTimeout(300) };
        let fg = unsafe { GetForegroundWindow() };
        if fg == hwnd {
            let field = unsafe { client.GetFocusedElement().ok()? };
            if unsafe { field.CurrentProcessId().ok()? } as u32 == target_pid {
                return Some(unsafe { field.CurrentIsPassword().ok()?.as_bool() });
            }
        }
        // 目标窗口已失焦（例如焦点已切到说吧回答窗）时，直接查询目标线程焦点句柄并用 UIA 核验。
        let thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
        if thread == 0 {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_ok() && !info.hwndFocus.is_invalid() {
            let elem = unsafe { client.ElementFromHandle(info.hwndFocus).ok()? };
            return Some(unsafe { elem.CurrentIsPassword().ok()?.as_bool() });
        }
        let elem = unsafe { client.ElementFromHandle(hwnd).ok()? };
        Some(unsafe { elem.CurrentIsPassword().ok()?.as_bool() })
    })();
    if init_ok {
        unsafe { CoUninitialize() };
    }
    result.unwrap_or(true)
}

#[cfg(windows)]
fn own_foreground_hwnd() -> Option<isize> {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
    (pid == std::process::id()).then_some(fg.0 as isize)
}

/// 捕获目标窗口截图并编码为 `data:image/png;base64,...`，供多模态视觉看屏使用。
/// 每次都按句柄实时解析进程名（含 UWP CoreWindow）并执行黑名单与 fail-closed 密码框校验；
/// 截图瞬间自动临时隐藏遮挡在前的本进程窗口（如说吧回答窗），避免自家浮窗被截入画面。
#[cfg(windows)]
pub(crate) fn capture_screen_data_url(
    window_handle: isize,
    fallback_cursor: Option<(i32, i32)>,
) -> Result<Option<String>, String> {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowThreadProcessId, IsWindow, WindowFromPoint,
    };
    if window_handle == 0 {
        return Ok(None);
    }
    let hwnd = HWND(window_handle as *mut _);
    if !unsafe { IsWindow(hwnd).as_bool() } {
        return Ok(None);
    }
    let (pid, resolved_name) = resolve_window_pid_and_name(hwnd);
    if sensitive(&resolved_name) || target_is_password_or_unverifiable(hwnd, pid) {
        return Ok(None);
    }
    let cursor = {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            let under = unsafe { WindowFromPoint(pt) };
            let over_own = if !under.0.is_null() {
                let mut under_pid = 0u32;
                unsafe { GetWindowThreadProcessId(under, Some(&mut under_pid)) };
                under_pid == std::process::id()
            } else {
                false
            };
            if !over_own {
                Some(((pt.x, pt.y), true))
            } else {
                fallback_cursor.map(|p| (p, false))
            }
        } else {
            fallback_cursor.map(|p| (p, false))
        }
    };
    let occluding = own_foreground_hwnd().filter(|&own| own != window_handle);
    let captured = screen_capture::capture_window(window_handle, occluding, Some(1280))?;
    let mut rgba = captured.image.into_rgba8();
    if let Some(((cx, cy), is_live)) = cursor {
        let bounds_w = (captured.bounds.right - captured.bounds.left) as f64;
        let bounds_h = (captured.bounds.bottom - captured.bounds.top) as f64;
        if let Some((img_x, img_y)) = cursor_overlay::map_cursor_to_image(
            (cx as f64, cy as f64),
            captured.bounds.left as f64,
            captured.bounds.top as f64,
            bounds_w,
            bounds_h,
            rgba.width(),
            rgba.height(),
        ) {
            cursor_overlay::draw_cursor_highlight_backdrop(&mut rgba, img_x, img_y);
            let scale = rgba.width() as f64 / bounds_w.max(1.0);
            if !is_live || !screen_capture::composite_live_cursor(&mut rgba, img_x, img_y, scale) {
                cursor_overlay::draw_arrow_cursor(&mut rgba, img_x, img_y);
            }
        }
    }
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    image::DynamicImage::ImageRgba8(rgba)
        .write_with_encoder(encoder)
        .map_err(|e| format!("编码窗口截图失败：{e}"))?;
    use base64::Engine;
    Ok(Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    )))
}

#[cfg(windows)]
pub(crate) fn window_text(
    p: &Preferences,
    app: &str,
    read: impl FnOnce(usize) -> Option<String>,
) -> String {
    if !p.wants_window_text() || sensitive(app) {
        return String::new();
    }
    let Some(text) = read(blocked::DEFAULT_MAX_CHARS) else {
        return String::new();
    };
    if text.encode_utf16().count() > blocked::DEFAULT_MAX_CHARS {
        return String::new();
    }
    if p.allow_unredacted {
        text
    } else {
        redact::redact_sensitive_text(&text)
    }
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    #[test]
    fn context_skips_sensitive_targets_and_masks_before_processing() {
        let mut p = Preferences {
            polish: true,
            ..Default::default()
        };
        let denied = |_| panic!("禁止访问");
        assert!(window_text(&p, "Code.exe", denied).is_empty());
        p.read_context = Permission::Local;
        assert!(window_text(&p, "1Password.exe", denied).is_empty());
        assert!(window_text(&p, "", denied).is_empty());
        let sample = "示例 13800000000";
        let result = window_text(&p, "Code.exe", |_| Some(sample.into()));
        assert!(result.contains("示例") && !result.contains("13800000000"));
        p.allow_unredacted = true;
        assert_eq!(window_text(&p, "Code.exe", |_| Some(sample.into())), sample);
        p.clear_polish_access();
        assert!(!p.allow_unredacted && !p.context_enabled());
    }
    #[test]
    fn online_context_needs_its_own_consent_and_matching_template() {
        let mut p = Preferences {
            polish: true,
            ..Default::default()
        };
        let service = Service {
            id: "sample".into(),
            model: "example".into(),
            endpoint: "https://example.invalid".into(),
            ..Default::default()
        };
        p.services.push(service.clone());
        p.selection
            .routes
            .insert(crate::services::DICTATION_POLISH.into(), service.id.clone());
        p.read_context = Permission::Local;
        p.polish_consent = Some(service.clone());
        let render = |p: &Preferences| {
            p.render_dictation("口述示例", &service, "窗口示例")
                .unwrap()
        };
        assert!(!render(&p).contains("窗口示例"));
        p.read_context = Permission::Online(service.clone());
        assert!(p.wants_window_text() && render(&p).contains("窗口示例"));
        let restored: Preferences =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(!restored.context_enabled());
        p.polish_templates.active = 1;
        assert!(!p.wants_window_text());
        p.polish_templates.active = 0;
        p.change_models(|p| p.services[0].endpoint = "https://changed.invalid".into());
        assert!(!p.context_enabled() && !render(&p).contains("窗口示例"));
    }
}
