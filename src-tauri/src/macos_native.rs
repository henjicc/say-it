use serde::Deserialize;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
#[cfg(not(sayit_nsh_native))]
use tauri::Emitter;
use tokio::sync::mpsc;

use crate::ocr::{NormalizedRegion, OcrTextBlock};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MacWindowInfo {
    pub(crate) window_id: u32,
    pub(crate) process_id: u32,
    pub(crate) process_name: String,
    pub(crate) app_name: String,
    #[serde(default)]
    pub(crate) bundle_id: Option<String>,
    pub(crate) window_title: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MacApplicationIdentity {
    pub(crate) process_name: String,
    pub(crate) app_name: String,
}

pub(crate) struct MacWindowCapture {
    pub(crate) png: Vec<u8>,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub(crate) struct MacWindowRegionCapture {
    pub(crate) png: Vec<u8>,
    pub(crate) rect: MacAccessibilityBounds,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MacInputState {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) left_down: bool,
    pub(crate) shift_down: bool,
    pub(crate) double_click_ms: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MacPointerElement {
    #[serde(default)]
    pub(crate) secure: bool,
    #[serde(default)]
    pub(crate) source: String,
    #[serde(default)]
    pub(crate) line: Option<String>,
    #[serde(default)]
    pub(crate) offset: Option<usize>,
    #[serde(default)]
    pub(crate) text: Option<String>,
    #[serde(default)]
    pub(crate) rect: Option<MacAccessibilityBounds>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MacAccessibilityBounds {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MacAccessibilityContext {
    #[serde(default)]
    pub(crate) secure: bool,
    #[serde(default)]
    pub(crate) selected_text: Option<String>,
    #[serde(default)]
    pub(crate) selection_bounds: Option<MacAccessibilityBounds>,
    #[serde(default)]
    pub(crate) selection_editable: Option<bool>,
    #[serde(default)]
    pub(crate) focused_text: Option<String>,
    #[serde(default)]
    pub(crate) caret_context: Option<String>,
    #[serde(default)]
    pub(crate) visible_text: Vec<String>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) truncated: bool,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) selection_truncated: bool,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) window_title: Option<String>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) focused_role: Option<String>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) focused_subrole: Option<String>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) focused_title: Option<String>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) focused_identifier: Option<String>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) focused_dom_identifier: Option<String>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) focused_bounds: Option<MacAccessibilityBounds>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) selection_location: Option<usize>,
    #[serde(default)]
    #[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
    pub(crate) selection_length: Option<usize>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MacFinalDraftSnapshot {
    pub(crate) value: String,
    pub(crate) selection_location: usize,
    pub(crate) selection_length: usize,
    #[serde(default)]
    pub(crate) truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MacFinalDraftEventKind {
    ValueChanged,
    FocusChanged,
    ReturnPressed,
    Clicked,
}

#[derive(Clone, Debug)]
pub(crate) struct MacFinalDraftEvent {
    pub(crate) kind: MacFinalDraftEventKind,
    pub(crate) value: Option<String>,
}

struct FinalDraftCallbackContext {
    sender: mpsc::UnboundedSender<MacFinalDraftEvent>,
}

pub(crate) struct MacFinalDraftObserver {
    native: usize,
    context: usize,
}

unsafe impl Send for MacFinalDraftObserver {}

impl Drop for MacFinalDraftObserver {
    fn drop(&mut self) {
        if self.native != 0 {
            unsafe { sayit_macos_final_draft_observer_stop(self.native as *mut c_void) };
            self.native = 0;
        }
        if self.context != 0 {
            unsafe {
                drop(Box::from_raw(
                    self.context as *mut FinalDraftCallbackContext,
                ))
            };
            self.context = 0;
        }
    }
}

#[repr(C)]
struct NativeByteBuffer {
    data: *mut u8,
    length: usize,
    width: u32,
    height: u32,
}

#[repr(C)]
struct NativeInputState {
    x: f64,
    y: f64,
    left_down: bool,
    shift_down: bool,
    double_click_ms: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct MacSavedMute {
    pub(crate) device_id: u32,
    pub(crate) mode: u8,
    pub(crate) channel_mask: u8,
    pub(crate) reserved: u16,
    pub(crate) saved_volume: f32,
}

#[repr(C)]
struct NativeRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MacContextOcrPermissions {
    pub(crate) accessibility: bool,
    pub(crate) screen_recording: bool,
}

#[derive(Deserialize)]
struct NativeOcrBlock {
    text: String,
    confidence: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

pub(crate) type CapsLockCallback = unsafe extern "C" fn(*mut c_void, u64, bool) -> bool;
pub(crate) type FnKeyCallback = unsafe extern "C" fn(*mut c_void, bool, u64) -> bool;
pub(crate) type EscapeCallback = unsafe extern "C" fn(*mut c_void, bool) -> bool;
pub(crate) type MouseSideCallback =
    unsafe extern "C" fn(*mut c_void, u16, bool, u64, u64, *mut bool) -> bool;
pub(crate) type AudioCallback = unsafe extern "C" fn(*mut c_void, *const f32, usize);
pub(crate) type AudioErrorCallback = unsafe extern "C" fn(*mut c_void, *const c_char);
pub(crate) type MouseMonitorCallback =
    unsafe extern "C" fn(*mut c_void, f64, f64, bool, bool, bool, u8);
pub(crate) type FinalDraftObserverCallback = unsafe extern "C" fn(*mut c_void, i32, *const c_char);
pub(crate) type ThemeChangedCallback = unsafe extern "C" fn(*mut c_void);
pub(crate) type PermissionGrantedCallback = unsafe extern "C" fn(*mut c_void, u32);

unsafe extern "C" {
    fn sayit_macos_free_string(value: *mut c_char);
    fn sayit_macos_free_bytes(value: *mut u8);
    fn sayit_macos_preferred_language() -> *mut c_char;
    fn sayit_macos_decode_audio_file(
        path: *const c_char,
        samples: *mut *mut f32,
        count: *mut usize,
        error: *mut *mut c_char,
    ) -> bool;
    fn sayit_macos_context_ocr_permissions(request: bool) -> u32;
    fn sayit_macos_accessibility_permission(request: bool) -> bool;
    fn sayit_macos_system_fonts_json(error: *mut *mut c_char) -> *mut c_char;
    fn sayit_macos_microphone_access() -> bool;
    fn sayit_macos_microphone_status() -> i32;
    fn sayit_macos_input_monitoring_granted() -> bool;
    fn sayit_macos_request_input_monitoring();
    fn sayit_macos_request_screen_capture();
    fn sayit_macos_main_bundle_identifier() -> *mut c_char;
    fn sayit_macos_running_from_translocated_or_volume() -> bool;
    fn sayit_macos_clear_webkit_browsing_data_for_hosts(hosts_csv: *const c_char) -> bool;
    fn sayit_macos_show_permission_helper(
        kind: u32,
        title: *const c_char,
        subtitle: *const c_char,
        drag_left_hint: *const c_char,
        drag_right_hint: *const c_char,
        reveal_label: *const c_char,
        waiting_label: *const c_char,
        granted_label: *const c_char,
    );
    fn sayit_macos_set_permission_granted_callback(
        callback: PermissionGrantedCallback,
        context: *mut c_void,
    );
    fn sayit_macos_hide_permission_helper();
    fn sayit_macos_system_is_dark() -> bool;
    fn sayit_macos_observe_theme_changes(callback: ThemeChangedCallback, context: *mut c_void);
    fn sayit_macos_hardware(
        memory: *mut u64,
        available_memory: *mut u64,
        gpu_name: *mut *mut c_char,
        working_set: *mut u64,
        unified_memory: *mut bool,
    );
    fn sayit_macos_memory_pressure_level() -> i32;
    fn sayit_macos_volume_available_capacity(
        path: *const c_char,
        capacity: *mut u64,
        error: *mut *mut c_char,
    ) -> bool;
    fn sayit_macos_frontmost_window_json(error: *mut *mut c_char) -> *mut c_char;
    fn sayit_macos_top_external_window_json(error: *mut *mut c_char) -> *mut c_char;
    fn sayit_macos_input_state(output: *mut NativeInputState) -> bool;
    fn sayit_macos_window_at_point_json(x: f64, y: f64, error: *mut *mut c_char) -> *mut c_char;
    fn sayit_macos_activate_application(process_id: u32, error: *mut *mut c_char) -> bool;
    fn sayit_macos_window_json(
        window_id: u32,
        process_id: u32,
        error: *mut *mut c_char,
    ) -> *mut c_char;
    fn sayit_macos_running_apps_json(error: *mut *mut c_char) -> *mut c_char;
    fn sayit_macos_application_bundle_json(
        path: *const c_char,
        error: *mut *mut c_char,
    ) -> *mut c_char;
    fn sayit_macos_focused_input_security(process_id: u32, error: *mut *mut c_char) -> i32;
    fn sayit_macos_focused_input_editable(process_id: u32, error: *mut *mut c_char) -> i32;
    fn sayit_macos_rapid_click_input_verdict(
        process_id: u32,
        x: f64,
        y: f64,
        error: *mut *mut c_char,
    ) -> i32;
    fn sayit_macos_cursor_is_ibeam() -> bool;
    fn sayit_macos_copy_selection_text(process_id: u32, error: *mut *mut c_char) -> *mut c_char;
    fn sayit_macos_accessibility_context_json(
        process_id: u32,
        max_chars: u32,
        include_visible_text: bool,
        include_focus_metadata: bool,
        error: *mut *mut c_char,
    ) -> *mut c_char;
    fn sayit_macos_pointer_element_json(
        x: f64,
        y: f64,
        process_id: u32,
        error: *mut *mut c_char,
    ) -> *mut c_char;
    fn sayit_macos_point_over_own_window(x: f64, y: f64) -> bool;
    fn sayit_macos_window_bounds(window_id: u32, out_rect: *mut NativeRect) -> bool;
    fn sayit_macos_capture_window_png(
        window_id: u32,
        max_side: u32,
        output: *mut NativeByteBuffer,
        error: *mut *mut c_char,
    ) -> bool;
    fn sayit_macos_capture_window_region_png(
        window_id: u32,
        left: f64,
        top: f64,
        width: f64,
        height: f64,
        captured_rect: *mut NativeRect,
        output: *mut NativeByteBuffer,
        error: *mut *mut c_char,
    ) -> bool;
    fn sayit_macos_vision_ocr_png(
        bytes: *const u8,
        length: usize,
        error: *mut *mut c_char,
    ) -> *mut c_char;
    fn sayit_macos_keyboard_tap_start(
        caps_lock_callback: CapsLockCallback,
        fn_key_callback: FnKeyCallback,
        escape_callback: EscapeCallback,
        mouse_side_callback: MouseSideCallback,
        context: *mut c_void,
        monitor_caps_lock: bool,
        monitor_fn_key: bool,
        monitor_escape: bool,
        monitor_mouse_side: bool,
        monitor_media_key: bool,
        error: *mut *mut c_char,
    ) -> *mut c_void;
    fn sayit_macos_keyboard_tap_stop(handle: *mut c_void);
    fn sayit_macos_mouse_monitor_start(
        callback: MouseMonitorCallback,
        context: *mut c_void,
        error: *mut *mut c_char,
    ) -> *mut c_void;
    fn sayit_macos_mouse_monitor_stop(handle: *mut c_void);
    fn sayit_macos_mouse_monitor_ensure_enabled(handle: *mut c_void) -> bool;
    fn sayit_macos_system_audio_start(
        callback: AudioCallback,
        error_callback: AudioErrorCallback,
        context: *mut c_void,
        error: *mut *mut c_char,
    ) -> *mut c_void;
    fn sayit_macos_system_audio_stop(handle: *mut c_void);
    fn sayit_macos_system_mute_acquire(
        out_saved: *mut MacSavedMute,
        error: *mut *mut c_char,
    ) -> bool;
    fn sayit_macos_system_mute_restore(saved: MacSavedMute, error: *mut *mut c_char) -> bool;
    fn sayit_macos_place_indicator_window(
        ns_window: *mut c_void,
        width: f64,
        height: f64,
        anchor: i32,
        offset_y: f64,
        error: *mut *mut c_char,
    ) -> bool;
    fn sayit_macos_indicator_visible_screen_size(
        ns_window: *mut c_void,
        width: *mut f64,
        height: *mut f64,
        error: *mut *mut c_char,
    ) -> bool;
    fn sayit_macos_configure_floating_orb_window(
        ns_window: *mut c_void,
        nonactivating: bool,
        error: *mut *mut c_char,
    ) -> bool;
    fn sayit_macos_floating_orb_owns_pointer_event(ns_window: *mut c_void) -> bool;
    fn sayit_macos_pointer_is_over_dock() -> bool;
    fn sayit_macos_paste_text(text: *const c_char, error: *mut *mut c_char) -> bool;
    fn sayit_macos_wait_clipboard_restored();
    fn sayit_macos_type_text(text: *const c_char, error: *mut *mut c_char) -> bool;
    fn sayit_macos_press_return(process_id: u32, error: *mut *mut c_char) -> bool;
    fn sayit_macos_wait_modifiers_released(timeout_ms: u32) -> bool;
    fn sayit_macos_final_draft_observer_start(
        process_id: u32,
        max_chars: u32,
        callback: FinalDraftObserverCallback,
        context: *mut c_void,
        initial_json: *mut *mut c_char,
        error: *mut *mut c_char,
    ) -> *mut c_void;
    fn sayit_macos_final_draft_observer_snapshot(
        handle: *mut c_void,
        error: *mut *mut c_char,
    ) -> *mut c_char;
    fn sayit_macos_final_draft_observer_stop(handle: *mut c_void);
}

unsafe fn take_string(value: *mut c_char) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let result = unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned();
    unsafe { sayit_macos_free_string(value) };
    Some(result)
}

pub(crate) fn system_preferred_language() -> Option<String> {
    unsafe { take_string(sayit_macos_preferred_language()) }
}

unsafe fn native_result(value: *mut c_char, error: *mut c_char) -> Result<String, String> {
    if let Some(value) = unsafe { take_string(value) } {
        if !error.is_null() {
            let _ = unsafe { take_string(error) };
        }
        Ok(value)
    } else {
        Err(unsafe { take_string(error) }.unwrap_or_else(|| "macOS 原生能力调用失败".into()))
    }
}

unsafe extern "C" fn final_draft_callback(
    context: *mut c_void,
    event_type: i32,
    value: *const c_char,
) {
    if context.is_null() {
        return;
    }
    let kind = match event_type {
        1 => MacFinalDraftEventKind::ValueChanged,
        2 => MacFinalDraftEventKind::FocusChanged,
        3 => MacFinalDraftEventKind::ReturnPressed,
        4 => MacFinalDraftEventKind::Clicked,
        _ => return,
    };
    let value = (!value.is_null())
        .then(|| unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned());
    let context = unsafe { &*(context as *mut FinalDraftCallbackContext) };
    let _ = context.sender.send(MacFinalDraftEvent { kind, value });
}

pub(crate) fn start_final_draft_observer(
    process_id: u32,
    max_chars: u32,
) -> Result<
    (
        MacFinalDraftObserver,
        MacFinalDraftSnapshot,
        mpsc::UnboundedReceiver<MacFinalDraftEvent>,
    ),
    String,
> {
    let (sender, receiver) = mpsc::unbounded_channel();
    let context = Box::into_raw(Box::new(FinalDraftCallbackContext { sender }));
    let mut initial = ptr::null_mut();
    let mut error = ptr::null_mut();
    let native = unsafe {
        sayit_macos_final_draft_observer_start(
            process_id,
            max_chars,
            final_draft_callback,
            context.cast(),
            &mut initial,
            &mut error,
        )
    };
    if native.is_null() {
        unsafe { drop(Box::from_raw(context)) };
        return Err(unsafe {
            take_string(error).unwrap_or_else(|| "启动 macOS 最终草稿观察器失败".into())
        });
    }
    let json = match unsafe { native_result(initial, error) } {
        Ok(json) => json,
        Err(error) => {
            unsafe {
                sayit_macos_final_draft_observer_stop(native);
                drop(Box::from_raw(context));
            }
            return Err(error);
        }
    };
    let snapshot = match serde_json::from_str(&json) {
        Ok(snapshot) => snapshot,
        Err(parse_error) => {
            unsafe {
                sayit_macos_final_draft_observer_stop(native);
                drop(Box::from_raw(context));
            }
            return Err(format!("解析 macOS 输入框快照失败：{parse_error}"));
        }
    };
    Ok((
        MacFinalDraftObserver {
            native: native as usize,
            context: context as usize,
        },
        snapshot,
        receiver,
    ))
}

impl MacFinalDraftObserver {
    pub(crate) fn snapshot(&self) -> Result<MacFinalDraftSnapshot, String> {
        let mut error = ptr::null_mut();
        let value = unsafe {
            sayit_macos_final_draft_observer_snapshot(self.native as *mut c_void, &mut error)
        };
        let json = unsafe { native_result(value, error)? };
        serde_json::from_str(&json)
            .map_err(|parse_error| format!("解析 macOS 输入框快照失败：{parse_error}"))
    }
}

pub(crate) fn frontmost_window() -> Result<MacWindowInfo, String> {
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_frontmost_window_json(&mut error) };
    let json = unsafe { native_result(value, error)? };
    serde_json::from_str(&json).map_err(|error| format!("解析 macOS 前台窗口失败：{error}"))
}

#[cfg(target_os = "macos")]
#[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
pub(crate) fn top_external_window() -> Result<MacWindowInfo, String> {
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_top_external_window_json(&mut error) };
    let json = unsafe { native_result(value, error)? };
    serde_json::from_str(&json).map_err(|error| format!("解析 macOS 顶层外部窗口失败：{error}"))
}

