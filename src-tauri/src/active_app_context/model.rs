use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub(crate) const NATIVE_TEXT_CAPTURE_TIMEOUT: Duration = Duration::from_millis(800);
pub(crate) const OCR_CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const DICTATION_RESOLVE_WAIT: Duration = Duration::from_millis(150);
pub(crate) const DEFAULT_MAX_CHARS: usize = 3_000;
/// 软件提供的文字不足这么多字时截图识别补上，见 `CapturedActiveAppContext::needs_ocr_supplement`。
const NATIVE_ENOUGH_CHARS: usize = 200;
pub(crate) const ABSOLUTE_MAX_CHARS: usize = 6_000;
pub(crate) const SUMMARY_PREVIEW_CHARS: usize = 500;
/// 窗口截图长边像素上限的默认值；调试窗口可临时覆盖，见 `CaptureOptions::max_capture_side_override`。
pub(crate) const DEFAULT_MAX_CAPTURE_SIDE: u32 = 1_600;

/// 内置敏感安全软件兜底名单（即使用户未在黑名单里手动配置也不得采集屏幕上下文或截图）。
pub(crate) const BUILTIN_SENSITIVE_APPS: &[&str] = &[
    "1password",
    "keepass",
    "keepassxc",
    "bitwarden",
    "enpass",
    "lastpass",
    "dashlane",
    "roboform",
    "credentialuibroker",
    "keychain access",
    "passwords",
    "securityagent",
    "localauthenticationuiagent",
    "strongbox",
    "macpass",
    "nordpass",
    "protonpass",
    "proton pass",
];

/// 本地化系统敏感应用显示名（精确匹配，避免短词条误伤其他应用）。
const BUILTIN_SENSITIVE_EXACT_NAMES: &[&str] = &["密码", "钥匙串访问"];

/// macOS 敏感应用与系统密码授权进程的 Bundle ID 前缀/精确值（小写比较）。
pub(crate) const BUILTIN_SENSITIVE_BUNDLE_IDS: &[&str] = &[
    "com.apple.passwords",
    "com.apple.keychainaccess",
    "com.apple.securityagent",
    "com.apple.localauthenticationuiagent",
    "com.1password",
    "com.agilebits.onepassword",
    "com.bitwarden",
    "org.keepassxc",
    "in.sinew.enpass",
    "com.lastpass",
    "com.dashlane",
    "com.roboform",
    "com.strongboxsafe.strongbox",
    "com.macpass",
    "com.nordpass",
    "ch.protonmail.pass",
    "me.proton.pass",
];

pub(crate) fn normalized_app_stem(raw: &str) -> String {
    let trimmed = raw.trim();
    // 同时按 `/` 与 `\` 取末段，避免非 Windows 平台处理 Windows 路径时把整条路径当成文件名。
    let file_name = trimmed
        .rsplit(['\\', '/'])
        .find(|segment| !segment.is_empty())
        .unwrap_or(trimmed);
    let lower = file_name.trim().to_ascii_lowercase();
    lower
        .strip_suffix(".exe")
        .or_else(|| lower.strip_suffix(".app"))
        .unwrap_or(&lower)
        .trim()
        .to_string()
}

pub(crate) fn is_blocked_app_name(name: &str, blocked_apps: &[String]) -> bool {
    let stem = normalized_app_stem(name);
    if stem.is_empty() {
        return false;
    }
    if BUILTIN_SENSITIVE_EXACT_NAMES.contains(&stem.as_str())
        || BUILTIN_SENSITIVE_APPS
            .iter()
            .any(|builtin| stem == *builtin || stem.contains(builtin))
    {
        return true;
    }
    // 用户自定义名单按规范化应用名精确匹配，避免短词条（如 "qq"、"code"）误拦其他软件。
    blocked_apps.iter().any(|entry| {
        let blocked = normalized_app_stem(entry);
        !blocked.is_empty() && stem == blocked
    })
}

