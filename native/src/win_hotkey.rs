//! Windows 全局热键与快捷键录制低级钩子（`WH_KEYBOARD_LL` + `WH_MOUSE_LL`）。
//!
//! 与正式版 `src-tauri/src/hotkey.rs` 保持一致：
//! - 统一接管听写（主快捷键、备用快捷键、方案快捷键）、实时字幕与智能助手全局热键；
//! - 支持独立锁定键（`CapsLock` / `NumLock` / `ScrollLock`）、`CapsLock + 任意键` 组合修饰键、
//!   单侧右修饰键（右 `Alt` / `Ctrl` / `Shift` / `Win`）、鼠标中键与侧键、媒体/音量键及 `F13~F24`；
//! - 听写进行中按 `Esc` 吞掉按键并取消当前听写；
//! - 快捷键录制期间在本进程前台窗口内统一拦截锁定键、右 `Win`、鼠标中/侧键与特殊功能键，避免触发系统副作用。

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT,
    SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

pub(crate) use crate::windows_native::INTERNAL_EXTRA_INFO;

pub const MOD_CTRL: u8 = 1;
pub const MOD_SHIFT: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_WIN: u8 = 8;
pub const MOD_CAPSLOCK: u8 = 16;

pub const VK_MBUTTON: u16 = 0x04;
pub const VK_XBUTTON1: u16 = 0x05;
pub const VK_XBUTTON2: u16 = 0x06;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_APPS: u16 = 0x5D;
pub const VK_NUMLOCK: u16 = 0x90;
pub const VK_SCROLL: u16 = 0x91;
pub const VK_BROWSER_BACK: u16 = 0xA6;
pub const VK_BROWSER_FORWARD: u16 = 0xA7;
pub const VK_BROWSER_REFRESH: u16 = 0xA8;
pub const VK_BROWSER_STOP: u16 = 0xA9;
pub const VK_BROWSER_SEARCH: u16 = 0xAA;
pub const VK_BROWSER_FAVORITES: u16 = 0xAB;
pub const VK_BROWSER_HOME: u16 = 0xAC;
pub const VK_VOLUME_MUTE: u16 = 0xAD;
pub const VK_VOLUME_DOWN: u16 = 0xAE;
pub const VK_VOLUME_UP: u16 = 0xAF;
pub const VK_MEDIA_NEXT_TRACK: u16 = 0xB0;
pub const VK_MEDIA_PREV_TRACK: u16 = 0xB1;
pub const VK_MEDIA_STOP: u16 = 0xB2;
pub const VK_MEDIA_PLAY_PAUSE: u16 = 0xB3;
pub const VK_LAUNCH_MAIL: u16 = 0xB4;
pub const VK_LAUNCH_MEDIA_SELECT: u16 = 0xB5;
pub const VK_LAUNCH_APP1: u16 = 0xB6;
pub const VK_LAUNCH_APP2: u16 = 0xB7;
pub const VK_OEM_102: u16 = 0xE2;
/// 内部扩展虚拟键码：小键盘回车在 Win32 中与主回车共享 `VK_RETURN(0x0D)`，通过 `LLKHF_EXTENDED` 区分。
pub const VK_NUMPAD_ENTER: u16 = 0x10D;

pub const MAX_DICTATION_BINDINGS: usize = 13; // 1 主快捷键 + 4 备用快捷键 + 8 方案快捷键
pub const MAX_ASSISTANT_BINDINGS: usize = 3;
const MIN_HUMAN_PRESS_MS: u32 = 15;
const FORCE_LOCK_OFF_COOLDOWN: Duration = Duration::from_millis(150);
const VK_MASK: u16 = 0xE8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub vk: u16,
    pub mods: u8,
    pub profile_id: Option<String>,
    pub press_hold_mode: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssistantHotkeyBinding {
    pub slot: usize,
    pub vk: u16,
    pub mods: u8,
    pub press_hold_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    DictationToggle {
        profile_id: Option<String>,
        target: Option<crate::delivery::Target>,
    },
    DictationPressStart {
        profile_id: Option<String>,
        target: Option<crate::delivery::Target>,
    },
    DictationPressEnd,
    DictationCancel,
    SubtitleToggle,
    AssistantPress {
        slot: usize,
        press_hold: bool,
        target: Option<crate::delivery::Target>,
    },
    AssistantRelease { slot: usize },
    CaptureKey { vk: u16, down: bool, mods: u8 },
    CaptureLostFocus,
}

static TARGET_VKS: [AtomicU16; MAX_DICTATION_BINDINGS] =
    [const { AtomicU16::new(0) }; MAX_DICTATION_BINDINGS];
static TARGET_MODS: [AtomicU8; MAX_DICTATION_BINDINGS] =
    [const { AtomicU8::new(0) }; MAX_DICTATION_BINDINGS];
static TRIGGERED: [AtomicBool; MAX_DICTATION_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_DICTATION_BINDINGS];
static BINDING_PRESS_HOLD: [AtomicBool; MAX_DICTATION_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_DICTATION_BINDINGS];
static PRESS_HOLD_STARTED: [AtomicBool; MAX_DICTATION_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_DICTATION_BINDINGS];
static PRESS_HOLD_START_MS: AtomicU32 = AtomicU32::new(260);
static PRESS_STOPS_ACTIVE: [AtomicBool; MAX_DICTATION_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_DICTATION_BINDINGS];
static PRESS_SEQUENCE: [AtomicU32; MAX_DICTATION_BINDINGS] =
    [const { AtomicU32::new(0) }; MAX_DICTATION_BINDINGS];
static PRESS_DOWN_TIME: [AtomicU32; MAX_DICTATION_BINDINGS] =
    [const { AtomicU32::new(0) }; MAX_DICTATION_BINDINGS];

static HOOK_CLOCK_START: OnceLock<Instant> = OnceLock::new();
static HOTKEY_GENERATION: AtomicU32 = AtomicU32::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);
static HOOK_ERROR: OnceLock<RwLock<Option<String>>> = OnceLock::new();
static MOUSE_HOOK_ERROR: OnceLock<RwLock<Option<String>>> = OnceLock::new();

fn set_hook_error(slot: &OnceLock<RwLock<Option<String>>>, err: Option<String>) {
    if let Ok(mut guard) = slot.get_or_init(|| RwLock::new(None)).write() {
        *guard = err;
    }
}

fn get_hook_error(slot: &OnceLock<RwLock<Option<String>>>) -> Option<String> {
    slot.get()?.read().ok()?.clone()
}

