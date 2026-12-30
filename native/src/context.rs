use crate::{
    application::{ExecutionMode, Preferences, Service},
    smart_prompt::ACTIVE_APP_CONTEXT_PLACEHOLDER,
};

#[path = "../../src-tauri/src/active_app_context/blocked.rs"]
mod blocked;
#[path = "../../src-tauri/src/active_app_context/redact.rs"]
mod redact;
#[path = "../../src-tauri/src/active_app_context/pointing.rs"]
#[allow(dead_code)]
mod pointing;
pub(crate) mod dynamic {
    #[allow(unused_imports)]
    pub(crate) use super::pointing::{PointerGesture, PointerTracker, phrase_around, phrase_at};

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct DynamicEntry {
        pub(crate) at_ms: u64,
        pub(crate) kind: DynamicKind,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) enum DynamicKind {
        #[allow(dead_code)]
        Window {
            switched: bool,
            app_name: String,
            window_title: Option<String>,
            lines: Vec<String>,
        },
        Selection {
            text: String,
        },
        Pointer {
            text: String,
            exact: bool,
            intentional: bool,
        },
    }
}
#[path = "../../src-tauri/src/active_app_context/references.rs"]
pub(crate) mod references;

pub(crate) fn has_sensitive_content(text: &str) -> bool {
    !text.is_empty() && redact::redact_sensitive_text(text) != text
}
mod model {
    pub(super) use crate::ocr::OcrTextBlock;
    pub(crate) const DEFAULT_MAX_CAPTURE_SIDE: u32 = 1_600;
}
#[path = "../../src-tauri/src/active_app_context/cursor_overlay.rs"]
mod cursor_overlay;
#[path = "../../src-tauri/src/active_app_context/ocr_layout.rs"]
mod ocr_layout;
#[cfg(windows)]
#[path = "../../src-tauri/src/active_app_context/screen_capture.rs"]
#[allow(dead_code)]
mod screen_capture;
#[cfg(windows)]
#[path = "context_probe.rs"]
pub(crate) mod probe;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Permission {
    #[default]
    Off,
    Local,
    WindowLocal,
    Online(Service),
}

impl Preferences {
    pub fn context_enabled(&self) -> bool {
        match &self.read_context {
            Permission::Off => false,
            Permission::Local | Permission::WindowLocal => {
                (self.execution != ExecutionMode::Cloud && self.dictation_route().is_none())
                    || self.context_online_notice_dismissed
            }
            Permission::Online(service) => {
                self.dictation_service()
                    .is_some_and(|current| current.same_target(service))
                    || self.context_online_notice_dismissed
            }
        }
    }
    pub fn extend_context_blocks<'a>(&mut self, apps: impl Iterator<Item = &'a str>) {
        for name in apps.map(blocked::normalized_app_stem) {
            if !self.context_blocked(&name) {
                self.context_blocked_apps.push(name);
            }
        }
    }

    pub(crate) fn context_blocked(&self, app: &str) -> bool {
        let trimmed = app.trim();
        if trimmed.is_empty() {
            return true;
        }
        if self.force_allow_blocked_context {
            return sensitive(trimmed);
        }
        blocked::is_blocked_app_name(trimmed, &self.context_blocked_apps)
            || is_blocked_app_bundle_id(trimmed, &self.context_blocked_apps)
    }

    pub(crate) fn context_blocked_strict(&self, app: &str) -> bool {
        let trimmed = app.trim();
        trimmed.is_empty()
            || blocked::is_blocked_app_name(trimmed, &self.context_blocked_apps)
            || is_blocked_app_bundle_id(trimmed, &self.context_blocked_apps)
    }

    /// 提问视觉抓图严格遵守全局敏感与拉黑名单（忽略听写方案的 `force_allow_blocked_context`），并检查全部候选名与 bundle_id。
    pub(crate) fn screen_target_blocked(
        &self,
        target: &crate::context::ScreenCaptureTarget,
        extra_candidates: &[&str],
    ) -> bool {
        let mut any = false;
        for cand in std::iter::once(target.app_name.as_str())
            .chain(target.app_candidates.iter().map(String::as_str))
            .chain(extra_candidates.iter().copied())
        {
            let trimmed = cand.trim();
            if !trimmed.is_empty() {
                any = true;
                if self.context_blocked_strict(trimmed) {
                    return true;
                }
            }
        }
        !any
    }

    pub(crate) fn permits_window_ocr(&self, app: &str) -> bool {
        self.permits_window_ocr_any(&[app])
    }

    pub(crate) fn permits_window_ocr_any(&self, apps: &[&str]) -> bool {
        matches!(
            self.read_context,
            Permission::WindowLocal | Permission::Online(_)
        ) && self.wants_window_text()
            && !apps.is_empty()
            && !apps.iter().any(|app| self.context_blocked(app))
    }

    pub fn clear_context_access(&mut self) {
        self.read_context = Permission::Off;
        self.allow_unredacted = false;
        self.session_ask_text_consent = None;
        self.assistant.ask_text_consented_scopes.clear();
    }

    /// 校验当前智能助手问答服务是否已获权限接收脱敏后的屏幕文字上下文（绝不越过本地限定或未授权在线边界）。
    pub(crate) fn permits_ask_screen_text(&self, service: &Service) -> bool {
        if !self.context_enabled() {
            return false;
        }
        let is_local = !service.endpoint.starts_with("acp:")
            && reqwest::Url::parse(&service.endpoint)
                .ok()
                .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
                .is_some_and(|h| matches!(h.as_str(), "localhost" | "127.0.0.1" | "::1" | "[::1]"));
        if is_local {
            return true;
        }
        self.context_online_notice_dismissed
            || matches!(&self.read_context, Permission::Online(s) if s.same_target(service))
            || self
                .session_ask_text_consent
                .as_ref()
                .is_some_and(|s| s.same_target(service))
            || self.has_ask_text_consent_for(service)
            || self.screen_vision_authorized(service)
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

const BUILTIN_SENSITIVE_BUNDLE_IDS: &[&str] = &[
    "com.apple.passwords",
    "com.apple.keychainaccess",
    "com.apple.securityagent",
    "com.apple.localauthenticationuiagent",
    "com.1password",
    "com.agilebits.onepassword",
    "com.bitwarden",
    "org.keepassxc",
    "in.sinew.enpass",
    "com.lastpass",
    "com.dashlane",
    "com.roboform",
    "com.strongboxsafe.strongbox",
    "com.macpass",
    "com.nordpass",
    "ch.protonmail.pass",
    "me.proton.pass",
];

pub(crate) fn is_blocked_app_bundle_id(bundle_id: &str, blocked_apps: &[String]) -> bool {
    let normalized = bundle_id.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if BUILTIN_SENSITIVE_BUNDLE_IDS.iter().any(|builtin| {
        normalized == *builtin
            || normalized
                .strip_prefix(builtin)
                .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('-'))
    }) {
        return true;
    }
    blocked_apps.iter().any(|entry| {
        let blocked = entry.trim().to_ascii_lowercase();
        !blocked.is_empty() && normalized == blocked
    })
}

pub(crate) fn sensitive(app: &str) -> bool {
    let trimmed = app.trim();
    trimmed.is_empty()
        || blocked::is_blocked_app_name(trimmed, &[])
        || is_blocked_app_bundle_id(trimmed, &[])
}

#[cfg(windows)]
pub(crate) fn resolve_window_pid_and_name(
    hwnd: windows::Win32::Foundation::HWND,
) -> (u32, String) {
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
    // Windows 10 19045 等系统上 CoreWindow 常作为独立顶层窗口存在，按同标题关联真实 UWP 进程（对齐主分支 windows.rs）。
    let host_title = window_title_of(hwnd.0 as isize);
    if !host_title.trim().is_empty() {
        struct TopCoreLookup {
            title: String,
            host_pid: u32,
            real_pid: u32,
        }
        unsafe extern "system" fn find_top_core(win: HWND, lparam: LPARAM) -> BOOL {
            let state = unsafe { &mut *(lparam.0 as *mut TopCoreLookup) };
            let mut cls = [0u16; 64];
            let len = unsafe { GetClassNameW(win, &mut cls) };
            if String::from_utf16_lossy(&cls[..len.max(0) as usize]) != "Windows.UI.Core.CoreWindow"
            {
                return BOOL(1);
            }
            if window_title_of(win.0 as isize) != state.title {
                return BOOL(1);
            }
            let mut cpid = 0u32;
            unsafe { GetWindowThreadProcessId(win, Some(&mut cpid)) };
            if cpid != 0 && cpid != state.host_pid {
                state.real_pid = cpid;
                return BOOL(0);
            }
            BOOL(1)
        }
        let mut top = TopCoreLookup {
            title: host_title,
            host_pid: pid,
            real_pid: 0,
        };
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
                Some(find_top_core),
                LPARAM((&raw mut top) as isize),
            );
        }
        if top.real_pid != 0 {
            let real_name = crate::process::process_name(top.real_pid).unwrap_or_default();
            return (top.real_pid, real_name);
        }
    }
    (pid, String::new())
}

#[cfg(windows)]
fn is_ignored_shell_window(hwnd: windows::Win32::Foundation::HWND, name: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    if name.eq_ignore_ascii_case("ShellExperienceHost.exe")
        || name.eq_ignore_ascii_case("SearchHost.exe")
        || name.eq_ignore_ascii_case("StartMenuExperienceHost.exe")
    {
        return true;
    }
    if name.eq_ignore_ascii_case("explorer.exe") {
        let mut class = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut class) };
        let cls = String::from_utf16_lossy(&class[..len.max(0) as usize]);
        if matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return true;
        }
    }
    false
}

#[cfg(windows)]
pub(crate) fn top_external_window() -> Option<(isize, Option<String>)> {
    use windows::Win32::{
        Foundation::{BOOL, HWND, LPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        UI::WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
            IsIconic, IsWindowVisible, WS_EX_TOOLWINDOW,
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
        if is_ignored_shell_window(hwnd, &name) {
            return BOOL(1);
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

#[cfg(windows)]
pub(crate) fn debug_target_window() -> Option<(isize, Option<String>)> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    };
    let own_pid = std::process::id();
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null()
        && unsafe { IsWindowVisible(fg).as_bool() && !IsIconic(fg).as_bool() }
    {
        let mut host_pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, Some(&mut host_pid)) };
        if host_pid != 0 && host_pid != own_pid {
            let (pid, name) = resolve_window_pid_and_name(fg);
            if pid != 0 && pid != own_pid && !is_ignored_shell_window(fg, &name) {
                return Some((fg.0 as isize, (!name.is_empty()).then_some(name)));
            }
        }
    }
    top_external_window()
}

#[cfg(target_os = "macos")]
pub(crate) fn debug_target_window() -> Option<(isize, Option<String>)> {
    top_external_window()
}

pub(crate) fn redact_sensitive_text(text: &str) -> String {
    redact::redact_sensitive_text(text)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScreenCaptureTarget {
    pub hwnd: isize,
    pub pid: u32,
    pub app_name: String,
    pub app_candidates: Vec<String>,
    pub cursor: Option<(i32, i32)>,
}

/// 按 HWND 构造看屏目标的单一入口：统一执行 UWP CoreWindow 真实 PID/进程名解析、系统壳窗口过滤与敏感应用过滤。
#[cfg(windows)]
pub(crate) fn screen_target_from_hwnd(
    hwnd_raw: isize,
    cursor: Option<(i32, i32)>,
) -> Option<ScreenCaptureTarget> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible},
    };
    if hwnd_raw == 0 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
    if !unsafe { IsWindow(hwnd).as_bool() && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
    {
        return None;
    }
    let mut host_pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut host_pid)) };
    if host_pid == 0 || host_pid == std::process::id() {
        return None;
    }
    let (pid, app_name) = resolve_window_pid_and_name(hwnd);
    if pid == 0
        || pid == std::process::id()
        || is_ignored_shell_window(hwnd, &app_name)
        || sensitive(&app_name)
    {
        return None;
    }
    let mut app_candidates = Vec::new();
    let mut push_cand = |val: &str| {
        let trimmed = val.trim();
        if !trimmed.is_empty()
            && !app_candidates
                .iter()
                .any(|x: &String| x.eq_ignore_ascii_case(trimmed))
        {
            app_candidates.push(trimmed.to_owned());
        }
    };
    push_cand(&app_name);
    if let Some(stem) = std::path::Path::new(&app_name)
        .file_stem()
        .and_then(|s| s.to_str())
    {
        push_cand(stem);
    }
    if let Some(friendly) = crate::delivery::windows_process_friendly_name(pid) {
        if sensitive(&friendly) {
            return None;
        }
        push_cand(&friendly);
    }
    Some(ScreenCaptureTarget {
        hwnd: hwnd_raw,
        pid,
        app_name,
        app_candidates,
        cursor,
    })
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq)]
struct ScreenSafetyProbe {
    window_alive: bool,
    visible: bool,
    minimized: bool,
    live_pid: u32,
    live_app_name: String,
    foreground_is_target: bool,
    foreground_is_own: bool,
    top_external_matches_target: bool,
    uia_verified_non_password: bool,
}

