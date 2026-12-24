use crate::application::{Preferences, Recognition};
use serde_json::{Map, Value};
use std::path::PathBuf;

const MARKER: &str = "formal_preferences_import_v18";
const PRIVACY_POLISH_V18_IMPORTED: &str = "formal_preferences_import_privacy_polish_v18";
const PROFILES_RULES_V17_IMPORTED: &str = "formal_preferences_import_profiles_rules_v17";
const CONTEXT_BLOCKED_V16_IMPORTED: &str = "formal_preferences_import_context_blocked_v16";
const INJECT_METHOD_V15_IMPORTED: &str = "formal_preferences_import_inject_method_v15";
const TRIGGERS_V14_IMPORTED: &str = "formal_preferences_import_triggers_v14";
const HISTORY_PREFS_IMPORTED: &str = "formal_preferences_import_history_prefs_v13";
const DEFAULT_LLM_IMPORTED: &str = "formal_preferences_import_v11";
const INDICATOR_IMPORTED: &str = "formal_preferences_import_v10";
const ROUTES_IMPORTED: &str = "formal_preferences_import_v9";
const BASE_IMPORTED: &str = "formal_preferences_import_v8";
const PREVIOUS_MARKER: &str = "formal_preferences_import_v7";

pub(crate) fn import_once(
    current: Option<&Preferences>,
    fresh: &Preferences,
) -> Result<Option<Preferences>, String> {
    if nsh_core::storage::Storage::get_item(MARKER).is_some() {
        return Ok(None);
    }
    let import_inject_method_v15 =
        nsh_core::storage::Storage::get_item(INJECT_METHOD_V15_IMPORTED).is_none();
    let import_context_blocked_v16 =
        nsh_core::storage::Storage::get_item(CONTEXT_BLOCKED_V16_IMPORTED).is_none();
    let import_v17 =
        nsh_core::storage::Storage::get_item(PROFILES_RULES_V17_IMPORTED).is_none();
    let import_v18 =
        nsh_core::storage::Storage::get_item(PRIVACY_POLISH_V18_IMPORTED).is_none();
    let Some(state) = read_formal_state()? else {
        // 从未安装正式版的早期测试版 Windows 老用户：若本地配置曾落盘为 paste=false，一次性恢复默认粘贴模式。
        if import_inject_method_v15
            && cfg!(windows)
            && let Some(existing) = current
            && !existing.paste
        {
            let mut repaired = existing.clone();
            repaired.paste = true;
            return Ok(Some(repaired));
        }
        mark_all_markers("no-formal-state")?;
        return Ok(None);
    };
    let current = current.cloned().unwrap_or_else(|| fresh.clone());
    let current_value =
        serde_json::to_value(&current).map_err(|e| format!("当前偏好编码失败：{e}"))?;
    let fresh_value = serde_json::to_value(fresh).map_err(|e| format!("默认偏好编码失败：{e}"))?;
    let mut target = current_value.clone();
    let import_triggers_v14 =
        nsh_core::storage::Storage::get_item(TRIGGERS_V14_IMPORTED).is_none();
    let import_history_prefs =
        nsh_core::storage::Storage::get_item(HISTORY_PREFS_IMPORTED).is_none();
    let import_llm = nsh_core::storage::Storage::get_item(DEFAULT_LLM_IMPORTED).is_none();
    if import_llm && nsh_core::storage::Storage::get_item(INDICATOR_IMPORTED).is_none() {
        if nsh_core::storage::Storage::get_item(ROUTES_IMPORTED).is_none() {
            if nsh_core::storage::Storage::get_item(BASE_IMPORTED).is_none() {
                apply_mapping(&mut target, &current_value, &fresh_value, &state);
                repair_v7_cloud_asr(&mut target, &fresh_value, &state);
            }
            copy_transcription_model(&mut target, &current_value, &fresh_value, &state);
        }
        copy_indicator(&mut target, &current_value, &fresh_value, &state);
    }
    if import_history_prefs {
        copy_history_prefs(&mut target, &current_value, &fresh_value, &state);
    }
    if import_inject_method_v15 {
        copy_v15_overlay_fields(&mut target, &current_value, &fresh_value, &state);
    }
    if import_v17 {
        copy_v17_backfill(&mut target, &current_value, &fresh_value, &state);
    }
    if import_v18 {
        copy_v18_privacy_polish_and_assistant(&mut target, &current_value, &fresh_value, &state);
    }
    let mut imported: Preferences =
        serde_json::from_value(target).map_err(|e| format!("正式版偏好迁移失败：{e}"))?;
    if import_llm {
        copy_default_llm(&mut imported, &state);
    }
    if import_triggers_v14 {
        repair_v14_shortcuts_and_triggers(&mut imported, &current, fresh, &state);
    }
    if import_inject_method_v15 {
        repair_v15_inject_method(&mut imported, &state);
    }
    if import_context_blocked_v16
        && current.context_blocked_apps == fresh.context_blocked_apps
        && let Some(apps) = state
            .pointer("/app_settings/dictationPrefs/activeAppContextBlockedApps")
            .and_then(Value::as_array)
    {
        imported.extend_context_blocks(apps.iter().filter_map(Value::as_str));
    }
    if import_v17 {
        repair_v17_profiles_and_rules(&mut imported, &current, &state);
    }
    if imported == current {
        mark_all_markers("no-compatible-settings")?;
        return Ok(None);
    }
    Ok(Some(imported))
}

fn mark_all_markers(marker_value: &str) -> Result<(), String> {
    for (key, val) in [
        (BASE_IMPORTED, "v8"),
        (ROUTES_IMPORTED, "v9"),
        (INDICATOR_IMPORTED, "v10"),
        (DEFAULT_LLM_IMPORTED, "v11"),
        (HISTORY_PREFS_IMPORTED, "v13"),
        (TRIGGERS_V14_IMPORTED, "v14"),
        (INJECT_METHOD_V15_IMPORTED, "v15"),
        (CONTEXT_BLOCKED_V16_IMPORTED, "v16"),
        (PROFILES_RULES_V17_IMPORTED, "v17"),
        (PRIVACY_POLISH_V18_IMPORTED, "v18"),
    ] {
        let _ = nsh_core::storage::Storage::set_item(key, val);
    }
    nsh_core::storage::Storage::set_item(MARKER, marker_value)
        .map_err(|e| format!("迁移标记写入失败：{e}"))
}

pub(crate) fn mark_imported() -> Result<(), String> {
    mark_all_markers("v18")
}

/// 独立于 v8..v11 的 v15 增量迁移：补迁悬浮球位置、会议录制条位置、字幕鼠标穿透与字幕偏移换算。
fn copy_v15_overlay_fields(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if let Some(pos) = state.pointer("/floating_orb/position")
        && let (Some(x), Some(y)) = (
            pos.get("x").and_then(Value::as_i64),
            pos.get("y").and_then(Value::as_i64),
        )
    {
        set_if_default(
            target,
            current,
            fresh,
            &["orb", "position"],
            serde_json::json!([x, y]),
        );
    }
    if let Some(pos) = state.get("meeting_bar_position")
        && let (Some(x), Some(y)) = (
            pos.get("x").and_then(Value::as_i64),
            pos.get("y").and_then(Value::as_i64),
        )
    {
        set_if_default(
            target,
            current,
            fresh,
            &["recorder_position"],
            serde_json::json!([x, y]),
        );
    }
    if let Some(subtitle) = state.pointer("/app_settings/subtitlePrefs") {
        if let Some(ct) = subtitle.get("clickThrough").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["style", "click_through"],
                Value::Bool(ct),
            );
        }
        if let Some(pct) = subtitle.get("offsetYPercent").and_then(Value::as_f64) {
            let units = (pct * 2.0).round().clamp(-34.0, 40.0) as i64;
            set_if_default(target, current, fresh, &["style", "offset"], Value::from(units));
        }
    }
}

fn repair_v15_inject_method(imported: &mut Preferences, state: &Value) {
    if !cfg!(windows) {
        return;
    }
    // 早期测试版未同步正式版默认粘贴方式，导致大量用户存储落盘为 paste=false（逐字输入），
    // 遇到换行或控制字符即强制回退剪贴板。若正式版未显式配置为 type，则一次性恢复为粘贴模式。
    let formal_is_type = state
        .pointer("/dictation/inject_method")
        .and_then(Value::as_str)
        .is_some_and(|m| m.eq_ignore_ascii_case("type"));
    if !formal_is_type && !imported.paste {
        imported.paste = true;
    }
}

fn copy_history_prefs(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(history) = state.pointer("/app_settings/historyPrefs") else {
        return;
    };
    copy_bool(
        target,
        current,
        fresh,
        &["history_prefs", "save_audio"],
        history,
        &["saveAudioEnabled"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["history_prefs", "save_smart_input"],
        history,
        &["smartInputRecordingEnabled"],
    );
    copy_u32(
        target,
        current,
        fresh,
        &["history_prefs", "retention_days"],
        history,
        &["retentionDays"],
    );
    let legacy_learning = history
        .get("finalDraftLearningEnabled")
        .and_then(Value::as_bool);
    if history.get("finalDraftObservationEnabled").is_some() {
        copy_bool(
            target,
            current,
            fresh,
            &["history_prefs", "observe_edits"],
            history,
            &["finalDraftObservationEnabled"],
        );
    } else if let Some(enabled) = legacy_learning {
        set_if_default(
            target,
            current,
            fresh,
            &["history_prefs", "observe_edits"],
            Value::Bool(enabled),
        );
    }
    if history.get("correctionLearningEnabled").is_some() {
        copy_bool(
            target,
            current,
            fresh,
            &["history_prefs", "correction_learning"],
            history,
            &["correctionLearningEnabled"],
        );
    } else if let Some(enabled) = legacy_learning {
        set_if_default(
            target,
            current,
            fresh,
            &["history_prefs", "correction_learning"],
            Value::Bool(enabled),
        );
    }
    copy_bool(
        target,
        current,
        fresh,
        &["history_prefs", "cloud_learning"],
        history,
        &["cloudLearningContextEnabled"],
    );
    copy_u32(
        target,
        current,
        fresh,
        &["history_prefs", "learning_retention_days"],
        history,
        &["learningMemoryRetentionDays"],
    );
    if let Some(excluded) = history.get("excludedApps").and_then(Value::as_array) {
        let apps: Vec<Value> = excluded
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_owned()))
            .collect();
        set_if_default(
            target,
            current,
            fresh,
            &["history_prefs", "excluded_apps"],
            Value::Array(apps),
        );
    }
}

fn copy_indicator(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(dict) = state.pointer("/app_settings/dictationPrefs") else {
        return;
    };
    if let Some(position @ ("bottom" | "cursor")) = dict["indicatorPosition"].as_str() {
        set_if_default(
            target,
            current,
            fresh,
            &["indicator_cursor"],
            Value::Bool(position == "cursor"),
        );
    }
    if let Some(visible) = dict["indicatorShowWaveform"].as_bool() {
        set_if_default(
            target,
            current,
            fresh,
            &["indicator_hide_waveform"],
            Value::Bool(!visible),
        );
    }
}

fn repair_v7_cloud_asr(target: &mut Value, fresh: &Value, state: &Value) {
    if nsh_core::storage::Storage::get_item(PREVIOUS_MARKER).is_none() {
        return;
    }
    let Some(model) = value_at(state, &["app_settings", "subtitlePrefs", "asrModel"])
        .and_then(Value::as_str)
        .filter(|model| is_supported_online_speech_model(model, Recognition::Captions))
    else {
        return;
    };
    let already_online = value_at(target, &["online_asr", "Captions"])
        .and_then(Value::as_str)
        .is_some_and(|value| value == model);
    if already_online
        || value_at(target, &["recognition", "Captions"]).and_then(Value::as_str) != Some("FunAsr")
    {
        return;
    }
    if let Some(default) = value_at(fresh, &["recognition", "Captions"]).cloned() {
        set_value(target, &["recognition", "Captions"], default);
    }
    set_value(
        target,
        &["online_asr", "Captions"],
        Value::String(model.to_owned()),
    );
}

