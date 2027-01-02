use crate::{
    application::{
        self, CustomProvider, ExecutionMode, Layout, Page, Polish, Recognition, SpeechModel,
    },
    demo,
    engine::{self, Model, Task},
    packs::Pack,
    picker::{Picker, dropdown},
    provider,
    services,
    settings_ext::{self, DataRootStatus},
    shortcuts,
    state::Studio,
    widgets::*,
};
use nsh_core::Checked;
use nsh_core::prelude::*;
use std::path::PathBuf;

const STEPS: [&str; 7] = ["欢迎", "准备", "模式", "方案", "偏好", "快捷键", "智能助手"];
pub const DIALOG: (Page, usize) = (Page::Settings, 4);

const FOLDER_ICON: &str = "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z";
const PAUSE_ICON: &str = "M10 5H7v14h3zM17 5h-3v14h3z";
const PLAY_ICON: &str = "M6 4v16l14-8z";
const ALERT_CIRCLE_ICON: &str = "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20m0 6v4m0 4h.01";
const SHIELD_ALERT_ICON: &str = "M12 2 4 5v6c0 5.5 3.4 9.7 8 11 4.6-1.3 8-5.5 8-11V5l-8-3m0 6v4m0 4h.01";
const CHECK_CIRCLE_ICON: &str = "M22 11.08V12a10 10 0 1 1-5.93-9.14M22 4 12 14.01l-3-3";
const EYE_ICON: &str =
    "M2 12Q6 4 12 4T22 12Q18 20 12 20T2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0";
const EYE_OFF_ICON: &str = "M9.88 9.88a3 3 0 1 0 4.24 4.24M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68M6.61 6.61A13.526 13.526 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61M2 2l20 20";

fn default_ask_shortcut() -> &'static str {
    if cfg!(target_os = "macos") {
        "alt+q"
    } else {
        "capslock+q"
    }
}

fn with_default_ask_shortcut(
    mut prefs: crate::application::Preferences,
) -> crate::application::Preferences {
    if prefs.assistant_keys[2].trim().is_empty() {
        prefs.assistant_keys[2] = default_ask_shortcut().to_owned();
        prefs.assistant_holds[2] = false;
    }
    prefs
}

const STORED_SECRET_MASK: &str = "•••";

fn api_key_link(
    s: Studio,
    label: &str,
    url: &'static str,
    height: f32,
    err_out: Signal<String>,
) -> View {
    let t = theme();
    action(label, move || {
        err_out.set(String::new());
        s.spawn_app(async move {
            if !nsh_core::element::open_url(url).await {
                let _ = err_out.try_set("无法打开网页".into());
            }
        });
    })
    .px(px(4.))
    .h(px(height))
    .gap(px(4.))
    .child(line(label, 12., t.accent))
    .child(glyph(EXTERNAL_LINK, t.accent, 12.))
}

fn format_key_placeholder(label: &str, placeholder: &str) -> String {
    let lbl = crate::i18n::t(label);
    let ph = crate::i18n::t(placeholder);
    if crate::i18n::current() == crate::i18n::Locale::En {
        format!("{lbl} ({ph})")
    } else {
        format!("粘贴 {lbl}（{ph}）")
    }
}

fn secret_editor(
    label: &str,
    placeholder: &str,
    height: f32,
    draft_key: String,
    drafts: Signal<std::collections::BTreeMap<String, String>>,
    step_error: Signal<String>,
) -> View {
    let visible = signal(false);
    let field = element_ref();
    let container = element_ref();
    container.on_focus_out(move || visible.set(false));
    let key_read = draft_key.clone();
    let key_write = draft_key.clone();
    let key_toggle = draft_key.clone();
    let key_a11y = draft_key.clone();
    let key_disabled = draft_key;
    view()
        .element_ref(&container)
        .w_full()
        .relative()
        .justify_center()
        .child(
            editor(
                label,
                placeholder,
                height,
                move || {
                    drafts.with(|m| m.get(&key_read).cloned().unwrap_or_default())
                },
                move |v| {
                    let next = v.to_owned();
                    let empty = next.is_empty();
                    drafts.update(|m| {
                        if empty {
                            m.remove(&key_write);
                        } else {
                            m.insert(key_write.clone(), next);
                        }
                    });
                    if empty {
                        visible.set(false);
                    }
                    step_error.set(String::new());
                },
            )
            .element_ref(&field)
            .masked(move || !visible.get())
            .pr(px(36.)),
        )
        .child(dynamic(move || {
            let is_visible = visible.get();
            let toggle_label = if is_visible { "隐藏内容" } else { "显示内容" };
            let key_toggle = key_toggle.clone();
            let key_a11y = key_a11y.clone();
            let key_disabled = key_disabled.clone();
            action(toggle_label, move || {
                let empty = drafts.with_untracked(|m| {
                    m.get(&key_toggle).is_none_or(String::is_empty)
                });
                if empty {
                    return;
                }
                visible.update(|b| *b = !*b);
                field.focus();
            })
            .accessibility_state(move || {
                let empty = drafts.with(|m| m.get(&key_a11y).is_none_or(String::is_empty));
                AccessibilityState {
                    disabled: empty,
                    pressed: Some(if is_visible {
                        Checked::True
                    } else {
                        Checked::False
                    }),
                    ..Default::default()
                }
            })
            .tooltip(tip(toggle_label))
            .px(px(0.))
            .w(px(28.))
            .h(px((height - 4.).max(24.)))
            .disabled(move || drafts.with(|m| m.get(&key_disabled).is_none_or(String::is_empty)))
            .absolute()
            .right(px(4.))
            .child(glyph(
                if is_visible {
                    EYE_OFF_ICON
                } else {
                    EYE_ICON
                },
                theme().muted,
                15.,
            ))
        }))
}

pub(crate) mod mac_perm {
    use crate::Studio;
    #[cfg(target_os = "macos")]
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum MacPermKind {
        Accessibility,
        Microphone,
        InputMonitoring,
        ScreenRecording,
    }

    impl MacPermKind {
        pub(crate) fn meta(self) -> (&'static str, &'static str) {
            match self {
                Self::Accessibility => ("辅助功能", "用于全局快捷键与文字自动上屏"),
                Self::Microphone => ("麦克风", "用于语音听写"),
                Self::InputMonitoring => ("输入监控", "用于 Caps Lock 快捷键"),
                Self::ScreenRecording => ("屏幕录制", "用于看屏识词与系统音频字幕"),
            }
        }
    }

    #[cfg(target_os = "macos")]
    static AX_STALE_RESET_DONE: AtomicBool = AtomicBool::new(false);
    #[cfg(target_os = "macos")]
    static IM_STALE_RESET_DONE: AtomicBool = AtomicBool::new(false);
    #[cfg(target_os = "macos")]
    static SCREEN_STALE_RESET_DONE: AtomicBool = AtomicBool::new(false);

    /// 用户在「环境检查」显式执行过批量重置后，标记本进程内各单项无需二次 `tccutil reset`。
    #[cfg(target_os = "macos")]
    pub(crate) fn mark_all_stale_resets_done() {
        AX_STALE_RESET_DONE.store(true, Ordering::Relaxed);
        IM_STALE_RESET_DONE.store(true, Ordering::Relaxed);
        SCREEN_STALE_RESET_DONE.store(true, Ordering::Relaxed);
    }

    async fn open_privacy_settings_async(pane: &'static str) -> Result<(), String> {
        let url = format!("x-apple.systempreferences:com.apple.preference.security?{pane}");
        if nsh_core::element::open_url(url).await {
            Ok(())
        } else {
            Err("无法打开系统设置".into())
        }
    }

    #[cfg(target_os = "macos")]
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: *const std::ffi::c_void) -> bool;
        static kAXTrustedCheckOptionPrompt: *const std::ffi::c_void;
    }

    #[cfg(target_os = "macos")]
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const std::ffi::c_void;
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        fn CFDictionaryCreate(
            allocator: *const std::ffi::c_void,
            keys: *const *const std::ffi::c_void,
            values: *const *const std::ffi::c_void,
            num_values: isize,
            key_callbacks: *const u8,
            value_callbacks: *const u8,
        ) -> *const std::ffi::c_void;
        fn CFRelease(cf: *const std::ffi::c_void);
    }

    #[cfg(target_os = "macos")]
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn accessibility_granted() -> bool {
        unsafe { AXIsProcessTrusted() }
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn accessibility_granted() -> bool {
        true
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn screen_recording_granted() -> bool {
        unsafe { CGPreflightScreenCaptureAccess() }
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn screen_recording_granted() -> bool {
        true
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn input_monitoring_granted() -> bool {
        crate::macos_native::input_monitoring_granted()
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn input_monitoring_granted() -> bool {
        true
    }

    /// 统一的单项 macOS 权限授权入口：
    /// - 每次只处理用户明确点击的那一项，绝不连带请求或重置其他权限；
    /// - 每项在本进程内最多清理一次旧签名失效记录，避免重复点击反复清空列表；
    /// - 支持拖入 `.app` 的三项（辅助功能 / 输入监控 / 屏幕录制）一律非阻塞打开对应系统设置页并贴边浮出拖拽小窗。
    #[cfg(target_os = "macos")]
    pub(crate) async fn grant_permission(kind: MacPermKind) -> Result<bool, String> {
        match kind {
            MacPermKind::Accessibility => {
                if accessibility_granted() {
                    crate::macos_native::hide_permission_drag_helper();
                    return Ok(true);
                }
                if !AX_STALE_RESET_DONE.swap(true, Ordering::Relaxed) {
                    let _ = nsh_core::element::blocking(
                        crate::macos_native::reset_stale_accessibility_tcc,
                    )
                    .await;
                }
                let ok = nsh_core::element::run_on_main_thread(|| unsafe {
                    let keys = [kAXTrustedCheckOptionPrompt];
                    let values = [kCFBooleanTrue];
                    let dict = CFDictionaryCreate(
                        std::ptr::null(),
                        keys.as_ptr(),
                        values.as_ptr(),
                        1,
                        &raw const kCFTypeDictionaryKeyCallBacks,
                        &raw const kCFTypeDictionaryValueCallBacks,
                    );
                    if dict.is_null() {
                        AXIsProcessTrusted()
                    } else {
                        let res = AXIsProcessTrustedWithOptions(dict);
                        CFRelease(dict);
                        res
                    }
                })
                .await
                .map_err(|e| format!("请求辅助功能权限失败：{e}"))?;
                if !ok {
                    crate::macos_native::show_permission_drag_helper(
                        crate::macos_native::MacPermissionHelperKind::Accessibility,
                    );
                    open_privacy_settings_async("Privacy_Accessibility").await?;
                }
                Ok(ok)
            }
            MacPermKind::InputMonitoring => {
                if input_monitoring_granted() {
                    crate::macos_native::hide_permission_drag_helper();
                    return Ok(true);
                }
                if !IM_STALE_RESET_DONE.swap(true, Ordering::Relaxed) {
                    let _ = nsh_core::element::blocking(|| {
                        crate::macos_native::reset_stale_tcc_permission("ListenEvent")
                    })
                    .await;
                }
                crate::macos_native::request_input_monitoring();
                crate::macos_native::show_permission_drag_helper(
                    crate::macos_native::MacPermissionHelperKind::InputMonitoring,
                );
                open_privacy_settings_async("Privacy_ListenEvent").await?;
                Ok(input_monitoring_granted())
            }
            MacPermKind::ScreenRecording => {
                if screen_recording_granted() {
                    crate::macos_native::hide_permission_drag_helper();
                    return Ok(true);
                }
                if !SCREEN_STALE_RESET_DONE.swap(true, Ordering::Relaxed) {
                    let _ = nsh_core::element::blocking(|| {
                        crate::macos_native::reset_stale_tcc_permission("ScreenCapture")
                    })
                    .await;
                }
                crate::macos_native::request_screen_capture();
                crate::macos_native::show_permission_drag_helper(
                    crate::macos_native::MacPermissionHelperKind::ScreenRecording,
                );
                open_privacy_settings_async("Privacy_ScreenCapture").await?;
                Ok(screen_recording_granted())
            }
            MacPermKind::Microphone => match super::microphone_permission_status() {
                super::MicPermission::Allowed => Ok(true),
                super::MicPermission::NotDetermined => {
                    // 未决态先调系统原生授权框，用户点「好」即可直接生效；否则再引导去系统设置。
                    let allowed = nsh_core::element::blocking(|| {
                        crate::macos_native::ensure_microphone_access().is_ok()
                    })
                    .await
                    .unwrap_or(false);
                    if !allowed && super::microphone_permission_denied() {
                        open_privacy_settings_async("Privacy_Microphone").await?;
                    }
                    Ok(allowed)
                }
                super::MicPermission::Denied | super::MicPermission::Restricted => {
                    open_privacy_settings_async("Privacy_Microphone").await?;
                    Ok(false)
                }
            },
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) async fn grant_permission(kind: MacPermKind) -> Result<bool, String> {
        if kind == MacPermKind::Microphone {
            let _ = nsh_core::element::open_url("ms-settings:privacy-microphone").await;
        }
        Ok(true)
    }

    pub(crate) fn spawn_grant_permission(s: Studio, kind: MacPermKind) {
        s.spawn_app(async move {
            let _ = grant_permission(kind).await;
        });
    }
}

pub(crate) fn permission_callout(
    is_error: bool,
    heading: &'static str,
    desc: &'static str,
    action_label: &'static str,
    on_action: impl Fn() + 'static,
) -> View {
    let t = theme();
    let tone = if is_error { t.err } else { t.warn };
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(blend(t.bg, tone, 34)))
        .bg(rgb(blend(t.bg, tone, 8)))
        .px(px(12.))
        .py(px(10.))
        .child(
            view()
                .flex_1()
                .min_w(px(0.))
                .flex_row()
                .items_start()
                .gap(px(8.))
                .child(view().mt(px(1.)).child(glyph(ALERT_CIRCLE_ICON, tone, 15.)))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(2.))
                        .child(line(heading, 12., t.fg).font_weight(FontWeight::MEDIUM))
                        .child(
                            line(desc, 11.5, t.muted)
                                .line_height(nsh_core::LineHeight::Multiple(1.5)),
                        ),
                ),
        )
        .child(button(action_label, is_error, on_action).h(px(28.)))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MicPermission {
    Allowed,
    NotDetermined,
    Denied,
    Restricted,
}

pub(crate) fn microphone_permission_status() -> MicPermission {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
        let denied = |hive, path: &str| {
            RegKey::predef(hive)
                .open_subkey(path)
                .and_then(|key| key.get_value::<String, _>("Value"))
                .is_ok_and(|value| value.eq_ignore_ascii_case("Deny"))
        };
        if denied(HKEY_LOCAL_MACHINE, STORE)
            || denied(HKEY_CURRENT_USER, &format!(r"{STORE}\NonPackaged"))
        {
            MicPermission::Denied
        } else {
            MicPermission::Allowed
        }
    }
    #[cfg(target_os = "macos")]
    {
        use std::ffi::{c_char, c_void};
        #[link(name = "AVFoundation", kind = "framework")]
        unsafe extern "C" {
            static AVMediaTypeAudio: *const c_void;
        }
        #[link(name = "objc")]
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }
        unsafe {
            let cls = objc_getClass(c"AVCaptureDevice".as_ptr());
            if cls.is_null() || AVMediaTypeAudio.is_null() {
                return MicPermission::Allowed;
            }
            let send: unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void) -> isize =
                std::mem::transmute(objc_msgSend as *const ());
            let status = send(
                cls,
                sel_registerName(c"authorizationStatusForMediaType:".as_ptr()),
                AVMediaTypeAudio,
            );
            // AVAuthorizationStatusNotDetermined = 0, Restricted = 1, Denied = 2, Authorized = 3
            match status {
                0 => MicPermission::NotDetermined,
                1 => MicPermission::Restricted,
                2 => MicPermission::Denied,
                3 => MicPermission::Allowed,
                _ => MicPermission::Allowed,
            }
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        MicPermission::Allowed
    }
}

pub(crate) fn microphone_permission_denied() -> bool {
    matches!(
        microphone_permission_status(),
        MicPermission::Denied | MicPermission::Restricted
    )
}

fn local_polish_vram_hint(rec: engine::residency::Recommendation) -> String {
    if rec.unified_memory {
        "本地 AI 润色建议至少 6 GB 可用统一内存；当前设备建议选择轻量极速或改用在线服务。".into()
    } else {
        "本地 AI 润色建议至少 6 GB 独立显存；当前显卡不足，建议选择轻量极速或改用在线服务。".into()
    }
}

fn format_pack_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{} MB", (bytes / (1024 * 1024)).max(1))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GuideMode {
    Local,
    Cloud,
    Hybrid,
}

#[derive(Clone, Copy)]
struct CloudBundleSpec {
    provider_id: &'static str,
    brand_id: &'static str,
    name: &'static str,
    tag: &'static str,
    accent: bool,
    desc: &'static str,
    asr_model: &'static str,
    key1_owner: &'static str,
    key1_field: &'static str,
    key1_label: &'static str,
    key1_placeholder: &'static str,
    key2: Option<(&'static str, &'static str, &'static str, &'static str)>,
}

const CLOUD_BUNDLES: [CloudBundleSpec; 5] = [
    CloudBundleSpec {
        provider_id: "bailian",
        brand_id: "bailian",
        name: "阿里云百炼",
        tag: "推荐 · 1 把密钥",
        accent: true,
        desc: "实时边说边出字，识别润色一站搞定",
        asr_model: "qwen-audio-3.1-asr-flash-streaming",
        key1_owner: "bailian",
        key1_field: "apiKey",
        key1_label: "百炼 API Key",
        key1_placeholder: "sk-...",
        key2: None,
    },
    CloudBundleSpec {
        provider_id: "volcengine",
        brand_id: "volcengine",
        name: "火山引擎",
        tag: "2 把密钥",
        accent: false,
        desc: "豆包实时语音，配火山方舟大模型",
        asr_model: "seed-asr-realtime-2.0",
        key1_owner: "volcengine",
        key1_field: "apiKey",
        key1_label: "语音服务密钥",
        key1_placeholder: "粘贴语音 API Key",
        key2: Some((
            "volcengine:arkApiKey",
            "arkApiKey",
            "方舟大模型 API Key",
            "粘贴方舟 API Key",
        )),
    },
    CloudBundleSpec {
        provider_id: "llm-deepseek",
        brand_id: "llm-deepseek",
        name: "DeepSeek",
        tag: "1 把密钥",
        accent: false,
        desc: "支持语音识别、润色与助手联网搜索",
        asr_model: "deepseek-asr",
        key1_owner: "llm-deepseek",
        key1_field: "apiKey",
        key1_label: "DeepSeek API Key",
        key1_placeholder: "sk-...",
        key2: None,
    },
    CloudBundleSpec {
        provider_id: "llm-groq",
        brand_id: "llm-groq",
        name: "Groq",
        tag: "免费额度",
        accent: false,
        desc: "Whisper 整句识别，配极速海外大模型",
        asr_model: "whisper-large-v3-turbo",
        key1_owner: "llm-groq",
        key1_field: "apiKey",
        key1_label: "Groq API Key",
        key1_placeholder: "gsk_...",
        key2: None,
    },
    CloudBundleSpec {
        provider_id: "llm-kimi",
        brand_id: "kimi",
        name: "Kimi",
        tag: "长文润色",
        accent: false,
        desc: "月之暗面大模型，表达自然支持联网",
        asr_model: "",
        key1_owner: "llm-kimi",
        key1_field: "apiKey",
        key1_label: "Kimi API Key",
        key1_placeholder: "sk-...",
        key2: None,
    },
];

