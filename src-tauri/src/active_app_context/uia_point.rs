//! 按屏幕坐标用 UI Automation 取光标下的控件和文字。动态上下文的鼠标指向先走这里，取不到再截图 OCR；
//! 开发者「指向测试」也用它。
use std::ffi::c_void;

use serde::Serialize;
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, SAFEARRAY, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationElement, IUIAutomationTextEditPattern, IUIAutomationTextPattern,
    IUIAutomationTextRange, IUIAutomationValuePattern, TextPatternRangeEndpoint_End,
    TextPatternRangeEndpoint_Start, TextUnit_Line, UIA_ComboBoxControlTypeId,
    UIA_EditControlTypeId, UIA_TextEditPatternId, UIA_TextPatternId, UIA_ValuePatternId,
    UIA_WindowControlTypeId,
};

/// 往上找能按坐标取文字（文本模式）的元素，最多找这么多层。
const TEXT_PATTERN_DEPTH: usize = 10;
const LINE_CHARS: i32 = 2_000;
const NAME_CHARS: usize = 400;
/// 不超过这么高的控件（两行字左右）才直接用它的名称：更高的多半是面板、文档或整个窗口。
const CONTROL_MAX_HEIGHT: i32 = 80;
/// 光标落在高度不超过此值的当前聚焦可编辑输入框内时，视为用户正在打字/准备发送的输入区本身，
/// 跳过本次指向也不回退 OCR（大型文档/代码编辑器高度远超此值，仍可正常指向其中文字）。
const FOCUSED_INPUT_MAX_HEIGHT: i32 = 240;
const FOCUSED_INPUT_ANCESTOR_DEPTH: usize = 4;
/// 取到的那一行的边框要在光标这么多像素以内，才算光标真的指着这一行。
const LINE_TOLERANCE: f64 = 4.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ElementInfo {
    pub(crate) control_type: String,
    pub(crate) name: String,
    pub(crate) class_name: String,
    /// [left, top, right, bottom]，屏幕物理像素。
    pub(crate) rect: [i32; 4],
}

impl ElementInfo {
    pub(crate) fn area(&self) -> i64 {
        (self.rect[2] - self.rect[0]).max(0) as i64 * (self.rect[3] - self.rect[1]).max(0) as i64
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        self.rect[0] <= x && x < self.rect[2] && self.rect[1] <= y && y < self.rect[3]
    }
}

/// 指向的文字从哪一级取到的。
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum PointSource {
    /// 按坐标取到光标所在的整行原文。
    Text,
    /// 光标下小控件的名称。
    Control,
    /// 截图识别。
    Ocr,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LineAt {
    pub(crate) line: String,
    /// 光标落在这一行的第几个字。
    pub(crate) offset: usize,
    /// 提供文本模式的元素。
    pub(crate) source: ElementInfo,
}

/// 在当前线程初始化 COM（多线程套间），离开时配对释放。
pub(crate) struct ComScope(bool);

impl ComScope {
    pub(crate) fn enter() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() })
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

pub(crate) fn automation() -> Result<IUIAutomation, String> {
    super::windows::create_uia_automation("UI Automation")
}

pub(crate) fn info(element: &IUIAutomationElement) -> Result<ElementInfo, String> {
    unsafe {
        let rect = element.CurrentBoundingRectangle().map_err(|error| format!("读控件边框失败：{error}"))?;
        let text = |value: windows::core::Result<windows::core::BSTR>| -> String {
            value.map(|value| value.to_string().chars().take(NAME_CHARS).collect()).unwrap_or_default()
        };
        Ok(ElementInfo {
            control_type: text(element.CurrentLocalizedControlType()),
            name: text(element.CurrentName()),
            class_name: text(element.CurrentClassName()),
            rect: [rect.left, rect.top, rect.right, rect.bottom],
        })
    }
}

