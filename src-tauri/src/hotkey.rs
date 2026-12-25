//! 全局热键（Windows 低级键盘钩子实现）。
//!
//! 为什么不用 `RegisterHotKey` / global-shortcut 插件：
//! - `RegisterHotKey` 无法注册 CapsLock 这类锁定键；
//! - 即使能注册，按下 CapsLock 仍会切换大小写状态。
//!
//! 低级钩子（`WH_KEYBOARD_LL`）可以捕获任意按键，并在命中目标键时“吞掉”事件，
//! 这样把 CapsLock 用作语音输入键时不会真的切换大小写。

use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde_json::json;
use tauri::{AppHandle, Emitter};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP,
    MOUSEINPUT, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, HC_ACTION,
    KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_XBUTTONDOWN, WM_XBUTTONUP, XBUTTON1, XBUTTON2,
};

pub const MOD_CTRL: u8 = 1;
pub const MOD_SHIFT: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_WIN: u8 = 8;
pub const MOD_CAPSLOCK: u8 = 16;

const VK_MBUTTON: u16 = 0x04;
const VK_XBUTTON1: u16 = 0x05;
const VK_XBUTTON2: u16 = 0x06;
const VK_CAPITAL: u16 = 0x14;
const VK_APPS: u16 = 0x5D;
const VK_NUMLOCK: u16 = 0x90;
const VK_SCROLL: u16 = 0x91;
const VK_BROWSER_BACK: u16 = 0xA6;
const VK_BROWSER_FORWARD: u16 = 0xA7;
const VK_BROWSER_REFRESH: u16 = 0xA8;
const VK_BROWSER_STOP: u16 = 0xA9;
const VK_BROWSER_SEARCH: u16 = 0xAA;
const VK_BROWSER_FAVORITES: u16 = 0xAB;
const VK_BROWSER_HOME: u16 = 0xAC;
const VK_VOLUME_MUTE: u16 = 0xAD;
const VK_VOLUME_DOWN: u16 = 0xAE;
const VK_VOLUME_UP: u16 = 0xAF;
const VK_MEDIA_NEXT_TRACK: u16 = 0xB0;
const VK_MEDIA_PREV_TRACK: u16 = 0xB1;
const VK_MEDIA_STOP: u16 = 0xB2;
const VK_MEDIA_PLAY_PAUSE: u16 = 0xB3;
const VK_LAUNCH_MAIL: u16 = 0xB4;
const VK_LAUNCH_MEDIA_SELECT: u16 = 0xB5;
const VK_LAUNCH_APP1: u16 = 0xB6;
const VK_LAUNCH_APP2: u16 = 0xB7;
const VK_OEM_102: u16 = 0xE2;
/// 内部扩展虚拟键码：小键盘回车在 Win32 中与主回车共享 VK_RETURN(0x0D)，通过 LLKHF_EXTENDED 区分。
const VK_NUMPAD_ENTER: u16 = 0x10D;
const CONTEXT_DEBUG_VK: u16 = 0x77; // F8
const CONTEXT_DEBUG_MODS: u8 = MOD_CTRL | MOD_SHIFT;
const MAX_DICTATION_BINDINGS: usize =
    1 + crate::state::MAX_DICTATION_EXTRA_SHORTCUTS + crate::state::MAX_DICTATION_SHORTCUT_PROFILES;
const MAX_ASSISTANT_BINDINGS: usize = 3;
/// 远程控制软件（如 UU 远程）同步大小写时会经驱动连发 CapsLock 的按下与抬起，
/// 不带注入标记、扫描码与真实键盘一致，只有按住时长在 1ms 内；人手按键至少持续数十毫秒。
/// 快捷键按下后延迟这么久才生效，期间抬起的视为模拟点击：作废触发，不再补发成锁定键切换。
const MIN_HUMAN_PRESS_MS: u32 = 15;
/// 本应用自行注入的按键标记（关闭已开启的锁定键、长按模式短按补发、屏蔽修饰键抬起、模拟粘贴/键入）。
/// 钩子识别到此标记后始终放行且绝不触发热键，避免自我回环，同时放开 Logi Options+ 等外设软件映射。
/// Windows 的 WH_MOUSE_LL 回调只保留 `dwExtraInfo` 低 32 位，因此标记必须控制在 32 位内。
pub(crate) const INTERNAL_EXTRA_INFO: usize = 0x5341_5954;
/// `SendInput` 切换锁定键状态异步生效，短时间内不重复关闭同一锁定键，避免再次翻开。
const FORCE_LOCK_OFF_COOLDOWN: Duration = Duration::from_millis(150);

