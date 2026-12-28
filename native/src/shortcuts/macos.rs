//! macOS 原生 Quartz EventTap 全局快捷键运行时：支持 Caps Lock（按一下）、Fn（按一下/按住）、
//! 鼠标中/侧键（X1-X4）、媒体键、听写期 Esc 取消及快捷键录制抓取，与主分支 `hotkey_portable.rs` 对齐。
use super::{
    MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN, ParsedShortcut, VK_ADD, VK_BACK, VK_CAPITAL, VK_DECIMAL,
    VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_HOME, VK_INSERT, VK_LEFT, VK_MAC_FN, VK_MULTIPLY,
    VK_NEXT, VK_NUMLOCK, VK_NUMPAD_ENTER, VK_NUMPAD_EQUAL, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4,
    VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_102, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD,
    VK_OEM_PLUS, VK_PAUSE, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT,
    VK_TAB, VK_UP, is_macos_media_key_vk, is_macos_mouse_button_vk, is_macos_native_tap_vk,
    validate_hold_support,
};
use nsh_core::platform::Os;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Clone, Debug)]
pub(super) enum TapEvent {
    CaptureKey { vk: u16, mods: u8 },
    ReleaseMouseCapture,
    ReleaseFnCapture,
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
}

#[derive(Clone, Debug)]
pub(super) struct TapDictationBinding {
    pub(super) vk: u16,
    pub(super) mods: u8,
    pub(super) profile_id: Option<String>,
    pub(super) press_hold_mode: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TapAssistantBinding {
    pub(super) slot: usize,
    pub(super) vk: u16,
    pub(super) mods: u8,
    pub(super) press_hold_mode: bool,
}

#[derive(Default)]
struct PressState {
    pressed: AtomicBool,
    started: AtomicBool,
    stop_on_release: AtomicBool,
    sequence: AtomicU32,
}

#[derive(Clone)]
struct DictationGroup {
    vk: u16,
    mods: u8,
    toggle_profile_id: Option<Option<String>>,
    press_hold_profile_id: Option<Option<String>>,
    press_state: Arc<PressState>,
}

#[derive(Clone)]
struct CapsLockBinding {
    mods: u8,
    profile_id: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TapHandle {
    native: usize,
    caps_lock: bool,
    fn_key: bool,
    escape: bool,
    mouse_side: bool,
    media_key: bool,
}

static TX: OnceLock<mpsc::UnboundedSender<TapEvent>> = OnceLock::new();
static RX: OnceLock<Mutex<Option<mpsc::UnboundedReceiver<TapEvent>>>> = OnceLock::new();
static DISPATCH_TX: OnceLock<std::sync::mpsc::Sender<DispatchJob>> = OnceLock::new();
static DICTATION_ACTIVE: AtomicBool = AtomicBool::new(false);
static CAPTURING: AtomicBool = AtomicBool::new(false);
static ESCAPE_TRIGGERED: AtomicBool = AtomicBool::new(false);
static MOUSE_CAPTURED_DOWN_VK: AtomicU16 = AtomicU16::new(0);
static FN_CAPTURED_DOWN: AtomicBool = AtomicBool::new(false);
static CAPS_LOCK_BINDINGS: Mutex<Vec<CapsLockBinding>> = Mutex::new(Vec::new());
static CAPS_ASSISTANTS: Mutex<Vec<TapAssistantBinding>> = Mutex::new(Vec::new());
static FN_GROUPS: Mutex<Vec<DictationGroup>> = Mutex::new(Vec::new());
static FN_ASSISTANTS: Mutex<Vec<TapAssistantBinding>> = Mutex::new(Vec::new());
static FN_ACTIVE_DICTATION: Mutex<Option<u8>> = Mutex::new(None);
static FN_ACTIVE_ASSISTANT: Mutex<Option<TapAssistantBinding>> = Mutex::new(None);
static FN_ACTIVE_SUBTITLE: AtomicBool = AtomicBool::new(false);
static TAP_GROUPS: Mutex<Vec<DictationGroup>> = Mutex::new(Vec::new());
static TAP_ASSISTANTS: Mutex<Vec<TapAssistantBinding>> = Mutex::new(Vec::new());
static TAP_SUBTITLE: Mutex<Option<(u16, u8)>> = Mutex::new(None);
static TAP_ACTIVE_DICTATION: Mutex<Option<(u16, u8)>> = Mutex::new(None);
static TAP_ACTIVE_ASSISTANT: Mutex<Option<TapAssistantBinding>> = Mutex::new(None);
static TAP_ACTIVE_SUBTITLE: Mutex<Option<u16>> = Mutex::new(None);
static KEYBOARD_TAP: Mutex<Option<TapHandle>> = Mutex::new(None);

// Carbon RegisterEventHotKey（kEventHotKeyPressed / kEventHotKeyReleased）支持常规键与小键盘按住/松开。
const CARBON_HOTKEY_SIG: u32 = u32::from_be_bytes(*b"SYIT");
const K_EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const K_EVENT_HOT_KEY_PRESSED: u32 = 5;
const K_EVENT_HOT_KEY_RELEASED: u32 = 6;
const K_EVENT_PARAM_DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const TYPE_EVENT_HOT_KEY_ID: u32 = u32::from_be_bytes(*b"hkid");
const CARBON_CMD_KEY: u32 = 1 << 8;
const CARBON_SHIFT_KEY: u32 = 1 << 9;
const CARBON_OPTION_KEY: u32 = 1 << 11;
const CARBON_CONTROL_KEY: u32 = 1 << 12;

#[repr(C)]
#[derive(Clone, Copy)]
struct EventTypeSpec {
    event_class: u32,
    event_kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventHotKeyID {
    signature: u32,
    id: u32,
}

type EventHandlerCallRef = *mut c_void;
type EventRef = *mut c_void;
type EventTargetRef = *mut c_void;
type EventHandlerRef = *mut c_void;
type EventHotKeyRef = *mut c_void;
type EventHandlerUPP = unsafe extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> i32;

unsafe extern "C" {
    fn GetApplicationEventTarget() -> EventTargetRef;
    fn InstallEventHandler(
        in_target: EventTargetRef,
        in_handler: EventHandlerUPP,
        in_num_types: u32,
        in_list: *const EventTypeSpec,
        in_user_data: *mut c_void,
        out_ref: *mut EventHandlerRef,
    ) -> i32;
    fn RegisterEventHotKey(
        in_hot_key_code: u32,
        in_hot_key_modifiers: u32,
        in_hot_key_id: EventHotKeyID,
        in_target: EventTargetRef,
        in_options: u32,
        out_ref: *mut EventHotKeyRef,
    ) -> i32;
    fn UnregisterEventHotKey(in_hot_key: EventHotKeyRef) -> i32;
    fn GetEventKind(in_event: EventRef) -> u32;
    fn GetEventParameter(
        in_event: EventRef,
        in_name: u32,
        in_desired_type: u32,
        out_actual_type: *mut u32,
        in_buffer_size: usize,
        out_actual_size: *mut usize,
        out_data: *mut c_void,
    ) -> i32;
}

#[derive(Clone)]
enum CarbonTarget {
    Dictation(DictationGroup),
    Assistant(TapAssistantBinding),
    Subtitle,
}

struct CarbonRegistration {
    id: u32,
    href: usize,
    target: CarbonTarget,
}

static CARBON_HANDLER_INSTALLED: OnceLock<()> = OnceLock::new();
static CARBON_REGISTRATIONS: Mutex<Vec<CarbonRegistration>> = Mutex::new(Vec::new());
static CARBON_NEXT_ID: AtomicU32 = AtomicU32::new(1);

pub(super) fn vk_to_mac_keycode(vk: u16) -> Option<u32> {
    let code = match vk {
        0x41 => 0x00, // A
        0x53 => 0x01, // S
        0x44 => 0x02, // D
        0x46 => 0x03, // F
        0x48 => 0x04, // H
        0x47 => 0x05, // G
        0x5A => 0x06, // Z
        0x58 => 0x07, // X
        0x43 => 0x08, // C
        0x56 => 0x09, // V
        VK_OEM_102 => 0x0A,
        0x42 => 0x0B, // B
        0x51 => 0x0C, // Q
        0x57 => 0x0D, // W
        0x45 => 0x0E, // E
        0x52 => 0x0F, // R
        0x59 => 0x10, // Y
        0x54 => 0x11, // T
        0x31 => 0x12, // 1
        0x32 => 0x13, // 2
        0x33 => 0x14, // 3
        0x34 => 0x15, // 4
        0x36 => 0x16, // 6
        0x35 => 0x17, // 5
        VK_OEM_PLUS => 0x18,
        0x39 => 0x19, // 9
        0x37 => 0x1A, // 7
        VK_OEM_MINUS => 0x1B,
        0x38 => 0x1C, // 8
        0x30 => 0x1D, // 0
        VK_OEM_6 => 0x1E, // ]
        0x4F => 0x1F, // O
        0x55 => 0x20, // U
        VK_OEM_4 => 0x21, // [
        0x49 => 0x22, // I
        0x50 => 0x23, // P
        VK_RETURN => 0x24,
        0x4C => 0x25, // L
        0x4A => 0x26, // J
        VK_OEM_7 => 0x27, // '
        0x4B => 0x28, // K
        VK_OEM_1 => 0x29, // ;
        VK_OEM_5 => 0x2A, // \
        VK_OEM_COMMA => 0x2B,
        VK_OEM_2 => 0x2C, // /
        0x4E => 0x2D, // N
        0x4D => 0x2E, // M
        VK_OEM_PERIOD => 0x2F,
        VK_TAB => 0x30,
        VK_SPACE => 0x31,
        VK_OEM_3 => 0x32, // `
        VK_BACK => 0x33,
        VK_DECIMAL => 0x41,
        VK_MULTIPLY => 0x43,
        VK_ADD => 0x45,
        VK_NUMLOCK => 0x47, // kVK_ANSI_KeypadClear
        VK_DIVIDE => 0x4B,
        VK_NUMPAD_ENTER => 0x4C,
        VK_SUBTRACT => 0x4E,
        VK_NUMPAD_EQUAL => 0x51,
        0x60 => 0x52, // Numpad0
        0x61 => 0x53, // Numpad1
        0x62 => 0x54, // Numpad2
        0x63 => 0x55, // Numpad3
        0x64 => 0x56, // Numpad4
        0x65 => 0x57, // Numpad5
        0x66 => 0x58, // Numpad6
        0x67 => 0x59, // Numpad7
        0x68 => 0x5B, // Numpad8
        0x69 => 0x5C, // Numpad9
        0x74 => 0x60, // F5
        0x75 => 0x61, // F6
        0x76 => 0x62, // F7
        0x72 => 0x63, // F3
        0x77 => 0x64, // F8
        0x78 => 0x65, // F9
        0x7A => 0x67, // F11
        0x7C | VK_SNAPSHOT => 0x69, // F13 / PrintScreen
        0x7F => 0x6A, // F16
        0x7D => 0x6B, // F14
        0x79 => 0x6D, // F10
        0x7B => 0x6F, // F12
        0x7E | VK_PAUSE => 0x71, // F15 / Pause
        VK_INSERT => 0x72, // Help/Insert
        VK_HOME => 0x73,
        VK_PRIOR => 0x74,
        VK_DELETE => 0x75, // ForwardDelete
        0x73 => 0x76, // F4
        VK_END => 0x77,
        0x71 => 0x78, // F2
        VK_NEXT => 0x79,
        0x70 => 0x7A, // F1
        VK_LEFT => 0x7B,
        VK_RIGHT => 0x7C,
        VK_DOWN => 0x7D,
        VK_UP => 0x7E,
        0x80 => 0x40, // F17
        0x81 => 0x4F, // F18
        0x82 => 0x50, // F19
        0x83 => 0x5A, // F20
        _ => return None,
    };
    Some(code)
}

fn carbon_modifiers(mods: u8) -> u32 {
    let mut out = 0u32;
    if (mods & MOD_CTRL) != 0 {
        out |= CARBON_CONTROL_KEY;
    }
    if (mods & MOD_SHIFT) != 0 {
        out |= CARBON_SHIFT_KEY;
    }
    if (mods & MOD_ALT) != 0 {
        out |= CARBON_OPTION_KEY;
    }
    if (mods & MOD_WIN) != 0 {
        out |= CARBON_CMD_KEY;
    }
    out
}

unsafe extern "C" {
    fn pthread_main_np() -> i32;
    fn dispatch_sync_f(
        queue: *mut c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
    static _dispatch_main_q: c_void;
}

fn run_sync_on_main<R: Send, F: FnOnce() -> R + Send>(f: F) -> R {
    if unsafe { pthread_main_np() } != 0 {
        return f();
    }
    struct Payload<F, R> {
        func: Option<F>,
        result: Option<R>,
    }
    extern "C" fn trampoline<F: FnOnce() -> R, R>(ctx: *mut c_void) {
        let p = unsafe { &mut *(ctx as *mut Payload<F, R>) };
        if let Some(func) = p.func.take() {
            p.result = Some(func());
        }
    }
    let mut payload = Payload {
        func: Some(f),
        result: None,
    };
    unsafe {
        let q = (&raw const _dispatch_main_q) as *mut c_void;
        dispatch_sync_f(q, (&raw mut payload) as *mut c_void, trampoline::<F, R>);
    }
    payload.result.expect("main thread dispatch result")
}

const EVENT_NOT_HANDLED_ERR: i32 = -9874;

unsafe extern "C" fn carbon_hotkey_handler(
    _next: EventHandlerCallRef,
    event: EventRef,
    _user_data: *mut c_void,
) -> i32 {
    if CAPTURING.load(Ordering::SeqCst) {
        return EVENT_NOT_HANDLED_ERR;
    }
    let kind = unsafe { GetEventKind(event) };
    let pressed = match kind {
        K_EVENT_HOT_KEY_PRESSED => true,
        K_EVENT_HOT_KEY_RELEASED => false,
        _ => return EVENT_NOT_HANDLED_ERR,
    };
    let mut hk_id = EventHotKeyID { signature: 0, id: 0 };
    let status = unsafe {
        GetEventParameter(
            event,
            K_EVENT_PARAM_DIRECT_OBJECT,
            TYPE_EVENT_HOT_KEY_ID,
            std::ptr::null_mut(),
            std::mem::size_of::<EventHotKeyID>(),
            std::ptr::null_mut(),
            &mut hk_id as *mut _ as *mut c_void,
        )
    };
    if status != 0 || hk_id.signature != CARBON_HOTKEY_SIG {
        return EVENT_NOT_HANDLED_ERR;
    }
    let target = CARBON_REGISTRATIONS
        .lock()
        .ok()
        .and_then(|regs| regs.iter().find(|r| r.id == hk_id.id).map(|r| r.target.clone()));
    let Some(target) = target else {
        return EVENT_NOT_HANDLED_ERR;
    };
    match target {
        CarbonTarget::Dictation(group) => dispatch_dictation_group(pressed, &group),
        CarbonTarget::Assistant(binding) => {
            if pressed {
                enqueue_dispatch(DispatchJob::AssistantPress {
                    slot: binding.slot,
                    press_hold: binding.press_hold_mode,
                });
            } else if binding.press_hold_mode {
                enqueue_dispatch(DispatchJob::Direct(TapEvent::AssistantRelease {
                    slot: binding.slot,
                }));
            }
        }
        CarbonTarget::Subtitle => {
            if pressed {
                enqueue_dispatch(DispatchJob::Direct(TapEvent::SubtitleToggle));
            }
        }
    }
    0
}

fn ensure_carbon_handler() {
    CARBON_HANDLER_INSTALLED.get_or_init(|| {
        run_sync_on_main(|| {
            let specs = [
                EventTypeSpec {
                    event_class: K_EVENT_CLASS_KEYBOARD,
                    event_kind: K_EVENT_HOT_KEY_PRESSED,
                },
                EventTypeSpec {
                    event_class: K_EVENT_CLASS_KEYBOARD,
                    event_kind: K_EVENT_HOT_KEY_RELEASED,
                },
            ];
            let mut handler_ref: EventHandlerRef = std::ptr::null_mut();
            unsafe {
                let _ = InstallEventHandler(
                    GetApplicationEventTarget(),
                    carbon_hotkey_handler,
                    specs.len() as u32,
                    specs.as_ptr(),
                    std::ptr::null_mut(),
                    &mut handler_ref,
                );
            }
        });
    });
}

fn clear_carbon_hotkeys() {
    let old = std::mem::take(
        &mut *CARBON_REGISTRATIONS.lock().unwrap_or_else(|e| e.into_inner()),
    );
    if old.is_empty() {
        return;
    }
    run_sync_on_main(move || {
        for reg in old {
            if reg.href != 0 {
                unsafe {
                    let _ = UnregisterEventHotKey(reg.href as EventHotKeyRef);
                }
            }
        }
    });
}

fn register_carbon_binding(vk: u16, mods: u8, target: CarbonTarget) -> Result<(), String> {
    let Some(keycode) = vk_to_mac_keycode(vk) else {
        return Err("当前平台暂不支持这个快捷键".into());
    };
    ensure_carbon_handler();
    let id = CARBON_NEXT_ID.fetch_add(1, Ordering::AcqRel);
    let hk_id = EventHotKeyID {
        signature: CARBON_HOTKEY_SIG,
        id,
    };
    let carbon_mods = carbon_modifiers(mods);
    let (status, href_addr) = run_sync_on_main(move || {
        let mut href: EventHotKeyRef = std::ptr::null_mut();
        let st = unsafe {
            RegisterEventHotKey(
                keycode,
                carbon_mods,
                hk_id,
                GetApplicationEventTarget(),
                0,
                &mut href,
            )
        };
        (st, href as usize)
    });
    if status != 0 || href_addr == 0 {
        return Err("快捷键可能已被其他程序占用，请换一个组合键".into());
    }
    CARBON_REGISTRATIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(CarbonRegistration {
            id,
            href: href_addr,
            target,
        });
    Ok(())
}

fn init_channel() {
    if TX.get().is_some() {
        return;
    }
    let (tx, rx) = mpsc::unbounded_channel();
    if TX.set(tx).is_ok() {
        let _ = RX.set(Mutex::new(Some(rx)));
    }
}

pub(super) fn events() -> Option<mpsc::UnboundedReceiver<TapEvent>> {
    init_channel();
    RX.get()?.lock().ok()?.take()
}

fn send_event(ev: TapEvent) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(ev);
    }
}

enum DispatchJob {
    DictationToggle {
        profile_id: Option<String>,
        capture_target: bool,
    },
    DictationPressStart {
        profile_id: Option<String>,
    },
    AssistantPress {
        slot: usize,
        press_hold: bool,
    },
    Direct(TapEvent),
}

// EventTap 与 Carbon 回调必须尽快返回以避免 kCGEventTapDisabledByTimeout；
// 将前台窗口冻结移到常驻单线程 FIFO worker 执行，既不阻塞系统回调又保持事件严格顺序。
fn enqueue_dispatch(job: DispatchJob) {
    let tx = DISPATCH_TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<DispatchJob>();
        let _ = std::thread::Builder::new()
            .name("sayit-mac-hotkey".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let event = match job {
                        DispatchJob::DictationToggle {
                            profile_id,
                            capture_target,
                        } => TapEvent::DictationToggle {
                            profile_id,
                            target: capture_target
                                .then(crate::delivery::Target::foreground)
                                .flatten(),
                        },
                        DispatchJob::DictationPressStart { profile_id } => {
                            TapEvent::DictationPressStart {
                                profile_id,
                                target: crate::delivery::Target::foreground(),
                            }
                        }
                        DispatchJob::AssistantPress { slot, press_hold } => {
                            TapEvent::AssistantPress {
                                slot,
                                press_hold,
                                target: crate::delivery::Target::foreground(),
                            }
                        }
                        DispatchJob::Direct(ev) => ev,
                    };
                    send_event(event);
                }
            });
        tx
    });
    let _ = tx.send(job);
}

