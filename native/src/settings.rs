use crate::application::Preferences;
use nsh_core::{prelude::*, storage::Storage};
use std::sync::atomic::{AtomicBool, Ordering};

static STORAGE_CORRUPT_READONLY: AtomicBool = AtomicBool::new(false);

pub fn set_storage_corrupt_readonly(readonly: bool) {
    STORAGE_CORRUPT_READONLY.store(readonly, Ordering::Release);
}

pub fn is_storage_corrupt_readonly() -> bool {
    STORAGE_CORRUPT_READONLY.load(Ordering::Acquire)
}

pub fn save(p: &Preferences) -> Result<(), String> {
    if STORAGE_CORRUPT_READONLY.load(Ordering::Acquire) {
        return Err("本地设置文件处于只读保护状态，已暂停保存，请先修复问题后重启或重置数据".into());
    }
    let encoded = serde_json::to_string(p).map_err(|e| format!("偏好编码失败：{e}"))?;
    if let Some(path) = direct_override_storage_path() {
        return write_storage_item_atomic(&path, "preferences", &encoded);
    }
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
    assert_eq!(empty.updater.channel, "auto");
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
    assert_eq!(clamped.updater.channel, "auto");
    assert!(!clamped.updater.auto_check);
    assert!(clamped.diagnostics_verbose);

    let roundtrip = decode(&serde_json::to_string(&clamped).unwrap()).unwrap();
    assert_eq!(roundtrip.orb, clamped.orb);
    assert_eq!(roundtrip.silence, clamped.silence);
    assert_eq!(roundtrip.updater, clamped.updater);
    assert_eq!(roundtrip.updater.channel, "auto");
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
    // 未获得全局在线读屏授权前，方案预设不得绕过隐私授权静默开启在线读屏。
    assert!(!cloud_job.context_enabled());
    assert!(!cloud_job.force_allow_blocked_context);
    assert!(cloud_job.allow_unredacted);
    cloud_job.context_online_notice_dismissed = true;
    cloud_job.apply_dictation_profile(&formal);
    assert!(cloud_job.context_enabled());
    assert!(cloud_job.force_allow_blocked_context);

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

#[cfg(not(target_os = "macos"))]
fn same_dir_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// 当通过 `--data-dir` / `SAYIT_DATA_DIR` 指定了隔离目录、且平台运行时未将该目录透传给
/// `nsh-core`（例如 macOS `nsh-macos-app 0.9.0` 仅暴露 `run_rust`）时，返回隔离目录内的
/// `storage.json` 路径以直接读写，避免回退或污染默认产品目录。
fn direct_override_storage_path() -> Option<std::path::PathBuf> {
    let override_dir = crate::identity::cli_or_env_data_dir()?;
    #[cfg(target_os = "macos")]
    {
        Some(override_dir.join("storage.json"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        if nsh_core::element::data_dir()
            .as_deref()
            .is_some_and(|engine_dir| same_dir_path(engine_dir, &override_dir))
        {
            None
        } else {
            Some(override_dir.join("storage.json"))
        }
    }
}

fn replace_storage_file_atomic(
    tmp_path: &std::path::Path,
    dest_path: &std::path::Path,
) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};
        use windows::core::PCWSTR;
        let src: Vec<u16> = tmp_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst: Vec<u16> = dest_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MoveFileExW(
                PCWSTR(src.as_ptr()),
                PCWSTR(dst.as_ptr()),
                MOVEFILE_REPLACE_EXISTING,
            )
            .map_err(|_| std::io::Error::last_os_error())
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(tmp_path, dest_path)
    }
}

fn reject_storage_symlink(path: &std::path::Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(format!("拒绝写入符号链接设置路径：{}", path.display()))
        }
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("读取设置路径属性失败（{}）：{err}", path.display())),
    }
}

fn read_storage_item(path: &std::path::Path, key: &str) -> Result<Option<String>, String> {
    reject_storage_symlink(path)?;
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("读取本地设置文件失败：{err}")),
    };
    let parsed: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("本地设置文件（storage.json）已损坏：{e}"))?;
    let obj = parsed
        .as_object()
        .ok_or_else(|| "本地设置文件（storage.json）格式异常".to_string())?;
    match obj.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("本地设置中的 {key} 字段格式异常")),
    }
}

