//! macOS 等非 Windows 平台使用 Tauri 全局快捷键；macOS 的 Caps Lock 与
//! 听写期间的 Esc 由 Quartz 事件过滤器处理，以便吞掉系统按键并触发领域操作。

#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicU16;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tauri::AppHandle;
#[cfg(target_os = "macos")]
use tauri::Emitter;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

pub const MOD_CTRL: u8 = 1;
pub const MOD_SHIFT: u8 = 2;
pub const MOD_ALT: u8 = 4;
pub const MOD_WIN: u8 = 8;
pub const MOD_CAPSLOCK: u8 = 16;
#[cfg(target_os = "macos")]
pub const VK_FN: u16 = 0x100;
#[cfg(target_os = "macos")]
pub const VK_MOUSE_MIDDLE: u16 = 0x04;
#[cfg(target_os = "macos")]
pub const VK_MOUSE_X1: u16 = 0x05;
#[cfg(target_os = "macos")]
pub const VK_MOUSE_X2: u16 = 0x06;
#[cfg(target_os = "macos")]
pub const VK_MOUSE_X3: u16 = 0x101;
#[cfg(target_os = "macos")]
pub const VK_MOUSE_X4: u16 = 0x102;
#[cfg(target_os = "macos")]
pub const VK_VOLUME_MUTE: u16 = 0xAD;
#[cfg(target_os = "macos")]
pub const VK_VOLUME_DOWN: u16 = 0xAE;
#[cfg(target_os = "macos")]
pub const VK_VOLUME_UP: u16 = 0xAF;
#[cfg(target_os = "macos")]
pub const VK_MEDIA_NEXT_TRACK: u16 = 0xB0;
#[cfg(target_os = "macos")]
pub const VK_MEDIA_PREV_TRACK: u16 = 0xB1;
#[cfg(target_os = "macos")]
pub const VK_MEDIA_PLAY_PAUSE: u16 = 0xB3;

#[cfg(target_os = "macos")]
fn is_mouse_button_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_MOUSE_MIDDLE | VK_MOUSE_X1 | VK_MOUSE_X2 | VK_MOUSE_X3 | VK_MOUSE_X4
    )
}

#[cfg(target_os = "macos")]
fn is_media_key_vk(vk: u16) -> bool {
    matches!(
        vk,
        VK_VOLUME_MUTE
            | VK_VOLUME_DOWN
            | VK_VOLUME_UP
            | VK_MEDIA_NEXT_TRACK
            | VK_MEDIA_PREV_TRACK
            | VK_MEDIA_PLAY_PAUSE
    )
}

#[cfg(target_os = "macos")]
pub(crate) fn is_native_tap_vk(vk: u16) -> bool {
    is_mouse_button_vk(vk) || is_media_key_vk(vk)
}

pub(crate) const INTERNAL_EXTRA_INFO: usize = 0x5341_5949_544B;
#[cfg(target_os = "macos")]
const CONTEXT_DEBUG_SHORTCUT: &str = "Control+Shift+F8";
#[cfg(target_os = "linux")]
const CONTEXT_DEBUG_SHORTCUT: &str = "Ctrl+Shift+F8";

#[derive(Clone, Debug)]
pub struct HotkeyBinding {
    pub vk: u16,
    pub mods: u8,
    pub profile_id: Option<String>,
    pub press_hold_mode: bool,
}

#[derive(Clone, Default)]
struct RegisteredSet {
    bindings: Vec<HotkeyBinding>,
    shortcuts: Vec<String>,
}

#[derive(Default)]
struct PortablePressState {
    pressed: AtomicBool,
    started: AtomicBool,
    /// 按下时听写已经在进行，延迟到松手时停止一次，避免按下与松手各停一次。
    stop_on_release: AtomicBool,
    sequence: AtomicU32,
}

