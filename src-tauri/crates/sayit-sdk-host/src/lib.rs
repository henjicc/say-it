//! 零 Tauri 依赖的进程内 SDK / 插件 / ACP / 本地大模型 / 更新器 / Windows TSF 输入法宿主。
//!
//! 通过 `#[path]` 直接挂载主仓库规范实现，经 `HostHooks` 注入宿主回调（诊断、数据目录、
//! 迁移状态、剪贴板读取、macOS 平台桥接等），供独立原生客户端在进程内零子进程调用。

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

/// 由宿主（如 `sayit-nsh`）按需注入的回调集合；未安装的回调默认安全无操作。
#[derive(Clone, Default)]
pub struct HostHooks {
    pub diagnostics_event: Option<Arc<dyn Fn(&str, &str, serde_json::Value) + Send + Sync>>,
    pub dev_trace_mark: Option<Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>>,
    pub data_root: Option<Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>>,
    pub is_migrating: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub is_obs_port: Option<Arc<dyn Fn(u16) -> bool + Send + Sync>>,
    pub is_model_yielded: Option<Arc<dyn Fn(&str) -> bool + Send + Sync>>,
    pub clear_macos_webkit_hosts: Option<Arc<dyn Fn(&[String]) + Send + Sync>>,
    pub macos_preferred_language: Option<Arc<dyn Fn() -> Option<String> + Send + Sync>>,
    pub read_clipboard: Option<Arc<dyn Fn() -> String + Send + Sync>>,
    pub debug_log: Option<Arc<dyn Fn(&str, &str) + Send + Sync>>,
}

impl HostHooks {
    const fn empty() -> Self {
        Self {
            diagnostics_event: None,
            dev_trace_mark: None,
            data_root: None,
            is_migrating: None,
            is_obs_port: None,
            is_model_yielded: None,
            clear_macos_webkit_hosts: None,
            macos_preferred_language: None,
            read_clipboard: None,
            debug_log: None,
        }
    }
}

static HOOKS: RwLock<HostHooks> = RwLock::new(HostHooks::empty());

/// 安装或替换进程内宿主回调。
pub fn install_hooks(hooks: HostHooks) {
    let custom_connectors_home = hooks
        .data_root
        .as_ref()
        .and_then(|cb| cb())
        .map(|root| root.join("connectors"));
    if let Ok(mut slot) = HOOKS.write() {
        *slot = hooks;
    }
    providers::plugin_package::native::set_custom_home(custom_connectors_home);
    providers::apple_speech::prewarm_status_async();
}