pub fn check_binding(vk: u16, label: &str) -> Result<(), String> {
    if vk == 0 {
        return Err(format!("{label}无效"));
    }
    if is_mouse_button(vk) {
        if let Some(err) = get_hook_error(&MOUSE_HOOK_ERROR) {
            return Err(err);
        }
    } else if let Some(err) = get_hook_error(&HOOK_ERROR) {
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn set_hook_errors_for_test(kbd: Option<String>, mouse: Option<String>) {
    set_hook_error(&HOOK_ERROR, kbd);
    set_hook_error(&MOUSE_HOOK_ERROR, mouse);
}

static SUB_TARGET_VK: AtomicU16 = AtomicU16::new(0);
static SUB_TARGET_MODS: AtomicU8 = AtomicU8::new(0);
static SUB_TRIGGERED: AtomicBool = AtomicBool::new(false);
static SUB_SEQUENCE: AtomicU32 = AtomicU32::new(0);
static SUB_DOWN_TIME: AtomicU32 = AtomicU32::new(0);

static ASSISTANT_VKS: [AtomicU16; MAX_ASSISTANT_BINDINGS] =
    [const { AtomicU16::new(0) }; MAX_ASSISTANT_BINDINGS];
static ASSISTANT_MODS: [AtomicU8; MAX_ASSISTANT_BINDINGS] =
    [const { AtomicU8::new(0) }; MAX_ASSISTANT_BINDINGS];
static ASSISTANT_PRESS_HOLD: [AtomicBool; MAX_ASSISTANT_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_ASSISTANT_BINDINGS];
static ASSISTANT_TRIGGERED: [AtomicBool; MAX_ASSISTANT_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_ASSISTANT_BINDINGS];
static ASSISTANT_PRESS_HOLD_STARTED: [AtomicBool; MAX_ASSISTANT_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_ASSISTANT_BINDINGS];
static ASSISTANT_SEQUENCE: [AtomicU32; MAX_ASSISTANT_BINDINGS] =
    [const { AtomicU32::new(0) }; MAX_ASSISTANT_BINDINGS];
static ASSISTANT_DOWN_TIME: [AtomicU32; MAX_ASSISTANT_BINDINGS] =
    [const { AtomicU32::new(0) }; MAX_ASSISTANT_BINDINGS];

static CAPSLOCK_MOD_ACTIVE: AtomicBool = AtomicBool::new(false);
static CAPSLOCK_HELD: AtomicBool = AtomicBool::new(false);
static CAPSLOCK_CHORD_USED: AtomicBool = AtomicBool::new(false);
static CAPSLOCK_DOWN_TIME: AtomicU32 = AtomicU32::new(0);

static SWALLOWED_DOWN_KEYS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

static CAPTURING: AtomicBool = AtomicBool::new(false);
static CAPTURING_CAPS_HELD: AtomicBool = AtomicBool::new(false);
static CAPTURING_RWIN_HELD: AtomicBool = AtomicBool::new(false);

static DICTATION_ACTIVE: AtomicBool = AtomicBool::new(false);
static ESCAPE_TRIGGERED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct HotkeySignal {
    slot: u8,
    generation: u32,
    sequence: u32,
    target: Option<crate::delivery::Target>,
}

enum PressSignal {
    Start {
        hotkey: HotkeySignal,
        delay_ms: u32,
        mask_modifier: bool,
    },
    End {
        hotkey: HotkeySignal,
    },
}

enum AssistantSignal {
    Press {
        slot: u8,
        sequence: u32,
        delay_ms: u32,
        press_hold: bool,
        mask_modifier: bool,
        target: Option<crate::delivery::Target>,
    },
    Release {
        slot: u8,
    },
}

enum CaptureSignal {
    Key {
        vk: u16,
        down: bool,
        mods: u8,
        mask_modifier: bool,
    },
    LostFocus,
}

#[derive(Clone, Copy)]
enum LockKeyCommand {
    ForceOff(u16),
    Tap(u16),
    LogBlocked(&'static str, u16),
}

static BINDING_PROFILE_IDS: OnceLock<RwLock<Vec<Option<String>>>> = OnceLock::new();
static EVENT_TX: OnceLock<UnboundedSender<Event>> = OnceLock::new();
static EVENT_RX: OnceLock<Mutex<Option<UnboundedReceiver<Event>>>> = OnceLock::new();
static TOGGLE_TX: OnceLock<Mutex<Sender<(HotkeySignal, u32, bool)>>> = OnceLock::new();
static PRESS_TX: OnceLock<Mutex<Sender<PressSignal>>> = OnceLock::new();
static CANCEL_TX: OnceLock<Mutex<Sender<()>>> = OnceLock::new();
static SUB_TOGGLE_TX: OnceLock<Mutex<Sender<(u32, u32, bool)>>> = OnceLock::new();
static ASSISTANT_TX: OnceLock<Mutex<Sender<AssistantSignal>>> = OnceLock::new();
static CAPTURE_TX: OnceLock<Mutex<Sender<CaptureSignal>>> = OnceLock::new();
static LOCK_KEY_TX: OnceLock<Mutex<Sender<LockKeyCommand>>> = OnceLock::new();

fn hook_now_ms() -> u32 {
    let start = HOOK_CLOCK_START.get_or_init(Instant::now);
    start.elapsed().as_millis() as u32
}

fn emit_event(event: Event) {
    if let Some(tx) = EVENT_TX.get() {
        let _ = tx.send(event);
    }
}

pub fn events() -> Option<UnboundedReceiver<Event>> {
    init();
    EVENT_RX.get().and_then(|rx| rx.lock().ok()?.take())
}

pub fn init() {
    let _ = BINDING_PROFILE_IDS.get_or_init(|| RwLock::new(Vec::new()));
    let _ = HOOK_CLOCK_START.get_or_init(Instant::now);
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }

    let (ev_tx, ev_rx) = unbounded_channel();
    let _ = EVENT_TX.set(ev_tx);
    let _ = EVENT_RX.set(Mutex::new(Some(ev_rx)));

    let (tx, rx) = channel::<(HotkeySignal, u32, bool)>();
    let _ = TOGGLE_TX.set(Mutex::new(tx));
    std::thread::spawn(move || {
        while let Ok((signal, delay_ms, mask_modifier)) = rx.recv() {
            emit_toggle(signal, delay_ms, mask_modifier);
        }
    });

    let (press_tx, press_rx) = channel::<PressSignal>();
    let _ = PRESS_TX.set(Mutex::new(press_tx));
    std::thread::spawn(move || {
        while let Ok(signal) = press_rx.recv() {
            match signal {
                PressSignal::Start {
                    hotkey,
                    delay_ms,
                    mask_modifier,
                } => emit_press_start(hotkey, delay_ms, mask_modifier),
                PressSignal::End { hotkey } => emit_press_end(hotkey),
            }
        }
    });

    let (cancel_tx, cancel_rx) = channel::<()>();
    let _ = CANCEL_TX.set(Mutex::new(cancel_tx));
    std::thread::spawn(move || {
        while cancel_rx.recv().is_ok() {
            emit_event(Event::DictationCancel);
        }
    });

    let (sub_tx, sub_rx) = channel::<(u32, u32, bool)>();
    let _ = SUB_TOGGLE_TX.set(Mutex::new(sub_tx));
    std::thread::spawn(move || {
        while let Ok((sequence, delay_ms, mask_modifier)) = sub_rx.recv() {
            emit_subtitle_toggle(sequence, delay_ms, mask_modifier);
        }
    });

    let (assistant_tx, assistant_rx) = channel::<AssistantSignal>();
    let _ = ASSISTANT_TX.set(Mutex::new(assistant_tx));
    std::thread::spawn(move || {
        while let Ok(signal) = assistant_rx.recv() {
            match signal {
                AssistantSignal::Press {
                    slot,
                    sequence,
                    delay_ms,
                    press_hold,
                    mask_modifier,
                    target,
                } => emit_assistant_press(slot, sequence, delay_ms, press_hold, mask_modifier, target),
                AssistantSignal::Release { slot } => {
                    emit_event(Event::AssistantRelease {
                        slot: slot as usize,
                    });
                }
            }
        }
    });

    let (capture_tx, capture_rx) = channel::<CaptureSignal>();
    let _ = CAPTURE_TX.set(Mutex::new(capture_tx));
    std::thread::spawn(move || {
        while let Ok(sig) = capture_rx.recv() {
            match sig {
                CaptureSignal::Key {
                    vk,
                    down,
                    mods,
                    mask_modifier,
                } => {
                    if mask_modifier {
                        mask_modifier_release();
                    }
                    emit_event(Event::CaptureKey { vk, down, mods });
                }
                CaptureSignal::LostFocus => emit_event(Event::CaptureLostFocus),
            }
        }
    });

    let (lock_tx, lock_rx) = channel::<LockKeyCommand>();
    let _ = LOCK_KEY_TX.set(Mutex::new(lock_tx));
    std::thread::spawn(move || {
        let mut last_force_off: Option<(u16, Instant)> = None;
        while let Ok(command) = lock_rx.recv() {
            match command {
                LockKeyCommand::ForceOff(vk) => {
                    let cooled_down = last_force_off.is_none_or(|(last_vk, at)| {
                        last_vk != vk || at.elapsed() >= FORCE_LOCK_OFF_COOLDOWN
                    });
                    if cooled_down && force_lock_off(vk) {
                        last_force_off = Some((vk, Instant::now()));
                    }
                }
                LockKeyCommand::Tap(vk) => unsafe { tap_key(vk) },
                LockKeyCommand::LogBlocked(reason, vk) => {
                    crate::dlog!("[win_hotkey] 已拦截锁定键 ({reason}, vk={vk:#04x})");
                }
            }
        }
    });

    std::thread::Builder::new()
        .name("nsh-win-hotkey".into())
        .spawn(|| unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            let hook = match SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(keyboard_hook_proc),
                HINSTANCE::default(),
                0,
            ) {
                Ok(h) => {
                    set_hook_error(&HOOK_ERROR, None);
                    h
                }
                Err(error) => {
                    HOOK_INSTALLED.store(false, Ordering::SeqCst);
                    set_hook_error(&HOOK_ERROR, Some(format!("安装系统键盘钩子失败：{error}")));
                    crate::dlog!("[win_hotkey] 安装键盘钩子失败: {error}");
                    return;
                }
            };
            let mouse_hook = match SetWindowsHookExW(
                WH_MOUSE_LL,
                Some(mouse_hook_proc),
                HINSTANCE::default(),
                0,
            ) {
                Ok(h) => {
                    set_hook_error(&MOUSE_HOOK_ERROR, None);
                    Some(h)
                }
                Err(error) => {
                    set_hook_error(
                        &MOUSE_HOOK_ERROR,
                        Some(format!("安装系统鼠标钩子失败：{error}")),
                    );
                    crate::dlog!("[win_hotkey] 安装鼠标钩子失败: {error}");
                    None
                }
            };
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if let Some(mh) = mouse_hook {
                let _ = windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(mh);
            }
            let _ = windows::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(hook);
        })
        .expect("无法启动 Windows 低级热键线程");
}

fn signal_toggle(signal: HotkeySignal, delay_ms: u32, mask_modifier: bool) {
    if let Some(lock) = TOGGLE_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send((signal, delay_ms, mask_modifier));
    }
}

fn signal_press_start(hotkey: HotkeySignal, delay_ms: u32, mask_modifier: bool) {
    if let Some(lock) = PRESS_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send(PressSignal::Start {
            hotkey,
            delay_ms,
            mask_modifier,
        });
    }
}

fn signal_press_end(hotkey: HotkeySignal) {
    if let Some(lock) = PRESS_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send(PressSignal::End { hotkey });
    }
}

fn signal_cancel() {
    if let Some(lock) = CANCEL_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send(());
    }
}

fn signal_subtitle_toggle(sequence: u32, delay_ms: u32, mask_modifier: bool) {
    if let Some(lock) = SUB_TOGGLE_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send((sequence, delay_ms, mask_modifier));
    }
}

fn signal_assistant_press(
    slot: usize,
    sequence: u32,
    delay_ms: u32,
    press_hold: bool,
    mask_modifier: bool,
    target: Option<crate::delivery::Target>,
) {
    if let Some(lock) = ASSISTANT_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send(AssistantSignal::Press {
            slot: slot as u8,
            sequence,
            delay_ms,
            press_hold,
            mask_modifier,
            target,
        });
    }
}

fn signal_assistant_release(slot: usize) {
    if let Some(lock) = ASSISTANT_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send(AssistantSignal::Release { slot: slot as u8 });
    }
}

fn signal_capture_key(vk: u16, down: bool, mods: u8, mask_modifier: bool) {
    if let Some(lock) = CAPTURE_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send(CaptureSignal::Key {
            vk,
            down,
            mods,
            mask_modifier,
        });
    }
}

