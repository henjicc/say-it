//! 应用界面语言（中文 / English）解析与全局状态。
//!
//! 规则：
//! - 偏好值支持 `"system"`（默认）、`"zh"`、`"en"`；
//! - `"system"` 按系统首选语言自动判断：所有中文变体（简体中文、繁体中文等 `zh*`）统一解析为简体中文（`"zh"`），
//!   其余所有非中文系统语言统一解析为英文（`"en"`）。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LocalePreference {
    #[default]
    System,
    Zh,
    En,
}

impl LocalePreference {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Zh => "zh",
            Self::En => "en",
        }
    }

    pub(crate) fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("zh") | Some("zh-cn") | Some("zh-hans") => Self::Zh,
            Some("en") | Some("en-us") => Self::En,
            _ => Self::System,
        }
    }

    pub(crate) fn from_ui_prefs(ui_prefs: &Value) -> Self {
        Self::parse(ui_prefs.get("locale").and_then(Value::as_str))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Locale {
    #[default]
    Zh,
    En,
}

impl Locale {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }

    pub(crate) fn to_overlay(self) -> sayit_overlay_core::look::Locale {
        match self {
            Self::Zh => sayit_overlay_core::look::Locale::Zh,
            Self::En => sayit_overlay_core::look::Locale::En,
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Self::Zh => 0,
            Self::En => 1,
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::En,
            _ => Self::Zh,
        }
    }
}

/// 全局当前生效语言；测试与未初始化启动早期默认为中文，加载配置后立即刷新。
static ACTIVE_LOCALE: AtomicU8 = AtomicU8::new(0);

/// 将任意 BCP-47 / POSIX 语言标签解析为中文或英文：
/// 仅当主语言子标签为 `zh`（含简中/繁中 `zh-CN`/`zh-TW`/`zh-HK`/`zh-SG`/`zh-MO`/`zh-Hans`/`zh-Hant` 等）时返回中文，
/// 其余非中文语言一律返回英文。
pub(crate) fn locale_from_language_tag(tag: &str) -> Locale {
    let trimmed = tag.trim();
    if trimmed.is_empty() {
        return Locale::En;
    }
    let primary = trimmed
        .split(['-', '_', '.', '@'])
        .next()
        .unwrap_or_default();
    if primary.eq_ignore_ascii_case("zh") {
        Locale::Zh
    } else {
        Locale::En
    }
}

pub(crate) fn resolve_locale(pref: LocalePreference, system: Locale) -> Locale {
    match pref {
        LocalePreference::System => system,
        LocalePreference::Zh => Locale::Zh,
        LocalePreference::En => Locale::En,
    }
}

/// 读取操作系统首选界面语言。
pub(crate) fn detect_system_locale() -> Locale {
    #[cfg(windows)]
    {
        // Win32 LANG_CHINESE (primary language ID 0x04) 覆盖全部中文变体：
        // 简体（zh-CN 0x0804 / zh-SG 0x1004）与繁体（zh-TW 0x0404 / zh-HK 0x0C04 / zh-MO 0x1404）。
        let lang_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        const LANG_CHINESE: u16 = 0x04;
        if (lang_id & 0x03FF) == LANG_CHINESE {
            Locale::Zh
        } else {
            Locale::En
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

pub(crate) fn is_en() -> bool {
    current() == Locale::En
}

pub(crate) fn tr<'a>(zh: &'a str, en: &'a str) -> &'a str {
    match current() {
        Locale::Zh => zh,
        Locale::En => en,
    }
}

pub(crate) fn app_brand() -> &'static str {
    tr("说吧!", "SayIt")
}

pub(crate) fn overlay_locale() -> sayit_overlay_core::look::Locale {
    current().to_overlay()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_variants_resolve_to_zh() {
        for tag in [
            "zh",
            "ZH",
            "zh-CN",
            "zh_CN.UTF-8",
            "zh-Hans",
            "zh-Hans-CN",
            "zh-SG",
            "zh-TW",
            "zh_TW",
            "zh-HK",
            "zh-MO",
            "zh-Hant",
            "zh-Hant-TW",
            "zh-Hant-HK",
        ] {
            assert_eq!(locale_from_language_tag(tag), Locale::Zh, "tag={tag}");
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
        assert_eq!(resolve_locale(LocalePreference::System, Locale::Zh), Locale::Zh);
        assert_eq!(resolve_locale(LocalePreference::System, Locale::En), Locale::En);
        assert_eq!(resolve_locale(LocalePreference::Zh, Locale::En), Locale::Zh);
        assert_eq!(resolve_locale(LocalePreference::En, Locale::Zh), Locale::En);
    }

    #[test]
    fn parse_preference_defaults_to_system() {
        assert_eq!(LocalePreference::parse(None), LocalePreference::System);
        assert_eq!(LocalePreference::parse(Some("")), LocalePreference::System);
        assert_eq!(LocalePreference::parse(Some("system")), LocalePreference::System);
        assert_eq!(LocalePreference::parse(Some("zh")), LocalePreference::Zh);
        assert_eq!(LocalePreference::parse(Some("en")), LocalePreference::En);
        assert_eq!(LocalePreference::parse(Some("fr")), LocalePreference::System);
    }
}