#[cfg(windows)]
fn evaluate_screen_capture_safety(
    expected: &ScreenCaptureTarget,
    live: &ScreenSafetyProbe,
) -> Result<(), &'static str> {
    if expected.hwnd == 0 || expected.pid == 0 {
        return Err("原目标窗口无效");
    }
    if !live.window_alive || !live.visible || live.minimized {
        return Err("原目标窗口已关闭、隐藏或最小化");
    }
    if live.live_pid == 0
        || live.live_pid != expected.pid
        || live.live_app_name.trim().is_empty()
        || !live.live_app_name.eq_ignore_ascii_case(&expected.app_name)
    {
        return Err("目标窗口进程或身份已变化");
    }
    if sensitive(&live.live_app_name) {
        return Err("目标窗口属于受保护或敏感应用");
    }
    // 允许目标窗口本身在前台，或仅被本进程浮窗遮挡且它仍是紧邻本进程之后的最顶层外部窗口；
    // 若用户已切去其他外部窗口 B 再回到说吧回答窗，绝不静默截取已退到后台的旧窗口 A。
    if !(live.foreground_is_target || (live.foreground_is_own && live.top_external_matches_target))
    {
        return Err("当前已切换到其他窗口");
    }
    if !live.uia_verified_non_password {
        return Err("检测到密码输入框或无法安全核验窗口控件");
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn capture_screen_target() -> Option<ScreenCaptureTarget> {
    use windows::Win32::{
        Foundation::POINT,
        UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow},
    };
    let mut pt = POINT::default();
    let cursor = unsafe { GetCursorPos(&mut pt) }.ok().map(|()| (pt.x, pt.y));
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null()
        && let Some(target) = screen_target_from_hwnd(fg.0 as isize, cursor)
    {
        return Some(target);
    }
    top_external_window().and_then(|(hwnd, _)| screen_target_from_hwnd(hwnd, cursor))
}

/// 核验目标窗口是否无可见密码输入框；COM/UIA/UIPI 不可核验、用户切至其他外部窗口、
/// 或失焦窗口中存在可见密码控件时一律按 fail-closed 返回 `false`（拦截截图）。
/// 绝不把失焦顶层窗口外壳的 `CurrentIsPassword() == false` 当作内部输入框的安全证明。
#[cfg(windows)]
fn verify_target_non_password(
    hwnd: windows::Win32::Foundation::HWND,
    target_pid: u32,
    foreground_is_target: bool,
    foreground_is_own_and_top: bool,
) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, TreeScope_Descendants, UIA_IsOffscreenPropertyId,
        UIA_IsPasswordPropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId, IsChild,
    };
    if target_pid == 0 || (!foreground_is_target && !foreground_is_own_and_top) {
        return false;
    }
    let init_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let verified_safe = (|| -> Option<bool> {
        let client = unsafe {
            CoCreateInstance::<_, IUIAutomation2>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .ok()?
        };
        let _ = unsafe { client.SetTransactionTimeout(450) };
        let _ = unsafe { client.SetConnectionTimeout(450) };
        if foreground_is_target {
            let field = unsafe { client.GetFocusedElement().ok()? };
            let focused_pid = unsafe { field.CurrentProcessId().ok()? } as u32;
            let belongs_to_target = focused_pid == target_pid
                || unsafe { field.CurrentNativeWindowHandle() }
                    .ok()
                    .filter(|h| !h.0.is_null())
                    .is_some_and(|h| h == hwnd || unsafe { IsChild(hwnd, h).as_bool() });
            if !belongs_to_target {
                return Some(false);
            }
            if unsafe { field.CurrentIsPassword().ok()?.as_bool() } {
                return Some(false);
            }
            return Some(true);
        }
        // 目标窗口已失焦（当前前台为说吧自家浮窗且它仍是紧邻的最顶层外部窗口）：
        // 先检查其线程独立子焦点控件，再用短路 `FindFirst(IsPassword=true && IsOffscreen=false)`
        // 核验窗口内不存在可见密码框；命中任意可见密码框或 UIA 报错/超时一律 fail-closed。
        let thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
        if thread == 0 {
            return None;
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_ok()
            && !info.hwndFocus.is_invalid()
            && info.hwndFocus != hwnd
        {
            let focus_hwnd = HWND(info.hwndFocus.0);
            let child_belongs = unsafe { IsChild(hwnd, focus_hwnd).as_bool() };
            let elem = unsafe { client.ElementFromHandle(focus_hwnd).ok()? };
            let child_pid = unsafe { elem.CurrentProcessId().ok()? } as u32;
            if !child_belongs && child_pid != target_pid {
                return Some(false);
            }
            if unsafe { elem.CurrentIsPassword().ok()?.as_bool() } {
                return Some(false);
            }
        }
        let root = unsafe { client.ElementFromHandle(hwnd).ok()? };
        let is_password = unsafe {
            client
                .CreatePropertyCondition(
                    UIA_IsPasswordPropertyId,
                    &windows::core::VARIANT::from(true),
                )
                .ok()?
        };
        let not_offscreen = unsafe {
            client
                .CreatePropertyCondition(
                    UIA_IsOffscreenPropertyId,
                    &windows::core::VARIANT::from(false),
                )
                .ok()?
        };
        let cond = unsafe { client.CreateAndCondition(&is_password, &not_offscreen).ok()? };
        match unsafe { root.FindFirst(TreeScope_Descendants, &cond) } {
            Ok(_password_elem) => Some(false),
            Err(err) if err.code().0 == 0 => Some(true),
            Err(_) => None,
        }
    })();
    if init_ok {
        unsafe { CoUninitialize() };
    }
    verified_safe.unwrap_or(false)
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

/// 捕获已绑定目标窗口截图并编码为 `data:image/png;base64,...`，供多模态视觉看屏使用。
/// 每次都按句柄实时核验窗口身份（HWND + PID + 进程名）、敏感应用黑名单、前台/顶层归属与 fail-closed 密码框校验；
/// 截图瞬间自动临时隐藏遮挡在前的本进程窗口（如说吧回答窗），避免自家浮窗被截入画面。
#[cfg(windows)]
pub(crate) fn capture_screen_data_url(
    target: &ScreenCaptureTarget,
) -> Result<Option<String>, String> {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, IsIconic, IsWindow,
        IsWindowVisible, WindowFromPoint,
    };
    if target.hwnd == 0 {
        return Ok(None);
    }
    let hwnd = HWND(target.hwnd as *mut _);
    let window_alive = unsafe { IsWindow(hwnd).as_bool() };
    let visible = window_alive && unsafe { IsWindowVisible(hwnd).as_bool() };
    let minimized = window_alive && unsafe { IsIconic(hwnd).as_bool() };
    let (live_pid, live_app_name) = if window_alive {
        resolve_window_pid_and_name(hwnd)
    } else {
        (0, String::new())
    };
    let fg = unsafe { GetForegroundWindow() };
    let foreground_is_target = fg == hwnd;
    let occluding = own_foreground_hwnd().filter(|&own| own != target.hwnd);
    let foreground_is_own = occluding.is_some();
    let top_external_matches_target = foreground_is_target
        || (foreground_is_own
            && top_external_window().is_some_and(|(top_hwnd, _)| top_hwnd == target.hwnd));
    let uia_verified_non_password = if window_alive
        && visible
        && !minimized
        && live_pid == target.pid
        && live_app_name.eq_ignore_ascii_case(&target.app_name)
        && !sensitive(&live_app_name)
        && (foreground_is_target || (foreground_is_own && top_external_matches_target))
    {
        verify_target_non_password(
            hwnd,
            live_pid,
            foreground_is_target,
            foreground_is_own && top_external_matches_target,
        )
    } else {
        false
    };
    let probe = ScreenSafetyProbe {
        window_alive,
        visible,
        minimized,
        live_pid,
        live_app_name,
        foreground_is_target,
        foreground_is_own,
        top_external_matches_target,
        uia_verified_non_password,
    };
    if evaluate_screen_capture_safety(target, &probe).is_err() {
        return Ok(None);
    }
    let fallback_cursor = target.cursor;
    let cursor = {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            let under = unsafe { WindowFromPoint(pt) };
            let over_target = !under.0.is_null()
                && (under == hwnd || unsafe { GetAncestor(under, GA_ROOT) } == hwnd);
            if over_target {
                Some(((pt.x, pt.y), true))
            } else {
                fallback_cursor.map(|p| (p, false))
            }
        } else {
            fallback_cursor.map(|p| (p, false))
        }
    };
    let captured = screen_capture::capture_window(target.hwnd, occluding, Some(1280))?;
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

pub(crate) const NATIVE_ENOUGH_CHARS: usize = 200;

#[derive(Clone, Debug, Default)]
pub(crate) struct NativeWindowContext {
    pub app_name: String,
    pub window_title: String,
    pub selected_text: String,
    pub focused_text: String,
    pub caret_context: String,
    pub visible_text: Vec<String>,
    pub document_text: Vec<String>,
}

impl NativeWindowContext {
    pub(crate) fn has_body_content(&self) -> bool {
        !self.selected_text.trim().is_empty()
            || !self.focused_text.trim().is_empty()
            || !self.caret_context.trim().is_empty()
            || self.visible_text.iter().any(|v| !v.trim().is_empty())
            || self.document_text.iter().any(|v| !v.trim().is_empty())
    }

    pub(crate) fn needs_ocr_supplement(&self) -> bool {
        // 对重复/子串字段去重后再统计字数，防止同一输入框内容在 focused/caret/document 中重复计数误跳过 OCR。
        let mut unique: Vec<String> = Vec::new();
        for raw in [
            self.selected_text.as_str(),
            self.focused_text.as_str(),
            self.caret_context.as_str(),
        ]
        .into_iter()
        .chain(self.visible_text.iter().map(String::as_str))
        .chain(self.document_text.iter().map(String::as_str))
        {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if unique.iter().any(|prev| prev.contains(trimmed)) {
                continue;
            }
            unique.retain(|prev| !trimmed.contains(prev.as_str()));
            unique.push(trimmed.to_owned());
        }
        let chars: usize = unique.iter().map(|s| s.chars().count()).sum();
        chars < NATIVE_ENOUGH_CHARS
    }

    pub(crate) fn dedupe_ocr_lines(&self, ocr_lines: &[String]) -> Vec<String> {
        let normalize_key = |value: &str| -> String {
            value
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        let native_pool: Vec<String> = [
            self.window_title.as_str(),
            self.selected_text.as_str(),
            self.focused_text.as_str(),
            self.caret_context.as_str(),
        ]
        .into_iter()
        .chain(self.visible_text.iter().map(String::as_str))
        .chain(self.document_text.iter().map(String::as_str))
        .flat_map(|text| text.lines())
        .map(normalize_key)
        .filter(|line| !line.is_empty())
        .collect();
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(ocr_lines.len());
        for line in ocr_lines {
            let key = normalize_key(line);
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            let key_chars = key.chars().count();
            let covered = native_pool.iter().any(|native| {
                native == &key || (key_chars >= 6 && native.contains(key.as_str()))
            });
            if !covered {
                out.push(line.clone());
            }
        }
        out
    }

    pub(crate) fn format_non_empty(&self, ocr_lines: &[String]) -> Option<String> {
        let mut lines = Vec::new();
        if !self.app_name.trim().is_empty() {
            lines.push(format!("应用：{}", self.app_name.trim()));
        }
        if !self.window_title.trim().is_empty() {
            lines.push(format!("窗口：{}", self.window_title.trim()));
        }
        let sel = self.selected_text.trim();
        if !sel.is_empty() {
            lines.push(format!("选中文本：{sel}"));
        }
        let focused = self.focused_text.trim();
        let show_focused = !focused.is_empty() && focused != sel;
        if show_focused {
            lines.push(format!("当前输入区域：{focused}"));
        }
        let caret = self.caret_context.trim();
        let show_caret = !caret.is_empty() && caret != sel && caret != focused;
        if show_caret {
            lines.push(format!("光标附近内容：{caret}"));
        }
        let mut visible = self.visible_text.clone();
        visible.extend(self.dedupe_ocr_lines(ocr_lines));
        if !visible.is_empty() {
            lines.push(format!("窗口可见文字：\n{}", visible.join("\n")));
        }
        let docs: Vec<&str> = self
            .document_text
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|d| !d.is_empty() && *d != sel && *d != focused && *d != caret)
            .collect();
        if !docs.is_empty() {
            lines.push(format!("文档内容：\n{}", docs.join("\n")));
        }
        // 仅当有真实正文或 OCR 结果时才视为有效上下文；不能因存在窗口标题就吞掉截图权限/OCR 报错。
        let has_content = self.has_body_content() || !visible.is_empty();
        has_content.then(|| lines.join("\n"))
    }
}