pub(crate) fn current_hooks() -> HostHooks {
    HOOKS
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

/// 注入宿主已创建的 Tokio 运行时句柄，供 SDK / 插件 / IME 异步任务复用。
pub fn configure_runtime_handle(handle: tokio::runtime::Handle) {
    async_rt::configure_runtime_handle(handle);
}

pub(crate) fn emit_dlog(args: std::fmt::Arguments<'_>) {
    if let Some(cb) = current_hooks().debug_log {
        cb("dlog", &args.to_string());
    }
}

#[allow(dead_code)]
pub(crate) fn development_debug_log(component: &str, message: impl std::fmt::Display) {
    if let Some(cb) = current_hooks().debug_log {
        cb(component, &message.to_string());
    }
}

macro_rules! dlog {
    ($($arg:tt)*) => {{
        $crate::emit_dlog(format_args!($($arg)*));
    }};
}
pub(crate) use dlog;

// ---------- 挂载主仓库规范模块 ----------

#[path = "../../../src/async_rt.rs"]
pub(crate) mod async_rt;

#[path = "../../../src/atomic_file.rs"]
pub(crate) mod atomic_file;

#[path = "../../../src/cancellation.rs"]
pub(crate) mod cancellation;

#[path = "../../../src/i18n.rs"]
pub(crate) mod i18n;

#[path = "../../../src/nsh_wire.rs"]
pub(crate) mod nsh_wire;

#[path = "../../../src/stack_diagnostics.rs"]
pub(crate) mod stack_diagnostics;

#[path = "../../../src/temporary_audio.rs"]
pub(crate) mod temporary_audio;

#[path = "../../../src/providers/mod.rs"]
pub mod providers;

#[path = "../../../src/ime/mod.rs"]
pub(crate) mod ime;

// ---------- 供规范模块使用的轻量化内部适配层 ----------

pub(crate) mod obs_overlay {
    pub(crate) fn is_obs_overlay_port(port: u16) -> bool {
        crate::current_hooks()
            .is_obs_port
            .is_some_and(|cb| cb(port))
    }
}

#[path = "../../../src/ocr"]
pub(crate) mod ocr {
    mod types;
    #[allow(unused_imports)]
    pub(crate) use types::*;
}

#[allow(dead_code)]
pub(crate) mod macos_native {
    pub(crate) fn clear_webkit_browsing_data_for_hosts(hosts: &[String]) -> Result<(), String> {
        if let Some(cb) = crate::current_hooks().clear_macos_webkit_hosts {
            cb(hosts);
        }
        Ok(())
    }

    pub(crate) fn system_preferred_language() -> Option<String> {
        crate::current_hooks()
            .macos_preferred_language
            .and_then(|cb| cb())
    }
}

pub(crate) mod state {
    use serde::{Deserialize, Serialize};

    pub const DEFAULT_IME_SCHEMA_ID: &str = "rime_ice";
    pub const DEFAULT_IME_PAGE_SIZE: u8 = 7;
    pub const MIN_IME_PAGE_SIZE: u8 = 3;
    pub const MAX_IME_PAGE_SIZE: u8 = 9;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub enum ImeRankingMode {
        Basic,
        #[default]
        Msime,
        Sayit,
        Hybrid,
    }

    impl ImeRankingMode {
        pub fn uses_msime(self) -> bool {
            matches!(self, Self::Msime | Self::Hybrid)
        }

        pub fn uses_sayit(self) -> bool {
            matches!(self, Self::Sayit | Self::Hybrid)
        }
    }

    fn deserialize_ime_ranking<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<ImeRankingMode, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Ranking {
            Mode(ImeRankingMode),
            Legacy(bool),
        }
        Ok(match Ranking::deserialize(d)? {
            Ranking::Mode(mode) => mode,
            Ranking::Legacy(true) => ImeRankingMode::Sayit,
            Ranking::Legacy(false) => ImeRankingMode::Basic,
        })
    }

    #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(default, rename_all = "camelCase")]
    pub struct ImeSettings {
        pub enabled: bool,
        pub schema_id: String,
        pub shuangpin_scheme: Option<String>,
        pub learning_enabled: bool,
        pub autocorrect_enabled: bool,
        pub fuzzy_pinyin: bool,
        pub shift_toggle_en: bool,
        pub page_size: u8,
        pub screen_hotwords_enabled: bool,
        #[serde(
            alias = "aiRerankEnabled",
            deserialize_with = "deserialize_ime_ranking"
        )]
        pub ranking_mode: ImeRankingMode,
        pub ai_completion_enabled: bool,
        pub ai_correction_enabled: bool,
        pub grammar_model_enabled: bool,
    }

    impl Default for ImeSettings {
        fn default() -> Self {
            Self {
                enabled: false,
                schema_id: DEFAULT_IME_SCHEMA_ID.to_string(),
                shuangpin_scheme: None,
                learning_enabled: true,
                autocorrect_enabled: true,
                fuzzy_pinyin: false,
                shift_toggle_en: true,
                page_size: DEFAULT_IME_PAGE_SIZE,
                screen_hotwords_enabled: true,
                ranking_mode: ImeRankingMode::default(),
                ai_completion_enabled: false,
                ai_correction_enabled: true,
                grammar_model_enabled: false,
            }
        }
    }

    impl ImeSettings {
        pub fn normalized(mut self) -> Self {
            let is_safe_schema = |value: &str| {
                !value.is_empty()
                    && value.len() <= 64
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            };
            let trimmed_schema = self.schema_id.trim();
            self.schema_id = if is_safe_schema(trimmed_schema) {
                trimmed_schema.to_string()
            } else {
                DEFAULT_IME_SCHEMA_ID.to_string()
            };
            self.shuangpin_scheme = self
                .shuangpin_scheme
                .as_deref()
                .map(str::trim)
                .filter(|value| is_safe_schema(value))
                .map(ToString::to_string);
            self.page_size = self.page_size.clamp(MIN_IME_PAGE_SIZE, MAX_IME_PAGE_SIZE);
            self
        }
    }
}

