use crate::application::Preferences;
use nsh_core::{prelude::*, storage::Storage};

pub fn save(p: &Preferences) -> Result<(), String> {
    let encoded = serde_json::to_string(p).map_err(|e| format!("偏好编码失败：{e}"))?;
    Storage::set_item("preferences", encoded).map_err(|e| format!("偏好保存失败：{e}"))
}

fn decode(value: &str) -> serde_json::Result<Preferences> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let raw: serde_json::Value = serde_json::from_str(value)?;
        let legacy = raw.get("assistant").is_none() && raw.get("language").is_some();
        let mut prefs: Preferences = serde_json::from_value(raw)?;
        if legacy {
            if let Some(code) = crate::templates::LOCAL.get(prefs.language) {
                prefs.assistant.target = (*code).into();
            }
        }
        Ok(prefs)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    serde_json::from_str(value)
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn preserves_old_translation_target_until_assistant_has_its_own() {
    let mut p = decode(r#"{"language":2}"#).unwrap();
    assert_eq!(p.assistant.target_name(), "日语");
    p.assistant.target = "lo".into();
    let saved = decode(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(saved.assistant.target_name(), "老挝语");
    assert!(saved.assistant.local_languages().is_err());
    assert_eq!(decode("{}").unwrap().assistant.target_name(), "简体中文");
}

pub fn preferences(persist: bool, message: Signal<String>) -> (Signal<Preferences>, bool) {
    let loaded = if persist {
        Storage::get_item("preferences")
    } else {
        None
    }
    .map(|value| decode(&value))
    .transpose();
    let mut prefs = loaded
        .as_ref()
        .ok()
        .and_then(|v| v.clone())
        .unwrap_or(Preferences {
            #[cfg(any(windows, target_os = "macos"))]
            needs_setup: persist && loaded.is_ok(),
            // 已保存偏好缺少此字段时沿用每次处理，首次设置采用桌面端的长度门槛。
            polish_min_chars: Preferences::DEFAULT_POLISH_MIN,
            app_levels: Some([0, 1]),
            digits: true,
            paste: cfg!(windows),
            history: true,
            ..Default::default()
        });
    #[cfg(any(windows, target_os = "macos"))]
    crate::cues::normalize(&mut prefs.cues);
    #[cfg(any(windows, target_os = "macos"))]
    prefs.comparison.normalize();
    #[cfg(any(windows, target_os = "macos"))]
    prefs.assistant.normalize();
    #[cfg(any(windows, target_os = "macos"))]
    prefs.polish_templates.normalize();
    #[cfg(any(windows, target_os = "macos"))]
    crate::audio_dsp::normalize(&mut prefs.dsp);
    prefs.theme = prefs.theme.min(2);
    prefs.language = prefs.language.min(crate::application::LANGUAGES.len() - 1);
    prefs.level = prefs.level.min(2);
    prefs.polish_min_chars = prefs.polish_min_chars.min(Preferences::MAX_POLISH_MIN);
    prefs.orb.size = prefs.orb.size.clamp(25, 80);
    prefs.orb.opacity = prefs.orb.opacity.clamp(40, 100);
    if let Some(old) = prefs.legacy_size.take() {
        prefs.style.size = [26, 34, 42][old.min(2)]
    }
    #[cfg(any(windows, target_os = "macos"))]
    if prefs.broadcast.mode > if cfg!(windows) { 2 } else { 1 } {
        prefs.broadcast.mode = 0
    }
    let style = &mut prefs.style;
    style.translation_layout = style.translation_layout.min(2);
    style.scroll = style.scroll.min(1);
    style.lines = style.lines.clamp(1, 4);
    style.size = style.size.clamp(15, 60);
    style.width = style.width.clamp(20, 70);
    style.opacity = style.opacity.clamp(0, 100);
    style.radius = style.radius.clamp(0, 36);
    style.offset = style.offset.clamp(-34, 40);
    style.motion_ms = style.motion_ms.clamp(60, 400);
    style.fade_ms = style.fade_ms.clamp(60, 500);
    style.position = style.position.min(2);
    style.motion_curve = style.motion_curve.min(3);
    style.fade_curve = style.fade_curve.min(3);
    prefs.summary_style = prefs.summary_style.min(2);
    let signal = signal(prefs);
    let writable = persist && loaded.is_ok();
    if let Err(error) = loaded {
        message.set(format!("偏好读取失败，已暂停自动保存：{error}"))
    } else if persist {
        effect(move || {
            if let Err(error) = signal.with(save) {
                message.set(error)
            }
        });
    }
    (signal, writable)
}
