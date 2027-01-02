//! 跨平台外部窗口听写与助手文本交付：对齐正式版焦点校验（仅拦截密码框与已确认的非输入/只读控件，
//! 对未暴露辅助功能可写属性的 Electron/Chromium/自绘编辑器保守放行）与剪贴板兜底。
use super::*;
use crate::engine::{Event, Job};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::{BOOL, HWND, POINT, RECT},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::{
            Accessibility::{
                CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
                IUIAutomationTextEditPattern, IUIAutomationTextPattern, IUIAutomationTextPattern2,
                IUIAutomationTextRange, IUIAutomationValuePattern, TextPatternRangeEndpoint_Start,
                TextUnit_Character, TreeScope_Descendants, UIA_ButtonControlTypeId,
                UIA_CheckBoxControlTypeId, UIA_CONTROLTYPE_ID, UIA_DataItemControlTypeId,
                UIA_EditControlTypeId, UIA_HeaderControlTypeId, UIA_HeaderItemControlTypeId,
                UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId, UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId, UIA_IsReadOnlyAttributeId, UIA_ListControlTypeId,
                UIA_ListItemControlTypeId, UIA_MenuBarControlTypeId, UIA_MenuControlTypeId,
                UIA_MenuItemControlTypeId, UIA_PaneControlTypeId, UIA_RadioButtonControlTypeId,
                UIA_ScrollBarControlTypeId, UIA_SeparatorControlTypeId, UIA_SliderControlTypeId,
                UIA_SplitButtonControlTypeId, UIA_StatusBarControlTypeId, UIA_TabItemControlTypeId,
                UIA_TableControlTypeId, UIA_TextEditPatternId, UIA_TextPattern2Id,
                UIA_TextPatternId, UIA_ThumbControlTypeId, UIA_TitleBarControlTypeId,
                UIA_ToolBarControlTypeId, UIA_TreeControlTypeId, UIA_TreeItemControlTypeId,
                UIA_ValuePatternId, UIA_WindowControlTypeId,
            },
            WindowsAndMessaging::{
                GUI_CARETBLINKING, GUITHREADINFO, GWL_EXSTYLE, GetCursorPos, GetForegroundWindow as WinGetForegroundWindow,
                GetGUIThreadInfo as WinGetGUIThreadInfo, GetWindowLongPtrW, GetWindowRect,
                GetWindowThreadProcessId as WinGetWindowThreadProcessId, IsChild, IsHungAppWindow,
                IsIconic, IsWindow, SetForegroundWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    },
    core::Interface,
};

#[cfg(windows)]
const UIA_TIMEOUT_MS: u32 = 400;
#[cfg(windows)]
const MODIFIER_RELEASE_WAIT: Duration = Duration::from_millis(250);
#[cfg(windows)]
const MODIFIER_RELEASE_POLL: Duration = Duration::from_millis(10);
#[cfg(windows)]
const RAPID_CLICK_ANCESTOR_DEPTH: usize = 3;
#[cfg(windows)]
const RAPID_CLICK_RECT_TOLERANCE_PX: i32 = 8;
#[cfg(windows)]
const HIDDEN_PROXY_MAX_SIDE_PX: i32 = 12;

/// 能确定不是输入框的纯交互控件；窗口、面板、文档、分组、文本、组合框与自定义控件中
/// 可能承载自绘编辑器或终端（如 Electron/Chromium contenteditable、Monaco、TermControl），不判为不可输入。
#[cfg(windows)]
const NON_INPUT_CONTROL_TYPES: [UIA_CONTROLTYPE_ID; 19] = [
    UIA_ButtonControlTypeId,
    UIA_CheckBoxControlTypeId,
    UIA_DataItemControlTypeId,
    UIA_HeaderItemControlTypeId,
    UIA_HyperlinkControlTypeId,
    UIA_ImageControlTypeId,
    UIA_ListControlTypeId,
    UIA_ListItemControlTypeId,
    UIA_MenuControlTypeId,
    UIA_MenuItemControlTypeId,
    UIA_RadioButtonControlTypeId,
    UIA_ScrollBarControlTypeId,
    UIA_SliderControlTypeId,
    UIA_SplitButtonControlTypeId,
    UIA_TabItemControlTypeId,
    UIA_TableControlTypeId,
    UIA_ToolBarControlTypeId,
    UIA_TreeControlTypeId,
    UIA_TreeItemControlTypeId,
];

#[cfg(windows)]
const RAPID_CLICK_CHROME_CONTROL_TYPES: [UIA_CONTROLTYPE_ID; 6] = [
    UIA_HeaderControlTypeId,
    UIA_MenuBarControlTypeId,
    UIA_SeparatorControlTypeId,
    UIA_StatusBarControlTypeId,
    UIA_ThumbControlTypeId,
    UIA_TitleBarControlTypeId,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TargetInjectionCheck {
    pub is_sensitive: bool,
    /// `Some(true)` 可输入，`Some(false)` 确定不可输入，`None` 无法判断（保守放行）。
    pub editable: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputHitEditability {
    Editable,
    NotEditable,
    Unknown,
}

fn validate_injection_target(check: TargetInjectionCheck) -> Result<(), &'static str> {
    if check.is_sensitive {
        return Err("当前焦点是安全输入框");
    }
    if check.editable == Some(false) {
        return Err("当前焦点不在输入框内");
    }
    Ok(())
}

fn should_trigger_rapid_click_input(verdict: InputHitEditability, cursor_is_ibeam: bool) -> bool {
    match verdict {
        InputHitEditability::Editable => true,
        InputHitEditability::NotEditable => false,
        InputHitEditability::Unknown => cursor_is_ibeam,
    }
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{
    assistant, capture_verified_input_target, local_window, reactivate_and_insert_verified, run,
    submit_enter,
};
#[cfg(target_os = "macos")]
pub(crate) use macos::{
    inject_raw_fallback, probe_target_editability, reinject_text, spawn_draft_observer,
};

static ACTIVE_DRAFT_OBSERVER: std::sync::Mutex<
    Option<(std::sync::Arc<std::sync::atomic::AtomicU64>, uuid::Uuid)>,
> = std::sync::Mutex::new(None);

pub(crate) fn register_draft_observer(
    epoch: std::sync::Arc<std::sync::atomic::AtomicU64>,
    record_id: uuid::Uuid,
) {
    if let Ok(mut guard) = ACTIVE_DRAFT_OBSERVER.lock() {
        *guard = Some((epoch, record_id));
    }
}

pub(crate) fn cancel_draft_observer_for(record_id: Option<uuid::Uuid>) {
    if let Ok(mut guard) = ACTIVE_DRAFT_OBSERVER.lock() {
        let should_cancel = match (guard.as_ref(), record_id) {
            (Some(_), None) => true,
            (Some((_, active_id)), Some(id)) => *active_id == id,
            (None, _) => false,
        };
        if should_cancel && let Some((epoch, _)) = guard.take() {
            epoch.fetch_add(1, Ordering::AcqRel);
        }
    }
}

static OWN_APP_FOREGROUND: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_own_window_foreground(focused: bool) {
    OWN_APP_FOREGROUND.store(focused, Ordering::Release);
}

pub(crate) fn own_window_foreground() -> bool {
    OWN_APP_FOREGROUND.load(Ordering::Acquire)
}

pub(crate) fn app_name_matches(actual: &str, expected: &str) -> bool {
    let norm = |s: &str| {
        let t = s.trim().to_ascii_lowercase();
        t.strip_suffix(".exe")
            .or_else(|| t.strip_suffix(".app"))
            .unwrap_or(&t)
            .to_owned()
    };
    let e = norm(expected);
    if e.is_empty() {
        return true;
    }
    let a = norm(actual);
    !a.is_empty() && a == e
}

#[cfg(windows)]
pub fn local_window() -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
    }
    pid == std::process::id()
}

#[cfg(windows)]
fn is_own_overlay_window(window: HWND, process_id: u32) -> bool {
    if process_id != std::process::id() {
        return false;
    }
    let ex_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    (ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0
}

#[cfg(windows)]
struct ComGuard(bool);
#[cfg(windows)]
impl ComGuard {
    fn init() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() })
    }
}
#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(windows)]
fn create_uia_client() -> Option<IUIAutomation> {
    unsafe {
        if let Ok(automation2) =
            CoCreateInstance::<_, IUIAutomation2>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        {
            let _ = automation2.SetTransactionTimeout(UIA_TIMEOUT_MS);
            let _ = automation2.SetConnectionTimeout(UIA_TIMEOUT_MS);
            if let Ok(automation) = automation2.cast::<IUIAutomation>() {
                return Some(automation);
            }
        }
        CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
    }
}

#[cfg(windows)]
fn target_is_hung(target: Target) -> bool {
    let window = HWND(target.window as *mut _);
    !window.0.is_null() && unsafe { IsHungAppWindow(window).as_bool() }
}

#[cfg(windows)]
fn target_window_has_win32_caret(target: Target) -> bool {
    let window = HWND(target.window as *mut _);
    if window.0.is_null() {
        return false;
    }
    let thread_id = unsafe { WinGetWindowThreadProcessId(window, None) };
    if thread_id == 0 {
        return false;
    }
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { WinGetGUIThreadInfo(thread_id, &mut info).is_err() } {
        return false;
    }
    if info.hwndCaret.0.is_null() || info.hwndCaret != info.hwndFocus {
        return false;
    }
    let blinking = (info.flags.0 & GUI_CARETBLINKING.0) != 0;
    let has_rect = info.rcCaret.right > info.rcCaret.left || info.rcCaret.bottom > info.rcCaret.top;
    blinking || has_rect
}

#[cfg(windows)]
fn live_focus_child_pid(window: HWND) -> Option<u32> {
    if window.0.is_null() {
        return None;
    }
    let thread_id = unsafe { WinGetWindowThreadProcessId(window, None) };
    if thread_id == 0 {
        return None;
    }
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { WinGetGUIThreadInfo(thread_id, &mut info).ok()? };
    if info.hwndFocus.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { WinGetWindowThreadProcessId(info.hwndFocus, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

#[cfg(windows)]
fn focused_process_matches(target: Target, focused_process_id: i32) -> bool {
    if focused_process_id <= 0 {
        return false;
    }
    let focused_pid = focused_process_id as u32;
    if focused_pid == target.process {
        return true;
    }
    if target.focus != 0 {
        let mut init_focus_pid = 0u32;
        unsafe {
            WinGetWindowThreadProcessId(HWND(target.focus as *mut _), Some(&mut init_focus_pid));
        }
        if init_focus_pid == focused_pid {
            return true;
        }
    }
    let window = HWND(target.window as *mut _);
    if live_focus_child_pid(window) == Some(focused_pid) {
        return true;
    }
    let (resolved_pid, _) = crate::context::resolve_window_pid_and_name(window);
    resolved_pid != 0 && resolved_pid == focused_pid
}

#[cfg(windows)]
fn focused_element_editability(target: Target, focused: &IUIAutomationElement) -> Option<bool> {
    unsafe {
        if !focused.CurrentIsEnabled().ok()?.as_bool() {
            return Some(false);
        }
        let control_type = focused.CurrentControlType().ok()?;
        if NON_INPUT_CONTROL_TYPES.contains(&control_type) {
            return Some(false);
        }
        if let Ok(pattern) =
            focused.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        {
            return pattern.CurrentIsReadOnly().ok().map(|ro| !ro.as_bool());
        }
        if control_type == UIA_EditControlTypeId {
            return Some(true);
        }
        if focused
            .GetCurrentPatternAs::<IUIAutomationTextEditPattern>(UIA_TextEditPatternId)
            .is_ok()
        {
            return Some(true);
        }
        if let Ok(text2) =
            focused.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
        {
            let mut is_active = BOOL(0);
            if let Ok(range) = text2.GetCaretRange(&mut is_active)
                && is_active.as_bool()
                && let Ok(attr) = range.GetAttributeValue(UIA_IsReadOnlyAttributeId)
                && let Ok(read_only) = bool::try_from(&attr)
                && !read_only
            {
                return Some(true);
            }
        }
        if target_window_has_win32_caret(target) {
            return Some(true);
        }
        None
    }
}

/// 单次 UIA 焦点探测：同时产出注入安全裁决与可选的焦点控件句柄，避免重复跨进程 COM 查询；
/// UIA 初始化、焦点读取或 `CurrentIsPassword` 报错/超时一律闭锁返回 `Err`（交由剪贴板兜底），
/// 仅在确认非密码框后对未暴露 `ValuePattern`/`TextPattern` 的自绘控件返回 `editable: None` 保守放行。
#[cfg(windows)]
fn probe_target_uia(
    target: Target,
) -> Result<
    (
        TargetInjectionCheck,
        Option<(IUIAutomation, IUIAutomationElement, ComGuard)>,
    ),
    &'static str,
> {
    probe_target_uia_inner(target, false)
}

#[cfg(windows)]
fn probe_target_uia_any(
    target: Target,
) -> Result<
    (
        TargetInjectionCheck,
        Option<(IUIAutomation, IUIAutomationElement, ComGuard)>,
    ),
    &'static str,
> {
    probe_target_uia_inner(target, true)
}

#[cfg(windows)]
fn probe_target_uia_inner(
    target: Target,
    allow_readonly: bool,
) -> Result<
    (
        TargetInjectionCheck,
        Option<(IUIAutomation, IUIAutomationElement, ComGuard)>,
    ),
    &'static str,
> {
    if target_is_hung(target) {
        return Err("目标窗口无响应");
    }
    let com = ComGuard::init();
    let automation = create_uia_client().ok_or("无法初始化 UI Automation")?;
    unsafe {
        let focused = automation
            .GetFocusedElement()
            .map_err(|_| "无法读取焦点控件")?;
        let process_id = focused
            .CurrentProcessId()
            .map_err(|_| "无法确认焦点控件进程")?;
        if !focused_process_matches(target, process_id) {
            if WinGetForegroundWindow() != HWND(target.window as *mut _) {
                return Err("输入焦点已改变");
            }
            if focused
                .CurrentIsPassword()
                .map_err(|_| "无法检查焦点控件是否受保护")?
                .as_bool()
            {
                return Ok((
                    TargetInjectionCheck {
                        is_sensitive: true,
                        editable: Some(false),
                    },
                    None,
                ));
            }
            return Ok((
                TargetInjectionCheck {
                    is_sensitive: false,
                    editable: None,
                },
                None,
            ));
        }
        let is_sensitive = focused
            .CurrentIsPassword()
            .map_err(|_| "无法检查焦点控件是否受保护")?
            .as_bool();
        if is_sensitive {
            return Ok((
                TargetInjectionCheck {
                    is_sensitive: true,
                    editable: Some(false),
                },
                None,
            ));
        }
        let editable = focused_element_editability(target, &focused);
        let field = (allow_readonly || editable != Some(false))
            .then_some((automation, focused, com));
        Ok((
            TargetInjectionCheck {
                is_sensitive: false,
                editable,
            },
            field,
        ))
    }
}

#[cfg(windows)]
fn inspect_target_for_injection(target: Target) -> Result<TargetInjectionCheck, &'static str> {
    probe_target_uia(target).map(|(check, _)| check)
}

#[cfg(windows)]
fn focus_field(client: &IUIAutomation, target: Target) -> Option<IUIAutomationElement> {
    unsafe {
        let field = client.GetFocusedElement().ok()?;
        let pid = field.CurrentProcessId().ok()?;
        if !focused_process_matches(target, pid)
            || field.CurrentIsPassword().ok()?.as_bool()
            || !field.CurrentIsEnabled().ok()?.as_bool()
            || focused_element_editability(target, &field) == Some(false)
        {
            return None;
        }
        Some(field)
    }
}

#[cfg(windows)]
fn inspect_focus_field(target: Target) -> Option<(IUIAutomation, IUIAutomationElement, ComGuard)> {
    probe_target_uia(target).ok().and_then(|(_, field)| field)
}

#[cfg(windows)]
fn rect_contains_with_tolerance(rect: [i32; 4], x: i32, y: i32, tolerance: i32) -> bool {
    rect[2] > rect[0]
        && rect[3] > rect[1]
        && x >= rect[0].saturating_sub(tolerance)
        && x <= rect[2].saturating_add(tolerance)
        && y >= rect[1].saturating_sub(tolerance)
        && y <= rect[3].saturating_add(tolerance)
}

#[cfg(windows)]
fn rect_is_hidden_proxy(rect: [i32; 4], window_rect: Option<[i32; 4]>) -> bool {
    let width = rect[2] - rect[0];
    let height = rect[3] - rect[1];
    if width <= HIDDEN_PROXY_MAX_SIDE_PX || height <= HIDDEN_PROXY_MAX_SIDE_PX {
        return true;
    }
    if let Some(window) = window_rect {
        let disjoint = rect[2] <= window[0]
            || rect[0] >= window[2]
            || rect[3] <= window[1]
            || rect[1] >= window[3];
        if disjoint {
            return true;
        }
    }
    false
}

#[cfg(windows)]
fn target_window_rect(target: Target) -> Option<[i32; 4]> {
    let window = HWND(target.window as *mut _);
    if window.0.is_null() {
        return None;
    }
    let mut rect = RECT::default();
    unsafe { GetWindowRect(window, &mut rect) }
        .is_ok()
        .then_some([rect.left, rect.top, rect.right, rect.bottom])
}

#[cfg(windows)]
fn rapid_click_element_editability(element: &IUIAutomationElement) -> Option<bool> {
    unsafe {
        if element.CurrentIsPassword().ok()?.as_bool() {
            return Some(false);
        }
        if !element.CurrentIsEnabled().ok()?.as_bool() {
            return Some(false);
        }
        let control_type = element.CurrentControlType().ok()?;
        if NON_INPUT_CONTROL_TYPES.contains(&control_type)
            || RAPID_CLICK_CHROME_CONTROL_TYPES.contains(&control_type)
        {
            return Some(false);
        }
        if element
            .GetCurrentPatternAs::<IUIAutomationTextEditPattern>(UIA_TextEditPatternId)
            .is_ok()
        {
            return Some(true);
        }
        if let Ok(text2) =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
        {
            let mut is_active = BOOL(0);
            if let Ok(range) = text2.GetCaretRange(&mut is_active)
                && is_active.as_bool()
                && let Ok(attr) = range.GetAttributeValue(UIA_IsReadOnlyAttributeId)
                && let Ok(read_only) = bool::try_from(&attr)
                && !read_only
            {
                return Some(true);
            }
        }
        if let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        {
            return pattern.CurrentIsReadOnly().ok().map(|ro| !ro.as_bool());
        }
        if control_type == UIA_EditControlTypeId {
            return Some(true);
        }
        None
    }
}

#[cfg(windows)]
fn resolve_focused_with_shallow_ancestors(
    automation: &IUIAutomation,
    focused: &IUIAutomationElement,
) -> (Option<bool>, Option<IUIAutomationElement>) {
    match rapid_click_element_editability(focused) {
        Some(true) => return (Some(true), Some(focused.clone())),
        Some(false) => return (Some(false), None),
        None => {}
    }
    let Ok(walker) = (unsafe { automation.ControlViewWalker() }) else {
        return (None, None);
    };
    let root = unsafe { automation.GetRootElement() }.ok();
    let mut current = focused.clone();
    for _ in 0..RAPID_CLICK_ANCESTOR_DEPTH {
        let Ok(parent) = (unsafe { walker.GetParentElement(&current) }) else {
            break;
        };
        if let Some(root) = &root
            && unsafe { automation.CompareElements(&parent, root) }.is_ok_and(|same| same.as_bool())
        {
            break;
        }
        if unsafe { parent.CurrentControlType() }.ok() == Some(UIA_WindowControlTypeId) {
            break;
        }
        match rapid_click_element_editability(&parent) {
            Some(true) => return (Some(true), Some(parent)),
            Some(false) => return (Some(false), None),
            None => current = parent,
        }
    }
    (None, None)
}

#[cfg(windows)]
fn rapid_click_input_verdict(target: Target, position: (i32, i32)) -> InputHitEditability {
    if target_is_hung(target) {
        return InputHitEditability::Unknown;
    }
    let window_rect = target_window_rect(target);
    let _com = ComGuard::init();
    let Some(automation) = create_uia_client() else {
        return InputHitEditability::Unknown;
    };
    let verdict_from = |opt: Option<bool>| match opt {
        Some(true) => InputHitEditability::Editable,
        Some(false) => InputHitEditability::NotEditable,
        None => InputHitEditability::Unknown,
    };
    unsafe {
        let point_el = automation
            .ElementFromPoint(POINT {
                x: position.0,
                y: position.1,
            })
            .ok();
        let point_matches_target = point_el
            .as_ref()
            .and_then(|el| el.CurrentProcessId().ok())
            .is_some_and(|pid| focused_process_matches(target, pid));
        let point_editability = point_el.as_ref().and_then(rapid_click_element_editability);
        if point_editability == Some(false) {
            return InputHitEditability::NotEditable;
        }
        let trusted_point = point_matches_target.then_some(point_editability).flatten();

        let Ok(focused) = automation.GetFocusedElement() else {
            return verdict_from(trusted_point);
        };
        let Ok(focused_pid) = focused.CurrentProcessId() else {
            return verdict_from(trusted_point);
        };
        if !focused_process_matches(target, focused_pid) {
            return verdict_from(trusted_point);
        }
        match resolve_focused_with_shallow_ancestors(&automation, &focused) {
            (Some(false), _) => InputHitEditability::NotEditable,
            (Some(true), Some(editable_el)) => {
                let Ok(rect) = editable_el.CurrentBoundingRectangle() else {
                    return InputHitEditability::Editable;
                };
                let el_rect = [rect.left, rect.top, rect.right, rect.bottom];
                if rect_is_hidden_proxy(el_rect, window_rect) {
                    let in_window = window_rect.is_none_or(|win| {
                        rect_contains_with_tolerance(win, position.0, position.1, 0)
                    });
                    return if in_window && (point_el.is_none() || point_matches_target) {
                        InputHitEditability::Editable
                    } else {
                        InputHitEditability::NotEditable
                    };
                }
                if rect_contains_with_tolerance(
                    el_rect,
                    position.0,
                    position.1,
                    RAPID_CLICK_RECT_TOLERANCE_PX,
                ) || trusted_point == Some(true)
                {
                    InputHitEditability::Editable
                } else {
                    InputHitEditability::NotEditable
                }
            }
            (Some(true), None) => InputHitEditability::Editable,
            (None, _) => {
                let focused_type = focused.CurrentControlType().ok();
                let is_container = focused_type.is_some_and(|kind| {
                    kind == UIA_WindowControlTypeId || kind == UIA_PaneControlTypeId
                });
                if !is_container
                    && target_window_has_win32_caret(target)
                    && let Ok(rect) = focused.CurrentBoundingRectangle()
                {
                    let el_rect = [rect.left, rect.top, rect.right, rect.bottom];
                    if rect_contains_with_tolerance(
                        el_rect,
                        position.0,
                        position.1,
                        RAPID_CLICK_RECT_TOLERANCE_PX,
                    ) {
                        return InputHitEditability::Editable;
                    }
                }
                verdict_from(trusted_point)
            }
        }
    }
}

fn delivered_text(text: &str) -> &str {
    text.trim_end_matches(['\r', '\n'])
}

fn multiline(text: &str) -> bool {
    text.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
}

/// 逐字注入模式遇到包含换行/行分隔符的多行文本时自动改走粘贴，避免向微信/飞书/钉钉/ChatGPT 等输入框发出回车导致误发送或吞换行。
pub(crate) fn should_use_paste_for_delivery(paste_mode: bool, text: &str) -> bool {
    paste_mode || multiline(text)
}

#[cfg(windows)]
fn field_value(field: &IUIAutomationElement, max_chars: usize) -> Option<String> {
    unsafe {
        let value = field
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|p| p.CurrentValue())
            .ok()?;
        let wide = value.as_wide();
        if wide.len() > max_chars {
            return None;
        }
        String::from_utf16(wide).ok()
    }
}

#[cfg(windows)]
fn field_is(field: &IUIAutomationElement, expected: &str) -> bool {
    unsafe {
        field
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|p| p.CurrentValue())
            .is_ok_and(|value| value.as_wide().iter().copied().eq(expected.encode_utf16()))
    }
}