pub(crate) enum WindowOcrStage {
    Ready(Option<String>),
    DeferredPlugin {
        native: NativeWindowContext,
        image: image::DynamicImage,
    },
}

fn blocks_to_ocr_lines(blocks: Vec<crate::ocr::OcrTextBlock>) -> Vec<String> {
    let lines = ocr_layout::finalize_blocks(blocks);
    const OCR_TEXT_LIMIT: usize = 2_000;
    let limit = OCR_TEXT_LIMIT.min(blocked::DEFAULT_MAX_CHARS);
    let mut out = Vec::new();
    let mut used = 0usize;
    for block in lines {
        let next = block.text.encode_utf16().count() + usize::from(!out.is_empty());
        if used + next > limit {
            break;
        }
        out.push(block.text);
        used += next;
    }
    out
}

fn blocks_to_window_text(blocks: Vec<crate::ocr::OcrTextBlock>) -> Option<String> {
    let lines = blocks_to_ocr_lines(blocks);
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(windows)]
const WINDOWS_NATIVE_TEXT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(800);

#[cfg(windows)]
enum WindowsNativeRead {
    Captured {
        native: NativeWindowContext,
        source: String,
        diagnostics: Vec<String>,
    },
    Sensitive,
}

/// 统一执行 Windows 原生正文读取：优先经独立子进程 `context-probe.exe` 读取 IA2/UIA/Win32/Office/MSAA
/// 深度文本（解决 Electron/Chromium/微信/飞书等控件树读不到正文的问题），在探针缺失、超时或未读到正文时
/// 回退至进程内 UIA，并严格守住密码框 fail-closed 拦截。
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn read_windows_native_context(
    hwnd: isize,
    pid: u32,
    app_name: String,
    window_title: String,
    cursor: Option<(i32, i32)>,
    max_chars: usize,
    deadline: std::time::Instant,
    cancel: &std::sync::atomic::AtomicBool,
) -> WindowsNativeRead {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsHungAppWindow;

    let mut native = NativeWindowContext {
        app_name,
        window_title,
        ..Default::default()
    };
    let mut diagnostics = Vec::new();
    let mut source = String::new();

    if hwnd == 0 || cancel.load(Ordering::Acquire) {
        return WindowsNativeRead::Captured {
            native,
            source,
            diagnostics,
        };
    }
    if unsafe { IsHungAppWindow(HWND(hwnd as *mut _)).as_bool() } {
        diagnostics.push("目标窗口无响应，已跳过原生正文读取".into());
        return WindowsNativeRead::Captured {
            native,
            source,
            diagnostics,
        };
    }

    let mut need_uia_fallback = false;
    match probe::capture(hwnd, pid, cursor, max_chars, deadline, cancel) {
        probe::ProbeOutcome::Sensitive => return WindowsNativeRead::Sensitive,
        probe::ProbeOutcome::Captured(data) => {
            source = probe::source_label(&data.source).to_owned();
            native.selected_text = data.selected_text;
            native.focused_text = data.focused_text;
            native.caret_context = data.caret_context;
            native.visible_text = data.visible_text;
            native.document_text = data.document_text;
            diagnostics.extend(data.diagnostics);
        }
        probe::ProbeOutcome::Empty(data) => {
            diagnostics.extend(data.diagnostics);
            need_uia_fallback = true;
        }
        probe::ProbeOutcome::TimedOut => {
            diagnostics.push("原生文本探针超时，尝试 UIA 轻量回退".into());
            need_uia_fallback = true;
        }
        probe::ProbeOutcome::Unavailable(reason) => {
            diagnostics.push(reason);
            need_uia_fallback = true;
        }
    }

    if need_uia_fallback && !cancel.load(Ordering::Acquire) {
        match crate::delivery::focused_target_is_password(hwnd) {
            Ok(true) => return WindowsNativeRead::Sensitive,
            Ok(false) => {
                let (selected_text, focused_text, caret_context, document) =
                    crate::delivery::read_debug_uia_sections(hwnd);
                native.selected_text = selected_text;
                native.focused_text = focused_text;
                native.caret_context = caret_context;
                native.document_text = if document.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![document]
                };
                if native.has_body_content() {
                    source = "UIA".into();
                }
            }
            Err(err) => {
                diagnostics.push(format!("UIA 回退跳过：{err}"));
            }
        }
    }

    WindowsNativeRead::Captured {
        native,
        source,
        diagnostics,
    }
}

#[cfg(windows)]
fn truncate_to_budget(raw: &str, remaining: &mut usize) -> String {
    if *remaining == 0 {
        return String::new();
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let redacted = redact::redact_sensitive_text(trimmed);
    let count = redacted.chars().count();
    if count <= *remaining {
        *remaining -= count;
        redacted
    } else {
        let take = *remaining;
        *remaining = 0;
        redacted.chars().take(take).collect()
    }
}

/// 供 `NativeScreenContextProvider`（Windows TSF 输入法）调用的屏幕上下文采集入口：
/// - `use_ocr == false`：通过 `context-probe.exe`（IA2/UIA/Win32/Office/MSAA）+ UIA 回退采集原生结构化文本；
/// - `use_ocr == true`：截图并调用本地 PPOCR，将脱敏后的 OCR 行写入 `ocr_text`（供 `CapturedActiveAppContext::with_ocr` 合并去重）。
/// 两条路径均严格遵守 `blocked_apps`、内置敏感密码管理器名单、密码框 fail-closed 拦截与取消标记。
#[cfg(windows)]
pub(crate) fn capture_ime_context(
    target: sayit_sdk_host::ActivationTarget,
    blocked_apps: &[String],
    use_ocr: bool,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> sayit_sdk_host::CapturedActiveAppContext {
    use sayit_sdk_host::{CaptureStatus, CapturedActiveAppContext};
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsHungAppWindow, IsIconic, IsWindow, IsWindowVisible,
    };

    if cancel.load(Ordering::Acquire) {
        return CapturedActiveAppContext {
            status: CaptureStatus::TimedOut,
            ..Default::default()
        };
    }
    if target.window_handle == 0
        || target.process_id == 0
        || target.process_id == std::process::id()
    {
        return CapturedActiveAppContext {
            status: CaptureStatus::Empty,
            ..Default::default()
        };
    }
    let hwnd = HWND(target.window_handle as *mut _);
    if !unsafe { IsWindow(hwnd).as_bool() } {
        return CapturedActiveAppContext {
            status: CaptureStatus::Empty,
            ..Default::default()
        };
    }

    let (real_pid, process_name) = resolve_window_pid_and_name(hwnd);
    let effective_pid = if real_pid != 0 {
        real_pid
    } else {
        target.process_id
    };
    let friendly = crate::delivery::windows_process_friendly_name(effective_pid);
    let app_name = friendly
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            std::path::Path::new(&process_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| process_name.clone());

    if effective_pid == std::process::id() {
        return CapturedActiveAppContext {
            status: CaptureStatus::Empty,
            app_name,
            process_name,
            ..Default::default()
        };
    }

    let is_blocked_target = process_name.trim().is_empty()
        || sensitive(&process_name)
        || blocked::is_blocked_app_name(&process_name, blocked_apps)
        || (!app_name.trim().is_empty()
            && (sensitive(&app_name) || blocked::is_blocked_app_name(&app_name, blocked_apps)))
        || friendly
            .as_deref()
            .is_some_and(|f| sensitive(f) || blocked::is_blocked_app_name(f, blocked_apps));
    if is_blocked_target {
        return CapturedActiveAppContext {
            status: CaptureStatus::Blocked,
            app_name,
            process_name,
            window_title: None,
            ..Default::default()
        };
    }

    let raw_title = window_title_of(target.window_handle);
    let window_title = (!raw_title.trim().is_empty())
        .then(|| redact::redact_sensitive_text(raw_title.trim()));

    if unsafe { IsHungAppWindow(hwnd).as_bool() } {
        return CapturedActiveAppContext {
            status: CaptureStatus::Failed,
            app_name,
            process_name,
            window_title,
            ..Default::default()
        };
    }

    if !use_ocr {
        let deadline = std::time::Instant::now() + WINDOWS_NATIVE_TEXT_TIMEOUT;
        let native = match read_windows_native_context(
            target.window_handle,
            effective_pid,
            app_name.clone(),
            window_title.clone().unwrap_or_default(),
            target.cursor_position,
            blocked::DEFAULT_MAX_CHARS,
            deadline,
            cancel.as_ref(),
        ) {
            WindowsNativeRead::Sensitive => {
                return CapturedActiveAppContext {
                    status: CaptureStatus::Sensitive,
                    app_name,
                    process_name,
                    window_title: None,
                    ..Default::default()
                };
            }
            WindowsNativeRead::Captured { native, .. } => native,
        };
        if cancel.load(Ordering::Acquire) {
            return CapturedActiveAppContext {
                status: CaptureStatus::TimedOut,
                app_name,
                process_name,
                window_title,
                ..Default::default()
            };
        }
        let mut budget = blocked::DEFAULT_MAX_CHARS;
        let selected_text = {
            let s = truncate_to_budget(&native.selected_text, &mut budget);
            (!s.is_empty()).then_some(s)
        };
        let focused_text = {
            let s = truncate_to_budget(&native.focused_text, &mut budget);
            (!s.is_empty()).then_some(s)
        };
        let caret_context = {
            let s = truncate_to_budget(&native.caret_context, &mut budget);
            (!s.is_empty()).then_some(s)
        };
        let visible_text: Vec<String> = native
            .visible_text
            .iter()
            .filter_map(|line| {
                let s = truncate_to_budget(line, &mut budget);
                (!s.is_empty()).then_some(s)
            })
            .collect();
        let document_text: Vec<String> = native
            .document_text
            .iter()
            .filter_map(|line| {
                let s = truncate_to_budget(line, &mut budget);
                (!s.is_empty()).then_some(s)
            })
            .collect();
        let has_any = selected_text.is_some()
            || focused_text.is_some()
            || caret_context.is_some()
            || !visible_text.is_empty()
            || !document_text.is_empty()
            || !app_name.is_empty()
            || window_title.is_some();
        return CapturedActiveAppContext {
            status: if has_any {
                CaptureStatus::Captured
            } else {
                CaptureStatus::Empty
            },
            app_name,
            process_name,
            window_title,
            selected_text,
            focused_text,
            caret_context,
            visible_text,
            document_text,
            ocr_text: Vec::new(),
        };
    }

    // OCR 补全路径：先做 fail-closed 密码框核验，再检查窗口可见性与取消标记后截图识别。
    match crate::delivery::focused_target_is_password(target.window_handle) {
        Ok(true) => {
            return CapturedActiveAppContext {
                status: CaptureStatus::Sensitive,
                app_name,
                process_name,
                window_title: None,
                ..Default::default()
            };
        }
        Ok(false) => {}
        Err(_) => {
            return CapturedActiveAppContext {
                status: CaptureStatus::Failed,
                app_name,
                process_name,
                window_title,
                ..Default::default()
            };
        }
    }
    if cancel.load(Ordering::Acquire) {
        return CapturedActiveAppContext {
            status: CaptureStatus::TimedOut,
            app_name,
            process_name,
            window_title,
            ..Default::default()
        };
    }
    if !unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() } {
        return CapturedActiveAppContext {
            status: CaptureStatus::Empty,
            app_name,
            process_name,
            window_title,
            ..Default::default()
        };
    }
    let captured = match screen_capture::capture_window_with_policy(
        target.window_handle,
        None,
        None,
        true,
    ) {
        Ok(c) => c,
        Err(_) => {
            return CapturedActiveAppContext {
                status: CaptureStatus::Failed,
                app_name,
                process_name,
                window_title,
                ..Default::default()
            };
        }
    };
    if cancel.load(Ordering::Acquire) {
        return CapturedActiveAppContext {
            status: CaptureStatus::TimedOut,
            app_name,
            process_name,
            window_title,
            ..Default::default()
        };
    }
    let blocks = match crate::ocr::recognize(&captured.image) {
        Ok(b) => b,
        Err(_) => {
            return CapturedActiveAppContext {
                status: CaptureStatus::Failed,
                app_name,
                process_name,
                window_title,
                ..Default::default()
            };
        }
    };
    if cancel.load(Ordering::Acquire) {
        return CapturedActiveAppContext {
            status: CaptureStatus::TimedOut,
            app_name,
            process_name,
            window_title,
            ..Default::default()
        };
    }
    let mut budget = blocked::DEFAULT_MAX_CHARS;
    let ocr_text: Vec<String> = blocks_to_ocr_lines(blocks)
        .into_iter()
        .filter_map(|line| {
            let s = truncate_to_budget(&line, &mut budget);
            (!s.is_empty()).then_some(s)
        })
        .collect();
    CapturedActiveAppContext {
        status: if ocr_text.is_empty() {
            CaptureStatus::Empty
        } else {
            CaptureStatus::Captured
        },
        app_name,
        process_name,
        window_title,
        ocr_text,
        ..Default::default()
    }
}

