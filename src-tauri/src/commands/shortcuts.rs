use crate::persistence::save_persisted_state;
use crate::prelude::*;
use crate::state::*;

fn shortcut_conflict_prefix() -> &'static str {
    crate::i18n::tr3("快捷键冲突：", "快捷鍵衝突：", "Shortcut conflict: ")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum ShortcutTarget {
    DictationMain,
    DictationExtra {
        #[serde(rename = "shortcutId")]
        shortcut_id: String,
    },
    DictationProfile {
        #[serde(rename = "profileId")]
        profile_id: String,
    },
    Subtitles,
    Assistant {
        action: crate::application::assistant::AssistantAction,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShortcutBindingInput {
    pub(crate) key_code: String,
    pub(crate) ctrl: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
    pub(crate) meta: bool,
    #[serde(default)]
    pub(crate) caps_lock: bool,
    pub(crate) trigger_mode: ShortcutTriggerMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShortcutBindingItem {
    pub(crate) target: ShortcutTarget,
    pub(crate) name: String,
    pub(crate) action_label: String,
    pub(crate) enabled: bool,
    pub(crate) key_code: String,
    pub(crate) ctrl: bool,
    pub(crate) shift: bool,
    pub(crate) alt: bool,
    pub(crate) meta: bool,
    pub(crate) caps_lock: bool,
    pub(crate) trigger_mode: ShortcutTriggerMode,
    pub(crate) trigger_mode_editable: bool,
    /// 这条绑定当前没能真正注册进系统时的原因；正常时为 None。
    ///
    /// 界面此前只按配置渲染，注册失败的快捷键照样显示成已绑定，用户按了没反应也
    /// 无从得知。
    pub(crate) registration_error: Option<String>,
}

#[tauri::command]
pub(crate) fn get_shortcut_bindings(
    state: tauri::State<'_, RuntimeState>,
) -> Result<Vec<ShortcutBindingItem>, String> {
    let _operation = state
        .shortcut_config_operation
        .lock()
        .map_err(|_| "快捷键配置操作锁失败".to_string())?;
    let dictation = state
        .dictation
        .lock()
        .map_err(|_| "Dictation lock failed".to_string())?
        .clone();
    let subtitle = state
        .subtitle_shortcut
        .lock()
        .map_err(|_| "Subtitle shortcut lock failed".to_string())?
        .clone();
    let assistant = state
        .assistant_shortcuts
        .lock()
        .map_err(|_| "智能助手快捷键配置锁失败")?
        .clone();
    Ok(collect_all_shortcut_bindings(
        &dictation, &subtitle, &assistant,
    ))
}

#[tauri::command]
pub(crate) fn update_shortcut_binding(
    app: tauri::AppHandle,
    target: ShortcutTarget,
    binding: ShortcutBindingInput,
    state: tauri::State<'_, RuntimeState>,
) -> Result<Vec<ShortcutBindingItem>, String> {
    if let ShortcutTarget::Assistant { action } = target {
        return transact_assistant_shortcuts(&app, &state, move |settings| {
            let shortcut = settings.get_mut(action);
            shortcut.key_code = binding.key_code.trim().to_string();
            shortcut.ctrl = binding.ctrl;
            shortcut.shift = binding.shift;
            shortcut.alt = binding.alt;
            shortcut.meta = binding.meta;
            shortcut.caps_lock = binding.caps_lock;
            shortcut.trigger_mode = binding.trigger_mode;
            Ok(())
        });
    }
    transact_shortcut_settings(&app, &state, move |dictation, subtitle| {
        apply_binding_update(dictation, subtitle, &target, binding)
    })
}

#[tauri::command]
pub(crate) fn clear_shortcut_binding(
    app: tauri::AppHandle,
    target: ShortcutTarget,
    state: tauri::State<'_, RuntimeState>,
) -> Result<Vec<ShortcutBindingItem>, String> {
    if let ShortcutTarget::Assistant { action } = target {
        return transact_assistant_shortcuts(&app, &state, move |settings| {
            *settings.get_mut(action) = crate::application::assistant::AssistantShortcut::default();
            Ok(())
        });
    }
    transact_shortcut_settings(&app, &state, move |dictation, subtitle| {
        clear_binding(dictation, subtitle, &target)
    })
}

pub(crate) fn replace_dictation_settings(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
    settings: DictationSettings,
) -> Result<(), String> {
    transact_shortcut_settings(app, state, move |dictation, _| {
        *dictation = settings;
        Ok(())
    })
    .map(|_| ())
}

pub(crate) fn replace_subtitle_shortcut(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
    settings: SubtitleShortcutSettings,
) -> Result<(), String> {
    transact_shortcut_settings(app, state, move |_, subtitle| {
        *subtitle = settings;
        Ok(())
    })
    .map(|_| ())
}

fn transact_shortcut_settings<F>(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
    mutate: F,
) -> Result<Vec<ShortcutBindingItem>, String>
where
    F: FnOnce(&mut DictationSettings, &mut SubtitleShortcutSettings) -> Result<(), String>,
{
    let _operation = state
        .shortcut_config_operation
        .lock()
        .map_err(|_| "快捷键配置操作锁失败".to_string())?;
    let previous_dictation = state
        .dictation
        .lock()
        .map_err(|_| "Dictation lock failed".to_string())?
        .clone();
    let previous_subtitle = state
        .subtitle_shortcut
        .lock()
        .map_err(|_| "Subtitle shortcut lock failed".to_string())?
        .clone();
    let mut next_dictation = previous_dictation.clone();
    let mut next_subtitle = previous_subtitle.clone();
    mutate(&mut next_dictation, &mut next_subtitle)?;
    validate_shortcut_settings(&next_dictation, &next_subtitle, state)?;
    let assistant = state
        .assistant_shortcuts
        .lock()
        .map_err(|_| "智能助手快捷键配置锁失败")?
        .clone();
    validate_assistant_shortcuts(&next_dictation, &next_subtitle, &assistant)?;

    if let Err(error) = apply_dictation_hotkey(&next_dictation) {
        return Err(error);
    }
    if let Err(error) = apply_subtitle_hotkey(&next_subtitle) {
        return Err(restore_after_registration_failure(
            error,
            &previous_dictation,
            &previous_subtitle,
        ));
    }

    let state_update = (|| -> Result<(), String> {
        let mut dictation = state
            .dictation
            .lock()
            .map_err(|_| "Dictation lock failed".to_string())?;
        let mut subtitle = state
            .subtitle_shortcut
            .lock()
            .map_err(|_| "Subtitle shortcut lock failed".to_string())?;
        *dictation = next_dictation.clone();
        *subtitle = next_subtitle.clone();
        Ok(())
    })();
    if let Err(error) = state_update {
        return Err(restore_after_registration_failure(
            error,
            &previous_dictation,
            &previous_subtitle,
        ));
    }

    if let Err(error) = save_persisted_state(app, state) {
        let mut failures = restore_runtime_state(state, &previous_dictation, &previous_subtitle);
        failures.extend(restore_registrations(
            &previous_dictation,
            &previous_subtitle,
        ));
        return Err(with_restore_failures(error, failures));
    }

    drop(_operation);
    let _ = crate::application::plugin_management::sync_resident_models(app, state);

    Ok(collect_all_shortcut_bindings(
        &next_dictation,
        &next_subtitle,
        &assistant,
    ))
}

fn restore_after_registration_failure(
    error: String,
    dictation: &DictationSettings,
    subtitle: &SubtitleShortcutSettings,
) -> String {
    with_restore_failures(error, restore_registrations(dictation, subtitle))
}

fn restore_registrations(
    dictation: &DictationSettings,
    subtitle: &SubtitleShortcutSettings,
) -> Vec<String> {
    let mut restore_errors = Vec::new();
    if let Err(restore) = apply_dictation_hotkey(dictation) {
        restore_errors.push(format!("恢复语音输入快捷键失败：{restore}"));
    }
    if let Err(restore) = apply_subtitle_hotkey(subtitle) {
        restore_errors.push(format!("恢复字幕快捷键失败：{restore}"));
    }
    restore_errors
}

fn restore_runtime_state(
    state: &RuntimeState,
    dictation: &DictationSettings,
    subtitle: &SubtitleShortcutSettings,
) -> Vec<String> {
    let mut restore_errors = Vec::new();
    match state.dictation.lock() {
        Ok(mut current) => *current = dictation.clone(),
        Err(_) => restore_errors.push("恢复语音输入配置内存失败".to_string()),
    }
    match state.subtitle_shortcut.lock() {
        Ok(mut current) => *current = subtitle.clone(),
        Err(_) => restore_errors.push("恢复字幕快捷键配置内存失败".to_string()),
    }
    restore_errors
}

fn with_restore_failures(error: String, restore_errors: Vec<String>) -> String {
    if restore_errors.is_empty() {
        error
    } else {
        format!("{error}；{}", restore_errors.join("；"))
    }
}

fn apply_binding_update(
    dictation: &mut DictationSettings,
    subtitle: &mut SubtitleShortcutSettings,
    target: &ShortcutTarget,
    mut binding: ShortcutBindingInput,
) -> Result<(), String> {
    binding.key_code = binding.key_code.trim().to_string();
    if binding.key_code.is_empty() {
        return Err("快捷键不能为空；如需移除请使用清除操作".to_string());
    }
    match target {
        ShortcutTarget::DictationMain => {
            dictation.key_code = binding.key_code;
            dictation.ctrl = binding.ctrl;
            dictation.shift = binding.shift;
            dictation.alt = binding.alt;
            dictation.meta = binding.meta;
            dictation.caps_lock = binding.caps_lock;
            dictation.press_hold_mode = binding.trigger_mode == ShortcutTriggerMode::PressHold;
        }
        ShortcutTarget::DictationExtra { shortcut_id } => {
            let extra = dictation
                .extra_shortcuts
                .iter_mut()
                .find(|item| item.id == *shortcut_id)
                .ok_or_else(|| "对应的备用快捷键已不存在，请刷新后重试".to_string())?;
            extra.key_code = binding.key_code;
            extra.ctrl = binding.ctrl;
            extra.shift = binding.shift;
            extra.alt = binding.alt;
            extra.meta = binding.meta;
            extra.caps_lock = binding.caps_lock;
            extra.trigger_mode = binding.trigger_mode;
        }
        ShortcutTarget::DictationProfile { profile_id } => {
            let profile = dictation
                .profiles
                .iter_mut()
                .find(|profile| profile.id == *profile_id)
                .ok_or_else(|| "对应的听写方案已不存在，请刷新后重试".to_string())?;
            profile.key_code = binding.key_code;
            profile.ctrl = binding.ctrl;
            profile.shift = binding.shift;
            profile.alt = binding.alt;
            profile.meta = binding.meta;
            profile.caps_lock = binding.caps_lock;
            profile.trigger_mode = binding.trigger_mode;
        }
        ShortcutTarget::Subtitles => {
            if binding.trigger_mode != ShortcutTriggerMode::Toggle {
                return Err("实时字幕仅支持单击切换".to_string());
            }
            subtitle.key_code = binding.key_code;
            subtitle.ctrl = binding.ctrl;
            subtitle.shift = binding.shift;
            subtitle.alt = binding.alt;
            subtitle.meta = binding.meta;
            subtitle.caps_lock = binding.caps_lock;
        }
        ShortcutTarget::Assistant { .. } => return Err("智能助手快捷键应由专用事务更新".into()),
    }
    Ok(())
}

fn clear_binding(
    dictation: &mut DictationSettings,
    subtitle: &mut SubtitleShortcutSettings,
    target: &ShortcutTarget,
) -> Result<(), String> {
    match target {
        ShortcutTarget::DictationMain => clear_combo(
            &mut dictation.key_code,
            &mut dictation.ctrl,
            &mut dictation.shift,
            &mut dictation.alt,
            &mut dictation.meta,
            &mut dictation.caps_lock,
        ),
        ShortcutTarget::DictationExtra { shortcut_id } => {
            let before = dictation.extra_shortcuts.len();
            dictation.extra_shortcuts.retain(|item| item.id != *shortcut_id);
            if dictation.extra_shortcuts.len() == before {
                return Err("对应的备用快捷键已不存在，请刷新后重试".to_string());
            }
        }
        ShortcutTarget::DictationProfile { profile_id } => {
            let profile = dictation
                .profiles
                .iter_mut()
                .find(|profile| profile.id == *profile_id)
                .ok_or_else(|| "对应的听写方案已不存在，请刷新后重试".to_string())?;
            clear_combo(
                &mut profile.key_code,
                &mut profile.ctrl,
                &mut profile.shift,
                &mut profile.alt,
                &mut profile.meta,
                &mut profile.caps_lock,
            );
            if !profile.has_matchers() {
                profile.enabled = false;
            }
        }
        ShortcutTarget::Subtitles => clear_combo(
            &mut subtitle.key_code,
            &mut subtitle.ctrl,
            &mut subtitle.shift,
            &mut subtitle.alt,
            &mut subtitle.meta,
            &mut subtitle.caps_lock,
        ),
        ShortcutTarget::Assistant { .. } => return Err("智能助手快捷键应由专用事务清除".into()),
    }
    Ok(())
}

fn clear_combo(
    key_code: &mut String,
    ctrl: &mut bool,
    shift: &mut bool,
    alt: &mut bool,
    meta: &mut bool,
    caps_lock: &mut bool,
) {
    key_code.clear();
    *ctrl = false;
    *shift = false;
    *alt = false;
    *meta = false;
    *caps_lock = false;
}

pub(crate) fn validate_shortcut_settings(
    dictation: &DictationSettings,
    subtitle: &SubtitleShortcutSettings,
    state: &RuntimeState,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if dictation.key_code.trim().eq_ignore_ascii_case("CapsLock") {
        return Err(crate::i18n::tr3(
            "Linux 下 Caps Lock 是系统大写锁定键，不能作为全局快捷键，请改用带 Ctrl/Alt 的组合键（如 Ctrl+Shift+Space）",
            "Linux 下 Caps Lock 是系統大寫鎖定鍵，不能作為全域快捷鍵，請改用帶 Ctrl/Alt 的組合鍵（如 Ctrl+Shift+Space）",
            "On Linux Caps Lock is the system lock key and cannot be a global shortcut; use a Ctrl/Alt combination such as Ctrl+Shift+Space",
        )
        .to_string());
    }
    if dictation.extra_shortcuts.len() > MAX_DICTATION_EXTRA_SHORTCUTS {
        return Err(format!(
            "备用语音输入快捷键不能超过 {MAX_DICTATION_EXTRA_SHORTCUTS} 条"
        ));
    }
    if dictation.profiles.len() > MAX_DICTATION_PROFILES {
        return Err(format!("听写方案不能超过 {MAX_DICTATION_PROFILES} 条"));
    }
    let shortcut_bound_count = dictation
        .profiles
        .iter()
        .filter(|profile| profile.has_shortcut())
        .count();
    if shortcut_bound_count > MAX_DICTATION_SHORTCUT_PROFILES {
        return Err(format!(
            "绑定快捷键的听写方案不能超过 {MAX_DICTATION_SHORTCUT_PROFILES} 条"
        ));
    }
    let known_templates = state
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败".to_string())?
        .dictation_prefs
        .get("smartTemplates")
        .and_then(serde_json::Value::as_array)
        .map(|templates| {
            templates
                .iter()
                .filter_map(|template| template.get("id").and_then(serde_json::Value::as_str))
                .map(str::to_string)
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();

    let mut ids = std::collections::HashSet::new();
    let mut shortcuts = std::collections::HashMap::<(u16, u8, bool), String>::new();
    if !dictation.key_code.trim().is_empty() {
        let vk = hotkey::code_to_vk(&dictation.key_code).ok_or_else(|| {
            format!(
                "{}{}",
                crate::i18n::tr3("不支持的按键：", "不支援的按鍵：", "Unsupported key: "),
                dictation.key_code
            )
        })?;
        validate_reserved_shortcut(
            vk,
            dictation_mods(dictation),
            crate::i18n::tr3("主快捷键", "主快捷鍵", "Primary Shortcut"),
        )?;
        shortcuts.insert(
            (vk, dictation_mods(dictation), dictation.press_hold_mode),
            crate::i18n::tr3(
                "语音输入 · 主快捷键",
                "語音輸入 · 主快捷鍵",
                "Dictation · Primary Shortcut",
            )
            .to_string(),
        );
    }

    let mut extra_ids = std::collections::HashSet::new();
    for (index, extra) in dictation.extra_shortcuts.iter().enumerate() {
        if extra.id.trim().is_empty() || !extra_ids.insert(extra.id.trim().to_string()) {
            return Err(crate::i18n::tr3(
                "备用快捷键 ID 不能为空且不能重复",
                "備用快捷鍵 ID 不能為空且不能重複",
                "Extra shortcut ID cannot be empty or duplicated",
            )
            .to_string());
        }
        if !extra.has_shortcut() {
            continue;
        }
        let label = format!(
            "{} {}",
            crate::i18n::tr3("备用快捷键", "備用快捷鍵", "Extra Shortcut"),
            index + 1
        );
        let vk = hotkey::code_to_vk(&extra.key_code).ok_or_else(|| match crate::i18n::current() {
            crate::i18n::Locale::En => format!("{label} uses an unsupported key: {}", extra.key_code),
            crate::i18n::Locale::ZhHant => format!("{label}使用了不支援的按鍵：{}", extra.key_code),
            crate::i18n::Locale::ZhHans => format!("{label}使用了不支持的按键：{}", extra.key_code),
        })?;
        let mods = extra.mods();
        validate_reserved_shortcut(vk, mods, &label)?;
        if let Some(existing) = shortcuts.insert(
            (vk, mods, extra.press_hold_mode()),
            format!("{} · {label}", crate::i18n::tr3("语音输入", "語音輸入", "Dictation")),
        ) {
            let prefix = shortcut_conflict_prefix();
            let trigger = shortcut_trigger_label(extra.press_hold_mode());
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!("{prefix}{label} conflicts with \"{existing}\" using the same shortcut and trigger mode ({trigger})."),
                crate::i18n::Locale::ZhHant => format!("{prefix}{label}與「{existing}」使用了相同快捷鍵與觸發方式「{trigger}」，不能重複設定。"),
                crate::i18n::Locale::ZhHans => format!("{prefix}{label}与“{existing}”使用了相同快捷键和触发方式「{trigger}」，不能重复设置。"),
            });
        }
    }

    for profile in &dictation.profiles {
        if profile.id.is_empty() || !ids.insert(profile.id.clone()) {
            return Err(crate::i18n::tr3(
                "听写方案 ID 不能为空且不能重复",
                "聽寫方案 ID 不能為空且不能重複",
                "Dictation profile ID cannot be empty or duplicated",
            )
            .to_string());
        }
        if profile.name.is_empty() {
            return Err(crate::i18n::tr3(
                "听写方案名称不能为空",
                "聽寫方案名稱不能為空",
                "Dictation profile name cannot be empty",
            )
            .to_string());
        }
        if profile.name.chars().count() > 80 {
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!("Profile \"{}\" name cannot exceed 80 characters", profile.name),
                crate::i18n::Locale::ZhHant => format!("聽寫方案「{}」名稱不能超過 80 個字元", profile.name),
                crate::i18n::Locale::ZhHans => format!("听写方案「{}」名称不能超过 80 个字符", profile.name),
            });
        }
        if profile
            .context_note
            .as_deref()
            .is_some_and(|note| note.chars().count() > MAX_PROFILE_CONTEXT_NOTE_CHARS)
        {
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!(
                    "Profile \"{}\" context note cannot exceed {MAX_PROFILE_CONTEXT_NOTE_CHARS} characters",
                    profile.name
                ),
                crate::i18n::Locale::ZhHant => format!(
                    "聽寫方案「{}」的補充背景說明不能超過 {MAX_PROFILE_CONTEXT_NOTE_CHARS} 個字元",
                    profile.name
                ),
                crate::i18n::Locale::ZhHans => format!(
                    "听写方案「{}」的补充背景说明不能超过 {MAX_PROFILE_CONTEXT_NOTE_CHARS} 个字符",
                    profile.name
                ),
            });
        }
        if profile
            .smart_processing_min_chars
            .is_some_and(|value| value > 10_000)
        {
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!("Profile \"{}\" smart processing minimum length cannot exceed 10000", profile.name),
                crate::i18n::Locale::ZhHant => format!("聽寫方案「{}」的智慧處理最少字元數不能超過 10000", profile.name),
                crate::i18n::Locale::ZhHans => format!("听写方案「{}」的智能处理最少字符数不能超过 10000", profile.name),
            });
        }
        if let Some(template_id) = &profile.smart_template_id {
            if !known_templates.contains(template_id) {
                return Err(match crate::i18n::current() {
                    crate::i18n::Locale::En => format!("Profile \"{}\" references a missing smart template", profile.name),
                    crate::i18n::Locale::ZhHant => format!("聽寫方案「{}」參照的智慧範本不存在", profile.name),
                    crate::i18n::Locale::ZhHans => format!("听写方案「{}」引用的智能模板不存在", profile.name),
                });
            }
        }
        if !profile.has_shortcut() {
            continue;
        }
        let vk = hotkey::code_to_vk(&profile.key_code).ok_or_else(|| match crate::i18n::current() {
            crate::i18n::Locale::En => format!("Profile \"{}\" uses an unsupported key", profile.name),
            crate::i18n::Locale::ZhHant => format!("聽寫方案「{}」使用了不支援的按鍵", profile.name),
            crate::i18n::Locale::ZhHans => format!("听写方案「{}」使用了不支持的按键", profile.name),
        })?;
        let mods = profile.mods();
        let owner_label = match crate::i18n::current() {
            crate::i18n::Locale::En => format!("Profile \"{}\"", profile.name),
            crate::i18n::Locale::ZhHant => format!("聽寫方案「{}」", profile.name),
            crate::i18n::Locale::ZhHans => format!("听写方案「{}」", profile.name),
        };
        validate_reserved_shortcut(vk, mods, &owner_label)?;
        if let Some(existing) = shortcuts.insert(
            (vk, mods, profile.press_hold_mode()),
            format!("{} · {}", crate::i18n::tr3("语音输入", "語音輸入", "Dictation"), profile.name),
        ) {
            let prefix = shortcut_conflict_prefix();
            let trigger = shortcut_trigger_label(profile.press_hold_mode());
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!("{prefix}Profile \"{}\" conflicts with \"{existing}\" using the same shortcut and trigger mode ({trigger}).", profile.name),
                crate::i18n::Locale::ZhHant => format!("{prefix}聽寫方案「{}」與「{existing}」使用了相同快捷鍵與觸發方式「{trigger}」，不能重複設定。", profile.name),
                crate::i18n::Locale::ZhHans => format!("{prefix}听写方案「{}」与“{existing}”使用了相同快捷键和触发方式「{trigger}」，不能重复设置。", profile.name),
            });
        }
    }

    if !subtitle.key_code.trim().is_empty() {
        let subtitle_vk = hotkey::code_to_vk(&subtitle.key_code).ok_or_else(|| {
            crate::i18n::tr3(
                "实时字幕使用了不支持的快捷键",
                "即時字幕使用了不支援的快捷鍵",
                "Live Subtitles uses an unsupported shortcut",
            )
            .to_string()
        })?;
        let subtitle_mods = subtitle_shortcut_mods(subtitle);
        validate_reserved_shortcut(
            subtitle_vk,
            subtitle_mods,
            crate::i18n::tr3("实时字幕", "即時字幕", "Live Subtitles"),
        )?;
        if let Some((owner, press_hold)) =
            shortcuts
                .iter()
                .find_map(|(&(vk, mods, press_hold), owner)| {
                    (vk == subtitle_vk && mods == subtitle_mods).then_some((owner, press_hold))
                })
        {
            let prefix = shortcut_conflict_prefix();
            let trigger = shortcut_trigger_label(press_hold);
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!("{prefix}Live Subtitles conflicts with \"{owner} ({trigger})\". Live Subtitles requires exclusive use of the shortcut."),
                crate::i18n::Locale::ZhHant => format!("{prefix}即時字幕與「{owner}（{trigger}）」使用了相同快捷鍵。即時字幕會獨佔整個實體快捷鍵，無法與語音輸入快捷鍵共存。"),
                crate::i18n::Locale::ZhHans => format!("{prefix}实时字幕与“{owner}（{trigger}）”使用了相同快捷键。实时字幕占用整个物理快捷键，不能与语音输入快捷键共存。"),
            });
        }
    }
    Ok(())
}