#[cfg(windows)]
fn derive_strict_prefix_suffix(
    before: &str,
    after: &str,
    injected: &str,
    fallback_prefix: &str,
    fallback_suffix: &str,
) -> Option<(String, String)> {
    if after.is_empty() {
        return None;
    }
    if !fallback_prefix.is_empty() || !fallback_suffix.is_empty() {
        if let Some(rest) = after.strip_prefix(fallback_prefix)
            && let Some(mid) = rest.strip_suffix(fallback_suffix)
            && mid == injected
        {
            return Some((fallback_prefix.to_owned(), fallback_suffix.to_owned()));
        }
    }
    if before.is_empty() {
        return (after == injected).then(|| (String::new(), String::new()));
    }
    // 借由注入前后整框文本的公共前后缀反推出精确插入点，避免中间插入被误判为末尾追加。
    let before_chars: Vec<char> = before.chars().collect();
    let after_chars: Vec<char> = after.chars().collect();
    let inj_chars: Vec<char> = injected.chars().collect();
    if after_chars.len() < inj_chars.len() {
        return None;
    }
    let mut pre = 0usize;
    while pre < before_chars.len()
        && pre < after_chars.len().saturating_sub(inj_chars.len())
        && before_chars[pre] == after_chars[pre]
    {
        pre += 1;
    }
    if after_chars.get(pre..pre + inj_chars.len()) == Some(&inj_chars[..]) {
        let p: String = after_chars[..pre].iter().collect();
        let sfx: String = after_chars[pre + inj_chars.len()..].iter().collect();
        return Some((p, sfx));
    }
    // 兜底：若注入文本在 after 中仅出现一次，则前后缀唯一确定。
    let mut matches = after.match_indices(injected);
    if let (Some((idx, _)), None) = (matches.next(), matches.next()) {
        return Some((after[..idx].to_owned(), after[idx + injected.len()..].to_owned()));
    }
    None
}

#[cfg(windows)]
pub(crate) fn spawn_draft_observer(
    epoch: std::sync::Arc<std::sync::atomic::AtomicU64>,
    expected_epoch: u64,
    record_id: uuid::Uuid,
    target: Target,
    field_runtime_id: Vec<i32>,
    prefix: String,
    suffix: String,
    injected: String,
    tx: tokio::sync::mpsc::UnboundedSender<Event>,
) {
    use windows_nsh::Win32::UI::Input::KeyboardAndMouse::{VK_LBUTTON, VK_RETURN};
    register_draft_observer(epoch.clone(), record_id);
    let _ = std::thread::Builder::new()
        .name("sayit-draft-observe".into())
        .spawn(move || {
            // 等待粘贴/输入落入目标控件后再读取注入后快照建立精确基线。
            std::thread::sleep(Duration::from_millis(120));
            if epoch.load(Ordering::Acquire) != expected_epoch {
                return;
            }
            let Some((client, first_field, _com)) = inspect_focus_field(target) else {
                return;
            };
            if runtime_id(&first_field).as_ref() != Some(&field_runtime_id) {
                return;
            }
            let Some(initial_after) = field_value(&first_field, 6000) else {
                return;
            };
            let before_hint = format!("{prefix}{suffix}");
            let Some((eff_prefix, eff_suffix)) = derive_strict_prefix_suffix(
                &before_hint,
                &initial_after,
                &injected,
                &prefix,
                &suffix,
            ) else {
                return;
            };
            let baseline = initial_after;
            let deadline = Instant::now() + Duration::from_secs(120);
            let mut last_nonempty = baseline.clone();
            let mut candidate: Option<(Instant, Duration, String, &'static str, &'static str)> =
                None;
            // 先读一次清除历史黏滞位（bit 0），后续以高位+低位联合检测，避免短于轮询周期的按键/点击漏检。
            let mut prev_return = unsafe { GetAsyncKeyState(i32::from(VK_RETURN.0)) } < 0;
            let mut prev_click = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0;
            let mut confirmed: Option<(String, &'static str, &'static str)> = None;

            while Instant::now() < deadline && epoch.load(Ordering::Acquire) == expected_epoch {
                std::thread::sleep(Duration::from_millis(40));
                if epoch.load(Ordering::Acquire) != expected_epoch {
                    return;
                }
                let ret_state = unsafe { GetAsyncKeyState(i32::from(VK_RETURN.0)) };
                let click_state = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) };
                let ret_down = ret_state < 0;
                let click_down = click_state < 0;
                let ret_pressed = (ret_down && !prev_return) || ((ret_state & 1) != 0);
                let click_pressed = (click_down && !prev_click) || ((click_state & 1) != 0);
                if ret_pressed {
                    candidate = Some((
                        Instant::now(),
                        Duration::from_secs(2),
                        last_nonempty.clone(),
                        "keyboard",
                        "high",
                    ));
                } else if click_pressed {
                    candidate = Some((
                        Instant::now(),
                        Duration::from_secs(3),
                        last_nonempty.clone(),
                        "click",
                        "medium",
                    ));
                }
                prev_return = ret_down;
                prev_click = click_down;

                if !Target::foreground().is_some_and(|now| now.same_window(target)) {
                    if let Some((at, win, val, src, _)) = candidate.as_ref()
                        && at.elapsed() <= *win
                    {
                        confirmed = Some((val.clone(), *src, "medium"));
                    }
                    break;
                }
                let Some(field) = focus_field(&client, target) else {
                    if let Some((at, win, val, src, _)) = candidate.as_ref()
                        && at.elapsed() <= *win
                    {
                        confirmed = Some((val.clone(), *src, "medium"));
                    }
                    break;
                };
                if runtime_id(&field).as_ref() != Some(&field_runtime_id) {
                    if let Some((at, win, val, src, _)) = candidate.as_ref()
                        && at.elapsed() <= *win
                    {
                        confirmed = Some((val.clone(), *src, "medium"));
                    }
                    break;
                }
                let Some(current) = field_value(&field, 6000) else {
                    if let Some((at, win, val, src, _)) = candidate.as_ref()
                        && at.elapsed() <= *win
                    {
                        confirmed = Some((val.clone(), *src, "medium"));
                    }
                    break;
                };
                if current.trim().is_empty() {
                    if let Some((at, win, val, src, conf)) = candidate.as_ref()
                        && at.elapsed() <= *win
                    {
                        confirmed = Some((val.clone(), *src, *conf));
                    }
                    break;
                }
                last_nonempty = current;
                if let Some((at, win, val, _, _)) = candidate.as_mut()
                    && at.elapsed() <= *win
                {
                    *val = last_nonempty.clone();
                }
            }
            if epoch.load(Ordering::Acquire) != expected_epoch {
                return;
            }
            let Some((full, source, confidence)) = confirmed else {
                return;
            };
            if full == baseline {
                return;
            }
            let Some(trimmed) = full.strip_prefix(eff_prefix.as_str()) else {
                return;
            };
            let Some(inner) = trimmed.strip_suffix(eff_suffix.as_str()) else {
                return;
            };
            let segment = inner.trim();
            if !segment.is_empty() && segment != injected.trim() {
                let _ = tx.send(Event::ObservedDraftEdit {
                    record_id,
                    final_text: segment.to_owned(),
                    source: source.to_owned(),
                    confidence: confidence.to_owned(),
                });
            }
        });
}
// UIA 范围和 COM 对象只在录音线程使用。只读取主动触发时的一段选区。
#[cfg(windows)]
struct Selection {
    range: IUIAutomationTextRange,
    text: String,
    truncated: bool,
}

#[cfg(windows)]
impl Selection {
    fn read_inner(field: &IUIAutomationElement, allow_truncated: bool) -> Result<Self, &'static str> {
        const LIMIT: i32 = 12000;
        let range = unsafe {
            let ranges = field
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .and_then(|pattern| pattern.GetSelection())
                .map_err(|_| "当前输入框不支持读取选区")?;
            if ranges.Length().ok() != Some(1) {
                return Err("请只选择一段文字");
            }
            ranges.GetElement(0).map_err(|_| "无法读取当前选区")?
        };
        let value = unsafe { range.GetText(LIMIT + 1) }.map_err(|_| "无法读取选区文字")?;
        let wide = value.as_wide();
        if wide.len() > LIMIT as usize {
            if !allow_truncated {
                return Err("选中文字超过 12000 字符，请缩小选区");
            }
            let text = String::from_utf16_lossy(&wide[..LIMIT as usize]);
            return Ok(Self {
                range,
                text,
                truncated: true,
            });
        }
        let text = String::from_utf16(wide).map_err(|_| "无法解析选区文字")?;
        Ok(Self {
            range,
            text,
            truncated: false,
        })
    }
    fn read(field: &IUIAutomationElement) -> Result<Self, &'static str> {
        Self::read_inner(field, false)
    }
    fn read_for_intent(field: &IUIAutomationElement) -> Result<Self, &'static str> {
        Self::read_inner(field, true)
    }
    fn unchanged(&self, field: &IUIAutomationElement) -> bool {
        Self::read_inner(field, self.truncated).is_ok_and(|now| {
            self.truncated == now.truncated
                && self.text == now.text
                && unsafe { self.range.Compare(&now.range) }.is_ok_and(|v| v.as_bool())
        })
    }
}

// 运行时 ID 区分共用 HWND 的输入框。只保留整数，COM 对象不跨录音线程。
#[cfg(windows)]
fn runtime_id(field: &IUIAutomationElement) -> Option<Vec<i32>> {
    use windows::Win32::System::Ole::*;
    let array = unsafe { field.GetRuntimeId().ok()? };
    if array.is_null() {
        return None;
    }
    let id = (|| unsafe {
        if SafeArrayGetDim(array) != 1 || SafeArrayGetElemsize(array) != 4 {
            return None;
        }
        let low = SafeArrayGetLBound(array, 1).ok()?;
        let high = SafeArrayGetUBound(array, 1).ok()?;
        if !(0..64).contains(&high.checked_sub(low)?) {
            return None;
        }
        (low..=high)
            .map(|index| {
                let mut part = 0i32;
                SafeArrayGetElement(array, &index, (&raw mut part).cast()).ok()?;
                Some(part)
            })
            .collect()
    })();
    unsafe {
        SafeArrayDestroy(array).ok()?;
    }
    id
}

const NO_SELECTION: &str = "请先选中需要修改的文本";
const MOVED: &str = "上次输入后光标或文字已改变，请先选择要修改的文字";
#[derive(Clone, PartialEq, Eq)]
struct Anchor {
    target: Target,
    field: Vec<i32>,
    offset: i32,
}
#[cfg(windows)]
impl Anchor {
    fn read(
        field: &IUIAutomationElement,
        target: Target,
        range: &IUIAutomationTextRange,
    ) -> Option<Self> {
        let probe = unsafe { range.Clone().ok()? };
        // 只计数，不读取输入框前面的内容。超出范围时无法确认绝对位置。
        let offset = unsafe {
            probe
                .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -12001)
                .ok()?
        }
        .checked_neg()?;
        if !(0..=12000).contains(&offset) {
            return None;
        }
        Some(Self {
            target,
            field: runtime_id(field)?,
            offset,
        })
    }
}