#[path = "../../../src/active_app_context"]
pub(crate) mod active_app_context {
    use serde::Serialize;

    mod blocked;
    mod redact;

    #[allow(unused_imports)]
    pub(crate) use blocked::{
        is_blocked_app_name, normalized_app_stem, BUILTIN_SENSITIVE_APPS, DEFAULT_MAX_CHARS,
    };
    pub(crate) use redact::redact_sensitive_text;

    const NATIVE_ENOUGH_CHARS: usize = 200;

    #[derive(Clone, Copy, Debug)]
    pub struct ActivationTarget {
        pub window_handle: isize,
        pub process_id: u32,
        pub cursor_position: Option<(i32, i32)>,
    }

    #[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
    #[serde(rename_all = "camelCase")]
    pub enum CaptureStatus {
        Captured,
        #[default]
        Empty,
        Blocked,
        Sensitive,
        TimedOut,
        Unsupported,
        Failed,
    }

    #[derive(Clone, Debug, Default, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct CapturedActiveAppContext {
        pub status: CaptureStatus,
        pub app_name: String,
        pub process_name: String,
        pub window_title: Option<String>,
        pub selected_text: Option<String>,
        pub focused_text: Option<String>,
        pub caret_context: Option<String>,
        pub visible_text: Vec<String>,
        pub document_text: Vec<String>,
        pub ocr_text: Vec<String>,
    }

    impl CapturedActiveAppContext {
        #[allow(dead_code)]
        pub fn needs_ocr_supplement(&self) -> bool {
            if matches!(self.status, CaptureStatus::Sensitive | CaptureStatus::Blocked) {
                return false;
            }
            let chars: usize = [&self.selected_text, &self.focused_text, &self.caret_context]
                .into_iter()
                .flatten()
                .chain(self.visible_text.iter())
                .chain(self.document_text.iter())
                .map(|text| text.chars().count())
                .sum();
            chars < NATIVE_ENOUGH_CHARS
        }

        #[allow(dead_code)]
        pub fn with_ocr(mut self, ocr: &CapturedActiveAppContext) -> Self {
            if ocr.status != CaptureStatus::Captured || ocr.ocr_text.is_empty() {
                return self;
            }
            let normalize_key = |value: &str| -> String {
                value
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .to_lowercase()
            };
            let native_pool: Vec<String> = [
                &self.window_title,
                &self.selected_text,
                &self.focused_text,
                &self.caret_context,
            ]
            .into_iter()
            .flatten()
            .chain(self.visible_text.iter())
            .chain(self.document_text.iter())
            .flat_map(|text| text.lines())
            .map(normalize_key)
            .filter(|line| !line.is_empty())
            .collect();

            let mut seen_ocr = std::collections::HashSet::new();
            let mut deduped = Vec::with_capacity(ocr.ocr_text.len());
            for line in &ocr.ocr_text {
                let key = normalize_key(line);
                if key.is_empty() || !seen_ocr.insert(key.clone()) {
                    continue;
                }
                let key_chars = key.chars().count();
                let covered = native_pool.iter().any(|native| {
                    native == &key || (key_chars >= 6 && native.contains(key.as_str()))
                });
                if !covered {
                    deduped.push(line.clone());
                }
            }
            if deduped.is_empty() {
                return self;
            }
            self.ocr_text = deduped;
            self.status = CaptureStatus::Captured;
            self
        }

        pub fn format_for_prompt(&self) -> String {
            if self.status != CaptureStatus::Captured {
                return String::new();
            }
            let mut lines = Vec::new();
            if !self.app_name.is_empty() {
                lines.push(format!("应用：{}", self.app_name));
            }
            if let Some(title) = self.window_title.as_deref().filter(|v| !v.is_empty()) {
                lines.push(format!("窗口：{title}"));
            }
            if let Some(value) = self.selected_text.as_deref().filter(|v| !v.is_empty()) {
                lines.push(format!("选中文本：{value}"));
            }
            if let Some(value) = self.focused_text.as_deref().filter(|v| !v.is_empty()) {
                lines.push(format!("当前输入区域：{value}"));
            }
            if let Some(value) = self.caret_context.as_deref().filter(|v| !v.is_empty()) {
                lines.push(format!("光标附近内容：{value}"));
            }
            if !self.visible_text.is_empty() {
                lines.push(format!("当前可见文字：{}", self.visible_text.join("\n")));
            }
            if !self.document_text.is_empty() {
                lines.push(format!("当前文档文字：{}", self.document_text.join("\n")));
            }
            if !self.ocr_text.is_empty() {
                lines.push(format!("窗口可见文字：{}", self.ocr_text.join("\n")));
            }
            lines.join("\n")
        }
    }
}