fn shortcut_trigger_label(press_hold: bool) -> &'static str {
    if press_hold {
        crate::i18n::tr3("长按说话", "長按說話", "Hold to speak")
    } else {
        crate::i18n::tr3("单击切换", "單擊切換", "Click to toggle")
    }
}

fn validate_reserved_shortcut(vk: u16, mods: u8, owner: &str) -> Result<(), String> {
    if vk == 0x77 && mods == (hotkey::MOD_CTRL | hotkey::MOD_SHIFT) {
        return Err(match crate::i18n::current() {
            crate::i18n::Locale::En => format!("{owner} cannot use the context debug shortcut Ctrl+Shift+F8"),
            crate::i18n::Locale::ZhHant => format!("{owner}不能使用目前應用程式脈絡除錯快捷鍵 Ctrl+Shift+F8"),
            crate::i18n::Locale::ZhHans => format!("{owner}不能使用当前软件上下文调试快捷键 Ctrl+Shift+F8"),
        });
    }
    #[cfg(windows)]
    {
        if vk == u16::from(b'L') && mods == hotkey::MOD_WIN {
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!("{owner} cannot use the system lock shortcut Win+L"),
                crate::i18n::Locale::ZhHant => format!("{owner}不能使用系統鎖定螢幕快捷鍵 Win+L，請改用其他組合"),
                crate::i18n::Locale::ZhHans => format!("{owner}不能使用系统锁屏快捷键 Win+L，请更换其他组合"),
            });
        }
        if vk == 0x2e
            && (mods & (hotkey::MOD_CTRL | hotkey::MOD_ALT))
                == (hotkey::MOD_CTRL | hotkey::MOD_ALT)
        {
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!("{owner} cannot use the system security shortcut Ctrl+Alt+Delete"),
                crate::i18n::Locale::ZhHant => format!("{owner}不能使用系統安全性快捷鍵 Ctrl+Alt+Delete，請改用其他組合"),
                crate::i18n::Locale::ZhHans => format!("{owner}不能使用系统安全快捷键 Ctrl+Alt+Delete，请更换其他组合"),
            });
        }
    }
    if vk == 0x14 && (mods & hotkey::MOD_CAPSLOCK) != 0 {
        return Err(match crate::i18n::current() {
            crate::i18n::Locale::En => format!("{owner} cannot use Caps Lock as both modifier and main key"),
            crate::i18n::Locale::ZhHant => format!("{owner}不能將 Caps Lock 同時設為修飾鍵與主鍵"),
            crate::i18n::Locale::ZhHans => format!("{owner}不能将 Caps Lock 同时作为修饰键和主键"),
        });
    }
    #[cfg(not(windows))]
    if (mods & hotkey::MOD_CAPSLOCK) != 0 {
        return Err(match crate::i18n::current() {
            crate::i18n::Locale::En => format!("{owner} uses Caps Lock modifier chords which are currently supported on Windows only"),
            crate::i18n::Locale::ZhHant => format!("{owner}使用的 Caps Lock 組合修飾鍵目前僅支援 Windows"),
            crate::i18n::Locale::ZhHans => format!("{owner}使用的 Caps Lock 组合修饰键目前仅支持 Windows"),
        });
    }
    Ok(())
}