#[derive(Clone)]
pub struct Previous {
    #[cfg(windows)]
    target: Target,
    #[cfg(windows)]
    start: Option<Anchor>,
    #[cfg(windows)]
    text: String,
    #[cfg(windows)]
    length: i32,
    #[cfg(windows)]
    digest: [u8; 32],
    #[cfg(target_os = "macos")]
    pub(super) target: Target,
    #[cfg(target_os = "macos")]
    pub(super) text: String,
}
impl Previous {
    #[cfg(target_os = "macos")]
    pub(super) fn macos(target: Target, text: &str) -> Option<Self> {
        let trimmed = text.trim_end_matches(['\n', '\r']);
        let len = trimmed.chars().count();
        if trimmed.trim().is_empty() || len > 1000 {
            return None;
        }
        Some(Self {
            target,
            text: trimmed.to_owned(),
        })
    }
    #[cfg(windows)]
    fn new(target: Target, start: Option<Anchor>, text: &str, paste: bool) -> Option<Self> {
        use sha2::{Digest, Sha256};
        let pasted;
        let text = if paste {
            pasted = paste_value(text).ok()?;
            pasted.as_str()
        } else {
            text.trim_end_matches(['\n', '\r'])
        };
        let length = text.chars().count();
        if text.trim().is_empty() || length > 1000 {
            return None;
        }
        Some(Self {
            target,
            start,
            text: text.to_owned(),
            length: length as i32,
            digest: Sha256::digest(text.as_bytes()).into(),
        })
    }
    #[cfg(windows)]
    fn matches(&self, anchor: &Anchor, text: &str) -> bool {
        use sha2::{Digest, Sha256};
        let Some(start) = &self.start else {
            return false;
        };
        start.target.same_window(anchor.target)
            && start.field == anchor.field
            && start.offset == anchor.offset
            && self.digest == <[u8; 32]>::from(Sha256::digest(text.as_bytes()))
    }
    #[cfg(windows)]
    fn before(
        &self,
        target: Target,
        field: &IUIAutomationElement,
        caret: &Selection,
    ) -> Result<Selection, &'static str> {
        let Some(start) = &self.start else {
            return Err(NO_SELECTION);
        };
        if !caret.text.is_empty()
            || !target.same_window(start.target)
            || runtime_id(field).as_ref() != Some(&start.field)
        {
            return Err(NO_SELECTION);
        }
        let range = unsafe { caret.range.Clone() }.map_err(|_| MOVED)?;
        let moved = unsafe {
            range.MoveEndpointByUnit(
                TextPatternRangeEndpoint_Start,
                TextUnit_Character,
                -self.length,
            )
        }
        .map_err(|_| MOVED)?;
        if moved != -self.length {
            return Err(MOVED);
        }
        let start = Anchor::read(field, target, &range).ok_or(MOVED)?;
        let value = unsafe { range.GetText(2001) }.map_err(|_| MOVED)?;
        let text = String::from_utf16(value.as_wide()).map_err(|_| MOVED)?;
        if !self.matches(&start, &text) {
            return Err(MOVED);
        }
        Ok(Selection {
            range,
            text,
            truncated: false,
        })
    }
}
#[cfg(windows)]
fn remember(job: &Job, target: Target, anchor: Option<Anchor>, text: &str) -> Result<(), String> {
    let use_paste = should_use_paste_for_delivery(job.settings.paste, text);
    if let Some(previous) = Previous::new(target, anchor, text, use_paste) {
        job.tx
            .send(Event::Delivered(Some(previous)))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(windows)]
fn fallback_to_clipboard(job: &Job, delivered: &str, inject_error: &str) -> Result<bool, String> {
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    match crate::windows_native::write_clipboard_text(delivered) {
        Ok(()) => {
            job.tx
                .send(Event::ClipboardFallback(inject_error.to_owned()))
                .map_err(|e| e.to_string())?;
            Ok(false)
        }
        Err(clip_err) => Err(format!("{inject_error}（写入剪贴板失败：{clip_err}）")),
    }
}

#[cfg(windows)]
static VOICE_SUPPRESSION_EPOCH: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// 听写与助手语音会话期间按递增 `epoch` 抑制原生输入法候选条，防止与语音悬浮指示器重叠。
#[cfg(windows)]
pub(crate) struct VoiceImeSuppressionGuard {
    epoch: u64,
}

#[cfg(windows)]
impl VoiceImeSuppressionGuard {
    pub(crate) fn enter() -> Self {
        let epoch = VOICE_SUPPRESSION_EPOCH.fetch_add(1, Ordering::AcqRel) + 1;
        crate::ime_candidate::begin_voice_dictation_suppression(epoch);
        Self { epoch }
    }
}

#[cfg(windows)]
impl Drop for VoiceImeSuppressionGuard {
    fn drop(&mut self) {
        crate::ime_candidate::end_voice_dictation_suppression(self.epoch);
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VoiceDeliveryTrack {
    NativeIme,
    Clipboard,
}

/// 听写终稿与内置输入法原生上屏的双轨自动降级控制器（对齐正式版 `dictation/ime_bridge.rs`）：
/// - 录音期间的实时识别预览统一留在原生悬浮胶囊，绝不向目标输入框写入未定 TSF 组合串，
///   避免 Chromium/Electron 等宿主在切窗失焦时强行固化半截未润色文本造成重复粘贴；
/// - 终稿交付时，若前台仍处于原绑定的非密码框说吧输入法会话且为单行文本，
///   直接通过 TSF `commit_voice_text` 落字，全程不覆写系统剪贴板；
/// - 若含换行、焦点已切走或原生提交失败，无缝降级至剪贴板粘贴或 Unicode 发送路径。
#[cfg(windows)]
struct VoiceImeSession {
    track: VoiceDeliveryTrack,
    bridge: Option<std::sync::Arc<dyn sayit_sdk_host::ime_host::ImeCommitBridge>>,
    target_hwnd: Option<u64>,
    bound_session_id: Option<u64>,
}

#[cfg(windows)]
impl VoiceImeSession {
    fn new(
        bridge: Option<std::sync::Arc<dyn sayit_sdk_host::ime_host::ImeCommitBridge>>,
        target_hwnd: Option<u64>,
        allow_native: bool,
    ) -> Self {
        let bound_session_id = if allow_native {
            bridge
                .as_ref()
                .and_then(|b| b.active_ime_session_for_foreground(target_hwnd))
        } else {
            None
        };
        let track = if bound_session_id.is_some() {
            VoiceDeliveryTrack::NativeIme
        } else {
            VoiceDeliveryTrack::Clipboard
        };
        Self {
            track,
            bridge,
            target_hwnd,
            bound_session_id,
        }
    }

    fn is_native(&self) -> bool {
        self.track == VoiceDeliveryTrack::NativeIme && self.bound_session_id.is_some()
    }

    #[cfg(test)]
    fn track(&self) -> VoiceDeliveryTrack {
        self.track
    }

    fn try_commit(&mut self, final_text: &str) -> Result<bool, String> {
        if self.track != VoiceDeliveryTrack::NativeIme {
            return Ok(false);
        }
        let (Some(bridge), Some(sid)) = (self.bridge.as_ref(), self.bound_session_id) else {
            self.track = VoiceDeliveryTrack::Clipboard;
            return Ok(false);
        };
        if final_text.is_empty() {
            return Ok(true);
        }
        // Chromium/Electron 等宿主的 TSF SetText 会截断多行文本，降级交由剪贴板粘贴完整内容。
        if final_text.contains('\n') || final_text.contains('\r') {
            self.track = VoiceDeliveryTrack::Clipboard;
            return Ok(false);
        }
        if !bridge.is_ime_session_active_for_foreground(sid, self.target_hwnd) {
            self.track = VoiceDeliveryTrack::Clipboard;
            return Ok(false);
        }
        match bridge.commit_voice_text(sid, final_text) {
            Ok(()) => {
                self.track = VoiceDeliveryTrack::Clipboard;
                Ok(true)
            }
            Err(err) => {
                self.track = VoiceDeliveryTrack::Clipboard;
                Err(err)
            }
        }
    }
}

#[cfg(windows)]
fn deliver_or_fallback(
    job: &Job,
    target: Target,
    text: &str,
    allow_reactivate: bool,
    voice_ime: Option<&mut VoiceImeSession>,
) -> Result<bool, String> {
    let delivered = delivered_text(text);
    if delivered.trim().is_empty() {
        return Err("没有识别到语音".into());
    }
    match target.insert_active(job, delivered, allow_reactivate, voice_ime) {
        Ok(()) => Ok(true),
        Err(err) => fallback_to_clipboard(job, delivered, &err),
    }
}

#[cfg(windows)]
pub(crate) fn probe_target_editability(target: Target) -> Option<bool> {
    let (check, _) = probe_target_uia(target).ok()?;
    if check.is_sensitive {
        return Some(false);
    }
    check.editable
}

fn is_terminal_app_name(name: &str) -> bool {
    crate::scene_apps::resolve_app_scene(name, None) == "终端"
}

fn target_is_terminal_app_candidates(candidates: &[String]) -> bool {
    candidates.iter().any(|cand| is_terminal_app_name(cand))
}

fn target_is_sensitive_app_candidates(candidates: &[String]) -> bool {
    candidates.iter().any(|cand| crate::context::sensitive(cand))
}

/// 剪贴板恢复前的归属与并发裁决（纯函数，供即时恢复与迟到善后共用）：
/// 仅当序列号确实发生变化且稳定、本程序未发起其他剪贴板事务、用户仍在原目标窗口且未按下 Ctrl、
/// 且剪贴板所有者未归属其他无关进程时才允许恢复；任一条件拿不准就不恢复，避免覆盖用户随后复制的新内容。
fn should_restore_clipboard_backup(
    seq_changed: bool,
    seq_stable: bool,
    epoch_unchanged: bool,
    same_foreground_window: bool,
    ctrl_pressed: bool,
    owner_pid: Option<u32>,
    target_pid: u32,
) -> bool {
    if !seq_changed || !seq_stable || !epoch_unchanged || !same_foreground_window || ctrl_pressed {
        return false;
    }
    match owner_pid {
        Some(pid) if pid != 0 && target_pid != 0 => pid == target_pid,
        _ => true,
    }
}

#[cfg(windows)]
fn clipboard_owner_pid() -> Option<u32> {
    use windows_nsh::Win32::System::DataExchange::GetClipboardOwner;
    let owner = unsafe { GetClipboardOwner() }.ok()?;
    if owner.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(owner, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

#[cfg(windows)]
fn spawn_late_clipboard_restore(
    target: Target,
    seq_before: u32,
    expected_epoch: u64,
    backup: crate::windows_native::ClipboardBackup,
) {
    use windows_nsh::Win32::System::DataExchange::GetClipboardSequenceNumber;
    const LATE_WATCH_LIMIT: Duration = Duration::from_millis(1000);
    const LATE_WATCH_POLL: Duration = Duration::from_millis(20);
    const LATE_SETTLE_WAIT: Duration = Duration::from_millis(20);

    let _ = std::thread::Builder::new()
        .name("sayit-clip-restore".into())
        .spawn(move || {
            let deadline = Instant::now() + LATE_WATCH_LIMIT;
            while Instant::now() < deadline {
                if crate::windows_native::clipboard_op_epoch() != expected_epoch {
                    return;
                }
                let ctrl_down = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } < 0;
                let same_fg = Target::foreground().is_some_and(|now| now.same_window(target));
                if ctrl_down || !same_fg {
                    return;
                }
                let seq_now = unsafe { GetClipboardSequenceNumber() };
                if seq_now != seq_before {
                    std::thread::sleep(LATE_SETTLE_WAIT);
                    let seq_seen = unsafe { GetClipboardSequenceNumber() };
                    let res = crate::windows_native::try_restore_clipboard_if_epoch(
                        expected_epoch,
                        backup,
                        || {
                            let seq_final = unsafe { GetClipboardSequenceNumber() };
                            let still_fg =
                                Target::foreground().is_some_and(|now| now.same_window(target));
                            let ctrl_now =
                                unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } < 0;
                            should_restore_clipboard_backup(
                                seq_final != seq_before,
                                seq_final == seq_seen,
                                true,
                                still_fg,
                                ctrl_now,
                                clipboard_owner_pid(),
                                target.process,
                            )
                        },
                    );
                    if let Err(err) = res {
                        crate::settings_ext::record_bg_diag(
                            "clipboard",
                            &format!("late selection restore failed: {err}"),
                        );
                    }
                    return;
                }
                std::thread::sleep(LATE_WATCH_POLL);
            }
        });
}

/// 浏览器 / Electron / PDF 等应用常不暴露 UIA TextPattern，在显式触发助手提问/选区编辑时
/// 退回瞬态 `Ctrl+C` 抓取选区并在读取后立即恢复原剪贴板：
/// - 统一拒绝向敏感软件、终端、密码框或 UIA 探测失败的目标发 `Ctrl+C`；
/// - 备份到快速恢复全程持有 `CLIPBOARD_RESTORE` 互斥锁，超时或取消后交由有上限善后线程留意迟到复制，不阻塞录音开始。
#[cfg(windows)]
fn capture_selection_via_clipboard(
    target: Target,
    cancel: &crate::cancellation::CancellationFlag,
) -> Option<String> {
    use windows_nsh::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    };
    use windows_nsh::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows_nsh::Win32::System::Ole::CF_UNICODETEXT;
    use windows_nsh::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_CONTROL};

    if target == Target::empty()
        || !Target::foreground().is_some_and(|now| now.same_window(target))
        || cancel.load(Ordering::Acquire)
    {
        return None;
    }
    let cands = target.app_candidates();
    if target_is_sensitive_app_candidates(&cands) || target_is_terminal_app_candidates(&cands) {
        return None;
    }
    let read_clip_text = || -> Option<String> {
        unsafe {
            let mut opened = false;
            for _ in 0..5 {
                if OpenClipboard(None).is_ok() {
                    opened = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if !opened {
                return None;
            }
            let result = GetClipboardData(u32::from(CF_UNICODETEXT.0))
                .ok()
                .and_then(|handle| {
                    let hglobal = windows_nsh::Win32::Foundation::HGLOBAL(handle.0);
                    let ptr = GlobalLock(hglobal) as *const u16;
                    if ptr.is_null() {
                        return None;
                    }
                    let mut len = 0usize;
                    while *ptr.add(len) != 0 && len < 65_536 {
                        len += 1;
                    }
                    let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                    let _ = GlobalUnlock(hglobal);
                    Some(text)
                });
            let _ = CloseClipboard();
            result
        }
    };
    let tx = crate::windows_native::begin_clipboard_transaction();
    let backup = tx.capture_snapshot().ok()?;
    let seq_before = unsafe { GetClipboardSequenceNumber() };
    // 等待用户松开可能干扰 Ctrl+C 的 Alt/Shift/Win 修饰键；焦点改变或取消则不发 Ctrl+C。
    if target.wait_ready(cancel).is_err() {
        return None;
    }
    // 发 Ctrl+C 前再次确认未切窗且焦点非密码框，避免 wait_ready 期间切入受保护控件。
    let Ok((recheck, _)) = probe_target_uia_any(target) else {
        return None;
    };
    if recheck.is_sensitive {
        return None;
    }
    let vk_c = VIRTUAL_KEY(b'C' as u16);
    let inputs = [
        (VK_CONTROL, Default::default()),
        (vk_c, Default::default()),
        (vk_c, KEYEVENTF_KEYUP),
        (VK_CONTROL, KEYEVENTF_KEYUP),
    ]
    .map(|(vk, flags)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(160);
    let mut seq_seen = seq_before;
    while Instant::now() < deadline {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let now = unsafe { GetClipboardSequenceNumber() };
        if now != seq_before {
            seq_seen = now;
            break;
        }
        std::thread::sleep(Duration::from_millis(12));
    }
    let cancelled = cancel.load(Ordering::Acquire);
    let seq_after = unsafe { GetClipboardSequenceNumber() };
    let changed = seq_after != seq_before;
    if !changed {
        // 超时或取消时尚未观测到复制完成：先释放互斥锁避免阻塞录音与其他剪贴板操作，
        // 交由有上限善后线程继续留意目标窗口的迟到复制并安全恢复原剪贴板。
        let epoch = tx.epoch();
        drop(tx);
        spawn_late_clipboard_restore(target, seq_before, epoch, backup);
        return None;
    }
    if seq_seen == seq_before {
        seq_seen = seq_after;
    }
    let captured = (!cancelled).then(read_clip_text).flatten();
    let seq_before_restore = unsafe { GetClipboardSequenceNumber() };
    let same_fg = Target::foreground().is_some_and(|now| now.same_window(target));
    let ctrl_down = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } < 0;
    if should_restore_clipboard_backup(
        true,
        seq_before_restore == seq_seen,
        true,
        same_fg,
        ctrl_down,
        clipboard_owner_pid(),
        target.process,
    ) && let Err(err) = tx.restore_snapshot(backup)
    {
        crate::settings_ext::record_bg_diag(
            "clipboard",
            &format!("selection restore failed: {err}"),
        );
    }
    captured.filter(|s| !s.trim().is_empty())
}

#[cfg(windows)]
fn send_shift_left_steps(steps: usize) -> bool {
    use windows_nsh::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_EXTENDEDKEY, VK_LEFT};
    if steps == 0 || steps > 1000 {
        return false;
    }
    let make_key = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let shift_down = [make_key(VK_SHIFT, Default::default())];
    if unsafe { SendInput(&shift_down, size_of::<INPUT>() as i32) } != 1 {
        return false;
    }
    let mut ok = true;
    let mut remaining = steps;
    while remaining > 0 {
        let batch = remaining.min(32);
        let mut events = Vec::with_capacity(batch * 2);
        for _ in 0..batch {
            events.push(make_key(VK_LEFT, KEYEVENTF_EXTENDEDKEY));
            events.push(make_key(VK_LEFT, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP));
        }
        let sent = unsafe { SendInput(&events, size_of::<INPUT>() as i32) } as usize;
        if sent != events.len() {
            ok = false;
            break;
        }
        remaining -= batch;
    }
    let shift_up = [make_key(VK_SHIFT, KEYEVENTF_KEYUP)];
    let _ = unsafe { SendInput(&shift_up, size_of::<INPUT>() as i32) };
    ok
}

#[cfg(windows)]
fn send_right_collapse() {
    use windows_nsh::Win32::UI::Input::KeyboardAndMouse::{KEYEVENTF_EXTENDEDKEY, VK_RIGHT};
    let make_key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_RIGHT,
                dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let events = [
        make_key(KEYEVENTF_EXTENDEDKEY),
        make_key(KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
    ];
    let _ = unsafe { SendInput(&events, size_of::<INPUT>() as i32) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum UiaSelectionRead {
    Selected(String),
    /// 系统接口明确报告当前无选中文字。
    Empty,
    /// 控件未暴露选区接口或读取失败。
    Unavailable,
}

/// 智能助手提问捕获选区的策略裁决：
/// - 敏感软件或密码框直接拦截并标记敏感；
/// - 非敏感时优先采用 UIA/只读控件读到的选区；
/// - 系统接口明确报告「没有选中文字」时不发 Ctrl+C，按无选区继续；
/// - 终端类程序与 UIA 探测失败（无法排除密码框）时同样绝不发 Ctrl+C。
fn resolve_ask_selection_decision(
    sensitive_app: bool,
    terminal_app: bool,
    probe_ok: bool,
    is_sensitive: bool,
    uia_read: UiaSelectionRead,
    fallback_copy: impl FnOnce() -> Option<String>,
) -> (bool, String) {
    if sensitive_app || is_sensitive {
        return (true, String::new());
    }
    match uia_read {
        UiaSelectionRead::Selected(text) => (false, text),
        UiaSelectionRead::Empty => (false, String::new()),
        UiaSelectionRead::Unavailable => {
            if !probe_ok || terminal_app {
                return (false, String::new());
            }
            let copied = fallback_copy()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_default();
            (false, copied)
        }
    }
}

#[cfg(windows)]
pub fn assistant(
    mut job: Job,
    target: Target,
    tab: usize,
    previous: Option<Previous>,
    track: bool,
) -> Result<Event, String> {
    use engine::Task;
    let task = Task::assistant(tab).ok_or("未知助手操作")?;
    if !(task == Task::Ask && target == Target::empty())
        && !Target::foreground().is_some_and(|now| now.same_window(target))
    {
        return Err("输入焦点已改变".into());
    }
    let _ime_suppression = VoiceImeSuppressionGuard::enter();
    let cancelled = || job.cancel.load(Ordering::Acquire);

    if task == Task::Ask {
        // 零延迟立即开麦，后台线程并行抓取选区与敏感态；若主流程提前失败或取消，Drop 守卫立即终止并回收线程。
        let bg_cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        let job_cancel = job.cancel.clone();
        let worker_cancel = bg_cancel.clone();
        struct BgSelectionGuard {
            cancel: std::sync::Arc<crate::cancellation::CancellationFlag>,
            handle: Option<std::thread::JoinHandle<(bool, String)>>,
        }
        impl BgSelectionGuard {
            fn join(mut self) -> (bool, String) {
                self.handle
                    .take()
                    .and_then(|h| h.join().ok())
                    .unwrap_or((false, String::new()))
            }
        }
        impl Drop for BgSelectionGuard {
            fn drop(&mut self) {
                self.cancel.store(true, Ordering::Release);
                if let Some(h) = self.handle.take() {
                    let _ = h.join();
                }
            }
        }
        let bg_guard = BgSelectionGuard {
            cancel: bg_cancel.clone(),
            handle: std::thread::Builder::new()
                .name("sayit-ask-selection".into())
                .spawn(move || -> (bool, String) {
                    if worker_cancel.load(Ordering::Acquire)
                        || job_cancel.load(Ordering::Acquire)
                        || target == Target::empty()
                    {
                        return (false, String::new());
                    }
                    let cands = target.app_candidates();
                    let sensitive_app = target_is_sensitive_app_candidates(&cands);
                    if sensitive_app {
                        return (true, String::new());
                    }
                    let terminal_app = target_is_terminal_app_candidates(&cands);
                    let uia_probe = probe_target_uia_any(target);
                    let (probe_ok, is_sensitive, uia_read) = match uia_probe {
                        Ok((check, session)) => {
                            let read = if check.is_sensitive {
                                UiaSelectionRead::Unavailable
                            } else if let Some((_, field, _)) = session.as_ref() {
                                match Selection::read(field) {
                                    Ok(sel) if !sel.text.trim().is_empty() => {
                                        UiaSelectionRead::Selected(sel.text)
                                    }
                                    Ok(_) => UiaSelectionRead::Empty,
                                    Err(_) => UiaSelectionRead::Unavailable,
                                }
                            } else {
                                UiaSelectionRead::Unavailable
                            };
                            (true, check.is_sensitive, read)
                        }
                        Err(_) => (false, false, UiaSelectionRead::Unavailable),
                    };
                    resolve_ask_selection_decision(
                        sensitive_app,
                        terminal_app,
                        probe_ok,
                        is_sensitive,
                        uia_read,
                        || {
                            if worker_cancel.load(Ordering::Acquire)
                                || job_cancel.load(Ordering::Acquire)
                            {
                                return None;
                            }
                            capture_selection_via_clipboard(target, &worker_cancel)
                        },
                    )
                })
                .ok(),
        };
        let voice = job.run_voice()?;
        let (is_sensitive, selected_text) = bg_guard.join();
        if is_sensitive {
            let _ = job.tx.send(Event::SensitiveSession);
        }
        let spoken = match voice {
            engine::intent::Output::IdleStopped(text) => {
                return Ok(Event::IdleStopped { text });
            }
            other => other.text()?,
        };
        if spoken.trim().is_empty() {
            return Err("没有识别到语音".into());
        }
        if cancelled() {
            return Err("已取消处理".into());
        }
        let (question, _) = Task::Ask.input(selected_text, spoken);
        let screen =
            crate::context::screen_target_from_hwnd(target.window as isize, current_cursor_pos());
        let target_cands = target.app_candidates();
        let target_cand_refs: Vec<&str> = target_cands.iter().map(String::as_str).collect();
        let ask_svc = job.settings.service(Task::Ask);
        let want_vision =
            !is_sensitive && ask_svc.is_some_and(|svc| job.settings.screen_vision_authorized(svc));
        let precaptured = screen.as_ref().and_then(|st| {
            let allow =
                want_vision && !job.settings.screen_target_blocked(st, &target_cand_refs);
            allow
                .then(|| crate::context::capture_screen_data_url(st).ok().flatten())
                .flatten()
        });
        let screen_text = if !is_sensitive && !want_vision {
            ask_svc.and_then(|svc| {
                screen.as_ref().and_then(|st| {
                    crate::context::capture_ask_screen_text(
                        &job.settings,
                        svc,
                        st,
                        &target_cand_refs,
                    )
                })
            })
        } else {
            None
        };
        let insert = (target != Target::empty())
            .then(|| capture_verified_for_target(target))
            .flatten();
        let _ = job.tx.send(Event::AskTargets {
            screen,
            insert,
            precaptured,
            screen_text,
        });
        return Ok(Event::Assistant(engine::intent::AssistantOutput::Ask(
            question,
        )));
    }

    if task == Task::Translate {
        let (check, session) = probe_target_uia(target)?;
        validate_injection_target(check)?;
        let initial_sel = session
            .as_ref()
            .and_then(|(_, field, _)| Selection::read(field).ok());
        let anchor = session.as_ref().filter(|_| track).and_then(|(_, field, _)| {
            Anchor::read(field, target, &initial_sel.as_ref()?.range)
        });
        let spoken = match job.run_voice()? {
            engine::intent::Output::IdleStopped(text) => {
                return Ok(Event::IdleStopped { text });
            }
            other => other.text()?,
        };
        if spoken.trim().is_empty() {
            return Err("没有识别到语音".into());
        }
        if cancelled() {
            return Err("已取消处理".into());
        }
        let (text, command) = Task::Translate.input(String::new(), spoken);
        job.command = command;
        let result = job.transform(Task::Translate, &text)?;
        if result.trim().is_empty() {
            return Err("模型没有返回文字".into());
        }
        job.tx
            .send(Event::Processing(engine::Stage::Output))
            .map_err(|e| e.to_string())?;
        if deliver_or_fallback(&job, target, &result, false, None)? && track {
            remember(&job, target, anchor, delivered_text(&result))?;
        }
        return Ok(Event::Complete(Ok(result)));
    }

    // Task::Edit：优先读 UIA 选区/上次输入锚点；网页/Electron/PDF 或无 TextPattern 编辑器走 Ctrl+C 与 Shift+Left 回选，只读场景流式展示到回答窗。
    let edit_cands = target.app_candidates();
    if target_is_sensitive_app_candidates(&edit_cands) {
        return Err("当前输入框为受保护区域，已取消选区编辑".into());
    }
    let uia_probe = probe_target_uia_any(target)
        .map_err(|_| "无法确认当前输入框安全状态，已取消选区编辑".to_owned())?;
    if uia_probe.0.is_sensitive {
        return Err("当前输入框为受保护区域，已取消选区编辑".into());
    }
    let check_editable = uia_probe.0.editable != Some(false);
    let session = uia_probe.1;
    let uia_initial = session
        .as_ref()
        .and_then(|(_, field, _)| Selection::read(field).ok());
    let has_uia_editable_selection = check_editable
        && session.is_some()
        && uia_initial
            .as_ref()
            .is_some_and(|sel| !sel.text.trim().is_empty());
    let has_prior_anchor = check_editable
        && session.is_some()
        && uia_initial.as_ref().is_some_and(|sel| sel.text.is_empty())
        && previous.is_some()
        && session.as_ref().is_some_and(|(_, field, _)| {
            previous
                .as_ref()
                .unwrap()
                .before(target, field, uia_initial.as_ref().unwrap())
                .is_ok()
        });

    if !has_uia_editable_selection && !has_prior_anchor {
        let initial_insert = check_editable
            .then(|| capture_verified_for_target(target))
            .flatten();
        let initial_clip = uia_initial
            .as_ref()
            .filter(|sel| !sel.text.trim().is_empty())
            .map(|sel| sel.text.clone())
            .or_else(|| capture_selection_via_clipboard(target, &job.cancel));
        let reselect_prev = (initial_clip.is_none() && check_editable)
            .then(|| {
                previous.as_ref().filter(|p| {
                    p.target.same_window(target) && {
                        let steps = p
                            .text
                            .replace("\r\n", "\n")
                            .replace('\r', "\n")
                            .chars()
                            .count();
                        steps > 0 && steps <= 1000
                    }
                })
            })
            .flatten();
        if initial_clip.is_none() && reselect_prev.is_none() {
            return Err(NO_SELECTION.into());
        }
        let spoken = match job.run_voice()? {
            engine::intent::Output::IdleStopped(text) => {
                return Ok(Event::IdleStopped { text });
            }
            other => other.text()?,
        };
        if spoken.trim().is_empty() {
            return Err("没有识别到语音".into());
        }
        if cancelled() {
            return Err("已取消处理".into());
        }
        let clip_selected = if let Some(sel) = initial_clip {
            sel
        } else if let Some(prev) = reselect_prev {
            // 说完松开修饰键后再回选上次输入，避免与按住说话热键冲突；失败或内容不符时仅在仍属原窗口时收拢选区。
            if !Target::foreground().is_some_and(|now| now.same_window(target)) {
                return Err(MOVED.into());
            }
            if let Ok((recheck, _)) = probe_target_uia(target)
                && (recheck.is_sensitive || recheck.editable == Some(false))
            {
                return Err(MOVED.into());
            }
            let expected = prev.text.replace("\r\n", "\n").replace('\r', "\n");
            let steps = expected.chars().count();
            if steps == 0 || steps > 1000 || target.wait_ready(&job.cancel).is_err() {
                return Err(MOVED.into());
            }
            let sent_all = send_shift_left_steps(steps);
            std::thread::sleep(Duration::from_millis(60 + (steps as u64 / 4).min(200)));
            let readback = if sent_all {
                capture_selection_via_clipboard(target, &job.cancel)
                    .unwrap_or_default()
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
            } else {
                String::new()
            };
            if sent_all && readback == expected {
                readback
            } else {
                if Target::foreground().is_some_and(|now| now.same_window(target)) {
                    send_right_collapse();
                }
                return Err(MOVED.into());
            }
        } else {
            return Err(NO_SELECTION.into());
        };
        let _ = job.tx.send(Event::RawRecognized(clip_selected.clone()));
        let (text, command) = Task::Edit.input(clip_selected, spoken);
        if !check_editable {
            let screen = crate::context::screen_target_from_hwnd(
                target.window as isize,
                current_cursor_pos(),
            );
            let _ = job.tx.send(Event::AskTargets {
                screen,
                insert: None,
                precaptured: None,
                screen_text: None,
            });
            return Ok(Event::Assistant(
                engine::intent::AssistantOutput::EditStream {
                    selection: text,
                    command,
                },
            ));
        }
        job.command = command.clone();
        let result = job.transform(Task::Edit, &text)?;
        let delivered = delivered_text(&result);
        if delivered.trim().is_empty() {
            return Err("模型没有返回文字".into());
        }
        if Target::foreground().is_some_and(|now| now.same_window(target)) {
            job.tx
                .send(Event::Processing(engine::Stage::Output))
                .map_err(|e| e.to_string())?;
            if deliver_or_fallback(&job, target, delivered, false, None)? && track {
                remember(&job, target, None, delivered)?;
            }
            return Ok(Event::Complete(Ok(result)));
        }
        let screen =
            crate::context::screen_target_from_hwnd(target.window as isize, current_cursor_pos());
        let insert = initial_insert;
        let _ = job.tx.send(Event::AskTargets {
            screen,
            insert,
            precaptured: None,
            screen_text: None,
        });
        return Ok(Event::Assistant(
            engine::intent::AssistantOutput::EditResult {
                selection: text,
                command,
                text: result,
            },
        ));
    }

    let session = session.ok_or(NO_SELECTION)?;
    let (client, field, _) = &session;
    let initial = uia_initial.ok_or(NO_SELECTION)?;
    if !initial.text.is_empty() && initial.text.trim().is_empty() {
        return Err(NO_SELECTION.into());
    }
    let prior = if initial.text.is_empty() {
        Some(
            previous
                .as_ref()
                .ok_or(NO_SELECTION)?
                .before(target, field, &initial)?,
        )
    } else {
        None
    };
    let source = prior.as_ref().unwrap_or(&initial);
    let anchor = if track {
        Anchor::read(field, target, &source.range)
    } else {
        None
    };
    let initial_insert = capture_verified_from_field(target, field, Some(&initial));
    let spoken = match job.run_voice()? {
        engine::intent::Output::IdleStopped(text) => {
            return Ok(Event::IdleStopped { text });
        }
        other => other.text()?,
    };
    if spoken.trim().is_empty() {
        return Err("没有识别到语音".into());
    }
    if cancelled() {
        return Err("已取消处理".into());
    }
    let _ = job.tx.send(Event::RawRecognized(source.text.clone()));
    let (text, command) = Task::Edit.input(source.text.clone(), spoken);
    job.command = command.clone();
    let result = job.transform(Task::Edit, &text)?;
    let delivered = delivered_text(&result);
    if delivered.trim().is_empty() {
        return Err("模型没有返回文字".into());
    }
    job.tx
        .send(Event::Processing(engine::Stage::Output))
        .map_err(|e| e.to_string())?;
    let focused = || {
        focus_field(client, target).is_some_and(|now| unsafe {
            client
                .CompareElements(field, &now)
                .is_ok_and(|v| v.as_bool())
        })
    };
    let write = || -> Result<(), String> {
        let current = focus_field(client, target).ok_or("无法确认原输入框")?;
        if !unsafe { client.CompareElements(field, &current) }.is_ok_and(|v| v.as_bool())
            || !initial.unchanged(&current)
        {
            return Err("选区或输入框已改变".into());
        }
        if cancelled() {
            return Err("已取消处理".into());
        }
        if let Some(prior) = &prior {
            let verified = previous.as_ref().ok_or(NO_SELECTION)?.before(
                target,
                &current,
                &Selection::read(&current)?,
            )?;
            if verified.text != prior.text || !initial.unchanged(&current) || !focused() {
                return Err(MOVED.into());
            }
            target.wait_ready(&job.cancel)?;
            unsafe { verified.range.Select() }.map_err(|_| "无法选中上次输入")?;
            let out = target.insert_checked(&job, delivered, || {
                verified.unchanged(&current) && focused()
            });
            if out.is_err()
                && Target::foreground().is_some_and(|now| now.same_window(target))
                && verified.unchanged(&current)
                && focused()
            {
                let _ = unsafe { initial.range.Select() };
            }
            return out;
        }
        target.insert_checked(&job, delivered, || initial.unchanged(&current) && focused())
    };
    match write() {
        Ok(()) => {
            if track {
                remember(&job, target, anchor, delivered)?;
            }
            Ok(Event::Complete(Ok(result)))
        }
        Err(_) => {
            let screen = crate::context::screen_target_from_hwnd(
                target.window as isize,
                current_cursor_pos(),
            );
            let insert = initial_insert;
            let _ = job.tx.send(Event::AskTargets {
                screen,
                insert,
                precaptured: None,
                screen_text: None,
            });
            Ok(Event::Assistant(
                engine::intent::AssistantOutput::EditResult {
                    selection: text,
                    command,
                    text: result,
                },
            ))
        }
    }
}

// 只使用已验证编辑框的可见文字范围，不回退到剪贴板、全窗口或截图。
#[cfg(windows)]
fn visible_text(field: &IUIAutomationElement, budget: usize) -> Option<String> {
    unsafe {
        let ranges = field
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()?
            .GetVisibleRanges()
            .ok()?;
        let mut output = String::new();
        let mut remaining = budget;
        for i in 0..ranges.Length().ok()?.min(8) {
            if remaining == 0 {
                break;
            }
            let range = ranges.GetElement(i).ok()?;
            let raw = range.GetText(remaining as i32 + 1).ok()?;
            // 截断可能把敏感字段切成无法识别的片段，整段放弃。
            if raw.as_wide().len() > remaining {
                return None;
            }
            let text = String::from_utf16(raw.as_wide()).ok()?;
            if text.is_empty() {
                continue;
            }
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(&text);
            remaining = budget.checked_sub(output.encode_utf16().count())?;
        }
        Some(output)
    }
}

// 只传递窗口和控件身份，UIA 接口始终留在创建它的线程。
// 目标程序不响应 PrintWindow 时，下一次听写跳过 OCR，避免堆积等待线程。
#[cfg(windows)]
struct WindowRead {
    result: std::sync::mpsc::Receiver<Result<crate::context::WindowOcrStage, &'static str>>,
    ready_cache: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    plugin_ocr: Option<crate::engine::cloud::PluginOcrSpec>,
    deadline: std::time::Instant,
    _active: std::sync::Arc<()>,
}

#[cfg(windows)]
impl WindowRead {
    fn try_ready(&self) -> Option<String> {
        self.ready_cache.lock().ok().and_then(|g| g.clone())
    }
    fn start(job: &Job, expected: VerifiedInputTarget) -> Result<Self, String> {
        static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let (tx, result) = std::sync::mpsc::channel();
        let ready_cache = std::sync::Arc::new(std::sync::Mutex::new(None));
        let cache_tx = ready_cache.clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let active = std::sync::Arc::new(());
        let session = std::sync::Arc::downgrade(&active);
        let plugin_ocr = job
            .settings
            .selected_plugin_ocr_cancellable(job.credentials.as_deref(), &job.cancel)?;
        let defer_plugin = plugin_ocr.is_some();
        let cancel = job.cancel.clone();
        std::thread::Builder::new()
            .name("sayit-window-text".into())
            .spawn(move || {
                let pending = || {
                    session.strong_count() != 0
                        && !cancel.load(Ordering::Acquire)
                        && std::time::Instant::now() < deadline
                };
                let valid = || {
                    pending()
                        && verify_live_target(
                            &expected,
                            &probe_live_target(&expected),
                            false,
                            false,
                        )
                        .is_ok()
                        && Target::foreground()
                            .is_some_and(|now| now.same_window(expected.target))
                        && pending()
                };
                let read = match BUSY.try_lock() {
                    Ok(_guard) => crate::context::capture_or_recognize_window_cancellable(
                        expected.target.window as isize,
                        &expected.app_name,
                        defer_plugin,
                        &cancel,
                        valid,
                    ),
                    Err(_) => Err("文字识别仍忙，已跳过本次看屏识词"),
                };
                if pending() {
                    if let Ok(crate::context::WindowOcrStage::Ready(Some(ref text))) = read
                        && let Ok(mut guard) = cache_tx.lock()
                    {
                        *guard = Some(text.clone());
                    }
                    let _ = tx.send(read);
                }
            })
            .map_err(|_| "无法启动看屏识词".to_owned())?;
        Ok(Self {
            result,
            ready_cache,
            plugin_ocr,
            deadline,
            _active: active,
        })
    }

    fn collect(&self, job: &Job) -> Result<Option<String>, String> {
        while !job.cancel.load(Ordering::Acquire) && !job.stop.skip.load(Ordering::Acquire) {
            let remaining = self
                .deadline
                .saturating_duration_since(std::time::Instant::now());
            match self
                .result
                .recv_timeout(remaining.min(std::time::Duration::from_millis(50)))
            {
                Ok(Ok(crate::context::WindowOcrStage::Ready(text))) => return Ok(text),
                Ok(Ok(crate::context::WindowOcrStage::DeferredPlugin { native, image })) => {
                    if job.stop.skip.load(Ordering::Acquire) {
                        return Ok(native.format_non_empty(&[]));
                    }
                    let Some(spec) = self.plugin_ocr.as_ref() else {
                        return Ok(native.format_non_empty(&[]));
                    };
                    return crate::context::finalize_plugin_window_ocr(
                        spec,
                        &native,
                        &image,
                        &job.cancel,
                        |notice| {
                            let _ = job.tx.send(Event::Notice(notice));
                        },
                    )
                    .map_err(String::from);
                }
                Ok(Err(err)) => return Err(err.into()),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !remaining.is_zero() => continue,
                Err(_) => return Err("窗口文字识别未及时完成，已跳过看屏识词".into()),
            }
        }
        Ok(None)
    }
}

#[cfg(windows)]
pub fn run(
    mut job: Job,
    target: Target,
    origin: Origin,
    auto_enter: bool,
    track: bool,
    profile_id: Option<String>,
    trace: Option<crate::engine::trace::Trace>,
) -> Result<Event, String> {
    let _ime_suppression = VoiceImeSuppressionGuard::enter();
    let no_target_window = target.window == 0;
    let own_window = !no_target_window && target.is_own_process();
    let same_target = !no_target_window && Target::foreground().is_some_and(|now| now.same_window(target));
    let (initial_inject_check, initial) = match same_target.then(|| probe_target_uia(target).ok()).flatten() {
        Some((check, field)) => (Some(check), field),
        None => (None, None),
    };
    // 本进程主窗口内输入不读取自身窗口上下文或应用外部场景规则。
    let app = (!own_window).then(|| target.app_name()).flatten();
    let app_candidates_owned: Vec<String> = (!own_window && !no_target_window)
        .then(|| target.app_candidates())
        .unwrap_or_default();
    let app_candidates_refs: Vec<&str> = app_candidates_owned.iter().map(String::as_str).collect();
    let target_is_sensitive = initial_inject_check.is_some_and(|c| c.is_sensitive)
        || (!own_window
            && app_candidates_refs
                .iter()
                .any(|cand| crate::context::sensitive(cand)));
    if target_is_sensitive {
        // 密码框、受保护输入框及敏感软件绝不落盘听写历史、录音与统计（对齐主分支 dictation.rs:1266）。
        job.settings.history = false;
        job.settings.save_history = false;
        let _ = job.tx.send(Event::SensitiveSession);
    }
    let allow_native_ime = !no_target_window
        && !own_window
        && !target_is_sensitive
        && !matches!(origin, Origin::Orb | Origin::Shake | Origin::Rapid);
    let mut voice_ime = VoiceImeSession::new(
        crate::ime_panel::active_commit_bridge(),
        (!no_target_window).then_some(target.window as u64),
        allow_native_ime,
    );
    let matched_profile = if let Some(pid) = profile_id.as_deref() {
        match job
            .settings
            .select_dictation_profile_any(Some(pid), &app_candidates_refs)
            .cloned()
        {
            Some(found) => Some(found),
            // 失效或已停用方案的专属快捷键直接静默忽略，不回落全局默认听写（对齐主分支 dictation.rs:182-193）。
            None => return Err("已取消处理".into()),
        }
    } else {
        job.settings
            .select_dictation_profile_any(None, &app_candidates_refs)
            .cloned()
    };
    if let Some(profile) = &matched_profile {
        job.settings.apply_dictation_profile(profile);
    }
    let _ = job.tx.send(Event::EffectivePasteMode(job.settings.paste));
    job.settings
        .check_source(job.page, &job.source)
        .map_err(String::from)?;
    let orb_driven = matches!(origin, Origin::Orb | Origin::Shake | Origin::Rapid)
        || (origin == Origin::Shortcut && job.settings.orb.enabled);
    job.settings.auto_intent &= !orb_driven && job.settings.intent_scope.active();
    if !app_candidates_refs.is_empty() {
        if job.settings.polish {
            job.settings.apply_scene_any(&app_candidates_refs);
        }
        let force_intent = matched_profile.as_ref().and_then(|p| p.auto_intent) == Some(true);
        let force_context = matched_profile.as_ref().and_then(|p| p.screen_context) == Some(true);
        if (!force_intent
            && app_candidates_refs
                .iter()
                .any(|c| job.settings.intent_scope.ignores(c)))
            || (!force_context
                && app_candidates_refs
                    .iter()
                    .any(|c| job.settings.context_blocked(c)))
            || app_candidates_refs
                .iter()
                .any(|c| crate::context::sensitive(c))
        {
            job.settings.auto_intent = false;
        }
    } else {
        job.settings.auto_intent = false;
    }
    let job = &job;
    let selection = initial
        .as_ref()
        .and_then(|(_, field, _)| Selection::read_for_intent(field).ok());
    let selection_truncated = selection.as_ref().is_some_and(|s| s.truncated);
    let anchor = initial
        .as_ref()
        .filter(|_| track)
        .and_then(|(_, field, _)| Anchor::read(field, target, &selection.as_ref()?.range));
    let matched = || {
        initial.as_ref().and_then(|(client, first, _)| {
            focus_field(client, target).filter(|last| unsafe {
                client
                    .CompareElements(first, last)
                    .is_ok_and(|v| v.as_bool())
            })
        })
    };
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let valid_window = || {
        Target::foreground().is_some_and(|now| now.same_window(target))
            && !job.cancel.load(Ordering::Acquire)
    };
    let valid_field = || {
        let field = matched()?;
        (valid_window()
            && selection.as_ref().is_none_or(|sel| sel.unchanged(&field)))
        .then_some(field)
    };
    let selected = selection
        .as_ref()
        .filter(|s| job.settings.auto_intent && !s.text.trim().is_empty());
    let initial_edit_insert = selected.and_then(|sel| {
        initial
            .as_ref()
            .and_then(|(_, field, _)| capture_verified_from_field(target, field, Some(sel)))
    });
    let pending = std::cell::OnceCell::new();
    struct StopFlagGuard(std::sync::Arc<std::sync::atomic::AtomicBool>);
    impl Drop for StopFlagGuard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let dynamic_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _dynamic_stop_guard = StopFlagGuard(dynamic_stop.clone());
    // (at_ms, kind, display_line, raw_content)
    let dynamic_entries: std::sync::Arc<std::sync::Mutex<Vec<(u64, &'static str, String, String)>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let ref_entries: std::sync::Arc<std::sync::Mutex<Vec<crate::context::dynamic::DynamicEntry>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let spoken_timeline: std::sync::Arc<std::sync::Mutex<Vec<(u64, usize)>>> =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let dynamic_started = std::cell::Cell::new(false);
    let session_t0 = Instant::now();
    let permits_dynamic = !own_window
        && !no_target_window
        && !target_is_sensitive
        && job.settings.permits_window_ocr_any(&app_candidates_refs);
    let prepare = || {
        if !permits_dynamic {
            return;
        }
        let Some(name) = app.as_deref() else { return };
        if !dynamic_started.replace(true) {
            let stop_flag = dynamic_stop.clone();
            let cancel_flag = job.cancel.clone();
            let log = dynamic_entries.clone();
            let ref_log = ref_entries.clone();
            let base_target = target;
            let t0 = session_t0;
            let filter_prefs = job.settings.clone();
            let _ = std::thread::Builder::new()
                .name("sayit-dynamic-ctx".into())
                .spawn(move || {
                    use crate::context::dynamic::{
                        DynamicEntry, DynamicKind, PointerGesture, PointerTracker,
                    };
                    let mut tracker = PointerTracker::new(current_cursor_pos().unwrap_or((0, 0)));
                    let mut last_hwnd = base_target.window;
                    let mut last_scroll_hash: u64 = 0;
                    let mut last_pointer = String::new();
                    let mut last_sel = String::new();
                    let mut tick_count: u32 = 0;
                    let allowed_fg = |fg: Target| -> Option<String> {
                        if fg.is_own_process() || fg.window == 0 {
                            return None;
                        }
                        let app_name = fg.app_name()?;
                        let candidates = fg.app_candidates();
                        // 方案级放行仅限起说原窗口，切到其他被拉黑应用时严格按全局黑名单拦截。
                        let is_blocked = |name: &str| {
                            if base_target.window != 0 && fg.same_window(base_target) {
                                filter_prefs.context_blocked(name)
                            } else {
                                filter_prefs.context_blocked_strict(name)
                            }
                        };
                        if is_blocked(&app_name) || candidates.iter().any(|c| is_blocked(c)) {
                            return None;
                        }
                        Some(app_name)
                    };
                    while !stop_flag.load(Ordering::Acquire) && !cancel_flag.load(Ordering::Acquire)
                    {
                        std::thread::sleep(Duration::from_millis(33));
                        if stop_flag.load(Ordering::Acquire) || cancel_flag.load(Ordering::Acquire)
                        {
                            break;
                        }
                        let at_ms = t0.elapsed().as_millis() as u64;
                        tick_count = tick_count.wrapping_add(1);
                        let gesture = current_cursor_pos()
                            .and_then(|(x, y)| tracker.push(at_ms, x, y));
                        let poll_slow = tick_count % 6 == 0;
                        if gesture.is_none() && !poll_slow {
                            continue;
                        }
                        let Some(fg) = Target::foreground() else {
                            continue;
                        };
                        let Some(app_name) = allowed_fg(fg) else {
                            continue;
                        };
                        if let Some((_, kind)) = gesture {
                            let intentional = kind == PointerGesture::Circle;
                            if let Some((pointed, exact)) =
                                crate::pointer::probe_cursor_text_for_foreground(fg.window as isize)
                                && !pointed.trim().is_empty()
                            {
                                let clean_pt = pointed.trim().chars().take(200).collect::<String>();
                                if let Ok(mut rl) = ref_log.lock()
                                    && rl.len() < 16
                                {
                                    rl.push(DynamicEntry {
                                        at_ms,
                                        kind: DynamicKind::Pointer {
                                            text: clean_pt.clone(),
                                            exact,
                                            intentional,
                                        },
                                    });
                                }
                                if intentional || clean_pt != last_pointer {
                                    last_pointer = clean_pt.clone();
                                    let label = if intentional {
                                        format!("绕圈指向：{clean_pt}")
                                    } else {
                                        format!("鼠标指向：{clean_pt}")
                                    };
                                    if let Ok(mut guard) = log.lock()
                                        && guard.len() < 16
                                    {
                                        guard.push((at_ms, "pointer", label, clean_pt));
                                    }
                                }
                            }
                        }
                        if !poll_slow {
                            continue;
                        }
                        let uia_probe = probe_target_uia(fg).ok();
                        let fg_sensitive = uia_probe
                            .as_ref()
                            .map_or(true, |(chk, _)| chk.is_sensitive);
                        if fg.window != last_hwnd {
                            last_hwnd = fg.window;
                            last_scroll_hash = 0;
                            if !fg_sensitive {
                                let mut summary = uia_probe
                                    .as_ref()
                                    .and_then(|(_, f)| f.as_ref())
                                    .and_then(|(_, f, _)| visible_text(f, 400))
                                    .unwrap_or_default();
                                if summary.trim().is_empty() {
                                    summary = crate::context::quick_window_ocr_windows(fg.window as isize)
                                        .unwrap_or_default()
                                        .chars()
                                        .take(400)
                                        .collect();
                                }
                                let trimmed = summary.trim().to_owned();
                                let entry = if trimmed.is_empty() {
                                    format!("切换到窗口：{app_name}")
                                } else {
                                    format!("切换到窗口 {app_name}：{trimmed}")
                                };
                                let raw_key = if trimmed.is_empty() {
                                    app_name.clone()
                                } else {
                                    trimmed
                                };
                                if let Ok(mut guard) = log.lock()
                                    && guard.len() < 16
                                {
                                    guard.push((at_ms, "window", entry, raw_key));
                                }
                            }
                        } else if tick_count % 12 == 0
                            && !fg_sensitive
                            && log.lock().is_ok_and(|g| g.len() < 16)
                        {
                            // 每约 480ms 检测前台窗口视觉滚动变化，内容变动时补充最新视野 OCR。
                            if let Some(h) =
                                crate::context::window_thumbnail_hash_windows(fg.window as isize)
                            {
                                let prev = std::mem::replace(&mut last_scroll_hash, h);
                                if prev != 0
                                    && prev != h
                                    && let Some(scrolled_ocr) =
                                        crate::context::quick_window_ocr_windows(fg.window as isize)
                                {
                                    let excerpt: String = scrolled_ocr.chars().take(400).collect();
                                    if let Ok(mut guard) = log.lock()
                                        && guard.len() < 16
                                        && !guard.iter().any(|(_, _, _, raw)| raw == &excerpt)
                                    {
                                        guard.push((
                                            at_ms,
                                            "scroll",
                                            format!("页面滚动后可见内容：{excerpt}"),
                                            excerpt,
                                        ));
                                    }
                                }
                            }
                        }
                        if let Some((chk, Some((_, field, _)))) = uia_probe
                            && !chk.is_sensitive
                            && let Ok(sel) = Selection::read(&field)
                        {
                            let s = sel.text.trim().chars().take(200).collect::<String>();
                            if !s.is_empty() && s != last_sel {
                                last_sel = s.clone();
                                if let Ok(mut rl) = ref_log.lock()
                                    && rl.len() < 16
                                {
                                    rl.push(DynamicEntry {
                                        at_ms,
                                        kind: DynamicKind::Selection { text: s.clone() },
                                    });
                                }
                                if let Ok(mut guard) = log.lock()
                                    && guard.len() < 16
                                {
                                    guard.push((
                                        at_ms,
                                        "selection",
                                        format!("选中文字：{s}"),
                                        s,
                                    ));
                                }
                            }
                        }
                    }
                });
        }
        let expected = valid_field()
            .and_then(|field| capture_verified_from_field(target, &field, selection.as_ref()))
            .or_else(|| valid_window().then(|| capture_verified_for_target(target)).flatten());
        let Some(expected) = expected else {
            return;
        };
        if expected.app_name.eq_ignore_ascii_case(name) {
            pending.get_or_init(|| WindowRead::start(job, expected));
        }
    };
    let try_ready_screen = || -> Option<String> {
        let raw = pending
            .get()
            .and_then(|r| r.as_ref().ok())
            .and_then(WindowRead::try_ready)?;
        let redacted = crate::context::window_text_any(
            &job.settings,
            &app_candidates_refs,
            |_| Some(raw.clone()),
        );
        (!redacted.trim().is_empty()).then_some(redacted)
    };
    let note_transcript = |_audio_ms: u64, text: &str| {
        if permits_dynamic && !text.trim().is_empty() {
            // 统一采用墙钟 session_t0，与 PointerTracker 指向事件处于同一时钟基准。
            let wall_ms = session_t0.elapsed().as_millis() as u64;
            if let Ok(mut tl) = spoken_timeline.lock()
                && tl.len() < 256
            {
                let chars = text.chars().count();
                if tl.last().is_none_or(|(_, prev)| chars >= *prev) {
                    tl.push((wall_ms, chars));
                }
            }
        }
    };
    let captured_context = std::cell::RefCell::new(String::new());
    let context = |normal: bool| {
        dynamic_stop.store(true, Ordering::Release);
        // 说话期间选区变化不在此硬中断普通听写或提问，交由自动意图按 Edit/Translate 降级回答窗（对齐主分支 assistant.rs:1565-1570）。
        let selection_changed = selected.is_some()
            && !matched().is_some_and(|field| {
                valid_window() && selection.as_ref().is_some_and(|sel| sel.unchanged(&field))
            });
        let mut screen = if !own_window
            && !no_target_window
            && (normal || (selected.is_some() && job.settings.dictation_service().is_some()))
        {
            crate::context::window_text_any(
                &job.settings,
                &app_candidates_refs,
                |budget| {
                    if !valid_window() {
                        return None;
                    }
                    if let Some(read) = pending.get() {
                        match read
                            .as_ref()
                            .map_err(Clone::clone)
                            .and_then(|task| task.collect(job))
                        {
                            Ok(Some(text)) => {
                                return valid_window().then_some(text);
                            }
                            Ok(None) => {}
                            Err(e) => {
                                let _ = job.tx.send(Event::Notice(e));
                            }
                        }
                    }
                    let field = valid_field()?;
                    let text = visible_text(&field, budget)?;
                    valid_window().then_some(text)
                },
            )
        } else {
            String::new()
        };
        if !own_window
            && !no_target_window
            && normal
            && let Ok(entries) = dynamic_entries.lock()
            && !entries.is_empty()
        {
            let mut dyn_buf = String::from(
                "说话时的操作（秒数从开始说话算起；说“这个”“这里”时多半指同一时刻选中或鼠标指着的内容）：\n",
            );
            let mut total_chars = 0usize;
            for (at_ms, _, text, raw) in entries.iter() {
                if !raw.is_empty() && screen.contains(raw.as_str()) {
                    continue;
                }
                let line = format!("[{:.1}秒] {}\n", *at_ms as f64 / 1000.0, text);
                let len = line.chars().count();
                if total_chars + len > 1500 {
                    break;
                }
                dyn_buf.push_str(&line);
                total_chars += len;
            }
            if total_chars > 0 {
                let redacted = crate::context::window_text_any(
                    &job.settings,
                    &app_candidates_refs,
                    |_| Some(dyn_buf.clone()),
                );
                if !redacted.trim().is_empty() {
                    if !screen.is_empty() {
                        screen.push_str("\n\n");
                    }
                    screen.push_str(redacted.trim());
                }
            }
        }
        let mut editable = initial_inject_check
            .map(|chk| !chk.is_sensitive && chk.editable != Some(false))
            .unwrap_or(true);
        // 停录时复核焦点可编辑性（对齐主分支 recheck_editable_if_needed）：
        // 避免先按快捷键说话、说话途中再点进输入框仍被开麦瞬间判成不可编辑。
        if !editable && selected.is_none() && valid_window() {
            if let Ok((recheck, _)) = probe_target_uia(target)
                && !recheck.is_sensitive
                && recheck.editable != Some(false)
            {
                editable = true;
            }
        }
        *captured_context.borrow_mut() = screen.clone();
        Ok(engine::intent::Focus {
            screen,
            selection: selected.map(|s| s.text.clone()).unwrap_or_default(),
            editable,
            selection_truncated,
            selection_changed,
        })
    };
    let mut trace_record = trace
        .as_ref()
        .filter(|t| t.audio)
        .map(|_| crate::engine::trace::Recording::default());
    let mut raw_spoken = String::new();
    let annotate_if_needed = |raw_for_ref: &str, candidate: String, force_ask: bool| -> String {
        let allow_scene = force_ask
            || matches!(job.settings.dictation_scene, Some("AI 对话" | "终端"));
        if !allow_scene || raw_for_ref.trim().is_empty() {
            return candidate;
        }
        let entries: Vec<crate::context::dynamic::DynamicEntry> = ref_entries
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|mut entry| {
                if !job.settings.allow_unredacted {
                    match &mut entry.kind {
                        crate::context::dynamic::DynamicKind::Pointer { text, .. }
                        | crate::context::dynamic::DynamicKind::Selection { text } => {
                            *text =
                                crate::context::sanitize_ask_screen_text(&job.settings, text)?;
                        }
                        crate::context::dynamic::DynamicKind::Window { lines, .. } => {
                            for line in lines.iter_mut() {
                                *line =
                                    crate::context::sanitize_ask_screen_text(&job.settings, line)
                                        .unwrap_or_default();
                            }
                        }
                    }
                }
                Some(entry)
            })
            .collect();
        let spoken = spoken_timeline
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if entries.is_empty() || spoken.is_empty() {
            return candidate;
        }
        crate::context::references::annotate_references(raw_for_ref, &candidate, &entries, &spoken)
    };
    let trace_meta = std::cell::RefCell::new(crate::engine::trace::DictationTraceMeta::default());
    let output = match job.external(
        trace_record.as_mut(),
        Some(&mut raw_spoken),
        engine::DictationContext {
            prepare: &prepare,
            collect: &context,
            try_ready_screen: Some(&try_ready_screen),
            note_transcript: Some(&note_transcript),
            annotate: Some(&annotate_if_needed),
            trace_meta: Some(&trace_meta),
        },
    ) {
        Ok(out) => out,
        Err(err) => {
            dynamic_stop.store(true, Ordering::Release);
            drop(pending);
            if let Some(trace) = trace {
                let _ = job.finish_dictation_trace(
                    trace,
                    trace_record,
                    raw_spoken,
                    false,
                    *trace_meta.borrow(),
                    &app_candidates_refs,
                    app.as_deref().unwrap_or(""),
                    &captured_context.borrow(),
                    target_is_sensitive,
                    Err(err.clone()),
                );
            }
            return Err(err);
        }
    };
    dynamic_stop.store(true, Ordering::Release);
    drop(pending);
    let (text, snippet_matched) = match output {
        engine::intent::Output::Text(text) => {
            // 带选区改写/翻译若说话期间选区已变，不覆写新光标位置，降级在回答窗展示结果（对齐主分支 assistant.rs:1565-1570）。
            let is_edit_or_translate = matches!(
                trace_meta.borrow().intent,
                Some("edit" | "translate")
            );
            if is_edit_or_translate && selected.is_some() && valid_field().is_none() {
                let screen = crate::context::screen_target_from_hwnd(
                    target.window as isize,
                    current_cursor_pos(),
                );
                let _ = job.tx.send(Event::AskTargets {
                    screen,
                    insert: initial_edit_insert,
                    precaptured: None,
                    screen_text: None,
                });
                crate::engine::play_end_cue(&job.settings);
                return Ok(Event::Assistant(
                    engine::intent::AssistantOutput::EditResult {
                        selection: selected.map(|s| s.text.clone()).unwrap_or_default(),
                        command: raw_spoken.clone(),
                        text,
                    },
                ));
            }
            (text, false)
        }
        engine::intent::Output::Snippet(text) => (text, true),
        engine::intent::Output::IdleStopped(text) => {
            return Ok(Event::IdleStopped { text });
        }
        engine::intent::Output::Assistant(mut result) => {
            if job.cancel.load(Ordering::Acquire) {
                return Err("已取消处理".into());
            }
            if let engine::intent::AssistantOutput::Ask(ref mut q) = result {
                *q = annotate_if_needed(&raw_spoken, std::mem::take(q), true);
            }
            if matches!(
                result,
                engine::intent::AssistantOutput::Review { tab: 2, .. }
                    | engine::intent::AssistantOutput::Ask(_)
            ) {
                let screen = crate::context::screen_target_from_hwnd(
                    target.window as isize,
                    current_cursor_pos(),
                );
                let insert = matched()
                    .and_then(|field| capture_verified_from_field(target, &field, selection.as_ref()))
                    .or_else(|| capture_verified_for_target(target));
                let ask_svc = job.settings.service(engine::Task::Ask);
                let want_vision = !target_is_sensitive
                    && ask_svc.is_some_and(|svc| job.settings.screen_vision_authorized(svc));
                let precaptured = screen.as_ref().and_then(|st| {
                    let allow = want_vision
                        && !job.settings.screen_target_blocked(st, &app_candidates_refs);
                    allow
                        .then(|| crate::context::capture_screen_data_url(st).ok().flatten())
                        .flatten()
                });
                let screen_text = if !target_is_sensitive && !want_vision {
                    ask_svc.and_then(|svc| {
                        if !job.settings.permits_ask_screen_text(svc) {
                            return None;
                        }
                        screen.as_ref().and_then(|st| {
                            if job.settings.screen_target_blocked(st, &app_candidates_refs) {
                                return None;
                            }
                            let existing = captured_context.borrow();
                            crate::context::sanitize_ask_screen_text(&job.settings, &existing)
                                .or_else(|| {
                                    crate::context::capture_ask_screen_text(
                                        &job.settings,
                                        svc,
                                        st,
                                        &app_candidates_refs,
                                    )
                                })
                        })
                    })
                } else {
                    None
                };
                let _ = job.tx.send(Event::AskTargets {
                    screen,
                    insert,
                    precaptured,
                    screen_text,
                });
            }
            crate::engine::play_end_cue(&job.settings);
            return Ok(Event::Assistant(result));
        }
    };
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let delivered = delivered_text(&text);
    if delivered.trim().is_empty() {
        crate::engine::play_end_cue(&job.settings);
        if let Some(trace) = trace {
            let _ = job.finish_dictation_trace(
                trace,
                trace_record,
                raw_spoken,
                snippet_matched,
                *trace_meta.borrow(),
                &app_candidates_refs,
                app.as_deref().unwrap_or(""),
                &captured_context.borrow(),
                target_is_sensitive,
                Ok(String::new()),
            );
        }
        return Ok(Event::Complete(Ok(String::new())));
    }
    job.tx
        .send(Event::Processing(engine::Stage::Output))
        .map_err(|e| e.to_string())?;
    crate::engine::play_end_cue(&job.settings);
    let observe_snapshot = (!own_window
        && !snippet_matched
        && !auto_enter
        && !target_is_sensitive
        && job.settings.history
        && job.settings.history_prefs.observe_edits
        && !app_candidates_refs
            .iter()
            .any(|a| job.settings.history_prefs.is_app_excluded(a)))
    .then(|| {
        let field = matched()?;
        let rid = runtime_id(&field)?;
        let before = field_value(&field, 6000)?;
        let sel = selection.as_ref().map(|s| s.text.as_str()).unwrap_or("");
        let (prefix, suffix) = if sel.is_empty() {
            if before.is_empty() {
                (String::new(), String::new())
            } else {
                (before, String::new())
            }
        } else if let Some((p, sfx)) = before.split_once(sel) {
            (p.to_owned(), sfx.to_owned())
        } else {
            (String::new(), String::new())
        };
        Some((rid, prefix, suffix))
    })
    .flatten();
    let allow_reactivate = orb_driven;
    let deliver_result: Result<bool, String> = if no_target_window {
        fallback_to_clipboard(job, delivered, "当前没有可输入的目标窗口")
    } else {
        deliver_or_fallback(job, target, &text, allow_reactivate, Some(&mut voice_ime))
    };
    if let Some(trace) = trace {
        let trace_outcome = match &deliver_result {
            Ok(_) => Ok(text.clone()),
            Err(err) => Err(err.clone()),
        };
        let _ = job.finish_dictation_trace(
            trace,
            trace_record,
            raw_spoken,
            snippet_matched,
            *trace_meta.borrow(),
            &app_candidates_refs,
            app.as_deref().unwrap_or(""),
            &captured_context.borrow(),
            target_is_sensitive,
            trace_outcome,
        );
    }
    let injected = deliver_result?;
    if injected {
        if auto_enter && !delivered.trim().is_empty() {
            // 对齐主分支 auto_submit_floating_orb_enter：
            // 仅校验窗口存活、前台仍为目标窗口且非敏感框，避免微信/Electron 无 UIA ValuePattern 导致必败。
            std::thread::sleep(Duration::from_millis(100));
            let submit = !target_is_sensitive && valid_window();
            if !submit || target.deliver(job, &return_events()).is_err() {
                if track {
                    remember(job, target, anchor, delivered)?;
                }
                let _ = job.tx.send(Event::AutoEnterFailed);
                job.tx
                    .send(Event::Notice("未自动回车，请检查输入框后手动发送。".into()))
                    .map_err(|e| e.to_string())?;
            }
        } else {
            if track {
                remember(job, target, anchor, delivered)?;
            }
            if let Some((field_runtime_id, prefix, suffix)) = observe_snapshot
                && !delivered.trim().is_empty()
            {
                let _ = job.tx.send(Event::ObserveDraft {
                    target,
                    field_runtime_id,
                    prefix,
                    suffix,
                    injected: delivered.to_owned(),
                });
            }
        }
    }
    Ok(Event::Complete(Ok(text)))
}

#[cfg(windows)]
use windows_nsh::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    },
    WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    process: u32,
    window: usize,
    focus: usize,
}

impl Target {
    pub(crate) const fn empty() -> Self {
        Self {
            process: 0,
            window: 0,
            focus: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedInputTarget {
    pub target: Target,
    pub field_runtime_id: Vec<i32>,
    pub app_name: String,
    pub window_title: Option<String>,
    pub selection_digest: Option<[u8; 32]>,
    pub caret_offset: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LiveTargetProbe {
    window_alive: bool,
    minimized: bool,
    foreground_target: Option<Target>,
    app_name: String,
    window_title: Option<String>,
    editable: bool,
    is_password: bool,
    is_readonly: bool,
    has_focus: bool,
    is_enabled: bool,
    field_runtime_id: Option<Vec<i32>>,
    selection_digest: Option<[u8; 32]>,
    caret_offset: Option<i32>,
}

fn sha256_text(text: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes()).into()
}

#[cfg(windows)]
fn current_cursor_pos() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) }
        .ok()
        .map(|()| (pt.x, pt.y))
}

#[cfg(windows)]
fn window_title_for_target(target: Target) -> Option<String> {
    use windows_nsh::Win32::Foundation::HWND as NshHwnd;
    use windows_nsh::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    if target.window == 0 {
        return None;
    }
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(NshHwnd(target.window as *mut _), &mut buf) };
    if len <= 0 {
        return None;
    }
    let title = String::from_utf16_lossy(&buf[..len as usize]);
    let trimmed = title.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(windows)]
fn capture_verified_from_field(
    target: Target,
    field: &IUIAutomationElement,
    selection: Option<&Selection>,
) -> Option<VerifiedInputTarget> {
    let app_name = target.app_name()?;
    if crate::context::sensitive(&app_name) {
        return None;
    }
    let field_runtime_id = runtime_id(field).unwrap_or_default();
    let selection_digest = selection.map(|s| sha256_text(&s.text));
    let caret_offset = selection
        .and_then(|s| Anchor::read(field, target, &s.range))
        .map(|a| a.offset);
    Some(VerifiedInputTarget {
        target,
        field_runtime_id,
        app_name,
        window_title: window_title_for_target(target),
        selection_digest,
        caret_offset,
    })
}

#[cfg(windows)]
fn capture_verified_for_target(target: Target) -> Option<VerifiedInputTarget> {
    if !Target::foreground().is_some_and(|now| now.same_window(target)) {
        return None;
    }
    let (check, session) = probe_target_uia(target).ok()?;
    validate_injection_target(check).ok()?;
    if let Some((_client, field, _com)) = session {
        let selection = Selection::read(&field).ok();
        capture_verified_from_field(target, &field, selection.as_ref())
    } else {
        let app_name = target.app_name()?;
        if crate::context::sensitive(&app_name) {
            return None;
        }
        Some(VerifiedInputTarget {
            target,
            field_runtime_id: Vec::new(),
            app_name,
            window_title: window_title_for_target(target),
            selection_digest: None,
            caret_offset: None,
        })
    }
}

/// 在独立 MTA 线程记录当前前台外部非密码输入目标的身份，避免在 STA 线程上触发 `RPC_E_CHANGED_MODE`。
#[cfg(windows)]
pub fn capture_verified_input_target() -> Option<VerifiedInputTarget> {
    std::thread::Builder::new()
        .name("sayit-uia-probe".into())
        .spawn(|| {
            let target = Target::foreground()?;
            capture_verified_for_target(target)
        })
        .ok()?
        .join()
        .ok()
        .flatten()
}

#[cfg(windows)]
fn modifiers_pressed_impl(check_ctrl: bool) -> bool {
    if check_ctrl && unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } < 0 {
        return true;
    }
    [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
}

#[cfg(windows)]
fn modifiers_pressed() -> bool {
    modifiers_pressed_impl(true)
}

#[cfg(windows)]
fn wait_modifiers_released(
    cancel: &crate::cancellation::CancellationFlag,
    check_ctrl: bool,
) -> Result<(), &'static str> {
    if !modifiers_pressed_impl(check_ctrl) {
        return Ok(());
    }
    let deadline = Instant::now() + MODIFIER_RELEASE_WAIT;
    while modifiers_pressed_impl(check_ctrl) {
        if cancel.load(Ordering::Acquire) {
            return Err("已取消处理");
        }
        if Instant::now() >= deadline {
            return Err("组合键尚未松开");
        }
        std::thread::sleep(MODIFIER_RELEASE_POLL);
    }
    Ok(())
}

fn verify_live_target(
    expected: &VerifiedInputTarget,
    live: &LiveTargetProbe,
    cancelled: bool,
    modifiers_down: bool,
) -> Result<(), String> {
    if cancelled {
        return Err("插入已取消，回答已保留，可手动复制".into());
    }
    if !live.window_alive || live.minimized {
        return Err("原输入窗口已关闭或最小化，回答已保留，请手动复制".into());
    }
    if crate::context::sensitive(&live.app_name)
        || !live.app_name.eq_ignore_ascii_case(&expected.app_name)
    {
        return Err("原输入窗口身份已变化或属于受保护应用，已取消自动插入，请手动复制".into());
    }
    if modifiers_down {
        return Err("组合键尚未松开，已取消自动插入，请稍后重试或手动复制".into());
    }
    let same_window = live.foreground_target.is_some_and(|now| {
        now.same_window(expected.target)
            || (cfg!(target_os = "macos")
                && expected.target.window == 0
                && now.process == expected.target.process)
    });
    if !same_window {
        return Err("输入焦点已改变，已取消自动插入，回答已保留，可手动复制".into());
    }
    if let Some(expected_title) = expected
        .window_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let live_title = live.window_title.as_deref().map(str::trim).unwrap_or("");
        if live_title.is_empty() || live_title != expected_title {
            return Err(
                "目标窗口标题已变化（可能切换了标签页或文档），已取消自动插入，回答已保留，请手动复制"
                    .into(),
            );
        }
    }
    if !live.editable
        || live.is_password
        || live.is_readonly
        || !live.has_focus
        || !live.is_enabled
    {
        return Err("当前输入控件不可写、为密码框或已失焦，已取消自动插入，请手动复制".into());
    }
    if !expected.field_runtime_id.is_empty()
        && live.field_runtime_id.as_deref() != Some(expected.field_runtime_id.as_slice())
    {
        return Err(
            "目标输入框已变化（可能切换了标签页、文档或控件），已取消自动插入，请手动复制".into(),
        );
    }
    if expected.selection_digest.is_some() && live.selection_digest != expected.selection_digest {
        return Err("原输入框选区内容已变化，已取消自动插入，回答已保留，可手动复制".into());
    }
    if expected.caret_offset.is_some() && live.caret_offset != expected.caret_offset {
        return Err("原输入框光标位置已变化，已取消自动插入，回答已保留，可手动复制".into());
    }
    Ok(())
}