fn write_storage_map_atomic(
    path: &std::path::Path,
    map: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    use std::io::Write;
    let parent = path.parent().ok_or("无法定位设置文件目录")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("创建设置目录失败：{e}"))?;
    reject_storage_symlink(parent)?;
    reject_storage_symlink(path)?;

    let payload = serde_json::to_vec(&serde_json::Value::Object(map.clone()))
        .map_err(|e| format!("偏好编码失败：{e}"))?;

    let tmp = parent.join(format!(
        ".storage.json.{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    reject_storage_symlink(&tmp)?;
    let write_res = (|| -> Result<(), String> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp)
            .map_err(|e| format!("创建临时设置文件失败：{e}"))?;
        file.write_all(&payload)
            .map_err(|e| format!("写入临时设置文件失败：{e}"))?;
        file.sync_all()
            .map_err(|e| format!("刷盘临时设置文件失败：{e}"))?;
        drop(file);
        reject_storage_symlink(path)?;
        replace_storage_file_atomic(&tmp, path).map_err(|e| format!("偏好保存失败：{e}"))?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_res
}

fn mutate_storage_item_atomic(
    path: &std::path::Path,
    key: &str,
    value: Option<&str>,
) -> Result<(), String> {
    if value.is_none()
        && matches!(
            std::fs::symlink_metadata(path),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound
        )
    {
        return Ok(());
    }
    reject_storage_symlink(path)?;

    let mut map = match std::fs::read(path) {
        Ok(bytes) => {
            let parsed: serde_json::Value = serde_json::from_slice(&bytes)
                .map_err(|e| format!("本地设置文件（storage.json）已损坏，已拒绝覆盖：{e}"))?;
            parsed
                .as_object()
                .cloned()
                .ok_or_else(|| "本地设置文件（storage.json）格式异常，已拒绝覆盖".to_string())?
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(err) => return Err(format!("读取本地设置文件失败：{err}")),
    };
    match value {
        Some(val) => {
            map.insert(key.to_owned(), serde_json::Value::String(val.to_owned()));
        }
        None => {
            if map.remove(key).is_none() {
                return Ok(());
            }
        }
    }
    write_storage_map_atomic(path, &map)
}

#[cfg(any(windows, target_os = "macos"))]
const FACTORY_RESET_MARKER_VALUE: &str = "factory-reset";

#[cfg(any(windows, target_os = "macos"))]
fn factory_reset_marker_map() -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    map.insert(
        crate::formal_migration::MARKER.into(),
        serde_json::Value::String(FACTORY_RESET_MARKER_VALUE.into()),
    );
    map
}

#[cfg(any(windows, target_os = "macos"))]
fn is_storage_file_corrupt_on_disk(path: &std::path::Path) -> Result<bool, String> {
    reject_storage_symlink(path)?;
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v.as_object().map(|_| ()))
            .is_none()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("读取本地设置文件失败：{err}")),
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn reset_storage_file_for_factory_reset(path: &std::path::Path) -> Result<(), String> {
    reject_storage_symlink(path)?;
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return write_storage_map_atomic(path, &factory_reset_marker_map());
        }
        Err(err) => return Err(format!("读取本地设置文件失败：{err}")),
    };
    if let Some(mut map) = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|v| v.as_object().cloned())
    {
        let removed_prefs = map.remove("preferences").is_some();
        let removed_pending = map.remove("formal_pending_plugin_routes_v1").is_some();
        let removed_notice = map.remove("native_upgrade_notice_pending_v1").is_some();
        let inserted_marker = if !map.contains_key(crate::formal_migration::MARKER) {
            map.insert(
                crate::formal_migration::MARKER.into(),
                serde_json::Value::String(FACTORY_RESET_MARKER_VALUE.into()),
            );
            true
        } else {
            false
        };
        if !removed_prefs && !removed_pending && !removed_notice && !inserted_marker {
            return Ok(());
        }
        return write_storage_map_atomic(path, &map);
    }
    // 损坏或非法 JSON 的 storage.json 先备份再原子写入带迁移标记的洁净对象，
    // 防止下次启动因缺失迁移标记而复活旧包名 com.vibecode.sayit 配置。
    if let Some(parent) = path.parent() {
        reject_storage_symlink(parent)?;
    }
    let bak_path = path.with_file_name("storage.json.corrupt-reset.bak");
    reject_storage_symlink(&bak_path)?;
    std::fs::write(&bak_path, &bytes)
        .map_err(|e| format!("备份损坏的设置文件失败：{e}"))?;
    write_storage_map_atomic(path, &factory_reset_marker_map())
}