fn log_tap_error(action: &str, err: String) {
    crate::dlog!("[shortcuts/macos] {action} failed: {err}");
}

pub(super) fn set_dictation_active(active: bool) {
    init_channel();
    DICTATION_ACTIVE.store(active, Ordering::SeqCst);
    if !active {
        ESCAPE_TRIGGERED.store(false, Ordering::SeqCst);
    }
    if let Err(err) = refresh_tap() {
        log_tap_error("set_dictation_active", err);
    }
}

pub(super) fn set_capturing(capturing: bool) {
    init_channel();
    CAPTURING.store(capturing, Ordering::SeqCst);
    // 录入鼠标侧键或 Fn 按下后不提前清空状态，由松手事件吞掉后再刷新 tap，避免抬起事件泄漏给系统。
    if let Err(err) = refresh_tap() {
        log_tap_error("set_capturing", err);
    }
}

pub(super) fn refresh_tap_after_mouse_release() {
    if let Err(err) = refresh_tap() {
        log_tap_error("refresh_tap_after_mouse_release", err);
    }
}

pub(super) fn refresh_tap_after_fn_release() {
    if let Err(err) = refresh_tap() {
        log_tap_error("refresh_tap_after_fn_release", err);
    }
}

pub(super) fn configure(
    dictation: &[TapDictationBinding],
    assistants: &[TapAssistantBinding],
    subtitle: Option<(u16, u8)>,
) -> std::collections::BTreeMap<String, String> {
    init_channel();
    clear_carbon_hotkeys();
    let mut errors = std::collections::BTreeMap::new();
    let mut caps = Vec::new();
    let mut fn_groups = Vec::<DictationGroup>::new();
    let mut tap_groups = Vec::<DictationGroup>::new();
    let mut carbon_dict_groups = Vec::<DictationGroup>::new();
    for b in dictation {
        if b.vk == VK_CAPITAL {
            if let Err(err) = validate_hold_support(b.vk, b.press_hold_mode, Os::MacOs) {
                let key_id = (ParsedShortcut {
                    vk: b.vk,
                    mods: b.mods,
                })
                .canonical(Os::MacOs)
                .unwrap_or_else(|| "capslock".into());
                errors.insert(key_id, err);
                continue;
            }
            if !caps.iter().any(|c: &CapsLockBinding| c.mods == b.mods) {
                caps.push(CapsLockBinding {
                    mods: b.mods,
                    profile_id: b.profile_id.clone(),
                });
            }
            continue;
        }
        let target_vec = if b.vk == VK_MAC_FN {
            &mut fn_groups
        } else if is_macos_native_tap_vk(b.vk) {
            &mut tap_groups
        } else {
            &mut carbon_dict_groups
        };
        let group = if let Some(g) = target_vec
            .iter_mut()
            .find(|g| g.vk == b.vk && g.mods == b.mods)
        {
            g
        } else {
            target_vec.push(DictationGroup {
                vk: b.vk,
                mods: b.mods,
                toggle_profile_id: None,
                press_hold_profile_id: None,
                press_state: Arc::new(PressState::default()),
            });
            target_vec.last_mut().expect("tap dictation group")
        };
        if b.press_hold_mode {
            group.press_hold_profile_id = Some(b.profile_id.clone());
        } else {
            group.toggle_profile_id = Some(b.profile_id.clone());
        }
    }
    let mut caps_assist = Vec::new();
    for &a in assistants {
        if a.vk == VK_CAPITAL {
            if let Err(err) = validate_hold_support(a.vk, a.press_hold_mode, Os::MacOs) {
                let key_id = (ParsedShortcut {
                    vk: a.vk,
                    mods: a.mods,
                })
                .canonical(Os::MacOs)
                .unwrap_or_else(|| "capslock".into());
                errors.insert(key_id, err);
            } else {
                caps_assist.push(a);
            }
        }
    }
    let fn_assist: Vec<_> = assistants
        .iter()
        .copied()
        .filter(|a| a.vk == VK_MAC_FN)
        .collect();
    let tap_assist: Vec<_> = assistants
        .iter()
        .copied()
        .filter(|a| is_macos_native_tap_vk(a.vk) && a.vk != VK_CAPITAL && a.vk != VK_MAC_FN)
        .collect();
    let carbon_assist: Vec<_> = assistants
        .iter()
        .copied()
        .filter(|a| !is_macos_native_tap_vk(a.vk))
        .collect();

    let (tap_subtitle, carbon_subtitle) = match subtitle {
        Some((vk, mods)) if is_macos_native_tap_vk(vk) => (Some((vk, mods)), None),
        Some((vk, mods)) => (None, Some((vk, mods))),
        None => (None, None),
    };

    for group in carbon_dict_groups {
        let key_id = (ParsedShortcut {
            vk: group.vk,
            mods: group.mods,
        })
        .canonical(Os::MacOs)
        .unwrap_or_default();
        if let Err(err) = register_carbon_binding(group.vk, group.mods, CarbonTarget::Dictation(group))
            && !key_id.is_empty()
        {
            errors.insert(key_id, err);
        }
    }
    for assist in carbon_assist {
        let key_id = (ParsedShortcut {
            vk: assist.vk,
            mods: assist.mods,
        })
        .canonical(Os::MacOs)
        .unwrap_or_default();
        if let Err(err) = register_carbon_binding(assist.vk, assist.mods, CarbonTarget::Assistant(assist))
            && !key_id.is_empty()
        {
            errors.insert(key_id, err);
        }
    }
    if let Some((vk, mods)) = carbon_subtitle {
        let key_id = (ParsedShortcut { vk, mods })
            .canonical(Os::MacOs)
            .unwrap_or_default();
        if let Err(err) = register_carbon_binding(vk, mods, CarbonTarget::Subtitle)
            && !key_id.is_empty()
        {
            errors.insert(key_id, err);
        }
    }

    let mut caps_error_keys: Vec<String> = Vec::new();
    let mut tap_error_keys: Vec<String> = Vec::new();
    let mut push_tap_key = |vk: u16, mods: u8| {
        if let Some(key) = (ParsedShortcut { vk, mods }).canonical(Os::MacOs) {
            if vk == VK_CAPITAL && !caps_error_keys.contains(&key) {
                caps_error_keys.push(key.clone());
            }
            if !tap_error_keys.contains(&key) {
                tap_error_keys.push(key);
            }
        }
    };
    for b in &caps {
        push_tap_key(VK_CAPITAL, b.mods);
    }
    for a in &caps_assist {
        push_tap_key(a.vk, a.mods);
    }
    for g in &fn_groups {
        push_tap_key(g.vk, g.mods);
    }
    for a in &fn_assist {
        push_tap_key(a.vk, a.mods);
    }
    for g in &tap_groups {
        push_tap_key(g.vk, g.mods);
    }
    for a in &tap_assist {
        push_tap_key(a.vk, a.mods);
    }
    if let Some((vk, mods)) = tap_subtitle {
        push_tap_key(vk, mods);
    }

    *CAPS_LOCK_BINDINGS.lock().unwrap_or_else(|e| e.into_inner()) = caps;
    *CAPS_ASSISTANTS.lock().unwrap_or_else(|e| e.into_inner()) = caps_assist;
    *FN_GROUPS.lock().unwrap_or_else(|e| e.into_inner()) = fn_groups;
    *FN_ASSISTANTS.lock().unwrap_or_else(|e| e.into_inner()) = fn_assist;
    *FN_ACTIVE_DICTATION.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *FN_ACTIVE_ASSISTANT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    FN_ACTIVE_SUBTITLE.store(false, Ordering::SeqCst);
    *TAP_GROUPS.lock().unwrap_or_else(|e| e.into_inner()) = tap_groups;
    *TAP_ASSISTANTS.lock().unwrap_or_else(|e| e.into_inner()) = tap_assist;
    *TAP_SUBTITLE.lock().unwrap_or_else(|e| e.into_inner()) = tap_subtitle;
    *TAP_ACTIVE_DICTATION.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *TAP_ACTIVE_ASSISTANT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *TAP_ACTIVE_SUBTITLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    match refresh_tap() {
        Ok(Some(caps_err)) => {
            if caps_error_keys.is_empty() {
                errors.entry("capslock".into()).or_insert(caps_err);
            } else {
                for key in caps_error_keys {
                    errors.entry(key).or_insert_with(|| caps_err.clone());
                }
            }
        }
        Ok(None) => {}
        Err(err) => {
            if tap_error_keys.is_empty() {
                errors.entry("capslock".into()).or_insert(err);
            } else {
                for key in tap_error_keys {
                    errors.entry(key).or_insert_with(|| err.clone());
                }
            }
        }
    }
    errors
}