#[cfg(windows)]
fn probe_live_target(expected: &VerifiedInputTarget) -> LiveTargetProbe {
    let hwnd = HWND(expected.target.window as *mut _);
    let window_alive = !hwnd.0.is_null() && unsafe { IsWindow(hwnd).as_bool() };
    let minimized = window_alive && unsafe { IsIconic(hwnd).as_bool() };
    let foreground_target = Target::foreground();
    let app_name = foreground_target
        .and_then(Target::app_name)
        .or_else(|| expected.target.app_name())
        .unwrap_or_default();
    let mut probe = LiveTargetProbe {
        window_alive,
        minimized,
        foreground_target,
        app_name,
        window_title: None,
        editable: false,
        is_password: false,
        is_readonly: false,
        has_focus: false,
        is_enabled: false,
        field_runtime_id: None,
        selection_digest: None,
        caret_offset: None,
    };
    if !window_alive
        || minimized
        || !foreground_target.is_some_and(|now| now.same_window(expected.target))
    {
        return probe;
    }
    probe.window_title = window_title_for_target(expected.target);
    if let Ok((check, session)) = probe_target_uia(expected.target) {
        probe.is_password = check.is_sensitive;
        probe.is_readonly = check.editable == Some(false);
        probe.editable = !check.is_sensitive && check.editable != Some(false);
        probe.has_focus = true;
        probe.is_enabled = check.editable != Some(false);
        if let Some((_client, field, _com)) = session {
            probe.field_runtime_id = runtime_id(&field);
            if let Ok(sel) = Selection::read(&field) {
                probe.selection_digest = Some(sha256_text(&sel.text));
                probe.caret_offset =
                    Anchor::read(&field, expected.target, &sel.range).map(|a| a.offset);
            }
        }
    }
    probe
}