#[derive(Clone, Copy)]
struct AssistantAgentSpec {
    id: &'static str,
    brand_id: &'static str,
    name: &'static str,
    missing_hint: &'static str,
}

const ASSISTANT_AGENTS: [AssistantAgentSpec; 3] = [
    AssistantAgentSpec {
        id: "antigravity",
        brand_id: "acp:antigravity",
        name: "Antigravity",
        missing_hint: "未检测到 Antigravity，安装并登录后点重新检测即可",
    },
    AssistantAgentSpec {
        id: "codex",
        brand_id: "acp:codex",
        name: "Codex",
        missing_hint: "未检测到 Codex CLI，安装并登录后点重新检测即可",
    },
    AssistantAgentSpec {
        id: "claude",
        brand_id: "acp:claude",
        name: "Claude Code",
        missing_hint: "未检测到 Claude Code，安装并登录后点重新检测即可",
    },
];

#[derive(Clone, Copy)]
struct AssistantCloudSpec {
    provider_id: &'static str,
    brand_id: &'static str,
    name: &'static str,
    model: &'static str,
    model_label: &'static str,
    key_label: &'static str,
    placeholder: &'static str,
}

const ASSISTANT_CLOUDS: [AssistantCloudSpec; 4] = [
    AssistantCloudSpec {
        provider_id: "bailian",
        brand_id: "bailian",
        name: "阿里云百炼",
        model: "qwen4-max",
        model_label: "Qwen4-Max",
        key_label: "百炼 API Key",
        placeholder: "sk-...",
    },
    AssistantCloudSpec {
        provider_id: "llm-deepseek",
        brand_id: "llm-deepseek",
        name: "DeepSeek",
        model: "deepseek-flash",
        model_label: "V4.1 Flash",
        key_label: "DeepSeek API Key",
        placeholder: "sk-...",
    },
    AssistantCloudSpec {
        provider_id: "llm-bigmodel",
        brand_id: "llm-bigmodel",
        name: "智谱 AI",
        model: "glm-5.4",
        model_label: "GLM-5.4",
        key_label: "BigModel API Key",
        placeholder: "sk-...",
    },
    AssistantCloudSpec {
        provider_id: "llm-gemini",
        brand_id: "llm-gemini",
        name: "Gemini",
        model: "gemini-3.8-flash",
        model_label: "3.8 Flash",
        key_label: "Gemini API Key",
        placeholder: "AIza...",
    },
];

#[derive(Clone, Copy)]
struct Guide {
    s: Studio,
    nested: Studio,
    assistant: Studio,
    step: Signal<usize>,
    mode: Signal<GuideMode>,
    full: Signal<bool>,
    polish: Signal<Polish>,
    asr_tier_17b: Signal<bool>,
    cloud_idx: Signal<usize>,
    hybrid_online_asr: Signal<bool>,
    hybrid_idx: Signal<usize>,
    key_drafts: Signal<std::collections::BTreeMap<String, String>>,
    data_root: Signal<DataRootStatus>,
    data_dir_open: Signal<bool>,
    data_dir_busy: Signal<bool>,
    assistant_source: Signal<usize>, // 0 = Agent, 1 = Cloud
    agent_idx: Signal<usize>,
    acp_presets: Signal<Vec<engine::cloud::wire::AcpPresetInfo>>,
    acp_probing: Signal<bool>,
    acp_logging_in: Signal<bool>,
    acp_submitting: Signal<bool>,
    assistant_cloud_idx: Signal<usize>,
    context: Signal<String>,
    draft_context: Signal<bool>,
    draft_redact: Signal<bool>,
    level: Signal<Option<usize>>,
    step_error: Signal<String>,
    mic_heard: Signal<bool>,
    mic_error: Signal<Option<String>>,
    mic_denied: Signal<bool>,
    mac_ax_ok: Signal<bool>,
    mac_screen_ok: Signal<bool>,
    mac_input_ok: Signal<bool>,
    mac_perm_busy: Signal<bool>,
    pending_caps: Signal<bool>,
}

fn title(heading: &str, detail: &str) -> View {
    let t = theme();
    view()
        .items_center()
        .gap(px(6.))
        .mb(px(22.))
        .child(line(heading, 22., t.fg).font_weight(FontWeight::SEMIBOLD))
        .child(line(detail, 13.5, t.muted))
}

fn card() -> View {
    let t = theme();
    view()
        .border_1()
        .border_color(rgb(t.line))
        .bg(t.surface_bg())
        .rounded(px(8.))
        .p(px(16.))
}

fn columns(s: Studio) -> View {
    view()
        .gap(px(14.))
        .when(s.width.get_untracked() >= 755., |v| v.flex_row())
}

fn cell(s: Studio) -> View {
    view().when(s.width.get_untracked() >= 755., |v| {
        v.flex_1().min_w(px(0.))
    })
}

fn badge(text_val: &'static str, bg: u32, fg: u32) -> View {
    view()
        .rounded(px(4.))
        .bg(rgb(bg))
        .px(px(6.))
        .py(px(1.5))
        .child(line(text_val, 11., fg).font_weight(FontWeight::MEDIUM))
}

fn choice(
    s: Studio,
    name: &'static str,
    pill: Option<(&'static str, bool)>,
    selected: impl Fn() -> bool + 'static,
    click: impl Fn() + 'static,
) -> View {
    let t = theme();
    let selected = computed(selected);
    cell(s)
        .p(px(18.))
        .gap(px(10.))
        .rounded(px(8.))
        .border_1()
        .border_color(move || rgb(if selected.get() { t.accent } else { t.line }))
        .bg(move || {
            if selected.get() {
                rgb(blend(t.surface, t.accent, 4))
            } else {
                t.surface_bg()
            }
        })
        .transition_colors()
        .duration(duration(160.))
        .hover(move |v| v.border_color(rgb(t.accent)))
        .role(AccessibilityRole::Radio)
        .accessibility_state(move || AccessibilityState {
            checked: Some(if selected.get() {
                Checked::True
            } else {
                Checked::False
            }),
            ..Default::default()
        })
        .focusable(true)
        .cursor_pointer()
        .focus_visible(move |v| {
            v.outline(px(1.5))
                .outline_color(rgb(t.accent))
                .outline_offset(px(2.))
        })
        .label(crate::i18n::t(name).into_owned())
        .on_press(click)
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .child(line(name, 15., t.fg).font_weight(FontWeight::SEMIBOLD))
                        .when_some(pill, |v, (lbl, accent)| {
                            v.child(badge(
                                lbl,
                                if accent { t.soft } else { t.line },
                                if accent { t.accent } else { t.muted },
                            ))
                        }),
                )
                .child(
                    view()
                        .w(px(15.))
                        .h(px(15.))
                        .rounded_full()
                        .border_1()
                        .items_center()
                        .justify_center()
                        .border_color(move || rgb(if selected.get() { t.accent } else { t.edge }))
                        .bg(move || if selected.get() { rgb(t.accent) } else { t.surface_bg() })
                        .child(when(
                            move || selected.get(),
                            move || view().w(px(6.)).h(px(6.)).rounded_full().bg(t.surface_bg()),
                        )),
                ),
        )
}