fn collect_shortcut_bindings(
    dictation: &DictationSettings,
    subtitle: &SubtitleShortcutSettings,
) -> Vec<ShortcutBindingItem> {
    use crate::i18n::tr3;
    let mut items = Vec::new();
    let main_enabled = !dictation.key_code.trim().is_empty();
    items.push(ShortcutBindingItem {
        target: ShortcutTarget::DictationMain,
        name: tr3("语音输入 · 主快捷键", "語音輸入 · 主快捷鍵", "Dictation · Primary Shortcut").to_string(),
        action_label: tr3("跟随当前场景规则", "跟隨目前場景規則", "Follow current scene rules").to_string(),
        enabled: main_enabled,
        key_code: dictation.key_code.clone(),
        ctrl: dictation.ctrl,
        shift: dictation.shift,
        alt: dictation.alt,
        meta: dictation.meta,
        caps_lock: dictation.caps_lock,
        trigger_mode: if dictation.press_hold_mode {
            ShortcutTriggerMode::PressHold
        } else {
            ShortcutTriggerMode::Toggle
        },
        trigger_mode_editable: true,
        registration_error: None,
    });
    items.extend(
        dictation
            .extra_shortcuts
            .iter()
            .enumerate()
            .map(|(index, extra)| ShortcutBindingItem {
                target: ShortcutTarget::DictationExtra {
                    shortcut_id: extra.id.clone(),
                },
                name: format!(
                    "{} {}",
                    tr3("语音输入 · 备用快捷键", "語音輸入 · 備用快捷鍵", "Dictation · Extra Shortcut"),
                    index + 1
                ),
                action_label: tr3("跟随当前场景规则", "跟隨目前場景規則", "Follow current scene rules").to_string(),
                enabled: extra.has_shortcut(),
                key_code: extra.key_code.clone(),
                ctrl: extra.ctrl,
                shift: extra.shift,
                alt: extra.alt,
                meta: extra.meta,
                caps_lock: extra.caps_lock,
                trigger_mode: extra.trigger_mode,
                trigger_mode_editable: true,
                registration_error: None,
            }),
    );
    items.extend(
        dictation
            .profiles
            .iter()
            .filter(|profile| profile.has_shortcut())
            .map(|profile| ShortcutBindingItem {
                target: ShortcutTarget::DictationProfile {
                    profile_id: profile.id.clone(),
                },
                name: format!("{} · {}", tr3("语音输入", "語音輸入", "Dictation"), profile.name),
                action_label: processing_mode_label(profile.processing_mode).to_string(),
                enabled: profile.enabled,
                key_code: profile.key_code.clone(),
                ctrl: profile.ctrl,
                shift: profile.shift,
                alt: profile.alt,
                meta: profile.meta,
                caps_lock: profile.caps_lock,
                trigger_mode: profile.trigger_mode,
                trigger_mode_editable: true,
                registration_error: None,
            }),
    );
    let subtitle_enabled = !subtitle.key_code.trim().is_empty();
    items.push(ShortcutBindingItem {
        target: ShortcutTarget::Subtitles,
        name: tr3("实时字幕", "即時字幕", "Live Subtitles").to_string(),
        action_label: tr3("开启或关闭实时字幕", "開啟或關閉即時字幕", "Toggle live subtitles").to_string(),
        enabled: subtitle_enabled,
        key_code: subtitle.key_code.clone(),
        ctrl: subtitle.ctrl,
        shift: subtitle.shift,
        alt: subtitle.alt,
        meta: subtitle.meta,
        caps_lock: subtitle.caps_lock,
        trigger_mode: ShortcutTriggerMode::Toggle,
        trigger_mode_editable: false,
        registration_error: None,
    });
    items
}