fn read_formal_state() -> Result<Option<Value>, String> {
    let Some(default) = formal_default_dir() else {
        return Ok(None);
    };
    let root = match std::fs::symlink_metadata(default.join("data-root.json")) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => return Ok(None),
        Ok(_) => {
            let pointer = default.join("data-root.json");
            let Ok(bytes) = std::fs::read(pointer) else {
                return Ok(None);
            };
            let pointer: Value = serde_json::from_slice(&bytes)
                .map_err(|e| format!("正式版数据目录指针无效：{e}"))?;
            let Some(root) = pointer.get("root").and_then(Value::as_str) else {
                return Ok(None);
            };
            PathBuf::from(root.trim())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => default,
        Err(_) => return Ok(None),
    };
    if !root.is_absolute() || !root.is_dir() {
        return Ok(None);
    }
    let root = std::fs::canonicalize(root).map_err(|_| "正式版数据目录无法规范化".to_owned())?;
    if root
        .components()
        .any(|component| component.as_os_str().to_string_lossy() == crate::ID)
    {
        return Ok(None);
    }
    let state_path = root.join("say-it-state.json");
    let meta = match std::fs::symlink_metadata(&state_path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取正式版状态文件失败：{error}")),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(None);
    }
    let Ok(bytes) = std::fs::read(&state_path) else {
        return Ok(None);
    };
    let mut state: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("正式版状态文件无效：{e}"))?;
    if state
        .get("app_settings")
        .and_then(Value::as_object)
        .is_none()
    {
        return Ok(None);
    }
    if let Some(object) = state.as_object_mut() {
        let models = root.join("models").to_string_lossy().into_owned();
        object.insert("_formal_models_dir".into(), Value::String(models));
    }
    Ok(Some(state))
}

fn formal_default_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        return std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|dir| dir.join("com.henjicc.sayit"));
    }
    #[cfg(target_os = "macos")]
    {
        return std::env::var_os("HOME").map(PathBuf::from).map(|dir| {
            dir.join("Library")
                .join("Application Support")
                .join("com.henjicc.sayit")
        });
    }
    #[allow(unreachable_code)]
    None
}

fn formal_app(state: &Value) -> Option<&Value> {
    state.get("app_settings")
}

fn value<'a>(object: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(object, |v, key| v.get(*key))
}

fn value_at<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(root, |v, key| v.get(*key))
}

fn set_if_default(target: &mut Value, current: &Value, fresh: &Value, path: &[&str], value: Value) {
    if value_at(current, path) == value_at(fresh, path) {
        set_value(target, path, value);
    }
}

fn set_value(root: &mut Value, path: &[&str], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut cursor = root;
    for key in parents {
        let Some(object) = cursor.as_object_mut() else {
            return;
        };
        cursor = object
            .entry((*key).to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if let Some(object) = cursor.as_object_mut() {
        object.insert((*last).to_owned(), value);
    }
}

fn apply_mapping(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(app) = formal_app(state) else {
        return;
    };
    let dict = value(app, &["dictationPrefs"]).unwrap_or(&Value::Null);
    let subtitle = value(app, &["subtitlePrefs"]).unwrap_or(&Value::Null);
    let history = value(app, &["historyPrefs"]).unwrap_or(&Value::Null);
    let theme = value(app, &["theme"]).unwrap_or(&Value::Null);
    let ui = value(app, &["uiPrefs"]).unwrap_or(&Value::Null);
    let customization = value(app, &["customizationPrefs"]).unwrap_or(&Value::Null);

    if let Some(mode) = value(app, &["executionModePrefs", "mode"])
        .and_then(Value::as_str)
        .and_then(native_execution_mode)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["execution"],
            Value::String(mode.into()),
        );
    }
    copy_speech_model(
        target,
        current,
        fresh,
        "Dictation",
        Recognition::Dictation,
        dict.get("asrModel"),
    );
    copy_speech_model(
        target,
        current,
        fresh,
        "Captions",
        Recognition::Captions,
        subtitle.get("asrModel"),
    );
    copy_speech_model(
        target,
        current,
        fresh,
        "Recording",
        Recognition::Recording,
        value(app, &["transcriptionPrefs", "asrModel"]),
    );
    copy_string(target, current, fresh, &["mic"], dict, &["micDeviceId"]);
    copy_string(
        target,
        current,
        fresh,
        &["models"],
        state,
        &["_formal_models_dir"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["mute_system_audio"],
        dict,
        &["muteSystemAudio"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["polish"],
        dict,
        &["smartProcessingEnabled"],
    );
    copy_local_polish(target, current, fresh, dict);
    copy_input_preferences(target, current, fresh, state, dict);
    copy_u32(
        target,
        current,
        fresh,
        &["polish_min_chars"],
        dict,
        &["smartProcessingMinChars"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["auto_intent"],
        dict,
        &["smartAutoIntent"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["rules"],
        dict,
        &["localRulesEnabled"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["snippets_enabled"],
        dict,
        &["snippetsEnabled"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["snippets_homophone_match"],
        dict,
        &["snippetsHomophoneMatch"],
    );
    copy_string(
        target,
        current,
        fresh,
        &["context"],
        customization,
        &["contextTemplate"],
    );
    copy_bool(target, current, fresh, &["history"], history, &["enabled"]);
    copy_bool(
        target,
        current,
        fresh,
        &["save_history"],
        history,
        &["enabled"],
    );
    copy_history_prefs(target, current, fresh, state);
    copy_string(target, current, fresh, &["ui_locale"], ui, &["locale"]);
    copy_bool(
        target,
        current,
        fresh,
        &["silent_start"],
        state,
        &["startup", "silent_start"],
    );
    let updater_src = value_at(state, &["app_settings", "updaterPrefs"])
        .or_else(|| value_at(state, &["updater"]))
        .unwrap_or(&Value::Null);
    copy_string(
        target,
        current,
        fresh,
        &["updater", "channel"],
        updater_src,
        &["channel"],
    );
    copy_bool(
        target,
        current,
        fresh,
        &["updater", "auto_check"],
        updater_src,
        &["autoCheck"],
    );
    if let Some(dev_mode) = value_at(state, &["app_settings", "diagnosticsPrefs", "developerMode"])
        .and_then(Value::as_bool)
    {
        set_if_default(target, current, fresh, &["developer_mode"], Value::Bool(dev_mode));
    }
    if let Some(dismissed) = value_at(dict, &["activeAppContextOnlineNoticeDismissed"])
        .and_then(Value::as_bool)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["context_online_notice_dismissed"],
            Value::Bool(dismissed),
        );
    }
    if let Some(dismissed) = value_at(
        state,
        &[
            "app_settings",
            "assistantPrefs",
            "screenVisionOnlineNoticeDismissed",
        ],
    )
    .or_else(|| value_at(state, &["assistant", "screenVisionOnlineNoticeDismissed"]))
    .and_then(Value::as_bool)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["assistant", "screen_vision_notice_dismissed"],
            Value::Bool(dismissed),
        );
    }
    if let Some(redaction) =
        value_at(dict, &["activeAppContextRedactionEnabled"]).and_then(Value::as_bool)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["allow_unredacted"],
            Value::Bool(!redaction),
        );
    }
    copy_intent_scene_and_ocr(target, current, fresh, dict);
    copy_ime(target, current, fresh, state);
    copy_theme(target, current, fresh, theme);
    copy_orb(target, current, fresh, state);
    copy_mouse_gesture(target, current, fresh, state);
    copy_silence(target, current, fresh, dict);
    copy_cues(target, current, fresh, dict);
    copy_caption_settings(target, current, fresh, subtitle);
    copy_hotwords(target, current, fresh, customization);
    copy_rules(target, current, fresh, dict);
    copy_snippets(target, current, fresh, dict);
    copy_profiles(target, current, fresh, state);
    copy_shortcuts(target, current, fresh, state);
    copy_local_model_modes(target, current, fresh, state);
    copy_assistant_preferences(target, current, fresh, app);
    copy_v18_privacy_polish_and_assistant(target, current, fresh, state);
}

fn polish_level_index(raw: &str) -> Option<usize> {
    match raw.trim() {
        "medium" => Some(0),
        "light" => Some(1),
        "high" => Some(2),
        _ => None,
    }
}

fn copy_v18_privacy_polish_and_assistant(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    state: &Value,
) {
    if let Some(dict) = state.pointer("/app_settings/dictationPrefs") {
        // 正式版显式关闭读取软件上下文时，同步关闭测试版默认开启的 read_context，避免隐私设置被静默回开。
        if dict.get("activeAppContextEnabled").and_then(Value::as_bool) == Some(false) {
            set_if_default(
                target,
                current,
                fresh,
                &["read_context"],
                Value::String("Off".into()),
            );
        }
        if let Some(levels) = dict.get("smartPolishLevels").and_then(Value::as_object) {
            let pick_level = |keys: &[&str]| {
                keys.iter()
                    .find_map(|k| levels.get(*k).and_then(Value::as_str).and_then(polish_level_index))
            };
            if let Some(gen_idx) = pick_level(&["通用", "写作", "浏览器", "general"]) {
                set_if_default(target, current, fresh, &["level"], Value::from(gen_idx));
            }
            let dev_idx = pick_level(&["代码编辑器", "终端", "AI 对话", "dev"]);
            let chat_idx = pick_level(&["聊天", "chat"]);
            if dev_idx.is_some() || chat_idx.is_some() {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["app_levels"],
                    serde_json::json!([dev_idx.unwrap_or(0), chat_idx.unwrap_or(1)]),
                );
            }
        }
        if let Some(raw_templates) = dict.get("smartTemplates").and_then(Value::as_array) {
            let mut items: Vec<Value> = raw_templates
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(Value::as_str)?.trim();
                    let prompt = item.get("prompt").and_then(Value::as_str)?;
                    if id.is_empty() || prompt.trim().is_empty() {
                        return None;
                    }
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    Some(serde_json::json!({
                        "id": id,
                        "name": name,
                        "prompt": prompt,
                    }))
                })
                .collect();
            items.truncate(crate::polish::LIMIT);
            if !items.is_empty() {
                let active_id = dict
                    .get("smartTemplateId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let active = items
                    .iter()
                    .position(|it| it.get("id").and_then(Value::as_str) == Some(active_id))
                    .unwrap_or(0);
                let mut trash: Vec<Value> = dict
                    .get("smartTemplateTrash")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|entry| {
                                let tpl = entry.get("template")?;
                                let id = tpl.get("id").and_then(Value::as_str)?.trim();
                                let prompt = tpl.get("prompt").and_then(Value::as_str)?;
                                if id.is_empty() || prompt.trim().is_empty() {
                                    return None;
                                }
                                let name = tpl
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim();
                                let time = entry
                                    .get("deletedAt")
                                    .or_else(|| entry.get("time"))
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0);
                                Some(serde_json::json!({
                                    "template": {
                                        "id": id,
                                        "name": name,
                                        "prompt": prompt,
                                    },
                                    "time": time,
                                }))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                trash.truncate(crate::polish::LIMIT);
                let catalog_version = dict
                    .get("smartTemplateCatalogVersion")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["polish_templates"],
                    serde_json::json!({
                        "active": active,
                        "items": items,
                        "trash": trash,
                        "catalog_version": catalog_version,
                    }),
                );
            }
        } else if let Some(active_id) = dict
            .get("smartTemplateId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(items) = fresh
                .pointer("/polish_templates/items")
                .and_then(Value::as_array)
            && let Some(idx) = items
                .iter()
                .position(|it| it.get("id").and_then(Value::as_str) == Some(active_id))
        {
            set_if_default(
                target,
                current,
                fresh,
                &["polish_templates", "active"],
                Value::from(idx),
            );
        }
    }
    if let Some(source) = value_at(state, &["app_settings", "assistantPrefs"])
        .or_else(|| value_at(state, &["assistant"]))
    {
        if let Some(vision) = source.get("screenVisionEnabled").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant", "screen_vision_enabled"],
                Value::Bool(vision),
            );
        }
        if let Some(speak) = source.get("autoSpeakAnswer").and_then(Value::as_bool) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant", "auto_speak_enabled"],
                Value::Bool(speak),
            );
        }
        if let Some(mode) = source.get("acpPermissionMode").and_then(Value::as_str) {
            let normalized = match mode.trim() {
                "noTools" => Some("noTools"),
                "conservative" => Some("conservative"),
                "auto" => Some("auto"),
                "bypass" => Some("bypass"),
                _ => None,
            };
            if let Some(m) = normalized {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["assistant", "acp_permission_mode"],
                    Value::String(m.into()),
                );
            }
        }
        if let Some(dir) = source.get("acpWorkspaceDir").and_then(Value::as_str) {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                set_if_default(
                    target,
                    current,
                    fresh,
                    &["assistant", "acp_workspace_dir"],
                    Value::String(trimmed.to_owned()),
                );
            }
        }
    }
}