#[cfg(any(windows, target_os = "macos"))]
fn reset_storage_for_factory_reset_with(
    override_path: Option<std::path::PathBuf>,
    default_path: Option<std::path::PathBuf>,
    corrupt_readonly: bool,
    mut remove_item: impl FnMut(&str),
    mut get_item: impl FnMut(&str) -> Option<String>,
    mut set_item: impl FnMut(&str, &str) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(path) = override_path {
        return reset_storage_file_for_factory_reset(&path);
    }
    // 默认路径仅在启动只读保护态或磁盘文件确实损坏时直接备份重写磁盘，
    // 正常运行时只经由 Storage API 修改，避免与后台 nsh-storage 写线程并发覆写同一文件。
    let needs_disk_repair = match default_path.as_deref() {
        Some(path) => corrupt_readonly || is_storage_file_corrupt_on_disk(path)?,
        None => false,
    };
    let preserved_marker = if needs_disk_repair
        && let Some(path) = default_path.as_deref()
    {
        reset_storage_file_for_factory_reset(path)?;
        read_storage_item(path, crate::formal_migration::MARKER)
            .ok()
            .flatten()
    } else {
        None
    };
    remove_item("preferences");
    remove_item("formal_pending_plugin_routes_v1");
    remove_item("native_upgrade_notice_pending_v1");
    if let Some(marker_val) = preserved_marker.as_deref() {
        if get_item(crate::formal_migration::MARKER).as_deref() != Some(marker_val) {
            set_item(crate::formal_migration::MARKER, marker_val)?;
        }
    } else if get_item(crate::formal_migration::MARKER).is_none() {
        set_item(crate::formal_migration::MARKER, FACTORY_RESET_MARKER_VALUE)?;
    }
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn reset_storage_for_factory_reset() -> Result<(), String> {
    reset_storage_for_factory_reset_with(
        direct_override_storage_path(),
        storage_file_path(),
        is_storage_corrupt_readonly(),
        |key| {
            let _ = Storage::remove_item(key);
        },
        |key| Storage::get_item(key),
        |key, value| Storage::set_item(key, value).map_err(|e| format!("写入重置迁移标记失败：{e}")),
    )
}

fn write_storage_items_atomic(
    path: &std::path::Path,
    entries: &[(String, String)],
) -> Result<(), String> {
    if entries.is_empty() {
        return Ok(());
    }
    reject_storage_symlink(path)?;

    let mut map = match std::fs::read(path) {
        Ok(bytes) => {
            let parsed: serde_json::Value = serde_json::from_slice(&bytes)
                .map_err(|e| format!("本地设置文件（storage.json）已损坏，已拒绝覆盖：{e}"))?;
            parsed
                .as_object()
                .cloned()
                .ok_or_else(|| "本地设置文件（storage.json）格式异常，已拒绝覆盖".to_string())?
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(err) => return Err(format!("读取本地设置文件失败：{err}")),
    };
    for (key, value) in entries {
        map.insert(key.clone(), serde_json::Value::String(value.clone()));
    }
    write_storage_map_atomic(path, &map)
}

fn write_storage_item_atomic(
    path: &std::path::Path,
    key: &str,
    value: &str,
) -> Result<(), String> {
    mutate_storage_item_atomic(path, key, Some(value))
}

fn remove_storage_item_atomic(path: &std::path::Path, key: &str) -> Result<(), String> {
    mutate_storage_item_atomic(path, key, None)
}

pub(crate) fn storage_get_item(key: &str) -> Result<Option<String>, String> {
    if let Some(path) = direct_override_storage_path() {
        return read_storage_item(&path, key);
    }
    Ok(Storage::get_item(key))
}

pub(crate) fn storage_set_item(key: &str, value: &str) -> Result<(), String> {
    if is_storage_corrupt_readonly() {
        return Err("配置处于只读保护状态".into());
    }
    if let Some(path) = direct_override_storage_path() {
        return write_storage_item_atomic(&path, key, value);
    }
    Storage::set_item(key, value).map_err(|e| format!("存储写入失败：{e}"))
}

/// 将多个键值合并为对 `storage.json` 的一次原子写入；默认路径在磁盘落盘成功后再同步至内存 `Storage`。
pub(crate) fn storage_set_items_atomic(entries: &[(String, String)]) -> Result<(), String> {
    if is_storage_corrupt_readonly() {
        return Err("配置处于只读保护状态".into());
    }
    if entries.is_empty() {
        return Ok(());
    }
    if let Some(path) = direct_override_storage_path() {
        return write_storage_items_atomic(&path, entries);
    }
    if let Some(path) = storage_file_path() {
        write_storage_items_atomic(&path, entries)?;
    }
    for (key, value) in entries {
        Storage::set_item(key.as_str(), value.as_str())
            .map_err(|e| format!("存储写入失败：{e}"))?;
    }
    Ok(())
}

pub(crate) fn storage_remove_item(key: &str) -> Result<(), String> {
    if is_storage_corrupt_readonly() {
        return Err("配置处于只读保护状态".into());
    }
    if let Some(path) = direct_override_storage_path() {
        return remove_storage_item_atomic(&path, key);
    }
    let _ = Storage::remove_item(key);
    Ok(())
}

fn storage_file_path() -> Option<std::path::PathBuf> {
    if let Some(dir) = crate::identity::cli_or_env_data_dir() {
        return Some(dir.join("storage.json"));
    }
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

#[cfg(any(windows, target_os = "macos"))]
struct StartupMigrationOutcome {
    imported: bool,
    toast_error: Option<String>,
    readonly_error: Option<String>,
}

#[cfg(any(windows, target_os = "macos"))]
fn apply_startup_migration_result(
    loaded_is_none: bool,
    prefs: &mut Preferences,
    storage_items: &mut Vec<(String, String)>,
    result: Result<Option<crate::formal_migration::ImportedMigration>, String>,
) -> StartupMigrationOutcome {
    match result {
        Ok(Some(imported)) => {
            *prefs = imported.prefs;
            *storage_items = imported.storage_items;
            StartupMigrationOutcome {
                imported: true,
                toast_error: None,
                readonly_error: None,
            }
        }
        Ok(None) => StartupMigrationOutcome {
            imported: false,
            toast_error: None,
            readonly_error: None,
        },
        Err(error) => {
            if loaded_is_none {
                // 首次升级进入原生且正式版状态/数据目录读取失败时，禁止把默认空白偏好写入 storage.json，
                // 并关闭不可跳过的强制新手引导，让用户修复状态或重新挂载外置盘后重启重试。
                prefs.needs_setup = false;
                StartupMigrationOutcome {
                    imported: false,
                    toast_error: None,
                    readonly_error: Some(format!(
                        "正式版设置迁移失败，已切换为只读保护：{error}"
                    )),
                }
            } else {
                StartupMigrationOutcome {
                    imported: false,
                    toast_error: Some(format!("正式版设置迁移失败：{error}")),
                    readonly_error: None,
                }
            }
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn build_migration_commit_entries(
    prefs: &Preferences,
    mut extra_items: Vec<(String, String)>,
) -> Result<Vec<(String, String)>, String> {
    let encoded = serde_json::to_string(prefs).map_err(|e| format!("偏好编码失败：{e}"))?;
    extra_items.push(("preferences".into(), encoded));
    Ok(extra_items)
}

#[cfg(any(windows, target_os = "macos"))]
fn commit_migration_storage(
    prefs: &Preferences,
    extra_items: Vec<(String, String)>,
) -> Result<(), String> {
    let entries = build_migration_commit_entries(prefs, extra_items)?;
    storage_set_items_atomic(&entries)
}

#[cfg(any(windows, target_os = "macos"))]
fn apply_startup_migration_commit_error(
    loaded_is_none: bool,
    prefs: &mut Preferences,
    error: String,
) -> StartupMigrationOutcome {
    if loaded_is_none {
        // 首次迁移写盘或写标记失败时与读取失败一致进入只读保护，防止后续保存覆写半成品状态或下次启动重复迁移。
        prefs.needs_setup = false;
        StartupMigrationOutcome {
            imported: false,
            toast_error: None,
            readonly_error: Some(format!(
                "正式版设置已读取，但迁移保存失败，已切换为只读保护：{error}"
            )),
        }
    } else {
        StartupMigrationOutcome {
            imported: false,
            toast_error: Some(format!("正式版设置已读取，但迁移保存失败：{error}")),
            readonly_error: None,
        }
    }
}

pub fn preferences(
    persist: bool,
    message: Signal<String>,
) -> (Signal<Preferences>, Signal<bool>, Option<String>) {
    let loaded: Result<Option<Preferences>, String> = if persist {
        if let Some(path) = direct_override_storage_path() {
            inspect_storage_preferences(&path)
        } else {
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
    #[allow(unused_mut)]
    let mut migration_readonly_error: Option<String> = None;
    #[cfg(any(windows, target_os = "macos"))]
    if persist && loaded.is_ok() {
        let fresh = fresh_install_preferences(true);
        let loaded_is_none = matches!(&loaded, Ok(None));
        let mut migration_storage_items = Vec::new();
        let outcome = apply_startup_migration_result(
            loaded_is_none,
            &mut prefs,
            &mut migration_storage_items,
            crate::formal_migration::import_once(
                loaded.as_ref().ok().and_then(|v| v.as_ref()),
                &fresh,
            ),
        );
        let outcome = if outcome.imported {
            match commit_migration_storage(&prefs, migration_storage_items) {
                Ok(()) => outcome,
                Err(error) => {
                    apply_startup_migration_commit_error(loaded_is_none, &mut prefs, error)
                }
            }
        } else {
            outcome
        };
        if let Some(readonly_err) = outcome.readonly_error {
            set_storage_corrupt_readonly(true);
            migration_readonly_error = Some(readonly_err);
        } else if let Some(toast_err) = outcome.toast_error {
            message.set(toast_err);
        } else if let Some(notice) = crate::formal_migration::take_migration_notice() {
            message.set(notice);
        }
    }
    let can_persist = persist && loaded.is_ok() && migration_readonly_error.is_none();
    normalize_preferences(&mut prefs);
    #[cfg(any(windows, target_os = "macos"))]
    if can_persist {
        if let Some(dir) = crate::services::directory()
            && let Ok(discovered) = crate::services::scan_saved_keys_in_vault(&dir, &prefs)
            && !discovered.is_empty()
            && crate::services::apply_discovered_saved_keys_initial(&mut prefs, &discovered)
        {
            let _ = save(&prefs);
        }
    }
    let signal = signal(prefs);
    let can_save = signal_bool(can_persist);
    let init_error = loaded.err().or(migration_readonly_error);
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

#[cfg(windows)]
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
    if let Some(dir) = crate::identity::initial_data_dir() {
        return Some(dir.join("storage.json"));
    }
    #[cfg(windows)]
    {
        let local = std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .map(|dir| dir.join(crate::identity::PRODUCT_ID).join("storage.json"));
        let roaming = std::env::var_os("APPDATA")
            .map(std::path::PathBuf::from)
            .map(|dir| dir.join(crate::identity::PRODUCT_ID).join("storage.json"));
        if crate::identity::IS_BETA {
            if let Some(path) = roaming.as_ref().filter(|path| path.is_file()) {
                return Some(path.clone());
            }
            return local.or(roaming);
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
                    .join(crate::identity::PRODUCT_ID)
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

    #[test]
    fn write_storage_item_atomic_preserves_other_keys_and_rejects_corrupt_file() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-nsh-storage-atomic-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("storage.json");

        write_storage_item_atomic(&path, "marker", "v1").unwrap();
        let mut prefs = Preferences::default();
        prefs.polish = true;
        let encoded = serde_json::to_string(&prefs).unwrap();
        write_storage_item_atomic(&path, "preferences", &encoded).unwrap();

        let raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["marker"], "v1");
        let reloaded = inspect_storage_preferences(&path).unwrap().unwrap();
        assert!(reloaded.polish);

        // 损坏文件绝不静默覆盖
        std::fs::write(&path, b"{corrupt").unwrap();
        assert!(write_storage_item_atomic(&path, "preferences", &encoded).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_and_remove_storage_item_atomic_handle_missing_present_and_corrupt_files() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-nsh-storage-rw-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("storage.json");

        // 文件不存在时读取返回 None，删除静默返回 Ok 且不创建空文件
        assert_eq!(read_storage_item(&path, "k1").unwrap(), None);
        remove_storage_item_atomic(&path, "k1").unwrap();
        assert!(!path.exists());

        write_storage_item_atomic(&path, "k1", "v1").unwrap();
        write_storage_item_atomic(&path, "k2", "v2").unwrap();
        assert_eq!(read_storage_item(&path, "k1").unwrap().as_deref(), Some("v1"));
        assert_eq!(read_storage_item(&path, "k2").unwrap().as_deref(), Some("v2"));

        remove_storage_item_atomic(&path, "k1").unwrap();
        assert_eq!(read_storage_item(&path, "k1").unwrap(), None);
        assert_eq!(read_storage_item(&path, "k2").unwrap().as_deref(), Some("v2"));

        // 损坏文件拒绝读取与删除覆写
        std::fs::write(&path, b"{broken").unwrap();
        assert!(read_storage_item(&path, "k2").is_err());
        assert!(remove_storage_item_atomic(&path, "k2").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn startup_migration_failure_on_first_upgrade_enters_readonly_and_skips_onboarding() {
        let mut prefs = fresh_install_preferences(true);
        assert!(prefs.needs_setup);

        // 首次升级（loaded == Ok(None)）迁移失败：强制只读保护、不弹出不可关闭新手引导
        let mut items = Vec::new();
        let outcome = apply_startup_migration_result(
            true,
            &mut prefs,
            &mut items,
            Err("外置数据目录离线".into()),
        );
        assert!(!outcome.imported);
        assert!(outcome.readonly_error.is_some());
        assert!(outcome.toast_error.is_none());
        assert!(!prefs.needs_setup);

        // 已有原生偏好时迁移失败：仅弹窗提示，不锁死已有原生配置
        let mut existing = fresh_install_preferences(false);
        let outcome_existing = apply_startup_migration_result(
            false,
            &mut existing,
            &mut items,
            Err("读取失败".into()),
        );
        assert!(!outcome_existing.imported);
        assert!(outcome_existing.readonly_error.is_none());
        assert!(outcome_existing.toast_error.is_some());

        // 首次迁移读取成功但保存/写标记失败：与读取失败一致进入只读保护并关闭新手引导
        let mut commit_fail = fresh_install_preferences(true);
        let outcome_commit = apply_startup_migration_commit_error(
            true,
            &mut commit_fail,
            "磁盘空间不足".into(),
        );
        assert!(!outcome_commit.imported);
        assert!(outcome_commit.readonly_error.is_some());
        assert!(outcome_commit.toast_error.is_none());
        assert!(!commit_fail.needs_setup);

        // 已有原生偏好时迁移保存失败：仅弹窗提示，不进入只读保护
        let mut existing_commit = fresh_install_preferences(false);
        let outcome_existing_commit = apply_startup_migration_commit_error(
            false,
            &mut existing_commit,
            "权限不足".into(),
        );
        assert!(!outcome_existing_commit.imported);
        assert!(outcome_existing_commit.readonly_error.is_none());
        assert!(outcome_existing_commit.toast_error.is_some());
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn factory_reset_recovers_corrupt_storage_and_readonly_blocks_storage_writes() {
        let marker_key = crate::formal_migration::MARKER;
        let dir = std::env::temp_dir().join(format!(
            "sayit-nsh-storage-reset-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("storage.json");

        // 1. 正常 storage.json 重置：移除 preferences、pending 路由与一次性升级提示键，保留已有其他键并补齐迁移标记。
        write_storage_item_atomic(&path, "preferences", "{}").unwrap();
        write_storage_item_atomic(&path, "formal_pending_plugin_routes_v1", "{\"ocr\":null}")
            .unwrap();
        write_storage_item_atomic(&path, "native_upgrade_notice_pending_v1", "1").unwrap();
        write_storage_item_atomic(&path, "keep_marker", "v20").unwrap();
        reset_storage_file_for_factory_reset(&path).unwrap();
        assert_eq!(read_storage_item(&path, "preferences").unwrap(), None);
        assert_eq!(
            read_storage_item(&path, "formal_pending_plugin_routes_v1").unwrap(),
            None
        );
        assert_eq!(
            read_storage_item(&path, "native_upgrade_notice_pending_v1").unwrap(),
            None
        );
        assert_eq!(
            read_storage_item(&path, "keep_marker").unwrap().as_deref(),
            Some("v20")
        );
        assert_eq!(
            read_storage_item(&path, marker_key).unwrap().as_deref(),
            Some(FACTORY_RESET_MARKER_VALUE)
        );

        // 2. 损坏 storage.json 重置：先备份至 storage.json.corrupt-reset.bak 再原子写入迁移标记，后续可正常恢复保存。
        std::fs::write(&path, b"{broken-json").unwrap();
        reset_storage_file_for_factory_reset(&path).unwrap();
        assert_eq!(
            std::fs::read(dir.join("storage.json.corrupt-reset.bak")).unwrap(),
            b"{broken-json"
        );
        assert_eq!(
            read_storage_item(&path, marker_key).unwrap().as_deref(),
            Some(FACTORY_RESET_MARKER_VALUE)
        );
        write_storage_item_atomic(&path, "preferences", "{}").unwrap();
        assert_eq!(
            read_storage_item(&path, "preferences").unwrap().as_deref(),
            Some("{}")
        );

        // 3a. 默认路径正常运行时（非只读保护且磁盘 JSON 完好）：绝不直接改写磁盘文件，仅通过 Storage API 删除目标键并补齐标记。
        let healthy_dir = dir.join("healthy-default-profile");
        std::fs::create_dir_all(&healthy_dir).unwrap();
        let healthy_path = healthy_dir.join("storage.json");
        let original_disk_bytes = br#"{"preferences":"{}","unrelated":"keep"}"#;
        std::fs::write(&healthy_path, original_disk_bytes).unwrap();
        let healthy_mem = std::cell::RefCell::new(std::collections::BTreeMap::<String, String>::from([
            ("preferences".into(), "{}".into()),
            ("formal_pending_plugin_routes_v1".into(), "{}".into()),
            ("native_upgrade_notice_pending_v1".into(), "1".into()),
        ]));
        reset_storage_for_factory_reset_with(
            None,
            Some(healthy_path.clone()),
            false,
            |k| {
                healthy_mem.borrow_mut().remove(k);
            },
            |k| healthy_mem.borrow().get(k).cloned(),
            |k, v| {
                healthy_mem.borrow_mut().insert(k.into(), v.into());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            std::fs::read(&healthy_path).unwrap(),
            original_disk_bytes,
            "正常运行时默认路径不得直接覆写磁盘 storage.json"
        );
        assert!(!healthy_dir.join("storage.json.corrupt-reset.bak").exists());
        assert!(!healthy_mem.borrow().contains_key("preferences"));
        assert!(!healthy_mem.borrow().contains_key("formal_pending_plugin_routes_v1"));
        assert!(!healthy_mem.borrow().contains_key("native_upgrade_notice_pending_v1"));
        assert_eq!(
            healthy_mem.borrow().get(marker_key).map(String::as_str),
            Some(FACTORY_RESET_MARKER_VALUE)
        );

        // 3b. 默认路径磁盘损坏时走统一备份重写逻辑，并同步写入内存存储标记，防下次启动复活旧包名配置。
        let default_dir = dir.join("default-profile");
        std::fs::create_dir_all(&default_dir).unwrap();
        let default_path = default_dir.join("storage.json");
        std::fs::write(&default_path, b"{corrupt-default").unwrap();
        let mem = std::cell::RefCell::new(std::collections::BTreeMap::<String, String>::from([
            ("preferences".into(), "{}".into()),
        ]));
        reset_storage_for_factory_reset_with(
            None,
            Some(default_path.clone()),
            false,
            |k| {
                mem.borrow_mut().remove(k);
            },
            |k| mem.borrow().get(k).cloned(),
            |k, v| {
                mem.borrow_mut().insert(k.into(), v.into());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            std::fs::read(default_dir.join("storage.json.corrupt-reset.bak")).unwrap(),
            b"{corrupt-default"
        );
        assert_eq!(
            read_storage_item(&default_path, marker_key)
                .unwrap()
                .as_deref(),
            Some(FACTORY_RESET_MARKER_VALUE)
        );
        assert!(!mem.borrow().contains_key("preferences"));
        assert_eq!(
            mem.borrow().get(marker_key).map(String::as_str),
            Some(FACTORY_RESET_MARKER_VALUE)
        );

        // 3c. 启动处于只读保护态（corrupt_readonly = true）时，即使外层 JSON 合法也直接修复落盘并同步标记。
        let readonly_dir = dir.join("readonly-default-profile");
        std::fs::create_dir_all(&readonly_dir).unwrap();
        let readonly_path = readonly_dir.join("storage.json");
        std::fs::write(
            &readonly_path,
            format!(r#"{{"preferences":"{{bad","{marker_key}":"v20"}}"#),
        )
        .unwrap();
        let ro_mem = std::cell::RefCell::new(std::collections::BTreeMap::<String, String>::new());
        reset_storage_for_factory_reset_with(
            None,
            Some(readonly_path.clone()),
            true,
            |k| {
                ro_mem.borrow_mut().remove(k);
            },
            |k| ro_mem.borrow().get(k).cloned(),
            |k, v| {
                ro_mem.borrow_mut().insert(k.into(), v.into());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(read_storage_item(&readonly_path, "preferences").unwrap(), None);
        assert_eq!(
            read_storage_item(&readonly_path, marker_key)
                .unwrap()
                .as_deref(),
            Some("v20")
        );
        assert_eq!(
            ro_mem.borrow().get(marker_key).map(String::as_str),
            Some("v20")
        );

        // 4. 缺失 storage.json 重置时同样写入迁移标记，避免复活旧包名 com.vibecode.sayit 配置。
        let missing_path = dir.join("missing").join("storage.json");
        reset_storage_file_for_factory_reset(&missing_path).unwrap();
        assert_eq!(
            read_storage_item(&missing_path, marker_key)
                .unwrap()
                .as_deref(),
            Some(FACTORY_RESET_MARKER_VALUE)
        );

        // 5. 只读保护状态下，storage_set_item / storage_remove_item 必须拒绝修改磁盘。
        struct ReadonlyGuard(bool);
        impl Drop for ReadonlyGuard {
            fn drop(&mut self) {
                set_storage_corrupt_readonly(self.0);
            }
        }
        let _guard = ReadonlyGuard(is_storage_corrupt_readonly());
        set_storage_corrupt_readonly(true);
        assert!(storage_set_item("any_key", "val").is_err());
        assert!(storage_remove_item("any_key").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn atomic_migration_commit_writes_all_keys_together_and_leaves_storage_clean_on_failure() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-nsh-migration-atomic-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let mut prefs = fresh_install_preferences(false);
        prefs.polish = true;
        let extra_items = vec![
            (crate::formal_migration::MARKER.to_owned(), "v20".to_owned()),
            (
                "formal_pending_plugin_routes_v1".to_owned(),
                r#"{"ocr":null}"#.to_owned(),
            ),
            ("native_upgrade_notice_pending_v1".to_owned(), "1".to_owned()),
        ];
        let entries = build_migration_commit_entries(&prefs, extra_items).unwrap();

        // 1. 成功路径：偏好、迁移标记、暂存插件路由与升级提示在一次原子写中全部落盘
        let ok_path = dir.join("ok").join("storage.json");
        write_storage_items_atomic(&ok_path, &entries).unwrap();
        let reloaded = inspect_storage_preferences(&ok_path).unwrap().unwrap();
        assert!(reloaded.polish);
        assert_eq!(
            read_storage_item(&ok_path, crate::formal_migration::MARKER)
                .unwrap()
                .as_deref(),
            Some("v20")
        );
        assert_eq!(
            read_storage_item(&ok_path, "formal_pending_plugin_routes_v1")
                .unwrap()
                .as_deref(),
            Some(r#"{"ocr":null}"#)
        );
        assert_eq!(
            read_storage_item(&ok_path, "native_upgrade_notice_pending_v1")
                .unwrap()
                .as_deref(),
            Some("1")
        );

        // 2. 失败路径：写入失败时 storage.json 不残留半成品键，首次升级切只读保护，下次启动仍按首次升级处理
        let blocked_parent = dir.join("blocked-parent");
        std::fs::write(&blocked_parent, b"not-a-dir").unwrap();
        let fail_path = blocked_parent.join("storage.json");
        let err = write_storage_items_atomic(&fail_path, &entries).unwrap_err();
        assert!(!fail_path.exists());

        let mut first_upgrade_prefs = fresh_install_preferences(true);
        let outcome = apply_startup_migration_commit_error(true, &mut first_upgrade_prefs, err);
        assert!(outcome.readonly_error.is_some());
        assert!(!first_upgrade_prefs.needs_setup);

        // 修复父路径后下次启动探测：文件仍不存在 -> Ok(None)，继续走首次升级路径
        std::fs::remove_file(&blocked_parent).unwrap();
        assert!(inspect_storage_preferences(&fail_path).unwrap().is_none());
        assert_eq!(
            read_storage_item(&fail_path, crate::formal_migration::MARKER).unwrap(),
            None
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