pub(crate) fn input_state() -> Option<MacInputState> {
    let mut raw = NativeInputState {
        x: 0.0,
        y: 0.0,
        left_down: false,
        shift_down: false,
        double_click_ms: 500.0,
    };
    if unsafe { sayit_macos_input_state(&mut raw) } {
        Some(MacInputState {
            x: raw.x,
            y: raw.y,
            left_down: raw.left_down,
            shift_down: raw.shift_down,
            double_click_ms: raw.double_click_ms,
        })
    } else {
        None
    }
}

pub(crate) fn window_at_point(x: f64, y: f64) -> Result<MacWindowInfo, String> {
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_window_at_point_json(x, y, &mut error) };
    let json = unsafe { native_result(value, error)? };
    serde_json::from_str(&json).map_err(|error| format!("解析 macOS 光标下窗口失败：{error}"))
}

pub(crate) fn activate_application(process_id: u32) -> Result<(), String> {
    let mut error = ptr::null_mut();
    if unsafe { sayit_macos_activate_application(process_id, &mut error) } {
        Ok(())
    } else {
        Err(unsafe {
            take_string(error).unwrap_or_else(|| "无法重新激活语音输入开始时的应用".into())
        })
    }
}

pub(crate) fn running_apps() -> Result<Vec<MacWindowInfo>, String> {
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_running_apps_json(&mut error) };
    let json = unsafe { native_result(value, error)? };
    serde_json::from_str(&json).map_err(|error| format!("解析 macOS 运行中应用失败：{error}"))
}

