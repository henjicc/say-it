use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use image::DynamicImage;
use windows::core::{Interface, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
    IUIAutomationTextEditPattern, IUIAutomationTextPattern2, IUIAutomationValuePattern,
    UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_DataItemControlTypeId,
    UIA_EditControlTypeId, UIA_HeaderControlTypeId, UIA_HeaderItemControlTypeId,
    UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId, UIA_IsReadOnlyAttributeId,
    UIA_ListControlTypeId, UIA_ListItemControlTypeId, UIA_MenuBarControlTypeId,
    UIA_MenuControlTypeId, UIA_MenuItemControlTypeId, UIA_PaneControlTypeId,
    UIA_RadioButtonControlTypeId, UIA_ScrollBarControlTypeId, UIA_SeparatorControlTypeId,
    UIA_SliderControlTypeId, UIA_SplitButtonControlTypeId, UIA_StatusBarControlTypeId,
    UIA_TabItemControlTypeId, UIA_TableControlTypeId, UIA_TextEditPatternId,
    UIA_TextPattern2Id, UIA_ThumbControlTypeId, UIA_TitleBarControlTypeId,
    UIA_ToolBarControlTypeId, UIA_TreeControlTypeId, UIA_TreeItemControlTypeId,
    UIA_ValuePatternId, UIA_WindowControlTypeId, UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible, SetForegroundWindow,
    WindowFromPoint, GUITHREADINFO, GUI_CARETBLINKING, GWL_EXSTYLE, GWL_STYLE, GW_OWNER,
    WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use super::model::{
    ActivationTarget, ActiveAppContextExtractionMethod, AppIdentity, CaptureOptions, CaptureStatus,
    CapturedActiveAppContext, ContextSource, TargetInjectionCheck,
};
use super::InputHitEditability;
use super::normalize::{enforce_selection_budget, enforce_total_budget, normalize_text};
use super::{native_probe, ocr, screen_capture, ActiveAppContextProvider};

pub(crate) struct WindowsActiveAppContextProvider;

pub(crate) struct PreparedOcrCapture {
    context: CapturedActiveAppContext,
    image: Option<DynamicImage>,
    ocr_provider: crate::providers::capabilities::OcrProvider,
    max_chars: usize,
}

impl PreparedOcrCapture {
    pub(crate) fn without_image(
        context: CapturedActiveAppContext,
        ocr_provider: crate::providers::capabilities::OcrProvider,
        max_chars: usize,
    ) -> Self {
        Self {
            context,
            image: None,
            ocr_provider,
            max_chars,
        }
    }

    pub(crate) fn has_image(&self) -> bool {
        self.image.is_some()
    }

    pub(crate) fn context_for_fallback(&self) -> CapturedActiveAppContext {
        self.context.clone()
    }

    pub(crate) fn into_context(self) -> CapturedActiveAppContext {
        self.context
    }
}

/// 本进程内的悬浮窗（胶囊、悬浮球、菜单、字幕、助手浮窗等）都带 TOOLWINDOW 或 NOACTIVATE；
/// 主窗口本身是常规应用窗口，允许在其中任意输入框里直接使用语音输入。
fn is_own_overlay_ex_style(ex_style: u32) -> bool {
    (ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0
}

fn is_own_overlay_window(window: HWND, process_id: u32) -> bool {
    if process_id != std::process::id() {
        return false;
    }
    let ex_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    is_own_overlay_ex_style(ex_style)
}

pub(crate) fn activation_target() -> Option<ActivationTarget> {
    let window = unsafe { GetForegroundWindow() };
    if window.0.is_null() {
        return None;
    }
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    if process_id == 0 || is_own_overlay_window(window, process_id) {
        return None;
    }
    let mut cursor = POINT::default();
    let cursor_position = unsafe { GetCursorPos(&mut cursor) }
        .is_ok()
        .then_some((cursor.x, cursor.y));
    Some(ActivationTarget {
        window_handle: window.0 as isize,
        process_id,
        cursor_position,
    })
}

pub(crate) fn activate_target(target: ActivationTarget) -> Result<(), String> {
    let window = HWND(target.window_handle as *mut std::ffi::c_void);
    if unsafe { GetForegroundWindow() } == window {
        return Ok(());
    }
    if unsafe { SetForegroundWindow(window) }.as_bool() {
        Ok(())
    } else {
        Err("无法重新激活语音输入开始时的目标窗口".into())
    }
}

/// 能确定不是输入框的纯交互控件；窗口、面板、文档、分组、文本、组合框与自定义控件里可能自绘着
/// 输入框或终端（例如 Windows Terminal 的 TermControl、contenteditable role="combobox"），不能一刀切判为不可输入。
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

/// 连击命中时额外排除的窗口框架与纯装饰控件，避免在标题栏、状态栏、菜单栏或分隔线上误触发。
const RAPID_CLICK_CHROME_CONTROL_TYPES: [UIA_CONTROLTYPE_ID; 6] = [
    UIA_HeaderControlTypeId,
    UIA_MenuBarControlTypeId,
    UIA_SeparatorControlTypeId,
    UIA_StatusBarControlTypeId,
    UIA_ThumbControlTypeId,
    UIA_TitleBarControlTypeId,
];

/// 富文本（如 contenteditable）点击时焦点可能落在内部文本子节点，仅向上看有限几层即可命中可编辑容器，
/// 绝不向上遍历整棵 DOM 树，避免 Electron/Chromium 跨进程卡死。
const RAPID_CLICK_ANCESTOR_DEPTH: usize = 3;
const RAPID_CLICK_RECT_TOLERANCE_PX: i32 = 8;
const HIDDEN_PROXY_MAX_SIDE_PX: i32 = 12;

/// 限制每次 UIA 跨进程调用的事务与连接超时（毫秒），防止目标窗口（尤其是 Electron/Chromium）
/// 繁忙或切换焦点时让调用方和目标 UI 线程长时间互相卡死（Windows 默认 10～20 秒）。
const UIA_TIMEOUT_MS: u32 = 400;

pub(super) fn create_uia_automation(context: &str) -> Result<IUIAutomation, String> {
    unsafe {
        if let Ok(automation2) =
            CoCreateInstance::<_, IUIAutomation2>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        {
            let _ = automation2.SetTransactionTimeout(UIA_TIMEOUT_MS);
            let _ = automation2.SetConnectionTimeout(UIA_TIMEOUT_MS);
            if let Ok(automation) = automation2.cast::<IUIAutomation>() {
                return Ok(automation);
            }
        }
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|error| format!("无法初始化 {context}：{error}"))
    }
}

pub(super) fn target_is_hung(target: ActivationTarget) -> bool {
    let window = HWND(target.window_handle as *mut std::ffi::c_void);
    !window.0.is_null() && unsafe { IsHungAppWindow(window).as_bool() }
}

fn target_window_caret(target: ActivationTarget) -> Option<GUITHREADINFO> {
    let window = HWND(target.window_handle as *mut std::ffi::c_void);
    if window.0.is_null() {
        return None;
    }
    let thread_id = unsafe { GetWindowThreadProcessId(window, None) };
    if thread_id == 0 {
        return None;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetGUIThreadInfo(thread_id, &mut info) }.ok()?;
    if info.hwndCaret.0.is_null() || info.hwndCaret != info.hwndFocus {
        return None;
    }
    let blinking = (info.flags.0 & GUI_CARETBLINKING.0) != 0;
    let has_rect = info.rcCaret.right > info.rcCaret.left || info.rcCaret.bottom > info.rcCaret.top;
    (blinking || has_rect).then_some(info)
}

impl ActivationTarget {
    /// Only a visible caret belonging to this target can disambiguate a spanning window.
    pub(crate) fn caret_screen_point(self) -> Option<(i32, i32)> {
        let info = target_window_caret(self)?;
        if info.hwndActive.0 as isize != self.window_handle || info.rcCaret.bottom <= info.rcCaret.top {
            return None;
        }
        let mut point = POINT {
            x: info.rcCaret.left,
            y: info.rcCaret.top.midpoint(info.rcCaret.bottom),
        };
        if !unsafe { ClientToScreen(info.hwndCaret, &mut point) }.as_bool() {
            return None;
        }
        let [left, top, right, bottom] = target_window_rect(self)?;
        ((left..right).contains(&point.x) && (top..bottom).contains(&point.y))
            .then_some((point.x, point.y))
    }
}

fn focused_element_editability(
    target: ActivationTarget,
    focused: &IUIAutomationElement,
) -> Result<Option<bool>, String> {
    unsafe {
        if !focused
            .CurrentIsEnabled()
            .map_err(|error| format!("无法确认焦点控件是否可用：{error}"))?
            .as_bool()
        {
            return Ok(Some(false));
        }
        let control_type = focused
            .CurrentControlType()
            .map_err(|error| format!("无法读取焦点控件类型：{error}"))?;
        // 先排除明确的纯交互非输入控件，避免滑块/滚动条的 ValuePattern 或线程级残留光标误翻为可编辑。
        if NON_INPUT_CONTROL_TYPES.contains(&control_type) {
            return Ok(Some(false));
        }
        if let Ok(pattern) =
            focused.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        {
            return pattern
                .CurrentIsReadOnly()
                .map(|value| Some(!value.as_bool()))
                .map_err(|error| format!("无法确认输入控件是否只读：{error}"));
        }
        if control_type == UIA_EditControlTypeId {
            return Ok(Some(true));
        }
        // 协议级通用正向信号：支持文本编辑/IME 组合接口，或明确非只读的 UIA/Win32 活跃光标。
        if focused
            .GetCurrentPatternAs::<IUIAutomationTextEditPattern>(UIA_TextEditPatternId)
            .is_ok()
        {
            return Ok(Some(true));
        }
        if let Ok(text2) =
            focused.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
        {
            let mut is_active = BOOL(0);
            if let Ok(range) = text2.GetCaretRange(&mut is_active) {
                if is_active.as_bool() {
                    if let Ok(read_only) = range
                        .GetAttributeValue(UIA_IsReadOnlyAttributeId)
                        .ok()
                        .and_then(|value| bool::try_from(&value).ok())
                        .ok_or(())
                    {
                        if !read_only {
                            return Ok(Some(true));
                        }
                    }
                }
            }
        }
        if target_window_caret(target).is_some() {
            return Ok(Some(true));
        }
        Ok(None)
    }
}

fn is_rapid_click_non_input_control(control_type: UIA_CONTROLTYPE_ID) -> bool {
    NON_INPUT_CONTROL_TYPES.contains(&control_type)
        || RAPID_CLICK_CHROME_CONTROL_TYPES.contains(&control_type)
}

fn rect_contains_with_tolerance(rect: [i32; 4], x: i32, y: i32, tolerance: i32) -> bool {
    rect[2] > rect[0]
        && rect[3] > rect[1]
        && x >= rect[0].saturating_sub(tolerance)
        && x <= rect[2].saturating_add(tolerance)
        && y >= rect[1].saturating_sub(tolerance)
        && y <= rect[3].saturating_add(tolerance)
}

/// 隐藏代理输入框（例如 VS Code Monaco / Google Docs 的 1px 隐藏 textarea）本身尺寸极小或位于窗口外，
/// 点击坐标落在编辑区画布上时不会落进它的矩形内。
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

fn target_window_rect(target: ActivationTarget) -> Option<[i32; 4]> {
    let window = HWND(target.window_handle as *mut std::ffi::c_void);
    if window.0.is_null() {
        return None;
    }
    let mut rect = RECT::default();
    unsafe { GetWindowRect(window, &mut rect) }
        .is_ok()
        .then_some([rect.left, rect.top, rect.right, rect.bottom])
}

/// 单个 UIA 元素的快速连击可编辑性判定（不含整窗 Win32 Caret，避免把自绘大窗口误判为全窗可输入）。
fn rapid_click_element_editability(element: &IUIAutomationElement) -> Result<Option<bool>, String> {
    unsafe {
        if element.CurrentIsPassword().is_ok_and(|value| value.as_bool()) {
            return Ok(Some(false));
        }
        if !element
            .CurrentIsEnabled()
            .map_err(|error| format!("无法确认控件是否可用：{error}"))?
            .as_bool()
        {
            return Ok(Some(false));
        }
        let control_type = element
            .CurrentControlType()
            .map_err(|error| format!("无法读取控件类型：{error}"))?;
        if is_rapid_click_non_input_control(control_type) {
            return Ok(Some(false));
        }
        if element
            .GetCurrentPatternAs::<IUIAutomationTextEditPattern>(UIA_TextEditPatternId)
            .is_ok()
        {
            return Ok(Some(true));
        }
        if let Ok(text2) =
            element.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
        {
            let mut is_active = BOOL(0);
            if let Ok(range) = text2.GetCaretRange(&mut is_active) {
                if is_active.as_bool() {
                    if let Ok(read_only) = range
                        .GetAttributeValue(UIA_IsReadOnlyAttributeId)
                        .ok()
                        .and_then(|value| bool::try_from(&value).ok())
                        .ok_or(())
                    {
                        if !read_only {
                            return Ok(Some(true));
                        }
                    }
                }
            }
        }
        if let Ok(pattern) =
            element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        {
            return pattern
                .CurrentIsReadOnly()
                .map(|value| Some(!value.as_bool()))
                .map_err(|error| format!("无法确认控件是否只读：{error}"));
        }
        if control_type == UIA_EditControlTypeId {
            return Ok(Some(true));
        }
        Ok(None)
    }
}

fn resolve_focused_with_shallow_ancestors(
    automation: &IUIAutomation,
    focused: &IUIAutomationElement,
) -> (Option<bool>, Option<IUIAutomationElement>) {
    match rapid_click_element_editability(focused) {
        Ok(Some(true)) => return (Some(true), Some(focused.clone())),
        Ok(Some(false)) => return (Some(false), None),
        Ok(None) | Err(_) => {}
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
        if let Some(root) = &root {
            if unsafe { automation.CompareElements(&parent, root) }
                .is_ok_and(|same| same.as_bool())
            {
                break;
            }
        }
        if unsafe { parent.CurrentControlType() }.ok() == Some(UIA_WindowControlTypeId) {
            break;
        }
        match rapid_click_element_editability(&parent) {
            Ok(Some(true)) => return (Some(true), Some(parent)),
            Ok(Some(false)) => return (Some(false), None),
            Ok(None) | Err(_) => current = parent,
        }
    }
    (None, None)
}

fn verdict_from_point_editability(point_editability: Option<bool>) -> InputHitEditability {
    match point_editability {
        Some(true) => InputHitEditability::Editable,
        Some(false) => InputHitEditability::NotEditable,
        None => InputHitEditability::Unknown,
    }
}

pub(crate) fn rapid_click_input_verdict(
    target: ActivationTarget,
    position: (i32, i32),
) -> InputHitEditability {
    if target_is_hung(target) {
        return InputHitEditability::Unknown;
    }
    let window_rect = target_window_rect(target);
    unsafe {
        let initialized_here = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let verdict = (|| {
            let Ok(automation) = create_uia_automation("UI Automation 连击输入区检查") else {
                return InputHitEditability::Unknown;
            };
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
            let point_editability = point_el
                .as_ref()
                .and_then(|el| rapid_click_element_editability(el).ok())
                .flatten();
            if point_editability == Some(false) {
                return InputHitEditability::NotEditable;
            }
            let trusted_point_editability = point_matches_target
                .then_some(point_editability)
                .flatten();

            let Ok(focused) = automation.GetFocusedElement() else {
                return verdict_from_point_editability(trusted_point_editability);
            };
            let Ok(focused_pid) = focused.CurrentProcessId() else {
                return verdict_from_point_editability(trusted_point_editability);
            };
            if !focused_process_matches(target, focused_pid) {
                return verdict_from_point_editability(trusted_point_editability);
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
                        if in_window && (point_el.is_none() || point_matches_target) {
                            return InputHitEditability::Editable;
                        }
                        return InputHitEditability::NotEditable;
                    }
                    if rect_contains_with_tolerance(
                        el_rect,
                        position.0,
                        position.1,
                        RAPID_CLICK_RECT_TOLERANCE_PX,
                    ) || trusted_point_editability == Some(true)
                    {
                        InputHitEditability::Editable
                    } else {
                        InputHitEditability::NotEditable
                    }
                }
                (Some(true), None) => InputHitEditability::Editable,
                (None, _) => {
                    // 未暴露标准编辑模式的独立子控件若本身挂有 Win32 Caret（例如部分自定义 Edit），
                    // 仅在不是大容器窗口/面板且点击落在该控件范围内时才直接放行；大容器留给工字光标裁决。
                    let focused_type = focused.CurrentControlType().ok();
                    let is_container = focused_type.is_some_and(|kind| {
                        kind == UIA_WindowControlTypeId || kind == UIA_PaneControlTypeId
                    });
                    if !is_container && target_window_caret(target).is_some() {
                        if let Ok(rect) = focused.CurrentBoundingRectangle() {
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
                    }
                    verdict_from_point_editability(trusted_point_editability)
                }
            }
        })();
        if initialized_here {
            CoUninitialize();
        }
        verdict
    }
}