#[path = "../../../src/application"]
pub(crate) mod application {
    pub(crate) mod assistant_tts;
    pub(crate) mod customization;
    pub(crate) mod official_models;
    #[allow(dead_code)]
    pub(crate) mod updater;

    #[allow(dead_code)]
    pub(crate) mod data_root {
        use std::path::PathBuf;

        pub(crate) fn current_data_root() -> Option<PathBuf> {
            crate::current_hooks().data_root.and_then(|cb| cb())
        }

        pub(crate) fn is_migrating() -> bool {
            crate::current_hooks()
                .is_migrating
                .is_some_and(|cb| cb())
        }
    }

    #[allow(dead_code)]
    pub(crate) mod diagnostics {
        use serde_json::Value;

        pub(crate) fn event(level: &str, name: &str, fields: Value) {
            if let Some(cb) = crate::current_hooks().diagnostics_event {
                cb(level, name, fields);
            }
        }

        pub(crate) fn redact_paths(text: &str) -> String {
            let mut out = text.to_string();
            let mut prefixes: Vec<(String, &'static str)> = Vec::new();
            if let Some(root) = super::data_root::current_data_root() {
                let s = root
                    .to_string_lossy()
                    .trim_end_matches(['\\', '/'])
                    .to_string();
                if s.len() >= 4 {
                    prefixes.push((s, "<data_root>"));
                }
            }
            for env_key in ["USERPROFILE", "HOME"] {
                if let Ok(val) = std::env::var(env_key) {
                    let s = val.trim_end_matches(['\\', '/']).to_string();
                    if s.len() >= 4 {
                        prefixes.push((s, "<home>"));
                    }
                }
            }
            prefixes.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
            for (prefix, replacement) in prefixes {
                out = replace_path_prefix(&out, &prefix, replacement);
                if prefix.contains('\\') {
                    let escaped = prefix.replace('\\', "\\\\");
                    out = replace_path_prefix(&out, &escaped, replacement);
                }
                let alt = if prefix.contains('\\') {
                    prefix.replace('\\', "/")
                } else {
                    prefix.replace('/', "\\")
                };
                if alt != prefix {
                    out = replace_path_prefix(&out, &alt, replacement);
                }
            }
            for marker in ["\\\\users\\\\", "\\users\\", "/users/", "/home/"] {
                let mut cursor = 0;
                while cursor < out.len() {
                    let lower = out[cursor..].to_ascii_lowercase();
                    let Some(pos) = lower.find(marker) else {
                        break;
                    };
                    let name_start = cursor + pos + marker.len();
                    let rest = &out[name_start..];
                    let name_len = rest
                        .find(|c: char| {
                            matches!(c, '\\' | '/' | '"' | '\'' | '\r' | '\n' | ';' | ',' | ')' | ']')
                        })
                        .unwrap_or(rest.len());
                    if name_len > 0 && &rest[..name_len] != "<user>" {
                        out.replace_range(name_start..name_start + name_len, "<user>");
                        cursor = name_start + "<user>".len();
                    } else {
                        cursor = name_start + name_len;
                    }
                }
            }
            out
        }

        fn replace_path_prefix(text: &str, prefix: &str, replacement: &str) -> String {
            if prefix.is_empty() {
                return text.to_string();
            }
            let needle = prefix.to_ascii_lowercase();
            let mut out = text.to_string();
            let mut cursor = 0;
            while cursor < out.len() {
                let lower = out[cursor..].to_ascii_lowercase();
                let Some(pos) = lower.find(&needle) else {
                    break;
                };
                let start = cursor + pos;
                let end = start + prefix.len();
                out.replace_range(start..end, replacement);
                cursor = start + replacement.len();
            }
            out
        }
    }