/// 光标下的元素；在本应用自己的窗口上时不取。
pub(crate) fn element_at(automation: &IUIAutomation, x: i32, y: i32) -> Result<IUIAutomationElement, String> {
    unsafe {
        let element = automation
            .ElementFromPoint(POINT { x, y })
            .map_err(|error| format!("ElementFromPoint 失败：{error}"))?;
        if element.CurrentProcessId().ok() == Some(std::process::id() as i32) {
            return Err("光标在说吧自己的窗口上".into());
        }
        Ok(element)
    }
}

/// 光标下的元素和它的祖先（不含桌面根），最多 `depth` 层祖先。
pub(crate) fn element_chain(automation: &IUIAutomation, x: i32, y: i32, depth: usize) -> Result<Vec<ElementInfo>, String> {
    unsafe {
        let element = element_at(automation, x, y)?;
        let walker = automation.ControlViewWalker().map_err(|error| format!("取控件树失败：{error}"))?;
        let root = automation.GetRootElement().map_err(|error| format!("取桌面根失败：{error}"))?;
        let mut chain = vec![info(&element)?];
        let mut current = element;
        while chain.len() <= depth {
            let Ok(parent) = walker.GetParentElement(&current) else { break };
            if automation.CompareElements(&parent, &root).is_ok_and(|same| same.as_bool()) {
                break;
            }
            chain.push(info(&parent)?);
            current = parent;
        }
        Ok(chain)
    }
}

/// 光标所在的整行原文和光标在行里的位置：从光标下的元素往上找第一个支持文本模式的元素，
/// 按坐标取文字范围。取到的那一行的边框没有罩住光标时（有的软件会返回别处的文字）作废。
pub(crate) fn line_at(automation: &IUIAutomation, x: i32, y: i32) -> Result<LineAt, String> {
    let element = element_at(automation, x, y)?;
    line_at_element(automation, element, x, y)
}

fn line_at_element(
    automation: &IUIAutomation,
    mut element: IUIAutomationElement,
    x: i32,
    y: i32,
) -> Result<LineAt, String> {
    unsafe {
        let walker = automation.ControlViewWalker().map_err(|error| format!("取控件树失败：{error}"))?;
        for _ in 0..TEXT_PATTERN_DEPTH {
            if let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                let at = pattern
                    .RangeFromPoint(POINT { x, y })
                    .map_err(|error| format!("RangeFromPoint 失败：{error}"))?;
                let line = at.Clone().map_err(|error| format!("复制文字范围失败：{error}"))?;
                line.ExpandToEnclosingUnit(TextUnit_Line)
                    .map_err(|error| format!("扩到整行失败：{error}"))?;
                if !covers(&line, x, y)? {
                    return Err("取到的那一行不在光标位置".into());
                }
                let before = line.Clone().map_err(|error| format!("复制文字范围失败：{error}"))?;
                before
                    .MoveEndpointByRange(TextPatternRangeEndpoint_End, &at, TextPatternRangeEndpoint_Start)
                    .map_err(|error| format!("定位光标所在的字失败：{error}"))?;
                let text = line.GetText(LINE_CHARS).map_err(|error| format!("读整行文字失败：{error}"))?.to_string();
                let before = before.GetText(LINE_CHARS).map(|value| value.to_string()).unwrap_or_default();
                let leading = text.chars().take_while(|c| c.is_whitespace()).count();
                let line = text.trim().to_string();
                if line.is_empty() {
                    return Err("光标所在的那一行没有文字".into());
                }
                let offset = before.chars().count().saturating_sub(leading).min(line.chars().count() - 1);
                return Ok(LineAt { line, offset, source: info(&element)? });
            }
            element = walker
                .GetParentElement(&element)
                .map_err(|_| "往上没有支持文本模式的元素".to_string())?;
        }
        Err(format!("往上 {TEXT_PATTERN_DEPTH} 层都没有支持文本模式的元素"))
    }
}