pub(crate) fn focused_target_editability(target: ActivationTarget) -> Result<Option<bool>, String> {
    if target_is_hung(target) {
        return Err("目标窗口无响应，已跳过焦点可编辑检查".into());
    }
    unsafe {
        let initialized_here = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = (|| {
            let automation = create_uia_automation("UI Automation 焦点检查")?;
            let focused = automation
                .GetFocusedElement()
                .map_err(|error| format!("无法读取当前焦点控件：{error}"))?;
            let process_id = focused
                .CurrentProcessId()
                .map_err(|error| format!("无法确认焦点控件进程：{error}"))?;
            if !focused_process_matches(target, process_id) {
                return Ok(None);
            }
            focused_element_editability(target, &focused)
        })();
        if initialized_here {
            CoUninitialize();
        }
        result
    }
}

/// 单次 UIA 查询同时读取密码框标志与焦点可编辑性，避免注入前重复跨进程往返。
pub(super) fn inspect_target_for_injection(
    target: ActivationTarget,
) -> Result<TargetInjectionCheck, String> {
    if target_is_hung(target) {
        return Err("目标窗口无响应，已跳过焦点检查".into());
    }
    unsafe {
        let initialized_here = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = (|| {
            let automation = create_uia_automation("UI Automation 注入前焦点检查")?;
            let focused = automation
                .GetFocusedElement()
                .map_err(|error| format!("无法读取焦点控件用于注入检查：{error}"))?;
            let process_id = focused
                .CurrentProcessId()
                .map_err(|error| format!("无法确认焦点控件进程：{error}"))?;
            if !focused_process_matches(target, process_id) {
                return Ok(TargetInjectionCheck {
                    is_sensitive: false,
                    editable: None,
                });
            }
            let is_sensitive = focused
                .CurrentIsPassword()
                .map(|value| value.as_bool())
                .map_err(|error| format!("无法检查焦点控件是否受保护：{error}"))?;
            if is_sensitive {
                return Ok(TargetInjectionCheck {
                    is_sensitive: true,
                    editable: Some(false),
                });
            }
            let editable = focused_element_editability(target, &focused).unwrap_or(None);
            Ok(TargetInjectionCheck {
                is_sensitive: false,
                editable,
            })
        })();
        if initialized_here {
            CoUninitialize();
        }
        result
    }
}