pub(crate) fn is_blocked_app_bundle_id(bundle_id: &str, blocked_apps: &[String]) -> bool {
    let normalized = bundle_id.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if BUILTIN_SENSITIVE_BUNDLE_IDS.iter().any(|builtin| {
        normalized == *builtin
            || normalized
                .strip_prefix(builtin)
                .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('-'))
    }) {
        return true;
    }
    blocked_apps.iter().any(|entry| {
        let blocked = entry.trim().to_ascii_lowercase();
        !blocked.is_empty() && normalized == blocked
    })
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn is_blocked_app_identity(
    process_name: &str,
    app_name: &str,
    blocked_apps: &[String],
) -> bool {
    is_blocked_app_identity_with_bundle(process_name, app_name, None, blocked_apps)
}

pub(crate) fn is_blocked_app_identity_with_bundle(
    process_name: &str,
    app_name: &str,
    bundle_id: Option<&str>,
    blocked_apps: &[String],
) -> bool {
    is_blocked_app_name(process_name, blocked_apps)
        || is_blocked_app_name(app_name, blocked_apps)
        || bundle_id.is_some_and(|id| is_blocked_app_bundle_id(id, blocked_apps))
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ActiveAppContextExtractionMethod {
    NativeText,
    Ocr,
}

impl Default for ActiveAppContextExtractionMethod {
    fn default() -> Self {
        Self::NativeText
    }
}

impl<'de> Deserialize<'de> for ActiveAppContextExtractionMethod {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(match value.as_str() {
            Some("ocr") => Self::Ocr,
            _ => Self::NativeText,
        })
    }
}

impl ActiveAppContextExtractionMethod {
    pub(crate) fn timeout(self) -> Duration {
        match self {
            Self::NativeText => NATIVE_TEXT_CAPTURE_TIMEOUT,
            Self::Ocr => OCR_CAPTURE_TIMEOUT,
        }
    }
}


/// 前台软件的轻量标识。只读取本进程可直接取得的窗口元信息，不涉及正文提取、
/// UIA 或 OCR，因此可以在每次听写启动时无条件调用。
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppIdentity {
    /// 可执行文件名，如 `Code.exe`。应用规则以它为匹配键。
    pub(crate) process_name: String,
    /// 去掉扩展名的显示名，如 `Code`。
    pub(crate) app_name: String,
    pub(crate) window_title: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ActivationTarget {
    pub(crate) window_handle: isize,
    pub(crate) process_id: u32,
    /// 全局快捷键触发时鼠标仍通常停在刚点击的输入区。该坐标仅在本次捕获中用于
    /// 定点定位辅助功能元素，不会持久化或发送到模型。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    pub(crate) cursor_position: Option<(i32, i32)>,
}

/// 注入前对当前焦点控件的检查结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TargetInjectionCheck {
    pub(crate) is_sensitive: bool,
    /// `Some(true)` 可输入，`Some(false)` 确定不可输入，`None` 无法判断（保守放行）。
    pub(crate) editable: Option<bool>,
}

#[derive(Clone)]
pub(crate) struct CaptureOptions {
    pub(crate) deadline: Instant,
    pub(crate) max_chars: usize,
    pub(crate) debug: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) occluding_window_handle: Option<isize>,
    pub(crate) method: ActiveAppContextExtractionMethod,
    pub(crate) ocr_provider: crate::providers::capabilities::OcrProvider,
    pub(crate) selection_only: bool,
    /// 仅在 `selection_only` 下生效：无障碍读不到选区时能否按复制键从剪贴板回退。
    /// 默认关闭，听写启动与说话过程中绝不模拟按键或碰剪贴板，避免干扰前台窗口与当前按键。
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) copy_selection: bool,
    /// 仅调试窗口会设置：覆盖截图长边像素上限（默认见 `screen_capture::MAX_CAPTURE_SIDE`）。
    pub(crate) max_capture_side_override: Option<u32>,
}