/// 文字范围的边框（可能分成好几块）有一块罩住了光标。
fn covers(range: &IUIAutomationTextRange, x: i32, y: i32) -> Result<bool, String> {
    let rects = unsafe { range.GetBoundingRectangles() }.map_err(|error| format!("读文字范围边框失败：{error}"))?;
    let values = unsafe { safe_array_f64(rects) }?;
    let (x, y) = (x as f64, y as f64);
    Ok(values.chunks_exact(4).any(|rect| {
        x >= rect[0] - LINE_TOLERANCE
            && x <= rect[0] + rect[2] + LINE_TOLERANCE
            && y >= rect[1] - LINE_TOLERANCE
            && y <= rect[1] + rect[3] + LINE_TOLERANCE
    }))
}

struct SafeArrayGuard(*mut SAFEARRAY);
impl Drop for SafeArrayGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = SafeArrayDestroy(self.0);
            }
        }
    }
}

struct SafeArrayAccessGuard(*mut SAFEARRAY);
impl Drop for SafeArrayAccessGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = SafeArrayUnaccessData(self.0);
            }
        }
    }
}

/// 读出一维 double 数组并释放它。
unsafe fn safe_array_f64(array: *mut SAFEARRAY) -> Result<Vec<f64>, String> {
    if array.is_null() {
        return Ok(Vec::new());
    }
    let _destroy_guard = SafeArrayGuard(array);
    let lower = SafeArrayGetLBound(array, 1).unwrap_or(0);
    let upper = SafeArrayGetUBound(array, 1).unwrap_or(lower - 1);
    let count = if upper >= lower {
        (upper - lower + 1) as usize
    } else {
        0
    };
    let mut data: *mut c_void = std::ptr::null_mut();
    SafeArrayAccessData(array, &mut data)
        .map_err(|error| format!("读文字范围边框失败：{error}"))?;
    let _access_guard = SafeArrayAccessGuard(array);
    if count == 0 || data.is_null() {
        return Ok(Vec::new());
    }
    Ok(std::slice::from_raw_parts(data.cast::<f64>(), count).to_vec())
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum UiaPointResult {
    /// 按坐标取到原文或非输入小控件的名称。
    Found(String, PointSource),
    /// 光标位于当前聚焦的紧凑输入框内（如聊天输入框或其占位符），跳过本次指向且不回退 OCR。
    FocusedInput,
    /// 未取到文字，交由调用方按需截图 OCR；附带光标下元素用于限制截图范围。
    Fallback(Option<ElementInfo>),
}

fn is_compact_rect_height(rect: [i32; 4], max_height: i32) -> bool {
    let height = rect[3] - rect[1];
    height > 0 && height <= max_height
}

/// 文本输入控件的无障碍名通常是 `Message input`、`Search` 等输入框标签，不作为鼠标指着的控件名。
unsafe fn is_text_input_control(element: &IUIAutomationElement) -> bool {
    let control_type = element.CurrentControlType().ok();
    if control_type == Some(UIA_EditControlTypeId)
        || control_type == Some(UIA_ComboBoxControlTypeId)
    {
        return true;
    }
    element
        .GetCurrentPatternAs::<IUIAutomationTextEditPattern>(UIA_TextEditPatternId)
        .is_ok()
}

unsafe fn is_editable_input_element(element: &IUIAutomationElement) -> bool {
    if is_text_input_control(element) {
        return true;
    }
    if element
        .CurrentControlType()
        .ok()
        .is_some_and(super::windows::is_non_input_control_type)
    {
        return false;
    }
    element
        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        .ok()
        .and_then(|pattern| pattern.CurrentIsReadOnly().ok())
        .is_some_and(|read_only| !read_only.as_bool())
}

unsafe fn is_compact_focused_input(
    automation: &IUIAutomation,
    leaf: &IUIAutomationElement,
) -> bool {
    let walker = automation.ControlViewWalker().ok();
    let root = automation.GetRootElement().ok();
    let mut current = leaf.clone();
    for depth in 0..=FOCUSED_INPUT_ANCESTOR_DEPTH {
        if current.CurrentControlType().ok() == Some(UIA_WindowControlTypeId) {
            break;
        }
        if current.CurrentHasKeyboardFocus().is_ok_and(|focused| focused.as_bool())
            && is_editable_input_element(&current)
            && current.CurrentBoundingRectangle().is_ok_and(|rect| {
                is_compact_rect_height(
                    [rect.left, rect.top, rect.right, rect.bottom],
                    FOCUSED_INPUT_MAX_HEIGHT,
                )
            })
        {
            return true;
        }
        if depth == FOCUSED_INPUT_ANCESTOR_DEPTH {
            break;
        }
        let Some(walker) = &walker else { break };
        let Ok(parent) = walker.GetParentElement(&current) else { break };
        if let Some(root) = &root {
            if automation.CompareElements(&parent, root).is_ok_and(|same| same.as_bool()) {
                break;
            }
        }
        current = parent;
    }
    false
}

fn control_label_candidate(
    leaf: &ElementInfo,
    x: i32,
    y: i32,
    is_text_input: bool,
) -> Option<String> {
    if is_text_input
        || !leaf.contains(x, y)
        || !is_compact_rect_height(leaf.rect, CONTROL_MAX_HEIGHT)
        || leaf.name.trim().is_empty()
    {
        return None;
    }
    let width = (leaf.rect[2] - leaf.rect[0]).max(1) as f32;
    let ratio = (x - leaf.rect[0]) as f32 / width;
    super::dynamic::phrase_at(leaf.name.trim(), ratio)
}

/// 前两级：按坐标取整行再截光标所在的一小段；不行就用光标下非输入小控件的名称。
/// 光标落在当前聚焦的紧凑输入框内时直接跳过，避免把输入框标签或占位符当作指向内容或再跑 OCR。
pub(crate) fn pointed_by_uia(x: i32, y: i32) -> UiaPointResult {
    let _com = ComScope::enter();
    let Ok(automation) = automation() else {
        return UiaPointResult::Fallback(None);
    };
    let Ok(leaf_element) = element_at(&automation, x, y) else {
        return UiaPointResult::Fallback(None);
    };
    if unsafe { is_compact_focused_input(&automation, &leaf_element) } {
        return UiaPointResult::FocusedInput;
    }
    let leaf = info(&leaf_element).ok();
    if let Ok(line) = line_at_element(&automation, leaf_element.clone(), x, y) {
        if let Some(phrase) = super::dynamic::phrase_around(&line.line, line.offset) {
            return UiaPointResult::Found(phrase, PointSource::Text);
        }
    }
    let is_text_input = unsafe { is_text_input_control(&leaf_element) };
    if let Some(phrase) = leaf
        .as_ref()
        .and_then(|leaf| control_label_candidate(leaf, x, y, is_text_input))
    {
        return UiaPointResult::Found(phrase, PointSource::Control);
    }
    UiaPointResult::Fallback(leaf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn elem(name: &str, rect: [i32; 4]) -> ElementInfo {
        ElementInfo {
            control_type: String::new(),
            name: name.into(),
            class_name: String::new(),
            rect,
        }
    }

    #[test]
    fn control_label_skips_text_inputs_and_keeps_regular_buttons() {
        let input = elem("Message input", [100, 500, 600, 544]);
        assert_eq!(control_label_candidate(&input, 200, 520, true), None);

        let button = elem("导出设置", [100, 200, 220, 232]);
        assert_eq!(
            control_label_candidate(&button, 150, 216, false).as_deref(),
            Some("导出设置")
        );

        let panel = elem("侧边栏", [0, 0, 300, 400]);
        assert_eq!(control_label_candidate(&panel, 100, 100, false), None);
    }

    #[test]
    fn compact_height_covers_chat_boxes_but_not_full_editors() {
        assert!(is_compact_rect_height([0, 0, 500, 44], FOCUSED_INPUT_MAX_HEIGHT));
        assert!(is_compact_rect_height([0, 0, 500, 240], FOCUSED_INPUT_MAX_HEIGHT));
        assert!(!is_compact_rect_height([0, 0, 500, 600], FOCUSED_INPUT_MAX_HEIGHT));
        assert!(!is_compact_rect_height([0, 100, 500, 100], FOCUSED_INPUT_MAX_HEIGHT));
    }
}