/// 只读取本进程可直接取得的窗口元信息。它必须在探针或 UIA 发生跨进程调用前完成，
/// 以便正文读取超时仍有稳定的场景保底。
pub(crate) fn baseline_context(
    target: ActivationTarget,
    blocked_apps: &[String],
    method: ActiveAppContextExtractionMethod,
) -> CapturedActiveAppContext {
    let window = HWND(target.window_handle as *mut std::ffi::c_void);
    // 与软件规则走同一套 UWP 解析，否则黑名单和提示词里的应用名会是框架宿主，
    // 和规则匹配到的真实应用对不上。关联不到时继续用宿主信息保底——上下文捕获
    // 有窗口元信息就有价值，不像规则匹配那样必须拿到确切的应用。
    let process_id = resolve_real_process(window, target.process_id).unwrap_or(target.process_id);
    let identity = identity_for(process_id, window_title(target.window_handle));
    let mut context = CapturedActiveAppContext {
        capture_method: method,
        app_name: identity.app_name,
        process_name: identity.process_name,
        process_id,
        window_title: identity.window_title,
        ..Default::default()
    };
    if is_blocked(&context, blocked_apps) {
        context.status = CaptureStatus::Blocked;
    }
    context
}

impl ActiveAppContextProvider for WindowsActiveAppContextProvider {
    fn capture(
        &self,
        target: ActivationTarget,
        blocked_apps: &[String],
        options: CaptureOptions,
        cancelled: &Arc<AtomicBool>,
    ) -> CapturedActiveAppContext {
        let started = Instant::now();
        let mut context = baseline_context(target, blocked_apps, options.method);

        crate::development_debug_log(
            "active-app-context",
            format_args!(
                "开始捕获：HWND=0x{:X}，PID={}，应用={}，方式={:?}",
                target.window_handle, target.process_id, context.app_name, options.method,
            ),
        );

        if cancelled.load(Ordering::Acquire) {
            context.status = CaptureStatus::TimedOut;
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return context;
        }

        // 在说吧主窗口内部试说或填表时，不对自身界面做跨进程上下文探测与 OCR。
        if target.process_id == std::process::id() {
            context.status = CaptureStatus::Empty;
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return context;
        }

        if context.status == CaptureStatus::Blocked {
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            crate::development_debug_log(
                "active-app-context",
                format_args!("捕获已拦截：黑名单应用 {}", context.process_name),
            );
            return context;
        }
        if expired(options.deadline) {
            context.status = CaptureStatus::TimedOut;
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return context;
        }
        if target_is_hung(target) {
            context.diagnostics.push("目标窗口无响应，已跳过上下文读取。".into());
            context.status = CaptureStatus::Failed;
            context.elapsed_ms = started.elapsed().as_millis() as u64;
            return context;
        }

        context.status = match options.method {
            // 原生探针会在读取正文前自行检查密码控件。这里不重复执行全局 UIA
            // GetFocusedElement，因为该调用在 Chromium/Electron 上可能耗尽整个 800ms 配额。
            ActiveAppContextExtractionMethod::NativeText => match native_probe::capture(
                target,
                &mut context,
                options.deadline,
                options.max_chars,
                cancelled,
                options.selection_only,
                options.copy_selection,
            ) {
                Ok(status) => status,
                Err(error) => {
                    context.diagnostics.push(error);
                    if cancelled.load(Ordering::Acquire) || expired(options.deadline) {
                        CaptureStatus::TimedOut
                    } else {
                        CaptureStatus::Failed
                    }
                }
            },
            ActiveAppContextExtractionMethod::Ocr => match focused_target_is_password(target) {
                Ok(true) => {
                    context
                        .diagnostics
                        .push("焦点位于受保护输入控件，已停止上下文读取。".into());
                    CaptureStatus::Sensitive
                }
                Ok(false) => match capture_and_recognize(
                    &mut context,
                    target.window_handle,
                    options.debug,
                    options.occluding_window_handle,
                    options.deadline,
                    cancelled,
                    options.ocr_provider.clone(),
                    options.max_capture_side_override,
                ) {
                    Ok(()) if context.ocr_text.is_empty() => {
                        context
                            .diagnostics
                            .push("整窗截图成功，但 OCR 没有识别到文字。".into());
                        CaptureStatus::Empty
                    }
                    Ok(()) => {
                        context.source = Some(ContextSource::Ocr);
                        CaptureStatus::Captured
                    }
                    Err(error) => {
                        context.diagnostics.push(error);
                        if cancelled.load(Ordering::Acquire) || expired(options.deadline) {
                            CaptureStatus::TimedOut
                        } else {
                            CaptureStatus::Failed
                        }
                    }
                },
                Err(error) => {
                    context.diagnostics.push(error);
                    if cancelled.load(Ordering::Acquire) || expired(options.deadline) {
                        CaptureStatus::TimedOut
                    } else {
                        CaptureStatus::Failed
                    }
                }
            },
        };
        if options.method == ActiveAppContextExtractionMethod::NativeText
            && matches!(
                context.status,
                CaptureStatus::Empty | CaptureStatus::TimedOut | CaptureStatus::Failed
            )
        {
            let status = context.status;
            let _ = context.use_metadata_fallback(format!(
                "原生文本读取{status:?}，仅使用已取得的应用与窗口信息。"
            ));
        }
        if options.selection_only {
            enforce_selection_budget(&mut context, options.max_chars);
        } else {
            enforce_total_budget(&mut context, options.max_chars);
        }
        context.elapsed_ms = started.elapsed().as_millis() as u64;
        crate::development_debug_log(
            "active-app-context",
            format_args!(
                "捕获结束：状态={:?}，截图 {}×{}（{} ms），OCR {} ms，总计 {} ms\n--- 最终上下文开始 ---\n{}\n--- 最终上下文结束 ---",
                context.status,
                context.screenshot_width,
                context.screenshot_height,
                context.screenshot_elapsed_ms,
                context.ocr_elapsed_ms,
                context.elapsed_ms,
                crate::active_app_context::redact::redact_sensitive_text(&context.format_for_prompt()),
            ),
        );
        context
    }
}

