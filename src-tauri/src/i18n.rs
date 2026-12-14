//! 应用界面语言（简体中文 / 繁體中文 / English）解析与全局状态。
//!
//! 规则：
//! - 偏好值支持 `"system"`（默认）、`"zh-Hans"`（兼容旧值 `"zh"`）、`"zh-Hant"`、`"en"`；
//! - `"system"` 按系统首选语言自动判断：
//!   - 简体中文（`zh-CN` / `zh-SG` / `zh-Hans` / `zh`）→ `ZhHans`；
//!   - 繁体中文（`zh-TW` / `zh-HK` / `zh-MO` / `zh-Hant`）→ `ZhHant`；
//!   - 其余所有非中文系统语言 → `En`。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) enum LocalePreference {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "zh-Hans")]
    ZhHans,
    #[serde(rename = "zh-Hant")]
    ZhHant,
    #[serde(rename = "en")]
    En,
}

impl LocalePreference {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::ZhHans => "zh-Hans",
            Self::ZhHant => "zh-Hant",
            Self::En => "en",
        }
    }

    pub(crate) fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("zh")
            | Some("zh-cn")
            | Some("zh-sg")
            | Some("zh-hans")
            | Some("zh-hans-cn")
            | Some("zh-hans-sg") => Self::ZhHans,
            Some("zh-hant")
            | Some("zh-tw")
            | Some("zh-hk")
            | Some("zh-mo")
            | Some("zh-hant-tw")
            | Some("zh-hant-hk")
            | Some("zh-hant-mo") => Self::ZhHant,
            Some("en") | Some("en-us") | Some("en-gb") => Self::En,
            _ => Self::System,
        }
    }

    pub(crate) fn is_valid_input(raw: &str) -> bool {
        matches!(raw, "system" | "zh" | "zh-Hans" | "zh-Hant" | "en")
    }

    pub(crate) fn from_ui_prefs(ui_prefs: &Value) -> Self {
        Self::parse(ui_prefs.get("locale").and_then(Value::as_str))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) enum Locale {
    #[default]
    #[serde(rename = "zh-Hans")]
    ZhHans,
    #[serde(rename = "zh-Hant")]
    ZhHant,
    #[serde(rename = "en")]
    En,
}

impl Locale {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ZhHans => "zh-Hans",
            Self::ZhHant => "zh-Hant",
            Self::En => "en",
        }
    }

    pub(crate) fn to_overlay(self) -> sayit_overlay_core::look::Locale {
        match self {
            Self::ZhHans => sayit_overlay_core::look::Locale::ZhHans,
            Self::ZhHant => sayit_overlay_core::look::Locale::ZhHant,
            Self::En => sayit_overlay_core::look::Locale::En,
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Self::ZhHans => 0,
            Self::ZhHant => 1,
            Self::En => 2,
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::ZhHant,
            2 => Self::En,
            _ => Self::ZhHans,
        }
    }
}

/// 全局当前生效语言；测试与未初始化启动早期默认为简体中文，加载配置后立即刷新。
static ACTIVE_LOCALE: AtomicU8 = AtomicU8::new(0);

/// 将任意 BCP-47 / POSIX 语言标签解析为简体中文、繁体中文或英文：
/// - `zh-Hant*` / `zh-TW*` / `zh-HK*` / `zh-MO*` → `ZhHant`
/// - 其余 `zh*`（`zh` / `zh-CN` / `zh-SG` / `zh-Hans*`）→ `ZhHans`
/// - 其余所有非中文语言 → `En`
pub(crate) fn locale_from_language_tag(tag: &str) -> Locale {
    let trimmed = tag.trim();
    if trimmed.is_empty() {
        return Locale::En;
    }
    let clean = trimmed.split(['.', '@']).next().unwrap_or_default();
    let mut parts = clean.split(['-', '_']).filter(|part| !part.is_empty());
    let Some(primary) = parts.next() else {
        return Locale::En;
    };
    if !primary.eq_ignore_ascii_case("zh") {
        return Locale::En;
    }
    for subtag in parts {
        if subtag.eq_ignore_ascii_case("hant")
            || subtag.eq_ignore_ascii_case("tw")
            || subtag.eq_ignore_ascii_case("hk")
            || subtag.eq_ignore_ascii_case("mo")
        {
            return Locale::ZhHant;
        }
        if subtag.eq_ignore_ascii_case("hans")
            || subtag.eq_ignore_ascii_case("cn")
            || subtag.eq_ignore_ascii_case("sg")
        {
            return Locale::ZhHans;
        }
    }
    Locale::ZhHans
}

pub(crate) fn resolve_locale(pref: LocalePreference, system: Locale) -> Locale {
    match pref {
        LocalePreference::System => system,
        LocalePreference::ZhHans => Locale::ZhHans,
        LocalePreference::ZhHant => Locale::ZhHant,
        LocalePreference::En => Locale::En,
    }
}