fn signal_capture_lost_focus() {
    if let Some(lock) = CAPTURE_TX.get()
        && let Ok(tx) = lock.lock()
    {
        let _ = tx.send(CaptureSignal::LostFocus);
    }
}

fn signal_lock_key(command: LockKeyCommand) {
    if let Some(lock) = LOCK_KEY_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(command);
        }
    } else if let LockKeyCommand::ForceOff(vk) = command {
        #[cfg(not(test))]
        {
            force_lock_off(vk);
        }
        #[cfg(test)]
        {
            let _ = vk;
        }
    }
}

pub fn set_dictation_active(active: bool) {
    DICTATION_ACTIVE.store(active, Ordering::SeqCst);
    if !active {
        ESCAPE_TRIGGERED.store(false, Ordering::SeqCst);
    }
}

pub fn set_capturing(active: bool) {
    CAPTURING.store(active, Ordering::SeqCst);
    CAPSLOCK_HELD.store(false, Ordering::SeqCst);
    CAPSLOCK_CHORD_USED.store(false, Ordering::SeqCst);
    if !active {
        CAPTURING_CAPS_HELD.store(false, Ordering::SeqCst);
        CAPTURING_RWIN_HELD.store(false, Ordering::SeqCst);
    }
}

pub fn set_hotkeys(bindings: &[HotkeyBinding]) -> Result<(), String> {
    let _ = BINDING_PROFILE_IDS.get_or_init(|| RwLock::new(Vec::new()));
    if bindings.len() > MAX_DICTATION_BINDINGS {
        return Err(format!("语音输入快捷键不能超过 {MAX_DICTATION_BINDINGS} 个"));
    }
    for binding in bindings {
        check_binding(binding.vk, "语音输入快捷键")?;
    }
    let _generation = HOTKEY_GENERATION
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1);
    for slot in 0..MAX_DICTATION_BINDINGS {
        TARGET_VKS[slot].store(0, Ordering::SeqCst);
        TARGET_MODS[slot].store(0, Ordering::SeqCst);
        BINDING_PRESS_HOLD[slot].store(false, Ordering::SeqCst);
        TRIGGERED[slot].store(false, Ordering::SeqCst);
        PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
        PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
        PRESS_STOPS_ACTIVE[slot].store(false, Ordering::SeqCst);
    }
    if let Some(ids) = BINDING_PROFILE_IDS.get() {
        *ids.write().map_err(|_| "快捷键方案锁失败".to_string())? = bindings
            .iter()
            .map(|binding| binding.profile_id.clone())
            .collect();
    }
    for (slot, binding) in bindings.iter().enumerate() {
        TARGET_MODS[slot].store(binding.mods, Ordering::SeqCst);
        BINDING_PRESS_HOLD[slot].store(binding.press_hold_mode, Ordering::SeqCst);
        TARGET_VKS[slot].store(binding.vk, Ordering::SeqCst);
        if is_lock_key(binding.vk) && !binding.press_hold_mode {
            signal_lock_key(LockKeyCommand::ForceOff(binding.vk));
        }
    }
    refresh_capslock_mod_active();
    Ok(())
}

pub fn set_subtitle_hotkey(vk: u16, mods: u8) -> Result<(), String> {
    if let Err(err) = check_binding(vk, "实时字幕快捷键") {
        clear_subtitle_hotkey();
        return Err(err);
    }
    SUB_TARGET_VK.store(0, Ordering::SeqCst);
    SUB_TARGET_MODS.store(mods, Ordering::SeqCst);
    SUB_TRIGGERED.store(false, Ordering::SeqCst);
    SUB_SEQUENCE.fetch_add(1, Ordering::SeqCst);
    SUB_TARGET_VK.store(vk, Ordering::SeqCst);
    if is_lock_key(vk) {
        signal_lock_key(LockKeyCommand::ForceOff(vk));
    }
    refresh_capslock_mod_active();
    Ok(())
}

pub fn clear_subtitle_hotkey() {
    SUB_TARGET_VK.store(0, Ordering::SeqCst);
    SUB_TARGET_MODS.store(0, Ordering::SeqCst);
    SUB_TRIGGERED.store(false, Ordering::SeqCst);
    SUB_SEQUENCE.fetch_add(1, Ordering::SeqCst);
    refresh_capslock_mod_active();
}

pub fn set_assistant_hotkeys(bindings: &[AssistantHotkeyBinding]) -> Result<(), String> {
    for binding in bindings {
        if binding.slot >= MAX_ASSISTANT_BINDINGS {
            return Err(format!(
                "智能助手快捷键槽位超出上限（最多 {MAX_ASSISTANT_BINDINGS} 个）"
            ));
        }
        check_binding(binding.vk, "智能助手快捷键")?;
    }
    for slot in 0..MAX_ASSISTANT_BINDINGS {
        ASSISTANT_VKS[slot].store(0, Ordering::SeqCst);
        ASSISTANT_MODS[slot].store(0, Ordering::SeqCst);
        ASSISTANT_PRESS_HOLD[slot].store(false, Ordering::SeqCst);
        ASSISTANT_TRIGGERED[slot].store(false, Ordering::SeqCst);
        ASSISTANT_PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
        ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
    }
    for binding in bindings {
        let slot = binding.slot;
        ASSISTANT_MODS[slot].store(binding.mods, Ordering::SeqCst);
        ASSISTANT_PRESS_HOLD[slot].store(binding.press_hold_mode, Ordering::SeqCst);
        ASSISTANT_VKS[slot].store(binding.vk, Ordering::SeqCst);
        if is_lock_key(binding.vk) && !binding.press_hold_mode {
            signal_lock_key(LockKeyCommand::ForceOff(binding.vk));
        }
    }
    refresh_capslock_mod_active();
    Ok(())
}

fn refresh_capslock_mod_active() {
    let active = (0..MAX_DICTATION_BINDINGS).any(|slot| {
        TARGET_VKS[slot].load(Ordering::SeqCst) != 0
            && (TARGET_MODS[slot].load(Ordering::SeqCst) & MOD_CAPSLOCK) != 0
    }) || (SUB_TARGET_VK.load(Ordering::SeqCst) != 0
        && (SUB_TARGET_MODS.load(Ordering::SeqCst) & MOD_CAPSLOCK) != 0)
        || (0..MAX_ASSISTANT_BINDINGS).any(|slot| {
            ASSISTANT_VKS[slot].load(Ordering::SeqCst) != 0
                && (ASSISTANT_MODS[slot].load(Ordering::SeqCst) & MOD_CAPSLOCK) != 0
        });
    CAPSLOCK_MOD_ACTIVE.store(active, Ordering::SeqCst);
    if active {
        signal_lock_key(LockKeyCommand::ForceOff(VK_CAPITAL));
    } else {
        CAPSLOCK_HELD.store(false, Ordering::SeqCst);
        CAPSLOCK_CHORD_USED.store(false, Ordering::SeqCst);
    }
}

fn is_press_hold_vk_triggered(vk: u16) -> bool {
    (0..MAX_DICTATION_BINDINGS).any(|slot| {
        TARGET_VKS[slot].load(Ordering::SeqCst) == vk
            && BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
            && TRIGGERED[slot].load(Ordering::SeqCst)
    }) || (0..MAX_ASSISTANT_BINDINGS).any(|slot| {
        ASSISTANT_VKS[slot].load(Ordering::SeqCst) == vk
            && ASSISTANT_PRESS_HOLD[slot].load(Ordering::SeqCst)
            && ASSISTANT_TRIGGERED[slot].load(Ordering::SeqCst)
    })
}

fn set_swallowed_key(vk: u16) {
    if vk < 512 {
        let word = (vk / 64) as usize;
        let bit = 1u64 << (vk % 64);
        SWALLOWED_DOWN_KEYS[word].fetch_or(bit, Ordering::SeqCst);
    }
}

fn clear_swallowed_key(vk: u16) -> bool {
    if vk < 512 {
        let word = (vk / 64) as usize;
        let bit = 1u64 << (vk % 64);
        (SWALLOWED_DOWN_KEYS[word].fetch_and(!bit, Ordering::SeqCst) & bit) != 0
    } else {
        false
    }
}

fn is_lock_key(vk: u16) -> bool {
    vk == VK_CAPITAL || vk == VK_NUMLOCK || vk == VK_SCROLL
}

fn is_mouse_button(vk: u16) -> bool {
    matches!(vk, VK_MBUTTON | VK_XBUTTON1 | VK_XBUTTON2)
}

fn is_media_key(vk: u16) -> bool {
    matches!(
        vk,
        VK_MEDIA_NEXT_TRACK | VK_MEDIA_PREV_TRACK | VK_MEDIA_STOP | VK_MEDIA_PLAY_PAUSE
    )
}

fn is_volume_key(vk: u16) -> bool {
    matches!(vk, VK_VOLUME_MUTE | VK_VOLUME_DOWN | VK_VOLUME_UP)
}

fn is_browser_or_launch_key(vk: u16) -> bool {
    matches!(
        vk,
        VK_BROWSER_BACK..=VK_BROWSER_HOME | VK_LAUNCH_MAIL..=VK_LAUNCH_APP2
    )
}

fn is_extended_function_key(vk: u16) -> bool {
    (0x7C..=0x87).contains(&vk)
}

fn is_instant_trigger_key(vk: u16) -> bool {
    is_mouse_button(vk)
        || is_media_key(vk)
        || is_volume_key(vk)
        || is_browser_or_launch_key(vk)
        || is_extended_function_key(vk)
}

fn is_modifier_vk(vk: u16) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5
    )
}