/// 听写开始阶段只做隐私检查与屏幕拷贝。返回后线程即可退出，截图留在会话句柄中；
/// 此函数绝不加载本地 OCR 模型，也不调用远程 OCR 供应商。
pub(crate) fn prepare_ocr_capture(
    target: ActivationTarget,
    blocked_apps: &[String],
    options: CaptureOptions,
    cancelled: &Arc<AtomicBool>,
) -> PreparedOcrCapture {
    let started = Instant::now();
    let mut context = baseline_context(target, blocked_apps, ActiveAppContextExtractionMethod::Ocr);
    let mut image = None;

    if cancelled.load(Ordering::Acquire) {
        context.status = CaptureStatus::TimedOut;
    } else if context.status == CaptureStatus::Blocked {
        crate::development_debug_log(
            "active-app-context",
            format_args!("OCR 截图准备已拦截：黑名单应用 {}", context.process_name),
        );
    } else if expired(options.deadline) {
        context.status = CaptureStatus::TimedOut;
    } else {
        match focused_target_is_password(target) {
            Ok(true) => {
                context
                    .diagnostics
                    .push("焦点位于受保护输入控件，已停止上下文读取。".into());
                context.status = CaptureStatus::Sensitive;
            }
            Ok(false) => match screen_capture::capture_window(
                target.window_handle,
                options.occluding_window_handle,
                options.max_capture_side_override,
            ) {
                Ok(captured) => {
                    context.screenshot_width = captured.image.width();
                    context.screenshot_height = captured.image.height();
                    context.screenshot_elapsed_ms = captured.elapsed_ms;
                    if cancelled.load(Ordering::Acquire) || expired(options.deadline) {
                        context.status = CaptureStatus::TimedOut;
                    } else {
                        context.status = CaptureStatus::Empty;
                        image = Some(captured.image);
                    }
                }
                Err(error) => {
                    context.diagnostics.push(error);
                    context.status =
                        if cancelled.load(Ordering::Acquire) || expired(options.deadline) {
                            CaptureStatus::TimedOut
                        } else {
                            CaptureStatus::Failed
                        };
                }
            },
            Err(error) => {
                context.diagnostics.push(error);
                context.status = if cancelled.load(Ordering::Acquire) || expired(options.deadline) {
                    CaptureStatus::TimedOut
                } else {
                    CaptureStatus::Failed
                };
            }
        }
    }
    context.elapsed_ms = started.elapsed().as_millis() as u64;
    crate::development_debug_log(
        "active-app-context",
        format_args!(
            "OCR 开始阶段准备结束：状态={:?}，截图 {}×{}（{} ms），未提交识别",
            context.status,
            context.screenshot_width,
            context.screenshot_height,
            context.screenshot_elapsed_ms,
        ),
    );
    PreparedOcrCapture {
        context,
        image,
        ocr_provider: options.ocr_provider,
        max_chars: options.max_chars,
    }
}

