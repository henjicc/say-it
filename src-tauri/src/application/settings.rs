use crate::persistence::save_persisted_state_with_app_settings;
use crate::state::RuntimeState;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};

pub(crate) const SETTINGS_SCHEMA_VERSION: u32 = 11;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppSettings {
    #[serde(default = "schema_version")]
    pub(crate) schema_version: u32,
    #[serde(default)]
    pub(crate) legacy_imported: bool,
    #[serde(default = "empty_object")]
    pub(crate) dictation_prefs: Value,
    #[serde(default = "empty_object")]
    pub(crate) subtitle_prefs: Value,
    #[serde(default = "empty_object")]
    pub(crate) compare_prefs: Value,
    /// 全局热词与上下文，见 `application::customization`。
    #[serde(default = "empty_object")]
    pub(crate) customization_prefs: Value,
    #[serde(default = "default_assistant_prefs")]
    pub(crate) assistant_prefs: Value,
    /// 字幕翻译与助手翻译输入共用的翻译设置，见 `application::translation`。
    #[serde(default = "empty_object")]
    pub(crate) translation_prefs: Value,
    /// 同声传译（语音→克隆语音+字幕）设置，见 `application::live_interpret`。
    #[serde(default = "empty_object")]
    pub(crate) live_interpret_prefs: Value,
    /// 录音转写与字幕 AI 优化偏好（单行字数、排版选项、独立在线优化模型等）。
    #[serde(default = "empty_object")]
    pub(crate) transcription_prefs: Value,
    #[serde(default = "default_history_prefs")]
    pub(crate) history_prefs: Value,
    #[serde(default = "default_diagnostics_prefs")]
    pub(crate) diagnostics_prefs: Value,
    #[serde(default = "default_updater_prefs")]
    pub(crate) updater_prefs: Value,
    /// 全局运行模式（自定义 / 纯本地 / 纯云端）及各模式独立记忆的模型槽位。
    #[serde(default = "default_execution_mode_prefs")]
    pub(crate) execution_mode_prefs: Value,
    #[serde(default)]
    pub(crate) onboarding_version: u32,
    #[serde(default = "empty_object")]
    pub(crate) setup_results: Value,
    #[serde(default = "default_theme")]
    pub(crate) theme: Value,
    #[serde(default = "default_ui_prefs")]
    pub(crate) ui_prefs: Value,
    #[serde(default)]
    pub(crate) custom_cue_start: Option<CustomCueFile>,
    #[serde(default)]
    pub(crate) custom_cue_end: Option<CustomCueFile>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CustomCueFile {
    pub(crate) relative_path: String,
    pub(crate) mime_type: String,
}

fn schema_version() -> u32 {
    SETTINGS_SCHEMA_VERSION
}
fn empty_object() -> Value {
    serde_json::json!({})
}
fn default_theme() -> Value {
    serde_json::json!({
        "tone":"system",
        "accent":"#2563EB",
        "backgroundMode":"custom",
        "background":"#F8F9FB"
    })
}
fn default_ui_prefs() -> Value {
    serde_json::json!({
        "locale":"system"
    })
}
/// 旧版暗色默认主题：供 schema < 9 升级与旧 localStorage 导入保持暗色一致，不把老用户静默切亮。
fn legacy_dark_default_theme() -> Value {
    serde_json::json!({
        "tone":"dark",
        "accent":"#2767EA",
        "backgroundMode":"custom",
        "background":"#0F0F0F"
    })
}
/// 早期暗色默认主题（schema 7 之前 #5199FF；schema 9 之前 #286EC8），升级时收敛到上代暗色默认，
/// 避免老用户升级后从暗色被静默切到亮色；用户自定义颜色始终保持不动。
fn superseded_default_themes() -> [Value; 2] {
    [
        serde_json::json!({
            "tone":"dark",
            "accent":"#5199FF",
            "backgroundMode":"followAccent",
            "background":"#0A0E16"
        }),
        serde_json::json!({
            "tone":"dark",
            "accent":"#286EC8",
            "backgroundMode":"custom",
            "background":"#0F0F0F"
        }),
    ]
}
fn default_assistant_prefs() -> Value {
    serde_json::to_value(crate::application::assistant::AssistantPreferences::default())
        .expect("default assistant preferences must serialize")
}
fn default_history_prefs() -> Value {
    serde_json::json!({
        "enabled":true,
        "retentionDays":30,
        "excludedApps":[],
        "finalDraftObservationEnabled":false,
        "correctionLearningEnabled":false,
        "cloudLearningContextEnabled":false,
        "learningMemoryRetentionDays":180,
        "smartInputRecordingEnabled":false,
        "saveAudioEnabled":false
    })
}
fn default_diagnostics_prefs() -> Value {
    serde_json::json!({"verboseLogging":false})
}
fn default_updater_prefs() -> Value {
    crate::application::updater::default_updater_prefs_value()
}
fn default_execution_mode_prefs() -> Value {
    crate::application::execution_mode::default_execution_mode_prefs_value()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: schema_version(),
            legacy_imported: false,
            dictation_prefs: empty_object(),
            subtitle_prefs: empty_object(),
            compare_prefs: empty_object(),
            customization_prefs: empty_object(),
            assistant_prefs: default_assistant_prefs(),
            translation_prefs: serde_json::json!({
                "engine": "llm", "model": "", "llmProviderId": "default", "llmModel": ""
            }),
            live_interpret_prefs: empty_object(),
            transcription_prefs: empty_object(),
            history_prefs: default_history_prefs(),
            diagnostics_prefs: default_diagnostics_prefs(),
            updater_prefs: default_updater_prefs(),
            execution_mode_prefs: default_execution_mode_prefs(),
            onboarding_version: 0,
            setup_results: empty_object(),
            theme: default_theme(),
            ui_prefs: default_ui_prefs(),
            custom_cue_start: None,
            custom_cue_end: None,
        }
    }
}

