//! 仅在用户主动触发听写时记录本次输入目标。写入前必须复核原控件及选区。
use super::*;
use crate::engine::{Event, Job};
use std::sync::atomic::Ordering;
use windows::Win32::{
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    },
    UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, IUIAutomationElement, IUIAutomationTextPattern,
        IUIAutomationTextRange, IUIAutomationValuePattern, TextPatternRangeEndpoint_Start,
        TextUnit_Character, UIA_EditControlTypeId, UIA_TextPatternId, UIA_ValuePatternId,
    },
};

pub fn local_window() -> bool {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
    }
    pid == std::process::id()
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn editable(client: &IUIAutomation2, target: Target) -> Option<IUIAutomationElement> {
    unsafe {
        let field = client.GetFocusedElement().ok()?;
        if field.CurrentProcessId().ok()? as u32 != target.process
            || field.CurrentControlType().ok()? != UIA_EditControlTypeId
            || field.CurrentIsPassword().ok()?.as_bool()
            || field
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .and_then(|p| p.CurrentIsReadOnly())
                .ok()?
                .as_bool()
            || !field.CurrentHasKeyboardFocus().ok()?.as_bool()
            || !field.CurrentIsEnabled().ok()?.as_bool()
        {
            return None;
        }
        Some(field)
    }
}

// UIA 对象只在本次听写的工作线程使用。浏览器的多个输入框可能共用一个 HWND。
fn inspect(target: Target) -> Option<(IUIAutomation2, IUIAutomationElement, Apartment)> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let apartment = Apartment;
        let client =
            CoCreateInstance::<_, IUIAutomation2>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .ok()?;
        client.SetTransactionTimeout(400).ok()?;
        client.SetConnectionTimeout(400).ok()?;
        let field = editable(&client, target)?;
        Some((client, field, apartment))
    }
}
fn field_is(field: &IUIAutomationElement, expected: &str) -> bool {
    unsafe {
        field
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|p| p.CurrentValue())
            .is_ok_and(|value| value.as_wide().iter().copied().eq(expected.encode_utf16()))
    }
}
// UIA 范围和 COM 对象只在录音线程使用。只读取主动触发时的一段选区。
struct Selection {
    range: IUIAutomationTextRange,
    text: String,
}

impl Selection {
    fn read(field: &IUIAutomationElement) -> Result<Self, &'static str> {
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
        if value.as_wide().len() > LIMIT as usize {
            return Err("选中文字超过 12000 字符，请缩小选区");
        }
        let text = String::from_utf16(value.as_wide()).map_err(|_| "无法解析选区文字")?;
        Ok(Self { range, text })
    }
    fn unchanged(&self, field: &IUIAutomationElement) -> bool {
        Self::read(field).is_ok_and(|now| {
            self.text == now.text
                && unsafe { self.range.Compare(&now.range) }.is_ok_and(|v| v.as_bool())
        })
    }
}