/// 读取截图时应标注的光标屏幕坐标：
/// 优先取当前实时光标（覆盖“先按快捷键、说话过程中再把鼠标移到目标上”的场景）；
/// 若实时光标正落在本应用自家浮窗/回答窗上（如点击停止或手动点亮看屏开关），则回退到发起时冻结的 `target.cursor_position`。
fn screenshot_cursor_point(target: ActivationTarget) -> Option<((i32, i32), bool)> {
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
        let under = unsafe { WindowFromPoint(cursor) };
        let over_own_window = if !under.0.is_null() {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(under, Some(&mut pid)) };
            pid == std::process::id()
        } else {
            false
        };
        if !over_own_window {
            return Some(((cursor.x, cursor.y), true));
        }
    }
    target.cursor_position.map(|pos| (pos, false))
}

/// 捕获目标窗口截图并编码为 `data:image/png;base64,...`，供支持多模态视觉的智能助手看屏使用。
/// 严格复用黑名单应用与受保护密码框拦截规则；被拦截时返回 `Ok(None)`，由调用方降级为纯文本。
/// 当光标位于目标窗口内时，会在截图上合成高亮圆底与鼠标光标，帮助多模态模型定位用户指向内容。
pub(crate) fn capture_window_screenshot_data_url(
    target: ActivationTarget,
    blocked_apps: &[String],
    max_side: u32,
) -> Result<Option<String>, String> {
    if target.window_handle == 0 {
        return Ok(None);
    }
    let context = baseline_context(target, blocked_apps, ActiveAppContextExtractionMethod::Ocr);
    if context.status == CaptureStatus::Blocked {
        return Ok(None);
    }
    if focused_target_is_password(target)? {
        return Ok(None);
    }
    let cursor = screenshot_cursor_point(target);
    let captured = screen_capture::capture_window(target.window_handle, None, Some(max_side))?;
    let mut rgba = captured.image.into_rgba8();
    if let Some(((cx, cy), is_live)) = cursor {
        let bounds_w = (captured.bounds.right - captured.bounds.left) as f64;
        let bounds_h = (captured.bounds.bottom - captured.bounds.top) as f64;
        if let Some((img_x, img_y)) = super::cursor_overlay::map_cursor_to_image(
            (cx as f64, cy as f64),
            captured.bounds.left as f64,
            captured.bounds.top as f64,
            bounds_w,
            bounds_h,
            rgba.width(),
            rgba.height(),
        ) {
            super::cursor_overlay::draw_cursor_highlight_backdrop(&mut rgba, img_x, img_y);
            let scale = rgba.width() as f64 / bounds_w.max(1.0);
            if !is_live || !screen_capture::composite_live_cursor(&mut rgba, img_x, img_y, scale) {
                super::cursor_overlay::draw_arrow_cursor(&mut rgba, img_x, img_y);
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
        .map_err(|error| format!("编码窗口截图失败：{error}"))?;
    use base64::Engine;
    Ok(Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    )))
}

pub(crate) fn recognize_prepared_ocr(
    mut prepared: PreparedOcrCapture,
    deadline: Instant,
    cancelled: &Arc<AtomicBool>,
) -> CapturedActiveAppContext {
    let started = Instant::now();
    let Some(image) = prepared.image.take() else {
        return prepared.context;
    };
    if cancelled.load(Ordering::Acquire) || expired(deadline) {
        prepared.context.status = CaptureStatus::TimedOut;
        prepared
            .context
            .diagnostics
            .push("OCR 提交前已取消或到达截止时间。".into());
        return prepared.context;
    }

    let output = ocr::run_full_window(
        prepared.ocr_provider,
        image,
        deadline,
        Arc::clone(cancelled),
    );
    prepared.context.status = match output {
        Ok(output) => {
            if let Some(diagnostic) = output.diagnostic {
                prepared.context.diagnostics.push(diagnostic);
            }
            prepared.context.ocr_text = output.text;
            prepared.context.ocr_blocks = output.blocks;
            prepared.context.model_init_ms = output.model_init_ms;
            prepared.context.ocr_elapsed_ms = output.elapsed_ms;
            prepared.context.truncated |= output.truncated;
            if prepared.context.ocr_text.is_empty() {
                prepared
                    .context
                    .diagnostics
                    .push("整窗截图成功，但 OCR 没有识别到文字。".into());
                CaptureStatus::Empty
            } else {
                prepared.context.source = Some(ContextSource::Ocr);
                CaptureStatus::Captured
            }
        }
        Err(error) => {
            prepared.context.diagnostics.push(error);
            if cancelled.load(Ordering::Acquire) || expired(deadline) {
                CaptureStatus::TimedOut
            } else {
                CaptureStatus::Failed
            }
        }
    };
    enforce_total_budget(&mut prepared.context, prepared.max_chars);
    prepared.context.elapsed_ms = prepared
        .context
        .elapsed_ms
        .saturating_add(started.elapsed().as_millis() as u64);
    crate::development_debug_log(
        "active-app-context",
        format_args!(
            "延迟 OCR 结束：状态={:?}，OCR {} ms，总工作耗时 {} ms",
            prepared.context.status, prepared.context.ocr_elapsed_ms, prepared.context.elapsed_ms,
        ),
    );
    prepared.context
}

fn capture_and_recognize(
    context: &mut CapturedActiveAppContext,
    window_handle: isize,
    debug: bool,
    occluding_window_handle: Option<isize>,
    deadline: Instant,
    cancelled: &Arc<AtomicBool>,
    ocr_provider: crate::providers::capabilities::OcrProvider,
    max_capture_side_override: Option<u32>,
) -> Result<(), String> {
    let captured = screen_capture::capture_window(
        window_handle,
        occluding_window_handle,
        max_capture_side_override,
    )?;
    crate::development_debug_log(
        "active-app-context",
        format_args!(
            "截图完成：{}×{}，耗时 {} ms；准备提交 OCR",
            captured.image.width(),
            captured.image.height(),
            captured.elapsed_ms,
        ),
    );
    context.screenshot_width = captured.image.width();
    context.screenshot_height = captured.image.height();
    context.screenshot_elapsed_ms = captured.elapsed_ms;
    let debug_image = debug.then(|| captured.image.clone());

    if cancelled.load(Ordering::Acquire) {
        return Err("上下文捕获已取消".into());
    }
    let output_result = ocr::run_full_window(
        ocr_provider,
        captured.image,
        deadline,
        Arc::clone(cancelled),
    );
    if let Some(image) = debug_image {
        context.screenshot_data_url = ocr::png_data_url(&image).ok();
    }
    let output = output_result?;
    if let Some(diagnostic) = output.diagnostic {
        context.diagnostics.push(diagnostic);
    }
    context.ocr_text = output.text;
    context.ocr_blocks = output.blocks;
    context.model_init_ms = output.model_init_ms;
    context.ocr_elapsed_ms = output.elapsed_ms;
    context.truncated |= output.truncated;
    Ok(())
}

fn is_blocked(context: &CapturedActiveAppContext, blocked_apps: &[String]) -> bool {
    super::model::is_blocked_app_identity(&context.process_name, &context.app_name, blocked_apps)
}

fn expired(deadline: Instant) -> bool {
    Instant::now() >= deadline
}

/// UIA 焦点控件所属进程是否就是目标窗口所属的那个应用。
///
/// 不能直接拿 `target.process_id` 比：它来自 `GetForegroundWindow` +
/// `GetWindowThreadProcessId`，对 UWP/打包应用拿到的是 `ApplicationFrameHost.exe`
/// 的宿主 PID，而 `GetFocusedElement()` 返回的元素位于应用自己的进程，两者必然不等。
/// 不过这层解析就会让所有 UWP 应用的焦点判定直接短路成「不匹配」——密码框保护
/// 与可编辑判定双双失效。`baseline_context` / `app_identity` 已经统一走
/// `resolve_real_process`，这里补齐。
///
/// 宿主 PID 也照旧接受：解析失败时至少退回原有行为，不会比之前更严。
fn focused_process_matches(target: ActivationTarget, focused_process_id: i32) -> bool {
    if focused_process_id == target.process_id as i32 {
        return true;
    }
    let window = HWND(target.window_handle as *mut std::ffi::c_void);
    // 本进程主窗口里的输入框由 WebView2 子进程托管，焦点控件 PID 属于 msedgewebview2；
    // 只要主窗口确实仍是前台窗口，系统焦点控件就在本窗口内。
    if target.process_id == std::process::id() && unsafe { GetForegroundWindow() } == window {
        return true;
    }
    resolve_real_process(window, target.process_id)
        .is_some_and(|resolved| focused_process_id == resolved as i32)
}

pub(super) fn focused_target_is_password(target: ActivationTarget) -> Result<bool, String> {
    if target_is_hung(target) {
        return Err("目标窗口无响应，已跳过密码检查".into());
    }
    unsafe {
        let initialized_here = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = (|| {
            let automation = create_uia_automation("UI Automation 密码检查")?;
            let focused = automation
                .GetFocusedElement()
                .map_err(|error| format!("无法读取焦点控件用于密码检查：{error}"))?;
            let process_id = focused
                .CurrentProcessId()
                .map_err(|error| format!("无法确认焦点控件进程：{error}"))?;
            if !focused_process_matches(target, process_id) {
                return Ok(false);
            }
            focused
                .CurrentIsPassword()
                .map(|value| value.as_bool())
                .map_err(|error| format!("无法检查焦点控件是否受保护：{error}"))
        })();
        if initialized_here {
            CoUninitialize();
        }
        result
    }
}

struct ProcessHandleGuard(windows::Win32::Foundation::HANDLE);
impl Drop for ProcessHandleGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn process_name(process_id: u32) -> Option<String> {
    let process =
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()? };
    let _guard = ProcessHandleGuard(process);
    // 绝大多数 Windows 路径远短于 512 UTF-16 字符，优先栈上缓冲避免频繁 64 KiB 堆分配。
    let mut stack_buf = [0u16; 512];
    let mut length = stack_buf.len() as u32;
    let path = if unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(stack_buf.as_mut_ptr()),
            &mut length,
        )
    }
    .is_ok()
        && length > 0
    {
        String::from_utf16_lossy(&stack_buf[..length as usize])
    } else {
        let mut heap_buf = vec![0u16; 32_768];
        let mut heap_len = heap_buf.len() as u32;
        let result = unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(heap_buf.as_mut_ptr()),
                &mut heap_len,
            )
        };
        if result.is_err() || heap_len == 0 {
            return None;
        }
        String::from_utf16_lossy(&heap_buf[..heap_len as usize])
    };
    Path::new(&path)
        .file_name()
        .and_then(|value| value.to_str())
        .map(str::to_string)
}