impl CaptureOptions {
    pub(crate) fn for_method(
        method: ActiveAppContextExtractionMethod,
        ocr_provider: crate::providers::capabilities::OcrProvider,
    ) -> Self {
        Self {
            deadline: Instant::now() + method.timeout(),
            max_chars: DEFAULT_MAX_CHARS,
            debug: false,
            occluding_window_handle: None,
            method,
            ocr_provider,
            selection_only: false,
            copy_selection: false,
            max_capture_side_override: None,
        }
    }

    /// 听写读软件上下文的固定做法：先读软件提供的原生文字，不足阈值时再按需截图识别补全
    /// （见 `CapturedActiveAppContext::needs_ocr_supplement`）。
    pub(crate) fn for_context(ocr_provider: crate::providers::capabilities::OcrProvider) -> Self {
        Self::for_method(ActiveAppContextExtractionMethod::default(), ocr_provider)
    }

    /// 同样的设置改成截图识别，截止时间从现在重新算。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    pub(crate) fn as_ocr(&self, ocr_provider: crate::providers::capabilities::OcrProvider) -> Self {
        Self {
            deadline: Instant::now() + OCR_CAPTURE_TIMEOUT,
            method: ActiveAppContextExtractionMethod::Ocr,
            ocr_provider,
            ..self.clone()
        }
    }
}

