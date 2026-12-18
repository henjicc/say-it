use crate::commands::common::provider_settings_response;
use crate::persistence::save_persisted_state_with_overrides;
use crate::providers::apple_speech::PROVIDER_ID as APPLE_SPEECH_PROVIDER_ID;
use crate::providers::credential_store::{key_for_profile, CredentialStoreHandle};
use crate::providers::plugin::PluginRegistry;
use crate::providers::{
    config_fields_for, default_provider_id, find_profile, llm_models_from_config,
    normalize_settings, registry, resolve_catalog_provider_id, ProviderProfile, ProviderSettings,
    ProviderSettingsResponse, PPOCR_MODEL_ID, PPOCR_PROVIDER_ID, SYSTEM_OCR_PROVIDER_ID,
};
use crate::state::RuntimeState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

pub(crate) const EXECUTION_MODE_CHANGED_EVENT: &str = "execution-mode-changed";
/// 串行化跨入口（主窗口、悬浮球、托盘）的运行模式切换，避免并发快照互相覆盖。
static EXECUTION_MODE_SWITCH_LOCK: Mutex<()> = Mutex::new(());
static NEXT_SWITCH_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ExecutionMode {
    #[default]
    Custom,
    Local,
    Cloud,
}

impl ExecutionMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Custom => "custom",
            Self::Local => "local",
            Self::Cloud => "cloud",
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "custom" => Some(Self::Custom),
            "local" => Some(Self::Local),
            "cloud" => Some(Self::Cloud),
            _ => None,
        }
    }
}

/// 每个运行模式独立记忆的一组模型槽位快照，切换模式时保存当前槽位并还原目标槽位。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ExecutionModeSnapshot {
    pub(crate) dictation_asr_model: Option<String>,
    pub(crate) subtitle_asr_model: Option<String>,
    pub(crate) transcription_model: Option<String>,
    pub(crate) ocr_model: Option<String>,
    pub(crate) default_llm_provider_id: Option<String>,
    pub(crate) default_llm_model: Option<String>,
    pub(crate) smart_llm_provider_id: Option<String>,
    pub(crate) smart_llm_model: Option<String>,
    pub(crate) subtitle_optimize_provider_id: Option<String>,
    pub(crate) subtitle_optimize_model: Option<String>,
    pub(crate) assistant_edit_provider_id: Option<String>,
    pub(crate) assistant_edit_model: Option<String>,
    pub(crate) assistant_ask_provider_id: Option<String>,
    pub(crate) assistant_ask_model: Option<String>,
    pub(crate) translation_engine: Option<String>,
    pub(crate) translation_model: Option<String>,
    pub(crate) translation_llm_provider_id: Option<String>,
    pub(crate) translation_llm_model: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ExecutionModePrefs {
    pub(crate) mode: ExecutionMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) custom: Option<ExecutionModeSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) local: Option<ExecutionModeSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) cloud: Option<ExecutionModeSnapshot>,
}

impl ExecutionModePrefs {
    fn slot(&self, mode: ExecutionMode) -> Option<&ExecutionModeSnapshot> {
        match mode {
            ExecutionMode::Custom => self.custom.as_ref(),
            ExecutionMode::Local => self.local.as_ref(),
            ExecutionMode::Cloud => self.cloud.as_ref(),
        }
    }