/// UWP / 打包应用的顶层窗口由 `ApplicationFrameHost.exe` 托管，直接取 PID 会让所有
/// UWP 应用都显示成同一个进程名，规则互相串。真实进程挂在 `CoreWindow` 子窗口上。
/// 按窗口类名识别宿主，而不是先取进程名再比对——类名是窗口自己的属性，读它不需要
/// 打开进程句柄，枚举几十个窗口时差别很明显。
const UWP_FRAME_WINDOW_CLASS: &str = "ApplicationFrameWindow";
const UWP_CORE_WINDOW_CLASS: &str = "Windows.UI.Core.CoreWindow";

fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    let copied = unsafe { GetClassNameW(window, &mut buffer) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..copied as usize])
}

struct CoreWindowLookup {
    title: String,
    host_process_id: u32,
    process_id: Option<u32>,
}

unsafe extern "system" fn match_core_window(window: HWND, lparam: LPARAM) -> BOOL {
    let lookup = &mut *(lparam.0 as *mut CoreWindowLookup);
    if class_name(window) != UWP_CORE_WINDOW_CLASS {
        return BOOL(1);
    }
    if window_title(window.0 as isize).as_deref() != Some(lookup.title.as_str()) {
        return BOOL(1);
    }
    let mut process_id = 0u32;
    GetWindowThreadProcessId(window, Some(&mut process_id));
    if process_id != 0 && process_id != lookup.host_process_id {
        lookup.process_id = Some(process_id);
        return BOOL(0);
    }
    BOOL(1)
}

