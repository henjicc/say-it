use crate::commands::common::*;
use crate::persistence::save_persisted_state;
use crate::prelude::*;
use crate::providers::credential_store::{key_for_profile, redact_error, CredentialKey};
use crate::state::*;

const LLM_ADAPTERS: &[&str] = &[
    "groq",
    "openai",
    "anthropic",
    "gemini",
    "volcengine",
    "kimi",
    "bigmodel",
    "deepseek",
    "mimo",
    "bailian",
    "minimax",
    "ppio",
    "open_router",
    "custom",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AddLlmProviderRequest {
    adapter: String,
    display_name: String,
    model: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    endpoint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AddAcpProviderRequest {
    preset: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    keep_loaded: Option<bool>,
}

type CredentialJournal = Vec<(CredentialKey, Option<String>)>;

fn rollback_credential_changes(
    state: &RuntimeState,
    journal: &CredentialJournal,
) -> Result<(), String> {
    let secrets = journal
        .iter()
        .filter_map(|(_, previous)| previous.clone())
        .collect::<Vec<_>>();
    let mut errors = Vec::new();
    for (key, previous) in journal.iter().rev() {
        let result = match previous {
            Some(value) => state.credentials.store().set(key, value),
            None => state.credentials.store().delete(key),
        };
        if let Err(error) = result {
            errors.push(error);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(redact_error(
            &format!("恢复本地加密凭据失败：{}", errors.join("；")),
            &secrets,
        ))
    }
}

fn write_credential_changes(
    state: &RuntimeState,
    changes: &[(CredentialKey, String)],
) -> Result<CredentialJournal, String> {
    let secrets = changes
        .iter()
        .map(|(_, value)| value.clone())
        .collect::<Vec<_>>();
    let mut journal = Vec::new();
    for (key, value) in changes {
        let previous = match state.credentials.get(key) {
            Ok(previous) => previous,
            Err(error) => {
                let _ = rollback_credential_changes(state, &journal);
                return Err(redact_error(&error, &secrets));
            }
        };
        if previous.as_deref() == Some(value.as_str()) {
            continue;
        }
        if let Err(error) = state.credentials.write_verified(key, value) {
            let rollback = rollback_credential_changes(state, &journal);
            let error = redact_error(&error, &secrets);
            return match rollback {
                Ok(()) => Err(error),
                Err(rollback) => Err(format!("{error}；{}", redact_error(&rollback, &secrets))),
            };
        }
        journal.push((key.clone(), previous));
    }
    Ok(journal)
}

#[tauri::command]
pub(crate) fn get_session_status(
    state: tauri::State<'_, RuntimeState>,
) -> Result<SessionStatus, String> {
    let providers = read_provider_settings(&state)?;
    Ok(SessionStatus {
        default_asr_provider: providers.defaults.asr,
    })
}

#[tauri::command(async)]
pub(crate) fn list_providers(
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    let settings = read_provider_settings(&state)?;
    let mut response = provider_settings_response(settings, Some(&state.credentials));
    let registry = state
        .plugin_registry
        .lock()
        .map_err(|_| "插件注册表锁失败".to_string())?;
    for provider in &mut response.profiles {
        if !provider.kind.starts_with("plugin:")
            || registry.browser_for_provider(&provider.id).is_none()
        {
            continue;
        }
        let configured = registry
            .runtime_for_provider(&provider.id)?
            .map(|spec| {
                crate::providers::plugin_secrets::load_session(&spec)
                    .map(|session| !session.is_null())
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if let Some(status) = &mut provider.status {
            status.configured = Some(configured);
        }
    }
    Ok(response)
}

#[tauri::command]
pub(crate) fn set_default_provider(
    app: tauri::AppHandle,
    request: SetDefaultProviderRequest,
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    let settings = {
        let mut guard = state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?;
        let mut settings = normalize_settings(guard.clone());
        set_default_provider_value(&mut settings, &request.capability, &request.provider_id)?;
        *guard = settings.clone();
        settings
    };
    save_persisted_state(&app, &state)?;
    Ok(provider_settings_response(
        settings,
        Some(&state.credentials),
    ))
}

#[tauri::command]
pub(crate) fn update_provider_config(
    app: tauri::AppHandle,
    provider_id: String,
    config: Value,
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    let (previous_settings, settings, credential_changes) = {
        let guard = state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?;
        let previous_settings = guard.clone();
        let mut settings = normalize_settings(previous_settings.clone());
        let profile = settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == provider_id)
            .ok_or_else(|| format!("供应商 {provider_id} 不存在"))?;
        let patch = config
            .as_object()
            .ok_or_else(|| "config 必须是 JSON 对象".to_string())?;
        let is_acp = crate::providers::acp::is_acp_provider(profile);
        let secret_fields = crate::providers::secret_config_keys(profile);
        let credential_profile = profile.clone();
        let mut credential_changes = Vec::new();
        let target = profile
            .config
            .as_object_mut()
            .ok_or_else(|| "供应商配置格式异常".to_string())?;
        for (key, value) in patch {
            if is_acp && key == "env" {
                return Err("ACP Agent 不支持在配置中持久化环境变量".to_string());
            }
            if profile.kind == "llm:custom" && key == "endpoint" {
                let endpoint = value
                    .as_str()
                    .ok_or_else(|| "接口地址必须是字符串".to_string())?
                    .trim();
                crate::providers::plugin_runtime::validate_custom_http_endpoint(endpoint)?;
            }
            if secret_fields.contains(key) || crate::providers::is_sensitive_config_key(key) {
                let value = value
                    .as_str()
                    .ok_or_else(|| format!("密钥字段 {key} 必须是字符串"))?
                    .trim();
                if !value.is_empty() {
                    credential_changes.push((
                        key_for_profile(&credential_profile, key)?,
                        value.to_string(),
                    ));
                }
                target.remove(key);
            } else {
                target.insert(key.clone(), value.clone());
            }
        }
        (previous_settings, settings, credential_changes)
    };
    let journal = write_credential_changes(&state, &credential_changes)?;
    match state.providers.lock() {
        Ok(mut guard) => *guard = settings.clone(),
        Err(_) => {
            let rollback = rollback_credential_changes(&state, &journal);
            return match rollback {
                Ok(()) => Err("Provider settings lock failed".into()),
                Err(rollback) => Err(format!("Provider settings lock failed；{rollback}")),
            };
        }
    }
    if let Err(error) = save_persisted_state(&app, &state) {
        if let Ok(mut guard) = state.providers.lock() {
            *guard = previous_settings;
        }
        let rollback = rollback_credential_changes(&state, &journal);
        return match rollback {
            Ok(()) => Err(error),
            Err(rollback) => Err(format!("{error}；{rollback}")),
        };
    }
    if config.get("transcription").is_some() {
        crate::application::plugin_management::sync_resident_models(&app, &state)?;
    }
    if settings
        .profiles
        .iter()
        .find(|p| p.id == provider_id)
        .is_some_and(crate::providers::acp::is_acp_provider)
        && (config.get("command").is_some() || config.get("args").is_some())
    {
        state.acp_runtime.invalidate_provider(&provider_id);
    }
    Ok(provider_settings_response(
        settings,
        Some(&state.credentials),
    ))
}

#[tauri::command]
pub(crate) fn add_llm_provider(
    app: tauri::AppHandle,
    request: AddLlmProviderRequest,
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    let adapter = request.adapter.trim();
    if !LLM_ADAPTERS.contains(&adapter) {
        return Err(format!("不支持的大语言模型适配器：{adapter}"));
    }
    let display_name = request.display_name.trim();
    let model = request.model.trim();
    let api_key = request.api_key.trim();
    if display_name.is_empty() {
        return Err("供应商名称不能为空".to_string());
    }
    if display_name.chars().count() > 80 {
        return Err("供应商名称不能超过 80 个字符".to_string());
    }
    if api_key.is_empty() {
        return Err("API Key 不能为空".to_string());
    }
    let endpoint = request.endpoint.trim();
    if adapter == "custom" {
        crate::providers::plugin_runtime::validate_custom_http_endpoint(endpoint)?;
    }

    let (previous_settings, settings, credential_change) = {
        let guard = state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?;
        let previous_settings = guard.clone();
        let mut settings = normalize_settings(previous_settings.clone());
        let resolved_display_name = if adapter == "custom" {
            resolve_new_custom_provider_name(&settings, display_name)?
        } else {
            display_name.to_string()
        };
        let id = format!("llm-{}", Uuid::new_v4().simple());
        let models = if model.is_empty() {
            Vec::new()
        } else {
            vec![crate::providers::LlmModelConfig::manual(model)]
        };
        let mut capabilities = vec!["llm".to_string()];
        if crate::providers::provider_adapter_supports_builtin_asr(adapter) {
            capabilities.push("asr".to_string());
        }
        let mut profile = ProviderProfile {
            keep_loaded: false,
            id: id.clone(),
            kind: format!("llm:{adapter}"),
            display_name: resolved_display_name,
            auth_kind: "api-key".to_string(),
            capabilities,
            enabled: true,
            config: json!({
                "model": model,
                "endpoint": endpoint,
                "models": models,
            }),
            config_fields: vec![],
            actions: vec![],
        };
        crate::providers::seed_recommended_llm_models(&mut profile);
        settings.profiles.push(profile);
        if settings.defaults.llm.is_empty() {
            settings.defaults.llm = id.clone();
        }
        let key = CredentialKey::provider(&id, "apiKey")?;
        (previous_settings, settings, (key, api_key.to_string()))
    };
    let journal = write_credential_changes(&state, &[credential_change])?;
    match state.providers.lock() {
        Ok(mut guard) => *guard = settings.clone(),
        Err(_) => {
            let rollback = rollback_credential_changes(&state, &journal);
            return match rollback {
                Ok(()) => Err("Provider settings lock failed".into()),
                Err(rollback) => Err(format!("Provider settings lock failed；{rollback}")),
            };
        }
    }
    if let Err(error) = save_persisted_state(&app, &state) {
        if let Ok(mut guard) = state.providers.lock() {
            *guard = previous_settings;
        }
        let rollback = rollback_credential_changes(&state, &journal);
        return match rollback {
            Ok(()) => Err(error),
            Err(rollback) => Err(format!("{error}；{rollback}")),
        };
    }
    Ok(provider_settings_response(
        settings,
        Some(&state.credentials),
    ))
}

#[tauri::command]
pub(crate) fn remove_llm_provider(
    app: tauri::AppHandle,
    provider_id: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    if provider_id == GROQ_LLM_PROVIDER_ID {
        return Err("内置 Groq 配置不能删除".to_string());
    }
    let settings = {
        let mut guard = state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?;
        let mut settings = normalize_settings(guard.clone());
        let profile = find_profile(&settings, &provider_id)
            .ok_or_else(|| format!("供应商 {provider_id} 不存在"))?;
        let is_acp = crate::providers::acp::is_acp_provider(profile);
        if !profile.kind.starts_with("llm:") && !is_acp {
            return Err("只能删除大语言模型或 Agent 供应商".to_string());
        }
        crate::providers::remove_profile_preserving_credentials(&mut settings, &provider_id);
        settings = normalize_settings(settings);
        *guard = settings.clone();
        settings
    };
    state.acp_runtime.invalidate_provider(&provider_id);
    save_persisted_state(&app, &state)?;
    Ok(provider_settings_response(
        settings,
        Some(&state.credentials),
    ))
}

#[tauri::command]
pub(crate) async fn detect_acp_presets() -> Result<Vec<crate::providers::acp::AcpPresetStatus>, String> {
    tokio::task::spawn_blocking(crate::providers::acp::detect_acp_presets)
        .await
        .map_err(|error| format!("检测本地 Agent 环境失败：{error}"))
}

#[tauri::command]
pub(crate) async fn add_acp_provider(
    app: tauri::AppHandle,
    request: AddAcpProviderRequest,
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    let preset = crate::providers::acp::AcpPresetId::from_str(&request.preset)
        .ok_or_else(|| format!("不支持的 Agent 预设：{}", request.preset))?;
    let command = request.command.trim().to_string();
    if preset == crate::providers::acp::AcpPresetId::Custom && command.is_empty() {
        return Err("自定义 Agent 必须填写可执行命令或路径".to_string());
    }
    let display_name = {
        let trimmed = request.display_name.trim();
        if trimmed.is_empty() {
            preset.default_display_name().to_string()
        } else {
            trimmed.to_string()
        }
    };
    let short_id = &Uuid::new_v4().simple().to_string()[..8];
    let id = format!("acp-{}-{short_id}", preset.as_str());
    let args: Vec<String> = request
        .args
        .into_iter()
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect();
    let mut config_obj = serde_json::Map::new();
    if !command.is_empty() {
        config_obj.insert("command".to_string(), json!(command));
    }
    if !args.is_empty() {
        config_obj.insert("args".to_string(), json!(args));
    }
    let mut profile = ProviderProfile {
        keep_loaded: request.keep_loaded.unwrap_or(true),
        id: id.clone(),
        kind: preset.kind().to_string(),
        display_name,
        auth_kind: "external".to_string(),
        capabilities: vec!["llm".to_string()],
        enabled: true,
        config: Value::Object(config_obj),
        config_fields: vec![],
        actions: vec![],
    };

    match state.acp_runtime.probe_profile(&profile).await {
        Ok(probe) => {
            crate::providers::acp::apply_probe_to_profile(&mut profile, &probe)?;
        }
        Err(error) => {
            crate::providers::acp::apply_probe_error_to_profile(&mut profile, &error);
        }
    }

    let (previous_settings, settings) = {
        let mut guard = state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?;
        let previous_settings = guard.clone();
        let mut settings = normalize_settings(previous_settings.clone());
        settings.profiles.push(profile);
        *guard = settings.clone();
        (previous_settings, settings)
    };
    if let Err(error) = save_persisted_state(&app, &state) {
        if let Ok(mut guard) = state.providers.lock() {
            *guard = previous_settings;
        }
        return Err(error);
    }
    Ok(provider_settings_response(
        settings,
        Some(&state.credentials),
    ))
}

#[tauri::command]
pub(crate) async fn probe_acp_provider(
    app: tauri::AppHandle,
    provider_id: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    let profile = {
        let settings = read_provider_settings(&state)?;
        find_profile(&settings, &provider_id)
            .cloned()
            .ok_or_else(|| format!("供应商 {provider_id} 不存在"))?
    };
    if !crate::providers::acp::is_acp_provider(&profile) {
        return Err(format!("{} 不是 ACP Agent 供应商", profile.display_name));
    }
    // 重新探测前回收旧进程，避免用户在终端完成登录后仍命中旧进程里的未登录缓存态。
    state.acp_runtime.invalidate_provider(&provider_id);
    let probe_res = state.acp_runtime.probe_profile(&profile).await;
    let settings = {
        let mut guard = state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?;
        let mut settings = normalize_settings(guard.clone());
        let target = settings
            .profiles
            .iter_mut()
            .find(|item| item.id == provider_id)
            .ok_or_else(|| format!("供应商 {provider_id} 已被删除"))?;
        match &probe_res {
            Ok(probe) => crate::providers::acp::apply_probe_to_profile(target, probe)?,
            Err(error) => crate::providers::acp::apply_probe_error_to_profile(target, error),
        }
        *guard = settings.clone();
        settings
    };
    save_persisted_state(&app, &state)?;
    Ok(provider_settings_response(
        settings,
        Some(&state.credentials),
    ))
}

#[tauri::command]
pub(crate) fn launch_acp_login(
    provider_id: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<String, String> {
    let settings = read_provider_settings(&state)?;
    let profile = find_profile(&settings, &provider_id)
        .ok_or_else(|| format!("供应商 {provider_id} 不存在"))?;
    if !crate::providers::acp::is_acp_provider(profile) {
        return Err(format!("{} 不是 ACP Agent 供应商", profile.display_name));
    }
    crate::providers::acp::launch_acp_login(profile)
}

#[tauri::command]
pub(crate) fn set_provider_keep_loaded(
    app: tauri::AppHandle,
    provider_id: String,
    keep_loaded: bool,
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    let settings = {
        let mut guard = state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?;
        let mut settings = normalize_settings(guard.clone());
        let profile = settings
            .profiles
            .iter_mut()
            .find(|item| item.id == provider_id)
            .ok_or_else(|| format!("供应商 {provider_id} 不存在"))?;
        if !crate::providers::acp::is_acp_provider(profile) {
            return Err(format!("{} 不是 ACP Agent 供应商", profile.display_name));
        }
        profile.keep_loaded = keep_loaded;
        *guard = settings.clone();
        settings
    };
    state
        .acp_runtime
        .set_provider_keep_loaded(&provider_id, keep_loaded);
    save_persisted_state(&app, &state)?;
    Ok(provider_settings_response(
        settings,
        Some(&state.credentials),
    ))
}

const DEFAULT_CUSTOM_LLM_NAMES: &[&str] = &[
    "自定义 OpenAI 兼容接口",
    "自訂 OpenAI 相容介面",
    "Custom OpenAI-Compatible API",
];

fn has_provider_display_name(
    settings: &crate::providers::ProviderSettings,
    name: &str,
    skip_idx: Option<usize>,
) -> bool {
    settings.profiles.iter().enumerate().any(|(idx, item)| {
        skip_idx != Some(idx) && item.display_name.trim().eq_ignore_ascii_case(name)
    })
}

fn resolve_new_custom_provider_name(
    settings: &crate::providers::ProviderSettings,
    raw_name: &str,
) -> Result<String, String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return Err("供应商名称不能为空".to_string());
    }
    if trimmed.chars().count() > 80 {
        return Err("供应商名称不能超过 80 个字符".to_string());
    }
    if !has_provider_display_name(settings, trimmed, None) {
        return Ok(trimmed.to_string());
    }
    // 用户未自定义名称（保持预设默认名）时自动追加序号避免同名无法区分；显式填了重名则拒绝提示。
    if DEFAULT_CUSTOM_LLM_NAMES
        .iter()
        .any(|default_name| default_name.eq_ignore_ascii_case(trimmed))
    {
        for index in 2..=999 {
            let candidate = format!("{trimmed} {index}");
            if !has_provider_display_name(settings, &candidate, None) {
                return Ok(candidate);
            }
        }
    }
    Err(format!("已存在同名服务「{trimmed}」，请换一个名称"))
}

fn apply_provider_rename(
    settings: &mut crate::providers::ProviderSettings,
    provider_id: &str,
    raw_name: &str,
) -> Result<(), String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return Err("服务名称不能为空".to_string());
    }
    if trimmed.chars().count() > 80 {
        return Err("服务名称不能超过 80 个字符".to_string());
    }
    let Some(target_idx) = settings.profiles.iter().position(|p| p.id == provider_id) else {
        return Err(format!("供应商 {provider_id} 不存在"));
    };
    if settings.profiles[target_idx].kind != "llm:custom" {
        return Err("当前服务不支持重命名".to_string());
    }
    if has_provider_display_name(settings, trimmed, Some(target_idx)) {
        return Err(format!("已存在同名服务「{trimmed}」，请换一个名称"));
    }
    settings.profiles[target_idx].display_name = trimmed.to_string();
    Ok(())
}

#[tauri::command]
pub(crate) fn rename_provider(
    app: tauri::AppHandle,
    provider_id: String,
    display_name: String,
    state: tauri::State<'_, RuntimeState>,
) -> Result<ProviderSettingsResponse, String> {
    let (previous_settings, settings) = {
        let mut guard = state
            .providers
            .lock()
            .map_err(|_| "Provider settings lock failed".to_string())?;
        let previous_settings = guard.clone();
        let mut settings = normalize_settings(previous_settings.clone());
        apply_provider_rename(&mut settings, &provider_id, &display_name)?;
        *guard = settings.clone();
        (previous_settings, settings)
    };
    if let Err(error) = save_persisted_state(&app, &state) {
        if let Ok(mut guard) = state.providers.lock() {
            *guard = previous_settings;
        }
        return Err(error);
    }
    Ok(provider_settings_response(
        settings,
        Some(&state.credentials),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_provider_rename_updates_name_and_rejects_duplicates_or_builtins() {
        let mut settings = crate::providers::ProviderSettings::default();
        settings.profiles.push(ProviderProfile {
            keep_loaded: false,
            id: "llm-custom-1".into(),
            kind: "llm:custom".into(),
            display_name: "自定义 OpenAI 兼容接口".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({ "endpoint": "http://192.168.1.5:8000/v1" }),
            config_fields: vec![],
            actions: vec![],
        });
        settings.profiles.push(ProviderProfile {
            keep_loaded: false,
            id: "llm-custom-2".into(),
            kind: "llm:custom".into(),
            display_name: "本机 Ollama".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            config: json!({ "endpoint": "http://127.0.0.1:11434/v1" }),
            config_fields: vec![],
            actions: vec![],
        });

        assert!(apply_provider_rename(&mut settings, "llm-custom-1", "   ").is_err());
        assert!(apply_provider_rename(&mut settings, "llm-custom-1", "本机 ollama").is_err());
        assert!(apply_provider_rename(&mut settings, "bailian", "别名").is_err());
        // 新增自定义服务与重命名保持同一唯一名约束：默认名自动编号，显式重名拒绝。
        assert_eq!(
            resolve_new_custom_provider_name(&settings, "自定义 OpenAI 兼容接口").unwrap(),
            "自定义 OpenAI 兼容接口 2"
        );
        assert!(resolve_new_custom_provider_name(&settings, "本机 OLLAMA").is_err());

        apply_provider_rename(&mut settings, "llm-custom-1", "公司聚合网关").unwrap();
        let renamed = settings
            .profiles
            .iter()
            .find(|p| p.id == "llm-custom-1")
            .unwrap();
        assert_eq!(renamed.display_name, "公司聚合网关");
        assert_eq!(
            renamed.config["endpoint"],
            json!("http://192.168.1.5:8000/v1")
        );
    }
}