fn normalize_hook_vk(raw_vk: u16, flags: u32) -> u16 {
    if raw_vk == 0x0D && (flags & LLKHF_EXTENDED.0) != 0 {
        VK_NUMPAD_ENTER
    } else {
        raw_vk
    }
}

fn toggle_trigger_delay_ms(vk: u16, is_injected: bool) -> u32 {
    if is_instant_trigger_key(vk) || is_injected {
        0
    } else {
        MIN_HUMAN_PRESS_MS
    }
}

fn is_synthetic_tap(down_time: u32, up_time: u32) -> bool {
    up_time.wrapping_sub(down_time) < MIN_HUMAN_PRESS_MS
}

fn is_rejected_synthetic_tap(vk: u16, is_injected: bool, down_time: u32, up_time: u32) -> bool {
    !is_instant_trigger_key(vk) && !is_injected && is_synthetic_tap(down_time, up_time)
}

fn has_suppressed_lock_binding(vk: u16) -> bool {
    if !is_lock_key(vk) {
        return false;
    }
    if CAPTURING.load(Ordering::SeqCst) || SUB_TARGET_VK.load(Ordering::SeqCst) == vk {
        return true;
    }
    if vk == VK_CAPITAL && CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst) {
        return true;
    }
    if (0..MAX_DICTATION_BINDINGS).any(|slot| {
        TARGET_VKS[slot].load(Ordering::SeqCst) == vk
            && !BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
    }) {
        return true;
    }
    (0..MAX_ASSISTANT_BINDINGS).any(|slot| {
        ASSISTANT_VKS[slot].load(Ordering::SeqCst) == vk
            && !ASSISTANT_PRESS_HOLD[slot].load(Ordering::SeqCst)
    })
}

fn lock_is_on(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) & 0x0001) != 0 }
}

unsafe fn tap_key(vk: u16) {
    let mk = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INTERNAL_EXTRA_INFO,
            },
        },
    };
    let inputs = [mk(KEYBD_EVENT_FLAGS(0)), mk(KEYEVENTF_KEYUP)];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

fn mask_modifier_release() {
    unsafe { tap_key(VK_MASK) };
}

fn force_lock_off(vk: u16) -> bool {
    if lock_is_on(vk) {
        unsafe { tap_key(vk) };
        return true;
    }
    false
}

fn key_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn modifier_held() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|vk| key_down(vk.0))
}

fn needs_modifier_mask(mods: u8) -> bool {
    (mods & (MOD_ALT | MOD_WIN)) != 0
}

fn needs_modifier_mask_for_vk(mods: u8, vk: u16) -> bool {
    needs_modifier_mask(mods) || vk == VK_RMENU.0 || vk == VK_RWIN.0
}

fn current_capture_mods(vk: u16) -> u8 {
    let mut mods = 0;
    let ctrl = if vk == VK_RCONTROL.0 || vk == VK_LCONTROL.0 {
        if vk == VK_RCONTROL.0 {
            key_down(VK_LCONTROL.0)
        } else {
            key_down(VK_RCONTROL.0)
        }
    } else {
        key_down(VK_CONTROL.0)
    };
    let shift = if vk == VK_RSHIFT.0 || vk == VK_LSHIFT.0 {
        if vk == VK_RSHIFT.0 {
            key_down(VK_LSHIFT.0)
        } else {
            key_down(VK_RSHIFT.0)
        }
    } else {
        key_down(VK_SHIFT.0)
    };
    let alt = if vk == VK_RMENU.0 || vk == VK_LMENU.0 {
        if vk == VK_RMENU.0 {
            key_down(VK_LMENU.0)
        } else {
            key_down(VK_RMENU.0)
        }
    } else {
        key_down(VK_MENU.0)
    };
    let win = if vk == VK_RWIN.0 || vk == VK_LWIN.0 {
        if vk == VK_RWIN.0 {
            key_down(VK_LWIN.0)
        } else {
            key_down(VK_RWIN.0) || CAPTURING_RWIN_HELD.load(Ordering::SeqCst)
        }
    } else {
        key_down(VK_LWIN.0) || key_down(VK_RWIN.0) || CAPTURING_RWIN_HELD.load(Ordering::SeqCst)
    };
    if ctrl {
        mods |= MOD_CTRL;
    }
    if shift {
        mods |= MOD_SHIFT;
    }
    if alt {
        mods |= MOD_ALT;
    }
    if win {
        mods |= MOD_WIN;
    }
    if vk != VK_CAPITAL && CAPTURING_CAPS_HELD.load(Ordering::SeqCst) {
        mods |= MOD_CAPSLOCK;
    }
    mods
}

fn modifiers_match_for_vk(mods: u8, vk: u16) -> bool {
    let ctrl = if vk == VK_RCONTROL.0 {
        key_down(VK_LCONTROL.0)
    } else {
        key_down(VK_CONTROL.0)
    };
    let shift = if vk == VK_RSHIFT.0 {
        key_down(VK_LSHIFT.0)
    } else {
        key_down(VK_SHIFT.0)
    };
    let alt = if vk == VK_RMENU.0 {
        key_down(VK_LMENU.0)
    } else {
        key_down(VK_MENU.0)
    };
    let win = if vk == VK_RWIN.0 {
        key_down(VK_LWIN.0)
    } else {
        key_down(VK_LWIN.0) || key_down(VK_RWIN.0)
    };
    let caps_lock = if vk == VK_CAPITAL {
        false
    } else {
        CAPSLOCK_HELD.load(Ordering::SeqCst)
    };
    ((mods & MOD_CTRL != 0) == ctrl)
        && ((mods & MOD_SHIFT != 0) == shift)
        && ((mods & MOD_ALT != 0) == alt)
        && ((mods & MOD_WIN != 0) == win)
        && ((mods & MOD_CAPSLOCK != 0) == caps_lock)
}

fn profile_for_signal(signal: HotkeySignal) -> Option<Option<String>> {
    if HOTKEY_GENERATION.load(Ordering::SeqCst) != signal.generation {
        return None;
    }
    BINDING_PROFILE_IDS
        .get()?
        .read()
        .ok()?
        .get(signal.slot as usize)
        .cloned()
}

fn press_still_current(signal: HotkeySignal) -> bool {
    let slot = signal.slot as usize;
    slot < MAX_DICTATION_BINDINGS
        && HOTKEY_GENERATION.load(Ordering::SeqCst) == signal.generation
        && PRESS_SEQUENCE[slot].load(Ordering::SeqCst) == signal.sequence
}

fn emit_toggle(signal: HotkeySignal, delay_ms: u32, mask_modifier: bool) {
    if delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(u64::from(delay_ms)));
    }
    if !press_still_current(signal) {
        return;
    }
    if mask_modifier {
        mask_modifier_release();
    }
    if let Some(profile_id) = profile_for_signal(signal) {
        emit_event(Event::DictationToggle {
            profile_id,
            target: signal.target,
        });
    }
}

fn press_hold_delay_ms(vk: u16, mods: u8, has_paired_toggle: bool) -> u32 {
    if has_paired_toggle || (is_lock_key(vk) && mods == 0) {
        PRESS_HOLD_START_MS.load(Ordering::SeqCst)
    } else {
        MIN_HUMAN_PRESS_MS
    }
}

fn emit_press_start(signal: HotkeySignal, delay_ms: u32, mask_modifier: bool) {
    if delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(u64::from(delay_ms)));
    }
    let slot = signal.slot as usize;
    if !press_still_current(signal) || !TRIGGERED[slot].load(Ordering::SeqCst) {
        return;
    }
    PRESS_HOLD_STARTED[slot].store(true, Ordering::SeqCst);
    if mask_modifier {
        mask_modifier_release();
    }
    if let Some(profile_id) = profile_for_signal(signal) {
        emit_event(Event::DictationPressStart {
            profile_id,
            target: signal.target,
        });
    }
}

fn emit_press_end(signal: HotkeySignal) {
    if HOTKEY_GENERATION.load(Ordering::SeqCst) == signal.generation {
        emit_event(Event::DictationPressEnd);
    }
}

fn emit_subtitle_toggle(sequence: u32, delay_ms: u32, mask_modifier: bool) {
    if delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(u64::from(delay_ms)));
    }
    if SUB_SEQUENCE.load(Ordering::SeqCst) != sequence {
        return;
    }
    if mask_modifier {
        mask_modifier_release();
    }
    emit_event(Event::SubtitleToggle);
}

fn emit_assistant_press(
    slot: u8,
    sequence: u32,
    delay_ms: u32,
    press_hold: bool,
    mask_modifier: bool,
    target: Option<crate::delivery::Target>,
) {
    if delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(u64::from(delay_ms)));
    }
    let idx = slot as usize;
    if idx >= MAX_ASSISTANT_BINDINGS || ASSISTANT_SEQUENCE[idx].load(Ordering::SeqCst) != sequence {
        return;
    }
    if press_hold {
        if !ASSISTANT_TRIGGERED[idx].load(Ordering::SeqCst) {
            return;
        }
        ASSISTANT_PRESS_HOLD_STARTED[idx].store(true, Ordering::SeqCst);
    }
    if mask_modifier {
        mask_modifier_release();
    }
    emit_event(Event::AssistantPress {
        slot: idx,
        press_hold,
        target,
    });
}

