//! 仅在用户主动启用全局快捷键后记录本次听写的输入目标。不激活窗口，也不读写剪贴板。
use super::*;
use crate::engine::{Event, Job};
use std::sync::atomic::Ordering;
use windows::Win32::{
    System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    },
    UI::Accessibility::{
        CUIAutomation8, IUIAutomation2, IUIAutomationElement, UIA_EditControlTypeId,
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
pub fn run(job: &Job, target: Target) -> Result<String, String> {
    let initial = inspect(target).filter(|_| Target::foreground() == Some(target));
    let text = job.run()?;
    job.tx
        .send(Event::Processing(engine::Stage::Output))
        .map_err(|e| e.to_string())?;
    let matched = initial.as_ref().is_some_and(|(client, first, _)| {
        editable(client, target).is_some_and(|last| unsafe {
            client
                .CompareElements(first, &last)
                .is_ok_and(|v| v.as_bool())
        })
    });
    if job.cancel.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    let result = if matched {
        target.deliver(&text)
    } else {
        Err("无法确认原输入框")
    };
    if let Err(error) = result {
        job.tx
            .send(Event::Notice(format!("{error}，文字保留在试说区")))
            .map_err(|e| e.to_string())?;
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
    fn deliver(self, text: &str) -> Result<(), &'static str> {
        let events = unicode_events(text)?;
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
        // 一次提交完整的 UTF-16 按下与抬起事件，不模拟回车、Tab 或发送操作。
        let sent = unsafe { SendInput(&events, size_of::<INPUT>() as i32) };
        if sent as usize != events.len() {
            return Err("系统未接受全部文字");
        }
        Ok(())
    }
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
        if !s.global_key.get_untracked() {
            return;
        }
        s.output.set(Some(target));
        s.start(Page::Dictation, engine::Source::Live);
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