impl Default for CaptureOptions {
    fn default() -> Self {
        Self::for_method(
            ActiveAppContextExtractionMethod::default(),
            crate::providers::capabilities::OcrProvider::default_local(),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CaptureStatus {
    Captured,
    #[default]
    Empty,
    Blocked,
    Sensitive,
    TimedOut,
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    Unsupported,
    Failed,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
#[serde(rename_all = "camelCase")]
pub(crate) enum ContextSource {
    Accessibility,
    Ia2Text,
    UiaTextPattern,
    Win32Message,
    OfficeNative,
    Msaa,
    ClipboardDeep,
    Ocr,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContextBounds {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

// OCR 数据结构上提到 `crate::ocr`（providers 与本模块共用）；这里保留原路径的再导出。
#[cfg(any(windows, target_os = "macos", test))]
#[allow(unused_imports)]
pub(crate) use crate::ocr::NormalizedRegion;
pub(crate) use crate::ocr::OcrTextBlock;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CapturedActiveAppContext {
    pub(crate) status: CaptureStatus,
    pub(crate) capture_method: ActiveAppContextExtractionMethod,
    pub(crate) source: Option<ContextSource>,
    pub(crate) app_name: String,
    pub(crate) process_name: String,
    pub(crate) process_id: u32,
    pub(crate) window_title: Option<String>,
    pub(crate) selected_text: Option<String>,
    pub(crate) selection_bounds: Option<ContextBounds>,
    pub(crate) selection_editable: Option<bool>,
    pub(crate) focused_text: Option<String>,
    pub(crate) caret_context: Option<String>,
    pub(crate) visible_text: Vec<String>,
    pub(crate) document_text: Vec<String>,
    pub(crate) ocr_text: Vec<String>,
    pub(crate) ocr_blocks: Vec<OcrTextBlock>,
    pub(crate) screenshot_width: u32,
    pub(crate) screenshot_height: u32,
    pub(crate) screenshot_elapsed_ms: u64,
    pub(crate) model_init_ms: u64,
    pub(crate) ocr_elapsed_ms: u64,
    pub(crate) screenshot_data_url: Option<String>,
    pub(crate) diagnostics: Vec<String>,
    pub(crate) elapsed_ms: u64,
    pub(crate) truncated: bool,
    /// 开了动态上下文时，说话过程中补充的内容。
    pub(crate) dynamic: Vec<super::dynamic::DynamicEntry>,
    /// 开了动态上下文时，一串（开口后的毫秒数，当时已识别的字数），见 `annotate_references`。
    #[serde(skip)]
    pub(crate) spoken: Vec<(u64, usize)>,
}

impl CapturedActiveAppContext {
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    pub(crate) fn with_status(status: CaptureStatus) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    /// 给整理结果里的“这个”“这里”补上说话时选中或鼠标指着的内容，见 `references.rs`。
    pub(crate) fn annotate_references(&self, raw: &str, output: &str) -> String {
        super::references::annotate_references(raw, output, &self.dynamic, &self.spoken)
    }

    /// 软件提供的文字（选区、输入框、可见文字、文档文字）不足这么多字时要截图识别补上：自绘界面、
    /// 画布、远程桌面往往只给得出窗口标题或一个输入框。密码框、黑名单不补。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    pub(crate) fn needs_ocr_supplement(&self) -> bool {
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

    /// 把截图识别到的窗口文字补进来，已经读到的选区、输入框照留，并去除与原生文字重复的 OCR 行。
    /// 识别失败或没识别到字时原样返回；原来一个字都没读到时，来源记为截图识别。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    pub(crate) fn with_ocr(mut self, ocr: &CapturedActiveAppContext) -> Self {
        if ocr.status != CaptureStatus::Captured || ocr.ocr_text.is_empty() {
            return self;
        }
        let had_text = self.status == CaptureStatus::Captured && !self.text_lines().is_empty()
            || self.selected_text.is_some()
            || self.focused_text.is_some()
            || self.caret_context.is_some();
        let deduped = self.dedupe_ocr_lines(&ocr.ocr_text);
        if deduped.is_empty() {
            return self;
        }
        self.ocr_text = deduped;
        self.ocr_blocks = ocr.ocr_blocks.clone();
        self.screenshot_width = ocr.screenshot_width;
        self.screenshot_height = ocr.screenshot_height;
        self.screenshot_elapsed_ms = ocr.screenshot_elapsed_ms;
        self.screenshot_data_url = ocr.screenshot_data_url.clone();
        self.model_init_ms = ocr.model_init_ms;
        self.ocr_elapsed_ms = ocr.ocr_elapsed_ms;
        self.truncated |= ocr.truncated;
        self.status = CaptureStatus::Captured;
        if !had_text {
            self.source = Some(ContextSource::Ocr);
        }
        self
    }

    /// 去除 OCR 结果中与已读取原生文本（标题/选区/输入框/可见/文档）重复或被包含的行，
    /// 以及 OCR 自身重复的行，避免挤占提示词 3,000 字预算。
    #[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
    fn dedupe_ocr_lines(&self, ocr_lines: &[String]) -> Vec<String> {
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
        let mut out = Vec::with_capacity(ocr_lines.len());
        for line in ocr_lines {
            let key = normalize_key(line);
            if key.is_empty() || !seen_ocr.insert(key.clone()) {
                continue;
            }
            let key_chars = key.chars().count();
            let covered_by_native = native_pool.iter().any(|native| {
                native == &key || (key_chars >= 6 && native.contains(key.as_str()))
            });
            if !covered_by_native {
                out.push(line.clone());
            }
        }
        out
    }

    /// 窗口里读到的大段文字：原生读取的可见文字、文档文字和 OCR 文字。
    pub(crate) fn text_lines(&self) -> Vec<String> {
        [&self.visible_text, &self.document_text, &self.ocr_text]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }

    /// 说话过程中的操作排在应用、窗口、选区之后，大段窗口文字之前：本地整理模型只看开头一段。
    /// 有这一段时整体仍守住默认字数上限，超出的从窗口文字末尾截掉。
    pub(crate) fn format_for_prompt(&self) -> String {
        self.format_with_dynamic(&self.dynamic)
    }

    /// 带上另给的动态记录排版：听写过程中记录还在增加，不必为此复制整份上下文。
    pub(crate) fn format_with_dynamic(&self, entries: &[super::dynamic::DynamicEntry]) -> String {
        let captured = self.status == CaptureStatus::Captured;
        let seen = match captured {
            true => self.selected_text.iter().cloned().chain(self.text_lines()).collect(),
            false => Vec::new(),
        };
        let dynamic = super::dynamic::format_entries(entries, &seen);
        if !captured {
            return dynamic;
        }
        let mut lines = Vec::new();
        if !self.app_name.is_empty() {
            lines.push(format!("应用：{}", self.app_name));
        }
        if let Some(title) = self
            .window_title
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            lines.push(format!("窗口：{title}"));
        }
        if let Some(value) = self
            .selected_text
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            lines.push(format!("选中文本：{value}"));
        }
        if let Some(value) = self
            .focused_text
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            lines.push(format!("当前输入区域：{value}"));
        }
        if let Some(value) = self
            .caret_context
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            lines.push(format!("光标附近内容：{value}"));
        }
        if !dynamic.is_empty() {
            lines.push(dynamic.clone());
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
        let text = lines.join("\n");
        match dynamic.is_empty() {
            true => text,
            false => super::normalize::truncate_chars(&text, DEFAULT_MAX_CHARS).0,
        }
    }

    #[cfg(windows)]
    pub(crate) fn has_text_content(&self) -> bool {
        self.selected_text
            .as_deref()
            .is_some_and(|value| !value.is_empty())
            || self
                .focused_text
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            || self
                .caret_context
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            || !self.visible_text.is_empty()
            || !self.document_text.is_empty()
            || !self.ocr_text.is_empty()
    }

    /// 窗口元信息由本进程直接读取，不能让跨进程正文读取失败时一并丢失。
    /// 这也让智能整理至少能获知用户正在使用的应用和窗口场景。
    pub(crate) fn has_prompt_metadata(&self) -> bool {
        !self.app_name.trim().is_empty()
            || self
                .window_title
                .as_deref()
                .is_some_and(|value| !value.trim().is_empty())
    }

    pub(crate) fn use_metadata_fallback(&mut self, reason: impl Into<String>) -> bool {
        if matches!(
            self.status,
            CaptureStatus::Blocked | CaptureStatus::Sensitive
        ) || !self.has_prompt_metadata()
        {
            return false;
        }
        self.status = CaptureStatus::Captured;
        self.diagnostics.push(reason.into());
        true
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActiveAppContextSummary {
    pub(crate) status: CaptureStatus,
    pub(crate) capture_method: ActiveAppContextExtractionMethod,
    pub(crate) source: Option<ContextSource>,
    pub(crate) app_name: String,
    pub(crate) process_name: String,
    pub(crate) window_title: Option<String>,
    pub(crate) preview: String,
    pub(crate) elapsed_ms: u64,
    pub(crate) truncated: bool,
}

impl From<&CapturedActiveAppContext> for ActiveAppContextSummary {
    fn from(value: &CapturedActiveAppContext) -> Self {
        Self {
            status: value.status,
            capture_method: value.capture_method,
            source: value.source,
            app_name: value.app_name.clone(),
            process_name: value.process_name.clone(),
            window_title: value.window_title.clone(),
            preview: super::normalize::truncate_chars(
                &value.format_for_prompt(),
                SUMMARY_PREVIEW_CHARS,
            )
            .0,
            elapsed_ms: value.elapsed_ms,
            truncated: value.truncated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_method_defaults_to_platform_method() {
        #[derive(Deserialize)]
        #[serde(default)]
        struct Wrapper {
            method: ActiveAppContextExtractionMethod,
        }
        impl Default for Wrapper {
            fn default() -> Self {
                Self {
                    method: ActiveAppContextExtractionMethod::default(),
                }
            }
        }
        let value: Wrapper = serde_json::from_str("{}").unwrap();
        assert_eq!(value.method, ActiveAppContextExtractionMethod::NativeText);
    }

    #[test]
    fn extraction_method_serializes_both_values_and_rejects_unknown_to_default() {
        assert_eq!(
            serde_json::to_string(&ActiveAppContextExtractionMethod::NativeText).unwrap(),
            "\"nativeText\""
        );
        assert_eq!(
            serde_json::to_string(&ActiveAppContextExtractionMethod::Ocr).unwrap(),
            "\"ocr\""
        );
        assert_eq!(
            serde_json::from_str::<ActiveAppContextExtractionMethod>("\"futureMethod\"").unwrap(),
            ActiveAppContextExtractionMethod::NativeText
        );
        assert_eq!(
            serde_json::from_str::<ActiveAppContextExtractionMethod>("123").unwrap(),
            ActiveAppContextExtractionMethod::NativeText
        );
    }

    #[test]
    fn summary_never_exposes_more_than_five_hundred_characters() {
        let context = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            document_text: vec!["内容".repeat(400)],
            ..Default::default()
        };
        let summary = ActiveAppContextSummary::from(&context);
        assert!(summary.preview.chars().count() <= SUMMARY_PREVIEW_CHARS);
    }

    #[test]
    fn failed_context_never_enters_the_prompt() {
        for status in [
            CaptureStatus::Empty,
            CaptureStatus::Blocked,
            CaptureStatus::Sensitive,
            CaptureStatus::TimedOut,
            CaptureStatus::Unsupported,
            CaptureStatus::Failed,
        ] {
            let context = CapturedActiveAppContext {
                status,
                document_text: vec!["不应发送".into()],
                ..Default::default()
            };
            assert!(context.format_for_prompt().is_empty());
        }
    }

    #[test]
    fn prompt_uses_fixed_source_priority() {
        let context = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            app_name: "Code".into(),
            window_title: Some("main.rs".into()),
            selected_text: Some("选区".into()),
            focused_text: Some("输入".into()),
            caret_context: Some("光标".into()),
            visible_text: vec!["可见".into()],
            document_text: vec!["文档".into()],
            ocr_text: vec!["OCR".into()],
            ..Default::default()
        };
        assert_eq!(
            context.format_for_prompt(),
            "应用：Code\n窗口：main.rs\n选中文本：选区\n当前输入区域：输入\n光标附近内容：光标\n当前可见文字：可见\n当前文档文字：文档\n窗口可见文字：OCR"
        );
    }

    #[test]
    fn scarce_software_text_is_supplemented_by_ocr_and_kept() {
        let native = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            source: Some(ContextSource::UiaTextPattern),
            app_name: "画图".into(),
            focused_text: Some("标题".into()),
            ..Default::default()
        };
        assert!(native.needs_ocr_supplement());
        // 选区也算软件提供的文字，够了就不截图。
        let selected = CapturedActiveAppContext { selected_text: Some("字".repeat(NATIVE_ENOUGH_CHARS)), ..native.clone() };
        assert!(!selected.needs_ocr_supplement());
        // 密码框不补。
        let sensitive = CapturedActiveAppContext { status: CaptureStatus::Sensitive, ..native.clone() };
        assert!(!sensitive.needs_ocr_supplement());

        let ocr = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            ocr_text: vec!["画布上的字".into()],
            ..Default::default()
        };
        let merged = native.clone().with_ocr(&ocr);
        assert_eq!(merged.focused_text.as_deref(), Some("标题"));
        assert_eq!(merged.ocr_text, vec!["画布上的字".to_string()]);
        assert_eq!(merged.source, Some(ContextSource::UiaTextPattern));
        // 软件一个字都没给（只拿到窗口信息、读取超时）时，来源记为截图识别。
        let timed_out = CapturedActiveAppContext { status: CaptureStatus::TimedOut, app_name: "画图".into(), ..Default::default() };
        let merged = timed_out.with_ocr(&ocr);
        assert_eq!((merged.status, merged.source), (CaptureStatus::Captured, Some(ContextSource::Ocr)));
        // 识别失败时原样保留已读到的。
        let failed = CapturedActiveAppContext { status: CaptureStatus::Failed, ..Default::default() };
        assert_eq!(native.clone().with_ocr(&failed).ocr_text, Vec::<String>::new());
    }

    /// 本地整理模型只看上下文开头一段，说话时的操作要排在大段窗口文字前面，总长仍守住上限。
    #[test]
    fn dynamic_entries_come_before_window_text_and_keep_the_budget() {
        use super::super::dynamic::{DynamicEntry, DynamicKind};
        let context = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            app_name: "Code".into(),
            ocr_text: vec!["字".repeat(DEFAULT_MAX_CHARS)],
            dynamic: vec![DynamicEntry {
                at_ms: 1500,
                kind: DynamicKind::Pointer { text: "导出".into(), exact: true, intentional: false },
            }],
            ..Default::default()
        };
        let text = context.format_for_prompt();
        assert!(text.starts_with("应用：Code\n说话时的操作"));
        assert!(text.contains("[1.5秒] 鼠标指着：导出\n窗口可见文字：字"));
        assert_eq!(text.chars().count(), DEFAULT_MAX_CHARS);
        // 开头那次没读到时，说话中读到的仍然有用。
        let failed = CapturedActiveAppContext { status: CaptureStatus::TimedOut, ..context };
        assert!(failed.format_for_prompt().ends_with("[1.5秒] 鼠标指着：导出"));
    }

    #[test]
    fn timed_out_text_capture_can_safely_keep_window_metadata() {
        let mut context = CapturedActiveAppContext {
            status: CaptureStatus::TimedOut,
            app_name: "msedge".into(),
            window_title: Some("文档 - Microsoft Edge".into()),
            ..Default::default()
        };

        assert!(context.use_metadata_fallback("正文读取超时，仅使用基础窗口信息。"));
        assert_eq!(context.status, CaptureStatus::Captured);
        assert_eq!(
            context.format_for_prompt(),
            "应用：msedge\n窗口：文档 - Microsoft Edge"
        );
    }

    #[test]
    fn sensitive_capture_never_uses_metadata_fallback() {
        let mut context = CapturedActiveAppContext {
            status: CaptureStatus::Sensitive,
            app_name: "password-manager".into(),
            ..Default::default()
        };
        assert!(!context.use_metadata_fallback("不应使用"));
        assert!(context.format_for_prompt().is_empty());
    }

    #[test]
    fn default_capture_options_never_simulate_copy_keys() {
        let context = CaptureOptions::for_context(crate::providers::capabilities::OcrProvider::default_local());
        assert!(!context.selection_only);
        assert!(!context.copy_selection);
    }

    #[test]
    fn runtime_summary_never_serializes_image_or_ocr_boxes() {
        let context = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            screenshot_data_url: Some("data:image/png;base64,secret".into()),
            ocr_blocks: vec![OcrTextBlock {
                text: "secret".into(),
                confidence: 1.0,
                bounds: NormalizedRegion::default(),
            }],
            ..Default::default()
        };
        let value = serde_json::to_value(ActiveAppContextSummary::from(&context)).unwrap();
        assert!(value.get("screenshotDataUrl").is_none());
        assert!(value.get("ocrBlocks").is_none());
    }