#[derive(Clone, Debug)]
pub struct HotkeyBinding {
    pub vk: u16,
    pub mods: u8,
    pub profile_id: Option<String>,
    pub press_hold_mode: bool,
    /// 长按模式下短按取消本次听写并补发按键原本的鼠标功能，仅鼠标侧键 X1/X2 有效。
    pub short_press_ms: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct AssistantHotkeyBinding {
    pub(crate) action: crate::application::assistant::AssistantAction,
    pub(crate) vk: u16,
    pub(crate) mods: u8,
    pub(crate) press_hold_mode: bool,
}

fn assistant_slot(action: crate::application::assistant::AssistantAction) -> usize {
    match action {
        crate::application::assistant::AssistantAction::TranslateSpeech => 0,
        crate::application::assistant::AssistantAction::EditSelection => 1,
        crate::application::assistant::AssistantAction::Ask => 2,
    }
}

fn assistant_action_for_slot(slot: usize) -> Option<crate::application::assistant::AssistantAction> {
    match slot {
        0 => Some(crate::application::assistant::AssistantAction::TranslateSpeech),
        1 => Some(crate::application::assistant::AssistantAction::EditSelection),
        2 => Some(crate::application::assistant::AssistantAction::Ask),
        _ => None,
    }
}

// 固定容量原子槽位由设置写入、低级钩子读取；主快捷键为空时，首槽可直接存放方案快捷键。
static TARGET_VKS: [AtomicU16; MAX_DICTATION_BINDINGS] =
    [const { AtomicU16::new(0) }; MAX_DICTATION_BINDINGS];
static TARGET_MODS: [AtomicU8; MAX_DICTATION_BINDINGS] =
    [const { AtomicU8::new(0) }; MAX_DICTATION_BINDINGS];
static TRIGGERED: [AtomicBool; MAX_DICTATION_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_DICTATION_BINDINGS];
static BINDING_PRESS_HOLD: [AtomicBool; MAX_DICTATION_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_DICTATION_BINDINGS];
/// 长按模式下短按取消听写并补发原鼠标功能，逐绑定开关，默认关闭。
static BINDING_SHORT_PRESS_MS: [AtomicU32; MAX_DICTATION_BINDINGS] =
    [const { AtomicU32::new(0) }; MAX_DICTATION_BINDINGS];
static PRESS_HOLD_STARTED: [AtomicBool; MAX_DICTATION_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_DICTATION_BINDINGS];
static PRESS_HOLD_START_MS: AtomicU32 = AtomicU32::new(260);
// 听写进行中按下长按键：在抬起时才决定是否停止，模拟点击不应停掉正在进行的听写。
static PRESS_STOPS_ACTIVE: [AtomicBool; MAX_DICTATION_BINDINGS] =
    [const { AtomicBool::new(false) }; MAX_DICTATION_BINDINGS];
// 每次按下递增；待发出的信号携带按下时的序号，序号变了说明这次按下已作废。
static PRESS_SEQUENCE: [AtomicU32; MAX_DICTATION_BINDINGS] =
    [const { AtomicU32::new(0) }; MAX_DICTATION_BINDINGS];
// 按下事件的高精度单调毫秒时间戳，抬起时据此判断是否为模拟点击（避免 GetTickCount 15.6ms 量化误差）。
static PRESS_DOWN_TIME: [AtomicU32; MAX_DICTATION_BINDINGS] =
    [const { AtomicU32::new(0) }; MAX_DICTATION_BINDINGS];
static HOOK_CLOCK_START: OnceLock<Instant> = OnceLock::new();
static HOTKEY_GENERATION: AtomicU32 = AtomicU32::new(0);
static HOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

// 实时字幕专用的第二路目标键，与语音输入完全独立。0 表示未设置。
static SUB_TARGET_VK: AtomicU16 = AtomicU16::new(0);
static SUB_TARGET_MODS: AtomicU8 = AtomicU8::new(0);
static SUB_TRIGGERED: AtomicBool = AtomicBool::new(false);
static SUB_SEQUENCE: AtomicU32 = AtomicU32::new(0);
static SUB_DOWN_TIME: AtomicU32 = AtomicU32::new(0);

// 智能助手（翻译输入 / 选区编辑 / 语音问答）的固定槽位，统一由低级钩子接管。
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

// 任意绑定启用了 CapsLock 作为组合修饰键时开启：按下 CapsLock 进入修饰态，
// 期间若命中 CapsLock+X 组合键则吞掉并不触发单键 CapsLock；若单独抬起则照常触发独立绑定或切换大小写。
static CAPSLOCK_MOD_ACTIVE: AtomicBool = AtomicBool::new(false);
static CAPSLOCK_HELD: AtomicBool = AtomicBool::new(false);
static CAPSLOCK_CHORD_USED: AtomicBool = AtomicBool::new(false);
static CAPSLOCK_DOWN_TIME: AtomicU32 = AtomicU32::new(0);

// 记录被热键吞掉 KEYDOWN 的非锁定键（512 位无锁位图，覆盖 0..=0x1FF 含 NumpadEnter），
// 确保对应 KEYUP 也被成对吞掉、即使修饰键先抬起或中途切换了热键也不会向前台软件泄漏孤立按键。
static SWALLOWED_DOWN_KEYS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

static CONTEXT_DEBUG_ACTIVE: AtomicBool = AtomicBool::new(false);
static CONTEXT_DEBUG_TRIGGERED: AtomicBool = AtomicBool::new(false);

// 正在“设置快捷键”界面等待用户按键：此时锁定键、右 Win、鼠标中/侧键及系统功能键
// 一律吞掉并上报按键，避免录入期间切换锁定状态、弹出开始菜单/截图/计算器或误触媒体播放。
static CAPTURING: AtomicBool = AtomicBool::new(false);
static CAPTURING_CAPS_HELD: AtomicBool = AtomicBool::new(false);
static CAPTURING_RWIN_HELD: AtomicBool = AtomicBool::new(false);

static APP: OnceLock<AppHandle> = OnceLock::new();
// 钩子回调 → 发送线程的信号通道。钩子回调里只做 send()（极快、非阻塞），
// 真正的 app.emit 放到独立线程，避免在低级钩子回调里耗时被系统超时卸载。
static TOGGLE_TX: OnceLock<Mutex<Sender<(HotkeySignal, u32, bool)>>> = OnceLock::new();
static PRESS_TX: OnceLock<Mutex<Sender<PressSignal>>> = OnceLock::new();
static CANCEL_TX: OnceLock<Mutex<Sender<()>>> = OnceLock::new();

enum PressSignal {
    Start {
        hotkey: HotkeySignal,
        delay_ms: u32,
        mask_modifier: bool,
    },
    End {
        hotkey: HotkeySignal,
    },
    QuickRelease {
        hotkey: HotkeySignal,
        vk: u16,
    },
}

enum AssistantSignal {
    Press {
        slot: u8,
        action: crate::application::assistant::AssistantAction,
        sequence: u32,
        delay_ms: u32,
        press_hold: bool,
        mask_modifier: bool,
    },
    Release {
        action: crate::application::assistant::AssistantAction,
    },
}

#[derive(Clone, Copy)]
struct HotkeySignal {
    slot: u8,
    generation: u32,
    sequence: u32,
}

static BINDING_PROFILE_IDS: OnceLock<RwLock<Vec<Option<String>>>> = OnceLock::new();
static SUB_TOGGLE_TX: OnceLock<Mutex<Sender<(u32, u32, bool)>>> = OnceLock::new();
static ASSISTANT_TX: OnceLock<Mutex<Sender<AssistantSignal>>> = OnceLock::new();
static CAPTURE_TX: OnceLock<Mutex<Sender<(u16, bool, u8)>>> = OnceLock::new();
static CONTEXT_DEBUG_TX: OnceLock<Mutex<Sender<()>>> = OnceLock::new();
static LOCK_KEY_TX: OnceLock<Mutex<Sender<LockKeyCommand>>> = OnceLock::new();
static MOUSE_SIDE_BUTTON_TX: OnceLock<Mutex<Sender<u16>>> = OnceLock::new();
static DICTATION_ACTIVE: AtomicBool = AtomicBool::new(false);
static ESCAPE_TRIGGERED: AtomicBool = AtomicBool::new(false);

const VK_ESCAPE: u16 = 0x1B;

#[derive(Clone, Copy)]
enum LockKeyCommand {
    /// 如果锁定键当前意外处于开启状态，在钩子外异步补一次内部按键将其关闭。
    ForceOff(u16),
    /// 长按模式短按放行：在钩子外异步补发一次锁定键切换，避免在低级钩子回调内重入 SendInput。
    Tap(u16),
    /// 仅用于钩子外记录被拦截的外部/模拟锁定键事件，避免在低级钩子回调内写日志耗时。
    LogBlocked(&'static str, u16),
}

fn hook_now_ms() -> u32 {
    let start = HOOK_CLOCK_START.get_or_init(Instant::now);
    start.elapsed().as_millis() as u32
}

/// 保存 AppHandle 并安装一次键盘钩子（带消息循环的专用线程）。
pub fn init(app: AppHandle) {
    let _ = APP.set(app);
    let _ = BINDING_PROFILE_IDS.set(RwLock::new(Vec::new()));
    let _ = HOOK_CLOCK_START.get_or_init(Instant::now);
    if HOOK_INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }

    // 发送线程：把钩子信号转成前端事件。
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
        let mut start_cancellations: [Option<(
            u32,
            u32,
            Arc<crate::application::dictation::StartCancellation>,
        )>; MAX_DICTATION_BINDINGS] = std::array::from_fn(|_| None);
        while let Ok(signal) = press_rx.recv() {
            match signal {
                PressSignal::Start {
                    hotkey,
                    delay_ms,
                    mask_modifier,
                } => {
                    if let Some(cancellation) =
                        emit_press_start(hotkey, delay_ms, mask_modifier)
                    {
                        start_cancellations[hotkey.slot as usize] = Some((
                            hotkey.sequence,
                            hotkey.generation,
                            cancellation,
                        ));
                    }
                }
                PressSignal::End { hotkey } => {
                    let slot = hotkey.slot as usize;
                    if slot < MAX_DICTATION_BINDINGS
                        && start_cancellations[slot].as_ref().is_some_and(
                            |(sequence, generation, _)| {
                                *sequence == hotkey.sequence && *generation == hotkey.generation
                            },
                        )
                    {
                        start_cancellations[slot] = None;
                    }
                    emit_press_end(hotkey);
                }
                PressSignal::QuickRelease { hotkey, vk } => {
                    let slot = hotkey.slot as usize;
                    let cancellation = if slot < MAX_DICTATION_BINDINGS
                        && start_cancellations[slot].as_ref().is_some_and(
                            |(sequence, generation, _)| {
                                *sequence == hotkey.sequence && *generation == hotkey.generation
                            },
                        )
                    {
                        start_cancellations[slot]
                            .take()
                            .map(|(_, _, cancellation)| cancellation)
                    } else {
                        None
                    };
                    // 回答窗的语音追问仍由松开键发送，不补发导航键。
                    if cancellation.as_ref().is_some_and(|c| c.follow_up) {
                        emit_press_end(hotkey);
                        continue;
                    }
                    let started = cancellation
                        .as_ref()
                        .is_some_and(|cancellation| cancellation.cancel());
                    if HOTKEY_GENERATION.load(Ordering::SeqCst) == hotkey.generation {
                        if started {
                            if let Some(cancellation) = cancellation {
                                emit_cancel_started(cancellation);
                            }
                        }
                        emit_replay_mouse_side_button(vk);
                    }
                }
            }
        }
    });

    let (cancel_tx, cancel_rx) = channel::<()>();
    let _ = CANCEL_TX.set(Mutex::new(cancel_tx));
    std::thread::spawn(move || {
        while cancel_rx.recv().is_ok() {
            emit_cancel();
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
                    action,
                    sequence,
                    delay_ms,
                    press_hold,
                    mask_modifier,
                } => emit_assistant_press(
                    slot,
                    action,
                    sequence,
                    delay_ms,
                    press_hold,
                    mask_modifier,
                ),
                AssistantSignal::Release { action } => emit_assistant_release(action),
            }
        }
    });

    let (capture_tx, capture_rx) = channel::<(u16, bool, u8)>();
    let _ = CAPTURE_TX.set(Mutex::new(capture_tx));
    std::thread::spawn(move || {
        while let Ok((vk, down, mods)) = capture_rx.recv() {
            emit_capture_lock_key(vk, down, mods);
        }
    });

    let (context_debug_tx, context_debug_rx) = channel::<()>();
    let _ = CONTEXT_DEBUG_TX.set(Mutex::new(context_debug_tx));
    std::thread::spawn(move || {
        while context_debug_rx.recv().is_ok() {
            emit_context_debug_capture();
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
                    crate::dlog!("[hotkey] 已拦截锁定键 ({reason}, vk={vk:#04x})");
                }
            }
        }
    });

    let (mouse_side_button_tx, mouse_side_button_rx) = channel::<u16>();
    let _ = MOUSE_SIDE_BUTTON_TX.set(Mutex::new(mouse_side_button_tx));
    std::thread::spawn(move || {
        while let Ok(vk) = mouse_side_button_rx.recv() {
            unsafe { replay_mouse_side_button(vk) };
        }
    });

    // 钩子线程（带消息循环）。提升线程优先级，避免编译/测试等 CPU 峰值下回调超过
    // Windows LowLevelHooksTimeout 导致单次按键穿透并意外切换大写锁定。
    std::thread::spawn(|| unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let hook = match SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(keyboard_hook_proc),
            HINSTANCE::default(),
            0,
        ) {
            Ok(h) => h,
            Err(e) => {
                HOOK_INSTALLED.store(false, Ordering::SeqCst);
                crate::dlog!("[hotkey] SetWindowsHookExW 失败: {e}");
                if let Some(app) = APP.get() {
                    let _ = app.emit(
                        "dictation-shortcut-error",
                        json!({ "message": format!("安装键盘钩子失败: {e}"), "key_code": "" }),
                    );
                }
                return;
            }
        };
        let _ = hook; // 进程存活期间一直挂着，无需主动卸载。
        crate::dlog!("[hotkey] 键盘钩子已安装");

        let mouse_hook = match SetWindowsHookExW(
            WH_MOUSE_LL,
            Some(mouse_hook_proc),
            HINSTANCE::default(),
            0,
        ) {
            Ok(h) => {
                crate::dlog!("[hotkey] 鼠标侧键钩子已安装");
                Some(h)
            }
            Err(e) => {
                crate::dlog!("[hotkey] 安装鼠标侧键钩子失败（键盘快捷键不受影响）: {e}");
                None
            }
        };
        let _ = mouse_hook;

        // WH_KEYBOARD_LL 要求安装线程有消息循环来分发钩子回调。
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}

/// 钩子回调里调用：发一个非阻塞信号给发送线程。
fn signal_toggle(signal: HotkeySignal, delay_ms: u32, mask_modifier: bool) {
    if let Some(lock) = TOGGLE_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send((signal, delay_ms, mask_modifier));
        }
    }
}

fn signal_press_start(hotkey: HotkeySignal, delay_ms: u32, mask_modifier: bool) {
    if let Some(lock) = PRESS_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(PressSignal::Start {
                hotkey,
                delay_ms,
                mask_modifier,
            });
        }
    }
}

fn signal_press_end(hotkey: HotkeySignal) {
    if let Some(lock) = PRESS_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(PressSignal::End { hotkey });
        }
    }
}

fn signal_quick_release(hotkey: HotkeySignal, vk: u16) {
    if let Some(lock) = PRESS_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(PressSignal::QuickRelease { hotkey, vk });
        }
    }
}

fn signal_cancel() {
    if let Some(lock) = CANCEL_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(());
        }
    }
}

fn signal_replay_mouse_side_button(vk: u16) {
    if let Some(lock) = MOUSE_SIDE_BUTTON_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(vk);
        }
    }
}

/// 字幕热键当前是否由全局键盘钩子接管。
/// 接管了就不需要前端的焦点兜底，否则同一次按键会 toggle 两次。
pub fn subtitle_hotkey_registered() -> bool {
    SUB_TARGET_VK.load(Ordering::SeqCst) != 0
}

fn signal_subtitle_toggle(sequence: u32, delay_ms: u32, mask_modifier: bool) {
    if let Some(lock) = SUB_TOGGLE_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send((sequence, delay_ms, mask_modifier));
        }
    }
}

fn signal_assistant_press(
    slot: usize,
    action: crate::application::assistant::AssistantAction,
    sequence: u32,
    delay_ms: u32,
    press_hold: bool,
    mask_modifier: bool,
) {
    if let Some(lock) = ASSISTANT_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(AssistantSignal::Press {
                slot: slot as u8,
                action,
                sequence,
                delay_ms,
                press_hold,
                mask_modifier,
            });
        }
    }
}

fn signal_assistant_release(action: crate::application::assistant::AssistantAction) {
    if let Some(lock) = ASSISTANT_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(AssistantSignal::Release { action });
        }
    }
}

fn signal_context_debug_capture() {
    if let Some(lock) = CONTEXT_DEBUG_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send(());
        }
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

pub fn set_context_debug_active(active: bool) -> Result<(), String> {
    CONTEXT_DEBUG_ACTIVE.store(active, Ordering::SeqCst);
    CONTEXT_DEBUG_TRIGGERED.store(false, Ordering::SeqCst);
    Ok(())
}

/// 原子替换全部听写快捷键。低级钩子只读固定槽位，不获取任何锁。
pub fn set_hotkeys(bindings: &[HotkeyBinding]) -> Result<(), String> {
    if bindings.len() > MAX_DICTATION_BINDINGS {
        return Err(format!("语音输入快捷键不能超过 {MAX_DICTATION_BINDINGS} 个"));
    }
    let generation = HOTKEY_GENERATION
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1);
    for slot in 0..MAX_DICTATION_BINDINGS {
        TARGET_VKS[slot].store(0, Ordering::SeqCst);
        TARGET_MODS[slot].store(0, Ordering::SeqCst);
        BINDING_PRESS_HOLD[slot].store(false, Ordering::SeqCst);
        BINDING_SHORT_PRESS_MS[slot].store(0, Ordering::SeqCst);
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
        BINDING_SHORT_PRESS_MS[slot]
            .store(binding.short_press_ms, Ordering::SeqCst);
        TARGET_VKS[slot].store(binding.vk, Ordering::SeqCst);
        if is_lock_key(binding.vk) && !binding.press_hold_mode {
            signal_lock_key(LockKeyCommand::ForceOff(binding.vk));
        }
    }
    refresh_capslock_mod_active();
    crate::dlog!(
        "[hotkey] 已应用 {} 个听写快捷键，generation={generation}",
        bindings.len()
    );
    Ok(())
}