pub(crate) fn window_info(window_id: u32, process_id: u32) -> Result<MacWindowInfo, String> {
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_window_json(window_id, process_id, &mut error) };
    let json = unsafe { native_result(value, error)? };
    serde_json::from_str(&json).map_err(|error| format!("解析 macOS 窗口信息失败：{error}"))
}

pub(crate) fn application_bundle(path: &Path) -> Result<MacApplicationIdentity, String> {
    let path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| "macOS 应用路径包含空字符".to_string())?;
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_application_bundle_json(path.as_ptr(), &mut error) };
    let json = unsafe { native_result(value, error)? };
    serde_json::from_str(&json).map_err(|error| format!("解析 macOS 应用信息失败：{error}"))
}

pub(crate) fn focused_input_is_secure(process_id: u32) -> Result<bool, String> {
    let mut error = ptr::null_mut();
    let result = unsafe { sayit_macos_focused_input_security(process_id, &mut error) };
    match result {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(unsafe {
            take_string(error).unwrap_or_else(|| "无法确认当前输入区域安全性".into())
        }),
    }
}

pub(crate) fn focused_input_is_editable(process_id: u32) -> Result<Option<bool>, String> {
    let mut error = ptr::null_mut();
    let result = unsafe { sayit_macos_focused_input_editable(process_id, &mut error) };
    match result {
        0 => Ok(Some(false)),
        1 => Ok(Some(true)),
        2 => Ok(None),
        _ => Err(unsafe {
            take_string(error).unwrap_or_else(|| "无法确认当前焦点控件是否可编辑".into())
        }),
    }
}

pub(crate) fn rapid_click_input_verdict(
    process_id: u32,
    position: (i32, i32),
) -> Result<Option<bool>, String> {
    let mut error = ptr::null_mut();
    let result = unsafe {
        sayit_macos_rapid_click_input_verdict(
            process_id,
            position.0 as f64,
            position.1 as f64,
            &mut error,
        )
    };
    match result {
        0 => Ok(Some(false)),
        1 => Ok(Some(true)),
        2 => Ok(None),
        _ => Err(unsafe {
            take_string(error).unwrap_or_else(|| "无法确认连击位置是否处于输入区域".into())
        }),
    }
}

pub(crate) fn cursor_is_ibeam() -> bool {
    unsafe { sayit_macos_cursor_is_ibeam() }
}

pub(crate) fn copy_selection_text(process_id: u32) -> Result<String, String> {
    let mut error = std::ptr::null_mut();
    let value = unsafe { sayit_macos_copy_selection_text(process_id, &mut error) };
    unsafe { native_result(value, error) }
}

fn accessibility_context_inner(
    process_id: u32,
    max_chars: usize,
    include_visible_text: bool,
    include_focus_metadata: bool,
) -> Result<MacAccessibilityContext, String> {
    let mut error = ptr::null_mut();
    let value = unsafe {
        sayit_macos_accessibility_context_json(
            process_id,
            max_chars.min(u32::MAX as usize) as u32,
            include_visible_text,
            include_focus_metadata,
            &mut error,
        )
    };
    let json = unsafe { native_result(value, error)? };
    parse_accessibility_context(&json)
}

pub(crate) fn accessibility_context(
    process_id: u32,
    max_chars: usize,
    include_visible_text: bool,
) -> Result<MacAccessibilityContext, String> {
    accessibility_context_inner(process_id, max_chars, include_visible_text, false)
}

#[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
pub(crate) fn accessibility_context_with_focus_metadata(
    process_id: u32,
    max_chars: usize,
    include_visible_text: bool,
) -> Result<MacAccessibilityContext, String> {
    accessibility_context_inner(process_id, max_chars, include_visible_text, true)
}

