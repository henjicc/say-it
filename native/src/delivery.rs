//! 仅在用户主动触发听写时记录本次输入目标。不激活窗口，也不读写剪贴板。
use super::*;
use crate::engine::{Event, Job};
use std::sync::atomic::Ordering;
use windows::Win32::{
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    },
    UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, IUIAutomationElement, IUIAutomationValuePattern,
        UIA_EditControlTypeId, UIA_ValuePatternId,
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
pub fn run(job: &Job, target: Target, auto_enter: bool) -> Result<String, String> {
    let initial = inspect(target).filter(|_| Target::foreground() == Some(target));
    let empty = auto_enter
        && initial
            .as_ref()
            .is_some_and(|(_, field, _)| field_is(field, ""));
    let text = job.run()?;
    job.tx
        .send(Event::Processing(engine::Stage::Output))
        .map_err(|e| e.to_string())?;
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
    let result = if matched().is_some() && !job.cancel.load(Ordering::Acquire) {
        unicode_events(&text).and_then(|events| target.deliver(&events))
    } else {
        Err("无法确认原输入框")
    };
    if let Err(error) = result {
        job.tx
            .send(Event::Notice(format!("{error}，文字保留在试说区")))
            .map_err(|e| e.to_string())?;
    } else if auto_enter && !text.trim().is_empty() {
        // SendInput 只保证按键入队。只有空输入框内已出现完整听写结果才允许回车。
        std::thread::sleep(std::time::Duration::from_millis(100));
        let expected = text.trim_end_matches(['\n', '\r']);
        let verified = empty
            && matched().is_some_and(|field| field_is(&field, expected))
            && matched().is_some();
        if !verified
            || job.cancel.load(Ordering::Acquire)
            || target.deliver(&return_events()).is_err()
        {
            job.tx
                .send(Event::Notice("未自动回车，请检查输入框后手动发送。".into()))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(text)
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
    pub fn contains_input(self, (x, y): (i32, i32)) -> bool {
        inspect(self).is_some_and(|(_, field, _)| unsafe {
            field
                .CurrentBoundingRectangle()
                .is_ok_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        })
    }

    fn deliver(self, events: &[INPUT]) -> Result<(), &'static str> {
        if events.is_empty() {
            return Ok(());
        }
        if [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
            .iter()
            .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
        {
            return Err("组合键尚未松开");
        }
        if Self::foreground() != Some(self) {
            return Err("输入焦点已改变");
        }
        let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) };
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
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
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
    Orb,
    Shake,
    Rapid,
}
impl Origin {
    pub fn enabled(self, s: Studio) -> bool {
        match self {
            Self::Shortcut => s.global_key.get(),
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
        s.start(Page::Dictation, engine::Source::Live);
    }
}

pub fn trigger(s: Studio, target: Option<Target>) {
    if s.preview || s.exiting.get() {
        return;
    }
    if let Some((page, activity)) = s.busy.get_untracked() {
        if page == Page::Dictation && activity == Activity::Mic {
            s.stop()
        }
        return;
    }
    if let Some(target) = target {
        start_external(s, target, Origin::Shortcut)
    } else if s.modal.get_untracked().is_none() {
        toggle_dictation(s)
    }
}

pub fn capsule(s: Studio) -> View {
    view()
        .flex_1()
        .justify_center()
        .items_center()
        .window_drag(true)
        .child(dynamic(move || {
            let processing = s.busy.get() == Some((Page::Dictation, Activity::Processing));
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