#[cfg(windows)]
fn with_probe_cancel_flag<R>(
    cancel: &crate::cancellation::CancellationFlag,
    f: impl FnOnce(&std::sync::atomic::AtomicBool) -> R,
) -> R {
    use std::sync::atomic::{AtomicBool, Ordering};
    let probe_cancel = AtomicBool::new(cancel.load(Ordering::Acquire));
    if probe_cancel.load(Ordering::Acquire) {
        return f(&probe_cancel);
    }
    let done = AtomicBool::new(false);
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
    std::thread::scope(|scope| {
        let done_ref = &done;
        let probe_ref = &probe_cancel;
        scope.spawn(move || {
            let mt_handle = crate::engine::local_runtime_handle()
                .filter(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
            if let Some(handle) = mt_handle {
                handle.block_on(async {
                    tokio::select! {
                        biased;
                        _ = done_rx => {}
                        _ = cancel.cancelled() => probe_ref.store(true, Ordering::Release),
                    }
                });
            } else {
                while !done_ref.load(Ordering::Acquire) {
                    if cancel.load(Ordering::Acquire) {
                        probe_ref.store(true, Ordering::Release);
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            }
        });
        struct FinishGuard<'a> {
            done: &'a AtomicBool,
            tx: Option<tokio::sync::oneshot::Sender<()>>,
        }
        impl Drop for FinishGuard<'_> {
            fn drop(&mut self) {
                self.done.store(true, Ordering::Release);
                if let Some(tx) = self.tx.take() {
                    let _ = tx.send(());
                }
            }
        }
        let _guard = FinishGuard {
            done: &done,
            tx: Some(done_tx),
        };
        f(&probe_cancel)
    })
}

#[cfg(windows)]
pub(crate) fn capture_or_recognize_window(
    hwnd: isize,
    app: &str,
    defer_plugin: bool,
    valid: impl Fn() -> bool,
) -> Result<WindowOcrStage, &'static str> {
    let never = crate::cancellation::CancellationFlag::new(false);
    capture_or_recognize_window_cancellable(hwnd, app, defer_plugin, &never, valid)
}

#[cfg(windows)]
pub(crate) fn capture_or_recognize_window_cancellable(
    hwnd: isize,
    app: &str,
    defer_plugin: bool,
    cancel: &crate::cancellation::CancellationFlag,
    valid: impl Fn() -> bool,
) -> Result<WindowOcrStage, &'static str> {
    use std::sync::atomic::Ordering;
    if cancel.load(Ordering::Acquire) {
        return Ok(WindowOcrStage::Ready(None));
    }
    let Some(target) = screen_target_from_hwnd(hwnd, None) else {
        return Ok(WindowOcrStage::Ready(None));
    };
    if !target.app_name.eq_ignore_ascii_case(app) || cancel.load(Ordering::Acquire) || !valid() {
        return Ok(WindowOcrStage::Ready(None));
    }
    // 对齐正式版 active_app_context/windows.rs：优先通过 context-probe.exe（IA2/UIA）读取结构化正文，
    // 仅在探针不可用或未读到时回退进程内 UIA，且只在原生正文不足 200 字时截图并 OCR 补充。
    let window_title = window_title_of(hwnd);
    let deadline = std::time::Instant::now() + WINDOWS_NATIVE_TEXT_TIMEOUT;
    let native = match with_probe_cancel_flag(cancel, |probe_cancel| {
        read_windows_native_context(
            hwnd,
            target.pid,
            target.app_name.clone(),
            window_title,
            target.cursor,
            blocked::DEFAULT_MAX_CHARS,
            deadline,
            probe_cancel,
        )
    }) {
        WindowsNativeRead::Sensitive => return Ok(WindowOcrStage::Ready(None)),
        WindowsNativeRead::Captured { native, .. } => native,
    };
    if cancel.load(Ordering::Acquire) || !valid() {
        return Ok(WindowOcrStage::Ready(None));
    }
    if !native.needs_ocr_supplement() {
        return Ok(WindowOcrStage::Ready(
            native
                .format_non_empty(&[])
                .filter(|_| !cancel.load(Ordering::Acquire) && valid()),
        ));
    }
    let captured = match screen_capture::capture_window_with_policy(hwnd, None, None, true) {
        Ok(c) => c,
        Err(_) => {
            if let Some(fallback) = native
                .format_non_empty(&[])
                .filter(|_| !cancel.load(Ordering::Acquire) && valid())
            {
                return Ok(WindowOcrStage::Ready(Some(fallback)));
            }
            return Err("无法读取当前窗口，已跳过看屏识词");
        }
    };
    if cancel.load(Ordering::Acquire)
        || !valid()
        || screen_target_from_hwnd(hwnd, None).as_ref() != Some(&target)
    {
        return Ok(WindowOcrStage::Ready(None));
    }
    if defer_plugin {
        return Ok(WindowOcrStage::DeferredPlugin {
            native,
            image: captured.image,
        });
    }
    let ocr_lines = match crate::ocr::recognize(&captured.image) {
        Ok(blocks) => blocks_to_ocr_lines(blocks),
        Err(_) => {
            if let Some(fallback) = native
                .format_non_empty(&[])
                .filter(|_| !cancel.load(Ordering::Acquire) && valid())
            {
                return Ok(WindowOcrStage::Ready(Some(fallback)));
            }
            return Err("内置文字识别失败，请检查模型与服务中的屏幕文字");
        }
    };
    Ok(WindowOcrStage::Ready(
        native
            .format_non_empty(&ocr_lines)
            .filter(|_| !cancel.load(Ordering::Acquire) && valid()),
    ))
}

pub(crate) fn finalize_plugin_window_ocr(
    spec: &crate::engine::cloud::PluginOcrSpec,
    native: &NativeWindowContext,
    image: &image::DynamicImage,
    cancel: &crate::cancellation::CancellationFlag,
    mut on_notice: impl FnMut(String),
) -> Result<Option<String>, &'static str> {
    let blocks = match crate::engine::cloud::recognize_plugin_ocr(spec, image, cancel) {
        Ok(blocks) => blocks,
        Err(err) => {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return Ok(native.format_non_empty(&[]));
            }
            on_notice(format!("屏幕文字插件识别失败（{err}），已降级为内置文字识别"));
            match crate::ocr::recognize(image) {
                Ok(b) => b,
                Err(_) => {
                    if let Some(fallback) = native.format_non_empty(&[]) {
                        return Ok(Some(fallback));
                    }
                    return Err("内置文字识别失败，请检查模型与服务中的屏幕文字");
                }
            }
        }
    };
    let ocr_lines = blocks_to_ocr_lines(blocks);
    Ok(native.format_non_empty(&ocr_lines))
}

pub(crate) fn window_text(
    p: &Preferences,
    app: &str,
    read: impl FnOnce(usize) -> Option<String>,
) -> String {
    window_text_any(p, &[app], read)
}

pub(crate) fn window_text_any(
    p: &Preferences,
    app_candidates: &[&str],
    read: impl FnOnce(usize) -> Option<String>,
) -> String {
    if !p.wants_window_text()
        || app_candidates.is_empty()
        || app_candidates
            .iter()
            .any(|app| sensitive(app) || p.context_blocked(app))
    {
        return String::new();
    }
    let Some(raw) = read(blocked::DEFAULT_MAX_CHARS) else {
        return String::new();
    };
    // 超出预算时按字安全截断，绝不整段清零（对齐主分支 normalize::truncate_chars）。
    let text = if raw.chars().count() > blocked::DEFAULT_MAX_CHARS {
        raw.chars().take(blocked::DEFAULT_MAX_CHARS).collect()
    } else {
        raw
    };
    if p.allow_unredacted {
        text
    } else {
        redact::redact_sensitive_text(&text)
    }
}

#[cfg(windows)]
fn verify_screen_target_safe(target: &ScreenCaptureTarget) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindow, IsWindowVisible,
    };
    if target.hwnd == 0 {
        return false;
    }
    let hwnd = HWND(target.hwnd as *mut _);
    let window_alive = unsafe { IsWindow(hwnd).as_bool() };
    let visible = window_alive && unsafe { IsWindowVisible(hwnd).as_bool() };
    let minimized = window_alive && unsafe { IsIconic(hwnd).as_bool() };
    let (live_pid, live_app_name) = if window_alive {
        resolve_window_pid_and_name(hwnd)
    } else {
        (0, String::new())
    };
    let fg = unsafe { GetForegroundWindow() };
    let foreground_is_target = fg == hwnd;
    let occluding = own_foreground_hwnd().filter(|&own| own != target.hwnd);
    let foreground_is_own = occluding.is_some();
    let top_external_matches_target = foreground_is_target
        || (foreground_is_own
            && top_external_window().is_some_and(|(top_hwnd, _)| top_hwnd == target.hwnd));
    let uia_verified_non_password = if window_alive
        && visible
        && !minimized
        && live_pid == target.pid
        && live_app_name.eq_ignore_ascii_case(&target.app_name)
        && !sensitive(&live_app_name)
        && (foreground_is_target || (foreground_is_own && top_external_matches_target))
    {
        verify_target_non_password(
            hwnd,
            live_pid,
            foreground_is_target,
            foreground_is_own && top_external_matches_target,
        )
    } else {
        false
    };
    let probe = ScreenSafetyProbe {
        window_alive,
        visible,
        minimized,
        live_pid,
        live_app_name,
        foreground_is_target,
        foreground_is_own,
        top_external_matches_target,
        uia_verified_non_password,
    };
    evaluate_screen_capture_safety(target, &probe).is_ok()
}

/// 采集并脱敏目标窗口的文字上下文（用于非视觉智能助手问答或视觉瞬时失败回退，严格复用窗口身份/前台/密码框 fail-closed 门禁与在线授权边界）。
pub(crate) fn capture_ask_screen_text(
    p: &Preferences,
    service: &Service,
    target: &ScreenCaptureTarget,
    extra_candidates: &[&str],
) -> Option<String> {
    if !p.permits_ask_screen_text(service) || p.screen_target_blocked(target, extra_candidates) {
        return None;
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        if !verify_screen_target_safe(target) {
            return None;
        }
        let cancel = crate::cancellation::CancellationFlag::new(false);
        let cred_dir = crate::services::directory();
        let plugin_spec = p
            .selected_plugin_ocr_cancellable(cred_dir.as_deref(), &cancel)
            .ok()
            .flatten();
        let defer_plugin = plugin_spec.is_some();
        let raw = match capture_or_recognize_window_cancellable(
            target.hwnd,
            &target.app_name,
            defer_plugin,
            &cancel,
            || verify_screen_target_safe(target),
        ) {
            Ok(WindowOcrStage::Ready(Some(text))) => text,
            Ok(WindowOcrStage::DeferredPlugin { native, image }) => {
                let Some(spec) = plugin_spec.as_ref() else {
                    return None;
                };
                match finalize_plugin_window_ocr(spec, &native, &image, &cancel, |notice| {
                    crate::dlog!("[ask-screen-text] {notice}");
                }) {
                    Ok(Some(text)) => text,
                    _ => return None,
                }
            }
            _ => return None,
        };
        sanitize_ask_screen_text(p, &raw)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (p, service, target, extra_candidates);
        None
    }
}