pub(crate) fn pointer_element(
    x: f64,
    y: f64,
    process_id: u32,
) -> Result<MacPointerElement, String> {
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_pointer_element_json(x, y, process_id, &mut error) };
    let json = unsafe { native_result(value, error)? };
    serde_json::from_str(&json).map_err(|error| format!("解析 macOS 鼠标指向元素失败：{error}"))
}

fn parse_accessibility_context(json: &str) -> Result<MacAccessibilityContext, String> {
    serde_json::from_str(json).map_err(|error| format!("解析 macOS 辅助功能文本失败：{error}"))
}

pub(crate) fn context_ocr_permissions(request: bool) -> MacContextOcrPermissions {
    let bits = unsafe { sayit_macos_context_ocr_permissions(request) };
    MacContextOcrPermissions {
        accessibility: bits & (1 << 0) != 0,
        screen_recording: bits & (1 << 1) != 0,
    }
}

pub(crate) fn prepare_context_ocr_permissions(request: bool) -> Result<(), String> {
    let permissions = context_ocr_permissions(request);
    if permissions.accessibility && permissions.screen_recording {
        return Ok(());
    }

    let mut missing = Vec::new();
    if !permissions.accessibility {
        missing.push("辅助功能");
    }
    if !permissions.screen_recording {
        missing.push("屏幕录制");
    }
    let action = if request {
        "系统已尝试打开授权入口；请在系统设置 → 隐私与安全性中允许当前运行的说吧!进程"
    } else {
        "请在系统设置 → 隐私与安全性中允许当前运行的说吧!进程"
    };
    Err(format!(
        "macOS 窗口 OCR 需要{}权限。{}；授权后请完全退出并重新启动应用。开发态通常显示为 say-it 或终端启动的开发进程。",
        missing.join("、"),
        action
    ))
}

pub(crate) fn prepare_accessibility_permission(request: bool) -> Result<(), String> {
    if unsafe { sayit_macos_accessibility_permission(request) } {
        Ok(())
    } else {
        Err("macOS 文本提取需要辅助功能权限；请在系统设置 → 隐私与安全性 → 辅助功能中允许当前运行的说吧!进程，授权后完全退出并重新启动应用。".into())
    }
}

pub(crate) fn main_bundle_identifier() -> Option<String> {
    unsafe { take_string(sayit_macos_main_bundle_identifier()) }
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
}

pub(crate) fn running_from_translocated_or_volume() -> bool {
    unsafe { sayit_macos_running_from_translocated_or_volume() }
}

pub(crate) fn clear_webkit_browsing_data_for_hosts(hosts: &[String]) -> bool {
    let joined = hosts
        .iter()
        .map(|h| h.trim())
        .filter(|h| !h.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let Ok(cstr) = CString::new(joined) else {
        return false;
    };
    unsafe { sayit_macos_clear_webkit_browsing_data_for_hosts(cstr.as_ptr()) }
}

fn is_valid_tcc_bundle_id(bundle_id: &str) -> bool {
    !bundle_id.is_empty()
        && bundle_id.as_bytes()[0].is_ascii_alphanumeric()
        && bundle_id.contains('.')
        && !bundle_id.ends_with('.')
        && bundle_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

#[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
const STALE_TCC_SERVICES: [&str; 4] = [
    "Accessibility",
    "ScreenCapture",
    "ListenEvent",
    "Microphone",
];

#[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
fn tcc_service_canon(service: &str) -> Option<&'static str> {
    STALE_TCC_SERVICES
        .into_iter()
        .find(|&allowed| allowed == service)
}

fn tcc_service_granted(service: &'static str) -> bool {
    match service {
        "Accessibility" => unsafe { sayit_macos_accessibility_permission(false) },
        "ScreenCapture" => context_ocr_permissions(false).screen_recording,
        "ListenEvent" => input_monitoring_granted(),
        "Microphone" => microphone_authorization() == MicrophoneAuthorization::Allowed,
        _ => true,
    }
}

fn run_tccutil_reset(service: &'static str, bundle_id: &str) -> Result<(), String> {
    let mut child = Command::new("/usr/bin/tccutil")
        .args(["reset", service, bundle_id])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("启动 tccutil 清理失效 {service} 权限记录失败：{error}"))?;
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return Ok(());
                }
                return Err(format!(
                    "tccutil 清理失效 {service} 权限记录返回失败状态：{status}"
                ));
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("tccutil 清理失效 {service} 权限记录超时"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                return Err(format!("等待 tccutil 清理 {service} 退出失败：{error}"));
            }
        }
    }
}

/// 正式版采用免费 ad-hoc 签名，版本升级后 cdhash 变更会让 TCC 留下「开关仍开着但权限探测为 false」的僵尸记录。
/// 仅在当前进程确实未获辅助功能授权且拿得到合法 Bundle ID 时清理本应用的旧记录，再由调用方重新注册新 cdhash。
pub(crate) fn reset_stale_accessibility_tcc() {
    if tcc_service_granted("Accessibility") {
        return;
    }
    let Some(bundle_id) = main_bundle_identifier() else {
        return;
    };
    if !is_valid_tcc_bundle_id(&bundle_id) {
        return;
    }
    if let Err(error) = run_tccutil_reset("Accessibility", &bundle_id) {
        crate::dlog!("[macos-permission] {error}");
    }
}

/// 仅对白名单内且当前探测确未授权的单条 macOS TCC 权限执行 `tccutil reset`，绝不误清已授权项。
#[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
pub(crate) fn reset_stale_tcc_permission(service: &str) -> Result<(), String> {
    let Some(canon) = tcc_service_canon(service) else {
        return Err(format!("不支持重置的 macOS 权限服务：{service}"));
    };
    if tcc_service_granted(canon) {
        return Ok(());
    }
    let Some(bundle_id) = main_bundle_identifier() else {
        return Err("当前进程未以 .app 应用包运行，缺少有效 Bundle ID".into());
    };
    if !is_valid_tcc_bundle_id(&bundle_id) {
        return Err(format!("无效的 macOS Bundle ID：{bundle_id}"));
    }
    run_tccutil_reset(canon, &bundle_id)
}

/// 批量清理当前进程所有探测未授权的白名单 TCC 僵尸记录，仅返回实际执行了重置的服务名，绝不触碰已授权项。
#[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
pub(crate) fn reset_all_stale_tcc_permissions() -> Result<Vec<&'static str>, String> {
    let stale: Vec<&'static str> = STALE_TCC_SERVICES
        .into_iter()
        .filter(|&service| !tcc_service_granted(service))
        .collect();
    if stale.is_empty() {
        return Ok(Vec::new());
    }
    let Some(bundle_id) = main_bundle_identifier() else {
        return Err("当前进程未以 .app 应用包运行，缺少有效 Bundle ID".into());
    };
    if !is_valid_tcc_bundle_id(&bundle_id) {
        return Err(format!("无效的 macOS Bundle ID：{bundle_id}"));
    }
    let mut reset = Vec::with_capacity(stale.len());
    let mut errors = Vec::new();
    for service in stale {
        match run_tccutil_reset(service, &bundle_id) {
            Ok(()) => reset.push(service),
            Err(error) => {
                crate::dlog!("[macos-permission] {error}");
                errors.push(error);
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("；"));
    }
    Ok(reset)
}

pub(crate) fn system_font_families() -> Result<Vec<String>, String> {
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_system_fonts_json(&mut error) };
    let json = unsafe { native_result(value, error)? };
    let mut families: Vec<String> = serde_json::from_str(&json)
        .map_err(|error| format!("解析 macOS 系统字体列表失败：{error}"))?;
    families.retain(|family| !family.trim().is_empty());
    families.sort_by_key(|family| family.to_lowercase());
    families.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    Ok(families)
}