/// 找出框架窗口承载的真实应用进程。
///
/// 常见的两种做法在 Win10 19045 上实测都不成立：`EnumChildWindows` 找不到
/// `CoreWindow`（框架窗口的子树全部属于宿主进程），`GetPropW` 取
/// `ApplicationViewCoreWindow` 返回空。`CoreWindow` 实际是独立的顶层窗口，
/// 与框架窗口只有标题一致这一条可用线索，只能按标题关联。
fn resolve_uwp_process(window: HWND, host_process_id: u32) -> Option<u32> {
    let mut lookup = CoreWindowLookup {
        title: window_title(window.0 as isize)?,
        host_process_id,
        process_id: None,
    };
    let _ = unsafe {
        EnumWindows(
            Some(match_core_window),
            LPARAM(&mut lookup as *mut CoreWindowLookup as isize),
        )
    };
    lookup.process_id
}

/// 窗口对应的真实进程。非 UWP 窗口原样返回，不做任何跨进程调用。
/// 框架窗口关联不到真实应用时返回 `None`——那样的条目只会显示成
/// `ApplicationFrameHost`，既认不出是哪个应用，配了规则也无法命中。
fn resolve_real_process(window: HWND, process_id: u32) -> Option<u32> {
    if class_name(window) != UWP_FRAME_WINDOW_CLASS {
        return Some(process_id);
    }
    resolve_uwp_process(window, process_id)
}

/// 组装标识。`window_title` 由调用方传入：枚举路径上标题已经作为过滤条件读过一次，
/// 这里复用，不再重复调用。
fn identity_for(process_id: u32, window_title: Option<String>) -> AppIdentity {
    let process_name = process_name(process_id).unwrap_or_default();
    let app_name = Path::new(&process_name)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(&process_name)
        .to_string();
    AppIdentity {
        process_name,
        app_name,
        window_title,
    }
}

pub(crate) fn app_identity(target: ActivationTarget) -> Option<AppIdentity> {
    let window = HWND(target.window_handle as *mut std::ffi::c_void);
    let process_id = resolve_real_process(window, target.process_id)?;
    let identity = identity_for(process_id, window_title(target.window_handle));
    (!identity.process_name.is_empty()).then_some(identity)
}

struct RunningAppScan {
    apps: Vec<AppIdentity>,
    seen_processes: std::collections::HashSet<u32>,
}

unsafe extern "system" fn collect_running_app(window: HWND, lparam: LPARAM) -> BOOL {
    let scan = &mut *(lparam.0 as *mut RunningAppScan);
    // 过滤条件按代价从低到高排列，尽量在打开进程句柄之前就淘汰掉窗口。
    // 只保留用户能看见、能切换过去的：可见、非工具窗口、非附属窗口、有标题。
    if !IsWindowVisible(window).as_bool() {
        return BOOL(1);
    }
    let ex_style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
    if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
        return BOOL(1);
    }
    if GetWindow(window, GW_OWNER)
        .map(|owner| !owner.0.is_null())
        .unwrap_or(false)
    {
        return BOOL(1);
    }
    let Some(title) = window_title(window.0 as isize) else {
        return BOOL(1);
    };
    let mut process_id = 0u32;
    GetWindowThreadProcessId(window, Some(&mut process_id));
    if process_id == 0 || process_id == std::process::id() {
        return BOOL(1);
    }
    // UWP 解析必须排在按 PID 去重之前，否则多个 UWP 应用会因为共用宿主 PID 被
    // 折叠成一个。关联不到真实应用的框架窗口直接丢弃：它承载的应用会以自己的
    // CoreWindow 顶层窗口另行出现在枚举里，留着只会多一条认不出的重复条目。
    let Some(process_id) = resolve_real_process(window, process_id) else {
        return BOOL(1);
    };
    // 同一进程常开多个窗口（浏览器、资源管理器），只处理第一个就够，
    // 后面的窗口直接跳过——这是省下重复 OpenProcess 的主要来源。
    if !scan.seen_processes.insert(process_id) {
        return BOOL(1);
    }
    let identity = identity_for(process_id, Some(title));
    if !identity.process_name.is_empty() {
        scan.apps.push(identity);
    }
    BOOL(1)
}

/// 枚举当前可切换的顶层窗口，供软件规则的下拉框选择。
/// 同一个进程可能开多个窗口，按进程去重，保留第一个窗口标题作为辨识线索。
pub(crate) fn list_running_apps() -> Vec<AppIdentity> {
    let mut scan = RunningAppScan {
        apps: Vec::new(),
        seen_processes: std::collections::HashSet::new(),
    };
    let _ = unsafe {
        EnumWindows(
            Some(collect_running_app),
            LPARAM(&mut scan as *mut RunningAppScan as isize),
        )
    };
    let mut apps = scan.apps;
    // 同名不同 PID 的多实例（多开的同一软件）对规则来说是同一个软件，再去重一次。
    let mut seen = std::collections::HashSet::new();
    apps.retain(|app| seen.insert(app.process_name.to_lowercase()));
    apps.sort_by(|a, b| a.app_name.to_lowercase().cmp(&b.app_name.to_lowercase()));
    apps
}

fn window_title(window_handle: isize) -> Option<String> {
    let window = HWND(window_handle as *mut std::ffi::c_void);
    let length = unsafe { GetWindowTextLengthW(window) };
    if length <= 0 {
        return None;
    }
    let mut buffer = vec![0u16; length as usize + 1];
    let copied = unsafe { GetWindowTextW(window, &mut buffer) };
    if copied <= 0 {
        return None;
    }
    let title = normalize_text(&String::from_utf16_lossy(&buffer[..copied as usize]));
    (!title.is_empty()).then_some(title)
}