/// 读取操作系统首选界面语言。
pub(crate) fn detect_system_locale() -> Locale {
    #[cfg(windows)]
    {
        // Win32 LANG_CHINESE (primary language ID 0x04):
        // sublang 0x01 (TW) / 0x03 (HK) / 0x05 (MO) / 0x1F (中性 zh-Hant, 0x7C04) 为繁体中文，
        // 0x02 (CN) / 0x04 (SG) / 0x00 (中性 zh-Hans) 为简体中文。
        let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        const LANG_CHINESE: u16 = 0x04;
        if (lang_id & 0x03FF) != LANG_CHINESE {
            return Locale::En;
        }
        let sublang = (lang_id >> 10) & 0x3F;
        match sublang {
            0x01 | 0x03 | 0x05 | 0x1F => Locale::ZhHant,
            _ => Locale::ZhHans,
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(tag) = crate::macos_native::system_preferred_language() {
            return locale_from_language_tag(&tag);
        }
        detect_locale_from_env()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        detect_locale_from_env()
    }
}

#[cfg(not(windows))]
fn detect_locale_from_env() -> Locale {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                return locale_from_language_tag(trimmed);
            }
        }
    }
    Locale::En
}

pub(crate) fn init_from_ui_prefs(ui_prefs: &Value) -> Locale {
    let pref = LocalePreference::from_ui_prefs(ui_prefs);
    set_preference(pref).0
}

pub(crate) fn set_preference(pref: LocalePreference) -> (Locale, Locale) {
    let system = detect_system_locale();
    let resolved = resolve_locale(pref, system);
    ACTIVE_LOCALE.store(resolved.to_u8(), Ordering::Release);
    (resolved, system)
}

pub(crate) fn current() -> Locale {
    Locale::from_u8(ACTIVE_LOCALE.load(Ordering::Acquire))
}

pub(crate) fn tr3<'a>(zh_hans: &'a str, zh_hant: &'a str, en: &'a str) -> &'a str {
    match current() {
        Locale::ZhHans => zh_hans,
        Locale::ZhHant => zh_hant,
        Locale::En => en,
    }
}

pub(crate) fn app_brand() -> &'static str {
    tr3("说吧!", "說吧!", "SayIt")
}

pub(crate) fn overlay_locale() -> sayit_overlay_core::look::Locale {
    current().to_overlay()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplified_chinese_variants_resolve_to_zh_hans() {
        for tag in ["zh", "ZH", "zh-CN", "zh_CN.UTF-8", "zh-Hans", "zh-Hans-CN", "zh-SG"] {
            assert_eq!(locale_from_language_tag(tag), Locale::ZhHans, "tag={tag}");
        }
    }

    #[test]
    fn traditional_chinese_variants_resolve_to_zh_hant() {
        for tag in [
            "zh-TW",
            "zh_TW",
            "zh_TW.UTF-8",
            "zh-HK",
            "zh-MO",
            "zh-Hant",
            "zh-Hant-TW",
            "zh-Hant-HK",
            "zh-Hant-MO",
        ] {
            assert_eq!(locale_from_language_tag(tag), Locale::ZhHant, "tag={tag}");
        }
    }

    #[test]
    fn non_chinese_variants_resolve_to_en() {
        for tag in ["en", "en-US", "en-GB", "ja", "ja-JP", "ko-KR", "de-DE", "fr-FR", "es-ES", ""] {
            assert_eq!(locale_from_language_tag(tag), Locale::En, "tag={tag}");
        }
    }

    #[test]
    fn explicit_preference_overrides_system_locale() {
        assert_eq!(resolve_locale(LocalePreference::System, Locale::ZhHans), Locale::ZhHans);
        assert_eq!(resolve_locale(LocalePreference::System, Locale::ZhHant), Locale::ZhHant);
        assert_eq!(resolve_locale(LocalePreference::System, Locale::En), Locale::En);
        assert_eq!(resolve_locale(LocalePreference::ZhHans, Locale::En), Locale::ZhHans);
        assert_eq!(resolve_locale(LocalePreference::ZhHant, Locale::ZhHans), Locale::ZhHant);
        assert_eq!(resolve_locale(LocalePreference::En, Locale::ZhHant), Locale::En);
    }

    #[test]
    fn parse_preference_defaults_to_system_and_supports_legacy_zh() {
        assert_eq!(LocalePreference::parse(None), LocalePreference::System);
        assert_eq!(LocalePreference::parse(Some("")), LocalePreference::System);
        assert_eq!(LocalePreference::parse(Some("system")), LocalePreference::System);
        assert_eq!(LocalePreference::parse(Some("zh")), LocalePreference::ZhHans);
        assert_eq!(LocalePreference::parse(Some("zh-Hans")), LocalePreference::ZhHans);
        assert_eq!(LocalePreference::parse(Some("zh-Hant")), LocalePreference::ZhHant);
        assert_eq!(LocalePreference::parse(Some("zh-TW")), LocalePreference::ZhHant);
        assert_eq!(LocalePreference::parse(Some("en")), LocalePreference::En);
        assert_eq!(LocalePreference::parse(Some("fr")), LocalePreference::System);
    }
}