/// 尚未决定时会弹出系统授权并等待作答，调用方不能在主线程或持锁时调用。
pub(crate) fn ensure_microphone_access() -> Result<(), String> {
    if unsafe { sayit_macos_microphone_access() } {
        Ok(())
    } else {
        Err("没有麦克风权限：请在「系统设置 → 隐私与安全性 → 麦克风」里允许说吧!，然后重试".into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MicrophoneAuthorization {
    Undetermined,
    /// 被管理策略禁止，用户在系统设置里也改不了。
    Restricted,
    /// 被拒绝后系统不会再弹授权，只能由用户到系统设置里打开。
    Denied,
    Allowed,
}

/// Caps Lock 快捷键读取原始键盘事件，没有「输入监控」时整个键盘事件过滤器都建不起来。
pub(crate) fn input_monitoring_granted() -> bool {
    unsafe { sayit_macos_input_monitoring_granted() }
}

/// 没申请过的进程不会出现在系统设置的权限列表里，打开设置页前先申请一次。
pub(crate) fn request_input_monitoring() {
    unsafe { sayit_macos_request_input_monitoring() }
}

pub(crate) fn request_screen_capture() {
    unsafe { sayit_macos_request_screen_capture() }
}

/// 支持在系统设置隐私列表里直接拖入 `.app` 的三项 macOS 权限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum MacPermissionHelperKind {
    Accessibility = 1,
    InputMonitoring = 2,
    ScreenRecording = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PermissionHelperCopy {
    title: &'static str,
    subtitle: &'static str,
    drag_left_hint: &'static str,
    drag_right_hint: &'static str,
    reveal_label: &'static str,
    waiting_label: &'static str,
    granted_label: &'static str,
}

fn permission_helper_copy(kind: MacPermissionHelperKind) -> PermissionHelperCopy {
    use crate::i18n::tr3;
    let (title, subtitle) = match kind {
        MacPermissionHelperKind::Accessibility => (
            tr3(
                "开启「辅助功能」权限",
                "開啟「輔助使用」權限",
                "Enable Accessibility",
            ),
            tr3(
                "打开开关即可；若开关已开仍提示未授权，请先选中点左下角「−」移除，再把下方图标拖入。",
                "開啟開關即可；若開關已開仍提示未授權，請先選取點左下角「−」移除，再將下方圖示拖入。",
                "Toggle SayIt on. If already on after an update, select it, click “−” to remove, then drag below in.",
            ),
        ),
        MacPermissionHelperKind::InputMonitoring => (
            tr3(
                "开启「输入监控」权限",
                "開啟「輸入監控」權限",
                "Enable Input Monitoring",
            ),
            tr3(
                "打开开关即可；若更新后开关已开仍无效，请先选中点左下角「−」移除，再把下方图标拖入。",
                "開啟開關即可；若更新後開關已開仍無效，請先選取點左下角「−」移除，再將下方圖示拖入。",
                "Toggle SayIt on. If already on after an update, select it, click “−” to remove, then drag below in.",
            ),
        ),
        MacPermissionHelperKind::ScreenRecording => (
            tr3(
                "开启「屏幕录制」权限",
                "開啟「螢幕錄製」權限",
                "Enable Screen Recording",
            ),
            tr3(
                "打开开关并重启；若更新后开关已开仍无效，请先选中点左下角「−」移除，再把下方图标拖入。",
                "開啟開關並重啟；若更新後開關已開仍無效，請先選取點左下角「−」移除，再將下方圖示拖入。",
                "Toggle on and restart. If already on after an update, select it, click “−” to remove, then drag below in.",
            ),
        ),
    };
    PermissionHelperCopy {
        title,
        subtitle,
        drag_left_hint: tr3("← 按住拖进左侧列表", "← 按住拖進左側清單", "← Drag into list on left"),
        drag_right_hint: tr3("按住拖进右侧列表 →", "按住拖進右側清單 →", "Drag into list on right →"),
        reveal_label: tr3("在访达中显示", "在 Finder 中顯示", "Reveal in Finder"),
        waiting_label: tr3("等待授权…", "等待授權…", "Waiting…"),
        granted_label: tr3("✓ 已授权", "✓ 已授權", "✓ Granted"),
    }
}

#[cfg(not(sayit_nsh_native))]
static PERMISSION_HELPER_APP: OnceLock<tauri::AppHandle> = OnceLock::new();

#[cfg(not(sayit_nsh_native))]
unsafe extern "C" fn on_permission_granted(_context: *mut c_void, kind: u32) {
    let Some(app) = PERMISSION_HELPER_APP.get() else {
        return;
    };
    if kind == MacPermissionHelperKind::Accessibility as u32
        || kind == MacPermissionHelperKind::InputMonitoring as u32
    {
        if let Err(error) = crate::hotkey::refresh_keyboard_tap() {
            eprintln!("[hotkey] 授权后启动键盘监听失败：{error}");
        }
    }
    if kind == MacPermissionHelperKind::Accessibility as u32 {
        crate::desktop::mouse_gesture::refresh_after_permission_change(app);
    }
    let _ = app.emit("macos-permissions-changed", kind);
}

/// 在系统设置窗口旁显示非激活悬浮拖拽小窗，方便用户直接把应用拖进权限列表。
#[cfg(not(sayit_nsh_native))]
pub(crate) fn show_permission_drag_helper(app: &tauri::AppHandle, kind: MacPermissionHelperKind) {
    if PERMISSION_HELPER_APP.set(app.clone()).is_ok() {
        unsafe {
            sayit_macos_set_permission_granted_callback(on_permission_granted, ptr::null_mut());
        }
    }
    show_permission_drag_helper_inner(kind);
}

#[cfg(sayit_nsh_native)]
static NATIVE_PERMISSION_CALLBACK: OnceLock<fn(u32)> = OnceLock::new();

#[cfg(sayit_nsh_native)]
unsafe extern "C" fn on_native_permission_granted(_context: *mut c_void, kind: u32) {
    if let Some(cb) = NATIVE_PERMISSION_CALLBACK.get() {
        cb(kind);
    }
}

#[cfg(sayit_nsh_native)]
pub(crate) fn set_permission_granted_callback(cb: fn(u32)) {
    let _ = NATIVE_PERMISSION_CALLBACK.set(cb);
    unsafe {
        sayit_macos_set_permission_granted_callback(on_native_permission_granted, ptr::null_mut());
    }
}

#[cfg(sayit_nsh_native)]
pub(crate) fn show_permission_drag_helper(kind: MacPermissionHelperKind) {
    unsafe {
        sayit_macos_set_permission_granted_callback(on_native_permission_granted, ptr::null_mut());
    }
    show_permission_drag_helper_inner(kind);
}

fn show_permission_drag_helper_inner(kind: MacPermissionHelperKind) {
    let copy = permission_helper_copy(kind);
    let Ok(title) = CString::new(copy.title) else { return };
    let Ok(subtitle) = CString::new(copy.subtitle) else { return };
    let Ok(drag_left) = CString::new(copy.drag_left_hint) else { return };
    let Ok(drag_right) = CString::new(copy.drag_right_hint) else { return };
    let Ok(reveal) = CString::new(copy.reveal_label) else { return };
    let Ok(waiting) = CString::new(copy.waiting_label) else { return };
    let Ok(granted) = CString::new(copy.granted_label) else { return };
    unsafe {
        sayit_macos_show_permission_helper(
            kind as u32,
            title.as_ptr(),
            subtitle.as_ptr(),
            drag_left.as_ptr(),
            drag_right.as_ptr(),
            reveal.as_ptr(),
            waiting.as_ptr(),
            granted.as_ptr(),
        );
    }
}

pub(crate) fn hide_permission_drag_helper() {
    unsafe { sayit_macos_hide_permission_helper() }
}

pub(crate) fn system_is_dark() -> bool {
    unsafe { sayit_macos_system_is_dark() }
}

pub(crate) fn observe_system_theme_changes(callback: ThemeChangedCallback) {
    unsafe { sayit_macos_observe_theme_changes(callback, ptr::null_mut()) };
}

pub(crate) fn microphone_authorization() -> MicrophoneAuthorization {
    match unsafe { sayit_macos_microphone_status() } {
        0 => MicrophoneAuthorization::Undetermined,
        1 => MicrophoneAuthorization::Restricted,
        2 => MicrophoneAuthorization::Denied,
        _ => MicrophoneAuthorization::Allowed,
    }
}

pub(crate) struct MacHardware {
    pub(crate) memory_bytes: u64,
    pub(crate) available_memory_bytes: u64,
    pub(crate) gpu_name: Option<String>,
    pub(crate) gpu_working_set_bytes: u64,
    pub(crate) unified_memory: bool,
}

pub(crate) fn hardware() -> MacHardware {
    let (mut memory, mut available, mut name, mut working_set, mut unified) =
        (0, 0, ptr::null_mut(), 0, false);
    unsafe {
        sayit_macos_hardware(&mut memory, &mut available, &mut name, &mut working_set, &mut unified)
    };
    MacHardware {
        memory_bytes: memory,
        available_memory_bytes: available,
        gpu_name: unsafe { take_string(name) },
        gpu_working_set_bytes: working_set,
        unified_memory: unified,
    }
}

/// 系统内核报告的统一内存压力等级：0=正常，1=警告，2=严重。
pub(crate) fn memory_pressure_level() -> i32 {
    unsafe { sayit_macos_memory_pressure_level() }
}

pub(crate) fn volume_available_capacity(path: &Path) -> Result<u64, String> {
    let path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| "macOS 数据目录路径包含空字符".to_string())?;
    let mut capacity = 0;
    let mut error = ptr::null_mut();
    if unsafe { sayit_macos_volume_available_capacity(path.as_ptr(), &mut capacity, &mut error) } {
        Ok(capacity)
    } else {
        Err(unsafe {
            take_string(error).unwrap_or_else(|| "读取 macOS 磁盘剩余空间失败".into())
        })
    }
}

pub(crate) fn decode_audio_file(path: &Path) -> Result<Vec<f32>, String> {
    let path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| "macOS 音频文件路径包含空字符".to_string())?;
    let mut samples = ptr::null_mut();
    let mut count = 0_usize;
    let mut error = ptr::null_mut();
    let success = unsafe {
        sayit_macos_decode_audio_file(path.as_ptr(), &mut samples, &mut count, &mut error)
    };
    if !success || samples.is_null() || count == 0 {
        if !samples.is_null() {
            unsafe { sayit_macos_free_bytes(samples.cast()) };
        }
        return Err(unsafe {
            take_string(error).unwrap_or_else(|| "macOS 原生音频解码失败".into())
        });
    }
    let output = unsafe { std::slice::from_raw_parts(samples, count).to_vec() };
    unsafe { sayit_macos_free_bytes(samples.cast()) };
    if !error.is_null() {
        let _ = unsafe { take_string(error) };
    }
    Ok(output)
}

pub(crate) fn point_over_own_window(x: f64, y: f64) -> bool {
    unsafe { sayit_macos_point_over_own_window(x, y) }
}

pub(crate) fn window_bounds(window_id: u32) -> Option<MacAccessibilityBounds> {
    let mut rect = NativeRect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };
    if unsafe { sayit_macos_window_bounds(window_id, &mut rect) } {
        Some(MacAccessibilityBounds {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        })
    } else {
        None
    }
}