pub(crate) fn sanitize_ask_screen_text(p: &Preferences, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let text: String = if trimmed.chars().count() > blocked::DEFAULT_MAX_CHARS {
        trimmed.chars().take(blocked::DEFAULT_MAX_CHARS).collect()
    } else {
        trimmed.to_owned()
    };
    let cleaned = if p.allow_unredacted {
        text
    } else {
        redact::redact_sensitive_text(&text)
    };
    (!cleaned.trim().is_empty()).then_some(cleaned)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ContextDebugCapture {
    pub app_name: String,
    pub pid: u32,
    pub window_title: String,
    pub status: String,
    pub capture_method: String,
    pub source: String,
    pub ocr_model: String,
    pub max_capture_side: u32,
    pub truncated: bool,
    pub capture_ms: u128,
    pub uia_ms: u128,
    pub model_init_ms: u128,
    pub ocr_ms: u128,
    pub total_ms: u128,
    pub screenshot_width: u32,
    pub screenshot_height: u32,
    pub selected_text: String,
    pub focused_text: String,
    pub caret_context: String,
    pub visible_text: String,
    pub document_text: String,
    pub formatted_context: String,
    pub diagnostics: Vec<String>,
    pub ocr_blocks: Vec<String>,
    pub ocr_box_items: Vec<(f32, f32, f32, f32, f32, String)>,
    pub preview_data_url: Option<String>,
    pub preview_aspect: f32,
    pub sensitive_blocked: bool,
}

fn format_debug_context(out: &ContextDebugCapture) -> String {
    let mut lines = Vec::new();
    if !out.app_name.is_empty() {
        lines.push(format!("应用：{}", out.app_name));
    }
    if !out.window_title.is_empty() {
        lines.push(format!("窗口：{}", out.window_title));
    }
    if !out.selected_text.is_empty() {
        lines.push(format!("选中文本：{}", out.selected_text));
    }
    if !out.focused_text.is_empty() {
        lines.push(format!("当前输入区域：{}", out.focused_text));
    }
    if !out.caret_context.is_empty() {
        lines.push(format!("光标附近：{}", out.caret_context));
    }
    if !out.visible_text.is_empty() {
        lines.push(format!("窗口可见文字：\n{}", out.visible_text));
    }
    if !out.document_text.is_empty() {
        lines.push(format!("文档内容：{}", out.document_text));
    }
    lines.join("\n")
}

static DEBUG_HOTKEY_TX: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<()>>> =
    std::sync::Mutex::new(None);

pub(crate) fn set_context_debug_hotkey_tx(tx: Option<tokio::sync::mpsc::UnboundedSender<()>>) {
    if let Ok(mut guard) = DEBUG_HOTKEY_TX.lock() {
        *guard = tx;
    }
}

pub(crate) fn is_context_debug_hotkey_active() -> bool {
    DEBUG_HOTKEY_TX
        .lock()
        .is_ok_and(|guard| guard.is_some())
}

pub(crate) fn try_trigger_context_debug_hotkey() -> bool {
    if let Ok(mut guard) = DEBUG_HOTKEY_TX.lock()
        && let Some(tx) = guard.as_ref()
    {
        if tx.send(()).is_ok() {
            return true;
        }
        *guard = None;
    }
    false
}

fn draw_ocr_boxes(rgba: &mut image::RgbaImage, blocks: &[crate::ocr::OcrTextBlock]) {
    let (w, h) = rgba.dimensions();
    if w < 4 || h < 4 {
        return;
    }
    let color = image::Rgba([37, 99, 235, 225]);
    let fill = image::Rgba([37, 99, 235, 28]);
    for block in blocks {
        let b = block.bounds.clamped();
        let x0 = ((b.left * w as f32).round() as u32).min(w - 1);
        let y0 = ((b.top * h as f32).round() as u32).min(h - 1);
        let x1 = ((b.right * w as f32).round() as u32).clamp(x0, w - 1);
        let y1 = ((b.bottom * h as f32).round() as u32).clamp(y0, h - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let border = x <= x0 + 1 || x + 1 >= x1 || y <= y0 + 1 || y + 1 >= y1;
                let dst = rgba.get_pixel_mut(x, y);
                let src = if border { color } else { fill };
                let a = src[3] as f32 / 255.0;
                for c in 0..3 {
                    dst[c] = (dst[c] as f32 * (1.0 - a) + src[c] as f32 * a).round() as u8;
                }
            }
        }
    }
}

#[cfg(windows)]
fn window_title_of(hwnd: isize) -> String {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(HWND(hwnd as *mut _), &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

#[cfg(windows)]
pub(crate) fn debug_capture_window(
    hwnd: isize,
    prefs: &Preferences,
    ocr_override: Option<&str>,
    max_side: u32,
) -> Result<ContextDebugCapture, String> {
    let started = std::time::Instant::now();
    let (pid, app_raw) =
        resolve_window_pid_and_name(windows::Win32::Foundation::HWND(hwnd as *mut _));
    let friendly = crate::delivery::windows_process_friendly_name(pid);
    let app_blocked = app_raw.trim().is_empty()
        || sensitive(&app_raw)
        || prefs.context_blocked(&app_raw)
        || friendly
            .as_deref()
            .is_some_and(|f| sensitive(f) || prefs.context_blocked(f));
    let app_name = if app_raw.trim().is_empty() {
        "未知软件".into()
    } else {
        app_raw
    };
    let window_title = window_title_of(hwnd);
    let mut out = ContextDebugCapture {
        app_name: app_name.clone(),
        pid,
        preview_aspect: 16.0 / 9.0,
        ..Default::default()
    };
    if app_blocked || crate::delivery::focused_target_is_password(hwnd).unwrap_or(true) {
        out.sensitive_blocked = true;
        out.status = if app_blocked {
            "blocked".into()
        } else {
            "sensitive".into()
        };
        out.source = "敏感保护已拦截".into();
        out.diagnostics.push("敏感应用、密码框或隐私黑名单拦截".into());
        out.total_ms = started.elapsed().as_millis();
        return Ok(out);
    }
    let clean = |raw: String| {
        if prefs.allow_unredacted || raw.is_empty() {
            raw
        } else {
            redact::redact_sensitive_text(&raw)
        }
    };
    out.window_title = clean(window_title);
    let uia_start = std::time::Instant::now();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let (native, native_source, native_diags) = match read_windows_native_context(
        hwnd,
        pid,
        app_name.clone(),
        out.window_title.clone(),
        None,
        blocked::DEFAULT_MAX_CHARS,
        std::time::Instant::now() + WINDOWS_NATIVE_TEXT_TIMEOUT,
        &cancel,
    ) {
        WindowsNativeRead::Sensitive => {
            out.sensitive_blocked = true;
            out.status = "sensitive".into();
            out.source = "敏感保护已拦截".into();
            out.diagnostics.push("原生探针检测到受保护密码控件".into());
            out.uia_ms = uia_start.elapsed().as_millis();
            out.total_ms = started.elapsed().as_millis();
            return Ok(out);
        }
        WindowsNativeRead::Captured {
            native,
            source,
            diagnostics,
        } => (native, source, diagnostics),
    };
    out.uia_ms = uia_start.elapsed().as_millis();
    out.selected_text = clean(native.selected_text.clone());
    out.focused_text = clean(native.focused_text.clone());
    out.caret_context = clean(native.caret_context.clone());
    let mut doc_parts = native.document_text.clone();
    if !native.visible_text.is_empty() {
        doc_parts.extend(native.visible_text.clone());
    }
    out.document_text = clean(doc_parts.join("\n"));

    let cap_start = std::time::Instant::now();
    let side = max_side.clamp(800, 4000);
    out.max_capture_side = side;
    out.capture_method = "ocr".into();
    let occluding = find_own_debug_window_hwnd(hwnd);
    let captured = screen_capture::capture_window(hwnd, occluding, Some(side))
        .map_err(|e| format!("窗口截图失败：{e}"))?;
    out.capture_ms = cap_start.elapsed().as_millis();
    out.screenshot_width = captured.image.width();
    out.screenshot_height = captured.image.height();
    let native_label = if native_source.is_empty() {
        "UIA"
    } else {
        native_source.as_str()
    };
    out.diagnostics.push(format!(
        "{native_label} 读取耗时 {} ms（选区 {} 字 / 焦点 {} 字 / 光标 {} 字 / 文档 {} 字）",
        out.uia_ms,
        out.selected_text.chars().count(),
        out.focused_text.chars().count(),
        out.caret_context.chars().count(),
        out.document_text.chars().count(),
    ));
    for diag in native_diags {
        out.diagnostics.push(format!("探针：{diag}"));
    }
    out.diagnostics.push(format!(
        "窗口截图 {}×{}（长边上限 {}）耗时 {} ms",
        out.screenshot_width, out.screenshot_height, side, out.capture_ms
    ));

    let ocr_start = std::time::Instant::now();
    let effective_ocr = ocr_override
        .map(str::trim)
        .unwrap_or(prefs.ocr_model.trim());
    let mut source_label = if native.has_body_content() {
        format!("{native_label} + ")
    } else {
        String::new()
    };
    let mut eff_prefs = prefs.clone();
    eff_prefs.ocr_model = effective_ocr.to_owned();
    let plugin_label = eff_prefs
        .ocr_plugins()
        .find(|c| c.id == effective_ocr)
        .map(|c| c.label)
        .unwrap_or_else(|| effective_ocr.to_owned());
    let cred_dir = crate::services::directory();
    let ocr_cancel = crate::cancellation::CancellationFlag::new(false);
    let is_builtin_override = effective_ocr.is_empty()
        || (cfg!(target_os = "macos")
            && matches!(effective_ocr, "system-ocr" | "system" | "builtin-apple-vision"));
    let mut used_model = crate::ocr::LABEL.to_owned();
    let (blocks, model_init_ms, ocr_ms) = if !is_builtin_override {
        match eff_prefs.selected_plugin_ocr_cancellable(cred_dir.as_deref(), &ocr_cancel) {
            Ok(Some(spec)) => {
                match crate::engine::cloud::recognize_plugin_ocr(&spec, &captured.image, &ocr_cancel)
                {
                    Ok(b) => {
                        source_label.push_str(&plugin_label);
                        used_model = plugin_label.clone();
                        (b, 0, ocr_start.elapsed().as_millis())
                    }
                    Err(err) => {
                        out.diagnostics.push(format!(
                            "插件 OCR「{plugin_label}」调用失败（{err}），已回退至 {}",
                            crate::ocr::LABEL
                        ));
                        source_label.push_str(crate::ocr::LABEL);
                        source_label.push_str("（插件失败已回退）");
                        crate::ocr::recognize_timed(&captured.image)
                            .map_err(|e| format!("文字识别失败：{e}"))?
                    }
                }
            }
            Ok(None) => {
                out.diagnostics.push(format!(
                    "插件 OCR「{plugin_label}」未启用或当前运行模式不可用，已回退至 {}",
                    crate::ocr::LABEL
                ));
                source_label.push_str(crate::ocr::LABEL);
                source_label.push_str("（插件失败已回退）");
                crate::ocr::recognize_timed(&captured.image)
                    .map_err(|e| format!("文字识别失败：{e}"))?
            }
            Err(err) => {
                out.diagnostics.push(format!(
                    "插件 OCR「{plugin_label}」准备失败（{err}），已回退至 {}",
                    crate::ocr::LABEL
                ));
                source_label.push_str(crate::ocr::LABEL);
                source_label.push_str("（插件失败已回退）");
                crate::ocr::recognize_timed(&captured.image)
                    .map_err(|e| format!("文字识别失败：{e}"))?
            }
        }
    } else {
        source_label.push_str(crate::ocr::LABEL);
        crate::ocr::recognize_timed(&captured.image).map_err(|e| format!("文字识别失败：{e}"))?
    };
    out.model_init_ms = model_init_ms;
    out.ocr_ms = ocr_ms;
    out.ocr_model = used_model;
    out.source = source_label;
    out.status = "captured".into();
    out.visible_text = clean(blocks_to_window_text(blocks.clone()).unwrap_or_default());
    out.diagnostics.push(format!(
        "OCR 引擎「{}」耗时 {} ms，识别 {} 块 / {} 字",
        out.source,
        out.ocr_ms,
        blocks.len(),
        out.visible_text.chars().count()
    ));
    out.formatted_context = format_debug_context(&out);
    out.truncated = out.formatted_context.encode_utf16().count() > blocked::DEFAULT_MAX_CHARS;
    out.ocr_box_items = blocks
        .iter()
        .map(|b| {
            let bounds = b.bounds.clamped();
            (
                bounds.left,
                bounds.top,
                bounds.right,
                bounds.bottom,
                b.confidence,
                clean(b.text.clone()),
            )
        })
        .collect();
    out.ocr_blocks = blocks
        .iter()
        .map(|b| {
            format!(
                "[{:.2},{:.2}→{:.2},{:.2}] ({:.0}%) {}",
                b.bounds.left,
                b.bounds.top,
                b.bounds.right,
                b.bounds.bottom,
                b.confidence * 100.0,
                clean(b.text.clone())
            )
        })
        .collect();

    let thumb = if captured.image.width().max(captured.image.height()) > 960 {
        captured
            .image
            .resize(960, 960, image::imageops::FilterType::Triangle)
    } else {
        captured.image.clone()
    };
    let mut rgba = thumb.to_rgba8();
    out.preview_aspect = (rgba.width() as f32 / rgba.height().max(1) as f32).clamp(0.5, 3.0);
    draw_ocr_boxes(&mut rgba, &blocks);
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    if image::DynamicImage::ImageRgba8(rgba)
        .write_with_encoder(encoder)
        .is_ok()
    {
        use base64::Engine;
        out.preview_data_url = Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png)
        ));
    }
    out.total_ms = started.elapsed().as_millis();
    Ok(out)
}