/// 智能助手回答插回原输入框：在独立 MTA 线程复用全局听写上屏同一套剪贴板备份/延迟渲染保护与 UIA 控件身份复核。
/// 无法确认仍是原窗口、原进程、原控件（含同 HWND 下的标签页/输入框/选区）时取消插入，不破坏剪贴板。
#[cfg(windows)]
pub fn reactivate_and_insert_verified(
    expected: VerifiedInputTarget,
    text: String,
    still_valid: impl Fn() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("sayit-answer-insert".into())
        .spawn(move || reactivate_and_insert_verified_mta(&expected, &text, still_valid))
        .map_err(|e| format!("无法创建插入校验线程：{e}"))?
        .join()
        .map_err(|_| "插入校验线程异常退出，回答已保留，请手动复制".to_owned())?
}

#[cfg(windows)]
fn reactivate_and_insert_verified_mta(
    expected: &VerifiedInputTarget,
    text: &str,
    still_valid: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("没有可插入的回答".into());
    }
    let value = paste_value(delivered_text(text))?;
    still_valid()?;
    let hwnd = HWND(expected.target.window as *mut _);
    if hwnd.0.is_null()
        || !unsafe { IsWindow(hwnd).as_bool() }
        || unsafe { IsIconic(hwnd).as_bool() }
    {
        return Err("原输入窗口已关闭或最小化，回答已保留，请手动复制".into());
    }
    let mut live_host_pid = 0u32;
    unsafe { WinGetWindowThreadProcessId(hwnd, Some(&mut live_host_pid)) };
    if live_host_pid == 0 || live_host_pid != expected.target.process {
        return Err("原输入窗口进程已变化，已取消自动插入，请手动复制".into());
    }
    let (_, live_app) = crate::context::resolve_window_pid_and_name(hwnd);
    if crate::context::sensitive(&live_app) || !live_app.eq_ignore_ascii_case(&expected.app_name) {
        return Err("原输入窗口身份已变化或属于受保护应用，已取消自动插入，请手动复制".into());
    }
    if unsafe { WinGetForegroundWindow() } != hwnd && !unsafe { SetForegroundWindow(hwnd).as_bool() }
    {
        return Err("无法切回原输入窗口，回答已保留，请手动复制".into());
    }
    let deadline = Instant::now() + Duration::from_millis(240);
    while Instant::now() < deadline {
        still_valid()?;
        let probe = probe_live_target(expected);
        if verify_live_target(expected, &probe, false, false).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let verify = || -> Result<(), String> {
        still_valid()?;
        let probe = probe_live_target(expected);
        verify_live_target(expected, &probe, false, modifiers_pressed())
    };
    crate::windows_native::paste_text_checked(&value, Some(&verify))
}