pub(crate) fn capture_window(window_id: u32, max_side: u32) -> Result<MacWindowCapture, String> {
    let mut output = NativeByteBuffer {
        data: ptr::null_mut(),
        length: 0,
        width: 0,
        height: 0,
    };
    let mut error = ptr::null_mut();
    let success =
        unsafe { sayit_macos_capture_window_png(window_id, max_side, &mut output, &mut error) };
    if !success || output.data.is_null() || output.length == 0 {
        if !output.data.is_null() {
            unsafe { sayit_macos_free_bytes(output.data) };
        }
        return Err(unsafe {
            take_string(error).unwrap_or_else(|| "macOS 窗口截图失败".into())
        });
    }
    let png = unsafe { std::slice::from_raw_parts(output.data, output.length).to_vec() };
    unsafe { sayit_macos_free_bytes(output.data) };
    Ok(MacWindowCapture {
        png,
        width: output.width,
        height: output.height,
    })
}

pub(crate) fn capture_window_region(
    window_id: u32,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
) -> Result<MacWindowRegionCapture, String> {
    let mut output = NativeByteBuffer {
        data: ptr::null_mut(),
        length: 0,
        width: 0,
        height: 0,
    };
    let mut captured_rect = NativeRect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };
    let mut error = ptr::null_mut();
    let success = unsafe {
        sayit_macos_capture_window_region_png(
            window_id,
            left,
            top,
            width,
            height,
            &mut captured_rect,
            &mut output,
            &mut error,
        )
    };
    if !success || output.data.is_null() || output.length == 0 {
        if !output.data.is_null() {
            unsafe { sayit_macos_free_bytes(output.data) };
        }
        return Err(unsafe {
            take_string(error).unwrap_or_else(|| "macOS 局部窗口截图失败".into())
        });
    }
    let png = unsafe { std::slice::from_raw_parts(output.data, output.length).to_vec() };
    unsafe { sayit_macos_free_bytes(output.data) };
    Ok(MacWindowRegionCapture {
        png,
        rect: MacAccessibilityBounds {
            x: captured_rect.x,
            y: captured_rect.y,
            width: captured_rect.width,
            height: captured_rect.height,
        },
    })
}

pub(crate) fn vision_ocr(png: &[u8]) -> Result<Vec<OcrTextBlock>, String> {
    let mut error = ptr::null_mut();
    let value = unsafe { sayit_macos_vision_ocr_png(png.as_ptr(), png.len(), &mut error) };
    let json = unsafe { native_result(value, error)? };
    let blocks: Vec<NativeOcrBlock> = serde_json::from_str(&json)
        .map_err(|error| format!("解析 macOS Vision OCR 结果失败：{error}"))?;
    Ok(blocks
        .into_iter()
        .filter_map(|block| {
            let text = crate::ocr::normalize_text(&block.text);
            if text.is_empty() {
                return None;
            }
            Some(OcrTextBlock {
                text,
                confidence: block.confidence.clamp(0.0, 1.0),
                bounds: NormalizedRegion {
                    left: block.left,
                    top: block.top,
                    right: block.right,
                    bottom: block.bottom,
                }
                .clamped(),
            })
        })
        .collect())
}

pub(crate) fn start_keyboard_tap(
    caps_lock_callback: CapsLockCallback,
    fn_key_callback: FnKeyCallback,
    escape_callback: EscapeCallback,
    mouse_side_callback: MouseSideCallback,
    monitor_caps_lock: bool,
    monitor_fn_key: bool,
    monitor_escape: bool,
    monitor_mouse_side: bool,
    monitor_media_key: bool,
) -> Result<usize, String> {
    let mut error = ptr::null_mut();
    let handle = unsafe {
        sayit_macos_keyboard_tap_start(
            caps_lock_callback,
            fn_key_callback,
            escape_callback,
            mouse_side_callback,
            ptr::null_mut(),
            monitor_caps_lock,
            monitor_fn_key,
            monitor_escape,
            monitor_mouse_side,
            monitor_media_key,
            &mut error,
        )
    };
    if handle.is_null() {
        Err(unsafe {
            take_string(error).unwrap_or_else(|| "启动 macOS 键盘监听失败".into())
        })
    } else {
        Ok(handle as usize)
    }
}