struct PortableBindingGroup {
    shortcut: String,
    toggle_profile_id: Option<Option<String>>,
    press_hold_profile_id: Option<Option<String>>,
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct CapsLockBinding {
    mods: u8,
    profile_id: Option<String>,
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct FnDictationGroup {
    mods: u8,
    toggle_profile_id: Option<Option<String>>,
    press_hold_profile_id: Option<Option<String>>,
    press_state: Arc<PortablePressState>,
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
struct FnAssistantBinding {
    mods: u8,
    action: crate::application::assistant::AssistantAction,
    trigger_mode: crate::state::ShortcutTriggerMode,
}

#[cfg(target_os = "macos")]
#[derive(Clone)]
struct MouseSideDictationGroup {
    vk: u16,
    mods: u8,
    toggle_profile_id: Option<Option<String>>,
    press_hold_profile_id: Option<Option<String>>,
    press_state: Arc<PortablePressState>,
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
struct NativeTapAssistantBinding {
    vk: u16,
    mods: u8,
    action: crate::application::assistant::AssistantAction,
    trigger_mode: crate::state::ShortcutTriggerMode,
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, PartialEq, Eq)]
struct KeyboardTapHandle {
    native: usize,
    monitor_caps_lock: bool,
    monitor_fn_key: bool,
    monitor_escape: bool,
    monitor_mouse_side: bool,
    monitor_media_key: bool,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
enum LinuxHotkeyBackend {
    Kde,
    Portal,
    Tauri,
}

#[cfg(target_os = "linux")]
fn linux_hotkey_backend() -> LinuxHotkeyBackend {
    static BACKEND: OnceLock<LinuxHotkeyBackend> = OnceLock::new();
    *BACKEND.get_or_init(|| {
        if crate::linux_native::hotkey::available() {
            return LinuxHotkeyBackend::Kde;
        }
        let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|value| value == "wayland");
        if is_wayland && crate::linux_native::portal_hotkey::available() {
            LinuxHotkeyBackend::Portal
        } else {
            LinuxHotkeyBackend::Tauri
        }
    })
}

static APP: OnceLock<AppHandle> = OnceLock::new();
static DICTATION_SHORTCUTS: OnceLock<Mutex<RegisteredSet>> = OnceLock::new();
static SUBTITLE_SHORTCUT: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static DICTATION_ACTIVE: AtomicBool = AtomicBool::new(false);
static CAPTURING: AtomicBool = AtomicBool::new(false);
#[cfg(any(target_os = "macos", target_os = "linux"))]
static CONTEXT_DEBUG_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "macos")]
static CAPS_LOCK_BINDINGS: OnceLock<Mutex<Vec<CapsLockBinding>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static FN_DICTATION_GROUPS: OnceLock<Mutex<Vec<FnDictationGroup>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static FN_ASSISTANT_BINDINGS: OnceLock<Mutex<Vec<FnAssistantBinding>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static FN_ACTIVE_DICTATION: OnceLock<Mutex<Option<u8>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static FN_ACTIVE_ASSISTANT: OnceLock<
    Mutex<Option<(crate::application::assistant::AssistantAction, crate::state::ShortcutTriggerMode)>>,
> = OnceLock::new();
#[cfg(target_os = "macos")]
static MOUSE_SIDE_DICTATION_GROUPS: OnceLock<Mutex<Vec<MouseSideDictationGroup>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static MOUSE_SIDE_ACTIVE_DICTATION: OnceLock<Mutex<Option<(u16, u8)>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static NATIVE_TAP_ASSISTANT_BINDINGS: OnceLock<Mutex<Vec<NativeTapAssistantBinding>>> =
    OnceLock::new();
#[cfg(target_os = "macos")]
static NATIVE_TAP_ACTIVE_ASSISTANT: OnceLock<
    Mutex<
        Option<(
            u16,
            crate::application::assistant::AssistantAction,
            crate::state::ShortcutTriggerMode,
        )>,
    >,
> = OnceLock::new();
#[cfg(target_os = "macos")]
static NATIVE_TAP_SUBTITLE_BINDING: OnceLock<Mutex<Option<(u16, u8)>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static NATIVE_TAP_ACTIVE_SUBTITLE: OnceLock<Mutex<Option<u16>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static MOUSE_CAPTURED_DOWN_VK: AtomicU16 = AtomicU16::new(0);
#[cfg(target_os = "macos")]
static KEYBOARD_TAP: OnceLock<Mutex<Option<KeyboardTapHandle>>> = OnceLock::new();
#[cfg(target_os = "macos")]
static ESCAPE_TRIGGERED: AtomicBool = AtomicBool::new(false);

pub fn init(app: AppHandle) {
    let _ = APP.set(app);
    let _ = DICTATION_SHORTCUTS.set(Mutex::new(RegisteredSet::default()));
    let _ = SUBTITLE_SHORTCUT.set(Mutex::new(None));
    #[cfg(target_os = "macos")]
    {
        let _ = CAPS_LOCK_BINDINGS.set(Mutex::new(Vec::new()));
        let _ = FN_DICTATION_GROUPS.set(Mutex::new(Vec::new()));
        let _ = FN_ASSISTANT_BINDINGS.set(Mutex::new(Vec::new()));
        let _ = FN_ACTIVE_DICTATION.set(Mutex::new(None));
        let _ = FN_ACTIVE_ASSISTANT.set(Mutex::new(None));
        let _ = MOUSE_SIDE_DICTATION_GROUPS.set(Mutex::new(Vec::new()));
        let _ = MOUSE_SIDE_ACTIVE_DICTATION.set(Mutex::new(None));
        let _ = NATIVE_TAP_ASSISTANT_BINDINGS.set(Mutex::new(Vec::new()));
        let _ = NATIVE_TAP_ACTIVE_ASSISTANT.set(Mutex::new(None));
        let _ = NATIVE_TAP_SUBTITLE_BINDING.set(Mutex::new(None));
        let _ = NATIVE_TAP_ACTIVE_SUBTITLE.set(Mutex::new(None));
        let _ = KEYBOARD_TAP.set(Mutex::new(None));
    }
}

pub(crate) fn is_capturing() -> bool {
    CAPTURING.load(Ordering::SeqCst)
}

pub fn set_dictation_active(active: bool) {
    DICTATION_ACTIVE.store(active, Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    {
        if !active {
            ESCAPE_TRIGGERED.store(false, Ordering::SeqCst);
        }
        if let Err(error) = refresh_keyboard_tap() {
            crate::dlog!("[hotkey] 更新 macOS Esc 监听失败: {error}");
            if active {
                if let Some(app) = APP.get() {
                    let _ = app.emit(
                        "dictation-shortcut-error",
                        serde_json::json!({
                            "message": format!("监听 Esc 取消失败：{error}"),
                            "key_code": "Escape"
                        }),
                    );
                }
            }
        }
    }
}

pub fn set_context_debug_active(active: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        return set_macos_context_debug_active(active);
    }
    #[cfg(target_os = "linux")]
    {
        return set_linux_context_debug_active(active);
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = active;
        Ok(())
    }
    #[cfg(windows)]
    {
        let _ = active;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn set_linux_context_debug_active(active: bool) -> Result<(), String> {
    let app = APP
        .get()
        .ok_or_else(|| "全局快捷键尚未初始化".to_string())?;
    let previous = CONTEXT_DEBUG_ACTIVE.swap(active, Ordering::SeqCst);
    if previous == active {
        return Ok(());
    }
    if active {
        let result = register_accelerator(
            app,
            CONTEXT_DEBUG_SHORTCUT,
            "context-debug",
            "当前软件上下文调试",
            |app, pressed| {
                if pressed && !CAPTURING.load(Ordering::SeqCst) {
                    crate::active_app_context::request_debug_capture(app.clone());
                }
            },
        );
        if let Err(error) = result {
            CONTEXT_DEBUG_ACTIVE.store(false, Ordering::SeqCst);
            return Err(format!("注册上下文调试快捷键 Ctrl+Shift+F8 失败：{error}"));
        }
    } else {
        unregister_accelerator(app, CONTEXT_DEBUG_SHORTCUT, "context-debug");
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn set_macos_context_debug_active(active: bool) -> Result<(), String> {
    let app = APP
        .get()
        .ok_or_else(|| "全局快捷键尚未初始化".to_string())?;
    let previous = CONTEXT_DEBUG_ACTIVE.swap(active, Ordering::SeqCst);
    if previous == active {
        return Ok(());
    }
    if active {
        if let Err(error) =
            app.global_shortcut()
                .on_shortcut(CONTEXT_DEBUG_SHORTCUT, |app, _, event| {
                    if is_capturing() {
                        return;
                    }
                    if event.state == ShortcutState::Pressed
                        && CONTEXT_DEBUG_ACTIVE.load(Ordering::SeqCst)
                    {
                        crate::active_app_context::request_debug_capture(app.clone());
                    }
                })
        {
            CONTEXT_DEBUG_ACTIVE.store(false, Ordering::SeqCst);
            return Err(format!("注册上下文调试快捷键 Ctrl+Shift+F8 失败：{error}"));
        }
    } else {
        if let Err(error) = app.global_shortcut().unregister(CONTEXT_DEBUG_SHORTCUT) {
            CONTEXT_DEBUG_ACTIVE.store(true, Ordering::SeqCst);
            return Err(format!("注销上下文调试快捷键失败：{error}"));
        }
    }
    Ok(())
}

fn dispatch_dictation_group_key(
    app: &AppHandle,
    pressed: bool,
    press_state: &Arc<PortablePressState>,
    toggle_profile_id: &Option<Option<String>>,
    press_hold_profile_id: &Option<Option<String>>,
) {
    if pressed {
        if press_hold_profile_id.is_none() {
            if let Some(profile_id) = toggle_profile_id.clone() {
                crate::application::dictation::request_toggle_with_profile(
                    app.clone(),
                    profile_id,
                );
            }
            return;
        }
        if press_state.pressed.swap(true, Ordering::SeqCst) {
            return;
        }
        press_state.started.store(false, Ordering::SeqCst);
        press_state.stop_on_release.store(false, Ordering::SeqCst);
        let sequence = press_state
            .sequence
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let profile_id = press_hold_profile_id
            .clone()
            .expect("press-hold profile exists");
        if DICTATION_ACTIVE.load(Ordering::SeqCst) {
            press_state.stop_on_release.store(true, Ordering::SeqCst);
            return;
        }
        if toggle_profile_id.is_none() {
            press_state.started.store(true, Ordering::SeqCst);
            crate::application::dictation::request_start_with_profile(app.clone(), profile_id);
            return;
        }
        let delayed_app = app.clone();
        let delayed_state = press_state.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(260));
            if delayed_state.pressed.load(Ordering::SeqCst)
                && delayed_state.sequence.load(Ordering::SeqCst) == sequence
            {
                delayed_state.started.store(true, Ordering::SeqCst);
                crate::application::dictation::request_start_with_profile(delayed_app, profile_id);
            }
        });
    } else {
        if press_hold_profile_id.is_none() || !press_state.pressed.swap(false, Ordering::SeqCst) {
            return;
        }
        press_state.sequence.fetch_add(1, Ordering::SeqCst);
        if press_state.stop_on_release.swap(false, Ordering::SeqCst)
            || press_state.started.swap(false, Ordering::SeqCst)
        {
            crate::application::dictation::request_stop(app.clone());
        } else if let Some(profile_id) = toggle_profile_id.clone() {
            crate::application::dictation::request_toggle_with_profile(app.clone(), profile_id);
        }
    }
}

fn register_bindings(app: &AppHandle, bindings: &[HotkeyBinding]) -> Result<Vec<String>, String> {
    let mut groups = Vec::<PortableBindingGroup>::new();
    #[cfg(target_os = "macos")]
    let mut caps_lock_bindings = Vec::<CapsLockBinding>::new();
    #[cfg(target_os = "macos")]
    let mut fn_groups = Vec::<FnDictationGroup>::new();
    #[cfg(target_os = "macos")]
    let mut mouse_side_groups = Vec::<MouseSideDictationGroup>::new();
    for binding in bindings {
        if binding.mods & MOD_CAPSLOCK != 0 {
            return Err("Caps Lock 组合修饰键目前仅支持 Windows".into());
        }
        #[cfg(target_os = "macos")]
        if binding.vk == 0x14 {
            if binding.press_hold_mode {
                return Err("macOS 的 Caps Lock 仅支持按一下开关模式".into());
            }
            if caps_lock_bindings.iter().any(|item| item.mods == binding.mods) {
                return Err("Caps Lock 开关快捷键重复".into());
            }
            caps_lock_bindings.push(CapsLockBinding {
                mods: binding.mods,
                profile_id: binding.profile_id.clone(),
            });
            continue;
        }
        #[cfg(target_os = "macos")]
        if binding.vk == VK_FN {
            let group = if let Some(group) = fn_groups.iter_mut().find(|group| group.mods == binding.mods) {
                group
            } else {
                fn_groups.push(FnDictationGroup {
                    mods: binding.mods,
                    toggle_profile_id: None,
                    press_hold_profile_id: None,
                    press_state: Arc::new(PortablePressState::default()),
                });
                fn_groups.last_mut().expect("fn dictation group")
            };
            let target = if binding.press_hold_mode {
                &mut group.press_hold_profile_id
            } else {
                &mut group.toggle_profile_id
            };
            if target.is_some() {
                return Err("Fn 快捷键的相同触发方式重复".into());
            }
            *target = Some(binding.profile_id.clone());
            continue;
        }
        #[cfg(target_os = "macos")]
        if is_native_tap_vk(binding.vk) {
            let group = if let Some(group) = mouse_side_groups
                .iter_mut()
                .find(|group| group.vk == binding.vk && group.mods == binding.mods)
            {
                group
            } else {
                mouse_side_groups.push(MouseSideDictationGroup {
                    vk: binding.vk,
                    mods: binding.mods,
                    toggle_profile_id: None,
                    press_hold_profile_id: None,
                    press_state: Arc::new(PortablePressState::default()),
                });
                mouse_side_groups.last_mut().expect("mouse side dictation group")
            };
            let target = if binding.press_hold_mode {
                &mut group.press_hold_profile_id
            } else {
                &mut group.toggle_profile_id
            };
            if target.is_some() {
                return Err("特殊按键快捷键的相同触发方式重复".into());
            }
            *target = Some(binding.profile_id.clone());
            continue;
        }
        let shortcut = shortcut_string(binding.vk, binding.mods)
            .ok_or_else(|| "当前平台不支持这个快捷键".to_string())?;
        let group = if let Some(group) = groups.iter_mut().find(|group| group.shortcut == shortcut)
        {
            group
        } else {
            groups.push(PortableBindingGroup {
                shortcut: shortcut.clone(),
                toggle_profile_id: None,
                press_hold_profile_id: None,
            });
            groups.last_mut().expect("portable shortcut group")
        };
        let target = if binding.press_hold_mode {
            &mut group.press_hold_profile_id
        } else {
            &mut group.toggle_profile_id
        };
        if target.is_some() {
            return Err(format!("快捷键 {shortcut} 的相同触发方式重复"));
        }
        *target = Some(binding.profile_id.clone());
    }

    let mut shortcuts = Vec::with_capacity(groups.len());
    for group in groups {
        let shortcut = group.shortcut;
        let toggle_profile_id = group.toggle_profile_id;
        let press_hold_profile_id = group.press_hold_profile_id;
        let press_state = Arc::new(PortablePressState::default());
        let action_unique = dictation_action_id(&shortcut);
        let action_friendly = shortcut.clone();
        if let Err(error) = register_accelerator(
            app,
            shortcut.as_str(),
            &action_unique,
            &action_friendly,
            move |app, pressed| {
                if is_capturing() {
                    return;
                }
                dispatch_dictation_group_key(
                    app,
                    pressed,
                    &press_state,
                    &toggle_profile_id,
                    &press_hold_profile_id,
                );
            },
        ) {
            unregister_shortcuts(app, &shortcuts);
            return Err(format!("注册快捷键 {shortcut} 失败：{error}"));
        }
        shortcuts.push(shortcut);
    }
    #[cfg(target_os = "macos")]
    if let Err(error) = configure_caps_lock(caps_lock_bindings) {
        unregister_shortcuts(app, &shortcuts);
        return Err(error);
    }
    #[cfg(target_os = "macos")]
    if let Err(error) = configure_fn_dictation(fn_groups) {
        let _ = configure_caps_lock(Vec::new());
        unregister_shortcuts(app, &shortcuts);
        return Err(error);
    }
    #[cfg(target_os = "macos")]
    if let Err(error) = configure_mouse_side_dictation(mouse_side_groups) {
        let _ = configure_fn_dictation(Vec::new());
        let _ = configure_caps_lock(Vec::new());
        unregister_shortcuts(app, &shortcuts);
        return Err(error);
    }
    Ok(shortcuts)
}

fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn dictation_action_id(shortcut: &str) -> String {
    format!("dictation-{:016x}", fnv1a(shortcut))
}

fn subtitle_action_id(shortcut: &str) -> String {
    format!("subtitle-{:016x}", fnv1a(shortcut))
}

pub(crate) fn assistant_action_id(
    action: crate::application::assistant::AssistantAction,
) -> String {
    match action {
        crate::application::assistant::AssistantAction::TranslateSpeech => {
            "assistant-translate-speech".into()
        }
        crate::application::assistant::AssistantAction::EditSelection => {
            "assistant-edit-selection".into()
        }
        crate::application::assistant::AssistantAction::Ask => "assistant-ask".into(),
    }
}

/// 注册一个全局快捷键：KDE 会话走 KGlobalAccel；非 KDE Wayland 走 xdg portal；
/// 其余（X11、macOS）走 Tauri 的 global-shortcut。
pub(crate) fn register_accelerator(
    app: &AppHandle,
    shortcut: &str,
    action_unique: &str,
    action_friendly: &str,
    callback: impl Fn(&AppHandle, bool) + Send + Sync + 'static,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    match linux_hotkey_backend() {
        LinuxHotkeyBackend::Kde => {
            let app = app.clone();
            return crate::linux_native::hotkey::register(
                action_unique,
                action_friendly,
                shortcut,
                move |pressed| callback(&app, pressed),
            );
        }
        LinuxHotkeyBackend::Portal => {
            let app = app.clone();
            return crate::linux_native::portal_hotkey::register(
                action_unique,
                action_friendly,
                shortcut,
                move |pressed| callback(&app, pressed),
            );
        }
        LinuxHotkeyBackend::Tauri => {}
    }
    app.global_shortcut()
        .on_shortcut(shortcut, move |app, _, event| {
            callback(app, event.state == ShortcutState::Pressed);
        })
        .map_err(|error| error.to_string())
}

pub(crate) fn unregister_accelerator(app: &AppHandle, shortcut: &str, action_unique: &str) {
    #[cfg(target_os = "linux")]
    match linux_hotkey_backend() {
        LinuxHotkeyBackend::Kde => {
            crate::linux_native::hotkey::unregister(action_unique);
            return;
        }
        LinuxHotkeyBackend::Portal => {
            crate::linux_native::portal_hotkey::unregister(action_unique);
            return;
        }
        LinuxHotkeyBackend::Tauri => {}
    }
    let _ = app.global_shortcut().unregister(shortcut);
}

fn unregister_shortcuts(app: &AppHandle, shortcuts: &[String]) {
    for shortcut in shortcuts {
        unregister_accelerator(app, shortcut.as_str(), &dictation_action_id(shortcut));
    }
}

/// 事务式替换全部听写快捷键；新集合注册失败时恢复旧集合。
pub fn set_hotkeys(bindings: &[HotkeyBinding]) -> Result<(), String> {
    let app = APP
        .get()
        .ok_or_else(|| "全局快捷键尚未初始化".to_string())?;
    let storage = DICTATION_SHORTCUTS
        .get()
        .ok_or_else(|| "全局快捷键状态尚未初始化".to_string())?;
    let mut current = storage
        .lock()
        .map_err(|_| "全局快捷键状态锁失败".to_string())?;
    let previous = current.clone();
    unregister_shortcuts(app, &previous.shortcuts);
    #[cfg(target_os = "macos")]
    configure_caps_lock(Vec::new())?;
    #[cfg(target_os = "macos")]
    configure_fn_dictation(Vec::new())?;
    #[cfg(target_os = "macos")]
    configure_mouse_side_dictation(Vec::new())?;
    match register_bindings(app, bindings) {
        Ok(shortcuts) => {
            *current = RegisteredSet {
                bindings: bindings.to_vec(),
                shortcuts,
            };
            Ok(())
        }
        Err(error) => {
            match register_bindings(app, &previous.bindings) {
                Ok(shortcuts) => {
                    *current = RegisteredSet {
                        shortcuts,
                        ..previous
                    }
                }
                Err(restore_error) => {
                    *current = RegisteredSet::default();
                    return Err(format!("{error}；恢复原快捷键失败：{restore_error}"));
                }
            }
            Err(error)
        }
    }
}

fn register_subtitle_shortcut(app: &AppHandle, shortcut: &str) -> Result<(), String> {
    let action_unique = subtitle_action_id(shortcut);
    register_accelerator(
        app,
        shortcut,
        &action_unique,
        shortcut,
        |app, pressed| {
            if is_capturing() {
                return;
            }
            if pressed {
                crate::application::subtitles::request_toggle(app.clone());
            }
        },
    )
    .map_err(|error| format!("注册跨平台字幕快捷键失败：{error}"))
}

pub fn set_subtitle_hotkey(vk: u16, mods: u8) -> Result<(), String> {
    if mods & MOD_CAPSLOCK != 0 {
        return Err("Caps Lock 组合修饰键目前仅支持 Windows".into());
    }
    let app = APP
        .get()
        .ok_or_else(|| "全局快捷键尚未初始化".to_string())?;
    let storage = SUBTITLE_SHORTCUT
        .get()
        .ok_or_else(|| "字幕快捷键状态尚未初始化".to_string())?;
    let mut current = storage
        .lock()
        .map_err(|_| "字幕快捷键状态锁失败".to_string())?;
    #[cfg(target_os = "macos")]
    if is_native_tap_vk(vk) {
        let previous_global = current.take();
        if let Some(old) = &previous_global {
            unregister_accelerator(app, old.as_str(), &subtitle_action_id(old));
        }
        if let Err(error) = configure_native_subtitle_binding(Some((vk, mods))) {
            if let Some(old) = previous_global {
                match register_subtitle_shortcut(app, &old) {
                    Ok(()) => *current = Some(old),
                    Err(restore_error) => {
                        return Err(format!("{error}；恢复原字幕快捷键失败：{restore_error}"));
                    }
                }
            }
            return Err(error);
        }
        return Ok(());
    }
    let shortcut =
        shortcut_string(vk, mods).ok_or_else(|| "当前平台不支持这个字幕快捷键".to_string())?;
    #[cfg(target_os = "macos")]
    let previous_native = current_native_subtitle_binding();
    #[cfg(target_os = "macos")]
    configure_native_subtitle_binding(None)?;
    let previous = current.take();
    if let Some(old) = &previous {
        unregister_accelerator(app, old.as_str(), &subtitle_action_id(old));
    }
    if let Err(error) = register_subtitle_shortcut(app, &shortcut) {
        #[cfg(target_os = "macos")]
        if let Some(old_native) = previous_native {
            if let Err(restore_error) = configure_native_subtitle_binding(Some(old_native)) {
                return Err(format!("{error}；恢复原字幕快捷键失败：{restore_error}"));
            }
        }
        if let Some(old) = previous {
            match register_subtitle_shortcut(app, &old) {
                Ok(()) => *current = Some(old),
                Err(restore_error) => {
                    return Err(format!("{error}；恢复原字幕快捷键失败：{restore_error}"));
                }
            }
        }
        return Err(error);
    }
    *current = Some(shortcut);
    Ok(())
}

/// 字幕热键当前是否已成功注册为全局快捷键。
/// 注册了就不需要前端的焦点兜底，否则同一次按键会 toggle 两次。
pub fn subtitle_hotkey_registered() -> bool {
    #[cfg(target_os = "macos")]
    if current_native_subtitle_binding().is_some() {
        return true;
    }
    SUBTITLE_SHORTCUT
        .get()
        .and_then(|storage| storage.lock().ok())
        .is_some_and(|shortcut| shortcut.is_some())
}

pub fn clear_subtitle_hotkey() {
    unregister(SUBTITLE_SHORTCUT.get());
    #[cfg(target_os = "macos")]
    {
        let _ = configure_native_subtitle_binding(None);
    }
}

pub fn set_capturing(active: bool) {
    CAPTURING.store(active, Ordering::SeqCst);
    #[cfg(target_os = "linux")]
    match linux_hotkey_backend() {
        LinuxHotkeyBackend::Kde => crate::linux_native::hotkey::set_capturing(active),
        LinuxHotkeyBackend::Portal => crate::linux_native::portal_hotkey::set_capturing(active),
        LinuxHotkeyBackend::Tauri => {}
    }
    #[cfg(target_os = "macos")]
    {
        if active {
            clear_active_fn_state();
        }
        let _ = refresh_keyboard_tap();
    }
}

pub fn code_to_vk(code: &str) -> Option<u16> {
    match code.trim() {
        #[cfg(target_os = "macos")]
        "CapsLock" => Some(0x14),
        #[cfg(target_os = "macos")]
        "Fn" => Some(VK_FN),
        #[cfg(target_os = "macos")]
        "MouseMiddle" => Some(VK_MOUSE_MIDDLE),
        #[cfg(target_os = "macos")]
        "MouseX1" => Some(VK_MOUSE_X1),
        #[cfg(target_os = "macos")]
        "MouseX2" => Some(VK_MOUSE_X2),
        #[cfg(target_os = "macos")]
        "MouseX3" => Some(VK_MOUSE_X3),
        #[cfg(target_os = "macos")]
        "MouseX4" => Some(VK_MOUSE_X4),
        #[cfg(target_os = "macos")]
        "AudioVolumeMute" => Some(VK_VOLUME_MUTE),
        #[cfg(target_os = "macos")]
        "AudioVolumeDown" => Some(VK_VOLUME_DOWN),
        #[cfg(target_os = "macos")]
        "AudioVolumeUp" => Some(VK_VOLUME_UP),
        #[cfg(target_os = "macos")]
        "MediaTrackNext" => Some(VK_MEDIA_NEXT_TRACK),
        #[cfg(target_os = "macos")]
        "MediaTrackPrevious" => Some(VK_MEDIA_PREV_TRACK),
        #[cfg(target_os = "macos")]
        "MediaPlayPause" => Some(VK_MEDIA_PLAY_PAUSE),
        "NumLock" => Some(0x90),
        "Space" => Some(0x20),
        "Enter" => Some(0x0d),
        "NumpadEnter" => Some(0x10d),
        "NumpadEqual" => Some(0x10e),
        "Tab" => Some(0x09),
        "Escape" => Some(0x1b),
        "Backspace" => Some(0x08),
        "Backquote" => Some(0xc0),
        "Backslash" => Some(0xdc),
        "Minus" => Some(0xbd),
        "Equal" => Some(0xbb),
        "BracketLeft" => Some(0xdb),
        "BracketRight" => Some(0xdd),
        "Semicolon" => Some(0xba),
        "Quote" => Some(0xde),
        "Comma" => Some(0xbc),
        "Period" => Some(0xbe),
        "Slash" => Some(0xbf),
        "ArrowLeft" => Some(0x25),
        "ArrowUp" => Some(0x26),
        "ArrowRight" => Some(0x27),
        "ArrowDown" => Some(0x28),
        "Insert" => Some(0x2d),
        "Delete" => Some(0x2e),
        "Home" => Some(0x24),
        "End" => Some(0x23),
        "PageUp" => Some(0x21),
        "PageDown" => Some(0x22),
        "Pause" => Some(0x13),
        "PrintScreen" => Some(0x2c),
        "NumpadMultiply" => Some(0x6a),
        "NumpadAdd" => Some(0x6b),
        "NumpadSubtract" => Some(0x6d),
        "NumpadDecimal" => Some(0x6e),
        "NumpadDivide" => Some(0x6f),
        value if value.len() == 7 && value.starts_with("Numpad") => value
            .as_bytes()
            .get(6)
            .copied()
            .filter(|byte| byte.is_ascii_digit())
            .map(|byte| 0x60 + u16::from(byte - b'0')),
        value if value.len() == 4 && value.starts_with("Key") => {
            value.as_bytes().get(3).copied().map(u16::from)
        }
        value if value.len() == 6 && value.starts_with("Digit") => {
            value.as_bytes().get(5).copied().map(u16::from)
        }
        value if value.starts_with('F') => value[1..]
            .parse::<u16>()
            .ok()
            .filter(|value| (1..=24).contains(value))
            .map(|value| 0x70 + value - 1),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn clear_active_fn_state() {
    if let Some(slot) = FN_ACTIVE_DICTATION.get() {
        if let Ok(mut active) = slot.lock() {
            *active = None;
        }
    }
    if let Some(slot) = FN_ACTIVE_ASSISTANT.get() {
        if let Ok(mut active) = slot.lock() {
            *active = None;
        }
    }
    if let Some(slot) = MOUSE_SIDE_ACTIVE_DICTATION.get() {
        if let Ok(mut active) = slot.lock() {
            *active = None;
        }
    }
    if let Some(slot) = NATIVE_TAP_ACTIVE_ASSISTANT.get() {
        if let Ok(mut active) = slot.lock() {
            *active = None;
        }
    }
    if let Some(slot) = NATIVE_TAP_ACTIVE_SUBTITLE.get() {
        if let Ok(mut active) = slot.lock() {
            *active = None;
        }
    }
}

#[cfg(target_os = "macos")]
fn configure_caps_lock(bindings: Vec<CapsLockBinding>) -> Result<(), String> {
    let require_caps_lock = !bindings.is_empty();
    let storage = CAPS_LOCK_BINDINGS
        .get()
        .ok_or_else(|| "Caps Lock 快捷键状态尚未初始化".to_string())?;
    *storage
        .lock()
        .map_err(|_| "Caps Lock 快捷键状态锁失败".to_string())? = bindings;
    if let Err(error) = refresh_keyboard_tap() {
        if let Ok(mut current) = storage.lock() {
            current.clear();
        }
        return Err(error);
    }
    if require_caps_lock && !crate::macos_native::input_monitoring_granted() {
        if let Ok(mut current) = storage.lock() {
            current.clear();
        }
        let _ = refresh_keyboard_tap();
        return Err("快速响应 Caps Lock 需要“输入监控”权限；请在系统设置 → 隐私与安全性 → 输入监控中授权，随后重启说吧!".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn configure_fn_dictation(groups: Vec<FnDictationGroup>) -> Result<(), String> {
    clear_active_fn_state();
    let storage = FN_DICTATION_GROUPS
        .get()
        .ok_or_else(|| "Fn 快捷键状态尚未初始化".to_string())?;
    *storage
        .lock()
        .map_err(|_| "Fn 快捷键状态锁失败".to_string())? = groups;
    if let Err(error) = refresh_keyboard_tap() {
        if let Ok(mut current) = storage.lock() {
            current.clear();
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn set_assistant_fn_bindings(
    bindings: Vec<(
        u8,
        crate::application::assistant::AssistantAction,
        crate::state::ShortcutTriggerMode,
    )>,
) -> Result<(), String> {
    let storage = FN_ASSISTANT_BINDINGS
        .get()
        .ok_or_else(|| "智能助手 Fn 快捷键状态尚未初始化".to_string())?;
    let previous = storage
        .lock()
        .map_err(|_| "智能助手 Fn 快捷键状态锁失败".to_string())?
        .clone();
    *storage
        .lock()
        .map_err(|_| "智能助手 Fn 快捷键状态锁失败".to_string())? = bindings
        .into_iter()
        .map(|(mods, action, trigger_mode)| FnAssistantBinding {
            mods,
            action,
            trigger_mode,
        })
        .collect();
    if let Err(error) = refresh_keyboard_tap() {
        if let Ok(mut current) = storage.lock() {
            *current = previous;
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn set_assistant_tap_bindings(
    bindings: Vec<(
        u16,
        u8,
        crate::application::assistant::AssistantAction,
        crate::state::ShortcutTriggerMode,
    )>,
) -> Result<(), String> {
    if let Some(slot) = NATIVE_TAP_ACTIVE_ASSISTANT.get() {
        if let Ok(mut active) = slot.lock() {
            *active = None;
        }
    }
    let storage = NATIVE_TAP_ASSISTANT_BINDINGS
        .get()
        .ok_or_else(|| "智能助手原生按键状态尚未初始化".to_string())?;
    let previous = storage
        .lock()
        .map_err(|_| "智能助手原生按键状态锁失败".to_string())?
        .clone();
    *storage
        .lock()
        .map_err(|_| "智能助手原生按键状态锁失败".to_string())? = bindings
        .into_iter()
        .map(|(vk, mods, action, trigger_mode)| NativeTapAssistantBinding {
            vk,
            mods,
            action,
            trigger_mode,
        })
        .collect();
    if let Err(error) = refresh_keyboard_tap() {
        if let Ok(mut current) = storage.lock() {
            *current = previous;
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn current_native_subtitle_binding() -> Option<(u16, u8)> {
    NATIVE_TAP_SUBTITLE_BINDING
        .get()
        .and_then(|slot| slot.lock().ok())
        .and_then(|slot| *slot)
}

#[cfg(target_os = "macos")]
fn configure_native_subtitle_binding(binding: Option<(u16, u8)>) -> Result<(), String> {
    if let Some(slot) = NATIVE_TAP_ACTIVE_SUBTITLE.get() {
        if let Ok(mut active) = slot.lock() {
            *active = None;
        }
    }
    let storage = NATIVE_TAP_SUBTITLE_BINDING
        .get()
        .ok_or_else(|| "字幕原生按键状态尚未初始化".to_string())?;
    let previous = *storage
        .lock()
        .map_err(|_| "字幕原生按键状态锁失败".to_string())?;
    *storage
        .lock()
        .map_err(|_| "字幕原生按键状态锁失败".to_string())? = binding;
    if let Err(error) = refresh_keyboard_tap() {
        if let Ok(mut current) = storage.lock() {
            *current = previous;
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn configure_mouse_side_dictation(groups: Vec<MouseSideDictationGroup>) -> Result<(), String> {
    if let Some(slot) = MOUSE_SIDE_ACTIVE_DICTATION.get() {
        if let Ok(mut active) = slot.lock() {
            *active = None;
        }
    }
    let storage = MOUSE_SIDE_DICTATION_GROUPS
        .get()
        .ok_or_else(|| "鼠标侧键快捷键状态尚未初始化".to_string())?;
    *storage
        .lock()
        .map_err(|_| "鼠标侧键快捷键状态锁失败".to_string())? = groups;
    if let Err(error) = refresh_keyboard_tap() {
        if let Ok(mut current) = storage.lock() {
            current.clear();
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn keyboard_tap_requirements(
    capturing: bool,
    has_caps_lock_binding: bool,
    has_fn_binding: bool,
    dictation_active: bool,
    has_mouse_side_binding: bool,
    has_media_key_binding: bool,
) -> (bool, bool, bool, bool, bool) {
    (
        capturing || has_caps_lock_binding,
        capturing || has_fn_binding,
        dictation_active,
        capturing || has_mouse_side_binding,
        capturing || has_media_key_binding,
    )
}

/// 主快捷键或任一已启用的快捷键方案用了 Caps Lock。
#[cfg(target_os = "macos")]
pub(crate) fn has_caps_lock_binding() -> bool {
    CAPS_LOCK_BINDINGS
        .get()
        .and_then(|bindings| bindings.lock().ok())
        .is_some_and(|bindings| !bindings.is_empty())
}

/// 按当前绑定启动、调整或停止事件过滤器；所需状态与运行中的一致时无操作。
/// 缺少辅助功能权限时启动失败且不留状态，授权后再次调用即可补上。
#[cfg(target_os = "macos")]
pub(crate) fn refresh_keyboard_tap() -> Result<(), String> {
    let has_caps_lock_binding = has_caps_lock_binding();
    let has_fn_binding = FN_DICTATION_GROUPS
        .get()
        .and_then(|groups| groups.lock().ok())
        .is_some_and(|groups| !groups.is_empty())
        || FN_ASSISTANT_BINDINGS
            .get()
            .and_then(|bindings| bindings.lock().ok())
            .is_some_and(|bindings| !bindings.is_empty());
    let has_tap_kind = |pred: fn(u16) -> bool| -> bool {
        MOUSE_SIDE_DICTATION_GROUPS
            .get()
            .and_then(|groups| groups.lock().ok())
            .is_some_and(|groups| groups.iter().any(|g| pred(g.vk)))
            || NATIVE_TAP_ASSISTANT_BINDINGS
                .get()
                .and_then(|bindings| bindings.lock().ok())
                .is_some_and(|bindings| bindings.iter().any(|b| pred(b.vk)))
            || current_native_subtitle_binding().is_some_and(|(vk, _)| pred(vk))
    };
    let has_mouse_side_binding = has_tap_kind(is_mouse_button_vk);
    let has_media_key_binding = has_tap_kind(is_media_key_vk);
    let (want_caps_lock, monitor_fn_key, monitor_escape, monitor_mouse_side, monitor_media_key) =
        keyboard_tap_requirements(
            CAPTURING.load(Ordering::SeqCst),
            has_caps_lock_binding,
            has_fn_binding,
            DICTATION_ACTIVE.load(Ordering::SeqCst),
            has_mouse_side_binding,
            has_media_key_binding,
        );
    // 缺少输入监控权限时若还需要监听 Fn、鼠标按键、媒体键或 Esc，先按实际可用能力启动 tap 并如实记录状态，
    // 避免连带瘫痪 Fn 录制和 Esc 取消；授予输入监控权限后再次调用即可重建补上 Caps Lock。
    let monitor_caps_lock = if want_caps_lock
        && (monitor_fn_key || monitor_escape || monitor_mouse_side || monitor_media_key)
        && !crate::macos_native::input_monitoring_granted()
    {
        false
    } else {
        want_caps_lock
    };
    let storage = KEYBOARD_TAP
        .get()
        .ok_or_else(|| "macOS 键盘事件过滤器尚未初始化".to_string())?;
    let mut current = storage
        .lock()
        .map_err(|_| "macOS 键盘事件过滤器状态锁失败".to_string())?;
    let desired = (
        monitor_caps_lock,
        monitor_fn_key,
        monitor_escape,
        monitor_mouse_side,
        monitor_media_key,
    );
    if current.as_ref().is_some_and(|handle| {
        (
            handle.monitor_caps_lock,
            handle.monitor_fn_key,
            handle.monitor_escape,
            handle.monitor_mouse_side,
            handle.monitor_media_key,
        ) == desired
    }) {
        return Ok(());
    }
    if let Some(handle) = current.take() {
        crate::macos_native::stop_keyboard_tap(handle.native);
    }
    if monitor_caps_lock
        || monitor_fn_key
        || monitor_escape
        || monitor_mouse_side
        || monitor_media_key
    {
        let native = crate::macos_native::start_keyboard_tap(
            handle_caps_lock_event,
            handle_fn_key_event,
            handle_escape_event,
            handle_mouse_side_event,
            monitor_caps_lock,
            monitor_fn_key,
            monitor_escape,
            monitor_mouse_side,
            monitor_media_key,
        )?;
        *current = Some(KeyboardTapHandle {
            native,
            monitor_caps_lock,
            monitor_fn_key,
            monitor_escape,
            monitor_mouse_side,
            monitor_media_key,
        });
    }
    Ok(())
}

#[cfg(target_os = "macos")]
unsafe extern "C" fn handle_fn_key_event(
    _context: *mut std::ffi::c_void,
    pressed: bool,
    flags: u64,
) -> bool {
    if CAPTURING.load(Ordering::SeqCst) {
        if pressed {
            if let Some(app) = APP.get() {
                let _ = app.emit(
                    "hotkey-capture-lock-key",
                    serde_json::json!({ "vk": VK_FN, "mods": macos_modifiers(flags) }),
                );
            }
        }
        return true;
    }
    let mods = macos_modifiers(flags);
    if !pressed {
        let active_dictation = FN_ACTIVE_DICTATION
            .get()
            .and_then(|slot| slot.lock().ok())
            .and_then(|mut slot| slot.take());
        if let Some(active_mods) = active_dictation {
            let group = FN_DICTATION_GROUPS
                .get()
                .and_then(|groups| groups.lock().ok())
                .and_then(|groups| groups.iter().find(|g| g.mods == active_mods).cloned());
            if let (Some(group), Some(app)) = (group, APP.get()) {
                dispatch_dictation_group_key(
                    app,
                    false,
                    &group.press_state,
                    &group.toggle_profile_id,
                    &group.press_hold_profile_id,
                );
            }
            return true;
        }
        let active_assistant = FN_ACTIVE_ASSISTANT
            .get()
            .and_then(|slot| slot.lock().ok())
            .and_then(|mut slot| slot.take());
        if let Some((action, trigger_mode)) = active_assistant {
            if let Some(app) = APP.get() {
                crate::application::assistant::handle_native_fn_shortcut(
                    app.clone(),
                    action,
                    trigger_mode,
                    false,
                );
            }
            return true;
        }
        return false;
    }
    if let Some(group) = FN_DICTATION_GROUPS
        .get()
        .and_then(|groups| groups.lock().ok())
        .and_then(|groups| groups.iter().find(|g| g.mods == mods).cloned())
    {
        if let Some(slot) = FN_ACTIVE_DICTATION.get() {
            if let Ok(mut active) = slot.lock() {
                *active = Some(group.mods);
            }
        }
        if let Some(app) = APP.get() {
            dispatch_dictation_group_key(
                app,
                true,
                &group.press_state,
                &group.toggle_profile_id,
                &group.press_hold_profile_id,
            );
        }
        return true;
    }
    if let Some(binding) = FN_ASSISTANT_BINDINGS
        .get()
        .and_then(|bindings| bindings.lock().ok())
        .and_then(|bindings| bindings.iter().find(|b| b.mods == mods).copied())
    {
        if let Some(slot) = FN_ACTIVE_ASSISTANT.get() {
            if let Ok(mut active) = slot.lock() {
                *active = Some((binding.action, binding.trigger_mode));
            }
        }
        if let Some(app) = APP.get() {
            crate::application::assistant::handle_native_fn_shortcut(
                app.clone(),
                binding.action,
                binding.trigger_mode,
                true,
            );
        }
        return true;
    }
    false
}

#[cfg(target_os = "macos")]
unsafe extern "C" fn handle_caps_lock_event(
    _context: *mut std::ffi::c_void,
    flags: u64,
    trigger: bool,
) -> bool {
    if CAPTURING.load(Ordering::SeqCst) {
        if trigger {
            if let Some(app) = APP.get() {
                let _ = app.emit(
                    "hotkey-capture-lock-key",
                    serde_json::json!({ "vk": 0x14, "mods": macos_modifiers(flags) }),
                );
            }
        }
        return true;
    }
    let mods = macos_modifiers(flags);
    let binding = CAPS_LOCK_BINDINGS
        .get()
        .and_then(|bindings| bindings.lock().ok())
        .and_then(|bindings| bindings.iter().find(|item| item.mods == mods).cloned());
    let Some(binding) = binding else {
        return false;
    };
    if trigger {
        if let Some(app) = APP.get() {
            crate::application::dictation::request_toggle_with_profile(
                app.clone(),
                binding.profile_id,
            );
        }
    }
    true
}

#[cfg(target_os = "macos")]
unsafe extern "C" fn handle_mouse_side_event(
    _context: *mut std::ffi::c_void,
    vk: u16,
    pressed: bool,
    flags: u64,
) -> bool {
    if CAPTURING.load(Ordering::SeqCst) {
        if pressed {
            MOUSE_CAPTURED_DOWN_VK.store(vk, Ordering::SeqCst);
            if let Some(app) = APP.get() {
                let _ = app.emit(
                    "hotkey-capture-lock-key",
                    serde_json::json!({ "vk": vk, "down": true, "mods": macos_modifiers(flags) }),
                );
            }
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
        return true;
    }
    let mods = macos_modifiers(flags);
    if !pressed {
        let active = MOUSE_SIDE_ACTIVE_DICTATION
            .get()
            .and_then(|slot| slot.lock().ok())
            .and_then(|mut slot| {
                if slot.is_some_and(|(active_vk, _)| active_vk == vk) {
                    slot.take()
                } else {
                    None
                }
            });
        if let Some((active_vk, active_mods)) = active {
            let group = MOUSE_SIDE_DICTATION_GROUPS
                .get()
                .and_then(|groups| groups.lock().ok())
                .and_then(|groups| {
                    groups
                        .iter()
                        .find(|g| g.vk == active_vk && g.mods == active_mods)
                        .cloned()
                });
            if let (Some(group), Some(app)) = (group, APP.get()) {
                dispatch_dictation_group_key(
                    app,
                    false,
                    &group.press_state,
                    &group.toggle_profile_id,
                    &group.press_hold_profile_id,
                );
            }
            return true;
        }
        let active_assistant = NATIVE_TAP_ACTIVE_ASSISTANT
            .get()
            .and_then(|slot| slot.lock().ok())
            .and_then(|mut slot| {
                if slot.is_some_and(|(active_vk, _, _)| active_vk == vk) {
                    slot.take()
                } else {
                    None
                }
            });
        if let Some((_, action, trigger_mode)) = active_assistant {
            if let Some(app) = APP.get() {
                crate::application::assistant::handle_native_fn_shortcut(
                    app.clone(),
                    action,
                    trigger_mode,
                    false,
                );
            }
            return true;
        }
        let active_subtitle = NATIVE_TAP_ACTIVE_SUBTITLE
            .get()
            .and_then(|slot| slot.lock().ok())
            .is_some_and(|mut slot| {
                if *slot == Some(vk) {
                    *slot = None;
                    true
                } else {
                    false
                }
            });
        if active_subtitle {
            return true;
        }
        return false;
    }
    if let Some(group) = MOUSE_SIDE_DICTATION_GROUPS
        .get()
        .and_then(|groups| groups.lock().ok())
        .and_then(|groups| groups.iter().find(|g| g.vk == vk && g.mods == mods).cloned())
    {
        let already_down = MOUSE_SIDE_ACTIVE_DICTATION
            .get()
            .and_then(|slot| slot.lock().ok())
            .is_some_and(|mut active| {
                if active.is_some_and(|(active_vk, _)| active_vk == group.vk) {
                    true
                } else {
                    *active = Some((group.vk, group.mods));
                    false
                }
            });
        if !already_down {
            if let Some(app) = APP.get() {
                dispatch_dictation_group_key(
                    app,
                    true,
                    &group.press_state,
                    &group.toggle_profile_id,
                    &group.press_hold_profile_id,
                );
            }
        }
        return true;
    }
    if let Some(binding) = NATIVE_TAP_ASSISTANT_BINDINGS
        .get()
        .and_then(|bindings| bindings.lock().ok())
        .and_then(|bindings| {
            bindings
                .iter()
                .find(|b| b.vk == vk && b.mods == mods)
                .copied()
        })
    {
        let already_down = NATIVE_TAP_ACTIVE_ASSISTANT
            .get()
            .and_then(|slot| slot.lock().ok())
            .is_some_and(|mut active| {
                if active.is_some_and(|(active_vk, _, _)| active_vk == binding.vk) {
                    true
                } else {
                    *active = Some((binding.vk, binding.action, binding.trigger_mode));
                    false
                }
            });
        if !already_down {
            if let Some(app) = APP.get() {
                crate::application::assistant::handle_native_fn_shortcut(
                    app.clone(),
                    binding.action,
                    binding.trigger_mode,
                    true,
                );
            }
        }
        return true;
    }
    if current_native_subtitle_binding() == Some((vk, mods)) {
        let already_down = NATIVE_TAP_ACTIVE_SUBTITLE
            .get()
            .and_then(|slot| slot.lock().ok())
            .is_some_and(|mut active| {
                if *active == Some(vk) {
                    true
                } else {
                    *active = Some(vk);
                    false
                }
            });
        if !already_down {
            if let Some(app) = APP.get() {
                crate::application::subtitles::request_toggle(app.clone());
            }
        }
        return true;
    }
    false
}

#[cfg(target_os = "macos")]
unsafe extern "C" fn handle_escape_event(_context: *mut std::ffi::c_void, pressed: bool) -> bool {
    if pressed {
        if !DICTATION_ACTIVE.load(Ordering::SeqCst) {
            return false;
        }
        if !ESCAPE_TRIGGERED.swap(true, Ordering::SeqCst) {
            crate::dlog!("[hotkey] 触发 macOS 听写取消");
            if let Some(app) = APP.get() {
                crate::application::dictation::request_cancel(app.clone());
            }
        }
        true
    } else {
        ESCAPE_TRIGGERED.swap(false, Ordering::SeqCst)
    }
}

#[cfg(target_os = "macos")]
fn macos_modifiers(flags: u64) -> u8 {
    let mut mods = 0;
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

pub(crate) fn shortcut_string(vk: u16, mods: u8) -> Option<String> {
    if mods & MOD_CAPSLOCK != 0 {
        return None;
    }
    let mut parts = Vec::new();
    if mods & MOD_CTRL != 0 {
        parts.push("Control".to_string());
    }
    if mods & MOD_SHIFT != 0 {
        parts.push("Shift".to_string());
    }
    if mods & MOD_ALT != 0 {
        parts.push("Alt".to_string());
    }
    if mods & MOD_WIN != 0 {
        #[cfg(target_os = "macos")]
        parts.push("CommandOrControl".to_string());
        #[cfg(not(target_os = "macos"))]
        parts.push("Super".to_string());
    }
    let key = match vk {
        0x20 => "Space".to_string(),
        0x0d => "Enter".to_string(),
        0x10d => "NumpadEnter".to_string(),
        0x10e => "NumpadEqual".to_string(),
        0x09 => "Tab".to_string(),
        0x1b => "Escape".to_string(),
        0x08 => "Backspace".to_string(),
        0xc0 => "Backquote".to_string(),
        0xdc => "Backslash".to_string(),
        0xbd => "Minus".to_string(),
        0xbb => "Equal".to_string(),
        0xdb => "BracketLeft".to_string(),
        0xdd => "BracketRight".to_string(),
        0xba => "Semicolon".to_string(),
        0xde => "Quote".to_string(),
        0xbc => "Comma".to_string(),
        0xbe => "Period".to_string(),
        0xbf => "Slash".to_string(),
        0x25 => "ArrowLeft".to_string(),
        0x26 => "ArrowUp".to_string(),
        0x27 => "ArrowRight".to_string(),
        0x28 => "ArrowDown".to_string(),
        0x2d => "Insert".to_string(),
        0x2e => "Delete".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x13 => "Pause".to_string(),
        0x2c => "PrintScreen".to_string(),
        0x90 => "NumLock".to_string(),
        0x60..=0x69 => format!("Numpad{}", vk - 0x60),
        0x6a => "NumpadMultiply".to_string(),
        0x6b => "NumpadAdd".to_string(),
        0x6d => "NumpadSubtract".to_string(),
        0x6e => "NumpadDecimal".to_string(),
        0x6f => "NumpadDivide".to_string(),
        0x41..=0x5a => char::from_u32(u32::from(vk))?.to_string(),
        0x30..=0x39 => char::from_u32(u32::from(vk))?.to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        _ => return None,
    };
    parts.push(key);
    Some(parts.join("+"))
}

fn unregister(slot: Option<&Mutex<Option<String>>>) {
    let Some(app) = APP.get() else { return };
    let Some(slot) = slot else { return };
    if let Some(shortcut) = slot.lock().expect("shortcut lock").take() {
        unregister_accelerator(app, shortcut.as_str(), &subtitle_action_id(&shortcut));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_key_codes_convert_to_portable_accelerators() {
        for (code, expected) in [
            ("KeyA", "A"),
            ("Digit7", "7"),
            ("Backquote", "Backquote"),
            ("ArrowLeft", "ArrowLeft"),
            ("PageDown", "PageDown"),
            ("NumpadEnter", "NumpadEnter"),
            ("NumpadEqual", "NumpadEqual"),
            ("NumLock", "NumLock"),
            ("F20", "F20"),
            ("F24", "F24"),
        ] {
            let vk = code_to_vk(code).expect("supported browser key code");
            let shortcut = shortcut_string(vk, 0).expect("portable shortcut string");
            assert_eq!(shortcut, expected);
            assert!(
                shortcut
                    .parse::<tauri_plugin_global_shortcut::Shortcut>()
                    .is_ok(),
                "global-shortcut parser should accept {shortcut}"
            );
        }
    }

    #[test]
    fn command_shift_space_remains_available() {
        #[cfg(target_os = "macos")]
        let expected = Some("Shift+CommandOrControl+Space");
        #[cfg(not(target_os = "macos"))]
        let expected = Some("Shift+Super+Space");
        assert_eq!(shortcut_string(0x20, MOD_WIN | MOD_SHIFT).as_deref(), expected);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn caps_lock_uses_native_event_tap_key_code() {
        assert_eq!(code_to_vk("CapsLock"), Some(0x14));
        assert_eq!(code_to_vk("Fn"), Some(VK_FN));
        assert_eq!(code_to_vk("MouseMiddle"), Some(VK_MOUSE_MIDDLE));
        assert_eq!(code_to_vk("MouseX1"), Some(VK_MOUSE_X1));
        assert_eq!(code_to_vk("MouseX2"), Some(VK_MOUSE_X2));
        assert_eq!(code_to_vk("MouseX3"), Some(VK_MOUSE_X3));
        assert_eq!(code_to_vk("MouseX4"), Some(VK_MOUSE_X4));
        assert_eq!(code_to_vk("MediaPlayPause"), Some(VK_MEDIA_PLAY_PAUSE));
        assert_eq!(code_to_vk("MediaTrackNext"), Some(VK_MEDIA_NEXT_TRACK));
        assert_eq!(code_to_vk("MediaTrackPrevious"), Some(VK_MEDIA_PREV_TRACK));
        assert_eq!(code_to_vk("AudioVolumeMute"), Some(VK_VOLUME_MUTE));
        assert_eq!(code_to_vk("AudioVolumeDown"), Some(VK_VOLUME_DOWN));
        assert_eq!(code_to_vk("AudioVolumeUp"), Some(VK_VOLUME_UP));
        assert!(is_native_tap_vk(VK_MOUSE_MIDDLE));
        assert!(is_native_tap_vk(VK_MEDIA_PLAY_PAUSE));
        assert!(is_native_tap_vk(VK_VOLUME_UP));
        assert_eq!(macos_modifiers((1 << 17) | (1 << 20)), MOD_SHIFT | MOD_WIN);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn keyboard_tap_only_monitors_escape_while_dictation_is_active() {
        assert_eq!(
            keyboard_tap_requirements(false, false, false, false, false, false),
            (false, false, false, false, false)
        );
        assert_eq!(
            keyboard_tap_requirements(false, true, false, false, false, false),
            (true, false, false, false, false)
        );
        assert_eq!(
            keyboard_tap_requirements(false, false, true, false, false, false),
            (false, true, false, false, false)
        );
        assert_eq!(
            keyboard_tap_requirements(false, false, false, true, false, false),
            (false, false, true, false, false)
        );
        assert_eq!(
            keyboard_tap_requirements(false, false, false, false, true, false),
            (false, false, false, true, false)
        );
        assert_eq!(
            keyboard_tap_requirements(false, false, false, false, false, true),
            (false, false, false, false, true)
        );
        assert_eq!(
            keyboard_tap_requirements(true, false, false, true, false, false),
            (true, true, true, true, true)
        );
    }
}