    #[test]
    fn builtin_sensitive_apps_are_always_blocked_even_with_empty_user_list() {
        assert!(is_blocked_app_identity("1Password.exe", "1Password", &[]));
        assert!(is_blocked_app_identity("KeePassXC.Exe", "KeePassXC", &[]));
        assert!(is_blocked_app_identity("CredentialUIBroker.exe", "CredentialUIBroker", &[]));
        assert!(is_blocked_app_identity("Passwords", "密码", &[]));
        assert!(is_blocked_app_identity("Keychain Access", "钥匙串访问", &[]));
        assert!(is_blocked_app_identity("SecurityAgent", "SecurityAgent", &[]));
        assert!(is_blocked_app_identity_with_bundle(
            "UnknownHelper",
            "Helper",
            Some("com.apple.Passwords"),
            &[]
        ));
        assert!(is_blocked_app_identity_with_bundle(
            "UnknownHelper",
            "Helper",
            Some("com.1password.1password"),
            &[]
        ));
        assert!(is_blocked_app_identity_with_bundle(
            "UnknownHelper",
            "Helper",
            Some("com.bitwarden.desktop"),
            &[]
        ));
        assert!(is_blocked_app_identity_with_bundle(
            "UnknownHelper",
            "Helper",
            Some("org.keepassxc.keepassxc"),
            &[]
        ));
        assert!(!is_blocked_app_identity_with_bundle(
            "Electron",
            "Visual Studio Code",
            Some("com.microsoft.VSCode"),
            &[]
        ));
        assert!(!is_blocked_app_identity("Code.exe", "Code", &[]));
        assert!(is_blocked_app_identity("SecretApp.exe", "SecretApp", &["secretapp".into()]));
        assert!(is_blocked_app_identity_with_bundle(
            "CustomApp",
            "CustomApp",
            Some("com.example.secret"),
            &["com.example.secret".into()]
        ));
        // 用户自定义短词条必须精确匹配，不误拦含该子串的其他软件。
        assert!(!is_blocked_app_identity("QQMusic.exe", "QQMusic", &["qq".into()]));
        assert_eq!(normalized_app_stem("C:\\Program Files\\MyBank\\MyBank.exe"), "mybank");
        assert_eq!(normalized_app_stem("/Applications/MyBank.app/"), "mybank");
    }