pub(crate) fn stop_keyboard_tap(handle: usize) {
    if handle != 0 {
        unsafe { sayit_macos_keyboard_tap_stop(handle as *mut c_void) };
    }
}

pub(crate) fn start_mouse_monitor(callback: MouseMonitorCallback) -> Result<usize, String> {
    let mut error = std::ptr::null_mut();
    let handle =
        unsafe { sayit_macos_mouse_monitor_start(callback, std::ptr::null_mut(), &mut error) };
    if handle.is_null() {
        Err(unsafe { take_string(error) }.unwrap_or_else(|| "无法启动 macOS 鼠标手势监听".into()))
    } else {
        if !error.is_null() {
            let _ = unsafe { take_string(error) };
        }
        Ok(handle as usize)
    }
}

pub(crate) fn stop_mouse_monitor(handle: usize) {
    if handle != 0 {
        unsafe { sayit_macos_mouse_monitor_stop(handle as *mut c_void) };
    }
}

pub(crate) fn ensure_mouse_monitor_enabled(handle: usize) -> Result<(), String> {
    if handle != 0 && unsafe { sayit_macos_mouse_monitor_ensure_enabled(handle as *mut c_void) } {
        Ok(())
    } else {
        Err("macOS 全局鼠标监听已失效".into())
    }
}

pub(crate) unsafe fn start_system_audio(
    callback: AudioCallback,
    error_callback: AudioErrorCallback,
    context: *mut c_void,
) -> Result<usize, String> {
    let mut error = ptr::null_mut();
    let handle =
        unsafe { sayit_macos_system_audio_start(callback, error_callback, context, &mut error) };
    if handle.is_null() {
        Err(unsafe { take_string(error) }.unwrap_or_else(|| "启动 macOS 系统音频采集失败".into()))
    } else {
        Ok(handle as usize)
    }
}

pub(crate) fn stop_system_audio(handle: usize) {
    if handle != 0 {
        unsafe { sayit_macos_system_audio_stop(handle as *mut c_void) };
    }
}

pub(crate) fn place_indicator_window(
    ns_window: *mut c_void,
    width: f64,
    height: f64,
    anchor: &str,
    offset_y: f64,
) -> Result<(), String> {
    let anchor = match anchor {
        "top" => 0,
        "center" => 1,
        _ => 2,
    };
    let mut error = ptr::null_mut();
    let success = unsafe {
        sayit_macos_place_indicator_window(ns_window, width, height, anchor, offset_y, &mut error)
    };
    if success {
        Ok(())
    } else {
        Err(unsafe {
            take_string(error).unwrap_or_else(|| "定位 macOS 悬浮窗口失败".into())
        })
    }
}

pub(crate) fn indicator_visible_screen_size(ns_window: *mut c_void) -> Result<(f64, f64), String> {
    let mut width = 0.0;
    let mut height = 0.0;
    let mut error = ptr::null_mut();
    let success = unsafe {
        sayit_macos_indicator_visible_screen_size(ns_window, &mut width, &mut height, &mut error)
    };
    if success && width > 0.0 && height > 0.0 {
        Ok((width, height))
    } else {
        Err(unsafe {
            take_string(error).unwrap_or_else(|| "读取 macOS 可用屏幕区域失败".into())
        })
    }
}

pub(crate) fn configure_floating_orb_window(
    ns_window: *mut c_void,
    nonactivating: bool,
) -> Result<(), String> {
    let mut error = ptr::null_mut();
    if unsafe { sayit_macos_configure_floating_orb_window(ns_window, nonactivating, &mut error) } {
        Ok(())
    } else {
        Err(unsafe {
            take_string(error).unwrap_or_else(|| "配置 macOS 悬浮球窗口失败".into())
        })
    }
}

pub(crate) fn pointer_is_over_dock() -> bool {
    unsafe { sayit_macos_pointer_is_over_dock() }
}

pub(crate) fn floating_orb_owns_pointer_event(ns_window: *mut c_void) -> bool {
    unsafe { sayit_macos_floating_orb_owns_pointer_event(ns_window) }
}

pub(crate) fn paste_text(text: &str) -> Result<(), String> {
    let text = CString::new(text).map_err(|_| "待粘贴文本包含空字符".to_string())?;
    let mut error = ptr::null_mut();
    if unsafe { sayit_macos_paste_text(text.as_ptr(), &mut error) } {
        Ok(())
    } else {
        Err(unsafe { take_string(error).unwrap_or_else(|| "执行 macOS 粘贴失败".into()) })
    }
}

/// 等上一次异步粘贴把原剪贴板还原完再继续；其他后台剪贴板读写前调用，免得读到临时文字或被还原覆盖。
pub(crate) fn wait_clipboard_restored() {
    unsafe { sayit_macos_wait_clipboard_restored() }
}

pub(crate) fn type_text(text: &str) -> Result<(), String> {
    let text = CString::new(text).map_err(|_| "待输入文本包含空字符".to_string())?;
    let mut error = ptr::null_mut();
    if unsafe { sayit_macos_type_text(text.as_ptr(), &mut error) } {
        Ok(())
    } else {
        Err(unsafe {
            take_string(error).unwrap_or_else(|| "执行 macOS 逐字输入失败".into())
        })
    }
}

pub(crate) fn press_return(process_id: u32) -> Result<(), String> {
    let mut error = std::ptr::null_mut();
    if unsafe { sayit_macos_press_return(process_id, &mut error) } {
        if !error.is_null() {
            let _ = unsafe { take_string(error) };
        }
        Ok(())
    } else {
        Err(unsafe { take_string(error) }.unwrap_or_else(|| "macOS 模拟回车失败".into()))
    }
}

/// 轮询等待 Shift / Control / Option / Command 修饰键松开或超时，防止合成按键与用户残余修饰键叠加。
#[cfg_attr(not(sayit_nsh_native), allow(dead_code))]
pub(crate) fn wait_modifiers_released(timeout_ms: u32) -> bool {
    unsafe { sayit_macos_wait_modifiers_released(timeout_ms) }
}

#[cfg(sayit_nsh_native)]
#[repr(C)]
#[derive(Clone, Copy)]
struct CgPoint {
    x: f64,
    y: f64,
}