fn copy_v17_backfill(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if let Some(dict) = state.pointer("/app_settings/dictationPrefs") {
        copy_intent_scene_and_ocr(target, current, fresh, dict);
    }
    if let Some(dismissed) = value_at(
        state,
        &[
            "app_settings",
            "assistantPrefs",
            "screenVisionOnlineNoticeDismissed",
        ],
    )
    .or_else(|| value_at(state, &["assistant", "screenVisionOnlineNoticeDismissed"]))
    .and_then(Value::as_bool)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["assistant", "screen_vision_notice_dismissed"],
            Value::Bool(dismissed),
        );
    }
    if let Some(raw_mat) = state
        .pointer("/floating_orb/glassMaterial")
        .and_then(Value::as_str)
        && let Some(mat) = normalize_glass_material(raw_mat)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["orb", "glass_material"],
            Value::String(mat.into()),
        );
    }
    copy_profiles(target, current, fresh, state);
}

fn normalize_glass_material(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "underWindow" | "underWindowBackground" => Some("underWindow"),
        "content" | "popover" => Some("content"),
        "sidebar" => Some("sidebar"),
        _ => None,
    }
}

fn copy_intent_scene_and_ocr(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    if let Some(disabled) = dict
        .get("smartAutoIntentDisabled")
        .and_then(Value::as_array)
    {
        let has = |key: &str| {
            disabled
                .iter()
                .filter_map(Value::as_str)
                .any(|v| v.eq_ignore_ascii_case(key))
        };
        for (key, field) in [
            ("edit", "edit"),
            ("translate", "translate"),
            ("define", "define"),
            ("ask", "ask"),
        ] {
            set_if_default(
                target,
                current,
                fresh,
                &["intent_scope", field],
                Value::Bool(!has(key)),
            );
        }
    }
    if let Some(apps) = dict
        .get("smartAutoIntentBlockedApps")
        .and_then(Value::as_array)
    {
        let mut ignored: Vec<Value> = Vec::new();
        for app in apps.iter().filter_map(Value::as_str) {
            let trimmed = app.trim().to_lowercase();
            if !trimmed.is_empty()
                && !ignored
                    .iter()
                    .any(|v| v.as_str().is_some_and(|s| s == trimmed))
            {
                ignored.push(Value::String(trimmed));
                if ignored.len() >= 100 {
                    break;
                }
            }
        }
        if !ignored.is_empty() {
            set_if_default(
                target,
                current,
                fresh,
                &["intent_scope", "ignored"],
                Value::Array(ignored),
            );
        }
    }
    if let Some(overrides) = dict
        .get("smartSceneAppOverrides")
        .or_else(|| dict.get("smartSceneApps"))
        .and_then(Value::as_object)
    {
        let mut out = Map::new();
        for (raw_k, raw_v) in overrides {
            let k = crate::scene_apps::normalize_app_scene_key(raw_k);
            let Some(group) = raw_v.as_str().map(str::trim) else {
                continue;
            };
            if !k.is_empty() && matches!(group, "dev" | "chat" | "general") {
                out.insert(k, Value::String(group.to_owned()));
            }
        }
        if !out.is_empty() {
            set_if_default(
                target,
                current,
                fresh,
                &["scene_overrides"],
                Value::Object(out),
            );
        }
    }
    // 仅迁移原生可识别的内置 OCR 标识，防止裸拷贝正式版内置 ID（如 local-ppocr-v6-tiny）或未做摘要校验的第三方插件 ID 导致窗口 OCR 失效。
    if let Some(raw_ocr) = dict
        .get("activeAppContextOcrModel")
        .and_then(Value::as_str)
        .map(str::trim)
    {
        if cfg!(target_os = "macos")
            && matches!(raw_ocr, "system-ocr" | "system" | "builtin-apple-vision")
        {
            set_if_default(
                target,
                current,
                fresh,
                &["ocr_model"],
                Value::String(raw_ocr.to_owned()),
            );
        }
    }
}