#[cfg(target_os = "macos")]
pub(crate) fn top_external_window() -> Option<(isize, Option<String>)> {
    let own = std::process::id();
    if let Ok(front) = crate::macos_native::frontmost_window()
        && front.process_id != own
        && front.window_id != 0
    {
        let name = if !front.app_name.trim().is_empty() {
            front.app_name
        } else {
            front.process_name
        };
        return Some((front.window_id as isize, (!name.is_empty()).then_some(name)));
    }
    if let Ok(top) = crate::macos_native::top_external_window()
        && top.process_id != own
        && top.window_id != 0
    {
        let name = if !top.app_name.trim().is_empty() {
            top.app_name
        } else {
            top.process_name
        };
        return Some((top.window_id as isize, (!name.is_empty()).then_some(name)));
    }
    let list = crate::macos_native::running_apps().ok()?;
    for w in list {
        if w.process_id != own && w.window_id != 0 {
            let name = if !w.app_name.trim().is_empty() {
                w.app_name
            } else {
                w.process_name
            };
            return Some((w.window_id as isize, (!name.is_empty()).then_some(name)));
        }
    }
    None
}

#[cfg(windows)]
fn find_own_debug_window_hwnd(target_hwnd: isize) -> Option<isize> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };
    struct State {
        self_pid: u32,
        target: isize,
        found: Option<isize>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut State) };
        let raw = hwnd.0 as isize;
        if raw == state.target || !unsafe { IsWindowVisible(hwnd).as_bool() } {
            return BOOL(1);
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != state.self_pid {
            return BOOL(1);
        }
        let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        // 独立调试窗为置顶常规窗（带 WS_EX_TOPMOST 且非 WS_EX_TOOLWINDOW 悬浮胶囊/球）。
        if (ex & WS_EX_TOPMOST.0) != 0 && (ex & WS_EX_TOOLWINDOW.0) == 0 {
            state.found = Some(raw);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut state = State {
        self_pid: std::process::id(),
        target: target_hwnd,
        found: None,
    };
    let _ = unsafe { EnumWindows(Some(cb), LPARAM(&raw mut state as isize)) };
    state.found.or_else(|| own_foreground_hwnd().filter(|&own| own != target_hwnd))
}

#[cfg(target_os = "macos")]
pub(crate) fn is_mac_window_sensitive(info: &crate::macos_native::MacWindowInfo) -> bool {
    let app = info.app_name.trim();
    let proc_name = info.process_name.trim();
    let bundle = info.bundle_id.as_deref().map(str::trim).unwrap_or("");
    if app.is_empty() && proc_name.is_empty() && bundle.is_empty() {
        return true;
    }
    (!app.is_empty() && blocked::is_blocked_app_name(app, &[]))
        || (!proc_name.is_empty() && blocked::is_blocked_app_name(proc_name, &[]))
        || (!bundle.is_empty() && is_blocked_app_bundle_id(bundle, &[]))
}

#[cfg(target_os = "macos")]
pub(crate) fn screen_target_from_hwnd(
    window_id_raw: isize,
    cursor: Option<(i32, i32)>,
) -> Option<ScreenCaptureTarget> {
    let wid = u32::try_from(window_id_raw).ok()?;
    if wid == 0 {
        return None;
    }
    let info = crate::macos_native::window_info(wid, 0).ok()?;
    if info.process_id == 0 || info.process_id == std::process::id() {
        return None;
    }
    if is_mac_window_sensitive(&info) {
        return None;
    }
    let app_name = if !info.app_name.trim().is_empty() {
        info.app_name.clone()
    } else {
        info.process_name.clone()
    };
    let mut app_candidates = Vec::new();
    for raw in [&info.app_name, &info.process_name]
        .into_iter()
        .map(String::as_str)
        .chain(info.bundle_id.as_deref())
    {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !app_candidates
                .iter()
                .any(|x: &String| x.eq_ignore_ascii_case(trimmed))
        {
            app_candidates.push(trimmed.to_owned());
        }
    }
    Some(ScreenCaptureTarget {
        hwnd: wid as isize,
        pid: info.process_id,
        app_name,
        app_candidates,
        cursor,
    })
}

#[cfg(target_os = "macos")]
pub(crate) fn capture_screen_target() -> Option<ScreenCaptureTarget> {
    let cursor = crate::macos_native::input_state()
        .map(|st| (st.x.round() as i32, st.y.round() as i32));
    if let Ok(front) = crate::macos_native::frontmost_window()
        && front.process_id != std::process::id()
        && front.window_id != 0
        && let Some(t) = screen_target_from_hwnd(front.window_id as isize, cursor)
    {
        return Some(t);
    }
    top_external_window().and_then(|(wid, _)| screen_target_from_hwnd(wid, cursor))
}

#[cfg(target_os = "macos")]
fn verify_screen_target_safe(target: &ScreenCaptureTarget) -> bool {
    let Ok(wid) = u32::try_from(target.hwnd) else {
        return false;
    };
    if wid == 0 || target.pid == 0 {
        return false;
    }
    let Ok(info) = crate::macos_native::window_info(wid, target.pid) else {
        return false;
    };
    let live_name = if !info.app_name.trim().is_empty() {
        &info.app_name
    } else {
        &info.process_name
    };
    if info.process_id != target.pid
        || !live_name.eq_ignore_ascii_case(&target.app_name)
        || is_mac_window_sensitive(&info)
    {
        return false;
    }
    let front_matches = match crate::macos_native::frontmost_window() {
        Ok(front) => front.process_id == target.pid && (front.window_id == 0 || front.window_id == wid),
        Err(_) => top_external_window().is_some_and(|(top_wid, _)| top_wid == wid as isize),
    };
    if !front_matches {
        return false;
    }
    !crate::macos_native::focused_input_is_secure(info.process_id).unwrap_or(true)
}

#[cfg(target_os = "macos")]
pub(crate) fn capture_screen_data_url(
    target: &ScreenCaptureTarget,
) -> Result<Option<String>, String> {
    let Ok(wid) = u32::try_from(target.hwnd) else {
        return Ok(None);
    };
    if wid == 0 || target.pid == 0 {
        return Ok(None);
    }
    let Ok(info) = crate::macos_native::window_info(wid, target.pid) else {
        return Ok(None);
    };
    let live_name = if !info.app_name.trim().is_empty() {
        &info.app_name
    } else {
        &info.process_name
    };
    if info.process_id != target.pid
        || !live_name.eq_ignore_ascii_case(&target.app_name)
        || is_mac_window_sensitive(&info)
    {
        return Ok(None);
    }
    // 校验目标窗口仍为当前前台或本应用悬浮窗下方首个外部窗口，切窗后禁止静默截取旧后台窗口。
    let front_matches = match crate::macos_native::frontmost_window() {
        Ok(front) => front.process_id == target.pid && (front.window_id == 0 || front.window_id == wid),
        Err(_) => top_external_window().is_some_and(|(top_wid, _)| top_wid == wid as isize),
    };
    if !front_matches {
        return Ok(None);
    }
    if crate::macos_native::focused_input_is_secure(info.process_id).unwrap_or(true) {
        return Ok(None);
    }
    let cap = crate::macos_native::capture_window(wid, 1280)?;
    let img = image::load_from_memory(&cap.png)
        .map_err(|e| format!("解码 macOS 窗口截图失败：{e}"))?;
    let mut rgba = img.into_rgba8();
    if let Some(bounds) = crate::macos_native::window_bounds(wid) {
        let live_cursor = crate::macos_native::input_state().and_then(|st| {
            let over_target = !crate::macos_native::point_over_own_window(st.x, st.y)
                && st.x >= bounds.x
                && st.x <= bounds.x + bounds.width
                && st.y >= bounds.y
                && st.y <= bounds.y + bounds.height;
            over_target.then_some((st.x, st.y))
        });
        let cursor_pt = live_cursor.or_else(|| target.cursor.map(|(x, y)| (x as f64, y as f64)));
        if let Some(pt) = cursor_pt
            && let Some((img_x, img_y)) = cursor_overlay::map_cursor_to_image(
                pt,
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                rgba.width(),
                rgba.height(),
            )
        {
            cursor_overlay::draw_cursor_highlight_backdrop(&mut rgba, img_x, img_y);
            cursor_overlay::draw_arrow_cursor(&mut rgba, img_x, img_y);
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

#[cfg(target_os = "macos")]
pub(crate) fn capture_or_recognize_window(
    window_id_raw: isize,
    app: &str,
    defer_plugin: bool,
    valid: impl Fn() -> bool,
) -> Result<WindowOcrStage, &'static str> {
    let never = crate::cancellation::CancellationFlag::new(false);
    capture_or_recognize_window_cancellable(window_id_raw, app, defer_plugin, &never, valid)
}

#[cfg(target_os = "macos")]
pub(crate) fn capture_or_recognize_window_cancellable(
    window_id_raw: isize,
    app: &str,
    defer_plugin: bool,
    cancel: &crate::cancellation::CancellationFlag,
    valid: impl Fn() -> bool,
) -> Result<WindowOcrStage, &'static str> {
    use std::sync::atomic::Ordering;
    if cancel.load(Ordering::Acquire) {
        return Ok(WindowOcrStage::Ready(None));
    }
    let Some(target) = screen_target_from_hwnd(window_id_raw, None) else {
        return Ok(WindowOcrStage::Ready(None));
    };
    if !target.app_name.eq_ignore_ascii_case(app) || cancel.load(Ordering::Acquire) || !valid() {
        return Ok(WindowOcrStage::Ready(None));
    }
    let Ok(wid) = u32::try_from(window_id_raw) else {
        return Ok(WindowOcrStage::Ready(None));
    };
    let window_title = crate::macos_native::window_info(wid, target.pid)
        .ok()
        .and_then(|i| i.window_title)
        .unwrap_or_default();
    let mut native = NativeWindowContext {
        app_name: target.app_name.clone(),
        window_title,
        ..Default::default()
    };
    if let Ok(ax) =
        crate::macos_native::accessibility_context(target.pid, blocked::DEFAULT_MAX_CHARS, true)
    {
        if ax.secure {
            return Ok(WindowOcrStage::Ready(None));
        }
        native.selected_text = ax.selected_text.unwrap_or_default();
        native.focused_text = ax.focused_text.unwrap_or_default();
        native.caret_context = ax.caret_context.unwrap_or_default();
        native.visible_text = ax.visible_text;
    }
    if cancel.load(Ordering::Acquire) || !valid() {
        return Ok(WindowOcrStage::Ready(None));
    }
    if !native.needs_ocr_supplement() {
        return Ok(WindowOcrStage::Ready(
            native
                .format_non_empty(&[])
                .filter(|_| !cancel.load(Ordering::Acquire) && valid()),
        ));
    }
    let cap = match crate::macos_native::capture_window(wid, model::DEFAULT_MAX_CAPTURE_SIDE) {
        Ok(c) => c,
        Err(_) => {
            if let Some(fallback) = native
                .format_non_empty(&[])
                .filter(|_| !cancel.load(Ordering::Acquire) && valid())
            {
                return Ok(WindowOcrStage::Ready(Some(fallback)));
            }
            return Err("无法读取当前窗口，已跳过看屏识词");
        }
    };
    if cancel.load(Ordering::Acquire)
        || !valid()
        || screen_target_from_hwnd(window_id_raw, None).as_ref() != Some(&target)
    {
        return Ok(WindowOcrStage::Ready(None));
    }
    if defer_plugin {
        let img = image::load_from_memory(&cap.png)
            .map_err(|_| "解码窗口截图失败，已跳过看屏识词")?;
        return Ok(WindowOcrStage::DeferredPlugin { native, image: img });
    }
    let ocr_lines = match crate::ocr::recognize_png(&cap.png) {
        Ok(blocks) => blocks_to_ocr_lines(blocks),
        Err(_) => {
            if let Some(fallback) = native
                .format_non_empty(&[])
                .filter(|_| !cancel.load(Ordering::Acquire) && valid())
            {
                return Ok(WindowOcrStage::Ready(Some(fallback)));
            }
            return Err("Apple Vision 识别失败，请检查屏幕录制权限");
        }
    };
    Ok(WindowOcrStage::Ready(
        native
            .format_non_empty(&ocr_lines)
            .filter(|_| !cancel.load(Ordering::Acquire) && valid()),
    ))
}

#[cfg(target_os = "macos")]
pub(crate) fn debug_capture_window(
    window_id_raw: isize,
    prefs: &Preferences,
    ocr_override: Option<&str>,
    max_side: u32,
) -> Result<ContextDebugCapture, String> {
    let started = std::time::Instant::now();
    let wid = u32::try_from(window_id_raw).map_err(|_| "无效窗口 ID")?;
    let info = crate::macos_native::window_info(wid, 0)?;
    let app_name = if !info.app_name.trim().is_empty() {
        info.app_name.clone()
    } else if !info.process_name.trim().is_empty() {
        info.process_name.clone()
    } else {
        "未知软件".into()
    };
    let mut out = ContextDebugCapture {
        app_name: app_name.clone(),
        pid: info.process_id,
        preview_aspect: 16.0 / 9.0,
        ..Default::default()
    };
    let app_blocked = is_mac_window_sensitive(&info)
        || prefs.context_blocked(&app_name)
        || (!info.process_name.trim().is_empty() && prefs.context_blocked(&info.process_name))
        || info
            .bundle_id
            .as_deref()
            .is_some_and(|b| !b.trim().is_empty() && prefs.context_blocked(b));
    if app_blocked
        || crate::macos_native::focused_input_is_secure(info.process_id).unwrap_or(true)
    {
        out.sensitive_blocked = true;
        out.status = if app_blocked {
            "blocked".into()
        } else {
            "sensitive".into()
        };
        out.source = "敏感保护已拦截".into();
        out.diagnostics.push("敏感应用、密码框或隐私黑名单拦截".into());
        out.total_ms = started.elapsed().as_millis();
        return Ok(out);
    }
    let clean = |raw: String| {
        if prefs.allow_unredacted || raw.is_empty() {
            raw
        } else {
            redact::redact_sensitive_text(&raw)
        }
    };
    out.window_title = clean(info.window_title.unwrap_or_default());
    let ax_start = std::time::Instant::now();
    if let Ok(ax) = crate::macos_native::accessibility_context(info.process_id, 1200, true) {
        if ax.secure {
            out.sensitive_blocked = true;
            out.status = "sensitive".into();
            out.source = "敏感保护已拦截".into();
            out.diagnostics.push("密码框保护已拦截".into());
            out.uia_ms = ax_start.elapsed().as_millis();
            out.total_ms = started.elapsed().as_millis();
            return Ok(out);
        }
        out.selected_text = clean(ax.selected_text.unwrap_or_default());
        out.focused_text = clean(ax.focused_text.unwrap_or_default());
        out.caret_context = clean(ax.caret_context.unwrap_or_default());
        out.document_text = clean(ax.visible_text.join("\n"));
    }
    out.uia_ms = ax_start.elapsed().as_millis();

    let cap_start = std::time::Instant::now();
    let side = max_side.clamp(800, 4000);
    out.max_capture_side = side;
    out.capture_method = "ocr".into();
    let cap = crate::macos_native::capture_window(wid, side)
        .map_err(|e| format!("窗口截图失败：{e}"))?;
    let image = image::load_from_memory(&cap.png)
        .map_err(|e| format!("解码窗口截图失败：{e}"))?;
    out.capture_ms = cap_start.elapsed().as_millis();
    out.screenshot_width = image.width();
    out.screenshot_height = image.height();
    out.diagnostics.push(format!(
        "AX 读取耗时 {} ms（选区 {} 字 / 焦点 {} 字 / 光标 {} 字 / 文档 {} 字）",
        out.uia_ms,
        out.selected_text.chars().count(),
        out.focused_text.chars().count(),
        out.caret_context.chars().count(),
        out.document_text.chars().count(),
    ));
    out.diagnostics.push(format!(
        "窗口截图 {}×{}（长边上限 {}）耗时 {} ms",
        out.screenshot_width, out.screenshot_height, side, out.capture_ms
    ));

    let ocr_start = std::time::Instant::now();
    let effective_ocr = ocr_override
        .map(str::trim)
        .unwrap_or(prefs.ocr_model.trim());
    let mut source_label = if !out.focused_text.is_empty() || !out.selected_text.is_empty() {
        "AX + ".to_owned()
    } else {
        String::new()
    };
    let mut eff_prefs = prefs.clone();
    eff_prefs.ocr_model = effective_ocr.to_owned();
    let plugin_label = eff_prefs
        .ocr_plugins()
        .find(|c| c.id == effective_ocr)
        .map(|c| c.label)
        .unwrap_or_else(|| effective_ocr.to_owned());
    let cred_dir = crate::services::directory();
    let ocr_cancel = crate::cancellation::CancellationFlag::new(false);
    let is_builtin_override = effective_ocr.is_empty()
        || (cfg!(target_os = "macos")
            && matches!(effective_ocr, "system-ocr" | "system" | "builtin-apple-vision"));
    let mut used_model = crate::ocr::LABEL.to_owned();
    let (blocks, model_init_ms, ocr_ms) = if !is_builtin_override {
        match eff_prefs.selected_plugin_ocr_cancellable(cred_dir.as_deref(), &ocr_cancel) {
            Ok(Some(spec)) => {
                match crate::engine::cloud::recognize_plugin_ocr(&spec, &image, &ocr_cancel) {
                    Ok(b) => {
                        source_label.push_str(&plugin_label);
                        used_model = plugin_label.clone();
                        (b, 0, ocr_start.elapsed().as_millis())
                    }
                    Err(err) => {
                        out.diagnostics.push(format!(
                            "插件 OCR「{plugin_label}」调用失败（{err}），已回退至 {}",
                            crate::ocr::LABEL
                        ));
                        source_label.push_str(crate::ocr::LABEL);
                        source_label.push_str("（插件失败已回退）");
                        crate::ocr::recognize_png_timed(&cap.png)
                            .map_err(|e| format!("文字识别失败：{e}"))?
                    }
                }
            }
            Ok(None) => {
                out.diagnostics.push(format!(
                    "插件 OCR「{plugin_label}」未启用或当前运行模式不可用，已回退至 {}",
                    crate::ocr::LABEL
                ));
                source_label.push_str(crate::ocr::LABEL);
                source_label.push_str("（插件失败已回退）");
                crate::ocr::recognize_png_timed(&cap.png)
                    .map_err(|e| format!("文字识别失败：{e}"))?
            }
            Err(err) => {
                out.diagnostics.push(format!(
                    "插件 OCR「{plugin_label}」准备失败（{err}），已回退至 {}",
                    crate::ocr::LABEL
                ));
                source_label.push_str(crate::ocr::LABEL);
                source_label.push_str("（插件失败已回退）");
                crate::ocr::recognize_png_timed(&cap.png)
                    .map_err(|e| format!("文字识别失败：{e}"))?
            }
        }
    } else {
        source_label.push_str(crate::ocr::LABEL);
        crate::ocr::recognize_png_timed(&cap.png).map_err(|e| format!("文字识别失败：{e}"))?
    };
    out.model_init_ms = model_init_ms;
    out.ocr_ms = ocr_ms;
    out.ocr_model = used_model;
    out.source = source_label;
    out.status = "captured".into();
    out.visible_text = clean(blocks_to_window_text(blocks.clone()).unwrap_or_default());
    out.diagnostics.push(format!(
        "OCR 引擎「{}」耗时 {} ms，识别 {} 块 / {} 字",
        out.source,
        out.ocr_ms,
        blocks.len(),
        out.visible_text.chars().count()
    ));
    out.formatted_context = format_debug_context(&out);
    out.truncated = out.formatted_context.encode_utf16().count() > blocked::DEFAULT_MAX_CHARS;
    out.ocr_box_items = blocks
        .iter()
        .map(|b| {
            let bounds = b.bounds.clamped();
            (
                bounds.left,
                bounds.top,
                bounds.right,
                bounds.bottom,
                b.confidence,
                clean(b.text.clone()),
            )
        })
        .collect();
    out.ocr_blocks = blocks
        .iter()
        .map(|b| {
            format!(
                "[{:.2},{:.2}→{:.2},{:.2}] ({:.0}%) {}",
                b.bounds.left,
                b.bounds.top,
                b.bounds.right,
                b.bounds.bottom,
                b.confidence * 100.0,
                clean(b.text.clone())
            )
        })
        .collect();

    let thumb = if image.width().max(image.height()) > 960 {
        image.resize(960, 960, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut rgba = thumb.to_rgba8();
    out.preview_aspect = (rgba.width() as f32 / rgba.height().max(1) as f32).clamp(0.5, 3.0);
    draw_ocr_boxes(&mut rgba, &blocks);
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut png,
        image::codecs::png::CompressionType::Fast,
        image::codecs::png::FilterType::Adaptive,
    );
    if image::DynamicImage::ImageRgba8(rgba)
        .write_with_encoder(encoder)
        .is_ok()
    {
        use base64::Engine;
        out.preview_data_url = Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png)
        ));
    }
    out.total_ms = started.elapsed().as_millis();
    Ok(out)
}

