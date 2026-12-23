//! macOS 原生 Quartz EventTap 全局快捷键运行时：支持 Caps Lock（按一下）、Fn（按一下/按住）、
//! 鼠标中/侧键（X1-X4）、媒体键、听写期 Esc 取消及快捷键录制抓取，与主分支 `hotkey_portable.rs` 对齐。
use super::{
    MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN, ParsedShortcut, VK_CAPITAL, VK_MAC_FN,
    is_macos_media_key_vk, is_macos_mouse_button_vk,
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
    DictationToggle { profile_id: Option<String> },
    DictationPressStart { profile_id: Option<String> },
    DictationPressEnd,
    DictationCancel,
    SubtitleToggle,
    AssistantPress { slot: usize, press_hold: bool },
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
static DICTATION_ACTIVE: AtomicBool = AtomicBool::new(false);
static CAPTURING: AtomicBool = AtomicBool::new(false);
static ESCAPE_TRIGGERED: AtomicBool = AtomicBool::new(false);
static MOUSE_CAPTURED_DOWN_VK: AtomicU16 = AtomicU16::new(0);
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

pub(super) fn set_dictation_active(active: bool) {
    DICTATION_ACTIVE.store(active, Ordering::SeqCst);
    if !active {
        ESCAPE_TRIGGERED.store(false, Ordering::SeqCst);
    }
    let _ = refresh_tap();
}

pub(super) fn set_capturing(capturing: bool) {
    init_channel();
    CAPTURING.store(capturing, Ordering::SeqCst);
    // 录入鼠标侧键按下后不提前清空 MOUSE_CAPTURED_DOWN_VK，由松手事件吞掉后再刷新 tap，避免侧键抬起泄漏。
    let _ = refresh_tap();
}

pub(super) fn refresh_tap_after_mouse_release() {
    let _ = refresh_tap();
}

pub(super) fn configure(
    dictation: &[TapDictationBinding],
    assistants: &[TapAssistantBinding],
    subtitle: Option<(u16, u8)>,
) -> Result<(), String> {
    init_channel();
    let mut caps = Vec::new();
    let mut fn_groups = Vec::<DictationGroup>::new();
    let mut tap_groups = Vec::<DictationGroup>::new();
    for b in dictation {
        if b.vk == VK_CAPITAL {
            if !b.press_hold_mode && !caps.iter().any(|c: &CapsLockBinding| c.mods == b.mods) {
                caps.push(CapsLockBinding {
                    mods: b.mods,
                    profile_id: b.profile_id.clone(),
                });
            }
            continue;
        }
        let target_vec = if b.vk == VK_MAC_FN {
            &mut fn_groups
        } else {
            &mut tap_groups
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
    let caps_assist: Vec<_> = assistants
        .iter()
        .copied()
        .filter(|a| a.vk == VK_CAPITAL)
        .collect();
    let fn_assist: Vec<_> = assistants
        .iter()
        .copied()
        .filter(|a| a.vk == VK_MAC_FN)
        .collect();
    let tap_assist: Vec<_> = assistants
        .iter()
        .copied()
        .filter(|a| a.vk != VK_CAPITAL && a.vk != VK_MAC_FN)
        .collect();

    *CAPS_LOCK_BINDINGS.lock().unwrap_or_else(|e| e.into_inner()) = caps;
    *CAPS_ASSISTANTS.lock().unwrap_or_else(|e| e.into_inner()) = caps_assist;
    *FN_GROUPS.lock().unwrap_or_else(|e| e.into_inner()) = fn_groups;
    *FN_ASSISTANTS.lock().unwrap_or_else(|e| e.into_inner()) = fn_assist;
    *FN_ACTIVE_DICTATION.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *FN_ACTIVE_ASSISTANT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    FN_ACTIVE_SUBTITLE.store(false, Ordering::SeqCst);
    *TAP_GROUPS.lock().unwrap_or_else(|e| e.into_inner()) = tap_groups;
    *TAP_ASSISTANTS.lock().unwrap_or_else(|e| e.into_inner()) = tap_assist;
    *TAP_SUBTITLE.lock().unwrap_or_else(|e| e.into_inner()) = subtitle;
    *TAP_ACTIVE_DICTATION.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *TAP_ACTIVE_ASSISTANT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *TAP_ACTIVE_SUBTITLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    refresh_tap()
}

pub(super) fn stop() {
    if let Some(handle) = KEYBOARD_TAP
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        crate::macos_native::stop_keyboard_tap(handle.native);
    }
}

fn refresh_tap() -> Result<(), String> {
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
    let monitor_fn = capturing || has_fn;
    let monitor_escape = DICTATION_ACTIVE.load(Ordering::SeqCst);
    let monitor_mouse = capturing
        || has_kind(is_macos_mouse_button_vk)
        || MOUSE_CAPTURED_DOWN_VK.load(Ordering::SeqCst) != 0;
    let monitor_media = capturing || has_kind(is_macos_media_key_vk);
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
        return Ok(());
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
    Ok(())
}

fn dispatch_dictation_group(pressed: bool, group: &DictationGroup) {
    if pressed {
        if group.press_hold_profile_id.is_none() {
            if let Some(profile_id) = group.toggle_profile_id.clone() {
                send_event(TapEvent::DictationToggle { profile_id });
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
            send_event(TapEvent::DictationPressStart { profile_id });
            return;
        }
        let state = group.press_state.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(260));
            if state.pressed.load(Ordering::SeqCst) && state.sequence.load(Ordering::SeqCst) == seq
            {
                state.started.store(true, Ordering::SeqCst);
                send_event(TapEvent::DictationPressStart { profile_id });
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
            send_event(TapEvent::DictationPressEnd);
        } else if let Some(profile_id) = group.toggle_profile_id.clone() {
            send_event(TapEvent::DictationToggle { profile_id });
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
            send_event(TapEvent::DictationToggle {
                profile_id: binding.profile_id,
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
            send_event(TapEvent::AssistantPress {
                slot: binding.slot,
                press_hold: false,
            });
        }
        return true;
    }
    if TAP_SUBTITLE.lock().ok().and_then(|s| *s) == Some((VK_CAPITAL, mods)) {
        if trigger {
            send_event(TapEvent::SubtitleToggle);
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
            send_event(TapEvent::CaptureKey {
                vk: VK_MAC_FN,
                mods,
            });
        }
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
                send_event(TapEvent::AssistantRelease { slot: binding.slot });
            }
            return true;
        }
        if FN_ACTIVE_SUBTITLE.swap(false, Ordering::SeqCst) {
            return true;
        }
        return false;
    }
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
        send_event(TapEvent::AssistantPress {
            slot: binding.slot,
            press_hold: binding.press_hold_mode,
        });
        return true;
    }
    if TAP_SUBTITLE.lock().ok().and_then(|s| *s) == Some((VK_MAC_FN, mods)) {
        if !FN_ACTIVE_SUBTITLE.swap(true, Ordering::SeqCst) {
            send_event(TapEvent::SubtitleToggle);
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
                send_event(TapEvent::AssistantRelease { slot: binding.slot });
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
            send_event(TapEvent::AssistantPress {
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
            send_event(TapEvent::SubtitleToggle);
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
            send_event(TapEvent::DictationCancel);
        }
        true
    } else {
        ESCAPE_TRIGGERED.swap(false, Ordering::SeqCst)
    }
}

pub(super) fn canonical_tap_capture(vk: u16, mods: u8) -> Option<String> {
    (ParsedShortcut { vk, mods }).canonical(Os::MacOs)
}