pub(crate) fn refresh_tap_after_permission() {
    if let Err(err) = refresh_tap() {
        log_tap_error("refresh_tap_after_permission", err);
    }
}

pub(super) fn stop() {
    clear_carbon_hotkeys();
    FN_CAPTURED_DOWN.store(false, Ordering::SeqCst);
    MOUSE_CAPTURED_DOWN_VK.store(0, Ordering::SeqCst);
    if let Some(handle) = KEYBOARD_TAP
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        crate::macos_native::stop_keyboard_tap(handle.native);
    }
}

fn refresh_tap() -> Result<Option<String>, String> {
    let capturing = CAPTURING.load(Ordering::SeqCst);
    let sub_binding = *TAP_SUBTITLE.lock().unwrap_or_else(|e| e.into_inner());
    let has_caps = !CAPS_LOCK_BINDINGS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty()
        || !CAPS_ASSISTANTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
        || sub_binding.is_some_and(|(vk, _)| vk == VK_CAPITAL);
    let has_fn = !FN_GROUPS.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
        || !FN_ASSISTANTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
        || sub_binding.is_some_and(|(vk, _)| vk == VK_MAC_FN);
    let has_kind = |pred: fn(u16) -> bool| -> bool {
        TAP_GROUPS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|g| pred(g.vk))
            || TAP_ASSISTANTS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|a| pred(a.vk))
            || sub_binding.is_some_and(|(vk, _)| pred(vk))
    };
    let want_caps = capturing || has_caps;
    let monitor_fn = capturing || has_fn || FN_CAPTURED_DOWN.load(Ordering::SeqCst);
    let monitor_escape = DICTATION_ACTIVE.load(Ordering::SeqCst);
    let monitor_mouse = capturing
        || has_kind(is_macos_mouse_button_vk)
        || MOUSE_CAPTURED_DOWN_VK.load(Ordering::SeqCst) != 0;
    let monitor_media = capturing || has_kind(is_macos_media_key_vk);
    let caps_missing_permission =
        has_caps && !crate::macos_native::input_monitoring_granted();
    let monitor_caps = if want_caps
        && (monitor_fn || monitor_escape || monitor_mouse || monitor_media)
        && !crate::macos_native::input_monitoring_granted()
    {
        false
    } else {
        want_caps
    };

    let mut slot = KEYBOARD_TAP.lock().unwrap_or_else(|e| e.into_inner());
    let desired = (
        monitor_caps,
        monitor_fn,
        monitor_escape,
        monitor_mouse,
        monitor_media,
    );
    if slot.as_ref().is_some_and(|h| {
        (h.caps_lock, h.fn_key, h.escape, h.mouse_side, h.media_key) == desired
    }) {
        return Ok(caps_missing_permission
            .then(|| "Caps Lock 全局快捷键需要授予「输入监控」权限".into()));
    }
    if let Some(old) = slot.take() {
        crate::macos_native::stop_keyboard_tap(old.native);
    }
    if monitor_caps || monitor_fn || monitor_escape || monitor_mouse || monitor_media {
        let native = crate::macos_native::start_keyboard_tap(
            handle_caps_lock_event,
            handle_fn_key_event,
            handle_escape_event,
            handle_mouse_side_event,
            monitor_caps,
            monitor_fn,
            monitor_escape,
            monitor_mouse,
            monitor_media,
        )?;
        *slot = Some(TapHandle {
            native,
            caps_lock: monitor_caps,
            fn_key: monitor_fn,
            escape: monitor_escape,
            mouse_side: monitor_mouse,
            media_key: monitor_media,
        });
    }
    Ok(caps_missing_permission
        .then(|| "Caps Lock 全局快捷键需要授予「输入监控」权限".into()))
}