#[cfg(windows)]
pub(crate) fn pointer_crop_ocr_windows(hwnd: isize, cx: i32, cy: i32) -> Option<String> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut rect = RECT::default();
    unsafe { GetWindowRect(HWND(hwnd as *mut _), &mut rect) }.ok()?;
    let win_w = (rect.right - rect.left).max(1);
    let win_h = (rect.bottom - rect.top).max(1);
    if cx < rect.left || cx > rect.right || cy < rect.top || cy > rect.bottom {
        return None;
    }
    let captured = screen_capture::capture_window_with_policy(hwnd, None, Some(1280), true).ok()?;
    let img = captured.image;
    let img_w = img.width().max(1);
    let img_h = img.height().max(1);
    let px = (((cx - rect.left) as f32 / win_w as f32) * img_w as f32).round() as u32;
    let py = (((cy - rect.top) as f32 / win_h as f32) * img_h as f32).round() as u32;
    let crop_w = 360u32.min(img_w);
    let crop_h = 120u32.min(img_h);
    let x0 = px.saturating_sub(crop_w / 2).min(img_w.saturating_sub(crop_w));
    let y0 = py.saturating_sub(crop_h / 2).min(img_h.saturating_sub(crop_h));
    let cropped = img.crop_imm(x0, y0, crop_w, crop_h);
    let blocks = crate::ocr::recognize(&cropped).ok()?;
    let joined = blocks_to_window_text(blocks).unwrap_or_default();
    let trimmed = joined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(any(windows, target_os = "macos"))]