// 设置 v8：Windows 系统 OCR 选择指向内置 PP-OCR；macOS 的 Vision 默认值保持不变。
// 2.0：未选择 OCR 时两个平台都默认内置 PP-OCR；macOS 上明确选了系统 OCR 的保持不变。
fn migrate_ocr_selection(prefs: &mut Value) {
    let Some(prefs) = prefs.as_object_mut() else {
        return;
    };
    if prefs.is_empty() {
        return;
    }
    let selected = prefs
        .get("activeAppContextOcrModel")
        .and_then(Value::as_str)
        .unwrap_or("");
    let model = if selected.is_empty() {
        Some(crate::providers::PPOCR_MODEL_ID)
    } else if cfg!(windows) && matches!(selected, "system-ocr" | "system" | "builtin-windows-ocr") {
        Some(crate::providers::PPOCR_MODEL_ID)
    } else if selected == "ppocr" || selected == crate::providers::PPOCR_PROVIDER_ID {
        Some(crate::providers::PPOCR_MODEL_ID)
    } else {
        None
    };
    if let Some(model) = model {
        prefs.insert(
            "activeAppContextOcrModel".into(),
            Value::String(model.into()),
        );
    }
    if prefs
        .get("activeAppContextOcrModel")
        .and_then(Value::as_str)
        == Some(crate::providers::PPOCR_MODEL_ID)
    {
        prefs.insert(
            "activeAppContextOcrEngine".into(),
            Value::String("ppocr".into()),
        );
    }
}

/// 已下架的识别模型选择换成对应的当前模型：听写、字幕的 asrModel 与模型对比的各格。
fn migrate_superseded_asr_models(settings: &mut AppSettings) {
    let current = |value: &mut Value| {
        if let Some(model) = value.as_str() {
            let next = crate::providers::registry::current_asr_model_id(model);
            if next != model {
                *value = Value::String(next.into());
            }
        }
    };
    for prefs in [&mut settings.dictation_prefs, &mut settings.subtitle_prefs] {
        if let Some(model) = prefs.get_mut("asrModel") {
            current(model);
        }
    }
    if let Some(cells) = settings
        .compare_prefs
        .get_mut("cellModels")
        .and_then(Value::as_array_mut)
    {
        cells.iter_mut().for_each(current);
    }
}

/// 设置 v10：翻译模型从字幕和助手各自一份合并为共用的 `translationPrefs`。
/// 字幕原来只支持专用翻译模型，开着字幕翻译时沿用它；否则沿用助手的翻译方式。
/// 字幕改为只存开关 `translationEnabled`。
/// 按旧字段是否还在判断，加载和导入旧版 localStorage 设置时都会调用，重复调用不改变结果；
/// 全新安装的默认设置自带完整的 `translationPrefs`，不会被旧字段改写。
fn migrate_shared_translation(settings: &mut AppSettings) {
    let subtitle_model = settings
        .subtitle_prefs
        .get("translationModel")
        .and_then(Value::as_str)
        .filter(|model| !model.trim().is_empty() && *model != "none")
        .map(str::to_owned);
    if let Some(subtitles) = settings.subtitle_prefs.as_object_mut() {
        if subtitles.remove("translationModel").is_some() && !subtitles.contains_key("translationEnabled") {
            subtitles.insert("translationEnabled".into(), Value::Bool(subtitle_model.is_some()));
        }
    }
    if settings.translation_prefs.as_object().is_some_and(|prefs| !prefs.is_empty()) {
        return;
    }
    let assistant = &settings.assistant_prefs;
    let assistant_model = assistant
        .get("translationModel")
        .and_then(Value::as_str)
        .filter(|model| !model.trim().is_empty() && *model != "none");
    let assistant_dedicated = assistant.get("translationEngine").and_then(Value::as_str)
        == Some("dedicated")
        || (assistant.get("translationEngine").is_none() && assistant_model.is_some());
    let llm = assistant.get("translateSpeech");
    let llm_field = |key: &str, fallback: &str| {
        llm.and_then(|feature| feature.get(key))
            .and_then(Value::as_str)
            .unwrap_or(fallback)
            .to_owned()
    };
    let (engine, model) = match (subtitle_model, assistant_dedicated, assistant_model) {
        (Some(model), _, _) => ("dedicated", model),
        (None, true, Some(model)) => ("dedicated", model.to_owned()),
        _ => ("llm", String::new()),
    };
    settings.translation_prefs = serde_json::json!({
        "engine": engine,
        "model": model,
        "llmProviderId": llm_field("llmProviderId", "default"),
        "llmModel": llm_field("llmModel", ""),
    });
    if let Some(assistant) = settings.assistant_prefs.as_object_mut() {
        assistant.remove("translationEngine");
        assistant.remove("translationModel");
    }
}

