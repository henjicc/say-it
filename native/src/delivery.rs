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

fn field_is(field: &IUIAutomationElement, expected: &str) -> bool {
    unsafe {
        field
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .and_then(|p| p.CurrentValue())
            .is_ok_and(|value| value.as_wide().iter().copied().eq(expected.encode_utf16()))
    }
}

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
    let baseline = format!("{prefix}{injected}{suffix}");
    let _ = std::thread::Builder::new()
        .name("sayit-draft-observe".into())
        .spawn(move || {
            let Some((client, _, _apt)) = inspect(target) else {
                return;
            };
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
            let mut last_edited: Option<String> = None;
            while std::time::Instant::now() < deadline
                && epoch.load(Ordering::Acquire) == expected_epoch
            {
                std::thread::sleep(std::time::Duration::from_millis(300));
                if epoch.load(Ordering::Acquire) != expected_epoch {
                    return;
                }
                if Target::foreground() != Some(target) {
                    break;
                }
                let Some(field) = editable(&client, target) else {
                    break;
                };
                if runtime_id(&field).as_ref() != Some(&field_runtime_id) {
                    break;
                }
                let Some(current) = field_value(&field, 6000) else {
                    break;
                };
                if current.trim().is_empty() {
                    // 输入框在编辑后被清空（如回车/点击发送），提交最后一次非空修改草稿。
                    if last_edited.is_some() {
                        break;
                    }
                    return;
                }
                if current != baseline {
                    last_edited = Some(current);
                }
            }
            if epoch.load(Ordering::Acquire) != expected_epoch {
                return;
            }
            if let Some(full) = last_edited {
                let trimmed = full
                    .strip_prefix(prefix.as_str())
                    .unwrap_or(&full);
                let segment = trimmed
                    .strip_suffix(suffix.as_str())
                    .unwrap_or(trimmed)
                    .trim();
                if !segment.is_empty() && segment != injected.trim() {
                    let _ = tx.send(Event::ObservedDraftEdit {
                        record_id,
                        final_text: segment.to_owned(),
                    });
                }
            }
        });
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
        if Target::foreground() != Some(target)
            || !editable(client, target).is_some_and(|now| {
                unsafe { client.CompareElements(field, &now) }.is_ok_and(|v| v.as_bool())
                    && initial.unchanged(&now)
            })
        {
            return Err("输入焦点或选区已改变，已取消助手操作".into());
        }
        if task == Task::Ask {
            let screen =
                crate::context::screen_target_from_hwnd(target.window as isize, current_cursor_pos());
            let insert = capture_verified_from_field(target, field, Some(&initial));
            let _ = job.tx.send(Event::AskTargets { screen, insert });
        }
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

// 只传递窗口和控件身份，UIA 接口始终留在创建它的线程。
// 目标程序不响应 PrintWindow 时，下一次听写跳过 OCR，避免堆积等待线程。
struct WindowRead {
    result: std::sync::mpsc::Receiver<Result<crate::context::WindowOcrStage, &'static str>>,
    plugin_ocr: Option<crate::engine::cloud::PluginOcrSpec>,
    deadline: std::time::Instant,
    _active: std::sync::Arc<()>,
}

