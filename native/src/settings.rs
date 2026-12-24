use crate::application::Preferences;
use nsh_core::{prelude::*, storage::Storage};
use std::sync::atomic::{AtomicBool, Ordering};

static STORAGE_CORRUPT_READONLY: AtomicBool = AtomicBool::new(false);

pub fn set_storage_corrupt_readonly(readonly: bool) {
    STORAGE_CORRUPT_READONLY.store(readonly, Ordering::Release);
}

pub fn save(p: &Preferences) -> Result<(), String> {
    if STORAGE_CORRUPT_READONLY.load(Ordering::Acquire) {
        return Err("本地设置文件（storage.json）已损坏，已暂停保存，请先修复或重置数据".into());
    }
    let encoded = serde_json::to_string(p).map_err(|e| format!("偏好编码失败：{e}"))?;
    Storage::set_item("preferences", encoded).map_err(|e| format!("偏好保存失败：{e}"))
}

fn decode(value: &str) -> serde_json::Result<Preferences> {
    let raw: serde_json::Value = serde_json::from_str(value)?;
    let has_subtitle_filter = raw.get("subtitle_filter").is_some();
    let has_hotwords = raw.get("hotwords").is_some();
    let has_orb_size = raw.pointer("/orb/size").is_some();
    let has_orb_size_v2 = raw
        .pointer("/orb/size_v2")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    #[cfg(any(windows, target_os = "macos"))]
    {
        let legacy = raw
            .get("language")
            .and_then(|v| v.as_u64())
            .and_then(|n| crate::templates::LOCAL.get(n as usize));
        let assistant = raw.get("assistant").is_some();
        let captions = raw.get("caption_languages").is_some();
        let layout = raw
            .pointer("/style/translation_layout")
            .and_then(|v| v.as_u64());
        let mut prefs: Preferences = serde_json::from_value(raw)?;
        if let Some(code) = legacy {
            if !assistant {
                prefs.assistant.languages.target = (*code).into();
            }
            if !captions {
                prefs.caption_languages.target = (*code).into();
            }
        }
        if let Some(layout) = layout {
            prefs.style.translation_only = layout == 2;
            prefs.style.source_first = layout == 1;
        }
        if !has_orb_size_v2 {
            prefs.orb.size = if has_orb_size {
                crate::application::migrate_legacy_orb_size_percent(prefs.orb.size)
            } else {
                crate::application::DEFAULT_ORB_SIZE_PERCENT
            };
            prefs.orb.size_v2 = true;
        }
        prefs.caption_languages.normalize();
        prefs.upgrade_subtitle_filter(has_subtitle_filter);
        prefs.upgrade_hotwords(has_hotwords);
        prefs.normalize_transcription();
        prefs.ime.normalize();
        prefs.normalize_settings_ext();
        prefs.upgrade_profiles();
        prefs.snippets = crate::snippets::normalize_snippets(std::mem::take(&mut prefs.snippets));
        crate::rules::upgrade(&mut prefs);
        prefs.sync_provider_services();
        prefs.sync_vision_enabled_state();
        Ok(prefs)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut prefs: Preferences = serde_json::from_value(raw)?;
        if !has_orb_size_v2 {
            prefs.orb.size = if has_orb_size {
                crate::application::migrate_legacy_orb_size_percent(prefs.orb.size)
            } else {
                crate::application::DEFAULT_ORB_SIZE_PERCENT
            };
            prefs.orb.size_v2 = true;
        }
        prefs.upgrade_subtitle_filter(has_subtitle_filter);
        prefs.upgrade_hotwords(has_hotwords);
        prefs.normalize_transcription();
        prefs.ime.normalize();
        prefs.normalize_settings_ext();
        prefs.upgrade_profiles();
        prefs.snippets = crate::snippets::normalize_snippets(std::mem::take(&mut prefs.snippets));
        crate::rules::upgrade(&mut prefs);
        Ok(prefs)
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn preserves_old_translation_target_until_assistant_has_its_own() {
    let mut p = decode(r#"{"language":2}"#).unwrap();
    assert_eq!(p.assistant.languages.target_name(), "日语");
    p.assistant.languages.target = "lo".into();
    let saved = decode(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(saved.assistant.languages.target_name(), "老挝语");
    assert!(saved.assistant.languages.local_languages().is_err());
    assert_eq!(
        decode("{}").unwrap().assistant.languages.target_name(),
        "简体中文"
    );
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn subtitle_languages_migrate_independently_and_preserve_order() {
    let mut p=decode(r#"{"language":4,"style":{"translation_layout":1},"assistant":{"source":"en","target":"ko"}}"#).unwrap();
    assert_eq!(
        p.caption_languages.local_languages().unwrap(),
        ("auto", "fr")
    );
    assert!(p.style.source_first);
    p.style.translation_only = true;
    p.caption_languages.source = "ja".into();
    let saved = decode(&serde_json::to_string(&p).unwrap()).unwrap();
    assert!(saved.style.translation_only && saved.style.source_first);
    assert_eq!(
        saved.caption_languages.local_languages().unwrap(),
        ("ja", "fr")
    );
    assert_eq!(
        saved.assistant.languages.local_languages().unwrap(),
        ("en", "ko")
    );
    assert!(
        decode(r#"{"style":{"translation_layout":2}}"#)
            .unwrap()
            .style
            .translation_only
    );
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn subtitle_filter_migrates_legacy_words_and_sanitizes_config() {
    let p = decode(r#"{"filter_captions":true,"filtered_words":"敏感词A\n  \n敏感词B"}"#).unwrap();
    assert!(p.subtitle_filter.enabled);
    assert!(p.subtitle_filter.filter_original);
    assert!(p.subtitle_filter.filter_translation);
    assert_eq!(p.subtitle_filter.mask_mode, "stars");
    assert_eq!(p.subtitle_filter.custom_mask, "[已屏蔽]");
    assert!(p.subtitle_filter.holdback_enabled);
    assert_eq!(p.subtitle_filter.rules.len(), 2);
    assert_eq!(p.subtitle_filter.rules[0].find, "敏感词A");
    assert_eq!(p.subtitle_filter.rules[1].find, "敏感词B");
    let json = serde_json::to_string(&p).unwrap();
    assert!(!json.contains("filter_captions"));
    assert!(!json.contains("filtered_words"));
    let roundtrip = decode(&json).unwrap();
    assert_eq!(roundtrip.subtitle_filter, p.subtitle_filter);

    // 已有 subtitle_filter 时规范化空 custom_mask，且不再回退旧字段。
    let custom = decode(
        r#"{"filter_captions":true,"filtered_words":"旧词","subtitle_filter":{"enabled":false,"maskMode":"custom","customMask":"   ","rules":[]}}"#,
    )
    .unwrap();
    assert!(!custom.subtitle_filter.enabled);
    assert_eq!(custom.subtitle_filter.mask_mode, "custom");
    assert_eq!(custom.subtitle_filter.custom_mask, "[已屏蔽]");
    assert!(custom.subtitle_filter.rules.is_empty());
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn orb_size_migrates_legacy_tenths_once_and_removes_72px_cap() {
    use crate::application::{DEFAULT_ORB_SIZE_PERCENT, orb_extent_dip};

    // 缺失 orb 字段时直接使用新版默认 25%，绝不误迁为 15%。
    let fresh = decode("{}").unwrap();
    assert_eq!(fresh.orb.size, DEFAULT_ORB_SIZE_PERCENT);
    assert!(fresh.orb.size_v2);

    // 显式旧值 25（2.5%）迁移为 15%，旧值 45（4.5%）迁移为 34%。
    let legacy_min = decode(r#"{"orb":{"size":25}}"#).unwrap();
    assert_eq!(legacy_min.orb.size, 15);
    assert!(legacy_min.orb.size_v2);

    let legacy_mid = decode(r#"{"orb":{"size":45}}"#).unwrap();
    assert_eq!(legacy_mid.orb.size, 34);
    assert!(legacy_mid.orb.size_v2);

    // 已迁移（size_v2=true）的 25% 再次解码保持 25% 不被二次迁移。
    let v2 = decode(r#"{"orb":{"size":25,"size_v2":true}}"#).unwrap();
    assert_eq!(v2.orb.size, 25);

    // 100% 对应屏幕短边 1/3（1080 -> 360 DIP），已移除旧 72px 上限。
    assert_eq!(orb_extent_dip(100, 1080.0), 360.0);
    assert_eq!(orb_extent_dip(15, 1080.0), 28.0);
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn snippets_migrate_legacy_entries_and_preserve_defaults() {
    let p = decode(
        r#"{"snippets_enabled":true,"snippets":[{"trigger":" 我的邮箱 ","content":"user@example.com"}]}"#,
    )
    .unwrap();
    assert!(p.snippets_enabled);
    assert!(p.snippets_homophone_match);
    assert_eq!(p.snippets.len(), 1);
    assert_eq!(p.snippets[0].id, "snippet-1");
    assert!(p.snippets[0].enabled);
    assert_eq!(p.snippets[0].trigger, "我的邮箱");
    assert!(p.snippets[0].aliases.is_empty());
    assert!(p.snippets[0].shortcut_code.is_empty());
    let roundtrip = decode(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(roundtrip.snippets, p.snippets);
    assert!(roundtrip.snippets_homophone_match);
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn hotwords_migrate_legacy_vocabulary_and_render_context_preview() {
    let p = decode(
        r#"{"vocabulary":"Antigravity\n说吧, antigravity\n  Qwen  ","context":"术语：{{hotwords}}。"}"#,
    )
    .unwrap();
    assert!(p.vocabulary.is_empty());
    assert_eq!(p.hotwords.len(), 3);
    assert_eq!(p.hotwords[0].text, "Antigravity");
    assert_eq!(
        p.hotwords[0].weight,
        crate::application::DEFAULT_HOTWORD_WEIGHT
    );
    assert_eq!(p.hotwords[1].text, "说吧");
    assert_eq!(p.hotwords[2].text, "Qwen");
    assert_eq!(p.render_context_preview(), "术语：Antigravity 说吧 Qwen。");
    let json = serde_json::to_string(&p).unwrap();
    assert!(!json.contains("\"vocabulary\""));
    let roundtrip = decode(&json).unwrap();
    assert_eq!(roundtrip.hotwords, p.hotwords);

    // 已有 hotwords 时规范化权重并忽略旧 vocabulary。
    let weighted = decode(
        r#"{"vocabulary":"旧词","hotwords":[{"text":"测试词","weight":9},{"text":"测试词","weight":2},{"text":"低权","weight":-3}]}"#,
    )
    .unwrap();
    assert_eq!(weighted.hotwords.len(), 2);
    assert_eq!(weighted.hotwords[0].weight, 5);
    assert_eq!(weighted.hotwords[1].weight, 1);

    // 预览超过 400 字符时截断。
    let mut long_ctx = Preferences::default();
    long_ctx.context = "中".repeat(500);
    assert_eq!(long_ctx.render_context_preview().chars().count(), 400);
}

#[cfg(test)]
#[test]
fn transcription_diarization_settings_sanitize_and_roundtrip() {
    let p = decode(
        r#"{"diarization_enabled":true,"speaker_count":150,"transcription_language_hints":["zh","fr","zh","ja"]}"#,
    )
    .unwrap();
    assert!(p.diarization_enabled);
    assert_eq!(p.speaker_count, None);
    assert_eq!(p.transcription_language_hints, vec!["zh", "ja"]);

    let valid = decode(
        r#"{"diarization_enabled":true,"speaker_count":4,"transcription_language_hints":["en"]}"#,
    )
    .unwrap();
    assert_eq!(valid.speaker_count, Some(4));
    let saved = decode(&serde_json::to_string(&valid).unwrap()).unwrap();
    assert_eq!(saved.diarization_enabled, true);
    assert_eq!(saved.speaker_count, Some(4));
    assert_eq!(saved.transcription_language_hints, vec!["en"]);
}

#[cfg(test)]
#[test]
fn ime_settings_decode_defaults_normalize_and_roundtrip() {
    let empty = decode("{}").unwrap();
    assert!(!empty.ime.enabled);
    assert_eq!(empty.ime.schema_id, "rime_ice");
    assert_eq!(empty.ime.shuangpin_scheme, None);
    assert_eq!(empty.ime.page_size, 7);
    assert!(empty.ime.learning_enabled);
    assert!(empty.ime.autocorrect_enabled);
    assert!(!empty.ime.fuzzy_pinyin);
    assert!(empty.ime.shift_toggle_en);
    assert!(empty.ime.screen_hotwords_enabled);
    assert_eq!(empty.ime.ranking_mode, "msime");
    assert!(empty.ime.ai_correction_enabled);

    let partial = decode(
        r#"{"ime":{"enabled":true,"schema_id":" rime_ice ","shuangpin_scheme":"xiaohe","page_size":99,"ranking_mode":"invalid"}}"#,
    )
    .unwrap();
    assert!(partial.ime.enabled);
    assert_eq!(partial.ime.schema_id, "rime_ice");
    assert_eq!(
        partial.ime.shuangpin_scheme.as_deref(),
        Some("double_pinyin_flypy")
    );
    assert_eq!(partial.ime.page_size, 9);
    assert_eq!(partial.ime.ranking_mode, "msime");

    let roundtrip = decode(&serde_json::to_string(&partial).unwrap()).unwrap();
    assert_eq!(roundtrip.ime, partial.ime);
}

#[cfg(test)]
#[test]
fn settings_ext_defaults_clamp_and_roundtrip() {
    let empty = decode("{}").unwrap();
    assert_eq!(empty.ui_locale, "system");
    assert_eq!(empty.orb.size, 25);
    assert!(!empty.orb.glass_enabled);
    assert_eq!(empty.orb.glass_tint, 8);
    assert_eq!(empty.orb.glass_border, 0);
    assert!(empty.silence.dictation_enabled);
    assert_eq!(empty.silence.dictation_ms, 5000);
    assert!((empty.silence.dictation_threshold - 0.0001).abs() < 1e-6);
    assert!(empty.silence.subtitle_enabled);
    assert_eq!(empty.updater.channel, "stable");
    assert!(empty.updater.auto_check);
    assert!(!empty.diagnostics_verbose);

    let clamped = decode(
        r#"{"ui_locale":"fr","orb":{"size":5,"opacity":200,"glass_enabled":true,"glass_tint":99,"glass_border":-5},"silence":{"dictation_enabled":false,"dictation_ms":999999,"dictation_threshold":5.0,"subtitle_ms":10,"subtitle_threshold":-1.0},"updater":{"channel":"nightly","auto_check":false},"diagnostics_verbose":true}"#,
    )
    .unwrap();
    assert_eq!(clamped.ui_locale, "system");
    assert_eq!(clamped.orb.size, 15);
    assert_eq!(clamped.orb.opacity, 100);
    assert!(clamped.orb.glass_enabled);
    assert_eq!(clamped.orb.glass_tint, 40);
    assert_eq!(clamped.orb.glass_border, 0);
    assert!(!clamped.silence.dictation_enabled);
    assert_eq!(clamped.silence.dictation_ms, 30_000);
    assert!((clamped.silence.dictation_threshold - 0.1).abs() < 1e-6);
    assert_eq!(clamped.silence.subtitle_ms, 1000);
    assert!((clamped.silence.subtitle_threshold - 0.0001).abs() < 1e-6);
    assert_eq!(clamped.updater.channel, "stable");
    assert!(!clamped.updater.auto_check);
    assert!(clamped.diagnostics_verbose);

    let roundtrip = decode(&serde_json::to_string(&clamped).unwrap()).unwrap();
    assert_eq!(roundtrip.orb, clamped.orb);
    assert_eq!(roundtrip.silence, clamped.silence);
    assert_eq!(roundtrip.updater, clamped.updater);
    assert_eq!(roundtrip.diagnostics_verbose, true);
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn dictation_profiles_migrate_legacy_snapshots_and_resolve_priority_safely() {
    use crate::application::{
        ExecutionMode, Polish, Profile, ProfileProcessingMode, Recognition, Service, SpeechModel,
    };

    // 1. 旧快照格式兼容迁移
    let migrated = decode(
        r#"{"profiles":[{"name":"旧方案","paste":false,"polish":true,"polish_min_chars":80,"auto_intent":false,"level":2,"digits":true,"rules":true,"context":"正式邮件"}]}"#,
    )
    .unwrap();
    assert_eq!(migrated.profiles.len(), 1);
    let legacy = &migrated.profiles[0];
    assert!(!legacy.id.is_empty());
    assert!(!legacy.enabled, "无触发条件的旧快照默认停用");
    assert_eq!(legacy.processing_mode, ProfileProcessingMode::SmartAndLocal);
    assert_eq!(legacy.polish_level, Some(2));
    assert_eq!(legacy.polish_min_chars, Some(80));
    assert_eq!(legacy.auto_intent, Some(false));
    assert_eq!(legacy.inject_paste, Some(false));
    assert_eq!(legacy.context_note.as_deref(), Some("正式邮件"));

    // 2. 优先级：专属快捷键 > 前台软件自上而下匹配 > 全局默认
    let mut p = Preferences::default();
    p.polish = true;
    p.rules = true;
    p.paste = true;
    p.execution = ExecutionMode::Custom;
    let mut p1 = Profile::preset_private_chat_with(Some(SpeechModel::FunAsr), Some(Polish::Balanced));
    p1.id = "p-chat".into();
    p1.matchers = vec!["Weixin.exe".into()];
    let mut p2 = Profile::preset_raw();
    p2.id = "p-raw".into();
    p2.shortcut_key = "alt+shift+1".into();
    p2.matchers = vec!["weixin.exe".into()];
    p.profiles = vec![p1, p2];

    assert_eq!(
        p.select_dictation_profile(None, Some("WEIXIN.EXE"))
            .map(|v| v.id.as_str()),
        Some("p-chat")
    );
    assert_eq!(
        p.select_dictation_profile(Some("p-raw"), Some("Weixin.exe"))
            .map(|v| v.id.as_str()),
        Some("p-raw")
    );
    assert!(
        p.select_dictation_profile(None, Some("notepad.exe"))
            .is_none()
    );

    // 3. 覆写应用与在线读屏授权红线
    let mut local_job = p.clone();
    let chat = p.profiles[0].clone();
    local_job.apply_dictation_profile(&chat);
    assert!(local_job.polish);
    assert_eq!(local_job.level, 1);
    assert!(local_job.rules);
    assert_eq!(
        local_job.speech_model(Recognition::Dictation),
        SpeechModel::FunAsr
    );
    assert!(!local_job.context_enabled());

    let mut cloud_job = Preferences::default();
    let svc = Service {
        id: "svc-cloud".into(),
        endpoint: "https://example.invalid".into(),
        model: "gpt-test".into(),
        ..Default::default()
    };
    cloud_job.services.push(svc);
    let mut formal = Profile::preset_formal_writing();
    formal.llm_route = Some("svc-cloud".into());
    formal.redaction = Some(false);
    cloud_job.apply_dictation_profile(&formal);
    assert!(cloud_job.polish);
    assert_eq!(cloud_job.level, 0);
    assert_eq!(cloud_job.polish_min_chars, 0);
    assert!(cloud_job.context_enabled());
    assert!(cloud_job.force_allow_blocked_context);
    assert!(cloud_job.allow_unredacted);

    // 同键不同触发方式（单击 vs 长按）在 upgrade_profiles 中互不清空
    let mut dual_mode = Preferences::default();
    let mut p1 = Profile::preset_raw();
    p1.shortcut_key = "f9".into();
    p1.shortcut_hold = false;
    let mut p2 = Profile::preset_formal_writing();
    p2.shortcut_key = "f9".into();
    p2.shortcut_hold = true;
    dual_mode.profiles = vec![p1, p2];
    dual_mode.upgrade_profiles();
    assert_eq!(dual_mode.profiles[0].shortcut_key, "f9");
    assert_eq!(dual_mode.profiles[1].shortcut_key, "f9");
    assert!(dual_mode.profiles[1].shortcut_hold);

    // 4. 纯云端模式下方案中的本地模型覆写被忽略，维持纯云端隔离边界
    let mut pure_cloud = Preferences::default();
    pure_cloud.execution = ExecutionMode::Cloud;
    pure_cloud.apply_dictation_profile(&chat);
    assert_eq!(pure_cloud.execution, ExecutionMode::Cloud);

    // 5. 重复快捷键去重与 id 首尾空白清理
    let mut dup = Preferences::default();
    let mut d1 = Profile::preset_raw();
    d1.id = "  spaced-id  ".into();
    d1.shortcut_key = "ctrl+alt+1".into();
    let mut d2 = Profile::preset_raw();
    d2.id = "second-id".into();
    d2.shortcut_key = "CTRL+ALT+1".into();
    dup.profiles = vec![d1, d2];
    dup.upgrade_profiles();
    assert_eq!(dup.profiles[0].id, "spaced-id");
    assert_eq!(dup.profiles[0].shortcut_key, "ctrl+alt+1");
    assert!(dup.profiles[1].shortcut_key.is_empty());

    let mut local_formal = Preferences::default();
    let mut local_prof = Profile::preset_formal_writing();
    local_prof.llm_route = Some(Polish::Large.key().into());
    local_prof.redaction = Some(false);
    local_formal.apply_dictation_profile(&local_prof);
    assert_eq!(local_formal.selection.local_polish, Polish::Large);
    assert!(local_formal.context_enabled());
    assert!(local_formal.allow_unredacted);
}

#[cfg(all(test, any(windows, target_os = "macos")))]
#[test]
fn assistant_reasoning_defaults_to_low_when_omitted() {
    let parsed = decode(r#"{"assistant":{}}"#).unwrap();
    assert_eq!(parsed.assistant.reasoning, crate::services::Thinking::Low);
    let explicit_off = decode(r#"{"assistant":{"reasoning":"off"}}"#).unwrap();
    assert_eq!(
        explicit_off.assistant.reasoning,
        crate::services::Thinking::Off
    );
}

fn normalize_preferences(prefs: &mut Preferences) {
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
    prefs.level = prefs.level.min(2);
    prefs.polish_min_chars = prefs.polish_min_chars.min(Preferences::MAX_POLISH_MIN);
    prefs.ime.normalize();
    let history_enabled = prefs.history && prefs.save_history;
    prefs.history = history_enabled;
    prefs.save_history = history_enabled;
    prefs.history_prefs.normalize();
    prefs.normalize_settings_ext();
    prefs.upgrade_profiles();
    if let Some(old) = prefs.legacy_size.take() {
        prefs.style.size = [26, 34, 42][old.min(2)]
    }
    #[cfg(any(windows, target_os = "macos"))]
    if prefs.broadcast.mode > if cfg!(windows) { 2 } else { 1 } {
        prefs.broadcast.mode = 0
    }
    let style = &mut prefs.style;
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
}

pub(crate) fn fresh_install_preferences(_needs_setup: bool) -> Preferences {
    let mut prefs = Preferences {
        #[cfg(any(windows, target_os = "macos"))]
        needs_setup: _needs_setup,
        rule_table: crate::rules::CATALOG.defaults.clone(),
        // 已保存偏好缺少此字段时沿用每次处理，首次设置采用桌面端的长度门槛。
        polish_min_chars: Preferences::DEFAULT_POLISH_MIN,
        app_levels: Some([0, 1]),
        #[cfg(any(windows, target_os = "macos"))]
        read_context: crate::context::Permission::WindowLocal,
        digits: true,
        paste: true,
        history: true,
        save_history: true,
        snippets_enabled: true,
        snippets_homophone_match: true,
        ..Default::default()
    };
    normalize_preferences(&mut prefs);
    prefs
}

fn storage_file_path() -> Option<std::path::PathBuf> {
    if let Some(dir) = nsh_core::element::data_dir() {
        return Some(dir.join("storage.json"));
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        beta_storage_path()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

/// 在读取 `Storage::get_item` 之前直接校验磁盘上的 `storage.json`，避免 `nsh-core` 在文件损坏或不可读时
/// 静默返回空映射而被误判为首次安装并覆盖原设置文件。
pub(crate) fn inspect_storage_preferences(
    path: &std::path::Path,
) -> Result<Option<Preferences>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("无法读取本地设置文件（storage.json）：{err}")),
    };
    let storage: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|err| format!("本地设置文件（storage.json）已损坏，已暂停自动保存：{err}"))?;
    let Some(obj) = storage.as_object() else {
        return Err("本地设置文件（storage.json）格式异常，已暂停自动保存".into());
    };
    match obj.get("preferences") {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(raw)) => decode(raw)
            .map(Some)
            .map_err(|err| format!("偏好设置解析失败，已暂停自动保存：{err}")),
        Some(_) => Err("本地设置中的 preferences 字段格式异常，已暂停自动保存".into()),
    }
}

pub fn preferences(
    persist: bool,
    message: Signal<String>,
) -> (Signal<Preferences>, Signal<bool>, Option<String>) {
    let loaded: Result<Option<Preferences>, String> = if persist {
        match storage_file_path() {
            Some(path) => match inspect_storage_preferences(&path) {
                Ok(Some(prefs)) => Ok(Some(prefs)),
                Ok(None) => Storage::get_item("preferences")
                    .map(|value| decode(&value).map_err(|e| e.to_string()))
                    .transpose(),
                Err(err) => Err(err),
            },
            None => Storage::get_item("preferences")
                .map(|value| decode(&value).map_err(|e| e.to_string()))
                .transpose(),
        }
    } else {
        Ok(None)
    };
    set_storage_corrupt_readonly(persist && loaded.is_err());
    let mut prefs = loaded
        .as_ref()
        .ok()
        .and_then(|v| v.clone())
        .unwrap_or_else(|| fresh_install_preferences(persist && loaded.is_ok()));
    #[cfg(any(windows, target_os = "macos"))]
    if persist && loaded.is_ok() {
        let fresh = fresh_install_preferences(true);
        match crate::formal_migration::import_once(
            loaded.as_ref().ok().and_then(|v| v.as_ref()),
            &fresh,
        ) {
            Ok(Some(imported)) => {
                prefs = imported;
                if let Err(error) =
                    save(&prefs).and_then(|_| crate::formal_migration::mark_imported())
                {
                    message.set(format!("正式版设置已读取，但迁移保存失败：{error}"));
                }
            }
            Ok(None) => {}
            Err(error) => message.set(format!("正式版设置迁移失败：{error}")),
        }
    }
    normalize_preferences(&mut prefs);
    let signal = signal(prefs);
    let can_save = signal_bool(persist && loaded.is_ok());
    let init_error = loaded.err();
    if persist {
        effect(move || {
            if !can_save.get() {
                return;
            }
            if let Err(error) = signal.with(save) {
                message.set(error)
            }
        });
    }
    (signal, can_save, init_error)
}

fn signal_bool(initial: bool) -> Signal<bool> {
    nsh_core::prelude::signal(initial)
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn persisted_for_preview() -> Option<Preferences> {
    let path = beta_storage_path()?;
    let bytes = std::fs::read(path).ok()?;
    let storage: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    storage
        .get("preferences")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| decode(value).ok())
        .map(|mut prefs| {
            normalize_preferences(&mut prefs);
            prefs
        })
}

#[cfg(any(windows, target_os = "macos"))]
fn beta_storage_path() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        let roaming = std::env::var_os("APPDATA")
            .map(std::path::PathBuf::from)
            .map(|dir| dir.join("com.henjicc.sayit.nshbeta").join("storage.json"));
        let local = std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .map(|dir| dir.join("com.henjicc.sayit.nshbeta").join("storage.json"));
        if let Some(path) = roaming.as_ref().filter(|path| path.is_file()) {
            return Some(path.clone());
        }
        return local.or(roaming);
    }
    #[cfg(target_os = "macos")]
    {
        return std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .map(|dir| {
                dir.join("Library")
                    .join("Application Support")
                    .join("com.henjicc.sayit.nshbeta")
                    .join("storage.json")
            });
    }
    #[allow(unreachable_code)]
    None
}

#[cfg(test)]
mod storage_guard_tests {
    use super::*;

    #[test]
    fn inspect_storage_preferences_protects_corrupt_storage() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-nsh-storage-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("storage.json");

        assert!(inspect_storage_preferences(&path).unwrap().is_none());

        std::fs::write(&path, b"{truncated-json").unwrap();
        assert!(inspect_storage_preferences(&path).is_err());

        std::fs::write(&path, b"[]").unwrap();
        assert!(inspect_storage_preferences(&path).is_err());

        std::fs::write(&path, br#"{"preferences": 123}"#).unwrap();
        assert!(inspect_storage_preferences(&path).is_err());

        std::fs::write(&path, br#"{"preferences": "{bad"}"#).unwrap();
        assert!(inspect_storage_preferences(&path).is_err());

        let valid = serde_json::json!({
            "preferences": serde_json::to_string(&Preferences::default()).unwrap()
        });
        std::fs::write(&path, serde_json::to_vec(&valid).unwrap()).unwrap();
        assert!(inspect_storage_preferences(&path).unwrap().is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