impl Target {
    #[cfg(test)]
    pub(crate) const fn for_test(process: u32, window: usize) -> Self {
        Self {
            process,
            window,
            focus: 0,
        }
    }

    pub fn same_window(self, other: Self) -> bool {
        self.process == other.process && self.window == other.window
    }

    pub fn is_own_process(self) -> bool {
        self.process == std::process::id()
    }
}

#[cfg(windows)]
pub(crate) fn windows_process_friendly_name(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PCWSTR;
    if pid == 0 {
        return None;
    }
    let path_wide: Vec<u16> = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        buf.truncate(len as usize);
        buf.push(0);
        buf
    };
    unsafe {
        let mut dummy = 0u32;
        let size = GetFileVersionInfoSizeW(PCWSTR(path_wide.as_ptr()), Some(&mut dummy));
        if size == 0 || size > 4 * 1024 * 1024 {
            return None;
        }
        let mut data = vec![0u32; (size as usize).div_ceil(4)];
        GetFileVersionInfoW(
            PCWSTR(path_wide.as_ptr()),
            0,
            size,
            data.as_mut_ptr().cast(),
        )
        .ok()?;
        let mut trans_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut trans_len = 0u32;
        let trans_query: Vec<u16> = "\\VarFileInfo\\Translation\0".encode_utf16().collect();
        let mut langs = Vec::new();
        if VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(trans_query.as_ptr()),
            &mut trans_ptr,
            &mut trans_len,
        )
        .as_bool()
            && !trans_ptr.is_null()
            && trans_len >= 4
        {
            let count = (trans_len as usize) / 4;
            let base = trans_ptr as *const u16;
            for i in 0..count {
                let lang = std::ptr::read_unaligned(base.add(i * 2));
                let cp = std::ptr::read_unaligned(base.add(i * 2 + 1));
                langs.push((lang, cp));
            }
        }
        if langs.is_empty() {
            langs.push((0x0409, 0x04B0));
            langs.push((0x0804, 0x04B0));
        }
        for (lang, cp) in langs {
            for field in ["FileDescription", "ProductName"] {
                let sub: Vec<u16> = format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\{field}\0")
                    .encode_utf16()
                    .collect();
                let mut val_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
                let mut val_len = 0u32;
                if VerQueryValueW(
                    data.as_ptr().cast(),
                    PCWSTR(sub.as_ptr()),
                    &mut val_ptr,
                    &mut val_len,
                )
                .as_bool()
                    && !val_ptr.is_null()
                    && val_len > 1
                {
                    let base = val_ptr as *const u16;
                    let mut units = Vec::with_capacity(val_len as usize);
                    for i in 0..(val_len as usize) {
                        units.push(std::ptr::read_unaligned(base.add(i)));
                    }
                    let s = String::from_utf16_lossy(&units)
                        .trim_end_matches('\0')
                        .trim()
                        .to_owned();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
        }
        None
    }
}

#[cfg(windows)]
impl Target {
    pub fn foreground() -> Option<Self> {
        // 对齐正式版 active_app_context::windows::activation_target：
        // 仅排除本进程悬浮窗（WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE），允许本进程常规主窗口的任意输入框；
        // 跨线程/自绘框架的 GUITHREADINFO.hwndFocus 可能为空，不以此判死。
        unsafe {
            let window = WinGetForegroundWindow();
            if window.0.is_null() {
                return None;
            }
            let mut process = 0u32;
            let thread = WinGetWindowThreadProcessId(window, Some(&mut process));
            if thread == 0 || process == 0 || is_own_overlay_window(window, process) {
                return None;
            }
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            let focus = if WinGetGUIThreadInfo(thread, &mut info).is_ok() {
                info.hwndFocus.0 as usize
            } else {
                0
            };
            Some(Self {
                process,
                window: window.0 as usize,
                focus,
            })
        }
    }

    pub(crate) fn app_name(self) -> Option<String> {
        let hwnd = HWND(self.window as *mut _);
        let (_, resolved) = crate::context::resolve_window_pid_and_name(hwnd);
        if !resolved.is_empty() && !resolved.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
            return Some(resolved);
        }
        if self.focus != 0 {
            let mut focused = 0u32;
            unsafe {
                WinGetWindowThreadProcessId(HWND(self.focus as *mut _), Some(&mut focused));
            }
            if focused != 0 && focused != self.process {
                return crate::process::process_name(focused);
            }
        }
        (!resolved.is_empty()).then_some(resolved)
    }

    pub(crate) fn app_candidates(self) -> Vec<String> {
        let mut out = Vec::new();
        let mut push = |val: &str| {
            let trimmed = val.trim();
            if !trimmed.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(trimmed)) {
                out.push(trimmed.to_owned());
            }
        };
        if let Some(proc_name) = self.app_name() {
            push(&proc_name);
            if let Some(stem) = std::path::Path::new(&proc_name)
                .file_stem()
                .and_then(|s| s.to_str())
            {
                push(stem);
            }
        }
        let hwnd = HWND(self.window as *mut _);
        if !hwnd.0.is_null() {
            let (real_pid, _) = crate::context::resolve_window_pid_and_name(hwnd);
            let pid = if real_pid != 0 { real_pid } else { self.process };
            if let Some(desc) = windows_process_friendly_name(pid) {
                push(&desc);
            }
        }
        out
    }

    pub(crate) fn is_alive(self) -> bool {
        let hwnd = HWND(self.window as *mut _);
        if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
            return false;
        }
        let mut live_pid = 0u32;
        unsafe { WinGetWindowThreadProcessId(hwnd, Some(&mut live_pid)) };
        live_pid != 0 && live_pid == self.process
    }

    pub fn accepts_rapid_click_input(self, position: (i32, i32), cursor_is_ibeam: bool) -> bool {
        let verdict = rapid_click_input_verdict(self, position);
        should_trigger_rapid_click_input(verdict, cursor_is_ibeam)
    }

    fn ensure_foreground(self, allow_reactivate: bool) -> Result<(), &'static str> {
        let hwnd = HWND(self.window as *mut _);
        if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
            return Err("原输入窗口已关闭");
        }
        if unsafe { IsIconic(hwnd).as_bool() } {
            return Err("原输入窗口已最小化");
        }
        let mut live_pid = 0u32;
        unsafe { WinGetWindowThreadProcessId(hwnd, Some(&mut live_pid)) };
        if live_pid == 0 || live_pid != self.process {
            return Err("原输入窗口已变化");
        }
        let current_fg = unsafe { WinGetForegroundWindow() };
        if current_fg != hwnd {
            let mut fg_pid = 0u32;
            if !current_fg.0.is_null() {
                unsafe { WinGetWindowThreadProcessId(current_fg, Some(&mut fg_pid)) };
            }
            let can_restore = allow_reactivate
                || current_fg.0.is_null()
                || is_own_overlay_window(current_fg, fg_pid);
            if !can_restore || !unsafe { SetForegroundWindow(hwnd).as_bool() } {
                return Err("输入焦点已改变");
            }
            std::thread::sleep(Duration::from_millis(60));
        }
        if !Self::foreground().is_some_and(|now| now.same_window(self)) {
            return Err("输入焦点已改变");
        }
        Ok(())
    }

    fn wait_ready(self, cancel: &crate::cancellation::CancellationFlag) -> Result<(), &'static str> {
        wait_modifiers_released(cancel, true)?;
        self.ensure_foreground(false)?;
        if cancel.load(Ordering::Acquire) {
            return Err("已取消处理");
        }
        Ok(())
    }

    fn prepare_for_injection(
        self,
        allow_reactivate: bool,
        check_ctrl: bool,
        cancel: &crate::cancellation::CancellationFlag,
    ) -> Result<(), &'static str> {
        self.ensure_foreground(allow_reactivate)?;
        wait_modifiers_released(cancel, check_ctrl)?;
        if cancel.load(Ordering::Acquire) {
            return Err("已取消处理");
        }
        let check = inspect_target_for_injection(self)?;
        validate_injection_target(check)?;
        self.ensure_foreground(false)
    }

    fn insert_active(
        self,
        job: &Job,
        text: &str,
        allow_reactivate: bool,
        voice_ime: Option<&mut VoiceImeSession>,
    ) -> Result<(), String> {
        if text.trim().is_empty() {
            return Err("没有可输入的文字".into());
        }
        let use_paste = should_use_paste_for_delivery(job.settings.paste, text);
        self.prepare_for_injection(allow_reactivate, !use_paste, &job.cancel)?;
        // 与正式版对齐：注入前同步收起胶囊，避免文字已上屏后胶囊残留；注入失败时剪贴板兜底会重新弹出提示。
        crate::indicator::hide_before_inject();
        // 轨道 A：前台仍处于原绑定的非密码框说吧输入法会话且为单行文本时，直接原生 Commit 上屏（不动剪贴板）；
        // 含换行、焦点已切走或推送失败时无缝降级至轨道 B 剪贴板粘贴或 Unicode 发送。
        if let Some(ime) = voice_ime
            && ime.is_native()
            && matches!(ime.try_commit(text), Ok(true))
        {
            return job
                .tx
                .send(Event::Delivered(None))
                .map_err(|e| e.to_string());
        }
        if use_paste {
            let value = paste_value(text)?;
            // 对齐正式版 commands::dictation::inject_text_inner：使用异步恢复的 paste_text，
            // 避免 checked=true 阻塞 1.5s 或在 Ctrl+V 已发出后因目标未读完误报失败。
            crate::windows_native::paste_text(&value)?;
            job.tx
                .send(Event::Delivered(None))
                .map_err(|e| e.to_string())
        } else {
            let events = unicode_events(text)?;
            self.wait_ready(&job.cancel).map_err(String::from)?;
            self.deliver(job, &events).map_err(String::from)
        }
    }

    fn insert_checked(self, job: &Job, text: &str, unchanged: impl Fn() -> bool) -> Result<(), String> {
        let verify = || -> Result<(), String> {
            if !unchanged() {
                return Err("无法确认原输入框或选区".into());
            }
            self.wait_ready(&job.cancel).map_err(String::from)
        };
        if text.trim().is_empty() {
            return Err("没有可输入的文字".into());
        }
        if should_use_paste_for_delivery(job.settings.paste, text) {
            let value = paste_value(text)?;
            crate::windows_native::paste_text_checked(&value, Some(&verify))?;
            job.tx
                .send(Event::Delivered(None))
                .map_err(|e| e.to_string())
        } else {
            let events = unicode_events(text)?;
            verify()?;
            self.deliver(job, &events).map_err(String::from)
        }
    }

    fn deliver(self, job: &Job, events: &[INPUT]) -> Result<(), &'static str> {
        if events.is_empty() {
            return Ok(());
        }
        self.wait_ready(&job.cancel)?;
        let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) };
        if sent != 0 {
            job.tx
                .send(Event::Delivered(None))
                .map_err(|_| "窗口已退出")?;
        }
        if sent as usize != events.len() {
            return Err("系统未接受全部文字");
        }
        Ok(())
    }
}

/// 悬浮球听写完成后的快捷回车：仅在仍处于原目标窗或本应用悬浮球时发回车；若用户已切到其他外部窗口则拒发。
#[cfg(windows)]
pub fn submit_enter(target: Target) -> Result<(), String> {
    let fg = Target::foreground();
    if let Some(now) = fg
        && !now.same_window(target)
        && !now.is_own_process()
    {
        return Err("已切换到其他窗口，取消发送回车".into());
    }
    let cancel = crate::cancellation::CancellationFlag::new(false);
    target.ensure_foreground(true).map_err(String::from)?;
    wait_modifiers_released(&cancel, true).map_err(String::from)?;
    let (check, _) = probe_target_uia(target).map_err(String::from)?;
    if check.is_sensitive {
        return Err("当前为密码框，取消发送回车".into());
    }
    target.ensure_foreground(false).map_err(String::from)?;
    let events = return_events();
    let sent = unsafe { SendInput(&events, size_of::<INPUT>() as i32) };
    if sent as usize != events.len() {
        return Err("系统未接受回车按键".into());
    }
    Ok(())
}