fn dispatch_dictation_group(pressed: bool, group: &DictationGroup) {
    if pressed {
        if group.press_hold_profile_id.is_none() {
            if let Some(profile_id) = group.toggle_profile_id.clone() {
                enqueue_dispatch(DispatchJob::DictationToggle {
                    profile_id,
                    capture_target: !DICTATION_ACTIVE.load(Ordering::SeqCst),
                });
            }
            return;
        }
        if group.press_state.pressed.swap(true, Ordering::SeqCst) {
            return;
        }
        group.press_state.started.store(false, Ordering::SeqCst);
        group
            .press_state
            .stop_on_release
            .store(false, Ordering::SeqCst);
        let seq = group
            .press_state
            .sequence
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let profile_id = group
            .press_hold_profile_id
            .clone()
            .expect("press-hold profile exists");
        if DICTATION_ACTIVE.load(Ordering::SeqCst) {
            group
                .press_state
                .stop_on_release
                .store(true, Ordering::SeqCst);
            return;
        }
        if group.toggle_profile_id.is_none() {
            group.press_state.started.store(true, Ordering::SeqCst);
            enqueue_dispatch(DispatchJob::DictationPressStart { profile_id });
            return;
        }
        let state = group.press_state.clone();
        std::thread::spawn(move || {
            let started_at = std::time::Instant::now();
            let target = crate::delivery::Target::foreground();
            if let Some(remaining) = Duration::from_millis(260).checked_sub(started_at.elapsed()) {
                std::thread::sleep(remaining);
            }
            if state.pressed.load(Ordering::SeqCst) && state.sequence.load(Ordering::SeqCst) == seq
            {
                state.started.store(true, Ordering::SeqCst);
                enqueue_dispatch(DispatchJob::Direct(TapEvent::DictationPressStart {
                    profile_id,
                    target,
                }));
            }
        });
    } else {
        if group.press_hold_profile_id.is_none()
            || !group.press_state.pressed.swap(false, Ordering::SeqCst)
        {
            return;
        }
        group.press_state.sequence.fetch_add(1, Ordering::SeqCst);
        if group
            .press_state
            .stop_on_release
            .swap(false, Ordering::SeqCst)
            || group.press_state.started.swap(false, Ordering::SeqCst)
        {
            enqueue_dispatch(DispatchJob::Direct(TapEvent::DictationPressEnd));
        } else if let Some(profile_id) = group.toggle_profile_id.clone() {
            enqueue_dispatch(DispatchJob::DictationToggle {
                profile_id,
                capture_target: !DICTATION_ACTIVE.load(Ordering::SeqCst),
            });
        }
    }
}