// 运行时 ID 区分共用 HWND 的输入框。只保留整数，COM 对象不跨录音线程。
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
    start: Anchor,
    length: i32,
    digest: [u8; 32],
}
impl Previous {
    fn new(start: Anchor, text: &str, paste: bool) -> Option<Self> {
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
            start,
            length: length as i32,
            digest: Sha256::digest(text.as_bytes()).into(),
        })
    }
    fn matches(&self, anchor: &Anchor, text: &str) -> bool {
        use sha2::{Digest, Sha256};
        self.start == *anchor && self.digest == <[u8; 32]>::from(Sha256::digest(text.as_bytes()))
    }
    fn before(
        &self,
        target: Target,
        field: &IUIAutomationElement,
        caret: &Selection,
    ) -> Result<Selection, &'static str> {
        if !caret.text.is_empty()
            || target != self.start.target
            || runtime_id(field).as_ref() != Some(&self.start.field)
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
        Ok(Selection { range, text })
    }
}
fn remember(job: &Job, anchor: Option<Anchor>, text: &str) -> Result<(), String> {
    if let Some(previous) = anchor.and_then(|start| Previous::new(start, text, job.settings.paste))
    {
        job.tx
            .send(Event::Delivered(Some(previous)))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn assistant(
    mut job: Job,
    target: Target,
    tab: usize,
    previous: Option<Previous>,
    track: bool,
) -> Result<Event, String> {
    use engine::Task;
    let task = Task::assistant(tab).ok_or("未知助手操作")?;
    let session = inspect(target).ok_or("请在支持辅助功能的非密码输入框内使用助手")?;
    let (client, field, _) = &session;
    if Target::foreground() != Some(target) {
        return Err("输入焦点已改变".into());
    }
    let initial = Selection::read(field)?;
    if task == Task::Edit && !initial.text.is_empty() && initial.text.trim().is_empty() {
        return Err(NO_SELECTION.into());
    }
    let prior = if task == Task::Edit && initial.text.is_empty() {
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
    let anchor = if track && task != Task::Ask {
        Anchor::read(field, target, &source.range)
    } else {
        None
    };
    if task == Task::Translate && !initial.text.is_empty() {
        return Err("翻译输入前请先取消选区，避免覆盖文字".into());
    }
    let spoken = job.run()?;
    if spoken.trim().is_empty() {
        return Err("没有识别到语音".into());
    }
    let cancelled = || job.cancel.load(Ordering::Acquire);
    if cancelled() {
        return Err("已取消处理".into());
    }
    let (text, command) = task.input(source.text.clone(), spoken);
    // 云端任务必须回到助手检查实际文本和费用提示，再由用户手动提交。
    if task == Task::Ask || job.settings.uses_service(task) {
        return Ok(Event::Assistant(engine::intent::AssistantOutput::Review {
            tab,
            text,
            command,
        }));
    }
    job.command = command;
    let result = job.transform(task, &text)?;
    job.tx
        .send(Event::Processing(engine::Stage::Output))
        .map_err(|e| e.to_string())?;
    let focused = || {
        editable(client, target).is_some_and(|now| unsafe {
            client
                .CompareElements(field, &now)
                .is_ok_and(|v| v.as_bool())
                && field.CurrentHasKeyboardFocus().is_ok_and(|v| v.as_bool())
        })
    };
    let write = || -> Result<(), String> {
        if result.trim().is_empty() {
            return Err("模型没有返回文字".into());
        }
        let current = editable(client, target).ok_or("无法确认原输入框")?;
        if !unsafe { client.CompareElements(field, &current) }.is_ok_and(|v| v.as_bool())
            || !initial.unchanged(&current)
        {
            return Err("选区或输入框已改变".into());
        }
        if cancelled() {
            return Err("已取消处理".into());
        }
        if let Some(prior) = &prior {
            // 生成期间不改变用户选区。写入前再从光标回读，逐字核对本次要替换的内容。
            let verified = previous.as_ref().ok_or(NO_SELECTION)?.before(
                target,
                &current,
                &Selection::read(&current)?,
            )?;
            if verified.text != prior.text || !initial.unchanged(&current) {
                return Err(MOVED.into());
            }
            if !focused() {
                return Err(MOVED.into());
            }
            target.ready()?;
            if cancelled() {
                return Err("已取消处理".into());
            }
            unsafe { verified.range.Select() }.map_err(|_| "无法选中上次输入")?;
            let result = target.insert(&job, &result, || verified.unchanged(&current) && focused());
            if result.is_err()
                && Target::foreground() == Some(target)
                && verified.unchanged(&current)
                && focused()
            {
                unsafe { initial.range.Select() }.map_err(|_| "请检查当前选区")?;
            }
            return result;
        }
        target.insert(&job, &result, || initial.unchanged(&current) && focused())
    };
    if let Err(e) = write() {
        if cancelled() {
            return Err("已取消处理".into());
        }
        job.tx
            .send(Event::Notice(format!("{e}，结果已保留在助手中")))
            .map_err(|e| e.to_string())?;
    } else {
        remember(&job, anchor, &result)?;
    }
    Ok(Event::Complete(Ok(result)))
}

// 只使用已验证编辑框的可见文字范围，不回退到剪贴板、全窗口或截图。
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

pub fn run(
    mut job: Job,
    target: Target,
    origin: Origin,
    auto_enter: bool,
    track: bool,
    profile_id: Option<String>,
) -> Result<Event, String> {
    let auto_enter = auto_enter && origin != Origin::Shortcut;
    let initial = inspect(target);
    let same_target = Target::foreground() == Some(target);
    let initial = initial.filter(|_| same_target);
    let app = if same_target {
        target.app_name()
    } else {
        None
    };
    let matched_profile = job
        .settings
        .select_dictation_profile(profile_id.as_deref(), app.as_deref())
        .cloned();
    if let Some(profile) = &matched_profile {
        job.settings.apply_dictation_profile(profile);
    }
    job.settings
        .check_source(job.page, &job.source)
        .map_err(String::from)?;
    job.settings.auto_intent &= origin != Origin::Orb && job.settings.intent_scope.active();
    if let Some(name) = &app {
        if job.settings.polish {
            job.settings.apply_scene(name);
        }
        let force_intent = matched_profile.as_ref().and_then(|p| p.auto_intent) == Some(true);
        if (!force_intent && job.settings.intent_scope.ignores(name))
            || crate::context::sensitive(name)
        {
            job.settings.auto_intent = false;
        }
    } else {
        job.settings.auto_intent = false;
    }
    let job = &job;
    let empty = auto_enter
        && initial
            .as_ref()
            .is_some_and(|(_, field, _)| field_is(field, ""));
    let selection = initial
        .as_ref()
        .and_then(|(_, field, _)| Selection::read(field).ok());
    let anchor = initial
        .as_ref()
        .filter(|_| track)
        .and_then(|(_, field, _)| Anchor::read(field, target, &selection.as_ref()?.range));
    let matched = || {
        initial.as_ref().and_then(|(client, first, _)| {
            editable(client, target).filter(|last| unsafe {
                client
                    .CompareElements(first, last)
                    .is_ok_and(|v| v.as_bool())
            })
        })
    };
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let context = |normal: bool| {
        let valid = || {
            let field = matched()?;
            (Target::foreground() == Some(target)
                && selection.as_ref()?.unchanged(&field)
                && !job.cancel.load(Ordering::Acquire))
            .then_some(field)
        };
        let selected = selection
            .as_ref()
            .filter(|s| job.settings.auto_intent && !s.text.trim().is_empty());
        if selected.is_some() && valid().is_none() {
            return Err("输入焦点或选区已改变，已保留原文。".into());
        }
        let screen = if normal || (selected.is_some() && job.settings.dictation_service().is_some())
        {
            crate::context::window_text(
                &job.settings,
                app.as_deref().unwrap_or_default(),
                |budget| {
                    let text = visible_text(&valid()?, budget)?;
                    valid()?;
                    Some(text)
                },
            )
        } else {
            String::new()
        };
        Ok(engine::intent::Focus {
            screen,
            selection: selected.map(|s| s.text.clone()).unwrap_or_default(),
            editable: initial.is_some(),
        })
    };
    let text = match job.external(&context)? {
        engine::intent::Output::Text(text) => text,
        engine::intent::Output::Assistant(result) => {
            if job.cancel.load(Ordering::Acquire)
                || Target::foreground() != Some(target)
                || initial.is_some()
                    && !matched().is_some_and(|field| {
                        selection.as_ref().is_some_and(|v| v.unchanged(&field))
                    })
            {
                return Err("输入焦点或选区已改变，已取消助手操作".into());
            }
            return Ok(Event::Assistant(result));
        }
    };
    job.tx
        .send(Event::Processing(engine::Stage::Output))
        .map_err(|e| e.to_string())?;
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let result = target.insert(job, &text, || {
        matched().is_some_and(|field| selection.as_ref().is_some_and(|v| v.unchanged(&field)))
            && matched().is_some()
    });
    if let Err(error) = result {
        job.tx
            .send(Event::Notice(format!("{error}，文字保留在试说区")))
            .map_err(|e| e.to_string())?;
    } else if auto_enter && !text.trim().is_empty() {
        // SendInput 只保证按键入队。只有空输入框内已出现完整听写结果才允许回车。
        std::thread::sleep(std::time::Duration::from_millis(100));
        let expected = text.trim_end_matches(['\n', '\r']);
        let verified = empty
            && !multiline(&text)
            && matched().is_some_and(|field| field_is(&field, expected))
            && matched().is_some();
        let submit = verified && !job.cancel.load(Ordering::Acquire);
        if !submit {
            remember(job, anchor, &text)?;
        }
        if !submit || target.deliver(job, &return_events()).is_err() {
            job.tx
                .send(Event::Notice("未自动回车，请检查输入框后手动发送。".into()))
                .map_err(|e| e.to_string())?;
        }
    } else {
        remember(job, anchor, &text)?;
    }
    Ok(Event::Complete(Ok(text)))
}
use windows_nsh::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    },
    WindowsAndMessaging::{
        GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    process: u32,
    window: usize,
    focus: usize,
}
impl Target {
    pub fn foreground() -> Option<Self> {
        // 只读取当前窗口和焦点句柄。菜单、无焦点窗口与本进程均不接收外部听写。
        unsafe {
            let window = GetForegroundWindow();
            let mut process = 0;
            let thread = GetWindowThreadProcessId(window, Some(&mut process));
            if thread == 0 || process == std::process::id() || process == 0 {
                return None;
            }
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            GetGUIThreadInfo(thread, &mut info).ok()?;
            if info.hwndActive != window
                || info.hwndFocus.is_invalid()
                || !info.hwndMenuOwner.is_invalid()
            {
                return None;
            }
            Some(Self {
                process,
                window: window.0 as usize,
                focus: info.hwndFocus.0 as usize,
            })
        }
    }
    fn app_name(self) -> Option<String> {
        let name = crate::process::process_name(self.process)?;
        if !name.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
            return Some(name);
        }
        // 打包应用只按焦点窗口区分真实进程，不读取窗口标题。
        let mut focused = 0;
        unsafe {
            GetWindowThreadProcessId(
                windows_nsh::Win32::Foundation::HWND(self.focus as *mut _),
                Some(&mut focused),
            );
        }
        if focused == self.process || focused == 0 {
            return None;
        }
        crate::process::process_name(focused)
    }
    pub fn contains_input(self, (x, y): (i32, i32)) -> bool {
        inspect(self).is_some_and(|(_, field, _)| unsafe {
            field
                .CurrentBoundingRectangle()
                .is_ok_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        })
    }

    fn ready(self) -> Result<(), &'static str> {
        if [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
            .iter()
            .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
        {
            return Err("组合键尚未松开");
        }
        if Self::foreground() != Some(self) {
            return Err("输入焦点已改变");
        }
        Ok(())
    }
    fn insert(self, job: &Job, text: &str, unchanged: impl Fn() -> bool) -> Result<(), String> {
        let verify = || -> Result<(), String> {
            if !unchanged() {
                return Err("无法确认原输入框或选区".into());
            }
            self.ready()?;
            if job.cancel.load(Ordering::Acquire) {
                return Err("已取消处理".into());
            }
            Ok(())
        };
        if text.trim().is_empty() {
            return Err("没有可输入的文字".into());
        }
        if job.settings.paste {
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
        self.ready()?;
        if job.cancel.load(Ordering::Acquire) {
            return Err("已取消处理");
        }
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
fn multiline(text: &str) -> bool {
    text.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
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

fn unicode_events(text: &str) -> Result<Vec<INPUT>, &'static str> {
    let text = text.trim_end_matches(['\n', '\r']);
    if text
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err("多行文字或控制字符需要手动复制");
    }
    Ok(text
        .encode_utf16()
        .flat_map(|unit| {
            [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wScan: unit,
                        dwExtraInfo: crate::windows_native::INTERNAL_EXTRA_INFO,
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            })
        })
        .collect())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Shortcut,
    Assistant(usize),
    Orb,
    Shake,
    Rapid,
}
impl Origin {
    pub fn enabled(self, s: Studio) -> bool {
        match self {
            Self::Shortcut => s.global_key.get(),
            Self::Assistant(i) => s.global_assistant.get()[i] && s.external_ready(i),
            Self::Orb => s.orb.get(),
            Self::Shake => s.gestures.get().shake,
            Self::Rapid => s.gestures.get().rapid,
        }
    }
}

pub fn start_external(s: Studio, target: Target, origin: Origin) {
    if !s.preview
        && !s.exiting.get()
        && s.busy.get_untracked().is_none()
        && s.recording_key.get_untracked().is_none()
        && s.modal.get_untracked().is_none()
        && !s.prefs.with_untracked(|p| p.needs_setup)
        && untracked(|| origin.enabled(s))
    {
        s.output.set(Some((target, origin)));
        s.start(
            if matches!(origin, Origin::Assistant(_)) {
                Page::Assistant
            } else {
                Page::Dictation
            },
            engine::Source::Live,
        );
    }
}

pub fn trigger_assistant(s: Studio, tab: usize) {
    if s.preview
        || s.exiting.get()
        || s.modal.get_untracked().is_some()
        || s.recording_key.get_untracked().is_some()
    {
        return;
    }
    if let Some((owner, activity)) = s.busy.get_untracked() {
        if owner == Page::Assistant
            && !s.interpreting.active.get_untracked()
            && activity == Activity::Mic
            && s.output
                .get_untracked()
                .is_none_or(|(_, origin)| origin == Origin::Assistant(tab))
        {
            s.stop();
        }
        return;
    }
    if let Some(target) = Target::foreground() {
        start_external(s, target, Origin::Assistant(tab))
    } else if local_window() {
        s.voice_input(tab)
    }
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
    if let Some((page, activity)) = s.busy.get_untracked() {
        if page == Page::Dictation && activity == Activity::Mic {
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
    if let Some(target) = target {
        start_external(s, target, Origin::Shortcut);
        if s.busy.get_untracked().is_none() {
            s.active_profile_id.replace(None);
        }
    } else if s.modal.get_untracked().is_none() {
        toggle_dictation(s);
        if s.busy.get_untracked().is_none() {
            s.active_profile_id.replace(None);
        }
    } else {
        s.active_profile_id.replace(None);
    }
}

pub fn capsule(s: Studio) -> View {
    view()
        .flex_1()
        .justify_center()
        .items_center()
        .window_drag(true)
        .child(dynamic(move || {
            let processing = matches!(s.busy.get(), Some((_, Activity::Processing)));
            let label = if processing {
                "取消处理"
            } else {
                "结束听写"
            };
            action(label, move || {
                if s.output.get_untracked().is_some() {
                    s.stop()
                }
            })
            .window_drag(true)
            .focusable(false)
            .tooltip(line(label, 12., theme().fg))
            .h(px(32.))
            .px(px(0.))
            .rounded_full()
            .child(demo::live_capsule(s))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let previous = Previous::new(start.clone(), "文字🎤\r\n", false).unwrap();
        let pasted = Previous::new(start.clone(), "文字🎤\n", true).unwrap();
        assert!(pasted.matches(&start, "文字🎤\r\n"));
        assert!(!pasted.matches(&start, "文字🎤"));
        assert!(previous.matches(&start, "文字🎤"));
        assert!(!previous.matches(&start, "文字🎧"));
        start.offset += 1;
        assert!(!previous.matches(&start, "文字🎤"));
        start.offset -= 1;
        start.field[1] += 1;
        assert!(!previous.matches(&start, "文字🎤"));
        assert!(Previous::new(start, &"字".repeat(1001), false).is_none());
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
        for text in ["第一行\n第二行", "文\u{2028}字", "文\u{2029}字"] {
            assert!(unicode_events(text).is_err())
        }
    }
}