/// 设置实时字幕专用热键（与语音输入完全独立）。
pub fn set_subtitle_hotkey(vk: u16, mods: u8) -> Result<(), String> {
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

/// 清除实时字幕热键（恢复未设置状态）。
pub fn clear_subtitle_hotkey() {
    SUB_TARGET_VK.store(0, Ordering::SeqCst);
    SUB_TARGET_MODS.store(0, Ordering::SeqCst);
    SUB_TRIGGERED.store(false, Ordering::SeqCst);
    SUB_SEQUENCE.fetch_add(1, Ordering::SeqCst);
    refresh_capslock_mod_active();
}

/// 原子替换全部智能助手快捷键（翻译输入 / 选区编辑 / 语音问答）。
pub(crate) fn set_assistant_hotkeys(bindings: &[AssistantHotkeyBinding]) -> Result<(), String> {
    for slot in 0..MAX_ASSISTANT_BINDINGS {
        ASSISTANT_VKS[slot].store(0, Ordering::SeqCst);
        ASSISTANT_MODS[slot].store(0, Ordering::SeqCst);
        ASSISTANT_PRESS_HOLD[slot].store(false, Ordering::SeqCst);
        ASSISTANT_TRIGGERED[slot].store(false, Ordering::SeqCst);
        ASSISTANT_PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
        ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
    }
    for binding in bindings {
        let slot = assistant_slot(binding.action);
        ASSISTANT_MODS[slot].store(binding.mods, Ordering::SeqCst);
        ASSISTANT_PRESS_HOLD[slot].store(binding.press_hold_mode, Ordering::SeqCst);
        ASSISTANT_VKS[slot].store(binding.vk, Ordering::SeqCst);
        if is_lock_key(binding.vk) && !binding.press_hold_mode {
            signal_lock_key(LockKeyCommand::ForceOff(binding.vk));
        }
    }
    refresh_capslock_mod_active();
    crate::dlog!("[hotkey] 已应用 {} 个智能助手快捷键", bindings.len());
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

/// 前端“设置快捷键”界面开始/结束等待按键时调用。开启期间锁定键一律被钩子吞掉，
/// 只上报按了哪个键，不会真的切换大小写/NumLock/ScrollLock。
pub fn set_capturing(active: bool) {
    CAPTURING.store(active, Ordering::SeqCst);
    CAPSLOCK_HELD.store(false, Ordering::SeqCst);
    CAPSLOCK_CHORD_USED.store(false, Ordering::SeqCst);
    if !active {
        CAPTURING_CAPS_HELD.store(false, Ordering::SeqCst);
        CAPTURING_RWIN_HELD.store(false, Ordering::SeqCst);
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
    (0x7C..=0x87).contains(&vk) // F13..=F24
}

/// 耳机/外设媒体键、功能键、鼠标键以及软件映射注入的按键常在 0~5ms 内成对上报按下与抬起，
/// 不能套用 15ms 防抖，否则蓝牙耳机按钮或罗技 Logi Options+ 映射按键会被误判为模拟点击并丢弃。
fn is_instant_trigger_key(vk: u16) -> bool {
    is_mouse_button(vk)
        || is_media_key(vk)
        || is_volume_key(vk)
        || is_browser_or_launch_key(vk)
        || is_extended_function_key(vk)
}

/// 录入快捷键时由钩子直接拦截并上报的非锁定键：
/// 避免触发系统截图、计算器、右键菜单、浏览器刷新/后退、音量/媒体控制，
/// 并确保 Logi Options+ 等外设软件映射出的 F13~F24 也能稳定录进 WebView。
fn is_capture_intercepted_key(vk: u16) -> bool {
    is_media_key(vk)
        || is_volume_key(vk)
        || is_browser_or_launch_key(vk)
        || is_extended_function_key(vk)
        || vk == 0x2C // PrintScreen
        || vk == VK_APPS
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

fn is_rejected_synthetic_tap(vk: u16, is_injected: bool, down_time: u32, up_time: u32) -> bool {
    !is_instant_trigger_key(vk) && !is_injected && is_synthetic_tap(down_time, up_time)
}

/// 当前锁定键是否已被非长按快捷键（或 CapsLock 修饰模式、快捷键录入）接管，需要禁止其切出锁定状态。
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

/// 锁定键当前是否处于开启（toggle 位）。
fn lock_is_on(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) & 0x0001) != 0 }
}

/// 模拟敲一下某键（带 `INTERNAL_EXTRA_INFO`，会被本钩子识别为内部注入并放行）。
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
    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

unsafe fn replay_mouse_side_button(vk: u16) {
    let xbutton = if vk == VK_XBUTTON2 { XBUTTON2 } else { XBUTTON1 };
    let input = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: u32::from(xbutton),
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INTERNAL_EXTRA_INFO,
            },
        },
    };
    let inputs = [input(MOUSEEVENTF_XDOWN), input(MOUSEEVENTF_XUP)];
    let size = std::mem::size_of::<INPUT>() as i32;
    let sent = SendInput(&inputs, size);
    if sent != 2 {
        if sent == 1 {
            SendInput(&inputs[1..], size);
        }
        crate::dlog!("[hotkey] 侧键补发未完整送达 (vk={vk}, sent={sent})");
    }
}

/// 未分配的虚拟键，前台程序收到也不会做任何事。
const VK_MASK: u16 = 0xE8;

/// 系统热键会吞掉主键，前台程序只看到 Alt 或 Win 被单独按下又松开：Alt 会打开菜单栏，
/// 随后模拟的粘贴键被菜单吃掉。在修饰键还按着时补一个无意义的按键，松开就不再算单独按下。
pub(crate) fn mask_modifier_release() {
    unsafe { tap_key(VK_MASK) };
}

/// 如果锁定键当前是开启状态，强制关掉。返回是否实际发出了关闭按键。
fn force_lock_off(vk: u16) -> bool {
    if lock_is_on(vk) {
        unsafe { tap_key(vk) };
        crate::dlog!("[hotkey] 已强制关闭锁定键 vk={vk:#04x}");
        return true;
    }
    false
}

/// 按住时长短于人手可能达到的下限，说明是程序模拟的点击。`time` 为系统毫秒时间戳，会回绕。
fn is_synthetic_tap(down_time: u32, up_time: u32) -> bool {
    up_time.wrapping_sub(down_time) < MIN_HUMAN_PRESS_MS
}

fn is_short_press_cancel(
    vk: u16,
    threshold_ms: u32,
    has_paired_toggle: bool,
    stops_active: bool,
    down_time: u32,
    up_time: u32,
) -> bool {
    matches!(vk, VK_XBUTTON1 | VK_XBUTTON2)
        && !has_paired_toggle
        && !stops_active
        && up_time.wrapping_sub(down_time) < threshold_ms
}

fn key_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