fn macos_modifiers(flags: u64) -> u8 {
    let mut mods = 0u8;
    if flags & (1 << 18) != 0 {
        mods |= MOD_CTRL;
    }
    if flags & (1 << 17) != 0 {
        mods |= MOD_SHIFT;
    }
    if flags & (1 << 19) != 0 {
        mods |= MOD_ALT;
    }
    if flags & (1 << 20) != 0 {
        mods |= MOD_WIN;
    }
    mods
}

unsafe extern "C" fn handle_caps_lock_event(
    _context: *mut c_void,
    flags: u64,
    trigger: bool,
) -> bool {
    let mods = macos_modifiers(flags);
    if CAPTURING.load(Ordering::SeqCst) {
        if trigger {
            send_event(TapEvent::CaptureKey {
                vk: VK_CAPITAL,
                mods,
            });
        }
        return true;
    }
    if let Some(binding) = CAPS_LOCK_BINDINGS
        .lock()
        .ok()
        .and_then(|list| list.iter().find(|b| b.mods == mods).cloned())
    {
        if trigger {
            enqueue_dispatch(DispatchJob::DictationToggle {
                profile_id: binding.profile_id,
                capture_target: !DICTATION_ACTIVE.load(Ordering::SeqCst),
            });
        }
        return true;
    }
    if let Some(binding) = CAPS_ASSISTANTS
        .lock()
        .ok()
        .and_then(|list| list.iter().find(|b| b.mods == mods).copied())
    {
        if trigger {
            enqueue_dispatch(DispatchJob::AssistantPress {
                slot: binding.slot,
                press_hold: false,
            });
        }
        return true;
    }
    if TAP_SUBTITLE.lock().ok().and_then(|s| *s) == Some((VK_CAPITAL, mods)) {
        if trigger {
            enqueue_dispatch(DispatchJob::Direct(TapEvent::SubtitleToggle));
        }
        return true;
    }
    false
}