#[cfg(windows)]
fn return_events() -> [INPUT; 2] {
    use windows_nsh::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
    [Default::default(), KEYEVENTF_KEYUP].map(|flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_RETURN,
                dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}
#[cfg(windows)]
pub(crate) fn reinject_text(
    text: &str,
    paste_mode: bool,
    expected_app: &str,
) -> Result<(), String> {
    let delivered = delivered_text(text);
    if delivered.trim().is_empty() {
        return Err("这条记录没有可重试注入的结果".into());
    }
    // 给系统留出时间将焦点从已隐藏的主窗口交还给先前应用窗口（对齐主分支 history.rs:1581 的 250ms）。
    std::thread::sleep(Duration::from_millis(250));
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return Err("没有可输入的目标窗口".into());
    }
    let (pid, app_name) =
        crate::context::resolve_window_pid_and_name(windows::Win32::Foundation::HWND(hwnd.0));
    if pid == 0 || pid == std::process::id() {
        return Err("请先聚焦到目标输入框再重试输入".into());
    }
    let target = Target {
        process: pid,
        window: hwnd.0 as usize,
        focus: 0,
    };
    let candidates = target.app_candidates();
    if crate::context::sensitive(&app_name)
        || candidates.iter().any(|c| crate::context::sensitive(c))
    {
        return Err("目标窗口属于受保护应用，请手动复制粘贴".into());
    }
    if !expected_app.trim().is_empty()
        && !app_name_matches(&app_name, expected_app)
        && !candidates.iter().any(|c| app_name_matches(c, expected_app))
    {
        return Err("当前激活窗口与记录来源应用不一致，已取消重新输入".into());
    }
    let (check, _) = probe_target_uia(target).map_err(String::from)?;
    validate_injection_target(check).map_err(String::from)?;
    if should_use_paste_for_delivery(paste_mode, delivered) {
        let value = paste_value(delivered)?;
        crate::windows_native::paste_text(&value)?;
        Ok(())
    } else {
        let cancel = crate::cancellation::CancellationFlag::new(false);
        wait_modifiers_released(&cancel, true).map_err(String::from)?;
        let events = unicode_events(delivered)?;
        if events.is_empty() {
            return Ok(());
        }
        let sent = unsafe { SendInput(&events, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != events.len() {
            return Err("无法自动输入，请复制后手动粘贴".into());
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(crate) fn inject_raw_fallback(
    target: Option<Target>,
    text: &str,
    paste_mode: bool,
) -> Result<bool, String> {
    let delivered = delivered_text(text);
    if delivered.trim().is_empty() {
        return Err("没有可用的识别原文".into());
    }
    // 浮窗已隐藏，留出 120ms 给系统交还焦点并主动激活原目标窗（对齐主分支 dictation.rs::use_pending_fallback）。
    std::thread::sleep(Duration::from_millis(120));
    let use_paste = should_use_paste_for_delivery(paste_mode, delivered);
    let cancel = crate::cancellation::CancellationFlag::new(false);
    let can_inject = target
        .is_some_and(|t| t.prepare_for_injection(true, !use_paste, &cancel).is_ok());
    if can_inject {
        if use_paste {
            if let Ok(value) = paste_value(delivered)
                && crate::windows_native::paste_text(&value).is_ok()
            {
                return Ok(true);
            }
        } else if let Ok(events) = unicode_events(delivered)
            && !events.is_empty()
            && unsafe { SendInput(&events, std::mem::size_of::<INPUT>() as i32) } as usize
                == events.len()
        {
            return Ok(true);
        }
    }
    crate::windows_native::write_clipboard_text(delivered)?;
    Ok(false)
}

fn paste_value(text: &str) -> Result<String, &'static str> {
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return Err("文字包含控制字符，请检查后手动复制");
    }
    Ok(text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n"))
}

#[cfg(windows)]
fn unicode_events(text: &str) -> Result<Vec<INPUT>, &'static str> {
    use windows_nsh::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_TAB};
    let normalized = text
        .trim_end_matches(['\n', '\r'])
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    if normalized
        .chars()
        .any(|c| (c.is_control() && !matches!(c, '\n' | '\t')) || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err("文字包含控制字符，需要手动复制");
    }
    let mut events = Vec::with_capacity(normalized.len() * 2);
    for ch in normalized.chars() {
        match ch {
            '\n' => {
                for flags in [Default::default(), KEYEVENTF_KEYUP] {
                    events.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_RETURN,
                                dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                                dwFlags: flags,
                                ..Default::default()
                            },
                        },
                    });
                }
            }
            '\t' => {
                for flags in [Default::default(), KEYEVENTF_KEYUP] {
                    events.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VK_TAB,
                                dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                                dwFlags: flags,
                                ..Default::default()
                            },
                        },
                    });
                }
            }
            other => {
                let mut buf = [0u16; 2];
                for &unit in other.encode_utf16(&mut buf).iter() {
                    for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
                        events.push(INPUT {
                            r#type: INPUT_KEYBOARD,
                            Anonymous: INPUT_0 {
                                ki: KEYBDINPUT {
                                    wScan: unit,
                                    dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                                    dwFlags: flags,
                                    ..Default::default()
                                },
                            },
                        });
                    }
                }
            }
        }
    }
    Ok(events)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Shortcut,
    Assistant(usize),
    DockAsk,
    Orb,
    Shake,
    Rapid,
}
impl Origin {
    pub fn enabled(self, s: Studio) -> bool {
        match self {
            Self::Shortcut => s
                .prefs
                .with(|p| crate::shortcuts::has_any_dictation_key(&p.shortcuts, &p.profiles)),
            Self::Assistant(i) => {
                s.prefs
                    .with(|p| p.assistant_keys.get(i).is_some_and(|k| !k.trim().is_empty()))
                    && s.external_ready(i)
            }
            Self::DockAsk => s.external_ready(2),
            Self::Orb => s.prefs.with(|p| p.orb.enabled),
            Self::Shake => s.prefs.with(|p| p.mouse_gesture.shake),
            Self::Rapid => s.prefs.with(|p| p.mouse_gesture.rapid),
        }
    }
}