fn collect_all_shortcut_bindings(
    dictation: &DictationSettings,
    subtitle: &SubtitleShortcutSettings,
    assistant: &crate::application::assistant::AssistantShortcutSettings,
) -> Vec<ShortcutBindingItem> {
    collect_all_shortcut_bindings_with(
        dictation,
        subtitle,
        assistant,
        crate::application::assistant::last_shortcut_error().as_deref(),
    )
}

fn collect_all_shortcut_bindings_with(
    dictation: &DictationSettings,
    subtitle: &SubtitleShortcutSettings,
    assistant: &crate::application::assistant::AssistantShortcutSettings,
    assistant_error: Option<&str>,
) -> Vec<ShortcutBindingItem> {
    use crate::i18n::tr3;
    let mut items = collect_shortcut_bindings(dictation, subtitle);
    for (action, name, label) in [
        (
            crate::application::assistant::AssistantAction::TranslateSpeech,
            tr3("助手 · 翻译输入", "助手 · 翻譯輸入", "Assistant · Translate Input"),
            tr3("说话并翻译到目标语言", "說話並翻譯為目標語言", "Speak and translate to target language"),
        ),
        (
            crate::application::assistant::AssistantAction::EditSelection,
            tr3("助手 · 选区编辑", "助手 · 選取文字編輯", "Assistant · Selection Edit"),
            tr3("按语音指令修改选中文本", "依語音指令修改選取文字", "Edit selected text by voice command"),
        ),
        (
            crate::application::assistant::AssistantAction::Ask,
            tr3("助手 · 智能助手", "助手 · 智慧助手", "Assistant · AI Assistant"),
            tr3("携带选区进行语音提问", "帶入選取內容進行語音提問", "Ask aloud with selected text & screen"),
        ),
    ] {
        let shortcut = assistant.get(action);
        let enabled = !shortcut.key_code.trim().is_empty();
        items.push(ShortcutBindingItem {
            target: ShortcutTarget::Assistant { action },
            name: name.into(),
            action_label: label.into(),
            enabled,
            key_code: shortcut.key_code.clone(),
            ctrl: shortcut.ctrl,
            shift: shortcut.shift,
            alt: shortcut.alt,
            meta: shortcut.meta,
            caps_lock: shortcut.caps_lock,
            trigger_mode: shortcut.trigger_mode,
            trigger_mode_editable: true,
            // 注册是全有全无的，失败时三条助手快捷键都没生效。
            registration_error: enabled
                .then(|| assistant_error.map(str::to_owned))
                .flatten(),
        });
    }
    items
}