    #[allow(dead_code)]
    pub(crate) mod dev_trace {
        use serde_json::Value;

        pub(crate) const HTTP_RESPONSE: &str = "trace.httpResponse";

        pub(crate) fn mark(name: &str, data: Value) {
            if let Some(cb) = crate::current_hooks().dev_trace_mark {
                cb(name, data);
            }
        }
    }

    #[allow(dead_code)]
    pub(crate) mod model_residency {
        pub(crate) fn is_yielded(plugin_id: &str) -> bool {
            crate::current_hooks()
                .is_model_yielded
                .is_some_and(|cb| cb(plugin_id))
        }
    }

    #[allow(dead_code)]
    pub(crate) mod learning {
        use serde::{Deserialize, Serialize};

        #[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
        #[serde(rename_all = "camelCase")]
        pub struct LearningRule {
            pub id: String,
            pub pair_key: String,
            pub before_text: String,
            pub after_text: String,
            pub app_name: String,
            pub scope: String,
            pub origin: String,
            pub status: String,
            pub evidence_count: u32,
            pub confirmed_count: u32,
            pub negative_count: u32,
            pub last_used_at: Option<i64>,
            pub hotword_suggested: bool,
        }
    }

    #[allow(dead_code)]
    pub(crate) mod snippets {
        use std::sync::{OnceLock, RwLock};

        use crate::ime::pinyin_table::PinyinTable;

        const MAX_SHORTCUT_CODE_CHARS: usize = 24;

        static SHARED_PINYIN_TABLE: OnceLock<RwLock<PinyinTable>> = OnceLock::new();

        pub(crate) fn shared_pinyin_table() -> &'static RwLock<PinyinTable> {
            SHARED_PINYIN_TABLE.get_or_init(|| RwLock::new(PinyinTable::default()))
        }

        pub(crate) fn refresh_shared_pinyin(loaded: PinyinTable) {
            if let Ok(mut guard) = shared_pinyin_table().write() {
                *guard = loaded;
            }
        }

        pub(crate) fn normalize_shortcut_code(raw: &str) -> String {
            raw.trim()
                .chars()
                .filter(|ch| ch.is_ascii_alphabetic())
                .take(MAX_SHORTCUT_CODE_CHARS)
                .map(|ch| ch.to_ascii_lowercase())
                .collect()
        }

        #[derive(Clone, Copy)]
        struct LocalDateTimeParts {
            year: u16,
            month: u8,
            day: u8,
            hour: u8,
            minute: u8,
            weekday: u8,
        }

        #[cfg(windows)]
        fn current_local_datetime() -> LocalDateTimeParts {
            let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            LocalDateTimeParts {
                year: st.wYear,
                month: st.wMonth as u8,
                day: st.wDay as u8,
                hour: st.wHour as u8,
                minute: st.wMinute as u8,
                weekday: (st.wDayOfWeek % 7) as u8,
            }
        }