impl WindowRead {
    fn start(job: &Job, expected: VerifiedInputTarget) -> Result<Self, String> {
        static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let (tx, result) = std::sync::mpsc::channel();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let active = std::sync::Arc::new(());
        let session = std::sync::Arc::downgrade(&active);
        let plugin_ocr = job
            .settings
            .selected_plugin_ocr(job.credentials.as_deref())?;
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
                        && Target::foreground() == Some(expected.target)
                        && pending()
                };
                let read = match BUSY.try_lock() {
                    Ok(_guard) => crate::context::capture_or_recognize_window(
                        expected.target.window as isize,
                        &expected.app_name,
                        defer_plugin,
                        valid,
                    ),
                    Err(_) => Err("文字识别仍忙，已跳过本次看屏识词"),
                };
                if pending() {
                    let _ = tx.send(read);
                }
            })
            .map_err(|_| "无法启动看屏识词".to_owned())?;
        Ok(Self {
            result,
            plugin_ocr,
            deadline,
            _active: active,
        })
    }

    fn collect(&self, job: &Job) -> Result<Option<String>, String> {
        while !job.cancel.load(Ordering::Acquire) {
            let remaining = self
                .deadline
                .saturating_duration_since(std::time::Instant::now());
            match self
                .result
                .recv_timeout(remaining.min(std::time::Duration::from_millis(50)))
            {
                Ok(Ok(crate::context::WindowOcrStage::Ready(text))) => return Ok(text),
                Ok(Ok(crate::context::WindowOcrStage::DeferredPlugin(image))) => {
                    let Some(spec) = self.plugin_ocr.as_ref() else {
                        return Ok(None);
                    };
                    return crate::context::finalize_plugin_window_ocr(
                        spec,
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
    let pending = std::cell::OnceCell::new();
    let prepare = || {
        let Some(name) = app.as_deref() else { return };
        if !job.settings.permits_window_ocr(name)
            || !selection.as_ref().is_some_and(|sel| sel.text.is_empty())
        {
            return;
        }
        let Some(expected) = valid()
            .and_then(|field| capture_verified_from_field(target, &field, selection.as_ref()))
        else {
            return;
        };
        if expected.app_name.eq_ignore_ascii_case(name) {
            pending.get_or_init(|| WindowRead::start(job, expected));
        }
    };
    let context = |normal: bool| {
        if selected.is_some() && valid().is_none() {
            return Err("输入焦点或选区已改变，已保留原文。".into());
        }
        let screen = if normal || (selected.is_some() && job.settings.dictation_service().is_some())
        {
            crate::context::window_text(
                &job.settings,
                app.as_deref().unwrap_or_default(),
                |budget| {
                    valid()?;
                    if let Some(read) = pending.get() {
                        match read
                            .as_ref()
                            .map_err(Clone::clone)
                            .and_then(|task| task.collect(job))
                        {
                            Ok(Some(text)) => {
                                valid()?;
                                return Some(text);
                            }
                            Ok(None) => {}
                            Err(e) => {
                                let _ = job.tx.send(Event::Notice(e));
                            }
                        }
                    }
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
    let output = job.external(engine::DictationContext {
        prepare: &prepare,
        collect: &context,
    })?;
    drop(pending);
    let text = match output {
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
            if matches!(
                result,
                engine::intent::AssistantOutput::Review { tab: 2, .. }
            ) {
                let screen = crate::context::screen_target_from_hwnd(
                    target.window as isize,
                    current_cursor_pos(),
                );
                let insert = matched().and_then(|field| {
                    capture_verified_from_field(target, &field, selection.as_ref())
                });
                let _ = job.tx.send(Event::AskTargets { screen, insert });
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
    let observe_snapshot = (!auto_enter
        && job.settings.history
        && job.settings.history_prefs.observe_edits
        && !app
            .as_deref()
            .is_some_and(|a| job.settings.history_prefs.is_app_excluded(a)))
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
        if let Some((field_runtime_id, prefix, suffix)) = observe_snapshot
            && !text.trim().is_empty()
        {
            let _ = job.tx.send(Event::ObserveDraft {
                target,
                field_runtime_id,
                prefix,
                suffix,
                injected: text.clone(),
            });
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    process: u32,
    window: usize,
    focus: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedInputTarget {
    pub target: Target,
    pub field_runtime_id: Vec<i32>,
    pub app_name: String,
    pub selection_digest: Option<[u8; 32]>,
    pub caret_offset: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LiveTargetProbe {
    window_alive: bool,
    minimized: bool,
    foreground_target: Option<Target>,
    app_name: String,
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

fn current_cursor_pos() -> Option<(i32, i32)> {
    let mut pt = windows::Win32::Foundation::POINT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) }
        .ok()
        .map(|()| (pt.x, pt.y))
}

fn capture_verified_from_field(
    target: Target,
    field: &IUIAutomationElement,
    selection: Option<&Selection>,
) -> Option<VerifiedInputTarget> {
    let app_name = target.app_name()?;
    if crate::context::sensitive(&app_name) {
        return None;
    }
    let field_runtime_id = runtime_id(field)?;
    let selection_digest = selection.map(|s| sha256_text(&s.text));
    let caret_offset = selection
        .and_then(|s| Anchor::read(field, target, &s.range))
        .map(|a| a.offset);
    Some(VerifiedInputTarget {
        target,
        field_runtime_id,
        app_name,
        selection_digest,
        caret_offset,
    })
}

/// 复用听写上屏同一套 UIA 控件核验逻辑，在独立 MTA 线程记录当前前台外部可写非密码输入框的完整身份，
/// 避免在 STA 线程上触发 `RPC_E_CHANGED_MODE`。
pub fn capture_verified_input_target() -> Option<VerifiedInputTarget> {
    std::thread::Builder::new()
        .name("sayit-uia-probe".into())
        .spawn(|| {
            let target = Target::foreground()?;
            let (_client, field, _apt) = inspect(target)?;
            if Target::foreground() != Some(target) {
                return None;
            }
            let selection = Selection::read(&field).ok();
            capture_verified_from_field(target, &field, selection.as_ref())
        })
        .ok()?
        .join()
        .ok()
        .flatten()
}

fn modifiers_pressed() -> bool {
    [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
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
    if live.foreground_target != Some(expected.target) {
        return Err("输入焦点已改变，已取消自动插入，回答已保留，可手动复制".into());
    }
    if !live.editable
        || live.is_password
        || live.is_readonly
        || !live.has_focus
        || !live.is_enabled
    {
        return Err("当前输入控件不可写、为密码框或已失焦，已取消自动插入，请手动复制".into());
    }
    if live.field_runtime_id.as_deref() != Some(expected.field_runtime_id.as_slice()) {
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

fn probe_live_target(expected: &VerifiedInputTarget) -> LiveTargetProbe {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{IsIconic, IsWindow},
    };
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
        editable: false,
        is_password: false,
        is_readonly: false,
        has_focus: false,
        is_enabled: false,
        field_runtime_id: None,
        selection_digest: None,
        caret_offset: None,
    };
    if !window_alive || minimized || foreground_target != Some(expected.target) {
        return probe;
    }
    // `inspect()` 已通过 `editable()` 严格校验进程、UIA_EditControlTypeId、!IsPassword、!IsReadOnly、
    // HasKeyboardFocus 与 IsEnabled；这里不再重复发起 4 次冗余跨进程 COM 查询，缩小 TOCTOU 窗口。
    if let Some((_client, field, _apt)) = inspect(expected.target) {
        probe.editable = true;
        probe.is_password = false;
        probe.is_readonly = false;
        probe.has_focus = true;
        probe.is_enabled = true;
        probe.field_runtime_id = runtime_id(&field);
        if let Ok(sel) = Selection::read(&field) {
            probe.selection_digest = Some(sha256_text(&sel.text));
            probe.caret_offset = Anchor::read(&field, expected.target, &sel.range).map(|a| a.offset);
        }
    }
    probe
}

/// 智能助手回答插回原输入框：在独立 MTA 线程复用全局听写上屏同一套剪贴板备份/延迟渲染保护与 UIA 控件身份复核。
/// 无法确认仍是原窗口、原进程、原控件（含同 HWND 下的标签页/输入框/选区）时取消插入，不破坏剪贴板。
pub fn reactivate_and_insert_verified(
    expected: VerifiedInputTarget,
    text: String,
    still_valid: impl Fn() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    // 独立 MTA 线程执行，避免复用到曾执行文件选择器（STA）的 blocking 池线程触发 RPC_E_CHANGED_MODE。
    std::thread::Builder::new()
        .name("sayit-answer-insert".into())
        .spawn(move || reactivate_and_insert_verified_mta(&expected, &text, still_valid))
        .map_err(|e| format!("无法创建插入校验线程：{e}"))?
        .join()
        .map_err(|_| "插入校验线程异常退出，回答已保留，请手动复制".to_owned())?
}

fn reactivate_and_insert_verified_mta(
    expected: &VerifiedInputTarget,
    text: &str,
    still_valid: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow, SetForegroundWindow,
        },
    };
    if text.trim().is_empty() {
        return Err("没有可插入的回答".into());
    }
    let value = paste_value(text)?;
    still_valid()?;
    let hwnd = HWND(expected.target.window as *mut _);
    if hwnd.0.is_null()
        || !unsafe { IsWindow(hwnd).as_bool() }
        || unsafe { IsIconic(hwnd).as_bool() }
    {
        return Err("原输入窗口已关闭或最小化，回答已保留，请手动复制".into());
    }
    // 切回前台前按实时 HWND 重新查询 PID 与真实应用名，防止原 HWND 已被其他进程复用。
    let mut live_host_pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut live_host_pid)) };
    if live_host_pid == 0 || live_host_pid != expected.target.process {
        return Err("原输入窗口进程已变化，已取消自动插入，请手动复制".into());
    }
    let (_, live_app) = crate::context::resolve_window_pid_and_name(hwnd);
    if crate::context::sensitive(&live_app) || !live_app.eq_ignore_ascii_case(&expected.app_name) {
        return Err("原输入窗口身份已变化或属于受保护应用，已取消自动插入，请手动复制".into());
    }
    if unsafe { GetForegroundWindow() } != hwnd && !unsafe { SetForegroundWindow(hwnd).as_bool() } {
        return Err("无法切回原输入窗口，回答已保留，请手动复制".into());
    }
    // 等待窗口切回前台且 UIA 焦点控件同步就绪（兼容 Chromium/Electron 单 HWND 激活延迟）。
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(240);
    while std::time::Instant::now() < deadline {
        still_valid()?;
        let probe = probe_live_target(expected);
        if verify_live_target(expected, &probe, false, false).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let verify = || -> Result<(), String> {
        still_valid()?;
        let probe = probe_live_target(expected);
        verify_live_target(expected, &probe, false, modifiers_pressed())
    };
    crate::windows_native::paste_text_checked(&value, Some(&verify))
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
    pub(crate) fn app_name(self) -> Option<String> {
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
            Self::Shortcut => s
                .prefs
                .with(|p| crate::shortcuts::has_any_dictation_key(&p.shortcuts, &p.profiles)),
            Self::Assistant(i) => {
                s.prefs
                    .with(|p| p.assistant_keys.get(i).is_some_and(|k| !k.trim().is_empty()))
                    && s.external_ready(i)
            }
            Self::Orb => s.prefs.with(|p| p.orb.enabled),
            Self::Shake => s.prefs.with(|p| p.mouse_gesture.shake),
            Self::Rapid => s.prefs.with(|p| p.mouse_gesture.rapid),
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
        if !s.external_ready(tab) {
            s.message.set("请先配置语音识别和助手模型。".into());
            return;
        }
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
            selection_digest: Some(sha256_text("原选区")),
            caret_offset: Some(12),
        };
        let valid_probe = LiveTargetProbe {
            window_alive: true,
            minimized: false,
            foreground_target: Some(target),
            app_name: "chrome.exe".into(),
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
}