fn assistant_mods(shortcut: &crate::application::assistant::AssistantShortcut) -> u8 {
    hotkey_mods(
        shortcut.ctrl,
        shortcut.shift,
        shortcut.alt,
        shortcut.meta,
        shortcut.caps_lock,
    )
}

fn validate_assistant_shortcuts(
    dictation: &DictationSettings,
    subtitle: &SubtitleShortcutSettings,
    assistant: &crate::application::assistant::AssistantShortcutSettings,
) -> Result<(), String> {
    use crate::i18n::tr3;
    let mut used = std::collections::HashMap::<(u16, u8), String>::new();
    if !dictation.key_code.trim().is_empty() {
        if let Some(vk) = hotkey::code_to_vk(&dictation.key_code) {
            used.insert(
                (vk, dictation_mods(dictation)),
                tr3("语音输入 · 主快捷键", "語音輸入 · 主快捷鍵", "Dictation · Primary Shortcut").into(),
            );
        }
    }
    for (index, extra) in dictation
        .extra_shortcuts
        .iter()
        .enumerate()
        .filter(|(_, extra)| extra.has_shortcut())
    {
        if let Some(vk) = hotkey::code_to_vk(&extra.key_code) {
            used.insert(
                (vk, extra.mods()),
                format!(
                    "{} {}",
                    tr3("语音输入 · 备用快捷键", "語音輸入 · 備用快捷鍵", "Dictation · Extra Shortcut"),
                    index + 1
                ),
            );
        }
    }
    for profile in dictation
        .profiles
        .iter()
        .filter(|profile| profile.has_shortcut())
    {
        if let Some(vk) = hotkey::code_to_vk(&profile.key_code) {
            used.insert(
                (vk, profile.mods()),
                format!("{} · {}", tr3("语音输入", "語音輸入", "Dictation"), profile.name),
            );
        }
    }
    if !subtitle.key_code.trim().is_empty() {
        if let Some(vk) = hotkey::code_to_vk(&subtitle.key_code) {
            used.insert(
                (vk, subtitle_shortcut_mods(subtitle)),
                tr3("实时字幕", "即時字幕", "Live Subtitles").into(),
            );
        }
    }
    for (action, label) in [
        (
            crate::application::assistant::AssistantAction::TranslateSpeech,
            tr3("助手 · 翻译输入", "助手 · 翻譯輸入", "Assistant · Translate Input"),
        ),
        (
            crate::application::assistant::AssistantAction::EditSelection,
            tr3("助手 · 选区编辑", "助手 · 選取文字編輯", "Assistant · Selection Edit"),
        ),
        (
            crate::application::assistant::AssistantAction::Ask,
            tr3("助手 · 智能助手", "助手 · 智慧助手", "Assistant · AI Assistant"),
        ),
    ] {
        let shortcut = assistant.get(action);
        if shortcut.key_code.trim().is_empty() {
            continue;
        }
        let vk = hotkey::code_to_vk(&shortcut.key_code).ok_or_else(|| match crate::i18n::current() {
            crate::i18n::Locale::En => format!("{label} uses an unsupported key"),
            crate::i18n::Locale::ZhHant => format!("{label}使用了不支援的按鍵"),
            crate::i18n::Locale::ZhHans => format!("{label}使用了不支持的按键"),
        })?;
        validate_reserved_shortcut(vk, assistant_mods(shortcut), label)?;
        if let Some(owner) = used.insert((vk, assistant_mods(shortcut)), label.into()) {
            let prefix = shortcut_conflict_prefix();
            return Err(match crate::i18n::current() {
                crate::i18n::Locale::En => format!("{prefix}{label} conflicts with \"{owner}\" using the same shortcut."),
                crate::i18n::Locale::ZhHant => format!("{prefix}{label}與「{owner}」使用了相同快捷鍵。"),
                crate::i18n::Locale::ZhHans => format!("{prefix}{label}与“{owner}”使用了相同快捷键。"),
            });
        }
    }
    Ok(())
}