/// Ctrl、Shift、Alt、Win 是否有任一还按着。
pub(crate) fn modifier_held() -> bool {
    [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
        .iter()
        .any(|vk| key_down(vk.0))
}

fn modifiers_match(mods: u8) -> bool {
    modifiers_match_for_vk(mods, 0)
}

fn needs_modifier_mask(mods: u8) -> bool {
    (mods & (MOD_ALT | MOD_WIN)) != 0
}

fn needs_modifier_mask_for_vk(mods: u8, vk: u16) -> bool {
    needs_modifier_mask(mods) || vk == VK_RMENU.0 || vk == VK_RWIN.0
}

fn current_capture_mods(vk: u16) -> u8 {
    let mut mods = 0;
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
    // 单独绑定右 Alt（VK_RMENU）时，按下它自身会让 VK_MENU 为真，只看左 Alt 才不会误判。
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
    crate::dlog!("[hotkey] 触发 toggle (slot={})", signal.slot);
    if let (Some(app), Some(profile_id)) = (APP.get(), profile_for_signal(signal)) {
        crate::application::dictation::request_toggle_with_profile(app.clone(), profile_id);
    }
}

fn press_hold_delay_ms(vk: u16, mods: u8, has_paired_toggle: bool) -> u32 {
    if has_paired_toggle || (is_lock_key(vk) && mods == 0) {
        PRESS_HOLD_START_MS.load(Ordering::SeqCst)
    } else {
        MIN_HUMAN_PRESS_MS
    }
}

fn emit_press_start(
    signal: HotkeySignal,
    delay_ms: u32,
    mask_modifier: bool,
) -> Option<Arc<crate::application::dictation::StartCancellation>> {
    if delay_ms > 0 {
        std::thread::sleep(Duration::from_millis(u64::from(delay_ms)));
    }
    let slot = signal.slot as usize;
    if !press_still_current(signal) || !TRIGGERED[slot].load(Ordering::SeqCst) {
        return None;
    }
    PRESS_HOLD_STARTED[slot].store(true, Ordering::SeqCst);
    if mask_modifier {
        mask_modifier_release();
    }
    crate::dlog!("[hotkey] 触发长按开始 (slot={slot})");
    if let (Some(app), Some(profile_id)) = (APP.get(), profile_for_signal(signal)) {
        if !matches!(TARGET_VKS[slot].load(Ordering::SeqCst), VK_XBUTTON1 | VK_XBUTTON2)
            || BINDING_SHORT_PRESS_MS[slot].load(Ordering::SeqCst) == 0
        {
            crate::application::dictation::request_toggle_with_profile(app.clone(), profile_id);
            return None;
        }
        let cancellation = Arc::new(crate::application::dictation::StartCancellation::new(
            crate::desktop::native_answer::hotkey_follows_up(),
        ));
        crate::application::dictation::request_start_with_profile_guarded(
            app.clone(),
            profile_id,
            cancellation.clone(),
        );
        return Some(cancellation);
    }
    None
}

fn emit_press_end(signal: HotkeySignal) {
    // 结束信号只随快捷键变更作废：同一键在信号排队期间再次按下，上一次的结束仍须送达。
    if HOTKEY_GENERATION.load(Ordering::SeqCst) == signal.generation {
        crate::dlog!("[hotkey] 触发长按结束 (slot={})", signal.slot);
        let Some(app) = APP.get() else { return };
        crate::application::dictation::request_stop(app.clone());
    }
}

fn emit_cancel() {
    crate::dlog!("[hotkey] 触发速记取消");
    if let Some(app) = APP.get() {
        crate::application::dictation::request_cancel(app.clone());
    }
}

fn emit_cancel_started(cancellation: Arc<crate::application::dictation::StartCancellation>) {
    crate::dlog!("[hotkey] 短按取消本次听写");
    if let Some(app) = APP.get() {
        crate::application::dictation::request_cancel_started(app.clone(), cancellation);
    }
}

fn emit_replay_mouse_side_button(vk: u16) {
    crate::dlog!("[hotkey] 短按取消并补发鼠标侧键原功能");
    signal_replay_mouse_side_button(vk);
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
    crate::dlog!("[hotkey] 触发字幕 toggle");
    if let Some(app) = APP.get() {
        crate::application::subtitles::request_toggle(app.clone());
    }
}

fn emit_assistant_press(
    slot: u8,
    action: crate::application::assistant::AssistantAction,
    sequence: u32,
    delay_ms: u32,
    press_hold: bool,
    mask_modifier: bool,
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
    crate::dlog!("[hotkey] 触发智能助手 {:?} (press_hold={press_hold})", action);
    if let Some(app) = APP.get() {
        let target = crate::active_app_context::activation_target();
        crate::application::assistant::request_shortcut(app.clone(), action, target);
    }
}

fn emit_assistant_release(action: crate::application::assistant::AssistantAction) {
    crate::dlog!("[hotkey] 触发智能助手长按结束 {:?}", action);
    if let Some(app) = APP.get() {
        crate::application::assistant::request_shortcut_release(app.clone());
    }
}

fn emit_context_debug_capture() {
    if let Some(app) = APP.get() {
        crate::active_app_context::request_debug_capture(app.clone());
    }
}

fn emit_capture_lock_key(vk: u16, down: bool, mods: u8) {
    if let Some(app) = APP.get() {
        let _ = app.emit(
            "hotkey-capture-lock-key",
            json!({ "vk": vk, "down": down, "mods": mods }),
        );
    }
}

fn signal_capture_lock_key(vk: u16, down: bool, mods: u8) {
    if let Some(lock) = CAPTURE_TX.get() {
        if let Ok(tx) = lock.lock() {
            let _ = tx.send((vk, down, mods));
        }
    }
}

/// 命中 `CapsLock + 某键` 组合后调用：标记本次按住 CapsLock 已作为修饰键消费，
/// 并取消同一按住周期内尚未触发的独立 CapsLock 绑定。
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

/// 释放 CapsLock 时，若仍有带 `MOD_CAPSLOCK` 的长按绑定处于按下状态，一并结束。
fn release_active_capslock_press_hold(generation: u32, now_ms: u32) {
    for slot in 0..MAX_DICTATION_BINDINGS {
        let target_vk = TARGET_VKS[slot].load(Ordering::SeqCst);
        let mods = TARGET_MODS[slot].load(Ordering::SeqCst);
        if target_vk == 0
            || (mods & MOD_CAPSLOCK) == 0
            || !BINDING_PRESS_HOLD[slot].load(Ordering::SeqCst)
            || !TRIGGERED[slot].load(Ordering::SeqCst)
        {
            continue;
        }
        // 侧键的短按时长以自己的抬起为准。配对单击和停止已有听写仍按组合键处理。
        if matches!(target_vk, VK_XBUTTON1 | VK_XBUTTON2)
            && BINDING_SHORT_PRESS_MS[slot].load(Ordering::SeqCst) > 0
            && !PRESS_STOPS_ACTIVE[slot].load(Ordering::SeqCst)
            && !(0..MAX_DICTATION_BINDINGS).any(|other| {
                TARGET_VKS[other].load(Ordering::SeqCst) == target_vk
                    && TARGET_MODS[other].load(Ordering::SeqCst) == mods
                    && !BINDING_PRESS_HOLD[other].load(Ordering::SeqCst)
                    && TRIGGERED[other].load(Ordering::SeqCst)
            })
        {
            continue;
        }
        if !TRIGGERED[slot].swap(false, Ordering::SeqCst) {
            continue;
        }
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
            if let Some(action) = assistant_action_for_slot(slot) {
                signal_assistant_release(action);
            }
        } else {
            ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// 当至少存在一条 `CapsLock + X` 组合绑定时，统一管理物理 CapsLock 的按下/抬起：
/// - 按住 CapsLock 并配合其他键：充当修饰键，不触发单键 CapsLock，也不切换大小写；
/// - 单独轻按 CapsLock 并松开：若绑定了独立 CapsLock 快捷键则照常触发，否则补发一次系统切换大小写。
fn handle_capslock_modifier_key(is_down: bool, is_up: bool, now_ms: u32, generation: u32) {
    if is_down {
        if CAPSLOCK_HELD.swap(true, Ordering::SeqCst) {
            return;
        }
        CAPSLOCK_CHORD_USED.store(false, Ordering::SeqCst);
        CAPSLOCK_DOWN_TIME.store(now_ms, Ordering::SeqCst);

        // 检查独立 CapsLock 绑定：单击类延迟到松开再触发，长按类延后 260ms 以便留出按组合键的窗口。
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
                    if let Some(action) = assistant_action_for_slot(slot) {
                        signal_assistant_press(
                            slot,
                            action,
                            sequence,
                            PRESS_HOLD_START_MS.load(Ordering::SeqCst),
                            true,
                            needs_modifier_mask(mods),
                        );
                    }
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
        // 清理尚未触发的独立 CapsLock 标记；若此前已进入独立 CapsLock 长按，则随松手正常结束。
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
                    if let Some(action) = assistant_action_for_slot(slot) {
                        signal_assistant_release(action);
                    }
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
                if let Some(action) = assistant_action_for_slot(slot) {
                    signal_assistant_release(action);
                }
            } else {
                ASSISTANT_SEQUENCE[slot].fetch_add(1, Ordering::SeqCst);
                if mods == 0 {
                    signal_lock_key(LockKeyCommand::Tap(VK_CAPITAL));
                    tapped_system_caps = true;
                }
            }
        } else if let Some(action) = assistant_action_for_slot(slot) {
            let sequence = ASSISTANT_SEQUENCE[slot]
                .fetch_add(1, Ordering::SeqCst)
                .wrapping_add(1);
            signal_assistant_press(
                slot,
                action,
                sequence,
                0,
                false,
                needs_modifier_mask(mods),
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
        // 未绑定独立 CapsLock 快捷键时，单独短按仍保留系统原本的大小写切换。
        signal_lock_key(LockKeyCommand::Tap(VK_CAPITAL));
        tapped_system_caps = true;
    }

    if !tapped_system_caps {
        signal_lock_key(LockKeyCommand::ForceOff(VK_CAPITAL));
    }
}

/// 判断外部程序注入的锁定键（`LLKHF_INJECTED`）是否应被吞掉。
/// - 带 `INTERNAL_EXTRA_INFO` 的是本应用自行发出的按键，始终放行；
/// - 其余来源注入的受控锁定键直接吞掉，避免外部程序翻开大写锁定或数字/滚动锁定。
fn should_swallow_injected_key(vk: u16, extra_info: usize) -> bool {
    extra_info != INTERNAL_EXTRA_INFO && has_suppressed_lock_binding(vk)
}

unsafe extern "system" fn keyboard_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let vk = normalize_hook_vk(kb.vkCode as u16, kb.flags.0);
        let message = wparam.0 as u32;
        let is_down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let is_up = message == WM_KEYUP || message == WM_SYSKEYUP;
        let is_injected = (kb.flags.0 & LLKHF_INJECTED.0) != 0;

        // 注入按键分级处理：
        // - 本应用自行注入的按键（粘贴/补发/掩码/enigo 键入，均携带 INTERNAL_EXTRA_INFO）一律放行且不触发热键；
        // - 外部程序注入的锁定键不触发热键，受控时拦截并关闭锁定状态；
        // - 其余外部软件注入的非锁定键（如 Logi Options+、G HUB、Stream Deck、脚踏板映射的
        //   F13~F24 / 媒体键 / 自定义组合键）继续进入录制与全局热键匹配。
        if is_injected {
            if kb.dwExtraInfo == INTERNAL_EXTRA_INFO {
                return CallNextHookEx(None, code, wparam, lparam);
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
                return CallNextHookEx(None, code, wparam, lparam);
            }
        }

        // 正在设置快捷键：锁定键、右 Win 与系统特殊键（媒体/音量/浏览器/应用/PrtSc/Menu/F13~F24）
        // 一律由钩子吞掉并附带修饰键快照上报，避免触发系统副作用或 WebView 丢事件。
        if CAPTURING.load(Ordering::SeqCst) {
            if is_lock_key(vk) {
                let mods = current_capture_mods(vk);
                if vk == VK_CAPITAL {
                    if is_down {
                        if !CAPTURING_CAPS_HELD.swap(true, Ordering::SeqCst) {
                            signal_capture_lock_key(vk, true, mods);
                        }
                    } else if is_up {
                        CAPTURING_CAPS_HELD.store(false, Ordering::SeqCst);
                        signal_capture_lock_key(vk, false, mods);
                        signal_lock_key(LockKeyCommand::ForceOff(vk));
                    }
                } else if is_down {
                    signal_capture_lock_key(vk, true, mods);
                } else if is_up {
                    signal_lock_key(LockKeyCommand::ForceOff(vk));
                }
                return LRESULT(1);
            }
            if vk == VK_RWIN.0 {
                let mods = current_capture_mods(vk);
                if is_down {
                    set_swallowed_key(vk);
                    if !CAPTURING_RWIN_HELD.swap(true, Ordering::SeqCst) {
                        signal_capture_lock_key(vk, true, mods);
                    }
                } else if is_up {
                    clear_swallowed_key(vk);
                    CAPTURING_RWIN_HELD.store(false, Ordering::SeqCst);
                    signal_capture_lock_key(vk, false, mods);
                }
                return LRESULT(1);
            }
            if is_capture_intercepted_key(vk) {
                if is_down {
                    set_swallowed_key(vk);
                    signal_capture_lock_key(vk, true, current_capture_mods(vk));
                } else if is_up {
                    clear_swallowed_key(vk);
                }
                return LRESULT(1);
            }
            if is_up && clear_swallowed_key(vk) {
                return LRESULT(1);
            }
            return CallNextHookEx(None, code, wparam, lparam);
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

        if CONTEXT_DEBUG_ACTIVE.load(Ordering::SeqCst) && vk == CONTEXT_DEBUG_VK {
            if is_down && modifiers_match(CONTEXT_DEBUG_MODS) {
                if !CONTEXT_DEBUG_TRIGGERED.swap(true, Ordering::SeqCst) {
                    signal_context_debug_capture();
                }
                return LRESULT(1);
            }
            if is_up && CONTEXT_DEBUG_TRIGGERED.swap(false, Ordering::SeqCst) {
                return LRESULT(1);
            }
        }

        let now_ms = hook_now_ms();
        let generation = HOTKEY_GENERATION.load(Ordering::SeqCst);

        // CapsLock 修饰键总控分支：独立接管物理 CapsLock 的按下/抬起与组合共存。
        if vk == VK_CAPITAL && CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst) {
            handle_capslock_modifier_key(is_down, is_up, now_ms, generation);
            return LRESULT(1);
        }

        if handle_binding_event(vk, is_down, is_up, now_ms, generation, is_injected) {
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 低级鼠标钩子：仅在鼠标中键与侧键（Middle / X1 / X2）按下或松开时介入，其余鼠标移动与左右键点击零开销直通。
unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let msg = wparam.0 as u32;
        if matches!(
            msg,
            WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP
        ) {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if ms.dwExtraInfo & 0xFFFF_FFFF == INTERNAL_EXTRA_INFO {
                return CallNextHookEx(None, code, wparam, lparam);
            }
        }
        let parsed = match msg {
            WM_MBUTTONDOWN => Some((VK_MBUTTON, true, false)),
            WM_MBUTTONUP => Some((VK_MBUTTON, false, true)),
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
                let xbutton = ((ms.mouseData >> 16) & 0xFFFF) as u16;
                let vk = match xbutton {
                    1 => VK_XBUTTON1,
                    2 => VK_XBUTTON2,
                    _ => 0,
                };
                if vk != 0 {
                    Some((vk, msg == WM_XBUTTONDOWN, msg == WM_XBUTTONUP))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((vk, is_down, is_up)) = parsed {
            if CAPTURING.load(Ordering::SeqCst) {
                if is_down {
                    set_swallowed_key(vk);
                    signal_capture_lock_key(vk, true, current_capture_mods(vk));
                } else if is_up {
                    clear_swallowed_key(vk);
                }
                return LRESULT(1);
            }
            let now_ms = hook_now_ms();
            let generation = HOTKEY_GENERATION.load(Ordering::SeqCst);
            if handle_binding_event(vk, is_down, is_up, now_ms, generation, false) {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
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
                    // 同一组合的短按与长按共存时，短按延迟到释放再触发。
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
                let down_time = PRESS_DOWN_TIME[slot].load(Ordering::SeqCst);
                if is_short_press_cancel(
                    vk,
                    BINDING_SHORT_PRESS_MS[slot].load(Ordering::SeqCst),
                    paired_toggle.is_some(),
                    stops_active,
                    down_time,
                    now_ms,
                ) {
                    PRESS_HOLD_STARTED[slot].store(false, Ordering::SeqCst);
                    signal_quick_release(
                        HotkeySignal {
                            slot: slot as u8,
                            generation,
                            sequence: PRESS_SEQUENCE[slot].load(Ordering::SeqCst),
                        },
                        vk,
                    );
                    continue;
                }
                if is_rejected_synthetic_tap(
                    vk,
                    is_injected,
                    down_time,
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
                        },
                        0,
                        needs_modifier_mask_for_vk(mods, vk),
                    );
                } else if is_lock_key(vk) && mods == 0 {
                    // 无修饰键纯长按模式下的真实短按：保留锁定键原有功能，异步补发避免在钩子里重入。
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

        // 智能助手快捷键（翻译输入 / 选区编辑 / 语音问答），统一由低级钩子接管。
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
                        if let Some(action) = assistant_action_for_slot(slot) {
                            signal_assistant_press(
                                slot,
                                action,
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
                            );
                        }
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
                        if let Some(action) = assistant_action_for_slot(slot) {
                            signal_assistant_release(action);
                        }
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

        // 所有子系统都检查完后，若该锁定键已被任意绑定接管但本次修饰键未命中，仍需吞掉以防切换锁定状态。
        if matched_lock_key {
            if is_up && suppressed_lock_key {
                signal_lock_key(LockKeyCommand::ForceOff(vk));
            }
            return true;
        }

        // 未命中新热键：若当前键正处于长按录音中（例如用户先松开了修饰键），继续吞掉自动连发避免漏字；
        // 否则按下时清掉可能因 UAC/锁屏残留的吞键标记，抬起时成对吞掉先前吞过的按键。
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

/// 把浏览器 KeyboardEvent.code 映射为 Windows 虚拟键码。
pub fn code_to_vk(code: &str) -> Option<u16> {
    // 字母 KeyA..KeyZ
    if let Some(rest) = code.strip_prefix("Key") {
        let bytes = rest.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_uppercase() {
            return Some(bytes[0] as u16); // 'A'(0x41)..'Z'(0x5A)
        }
    }
    // 数字 Digit0..Digit9
    if let Some(rest) = code.strip_prefix("Digit") {
        let bytes = rest.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_digit() {
            return Some(bytes[0] as u16); // '0'(0x30)..'9'(0x39)
        }
    }
    // 小键盘数字 Numpad0..Numpad9
    if let Some(rest) = code.strip_prefix("Numpad") {
        let bytes = rest.as_bytes();
        if bytes.len() == 1 && bytes[0].is_ascii_digit() {
            return Some(0x60 + u16::from(bytes[0] - b'0'));
        }
    }
    // 功能键 F1..F24
    if let Some(rest) = code.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u16>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + (n - 1)); // VK_F1 = 0x70
            }
        }
    }
    let vk = match code {
        "MouseMiddle" => VK_MBUTTON,
        "MouseX1" => VK_XBUTTON1,
        "MouseX2" => VK_XBUTTON2,
        "CapsLock" => 0x14,
        "AltRight" => VK_RMENU.0,
        "ControlRight" => VK_RCONTROL.0,
        "ShiftRight" => VK_RSHIFT.0,
        "MetaRight" => VK_RWIN.0,
        "ContextMenu" => VK_APPS,
        "Space" => 0x20,
        "Enter" => 0x0D,
        "NumpadEnter" => VK_NUMPAD_ENTER,
        "Tab" => 0x09,
        "Backspace" => 0x08,
        "Backquote" => 0xC0,
        "Backslash" => 0xDC,
        "IntlBackslash" => VK_OEM_102,
        "Minus" => 0xBD,
        "Equal" => 0xBB,
        "BracketLeft" => 0xDB,
        "BracketRight" => 0xDD,
        "Semicolon" => 0xBA,
        "Quote" => 0xDE,
        "Comma" => 0xBC,
        "Period" => 0xBE,
        "Slash" => 0xBF,
        "ArrowLeft" => 0x25,
        "ArrowUp" => 0x26,
        "ArrowRight" => 0x27,
        "ArrowDown" => 0x28,
        "Insert" => 0x2D,
        "Delete" => 0x2E,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "NumLock" => 0x90,
        "ScrollLock" => 0x91,
        "Pause" => 0x13,
        "PrintScreen" => 0x2C,
        "NumpadMultiply" => 0x6A,
        "NumpadAdd" => 0x6B,
        "NumpadSubtract" => 0x6D,
        "NumpadDecimal" => 0x6E,
        "NumpadDivide" => 0x6F,
        "BrowserBack" => VK_BROWSER_BACK,
        "BrowserForward" => VK_BROWSER_FORWARD,
        "BrowserRefresh" => VK_BROWSER_REFRESH,
        "BrowserStop" => VK_BROWSER_STOP,
        "BrowserSearch" => VK_BROWSER_SEARCH,
        "BrowserFavorites" => VK_BROWSER_FAVORITES,
        "BrowserHome" => VK_BROWSER_HOME,
        "AudioVolumeMute" => VK_VOLUME_MUTE,
        "AudioVolumeDown" => VK_VOLUME_DOWN,
        "AudioVolumeUp" => VK_VOLUME_UP,
        "MediaTrackNext" => VK_MEDIA_NEXT_TRACK,
        "MediaTrackPrevious" => VK_MEDIA_PREV_TRACK,
        "MediaStop" => VK_MEDIA_STOP,
        "MediaPlayPause" => VK_MEDIA_PLAY_PAUSE,
        "LaunchMail" => VK_LAUNCH_MAIL,
        "LaunchMediaPlayer" => VK_LAUNCH_MEDIA_SELECT,
        "LaunchApp1" => VK_LAUNCH_APP1,
        "LaunchApp2" => VK_LAUNCH_APP2,
        _ => return None,
    };
    Some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn code_to_vk_maps_onboarding_presets_and_extended_keys() {
        assert_eq!(code_to_vk("MouseMiddle"), Some(VK_MBUTTON));
        assert_eq!(code_to_vk("MouseX1"), Some(VK_XBUTTON1));
        assert_eq!(code_to_vk("MouseX2"), Some(VK_XBUTTON2));
        assert_eq!(code_to_vk("CapsLock"), Some(0x14));
        assert_eq!(code_to_vk("AltRight"), Some(VK_RMENU.0));
        assert_eq!(code_to_vk("ControlRight"), Some(VK_RCONTROL.0));
        assert_eq!(code_to_vk("ShiftRight"), Some(VK_RSHIFT.0));
        assert_eq!(code_to_vk("MetaRight"), Some(VK_RWIN.0));
        assert_eq!(code_to_vk("ContextMenu"), Some(VK_APPS));
        assert_eq!(code_to_vk("NumpadEnter"), Some(VK_NUMPAD_ENTER));
        assert_eq!(code_to_vk("IntlBackslash"), Some(VK_OEM_102));
        assert_eq!(code_to_vk("F8"), Some(0x77));
        assert_eq!(code_to_vk("F13"), Some(0x7C));
        assert_eq!(code_to_vk("F24"), Some(0x87));
        assert_eq!(code_to_vk("Numpad0"), Some(0x60));
        assert_eq!(code_to_vk("Numpad9"), Some(0x69));
        assert_eq!(code_to_vk("NumpadAdd"), Some(0x6B));
        assert_eq!(code_to_vk("NumpadDecimal"), Some(0x6E));
        assert_eq!(code_to_vk("NumpadDivide"), Some(0x6F));
        assert_eq!(code_to_vk("BrowserSearch"), Some(VK_BROWSER_SEARCH));
        assert_eq!(code_to_vk("AudioVolumeMute"), Some(VK_VOLUME_MUTE));
        assert_eq!(code_to_vk("MediaPlayPause"), Some(VK_MEDIA_PLAY_PAUSE));
        assert_eq!(code_to_vk("MediaStop"), Some(VK_MEDIA_STOP));
        assert_eq!(code_to_vk("MediaTrackNext"), Some(VK_MEDIA_NEXT_TRACK));
        assert_eq!(code_to_vk("MediaTrackPrevious"), Some(VK_MEDIA_PREV_TRACK));
        assert_eq!(code_to_vk("LaunchApp2"), Some(VK_LAUNCH_APP2));
    }

    #[test]
    fn peripheral_and_injected_keys_trigger_without_synthetic_tap_rejection() {
        assert_eq!(toggle_trigger_delay_ms(VK_MEDIA_PLAY_PAUSE, false), 0);
        assert_eq!(toggle_trigger_delay_ms(VK_MBUTTON, false), 0);
        assert_eq!(toggle_trigger_delay_ms(0x7C, false), 0); // F13
        assert_eq!(toggle_trigger_delay_ms(0x41, true), 0); // Logi Options+ 等外设软件映射注入
        assert_eq!(toggle_trigger_delay_ms(VK_CAPITAL, false), MIN_HUMAN_PRESS_MS);
        assert!(!is_rejected_synthetic_tap(VK_MEDIA_PLAY_PAUSE, false, 1000, 1001));
        assert!(!is_rejected_synthetic_tap(VK_MBUTTON, false, 1000, 1001));
        assert!(!is_rejected_synthetic_tap(0x7C, true, 1000, 1001));
        assert!(is_rejected_synthetic_tap(VK_CAPITAL, false, 1000, 1001));
    }

    #[test]
    fn numpad_enter_is_distinguished_from_main_enter_and_swallow_bitmap_covers_extended_vks() {
        let _guard = TEST_LOCK.lock().unwrap();
        assert_eq!(normalize_hook_vk(0x0D, 0), 0x0D);
        assert_eq!(normalize_hook_vk(0x0D, LLKHF_EXTENDED.0), VK_NUMPAD_ENTER);
        clear_swallowed_key(VK_NUMPAD_ENTER);
        set_swallowed_key(VK_NUMPAD_ENTER);
        assert!(clear_swallowed_key(VK_NUMPAD_ENTER));
        assert!(!clear_swallowed_key(VK_NUMPAD_ENTER));
    }

    #[test]
    fn multiple_bindings_replace_slots_and_advance_generation() {
        let _guard = TEST_LOCK.lock().unwrap();
        let before = HOTKEY_GENERATION.load(Ordering::SeqCst);
        set_hotkeys(&[
            HotkeyBinding {
                vk: 0x78,
                mods: MOD_CTRL,
                profile_id: None,
                press_hold_mode: false,
                short_press_ms: 0,
            },
            HotkeyBinding {
                vk: 0x79,
                mods: MOD_SHIFT,
                profile_id: Some("smart".into()),
                press_hold_mode: true,
                short_press_ms: 0,
            },
        ])
        .unwrap();
        assert_eq!(TARGET_VKS[0].load(Ordering::SeqCst), 0x78);
        assert_eq!(TARGET_VKS[1].load(Ordering::SeqCst), 0x79);
        assert_eq!(TARGET_MODS[1].load(Ordering::SeqCst), MOD_SHIFT);
        assert!(!BINDING_PRESS_HOLD[0].load(Ordering::SeqCst));
        assert!(BINDING_PRESS_HOLD[1].load(Ordering::SeqCst));
        assert_ne!(HOTKEY_GENERATION.load(Ordering::SeqCst), before);

        set_hotkeys(&[]).unwrap();
        assert_eq!(TARGET_VKS[0].load(Ordering::SeqCst), 0);
        assert_eq!(TARGET_VKS[1].load(Ordering::SeqCst), 0);
    }

    #[test]
    fn instant_release_is_synthetic_tap_including_timestamp_wraparound() {
        assert!(is_synthetic_tap(1000, 1001));
        assert!(!is_synthetic_tap(1000, 1060));
        assert!(is_synthetic_tap(u32::MAX - 2, 3));
    }

    #[test]
    fn binding_count_is_bounded_for_hook_safety() {
        let _guard = TEST_LOCK.lock().unwrap();
        let bindings = (0..=MAX_DICTATION_BINDINGS)
            .map(|index| HotkeyBinding {
                vk: 0x70 + index as u16,
                mods: 0,
                profile_id: None,
                press_hold_mode: false,
                short_press_ms: 0,
            })
            .collect::<Vec<_>>();
        assert!(set_hotkeys(&bindings).is_err());
    }

    #[test]
    fn external_injected_caps_lock_is_swallowed_only_when_suppressed() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_capturing(false);
        clear_subtitle_hotkey();
        // 纯长按模式允许短按切换大写，不拦截外部注入；单击模式拦截外部注入，但始终放行本模块内部注入。
        set_hotkeys(&[HotkeyBinding {
            vk: VK_CAPITAL,
            mods: 0,
            profile_id: None,
            press_hold_mode: true,
            short_press_ms: 0,
        }])
        .unwrap();
        assert!(!should_swallow_injected_key(VK_CAPITAL, 0));

        set_hotkeys(&[HotkeyBinding {
            vk: VK_CAPITAL,
            mods: 0,
            profile_id: None,
            press_hold_mode: false,
            short_press_ms: 0,
        }])
        .unwrap();
        assert!(should_swallow_injected_key(VK_CAPITAL, 0));
        assert!(!should_swallow_injected_key(VK_CAPITAL, INTERNAL_EXTRA_INFO));
        assert!(!should_swallow_injected_key(0x41, 0));

        set_hotkeys(&[]).unwrap();
        set_assistant_hotkeys(&[]).unwrap();
        assert!(!should_swallow_injected_key(VK_CAPITAL, 0));
    }

    #[test]
    fn capslock_modifier_tracks_active_state_and_cancels_pending_standalone() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_capturing(false);
        clear_subtitle_hotkey();
        set_hotkeys(&[]).unwrap();
        set_assistant_hotkeys(&[]).unwrap();
        assert!(!CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst));

        // 绑定独立 CapsLock 听写 + CapsLock+T 智能助手翻译。
        set_hotkeys(&[HotkeyBinding {
            vk: VK_CAPITAL,
            mods: 0,
            profile_id: None,
            press_hold_mode: false,
            short_press_ms: 0,
        }])
        .unwrap();
        set_assistant_hotkeys(&[AssistantHotkeyBinding {
            action: crate::application::assistant::AssistantAction::TranslateSpeech,
            vk: u16::from(b'T'),
            mods: MOD_CAPSLOCK,
            press_hold_mode: false,
        }])
        .unwrap();
        assert!(CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst));
        assert!(should_swallow_injected_key(VK_CAPITAL, 0));

        // 模拟按下 CapsLock 后命中 CapsLock+T：独立 CapsLock 绑定必须被取消。
        TRIGGERED[0].store(true, Ordering::SeqCst);
        let seq_before = PRESS_SEQUENCE[0].load(Ordering::SeqCst);
        mark_capslock_chord_used();
        assert!(CAPSLOCK_CHORD_USED.load(Ordering::SeqCst));
        assert!(!TRIGGERED[0].load(Ordering::SeqCst));
        assert_ne!(PRESS_SEQUENCE[0].load(Ordering::SeqCst), seq_before);

        // 清除所有 MOD_CAPSLOCK 绑定后自动退出 CapsLock 修饰模式。
        set_assistant_hotkeys(&[]).unwrap();
        assert!(!CAPSLOCK_MOD_ACTIVE.load(Ordering::SeqCst));
        set_hotkeys(&[]).unwrap();
    }

    #[test]
    fn swallowed_key_bitmap_pairs_down_and_up() {
        let _guard = TEST_LOCK.lock().unwrap();
        clear_swallowed_key(0x54);
        assert!(!clear_swallowed_key(0x54));
        set_swallowed_key(0x54);
        assert!(clear_swallowed_key(0x54));
        assert!(!clear_swallowed_key(0x54));
    }

    #[test]
    fn non_lock_unpaired_press_hold_starts_without_260ms_wait() {
        assert_eq!(press_hold_delay_ms(VK_RMENU.0, 0, false), MIN_HUMAN_PRESS_MS);
        assert_eq!(
            press_hold_delay_ms(0x78, MOD_CTRL, false),
            MIN_HUMAN_PRESS_MS
        );
        // 锁定键裸长按或同键并存单击仍需 260ms 区分短按与长按。
        assert_eq!(
            press_hold_delay_ms(VK_CAPITAL, 0, false),
            PRESS_HOLD_START_MS.load(Ordering::SeqCst)
        );
        assert_eq!(
            press_hold_delay_ms(VK_RMENU.0, 0, true),
            PRESS_HOLD_START_MS.load(Ordering::SeqCst)
        );
    }

    #[test]
    fn internal_extra_info_fits_low_level_mouse_hook_bits() {
        assert!(INTERNAL_EXTRA_INFO <= u32::MAX as usize);
    }

    #[test]
    fn capslock_release_leaves_short_press_decision_to_side_button() {
        let _guard = TEST_LOCK.lock().unwrap();
        for vk in [VK_XBUTTON1, VK_XBUTTON2] {
            for ms in [0, 500] {
                set_hotkeys(&[HotkeyBinding {
                    vk,
                    mods: MOD_CAPSLOCK,
                    profile_id: None,
                    press_hold_mode: true,
                    short_press_ms: ms,
                }]).unwrap();
                TRIGGERED[0].store(true, Ordering::SeqCst);
                PRESS_DOWN_TIME[0].store(1000, Ordering::SeqCst);
                release_active_capslock_press_hold(0, 1100);
                assert_eq!(TRIGGERED[0].load(Ordering::SeqCst), ms > 0);
            }
        }
        set_hotkeys(&[]).unwrap();
    }

    #[test]
    fn quick_release_requires_option_and_covers_both_side_buttons() {
        // 开关关闭时，短按侧键一律按原样走长按听写，不会取消。
        assert!(!is_short_press_cancel(VK_XBUTTON1, 0, false, false, 1000, 1200));
        assert!(!is_short_press_cancel(VK_XBUTTON2, 0, false, false, 1000, 1200));
        // 开关打开：X1 与 X2 的短按都取消并补发各自的原功能。
        assert!(is_short_press_cancel(VK_XBUTTON1, 500, false, false, 1000, 1499));
        assert!(is_short_press_cancel(VK_XBUTTON2, 500, false, false, 1000, 1499));
        // 满 500ms 视为长按，正常结束听写。
        assert!(!is_short_press_cancel(VK_XBUTTON1, 500, false, false, 1000, 1500));
        // 已有听写在进行中（短按用于停止）时不取消。
        assert!(!is_short_press_cancel(VK_XBUTTON1, 500, false, true, 1000, 1200));
        // 同一组合还有单击绑定时不抢它。
        assert!(!is_short_press_cancel(VK_XBUTTON1, 500, true, false, 1000, 1200));
        // 非侧键的绑定即使打开开关也不生效。
        assert!(!is_short_press_cancel(0x41, 500, false, false, 1000, 1200));
        assert!(is_short_press_cancel(VK_XBUTTON2, 650, false, false, 1000, 1649));
        assert!(!is_short_press_cancel(VK_XBUTTON2, 650, false, false, 1000, 1650));
        // 系统毫秒时间戳回绕。
        assert!(is_short_press_cancel(VK_XBUTTON1, 500, false, false, u32::MAX - 100, 300));
    }
}