fn thumbnail_hash(img: &image::DynamicImage) -> u64 {
    let tiny = img
        .resize_exact(16, 16, image::imageops::FilterType::Nearest)
        .to_luma8();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in tiny.as_raw() {
        // 量化到 4-bit 减少渲染微抖动误报，同时灵敏捕获滚动与内容切换。
        hash ^= u64::from(b >> 4);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

#[cfg(windows)]
pub(crate) fn window_thumbnail_hash_windows(hwnd: isize) -> Option<u64> {
    let captured = screen_capture::capture_window_with_policy(hwnd, None, Some(320), true).ok()?;
    Some(thumbnail_hash(&captured.image))
}

#[cfg(windows)]
pub(crate) fn quick_window_ocr_windows(hwnd: isize) -> Option<String> {
    let captured = screen_capture::capture_window_with_policy(hwnd, None, Some(1280), true).ok()?;
    let blocks = crate::ocr::recognize(&captured.image).ok()?;
    let joined = blocks_to_window_text(blocks).unwrap_or_default();
    let trimmed = joined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(target_os = "macos")]
pub(crate) fn pointer_crop_ocr_macos(wid: u32, cx: f64, cy: f64) -> Option<String> {
    if wid == 0 {
        return None;
    }
    let info = crate::macos_native::frontmost_window().ok()?;
    if info.window_id != wid {
        return None;
    }
    let bounds = crate::macos_native::window_bounds(wid)?;
    if bounds.width <= 1.0
        || bounds.height <= 1.0
        || cx < bounds.x
        || cx > bounds.x + bounds.width
        || cy < bounds.y
        || cy > bounds.y + bounds.height
    {
        return None;
    }
    const REGION_W: f64 = 360.0;
    const REGION_H: f64 = 120.0;
    let region_w = REGION_W.min(bounds.width);
    let region_h = REGION_H.min(bounds.height);
    if region_w < 2.0 || region_h < 2.0 {
        return None;
    }
    let left = (cx - region_w / 2.0)
        .clamp(bounds.x, (bounds.x + bounds.width - region_w).max(bounds.x));
    let top = (cy - region_h / 2.0)
        .clamp(bounds.y, (bounds.y + bounds.height - region_h).max(bounds.y));
    let region =
        crate::macos_native::capture_window_region(wid, left, top, region_w, region_h).ok()?;
    let blocks = crate::ocr::recognize_png(&region.png).ok()?;
    let joined = blocks_to_window_text(blocks).unwrap_or_default();
    let trimmed = joined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(target_os = "macos")]
pub(crate) fn window_thumbnail_hash_macos(wid: u32) -> Option<u64> {
    if wid == 0 {
        return None;
    }
    let cap = crate::macos_native::capture_window(wid, 320).ok()?;
    let img = image::load_from_memory(&cap.png).ok()?;
    Some(thumbnail_hash(&img))
}

#[cfg(target_os = "macos")]
pub(crate) fn quick_window_ocr_macos(wid: u32) -> Option<String> {
    if wid == 0 {
        return None;
    }
    let cap = crate::macos_native::capture_window(wid, 1280).ok()?;
    let blocks = crate::ocr::recognize_png(&cap.png).ok()?;
    let joined = blocks_to_window_text(blocks).unwrap_or_default();
    let trimmed = joined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_window_consent_may_read_non_blocked_apps() {
        let mut p = Preferences {
            polish: true,
            read_context: Permission::Local,
            ..Default::default()
        };
        assert!(p.wants_window_text());
        assert!(!p.permits_window_ocr("Editor.exe"));
        p.read_context = Permission::WindowLocal;
        p.extend_context_blocks([r"C:\example\Editor.exe", "EDITOR", ""].into_iter());
        assert_eq!(p.context_blocked_apps, ["editor"]);
        assert!(!p.permits_window_ocr("Editor.exe"));
        assert!(window_text(&p, "Editor.exe", |_| panic!("禁止访问")).is_empty());
        assert!(p.permits_window_ocr("NewEditor.exe"));
        assert!(!p.permits_window_ocr("1Password.exe"));
        let restored: Preferences =
            serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert!(restored.context_blocked("editor"));
        assert!(restored.permits_window_ocr("NewEditor.exe"));
    }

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
        assert!(restored.context_enabled());
        p.polish_templates.active = 1;
        assert!(!p.wants_window_text());
        p.polish_templates.active = 0;
        p.change_models(|p| p.services[0].endpoint = "https://changed.invalid".into());
        assert!(!p.context_enabled() && !render(&p).contains("窗口示例"));
    }

    #[test]
    fn screen_vision_auth_is_scoped_and_capture_safety_fails_closed() {
        use crate::application::CustomProvider;
        let ds_flash = Service {
            id: "provider:llm-deepseek:deepseek-flash".into(),
            provider_id: Some("llm-deepseek".into()),
            model: "deepseek-flash".into(),
            endpoint: "https://api.deepseek.com/v1/chat/completions".into(),
            ..Default::default()
        };
        let bailian_vl = Service {
            id: "provider:bailian:qwen4-max".into(),
            provider_id: Some("bailian".into()),
            model: "qwen4-max".into(),
            endpoint: "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions".into(),
            ..Default::default()
        };
        let mut p = Preferences {
            execution: ExecutionMode::Cloud,
            services: vec![ds_flash.clone(), bailian_vl.clone()],
            ..Default::default()
        };
        p.selection
            .routes
            .insert(crate::engine::Task::Ask.usage().into(), ds_flash.id.clone());

        // 1. 默认勾选（与主分支对齐），但未经当前服务指纹授权或全局已确认前不得放行云端截图。
        assert!(p.assistant.screen_vision_enabled);
        p.assistant.screen_vision_notice_dismissed = true;
        assert!(!p.screen_vision_authorized(&ds_flash));

        // 2. 授予当前服务作用域授权后放行；通过 change_models 确认切换新模型（仅会话授权）时保留新授予的会话授权；
        // 未授权切换新模型则收敛 screen_vision_enabled 为 false，防止切回旧记住模型时静默开启。
        p.grant_vision_consent(&ds_flash, true);
        assert!(p.screen_vision_authorized(&ds_flash));
        p.change_models(|p| {
            p.selection
                .routes
                .insert(crate::engine::Task::Ask.usage().into(), bailian_vl.id.clone());
            p.grant_vision_consent(&bailian_vl, false);
            p.assistant.screen_vision_enabled = true;
        });
        assert!(p.screen_vision_authorized(&bailian_vl));

        // 切回 ds_flash 而不重新授权：会话授权被清除，但 ds_flash 仍在持久化作用域中；切到无权限新状态再收敛。
        p.revoke_vision_consent_for_account(&bailian_vl.account());
        assert!(!p.screen_vision_authorized(&bailian_vl));
        assert!(!p.assistant.screen_vision_enabled, "撤销后须收敛 screen_vision_enabled 避免双源漂移");
        p.change_models(|p| {
            p.selection
                .routes
                .insert(crate::engine::Task::Ask.usage().into(), ds_flash.id.clone());
        });
        assert!(!p.screen_vision_authorized(&ds_flash), "切回曾记住的模型不得在关闭状态下静默开启看屏");

        // 3. 授权百炼并勾选“仅此模型不再提醒”后，变更业务空间或更换账号凭据，旧授权立即失效。
        p.change_models(|p| {
            p.selection
                .routes
                .insert(crate::engine::Task::Ask.usage().into(), bailian_vl.id.clone());
            p.grant_vision_consent(&bailian_vl, true);
            p.assistant.screen_vision_enabled = true;
        });
        assert!(p.screen_vision_authorized(&bailian_vl));
        p.provider_config
            .entry("bailian".into())
            .or_default()
            .insert("workspaceId".into(), serde_json::json!("ws-2"));
        assert!(!p.screen_vision_authorized(&bailian_vl));
        p.grant_vision_consent(&bailian_vl, true);
        assert!(p.screen_vision_authorized(&bailian_vl));
        p.revoke_vision_consent_for_account(&bailian_vl.account());
        assert!(!p.screen_vision_authorized(&bailian_vl));

        // 4. 用户显式关闭看屏开关后，即使仍有已记住作用域也不得授权。
        p.grant_vision_consent(&bailian_vl, true);
        p.assistant.screen_vision_enabled = false;
        assert!(!p.screen_vision_authorized(&bailian_vl));

        // 5. ACP Agent 未声明 supports_image 时不可授权；命令变更后旧授权失效。
        let acp_svc = Service {
            id: "provider:acp-codex:gpt-5".into(),
            provider_id: Some("acp-codex".into()),
            model: "gpt-5".into(),
            endpoint: "acp:codex".into(),
            ..Default::default()
        };
        p.custom_providers.push(CustomProvider {
            id: "acp-codex".into(),
            kind: "acp:codex".into(),
            display_name: "Codex".into(),
            endpoint: String::new(),
            keep_loaded: false,
            command: "codex-a".into(),
            args: vec![],
            acp: Some(crate::application::AcpSnapshot {
                ready: true,
                supports_image: false,
                ..Default::default()
            }),
        });
        p.services.push(acp_svc.clone());
        p.selection
            .routes
            .insert(crate::engine::Task::Ask.usage().into(), acp_svc.id.clone());
        p.assistant.screen_vision_enabled = true;
        p.grant_vision_consent(&acp_svc, true);
        assert!(!p.screen_vision_authorized(&acp_svc));
        p.custom_providers[0].acp.as_mut().unwrap().supports_image = true;
        assert!(p.screen_vision_authorized(&acp_svc));
        p.custom_providers[0].command = "codex-b".into();
        assert!(!p.screen_vision_authorized(&acp_svc));

        // 6. 窗口捕获安全判定：身份变化、切换到其他窗口 B 再回回答窗、敏感应用、UIA 无法核验/密码框一律 fail-closed。
        let target = ScreenCaptureTarget {
            hwnd: 1001,
            pid: 4242,
            app_name: "Code.exe".into(),
            app_candidates: vec!["Code.exe".into(), "Code".into()],
            cursor: Some((10, 20)),
        };
        let safe_live = ScreenSafetyProbe {
            window_alive: true,
            visible: true,
            minimized: false,
            live_pid: 4242,
            live_app_name: "Code.exe".into(),
            foreground_is_target: false,
            foreground_is_own: true,
            top_external_matches_target: true,
            uia_verified_non_password: true,
        };
        assert!(evaluate_screen_capture_safety(&target, &safe_live).is_ok());

        let mut drifted_behind_window_b = safe_live.clone();
        drifted_behind_window_b.top_external_matches_target = false;
        assert!(evaluate_screen_capture_safety(&target, &drifted_behind_window_b).is_err());

        let mut switched_other_app = safe_live.clone();
        switched_other_app.foreground_is_own = false;
        assert!(evaluate_screen_capture_safety(&target, &switched_other_app).is_err());

        let mut reused_hwnd = safe_live.clone();
        reused_hwnd.live_pid = 9999;
        assert!(evaluate_screen_capture_safety(&target, &reused_hwnd).is_err());

        let mut sensitive_app = safe_live.clone();
        sensitive_app.live_app_name = "1Password.exe".into();
        assert!(evaluate_screen_capture_safety(&target, &sensitive_app).is_err());

        let mut password_or_unverifiable = safe_live.clone();
        password_or_unverifiable.uia_verified_non_password = false;
        assert!(evaluate_screen_capture_safety(&target, &password_or_unverifiable).is_err());
    }

    #[test]
    fn native_context_skips_ocr_at_200_chars_dedupes_and_truncates_safely() {
        let mut ctx = NativeWindowContext {
            app_name: "Code".into(),
            window_title: "main.rs".into(),
            selected_text: "hello world".into(),
            focused_text: "focused input".into(),
            visible_text: vec!["x".repeat(NATIVE_ENOUGH_CHARS)],
            ..Default::default()
        };
        assert!(!ctx.needs_ocr_supplement());
        // 同一 70 字同时出现在 focused/caret/document 中不得重复计数为 210 字而跳过 OCR。
        let dup = "a".repeat(70);
        let dup_ctx = NativeWindowContext {
            app_name: "Code".into(),
            window_title: "main.rs".into(),
            focused_text: dup.clone(),
            caret_context: dup.clone(),
            document_text: vec![dup],
            ..Default::default()
        };
        assert!(dup_ctx.needs_ocr_supplement());
        // 仅有窗口标题但无正文/OCR 时 format_non_empty(&[]) 必须返回 None，不得吞掉权限/OCR 报错。
        let title_only = NativeWindowContext {
            app_name: "Code".into(),
            window_title: "main.rs".into(),
            ..Default::default()
        };
        assert!(title_only.format_non_empty(&[]).is_none());
        ctx.visible_text = vec!["short".into()];
        assert!(ctx.needs_ocr_supplement());
        let prompt = ctx
            .format_non_empty(&["hello world".into(), "new ocr line".into()])
            .unwrap();
        assert!(prompt.contains("应用：Code"));
        assert!(prompt.contains("选中文本：hello world"));
        assert!(prompt.contains("new ocr line"));
        assert_eq!(prompt.matches("hello world").count(), 1);

        let mut p = Preferences::default();
        p.polish = true;
        p.read_context = Permission::Local;
        let long = "a".repeat(blocked::DEFAULT_MAX_CHARS + 50);
        let out = window_text_any(&p, &["Code.exe"], |_| Some(long));
        assert_eq!(out.chars().count(), blocked::DEFAULT_MAX_CHARS);
    }

    #[test]
    fn capture_ime_context_honors_cancel_and_ignores_invalid_or_self_windows() {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let target = sayit_sdk_host::ActivationTarget {
            window_handle: 100,
            process_id: 200,
            cursor_position: None,
        };
        let cancelled = capture_ime_context(target, &[], false, &cancel);
        assert_eq!(cancelled.status, sayit_sdk_host::CaptureStatus::TimedOut);

        cancel.store(false, std::sync::atomic::Ordering::Release);
        let zero = capture_ime_context(
            sayit_sdk_host::ActivationTarget {
                window_handle: 0,
                process_id: 200,
                cursor_position: None,
            },
            &[],
            false,
            &cancel,
        );
        assert_eq!(zero.status, sayit_sdk_host::CaptureStatus::Empty);

        let own = capture_ime_context(
            sayit_sdk_host::ActivationTarget {
                window_handle: 100,
                process_id: std::process::id(),
                cursor_position: None,
            },
            &[],
            true,
            &cancel,
        );
        assert_eq!(own.status, sayit_sdk_host::CaptureStatus::Empty);

        let cancelled_flag = crate::cancellation::CancellationFlag::new(true);
        let stage = capture_or_recognize_window_cancellable(
            100,
            "Code.exe",
            false,
            &cancelled_flag,
            || panic!("取消标记生效后不得继续调用 valid 或探针"),
        )
        .unwrap();
        assert!(matches!(stage, WindowOcrStage::Ready(None)));
    }
}