fn transact_assistant_shortcuts<F>(
    app: &tauri::AppHandle,
    state: &tauri::State<'_, RuntimeState>,
    mutate: F,
) -> Result<Vec<ShortcutBindingItem>, String>
where
    F: FnOnce(&mut crate::application::assistant::AssistantShortcutSettings) -> Result<(), String>,
{
    let _operation = state
        .shortcut_config_operation
        .lock()
        .map_err(|_| "快捷键配置操作锁失败")?;
    let dictation = state
        .dictation
        .lock()
        .map_err(|_| "Dictation lock failed")?
        .clone();
    let subtitle = state
        .subtitle_shortcut
        .lock()
        .map_err(|_| "Subtitle shortcut lock failed")?
        .clone();
    let previous = state
        .assistant_shortcuts
        .lock()
        .map_err(|_| "智能助手快捷键配置锁失败")?
        .clone();
    let mut next = previous.clone();
    mutate(&mut next)?;
    validate_assistant_shortcuts(&dictation, &subtitle, &next)?;
    if let Err(error) = crate::application::assistant::set_shortcuts(app, &next) {
        let _ = crate::application::assistant::set_shortcuts(app, &previous);
        return Err(error);
    }
    *state
        .assistant_shortcuts
        .lock()
        .map_err(|_| "智能助手快捷键配置锁失败")? = next.clone();
    if let Err(error) = save_persisted_state(app, state) {
        *state
            .assistant_shortcuts
            .lock()
            .map_err(|_| "智能助手快捷键配置锁失败")? = previous.clone();
        let _ = crate::application::assistant::set_shortcuts(app, &previous);
        return Err(error);
    }
    Ok(collect_all_shortcut_bindings(&dictation, &subtitle, &next))
}