fn welcome(s: Studio) -> View {
    let t = theme();
    view()
        .gap(px(24.))
        .child(
            view()
                .flex_row()
                .justify_end()
                .child(view().w(px(144.)).child(dropdown(s, Picker::UiLocale))),
        )
        .child(
            view()
                .items_center()
                .gap(px(10.))
                .child(app_mark().w(px(48.)).h(px(48.)).rounded(px(12.)).mb(px(4.)))
                .child(line("你好，欢迎使用说吧!", 26., t.fg).font_weight(FontWeight::SEMIBOLD))
                .child(line("开口输入文字，指屏随手提问", 14., t.muted)),
        )
        .child(
            columns(s)
                .gap(px(28.))
                .pt(px(28.))
                .px(px(8.))
                .border_t_1()
                .border_color(rgb(t.line))
                .children(
                    [
                        ("独家本地润色", "内置 SayIt-Polish 免费离线，去口误、补标点"),
                        ("看屏随手问", "浏览时指哪问哪，桌面气泡后台算好再看"),
                        (
                            "本机 Agent 与云端混搭",
                            "直连 Codex、Antigravity、Claude Code 及主流云端模型",
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(move |(i, (name, detail))| {
                        cell(s)
                            .gap(px(6.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        text(format!("0{}", i + 1))
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.))
                                            .text_color(rgb(t.faint)),
                                    )
                                    .child(
                                        line(name, 14.5, t.fg).font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .child(line(detail, 13., t.muted))
                    }),
                ),
        )
}

fn hybrid_options(online_asr: bool) -> &'static [usize] {
    if online_asr {
        &[0, 1, 2, 3] // 百炼 / 火山 / DeepSeek / Groq
    } else {
        &[2, 0, 1, 4] // DeepSeek / 百炼 / 火山 / Kimi
    }
}

fn hybrid_card_meta(spec_idx: usize, online_asr: bool) -> (&'static str, bool, &'static str) {
    if online_asr {
        match spec_idx {
            0 => ("推荐", true, "实时边说边出字，国内直连稳定"),
            1 => ("中文极准", false, "豆包实时语音识别，只需语音密钥"),
            2 => ("1 把密钥", false, "短音频识别，同时可用助手联网能力"),
            _ => ("免费额度", false, "Whisper 整句识别，响应极快"),
        }
    } else {
        match spec_idx {
            2 => ("推荐", true, "性价比高，支持润色与助手联网搜索"),
            0 => ("国内直连", false, "通义千问大模型，润色稳定响应快"),
            1 => ("方舟大模型", false, "豆包大模型，支持润色与联网搜索"),
            _ => ("长文润色", false, "月之暗面大模型，表达自然支持联网"),
        }
    }
}

/// 根据混合方案方向返回当前所需的密钥信息 `(owner, field, label, placeholder, url_key)`。
fn hybrid_key_spec(
    spec: CloudBundleSpec,
    online_asr: bool,
) -> (&'static str, &'static str, &'static str, &'static str, &'static str) {
    if !online_asr
        && let Some((owner2, field2, lbl2, ph2)) = spec.key2
    {
        return (owner2, field2, lbl2, ph2, owner2);
    }
    (
        spec.key1_owner,
        spec.key1_field,
        spec.key1_label,
        spec.key1_placeholder,
        spec.provider_id,
    )
}

fn resolve_bundle_provider_id(p: &crate::application::Preferences, provider_id: &str) -> String {
    if provider_id == "llm-kimi"
        && let Some(existing) = p.custom_providers.iter().find(|c| c.kind == "llm:kimi")
    {
        return existing.id.clone();
    }
    provider_id.to_owned()
}

fn default_recommended_llm(
    p: &crate::application::Preferences,
    provider_id: &str,
) -> Option<(String, String)> {
    let adapter = p
        .custom_providers
        .iter()
        .find(|c| c.id == provider_id)
        .map(|c| c.adapter())
        .or_else(|| services::provider_adapter(provider_id))?;
    let list = provider::recommended_llm_models(adapter);
    let rec = list
        .iter()
        .find(|m| m.shown_by_default != Some(false))
        .or_else(|| list.first())?;
    Some((rec.id.clone(), rec.label.clone()))
}

/// 通过共享模型目录与 `sync_provider_services()` 生成并定位官方大模型服务，确保 endpoint 与凭据账户严格一致且重启不丢失。
fn ensure_provider_llm_service(
    p: &mut crate::application::Preferences,
    provider_id: &str,
) -> Result<String, String> {
    ensure_provider_llm_service_model(p, provider_id, None)
}

fn ensure_provider_llm_service_model(
    p: &mut crate::application::Preferences,
    provider_id: &str,
    preferred_model: Option<&str>,
) -> Result<String, String> {
    let target_model = preferred_model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .or_else(|| default_recommended_llm(p, provider_id).map(|(id, _)| id));
    if let Some(model_id) = target_model {
        let vis_key = crate::application::Preferences::llm_visibility_key(provider_id, &model_id);
        p.asr_visibility.insert(vis_key, true);
        p.sync_provider_services();
        let expected_id = format!("provider:{provider_id}:{model_id}");
        if p.services.iter().any(|svc| svc.id == expected_id) {
            return Ok(expected_id);
        }
    } else {
        p.sync_provider_services();
    }
    p.services
        .iter()
        .find(|svc| svc.provider_id.as_deref() == Some(provider_id))
        .map(|svc| svc.id.clone())
        .ok_or_else(|| "未能生成该服务商的可用大模型路由，请检查 API Key 是否已保存".to_owned())
}

fn sanitize_local_polish_template(p: &mut crate::application::Preferences) {
    if !crate::polish::local(p.polish_templates.current()) {
        let fallback = p
            .polish_templates
            .items
            .iter()
            .position(crate::polish::local)
            .unwrap_or(0);
        p.polish_templates.active = fallback;
    }
}

impl Guide {
    fn prepare(self) -> View {
        let s = self.s;
        let t = theme();
        view()
            .child(title(
                if cfg!(target_os = "macos") {
                    "权限与目录准备"
                } else {
                    "收音与目录准备"
                },
                if cfg!(target_os = "macos") {
                    "先确认麦克风收音、数据存放位置与系统权限，后续可随时在设置中调整"
                } else {
                    "先确认麦克风正常收音，并选择模型权重与听写记录的存放位置"
                },
            ))
            .child(
                columns(s)
                    .items_stretch()
                    .child(
                        cell(s).child(
                            card()
                                .flex_1()
                                .gap(px(12.))
                                .justify_between()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            line("麦克风", 14., t.fg)
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .child(dynamic(move || {
                                            if self.mic_denied.get() {
                                                badge(
                                                    "未授权",
                                                    blend(t.bg, t.err, 14),
                                                    t.err,
                                                )
                                            } else if self.mic_heard.get()
                                                && self.mic_error.with(Option::is_none)
                                            {
                                                badge(
                                                    "已就绪",
                                                    blend(t.bg, t.success, 14),
                                                    t.success,
                                                )
                                            } else {
                                                badge("等待收音", t.line, t.subtle)
                                            }
                                        })),
                                )
                                .child(dropdown(s, Picker::Microphone))
                                .child(dynamic(move || {
                                    if self.mic_denied.get() {
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                line("麦克风权限已被拒绝", 12., t.err)
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .truncate(),
                                            )
                                            .child(link_button(
                                                "打开系统设置",
                                                move || {
                                                    mac_perm::spawn_grant_permission(
                                                        self.s,
                                                        mac_perm::MacPermKind::Microphone,
                                                    )
                                                },
                                            ))
                                    } else if let Some(err) = self.mic_error.get() {
                                        view().child(
                                            line(format!("无法使用麦克风：{err}"), 12., t.err)
                                                .truncate(),
                                        )
                                    } else {
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(10.))
                                            .child(crate::cues::guide_wave_meter(
                                                s,
                                                move || self.step.get() == 1,
                                                self.mic_heard,
                                                self.mic_error,
                                            ))
                                            .child(dynamic(move || {
                                                if self.mic_heard.get() {
                                                    line("收音正常", 12., t.success)
                                                        .font_weight(FontWeight::MEDIUM)
                                                } else {
                                                    line("对着麦克风说句话", 12., t.muted)
                                                }
                                            }))
                                    }
                                })),
                        ),
                    )
                    .child(
                        cell(s).child(
                            card()
                                .flex_1()
                                .gap(px(12.))
                                .justify_between()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            line("数据存放位置", 14., t.fg)
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .child(dynamic(move || {
                                            let st = self.data_root.get();
                                            if st.restart_required {
                                                badge(
                                                    "待重启",
                                                    blend(t.bg, t.warn, 16),
                                                    t.warn,
                                                )
                                            } else if st.is_custom {
                                                badge("自定义目录", t.soft, t.accent)
                                            } else {
                                                badge("默认目录", t.line, t.subtle)
                                            }
                                        })),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .h(px(30.))
                                                .flex_row()
                                                .items_center()
                                                .gap(px(6.))
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(rgb(t.line))
                                                .bg(t.canvas_bg())
                                                .px(px(9.))
                                                .child(glyph(FOLDER_ICON, t.subtle, 14.))
                                                .child(dynamic(move || {
                                                    let path = self.data_root.with(|st| {
                                                        st.configured_root
                                                            .to_string_lossy()
                                                            .into_owned()
                                                    });
                                                    text(path)
                                                        .font_family(MONO_FONT)
                                                        .text_size(px(11.5))
                                                        .text_color(rgb(t.muted))
                                                        .flex_1()
                                                        .min_w(px(0.))
                                                        .truncate()
                                                })),
                                        )
                                        .child(dynamic(move || {
                                            if self.data_root.with(|st| st.restart_required) {
                                                button("立即重启", true, move || s.relaunch())
                                                    .h(px(30.))
                                            } else {
                                                secondary("更改", move || {
                                                    self.data_dir_open.set(true);
                                                })
                                            }
                                        })),
                                )
                                .child(dynamic(move || {
                                    if let Some(notice) =
                                        self.data_root.with(|st| st.fallback_notice.clone())
                                    {
                                        line(notice, 12., t.warn)
                                    } else if self.data_root.with(|st| st.restart_required) {
                                        line("新目录将在重启说吧!后生效", 12., t.warn)
                                    } else {
                                        line("存放模型权重与听写记录", 12., t.subtle)
                                    }
                                })),
                        ),
                    ),
            )
            .when(cfg!(target_os = "macos"), |v| {
                v.child(
                    view()
                        .mt(px(16.))
                        .gap(px(10.))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .px(px(2.))
                                .child(
                                    line("macOS 系统权限", 13., t.fg)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(line("授权后回到窗口将自动刷新", 12., t.subtle)),
                        )
                        .child(dynamic(move || {
                            let granted = self.mac_ax_ok.get();
                            let busy = self.mac_perm_busy.get();
                            card()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(16.))
                                .when(!granted, |c| {
                                    c.border_color(rgb(blend(t.bg, t.accent, 40)))
                                })
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .flex_row()
                                        .items_start()
                                        .gap(px(10.))
                                        .child(
                                            view().mt(px(2.)).child(glyph(
                                                if granted {
                                                    CHECK_CIRCLE_ICON
                                                } else {
                                                    SHIELD_ALERT_ICON
                                                },
                                                if granted { t.success } else { t.accent },
                                                16.,
                                            )),
                                        )
                                        .child(
                                            view()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .gap(px(4.))
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(8.))
                                                        .child(
                                                            line("辅助功能", 14., t.fg)
                                                                .font_weight(FontWeight::SEMIBOLD),
                                                        )
                                                        .child(badge("必选", t.soft, t.accent)),
                                                )
                                                .child(
                                                    line(
                                                        "用于将语音识别的文字自动输入当前光标处；未授权时无法自动上屏，只能手动粘贴。",
                                                        12.,
                                                        t.muted,
                                                    )
                                                    .line_height(nsh_core::LineHeight::Multiple(1.55)),
                                                ),
                                        ),
                                )
                                .child(if granted {
                                    view().child(
                                        line("✓ 已授权", 12., t.success)
                                            .font_weight(FontWeight::MEDIUM),
                                    )
                                } else {
                                    button(
                                        if busy { "请求中…" } else { "授予权限" },
                                        true,
                                        move || {
                                            if self.mac_perm_busy.get_untracked() {
                                                return;
                                            }
                                            self.mac_perm_busy.set(true);
                                            self.step_error.set(String::new());
                                            self.s.spawn_app(async move {
                                                match mac_perm::grant_permission(
                                                    mac_perm::MacPermKind::Accessibility,
                                                )
                                                .await
                                                {
                                                    Ok(ok) => {
                                                        let _ = self.mac_ax_ok.try_set(ok);
                                                    }
                                                    Err(err) => {
                                                        let _ = self.step_error.try_set(err);
                                                    }
                                                }
                                                let _ = self.mac_perm_busy.try_set(false);
                                            });
                                        },
                                    )
                                    .disabled(move || self.mac_perm_busy.get())
                                    .h(px(30.))
                                })
                        })),
                )
            })
            .child(when(
                move || !self.step_error.with(String::is_empty),
                move || {
                    view()
                        .pt(px(8.))
                        .items_center()
                        .child(line(self.step_error.get(), 12., theme().err))
                },
            ))
    }

    fn mode(self) -> View {
        let s = self.s;
        let t = theme();
        let rec = engine::residency::recommend();
        let local_recommended = rec.picks[0].is_some()
            && rec
                .insufficient(crate::packs::Pack::Text(Polish::Balanced))
                .is_none();
        let cards = [
            (
                GuideMode::Local,
                "离线模式",
                "独家本地模型，电脑直跑",
                "LOCAL",
                local_recommended,
                ["独家本地润色，免费不限时长", "隐私留在本机，断网也能用"],
                ["首次使用需下载模型文件", "AI 润色建议独显或 Apple 芯片"],
            ),
            (
                GuideMode::Cloud,
                "在线服务",
                "接入第三方云端 API",
                "CLOUD",
                !local_recommended,
                ["云端识别与大模型，语种更全", "不挑电脑配置，免下载模型"],
                ["需填入第三方服务商 API Key", "API 费用由服务商收取，与本软件无关"],
            ),
            (
                GuideMode::Hybrid,
                "自由组合",
                "本地与云端按需混搭",
                "HYBRID",
                false,
                ["识别与润色分开选，自由搭配", "推荐在线识别配独家本地润色"],
                ["首次使用需下载对应本地模型", "API 费用由服务商收取，与本软件无关"],
            ),
        ];
        view()
            .child(title("选择使用方式", "后续可在设置中进行更细致的调整"))
            .child(columns(s).role(AccessibilityRole::Radiogroup).children(cards.into_iter().map(
                move |(kind, name, sub, code, rec, pros, notes)| {
                    choice(
                        s,
                        name,
                        rec.then_some(("推荐", true)),
                        move || self.mode.get() == kind,
                        move || {
                            self.step_error.set(String::new());
                            self.mode.set(kind);
                        },
                    )
                    .justify_between()
                    .child(
                        view()
                            .gap(px(10.))
                            .child(line(sub, 12., t.muted))
                            .child(
                                text(code)
                                    .font_family(MONO_FONT)
                                    .text_size(px(10.5))
                                    .text_color(rgb(t.faint)),
                            )
                            .children(pros.into_iter().map(move |label| {
                                view()
                                    .flex_row()
                                    .items_start()
                                    .gap(px(6.))
                                    .child(glyph(CHECK, t.success, 14.))
                                    .child(line(label, 12.5, t.fg))
                            })),
                    )
                    .child(
                        view()
                            .mt(px(8.))
                            .pt(px(12.))
                            .border_t_1()
                            .border_color(rgb(t.line))
                            .gap(px(4.))
                            .children(
                                notes
                                    .into_iter()
                                    .map(move |note| line(format!("· {note}"), 11.5, t.subtle)),
                            ),
                    )
                },
            )))
    }

    fn required_for(
        mode: GuideMode,
        hybrid_online_asr: bool,
        full: bool,
        asr_tier_17b: bool,
        polish: Polish,
    ) -> Vec<Pack> {
        match mode {
            GuideMode::Cloud => Vec::new(),
            GuideMode::Hybrid => {
                if hybrid_online_asr {
                    vec![Pack::Text(polish)]
                } else {
                    vec![Pack::Speech(SpeechModel::FunAsr), Pack::Punctuation]
                }
            }
            GuideMode::Local => {
                if full {
                    let speech = if asr_tier_17b {
                        SpeechModel::Qwen17
                    } else {
                        SpeechModel::Qwen06
                    };
                    vec![Pack::Speech(speech), Pack::Text(polish)]
                } else {
                    vec![Pack::Speech(SpeechModel::FunAsr), Pack::Punctuation]
                }
            }
        }
    }

    fn required(self) -> Vec<Pack> {
        Self::required_for(
            self.mode.get(),
            self.hybrid_online_asr.get(),
            self.full.get(),
            self.asr_tier_17b.get(),
            self.polish.get(),
        )
    }

    fn required_untracked(self) -> Vec<Pack> {
        Self::required_for(
            self.mode.get_untracked(),
            self.hybrid_online_asr.get_untracked(),
            self.full.get_untracked(),
            self.asr_tier_17b.get_untracked(),
            self.polish.get_untracked(),
        )
    }

    fn ready(self) -> bool {
        let req = self.required();
        required_packs_ready(&req, self.s.installed.get())
    }

    fn pack_download_section(
        self,
        heading_idle: &'static str,
        heading_done: &'static str,
    ) -> View {
        let s = self.s;
        let t = theme();
        let restart_locked = computed(move || self.data_root.with(|st| st.restart_required));
        view()
            .border_t_1()
            .border_color(rgb(t.line))
            .mt(px(10.))
            .pt(px(12.))
            .gap(px(10.))
            .child(when(
                move || restart_locked.get(),
                move || {
                    view()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(t.warn))
                        .bg(rgb(blend(t.surface, t.warn, 10)))
                        .px(px(12.))
                        .py(px(8.))
                        .child(line(
                            if crate::identity::IS_BETA {
                                "数据目录已变更，需重启测试版生效。为避免模型落入旧目录，请先完成引导并在重启后再下载。"
                            } else {
                                "数据目录已变更，需重启应用生效。为避免模型落入旧目录，请先完成引导并在重启后再下载。"
                            },
                            12.,
                            t.warn,
                        ))
                },
            ))
            .child(dynamic(move || {
                let models = s.installed.get();
                let req = self.required();
                let needed = req
                    .iter()
                    .copied()
                    .filter(|p| p.status(models) != Model::Current)
                    .collect::<Vec<_>>();
                let all_ready = needed.is_empty();
                let _ = s.downloads.partial_rev.get();
                let active_list = s.downloads.active.get();
                let queued_list = s.downloads.queued.get();
                let downloading = req.iter().any(|p| {
                    active_list.iter().any(|a| a.pack == *p) || queued_list.contains(p)
                });
                let stopping = active_list.iter().any(|a| {
                    req.contains(&a.pack) && a.command != crate::packs::Command::Run
                });
                let has_partial = !downloading
                    && s.prefs
                        .with(|p| needed.iter().any(|pack| pack.partial_bytes(p) > 0));
                let locked = restart_locked.get();
                let has_err = s
                    .downloads
                    .errors
                    .with(|e| req.iter().any(|p| e.contains_key(p)));
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        line(
                            if all_ready {
                                heading_done
                            } else if downloading {
                                "正在下载模型"
                            } else if has_partial {
                                "下载已暂停"
                            } else {
                                heading_idle
                            },
                            13.,
                            t.fg,
                        )
                        .font_weight(FontWeight::MEDIUM),
                    )
                    .child(if all_ready {
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .child(glyph(CHECK, t.success, 14.))
                            .child(line("已就绪", 12., t.success).font_weight(FontWeight::MEDIUM))
                    } else if downloading {
                        let req_pause = req.clone();
                        let req_cancel = req.clone();
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                line("下载中", 12., t.accent)
                                    .font_weight(FontWeight::MEDIUM)
                                    .mr(px(4.)),
                            )
                            .child(
                                tool("暂停下载模型", PAUSE_ICON, move || {
                                    for &pack in &req_pause {
                                        s.downloads.pause_pack(pack);
                                    }
                                })
                                .disabled(move || stopping)
                                .tooltip(tip("暂停下载（保留已下载进度）"))
                                .w(px(26.))
                                .h(px(26.)),
                            )
                            .child(
                                crate::widgets::danger_icon_button(
                                    "取消下载模型",
                                    CLOSE,
                                    16.,
                                    move || {
                                        for &pack in &req_cancel {
                                            s.downloads.cancel_pack(pack);
                                        }
                                    },
                                )
                                .disabled(move || stopping)
                                .tooltip(tip("取消下载并清理未完成文件"))
                                .w(px(26.))
                                .h(px(26.)),
                            )
                    } else {
                        button(
                            if locked {
                                "重启后下载"
                            } else if has_err {
                                "重新下载"
                            } else if has_partial {
                                "继续下载"
                            } else {
                                "开始下载"
                            },
                            true,
                            move || s.downloads.download(&needed),
                        )
                        .h(px(28.))
                        .disabled(move || locked)
                    })
            }))
            .child(dynamic(move || {
                let _ = s.downloads.partial_rev.get();
                let models = s.installed.get();
                let active_list = s.downloads.active.get();
                let queued_list = s.downloads.queued.get();
                let packs = self.required();
                let mut rows = view().gap(px(8.));
                for chunk in packs.chunks(2) {
                    let mut row_view = columns(s).gap(px(10.));
                    for &pack in chunk {
                        let manifest = pack.manifest();
                        let total_bytes: u64 =
                            manifest.data.files.iter().map(|f| f.size_bytes).sum();
                        let ready = pack.status(models) == Model::Current;
                        let active = active_list.iter().find(|p| p.pack == pack);
                        let is_queued = queued_list.contains(&pack);
                        let partial = if ready || active.is_some() {
                            0
                        } else {
                            s.prefs.with_untracked(|p| pack.partial_bytes(p))
                        };
                        let pct: u64 = if ready {
                            100
                        } else if let Some(p) = active {
                            if total_bytes > 0 {
                                ((p.bytes as f64 / total_bytes as f64) * 100.0)
                                    .round()
                                    .clamp(0.0, 99.0) as u64
                            } else {
                                0
                            }
                        } else if partial > 0 && total_bytes > 0 {
                            ((partial as f64 / total_bytes as f64) * 100.0)
                                .round()
                                .clamp(1.0, 99.0) as u64
                        } else {
                            0
                        };
                        let status_text = if ready {
                            "已完成".to_owned()
                        } else if active.is_some() {
                            format!("{pct}%")
                        } else if is_queued {
                            "排队中".to_owned()
                        } else if partial > 0 {
                            format!("已暂停 {pct}%")
                        } else {
                            format_pack_bytes(total_bytes)
                        };
                        row_view = row_view.child(
                            cell(s)
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(t.line))
                                .bg(t.surface_bg())
                                .px(px(12.))
                                .py(px(10.))
                                .gap(px(6.))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            line(manifest.name.clone(), 12., t.fg)
                                                .flex_1()
                                                .min_w(px(0.))
                                                .truncate(),
                                        )
                                        .child(
                                            text(crate::i18n::t(&status_text).into_owned())
                                                .font_family(MONO_FONT)
                                                .text_size(px(11.5))
                                                .text_color(rgb(if ready {
                                                    t.success
                                                } else {
                                                    t.muted
                                                })),
                                        ),
                                )
                                .child(
                                    view()
                                        .h(px(4.))
                                        .w_full()
                                        .rounded_full()
                                        .overflow_hidden()
                                        .bg(rgb(t.line))
                                        .child(
                                            view()
                                                .h_full()
                                                .w(relative((pct as f32) / 100.0))
                                                .rounded_full()
                                                .bg(rgb(if ready {
                                                    t.success
                                                } else {
                                                    t.accent
                                                })),
                                        ),
                                ),
                        );
                    }
                    rows = rows.child(row_view);
                }
                rows
            }))
            .child(when(
                move || !self.ready(),
                move || {
                    line(
                        "已有离线安装包？可直接将 .sayit 文件拖入窗口导入",
                        12.,
                        t.faint,
                    )
                },
            ))
            .child(dynamic(move || {
                let req = self.required();
                if let Some(err) = s.downloads.errors.with(|e| {
                    req.iter().find_map(|p| e.get(p).cloned())
                }) {
                    view().child(line(err, 12., t.err))
                } else {
                    view()
                }
            }))
    }

    fn local_plan(self) -> View {
        let s = self.s;
        let t = theme();
        let rec = engine::residency::recommend();
        let gpu_fits = rec.picks[0].is_some()
            && rec
                .insufficient(crate::packs::Pack::Text(Polish::Balanced))
                .is_none();
        let full_disabled = rec
            .insufficient(crate::packs::Pack::Text(Polish::Balanced))
            .is_some();
        let full_badge = if gpu_fits {
            ("推荐", true)
        } else if full_disabled {
            (
                if rec.unified_memory {
                    "内存余量不足"
                } else {
                    "需要独立显卡"
                },
                false,
            )
        } else {
            ("高配推荐", false)
        };
        let lite_badge = if full_disabled {
            ("适合你的电脑", true)
        } else {
            ("极省资源", true)
        };
        view()
            .child(
                view()
                    .items_center()
                    .gap(px(6.))
                    .mb(px(18.))
                    .child(line("选择离线方案", 22., t.fg).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .child(line("将自动下载到", 13., t.muted))
                            .child(dynamic(move || {
                                let path = self
                                    .data_root
                                    .with(|st| st.configured_root.to_string_lossy().into_owned());
                                view()
                                    .rounded(px(4.))
                                    .bg(t.hover_bg())
                                    .px(px(6.))
                                    .py(px(2.))
                                    .max_w(px(320.))
                                    .child(
                                        text(path)
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.5))
                                            .text_color(rgb(t.fg))
                                            .truncate(),
                                    )
                            }))
                            .child(
                                action("更改数据目录", move || self.data_dir_open.set(true))
                                    .px(px(4.))
                                    .h(px(22.))
                                    .disabled(move || {
                                        s.downloads.any_active()
                                            || self.data_root.with(|st| st.restart_required)
                                    })
                                    .child(line("更改", 12., t.accent)),
                            ),
                    ),
            )
            .when(full_disabled, |v| {
                v.child(
                    view()
                        .mb(px(14.))
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(10.))
                        .rounded(px(6.))
                        .bg(rgb(blend(t.surface, t.warn, 12)))
                        .px(px(14.))
                        .py(px(10.))
                        .child(
                            line(local_polish_vram_hint(rec), 12., t.warn)
                                .flex_1()
                                .min_w(px(0.)),
                        )
                        .child(link_button("改选在线", move || {
                            self.mode.set(GuideMode::Cloud);
                            self.step_error.set(String::new());
                        })),
                )
            })
            .child(
                columns(s)
                    .role(AccessibilityRole::Radiogroup)
                    .child(
                        cell(s)
                            .p(px(18.))
                            .gap(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(move || {
                                rgb(if !self.full.get() { t.accent } else { t.line })
                            })
                            .bg(move || {
                                if !self.full.get() {
                                    rgb(blend(t.surface, t.accent, 4))
                                } else {
                                    t.surface_bg()
                                }
                            })
                            .transition_colors()
                            .duration(duration(160.))
                            .hover(move |v| v.border_color(rgb(t.accent)))
                            .role(AccessibilityRole::Radio)
                            .accessibility_state(move || AccessibilityState {
                                checked: Some(if !self.full.get() {
                                    Checked::True
                                } else {
                                    Checked::False
                                }),
                                ..Default::default()
                            })
                            .focusable(true)
                            .focus_visible(move |v| {
                                v.outline(px(1.5))
                                    .outline_color(rgb(t.accent))
                                    .outline_offset(px(2.))
                            })
                            .label(crate::i18n::t("轻量极速").into_owned())
                            .cursor_pointer()
                            .on_press(move || self.full.set(false))
                            .justify_between()
                            .child(
                                view()
                                    .gap(px(10.))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        line("轻量极速", 15., t.fg)
                                                            .font_weight(FontWeight::SEMIBOLD),
                                                    )
                                                    .child(dynamic(move || {
                                                        let active = !self.full.get();
                                                        badge(
                                                            lite_badge.0,
                                                            if active { t.soft } else { t.line },
                                                            if active { t.accent } else { t.muted },
                                                        )
                                                    })),
                                            )
                                            .child(
                                                text(crate::i18n::t("约 650 MB").into_owned())
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(12.))
                                                    .text_color(rgb(t.muted)),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .gap(px(5.))
                                            .child(line("· 纯 CPU 流畅运行，不挑电脑", 12.5, t.muted))
                                            .child(line(
                                                "· Fun-ASR-Nano + 中英自动标点 + 本地去语气词",
                                                12.5,
                                                t.muted,
                                            )),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .h(px(36.))
                                    .pt(px(10.))
                                    .border_t_1()
                                    .border_color(rgb(t.line))
                                    .child(line("运行方式", 12., t.muted))
                                    .child(line("纯 CPU 本地运行", 12., t.fg)),
                            ),
                    )
                    .child(
                        cell(s)
                            .p(px(18.))
                            .gap(px(10.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(move || {
                                rgb(if !full_disabled && self.full.get() {
                                    t.accent
                                } else {
                                    t.line
                                })
                            })
                            .bg(move || {
                                if !full_disabled && self.full.get() {
                                    rgb(blend(t.surface, t.accent, 4))
                                } else {
                                    t.surface_bg()
                                }
                            })
                            .transition_colors()
                            .duration(duration(160.))
                            .when(!full_disabled, |v| {
                                v.hover(move |hv| hv.border_color(rgb(t.accent)))
                                    .cursor_pointer()
                            })
                            .role(AccessibilityRole::Radio)
                            .accessibility_state(move || AccessibilityState {
                                checked: Some(if !full_disabled && self.full.get() {
                                    Checked::True
                                } else {
                                    Checked::False
                                }),
                                ..Default::default()
                            })
                            .focusable(!full_disabled)
                            .focus_visible(move |v| {
                                v.outline(px(1.5))
                                    .outline_color(rgb(t.accent))
                                    .outline_offset(px(2.))
                            })
                            .label(crate::i18n::t("全能本地").into_owned())
                            .on_press(move || {
                                if !full_disabled {
                                    self.full.set(true);
                                }
                            })
                            .when(full_disabled, |v| v.opacity(0.5))
                            .justify_between()
                            .child(
                                view()
                                    .gap(px(10.))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.))
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        line("全能本地", 15., t.fg)
                                                            .font_weight(FontWeight::SEMIBOLD),
                                                    )
                                                    .child(dynamic(move || {
                                                        let active = !full_disabled && self.full.get();
                                                        badge(
                                                            full_badge.0,
                                                            if active { t.soft } else { t.line },
                                                            if active { t.accent } else { t.muted },
                                                        )
                                                    })),
                                            )
                                            .child(
                                                text(move || {
                                                    crate::i18n::t(if self.asr_tier_17b.get() {
                                                        "约 4.0 GB"
                                                    } else {
                                                        "约 3.2 GB"
                                                    })
                                                    .into_owned()
                                                })
                                                .font_family(MONO_FONT)
                                                .text_size(px(12.))
                                                .text_color(rgb(t.muted)),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .gap(px(5.))
                                            .child(line(
                                                "· 独家微调 SayIt-Polish 润色，去口误、补标点、不抢答",
                                                12.5,
                                                t.muted,
                                            ))
                                            .child(line(
                                                "· 搭配 Qwen3-ASR 本地听写，断网也能高准识别与分段",
                                                12.5,
                                                t.muted,
                                            )),
                                    ),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .h(px(36.))
                                    .pt(px(10.))
                                    .border_t_1()
                                    .border_color(rgb(t.line))
                                    .child(line("听写底座", 12., t.muted))
                                    .child(if full_disabled {
                                        line(
                                            if rec.unified_memory {
                                                "需 ≥ 6 GB 统一内存"
                                            } else {
                                                "需 ≥ 6 GB 显存"
                                            },
                                            12.,
                                            t.faint,
                                        )
                                        .into_element()
                                    } else {
                                        segments(
                                            &["0.6B 轻快", "1.7B 高准"],
                                            move || usize::from(self.asr_tier_17b.get()),
                                            move |i| {
                                                self.full.set(true);
                                                self.asr_tier_17b.set(i == 1);
                                            },
                                        )
                                        .w(px(152.))
                                        .into_element()
                                    }),
                            ),
                    ),
            )
            .child(self.pack_download_section("一键下载并自动配置", "所需模型已就绪"))
            .child(
                view()
                    .mt(px(8.))
                    .items_center()
                    .child(
                        line(
                            if rec.unified_memory {
                                "本地模型默认采用智能按需：统一内存充裕时自动待命以秒出字，其他软件需要内存时自动释放。"
                            } else {
                                "本地模型默认采用智能按需：显存与内存充裕时自动待命以秒出字，玩游戏或其他软件需要资源时自动释放。"
                            },
                            12.,
                            t.subtle,
                        )
                        .text_center(),
                    ),
            )
    }

    fn cloud_plan(self) -> View {
        let s = self.s;
        let t = theme();
        view()
            .gap(px(14.))
            .child(title(
                "选择在线服务商",
                "优先推荐同时提供「语音识别 + 大模型润色」的一站式平台。",
            ))
            .child(
                view()
                    .role(AccessibilityRole::Radiogroup)
                    .gap(px(10.))
                    .children([0usize, 2].into_iter().map(move |row_start| {
                        columns(s).children((row_start..row_start + 2).map(move |idx| {
                            let spec = CLOUD_BUNDLES[idx];
                            let selected = computed(move || self.cloud_idx.get() == idx);
                            let configured = computed(move || {
                                s.prefs.with(|p| {
                                    p.asr_keys.contains(spec.key1_owner)
                                        && spec
                                            .key2
                                            .is_none_or(|(o2, ..)| p.asr_keys.contains(o2))
                                })
                            });
                            cell(s)
                                .p(px(14.))
                                .gap(px(6.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(move || {
                                    rgb(if selected.get() { t.accent } else { t.line })
                                })
                                .bg(move || {
                                    if selected.get() {
                                        rgb(blend(t.surface, t.accent, 4))
                                    } else {
                                        t.surface_bg()
                                    }
                                })
                                .cursor_pointer()
                                .role(AccessibilityRole::Radio)
                                .accessibility_state(move || AccessibilityState {
                                    checked: Some(if selected.get() {
                                        Checked::True
                                    } else {
                                        Checked::False
                                    }),
                                    ..Default::default()
                                })
                                .focusable(true)
                                .focus_visible(move |v| {
                                    v.outline(px(1.5))
                                        .outline_color(rgb(t.accent))
                                        .outline_offset(px(2.))
                                })
                                .label(crate::i18n::t(spec.name).into_owned())
                                .on_press(move || {
                                    self.cloud_idx.set(idx);
                                    self.step_error.set(String::new());
                                })
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(provider::brand(spec.brand_id, 18.))
                                                .child(
                                                    line(spec.name, 14., t.fg)
                                                        .font_weight(FontWeight::SEMIBOLD),
                                                ),
                                        )
                                        .child(dynamic(move || {
                                            if configured.get() {
                                                badge(
                                                    "已配置",
                                                    blend(t.bg, t.success, 14),
                                                    t.success,
                                                )
                                            } else {
                                                badge(
                                                    spec.tag,
                                                    if spec.accent { t.soft } else { t.line },
                                                    if spec.accent { t.accent } else { t.muted },
                                                )
                                            }
                                        })),
                                )
                                .child(line(spec.desc, 12., t.muted))
                        }))
                    })),
            )
            .child(dynamic(move || {
                let spec = CLOUD_BUNDLES[self.cloud_idx.get()];
                let key1_ready = s.prefs.with(|p| p.asr_keys.contains(spec.key1_owner));
                let key_url = provider::key_url_for(spec.provider_id);
                let card_title = format!("填入 {} 密钥", spec.name);
                let ph1 = if key1_ready {
                    STORED_SECRET_MASK.to_owned()
                } else {
                    format_key_placeholder(spec.key1_label, spec.key1_placeholder)
                };
                card()
                    .gap(px(10.))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(provider::brand(spec.brand_id, 15.))
                                    .child(
                                        line(card_title, 12.5, t.fg)
                                            .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .when(spec.key2.is_none(), |v| {
                                v.when_some(key_url, |vv, url| {
                                    vv.child(api_key_link(
                                        self.s,
                                        "获取 API Key",
                                        url,
                                        22.,
                                        self.step_error,
                                    ))
                                })
                            }),
                    )
                    .child(if let Some((owner2, _, lbl2, ph2_raw)) = spec.key2 {
                        let key2_ready = s.prefs.with(|p| p.asr_keys.contains(owner2));
                        let key2_url = provider::key_url_for(owner2);
                        let ph2 = if key2_ready {
                            STORED_SECRET_MASK.to_owned()
                        } else {
                            format_key_placeholder(lbl2, ph2_raw)
                        };
                        columns(s)
                            .gap(px(12.))
                            .child(
                                cell(s)
                                    .gap(px(6.))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                line(spec.key1_label, 12., t.subtle)
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .when_some(key_url, |vv, url| {
                                                vv.child(api_key_link(
                                                    self.s,
                                                    "获取 Key",
                                                    url,
                                                    20.,
                                                    self.step_error,
                                                ))
                                            }),
                                    )
                                    .child(secret_editor(
                                        spec.key1_label,
                                        &ph1,
                                        32.,
                                        spec.key1_owner.to_owned(),
                                        self.key_drafts,
                                        self.step_error,
                                    )),
                            )
                            .child(
                                cell(s)
                                    .gap(px(6.))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                line(lbl2, 12., t.subtle)
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .when_some(key2_url, |vv, url| {
                                                vv.child(api_key_link(
                                                    self.s,
                                                    "获取 Key",
                                                    url,
                                                    20.,
                                                    self.step_error,
                                                ))
                                            }),
                                    )
                                    .child(secret_editor(
                                        lbl2,
                                        &ph2,
                                        32.,
                                        owner2.to_owned(),
                                        self.key_drafts,
                                        self.step_error,
                                    )),
                            )
                    } else {
                        secret_editor(
                            spec.key1_label,
                            &ph1,
                            32.,
                            spec.key1_owner.to_owned(),
                            self.key_drafts,
                            self.step_error,
                        )
                    })
            }))
    }

    fn hybrid_plan(self) -> View {
        let s = self.s;
        let t = theme();
        let rec = engine::residency::recommend();
        let local_polish_blocked = rec
            .insufficient(crate::packs::Pack::Text(Polish::Balanced))
            .is_some();
        view()
            .gap(px(12.))
            .child(title(
                "配置自由组合",
                "推荐在线识别配本地润色，也可自由改为本地识别配在线润色。",
            ))
            .child(view().items_center().child({
                let blocked_hint = local_polish_blocked.then(|| local_polish_vram_hint(rec));
                fitted_segments_with(
                    &["在线识别 + 本地润色", "本地识别 + 在线润色"],
                    move || usize::from(!self.hybrid_online_asr.get()),
                    move |idx| {
                        self.hybrid_online_asr.set(idx == 0);
                        self.hybrid_idx.set(0);
                        self.step_error.set(String::new());
                    },
                    move |idx| idx == 0 && local_polish_blocked,
                    move |idx| if idx == 0 { blocked_hint.clone() } else { None },
                )
            }))
            .child(dynamic(move || {
                let online_asr = self.hybrid_online_asr.get();
                let indices = hybrid_options(online_asr);
                let sel = self.hybrid_idx.get().min(indices.len() - 1);
                let active_spec = CLOUD_BUNDLES[indices[sel]];
                let (h_owner, _, h_label, h_placeholder, h_url_key) =
                    hybrid_key_spec(active_spec, online_asr);
                let key_ready = s.prefs.with(|p| {
                    let eff = resolve_bundle_provider_id(p, h_owner);
                    p.asr_keys.contains(&eff)
                });
                let key_url = provider::key_url_for(h_url_key);

                let mut grid = view().role(AccessibilityRole::Radiogroup).gap(px(10.));
                for (row_idx, chunk) in indices.chunks(2).enumerate() {
                    let mut row_view = columns(s).gap(px(10.));
                    for (offset, &spec_idx) in chunk.iter().enumerate() {
                        let pos = row_idx * 2 + offset;
                        let spec = CLOUD_BUNDLES[spec_idx];
                        let (card_owner, ..) = hybrid_key_spec(spec, online_asr);
                        let active = pos == sel;
                        let configured = s.prefs.with(|p| {
                            let eff = resolve_bundle_provider_id(p, card_owner);
                            p.asr_keys.contains(&eff)
                        });
                        let (h_tag, h_accent, h_desc) = hybrid_card_meta(spec_idx, online_asr);
                        row_view = row_view.child(
                            cell(s)
                                .px(px(14.))
                                .py(px(10.))
                                .gap(px(4.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(rgb(if active { t.accent } else { t.line }))
                                .bg(if active {
                                    rgb(blend(t.surface, t.accent, 4))
                                } else {
                                    t.surface_bg()
                                })
                                .cursor_pointer()
                                .role(AccessibilityRole::Radio)
                                .accessibility_state(AccessibilityState {
                                    checked: Some(if active {
                                        Checked::True
                                    } else {
                                        Checked::False
                                    }),
                                    ..Default::default()
                                })
                                .focusable(true)
                                .focus_visible(move |v| {
                                    v.outline(px(1.5))
                                        .outline_color(rgb(t.accent))
                                        .outline_offset(px(2.))
                                })
                                .label(crate::i18n::t(spec.name).into_owned())
                                .on_press(move || {
                                    self.hybrid_idx.set(pos);
                                    self.step_error.set(String::new());
                                })
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.))
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(provider::brand(spec.brand_id, 17.))
                                                .child(
                                                    line(spec.name, 14., t.fg)
                                                        .font_weight(FontWeight::SEMIBOLD),
                                                ),
                                        )
                                        .child(if configured {
                                            badge(
                                                "已配置",
                                                blend(t.bg, t.success, 14),
                                                t.success,
                                            )
                                        } else {
                                            badge(
                                                h_tag,
                                                if h_accent { t.soft } else { t.line },
                                                if h_accent { t.accent } else { t.muted },
                                            )
                                        }),
                                )
                                .child(line(h_desc, 12., t.muted).truncate()),
                        );
                    }
                    grid = grid.child(row_view);
                }

                view()
                    .gap(px(12.))
                    .child(grid)
                    .child(
                        card()
                            .gap(px(8.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(provider::brand(active_spec.brand_id, 14.))
                                            .child(
                                                line(h_label, 12.5, t.fg)
                                                    .font_weight(FontWeight::MEDIUM),
                                            ),
                                    )
                                    .when_some(key_url, |v, url| {
                                        v.child(api_key_link(
                                            self.s,
                                            "获取 API Key",
                                            url,
                                            22.,
                                            self.step_error,
                                        ))
                                    }),
                            )
                            .child({
                                let ph = if key_ready {
                                    STORED_SECRET_MASK.to_owned()
                                } else {
                                    format_key_placeholder(h_label, h_placeholder)
                                };
                                secret_editor(
                                    h_label,
                                    &ph,
                                    30.,
                                    h_owner.to_owned(),
                                    self.key_drafts,
                                    self.step_error,
                                )
                            }),
                    )
                    .child(if online_asr {
                        self.pack_download_section(
                            "下载独家本地润色模型",
                            "独家本地润色模型已就绪",
                        )
                    } else {
                        self.pack_download_section(
                            "下载本地免费语音识别模型",
                            "本地免费语音识别模型已就绪",
                        )
                    })
                    .child(
                        view()
                            .mt(px(6.))
                            .items_center()
                            .child(
                                line(
                                    if rec.unified_memory {
                                        "本地模型默认采用智能按需：统一内存充裕时自动待命以秒出字，其他软件需要内存时自动释放。"
                                    } else {
                                        "本地模型默认采用智能按需：显存与内存充裕时自动待命以秒出字，玩游戏或其他软件需要资源时自动释放。"
                                    },
                                    12.,
                                    t.subtle,
                                )
                                .text_center(),
                            ),
                    )
            }))
    }

    fn plan(self) -> View {
        let mode = self.mode;
        view()
            .child(dynamic(move || match mode.get() {
                GuideMode::Local => self.local_plan(),
                GuideMode::Cloud => self.cloud_plan(),
                GuideMode::Hybrid => self.hybrid_plan(),
            }))
            .child(when(
                move || !self.step_error.with(String::is_empty),
                move || {
                    view()
                        .pt(px(8.))
                        .items_center()
                        .child(line(self.step_error.get(), 12., theme().err))
                },
            ))
    }

    fn preferences(self) -> View {
        let t = theme();
        let has_polish = move || self.mode.get() != GuideMode::Local || self.full.get();
        view()
            .child(
                title(
                    "偏好与隐私",
                    "确认屏幕上下文与润色习惯，全部可随时在设置中修改",
                )
                .mb(px(20.)),
            )
            .child(
                view()
                    .max_w(px(592.))
                    .w_full()
                    .when(has_polish(), |v| {
                        let is_local_polish = move || {
                            self.mode.get() == GuideMode::Local
                                || (self.mode.get() == GuideMode::Hybrid
                                    && self.hybrid_online_asr.get())
                        };
                        v.child(crate::context_panel::guide_draft(
                            card().mx(px(-4.)),
                            self.draft_context,
                            self.draft_redact,
                            is_local_polish,
                        ))
                        .when(cfg!(target_os = "macos"), |vv| {
                            vv.child(dynamic(move || {
                                let wants_screen = self.draft_context.get();
                                if !wants_screen || self.mac_screen_ok.get() {
                                    return view();
                                }
                                permission_callout(
                                    false,
                                    "开启看屏识词需要「屏幕录制」权限",
                                    "用于在本地读取当前窗口文字以提升专有名词准确率；在系统设置允许后需重启说吧!生效，现在也可先继续。",
                                    "打开系统设置",
                                    move || {
                                        mac_perm::spawn_grant_permission(
                                            self.s,
                                            mac_perm::MacPermKind::ScreenRecording,
                                        )
                                    },
                                )
                                .mb(px(14.))
                            }))
                        })
                        .child(
                            view()
                                .flex_row()
                                .gap(px(14.))
                                .items_center()
                                .flex_wrap()
                                .mb(px(15.))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(142.))
                                        .child(
                                            line("润色程度", 13.5, t.fg)
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(line(
                                            "轻：去语气词加标点；中：去口头禅与改口；高：重组语序分点",
                                            12.,
                                            t.subtle,
                                        )),
                                )
                                .child(
                                    segments(
                                        &["轻", "中", "高"],
                                        move || {
                                            [1, 0, 2][self.level.get().unwrap_or_else(|| {
                                                self.s.prefs.with(|p| {
                                                    p.scene_level(crate::scene_settings::Group::Dev)
                                                })
                                            })]
                                        },
                                        move |i| self.level.set(Some([1, 0, 2][i])),
                                    )
                                    .w(px(188.)),
                                ),
                        )
                    })
                    .child(
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .mb(px(8.))
                            .child(line("个人背景（选填）", 13., t.fg))
                            .child(view().flex_row().flex_wrap().gap(px(4.)).children(
                                [
                                    (
                                        "软件开发",
                                        "我从事软件开发，平时常聊代码、架构、Git 与主流开发框架，表达希望简洁准确。",
                                    ),
                                    (
                                        "产品 / 运营",
                                        "我从事产品与运营工作，常聊需求文档、数据分析、排期与用户增长，输出希望条理清晰。",
                                    ),
                                    (
                                        "内容创作",
                                        "我从事视频与图文内容创作，平时常写口播稿、剪辑笔记与选题策划，保留自然口吻。",
                                    ),
                                ]
                                .map(move |(name, content)| {
                                    secondary(name, move || {
                                        let localized: String = crate::i18n::t(content)
                                            .chars()
                                            .take(crate::application::MAX_CONTEXT_CHARS)
                                            .collect();
                                        self.context.set(localized);
                                    })
                                    .h(px(22.))
                                }),
                            )),
                    )
                    .child(editor(
                        "个人背景",
                        "写一两句你的职业、常用工具或口吻偏好（留空也可直接下一步）",
                        64.,
                        move || self.context.get(),
                        move |v| {
                            let clamped: String = v
                                .chars()
                                .take(crate::application::MAX_CONTEXT_CHARS)
                                .collect();
                            self.context.set(clamped);
                        },
                    ))
                    .child(when(
                        move || !self.step_error.with(String::is_empty),
                        move || {
                            view()
                                .pt(px(8.))
                                .items_center()
                                .child(line(self.step_error.get(), 12., t.err))
                        },
                    )),
            )
            .items_center()
    }

    fn assistant_step(self) -> View {
        let s = self.s;
        let t = theme();

        let detect_agents = move || {
            if s.preview || self.acp_probing.get_untracked() || self.acp_logging_in.get_untracked()
            {
                return;
            }
            self.acp_probing.set(true);
            self.step_error.set(String::new());
            let acp_profiles: Vec<CustomProvider> = s.prefs.with_untracked(|p| {
                p.custom_providers
                    .iter()
                    .filter(|cp| cp.is_acp())
                    .cloned()
                    .collect()
            });
            s.spawn_app(async move {
                let res = nsh_core::element::blocking(|| {
                    engine::cloud::acp_request(engine::cloud::wire::AcpRequest::DetectPresets)
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
                match res {
                    Ok(engine::cloud::wire::AcpReply::Presets(list)) => {
                        self.acp_presets.try_set(list);
                    }
                    Err(e) => {
                        self.step_error.try_set(format!("检测 Agent 失败：{e}"));
                    }
                    _ => {}
                }
                for cp in acp_profiles {
                    let cid = cp.id.clone();
                    let wire = engine::cloud::wire::AcpWireProfile {
                        id: cp.id,
                        kind: cp.kind,
                        display_name: cp.display_name,
                        keep_loaded: cp.keep_loaded,
                        command: cp.command,
                        args: cp.args,
                        acp_snapshot: None,
                    };
                    let probe = nsh_core::element::blocking(move || {
                        engine::cloud::acp_request(engine::cloud::wire::AcpRequest::Probe(wire))
                    })
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as u64;
                    if let Ok(engine::cloud::wire::AcpReply::Probe(info)) = probe {
                        s.update_models(|prefs| {
                            if let Some(target) =
                                prefs.custom_providers.iter_mut().find(|c| c.id == cid)
                            {
                                target.acp = Some(application::AcpSnapshot {
                                    ready: info.ready,
                                    auth_required: info.auth_required,
                                    agent_name: info.agent_name,
                                    agent_title: info.agent_title,
                                    agent_version: info.agent_version,
                                    detected_runtime: info.detected_runtime,
                                    supports_image: info.supports_image,
                                    auth_hint: info.auth_hint,
                                    last_error: info.last_error,
                                    models: info.models,
                                    fetched_at: Some(now_ms),
                                });
                            }
                            prefs.sync_provider_services();
                        });
                    }
                }
                self.acp_probing.try_set(false);
            });
        };

        let launch_login = move |spec: AssistantAgentSpec| {
            if s.preview || self.acp_probing.get_untracked() || self.acp_logging_in.get_untracked()
            {
                return;
            }
            self.acp_logging_in.set(true);
            self.step_error.set(String::new());
            let kind = format!("acp:{}", spec.id);
            let mut persisted = s.prefs.get_untracked();
            let cp = if let Some(existing) =
                persisted.custom_providers.iter().find(|c| c.kind == kind)
            {
                existing.clone()
            } else {
                let created = CustomProvider {
                    id: format!("acp-{}", spec.id),
                    kind: kind.clone(),
                    display_name: spec.name.to_owned(),
                    endpoint: String::new(),
                    keep_loaded: true,
                    command: String::new(),
                    args: Vec::new(),
                    acp: None,
                };
                persisted.custom_providers.push(created.clone());
                persisted.sync_provider_services();
                if s.can_save.get_untracked() {
                    let _ = crate::settings::save(&persisted);
                }
                s.prefs.set(persisted);
                created
            };
            let wire = engine::cloud::wire::AcpWireProfile {
                id: cp.id,
                kind: cp.kind,
                display_name: cp.display_name,
                keep_loaded: cp.keep_loaded,
                command: cp.command,
                args: cp.args,
                acp_snapshot: None,
            };
            s.spawn_app(async move {
                let res = nsh_core::element::blocking(move || {
                    engine::cloud::acp_request(engine::cloud::wire::AcpRequest::LaunchLogin(wire))
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
                self.acp_logging_in.try_set(false);
                if let Err(err) = res {
                    self.step_error.try_set(format!("启动登录失败：{err}"));
                }
            });
        };

        let demo_phase = signal(0usize);
        let demo_auto = signal(true);
        if !s.preview {
            spawn(async move {
                loop {
                    let Some(cur_phase) = demo_phase.try_get() else {
                        break;
                    };
                    let delay = match cur_phase {
                        0 => 2600,
                        1 => 2200,
                        _ => 3400,
                    };
                    timer(std::time::Duration::from_millis(delay)).await;
                    if s.modal.try_get() != Some(Some(DIALOG)) || self.step.try_get() != Some(6) {
                        break;
                    }
                    let Some(auto) = demo_auto.try_get() else {
                        break;
                    };
                    if auto {
                        let Some(cur) = demo_phase.try_get() else {
                            break;
                        };
                        if !demo_phase.try_set((cur + 1) % 3) {
                            break;
                        }
                    }
                }
            });
        }
        let assistant_demo = view()
            .h(px(196.))
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.well))
            .overflow_hidden()
            .p(px(14.))
            .justify_between()
            .on_press(move || {
                demo_auto.set(false);
                demo_phase.update(|p| *p = (*p + 1) % 3);
            })
            .child(
                view()
                    .flex_row()
                    .flex_1()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .child(
                        view()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(6.))
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(line("世界模型中的", 13., t.muted))
                                    .child(
                                        view()
                                            .rounded(px(4.))
                                            .bg(rgb(t.soft))
                                            .px(px(6.))
                                            .py(px(1.))
                                            .child(
                                                line("JEPA", 13., t.accent)
                                                    .font_weight(FontWeight::SEMIBOLD),
                                            ),
                                    )
                                    .child(line("架构", 13., t.muted)),
                            )
                            .child(view().h(px(6.)).w(relative(0.86)).rounded(px(3.)).bg(rgb(t.line)))
                            .child(view().h(px(6.)).w(relative(0.64)).rounded(px(3.)).bg(rgb(t.line))),
                    )
                    .child(dynamic(move || match demo_phase.get() {
                        0 => view()
                            .items_end()
                            .gap(px(8.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(t.edge))
                                    .bg(t.surface_bg())
                                    .px(px(12.))
                                    .py(px(6.))
                                    .child(
                                        view()
                                            .w(px(7.))
                                            .h(px(7.))
                                            .rounded_full()
                                            .bg(rgb(t.accent)),
                                    )
                                    .child(
                                        line("这个 JEPA 是啥？", 12., t.fg)
                                            .font_weight(FontWeight::MEDIUM),
                                    ),
                            )
                            .child(
                                view()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(t.accent))
                                    .bg(rgb(t.soft))
                                    .px(px(10.))
                                    .py(px(4.))
                                    .child(
                                        text(move || {
                                            self.assistant.prefs.with(|p| {
                                                let s = p.assistant_keys[2].trim();
                                                if s.is_empty() {
                                                    crate::i18n::t("快捷键").into_owned()
                                                } else {
                                                    crate::shortcuts::label(s)
                                                }
                                            })
                                        })
                                        .font_family(MONO_FONT)
                                        .text_size(px(11.5))
                                        .text_color(rgb(t.accent)),
                                    ),
                            ),
                        1 => view()
                            .items_end()
                            .gap(px(6.))
                            .child(
                                view()
                                    .w(px(184.))
                                    .h(px(36.))
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(t.edge))
                                    .bg(t.surface_bg())
                                    .px(px(12.))
                                    .child(glyph(
                                        "M8 1L9.6 6.4L15 8L9.6 9.6L8 15L6.4 9.6L1 8L6.4 6.4Z",
                                        t.accent,
                                        13.,
                                    ))
                                    .child(line("这个 JEPA 是啥？", 12., t.fg).truncate()),
                            )
                            .child(line("贴边后台思考", 11., t.subtle)),
                        _ => view()
                            .w(px(252.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(t.edge))
                            .bg(t.surface_bg())
                            .p(px(10.))
                            .gap(px(8.))
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        view()
                                            .w(px(8.))
                                            .h(px(8.))
                                            .rounded_full()
                                            .bg(rgb(t.success)),
                                    )
                                    .child(
                                        line("这个 JEPA 是啥？", 12., t.fg)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate(),
                                    ),
                            )
                            .child(
                                line(
                                    "JEPA（联合嵌入预测架构）在抽象表征空间而非像素级预测未来状态，跳过冗余细节、更高效。",
                                    11.5,
                                    t.fg,
                                )
                                .line_height(nsh_core::LineHeight::Multiple(1.5)),
                            )
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .h(px(24.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(rgb(t.accent))
                                    .bg(t.canvas_bg())
                                    .px(px(8.))
                                    .child(line("继续追问…", 11., t.faint))
                                    .child(line("↑", 10., t.muted)),
                            ),
                    })),
            )
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .children(
                        ["1 指屏问", "2 气泡算", "3 随时看"]
                            .into_iter()
                            .enumerate()
                            .map(move |(idx, lbl)| {
                                action(lbl, move || {
                                    demo_auto.set(false);
                                    demo_phase.set(idx);
                                })
                                .h(px(22.))
                                .px(px(8.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(move || {
                                    rgb(if demo_phase.get() == idx {
                                        t.control.bg
                                    } else {
                                        t.line
                                    })
                                })
                                .bg(move || {
                                    if demo_phase.get() == idx {
                                        rgb(t.control.bg)
                                    } else {
                                        t.surface_bg()
                                    }
                                })
                                .child(
                                    text(crate::i18n::t(lbl).into_owned())
                                        .font_family(FONT)
                                        .text_size(px(11.))
                                        .text_color(move || {
                                            rgb(if demo_phase.get() == idx {
                                                t.control.fg
                                            } else {
                                                t.muted
                                            })
                                        }),
                                )
                            }),
                    ),
            );

        view()
            .gap(px(14.))
            .child(title("随时看屏提问", "浏览时指着屏幕随口问，不切走、不打断").mb(px(8.)))
            .child(assistant_demo)
            .child(
                view()
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .py(px(12.))
                    .gap(px(10.))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(line("模型", 13., t.fg).font_weight(FontWeight::MEDIUM))
                            .child(
                                segments(
                                    &["Agent", "云端模型"],
                                    move || self.assistant_source.get(),
                                    move |i| {
                                        self.assistant_source.set(i);
                                        self.step_error.set(String::new());
                                    },
                                )
                                .w(px(164.)),
                            ),
                    )
                    .child(dynamic(move || {
                        if self.assistant_source.get() == 0 {
                            let presets = self.acp_presets.get();
                            let active_idx = self.agent_idx.get().min(ASSISTANT_AGENTS.len() - 1);
                            let active_spec = ASSISTANT_AGENTS[active_idx];
                            let active_detected = presets
                                .iter()
                                .find(|p| p.id == active_spec.id)
                                .is_some_and(|p| p.detected);
                            let missing_msg = presets
                                .iter()
                                .find(|p| p.id == active_spec.id)
                                .map(|p| p.missing_hint.trim())
                                .filter(|h| !h.is_empty())
                                .unwrap_or(active_spec.missing_hint)
                                .to_owned();
                            let existing_acp = s.prefs.with(|p| {
                                p.custom_providers
                                    .iter()
                                    .find(|c| c.kind == format!("acp:{}", active_spec.id))
                                    .and_then(|c| c.acp.clone())
                            });
                            let need_login = existing_acp
                                .as_ref()
                                .is_some_and(|snap| snap.auth_required);
                            let ready = existing_acp.as_ref().is_some_and(|snap| snap.ready);

                            view()
                                .gap(px(10.))
                                .child(
                                    columns(s)
                                        .role(AccessibilityRole::Radiogroup)
                                        .children(
                                    ASSISTANT_AGENTS.into_iter().enumerate().map(
                                        move |(idx, spec)| {
                                            let selected = idx == active_idx;
                                            let detected = presets
                                                .iter()
                                                .find(|p| p.id == spec.id)
                                                .is_some_and(|p| p.detected);
                                            let (is_ready, is_need_login) = s.prefs.with(|p| {
                                                let snap = p
                                                    .custom_providers
                                                    .iter()
                                                    .find(|c| c.kind == format!("acp:{}", spec.id))
                                                    .and_then(|c| c.acp.as_ref());
                                                (
                                                    snap.is_some_and(|a| a.ready),
                                                    snap.is_some_and(|a| a.auth_required && !a.ready),
                                                )
                                            });
                                            let (status_lbl, status_color, show_dot) = if is_ready {
                                                ("已就绪", t.success, true)
                                            } else if is_need_login {
                                                ("未登录", t.warn, true)
                                            } else if detected {
                                                ("已安装", t.success, true)
                                            } else {
                                                ("未安装", t.faint, false)
                                            };
                                            cell(s)
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .px(px(12.))
                                                .py(px(10.))
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgb(if selected {
                                                    t.accent
                                                } else {
                                                    t.line
                                                }))
                                                .bg(if selected {
                                                    rgb(blend(t.surface, t.accent, 4))
                                                } else {
                                                    t.surface_bg()
                                                })
                                                .cursor_pointer()
                                                .role(AccessibilityRole::Radio)
                                                .accessibility_state(AccessibilityState {
                                                    checked: Some(if selected {
                                                        Checked::True
                                                    } else {
                                                        Checked::False
                                                    }),
                                                    ..Default::default()
                                                })
                                                .focusable(true)
                                                .focus_visible(move |v| {
                                                    v.outline(px(1.5))
                                                        .outline_color(rgb(t.accent))
                                                        .outline_offset(px(2.))
                                                })
                                                .label(crate::i18n::t(spec.name).into_owned())
                                                .on_press(move || {
                                                    self.agent_idx.set(idx);
                                                    self.step_error.set(String::new());
                                                })
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(8.))
                                                        .child(provider::brand(spec.brand_id, 16.))
                                                        .child(
                                                            line(spec.name, 13., t.fg)
                                                                .font_weight(FontWeight::MEDIUM),
                                                        ),
                                                )
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(4.))
                                                        .when(show_dot, |v| {
                                                            v.child(
                                                                view()
                                                                    .w(px(6.))
                                                                    .h(px(6.))
                                                                    .rounded_full()
                                                                    .bg(rgb(status_color)),
                                                            )
                                                        })
                                                        .child(line(status_lbl, 11., status_color)),
                                                )
                                        },
                                    ),
                                ))
                                .when(need_login || (!ready && !active_detected), |v| {
                                    let any_acp_busy =
                                        move || self.acp_probing.get() || self.acp_logging_in.get();
                                    v.child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(10.))
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(rgb(t.line))
                                            .bg(if need_login {
                                                rgb(blend(t.surface, t.warn, 10))
                                            } else {
                                                t.surface_bg()
                                            })
                                            .px(px(12.))
                                            .py(px(8.))
                                            .child(
                                                line(
                                                    if need_login {
                                                        format!(
                                                            "{} 已安装，需先完成登录",
                                                            active_spec.name
                                                        )
                                                    } else {
                                                        missing_msg
                                                    },
                                                    12.,
                                                    if need_login { t.fg } else { t.muted },
                                                )
                                                .flex_1()
                                                .min_w(px(0.)),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .when(need_login, |vv| {
                                                        vv.child(dynamic(move || {
                                                            button(
                                                                if self.acp_logging_in.get() {
                                                                    "正在打开登录…"
                                                                } else {
                                                                    "终端登录"
                                                                },
                                                                true,
                                                                move || launch_login(active_spec),
                                                            )
                                                            .h(px(26.))
                                                            .disabled(any_acp_busy)
                                                        }))
                                                    })
                                                    .child(dynamic(move || {
                                                        secondary(
                                                            if self.acp_probing.get() {
                                                                "检测中…"
                                                            } else {
                                                                "重新检测"
                                                            },
                                                            detect_agents,
                                                        )
                                                        .h(px(26.))
                                                        .disabled(any_acp_busy)
                                                    })),
                                            ),
                                    )
                                })
                        } else {
                            let sel = self
                                .assistant_cloud_idx
                                .get()
                                .min(ASSISTANT_CLOUDS.len() - 1);
                            let active = ASSISTANT_CLOUDS[sel];
                            let configured =
                                s.prefs.with(|p| p.asr_keys.contains(active.provider_id));
                            let key_url = provider::key_url_for(active.provider_id);
                            view()
                                .gap(px(10.))
                                .child(
                                    columns(s)
                                        .role(AccessibilityRole::Radiogroup)
                                        .children(
                                    ASSISTANT_CLOUDS.into_iter().enumerate().map(
                                        move |(idx, spec)| {
                                            let selected = idx == sel;
                                            let ok = s
                                                .prefs
                                                .with(|p| p.asr_keys.contains(spec.provider_id));
                                            cell(s)
                                                .px(px(11.))
                                                .py(px(8.))
                                                .gap(px(2.))
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(rgb(if selected {
                                                    t.accent
                                                } else {
                                                    t.line
                                                }))
                                                .bg(if selected {
                                                    rgb(blend(t.surface, t.accent, 4))
                                                } else {
                                                    t.surface_bg()
                                                })
                                                .cursor_pointer()
                                                .role(AccessibilityRole::Radio)
                                                .accessibility_state(AccessibilityState {
                                                    checked: Some(if selected {
                                                        Checked::True
                                                    } else {
                                                        Checked::False
                                                    }),
                                                    ..Default::default()
                                                })
                                                .focusable(true)
                                                .focus_visible(move |v| {
                                                    v.outline(px(1.5))
                                                        .outline_color(rgb(t.accent))
                                                        .outline_offset(px(2.))
                                                })
                                                .label(crate::i18n::t(spec.name).into_owned())
                                                .on_press(move || {
                                                    self.assistant_cloud_idx.set(idx);
                                                    self.step_error.set(String::new());
                                                })
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(4.))
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .child(provider::brand(
                                                                    spec.brand_id,
                                                                    14.,
                                                                ))
                                                                .child(
                                                                    line(spec.name, 12.5, t.fg)
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        ),
                                                                ),
                                                        )
                                                        .when(ok, |v| {
                                                            v.child(
                                                                view()
                                                                    .w(px(6.))
                                                                    .h(px(6.))
                                                                    .rounded_full()
                                                                    .bg(rgb(t.success)),
                                                            )
                                                        }),
                                                )
                                                .child(line(
                                                    spec.model_label,
                                                    11.,
                                                    t.subtle,
                                                ))
                                        },
                                    ),
                                ))
                                .when(!configured, |v| {
                                    v.child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                secret_editor(
                                                    active.key_label,
                                                    &format_key_placeholder(
                                                        active.key_label,
                                                        active.placeholder,
                                                    ),
                                                    30.,
                                                    active.provider_id.to_owned(),
                                                    self.key_drafts,
                                                    self.step_error,
                                                )
                                                .flex_1()
                                                .min_w(px(0.)),
                                            )
                                            .when_some(key_url, |vv, url| {
                                                vv.child(
                                                    api_key_link(
                                                        self.s,
                                                        "获取 Key",
                                                        url,
                                                        28.,
                                                        self.step_error,
                                                    )
                                                    .px(px(6.)),
                                                )
                                            }),
                                    )
                                })
                        }
                    }))
                    .child({
                        const ASK_PRESET_KEYS_MAC: &[&str] = &["alt+q", "ctrl+q"];
                        const ASK_PRESET_KEYS_WIN: &[&str] = &["capslock+q", "alt+q"];
                        let ask_presets: [(&'static str, &'static str); 2] =
                            if cfg!(target_os = "macos") {
                                [("⌥ + Q", "alt+q"), ("⌃ + Q", "ctrl+q")]
                            } else {
                                [("CapsLock + Q", "capslock+q"), ("Alt + Q", "alt+q")]
                            };
                        let ask_preset_keys: &'static [&'static str] =
                            if cfg!(target_os = "macos") {
                                ASK_PRESET_KEYS_MAC
                            } else {
                                ASK_PRESET_KEYS_WIN
                            };
                        view()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .py(px(6.))
                            .child(line("快捷键", 13., t.fg).font_weight(FontWeight::MEDIUM))
                            .child(
                                view()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.))
                                    .children(ask_presets.into_iter().map(move |(cap, key)| {
                                        let active = computed(move || {
                                            self.assistant.recording_key.get().is_none()
                                                && self.assistant.prefs.with(|p| {
                                                    p.assistant_keys[2].eq_ignore_ascii_case(key)
                                                })
                                        });
                                        action(cap, move || {
                                            self.assistant.recording_key.set(None);
                                            self.assistant.prefs.update(|p| {
                                                p.assistant_keys[2] = key.to_owned();
                                                p.assistant_holds[2] = false;
                                            });
                                        })
                                        .accessibility_state(move || AccessibilityState {
                                            pressed: Some(if active.get() {
                                                Checked::True
                                            } else {
                                                Checked::False
                                            }),
                                            ..Default::default()
                                        })
                                        .h(px(28.))
                                        .px(px(10.))
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(move || {
                                            rgb(if active.get() {
                                                t.control.bg
                                            } else {
                                                t.edge
                                            })
                                        })
                                        .bg(move || {
                                            if active.get() {
                                                rgb(t.control.bg)
                                            } else {
                                                t.surface_bg()
                                            }
                                        })
                                        .child(
                                            text(cap)
                                                .font_family(MONO_FONT)
                                                .text_size(px(12.))
                                                .text_color(move || {
                                                    rgb(if active.get() {
                                                        t.control.fg
                                                    } else {
                                                        t.muted
                                                    })
                                                }),
                                        )
                                    }))
                                    .child(shortcuts::assistant_guide_recorder(
                                        self.assistant,
                                        2,
                                        ask_preset_keys,
                                    )),
                            )
                    }),
            )
            .when(cfg!(target_os = "macos"), |v| {
                v.child(dynamic(move || {
                    if self.mac_screen_ok.get() {
                        return view();
                    }
                    permission_callout(
                        false,
                        "看屏提问需要「屏幕录制」权限",
                        "用于在提问时截取当前窗口画面给模型；在系统设置允许后需重启说吧!生效，现在也可先启用完成。",
                        "打开系统设置",
                        move || {
                            mac_perm::spawn_grant_permission(
                                self.s,
                                mac_perm::MacPermKind::ScreenRecording,
                            )
                        },
                    )
                    .max_w(px(592.))
                    .w_full()
                    .mt(px(12.))
                }))
            })
            .child(when(
                move || !self.step_error.with(String::is_empty),
                move || {
                    view()
                        .items_center()
                        .child(line(self.step_error.get(), 12., t.err))
                },
            ))
    }

    fn page(self, i: usize) -> View {
        let s = self.s;
        match i {
            0 => welcome(s),
            1 => self.prepare(),
            2 => self.mode(),
            3 => self.plan(),
            4 => self.preferences(),
            5 => view()
                .child(
                    title(
                        "设置你的唤起快捷键",
                        &format!(
                            "默认单击 {} 即可开始说话，也可随时录成其他键。",
                            shortcuts::guide_key(
                                &crate::application::Shortcuts::default().0[0].key
                            )
                        ),
                    )
                    .mb(px(16.)),
                )
                .child(demo::trigger_guide(s, self.pending_caps))
                .child(shortcuts::guide(s, self.pending_caps).mt(px(16.))),
            _ => self.assistant_step(),
        }
    }

    fn draft_for(self, key: &str) -> String {
        self.key_drafts
            .with(|m| m.get(key).cloned().unwrap_or_default())
    }

    fn draft_for_untracked(self, key: &str) -> String {
        self.key_drafts
            .with_untracked(|m| m.get(key).cloned().unwrap_or_default())
    }

    fn remove_draft(self, key: &str) {
        self.key_drafts.update(|m| {
            m.remove(key);
        });
    }

    fn save_cloud_plan(self) -> Result<(), String> {
        let s = self.s;
        let spec = CLOUD_BUNDLES[self.cloud_idx.get_untracked()];
        let k1 = self.draft_for_untracked(spec.key1_owner).trim().to_owned();
        let k2 = spec
            .key2
            .map(|(owner2, ..)| self.draft_for_untracked(owner2).trim().to_owned())
            .unwrap_or_default();
        let mut next = s.prefs.get_untracked();
        if !k1.is_empty() && !s.preview {
            let acc = engine::cloud::account_field(spec.provider_id, spec.key1_field);
            provider::apply_secret_saved(&mut next, spec.key1_owner);
            services::save_credential(s, next.clone(), &acc, &k1)?;
            next = s.prefs.get_untracked();
        } else if !next.asr_keys.contains(spec.key1_owner) && !s.preview {
            return Err(format!("请先填写 {}", spec.key1_label));
        }
        if let Some((owner2, field2, lbl2, _)) = spec.key2 {
            if !k2.is_empty() && !s.preview {
                let acc2 = engine::cloud::account_field(spec.provider_id, field2);
                provider::apply_secret_saved(&mut next, owner2);
                services::save_credential(s, next.clone(), &acc2, &k2)?;
                next = s.prefs.get_untracked();
            } else if !next.asr_keys.contains(owner2) && !s.preview {
                return Err(format!("请先填写 {lbl2}"));
            }
        }
        let prev_exec = next.execution;
        next.switch_execution(ExecutionMode::Cloud, untracked(|| s.available()));
        if !spec.asr_model.is_empty() {
            next.selection
                .online_asr
                .insert(Recognition::Dictation, spec.asr_model.to_owned());
        }
        if !s.preview {
            let svc_id = ensure_provider_llm_service(&mut next, spec.provider_id)?;
            next.selection
                .routes
                .insert(services::DEFAULT_MODEL.into(), svc_id);
            next.selection
                .routes
                .insert(services::DICTATION_POLISH.into(), services::FOLLOW.into());
        }
        next.polish = true;
        s.prefs.set(next);
        if prev_exec == ExecutionMode::Local {
            crate::lexicon_panel::invalidate_binding(s, false);
        }
        self.clear_secret_drafts();
        Ok(())
    }

    fn save_hybrid_plan(self) -> Result<(), String> {
        let s = self.s;
        let online_asr = self.hybrid_online_asr.get_untracked();
        let indices = hybrid_options(online_asr);
        let sel = self.hybrid_idx.get_untracked().min(indices.len() - 1);
        let spec = CLOUD_BUNDLES[indices[sel]];
        let (owner, field, label, _, _) = hybrid_key_spec(spec, online_asr);
        let key = self.draft_for_untracked(owner).trim().to_owned();
        let mut next = s.prefs.get_untracked();
        let eff_pid = resolve_bundle_provider_id(&next, spec.provider_id);
        let eff_owner = resolve_bundle_provider_id(&next, owner);
        if !online_asr && spec.provider_id == "llm-kimi" {
            if !next.custom_providers.iter().any(|c| c.id == eff_pid) {
                next.custom_providers.push(CustomProvider {
                    id: eff_pid.clone(),
                    kind: "llm:kimi".to_owned(),
                    display_name: "Kimi".to_owned(),
                    endpoint: services::official_llm_endpoint("kimi")
                        .unwrap_or("https://api.moonshot.cn/v1/chat/completions")
                        .to_owned(),
                    keep_loaded: false,
                    command: String::new(),
                    args: Vec::new(),
                    acp: None,
                });
            }
        }
        if key.is_empty() && !next.asr_keys.contains(&eff_owner) && !s.preview {
            return Err(format!("请先填写 {label}"));
        }
        if !key.is_empty() && !s.preview {
            let acc = engine::cloud::account_field(&eff_pid, field);
            provider::apply_secret_saved(&mut next, &eff_owner);
            services::save_credential(s, next.clone(), &acc, &key)?;
            next = s.prefs.get_untracked();
        }
        let prev_exec = next.execution;
        let req = self.required_untracked();
        ensure_packs_enabled(&mut next, &req);
        let models = s.installed.get_untracked().enabled(&next);
        next.switch_execution(ExecutionMode::Custom, models);
        if online_asr {
            if !spec.asr_model.is_empty() {
                next.selection
                    .online_asr
                    .insert(Recognition::Dictation, spec.asr_model.to_owned());
            }
            next.selection.routes.remove(services::DICTATION_POLISH);
            next.selection.local_polish = self.polish.get_untracked();
            next.polish = true;
            sanitize_local_polish_template(&mut next);
        } else {
            next.select_local_asr(Recognition::Dictation, SpeechModel::FunAsr);
            if !s.preview {
                let svc_id = ensure_provider_llm_service(&mut next, &eff_pid)?;
                next.selection
                    .routes
                    .insert(services::DEFAULT_MODEL.into(), svc_id);
                next.selection
                    .routes
                    .insert(services::DICTATION_POLISH.into(), services::FOLLOW.into());
            }
            next.polish = true;
        }
        s.prefs.set(next);
        if prev_exec == ExecutionMode::Local {
            crate::lexicon_panel::invalidate_binding(s, false);
        }
        self.clear_secret_drafts();
        Ok(())
    }

    fn clear_secret_drafts(self) {
        let _ = self.key_drafts.try_set(std::collections::BTreeMap::new());
    }

    fn finish(self, enable: bool) {
        let s = self.s;
        if self.acp_submitting.get_untracked() {
            return;
        }
        let mut p = s.prefs.get_untracked();
        if enable || p.needs_setup {
            if !s.can_save.get_untracked() && !s.preview {
                s.message.set("无法保存偏好，请先检查本地配置".into());
                return;
            }
            if enable {
                let draft = self.assistant.prefs.get_untracked();
                if !s.preview {
                    let mut candidate_keys = p.assistant_keys.clone();
                    let mut candidate_holds = p.assistant_holds;
                    candidate_keys[2] = draft.assistant_keys[2].clone();
                    candidate_holds[2] = false;
                    if let Err(err) = shortcuts::validate_hotkeys_with_holds(
                        &p.shortcuts,
                        &candidate_keys,
                        &candidate_holds,
                        &p.caption_key,
                        &p.profiles,
                        shortcuts::host_os(),
                    ) {
                        self.step_error.set(err);
                        return;
                    }
                }
                if p.execution == ExecutionMode::Local {
                    // 离线模式用户在引导末步主动启用智能助手时，切至自由组合以允许助手路由生效，同时保留全部本地听写/润色配置。
                    p.execution = ExecutionMode::Custom;
                }
                if self.assistant_source.get_untracked() == 0 {
                    let chosen_agent_idx =
                        self.agent_idx.get_untracked().min(ASSISTANT_AGENTS.len() - 1);
                    let spec = ASSISTANT_AGENTS[chosen_agent_idx];
                    let kind = format!("acp:{}", spec.id);
                    let existing_snap = p
                        .custom_providers
                        .iter()
                        .find(|c| c.kind == kind)
                        .and_then(|c| c.acp.clone());
                    let need_login = existing_snap
                        .as_ref()
                        .is_some_and(|a| a.auth_required && !a.ready);
                    if need_login && !s.preview {
                        self.step_error
                            .set(format!("{} 需要先完成登录授权", spec.name));
                        return;
                    }
                    let cid = if let Some(existing) =
                        p.custom_providers.iter().find(|c| c.kind == kind)
                    {
                        existing.id.clone()
                    } else {
                        let id = format!("acp-{}", spec.id);
                        p.custom_providers.push(CustomProvider {
                            id: id.clone(),
                            kind: kind.clone(),
                            display_name: spec.name.to_owned(),
                            endpoint: String::new(),
                            keep_loaded: true,
                            command: String::new(),
                            args: Vec::new(),
                            acp: None,
                        });
                        id
                    };
                    p.sync_provider_services();
                    let ready_svc = existing_snap.as_ref().is_some_and(|a| a.ready).then(|| {
                        p.services
                            .iter()
                            .find(|svc| svc.provider_id.as_deref() == Some(cid.as_str()))
                            .map(|svc| svc.id.clone())
                    }).flatten();
                    if let Some(svc_id) = ready_svc {
                        p.selection
                            .routes
                            .insert(Task::Ask.usage().to_owned(), svc_id);
                    } else if !s.preview {
                        // 对齐主分支 OnboardingWizard + setup.ts：未探测或未就绪的 Agent 先同步探测，
                        // 若需登录或连接失败则留在第 7 步展示登录/报错，仅探测就绪后才写入 Ask 路由并结束引导。
                        let Some(cp) = p
                            .custom_providers
                            .iter()
                            .find(|c| c.id == cid)
                            .cloned()
                        else {
                            self.step_error.set("未找到所选 Agent 配置".into());
                            return;
                        };
                        let mut persisted = s.prefs.get_untracked();
                        if !persisted.custom_providers.iter().any(|c| c.id == cid) {
                            persisted.custom_providers.push(cp.clone());
                            persisted.sync_provider_services();
                            if s.can_save.get_untracked() {
                                let _ = crate::settings::save(&persisted);
                            }
                            s.prefs.set(persisted);
                        }
                        let wire = engine::cloud::wire::AcpWireProfile {
                            id: cp.id.clone(),
                            kind: cp.kind.clone(),
                            display_name: cp.display_name.clone(),
                            keep_loaded: cp.keep_loaded,
                            command: cp.command.clone(),
                            args: cp.args.clone(),
                            acp_snapshot: None,
                        };
                        let draft_key = draft.assistant_keys[2].clone();
                        self.acp_submitting.set(true);
                        self.step_error.set(String::new());
                        s.spawn_app(async move {
                            let res = nsh_core::element::blocking(move || {
                                engine::cloud::acp_request(engine::cloud::wire::AcpRequest::Probe(
                                    wire,
                                ))
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                            let now_ms = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis() as u64;
                            let outcome: Result<(), String> = match res {
                                Ok(engine::cloud::wire::AcpReply::Probe(info)) => {
                                    let ready = info.ready;
                                    let auth_required = info.auth_required;
                                    let last_error = info.last_error.clone();
                                    s.update_models(|prefs| {
                                        if let Some(target) =
                                            prefs.custom_providers.iter_mut().find(|c| c.id == cid)
                                        {
                                            target.acp = Some(application::AcpSnapshot {
                                                ready: info.ready,
                                                auth_required: info.auth_required,
                                                agent_name: info.agent_name,
                                                agent_title: info.agent_title,
                                                agent_version: info.agent_version,
                                                detected_runtime: info.detected_runtime,
                                                supports_image: info.supports_image,
                                                auth_hint: info.auth_hint,
                                                last_error: info.last_error,
                                                models: info.models,
                                                fetched_at: Some(now_ms),
                                            });
                                        }
                                        prefs.sync_provider_services();
                                    });
                                    if ready {
                                        Ok(())
                                    } else if auth_required {
                                        Err(format!("{} 需要先完成登录授权", spec.name))
                                    } else if !last_error.trim().is_empty() {
                                        Err(last_error)
                                    } else {
                                        Err(format!("{} 未就绪，请检查安装与登录状态", spec.name))
                                    }
                                }
                                Ok(_) => Err("检测连接失败：响应格式不正确".into()),
                                Err(err) => {
                                    s.update_models(|prefs| {
                                        if let Some(target) =
                                            prefs.custom_providers.iter_mut().find(|c| c.id == cid)
                                        {
                                            let snap = target.acp.get_or_insert_with(Default::default);
                                            snap.ready = false;
                                            snap.last_error = err.clone();
                                        }
                                        prefs.sync_provider_services();
                                    });
                                    Err(format!("检测连接失败：{err}"))
                                }
                            };
                            self.acp_submitting.try_set(false);
                            // 生命周期守卫：探测期间若用户已退出、离开第 7 步、切换来源/Agent 或关闭向导，不写回路由也不关闭当前弹窗。
                            if s.exiting.get()
                                || s.modal.try_get() != Some(Some(DIALOG))
                                || self.step.try_get() != Some(6)
                                || self.assistant_source.try_get() != Some(0)
                                || self.agent_idx.try_get() != Some(chosen_agent_idx)
                            {
                                return;
                            }
                            if let Err(err) = outcome {
                                self.step_error.try_set(err);
                                return;
                            }
                            let Some(mut next) = s.prefs.try_get() else {
                                return;
                            };
                            let Some(svc_id) = next
                                .services
                                .iter()
                                .find(|svc| svc.provider_id.as_deref() == Some(cid.as_str()))
                                .map(|svc| svc.id.clone())
                            else {
                                self.step_error
                                    .try_set(format!("{} 未返回可用模型，请检查安装状态", spec.name));
                                return;
                            };
                            let mut candidate_keys = next.assistant_keys.clone();
                            let mut candidate_holds = next.assistant_holds;
                            candidate_keys[2] = draft_key.clone();
                            candidate_holds[2] = false;
                            if let Err(err) = shortcuts::validate_hotkeys_with_holds(
                                &next.shortcuts,
                                &candidate_keys,
                                &candidate_holds,
                                &next.caption_key,
                                &next.profiles,
                                shortcuts::host_os(),
                            ) {
                                self.step_error.try_set(err);
                                return;
                            }
                            if next.execution == ExecutionMode::Local {
                                next.execution = ExecutionMode::Custom;
                            }
                            next.selection
                                .routes
                                .insert(Task::Ask.usage().to_owned(), svc_id);
                            next.assistant_keys[2] = draft_key;
                            next.assistant_holds[2] = false;
                            next.assistant.auto_fold = true;
                            next.assistant.web_search_enabled = true;
                            next.assistant.screen_vision_enabled = true;
                            next.assistant.screen_vision_notice_dismissed = true;
                            next.session_vision_consent = None;
                            if let Some(ask_svc) = next.service(Task::Ask).cloned()
                                && next.ask_capabilities_for(&ask_svc).vision
                            {
                                next.grant_vision_consent(&ask_svc, true);
                            }
                            next.sync_vision_enabled_state();
                            next.needs_setup = false;
                            if !next.pro && !next.pro_mode_tip_dismissed {
                                next.pro_mode_tip_pending = true;
                            }
                            if let Err(e) = crate::settings::save(&next) {
                                self.step_error.try_set(e);
                                return;
                            }
                            let _ = s.prefs.try_set(next);
                            self.clear_secret_drafts();
                            let _ = s.modal.try_set(None);
                        });
                        return;
                    }
                } else {
                    let spec = ASSISTANT_CLOUDS
                        [self.assistant_cloud_idx.get_untracked().min(ASSISTANT_CLOUDS.len() - 1)];
                    let key = self.draft_for_untracked(spec.provider_id).trim().to_owned();
                    if !key.is_empty() && !s.preview {
                        let acc = engine::cloud::account(spec.provider_id);
                        provider::apply_secret_saved(&mut p, spec.provider_id);
                        if let Err(e) = services::save_credential(s, p.clone(), &acc, &key) {
                            self.step_error.set(e);
                            return;
                        }
                        p = s.prefs.get_untracked();
                    } else if !p.asr_keys.contains(spec.provider_id) && !s.preview {
                        self.step_error.set(format!("请先填写 {}", spec.key_label));
                        return;
                    }
                    if !s.preview {
                        if p.execution == ExecutionMode::Local {
                            p.execution = ExecutionMode::Custom;
                        }
                        match ensure_provider_llm_service_model(
                            &mut p,
                            spec.provider_id,
                            Some(spec.model),
                        ) {
                            Ok(svc_id) => {
                                p.selection
                                    .routes
                                    .insert(Task::Ask.usage().to_owned(), svc_id);
                            }
                            Err(e) => {
                                self.step_error.set(e);
                                return;
                            }
                        }
                    }
                }
                p.assistant_keys[2] = draft.assistant_keys[2].clone();
                p.assistant_holds[2] = false;
                p.assistant.auto_fold = true;
                p.assistant.web_search_enabled = true;
                p.assistant.screen_vision_enabled = true;
                p.assistant.screen_vision_notice_dismissed = true;
                p.session_vision_consent = None;
                if let Some(ask_svc) = p.service(Task::Ask).cloned()
                    && p.ask_capabilities_for(&ask_svc).vision
                {
                    p.grant_vision_consent(&ask_svc, true);
                }
                p.sync_vision_enabled_state();
            }
            p.needs_setup = false;
            if !p.pro && !p.pro_mode_tip_dismissed {
                p.pro_mode_tip_pending = true;
            }
            if !s.preview
                && let Err(e) = crate::settings::save(&p)
            {
                s.message.set(e);
                return;
            }
            s.prefs.set(p);
        }
        self.clear_secret_drafts();
        s.modal.set(None);
    }

    fn next(self) {
        let s = self.s;
        let step = self.step.get_untracked();
        self.step_error.set(String::new());
        match step {
            2 => {
                if s.mode_locked() {
                    s.message.set("请先结束当前任务".into());
                    return;
                }
                // 引导固定按 4B 润色档位校核显存与展示体积，重跑时保持默认 4B。
                self.polish.set(Polish::Balanced);
            }
            3 => {
                if s.mode_locked() {
                    s.message.set("请先结束当前任务".into());
                    return;
                }
                match self.mode.get_untracked() {
                    GuideMode::Local => {
                        let prev_exec = s.prefs.with_untracked(|p| p.execution);
                        let req = self.required_untracked();
                        let installed = s.installed.get_untracked();
                        s.prefs.update(|p| {
                            ensure_packs_enabled(p, &req);
                            let models = installed.enabled(p);
                            p.switch_execution(ExecutionMode::Local, models);
                            let chosen_speech = if self.full.get_untracked() {
                                if self.asr_tier_17b.get_untracked() {
                                    SpeechModel::Qwen17
                                } else {
                                    SpeechModel::Qwen06
                                }
                            } else {
                                SpeechModel::FunAsr
                            };
                            p.select_local_asr(Recognition::Dictation, chosen_speech);
                            p.selection.routes.remove(services::DICTATION_POLISH);
                            p.clear_polish_access();
                            p.polish = self.full.get_untracked();
                            if p.polish {
                                p.selection.local_polish = self.polish.get_untracked();
                                sanitize_local_polish_template(p);
                            } else {
                                p.disable_punctuation = false;
                                p.rules = true;
                            }
                        });
                        if prev_exec != ExecutionMode::Local {
                            crate::lexicon_panel::invalidate_binding(s, false);
                        }
                    }
                    GuideMode::Cloud => {
                        if let Err(err) = self.save_cloud_plan() {
                            self.step_error.set(err);
                            return;
                        }
                    }
                    GuideMode::Hybrid => {
                        if let Err(err) = self.save_hybrid_plan() {
                            self.step_error.set(err);
                            return;
                        }
                    }
                }
                let local_polish = match self.mode.get_untracked() {
                    GuideMode::Local => self.full.get_untracked(),
                    GuideMode::Hybrid => self.hybrid_online_asr.get_untracked(),
                    GuideMode::Cloud => false,
                };
                self.draft_context.set(local_polish);
                self.draft_redact
                    .set(!s.prefs.with_untracked(|p| p.allow_unredacted));
            }
            4 => s.prefs.update(|p| {
                let has_polish =
                    self.mode.get_untracked() != GuideMode::Local || self.full.get_untracked();
                if has_polish {
                    if self.draft_context.get_untracked() {
                        if let Some(svc) = p.dictation_service().cloned() {
                            p.read_context = crate::context::Permission::Online(svc);
                        } else {
                            p.read_context = crate::context::Permission::WindowLocal;
                        }
                        p.allow_unredacted = !self.draft_redact.get_untracked();
                    } else {
                        p.clear_context_access();
                    }
                    if let Some(level) = self.level.get_untracked() {
                        p.set_all_levels(level);
                    }
                }
                p.context = self.context.get_untracked().trim().into();
            }),
            5 => {
                // 进入第 7 步智能助手前按优先级自动挑选默认来源：已就绪 Agent > 已检测 Agent > 已配置云端 > 默认 Agent。
                let prefs = s.prefs.get_untracked();
                let presets = self.acp_presets.get_untracked();
                let ready_agent = ASSISTANT_AGENTS.iter().position(|spec| {
                    prefs
                        .custom_providers
                        .iter()
                        .find(|c| c.kind == format!("acp:{}", spec.id))
                        .and_then(|c| c.acp.as_ref())
                        .is_some_and(|a| a.ready)
                });
                let detected_agent = ASSISTANT_AGENTS.iter().position(|spec| {
                    let need_login = prefs
                        .custom_providers
                        .iter()
                        .find(|c| c.kind == format!("acp:{}", spec.id))
                        .and_then(|c| c.acp.as_ref())
                        .is_some_and(|a| a.auth_required && !a.ready);
                    !need_login && presets.iter().any(|p| p.id == spec.id && p.detected)
                });
                let ready_cloud = ASSISTANT_CLOUDS
                    .iter()
                    .position(|spec| prefs.asr_keys.contains(spec.provider_id));
                if let Some(idx) = ready_agent {
                    self.assistant_source.set(0);
                    self.agent_idx.set(idx);
                } else if let Some(idx) = detected_agent {
                    self.assistant_source.set(0);
                    self.agent_idx.set(idx);
                } else if let Some(idx) = ready_cloud {
                    self.assistant_source.set(1);
                    self.assistant_cloud_idx.set(idx);
                }
            }
            6 => {
                self.finish(true);
                return;
            }
            _ => {}
        }
        self.step.set(step + 1);
    }

    fn panes(self, h: Signal<f32>) -> View {
        cross_slide(
            true,
            move || self.step.get(),
            |old, new| SlideMotion::Guide(new > old),
            move |i| {
                view().flex_1().bg(theme().canvas_bg()).child(scroll_fade(
                    self.s.preview,
                    view()
                        .w_full()
                        .min_h(move || Length::from(px(h.get())))
                        .when(i <= 1, |v| v.justify_center())
                        .px(px(4.))
                        .py(px(8.))
                        .child(self.page(i)),
                ))
            },
        )
    }

    fn footer(self, compact: bool) -> View {
        let s = self.s;
        let t = theme();
        let step = self.step;
        let missing = computed(move || {
            step.get() == 3 && self.mode.get() != GuideMode::Cloud && !self.ready()
        });
        let can_skip_local = computed(move || {
            step.get() == 3 && self.mode.get() == GuideMode::Local && !self.ready()
        });
        let dots = || {
            view()
                .role(AccessibilityRole::Navigation)
                .label(crate::i18n::t("引导步骤").into_owned())
                .flex_row()
                .items_center()
                .children(STEPS.into_iter().enumerate().map(move |(i, label)| {
                    action(label, move || {
                        if i < step.get_untracked() {
                            s.recording_key.set(None);
                            self.step_error.set(String::new());
                            step.set(i);
                        }
                    })
                    .label(crate::i18n::t(&format!("第 {} 步：{label}", i + 1)).into_owned())
                    .px(px(4.))
                    .h(px(20.))
                    .disabled(move || i > step.get())
                    .disabled_style(|v| v.opacity(1.))
                    .tooltip(tip(label))
                    .child(
                        view()
                            .h(px(6.))
                            .rounded_full()
                            .w(move || Length::from(px(if i == step.get() { 28. } else { 8. })))
                            .bg(move || rgb(if i <= step.get() { t.accent } else { t.edge }))
                            .opacity(move || if i < step.get() { 0.45_f32 } else { 1. })
                            .transition()
                            .duration(duration(300.)),
                    )
                }))
        };
        let action_state = computed(move || {
            let cur = step.get();
            let finish = cur == 6;
            let (agent_ready, agent_need_login) = if finish && self.assistant_source.get() == 0 {
                let spec =
                    ASSISTANT_AGENTS[self.agent_idx.get().min(ASSISTANT_AGENTS.len() - 1)];
                let snap = s.prefs.with(|p| {
                    p.custom_providers
                        .iter()
                        .find(|c| c.kind == format!("acp:{}", spec.id))
                        .and_then(|c| c.acp.clone())
                });
                let need_login = snap
                    .as_ref()
                    .is_some_and(|a| a.auth_required && !a.ready);
                let detected_or_ready = self
                    .acp_presets
                    .with(|list| list.iter().any(|p| p.id == spec.id && p.detected))
                    || snap.as_ref().is_some_and(|a| a.ready);
                (detected_or_ready && !need_login, need_login)
            } else {
                (true, false)
            };
            let cloud_ready = if finish && self.assistant_source.get() == 1 {
                let spec = ASSISTANT_CLOUDS
                    [self.assistant_cloud_idx.get().min(ASSISTANT_CLOUDS.len() - 1)];
                s.prefs.with(|p| p.asr_keys.contains(spec.provider_id))
                    || !self.draft_for(spec.provider_id).trim().is_empty()
            } else {
                true
            };
            let missing_key_label: Option<String> = if cur == 3 && !s.preview {
                match self.mode.get() {
                    GuideMode::Local => None,
                    GuideMode::Cloud => {
                        let spec = CLOUD_BUNDLES[self.cloud_idx.get().min(3)];
                        let k1_ok = s.prefs.with(|p| p.asr_keys.contains(spec.key1_owner))
                            || !self.draft_for(spec.key1_owner).trim().is_empty();
                        let k2_ok = spec.key2.is_none_or(|(owner2, ..)| {
                            s.prefs.with(|p| p.asr_keys.contains(owner2))
                                || !self.draft_for(owner2).trim().is_empty()
                        });
                        if !k1_ok {
                            Some(spec.key1_label.to_owned())
                        } else if !k2_ok {
                            spec.key2.map(|(_, _, lbl2, _)| lbl2.to_owned())
                        } else {
                            None
                        }
                    }
                    GuideMode::Hybrid => {
                        let online_asr = self.hybrid_online_asr.get();
                        let indices = hybrid_options(online_asr);
                        let sel = self.hybrid_idx.get().min(indices.len() - 1);
                        let spec = CLOUD_BUNDLES[indices[sel]];
                        let (owner, _, lbl, ..) = hybrid_key_spec(spec, online_asr);
                        let saved = s.prefs.with(|p| {
                            let eff = resolve_bundle_provider_id(p, owner);
                            p.asr_keys.contains(&eff)
                        });
                        if !(saved || !self.draft_for(owner).trim().is_empty()) {
                            Some(lbl.to_owned())
                        } else {
                            None
                        }
                    }
                }
            } else {
                None
            };
            let plan_key_missing = missing_key_label.is_some();
            let mic_blocked = cur == 1 && self.mic_denied.get();
            let mac_ax_blocked = cfg!(target_os = "macos") && cur == 1 && !self.mac_ax_ok.get();
            let mac_caps_blocked = cfg!(target_os = "macos")
                && cur == 5
                && !self.mac_input_ok.get()
                && (self.pending_caps.get()
                    || s.prefs
                        .with(|p| crate::shortcuts::is_capslock_shortcut(&p.shortcuts.0[0].key)));
            let blocked = mic_blocked
                || mac_ax_blocked
                || mac_caps_blocked
                || missing.get()
                || plan_key_missing
                || s.recording_key.get().is_some()
                || (finish && (!agent_ready || !cloud_ready));
            let hint_text: Option<String> = if mic_blocked {
                Some("请先授予麦克风权限并确认设备可用".into())
            } else if mac_ax_blocked {
                Some("请先授予辅助功能权限，才能自动上屏".into())
            } else if mac_caps_blocked {
                Some("使用 CapsLock 需授予输入监控权限，或改选其他按键".into())
            } else if let Some(lbl) = missing_key_label {
                Some(format!("请先填写 {lbl}"))
            } else if missing.get() && !can_skip_local.get() {
                let req = self.required();
                let downloading = s.downloads.any_active();
                let has_dl_err = s
                    .downloads
                    .errors
                    .with(|e| req.iter().any(|p| e.contains_key(p)));
                let _ = s.downloads.partial_rev.get();
                let models = s.installed.get();
                let has_partial = !downloading
                    && s.prefs.with(|p| {
                        req.iter()
                            .any(|pack| pack.status(models) != Model::Current && pack.partial_bytes(p) > 0)
                    });
                if downloading {
                    Some("正在下载本地模型…".into())
                } else if has_dl_err {
                    Some("模型下载失败，请重试".into())
                } else if has_partial {
                    Some("点击「继续下载」继续准备本地模型".into())
                } else if self.hybrid_online_asr.get() {
                    Some("请先下载本地智能润色模型".into())
                } else {
                    Some("请先下载本地免费识别模型".into())
                }
            } else if finish && agent_need_login {
                let spec =
                    ASSISTANT_AGENTS[self.agent_idx.get().min(ASSISTANT_AGENTS.len() - 1)];
                Some(format!("{} 需要先完成登录授权", spec.name))
            } else if finish && !agent_ready {
                Some("请先安装或检测选中的 Agent".into())
            } else if finish && !cloud_ready {
                let spec = ASSISTANT_CLOUDS
                    [self.assistant_cloud_idx.get().min(ASSISTANT_CLOUDS.len() - 1)];
                Some(format!("请先填写 {}", spec.key_label))
            } else {
                None
            };
            (finish, blocked, hint_text)
        });
        view()
            .pt(px(14.))
            .gap(px(6.))
            .when(compact, |v| v.child(view().items_center().child(dots())))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .child(
                        view()
                            .when(!compact, |v| v.flex_1())
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .child(when(
                                move || step.get() > 0,
                                move || {
                                    button("← 上一步", false, move || {
                                        s.recording_key.set(None);
                                        self.step_error.set(String::new());
                                        step.update(|i| *i = i.saturating_sub(1));
                                    })
                                },
                            ))
                            .child(
                                action("诊断信息", move || {
                                    crate::settings_ext::copy_diagnostic_summary(s, None);
                                })
                                .px(px(8.))
                                .h(px(28.))
                                .tooltip(tip("复制脱敏的软硬件配置与性能摘要（不含输入内容或密钥），方便反馈问题"))
                                .child(line("诊断信息", 12., t.subtle)),
                            ),
                    )
                    .when(!compact, |v| v.child(dots()))
                    .child(
                        view()
                            .flex_1()
                            .flex_row()
                            .justify_end()
                            .items_center()
                            .gap(px(8.))
                            .child(dynamic(move || {
                                let (_, blocked, hint_text) = action_state.get();
                                if step.get() == 6 {
                                    return view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.))
                                        .when(blocked, |v| {
                                            v.when_some(hint_text, |vv, hint| {
                                                vv.child(
                                                    line(hint, 12., t.faint)
                                                        .min_w(px(0.))
                                                        .truncate(),
                                                )
                                            })
                                        })
                                        .child(
                                            button("暂不启用", false, move || self.finish(false))
                                                .disabled(move || {
                                                    self.acp_submitting.get()
                                                        || self.acp_probing.get()
                                                        || self.acp_logging_in.get()
                                                }),
                                        )
                                        .into_element();
                                }
                                if can_skip_local.get() {
                                    return button("跳过下载", false, move || self.next())
                                        .disabled(move || s.downloads.any_active())
                                        .into_element();
                                }
                                if blocked
                                    && let Some(hint) = hint_text
                                {
                                    return line(hint, 12., t.faint)
                                        .min_w(px(0.))
                                        .truncate()
                                        .into_element();
                                }
                                view().into_element()
                            }))
                            .child(dynamic(move || {
                                let (finish, blocked, _) = action_state.get();
                                let submitting = finish && self.acp_submitting.get();
                                button(
                                    if submitting {
                                        "正在连接 Agent…"
                                    } else if finish {
                                        "启用并开始使用"
                                    } else {
                                        "下一步 →"
                                    },
                                    true,
                                    move || self.next(),
                                )
                                .h(px(36.))
                                .px(px(if compact { 10. } else { 20. }))
                                .disabled(move || blocked || submitting)
                            })),
                    ),
            )
    }
}