pub fn start_external(s: Studio, target: Target, origin: Origin) {
    let can_start = s.busy.get_untracked().is_none()
        || (!matches!(origin, Origin::Assistant(_) | Origin::DockAsk)
            && s.is_dev_smart_test_untracked());
    if !s.preview
        && !s.exiting.get()
        && can_start
        && s.recording_key.get_untracked().is_none()
        && s.modal.get_untracked() != Some(crate::onboarding::DIALOG)
        && !s.prefs.with_untracked(|p| p.needs_setup)
        && untracked(|| origin.enabled(s))
    {
        s.output.set(Some((target, origin)));
        s.start(
            if matches!(origin, Origin::Assistant(_) | Origin::DockAsk) {
                Page::Assistant
            } else {
                Page::Dictation
            },
            engine::Source::Live,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AssistantTriggerAction {
    InAppVoice,
    External(Target),
    Ignore,
}

fn resolve_assistant_trigger_action(
    tab: usize,
    target: Option<Target>,
    own_window_active: bool,
    on_assistant_page_without_modal: bool,
) -> AssistantTriggerAction {
    let is_ask = tab == 2;
    if let Some(target) = target {
        if target.is_own_process() {
            if on_assistant_page_without_modal {
                AssistantTriggerAction::InAppVoice
            } else if is_ask {
                AssistantTriggerAction::External(Target::empty())
            } else {
                AssistantTriggerAction::Ignore
            }
        } else {
            AssistantTriggerAction::External(target)
        }
    } else if own_window_active {
        if on_assistant_page_without_modal {
            AssistantTriggerAction::InAppVoice
        } else if is_ask {
            AssistantTriggerAction::External(Target::empty())
        } else {
            AssistantTriggerAction::Ignore
        }
    } else if is_ask {
        AssistantTriggerAction::External(Target::empty())
    } else {
        AssistantTriggerAction::Ignore
    }
}

pub fn trigger_assistant(s: Studio, tab: usize, captured_target: Option<Target>) {
    if s.preview
        || s.exiting.get()
        || s.modal.get_untracked() == Some(crate::onboarding::DIALOG)
        || s.recording_key.get_untracked().is_some()
    {
        return;
    }
    if let Some((owner, activity)) = s.busy.get_untracked() {
        // 听写与助手快捷键互停（对齐主分支 assistant.rs:370-374 / dictation.rs:1010-1035）。
        if activity == Activity::Mic
            && (owner == Page::Dictation
                || (owner == Page::Assistant && !s.interpreting.active.get_untracked()))
        {
            s.stop();
        }
        return;
    }
    let on_assistant =
        s.page.get_untracked() == Page::Assistant && s.modal.get_untracked().is_none();
    match resolve_assistant_trigger_action(
        tab,
        captured_target.or_else(Target::foreground),
        local_window(),
        on_assistant,
    ) {
        AssistantTriggerAction::InAppVoice => s.voice_input(tab),
        AssistantTriggerAction::External(target) => {
            if !s.external_ready(tab) {
                let prefs = s.prefs.get_untracked();
                crate::indicator::show_notice(&prefs, "请先配置语音识别和助手模型");
                return;
            }
            start_external(s, target, Origin::Assistant(tab));
        }
        AssistantTriggerAction::Ignore => {}
    }
}

#[cfg(windows)]
pub(crate) fn focused_target_is_password(hwnd: isize) -> Result<bool, String> {
    if hwnd == 0 {
        return Err("无效窗口句柄".into());
    }
    let win = HWND(hwnd as *mut _);
    if unsafe { IsHungAppWindow(win).as_bool() } {
        return Err("目标窗口无响应，已跳过密码检查".into());
    }
    let mut target_pid = 0u32;
    let thread_id = unsafe { WinGetWindowThreadProcessId(win, Some(&mut target_pid)) };
    let target = Target {
        window: hwnd as usize,
        focus: 0,
        process: target_pid,
    };
    let _com = ComGuard::init();
    let uia = create_uia_client().ok_or_else(|| "无法初始化 UI Automation".to_owned())?;
    let focused = unsafe { uia.GetFocusedElement() }
        .map_err(|e| format!("无法读取焦点控件用于密码检查：{e}"))?;
    let pid = unsafe { focused.CurrentProcessId() }
        .map_err(|e| format!("无法确认焦点控件进程：{e}"))?;
    if focused_process_matches(target, pid) || unsafe { WinGetForegroundWindow() } == win {
        return unsafe { focused.CurrentIsPassword() }
            .map(|v| v.as_bool())
            .map_err(|e| format!("无法检查焦点控件是否受保护：{e}"));
    }
    // 目标窗口当前未持有全局焦点（例如说吧浮窗在前台）：
    // 先检查其线程独立子焦点控件，再用短路 FindFirst(IsPassword=true && IsOffscreen=false)
    // 核验窗口内不存在可见密码框；命中任意可见密码框或 UIA 报错一律 fail-closed。
    if thread_id != 0 {
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { WinGetGUIThreadInfo(thread_id, &mut gui).is_ok() }
            && !gui.hwndFocus.0.is_null()
            && gui.hwndFocus != win
        {
            let focus_el = unsafe { uia.ElementFromHandle(gui.hwndFocus) }
                .map_err(|e| format!("无法读取目标窗口焦点控件用于密码检查：{e}"))?;
            let child_belongs = unsafe { IsChild(win, gui.hwndFocus).as_bool() };
            let child_pid = unsafe { focus_el.CurrentProcessId() }
                .map_err(|e| format!("无法确认目标窗口焦点控件进程：{e}"))?;
            if !child_belongs && child_pid as u32 != target_pid {
                return Err("目标窗口焦点归属异常，已拒绝读取".into());
            }
            if unsafe { focus_el.CurrentIsPassword() }
                .map_err(|e| format!("无法检查目标窗口焦点控件是否受保护：{e}"))?
                .as_bool()
            {
                return Ok(true);
            }
        }
    }
    let root = unsafe { uia.ElementFromHandle(win) }
        .map_err(|e| format!("无法读取目标窗口用于密码框检查：{e}"))?;
    if unsafe { root.CurrentIsPassword() }
        .map_err(|e| format!("无法检查目标窗口密码属性：{e}"))?
        .as_bool()
    {
        return Ok(true);
    }
    let is_password = unsafe {
        uia.CreatePropertyCondition(
            UIA_IsPasswordPropertyId,
            &windows::core::VARIANT::from(true),
        )
    }
    .map_err(|e| format!("无法构建密码框检查条件：{e}"))?;
    let not_offscreen = unsafe {
        uia.CreatePropertyCondition(
            UIA_IsOffscreenPropertyId,
            &windows::core::VARIANT::from(false),
        )
    }
    .map_err(|e| format!("无法构建可见性检查条件：{e}"))?;
    let cond = unsafe { uia.CreateAndCondition(&is_password, &not_offscreen) }
        .map_err(|e| format!("无法组合密码框检查条件：{e}"))?;
    match unsafe { root.FindFirst(TreeScope_Descendants, &cond) } {
        Ok(_password_elem) => Ok(true),
        Err(err) if err.code().0 == 0 => Ok(false),
        Err(err) => Err(format!("无法遍历目标窗口检查可见密码框：{err}")),
    }
}

#[cfg(windows)]
pub(crate) fn read_debug_uia_sections(hwnd: isize) -> (String, String, String, String) {
    let _com = ComGuard::init();
    let Some(uia) = create_uia_client() else {
        return Default::default();
    };
    let mut target_pid = 0u32;
    unsafe { WinGetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut target_pid)) };
    let target = Target {
        window: hwnd as usize,
        focus: 0,
        process: target_pid,
    };
    // 仅采信归属目标窗口进程的焦点控件，防止读取到调试窗或后台受保护应用的焦点。
    let focused_in_target = unsafe { uia.GetFocusedElement() }.ok().filter(|el| {
        unsafe { el.CurrentProcessId() }
            .ok()
            .is_some_and(|pid| focused_process_matches(target, pid))
    });
    let elem = focused_in_target
        .or_else(|| unsafe { uia.ElementFromHandle(HWND(hwnd as *mut _)) }.ok());
    let Some(field) = elem else {
        return Default::default();
    };
    if unsafe { field.CurrentIsPassword() }.is_ok_and(|p| p.as_bool()) {
        return Default::default();
    }
    let mut selected = String::new();
    let mut focused = String::new();
    let mut caret = String::new();
    let mut document = String::new();
    if let Ok(pattern) = unsafe { field.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) } {
        if let Ok(arr) = unsafe { pattern.GetSelection() }
            && let Ok(len) = unsafe { arr.Length() }
            && len > 0
            && let Ok(range) = unsafe { arr.GetElement(0) }
            && let Ok(txt) = unsafe { range.GetText(500) }
        {
            selected = txt.to_string();
        }
        if let Ok(doc_range) = unsafe { pattern.DocumentRange() }
            && let Ok(txt) = unsafe { doc_range.GetText(1500) }
        {
            document = txt.to_string();
        }
    }
    if let Ok(val) = unsafe { field.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
        && let Ok(txt) = unsafe { val.CurrentValue() }
    {
        focused = txt.to_string();
    }
    if focused.is_empty() && !document.is_empty() {
        focused = document.chars().take(400).collect();
    }
    if let Some(vis) = visible_text(&field, 600) {
        caret = vis;
    }
    (selected, focused, caret, document)
}

pub fn trigger(s: Studio, target: Option<Target>) {
    trigger_with_profile(s, target, None);
}

pub fn trigger_profile(s: Studio, target: Option<Target>, profile_id: String) {
    trigger_with_profile(s, target, Some(profile_id));
}

fn trigger_with_profile(s: Studio, target: Option<Target>, profile_id: Option<String>) {
    if s.preview || s.exiting.get() {
        return;
    }
    if let Some((page, activity)) = s.busy.get_untracked()
        && !s.is_dev_smart_test_untracked()
    {
        if activity == Activity::Mic
            && (page == Page::Dictation
                || (page == Page::Assistant && !s.interpreting.active.get_untracked()))
        {
            s.stop()
        }
        return;
    }
    if let Some(pid) = profile_id.as_deref()
        && !s
            .prefs
            .with_untracked(|p| p.profiles.iter().any(|item| item.enabled && item.id == pid))
    {
        return;
    }
    s.active_profile_id.replace(profile_id);
    // 正在主窗口「试说区」内试说时走内嵌试说流；主窗口内其余输入框（含各类弹窗）走统一前台注入流；
    // 前台无窗口焦点（桌面/任务栏等）时同样允许开始听写，结束后降级写剪贴板并提示「已复制，请粘贴」。
    let use_inline_trial = target.is_some_and(Target::is_own_process)
        && s.page.get_untracked() == Page::Dictation
        && s.layout.get_untracked() != crate::application::Layout::Pro
        && s.trying.get_untracked()
        && s.modal.get_untracked().is_none();
    if use_inline_trial {
        toggle_dictation(s);
        if !matches!(
            s.busy.get_untracked(),
            Some((Page::Dictation, Activity::Mic | Activity::Preparing))
        ) {
            s.active_profile_id.replace(None);
        }
    } else if s.modal.get_untracked() != Some(crate::onboarding::DIALOG) {
        let resolved = target.unwrap_or(Target {
            process: 0,
            window: 0,
            focus: 0,
        });
        start_external(s, resolved, Origin::Shortcut);
        if !matches!(
            s.busy.get_untracked(),
            Some((Page::Dictation, Activity::Mic | Activity::Preparing))
        ) {
            s.active_profile_id.replace(None);
        }
    } else {
        s.active_profile_id.replace(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_injection_target_allows_unknown_and_blocks_only_password_or_non_editable() {
        assert_eq!(
            validate_injection_target(TargetInjectionCheck {
                is_sensitive: false,
                editable: Some(true),
            }),
            Ok(())
        );
        // Electron / Chromium / VS Code / 终端等未实现 ValuePattern 的控件返回 None，必须保守放行。
        assert_eq!(
            validate_injection_target(TargetInjectionCheck {
                is_sensitive: false,
                editable: None,
            }),
            Ok(())
        );
        assert!(
            validate_injection_target(TargetInjectionCheck {
                is_sensitive: true,
                editable: None,
            })
            .is_err()
        );
        assert!(
            validate_injection_target(TargetInjectionCheck {
                is_sensitive: false,
                editable: Some(false),
            })
            .is_err()
        );
    }

    #[test]
    fn target_same_window_ignores_internal_child_focus_drift_and_delivered_trims_trailing_newline() {
        let a = Target {
            process: 42,
            window: 0x1000,
            focus: 0,
        };
        let b = Target {
            process: 42,
            window: 0x1000,
            focus: 0x2000,
        };
        let other = Target {
            process: 42,
            window: 0x3000,
            focus: 0x2000,
        };
        assert!(a.same_window(b));
        assert!(!a.same_window(other));
        assert_eq!(delivered_text("你好\n第二行\r\n"), "你好\n第二行");
    }

    #[test]
    fn rapid_click_verdict_falls_back_to_ibeam_only_when_uia_unknown() {
        assert!(should_trigger_rapid_click_input(InputHitEditability::Editable, false));
        assert!(!should_trigger_rapid_click_input(InputHitEditability::NotEditable, true));
        assert!(should_trigger_rapid_click_input(InputHitEditability::Unknown, true));
        assert!(!should_trigger_rapid_click_input(InputHitEditability::Unknown, false));
    }

    #[cfg(windows)]
    #[test]
    fn previous_delivery_checks_control_position_and_exact_text() {
        let mut start = Anchor {
            target: Target {
                process: 3,
                window: 10,
                focus: 12,
            },
            field: vec![3, 1],
            offset: 4,
        };
        let previous = Previous::new(start.target, Some(start.clone()), "文字🎤\r\n", false).unwrap();
        let pasted = Previous::new(start.target, Some(start.clone()), "文字🎤\n", true).unwrap();
        assert!(pasted.matches(&start, "文字🎤\r\n"));
        assert!(!pasted.matches(&start, "文字🎤"));
        assert!(previous.matches(&start, "文字🎤"));
        assert!(!previous.matches(&start, "文字🎧"));
        start.offset += 1;
        assert!(!previous.matches(&start, "文字🎤"));
        start.offset -= 1;
        start.field[1] += 1;
        assert!(!previous.matches(&start, "文字🎤"));
        assert!(Previous::new(start.target, Some(start), &"字".repeat(1001), false).is_none());
    }
    #[test]
    fn assistant_keeps_voice_instructions_separate_from_selected_text() {
        use engine::Task;
        assert_eq!(
            Task::Edit.input("原文".into(), "请精简".into()),
            ("原文".into(), "请精简".into())
        );
        assert_eq!(
            Task::Translate.input(String::new(), "原文".into()),
            ("原文".into(), String::new())
        );
        assert_eq!(
            Task::Ask.input("原文".into(), "意思".into()).0,
            "意思\n\n选区（仅作为上下文）：\n原文"
        );
    }
    #[test]
    fn paste_preserves_lines_and_tabs_without_auto_submit() {
        let value = paste_value("第一行\r\n第二行\n\t🎤\r").unwrap();
        assert_eq!(value, "第一行\r\n第二行\r\n\t🎤\r\n");
        assert!(multiline(&value));
        assert!(multiline("文\u{2028}字"));
        assert!(paste_value("前\0后").is_err());
    }
    #[test]
    fn should_use_paste_for_delivery_switches_multiline_to_paste_in_typing_mode() {
        assert!(should_use_paste_for_delivery(true, "单行文本"));
        assert!(should_use_paste_for_delivery(true, "第一行\n第二行"));
        assert!(!should_use_paste_for_delivery(false, "单行文本"));
        assert!(!should_use_paste_for_delivery(false, "含\t制表符的单行"));
        assert!(!should_use_paste_for_delivery(
            false,
            delivered_text("单行末尾换行\r\n")
        ));
        assert!(should_use_paste_for_delivery(false, "第一行\n第二行"));
        assert!(should_use_paste_for_delivery(false, "第一行\r\n第二行"));
        assert!(should_use_paste_for_delivery(false, "第一行\r第二行"));
        assert!(should_use_paste_for_delivery(false, "第一行\u{2028}第二行"));
        assert!(should_use_paste_for_delivery(false, "第一行\u{2029}第二行"));
    }
    #[cfg(windows)]
    #[test]
    fn text_input_preserves_surrogate_pairs_without_submitting() {
        let events = unicode_events("说🎤\r\n").unwrap();
        let units = "说🎤".encode_utf16().collect::<Vec<_>>();
        assert_eq!(events.len(), units.len() * 2);
        for (pair, unit) in events.chunks_exact(2).zip(units) {
            for (i, event) in pair.iter().enumerate() {
                let key = unsafe { event.Anonymous.ki };
                assert_eq!(key.wScan, unit);
                assert!(key.dwFlags.contains(KEYEVENTF_UNICODE));
                assert_eq!(key.dwFlags.contains(KEYEVENTF_KEYUP), i == 1)
            }
        }
        assert!(unicode_events("第一行\n第二行").is_ok());
        for text in ["文\u{2028}字", "文\u{2029}字", "前\0后"] {
            assert!(unicode_events(text).is_err())
        }
    }

    #[test]
    fn verified_answer_insert_rejects_tab_switch_password_cancel_and_focus_drift() {
        let target = Target {
            process: 100,
            window: 0x1234,
            focus: 0x5678,
        };
        let expected = VerifiedInputTarget {
            target,
            field_runtime_id: vec![42, 7, 9],
            app_name: "chrome.exe".into(),
            window_title: None,
            selection_digest: Some(sha256_text("原选区")),
            caret_offset: Some(12),
        };
        let valid_probe = LiveTargetProbe {
            window_alive: true,
            minimized: false,
            foreground_target: Some(Target {
                process: 100,
                window: 0x1234,
                focus: 0,
            }),
            app_name: "chrome.exe".into(),
            window_title: None,
            editable: true,
            is_password: false,
            is_readonly: false,
            has_focus: true,
            is_enabled: true,
            field_runtime_id: Some(vec![42, 7, 9]),
            selection_digest: Some(sha256_text("原选区")),
            caret_offset: Some(12),
        };
        assert!(verify_live_target(&expected, &valid_probe, false, false).is_ok());

        // 无 UIA runtime_id 的自绘编辑器（如 Electron 自定义输入区）：仍校验同窗口、同应用、非密码与非只读。
        let custom_expected = VerifiedInputTarget {
            target,
            field_runtime_id: Vec::new(),
            app_name: "Antigravity.exe".into(),
            window_title: None,
            selection_digest: None,
            caret_offset: None,
        };
        let mut custom_probe = valid_probe.clone();
        custom_probe.app_name = "Antigravity.exe".into();
        custom_probe.field_runtime_id = None;
        assert!(verify_live_target(&custom_expected, &custom_probe, false, false).is_ok());

        // 1. 同一 HWND 内切换浏览器标签页或输入框：runtime_id 变化必须拒绝。
        let mut switched_tab = valid_probe.clone();
        switched_tab.field_runtime_id = Some(vec![42, 7, 10]);
        assert!(verify_live_target(&expected, &switched_tab, false, false).is_err());

        // 2. 控件销毁、只读、密码框或失焦必须拒绝。
        let mut pw = valid_probe.clone();
        pw.is_password = true;
        assert!(verify_live_target(&expected, &pw, false, false).is_err());

        let mut ro = valid_probe.clone();
        ro.is_readonly = true;
        assert!(verify_live_target(&expected, &ro, false, false).is_err());

        let mut closed = valid_probe.clone();
        closed.window_alive = false;
        assert!(verify_live_target(&expected, &closed, false, false).is_err());

        // 3. 选区或光标位置变化、切换到其他窗口、受保护应用、修饰键未松开、取消任务一律拒绝。
        let mut sel_changed = valid_probe.clone();
        sel_changed.selection_digest = Some(sha256_text("其他文本"));
        assert!(verify_live_target(&expected, &sel_changed, false, false).is_err());

        let mut caret_moved = valid_probe.clone();
        caret_moved.caret_offset = Some(15);
        assert!(verify_live_target(&expected, &caret_moved, false, false).is_err());

        let mut other_win = valid_probe.clone();
        other_win.foreground_target = Some(Target {
            process: 200,
            window: 0x9999,
            focus: 0x9999,
        });
        assert!(verify_live_target(&expected, &other_win, false, false).is_err());

        let mut sensitive_app = valid_probe.clone();
        sensitive_app.app_name = "1Password.exe".into();
        assert!(verify_live_target(&expected, &sensitive_app, false, false).is_err());

        assert!(verify_live_target(&expected, &valid_probe, true, false).is_err());
        assert!(verify_live_target(&expected, &valid_probe, false, true).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_previous_trims_trailing_newlines_and_enforces_bounds() {
        let target = Target::for_test(42, 0x2000);
        let prev = Previous::macos(target, "你好，macOS！\r\n").unwrap();
        assert_eq!(prev.target, target);
        assert_eq!(prev.text, "你好，macOS！");
        assert!(Previous::macos(target, "  \r\n ").is_none());
        assert!(Previous::macos(target, &"字".repeat(1000)).is_some());
        assert!(Previous::macos(target, &"字".repeat(1001)).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_verified_insert_rejects_same_window_tab_switch_and_focus_fingerprint_mismatch() {
        use crate::macos_native::{MacAccessibilityBounds, MacAccessibilityContext};

        let target = Target::for_test(512, 0x3300);
        let win_bounds = MacAccessibilityBounds {
            x: 100.0,
            y: 80.0,
            width: 1200.0,
            height: 800.0,
        };
        let tab_a_ax = MacAccessibilityContext {
            window_title: Some("文档 A - Google Chrome".into()),
            focused_role: Some("AXTextArea".into()),
            focused_title: Some("消息输入".into()),
            focused_dom_identifier: Some("prompt-textarea".into()),
            focused_bounds: Some(MacAccessibilityBounds {
                x: 220.0,
                y: 680.0,
                width: 720.0,
                height: 88.0,
            }),
            selection_location: Some(4),
            selection_length: Some(0),
            ..Default::default()
        };
        let fp_a = macos::ax_focus_fingerprint(&tab_a_ax, Some(&win_bounds));
        assert!(!fp_a.is_empty());
        let expected = VerifiedInputTarget {
            target,
            field_runtime_id: fp_a.clone(),
            app_name: "Google Chrome".into(),
            window_title: tab_a_ax.window_title.clone(),
            selection_digest: macos::ax_selection_digest(&tab_a_ax),
            caret_offset: Some(4),
        };
        let valid_probe = LiveTargetProbe {
            window_alive: true,
            minimized: false,
            foreground_target: Some(target),
            app_name: "Google Chrome".into(),
            window_title: Some("文档 A - Google Chrome".into()),
            editable: true,
            is_password: false,
            is_readonly: false,
            has_focus: true,
            is_enabled: true,
            field_runtime_id: Some(fp_a.clone()),
            selection_digest: macos::ax_selection_digest(&tab_a_ax),
            caret_offset: Some(4),
        };
        assert!(verify_live_target(&expected, &valid_probe, false, false).is_ok());

        // 拖动原窗口但仍是同一输入框时相对坐标不变，指纹仍匹配。
        let moved_win = MacAccessibilityBounds {
            x: 340.0,
            y: 160.0,
            width: 1200.0,
            height: 800.0,
        };
        let mut moved_ax = tab_a_ax.clone();
        moved_ax.focused_bounds = Some(MacAccessibilityBounds {
            x: 460.0,
            y: 760.0,
            width: 720.0,
            height: 88.0,
        });
        assert_eq!(
            macos::ax_focus_fingerprint(&moved_ax, Some(&moved_win)),
            fp_a
        );

        // 同窗口切换标签页（CGWindowID/PID 均未变，但窗口标题变化）必须拦截。
        let mut switched_tab = valid_probe.clone();
        switched_tab.window_title = Some("邮件 B - Google Chrome".into());
        assert!(verify_live_target(&expected, &switched_tab, false, false).is_err());

        // 同窗口标题缺失（无法核对标签页）按 fail-closed 拦截。
        let mut missing_title = valid_probe.clone();
        missing_title.window_title = None;
        assert!(verify_live_target(&expected, &missing_title, false, false).is_err());

        // 同标签页切换到另一输入框（DOM ID 或控件位置变化导致指纹失配）必须拦截。
        let mut other_input_ax = tab_a_ax.clone();
        other_input_ax.focused_dom_identifier = Some("search-box".into());
        let fp_other = macos::ax_focus_fingerprint(&other_input_ax, Some(&win_bounds));
        assert_ne!(fp_other, fp_a);
        let mut switched_input = valid_probe.clone();
        switched_input.field_runtime_id = Some(fp_other);
        assert!(verify_live_target(&expected, &switched_input, false, false).is_err());

        // 选区内容变化必须拦截。
        let mut sel_changed_ax = tab_a_ax;
        sel_changed_ax.selected_text = Some("新选中文字".into());
        sel_changed_ax.selection_length = Some(5);
        let mut sel_changed = valid_probe;
        sel_changed.selection_digest = macos::ax_selection_digest(&sel_changed_ax);
        assert!(verify_live_target(&expected, &sel_changed, false, false).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn voice_ime_session_commits_single_line_and_falls_back_on_multiline_switch_or_error() {
        use sayit_sdk_host::ime_host::ImeCommitBridge;
        use std::sync::atomic::{AtomicBool, AtomicU64};
        use std::sync::{Arc, Mutex};

        struct MockBridge {
            active: AtomicBool,
            focused_sid: AtomicU64,
            expected_hwnd: Mutex<Option<u64>>,
            fail_commit: AtomicBool,
            events: Mutex<Vec<String>>,
        }

        impl MockBridge {
            fn new(active: bool, sid: u64, hwnd: Option<u64>) -> Arc<Self> {
                Arc::new(Self {
                    active: AtomicBool::new(active),
                    focused_sid: AtomicU64::new(sid),
                    expected_hwnd: Mutex::new(hwnd),
                    fail_commit: AtomicBool::new(false),
                    events: Mutex::new(Vec::new()),
                })
            }

            fn events(&self) -> Vec<String> {
                self.events.lock().unwrap().clone()
            }
        }

        impl ImeCommitBridge for MockBridge {
            fn active_ime_session_for_foreground(&self, foreground_hwnd: Option<u64>) -> Option<u64> {
                if !self.active.load(Ordering::Acquire) {
                    return None;
                }
                let sid = self.focused_sid.load(Ordering::Acquire);
                if sid == 0 {
                    return None;
                }
                let expected = *self.expected_hwnd.lock().unwrap();
                let matched = match (expected, foreground_hwnd) {
                    (Some(e), Some(fg)) => e == fg,
                    _ => true,
                };
                matched.then_some(sid)
            }

            fn is_ime_session_active_for_foreground(
                &self,
                session_id: u64,
                foreground_hwnd: Option<u64>,
            ) -> bool {
                self.active_ime_session_for_foreground(foreground_hwnd) == Some(session_id)
            }

            fn push_voice_composition(
                &self,
                session_id: u64,
                text: &str,
                cursor: i32,
            ) -> Result<(), String> {
                self.events
                    .lock()
                    .unwrap()
                    .push(format!("sid{session_id}:comp:{text}:{cursor}"));
                Ok(())
            }

            fn commit_voice_text(&self, session_id: u64, text: &str) -> Result<(), String> {
                if self.fail_commit.load(Ordering::Acquire)
                    || !self.active.load(Ordering::Acquire)
                    || self.focused_sid.load(Ordering::Acquire) != session_id
                {
                    return Err("commit failed".into());
                }
                self.events
                    .lock()
                    .unwrap()
                    .push(format!("sid{session_id}:commit:{text}"));
                Ok(())
            }

            fn cancel_voice_composition(&self, session_id: u64) -> Result<(), String> {
                self.events
                    .lock()
                    .unwrap()
                    .push(format!("sid{session_id}:cancel"));
                Ok(())
            }
        }

        // 单行文本原生提交成功，零组合串干扰。
        let bridge = MockBridge::new(true, 1, Some(1001));
        let mut session = VoiceImeSession::new(Some(bridge.clone()), Some(1001), true);
        assert_eq!(session.track(), VoiceDeliveryTrack::NativeIme);
        assert_eq!(session.try_commit("你好，世界！").unwrap(), true);
        assert_eq!(bridge.events(), vec!["sid1:commit:你好，世界！"]);

        // 多行文本自动降级至剪贴板，不调用 TSF。
        let bridge_ml = MockBridge::new(true, 1, Some(1001));
        let mut session_ml = VoiceImeSession::new(Some(bridge_ml.clone()), Some(1001), true);
        assert_eq!(session_ml.try_commit("第一行\n第二行").unwrap(), false);
        assert_eq!(session_ml.track(), VoiceDeliveryTrack::Clipboard);
        assert!(bridge_ml.events().is_empty());

        // 焦点切换至新会话时自动降级。
        let bridge_sw = MockBridge::new(true, 1, Some(1001));
        let mut session_sw = VoiceImeSession::new(Some(bridge_sw.clone()), Some(1001), true);
        bridge_sw.focused_sid.store(2, Ordering::Release);
        assert_eq!(session_sw.try_commit("切窗文本").unwrap(), false);
        assert_eq!(session_sw.track(), VoiceDeliveryTrack::Clipboard);
        assert!(bridge_sw.events().is_empty());

        // 原生提交报错时降级并向上返回 Err 以便记录/兜底。
        let bridge_err = MockBridge::new(true, 1, Some(1001));
        let mut session_err = VoiceImeSession::new(Some(bridge_err.clone()), Some(1001), true);
        bridge_err.fail_commit.store(true, Ordering::Release);
        assert!(session_err.try_commit("失败降级").is_err());
        assert_eq!(session_err.track(), VoiceDeliveryTrack::Clipboard);

        // 输入法未运行时直接停留在剪贴板轨道。
        let mut session_none = VoiceImeSession::new(None, Some(1001), true);
        assert_eq!(session_none.track(), VoiceDeliveryTrack::Clipboard);
        assert_eq!(session_none.try_commit("测试").unwrap(), false);
    }

    #[test]
    fn ask_selection_decision_reads_readonly_uia_then_clipboard_while_blocking_sensitive() {
        let mut copied = false;
        let (sens, text) = resolve_ask_selection_decision(
            true,
            false,
            true,
            false,
            UiaSelectionRead::Selected("secret".into()),
            || {
                copied = true;
                Some("clip".into())
            },
        );
        assert!(sens && text.is_empty() && !copied);

        let mut copied = false;
        let (sens, text) = resolve_ask_selection_decision(
            false,
            false,
            true,
            true,
            UiaSelectionRead::Selected("pwd".into()),
            || {
                copied = true;
                Some("clip".into())
            },
        );
        assert!(sens && text.is_empty() && !copied);

        // 只读控件通过 UIA 直接读到选区时，不触发剪贴板复制
        let mut copied = false;
        let (sens, text) = resolve_ask_selection_decision(
            false,
            false,
            true,
            false,
            UiaSelectionRead::Selected("网页选中文本".into()),
            || {
                copied = true;
                Some("clip".into())
            },
        );
        assert!(!sens && text == "网页选中文本" && !copied);

        // 系统接口明确返回「没有选中文字」时，提问绝不发 Ctrl+C，按无选区继续
        let mut copied = false;
        let (sens, text) = resolve_ask_selection_decision(
            false,
            false,
            true,
            false,
            UiaSelectionRead::Empty,
            || {
                copied = true;
                Some("整行误复制".into())
            },
        );
        assert!(!sens && text.is_empty() && !copied);

        // 终端类程序即使 UIA 不可用，也绝不发 Ctrl+C
        let mut copied = false;
        let (sens, text) = resolve_ask_selection_decision(
            false,
            true,
            true,
            false,
            UiaSelectionRead::Unavailable,
            || {
                copied = true;
                Some("terminal".into())
            },
        );
        assert!(!sens && text.is_empty() && !copied);

        // 非终端、UIA 读不到且确认非密码框时，回退复制方式
        let mut copied = false;
        let (sens, text) = resolve_ask_selection_decision(
            false,
            false,
            true,
            false,
            UiaSelectionRead::Unavailable,
            || {
                copied = true;
                Some("PDF 选中文本".into())
            },
        );
        assert!(!sens && text == "PDF 选中文本" && copied);

        // UIA 探测失败无法排除密码框时，保守不触发复制
        let mut copied = false;
        let (sens, text) = resolve_ask_selection_decision(
            false,
            false,
            false,
            false,
            UiaSelectionRead::Unavailable,
            || {
                copied = true;
                Some("clip".into())
            },
        );
        assert!(!sens && text.is_empty() && !copied);
    }

    #[test]
    fn terminal_detection_late_clipboard_restore_and_window_title_verification() {
        for term in [
            "WindowsTerminal.exe",
            "powershell.exe",
            "pwsh",
            "cmd.exe",
            "wezterm-gui.exe",
            "alacritty",
            "iTerm2",
        ] {
            assert!(is_terminal_app_name(term), "should detect terminal: {term}");
        }
        assert!(!is_terminal_app_name("chrome.exe"));
        assert!(!is_terminal_app_name("notepad.exe"));

        // 仅在序列号变化稳定、本程序未发起新事务、仍在原窗、未按 Ctrl 且归属原进程时恢复
        assert!(should_restore_clipboard_backup(
            true,
            true,
            true,
            true,
            false,
            Some(42),
            42
        ));
        assert!(!should_restore_clipboard_backup(
            false, true, true, true, false, Some(42), 42
        ));
        assert!(!should_restore_clipboard_backup(
            true, false, true, true, false, Some(42), 42
        ));
        assert!(!should_restore_clipboard_backup(
            true, true, false, true, false, Some(42), 42
        ));
        assert!(!should_restore_clipboard_backup(
            true, true, true, false, false, Some(42), 42
        ));
        assert!(!should_restore_clipboard_backup(
            true, true, true, true, true, Some(42), 42
        ));
        assert!(!should_restore_clipboard_backup(
            true, true, true, true, false, Some(99), 42
        ));

        // 窗口标题变化时拒绝自动插入（防止同 HWND 切换标签页或聊天会话误插）
        let t = Target {
            process: 1001,
            window: 2002,
            focus: 0,
        };
        let expected = VerifiedInputTarget {
            target: t,
            field_runtime_id: Vec::new(),
            app_name: "chrome.exe".into(),
            window_title: Some("文档 A - Chrome".into()),
            selection_digest: None,
            caret_offset: None,
        };
        let mut live = LiveTargetProbe {
            window_alive: true,
            minimized: false,
            foreground_target: Some(t),
            app_name: "chrome.exe".into(),
            window_title: Some("文档 A - Chrome".into()),
            editable: true,
            is_password: false,
            is_readonly: false,
            has_focus: true,
            is_enabled: true,
            field_runtime_id: None,
            selection_digest: None,
            caret_offset: None,
        };
        assert!(verify_live_target(&expected, &live, false, false).is_ok());
        live.window_title = Some("文档 B - Chrome".into());
        assert!(verify_live_target(&expected, &live, false, false).is_err());
    }

    #[test]
    fn assistant_trigger_action_allows_ask_on_empty_desktop_and_non_assistant_own_page() {
        let own = Target {
            process: std::process::id(),
            window: 100,
            focus: 0,
        };
        let external = Target {
            process: std::process::id().wrapping_add(1).max(1),
            window: 200,
            focus: 0,
        };

        // 桌面无前景窗口：提问应允许以空目标启动外部录音，翻译/选区编辑忽略
        assert_eq!(
            resolve_assistant_trigger_action(2, None, false, false),
            AssistantTriggerAction::External(Target::empty())
        );
        assert_eq!(
            resolve_assistant_trigger_action(0, None, false, false),
            AssistantTriggerAction::Ignore
        );
        assert_eq!(
            resolve_assistant_trigger_action(1, None, false, false),
            AssistantTriggerAction::Ignore
        );

        // 焦点在本应用非助手页：提问仍以空目标启动，在助手页无弹窗时走页内语音输入
        assert_eq!(
            resolve_assistant_trigger_action(2, Some(own), true, false),
            AssistantTriggerAction::External(Target::empty())
        );
        assert_eq!(
            resolve_assistant_trigger_action(2, Some(own), true, true),
            AssistantTriggerAction::InAppVoice
        );

        // 外部前景窗口：按原目标启动
        assert_eq!(
            resolve_assistant_trigger_action(2, Some(external), false, false),
            AssistantTriggerAction::External(external)
        );
    }
}