fn processing_mode_label(mode: ProfileProcessingMode) -> &'static str {
    use crate::i18n::tr3;
    match mode {
        ProfileProcessingMode::Inherit => tr3("跟随全局", "跟隨全域", "Follow global"),
        ProfileProcessingMode::Raw => tr3("原文输出", "原文輸出", "Raw text"),
        ProfileProcessingMode::LocalOnly => tr3("仅本地规则", "僅本機規則", "Local rules only"),
        ProfileProcessingMode::SmartOnly => tr3("仅智能处理", "僅智慧處理", "Smart polish only"),
        ProfileProcessingMode::SmartAndLocal => tr3("智能 + 本地规则", "智慧 + 本機規則", "Smart + local rules"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(
        id: &str,
        key_code: &str,
        trigger_mode: ShortcutTriggerMode,
    ) -> DictationProfile {
        DictationProfile {
            id: id.into(),
            name: id.into(),
            enabled: true,
            key_code: key_code.into(),
            ctrl: !key_code.is_empty(),
            processing_mode: ProfileProcessingMode::SmartOnly,
            trigger_mode,
            smart_processing_min_chars: Some(0),
            ..Default::default()
        }
    }

    #[test]
    fn catalog_keeps_core_slots_and_bound_profiles_only() {
        let mut dictation = DictationSettings {
            key_code: String::new(),
            ..Default::default()
        };
        let mut bound = profile("bound", "F9", ShortcutTriggerMode::Toggle);
        bound.enabled = false;
        dictation.profiles = vec![bound, profile("empty", "", ShortcutTriggerMode::Toggle)];
        let items = collect_shortcut_bindings(&dictation, &SubtitleShortcutSettings::default());
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].target, ShortcutTarget::DictationMain);
        assert!(!items[0].enabled);
        assert_eq!(
            items[1].target,
            ShortcutTarget::DictationProfile {
                profile_id: "bound".into()
            }
        );
        assert!(!items[1].enabled);
        assert_eq!(items[2].target, ShortcutTarget::Subtitles);
        assert!(!items[2].enabled);
        assert!(!items[2].trigger_mode_editable);
    }

    #[test]
    fn clearing_shortcut_only_profile_disables_it_while_app_profile_stays_enabled() {
        let mut app_and_shortcut = profile("both", "F10", ShortcutTriggerMode::Toggle);
        app_and_shortcut.matchers = vec!["Weixin.exe".into()];
        let mut dictation = DictationSettings {
            profiles: vec![
                profile("smart", "F9", ShortcutTriggerMode::PressHold),
                app_and_shortcut,
            ],
            ..Default::default()
        };
        let before = dictation.profiles[0].processing_mode;
        clear_binding(
            &mut dictation,
            &mut SubtitleShortcutSettings::default(),
            &ShortcutTarget::DictationProfile {
                profile_id: "smart".into(),
            },
        )
        .unwrap();
        let cleared = &dictation.profiles[0];
        assert!(cleared.key_code.is_empty());
        assert!(!cleared.enabled);
        assert_eq!(cleared.processing_mode, before);
        assert_eq!(cleared.trigger_mode, ShortcutTriggerMode::PressHold);

        clear_binding(
            &mut dictation,
            &mut SubtitleShortcutSettings::default(),
            &ShortcutTarget::DictationProfile {
                profile_id: "both".into(),
            },
        )
        .unwrap();
        assert!(dictation.profiles[1].key_code.is_empty());
        assert!(dictation.profiles[1].enabled);
    }

    #[test]
    fn subtitle_conflicts_with_profiles_in_both_trigger_modes() {
        for mode in [ShortcutTriggerMode::Toggle, ShortcutTriggerMode::PressHold] {
            let state = RuntimeState::default();
            let dictation = DictationSettings {
                key_code: String::new(),
                profiles: vec![profile("profile", "F9", mode)],
                ..Default::default()
            };
            let subtitle = SubtitleShortcutSettings {
                key_code: "F9".into(),
                ctrl: true,
                ..Default::default()
            };
            let error = validate_shortcut_settings(&dictation, &subtitle, &state).unwrap_err();
            assert!(error.starts_with(shortcut_conflict_prefix()));
            assert!(error.contains(shortcut_trigger_label(
                mode == ShortcutTriggerMode::PressHold
            )));
        }
    }

    #[test]
    fn duplicate_dictation_binding_names_owner_and_trigger_mode() {
        let state = RuntimeState::default();
        let dictation = DictationSettings {
            key_code: "F9".into(),
            ctrl: true,
            shift: false,
            profiles: vec![profile("智能方案", "F9", ShortcutTriggerMode::Toggle)],
            ..Default::default()
        };
        let error =
            validate_shortcut_settings(&dictation, &SubtitleShortcutSettings::default(), &state)
                .unwrap_err();
        assert!(error.starts_with(shortcut_conflict_prefix()));
        assert!(error.contains("语音输入 · 主快捷键"));
        assert!(error.contains("单击切换"));
    }

    #[test]
    fn same_combo_with_different_dictation_triggers_is_valid() {
        let state = RuntimeState::default();
        let dictation = DictationSettings {
            key_code: String::new(),
            profiles: vec![
                profile("toggle", "F9", ShortcutTriggerMode::Toggle),
                profile("hold", "F9", ShortcutTriggerMode::PressHold),
            ],
            ..Default::default()
        };
        assert!(validate_shortcut_settings(
            &dictation,
            &SubtitleShortcutSettings::default(),
            &state,
        )
        .is_ok());
    }

    #[test]
    fn target_contract_is_tagged_and_uses_profile_id() {
        let value = serde_json::to_value(ShortcutTarget::DictationProfile {
            profile_id: "profile-id".into(),
        })
        .unwrap();
        assert_eq!(
            value,
            serde_json::json!({"kind":"dictationProfile","profileId":"profile-id"})
        );
    }

    #[test]
    fn updating_disabled_profile_preserves_disabled_state() {
        let mut item = profile("profile", "F9", ShortcutTriggerMode::Toggle);
        item.enabled = false;
        let mut dictation = DictationSettings {
            key_code: String::new(),
            profiles: vec![item],
            ..Default::default()
        };
        apply_binding_update(
            &mut dictation,
            &mut SubtitleShortcutSettings::default(),
            &ShortcutTarget::DictationProfile {
                profile_id: "profile".into(),
            },
            ShortcutBindingInput {
                key_code: "F10".into(),
                ctrl: false,
                shift: true,
                alt: false,
                meta: false,
                caps_lock: false,
                trigger_mode: ShortcutTriggerMode::PressHold,
            },
        )
        .unwrap();
        let updated = &dictation.profiles[0];
        assert!(!updated.enabled);
        assert_eq!(updated.key_code, "F10");
        assert_eq!(updated.trigger_mode, ShortcutTriggerMode::PressHold);
    }

    #[test]
    fn missing_profile_and_press_hold_subtitles_are_rejected() {
        let mut dictation = DictationSettings {
            key_code: String::new(),
            ..Default::default()
        };
        let binding = ShortcutBindingInput {
            key_code: "F10".into(),
            ctrl: false,
            shift: false,
            alt: false,
            meta: false,
            caps_lock: false,
            trigger_mode: ShortcutTriggerMode::Toggle,
        };
        assert!(apply_binding_update(
            &mut dictation,
            &mut SubtitleShortcutSettings::default(),
            &ShortcutTarget::DictationProfile {
                profile_id: "missing".into(),
            },
            binding.clone(),
        )
        .unwrap_err()
        .contains("已不存在"));

        let mut subtitle_binding = binding;
        subtitle_binding.trigger_mode = ShortcutTriggerMode::PressHold;
        assert!(apply_binding_update(
            &mut dictation,
            &mut SubtitleShortcutSettings::default(),
            &ShortcutTarget::Subtitles,
            subtitle_binding,
        )
        .unwrap_err()
        .contains("仅支持单击切换"));
    }

    #[test]
    fn subtitle_cannot_use_reserved_debug_shortcut() {
        let state = RuntimeState::default();
        let subtitle = SubtitleShortcutSettings {
            key_code: "F8".into(),
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        assert!(validate_shortcut_settings(
            &DictationSettings {
                key_code: String::new(),
                ..Default::default()
            },
            &subtitle,
            &state,
        )
        .unwrap_err()
        .contains("上下文调试"));
    }

    #[test]
    fn reserved_os_shortcuts_and_double_capslock_are_rejected() {
        let state = RuntimeState::default();
        #[cfg(windows)]
        {
            let win_l = DictationSettings {
                key_code: "KeyL".into(),
                meta: true,
                ..Default::default()
            };
            assert!(validate_shortcut_settings(
                &win_l,
                &SubtitleShortcutSettings::default(),
                &state,
            )
            .unwrap_err()
            .contains("Win+L"));

            let cad = DictationSettings {
                key_code: "Delete".into(),
                ctrl: true,
                alt: true,
                ..Default::default()
            };
            assert!(validate_shortcut_settings(
                &cad,
                &SubtitleShortcutSettings::default(),
                &state,
            )
            .unwrap_err()
            .contains("Ctrl+Alt+Delete"));
        }

        #[cfg(not(target_os = "linux"))]
        {
            let double_caps = DictationSettings {
                key_code: "CapsLock".into(),
                caps_lock: true,
                ..Default::default()
            };
            assert!(validate_shortcut_settings(
                &double_caps,
                &SubtitleShortcutSettings::default(),
                &state,
            )
            .unwrap_err()
            .contains("Caps Lock"));
        }

        #[cfg(windows)]
        {
            let caps_t = DictationSettings {
                key_code: "KeyT".into(),
                caps_lock: true,
                ..Default::default()
            };
            assert!(validate_shortcut_settings(
                &caps_t,
                &SubtitleShortcutSettings::default(),
                &state,
            )
            .is_ok());
        }
    }

    #[test]
    fn assistant_shortcuts_conflict_with_existing_and_each_other() {
        let dictation = DictationSettings {
            key_code: "F9".into(),
            ctrl: true,
            shift: false,
            ..Default::default()
        };
        let mut assistant = crate::application::assistant::AssistantShortcutSettings::default();
        assistant.translate_speech = crate::application::assistant::AssistantShortcut {
            key_code: "F9".into(),
            ctrl: true,
            ..Default::default()
        };
        assert!(validate_assistant_shortcuts(
            &dictation,
            &SubtitleShortcutSettings::default(),
            &assistant,
        )
        .unwrap_err()
        .contains("主快捷键"));

        assistant.translate_speech.key_code = "F10".into();
        assistant.ask = assistant.translate_speech.clone();
        assert!(validate_assistant_shortcuts(
            &DictationSettings {
                key_code: String::new(),
                ..Default::default()
            },
            &SubtitleShortcutSettings::default(),
            &assistant,
        )
        .unwrap_err()
        .contains("智能助手"));
    }

    /// 助手快捷键注册是全有全无的，一条解析失败三条都不生效。启动时这个失败原本
    /// 只写进 release 版根本没有的控制台，而快捷键设置页照旧按配置把三条显示成
    /// 已绑定——用户按了没反应，也没有任何线索。目录必须把失败原因带出去。
    #[test]
    fn assistant_catalog_reports_a_failed_registration() {
        let assistant = crate::application::assistant::AssistantShortcutSettings {
            translate_speech: crate::application::assistant::AssistantShortcut {
                key_code: "F10".into(),
                ctrl: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let dictation = DictationSettings {
            key_code: "F9".into(),
            ..Default::default()
        };

        let items = collect_all_shortcut_bindings_with(
            &dictation,
            &SubtitleShortcutSettings::default(),
            &assistant,
            Some("注册智能助手快捷键 Control+F10 失败：已被占用"),
        );
        let assistant_item = items
            .iter()
            .find(|item| matches!(item.target, ShortcutTarget::Assistant { .. }) && item.enabled)
            .expect("已绑定的助手快捷键必须出现在目录里");
        assert!(assistant_item
            .registration_error
            .as_deref()
            .is_some_and(|error| error.contains("已被占用")));

        // 听写/字幕不受助手注册失败影响。
        let dictation_item = items
            .iter()
            .find(|item| matches!(item.target, ShortcutTarget::DictationMain))
            .expect("听写主快捷键必须出现在目录里");
        assert_eq!(dictation_item.registration_error, None);

        // 未绑定的助手项不该报错。
        assert!(items
            .iter()
            .filter(|item| matches!(item.target, ShortcutTarget::Assistant { .. }) && !item.enabled)
            .all(|item| item.registration_error.is_none()));

        // 注册成功时干干净净。
        let clean = collect_all_shortcut_bindings_with(
            &dictation,
            &SubtitleShortcutSettings::default(),
            &assistant,
            None,
        );
        assert!(clean.iter().all(|item| item.registration_error.is_none()));
    }

    #[test]
    fn assistant_catalog_exposes_persisted_trigger_mode() {
        let mut assistant = crate::application::assistant::AssistantShortcutSettings::default();
        assistant.edit_selection = crate::application::assistant::AssistantShortcut {
            key_code: "F10".into(),
            trigger_mode: ShortcutTriggerMode::PressHold,
            ..Default::default()
        };
        let items = collect_all_shortcut_bindings(
            &DictationSettings {
                key_code: String::new(),
                ..Default::default()
            },
            &SubtitleShortcutSettings::default(),
            &assistant,
        );
        let item = items
            .iter()
            .find(|item| {
                item.target
                    == (ShortcutTarget::Assistant {
                        action: crate::application::assistant::AssistantAction::EditSelection,
                    })
            })
            .expect("assistant shortcut");
        assert_eq!(item.trigger_mode, ShortcutTriggerMode::PressHold);
        assert!(item.trigger_mode_editable);
    }

    /// 鼠标侧键只有 Windows 低级钩子与 macOS 原生事件 tap 能捕获；Linux KGlobalAccel 无鼠标键接口。
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn extra_dictation_shortcuts_support_mouse_side_buttons_and_detect_conflicts() {
        let state = RuntimeState::default();
        let dictation = DictationSettings {
            key_code: "CapsLock".into(),
            press_hold_mode: false,
            extra_shortcuts: vec![
                ExtraDictationShortcut {
                    id: "extra-1".into(),
                    key_code: "MouseX1".into(),
                    trigger_mode: ShortcutTriggerMode::PressHold,
                    ..Default::default()
                },
                ExtraDictationShortcut {
                    id: "extra-2".into(),
                    key_code: "MouseX2".into(),
                    trigger_mode: ShortcutTriggerMode::Toggle,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(validate_shortcut_settings(
            &dictation,
            &SubtitleShortcutSettings::default(),
            &state,
        )
        .is_ok());

        let items = collect_shortcut_bindings(&dictation, &SubtitleShortcutSettings::default());
        assert!(items.iter().any(|item| {
            item.target
                == ShortcutTarget::DictationExtra {
                    shortcut_id: "extra-1".into(),
                }
                && item.key_code == "MouseX1"
                && item.trigger_mode == ShortcutTriggerMode::PressHold
        }));

        // 与主快捷键相同按键和触发方式时必须报冲突
        let conflicted = DictationSettings {
            key_code: "CapsLock".into(),
            press_hold_mode: false,
            extra_shortcuts: vec![ExtraDictationShortcut {
                id: "dup".into(),
                key_code: "CapsLock".into(),
                trigger_mode: ShortcutTriggerMode::Toggle,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(validate_shortcut_settings(
            &conflicted,
            &SubtitleShortcutSettings::default(),
            &state,
        )
        .is_err());
    }
}