unsafe extern "C" fn handle_fn_key_event(
    _context: *mut c_void,
    pressed: bool,
    flags: u64,
) -> bool {
    let mods = macos_modifiers(flags);
    if CAPTURING.load(Ordering::SeqCst) {
        if pressed {
            FN_CAPTURED_DOWN.store(true, Ordering::SeqCst);
            send_event(TapEvent::CaptureKey {
                vk: VK_MAC_FN,
                mods,
            });
        } else {
            FN_CAPTURED_DOWN.store(false, Ordering::SeqCst);
        }
        return true;
    }
    if !pressed && FN_CAPTURED_DOWN.swap(false, Ordering::SeqCst) {
        send_event(TapEvent::ReleaseFnCapture);
        return true;
    }
    if !pressed {
        let active_dict = FN_ACTIVE_DICTATION.lock().ok().and_then(|mut s| s.take());
        if let Some(active_mods) = active_dict {
            if let Some(group) = FN_GROUPS
                .lock()
                .ok()
                .and_then(|g| g.iter().find(|item| item.mods == active_mods).cloned())
            {
                dispatch_dictation_group(false, &group);
            }
            return true;
        }
        let active_assist = FN_ACTIVE_ASSISTANT.lock().ok().and_then(|mut s| s.take());
        if let Some(binding) = active_assist {
            if binding.press_hold_mode {
                enqueue_dispatch(DispatchJob::Direct(TapEvent::AssistantRelease {
                    slot: binding.slot,
                }));
            }
            return true;
        }
        if FN_ACTIVE_SUBTITLE.swap(false, Ordering::SeqCst) {
            return true;
        }
        return false;
    }
    FN_CAPTURED_DOWN.store(false, Ordering::SeqCst);
    if let Some(group) = FN_GROUPS
        .lock()
        .ok()
        .and_then(|g| g.iter().find(|item| item.mods == mods).cloned())
    {
        if let Ok(mut active) = FN_ACTIVE_DICTATION.lock() {
            *active = Some(group.mods);
        }
        dispatch_dictation_group(true, &group);
        return true;
    }
    if let Some(binding) = FN_ASSISTANTS
        .lock()
        .ok()
        .and_then(|a| a.iter().find(|item| item.mods == mods).copied())
    {
        if let Ok(mut active) = FN_ACTIVE_ASSISTANT.lock() {
            *active = Some(binding);
        }
        enqueue_dispatch(DispatchJob::AssistantPress {
            slot: binding.slot,
            press_hold: binding.press_hold_mode,
        });
        return true;
    }
    if TAP_SUBTITLE.lock().ok().and_then(|s| *s) == Some((VK_MAC_FN, mods)) {
        if !FN_ACTIVE_SUBTITLE.swap(true, Ordering::SeqCst) {
            enqueue_dispatch(DispatchJob::Direct(TapEvent::SubtitleToggle));
        }
        return true;
    }
    false
}