#[cfg(sayit_nsh_native)]
unsafe extern "C" {
    fn CGEventCreateMouseEvent(
        source: *const c_void,
        mouse_type: u32,
        mouse_cursor_position: CgPoint,
        mouse_button: u32,
    ) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(
        source: *const c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CFRelease(cf: *const c_void);
}

/// 在指定 Quartz 屏幕坐标转发一次左键点击，用于悬浮球点击穿透激活下方输入框。
#[cfg(sayit_nsh_native)]
pub(crate) fn post_left_click_at(x: f64, y: f64) -> Result<(), String> {
    const CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
    const CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
    const CG_MOUSE_BUTTON_LEFT: u32 = 0;
    const CG_HID_EVENT_TAP: u32 = 0;
    let pt = CgPoint { x, y };
    unsafe {
        let down = CGEventCreateMouseEvent(
            ptr::null(),
            CG_EVENT_LEFT_MOUSE_DOWN,
            pt,
            CG_MOUSE_BUTTON_LEFT,
        );
        if down.is_null() {
            return Err("无法创建鼠标按下事件".into());
        }
        let up = CGEventCreateMouseEvent(
            ptr::null(),
            CG_EVENT_LEFT_MOUSE_UP,
            pt,
            CG_MOUSE_BUTTON_LEFT,
        );
        if up.is_null() {
            CFRelease(down);
            return Err("无法创建鼠标抬起事件".into());
        }
        CGEventPost(CG_HID_EVENT_TAP, down);
        CGEventPost(CG_HID_EVENT_TAP, up);
        CFRelease(down);
        CFRelease(up);
    }
    Ok(())
}

/// `select` 时按住 Shift 连续按 `steps` 次左方向键回选上一次输入，否则按一次右方向键收起选区。
#[cfg(sayit_nsh_native)]
pub(crate) fn move_caret(steps: usize, select: bool) -> Result<(), String> {
    const KVK_LEFT_ARROW: u16 = 123;
    const KVK_RIGHT_ARROW: u16 = 124;
    const CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x0002_0000;
    const CG_HID_EVENT_TAP: u32 = 0;
    let post_key = |vk: u16, flags: u64| -> Result<(), String> {
        unsafe {
            let down = CGEventCreateKeyboardEvent(ptr::null(), vk, true);
            if down.is_null() {
                return Err("无法创建按键按下事件".into());
            }
            CGEventSetFlags(down, flags);
            let up = CGEventCreateKeyboardEvent(ptr::null(), vk, false);
            if up.is_null() {
                CFRelease(down);
                return Err("无法创建按键抬起事件".into());
            }
            CGEventSetFlags(up, flags);
            CGEventPost(CG_HID_EVENT_TAP, down);
            CGEventPost(CG_HID_EVENT_TAP, up);
            CFRelease(down);
            CFRelease(up);
        }
        Ok(())
    };
    if !select {
        return post_key(KVK_RIGHT_ARROW, 0);
    }
    for i in 0..steps {
        post_key(KVK_LEFT_ARROW, CG_EVENT_FLAG_MASK_SHIFT)?;
        if i % 16 == 15 {
            std::thread::sleep(std::time::Duration::from_micros(600));
        }
    }
    Ok(())
}

pub(crate) fn acquire_system_mute() -> Result<Option<MacSavedMute>, String> {
    let mut saved = MacSavedMute::default();
    let mut error = std::ptr::null_mut();
    if unsafe { sayit_macos_system_mute_acquire(&mut saved, &mut error) } {
        if !error.is_null() {
            let _ = unsafe { take_string(error) };
        }
        Ok((saved.mode != 0).then_some(saved))
    } else {
        Err(unsafe { take_string(error) }.unwrap_or_else(|| "macOS 静音默认音频输出失败".into()))
    }
}

pub(crate) fn restore_system_mute(saved: MacSavedMute) -> Result<(), String> {
    let mut error = std::ptr::null_mut();
    if unsafe { sayit_macos_system_mute_restore(saved, &mut error) } {
        if !error.is_null() {
            let _ = unsafe { take_string(error) };
        }
        Ok(())
    } else {
        Err(unsafe { take_string(error) }.unwrap_or_else(|| "macOS 恢复默认音频输出失败".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessibility_context_accepts_partial_native_payload() {
        let context = parse_accessibility_context(
            r#"{"selectedText":"选区","caretContext":"光标附近","visibleText":["可见行一","可见行二"],"selectionBounds":{"x":12.5,"y":20,"width":80,"height":24},"selectionEditable":true}"#,
        )
        .unwrap();
        assert_eq!(context.selected_text.as_deref(), Some("选区"));
        assert!(!context.secure);
        assert_eq!(context.focused_text, None);
        assert_eq!(context.caret_context.as_deref(), Some("光标附近"));
        assert_eq!(
            context.visible_text,
            vec!["可见行一".to_string(), "可见行二".to_string()]
        );
        assert_eq!(context.selection_editable, Some(true));
        assert_eq!(
            context.selection_bounds.as_ref().map(|value| value.x),
            Some(12.5)
        );
        assert!(!context.truncated);
        assert!(!context.selection_truncated);

        let truncated = parse_accessibility_context(
            r#"{"selectedText":"选区","truncated":true,"selectionTruncated":true}"#,
        )
        .unwrap();
        assert!(truncated.truncated);
        assert!(truncated.selection_truncated);

        let secure = parse_accessibility_context(r#"{"secure":true}"#).unwrap();
        assert!(secure.secure);
        assert_eq!(secure.selected_text, None);
        assert!(secure.visible_text.is_empty());

        let fingerprint = parse_accessibility_context(
            r#"{"windowTitle":"Tab A - Safari","focusedRole":"AXTextArea","focusedSubrole":"AXStandardText","focusedTitle":"输入框","focusedIdentifier":"editor","focusedDomIdentifier":"prompt-textarea","focusedBounds":{"x":10,"y":20,"width":300,"height":80},"selectionLocation":7,"selectionLength":0}"#,
        )
        .unwrap();
        assert_eq!(fingerprint.window_title.as_deref(), Some("Tab A - Safari"));
        assert_eq!(fingerprint.focused_role.as_deref(), Some("AXTextArea"));
        assert_eq!(fingerprint.focused_subrole.as_deref(), Some("AXStandardText"));
        assert_eq!(fingerprint.focused_title.as_deref(), Some("输入框"));
        assert_eq!(fingerprint.focused_identifier.as_deref(), Some("editor"));
        assert_eq!(
            fingerprint.focused_dom_identifier.as_deref(),
            Some("prompt-textarea")
        );
        assert_eq!(fingerprint.selection_location, Some(7));
        assert_eq!(fingerprint.selection_length, Some(0));
    }

    #[test]
    fn application_bundle_resolves_system_application_identity() {
        let identity = application_bundle(Path::new("/System/Applications/TextEdit.app")).unwrap();
        assert!(!identity.process_name.trim().is_empty());
        assert!(!identity.app_name.trim().is_empty());
    }

    #[test]
    fn text_injection_rejects_embedded_null_before_native_call() {
        assert_eq!(type_text("前\0后").unwrap_err(), "待输入文本包含空字符");
        assert_eq!(paste_text("前\0后").unwrap_err(), "待粘贴文本包含空字符");
    }

    #[test]
    fn valid_tcc_bundle_id_guards_against_empty_or_malformed_ids() {
        assert!(is_valid_tcc_bundle_id("com.henjicc.sayit"));
        assert!(is_valid_tcc_bundle_id("com.henjicc.sayit.dev"));
        assert!(!is_valid_tcc_bundle_id(""));
        assert!(!is_valid_tcc_bundle_id("sayit"));
        assert!(!is_valid_tcc_bundle_id("-com.henjicc.sayit"));
        assert!(!is_valid_tcc_bundle_id(".com.henjicc.sayit"));
        assert!(!is_valid_tcc_bundle_id("com.henjicc.sayit."));
        assert!(!is_valid_tcc_bundle_id("com.henjicc.sayit extra"));
    }

    #[test]
    fn tcc_service_whitelist_allows_only_expected_services() {
        for service in ["Accessibility", "ScreenCapture", "ListenEvent", "Microphone"] {
            assert_eq!(tcc_service_canon(service), Some(service));
        }
        for rejected in ["", "All", "accessibility", "SystemPolicyAllFiles", "Camera"] {
            assert_eq!(tcc_service_canon(rejected), None);
            assert!(reset_stale_tcc_permission(rejected).is_err());
        }
    }

    #[test]
    fn permission_helper_copy_covers_all_drag_supported_kinds() {
        for kind in [
            MacPermissionHelperKind::Accessibility,
            MacPermissionHelperKind::InputMonitoring,
            MacPermissionHelperKind::ScreenRecording,
        ] {
            let copy = permission_helper_copy(kind);
            assert!(!copy.title.is_empty());
            assert!(!copy.subtitle.is_empty());
            assert!(!copy.drag_left_hint.is_empty());
            assert!(!copy.drag_right_hint.is_empty());
            assert!(!copy.reveal_label.is_empty());
            assert!(!copy.waiting_label.is_empty());
            assert!(!copy.granted_label.is_empty());
        }
    }
}