fn copy_profiles(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(items) = state.pointer("/dictation/profiles").and_then(Value::as_array) else {
        return;
    };
    let profiles: Vec<Value> = items
        .iter()
        .take(crate::application::MAX_DICTATION_PROFILES)
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.trim().to_owned();
            if id.is_empty() {
                return None;
            }
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_owned();
            let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let matchers: Vec<Value> = item
                .get("matchers")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .take(crate::application::MAX_PROFILE_MATCHERS)
                        .map(|s| Value::String(s.to_owned()))
                        .collect()
                })
                .unwrap_or_default();
            let shortcut_key = shortcut(item).unwrap_or_default();
            let mut shortcut_hold = !shortcut_key.is_empty() && is_press_hold_trigger(item);
            if cfg!(target_os = "macos")
                && crate::shortcuts::is_capslock_shortcut(&shortcut_key)
            {
                shortcut_hold = false;
            }
            let asr_model = item
                .get("asrModel")
                .or_else(|| item.get("asr_model"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|raw| {
                    if let Some(local) = native_speech_model_key(raw) {
                        local.to_owned()
                    } else {
                        raw.to_owned()
                    }
                });
            let pid = item
                .get("smartLlmProviderId")
                .or_else(|| item.get("smart_llm_provider_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let model = item
                .get("smartLlmModel")
                .or_else(|| item.get("smart_llm_model"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let profile_pack_id = (!pid.is_empty()).then(|| {
                state
                    .pointer("/providers/profiles")
                    .and_then(Value::as_array)
                    .and_then(|arr| {
                        arr.iter()
                            .find(|entry| entry.get("id").and_then(Value::as_str) == Some(pid))
                            .and_then(|entry| entry.get("kind").and_then(Value::as_str))
                            .and_then(|kind| kind.strip_prefix("model-pack:"))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    })
            })
            .flatten();
            let llm_route = if let Some(local) = crate::application::Polish::from_key(pid)
                .or_else(|| crate::application::Polish::from_key(model))
            {
                Some(local.key().to_owned())
            } else if let Some(pack_id) = pid
                .strip_prefix("model-pack:")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or(profile_pack_id)
            {
                Some(pack_id)
            } else if !pid.is_empty() && pid != "default" && !model.is_empty() {
                Some(format!("provider:{pid}:{model}"))
            } else {
                None
            };
            let screen_context = item
                .get("activeAppContextEnabled")
                .or_else(|| item.get("active_app_context_enabled"))
                .and_then(Value::as_bool);
            let redaction = item
                .get("activeAppContextRedactionEnabled")
                .or_else(|| item.get("active_app_context_redaction_enabled"))
                .and_then(Value::as_bool);
            let context_note = item
                .get("contextNote")
                .or_else(|| item.get("context_note"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let processing_mode = match item
                .get("processingMode")
                .or_else(|| item.get("processing_mode"))
                .and_then(Value::as_str)
            {
                Some("raw") => "raw",
                Some("localOnly" | "local_only") => "localOnly",
                Some("smartOnly" | "smart_only") => "smartOnly",
                Some("smartAndLocal" | "smart_and_local") => "smartAndLocal",
                _ => "inherit",
            };
            let polish_level = match item
                .get("polishLevel")
                .or_else(|| item.get("polish_level"))
                .and_then(Value::as_str)
            {
                Some("medium") => Some(0usize),
                Some("light") => Some(1usize),
                Some("high") => Some(2usize),
                _ => None,
            };
            let smart_template_id = item
                .get("smartTemplateId")
                .or_else(|| item.get("smart_template_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let polish_min_chars = item
                .get("smartProcessingMinChars")
                .or_else(|| item.get("smart_processing_min_chars"))
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());
            let auto_intent = item
                .get("autoIntentEnabled")
                .or_else(|| item.get("auto_intent_enabled"))
                .and_then(Value::as_bool);
            let inject_paste = match item
                .get("injectMethod")
                .or_else(|| item.get("inject_method"))
                .and_then(Value::as_str)
            {
                Some("paste") => Some(true),
                Some("type") => Some(false),
                _ => None,
            };
            Some(serde_json::json!({
                "id": id,
                "name": name,
                "enabled": enabled,
                "matchers": matchers,
                "shortcut_key": shortcut_key,
                "shortcut_hold": shortcut_hold,
                "asr_model": asr_model,
                "llm_route": llm_route,
                "screen_context": screen_context,
                "redaction": redaction,
                "context_note": context_note,
                "processing_mode": processing_mode,
                "polish_level": polish_level,
                "smart_template_id": smart_template_id,
                "polish_min_chars": polish_min_chars,
                "auto_intent": auto_intent,
                "inject_paste": inject_paste,
            }))
        })
        .collect();
    if !profiles.is_empty() {
        set_if_default(target, current, fresh, &["profiles"], Value::Array(profiles));
    }
}

fn repair_v17_profiles_and_rules(imported: &mut Preferences, current: &Preferences, state: &Value) {
    let platform = crate::shortcuts::host_os();
    // 先清理历史上 v14 迁移或新装迁入可能残留的 macOS CapsLock 长按模式，再校验方案快捷键，防止连带清空合法方案热键。
    if cfg!(target_os = "macos") {
        for b in &mut imported.shortcuts.0 {
            if crate::shortcuts::is_capslock_shortcut(&b.key) {
                b.hold = false;
            }
        }
        for (idx, key) in imported.assistant_keys.iter().enumerate() {
            if crate::shortcuts::is_capslock_shortcut(key) {
                imported.assistant_holds[idx] = false;
            }
        }
        for prof in &mut imported.profiles {
            if crate::shortcuts::is_capslock_shortcut(&prof.shortcut_key) {
                prof.shortcut_hold = false;
            }
        }
    }
    // 校验已迁移的听写方案快捷键，冲突或超限时清空对应方案快捷键，绝不拖垮全局热键注册。
    if !imported.profiles.is_empty() && current.profiles.is_empty() {
        let mut accepted = imported.profiles.clone();
        for p in &mut accepted {
            p.shortcut_key.clear();
            p.shortcut_hold = false;
        }
        for (idx, orig) in imported.profiles.iter().enumerate() {
            if orig.shortcut_key.trim().is_empty() {
                continue;
            }
            let mut candidate = accepted.clone();
            candidate[idx].shortcut_key = orig.shortcut_key.clone();
            candidate[idx].shortcut_hold = orig.shortcut_hold;
            if crate::shortcuts::validate_hotkeys_with_holds(
                &imported.shortcuts,
                &imported.assistant_keys,
                &imported.assistant_holds,
                &imported.caption_key,
                &candidate,
                platform,
            )
            .is_ok()
            {
                accepted = candidate;
            }
        }
        imported.profiles = accepted;
    }
    // 修复早期 copy_rules 将正式版 find 规则误标为 regex 且丢失 aliases/blacklist/legacy term 的历史损坏条目。
    if let Some(items) = state
        .pointer("/app_settings/dictationPrefs/localRules")
        .and_then(Value::as_array)
    {
        for rule in &mut imported.rule_table {
            let Some(formal) = items
                .iter()
                .find(|item| item.get("id").and_then(Value::as_str) == Some(rule.id.as_str()))
            else {
                continue;
            };
            let formal_find = formal
                .get("find")
                .or_else(|| formal.get("term"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let formal_mode = match formal.get("mode").and_then(Value::as_str) {
                Some("find") => "find",
                Some("regex") => "regex",
                _ => {
                    if !formal_find.trim().is_empty() {
                        "find"
                    } else {
                        "regex"
                    }
                }
            };
            if formal_mode == "find"
                && rule.mode == "regex"
                && rule.pattern.trim().is_empty()
                && (rule.find == formal_find
                    || (rule.find.trim().is_empty() && !formal_find.trim().is_empty()))
            {
                rule.mode = "find".into();
                if rule.find.trim().is_empty() {
                    rule.find = formal_find.to_owned();
                }
            }
            if rule.aliases.is_empty()
                && let Some(arr) = formal.get("aliases").and_then(Value::as_array)
            {
                rule.aliases = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            if rule.blacklist.is_empty()
                && let Some(arr) = formal.get("blacklist").and_then(Value::as_array)
            {
                rule.blacklist = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
        }
    }
}

fn copy_assistant_preferences(target: &mut Value, current: &Value, fresh: &Value, app: &Value) {
    let Some(source) = value(app, &["assistantPrefs"]) else {
        return;
    };
    for (source_key, dest) in [
        ("autoFoldBubble", "auto_fold"),
        ("webSearchEnabled", "web_search_enabled"),
    ] {
        if let Some(v) = source.get(source_key).and_then(Value::as_bool) {
            set_if_default(target, current, fresh, &["assistant", dest], Value::Bool(v));
        }
    }
    for (source_key, dest) in [("sourceLanguage", "source"), ("targetLanguage", "target")] {
        if let Some(v) = source.get(source_key).and_then(Value::as_str) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant", dest],
                Value::String(v.to_owned()),
            );
        }
    }
    let collections = ["translateSpeech", "editSelection", "ask"]
        .into_iter()
        .map(|key| value(source, &[key]).and_then(assistant_collection))
        .collect::<Option<Vec<_>>>();
    if let Some(collections) = collections {
        set_if_default(
            target,
            current,
            fresh,
            &["assistant", "templates"],
            Value::Array(collections),
        );
    }
    copy_assistant_model_routes(target, current, fresh, source);
    if let Some(value) = source.get("reasoningEffort").and_then(Value::as_str) {
        let effort = match value {
            "off" | "none" | "zero" => "off",
            "low" => "low",
            "medium" => "medium",
            "high" => "high",
            "xhigh" => "xhigh",
            "max" => "max",
            _ => "low",
        };
        set_if_default(
            target,
            current,
            fresh,
            &["assistant", "reasoning"],
            Value::String(effort.into()),
        );
    }
}

fn copy_assistant_model_routes(target: &mut Value, current: &Value, fresh: &Value, source: &Value) {
    for (source_key, route_key) in [
        ("translateSpeech", "翻译输入"),
        ("editSelection", "选区编辑"),
        ("ask", "智能助手"),
    ] {
        let Some(feature) = value(source, &[source_key]) else {
            continue;
        };
        let Some(provider) = feature.get("llmProviderId").and_then(Value::as_str) else {
            continue;
        };
        if provider.trim().is_empty() || provider == "default" {
            continue;
        }
        let model = feature
            .get("llmModel")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if let Some(local) = crate::application::Polish::from_key(provider)
            .or_else(|| crate::application::Polish::from_key(model))
        {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant_models", route_key],
                serde_json::to_value(local).expect("本地整理模型可序列化"),
            );
        } else if !model.is_empty() {
            set_if_default(
                target,
                current,
                fresh,
                &["routes", route_key],
                Value::String(format!("provider:{provider}:{model}")),
            );
        }
    }
}

fn assistant_collection(source: &Value) -> Option<Value> {
    let items = source
        .get("templates")?
        .as_array()?
        .iter()
        .filter_map(assistant_template)
        .take(crate::templates::LIMIT)
        .collect::<Vec<_>>();
    if items.is_empty() {
        return None;
    }
    let active_id = source.get("activeTemplateId").and_then(Value::as_str);
    let active = active_id
        .and_then(|id| {
            items
                .iter()
                .position(|item| item.get("id").and_then(Value::as_str) == Some(id))
        })
        .unwrap_or(0);
    let trash = source
        .get("templateTrash")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.get("template").and_then(assistant_template))
                .take(crate::templates::LIMIT)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(serde_json::json!({"active": active, "items": items, "trash": trash}))
}

fn assistant_template(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str()?.trim();
    let name = object.get("name")?.as_str()?;
    let prompt = object.get("prompt")?.as_str()?;
    if id.is_empty() || prompt.is_empty() {
        return None;
    }
    Some(serde_json::json!({"id": id, "name": name, "prompt": prompt}))
}

fn copy_local_model_modes(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(profiles) = state
        .pointer("/providers/profiles")
        .and_then(Value::as_array)
    else {
        return;
    };
    let mut modes = Map::new();
    for profile in profiles {
        let Some(kind) = profile.get("kind").and_then(Value::as_str) else {
            continue;
        };
        let Some(id) = kind.strip_prefix("model-pack:") else {
            continue;
        };
        let enabled = profile
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let pinned = profile
            .get("keepLoaded")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mode = if !enabled {
            "off"
        } else if pinned {
            "pinned"
        } else {
            "on_demand"
        };
        modes.insert(id.to_owned(), Value::String(mode.into()));
    }
    if !modes.is_empty() {
        set_if_default(
            target,
            current,
            fresh,
            &["local_model_modes"],
            Value::Object(modes),
        );
    }
}

fn default_profile<'a>(state: &'a Value, usage: &str) -> Option<&'a Value> {
    let id = state.pointer("/providers/defaults")?.get(usage)?.as_str()?;
    if id.is_empty() {
        return None;
    }
    state
        .pointer("/providers/profiles")?
        .as_array()?
        .iter()
        .find(|profile| profile.get("id").and_then(Value::as_str) == Some(id))
}

// 正式版为用户添加的服务分配独立 ID，原生内置服务按适配器定位。
// 只记住官方目录内的选择，不导入地址、凭据，也不替已登录的测试版账号指定默认服务。
fn copy_default_llm(p: &mut Preferences, state: &Value) {
    use crate::services::{self, DEFAULT_MODEL};
    if p.execution == crate::application::ExecutionMode::Local
        || p.selection.routes.contains_key(DEFAULT_MODEL)
    {
        return;
    }
    let Some(profile) = default_profile(state, "llm") else {
        return;
    };
    if profile["enabled"] == false {
        return;
    }
    let kind = profile["kind"].as_str().unwrap_or_default();
    let adapter = kind.strip_prefix("llm:").unwrap_or(kind);
    let Some((pid, _)) = crate::engine::cloud::PROVIDERS
        .into_iter()
        .find(|(pid, _)| services::provider_adapter(pid) == Some(adapter))
    else {
        return;
    };
    if p.provider_llm_ready(pid) || p.custom_providers.iter().any(|cp| cp.id == pid) {
        return;
    }
    let config = &profile["config"];
    if let Some(raw) = config["endpoint"].as_str().filter(|s| !s.trim().is_empty())
        && services::endpoint_url(raw).ok().as_deref() != services::official_llm_endpoint(adapter)
    {
        return;
    }
    let Some(model) = config["model"].as_str().map(str::trim) else {
        return;
    };
    let Some(rec) = crate::provider::recommended_llm_models(adapter)
        .iter()
        .find(|m| m.id == model)
    else {
        return;
    };
    let key = Preferences::llm_visibility_key(pid, model);
    if !p
        .asr_visibility
        .get(&key)
        .copied()
        .unwrap_or(rec.shown_by_default.unwrap_or(true))
    {
        return;
    }
    p.selection
        .routes
        .insert(DEFAULT_MODEL.into(), format!("provider:{pid}:{model}"));
}

// 正式版「录音转写」由默认识别供应商保存，和会议录音的自动转写分别处理。
fn copy_transcription_model(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if current.pointer("/recognition/File").is_some()
        || current.pointer("/online_asr/File").is_some()
    {
        return;
    }
    let model = default_profile(state, "asr")
        .and_then(|profile| profile.pointer("/config/transcription/model"));
    if let Some(id) = model.and_then(Value::as_str) {
        let local = native_speech_model(id.trim()).is_some();
        match target.get("execution").and_then(Value::as_str) {
            Some("Local") if !local => return,
            Some("Cloud") if local => return,
            _ => {}
        }
    }
    copy_speech_model(target, current, fresh, "File", Recognition::File, model);
}

fn copy_speech_model(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    usage: &str,
    recognition: Recognition,
    source: Option<&Value>,
) {
    let Some(model) = source
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())
    else {
        return;
    };
    if let Some(local) = native_speech_model(model) {
        set_if_default(
            target,
            current,
            fresh,
            &["recognition", usage],
            Value::String(local.into()),
        );
    } else if is_supported_online_speech_model(model, recognition) {
        set_if_default(
            target,
            current,
            fresh,
            &["online_asr", usage],
            Value::String(model.into()),
        );
    }
}

fn is_supported_online_speech_model(model: &str, usage: Recognition) -> bool {
    let model = model.trim();
    crate::engine::cloud::registry::model_info(model).is_some_and(|info| {
        matches!(info.category.as_str(), "realtime" | "file")
            && crate::engine::cloud::scene_matches(&info.scenes, usage)
    })
}
fn copy_string(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    path: &[&str],
    src: &Value,
    src_path: &[&str],
) {
    if let Some(v) = value(src, src_path).and_then(Value::as_str) {
        if !v.trim().is_empty() {
            set_if_default(target, current, fresh, path, Value::String(v.to_owned()));
        }
    }
}

fn copy_bool(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    path: &[&str],
    src: &Value,
    src_path: &[&str],
) {
    if let Some(v) = value(src, src_path).and_then(Value::as_bool) {
        set_if_default(target, current, fresh, path, Value::Bool(v));
    }
}

fn copy_u32(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    path: &[&str],
    src: &Value,
    src_path: &[&str],
) {
    if let Some(v) = value(src, src_path)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
    {
        set_if_default(target, current, fresh, path, Value::from(v));
    }
}

fn copy_local_polish(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let Some(model) = dict
        .get("smartLlmProviderId")
        .and_then(Value::as_str)
        .and_then(native_polish_model)
    else {
        return;
    };
    set_if_default(
        target,
        current,
        fresh,
        &["local_polish"],
        Value::String(model.into()),
    );
}

fn copy_input_preferences(
    target: &mut Value,
    current: &Value,
    fresh: &Value,
    state: &Value,
    dict: &Value,
) {
    if let Some(enabled) = dict.get("localPunctuationEnabled").and_then(Value::as_bool) {
        set_if_default(
            target,
            current,
            fresh,
            &["disable_punctuation"],
            Value::Bool(!enabled),
        );
    }
    if let Some(enabled) = dict.get("localItnEnabled").and_then(Value::as_bool) {
        set_if_default(target, current, fresh, &["digits"], Value::Bool(enabled));
    }
    if let Some(method) = state
        .get("dictation")
        .and_then(|v| v.get("inject_method"))
        .and_then(Value::as_str)
    {
        set_if_default(
            target,
            current,
            fresh,
            &["paste"],
            Value::Bool(method.eq_ignore_ascii_case("paste")),
        );
    }
}

fn copy_theme(target: &mut Value, current: &Value, fresh: &Value, theme: &Value) {
    if let Some(tone) = value(theme, &["tone"]).and_then(Value::as_str) {
        let index = match tone {
            "light" => 1,
            "dark" => 2,
            _ => 0,
        };
        set_if_default(target, current, fresh, &["theme"], Value::from(index));
    }
    let accent = hex_color(value(theme, &["accent"]).and_then(Value::as_str));
    let background = hex_color(value(theme, &["background"]).and_then(Value::as_str));
    if accent.is_some() || background.is_some() {
        let base = value_at(current, &["colors"])
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let mut colors = base.as_object().cloned().unwrap_or_default();
        if let Some(v) = accent
            && value_at(current, &["colors", "accent"]) == value_at(fresh, &["colors", "accent"])
        {
            colors.insert("accent".into(), Value::from(v));
        }
        if let Some(v) = background
            && value_at(current, &["colors", "background"])
                == value_at(fresh, &["colors", "background"])
        {
            colors.insert("background".into(), Value::from(v));
        }
        set_value(target, &["colors"], Value::Object(colors));
    }
}

fn hex_color(value: Option<&str>) -> Option<u32> {
    let text = value?.trim().strip_prefix('#')?;
    (text.len() == 6)
        .then(|| u32::from_str_radix(text, 16).ok())
        .flatten()
}

fn copy_orb(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(orb) = state.get("floating_orb") else {
        return;
    };
    let mut next = value_at(current, &["orb"])
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let Some(object) = next.as_object_mut() else {
        return;
    };
    for (source, dest) in [
        ("sizePercent", "size"),
        ("opacity", "opacity"),
        ("glassTint", "glass_tint"),
        ("glassBorder", "glass_border"),
    ] {
        if let Some(v) = orb.get(source).and_then(Value::as_i64) {
            if value_at(current, &["orb", dest]) == value_at(fresh, &["orb", dest]) {
                object.insert(dest.into(), Value::from(v));
            }
        }
    }
    for (source, dest) in [
        ("enabled", "enabled"),
        ("autoEnter", "auto_enter"),
        ("glassEnabled", "glass_enabled"),
    ] {
        if let Some(v) = orb.get(source).and_then(Value::as_bool)
            && value_at(current, &["orb", dest]) == value_at(fresh, &["orb", dest])
        {
            object.insert(dest.into(), Value::Bool(v));
        }
    }
    if let Some(raw_mat) = orb.get("glassMaterial").and_then(Value::as_str)
        && let Some(mat) = normalize_glass_material(raw_mat)
        && value_at(current, &["orb", "glass_material"]) == value_at(fresh, &["orb", "glass_material"])
    {
        object.insert("glass_material".into(), Value::String(mat.into()));
    }
    if let Some(pos) = orb.get("position")
        && let (Some(x), Some(y)) = (
            pos.get("x").and_then(Value::as_i64),
            pos.get("y").and_then(Value::as_i64),
        )
        && value_at(current, &["orb", "position"]) == value_at(fresh, &["orb", "position"])
    {
        object.insert("position".into(), serde_json::json!([x, y]));
    }
    set_value(target, &["orb"], next);
    if let Some(pos) = state.get("meeting_bar_position")
        && let (Some(x), Some(y)) = (
            pos.get("x").and_then(Value::as_i64),
            pos.get("y").and_then(Value::as_i64),
        )
    {
        set_if_default(
            target,
            current,
            fresh,
            &["recorder_position"],
            serde_json::json!([x, y]),
        );
    }
}

fn copy_mouse_gesture(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(mg) = state.get("mouse_gesture") else {
        return;
    };
    let mut next = value_at(current, &["mouse_gesture"])
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let Some(object) = next.as_object_mut() else {
        return;
    };
    for (source, dest) in [
        ("enabled", "shake"),
        ("rapidClickEnabled", "rapid"),
        ("rapidClickInputOnly", "input_only"),
    ] {
        if let Some(v) = mg.get(source).and_then(Value::as_bool)
            && value_at(current, &["mouse_gesture", dest])
                == value_at(fresh, &["mouse_gesture", dest])
        {
            object.insert(dest.into(), Value::Bool(v));
        }
    }
    if let Some(v) = mg.get("rapidClickCount").and_then(Value::as_u64)
        && value_at(current, &["mouse_gesture", "count"])
            == value_at(fresh, &["mouse_gesture", "count"])
    {
        object.insert("count".into(), Value::from(v.clamp(3, 10)));
    }
    if let Some(v) = mg.get("sensitivity").and_then(Value::as_u64)
        && value_at(current, &["mouse_gesture", "sensitivity"])
            == value_at(fresh, &["mouse_gesture", "sensitivity"])
    {
        object.insert("sensitivity".into(), Value::from(v.min(100)));
    }
    if let Some(mode) = mg.get("mode").and_then(Value::as_str)
        && value_at(current, &["mouse_gesture", "direct"])
            == value_at(fresh, &["mouse_gesture", "direct"])
    {
        object.insert("direct".into(), Value::Bool(mode == "direct"));
    }
    set_value(target, &["mouse_gesture"], next);
}

fn copy_silence(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let mut next = value_at(current, &["silence"])
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let Some(object) = next.as_object_mut() else {
        return;
    };
    for (source, dest) in [
        ("dictationSilenceDisconnectEnabled", "dictation_enabled"),
        ("dictationSilenceDisconnectMs", "dictation_ms"),
        ("dictationSilenceThreshold", "dictation_threshold"),
        ("subtitleSilenceDisconnectEnabled", "subtitle_enabled"),
        ("subtitleSilenceDisconnectMs", "subtitle_ms"),
        ("subtitleSilenceThreshold", "subtitle_threshold"),
    ] {
        if let Some(v) = dict.get(source) {
            if value_at(current, &["silence", dest]) == value_at(fresh, &["silence", dest]) {
                object.insert(dest.into(), v.clone());
            }
        }
    }
    set_value(target, &["silence"], next);
}

fn copy_cues(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let mut next = value_at(current, &["cues"])
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let Some(object) = next.as_object_mut() else {
        return;
    };
    for (source, dest) in [("cueEnabled", "enabled"), ("cueHoldEnabled", "hold")] {
        if let Some(v) = dict.get(source) {
            if value_at(current, &["cues", dest]) == value_at(fresh, &["cues", dest]) {
                object.insert(dest.into(), v.clone());
            }
        }
    }
    if let Some(v) = dict
        .get("cueHoldMinutes")
        .and_then(Value::as_u64)
        .and_then(|n| u8::try_from(n).ok())
    {
        if value_at(current, &["cues", "minutes"]) == value_at(fresh, &["cues", "minutes"]) {
            object.insert("minutes".into(), Value::from(v));
        }
    }
    for (source, index) in [("cueStart", 0usize), ("cueEnd", 1usize)] {
        if let Some(v) = dict.get(source).and_then(Value::as_str) {
            let mut tones = object
                .get("tones")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if tones.len() == 2
                && value_at(current, &["cues", "tones"]) == value_at(fresh, &["cues", "tones"])
            {
                tones[index] = Value::String(v.to_owned());
                object.insert("tones".into(), Value::Array(tones));
            }
        }
    }
    set_value(target, &["cues"], next);
}

fn copy_caption_settings(target: &mut Value, current: &Value, fresh: &Value, subtitle: &Value) {
    let mut style = value_at(current, &["style"])
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let Some(object) = style.as_object_mut() else {
        return;
    };
    for (source, dest) in [
        ("lineCount", "lines"),
        ("widthPercent", "width"),
        ("backgroundOpacity", "opacity"),
        ("rounded", "radius"),
        ("fontFamily", "font"),
        ("motionEnabled", "motion"),
        ("fadeEnabled", "fade"),
        ("motionDurationMs", "motion_ms"),
        ("fadeDurationMs", "fade_ms"),
        ("clickThrough", "click_through"),
    ] {
        if let Some(v) = subtitle.get(source) {
            if value_at(current, &["style", dest]) == value_at(fresh, &["style", dest]) {
                object.insert(dest.into(), v.clone());
            }
        }
    }
    if let Some(pct) = subtitle.get("offsetYPercent").and_then(Value::as_f64)
        && value_at(current, &["style", "offset"]) == value_at(fresh, &["style", "offset"])
    {
        let units = (pct * 2.0).round().clamp(-34.0, 40.0) as i64;
        object.insert("offset".into(), Value::from(units));
    }
    if let Some(v) = subtitle.get("translationEnabled").and_then(Value::as_bool) {
        if value_at(current, &["style", "translate"]) == value_at(fresh, &["style", "translate"]) {
            object.insert("translate".into(), Value::Bool(v));
        }
    }
    if let Some(v) = subtitle.get("translationLayout").and_then(Value::as_str) {
        if value_at(current, &["style", "translation_only"])
            == value_at(fresh, &["style", "translation_only"])
        {
            object.insert(
                "translation_only".into(),
                Value::Bool(v == "translationOnly"),
            );
        }
        if v == "bilingual" {
            set_if_default(
                target,
                current,
                fresh,
                &["caption_bilingual"],
                Value::Bool(true),
            );
        }
    }
    if let Some(v) = subtitle.get("translationOrder").and_then(Value::as_str) {
        if value_at(current, &["style", "source_first"])
            == value_at(fresh, &["style", "source_first"])
        {
            object.insert("source_first".into(), Value::Bool(v == "sourceFirst"));
        }
    }
    set_value(target, &["style"], style);
    if let Some(source) = value(subtitle, &["translationSourceLang"]).and_then(Value::as_str) {
        let mut langs = value_at(current, &["caption_languages"])
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        if let Some(object) = langs.as_object_mut() {
            if value_at(current, &["caption_languages", "source"])
                == value_at(fresh, &["caption_languages", "source"])
            {
                object.insert("source".into(), Value::String(source.to_owned()));
            }
            if let Some(target_lang) = subtitle
                .get("translationTargetLang")
                .and_then(Value::as_str)
            {
                if value_at(current, &["caption_languages", "target"])
                    == value_at(fresh, &["caption_languages", "target"])
                {
                    object.insert("target".into(), Value::String(target_lang.to_owned()));
                }
            }
        }
        set_value(target, &["caption_languages"], langs);
    }
}

fn copy_hotwords(target: &mut Value, current: &Value, fresh: &Value, customization: &Value) {
    let Some(items) = customization.get("hotwords").and_then(Value::as_array) else {
        return;
    };
    let words: Vec<Value> = items
        .iter()
        .filter_map(|item| {
            let text = item.get("text").and_then(Value::as_str)?;
            let weight = item
                .get("weight")
                .cloned()
                .unwrap_or_else(|| Value::from(crate::application::DEFAULT_HOTWORD_WEIGHT));
            Some(serde_json::json!({"text": text, "weight": weight}))
        })
        .collect();
    if !words.is_empty() {
        set_if_default(target, current, fresh, &["hotwords"], Value::Array(words));
    }
}

fn copy_rules(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let Some(items) = dict.get("localRules").and_then(Value::as_array) else {
        return;
    };
    let rules: Vec<Value> = items
        .iter()
        .filter_map(|item| {
            let id = item.get("id").and_then(Value::as_str)?.to_owned();
            let find = item
                .get("find")
                .or_else(|| item.get("term"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let pattern = item.get("pattern").and_then(Value::as_str).unwrap_or("");
            let mode = match item.get("mode").and_then(Value::as_str) {
                Some("find") => "find",
                Some("regex") => "regex",
                _ => {
                    if !find.trim().is_empty() {
                        "find"
                    } else {
                        "regex"
                    }
                }
            };
            let str_list = |key: &str| -> Vec<Value> {
                item.get(key)
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| Value::String(s.to_owned()))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Some(serde_json::json!({
                "id": id,
                "enabled": item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                "name": item.get("name").and_then(Value::as_str).unwrap_or(""),
                "mode": mode,
                "find": find,
                "aliases": str_list("aliases"),
                "blacklist": str_list("blacklist"),
                "pattern": pattern,
                "flags": item.get("flags").and_then(Value::as_str).unwrap_or("g"),
                "replacement": item.get("replacement").and_then(Value::as_str).unwrap_or(""),
                "builtin": item.get("builtin").and_then(Value::as_bool).unwrap_or(false),
                "note": item.get("note").and_then(Value::as_str).unwrap_or("")
            }))
        })
        .collect();
    if !rules.is_empty() {
        set_if_default(target, current, fresh, &["rule_table"], Value::Array(rules));
    }
}

fn copy_snippets(target: &mut Value, current: &Value, fresh: &Value, dict: &Value) {
    let Some(items) = dict.get("snippets").and_then(Value::as_array) else {
        return;
    };
    let snippets: Vec<Value> = items
        .iter()
        .map(|item| {
            serde_json::json!({
                "id": item.get("id").and_then(Value::as_str).unwrap_or(""),
                "enabled": item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                "trigger": item.get("trigger").and_then(Value::as_str).unwrap_or(""),
                "aliases": item.get("aliases").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
                "shortcut_code": item.get("shortcutCode").and_then(Value::as_str).unwrap_or(""),
                "content": item.get("content").and_then(Value::as_str).unwrap_or("")
            })
        })
        .collect();
    if !snippets.is_empty() {
        set_if_default(
            target,
            current,
            fresh,
            &["snippets"],
            Value::Array(snippets),
        );
    }
}

fn copy_ime(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    let Some(source) = state.get("ime") else {
        return;
    };
    let mut ime = value_at(current, &["ime"])
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let Some(object) = ime.as_object_mut() else {
        return;
    };
    for (source_key, dest) in [
        ("enabled", "enabled"),
        ("schemaId", "schema_id"),
        ("shuangpinScheme", "shuangpin_scheme"),
        ("learningEnabled", "learning_enabled"),
        ("autocorrectEnabled", "autocorrect_enabled"),
        ("fuzzyPinyin", "fuzzy_pinyin"),
        ("shiftToggleEn", "shift_toggle_en"),
        ("pageSize", "page_size"),
        ("screenHotwordsEnabled", "screen_hotwords_enabled"),
        ("rankingMode", "ranking_mode"),
        ("aiCorrectionEnabled", "ai_correction_enabled"),
        ("aiCompletionEnabled", "ai_completion_enabled"),
        ("grammarModelEnabled", "grammar_model_enabled"),
    ] {
        if let Some(v) = source.get(source_key) {
            if value_at(current, &["ime", dest]) == value_at(fresh, &["ime", dest]) {
                object.insert(dest.into(), v.clone());
            }
        }
    }
    set_value(target, &["ime"], ime);
}

fn is_press_hold_trigger(item: &Value) -> bool {
    item.get("press_hold_mode")
        .or_else(|| item.get("pressHoldMode"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || matches!(
            item.get("triggerMode")
                .or_else(|| item.get("trigger_mode"))
                .and_then(Value::as_str),
            Some("pressHold" | "press_hold" | "hold")
        )
}

fn copy_shortcuts(target: &mut Value, current: &Value, fresh: &Value, state: &Value) {
    if let Some(dictation) = state.get("dictation") {
        let mut bindings = Vec::new();
        if let Some(key) = shortcut(dictation) {
            bindings.push(serde_json::json!({
                "key": key,
                "hold": is_press_hold_trigger(dictation)
            }));
        }
        if let Some(extra) = dictation.get("extra_shortcuts").and_then(Value::as_array) {
            for item in extra.iter().take(4) {
                if let Some(key) = shortcut(item) {
                    bindings.push(serde_json::json!({
                        "key": key,
                        "hold": is_press_hold_trigger(item)
                    }));
                }
            }
        }
        if !bindings.is_empty() {
            set_if_default(
                target,
                current,
                fresh,
                &["shortcuts"],
                Value::Array(bindings),
            );
        }
    }
    if let Some(shortcuts) = state.get("assistant_shortcuts") {
        for (index, name) in ["translateSpeech", "editSelection", "ask"]
            .into_iter()
            .enumerate()
        {
            let Some(item) = shortcuts.get(name) else {
                continue;
            };
            let caps_lock = item
                .get("capsLock")
                .or_else(|| item.get("caps_lock"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let code = item
                .get("keyCode")
                .or_else(|| item.get("key_code"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if caps_lock && !code.trim().is_empty() && !code.eq_ignore_ascii_case("capslock") {
                let invalid = normalize_key(code, false);
                let legacy_value = value_at(current, &["assistant_keys"])
                    .and_then(Value::as_array)
                    .and_then(|keys| keys.get(index))
                    .and_then(Value::as_str);
                if legacy_value == Some(invalid.as_str()) {
                    let replacement = shortcut(item).unwrap_or_default();
                    if let Some(keys) = target
                        .get_mut("assistant_keys")
                        .and_then(Value::as_array_mut)
                        && let Some(key) = keys.get_mut(index)
                    {
                        *key = Value::String(replacement);
                    }
                    if let Some(holds) = target
                        .get_mut("assistant_holds")
                        .and_then(Value::as_array_mut)
                        && let Some(hold) = holds.get_mut(index)
                    {
                        *hold = Value::Bool(is_press_hold_trigger(item));
                    }
                }
            }
        }
    }
    if let Some(key) = state.get("subtitle_shortcut").and_then(shortcut) {
        set_if_default(target, current, fresh, &["caption_key"], Value::String(key));
    }
    if let Some(shortcuts) = state.get("assistant_shortcuts") {
        let keys = ["translateSpeech", "editSelection", "ask"]
            .map(|name| shortcuts.get(name).and_then(shortcut).unwrap_or_default());
        let holds = ["translateSpeech", "editSelection", "ask"].map(|name| {
            shortcuts
                .get(name)
                .is_some_and(is_press_hold_trigger)
        });
        if keys.iter().any(|key| !key.is_empty()) {
            set_if_default(
                target,
                current,
                fresh,
                &["assistant_keys"],
                serde_json::to_value(keys).unwrap(),
            );
            set_if_default(
                target,
                current,
                fresh,
                &["assistant_holds"],
                serde_json::to_value(holds).unwrap(),
            );
        }
    }
}

fn repair_v14_shortcuts_and_triggers(
    imported: &mut Preferences,
    current: &Preferences,
    fresh: &Preferences,
    state: &Value,
) {
    let platform = crate::shortcuts::host_os();
    if let Some(orb) = state.get("floating_orb") {
        if current.orb.enabled == fresh.orb.enabled
            && let Some(enabled) = orb.get("enabled").and_then(Value::as_bool)
        {
            imported.orb.enabled = enabled;
        }
        if current.orb.auto_enter == fresh.orb.auto_enter
            && let Some(auto_enter) = orb.get("autoEnter").and_then(Value::as_bool)
        {
            imported.orb.auto_enter = auto_enter;
        }
    }
    if current.mouse_gesture == fresh.mouse_gesture
        && let Some(mg) = state.get("mouse_gesture")
    {
        if let Some(v) = mg.get("enabled").and_then(Value::as_bool) {
            imported.mouse_gesture.shake = v;
        }
        if let Some(v) = mg.get("rapidClickEnabled").and_then(Value::as_bool) {
            imported.mouse_gesture.rapid = v;
        }
        if let Some(v) = mg.get("rapidClickInputOnly").and_then(Value::as_bool) {
            imported.mouse_gesture.input_only = v;
        }
        if let Some(v) = mg.get("rapidClickCount").and_then(Value::as_u64) {
            imported.mouse_gesture.count = v.clamp(3, 10) as u8;
        }
        if let Some(v) = mg.get("sensitivity").and_then(Value::as_u64) {
            imported.mouse_gesture.sensitivity = v.min(100) as u8;
        }
        if let Some(mode) = mg.get("mode").and_then(Value::as_str) {
            imported.mouse_gesture.direct = mode == "direct";
        }
    }
    for key in &mut imported.assistant_keys {
        if !key.trim().is_empty() && crate::shortcuts::parse_shortcut(key, platform).is_err() {
            key.clear();
        }
    }
    if let Some(dictation) = state.get("dictation") {
        if current.shortcuts == fresh.shortcuts
            && let Some(primary) = shortcut(dictation)
        {
            let mut next_shortcuts = imported.shortcuts.clone();
            next_shortcuts.0[0] = crate::application::Binding {
                key: primary,
                hold: is_press_hold_trigger(dictation),
            };
            if crate::shortcuts::validate_hotkeys_with_holds(
                &next_shortcuts,
                &imported.assistant_keys,
                &imported.assistant_holds,
                &imported.caption_key,
                &imported.profiles,
                platform,
            )
            .is_ok()
            {
                imported.shortcuts = next_shortcuts;
            }
        }
        if let Some(extra) = dictation.get("extra_shortcuts").and_then(Value::as_array) {
            for item in extra {
                let Some(candidate) = shortcut(item) else {
                    continue;
                };
                let hold = is_press_hold_trigger(item);
                if let Some(idx) = (1..imported.shortcuts.0.len()).find(|&i| {
                    imported.shortcuts.0[i].key == candidate && !imported.shortcuts.0[i].hold && hold
                }) {
                    let mut next_shortcuts = imported.shortcuts.clone();
                    next_shortcuts.0[idx].hold = true;
                    if crate::shortcuts::validate_hotkeys_with_holds(
                        &next_shortcuts,
                        &imported.assistant_keys,
                        &imported.assistant_holds,
                        &imported.caption_key,
                        &imported.profiles,
                        platform,
                    )
                    .is_ok()
                    {
                        imported.shortcuts = next_shortcuts;
                    }
                    continue;
                }
                if imported
                    .shortcuts
                    .0
                    .iter()
                    .any(|b| b.key == candidate && b.hold == hold)
                {
                    continue;
                }
                if imported.shortcuts.0.len() >= crate::application::Shortcuts::LIMIT {
                    continue;
                }
                let mut next_shortcuts = imported.shortcuts.clone();
                next_shortcuts.0.push(crate::application::Binding {
                    key: candidate,
                    hold,
                });
                if crate::shortcuts::validate_hotkeys_with_holds(
                    &next_shortcuts,
                    &imported.assistant_keys,
                    &imported.assistant_holds,
                    &imported.caption_key,
                    &imported.profiles,
                    platform,
                )
                .is_ok()
                {
                    imported.shortcuts = next_shortcuts;
                }
            }
        }
        if let Some(formal_profiles) = dictation.get("profiles").and_then(Value::as_array) {
            for fprof in formal_profiles {
                let Some(fid) = fprof.get("id").and_then(Value::as_str) else {
                    continue;
                };
                let Some(candidate) = shortcut(fprof) else {
                    continue;
                };
                let hold = is_press_hold_trigger(fprof);
                let Some(idx) = imported.profiles.iter().position(|p| p.id == fid) else {
                    continue;
                };
                let cur_key = imported.profiles[idx].shortcut_key.trim().to_owned();
                if cur_key.is_empty() || (cur_key == candidate && !imported.profiles[idx].shortcut_hold && hold) {
                    let mut next_profiles = imported.profiles.clone();
                    next_profiles[idx].shortcut_key = candidate;
                    next_profiles[idx].shortcut_hold = hold;
                    if crate::shortcuts::validate_hotkeys_with_holds(
                        &imported.shortcuts,
                        &imported.assistant_keys,
                        &imported.assistant_holds,
                        &imported.caption_key,
                        &next_profiles,
                        platform,
                    )
                    .is_ok()
                    {
                        imported.profiles = next_profiles;
                    }
                }
            }
        }
    }
    if imported.caption_key.trim().is_empty()
        && let Some(candidate) = state.get("subtitle_shortcut").and_then(shortcut)
        && crate::shortcuts::validate_hotkeys_with_holds(
            &imported.shortcuts,
            &imported.assistant_keys,
            &imported.assistant_holds,
            &candidate,
            &imported.profiles,
            platform,
        )
        .is_ok()
    {
        imported.caption_key = candidate;
    }
    if let Some(shortcuts) = state.get("assistant_shortcuts") {
        for (idx, name) in ["translateSpeech", "editSelection", "ask"]
            .into_iter()
            .enumerate()
        {
            let Some(item) = shortcuts.get(name) else {
                continue;
            };
            let Some(candidate) = shortcut(item) else {
                continue;
            };
            let hold = is_press_hold_trigger(item);
            let cur_key = imported.assistant_keys[idx].trim();
            if cur_key == candidate {
                if !imported.assistant_holds[idx] && hold {
                    let mut next_holds = imported.assistant_holds;
                    next_holds[idx] = true;
                    if crate::shortcuts::validate_hotkeys_with_holds(
                        &imported.shortcuts,
                        &imported.assistant_keys,
                        &next_holds,
                        &imported.caption_key,
                        &imported.profiles,
                        platform,
                    )
                    .is_ok()
                    {
                        imported.assistant_holds = next_holds;
                    }
                }
                continue;
            }
            if !cur_key.is_empty() {
                continue;
            }
            let mut next_assistant = imported.assistant_keys.clone();
            next_assistant[idx] = candidate;
            let mut next_holds = imported.assistant_holds;
            next_holds[idx] = hold;
            if crate::shortcuts::validate_hotkeys_with_holds(
                &imported.shortcuts,
                &next_assistant,
                &next_holds,
                &imported.caption_key,
                &imported.profiles,
                platform,
            )
            .is_ok()
            {
                imported.assistant_keys = next_assistant;
                imported.assistant_holds = next_holds;
            }
        }
    }
}

fn shortcut(value: &Value) -> Option<String> {
    let object = value.as_object()?;
    let code = object
        .get("key_code")
        .or_else(|| object.get("keyCode"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let caps_lock = object
        .get("caps_lock")
        .or_else(|| object.get("capsLock"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_caps_chord =
        caps_lock && !code.trim().is_empty() && !code.eq_ignore_ascii_case("capslock");
    if is_caps_chord && !cfg!(windows) {
        return None;
    }
    let mut parts = Vec::new();
    if is_caps_chord {
        parts.push("capslock");
    }
    if object.get("ctrl").and_then(Value::as_bool).unwrap_or(false) {
        parts.push("ctrl");
    }
    if object.get("alt").and_then(Value::as_bool).unwrap_or(false) {
        parts.push("alt");
    }
    if object
        .get("shift")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        parts.push("shift");
    }
    if object.get("meta").and_then(Value::as_bool).unwrap_or(false) {
        parts.push(if cfg!(windows) { "win" } else { "mod" });
    }
    let key = normalize_key(code, caps_lock && !is_caps_chord);
    if key.is_empty() {
        return None;
    }
    parts.push(&key);
    let joined = parts.join("+");
    let platform = crate::shortcuts::host_os();
    crate::shortcuts::parse_shortcut(&joined, platform)
        .ok()
        .and_then(|parsed| parsed.canonical(platform))
}

fn normalize_key(code: &str, caps_lock: bool) -> String {
    let raw = code.trim();
    if raw.is_empty() && caps_lock {
        return "capslock".into();
    }
    if let Some(rest) = raw.strip_prefix("Key")
        && rest.len() == 1
        && rest.as_bytes()[0].is_ascii_alphabetic()
    {
        return rest.to_ascii_lowercase();
    }
    if let Some(rest) = raw.strip_prefix("Digit")
        && rest.len() == 1
        && rest.as_bytes()[0].is_ascii_digit()
    {
        return rest.to_owned();
    }
    match raw {
        "CapsLock" | "CAPSLOCK" | "capslock" => "capslock".into(),
        "Space" => "space".into(),
        "Enter" => "enter".into(),
        "Tab" => "tab".into(),
        "Escape" | "Esc" => "esc".into(),
        "Backspace" => "backspace".into(),
        other => other.to_ascii_lowercase(),
    }
}

fn native_execution_mode(mode: &str) -> Option<&'static str> {
    match mode {
        "custom" => Some("Custom"),
        "local" => Some("Local"),
        "cloud" => Some("Cloud"),
        _ => None,
    }
}

fn native_polish_model(model: &str) -> Option<&'static str> {
    match model {
        "local-polish-1.7b" => Some("Light"),
        "local-polish-4b" => Some("Balanced"),
        "local-polish-9b" => Some("Large"),
        _ => None,
    }
}

fn native_speech_model(model: &str) -> Option<&'static str> {
    match model {
        "local-qwen3-asr-1.7b-sentence-q5" => Some("Qwen17"),
        "local-qwen3-asr-0.6b-sentence-q5" => Some("Qwen06"),
        "local-funasr-nano-sentence-int8" => Some("FunAsr"),
        "local-cohere-transcribe-2-sentence-q5" => Some("Cohere"),
        "local-cohere-transcribe-2-nano-sentence-q5" => Some("CohereNano"),
        "local-sensevoice-small-int8" => Some("SenseVoice"),
        "sensevoice-local" | "sensevoice-local-file" | "local-sensevoice" => Some("SenseVoice"),
        _ => None,
    }
}

fn native_speech_model_key(model: &str) -> Option<&'static str> {
    match native_speech_model(model)? {
        "Qwen17" => Some("local:qwen17"),
        "Qwen06" => Some("local:qwen06"),
        "FunAsr" => Some("local:funasr"),
        "Cohere" => Some("local:cohere"),
        "CohereNano" => Some("local:cohere-nano"),
        "SenseVoice" => Some("local:sensevoice"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_compatible_preferences_without_credentials() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let mut current = fresh.clone();
        current.assistant.screen_vision_enabled = false;
        let current_value = serde_json::to_value(&current).unwrap();
        let fresh_value = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "dictationPrefs": {
                    "asrModel": "local-qwen3-asr-1.7b-sentence-q5",
                    "micDeviceId": "示例麦克风",
                    "localRulesEnabled": true,
                    "smartProcessingEnabled": true,
                    "smartLlmProviderId": "local-polish-4b",
                    "localPunctuationEnabled": false,
                    "localItnEnabled": false
                },
                "theme": {"tone": "dark", "accent": "#123456"},
                "subtitlePrefs": {
                    "translationLayout": "bilingual"
                },
                "assistantPrefs": {
                    "autoFoldBubble": false,
                    "webSearchEnabled": false,
                    "sourceLanguage": "auto",
                    "targetLanguage": "en",
                    "reasoningEffort": "medium",
                    "translateSpeech": {
                        "activeTemplateId": "custom-translate",
                        "templates": [{"id": "custom-translate", "name": "我的翻译", "prompt": "保留术语"}],
                        "templateTrash": []
                    },
                    "editSelection": {
                        "activeTemplateId": "edit-smart",
                        "templates": [{"id": "edit-smart", "name": "编辑", "prompt": "保留段落"}],
                        "templateTrash": []
                    },
                    "ask": {
                        "llmProviderId": "deepseek",
                        "llmModel": "deepseek-chat",
                        "activeTemplateId": "ask-direct",
                        "templates": [{"id": "ask-direct", "name": "问答", "prompt": "先给结论"}],
                        "templateTrash": []
                    }
                },
                "uiPrefs": {"locale": "zh-Hans"},
                "executionModePrefs": {"mode": "local"}
            },
            "startup": {"silent_start": true},
            "ime": {"enabled": true},
            "dictation": {"inject_method": "type"},
            "providers": {"profiles": [
                {"kind": "model-pack:official.transcribe-qwen3-asr-1.7b", "enabled": true, "keepLoaded": true},
                {"kind": "model-pack:official.llama-polish-1.7b", "enabled": false, "keepLoaded": false}
            ]}
        });
        let mut target = current_value.clone();
        apply_mapping(&mut target, &fresh_value, &fresh_value, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.execution, crate::application::ExecutionMode::Local);
        assert_eq!(
            imported.speech_model(crate::application::Recognition::Dictation),
            crate::application::SpeechModel::Qwen17
        );
        assert_eq!(imported.mic, "示例麦克风");
        assert!(imported.rules && imported.polish);
        assert_eq!(
            imported.selection.local_polish,
            crate::application::Polish::Balanced
        );
        assert!(imported.disable_punctuation);
        assert!(!imported.digits);
        assert!(!imported.paste);
        assert!(imported.caption_bilingual);
        assert_eq!(imported.theme, 2);
        assert_eq!(imported.colors.accent, 0x123456);
        assert_eq!(imported.ui_locale, "zh-Hans");
        assert!(imported.silent_start);
        assert!(imported.ime.enabled);
        assert!(!imported.assistant.auto_fold);
        assert!(!imported.assistant.web_search_enabled);
        assert!(!imported.assistant.screen_vision_enabled);
        assert_eq!(imported.assistant.languages.target, "en");
        assert_eq!(
            imported.assistant.reasoning,
            crate::services::Thinking::Medium
        );
        assert_eq!(imported.assistant.templates[0].active, 0);
        assert_eq!(
            imported.assistant.templates[0].items[0].id,
            "custom-translate"
        );
        assert_eq!(imported.assistant.templates[0].items[0].prompt, "保留术语");
        assert_eq!(
            imported.selection.routes.get("智能助手"),
            Some(&"provider:deepseek:deepseek-chat".to_owned())
        );
        assert_eq!(
            imported.local_model_modes["official.transcribe-qwen3-asr-1.7b"],
            crate::application::LocalModelMode::Pinned
        );
        assert_eq!(
            imported.local_model_modes["official.llama-polish-1.7b"],
            crate::application::LocalModelMode::Off
        );
    }

    #[test]
    fn indicator_preferences_import_cursor_and_hidden_waveform() {
        let prefs = serde_json::to_value(Preferences::default()).unwrap();
        let mut target = prefs.clone();
        copy_indicator(
            &mut target,
            &prefs,
            &prefs,
            &serde_json::json!({"app_settings":{
                "dictationPrefs":{"indicatorPosition":"cursor","indicatorShowWaveform":false}
            }}),
        );
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert!(imported.indicator_cursor && imported.indicator_hide_waveform);
    }

    #[test]
    fn migrates_formal_zero_reasoning_to_disabled() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let current = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "assistantPrefs": {"reasoningEffort": "zero"}
            }
        });
        let mut target = current.clone();
        apply_mapping(&mut target, &current, &current, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.assistant.reasoning, crate::services::Thinking::Off);
    }

    #[test]
    fn default_llm_uses_the_builtin_adapter_without_importing_access() {
        use crate::services::{DEFAULT_MODEL, DICTATION_POLISH, FOLLOW};
        let mut p = Preferences::default();
        let state = serde_json::json!({"providers":{
            "defaults":{"llm":"llm-example"},
            "profiles":[{"id":"llm-example","kind":"llm:deepseek","enabled":true,
                "config":{"model":"deepseek-flash"}}]
        }});
        copy_default_llm(&mut p, &state);
        assert_eq!(p.pending_default().unwrap().0, "llm-deepseek");
        assert!(p.default_service().is_none());
        assert!(p.asr_keys.is_empty());
        p.selection
            .routes
            .insert(DICTATION_POLISH.into(), FOLLOW.into());
        p.polish = true;
        p.style.translate = true;
        p.selection.shared_translation = true;
        p.selection
            .routes
            .insert(crate::engine::Task::Translate.usage().into(), FOLLOW.into());
        crate::provider::apply_secret_saved(&mut p, "llm-deepseek");
        assert_eq!(p.default_service().unwrap().model, "deepseek-flash");
        assert!(!p.polish);
        assert!(!p.style.translate);
        let mut existing = Preferences::default();
        existing
            .selection
            .routes
            .insert(DEFAULT_MODEL.into(), "existing".into());
        copy_default_llm(&mut existing, &state);
        assert_eq!(existing.selection.routes[DEFAULT_MODEL], "existing");
    }

    #[test]
    fn transfer_transcription_only_uses_default_provider_and_preserves_explicit_routes() {
        let fresh = serde_json::to_value(crate::settings::fresh_install_preferences(true)).unwrap();
        let state = serde_json::json!({"providers":{
            "defaults":{"asr":"example"},
            "profiles":[
                {"id":"other","config":{"transcription":{"model":"local-sensevoice-small-int8"}}},
                {"id":"example","config":{"transcription":{"model":"fun-asr-flash-2026-06-15"}}}
            ]
        }});
        let mut target = fresh.clone();
        copy_transcription_model(&mut target, &fresh, &fresh, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(
            imported.selection.online_asr[&Recognition::File],
            "fun-asr-flash-2026-06-15"
        );
        assert!(imported.online_asr(Recognition::File).is_err());
        assert!(
            !imported
                .selection
                .online_asr
                .contains_key(&Recognition::Recording)
        );
        for path in ["recognition", "online_asr"] {
            let mut current = fresh.clone();
            set_value(
                &mut current,
                &[path, "File"],
                Value::String("existing".into()),
            );
            let mut target = current.clone();
            copy_transcription_model(&mut target, &current, &fresh, &state);
            assert_eq!(target, current);
        }
    }

    #[test]
    fn keeps_formal_cloud_asr_selection_in_online_route() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let value = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "subtitlePrefs": {"asrModel": "fun-asr-realtime-2026-02-28"}
            }
        });
        let mut target = value.clone();
        apply_mapping(&mut target, &value, &value, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(
            imported
                .selection
                .online_asr
                .get(&crate::application::Recognition::Captions),
            Some(&"fun-asr-realtime-2026-02-28".to_owned())
        );
        assert_ne!(
            imported.speech_model(crate::application::Recognition::Captions),
            crate::application::SpeechModel::FunAsr
        );
        assert!(is_supported_online_speech_model(
            "qwen-audio-3.1-asr-flash-streaming",
            Recognition::Dictation
        ));
        assert!(is_supported_online_speech_model(
            "qwen-audio-3.1-asr-flash-streaming",
            Recognition::Captions
        ));
        assert!(is_supported_online_speech_model(
            "seed-asr-realtime-2.0",
            Recognition::Captions
        ));
        assert!(!is_supported_online_speech_model(
            "local-funasr-nano-sentence-int8",
            Recognition::Captions
        ));
        assert!(!is_supported_online_speech_model(
            "qwen-audio-3.1-asr-flash-filetrans",
            Recognition::Captions
        ));
        assert!(is_supported_online_speech_model(
            "qwen-audio-3.1-asr-flash-filetrans",
            Recognition::Recording
        ));
    }
    #[test]
    fn preserves_beta_overrides_when_they_are_not_fresh_defaults() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let mut current = fresh.clone();
        current.shortcuts.0[0].key = "f8".into();
        current.assistant_keys = ["a".into(), String::new(), "q".into()];
        current.mic = "beta-mic".into();
        current.assistant.auto_fold = false;
        let current_value = serde_json::to_value(&current).unwrap();
        let fresh_value = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "dictationPrefs": {"micDeviceId": "formal-mic"},
                "assistantPrefs": {"autoFoldBubble": true},
            },
            "dictation": {
                "key_code": "KeyD",
                "ctrl": true,
                "shift": true
            },
            "assistant_shortcuts": {
                "translateSpeech": {
                    "keyCode": "KeyA",
                    "capsLock": true
                },
                "ask": {
                    "keyCode": "KeyQ",
                    "capsLock": true
                }
            }
        });
        let mut target = current_value.clone();
        apply_mapping(&mut target, &current_value, &fresh_value, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.mic, "beta-mic");
        assert_eq!(imported.shortcuts.0[0].key, "f8");
        if cfg!(windows) {
            assert_eq!(
                imported.assistant_keys,
                ["capslock+a".to_owned(), String::new(), "capslock+q".to_owned()]
            );
        } else {
            assert!(imported.assistant_keys.iter().all(String::is_empty));
        }
        assert!(!imported.assistant.auto_fold);
    }

    #[test]
    fn v14_repair_restores_capslock_chords_extra_shortcuts_and_mouse_gestures() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let mut current = fresh.clone();
        current.shortcuts.0[0].key = "capslock".into();
        let state = serde_json::json!({
            "dictation": {
                "key_code": "CapsLock",
                "press_hold_mode": false,
                "extra_shortcuts": [
                    {
                        "id": "extra-1",
                        "keyCode": "KeyL",
                        "ctrl": true,
                        "shift": true,
                        "alt": true,
                        "meta": false,
                        "capsLock": false,
                        "triggerMode": "toggle"
                    }
                ]
            },
            "assistant_shortcuts": {
                "translateSpeech": {
                    "keyCode": "KeyA",
                    "capsLock": true,
                    "triggerMode": "toggle"
                },
                "ask": {
                    "keyCode": "KeyQ",
                    "capsLock": true,
                    "triggerMode": "pressHold"
                }
            },
            "mouse_gesture": {
                "enabled": true,
                "mode": "confirm",
                "sensitivity": 50,
                "rapidClickEnabled": true,
                "rapidClickCount": 4,
                "rapidClickInputOnly": true
            }
        });
        let mut imported = current.clone();
        repair_v14_shortcuts_and_triggers(&mut imported, &current, &fresh, &state);
        assert_eq!(imported.shortcuts.0.len(), 2);
        assert_eq!(imported.shortcuts.0[0].key, "capslock");
        assert_eq!(imported.shortcuts.0[1].key, "ctrl+alt+shift+l");
        assert!(!imported.shortcuts.0[1].hold);
        if cfg!(windows) {
            assert_eq!(imported.assistant_keys[0], "capslock+a");
            assert!(!imported.assistant_holds[0]);
            assert_eq!(imported.assistant_keys[2], "capslock+q");
            assert!(imported.assistant_holds[2]);
        }
        assert!(imported.mouse_gesture.shake);
        assert!(imported.mouse_gesture.rapid);
        assert_eq!(imported.mouse_gesture.count, 4);
        assert!(imported.mouse_gesture.input_only);
        assert!(!imported.mouse_gesture.direct);
    }

    #[test]
    fn history_prefs_step_migrates_independently_and_falls_back_to_legacy_learning_flag() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let state = serde_json::json!({
            "app_settings": {
                "historyPrefs": {
                    "saveAudioEnabled": true,
                    "smartInputRecordingEnabled": true,
                    "retentionDays": 60,
                    "finalDraftLearningEnabled": true,
                    "learningMemoryRetentionDays": 90,
                    "excludedApps": [" 1Password.exe "]
                }
            }
        });
        let mut target = fresh_val.clone();
        copy_history_prefs(&mut target, &fresh_val, &fresh_val, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert!(imported.history_prefs.save_audio);
        assert!(imported.history_prefs.save_smart_input);
        assert_eq!(imported.history_prefs.retention_days, 60);
        assert!(imported.history_prefs.observe_edits);
        assert!(imported.history_prefs.correction_learning);
        assert_eq!(imported.history_prefs.learning_retention_days, 90);
        assert_eq!(imported.history_prefs.excluded_apps, vec!["1Password.exe"]);
    }

    #[test]
    fn v15_repair_restores_paste_unless_formal_explicitly_uses_type() {
        let mut legacy = crate::settings::fresh_install_preferences(true);
        legacy.paste = false;
        let state_paste = serde_json::json!({
            "dictation": { "inject_method": "paste" }
        });
        repair_v15_inject_method(&mut legacy, &state_paste);
        assert_eq!(legacy.paste, cfg!(windows));

        let mut legacy_default = crate::settings::fresh_install_preferences(true);
        legacy_default.paste = false;
        repair_v15_inject_method(&mut legacy_default, &serde_json::json!({}));
        assert_eq!(legacy_default.paste, cfg!(windows));

        let mut explicit_type = crate::settings::fresh_install_preferences(true);
        explicit_type.paste = false;
        let state_type = serde_json::json!({
            "dictation": { "inject_method": "type" }
        });
        repair_v15_inject_method(&mut explicit_type, &state_type);
        assert!(!explicit_type.paste);

        // v15 悬浮窗字段独立于 v8..v11 迁移，且 offsetYPercent 正确折算为 0.5% 步进单位。
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        let overlay_state = serde_json::json!({
            "floating_orb": { "position": { "x": 1200, "y": 800 } },
            "meeting_bar_position": { "x": 640, "y": 32 },
            "app_settings": {
                "subtitlePrefs": { "clickThrough": true, "offsetYPercent": 10.5 }
            }
        });
        copy_v15_overlay_fields(&mut target, &fresh_val, &fresh_val, &overlay_state);
        let imported: Preferences = serde_json::from_value(target).unwrap();
        assert_eq!(imported.orb.position, Some((1200, 800)));
        assert_eq!(imported.recorder_position, Some((640, 32)));
        assert!(imported.style.click_through);
        assert_eq!(imported.style.offset, 21);
    }

    #[test]
    fn v17_migrates_find_rules_profiles_orb_glass_vision_notice_intent_scene_and_ocr() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        let state = serde_json::json!({
            "floating_orb": {
                "glassEnabled": true,
                "glassMaterial": "underWindowBackground"
            },
            "dictation": {
                "profiles": [{
                    "id": "prof-wx",
                    "name": "微信口语",
                    "enabled": true,
                    "matchers": ["Weixin.exe"],
                    "keyCode": "KeyW",
                    "ctrl": true,
                    "alt": true,
                    "triggerMode": "pressHold",
                    "asrModel": "local-qwen3-asr-1.7b-sentence-q5",
                    "smartLlmProviderId": "local-polish-4b",
                    "activeAppContextEnabled": false,
                    "activeAppContextRedactionEnabled": true,
                    "contextNote": "口语化",
                    "processingMode": "smartAndLocal",
                    "polishLevel": "light",
                    "smartTemplateId": "tpl-1",
                    "smartProcessingMinChars": 5,
                    "autoIntentEnabled": false,
                    "injectMethod": "type"
                }]
            },
            "app_settings": {
                "assistantPrefs": {
                    "screenVisionOnlineNoticeDismissed": true
                },
                "dictationPrefs": {
                    "smartAutoIntentDisabled": ["define", "translate"],
                    "smartAutoIntentBlockedApps": ["Weixin.exe"],
                    "smartSceneAppOverrides": { "Blender.exe": "dev", "bad": "unknown" },
                    "activeAppContextOcrModel": "system-ocr",
                    "activeAppContextOcrApprovedProviders": ["plugin-ocr-1"],
                    "localRules": [{
                        "id": "r-find",
                        "enabled": true,
                        "name": "口误替换",
                        "mode": "find",
                        "find": "那个",
                        "aliases": ["嗯那个"],
                        "blacklist": ["那个人"],
                        "pattern": "",
                        "flags": "g",
                        "replacement": "",
                        "builtin": false
                    }]
                }
            }
        });
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let mut imported: Preferences = serde_json::from_value(target).unwrap();
        repair_v17_profiles_and_rules(&mut imported, &fresh, &state);

        assert_eq!(imported.orb.glass_material, "underWindow");
        assert!(imported.assistant.screen_vision_notice_dismissed);
        assert!(imported.intent_scope.edit);
        assert!(!imported.intent_scope.translate);
        assert!(!imported.intent_scope.define);
        assert!(imported.intent_scope.ask);
        assert_eq!(imported.intent_scope.ignored, vec!["weixin.exe"]);
        assert_eq!(
            imported.scene_overrides.get("blender").and_then(Value::as_str),
            Some("dev")
        );
        if cfg!(target_os = "macos") {
            assert_eq!(imported.ocr_model, "system-ocr");
        } else {
            assert_eq!(imported.ocr_model, "");
        }
        assert!(imported.ocr_approved_providers.is_empty());

        assert_eq!(imported.rule_table.len(), 1);
        assert_eq!(imported.rule_table[0].mode, "find");
        assert_eq!(imported.rule_table[0].find, "那个");
        assert_eq!(imported.rule_table[0].aliases, vec!["嗯那个"]);
        assert_eq!(imported.rule_table[0].blacklist, vec!["那个人"]);

        assert_eq!(imported.profiles.len(), 1);
        let prof = &imported.profiles[0];
        assert_eq!(prof.id, "prof-wx");
        assert_eq!(prof.shortcut_key, "ctrl+alt+w");
        assert!(prof.shortcut_hold);
        assert_eq!(prof.asr_model.as_deref(), Some("local:qwen17"));
        assert_eq!(prof.llm_route.as_deref(), Some("local:balanced"));
        assert_eq!(prof.screen_context, Some(false));
        assert_eq!(prof.redaction, Some(true));
        assert_eq!(prof.context_note.as_deref(), Some("口语化"));
        assert_eq!(prof.processing_mode, crate::application::ProfileProcessingMode::SmartAndLocal);
        assert_eq!(prof.polish_level, Some(1));
        assert_eq!(prof.smart_template_id.as_deref(), Some("tpl-1"));
        assert_eq!(prof.polish_min_chars, Some(5));
        assert_eq!(prof.auto_intent, Some(false));
        assert_eq!(prof.inject_paste, Some(false));
    }

    #[test]
    fn v18_migrates_privacy_toggles_polish_templates_levels_and_assistant_prefs() {
        let fresh = crate::settings::fresh_install_preferences(true);
        let fresh_val = serde_json::to_value(&fresh).unwrap();
        let mut target = fresh_val.clone();
        let state = serde_json::json!({
            "app_settings": {
                "dictationPrefs": {
                    "activeAppContextEnabled": false,
                    "smartPolishLevels": {
                        "通用": "high",
                        "代码编辑器": "light",
                        "聊天": "high"
                    },
                    "smartTemplateId": "custom-1",
                    "smartTemplateCatalogVersion": 6,
                    "smartTemplates": [
                        { "id": "context-aware-polish", "name": "场景感知润色", "prompt": "builtin {{text}}" },
                        { "id": "custom-1", "name": "我的模板", "prompt": "按我的风格改写 {{text}}" }
                    ],
                    "smartTemplateTrash": [
                        {
                            "template": { "id": "del-1", "name": "旧模板", "prompt": "old {{text}}" },
                            "deletedAt": 1700000000000i64
                        }
                    ]
                },
                "assistantPrefs": {
                    "screenVisionEnabled": false,
                    "autoSpeakAnswer": true,
                    "acpPermissionMode": "conservative",
                    "acpWorkspaceDir": "D:/work/demo"
                }
            }
        });
        apply_mapping(&mut target, &fresh_val, &fresh_val, &state);
        let imported: Preferences = serde_json::from_value(target).unwrap();

        assert_eq!(imported.read_context, crate::context::Permission::Off);
        assert!(!imported.assistant.screen_vision_enabled);
        assert!(imported.assistant.auto_speak_enabled);
        assert_eq!(
            imported.assistant.acp_permission_mode,
            crate::templates::AcpPermissionMode::Conservative
        );
        assert_eq!(imported.assistant.acp_workspace_dir, "D:/work/demo");
        assert_eq!(imported.level, 2);
        assert_eq!(imported.app_levels, Some([1, 2]));
        assert_eq!(imported.polish_templates.active, 1);
        assert_eq!(imported.polish_templates.items.len(), 2);
        assert_eq!(imported.polish_templates.items[1].id, "custom-1");
        assert_eq!(imported.polish_templates.trash.len(), 1);
        assert_eq!(imported.polish_templates.trash[0].template.id, "del-1");
        assert_eq!(imported.polish_templates.trash[0].time, 1700000000000i64);
    }
}
