//! Windows Caps Lock 低级键盘钩子。
//!
//! `RegisterHotKey` 和桌面快捷键服务都不能可靠接管锁定键。这里只接管原生版
//! 主听写快捷键使用到的独立 Caps Lock，未启用时把事件原样交给系统。

use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

const VK_CAPITAL: u32 = 0x14;
const MIN_HUMAN_PRESS_MS: u32 = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Toggle,
    Start,
    Stop,
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static HOLD: AtomicBool = AtomicBool::new(false);
static HELD: AtomicBool = AtomicBool::new(false);
static ACTIVE_HOLD: AtomicBool = AtomicBool::new(false);
static DOWN_TIME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static CHANNEL: OnceLock<UnboundedSender<Event>> = OnceLock::new();
static RECEIVER: OnceLock<Mutex<Option<UnboundedReceiver<Event>>>> = OnceLock::new();

fn is_human_press(down_time: u32, up_time: u32) -> bool {
    up_time.wrapping_sub(down_time) >= MIN_HUMAN_PRESS_MS
}

pub(crate) fn set_binding(enabled: bool, hold: bool) {
    HOLD.store(hold, Ordering::Release);
    if !enabled {
        HELD.store(false, Ordering::Release);
        ACTIVE_HOLD.store(false, Ordering::Release);
        DOWN_TIME.store(0, Ordering::Release);
    }
    ENABLED.store(enabled, Ordering::Release);
}

pub(crate) fn events() -> Option<UnboundedReceiver<Event>> {
    start();
    RECEIVER
        .get()
        .and_then(|receiver| receiver.lock().ok()?.take())
}

fn start() {
    if CHANNEL.get().is_some() {
        return;
    }
    let (tx, rx) = unbounded_channel();
    if CHANNEL.set(tx).is_err() {
        return;
    }
    let _ = RECEIVER.set(Mutex::new(Some(rx)));
    std::thread::Builder::new()
        .name("nsh-capslock-hook".into())
        .spawn(|| unsafe {
            let hook =
                match SetWindowsHookExW(WH_KEYBOARD_LL, Some(callback), HINSTANCE::default(), 0) {
                    Ok(hook) => hook,
                    Err(error) => {
                        crate::dlog!("[capslock] 安装键盘钩子失败: {error}");
                        return;
                    }
                };
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let _ = windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(hook);
        })
        .expect("无法启动 Caps Lock 键盘钩子");
}

unsafe extern "system" fn callback(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && ENABLED.load(Ordering::Acquire) && lparam.0 != 0 {
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if key.vkCode == VK_CAPITAL && (key.flags.0 & LLKHF_INJECTED.0) == 0 {
            let message = wparam.0 as u32;
            if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                if !HELD.swap(true, Ordering::AcqRel) {
                    let hold = HOLD.load(Ordering::Acquire);
                    ACTIVE_HOLD.store(hold, Ordering::Release);
                    DOWN_TIME.store(key.time, Ordering::Release);
                    if hold {
                        send(Event::Start);
                    }
                }
                return LRESULT(1);
            }
            if matches!(message, WM_KEYUP | WM_SYSKEYUP) {
                if HELD.swap(false, Ordering::AcqRel) {
                    let down_time = DOWN_TIME.swap(0, Ordering::AcqRel);
                    let human_press = is_human_press(down_time, key.time);
                    let hold = ACTIVE_HOLD.swap(false, Ordering::AcqRel);
                    send(if hold {
                        Event::Stop
                    } else if human_press {
                        Event::Toggle
                    } else {
                        return LRESULT(1);
                    });
                }
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn send(event: Event) {
    if let Some(sender) = CHANNEL.get() {
        let _ = sender.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_binding_releases_pending_caps_lock() {
        HELD.store(true, Ordering::Release);
        set_binding(false, false);
        assert!(!HELD.load(Ordering::Acquire));
        assert!(!ENABLED.load(Ordering::Acquire));
    }

    #[test]
    fn synthetic_caps_lock_taps_are_not_human_presses() {
        assert!(!is_human_press(1000, 1001));
        assert!(!is_human_press(1000, 1014));
        assert!(is_human_press(1000, 1015));
        assert!(is_human_press(u32::MAX - 2, 12));
    }
}