pub fn show(s: Studio) -> AnyElement {
    let p = s.prefs.get_untracked();
    let mut required = p.needs_setup;
    let step = signal(0usize);
    let hw_rec = engine::residency::recommend();
    let hw_local_polish_ok = hw_rec.picks[0].is_some()
        && hw_rec
            .insufficient(crate::packs::Pack::Text(Polish::Balanced))
            .is_none();
    let hw_local_polish_blocked = hw_rec
        .insufficient(crate::packs::Pack::Text(Polish::Balanced))
        .is_some();
    let initial_mode = if p.needs_setup {
        if hw_local_polish_ok {
            GuideMode::Local
        } else {
            GuideMode::Cloud
        }
    } else {
        match p.execution {
            ExecutionMode::Local => GuideMode::Local,
            ExecutionMode::Cloud => GuideMode::Cloud,
            ExecutionMode::Custom => GuideMode::Hybrid,
        }
    };
    let mode = signal(initial_mode);
    let assistant_source = signal(0usize);
    let data_dir_open = signal(false);

    #[cfg(windows)]
    if s.preview {
        let arg = std::env::args().nth(11).unwrap_or_default();
        if arg == "setupmodel" {
            step.set(3);
            mode.set(GuideMode::Local);
        } else if arg == "guide3cloud" {
            step.set(3);
            mode.set(GuideMode::Cloud);
        } else if arg == "guide3hybrid" {
            step.set(3);
            mode.set(GuideMode::Hybrid);
        } else if arg == "guide6cloud" {
            step.set(6);
            assistant_source.set(1);
        } else if arg == "guidedatadir" {
            step.set(1);
            data_dir_open.set(true);
        } else if arg == "guideslide" {
            spawn(async move {
                crate::screenshot::transition().await;
                step.set(1);
            });
        } else if let Some(n) = arg
            .strip_prefix("guide")
            .and_then(|s| s.parse::<usize>().ok())
        {
            required = true;
            step.set(n.min(STEPS.len() - 1));
        }
    }

    let initial_root = if s.preview {
        let preview_dir = PathBuf::from(format!(
            r"C:\Users\example\AppData\Local\{}",
            crate::identity::PRODUCT_ID
        ));
        DataRootStatus {
            active_root: preview_dir.clone(),
            configured_root: preview_dir.clone(),
            default_root: preview_dir,
            is_custom: false,
            restart_required: false,
            fallback_notice: None,
        }
    } else if let (Some(def), Some(active)) = (
        settings_ext::default_data_dir(),
        settings_ext::effective_data_dir(),
    ) {
        settings_ext::load_data_root_status(&def, &active)
    } else {
        DataRootStatus::default()
    };

    let mut nested = s;
    nested.modal = signal(None);
    nested.tab = signal(0);
    nested.layout = signal(Layout::Pro);

    let mut assistant = s;
    assistant.prefs = signal(with_default_ask_shortcut(p.clone()));
    effect(move || {
        if step.get() == 6 {
            assistant
                .prefs
                .set(with_default_ask_shortcut(s.prefs.get_untracked()));
        }
    });
    let services_sig = computed(move || s.prefs.with(|p| p.services.clone()));
    effect(move || {
        let items = services_sig.get();
        assistant.prefs.update(|p| p.services = items);
    });

    let acp_presets = signal(Vec::<engine::cloud::wire::AcpPresetInfo>::new());
    let acp_probing = signal(false);
    let acp_logging_in = signal(false);
    let acp_submitting = signal(false);
    if !s.preview {
        // 打开向导即后台探测已安装的本地 ACP Agent，确保进入第 7 步前即可完成自动优选。
        acp_probing.set(true);
        spawn(async move {
            let res = nsh_core::element::blocking(|| {
                engine::cloud::acp_request(engine::cloud::wire::AcpRequest::DetectPresets)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            acp_probing.try_set(false);
            if let Ok(engine::cloud::wire::AcpReply::Presets(list)) = res {
                acp_presets.try_set(list);
            }
        });
    }

    let data_dir_busy = signal(false);
    let data_root_sig = signal(initial_root);
    if !s.preview {
        effect(move || {
            let _ = s.data_root_rev.get();
            if let (Some(def), Some(active)) = (
                settings_ext::default_data_dir(),
                settings_ext::effective_data_dir(),
            ) {
                data_root_sig.set(settings_ext::load_data_root_status(&def, &active));
            }
        });
    }
    let mic_heard = signal(false);
    let mic_error = signal(None::<String>);
    let mic_denied = signal(if s.preview {
        false
    } else {
        microphone_permission_denied()
    });
    let mac_ax_ok = signal(if s.preview {
        true
    } else {
        mac_perm::accessibility_granted()
    });
    let mac_screen_ok = signal(if s.preview {
        true
    } else {
        mac_perm::screen_recording_granted()
    });
    let mac_input_ok = signal(if s.preview {
        true
    } else {
        mac_perm::input_monitoring_granted()
    });
    let draft_context = signal(p.context_enabled());
    let draft_redact = signal(!p.allow_unredacted);
    let mac_perm_busy = signal(false);
    let pending_caps = signal(false);
    if !s.preview {
        let selected_mic = computed(move || s.prefs.with(|p| p.mic.clone()));
        effect(move || {
            let _ = selected_mic.get();
            mic_heard.set(false);
        });
        effect(move || {
            let _ = (s.foreground.get(), lifecycle(), s.recheck.get());
            let _ = mic_error.get();
            if step.get() == 1 {
                mic_denied.set(microphone_permission_denied());
            }
            #[cfg(target_os = "macos")]
            {
                mac_ax_ok.set(mac_perm::accessibility_granted());
                mac_screen_ok.set(mac_perm::screen_recording_granted());
                mac_input_ok.set(mac_perm::input_monitoring_granted());
            }
        });
        #[cfg(target_os = "macos")]
        {
            let poll_gen = stored(0u64);
            effect(move || {
                let cur = step.get();
                let wants_screen = cur == 4 && draft_context.get();
                let wants_caps = cur == 5
                    && (pending_caps.get()
                        || s.prefs.with(|p| {
                            crate::shortcuts::is_capslock_shortcut(&p.shortcuts.0[0].key)
                        }));
                let need_poll = (cur == 1 && !mac_ax_ok.get())
                    || (wants_screen && !mac_screen_ok.get())
                    || (wants_caps && !mac_input_ok.get())
                    || (cur == 6 && !mac_screen_ok.get());
                let epoch = poll_gen.with(|g| {
                    *g = g.wrapping_add(1);
                    *g
                });
                if need_poll {
                    spawn(async move {
                        while poll_gen.get() == epoch && s.modal.try_get() == Some(Some(DIALOG)) {
                            timer(std::time::Duration::from_millis(1500)).await;
                            if poll_gen.get() != epoch {
                                break;
                            }
                            let prev_ax = mac_ax_ok.try_get().unwrap_or(false);
                            let prev_in = mac_input_ok.try_get().unwrap_or(false);
                            let now_ax = mac_perm::accessibility_granted();
                            let now_in = mac_perm::input_monitoring_granted();
                            let _ = mac_ax_ok.try_set(now_ax);
                            let _ = mac_screen_ok.try_set(mac_perm::screen_recording_granted());
                            let _ = mac_input_ok.try_set(now_in);
                            if (!prev_ax && now_ax) || (!prev_in && now_in) {
                                crate::shortcuts::refresh_macos_after_permission();
                                if let Some(n) = s.recheck.try_get() {
                                    let _ = s.recheck.try_set(n.wrapping_add(1));
                                }
                            }
                        }
                    });
                }
            });
        }
    }
    let g = Guide {
        s,
        nested,
        assistant,
        step,
        mode,
        full: signal(if hw_local_polish_blocked {
            false
        } else {
            p.polish || (p.needs_setup && hw_local_polish_ok)
        }),
        polish: signal(Polish::Balanced),
        asr_tier_17b: signal(p.speech_model(Recognition::Dictation) == SpeechModel::Qwen17),
        cloud_idx: signal(0),
        hybrid_online_asr: signal(!hw_local_polish_blocked && hw_local_polish_ok),
        hybrid_idx: signal(0),
        key_drafts: signal(std::collections::BTreeMap::new()),
        data_root: data_root_sig,
        data_dir_open,
        data_dir_busy,
        assistant_source,
        agent_idx: signal(0),
        acp_presets,
        acp_probing,
        acp_logging_in,
        acp_submitting,
        assistant_cloud_idx: signal(0),
        level: signal(None),
        context: signal(p.context),
        draft_context,
        draft_redact,
        step_error: signal(String::new()),
        mic_heard,
        mic_error,
        mic_denied,
        mac_ax_ok,
        mac_screen_ok,
        mac_input_ok,
        mac_perm_busy,
        pending_caps,
    };

    let compact = computed(move || s.width.get() < 552.);
    let narrow = computed(move || s.width.get() < 755.);
    let close = move || {
        if g.data_dir_open.get_untracked() {
            if !g.data_dir_busy.get_untracked() {
                g.data_dir_open.set(false);
            }
        } else if s.recording_key.get_untracked().is_some() {
            s.recording_key.set(None);
        } else if g.nested.modal.get_untracked().is_some() {
            g.nested.modal.set(None);
        } else if !required {
            g.clear_secret_drafts();
            s.modal.set(None);
        }
    };
    let h = signal(0.);
    let locale = computed(move || crate::i18n::resolve(&s.prefs.with(|p| p.ui_locale.clone())));
    let palette = computed(move || s.prefs.with(|p| p.colors));
    let glass_on = computed(move || s.prefs.with(|p| p.orb.glass_enabled));
    let wiz_origin = capture_focus_origin();
    let wiz_panel = element_ref();
    restore_focus_on_unmount(wiz_panel, wiz_origin);
    dynamic(move || {
        crate::i18n::set_active(locale.get());
        nsh_core::element::provide_context(Theme::resolve_with_glass(
            palette.get(),
            dark(),
            glass_on.get(),
        ));
        let t = theme();
        let start = if s.preview || reduce_motion() { 1. } else { 0. };
        let phase = animated_value(start);
        if start < 1. {
            let _ = phase.timing(1., duration(180.), Easing::Bezier(0.22, 1., 0.36, 1.));
        }
        overlay()
            .absolute()
            .inset(px(0.))
            .top(px(if cfg!(windows) { 42. } else { 0. }))
            .bg(t.canvas_bg())
            .role(AccessibilityRole::Dialog)
            .label(crate::i18n::t("首次使用引导").into_owned())
            .element_ref(&wiz_panel)
            .bind_opacity(&phase)
            .on_cancel(close)
            .closing(move || s.modal.get().is_none())
            .when(cfg!(target_os = "macos") || !required, |v| {
                v.child(
                    view()
                        .flex_row()
                        .justify_end()
                        .items_center()
                        .gap(px(10.))
                        .when(cfg!(target_os = "macos"), |hdr| {
                            hdr.h(px(42.)).pl(px(86.)).pr(px(20.)).window_drag(true)
                        })
                        .when(!cfg!(target_os = "macos"), |hdr| {
                            hdr.min_h(px(36.)).pt(px(6.)).px(px(24.))
                        })
                        .when(!required, |v| v.child(button("关闭", false, close).h(px(26.)))),
                )
            })
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.))
                    .px(px(24.))
                    .pt(px(4.))
                    .pb(px(24.))
                    .items_center()
                    .justify_center()
                    .child(
                        view()
                            .h_full()
                            .max_h(px(580.))
                            .w_full()
                            .max_w(px(760.))
                            .flex_col()
                            .child(
                                view()
                                    .flex_1()
                                    .min_h(px(0.))
                                    .overflow_hidden()
                                    .on_layout(move |b: &Bounds<Points>| h.set(b.size.height.0))
                                    .child(dynamic(move || {
                                        let _ = narrow.get();
                                        g.panes(h)
                                    })),
                            )
                            .child(dynamic(move || g.footer(compact.get()))),
                    ),
            )
            .child(crate::workspace::dialog(g.nested))
            .child(dynamic(move || {
                if !g.data_dir_open.get() {
                    return view().into_element();
                }
                let close_dir = move || {
                    if g.data_dir_busy.try_get() == Some(false) {
                        g.data_dir_open.try_set(false);
                    }
                };
                let dir_origin = capture_focus_origin();
                let dir_panel = element_ref();
                restore_focus_on_unmount(dir_panel, dir_origin);
                let dir_start = if s.preview || reduce_motion() { 1. } else { 0. };
                let dir_scrim = animated_value(dir_start);
                let dir_phase = animated_value(dir_start);
                let dir_scale = animated_value(if dir_start < 1. { 0.975 } else { 1. });
                let dir_offset = animated_value((1. - dir_start) * 8.);
                if dir_start < 1. {
                    let ease = Easing::Bezier(0.22, 1., 0.36, 1.);
                    let _ = dir_scrim.timing(1., duration(160.), ease);
                    let _ = dir_phase.timing(1., duration(180.), ease);
                    let _ = dir_scale.timing(1., duration(180.), ease);
                    let _ = dir_offset.timing(0., duration(180.), ease);
                }
                overlay()
                    .absolute()
                    .inset(px(0.))
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .on_cancel(close_dir)
                    .child(
                        view()
                            .absolute()
                            .inset(px(0.))
                            .bg(rgba(if dark() { 0x000000ad } else { 0x0f172a4d }))
                            .bind_opacity(&dir_scrim)
                            .on_press(close_dir),
                    )
                    .child(
                        view()
                            .element_ref(&dir_panel)
                            .role(AccessibilityRole::Dialog)
                            .label(crate::i18n::t("选择数据与模型存放目录").into_owned())
                            .w_full()
                            .max_w(px(460.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(t.edge))
                            .bg(t.overlay_bg())
                            .when(t.glass, |v| v.backdrop_blur(px(12.)))
                            .shadow(menu_shadow())
                            .bind_opacity(&dir_phase)
                            .bind_scale(&dir_scale)
                            .bind_translate_y(&dir_offset)
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .px(px(20.))
                                    .py(px(14.))
                                    .border_b_1()
                                    .border_color(rgb(t.line))
                                    .child(
                                        line("选择数据与模型存放目录", 15., t.fg)
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(
                                        tool("关闭", CLOSE, close_dir)
                                            .w(px(26.))
                                            .h(px(26.))
                                            .disabled(move || g.data_dir_busy.get()),
                                    ),
                            )
                            .child(settings_ext::data_dir_dialog(
                                s,
                                g.data_root,
                                g.data_dir_busy,
                                close_dir,
                            )),
                    )
                    .into_element()
            }))
            .into_element()
    })
    .into_element()
}