/// 设置 v11：麦克风保活默认从 60 秒提升到 10 分钟（600_000 ms）；
/// 升级时将此前设为 0（关闭）、60 秒（旧默认）或未配置的老用户一并迁移到 10 分钟，
/// 避免频繁冷启麦克风造成开口吞首字；其余自定义时长和常开模式保持不变。
fn migrate_mic_keep_alive(prefs: &mut Value) {
    let Some(prefs) = prefs.as_object_mut() else {
        return;
    };
    if prefs.is_empty() {
        return;
    }
    if prefs.get("micAlwaysOn").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let current = prefs.get("keepAliveMs").and_then(Value::as_u64);
    if matches!(current, None | Some(0) | Some(60_000)) {
        prefs.insert("keepAliveMs".into(), Value::Number(600_000.into()));
    }
}

pub(crate) fn migrate_loaded_settings(settings: &mut AppSettings) {
    migrate_ocr_selection(&mut settings.dictation_prefs);
    migrate_shared_translation(settings);
    migrate_superseded_asr_models(settings);
    if settings.schema_version < 11 {
        migrate_mic_keep_alive(&mut settings.dictation_prefs);
    }
    if let Some(history) = settings.history_prefs.as_object_mut() {
        let legacy_learning = history
            .get("finalDraftLearningEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        history
            .entry("finalDraftObservationEnabled")
            .or_insert(Value::Bool(legacy_learning));
        history
            .entry("correctionLearningEnabled")
            .or_insert(Value::Bool(legacy_learning));
        history
            .entry("cloudLearningContextEnabled")
            .or_insert(Value::Bool(false));
        history
            .entry("learningMemoryRetentionDays")
            .or_insert(Value::Number(180.into()));
        history.remove("finalDraftLearningEnabled");
    } else {
        settings.history_prefs = default_history_prefs();
    }
    if settings.schema_version < 5 {
        let legacy_verbose = settings
            .dictation_prefs
            .get("debugLog")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        settings.diagnostics_prefs = serde_json::json!({"verboseLogging":legacy_verbose});
    }
    if settings.schema_version < 9 && superseded_default_themes().contains(&settings.theme) {
        settings.theme = legacy_dark_default_theme();
    }
    settings.schema_version = SETTINGS_SCHEMA_VERSION;
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LegacySettingsImport {
    pub(crate) dictation_prefs: Option<Value>,
    pub(crate) subtitle_prefs: Option<Value>,
    pub(crate) compare_prefs: Option<Value>,
    pub(crate) theme: Option<Value>,
    pub(crate) custom_cue_start: Option<String>,
    pub(crate) custom_cue_end: Option<String>,
}

fn valid_object(value: &Value) -> Result<(), String> {
    if value.is_object() {
        Ok(())
    } else {
        Err("配置必须是 JSON 对象".into())
    }
}

#[tauri::command]
pub(crate) fn import_legacy_settings(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    legacy: LegacySettingsImport,
    retry: Option<bool>,
) -> Result<AppSettings, String> {
    let mut current = state
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败")?
        .clone();
    if current.legacy_imported && retry != Some(true) {
        return Ok(current);
    }
    // 本次启动刚消费过「重置数据」标记：后端数据已清空，但前端 localStorage 镜像
    // 里仍是重置前的旧配置（该镜像在 WebView2 目录内，不在数据根，不受重置影响）。
    // 照常导入会把听写/字幕/对比偏好与主题整套复活，使「恢复到刚安装时的状态」
    // 名存实亡。这里跳过导入，并把 legacy_imported 落盘，避免下次启动再导一遍。
    if crate::application::data_root::reset_just_consumed() && retry != Some(true) {
        current.schema_version = SETTINGS_SCHEMA_VERSION;
        current.legacy_imported = true;
        save_settings_then_commit(&app, &state, current.clone())?;
        return Ok(current);
    }
    let mut imported_dictation = false;
    if current.dictation_prefs == empty_object() {
        if let Some(v) = legacy.dictation_prefs {
            valid_object(&v)?;
            current.dictation_prefs = v;
            imported_dictation = true;
        }
    }
    if current.subtitle_prefs == empty_object() {
        if let Some(v) = legacy.subtitle_prefs {
            valid_object(&v)?;
            current.subtitle_prefs = v;
        }
    }
    if current.compare_prefs == empty_object() {
        if let Some(v) = legacy.compare_prefs {
            valid_object(&v)?;
            current.compare_prefs = v;
        }
    }
    if current.theme == default_theme() {
        if let Some(v) = legacy.theme {
            valid_object(&v)?;
            current.theme = if superseded_default_themes().contains(&v) {
                legacy_dark_default_theme()
            } else {
                v
            };
        }
    }
    if current.custom_cue_start.is_none() {
        if let Some(data) = legacy.custom_cue_start {
            current.custom_cue_start = Some(store_cue(&app, "start", &data)?);
        }
    }
    if current.custom_cue_end.is_none() {
        if let Some(data) = legacy.custom_cue_end {
            current.custom_cue_end = Some(store_cue(&app, "end", &data)?);
        }
    }
    migrate_ocr_selection(&mut current.dictation_prefs);
    if imported_dictation || current.schema_version < 11 {
        migrate_mic_keep_alive(&mut current.dictation_prefs);
    }
    migrate_superseded_asr_models(&mut current);
    migrate_shared_translation(&mut current);
    current.schema_version = SETTINGS_SCHEMA_VERSION;
    current.legacy_imported = true;
    save_settings_then_commit(&app, &state, current.clone())?;
    Ok(current)
}

#[tauri::command]
pub(crate) fn update_app_settings(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    domain: String,
    value: Value,
) -> Result<AppSettings, String> {
    valid_object(&value)?;
    if domain == "dictation" {
        crate::application::dictation::validate_dictation_settings_value(&value)?;
    }
    if domain == "customization" {
        crate::application::customization::validate_customization_settings_value(&value)?;
    }
    if domain == "translation" {
        crate::application::translation::validate_prefs_value(&value)?;
    }
    let value = if domain == "assistant" {
        crate::application::assistant::normalized_preferences_value(&value)?
    } else {
        value
    };
    if domain == "history" {
        let days = value
            .get("retentionDays")
            .and_then(Value::as_u64)
            .unwrap_or(30);
        if !(1..=3650).contains(&days) {
            return Err("历史保留天数必须在 1～3650 之间".into());
        }
        if value
            .get("excludedApps")
            .is_some_and(|apps| !apps.is_array())
        {
            return Err("历史排除应用必须是数组".into());
        }
        for (field, label) in [
            ("finalDraftObservationEnabled", "最终草稿观察开关"),
            ("correctionLearningEnabled", "纠错学习开关"),
            ("cloudLearningContextEnabled", "云端学习上下文开关"),
            ("smartInputRecordingEnabled", "保存智能处理输入开关"),
            ("saveAudioEnabled", "保存历史录音开关"),
        ] {
            if value
                .get(field)
                .is_some_and(|enabled| !enabled.is_boolean())
            {
                return Err(format!("{label}必须是布尔值"));
            }
        }
        let memory_days = value
            .get("learningMemoryRetentionDays")
            .and_then(Value::as_u64)
            .unwrap_or(180);
        if !(1..=3650).contains(&memory_days) {
            return Err("学习记忆保留天数必须在 1～3650 之间".into());
        }
        if value
            .get("correctionLearningEnabled")
            .and_then(Value::as_bool)
            == Some(true)
            && value
                .get("finalDraftObservationEnabled")
                .and_then(Value::as_bool)
                != Some(true)
        {
            return Err("开启纠错学习前必须先开启发送前修改记录".into());
        }
        if value
            .get("cloudLearningContextEnabled")
            .and_then(Value::as_bool)
            == Some(true)
            && value
                .get("correctionLearningEnabled")
                .and_then(Value::as_bool)
                != Some(true)
        {
            return Err("允许云端参考学习记录前必须先开启个性化纠错".into());
        }
    }
    if domain == "diagnostics"
        && ["verboseLogging", "developerMode"]
            .iter()
            .any(|key| value.get(*key).is_some_and(|enabled| !enabled.is_boolean()))
    {
        return Err("诊断开关必须是布尔值".into());
    }
    if domain == "updater" {
        crate::application::updater::validate_updater_prefs_patch(&value)?;
    }
    if domain == "ui" {
        if let Some(locale) = value.get("locale") {
            let valid = locale
                .as_str()
                .is_some_and(crate::i18n::LocalePreference::is_valid_input);
            if !valid {
                return Err(crate::i18n::tr3(
                    "界面语言设置无效，仅支持 system / zh-Hans / zh-Hant / en",
                    "介面語言設定無效，僅支援 system / zh-Hans / zh-Hant / en",
                    "Invalid UI language setting; expected system, zh-Hans, zh-Hant, or en",
                )
                .into());
            }
        }
    }
    let current = state
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败")?
        .clone();
    let previous_updater_channel = current.updater_prefs.get("channel").cloned();
    let next = settings_with_domain_value(current, &domain, value)?;
    // 开发者模式要先建好追踪目录；建不了就报错，不把打不开的开关存下来。
    if domain == "diagnostics"
        && crate::application::diagnostics::developer_mode_requested(&next.diagnostics_prefs)
    {
        crate::application::dev_trace::initialize(&app)?;
    }
    // 模板目录和听写方案分属两份持久化设置。后端在同一保存路径清理孤立引用，
    // 即使调用方不是当前前端，也不会留下启动后才报错的听写方案。
    let previous_dictation = if domain == "dictation" {
        let mut dictation = state
            .dictation
            .lock()
            .map_err(|_| "Dictation lock failed".to_string())?;
        let previous = dictation.clone();
        prune_dictation_profile_template_references(&mut dictation, &next.dictation_prefs);
        (previous != *dictation).then_some(previous)
    } else {
        None
    };
    if let Err(error) = save_settings_then_commit(&app, &state, next.clone()) {
        if let Some(previous) = previous_dictation {
            if let Ok(mut dictation) = state.dictation.lock() {
                *dictation = previous;
            }
        }
        return Err(error);
    }
    if domain == "diagnostics" {
        crate::application::diagnostics::set_verbose(
            next.diagnostics_prefs
                .get("verboseLogging")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        );
        crate::application::diagnostics::set_developer_mode(
            crate::application::diagnostics::developer_mode_requested(&next.diagnostics_prefs),
        );
    }
    if domain == "history" {
        crate::application::final_draft::cancel_current(&app, "settingsChanged");
        let days = next
            .history_prefs
            .get("retentionDays")
            .and_then(Value::as_u64)
            .unwrap_or(30) as u32;
        crate::application::history::cleanup_expired(&app, days)?;
    }
    if domain == "dictation" {
        crate::application::dictation::apply_cue_output(&app);
        crate::application::dictation::apply_indicator_style(&app);
        crate::application::dictation::apply_mic_keep_alive(&app);
        crate::ime::sync_snippets(&state);
    }
    if domain == "dictation" || domain == "subtitles" {
        crate::application::plugin_management::sync_resident_models(&app, &state)?;
    }
    if domain == "theme" {
        crate::desktop::floating_orb::sync_floating_orb_theme(&app, &next.theme);
        let _ = app.emit("app-theme-changed", next.theme.clone());
    }
    if domain == "ui" {
        let pref = crate::i18n::LocalePreference::from_ui_prefs(&next.ui_prefs);
        let (resolved, system_locale) = crate::i18n::set_preference(pref);
        let _ = app.emit(
            "app-locale-changed",
            serde_json::json!({
                "locale": pref.as_str(),
                "resolved": resolved.as_str(),
                "systemLocale": system_locale.as_str(),
            }),
        );
        if let Some(window) = tauri::Manager::get_webview_window(&app, "main") {
            let _ = window.set_title(crate::i18n::app_brand());
        }
        crate::desktop::tray_menu::refresh_now(&app);
        crate::desktop::native_common::native_overlay_set_look(
            crate::desktop::floating_orb::native_look(&app),
        );
    }
    if domain == "updater" {
        let updater_channel_changed = previous_updater_channel != next.updater_prefs.get("channel").cloned();
        crate::application::updater::notify_prefs_changed(&app, &state, updater_channel_changed);
    }
    Ok(next)
}

fn settings_with_domain_value(
    mut next: AppSettings,
    domain: &str,
    value: Value,
) -> Result<AppSettings, String> {
    match domain {
        "dictation" => {
            next.dictation_prefs = value;
            migrate_ocr_selection(&mut next.dictation_prefs);
        }
        "subtitles" => next.subtitle_prefs = value,
        "comparison" => next.compare_prefs = value,
        "customization" => next.customization_prefs = value,
        "assistant" => next.assistant_prefs = value,
        "translation" => {
            next.translation_prefs = value;
            // 修改全局翻译模型时同步清掉助手翻译输入的 ACP 单独覆盖，保持「模型 › 用途」与助手设置一致。
            if let Some(ts) = next
                .assistant_prefs
                .as_object_mut()
                .and_then(|obj| obj.get_mut("translateSpeech"))
                .and_then(Value::as_object_mut)
            {
                ts.insert("llmProviderId".into(), Value::String("default".into()));
                ts.insert("llmModel".into(), Value::String(String::new()));
            }
        }
        "liveInterpret" => next.live_interpret_prefs = value,
        "transcription" => next.transcription_prefs = value,
        "history" => next.history_prefs = value,
        // 诊断设置是几个互不相关的开关，按字段合并，改一个不会冲掉另一个。
        "diagnostics" => {
            let Value::Object(patch) = value else {
                return Err("诊断设置必须是对象".into());
            };
            if !next.diagnostics_prefs.is_object() {
                next.diagnostics_prefs = serde_json::json!({});
            }
            let prefs = next.diagnostics_prefs.as_object_mut().expect("诊断设置刚确保为对象");
            prefs.extend(patch);
        }
        "updater" => {
            let Value::Object(patch) = value else {
                return Err("更新设置必须是对象".into());
            };
            if !next.updater_prefs.is_object() {
                next.updater_prefs = default_updater_prefs();
            }
            let prefs = next.updater_prefs.as_object_mut().expect("更新设置刚确保为对象");
            prefs.extend(patch);
        }
        "theme" => next.theme = value,
        "ui" => {
            let Value::Object(mut patch) = value else {
                return Err(crate::i18n::tr3(
                    "界面设置必须是对象",
                    "介面設定必須是物件",
                    "UI settings must be an object",
                )
                .into());
            };
            if let Some(raw_locale) = patch.get("locale").and_then(Value::as_str) {
                let normalized = crate::i18n::LocalePreference::parse(Some(raw_locale));
                patch.insert("locale".into(), Value::String(normalized.as_str().into()));
            }
            if !next.ui_prefs.is_object() {
                next.ui_prefs = default_ui_prefs();
            }
            let prefs = next.ui_prefs.as_object_mut().expect("ui_prefs must be object");
            prefs.extend(patch);
        }
        _ => {
            return Err(format!(
                "{}{domain}",
                crate::i18n::tr3("未知配置领域：", "未知設定領域：", "Unknown settings domain: ")
            ))
        }
    }
    next.schema_version = SETTINGS_SCHEMA_VERSION;
    Ok(next)
}

fn prune_dictation_profile_template_references(
    dictation: &mut crate::state::DictationSettings,
    prefs: &Value,
) {
    let valid_templates = prefs
        .get("smartTemplates")
        .and_then(Value::as_array)
        .map(|templates| {
            templates
                .iter()
                .filter_map(|template| template.get("id").and_then(Value::as_str))
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();
    for profile in &mut dictation.profiles {
        if profile
            .smart_template_id
            .as_deref()
            .is_some_and(|id| !valid_templates.contains(id))
        {
            profile.smart_template_id = None;
        }
    }
}

#[tauri::command]
pub(crate) fn update_custom_cue(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    which: String,
    data_url: String,
) -> Result<AppSettings, String> {
    let mut next = state
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败")?
        .clone();
    let stored = store_cue(&app, &which, &data_url)?;
    match which.as_str() {
        "start" => next.custom_cue_start = Some(stored),
        "end" => next.custom_cue_end = Some(stored),
        _ => return Err("未知提示音位置".into()),
    }
    save_settings_then_commit(&app, &state, next.clone())?;
    Ok(next)
}

fn store_cue(app: &AppHandle, which: &str, data_url: &str) -> Result<CustomCueFile, String> {
    if which != "start" && which != "end" {
        return Err("未知提示音位置".into());
    }
    if data_url.len() > 20 * 1024 * 1024 {
        return Err("提示音数据超过 20 MiB".into());
    }
    let (header, encoded) = data_url.split_once(',').ok_or("提示音 Data URL 无效")?;
    let mime = header
        .strip_prefix("data:")
        .and_then(|v| v.strip_suffix(";base64"))
        .filter(|v| v.starts_with("audio/"))
        .ok_or("提示音 MIME 类型无效")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|e| format!("提示音 Base64 无效：{e}"))?;
    let dir = crate::application::data_root::data_subdir(app, "cues")
        .map_err(|e| format!("创建提示音目录失败：{e}"))?;
    let relative = format!("cues/{which}.audio");
    let file = dir.join(format!("{which}.audio"));
    let tmp = dir.join(format!("{which}.audio.tmp"));
    std::fs::write(&tmp, bytes).map_err(|e| format!("写入提示音失败：{e}"))?;
    if file.exists() {
        std::fs::remove_file(&file).map_err(|e| format!("替换提示音失败：{e}"))?;
    }
    std::fs::rename(tmp, file).map_err(|e| format!("提交提示音失败：{e}"))?;
    Ok(CustomCueFile {
        relative_path: relative,
        mime_type: mime.to_string(),
    })
}

fn save_settings_then_commit(
    app: &AppHandle,
    state: &State<'_, RuntimeState>,
    next: AppSettings,
) -> Result<(), String> {
    save_persisted_state_with_app_settings(app, state, Some(&next))?;
    *state.app_settings.lock().map_err(|_| "应用配置锁失败")? = next;
    crate::application::contract::next_revision(&state.snapshot_revision);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn dictation_update_migrates_submitted_system_ocr_before_persistence() {
        let current = AppSettings::default();
        let next = settings_with_domain_value(
            current,
            "dictation",
            serde_json::json!({
                "activeAppContextOcrModel": "system-ocr",
                "activeAppContextOcrEngine": "system",
                "smartProcessingEnabled": false
            }),
        )
        .unwrap();
        let saved = serde_json::to_value(&next).unwrap();
        assert_eq!(saved["schemaVersion"], SETTINGS_SCHEMA_VERSION);
        assert_eq!(
            saved["dictationPrefs"]["activeAppContextOcrModel"],
            crate::providers::PPOCR_MODEL_ID
        );
        assert_eq!(saved["dictationPrefs"]["activeAppContextOcrEngine"], "ppocr");
        assert_eq!(saved["dictationPrefs"]["smartProcessingEnabled"], false);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dictation_update_preserves_submitted_vision_selection() {
        let prefs = serde_json::json!({
            "activeAppContextOcrModel": "system-ocr",
            "activeAppContextOcrEngine": "system"
        });
        let next = settings_with_domain_value(AppSettings::default(), "dictation", prefs.clone())
            .unwrap();
        assert_eq!(next.dictation_prefs, prefs);
    }

    #[test]
    fn unrelated_domain_update_leaves_dictation_preferences_untouched() {
        let mut current = AppSettings::default();
        current.dictation_prefs = serde_json::json!({"activeAppContextOcrModel":"system-ocr"});
        let expected = current.dictation_prefs.clone();
        let next = settings_with_domain_value(
            current,
            "comparison",
            serde_json::json!({"enabled":true}),
        )
        .unwrap();
        assert_eq!(next.dictation_prefs, expected);
        assert_eq!(next.compare_prefs["enabled"], true);
    }

    #[test]
    fn loaded_settings_replace_superseded_asr_models() {
        let mut settings = AppSettings::default();
        settings.dictation_prefs = serde_json::json!({"asrModel":"qwen3-asr-flash"});
        settings.subtitle_prefs = serde_json::json!({"asrModel":"fun-asr-realtime"});
        settings.compare_prefs =
            serde_json::json!({"cellModels":["qwen3-asr-flash-realtime", "fun-asr", ""]});
        migrate_loaded_settings(&mut settings);
        assert_eq!(settings.dictation_prefs["asrModel"], "qwen3-asr-flash-2026-02-10");
        assert_eq!(settings.subtitle_prefs["asrModel"], "fun-asr-realtime-2026-02-28");
        assert_eq!(
            settings.compare_prefs["cellModels"],
            serde_json::json!(["qwen3-asr-flash-realtime-2026-02-10", "fun-asr", ""])
        );
    }

    #[test]
    fn ocr_selection_migration_preserves_remote_and_platform_default() {
        let mut empty = serde_json::json!({});
        migrate_ocr_selection(&mut empty);
        assert_eq!(empty, serde_json::json!({}));
        for old in ["system-ocr", "system", "builtin-windows-ocr", ""] {
            let mut prefs = serde_json::json!({"activeAppContextOcrModel": old, "activeAppContextOcrEngine": "system"});
            migrate_ocr_selection(&mut prefs);
            if cfg!(windows) {
                assert_eq!(
                    prefs["activeAppContextOcrModel"],
                    crate::providers::PPOCR_MODEL_ID
                );
                assert_eq!(prefs["activeAppContextOcrEngine"], "ppocr");
            } else if old == "system-ocr" {
                assert_eq!(prefs["activeAppContextOcrModel"], "system-ocr");
            } else if old.is_empty() {
                assert_eq!(
                    prefs["activeAppContextOcrModel"],
                    crate::providers::PPOCR_MODEL_ID
                );
            }
            let once = prefs.clone();
            migrate_ocr_selection(&mut prefs);
            assert_eq!(prefs, once);
        }
        for model in [crate::providers::PPOCR_MODEL_ID, "remote-ocr-model"] {
            let mut prefs = serde_json::json!({"activeAppContextOcrModel": model});
            migrate_ocr_selection(&mut prefs);
            assert_eq!(prefs["activeAppContextOcrModel"], model);
        }
        let mut legacy = serde_json::json!({"activeAppContextOcrEngine":"ppocr"});
        migrate_ocr_selection(&mut legacy);
        assert_eq!(
            legacy["activeAppContextOcrModel"],
            crate::providers::PPOCR_MODEL_ID
        );
    }

    #[test]
    fn old_json_gets_safe_defaults() {
        let v: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(v.schema_version, SETTINGS_SCHEMA_VERSION);
        assert!(v.dictation_prefs.is_object());
        assert_eq!(v.history_prefs["retentionDays"], 30);
        assert_eq!(v.theme["tone"], "system");
        assert_eq!(v.theme["accent"], "#2563EB");
        assert_eq!(v.theme["backgroundMode"], "custom");
        assert_eq!(v.theme["background"], "#F8F9FB");
        assert!(v.assistant_prefs.get("translationModel").is_none());
        assert!(v.translation_prefs.is_object());
        assert_eq!(AppSettings::default().translation_prefs["engine"], "llm");
        assert_eq!(
            v.assistant_prefs["editSelection"]["llmProviderId"],
            "default"
        );
        assert_eq!(v.assistant_prefs["ask"]["activeTemplateId"], "ask-direct");
        assert!(v.setup_results.is_object());
        assert_eq!(v.history_prefs["finalDraftObservationEnabled"], false);
        assert_eq!(v.history_prefs["correctionLearningEnabled"], false);
        assert_eq!(v.history_prefs["cloudLearningContextEnabled"], false);
        assert_eq!(v.history_prefs["learningMemoryRetentionDays"], 180);
        assert_eq!(v.diagnostics_prefs["verboseLogging"], false);
    }
    #[test]
    fn diagnostics_update_merges_fields() {
        let mut settings = AppSettings::default();
        settings.diagnostics_prefs = serde_json::json!({"verboseLogging":true});
        let next = settings_with_domain_value(
            settings,
            "diagnostics",
            serde_json::json!({"developerMode":true}),
        )
        .unwrap();
        assert_eq!(
            next.diagnostics_prefs,
            serde_json::json!({"verboseLogging":true,"developerMode":true})
        );

        let with_transcription = settings_with_domain_value(
            next,
            "transcription",
            serde_json::json!({"aiOptimizeProviderId":"deepseek","aiOptimizeModel":"deepseek-flash"}),
        )
        .unwrap();
        assert_eq!(with_transcription.transcription_prefs["aiOptimizeProviderId"], "deepseek");
        assert_eq!(with_transcription.transcription_prefs["aiOptimizeModel"], "deepseek-flash");

        let with_updater = settings_with_domain_value(
            with_transcription,
            "updater",
            serde_json::json!({"channel":"beta"}),
        )
        .unwrap();
        assert_eq!(with_updater.updater_prefs["autoCheck"], true);
        assert_eq!(with_updater.updater_prefs["channel"], "beta");

        let with_ui = settings_with_domain_value(
            with_updater,
            "ui",
            serde_json::json!({"locale":"en"}),
        )
        .unwrap();
        assert_eq!(with_ui.ui_prefs["locale"], "en");
    }
    #[test]
    fn translation_models_merge_into_shared_prefs() {
        let migrate = |subtitles: Value, assistant: Value| {
            let mut settings = AppSettings {
                subtitle_prefs: subtitles,
                assistant_prefs: assistant,
                translation_prefs: empty_object(),
                ..AppSettings::default()
            };
            migrate_loaded_settings(&mut settings);
            settings
        };
        let llm = serde_json::json!({"translateSpeech": {"llmProviderId": "llm-groq", "llmModel": "qwen"}});

        // 字幕原来只能用专用翻译模型，开着字幕翻译时以它为准。
        let settings = migrate(
            serde_json::json!({"translationModel": "qwen-mt-flash"}),
            serde_json::json!({"translationEngine": "llm", "translateSpeech": llm["translateSpeech"]}),
        );
        assert_eq!(settings.translation_prefs["engine"], "dedicated");
        assert_eq!(settings.translation_prefs["model"], "qwen-mt-flash");
        assert_eq!(settings.subtitle_prefs["translationEnabled"], true);
        assert!(settings.subtitle_prefs.get("translationModel").is_none());
        assert!(settings.assistant_prefs.get("translationEngine").is_none());

        // 字幕没开翻译时沿用助手的大模型选择。
        let settings = migrate(serde_json::json!({"translationModel": "none"}), llm);
        assert_eq!(settings.translation_prefs["engine"], "llm");
        assert_eq!(settings.translation_prefs["llmProviderId"], "llm-groq");
        assert_eq!(settings.subtitle_prefs["translationEnabled"], false);

        // 已迁移过的不再改动。
        let mut settings = settings;
        settings.translation_prefs["engine"] = serde_json::json!("dedicated");
        migrate_loaded_settings(&mut settings);
        assert_eq!(settings.translation_prefs["engine"], "dedicated");
    }

    #[test]
    fn legacy_debug_log_migrates_once_to_diagnostics() {
        let mut settings = AppSettings::default();
        settings.schema_version = 4;
        settings.dictation_prefs = serde_json::json!({"debugLog":true});
        settings.diagnostics_prefs = serde_json::json!({});
        migrate_loaded_settings(&mut settings);
        assert_eq!(settings.schema_version, SETTINGS_SCHEMA_VERSION);
        assert_eq!(settings.diagnostics_prefs["verboseLogging"], true);
        assert_eq!(
            settings.history_prefs["finalDraftObservationEnabled"],
            false
        );
        assert_eq!(settings.history_prefs["correctionLearningEnabled"], false);
    }

    #[test]
    fn legacy_final_draft_learning_splits_into_observation_and_learning() {
        let mut settings = AppSettings::default();
        settings.schema_version = 5;
        settings.history_prefs = serde_json::json!({
            "enabled": true,
            "retentionDays": 30,
            "excludedApps": [],
            "finalDraftLearningEnabled": true
        });
        migrate_loaded_settings(&mut settings);
        assert_eq!(settings.history_prefs["finalDraftObservationEnabled"], true);
        assert_eq!(settings.history_prefs["correctionLearningEnabled"], true);
        assert!(settings
            .history_prefs
            .get("finalDraftLearningEnabled")
            .is_none());
    }
    #[test]
    fn superseded_default_themes_migrate_without_overwriting_custom_colors() {
        for theme in superseded_default_themes() {
            let mut defaults = AppSettings::default();
            defaults.schema_version = 8;
            defaults.theme = theme;
            migrate_loaded_settings(&mut defaults);
            assert_eq!(defaults.theme, legacy_dark_default_theme());
        }

        let mut prev_dark = AppSettings::default();
        prev_dark.schema_version = 9;
        prev_dark.theme = legacy_dark_default_theme();
        migrate_loaded_settings(&mut prev_dark);
        assert_eq!(prev_dark.theme, legacy_dark_default_theme());

        let mut customized = AppSettings::default();
        customized.schema_version = 6;
        customized.theme = serde_json::json!({
            "tone":"dark",
            "accent":"#E36B2C",
            "backgroundMode":"custom",
            "background":"#221A18"
        });
        let expected = customized.theme.clone();
        migrate_loaded_settings(&mut customized);
        assert_eq!(customized.theme, expected);
    }
    #[test]
    fn rejects_non_object_domain() {
        assert!(valid_object(&serde_json::json!([])).is_err());
    }
    #[test]
    fn deleting_a_template_downgrades_profile_override_to_inherit() {
        let mut dictation = crate::state::DictationSettings::default();
        dictation.profiles.push(crate::state::DictationProfile {
            id: "shortcut".into(),
            name: "方案".into(),
            enabled: false,
            smart_template_id: Some("deleted".into()),
            ..Default::default()
        });
        prune_dictation_profile_template_references(
            &mut dictation,
            &serde_json::json!({"smartTemplates":[{"id":"remaining"}]}),
        );
        assert!(dictation.profiles[0].smart_template_id.is_none());
    }

    #[test]
    fn schema_v11_migrates_legacy_mic_keep_alive_defaults_and_zero_to_ten_minutes() {
        for legacy in [
            serde_json::json!({"asrModel": "m"}),
            serde_json::json!({"keepAliveMs": 0}),
            serde_json::json!({"keepAliveMs": 60_000}),
        ] {
            let mut settings = AppSettings::default();
            settings.schema_version = 10;
            settings.dictation_prefs = legacy;
            migrate_loaded_settings(&mut settings);
            assert_eq!(settings.dictation_prefs["keepAliveMs"], 600_000);
        }

        // 其余自定义时长与常开模式不被改写；已是 v11 的显式关闭（0）也不被反复改回。
        let mut custom = AppSettings::default();
        custom.schema_version = 10;
        custom.dictation_prefs = serde_json::json!({"keepAliveMs": 180_000});
        migrate_loaded_settings(&mut custom);
        assert_eq!(custom.dictation_prefs["keepAliveMs"], 180_000);

        let mut already_v11 = AppSettings::default();
        already_v11.schema_version = 11;
        already_v11.dictation_prefs = serde_json::json!({"keepAliveMs": 0});
        migrate_loaded_settings(&mut already_v11);
        assert_eq!(already_v11.dictation_prefs["keepAliveMs"], 0);
    }
}