    fn slot_mut(&mut self, mode: ExecutionMode) -> &mut Option<ExecutionModeSnapshot> {
        match mode {
            ExecutionMode::Custom => &mut self.custom,
            ExecutionMode::Local => &mut self.local,
            ExecutionMode::Cloud => &mut self.cloud,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExecutionModeWarnings {
    pub(crate) missing_local_asr: bool,
    pub(crate) missing_local_llm: bool,
    pub(crate) missing_cloud_asr: bool,
    pub(crate) missing_cloud_llm: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExecutionModeSwitchResponse {
    pub(crate) switch_id: u64,
    pub(crate) mode: ExecutionMode,
    pub(crate) settings: crate::application::settings::AppSettings,
    pub(crate) providers: ProviderSettingsResponse,
    pub(crate) warnings: ExecutionModeWarnings,
}

pub(crate) fn default_execution_mode_prefs_value() -> Value {
    serde_json::to_value(ExecutionModePrefs::default())
        .expect("default execution mode prefs must serialize")
}

pub(crate) fn prefs_from_value(value: &Value) -> ExecutionModePrefs {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

pub(crate) fn current_mode(state: &RuntimeState) -> ExecutionMode {
    state
        .app_settings
        .lock()
        .map(|settings| prefs_from_value(&settings.execution_mode_prefs).mode)
        .unwrap_or_default()
}

pub(crate) fn is_local_only(state: &RuntimeState) -> bool {
    current_mode(state) == ExecutionMode::Local
}

/// 判断识别模型是否属于本机离线模型（含模型包与 macOS 内置 Apple Speech）。
pub(crate) fn is_local_asr_model_for_mode(state: &RuntimeState, model: &str) -> bool {
    if crate::commands::asr::is_local_asr_model(state, model) {
        return true;
    }
    #[cfg(target_os = "macos")]
    if crate::providers::registry::model_info(model)
        .is_some_and(|info| info.provider_id == APPLE_SPEECH_PROVIDER_ID)
    {
        return true;
    }
    false
}

pub(crate) fn ensure_online_data_allowed_for_mode(
    mode: ExecutionMode,
    feature: &str,
) -> Result<(), String> {
    if mode == ExecutionMode::Local {
        return Err(match crate::i18n::current() {
            crate::i18n::Locale::En => format!(
                "Local Only mode blocked the online request for \"{feature}\" to keep your data on device. Install a local model or switch to Custom / Cloud Only mode."
            ),
            crate::i18n::Locale::ZhHant => format!(
                "目前處於「純本機」模式，已攔截「{feature}」的線上請求以確保資料不上傳。請安裝對應的本機模型，或切回「自訂 / 純雲端」模式。"
            ),
            crate::i18n::Locale::ZhHans => format!(
                "当前处于「纯本地」模式，已拦截「{feature}」的在线请求以确保数据不上传。请安装对应的本地模型，或切回「自定义 / 纯云端」模式。"
            ),
        });
    }
    Ok(())
}

/// 纯本地模式硬拦截：阻止任何会上传用户语音、文字、屏幕内容或词库的在线调用。
pub(crate) fn ensure_online_data_allowed(state: &RuntimeState, feature: &str) -> Result<(), String> {
    ensure_online_data_allowed_for_mode(current_mode(state), feature)
}

fn non_empty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn ensure_object(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = json!({});
    }
    value.as_object_mut().expect("value ensured to be object")
}

fn set_opt_string(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(value) = value {
        map.insert(key.into(), Value::String(value.to_string()));
    }
}

fn is_local_provider_profile(profile: &ProviderProfile) -> bool {
    profile.kind.starts_with("model-pack:")
        || profile.kind == APPLE_SPEECH_PROVIDER_ID
        || profile.kind == crate::providers::apple_speech::PROVIDER_KIND
        || profile.kind == SYSTEM_OCR_PROVIDER_ID
        || profile.kind == PPOCR_PROVIDER_ID
        || profile.capabilities.iter().any(|cap| cap == "polish")
}

fn is_provider_ready_for(
    profile: &ProviderProfile,
    credentials: &CredentialStoreHandle,
    capability: &str,
) -> bool {
    if !profile.enabled || !profile.capabilities.iter().any(|cap| cap == capability) {
        return false;
    }
    if profile.auth_kind == "none" {
        return true;
    }
    if crate::providers::acp::is_acp_provider(profile) {
        return crate::providers::acp::acp_profile_ready(profile);
    }
    let fields = config_fields_for(profile);
    let secrets: Vec<_> = fields.into_iter().filter(|field| field.secret).collect();
    if secrets.is_empty() {
        return true;
    }
    let scoped: Vec<_> = secrets
        .iter()
        .filter(|field| field.capability.as_deref() == Some(capability))
        .collect();
    let candidates: Vec<_> = if !scoped.is_empty() {
        scoped
    } else {
        let unscoped: Vec<_> = secrets
            .iter()
            .filter(|field| field.capability.is_none())
            .collect();
        if !unscoped.is_empty() {
            unscoped
        } else {
            secrets.iter().collect()
        }
    };
    candidates.into_iter().any(|field| {
        key_for_profile(profile, &field.key)
            .ok()
            .and_then(|key| credentials.get(&key).ok().flatten())
            .is_some_and(|secret| !secret.trim().is_empty())
    })
}

fn is_model_visible_on_profile(profile: &ProviderProfile, model_id: &str, shown_by_default: bool) -> bool {
    profile
        .config
        .get("modelVisibility")
        .and_then(Value::as_object)
        .and_then(|map| map.get(model_id))
        .and_then(Value::as_bool)
        .unwrap_or(shown_by_default)
}

fn is_ready_local_asr_model(
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    model_id: &str,
    scene: &str,
) -> bool {
    let model_id = model_id.trim();
    if model_id.is_empty() {
        return false;
    }
    if let Some(info) = registry.model(model_id) {
        if registry.local_model_for_model(model_id).is_some()
            && info.scenes.iter().any(|s| s == scene)
            && find_profile(providers, &info.provider_id).is_some_and(|p| p.enabled)
        {
            return true;
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(info) = registry::model_info(model_id) {
        if info.provider_id == APPLE_SPEECH_PROVIDER_ID
            && info.scenes.iter().any(|s| s == scene)
            && find_profile(providers, APPLE_SPEECH_PROVIDER_ID).is_some_and(|p| p.enabled)
        {
            return true;
        }
    }
    false
}

fn pick_local_asr_model(
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    remembered: Option<&str>,
    scene: &str,
    prefer_realtime: bool,
) -> Option<String> {
    if let Some(model) = remembered.filter(|id| is_ready_local_asr_model(registry, providers, id, scene)) {
        return Some(model.to_string());
    }
    let mut candidates: Vec<&registry::ModelInfo> = registry
        .models()
        .filter(|info| {
            registry.local_model_for_model(&info.id).is_some()
                && info.scenes.iter().any(|s| s == scene)
                && find_profile(providers, &info.provider_id).is_some_and(|p| p.enabled)
        })
        .collect();
    candidates.sort_by_key(|info| {
        let is_default = if prefer_realtime {
            info.is_default_realtime
        } else {
            info.is_default_file
        };
        (!is_default, info.id.as_str())
    });
    if let Some(best) = candidates.first() {
        return Some(best.id.clone());
    }
    #[cfg(target_os = "macos")]
    if prefer_realtime
        && find_profile(providers, APPLE_SPEECH_PROVIDER_ID).is_some_and(|p| p.enabled)
    {
        if let Some(info) = registry::models().iter().find(|info| {
            info.provider_id == APPLE_SPEECH_PROVIDER_ID
                && info.scenes.iter().any(|s| s == scene)
        }) {
            return Some(info.id.clone());
        }
    }
    None
}

fn is_ready_local_polish_provider(
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    provider_id: &str,
) -> bool {
    let provider_id = provider_id.trim();
    if provider_id.is_empty() || provider_id == "default" {
        return false;
    }
    find_profile(providers, provider_id)
        .is_some_and(|profile| profile.enabled && profile.capabilities.iter().any(|c| c == "polish"))
        && registry.polish_model(providers, provider_id).is_some()
}

fn pick_local_polish_provider(
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    remembered: Option<&str>,
) -> Option<String> {
    if let Some(id) = remembered.filter(|id| is_ready_local_polish_provider(registry, providers, id)) {
        return Some(id.to_string());
    }
    providers
        .profiles
        .iter()
        .find(|profile| {
            profile.enabled
                && profile.capabilities.iter().any(|c| c == "polish")
                && registry.polish_model(providers, &profile.id).is_some()
        })
        .map(|profile| profile.id.clone())
}

fn is_ready_local_ocr_model(model_id: &str) -> bool {
    let normalized = model_id.trim();
    normalized == PPOCR_MODEL_ID
        || (cfg!(target_os = "macos")
            && matches!(normalized, "system-ocr" | "system" | "builtin-apple-vision"))
}

fn is_ready_cloud_asr_model(
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    credentials: &CredentialStoreHandle,
    model_id: &str,
    scene: &str,
) -> bool {
    let model_id = model_id.trim();
    if model_id.is_empty() {
        return false;
    }
    if let Some(info) = registry::model_info(model_id) {
        if info.provider_id == APPLE_SPEECH_PROVIDER_ID || !info.scenes.iter().any(|s| s == scene) {
            return false;
        }
        let pid = resolve_catalog_provider_id(providers, &info.provider_id);
        return find_profile(providers, &pid).is_some_and(|profile| {
            !is_local_provider_profile(profile)
                && is_provider_ready_for(profile, credentials, "asr")
        });
    }
    if let Some(info) = registry.model(model_id) {
        if registry.local_model_for_model(model_id).is_some()
            || !info.scenes.iter().any(|s| s == scene)
        {
            return false;
        }
        return find_profile(providers, &info.provider_id).is_some_and(|profile| {
            !is_local_provider_profile(profile)
                && is_provider_ready_for(profile, credentials, "asr")
        });
    }
    false
}

fn pick_cloud_asr_model(
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    credentials: &CredentialStoreHandle,
    remembered: Option<&str>,
    scene: &str,
    prefer_realtime: bool,
) -> Option<String> {
    if let Some(model) =
        remembered.filter(|id| is_ready_cloud_asr_model(registry, providers, credentials, id, scene))
    {
        return Some(model.to_string());
    }
    let mut candidates: Vec<(bool, bool, String)> = Vec::new();
    for info in registry::models() {
        if info.provider_id == APPLE_SPEECH_PROVIDER_ID || !info.scenes.iter().any(|s| s == scene) {
            continue;
        }
        let pid = resolve_catalog_provider_id(providers, &info.provider_id);
        let Some(profile) = find_profile(providers, &pid) else {
            continue;
        };
        if is_local_provider_profile(profile) || !is_provider_ready_for(profile, credentials, "asr") {
            continue;
        }
        let visible = is_model_visible_on_profile(
            profile,
            &info.id,
            info.shown_by_default.unwrap_or(true),
        );
        let is_default = if prefer_realtime {
            info.is_default_realtime
        } else {
            info.is_default_file
        };
        candidates.push((!visible, !is_default, info.id.clone()));
    }
    for info in registry.models() {
        if registry.local_model_for_model(&info.id).is_some()
            || !info.scenes.iter().any(|s| s == scene)
        {
            continue;
        }
        let Some(profile) = find_profile(providers, &info.provider_id) else {
            continue;
        };
        if is_local_provider_profile(profile) || !is_provider_ready_for(profile, credentials, "asr") {
            continue;
        }
        let visible = is_model_visible_on_profile(
            profile,
            &info.id,
            info.shown_by_default.unwrap_or(true),
        );
        let is_default = if prefer_realtime {
            info.is_default_realtime
        } else {
            info.is_default_file
        };
        candidates.push((!visible, !is_default, info.id.clone()));
    }
    candidates.sort();
    candidates.into_iter().next().map(|(_, _, id)| id)
}

fn default_model_for_cloud_llm(profile: &ProviderProfile) -> Option<String> {
    if let Some(model) = non_empty_str(profile.config.get("model")) {
        return Some(model);
    }
    llm_models_from_config(&profile.config)
        .into_iter()
        .map(|entry| entry.name)
        .find(|name| !name.trim().is_empty())
}

fn is_ready_cloud_llm(
    providers: &ProviderSettings,
    credentials: &CredentialStoreHandle,
    provider_id: &str,
    allow_acp: bool,
) -> Option<(String, String)> {
    let provider_id = provider_id.trim();
    if provider_id.is_empty() || provider_id == "default" {
        return None;
    }
    let profile = find_profile(providers, provider_id)?;
    if is_local_provider_profile(profile)
        || (!allow_acp && crate::providers::acp::is_acp_provider(profile))
        || !is_provider_ready_for(profile, credentials, "llm")
    {
        return None;
    }
    let model = default_model_for_cloud_llm(profile)?;
    Some((profile.id.clone(), model))
}

fn pick_cloud_llm(
    providers: &ProviderSettings,
    credentials: &CredentialStoreHandle,
    remembered_provider: Option<&str>,
    remembered_model: Option<&str>,
    allow_acp: bool,
) -> Option<(String, String)> {
    if let Some(pid) = remembered_provider {
        if let Some((resolved_pid, fallback_model)) =
            is_ready_cloud_llm(providers, credentials, pid, allow_acp)
        {
            let model = remembered_model
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_string)
                .unwrap_or(fallback_model);
            return Some((resolved_pid, model));
        }
    }
    let current_default = default_provider_id(providers, "llm");
    if let Some(pair) = is_ready_cloud_llm(providers, credentials, &current_default, allow_acp) {
        return Some(pair);
    }
    providers.profiles.iter().find_map(|profile| {
        if is_local_provider_profile(profile)
            || (!allow_acp && crate::providers::acp::is_acp_provider(profile))
            || !is_provider_ready_for(profile, credentials, "llm")
        {
            return None;
        }
        let model = default_model_for_cloud_llm(profile)?;
        Some((profile.id.clone(), model))
    })
}

fn is_ready_cloud_translation_model(
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    credentials: &CredentialStoreHandle,
    model_id: &str,
) -> bool {
    let model_id = model_id.trim();
    if model_id.is_empty() || model_id == "none" {
        return false;
    }
    let provider_id = registry
        .provider_id_for_model(model_id)
        .or_else(|| registry::builtin_translation_model(model_id).map(|info| info.provider_id.clone()));
    let Some(provider_id) = provider_id else {
        return false;
    };
    find_profile(providers, &provider_id).is_some_and(|profile| {
        !is_local_provider_profile(profile)
            && is_provider_ready_for(profile, credentials, "translation")
    })
}

fn capture_snapshot(
    settings: &crate::application::settings::AppSettings,
    providers: &ProviderSettings,
) -> ExecutionModeSnapshot {
    let default_asr_id = default_provider_id(providers, "asr");
    let transcription_model = find_profile(providers, &default_asr_id)
        .and_then(|profile| profile.config.get("transcription"))
        .and_then(|t| t.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| Some(registry::default_file_model().to_string()));

    let default_llm_id = default_provider_id(providers, "llm");
    let default_llm_provider_id = (!default_llm_id.is_empty()).then_some(default_llm_id.clone());
    let default_llm_model = find_profile(providers, &default_llm_id)
        .and_then(|profile| non_empty_str(profile.config.get("model")));

    let assistant_edit = settings.assistant_prefs.get("editSelection");
    let assistant_ask = settings.assistant_prefs.get("ask");
    let default_rt = registry::default_realtime_model().to_string();

    ExecutionModeSnapshot {
        dictation_asr_model: non_empty_str(settings.dictation_prefs.get("asrModel"))
            .or_else(|| Some(default_rt.clone())),
        subtitle_asr_model: non_empty_str(settings.subtitle_prefs.get("asrModel"))
            .or(Some(default_rt)),
        transcription_model,
        ocr_model: non_empty_str(settings.dictation_prefs.get("activeAppContextOcrModel"))
            .or_else(|| Some(PPOCR_MODEL_ID.to_string())),
        default_llm_provider_id,
        default_llm_model,
        smart_llm_provider_id: non_empty_str(settings.dictation_prefs.get("smartLlmProviderId"))
            .or_else(|| Some("default".to_string())),
        smart_llm_model: Some(
            non_empty_str(settings.dictation_prefs.get("smartLlmModel")).unwrap_or_default(),
        ),
        subtitle_optimize_provider_id: non_empty_str(
            settings.transcription_prefs.get("aiOptimizeProviderId"),
        )
        .or_else(|| Some("default".to_string())),
        subtitle_optimize_model: Some(
            non_empty_str(settings.transcription_prefs.get("aiOptimizeModel")).unwrap_or_default(),
        ),
        assistant_edit_provider_id: non_empty_str(
            assistant_edit.and_then(|v| v.get("llmProviderId")),
        )
        .or_else(|| Some("default".to_string())),
        assistant_edit_model: Some(
            non_empty_str(assistant_edit.and_then(|v| v.get("llmModel"))).unwrap_or_default(),
        ),
        assistant_ask_provider_id: non_empty_str(
            assistant_ask.and_then(|v| v.get("llmProviderId")),
        )
        .or_else(|| Some("default".to_string())),
        assistant_ask_model: Some(
            non_empty_str(assistant_ask.and_then(|v| v.get("llmModel"))).unwrap_or_default(),
        ),
        translation_engine: non_empty_str(settings.translation_prefs.get("engine"))
            .or_else(|| Some("llm".to_string())),
        translation_model: Some(
            non_empty_str(settings.translation_prefs.get("model")).unwrap_or_default(),
        ),
        translation_llm_provider_id: non_empty_str(settings.translation_prefs.get("llmProviderId"))
            .or_else(|| Some("default".to_string())),
        translation_llm_model: Some(
            non_empty_str(settings.translation_prefs.get("llmModel")).unwrap_or_default(),
        ),
    }
}

fn apply_snapshot_fields(
    settings: &mut crate::application::settings::AppSettings,
    providers: &mut ProviderSettings,
    snapshot: &ExecutionModeSnapshot,
) {
    {
        let dict = ensure_object(&mut settings.dictation_prefs);
        set_opt_string(dict, "asrModel", snapshot.dictation_asr_model.as_deref());
        if let Some(ocr_model) = snapshot.ocr_model.as_deref() {
            dict.insert(
                "activeAppContextOcrModel".into(),
                Value::String(ocr_model.to_string()),
            );
            dict.insert(
                "activeAppContextOcrEngine".into(),
                Value::String(
                    if ocr_model == PPOCR_MODEL_ID {
                        "ppocr"
                    } else {
                        "system"
                    }
                    .into(),
                ),
            );
        }
        if let Some(pid) = snapshot.smart_llm_provider_id.as_deref() {
            dict.insert("smartLlmProviderId".into(), Value::String(pid.to_string()));
            dict.insert(
                "smartLlmModel".into(),
                Value::String(snapshot.smart_llm_model.clone().unwrap_or_default()),
            );
        }
    }
    {
        let subs = ensure_object(&mut settings.subtitle_prefs);
        set_opt_string(subs, "asrModel", snapshot.subtitle_asr_model.as_deref());
    }
    if let Some(model) = snapshot.transcription_model.as_deref() {
        let default_asr_id = default_provider_id(providers, "asr");
        if let Some(profile) = providers
            .profiles
            .iter_mut()
            .find(|p| p.id == default_asr_id)
        {
            let config = ensure_object(&mut profile.config);
            let trans = config
                .entry("transcription")
                .or_insert_with(|| json!({}));
            ensure_object(trans).insert("model".into(), Value::String(model.to_string()));
        }
    }
    if let Some(pid) = snapshot.default_llm_provider_id.as_deref() {
        if find_profile(providers, pid)
            .is_some_and(|p| p.enabled && p.capabilities.iter().any(|c| c == "llm"))
        {
            providers.defaults.llm = pid.to_string();
            if let Some(model) = snapshot.default_llm_model.as_deref() {
                if let Some(profile) = providers.profiles.iter_mut().find(|p| p.id == pid) {
                    ensure_object(&mut profile.config)
                        .insert("model".into(), Value::String(model.to_string()));
                }
            }
        }
    }
    if let Some(pid) = snapshot.subtitle_optimize_provider_id.as_deref() {
        let trans = ensure_object(&mut settings.transcription_prefs);
        trans.insert("aiOptimizeProviderId".into(), Value::String(pid.to_string()));
        trans.insert(
            "aiOptimizeModel".into(),
            Value::String(snapshot.subtitle_optimize_model.clone().unwrap_or_default()),
        );
    }
    {
        let assistant = ensure_object(&mut settings.assistant_prefs);
        if let Some(pid) = snapshot.assistant_edit_provider_id.as_deref() {
            let edit = assistant
                .entry("editSelection")
                .or_insert_with(|| json!({}));
            let map = ensure_object(edit);
            map.insert("llmProviderId".into(), Value::String(pid.to_string()));
            map.insert(
                "llmModel".into(),
                Value::String(snapshot.assistant_edit_model.clone().unwrap_or_default()),
            );
        }
        if let Some(pid) = snapshot.assistant_ask_provider_id.as_deref() {
            let ask = assistant.entry("ask").or_insert_with(|| json!({}));
            let map = ensure_object(ask);
            map.insert("llmProviderId".into(), Value::String(pid.to_string()));
            map.insert(
                "llmModel".into(),
                Value::String(snapshot.assistant_ask_model.clone().unwrap_or_default()),
            );
        }
    }
    {
        let tr = ensure_object(&mut settings.translation_prefs);
        set_opt_string(tr, "engine", snapshot.translation_engine.as_deref());
        if let Some(model) = snapshot.translation_model.as_deref() {
            tr.insert("model".into(), Value::String(model.to_string()));
        }
        if let Some(pid) = snapshot.translation_llm_provider_id.as_deref() {
            tr.insert("llmProviderId".into(), Value::String(pid.to_string()));
            tr.insert(
                "llmModel".into(),
                Value::String(snapshot.translation_llm_model.clone().unwrap_or_default()),
            );
        }
    }
}

fn build_local_target_snapshot(
    remembered: Option<&ExecutionModeSnapshot>,
    registry: &PluginRegistry,
    providers: &ProviderSettings,
) -> (ExecutionModeSnapshot, ExecutionModeWarnings) {
    let mut warnings = ExecutionModeWarnings::default();
    let remembered_dictation = remembered.and_then(|s| s.dictation_asr_model.as_deref());
    let dictation_asr = remembered_dictation
        .filter(|id| {
            is_ready_local_asr_model(registry, providers, id, "dictationRealtime")
                || is_ready_local_asr_model(registry, providers, id, "dictationFile")
        })
        .map(str::to_string)
        .or_else(|| pick_local_asr_model(registry, providers, None, "dictationRealtime", true))
        .or_else(|| pick_local_asr_model(registry, providers, None, "dictationFile", false));
    let subtitle_asr = pick_local_asr_model(
        registry,
        providers,
        remembered
            .and_then(|s| s.subtitle_asr_model.as_deref())
            .or(dictation_asr.as_deref()),
        "subtitles",
        true,
    );
    let transcription_asr = pick_local_asr_model(
        registry,
        providers,
        remembered.and_then(|s| s.transcription_model.as_deref()),
        "transcription",
        false,
    );
    if dictation_asr.is_none() {
        warnings.missing_local_asr = true;
    }

    let ocr_model = remembered
        .and_then(|s| s.ocr_model.as_deref())
        .filter(|id| is_ready_local_ocr_model(id))
        .unwrap_or(PPOCR_MODEL_ID)
        .to_string();

    let default_local_polish = pick_local_polish_provider(
        registry,
        providers,
        remembered.and_then(|s| s.smart_llm_provider_id.as_deref()),
    );
    if default_local_polish.is_none() {
        warnings.missing_local_llm = true;
    }
    let pick_polish_slot = |slot_rem: Option<&str>| {
        pick_local_polish_provider(registry, providers, slot_rem)
            .or_else(|| default_local_polish.clone())
    };
    let smart_pid = pick_polish_slot(remembered.and_then(|s| s.smart_llm_provider_id.as_deref()));
    let sub_opt_pid =
        pick_polish_slot(remembered.and_then(|s| s.subtitle_optimize_provider_id.as_deref()));
    let edit_pid =
        pick_polish_slot(remembered.and_then(|s| s.assistant_edit_provider_id.as_deref()));
    let tr_pid =
        pick_polish_slot(remembered.and_then(|s| s.translation_llm_provider_id.as_deref()));

    let snapshot = ExecutionModeSnapshot {
        dictation_asr_model: dictation_asr,
        subtitle_asr_model: subtitle_asr,
        transcription_model: transcription_asr,
        ocr_model: Some(ocr_model),
        default_llm_provider_id: None,
        default_llm_model: None,
        smart_llm_provider_id: smart_pid,
        smart_llm_model: Some(String::new()),
        subtitle_optimize_provider_id: sub_opt_pid,
        subtitle_optimize_model: Some(String::new()),
        assistant_edit_provider_id: edit_pid,
        assistant_edit_model: Some(String::new()),
        assistant_ask_provider_id: None,
        assistant_ask_model: None,
        translation_engine: Some("llm".into()),
        translation_model: Some(String::new()),
        translation_llm_provider_id: tr_pid,
        translation_llm_model: Some(String::new()),
    };
    (snapshot, warnings)
}

fn build_cloud_target_snapshot(
    remembered: Option<&ExecutionModeSnapshot>,
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    credentials: &CredentialStoreHandle,
) -> (ExecutionModeSnapshot, ExecutionModeWarnings) {
    let mut warnings = ExecutionModeWarnings::default();
    let remembered_dictation = remembered.and_then(|s| s.dictation_asr_model.as_deref());
    let dictation_asr = remembered_dictation
        .filter(|id| {
            is_ready_cloud_asr_model(registry, providers, credentials, id, "dictationRealtime")
                || is_ready_cloud_asr_model(registry, providers, credentials, id, "dictationFile")
        })
        .map(str::to_string)
        .or_else(|| {
            pick_cloud_asr_model(registry, providers, credentials, None, "dictationRealtime", true)
        })
        .or_else(|| {
            pick_cloud_asr_model(registry, providers, credentials, None, "dictationFile", false)
        });
    let subtitle_asr = pick_cloud_asr_model(
        registry,
        providers,
        credentials,
        remembered
            .and_then(|s| s.subtitle_asr_model.as_deref())
            .or(dictation_asr.as_deref()),
        "subtitles",
        true,
    );
    let transcription_asr = pick_cloud_asr_model(
        registry,
        providers,
        credentials,
        remembered.and_then(|s| s.transcription_model.as_deref()),
        "transcription",
        false,
    );
    if dictation_asr.is_none() {
        warnings.missing_cloud_asr = true;
    }

    let default_llm = pick_cloud_llm(
        providers,
        credentials,
        remembered.and_then(|s| s.default_llm_provider_id.as_deref()),
        remembered.and_then(|s| s.default_llm_model.as_deref()),
        true,
    );
    if default_llm.is_none() {
        warnings.missing_cloud_llm = true;
    }
    let default_llm_is_acp = default_llm
        .as_ref()
        .and_then(|(pid, _)| find_profile(providers, pid))
        .is_some_and(crate::providers::acp::is_acp_provider);
    let fallback_non_acp_llm = if default_llm_is_acp {
        pick_cloud_llm(providers, credentials, None, None, false)
    } else {
        None
    };

    let pick_llm_slot = |rem_pid: Option<&str>,
                         rem_model: Option<&str>,
                         allow_acp: bool|
     -> (Option<String>, Option<String>) {
        if let Some(pid) = rem_pid {
            if pid == "default" {
                if allow_acp || !default_llm_is_acp {
                    return (Some("default".into()), Some(String::new()));
                }
            } else if let Some((resolved_pid, fallback_model)) =
                is_ready_cloud_llm(providers, credentials, pid, allow_acp)
            {
                let model = rem_model
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_string)
                    .unwrap_or(fallback_model);
                return (Some(resolved_pid), Some(model));
            }
        }
        if !allow_acp && default_llm_is_acp {
            return match &fallback_non_acp_llm {
                Some((pid, model)) => (Some(pid.clone()), Some(model.clone())),
                None => (None, None),
            };
        }
        if default_llm.is_some() {
            (Some("default".into()), Some(String::new()))
        } else {
            (None, None)
        }
    };

    let (smart_pid, smart_model) = pick_llm_slot(
        remembered.and_then(|s| s.smart_llm_provider_id.as_deref()),
        remembered.and_then(|s| s.smart_llm_model.as_deref()),
        true,
    );
    let (sub_opt_pid, sub_opt_model) = pick_llm_slot(
        remembered.and_then(|s| s.subtitle_optimize_provider_id.as_deref()),
        remembered.and_then(|s| s.subtitle_optimize_model.as_deref()),
        false,
    );
    let (edit_pid, edit_model) = pick_llm_slot(
        remembered.and_then(|s| s.assistant_edit_provider_id.as_deref()),
        remembered.and_then(|s| s.assistant_edit_model.as_deref()),
        true,
    );
    let (ask_pid, ask_model) = pick_llm_slot(
        remembered.and_then(|s| s.assistant_ask_provider_id.as_deref()),
        remembered.and_then(|s| s.assistant_ask_model.as_deref()),
        true,
    );

    let (tr_engine, tr_model, tr_llm_pid, tr_llm_model) =
        if remembered.and_then(|s| s.translation_engine.as_deref()) == Some("dedicated")
            && remembered
                .and_then(|s| s.translation_model.as_deref())
                .is_some_and(|m| is_ready_cloud_translation_model(registry, providers, credentials, m))
        {
            (
                Some("dedicated".into()),
                remembered.and_then(|s| s.translation_model.clone()),
                None,
                None,
            )
        } else {
            let (pid, model) = pick_llm_slot(
                remembered.and_then(|s| s.translation_llm_provider_id.as_deref()),
                remembered.and_then(|s| s.translation_llm_model.as_deref()),
                false,
            );
            (Some("llm".into()), Some(String::new()), pid, model)
        };

    let snapshot = ExecutionModeSnapshot {
        dictation_asr_model: dictation_asr,
        subtitle_asr_model: subtitle_asr,
        transcription_model: transcription_asr,
        ocr_model: remembered.and_then(|s| s.ocr_model.clone()),
        default_llm_provider_id: default_llm.as_ref().map(|(pid, _)| pid.clone()),
        default_llm_model: default_llm.as_ref().map(|(_, m)| m.clone()),
        smart_llm_provider_id: smart_pid,
        smart_llm_model: smart_model,
        subtitle_optimize_provider_id: sub_opt_pid,
        subtitle_optimize_model: sub_opt_model,
        assistant_edit_provider_id: edit_pid,
        assistant_edit_model: edit_model,
        assistant_ask_provider_id: ask_pid,
        assistant_ask_model: ask_model,
        translation_engine: tr_engine,
        translation_model: tr_model,
        translation_llm_provider_id: tr_llm_pid,
        translation_llm_model: tr_llm_model,
    };
    (snapshot, warnings)
}

/// 纯函数切换逻辑：把当前模式槽位写入快照，再计算并应用目标模式的槽位。
pub(crate) fn apply_mode_switch(
    settings: &mut crate::application::settings::AppSettings,
    providers: &mut ProviderSettings,
    registry: &PluginRegistry,
    credentials: &CredentialStoreHandle,
    target_mode: ExecutionMode,
) -> ExecutionModeWarnings {
    let mut mode_prefs = prefs_from_value(&settings.execution_mode_prefs);
    let current = mode_prefs.mode;
    if current == target_mode {
        return compute_warnings(target_mode, registry, providers, credentials);
    }

    *mode_prefs.slot_mut(current) = Some(capture_snapshot(settings, providers));
    mode_prefs.mode = target_mode;

    let (target_snapshot, warnings) = match target_mode {
        ExecutionMode::Custom => (
            mode_prefs.slot(ExecutionMode::Custom).cloned(),
            ExecutionModeWarnings::default(),
        ),
        ExecutionMode::Local => {
            let (snap, warnings) = build_local_target_snapshot(
                mode_prefs.slot(ExecutionMode::Local),
                registry,
                providers,
            );
            (Some(snap), warnings)
        }
        ExecutionMode::Cloud => {
            let (snap, warnings) = build_cloud_target_snapshot(
                mode_prefs.slot(ExecutionMode::Cloud),
                registry,
                providers,
                credentials,
            );
            (Some(snap), warnings)
        }
    };

    if let Some(snapshot) = target_snapshot.as_ref() {
        apply_snapshot_fields(settings, providers, snapshot);
    }
    if target_mode == ExecutionMode::Local {
        // 纯本地模式清掉翻译输入可能残留的 ACP 覆盖，确保全部链路走本地模型。
        if let Some(ts) = settings
            .assistant_prefs
            .as_object_mut()
            .and_then(|obj| obj.get_mut("translateSpeech"))
            .and_then(Value::as_object_mut)
        {
            ts.insert("llmProviderId".into(), Value::String("default".into()));
            ts.insert("llmModel".into(), Value::String(String::new()));
        }
    }
    settings.execution_mode_prefs =
        serde_json::to_value(mode_prefs).expect("execution mode prefs must serialize");
    warnings
}

fn compute_warnings(
    mode: ExecutionMode,
    registry: &PluginRegistry,
    providers: &ProviderSettings,
    credentials: &CredentialStoreHandle,
) -> ExecutionModeWarnings {
    match mode {
        ExecutionMode::Custom => ExecutionModeWarnings::default(),
        ExecutionMode::Local => {
            build_local_target_snapshot(None, registry, providers).1
        }
        ExecutionMode::Cloud => {
            build_cloud_target_snapshot(None, registry, providers, credentials).1
        }
    }
}

/// 切换全局运行模式的唯一入口（供主窗口、悬浮球右键面板与系统托盘共同调用）。
pub(crate) fn switch_execution_mode(
    app: &AppHandle,
    target_mode: ExecutionMode,
) -> Result<ExecutionModeSwitchResponse, String> {
    let _switch_guard = EXECUTION_MODE_SWITCH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = app.state::<RuntimeState>();
    let prev_settings = state
        .app_settings
        .lock()
        .map_err(|_| "应用配置锁失败".to_string())?
        .clone();
    let prev_subtitle_asr = non_empty_str(prev_settings.subtitle_prefs.get("asrModel"));
    let prev_providers = normalize_settings(
        state
            .providers
            .lock()
            .map_err(|_| "供应商配置锁失败".to_string())?
            .clone(),
    );
    let mut next_settings = prev_settings;
    let mut next_providers = prev_providers;

    let warnings = {
        let registry = state
            .plugin_registry
            .lock()
            .map_err(|_| "插件注册表锁失败".to_string())?;
        apply_mode_switch(
            &mut next_settings,
            &mut next_providers,
            &registry,
            &state.credentials,
            target_mode,
        )
    };

    // 先原子落盘，成功后再同步提交内存中的两份状态，避免并发失败或撕裂视图。
    save_persisted_state_with_overrides(app, &state, Some(&next_settings), Some(&next_providers))?;
    {
        let mut app_guard = state
            .app_settings
            .lock()
            .map_err(|_| "应用配置锁失败".to_string())?;
        let mut prov_guard = state
            .providers
            .lock()
            .map_err(|_| "供应商配置锁失败".to_string())?;
        *app_guard = next_settings.clone();
        *prov_guard = next_providers.clone();
    }

    if target_mode == ExecutionMode::Local
        && crate::application::subtitles::is_running(&state)
        && !prev_subtitle_asr
            .as_deref()
            .is_some_and(|model| is_local_asr_model_for_mode(&state, model))
    {
        crate::application::subtitles::request_stop_if_running(app.clone());
    }
    if target_mode == ExecutionMode::Local {
        crate::application::live_interpret::request_stop_if_running(app.clone());
    }

    let _ = crate::application::plugin_management::sync_resident_models(app, &state);
    crate::desktop::floating_orb::sync_execution_mode(app, target_mode);
    crate::desktop::tray_menu::refresh_now(app);

    let providers_response = provider_settings_response(next_providers, Some(&state.credentials));
    let response = ExecutionModeSwitchResponse {
        switch_id: NEXT_SWITCH_ID.fetch_add(1, Ordering::Relaxed),
        mode: target_mode,
        settings: next_settings,
        providers: providers_response,
        warnings,
    };
    let _ = app.emit(EXECUTION_MODE_CHANGED_EVENT, &response);
    Ok(response)
}

#[tauri::command]
pub(crate) fn set_execution_mode(
    app: AppHandle,
    mode: ExecutionMode,
    _state: State<'_, RuntimeState>,
) -> Result<ExecutionModeSwitchResponse, String> {
    switch_execution_mode(&app, mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::settings::AppSettings;
    use crate::providers::credential_store::{
        CredentialKey, CredentialStore, CredentialStoreHandle,
    };
    use crate::providers::plugin::load_registry_from;
    use std::collections::HashMap;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct TempTestDir(PathBuf);

    impl TempTestDir {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .join(format!("sayit-exec-mode-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct MemoryCredentials(Mutex<HashMap<String, String>>);

    impl CredentialStore for MemoryCredentials {
        fn get(&self, key: &CredentialKey) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(&format!("{key:?}")).cloned())
        }
        fn set(&self, key: &CredentialKey, value: &str) -> Result<(), String> {
            self.0
                .lock()
                .unwrap()
                .insert(format!("{key:?}"), value.to_string());
            Ok(())
        }
        fn delete(&self, key: &CredentialKey) -> Result<(), String> {
            self.0.lock().unwrap().remove(&format!("{key:?}"));
            Ok(())
        }
    }

    fn memory_credentials() -> CredentialStoreHandle {
        CredentialStoreHandle::from_store(Arc::new(MemoryCredentials::default()))
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(bytes))
    }

    fn write_test_local_packs(root: &std::path::Path) -> (PluginRegistry, ProviderSettings) {
        let plugins_root = root.join("plugins");
        let models_root = root.join("models");
        let asr_id = "official.sherpa-sensevoice-small";
        let asr_dir = plugins_root.join(asr_id);
        let asr_model_dir = models_root.join(asr_id);
        fs::create_dir_all(&asr_dir).unwrap();
        fs::create_dir_all(&asr_model_dir).unwrap();
        let model_bytes = b"stub-model";
        let tokens_bytes = b"a";
        let vad_bytes = b"vad";
        fs::write(asr_model_dir.join("model.onnx"), model_bytes).unwrap();
        fs::write(asr_model_dir.join("tokens.txt"), tokens_bytes).unwrap();
        fs::write(asr_model_dir.join("silero_vad.onnx"), vad_bytes).unwrap();
        fs::write(
            asr_dir.join("manifest.json"),
            serde_json::to_vec(&json!({
                "apiVersion": 5,
                "id": asr_id,
                "name": "SenseVoice 本地",
                "version": "1.0.0",
                "provider": {
                    "id": "local-sensevoice",
                    "displayName": "SenseVoice 本地",
                    "authKind": "none",
                    "capabilities": ["asr"],
                    "config": {}
                },
                "source": { "namespace": asr_id },
                "capabilities": [],
                "models": [
                    {
                        "id": "sensevoice-local",
                        "label": "SenseVoice 离线",
                        "providerId": "local-sensevoice",
                        "category": "realtime",
                        "protocol": "local-sherpa-offline",
                        "supportsVocabulary": false,
                        "supportsAlignmentTimestamps": false,
                        "emitsPartialResults": true,
                        "scenes": ["dictationRealtime", "subtitles"],
                        "isDefaultRealtime": true,
                        "isDefaultFile": false
                    },
                    {
                        "id": "sensevoice-local-file",
                        "label": "SenseVoice 文件离线",
                        "providerId": "local-sensevoice",
                        "category": "file",
                        "protocol": "local-sherpa-offline",
                        "supportsVocabulary": false,
                        "supportsAlignmentTimestamps": true,
                        "emitsPartialResults": false,
                        "scenes": ["dictationFile", "transcription"],
                        "isDefaultRealtime": false,
                        "isDefaultFile": true
                    }
                ],
                "runtime": { "kind": "model-pack" },
                "modelPack": {
                    "engine": "sherpa-onnx-offline",
                    "files": [
                        { "path": "model.onnx", "sizeBytes": model_bytes.len(), "sha256": sha256_hex(model_bytes) },
                        { "path": "tokens.txt", "sizeBytes": tokens_bytes.len(), "sha256": sha256_hex(tokens_bytes) },
                        { "path": "silero_vad.onnx", "sizeBytes": vad_bytes.len(), "sha256": sha256_hex(vad_bytes) }
                    ],
                    "params": {
                        "model": "model.onnx",
                        "tokens": "tokens.txt",
                        "vadModel": "silero_vad.onnx"
                    }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let polish_id = "official.llama-polish-4b";
        let polish_dir = plugins_root.join(polish_id);
        let polish_model_dir = models_root.join(polish_id);
        fs::create_dir_all(&polish_dir).unwrap();
        fs::create_dir_all(&polish_model_dir).unwrap();
        let gguf_bytes = b"gguf";
        fs::write(polish_model_dir.join("model.gguf"), gguf_bytes).unwrap();
        fs::write(
            polish_dir.join("manifest.json"),
            serde_json::to_vec(&json!({
                "apiVersion": 5,
                "id": polish_id,
                "name": "本地润色 4B",
                "version": "2.2.0",
                "provider": {
                    "id": "local-polish-4b",
                    "displayName": "本地润色 4B",
                    "authKind": "none",
                    "capabilities": ["polish"],
                    "config": {}
                },
                "source": { "namespace": polish_id },
                "capabilities": [],
                "models": [],
                "runtime": { "kind": "model-pack" },
                "modelPack": {
                    "engine": "llama-cpp",
                    "files": [
                        { "path": "model.gguf", "sizeBytes": gguf_bytes.len(), "sha256": sha256_hex(gguf_bytes) }
                    ],
                    "params": { "model": "model.gguf" }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let registry = load_registry_from(&plugins_root).unwrap();
        let mut providers = normalize_settings(ProviderSettings::default());
        registry.merge_provider_profiles(&mut providers);
        (registry, providers)
    }

    #[test]
    fn custom_local_cloud_roundtrip_preserves_slots_and_guards_local_data() {
        let dir = TempTestDir::new();
        let (registry, mut providers) = write_test_local_packs(dir.path());
        let credentials = memory_credentials();
        credentials
            .write_verified(&CredentialKey::provider("bailian", "apiKey").unwrap(), "sk-test")
            .unwrap();
        // 配置百炼大模型可用
        if let Some(bailian) = providers.profiles.iter_mut().find(|p| p.id == "bailian") {
            bailian.config["model"] = Value::String("qwen-plus".into());
        }
        providers.defaults.llm = "bailian".into();

        let mut settings = AppSettings::default();
        settings.dictation_prefs = json!({
            "asrModel": "paraformer-realtime-v2",
            "smartLlmProviderId": "default",
            "smartLlmModel": "",
            "activeAppContextOcrModel": PPOCR_MODEL_ID
        });
        settings.subtitle_prefs = json!({ "asrModel": "paraformer-realtime-v2" });

        // 1. Custom -> Local：全部切到本地，同时记住 Custom 混搭
        let local_warnings = apply_mode_switch(
            &mut settings,
            &mut providers,
            &registry,
            &credentials,
            ExecutionMode::Local,
        );
        assert!(!local_warnings.missing_local_asr);
        assert!(!local_warnings.missing_local_llm);
        assert_eq!(settings.dictation_prefs["asrModel"], "sensevoice-local");
        assert_eq!(settings.subtitle_prefs["asrModel"], "sensevoice-local");
        assert_eq!(settings.dictation_prefs["smartLlmProviderId"], "local-polish-4b");
        assert_eq!(settings.translation_prefs["engine"], "llm");
        assert_eq!(settings.translation_prefs["llmProviderId"], "local-polish-4b");

        // 2. 纯本地模式硬拦截在线数据请求
        let err = ensure_online_data_allowed_for_mode(ExecutionMode::Local, "在线大模型处理")
            .unwrap_err();
        assert!(err.contains("纯本地"));
        assert!(ensure_online_data_allowed_for_mode(ExecutionMode::Custom, "在线大模型处理").is_ok());

        // 3. Local -> Cloud：切到已配置密钥的云端模型
        let cloud_warnings = apply_mode_switch(
            &mut settings,
            &mut providers,
            &registry,
            &credentials,
            ExecutionMode::Cloud,
        );
        assert!(!cloud_warnings.missing_cloud_asr);
        assert!(!cloud_warnings.missing_cloud_llm);
        assert_ne!(settings.dictation_prefs["asrModel"], "sensevoice-local");
        assert_eq!(settings.dictation_prefs["smartLlmProviderId"], "default");

        // 4. Cloud -> Custom：完整还原最初的自定义配置
        apply_mode_switch(
            &mut settings,
            &mut providers,
            &registry,
            &credentials,
            ExecutionMode::Custom,
        );
        assert_eq!(settings.dictation_prefs["asrModel"], "paraformer-realtime-v2");
        assert_eq!(settings.subtitle_prefs["asrModel"], "paraformer-realtime-v2");
        assert_eq!(settings.dictation_prefs["smartLlmProviderId"], "default");
    }

    #[test]
    fn default_empty_custom_settings_roundtrip_restores_defaults() {
        let dir = TempTestDir::new();
        let (registry, mut providers) = write_test_local_packs(dir.path());
        let credentials = memory_credentials();
        let mut settings = AppSettings::default();

        // 默认空对象（新装用户）切到纯本地写入 local-polish-4b，再切回自定义必须清回 default。
        apply_mode_switch(
            &mut settings,
            &mut providers,
            &registry,
            &credentials,
            ExecutionMode::Local,
        );
        assert_eq!(settings.dictation_prefs["smartLlmProviderId"], "local-polish-4b");
        assert_eq!(settings.transcription_prefs["aiOptimizeProviderId"], "local-polish-4b");
        assert_eq!(settings.assistant_prefs["editSelection"]["llmProviderId"], "local-polish-4b");
        assert_eq!(settings.translation_prefs["llmProviderId"], "local-polish-4b");

        apply_mode_switch(
            &mut settings,
            &mut providers,
            &registry,
            &credentials,
            ExecutionMode::Custom,
        );
        assert_eq!(settings.dictation_prefs["smartLlmProviderId"], "default");
        assert_eq!(settings.transcription_prefs["aiOptimizeProviderId"], "default");
        assert_eq!(settings.assistant_prefs["editSelection"]["llmProviderId"], "default");
        assert_eq!(settings.translation_prefs["llmProviderId"], "default");
    }

    #[test]
    fn local_mode_reports_missing_models_without_falling_back_to_cloud() {
        let dir = TempTestDir::new();
        let registry = load_registry_from(dir.path()).unwrap();
        let mut providers = normalize_settings(ProviderSettings::default());
        let credentials = memory_credentials();
        credentials
            .write_verified(&CredentialKey::provider("bailian", "apiKey").unwrap(), "sk-test")
            .unwrap();

        let mut settings = AppSettings::default();
        settings.dictation_prefs = json!({
            "asrModel": "paraformer-realtime-v2",
            "smartLlmProviderId": "default",
            "smartLlmModel": ""
        });

        let warnings = apply_mode_switch(
            &mut settings,
            &mut providers,
            &registry,
            &credentials,
            ExecutionMode::Local,
        );
        assert!(warnings.missing_local_llm);
        #[cfg(not(target_os = "macos"))]
        assert!(warnings.missing_local_asr);
        assert_eq!(
            prefs_from_value(&settings.execution_mode_prefs).mode,
            ExecutionMode::Local
        );
    }

    #[test]
    fn cloud_mode_excludes_acp_from_subtitle_slots_even_when_default_llm_is_acp() {
        let dir = TempTestDir::new();
        let registry = load_registry_from(dir.path()).unwrap();
        let mut providers = normalize_settings(ProviderSettings::default());
        providers.profiles.push(ProviderProfile {
            id: "acp-codex-1".into(),
            kind: "acp:codex".into(),
            display_name: "Codex".into(),
            auth_kind: "external".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            keep_loaded: true,
            config: json!({
                "model": "gpt-5.3-codex",
                "acpSnapshot": { "ready": true }
            }),
            config_fields: vec![],
            actions: vec![],
        });
        providers.defaults.llm = "acp-codex-1".into();
        let credentials = memory_credentials();
        credentials
            .write_verified(&CredentialKey::provider("bailian", "apiKey").unwrap(), "sk-test")
            .unwrap();

        let (snapshot, _) = build_cloud_target_snapshot(None, &registry, &providers, &credentials);
        assert_eq!(snapshot.default_llm_provider_id.as_deref(), Some("acp-codex-1"));
        assert_eq!(snapshot.subtitle_optimize_provider_id.as_deref(), Some("bailian"));
        assert_eq!(snapshot.translation_llm_provider_id.as_deref(), Some("bailian"));
    }

    #[test]
    fn cloud_mode_preserves_remembered_dictation_file_asr_model_like_deepseek() {
        let dir = TempTestDir::new();
        let registry = load_registry_from(dir.path()).unwrap();
        let mut providers = normalize_settings(ProviderSettings::default());
        providers.profiles.push(ProviderProfile {
            id: "llm-deepseek".into(),
            kind: "llm:deepseek".into(),
            display_name: "DeepSeek".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into(), "asr".into()],
            enabled: true,
            keep_loaded: false,
            config: json!({ "model": "deepseek-flash" }),
            config_fields: vec![],
            actions: vec![],
        });
        let credentials = memory_credentials();
        credentials
            .write_verified(&CredentialKey::provider("bailian", "apiKey").unwrap(), "sk-bailian")
            .unwrap();
        credentials
            .write_verified(&CredentialKey::provider("llm-deepseek", "apiKey").unwrap(), "sk-deepseek")
            .unwrap();

        let remembered = ExecutionModeSnapshot {
            dictation_asr_model: Some("deepseek-asr".into()),
            ..Default::default()
        };
        let (snapshot, _) =
            build_cloud_target_snapshot(Some(&remembered), &registry, &providers, &credentials);
        assert_eq!(snapshot.dictation_asr_model.as_deref(), Some("deepseek-asr"));
    }
}