/// 判断当前前台窗口是否为截图工具的选区/蒙版窗口，避免用户按截图快捷键时
/// 智能助手弹窗因短暂失焦而被误关。
pub(crate) fn foreground_is_screen_capture() -> bool {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return false;
    }
    let mut process_id = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut process_id));
    }
    let proc_name = (process_id != 0)
        .then(|| process_name(process_id))
        .flatten()
        .unwrap_or_default();
    let cls = class_name(hwnd);
    let title = window_title(hwnd.0 as isize).unwrap_or_default();
    let fullscreen_topmost = is_fullscreen_borderless_topmost(hwnd);
    is_screen_capture_window(&proc_name, &cls, &title, fullscreen_topmost)
}

fn is_fullscreen_borderless_topmost(hwnd: HWND) -> bool {
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOPMOST.0) == 0 {
            return false;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if (style & WS_CAPTION.0) != 0 {
            return false;
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return false;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return false;
        }
        let win_w = rect.right - rect.left;
        let win_h = rect.bottom - rect.top;
        let mon_w = info.rcMonitor.right - info.rcMonitor.left;
        let mon_h = info.rcMonitor.bottom - info.rcMonitor.top;
        mon_w > 0 && mon_h > 0 && win_w >= mon_w * 95 / 100 && win_h >= mon_h * 95 / 100
    }
}

fn is_screen_capture_window(
    process_name: &str,
    class_name: &str,
    title: &str,
    fullscreen_topmost: bool,
) -> bool {
    let proc = process_name.trim().to_ascii_lowercase();
    const SCREENSHOT_PROCS: &[&str] = &[
        "screenclippinghost.exe",
        "snippingtool.exe",
        "snipaste.exe",
        "pixpin.exe",
        "flameshot.exe",
        "sharex.exe",
        "fscapture.exe",
        "greenshot.exe",
        "picpick.exe",
        "lightshot.exe",
        "gyazo.exe",
        "capture2text.exe",
        "ishot.exe",
        "snip.exe",
        "snap.exe",
        "screenpresso.exe",
    ];
    if SCREENSHOT_PROCS.contains(&proc.as_str()) {
        return true;
    }
    let cls = class_name.to_ascii_lowercase();
    let ttl = title.to_lowercase();
    const KEYWORDS: &[&str] = &[
        "screenclip",
        "snipping",
        "screenshot",
        "screencapture",
        "snapshotwnd",
        "snipaste",
        "pixpin",
        "flameshot",
        "截图",
        "截屏",
        "屏幕捕捉",
    ];
    if KEYWORDS.iter().any(|k| cls.contains(k) || ttl.contains(k)) {
        return true;
    }
    if fullscreen_topmost
        && !matches!(
            proc.as_str(),
            "explorer.exe"
                | "shellexperiencehost.exe"
                | "searchhost.exe"
                | "startmenuexperiencehost.exe"
        )
    {
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blacklist_matches_process_or_display_name_case_insensitively() {
        let context = CapturedActiveAppContext {
            process_name: "SecretApp.exe".into(),
            app_name: "SecretApp".into(),
            ..Default::default()
        };
        assert!(is_blocked(&context, &["secretapp.exe".into()]));
        assert!(is_blocked(&context, &["SECRETAPP".into()]));
        assert!(!is_blocked(&context, &["notepad.exe".into()]));
    }

    #[test]
    fn prepared_sensitive_result_never_enters_ocr() {
        let prepared = PreparedOcrCapture::without_image(
            CapturedActiveAppContext {
                status: CaptureStatus::Sensitive,
                app_name: "password-manager".into(),
                ..Default::default()
            },
            crate::providers::capabilities::OcrProvider::default_local(),
            3_000,
        );
        let cancelled = Arc::new(AtomicBool::new(false));

        let result = recognize_prepared_ocr(
            prepared,
            Instant::now() + ActiveAppContextExtractionMethod::Ocr.timeout(),
            &cancelled,
        );

        assert_eq!(result.status, CaptureStatus::Sensitive);
        assert!(result.ocr_text.is_empty());
        assert!(result.format_for_prompt().is_empty());
    }

    #[test]
    fn own_overlay_ex_style_excludes_tool_and_noactivate_windows_only() {
        assert!(!is_own_overlay_ex_style(0));
        assert!(is_own_overlay_ex_style(WS_EX_TOOLWINDOW.0));
        assert!(is_own_overlay_ex_style(WS_EX_NOACTIVATE.0));
        assert!(is_own_overlay_ex_style(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0));
    }

    #[test]
    fn screen_capture_window_matches_screenshot_tools_without_blocking_normal_apps() {
        assert!(is_screen_capture_window("ScreenClippingHost.exe", "Windows.UI.Core.CoreWindow", "", false));
        assert!(is_screen_capture_window("Snipaste.exe", "Qt5QWindowIcon", "", false));
        assert!(is_screen_capture_window("PixPin.exe", "Qt6QWindowIcon", "", false));
        assert!(is_screen_capture_window("WeChat.exe", "SnapshotWnd", "", false));
        assert!(is_screen_capture_window("QQ.exe", "TXGuiFoundation", "", true));
        assert!(!is_screen_capture_window("WeChat.exe", "WeChatMainWndForPC", "微信", false));
        assert!(!is_screen_capture_window("chrome.exe", "Chrome_WidgetWin_1", "Google Chrome", false));
        assert!(!is_screen_capture_window("explorer.exe", "Shell_TrayWnd", "", true));
    }

    #[test]
    fn rapid_click_rect_helpers_distinguish_visible_inputs_and_hidden_proxies() {
        let window = Some([100, 100, 900, 700]);
        let normal_input = [200, 500, 700, 560];
        assert!(!rect_is_hidden_proxy(normal_input, window));
        assert!(rect_contains_with_tolerance(normal_input, 450, 530, 8));
        assert!(rect_contains_with_tolerance(normal_input, 194, 530, 8));
        assert!(!rect_contains_with_tolerance(normal_input, 450, 300, 8));

        // Monaco / Google Docs 常见 1px 或 0px 隐藏 textarea
        assert!(rect_is_hidden_proxy([320, 240, 321, 260], window));
        assert!(rect_is_hidden_proxy([0, 0, 0, 0], window));
        // 移出窗口外的离屏代理输入框
        assert!(rect_is_hidden_proxy([-9999, -9999, -9900, -9950], window));
    }
}