    #[test]
    fn with_ocr_deduplicates_lines_already_covered_by_native_text() {
        let native = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            source: Some(ContextSource::UiaTextPattern),
            app_name: "Code".into(),
            window_title: Some("design-spec.md - Visual Studio Code".into()),
            focused_text: Some("请检查本地模型缓存目录是否自动清理".into()),
            visible_text: vec!["SayIt-Polish 4B 配置面板".into()],
            ..Default::default()
        };
        let ocr = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            ocr_text: vec![
                "design-spec.md - Visual Studio Code".into(),
                "本地模型缓存目录是否自动清理".into(),
                "SayIt-Polish 4B 配置面板".into(),
                "右侧属性检查器：新增图表渲染节点".into(),
                "右侧属性检查器：新增图表渲染节点".into(),
            ],
            ..Default::default()
        };
        let merged = native.with_ocr(&ocr);
        assert_eq!(merged.ocr_text, vec!["右侧属性检查器：新增图表渲染节点".to_string()]);
    }

    #[test]
    fn native_accessibility_context_survives_when_ocr_fails_without_screen_recording() {
        let native = CapturedActiveAppContext {
            status: CaptureStatus::Captured,
            source: Some(ContextSource::Accessibility),
            app_name: "Safari".into(),
            window_title: Some("文档".into()),
            caret_context: Some("正在编辑的一段话".into()),
            visible_text: vec!["页面可见段落".into()],
            ..Default::default()
        };
        assert!(native.needs_ocr_supplement());
        let failed_ocr = CapturedActiveAppContext {
            status: CaptureStatus::Failed,
            capture_method: ActiveAppContextExtractionMethod::Ocr,
            diagnostics: vec!["macOS 窗口 OCR 需要屏幕录制权限。".into()],
            ..Default::default()
        };
        let merged = native.with_ocr(&failed_ocr);
        assert_eq!(merged.status, CaptureStatus::Captured);
        assert_eq!(merged.source, Some(ContextSource::Accessibility));
        assert_eq!(merged.caret_context.as_deref(), Some("正在编辑的一段话"));
        assert_eq!(merged.visible_text, vec!["页面可见段落".to_string()]);
        assert!(merged.ocr_text.is_empty());

        // 原生可见文本达到阈值后，不再触发 OCR 补全。
        let rich_native = CapturedActiveAppContext {
            visible_text: vec!["字".repeat(NATIVE_ENOUGH_CHARS)],
            ..merged
        };
        assert!(!rich_native.needs_ocr_supplement());
    }
}