unsafe extern "C" fn handle_mouse_side_event(
    _context: *mut c_void,
    vk: u16,
    pressed: bool,
    flags: u64,
) -> bool {
    let mods = macos_modifiers(flags);
    if CAPTURING.load(Ordering::SeqCst) {
        if pressed {
            MOUSE_CAPTURED_DOWN_VK.store(vk, Ordering::SeqCst);
            send_event(TapEvent::CaptureKey { vk, mods });
        } else {
            let _ = MOUSE_CAPTURED_DOWN_VK.compare_exchange(
                vk,
                0,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
        }
        return true;
    }
    if !pressed
        && MOUSE_CAPTURED_DOWN_VK
            .compare_exchange(vk, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    {
        send_event(TapEvent::ReleaseMouseCapture);
        return true;
    }
    if !pressed {
        let active_dict = TAP_ACTIVE_DICTATION.lock().ok().and_then(|mut s| {
            if s.is_some_and(|(avk, _)| avk == vk) {
                s.take()
            } else {
                None
            }
        });
        if let Some((avk, amods)) = active_dict {
            if let Some(group) = TAP_GROUPS
                .lock()
                .ok()
                .and_then(|g| g.iter().find(|i| i.vk == avk && i.mods == amods).cloned())
            {
                dispatch_dictation_group(false, &group);
            }
            return true;
        }
        let active_assist = TAP_ACTIVE_ASSISTANT.lock().ok().and_then(|mut s| {
            if s.is_some_and(|b| b.vk == vk) {
                s.take()
            } else {
                None
            }
        });
        if let Some(binding) = active_assist {
            if binding.press_hold_mode {
                enqueue_dispatch(DispatchJob::Direct(TapEvent::AssistantRelease {
                    slot: binding.slot,
                }));
            }
            return true;
        }
        let active_sub = TAP_ACTIVE_SUBTITLE.lock().ok().is_some_and(|mut s| {
            if *s == Some(vk) {
                *s = None;
                true
            } else {
                false
            }
        });
        return active_sub;
    }
    if let Some(group) = TAP_GROUPS
        .lock()
        .ok()
        .and_then(|g| g.iter().find(|i| i.vk == vk && i.mods == mods).cloned())
    {
        let already_down = TAP_ACTIVE_DICTATION.lock().ok().is_some_and(|mut s| {
            if s.is_some_and(|(avk, _)| avk == group.vk) {
                true
            } else {
                *s = Some((group.vk, group.mods));
                false
            }
        });
        if !already_down {
            dispatch_dictation_group(true, &group);
        }
        return true;
    }
    if let Some(binding) = TAP_ASSISTANTS
        .lock()
        .ok()
        .and_then(|a| a.iter().find(|i| i.vk == vk && i.mods == mods).copied())
    {
        let already_down = TAP_ACTIVE_ASSISTANT.lock().ok().is_some_and(|mut s| {
            if s.is_some_and(|b| b.vk == binding.vk) {
                true
            } else {
                *s = Some(binding);
                false
            }
        });
        if !already_down {
            enqueue_dispatch(DispatchJob::AssistantPress {
                slot: binding.slot,
                press_hold: binding.press_hold_mode,
            });
        }
        return true;
    }
    if TAP_SUBTITLE.lock().ok().and_then(|s| *s) == Some((vk, mods)) {
        let already_down = TAP_ACTIVE_SUBTITLE.lock().ok().is_some_and(|mut s| {
            if *s == Some(vk) {
                true
            } else {
                *s = Some(vk);
                false
            }
        });
        if !already_down {
            enqueue_dispatch(DispatchJob::Direct(TapEvent::SubtitleToggle));
        }
        return true;
    }
    false
}

unsafe extern "C" fn handle_escape_event(_context: *mut c_void, pressed: bool) -> bool {
    if pressed {
        if !DICTATION_ACTIVE.load(Ordering::SeqCst) {
            return false;
        }
        if !ESCAPE_TRIGGERED.swap(true, Ordering::SeqCst) {
            enqueue_dispatch(DispatchJob::Direct(TapEvent::DictationCancel));
        }
        true
    } else {
        ESCAPE_TRIGGERED.swap(false, Ordering::SeqCst)
    }
}

pub(super) fn canonical_tap_capture(vk: u16, mods: u8) -> Option<String> {
    (ParsedShortcut { vk, mods }).canonical(Os::MacOs)
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn fn_capture_swallows_trailing_release_after_exiting_capture() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        CAPTURING.store(true, Ordering::SeqCst);
        FN_CAPTURED_DOWN.store(false, Ordering::SeqCst);
        *FN_GROUPS.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
        *FN_ASSISTANTS.lock().unwrap_or_else(|e| e.into_inner()) = Vec::new();
        *TAP_SUBTITLE.lock().unwrap_or_else(|e| e.into_inner()) = None;

        // 录制期间按下 Fn：记录 FN_CAPTURED_DOWN 并吞掉按下事件
        let swallowed_down = unsafe { handle_fn_key_event(std::ptr::null_mut(), true, 0) };
        assert!(swallowed_down);
        assert!(FN_CAPTURED_DOWN.load(Ordering::SeqCst));

        // 模拟捕获完成退出录制模式（不清空 FN_CAPTURED_DOWN）
        CAPTURING.store(false, Ordering::SeqCst);
        assert!(FN_CAPTURED_DOWN.load(Ordering::SeqCst));

        // 随后对应的 Fn 松手事件仍被吞掉，防止透传触发系统地球仪或输入法切换
        let swallowed_up = unsafe { handle_fn_key_event(std::ptr::null_mut(), false, 0) };
        assert!(swallowed_up);
        assert!(!FN_CAPTURED_DOWN.load(Ordering::SeqCst));

        // 后续未绑定的普通 Fn 松手不再误吞
        let unrelated_up = unsafe { handle_fn_key_event(std::ptr::null_mut(), false, 0) };
        assert!(!unrelated_up);

        // 若退出录制后因 tap 重建遗漏松手导致 FN_CAPTURED_DOWN 残留，下次按下 Fn 立即自愈清零
        FN_CAPTURED_DOWN.store(true, Ordering::SeqCst);
        let _ = unsafe { handle_fn_key_event(std::ptr::null_mut(), true, 0) };
        assert!(!FN_CAPTURED_DOWN.load(Ordering::SeqCst));
    }

    #[test]
    fn configure_rejects_capslock_press_hold_instead_of_silently_ignoring() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        CAPTURING.store(false, Ordering::SeqCst);
        DICTATION_ACTIVE.store(false, Ordering::SeqCst);
        FN_CAPTURED_DOWN.store(false, Ordering::SeqCst);
        MOUSE_CAPTURED_DOWN_VK.store(0, Ordering::SeqCst);

        let dict_errs = configure(
            &[TapDictationBinding {
                vk: VK_CAPITAL,
                mods: 0,
                profile_id: None,
                press_hold_mode: true,
            }],
            &[],
            None,
        );
        assert_eq!(
            dict_errs.get("capslock").map(String::as_str),
            Some(super::super::CAPSLOCK_HOLD_UNSUPPORTED_ERR)
        );

        let assist_errs = configure(
            &[],
            &[TapAssistantBinding {
                slot: 0,
                vk: VK_CAPITAL,
                mods: 0,
                press_hold_mode: true,
            }],
            None,
        );
        assert_eq!(
            assist_errs.get("capslock").map(String::as_str),
            Some(super::super::CAPSLOCK_HOLD_UNSUPPORTED_ERR)
        );
    }
}