fn mark_capslock_chord_used() {
    CAPSLOCK_CHORD_USED.store(true, Ordering::SeqCst);
    for slot in 0..MAX_DICTATION_BINDINGS {
        if TARGET_VKS[slot].load(Ordering::SeqCst) == VK_CAPITAL
            && !PRESS_HOLD_STARTED[slot].load(Ordering::SeqCst)
            && TRIGGERED[slot].swap(false, Ordering::SeqCst)
        {
            PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
            PRESS_STOPS_ACTIVE[slot].store(false, Ordering::SeqCst);
        }
    }
    if SUB_TARGET_VK.load(Ordering::SeqCst) == VK_CAPITAL
        && SUB_TRIGGERED.swap(false, Ordering::SeqCst)
    {
        SUB_SEQUENCE.fetch_add(1, Ordering::SeqCst);
    }
    for slot in 0..MAX_ASSISTANT_BINDINGS {
        if ASSISTANT_VKS[slot].load(Ordering::SeqCst) == VK_CAPITAL
            && !ASSISTANT_PRESS_HOLD_STARTED[slot].load(Ordering::SeqCst)
            && ASSISTANT_TRIGGERED[slot].swap(false, Ordering::SeqCst)
        {
            ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn release_active_capslock_press_hold(generation: u32, now_ms: u32) {
    for slot in 0..MAX_DICTATION_BINDINGS {
        if TARGET_VKS[slot].load(Ordering::SeqCst) == 0
            || (TARGET_MODS[slot].load(Ordering::SeqCst) & MOD_CAPSLOCK) == 0
            || !BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
            || !TRIGGERED[slot].swap(false, Ordering::SeqCst)
        {
            continue;
        }
        let target_vk = TARGET_VKS[slot].load(Ordering::SeqCst);
        let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
        let paired_toggle = (0..MAX_DICTATION_BINDINGS).find(|candidate| {
            TARGET_VKS[*candidate].load(Ordering::SeqCst) == target_vk
                && TARGET_MODS[*candidate].load(Ordering::SeqCst) == mods
                && !BINDING_PRESS_HOLD[*candidate].load(Ordering::SeqCst)
                && TRIGGERED[*candidate].swap(false, Ordering::SeqCst)
        });
        let stops_active = PRESS_STOPS_ACTIVE[slot].swap(false, Ordering::SeqCst);
        if is_synthetic_tap(PRESS_DOWN_TIME[slot].load(Ordering::SeqCst), now_ms) {
            PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
            PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
            continue;
        }
        let press_hold_started = PRESS_HOLD_STARTED[slot].swap(false, Ordering::SeqCst);
        if stops_active || press_hold_started {
            signal_press_end(HotkeySignal {
                slot: slot as u8,
                generation,
                sequence: PRESS_SEQUENCE[slot].load(Ordering::SeqCst),
                target: None,
            });
        } else if let Some(toggle_slot) = paired_toggle {
            let sequence = PRESS_SEQUENCE[toggle_slot]
                .fetch_add(1, Ordering::SeqCst)
                .wrapping_add(1);
            signal_toggle(
                HotkeySignal {
                    slot: toggle_slot as u8,
                    generation,
                    sequence,
                    target: None,
                },
                0,
                needs_modifier_mask_for_vk(mods, target_vk),
            );
        } else {
            PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
        }
    }
    for slot in 0..MAX_ASSISTANT_BINDINGS {
        if ASSISTANT_VKS[slot].load(Ordering::SeqCst) == 0
            || (ASSISTANT_MODS[slot].load(Ordering::SeqCst) & MOD_CAPSLOCK) == 0
            || !ASSISTANT_PRESS_HOLD[slot].load(Ordering::SeqCst)
            || !ASSISTANT_TRIGGERED[slot].swap(false, Ordering::SeqCst)
        {
            continue;
        }
        if ASSISTANT_PRESS_HOLD_STARTED[slot].swap(false, Ordering::SeqCst) {
            signal_assistant_release(slot);
        } else {
            ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn handle_capslock_modifier_key(is_down: bool, is_up: bool, now_ms: u32, generation: u32) {
    if is_down {
        if CAPSLOCK_HELD.swap(true, Ordering::SeqCst) {
            return;
        }
        CAPSLOCK_CHORD_USED.store(false, Ordering::SeqCst);
        CAPSLOCK_DOWN_TIME.store(now_ms, Ordering::SeqCst);

        let mut matching_toggle = None;
        let mut matching_press_hold = None;
        for slot in 0..MAX_DICTATION_BINDINGS {
            if TARGET_VKS[slot].load(Ordering::SeqCst) != VK_CAPITAL {
                continue;
            }
            let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
            if modifiers_match_for_vk(mods, VK_CAPITAL) {
                if BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst) {
                    matching_press_hold = Some(slot);
                } else {
                    matching_toggle = Some(slot);
                }
            }
        }
        if let Some(slot) = matching_press_hold {
            if let Some(toggle_slot) = matching_toggle {
                TRIGGERED[toggle_slot].store(true, Ordering::SeqCst);
            }
            if !TRIGGERED[slot].swap(true, Ordering::SeqCst) {
                let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
                PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
                PRESS_DOWN_TIME[slot].store(now_ms, Ordering::SeqCst);
                let sequence = PRESS_SEQUENCE[slot]
                    .fetch_add(1, Ordering::SeqCst)
                    .wrapping_add(1);
                let stops_active = DICTATION_ACTIVE.load(Ordering::SeqCst);
                PRESS_STOPS_ACTIVE[slot].store(stops_active, Ordering::SeqCst);
                if !stops_active {
                    signal_press_start(
                        HotkeySignal {
                            slot: slot as u8,
                            generation,
                            sequence,
                            target: None,
                        },
                        PRESS_HOLD_START_MS.load(Ordering::SeqCst),
                        needs_modifier_mask(mods),
                    );
                }
            }
        } else if let Some(slot) = matching_toggle {
            TRIGGERED[slot].store(true, Ordering::SeqCst);
            PRESS_DOWN_TIME[slot].store(now_ms, Ordering::SeqCst);
        }

        if SUB_TARGET_VK.load(Ordering::SeqCst) == VK_CAPITAL
            && modifiers_match_for_vk(SUB_TARGET_MODS.load(Ordering::SeqCst), VK_CAPITAL)
        {
            SUB_TRIGGERED.store(true, Ordering::SeqCst);
            SUB_DOWN_TIME.store(now_ms, Ordering::SeqCst);
        }

        for slot in 0..MAX_ASSISTANT_BINDINGS {
            if ASSISTANT_VKS[slot].load(Ordering::SeqCst) != VK_CAPITAL {
                continue;
            }
            let mods = ASSISTANT_MODS[slot].load(Ordering::SeqCst);
            if !modifiers_match_for_vk(mods, VK_CAPITAL) {
                continue;
            }
            if !ASSISTANT_TRIGGERED[slot].swap(true, Ordering::SeqCst) {
                ASSISTANT_DOWN_TIME[slot].store(now_ms, Ordering::SeqCst);
                if ASSISTANT_PRESS_HOLD[slot].load(Ordering::SeqCst) {
                    ASSISTANT_PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
                    let sequence = ASSISTANT_SEQUENCE[slot]
                        .fetch_add(1, Ordering::SeqCst)
                        .wrapping_add(1);
                    signal_assistant_press(
                        slot,
                        sequence,
                        PRESS_HOLD_START_MS.load(Ordering::SeqCst),
                        true,
                        needs_modifier_mask(mods),
                        None,
                    );
                }
            }
        }
        return;
    }

    if !is_up {
        return;
    }

    let was_held = CAPSLOCK_HELD.swap(false, Ordering::SeqCst);
    let chord_used = CAPSLOCK_CHORD_USED.swap(false, Ordering::SeqCst);
    release_active_capslock_press_hold(generation, now_ms);

    if chord_used {
        mark_capslock_chord_used();
        CAPSLOCK_CHORD_USED.store(false, Ordering::SeqCst);
        for slot in 0..MAX_DICTATION_BINDINGS {
            if TARGET_VKS[slot].load(Ordering::SeqCst) == VK_CAPITAL
                && BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
                && TRIGGERED[slot].swap(false, Ordering::SeqCst)
            {
                let stops_active = PRESS_STOPS_ACTIVE[slot].swap(false, Ordering::SeqCst);
                let started = PRESS_HOLD_STARTED[slot].swap(false, Ordering::SeqCst);
                if stops_active || started {
                    signal_press_end(HotkeySignal {
                        slot: slot as u8,
                        generation,
                        sequence: PRESS_SEQUENCE[slot].load(Ordering::SeqCst),
                        target: None,
                    });
                } else {
                    PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        for slot in 0..MAX_ASSISTANT_BINDINGS {
            if ASSISTANT_VKS[slot].load(Ordering::SeqCst) == VK_CAPITAL
                && ASSISTANT_PRESS_HOLD[slot].load(Ordering::SeqCst)
                && ASSISTANT_TRIGGERED[slot].swap(false, Ordering::SeqCst)
            {
                if ASSISTANT_PRESS_HOLD_STARTED[slot].swap(false, Ordering::SeqCst) {
                    signal_assistant_release(slot);
                } else {
                    ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        signal_lock_key(LockKeyCommand::ForceOff(VK_CAPITAL));
        return;
    }

    let mut handled_standalone = false;
    let mut tapped_system_caps = false;
    let mut saw_synthetic = false;
    let mut handled_toggle_slots = [false; MAX_DICTATION_BINDINGS];

    for slot in 0..MAX_DICTATION_BINDINGS {
        if TARGET_VKS[slot].load(Ordering::SeqCst) != VK_CAPITAL
            || !BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
            || !TRIGGERED[slot].swap(false, Ordering::SeqCst)
        {
            continue;
        }
        handled_standalone = true;
        let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
        let paired_toggle = (0..MAX_DICTATION_BINDINGS).find(|candidate| {
            TARGET_VKS[*candidate].load(Ordering::SeqCst) == VK_CAPITAL
                && TARGET_MODS[*candidate].load(Ordering::SeqCst) == mods
                && !BINDING_PRESS_HOLD[*candidate].load(Ordering::SeqCst)
                && TRIGGERED[*candidate].swap(false, Ordering::SeqCst)
        });
        if let Some(toggle_slot) = paired_toggle {
            handled_toggle_slots[toggle_slot] = true;
        }
        let stops_active = PRESS_STOPS_ACTIVE[slot].swap(false, Ordering::SeqCst);
        if is_synthetic_tap(PRESS_DOWN_TIME[slot].load(Ordering::SeqCst), now_ms) {
            PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
            PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
            saw_synthetic = true;
            continue;
        }
        let press_hold_started = PRESS_HOLD_STARTED[slot].swap(false, Ordering::SeqCst);
        if stops_active || press_hold_started {
            signal_press_end(HotkeySignal {
                slot: slot as u8,
                generation,
                sequence: PRESS_SEQUENCE[slot].load(Ordering::SeqCst),
                target: None,
            });
        } else if let Some(toggle_slot) = paired_toggle {
            let sequence = PRESS_SEQUENCE[toggle_slot]
                .fetch_add(1, Ordering::SeqCst)
                .wrapping_add(1);
            signal_toggle(
                HotkeySignal {
                    slot: toggle_slot as u8,
                    generation,
                    sequence,
                    target: None,
                },
                0,
                needs_modifier_mask(mods),
            );
        } else {
            PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
            if mods == 0 {
                signal_lock_key(LockKeyCommand::Tap(VK_CAPITAL));
                tapped_system_caps = true;
            }
        }
    }

    for slot in 0..MAX_DICTATION_BINDINGS {
        if TARGET_VKS[slot].load(Ordering::SeqCst) != VK_CAPITAL
            || BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
            || handled_toggle_slots[slot]
            || !TRIGGERED[slot].swap(false, Ordering::SeqCst)
        {
            continue;
        }
        handled_standalone = true;
        if is_synthetic_tap(PRESS_DOWN_TIME[slot].load(Ordering::SeqCst), now_ms) {
            saw_synthetic = true;
            continue;
        }
        let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
        let sequence = PRESS_SEQUENCE[slot]
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        signal_toggle(
            HotkeySignal {
                slot: slot as u8,
                generation,
                sequence,
                target: None,
            },
            0,
            needs_modifier_mask(mods),
        );
    }

    if SUB_TARGET_VK.load(Ordering::SeqCst) == VK_CAPITAL
        && SUB_TRIGGERED.swap(false, Ordering::SeqCst)
    {
        handled_standalone = true;
        if is_synthetic_tap(SUB_DOWN_TIME.load(Ordering::SeqCst), now_ms) {
            saw_synthetic = true;
        } else {
            let mods = SUB_TARGET_MODS.load(Ordering::SeqCst);
            let sequence = SUB_SEQUENCE.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
            signal_subtitle_toggle(sequence, 0, needs_modifier_mask(mods));
        }
    }

    for slot in 0..MAX_ASSISTANT_BINDINGS {
        if ASSISTANT_VKS[slot].load(Ordering::SeqCst) != VK_CAPITAL
            || !ASSISTANT_TRIGGERED[slot].swap(false, Ordering::SeqCst)
        {
            continue;
        }
        handled_standalone = true;
        let mods = ASSISTANT_MODS[slot].load(Ordering::SeqCst);
        if is_synthetic_tap(ASSISTANT_DOWN_TIME[slot].load(Ordering::SeqCst), now_ms) {
            ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
            ASSISTANT_PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
            saw_synthetic = true;
            continue;
        }
        if ASSISTANT_PRESS_HOLD[slot].load(Ordering::SeqCst) {
            if ASSISTANT_PRESS_HOLD_STARTED[slot].swap(false, Ordering::SeqCst) {
                signal_assistant_release(slot);
            } else {
                ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
                if mods == 0 {
                    signal_lock_key(LockKeyCommand::Tap(VK_CAPITAL));
                    tapped_system_caps = true;
                }
            }
        } else {
            let sequence = ASSISTANT_SEQUENCE[slot]
                .fetch_add(1, Ordering::SeqCst)
                .wrapping_add(1);
            signal_assistant_press(
                slot,
                sequence,
                0,
                false,
                needs_modifier_mask(mods),
                None,
            );
        }
    }

    if saw_synthetic {
        signal_lock_key(LockKeyCommand::LogBlocked("synthetic", VK_CAPITAL));
    }

    if !handled_standalone
        && was_held
        && !is_synthetic_tap(CAPSLOCK_DOWN_TIME.load(Ordering::SeqCst), now_ms)
        && !modifier_held()
    {
        signal_lock_key(LockKeyCommand::Tap(VK_CAPITAL));
        tapped_system_caps = true;
    }

    if !tapped_system_caps {
        signal_lock_key(LockKeyCommand::ForceOff(VK_CAPITAL));
    }
}

fn should_swallow_injected_key(vk: u16, extra_info: usize) -> bool {
    extra_info != INTERNAL_EXTRA_INFO && has_suppressed_lock_binding(vk)
}

fn foreground_is_current_process() -> bool {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid == std::process::id()
}

unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let vk = normalize_hook_vk(kb.vkCode as u16, kb.flags.0);
        let message = wparam.0 as u32;
        let is_down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let is_up = message == WM_KEYUP || message == WM_SYSKEYUP;
        let is_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;

        if is_injected {
            if kb.dwExtraInfo == INTERNAL_EXTRA_INFO {
                return unsafe { CallNextHookEx(None, code, wparam, lparam) };
            }
            if is_lock_key(vk) {
                if should_swallow_injected_key(vk, kb.dwExtraInfo) {
                    if is_down {
                        signal_lock_key(LockKeyCommand::LogBlocked("injected", vk));
                    } else if is_up {
                        signal_lock_key(LockKeyCommand::ForceOff(vk));
                    }
                    return LRESULT(1);
                }
                return unsafe { CallNextHookEx(None, code, wparam, lparam) };
            }
        }

        if CAPTURING.load(Ordering::SeqCst) {
            if !foreground_is_current_process() {
                set_capturing(false);
                signal_capture_lost_focus();
            } else {
                // 放行 Alt+Tab 以便系统切换窗口（失焦后会自动取消录制）。
                if vk == 0x09 && key_down(VK_MENU.0) {
                    return unsafe { CallNextHookEx(None, code, wparam, lparam) };
                }
                let mods = current_capture_mods(vk);
                if vk == VK_CAPITAL {
                    if is_down {
                        if !CAPTURING_CAPS_HELD.swap(true, Ordering::SeqCst) {
                            signal_capture_key(vk, true, mods, false);
                        }
                    } else if is_up {
                        CAPTURING_CAPS_HELD.store(false, Ordering::SeqCst);
                        signal_capture_key(vk, false, mods, needs_modifier_mask(mods));
                        signal_lock_key(LockKeyCommand::ForceOff(vk));
                    }
                    return LRESULT(1);
                }
                if is_lock_key(vk) {
                    if is_down {
                        signal_capture_key(vk, true, mods, needs_modifier_mask(mods));
                    } else if is_up {
                        signal_lock_key(LockKeyCommand::ForceOff(vk));
                    }
                    return LRESULT(1);
                }
                if vk == VK_RWIN.0 {
                    if is_down {
                        set_swallowed_key(vk);
                        if !CAPTURING_RWIN_HELD.swap(true, Ordering::SeqCst) {
                            signal_capture_key(vk, true, mods, false);
                        }
                    } else if is_up {
                        clear_swallowed_key(vk);
                        CAPTURING_RWIN_HELD.store(false, Ordering::SeqCst);
                        signal_capture_key(vk, false, mods, true);
                    }
                    return LRESULT(1);
                }
                if is_modifier_vk(vk) {
                    // 修饰键交由系统更新按键状态，单独右 Alt 抬起时由工作线程异步补掩码避免激活窗口系统菜单。
                    if is_down {
                        signal_capture_key(vk, true, mods, false);
                    } else if is_up {
                        signal_capture_key(vk, false, mods, vk == VK_RMENU.0 && mods == 0);
                    }
                    return unsafe { CallNextHookEx(None, code, wparam, lparam) };
                }
                if is_down {
                    set_swallowed_key(vk);
                    signal_capture_key(vk, true, mods, needs_modifier_mask_for_vk(mods, vk));
                    return LRESULT(1);
                }
                if is_up {
                    let _ = clear_swallowed_key(vk);
                    return LRESULT(1);
                }
            }
        }

        if vk == VK_ESCAPE {
            if is_down && DICTATION_ACTIVE.load(Ordering::SeqCst) {
                if !ESCAPE_TRIGGERED.swap(true, Ordering::SeqCst) {
                    signal_cancel();
                }
                return LRESULT(1);
            }
            if is_up && ESCAPE_TRIGGERED.swap(false, Ordering::SeqCst) {
                return LRESULT(1);
            }
        }

        // Ctrl+Shift+F8 专用于上下文实时调试窗快捷键抓拍，不干扰正常听写快捷键。
        static CONTEXT_DEBUG_F8_DOWN: AtomicBool = AtomicBool::new(false);
        if vk == 0x77 && !is_injected {
            if is_up && CONTEXT_DEBUG_F8_DOWN.swap(false, Ordering::SeqCst) {
                return LRESULT(1);
            }
            if is_down
                && crate::context::is_context_debug_hotkey_active()
                && modifiers_match_for_vk(MOD_CTRL | MOD_SHIFT, 0x77)
            {
                if !CONTEXT_DEBUG_F8_DOWN.swap(true, Ordering::SeqCst) {
                    let _ = crate::context::try_trigger_context_debug_hotkey();
                }
                return LRESULT(1);
            }
        }

        let now_ms = hook_now_ms();
        let generation = HOTKEY_GENERATION.load(Ordering::SeqCst);

        if vk == VK_CAPITAL && CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst) {
            handle_capslock_modifier_key(is_down, is_up, now_ms, generation);
            return LRESULT(1);
        }

        if handle_binding_event(vk, is_down, is_up, now_ms, generation, is_injected) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam.0 != 0 {
        let msg = wparam.0 as u32;
        if matches!(
            msg,
            WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP
        ) {
            let ms = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
            if ms.dwExtraInfo & 0xFFFF_FFFF == INTERNAL_EXTRA_INFO {
                return unsafe { CallNextHookEx(None, code, wparam, lparam) };
            }
        }
        let parsed = match msg {
            WM_MBUTTONDOWN => Some((VK_MBUTTON, true, false)),
            WM_MBUTTONUP => Some((VK_MBUTTON, false, true)),
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let ms = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                let xbutton = ((ms.mouseData >> 16) & 0xFFFF) as u16;
                let vk = match xbutton {
                    1 => VK_XBUTTON1,
                    2 => VK_XBUTTON2,
                    _ => 0,
                };
                (vk != 0).then_some((vk, msg == WM_XBUTTONDOWN, msg == WM_XBUTTONUP))
            }
            _ => None,
        };
        if let Some((vk, is_down, is_up)) = parsed {
            if CAPTURING.load(Ordering::SeqCst) {
                if !foreground_is_current_process() {
                    set_capturing(false);
                    signal_capture_lost_focus();
                } else {
                    if is_down {
                        let mods = current_capture_mods(vk);
                        set_swallowed_key(vk);
                        signal_capture_key(vk, true, mods, needs_modifier_mask_for_vk(mods, vk));
                    } else if is_up {
                        clear_swallowed_key(vk);
                    }
                    return LRESULT(1);
                }
            }
            let now_ms = hook_now_ms();
            let generation = HOTKEY_GENERATION.load(Ordering::SeqCst);
            if handle_binding_event(vk, is_down, is_up, now_ms, generation, false) {
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn handle_binding_event(
    vk: u16,
    is_down: bool,
    is_up: bool,
    now_ms: u32,
    generation: u32,
    is_injected: bool,
) -> bool {
    let mut matched_lock_key = false;
    let mut suppressed_lock_key = false;
    let mut swallowed_current = false;
    let mut matching_toggle = None;
    let mut matching_press_hold = None;
    for slot in 0..MAX_DICTATION_BINDINGS {
        let target = TARGET_VKS[slot].load(Ordering::SeqCst);
        if target == 0 || target != vk {
            continue;
        }
        let press_hold = BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst);
        if is_lock_key(target) {
            matched_lock_key = true;
            suppressed_lock_key |= !press_hold;
        }
        if is_down && modifiers_match_for_vk(TARGET_MODS[slot].load(Ordering::SeqCst), vk) {
            if press_hold {
                matching_press_hold = Some(slot);
            } else {
                matching_toggle = Some(slot);
            }
        }
    }

    if is_down {
        if let Some(slot) = matching_press_hold {
            let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
            if (mods & MOD_CAPSLOCK) != 0 {
                mark_capslock_chord_used();
            }
            if let Some(toggle_slot) = matching_toggle {
                TRIGGERED[toggle_slot].store(true, Ordering::SeqCst);
            }
            if !TRIGGERED[slot].swap(true, Ordering::SeqCst) {
                PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
                PRESS_DOWN_TIME[slot].store(now_ms, Ordering::SeqCst);
                let sequence = PRESS_SEQUENCE[slot]
                    .fetch_add(1, Ordering::SeqCst)
                    .wrapping_add(1);
                let stops_active = DICTATION_ACTIVE.load(Ordering::SeqCst);
                PRESS_STOPS_ACTIVE[slot].store(stops_active, Ordering::SeqCst);
                if !stops_active {
                    signal_press_start(
                        HotkeySignal {
                            slot: slot as u8,
                            generation,
                            sequence,
                            target: None,
                        },
                        press_hold_delay_ms(vk, mods, matching_toggle.is_some()),
                        needs_modifier_mask_for_vk(mods, vk),
                    );
                }
            }
            swallowed_current = true;
        } else if let Some(slot) = matching_toggle {
            let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
            if (mods & MOD_CAPSLOCK) != 0 {
                mark_capslock_chord_used();
            }
            if !TRIGGERED[slot].swap(true, Ordering::SeqCst) {
                PRESS_DOWN_TIME[slot].store(now_ms, Ordering::SeqCst);
                let sequence = PRESS_SEQUENCE[slot]
                    .fetch_add(1, Ordering::SeqCst)
                    .wrapping_add(1);
                signal_toggle(
                    HotkeySignal {
                        slot: slot as u8,
                        generation,
                        sequence,
                        target: None,
                    },
                    toggle_trigger_delay_ms(vk, is_injected),
                    needs_modifier_mask_for_vk(mods, vk),
                );
            }
            swallowed_current = true;
        }
    } else if is_up {
        let mut handled_toggle_slots = [false; MAX_DICTATION_BINDINGS];
        let mut saw_synthetic_lock = false;
        for slot in 0..MAX_DICTATION_BINDINGS {
            if TARGET_VKS[slot].load(Ordering::SeqCst) != vk
                || !BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
                || !TRIGGERED[slot].swap(false, Ordering::SeqCst)
            {
                continue;
            }
            swallowed_current = true;
            let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
            let paired_toggle = (0..MAX_DICTATION_BINDINGS).find(|candidate| {
                TARGET_VKS[*candidate].load(Ordering::SeqCst) == vk
                    && TARGET_MODS[*candidate].load(Ordering::SeqCst) == mods
                    && !BINDING_PRESS_HOLD[*candidate].load(Ordering::SeqCst)
                    && TRIGGERED[*candidate].swap(false, Ordering::SeqCst)
            });
            if let Some(toggle_slot) = paired_toggle {
                handled_toggle_slots[toggle_slot] = true;
            }
            let stops_active = PRESS_STOPS_ACTIVE[slot].swap(false, Ordering::SeqCst);
            if is_rejected_synthetic_tap(
                vk,
                is_injected,
                PRESS_DOWN_TIME[slot].load(Ordering::SeqCst),
                now_ms,
            ) {
                PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
                PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
                saw_synthetic_lock |= is_lock_key(vk);
                continue;
            }
            let press_hold_started = PRESS_HOLD_STARTED[slot].swap(false, Ordering::SeqCst);
            if stops_active || press_hold_started {
                signal_press_end(HotkeySignal {
                    slot: slot as u8,
                    generation,
                    sequence: PRESS_SEQUENCE[slot].load(Ordering::SeqCst),
                    target: None,
                });
            } else if let Some(toggle_slot) = paired_toggle {
                let sequence = PRESS_SEQUENCE[toggle_slot]
                    .fetch_add(1, Ordering::SeqCst)
                    .wrapping_add(1);
                signal_toggle(
                    HotkeySignal {
                        slot: toggle_slot as u8,
                        generation,
                        sequence,
                        target: None,
                    },
                    0,
                    needs_modifier_mask_for_vk(mods, vk),
                );
            } else if is_lock_key(vk) && mods == 0 {
                signal_lock_key(LockKeyCommand::Tap(vk));
            }
        }
        for slot in 0..MAX_DICTATION_BINDINGS {
            if TARGET_VKS[slot].load(Ordering::SeqCst) == vk
                && !BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
                && !handled_toggle_slots[slot]
                && TRIGGERED[slot].swap(false, Ordering::SeqCst)
            {
                swallowed_current = true;
                if is_rejected_synthetic_tap(
                    vk,
                    is_injected,
                    PRESS_DOWN_TIME[slot].load(Ordering::SeqCst),
                    now_ms,
                ) {
                    PRESS_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
                    saw_synthetic_lock |= is_lock_key(vk);
                }
            }
        }
        if saw_synthetic_lock {
            signal_lock_key(LockKeyCommand::LogBlocked("synthetic", vk));
        }
    }
    if swallowed_current {
        if is_lock_key(vk) {
            if is_up && suppressed_lock_key {
                signal_lock_key(LockKeyCommand::ForceOff(vk));
            }
        } else if is_down {
            set_swallowed_key(vk);
        } else if is_up {
            clear_swallowed_key(vk);
        }
        return true;
    }

    let sub_target = SUB_TARGET_VK.load(Ordering::SeqCst);
    if sub_target != 0 && vk == sub_target {
        let sub_mods = SUB_TARGET_MODS.load(Ordering::SeqCst);
        let lock = is_lock_key(sub_target);
        if lock {
            matched_lock_key = true;
            suppressed_lock_key = true;
        }
        if is_down {
            if modifiers_match_for_vk(sub_mods, vk) {
                if (sub_mods & MOD_CAPSLOCK) != 0 {
                    mark_capslock_chord_used();
                }
                if !SUB_TRIGGERED.swap(true, Ordering::SeqCst) {
                    SUB_DOWN_TIME.store(now_ms, Ordering::SeqCst);
                    let sequence = SUB_SEQUENCE.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
                    signal_subtitle_toggle(
                        sequence,
                        toggle_trigger_delay_ms(vk, is_injected),
                        needs_modifier_mask_for_vk(sub_mods, vk),
                    );
                }
                if !lock {
                    set_swallowed_key(vk);
                }
                return true;
            }
        } else if is_up && SUB_TRIGGERED.swap(false, Ordering::SeqCst) {
            if is_rejected_synthetic_tap(
                vk,
                is_injected,
                SUB_DOWN_TIME.load(Ordering::SeqCst),
                now_ms,
            ) {
                SUB_SEQUENCE.fetch_add(1, Ordering::SeqCst);
                if lock {
                    signal_lock_key(LockKeyCommand::LogBlocked("subtitle-synthetic", vk));
                }
            }
            if lock {
                signal_lock_key(LockKeyCommand::ForceOff(vk));
            } else {
                clear_swallowed_key(vk);
            }
            return true;
        }
    }

    for slot in 0..MAX_ASSISTANT_BINDINGS {
        let target = ASSISTANT_VKS[slot].load(Ordering::SeqCst);
        if target == 0 || target != vk {
            continue;
        }
        let press_hold = ASSISTANT_PRESS_HOLD[slot].load(Ordering::SeqCst);
        let lock = is_lock_key(target);
        if lock {
            matched_lock_key = true;
            suppressed_lock_key |= !press_hold;
        }
        let mods = ASSISTANT_MODS[slot].load(Ordering::SeqCst);
        if is_down {
            if modifiers_match_for_vk(mods, vk) {
                if (mods & MOD_CAPSLOCK) != 0 {
                    mark_capslock_chord_used();
                }
                if !ASSISTANT_TRIGGERED[slot].swap(true, Ordering::SeqCst) {
                    ASSISTANT_DOWN_TIME[slot].store(now_ms, Ordering::SeqCst);
                    ASSISTANT_PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
                    let sequence = ASSISTANT_SEQUENCE[slot]
                        .fetch_add(1, Ordering::SeqCst)
                        .wrapping_add(1);
                    signal_assistant_press(
                        slot,
                        sequence,
                        if press_hold && lock {
                            PRESS_HOLD_START_MS.load(Ordering::SeqCst)
                        } else if press_hold {
                            MIN_HUMAN_PRESS_MS
                        } else {
                            toggle_trigger_delay_ms(vk, is_injected)
                        },
                        press_hold,
                        needs_modifier_mask_for_vk(mods, vk),
                        None,
                    );
                }
                if !lock {
                    set_swallowed_key(vk);
                }
                return true;
            }
        } else if is_up && ASSISTANT_TRIGGERED[slot].swap(false, Ordering::SeqCst) {
            let synthetic = is_rejected_synthetic_tap(
                vk,
                is_injected,
                ASSISTANT_DOWN_TIME[slot].load(Ordering::SeqCst),
                now_ms,
            );
            if synthetic {
                ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
                ASSISTANT_PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
                if lock {
                    signal_lock_key(LockKeyCommand::LogBlocked("assistant-synthetic", vk));
                }
            } else if press_hold {
                if ASSISTANT_PRESS_HOLD_STARTED[slot].swap(false, Ordering::SeqCst) {
                    signal_assistant_release(slot);
                } else {
                    ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
                    if lock && mods == 0 {
                        signal_lock_key(LockKeyCommand::Tap(vk));
                    }
                }
            }
            if lock && suppressed_lock_key {
                signal_lock_key(LockKeyCommand::ForceOff(vk));
            }
            if !lock {
                clear_swallowed_key(vk);
            }
            return true;
        }
    }

    if matched_lock_key {
        if is_up && suppressed_lock_key {
            signal_lock_key(LockKeyCommand::ForceOff(vk));
        }
        return true;
    }

    if !is_lock_key(vk) {
        if is_down {
            if is_press_hold_vk_triggered(vk) {
                return true;
            }
            clear_swallowed_key(vk);
        } else if is_up && clear_swallowed_key(vk) {
            return true;
        }
    }
    false
}

#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static TEST_LOCK: Mutex<()> = Mutex::new(());
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capslock_modifier_tracks_active_state_and_cancels_pending_standalone() {
        let _guard = test_lock();
        set_hook_errors_for_test(None, None);
        set_capturing(false);
        clear_subtitle_hotkey();
        set_hotkeys(&[]).unwrap();
        set_assistant_hotkeys(&[]).unwrap();
        assert!(!CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst));

        set_hotkeys(&[HotkeyBinding {
            vk: VK_CAPITAL,
            mods: 0,
            profile_id: None,
            press_hold_mode: false,
        }])
        .unwrap();
        set_assistant_hotkeys(&[AssistantHotkeyBinding {
            slot: 0,
            vk: u16::from(b'A'),
            mods: MOD_CAPSLOCK,
            press_hold_mode: false,
        }])
        .unwrap();
        assert!(CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst));
        assert!(should_swallow_injected_key(VK_CAPITAL, 0));
        assert!(!should_swallow_injected_key(VK_CAPITAL, INTERNAL_EXTRA_INFO));

        TRIGGERED[0].store(true, Ordering::SeqCst);
        let seq_before = PRESS_SEQUENCE[0].load(Ordering::SeqCst);
        mark_capslock_chord_used();
        assert!(CAPSLOCK_CHORD_USED.load(Ordering::SeqCst));
        assert!(!TRIGGERED[0].load(Ordering::SeqCst));
        assert_ne!(PRESS_SEQUENCE[0].load(Ordering::SeqCst), seq_before);

        set_assistant_hotkeys(&[]).unwrap();
        assert!(!CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst));
        set_hotkeys(&[]).unwrap();
    }

    #[test]
    fn non_lock_toggle_hotkey_resets_on_release_and_retriggers() {
        let _guard = test_lock();
        set_hook_errors_for_test(None, None);
        set_capturing(false);
        clear_subtitle_hotkey();
        set_assistant_hotkeys(&[]).unwrap();
        let vk = 0x77u16; // VK_F8
        set_hotkeys(&[HotkeyBinding {
            vk,
            mods: 0,
            profile_id: None,
            press_hold_mode: false,
        }])
        .unwrap();
        let generation = HOTKEY_GENERATION.load(Ordering::SeqCst);

        assert!(handle_binding_event(vk, true, false, 1000, generation, false));
        assert!(TRIGGERED[0].load(Ordering::SeqCst));
        assert!(handle_binding_event(vk, false, true, 1080, generation, false));
        assert!(
            !TRIGGERED[0].load(Ordering::SeqCst),
            "松键必须复位 TRIGGERED，避免非锁定键 Toggle 热键一次后死锁"
        );

        let seq_before = PRESS_SEQUENCE[0].load(Ordering::SeqCst);
        assert!(handle_binding_event(vk, true, false, 2000, generation, false));
        assert_ne!(PRESS_SEQUENCE[0].load(Ordering::SeqCst), seq_before);
        assert!(handle_binding_event(vk, false, true, 2080, generation, false));
        assert!(!TRIGGERED[0].load(Ordering::SeqCst));
        set_hotkeys(&[]).unwrap();
    }

    #[test]
    fn subtitle_and_assistant_setters_report_errors_and_recover() {
        let _guard = test_lock();
        set_hook_errors_for_test(None, None);
        assert!(set_subtitle_hotkey(0, 0).is_err());
        assert!(
            set_assistant_hotkeys(&[AssistantHotkeyBinding {
                slot: MAX_ASSISTANT_BINDINGS,
                vk: u16::from(b'A'),
                mods: MOD_CAPSLOCK,
                press_hold_mode: false,
            }])
            .is_err()
        );

        set_hook_errors_for_test(None, Some("安装系统鼠标钩子失败：拒绝访问".into()));
        assert!(set_subtitle_hotkey(VK_XBUTTON1, 0).is_err());
        assert!(set_subtitle_hotkey(0x77, 0).is_ok());

        set_hook_errors_for_test(Some("安装系统键盘钩子失败：拒绝访问".into()), None);
        assert!(
            set_assistant_hotkeys(&[AssistantHotkeyBinding {
                slot: 0,
                vk: u16::from(b'Q'),
                mods: MOD_CAPSLOCK,
                press_hold_mode: false,
            }])
            .is_err()
        );

        set_hook_errors_for_test(None, None);
        assert!(set_subtitle_hotkey(VK_XBUTTON1, 0).is_ok());
        assert!(
            set_assistant_hotkeys(&[AssistantHotkeyBinding {
                slot: 0,
                vk: u16::from(b'Q'),
                mods: MOD_CAPSLOCK,
                press_hold_mode: false,
            }])
            .is_ok()
        );
        clear_subtitle_hotkey();
        set_assistant_hotkeys(&[]).unwrap();
    }

    #[test]
    fn synthetic_tap_and_peripheral_instant_triggers_match_formal_policy() {
        assert_eq!(toggle_trigger_delay_ms(VK_MEDIA_PLAY_PAUSE, false), 0);
        assert_eq!(toggle_trigger_delay_ms(VK_MBUTTON, false), 0);
        assert_eq!(toggle_trigger_delay_ms(0x7C, false), 0);
        assert_eq!(toggle_trigger_delay_ms(0x41, true), 0);
        assert_eq!(
            toggle_trigger_delay_ms(VK_CAPITAL, false),
            MIN_HUMAN_PRESS_MS
        );
        assert!(!is_rejected_synthetic_tap(
            VK_MEDIA_PLAY_PAUSE,
            false,
            1000,
            1001
        ));
        assert!(is_rejected_synthetic_tap(VK_CAPITAL, false, 1000, 1001));
        assert!(!is_rejected_synthetic_tap(VK_CAPITAL, false, 1000, 1015));
    }

    #[test]
    fn numpad_enter_and_swallowed_bitmap_pair_correctly() {
        let _guard = test_lock();
        assert_eq!(normalize_hook_vk(0x0D, 0), 0x0D);
        assert_eq!(normalize_hook_vk(0x0D, LLKHF_EXTENDED.0), VK_NUMPAD_ENTER);
        clear_swallowed_key(VK_NUMPAD_ENTER);
        set_swallowed_key(VK_NUMPAD_ENTER);
        assert!(clear_swallowed_key(VK_NUMPAD_ENTER));
        assert!(!clear_swallowed_key(VK_NUMPAD_ENTER));
    }
}