/// 与下载区共用同一就绪判定：只看磁盘模型包是否为 Current，避免已停用或缺引擎时引导死锁。
fn required_packs_ready(req: &[Pack], installed: engine::Models) -> bool {
    req.iter().all(|pack| pack.status(installed) == Model::Current)
}

/// 引导选定本地方案时，自动恢复被用户先前停用（Off）的必需本地模型包。
fn ensure_packs_enabled(p: &mut crate::application::Preferences, req: &[Pack]) {
    for &pack in req {
        if pack.mode(p) == crate::application::LocalModelMode::Off {
            p.local_model_modes.remove(&pack.manifest().id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{LocalModelMode, Preferences};

    #[test]
    fn required_packs_ready_uses_disk_status_and_reenables_off_packs() {
        let mut installed = engine::Models {
            speech: [false; SpeechModel::ALL.len()],
            punctuation: false,
            polish: [Model::Missing; 3],
            text_engine: false,
        };
        installed.polish[Polish::Balanced as usize] = Model::Current;
        let req = Guide::required_for(GuideMode::Hybrid, true, false, false, Polish::Balanced);

        // 即使 text_engine 缺失或模型处于 Off，磁盘已就绪时引导不应死锁。
        assert!(required_packs_ready(&req, installed));

        let mut prefs = Preferences::default();
        prefs.local_model_modes.insert(
            Pack::Text(Polish::Balanced).manifest().id.clone(),
            LocalModelMode::Off,
        );
        assert_eq!(
            installed.enabled(&prefs).polish[Polish::Balanced as usize],
            Model::Missing
        );

        ensure_packs_enabled(&mut prefs, &req);
        assert_eq!(
            Pack::Text(Polish::Balanced).mode(&prefs),
            LocalModelMode::OnDemand
        );
        assert_eq!(
            installed.enabled(&prefs).polish[Polish::Balanced as usize],
            Model::Current
        );
    }

    #[test]
    fn guide_required_for_always_uses_balanced_4b_when_rerunning() {
        let req = Guide::required_for(GuideMode::Local, false, true, false, Polish::Balanced);
        assert_eq!(
            req,
            vec![Pack::Speech(SpeechModel::Qwen06), Pack::Text(Polish::Balanced)]
        );
    }
}