        #[cfg(not(windows))]
        fn current_local_datetime() -> LocalDateTimeParts {
            use std::ffi::{c_char, c_int, c_long};
            #[repr(C)]
            struct Tm {
                tm_sec: c_int,
                tm_min: c_int,
                tm_hour: c_int,
                tm_mday: c_int,
                tm_mon: c_int,
                tm_year: c_int,
                tm_wday: c_int,
                tm_yday: c_int,
                tm_isdst: c_int,
                tm_gmtoff: c_long,
                tm_zone: *const c_char,
            }
            extern "C" {
                fn localtime_r(timep: *const i64, result: *mut Tm) -> *mut Tm;
            }
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let mut out = std::mem::MaybeUninit::<Tm>::zeroed();
            let ptr = unsafe { localtime_r(&secs, out.as_mut_ptr()) };
            if ptr.is_null() {
                return LocalDateTimeParts {
                    year: 1970,
                    month: 1,
                    day: 1,
                    hour: 0,
                    minute: 0,
                    weekday: 4,
                };
            }
            let tm = unsafe { out.assume_init() };
            LocalDateTimeParts {
                year: (tm.tm_year + 1900).max(0) as u16,
                month: (tm.tm_mon + 1).clamp(1, 12) as u8,
                day: tm.tm_mday.clamp(1, 31) as u8,
                hour: tm.tm_hour.clamp(0, 23) as u8,
                minute: tm.tm_min.clamp(0, 59) as u8,
                weekday: (tm.tm_wday.rem_euclid(7)) as u8,
            }
        }

        fn weekday_zh(weekday: u8) -> &'static str {
            match weekday % 7 {
                0 => "星期日",
                1 => "星期一",
                2 => "星期二",
                3 => "星期三",
                4 => "星期四",
                5 => "星期五",
                _ => "星期六",
            }
        }

        /// 单次扫描渲染动态变量（`{{date}}`、`{{time}}`、`{{datetime}}`、`{{weekday}}`、`{{clipboard}}`），
        /// 避免剪贴板内容触发二次展开。
        pub(crate) fn render_snippet_content(template: &str) -> String {
            if !template.contains("{{") {
                return template.to_string();
            }
            let now = current_local_datetime();
            let mut clipboard_cache: Option<String> = None;
            let mut out = String::with_capacity(template.len());
            let mut rest = template;
            while let Some(open_idx) = rest.find("{{") {
                out.push_str(&rest[..open_idx]);
                let after_open = &rest[open_idx + 2..];
                let Some(close_idx) = after_open.find("}}") else {
                    out.push_str(&rest[open_idx..]);
                    return out;
                };
                let token = after_open[..close_idx].trim().to_ascii_lowercase();
                match token.as_str() {
                    "date" => {
                        out.push_str(&format!("{:04}-{:02}-{:02}", now.year, now.month, now.day));
                    }
                    "time" => {
                        out.push_str(&format!("{:02}:{:02}", now.hour, now.minute));
                    }
                    "datetime" => {
                        out.push_str(&format!(
                            "{:04}-{:02}-{:02} {:02}:{:02}",
                            now.year, now.month, now.day, now.hour, now.minute
                        ));
                    }
                    "weekday" => {
                        out.push_str(weekday_zh(now.weekday));
                    }
                    "clipboard" => {
                        let text = clipboard_cache.get_or_insert_with(|| {
                            crate::current_hooks()
                                .read_clipboard
                                .map(|cb| cb())
                                .unwrap_or_default()
                        });
                        out.push_str(text);
                    }
                    _ => {
                        out.push_str(&rest[open_idx..open_idx + 2 + close_idx + 2]);
                    }
                }
                rest = &after_open[close_idx + 2..];
            }
            out.push_str(rest);
            out
        }
    }
}

// ---------- 对外公开模块 ----------

pub mod browser_login;
pub mod host;
#[cfg(windows)]
pub mod ime_host;

pub use active_app_context::{ActivationTarget, CaptureStatus, CapturedActiveAppContext};
pub use application::learning::LearningRule;
pub use host::local_llm;
pub use state::{ImeRankingMode, ImeSettings, DEFAULT_IME_SCHEMA_ID};
