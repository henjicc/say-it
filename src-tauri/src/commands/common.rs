use crate::prelude::*;
use crate::state::*;
use tauri_plugin_opener::OpenerExt;

pub(crate) fn validate_http_external_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("仅支持打开合法的 http 或 https 链接".to_string());
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|_| "仅支持打开合法的 http 或 https 链接".to_string())?;
    if !matches!(parsed.scheme(), "https" | "http") || parsed.host_str().is_none() {
        return Err("仅支持打开 http 或 https 链接".to_string());
    }
    Ok(parsed.into())
}

#[tauri::command]
pub(crate) fn open_external_link(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let validated = validate_http_external_url(&url)?;
    open_external_url(&app, &validated)
}

/// 麦克风权限是否已被用户拒绝。被拒后系统不再弹授权，界面据此给出打开系统设置的入口。
#[tauri::command]
pub(crate) fn microphone_permission_denied() -> bool {
    #[cfg(target_os = "macos")]
    {
        crate::macos_native::microphone_authorization()
            == crate::macos_native::MicrophoneAuthorization::Denied
    }
    #[cfg(windows)]
    {
        crate::desktop::microphone_privacy_denied()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        false
    }
}

/// 打开系统设置里对应的隐私授权页：microphone、screen-recording、input-monitoring。
#[tauri::command]
pub(crate) fn open_privacy_settings(app: tauri::AppHandle, kind: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let pane = match kind.as_str() {
            "microphone" => "Privacy_Microphone",
            "screen-recording" => {
                crate::macos_native::request_screen_capture();
                "Privacy_ScreenCapture"
            }
            "input-monitoring" => {
                crate::macos_native::request_input_monitoring();
                "Privacy_ListenEvent"
            }
            _ => return Err(format!("未知的隐私设置：{kind}")),
        };
        app.opener()
            .open_url(
                format!("x-apple.systempreferences:com.apple.preference.security?{pane}"),
                None::<&str>,
            )
            .map_err(|err| format!("打开系统设置失败：{err}"))
    }
    #[cfg(windows)]
    {
        if kind != "microphone" {
            return Err(format!("未知的隐私设置：{kind}"));
        }
        app.opener()
            .open_url("ms-settings:privacy-microphone", None::<&str>)
            .map_err(|err| format!("打开系统设置失败：{err}"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (app, kind);
        Err("当前平台没有单独的隐私设置页".into())
    }
}

fn open_external_url(app: &tauri::AppHandle, url: &str) -> Result<(), String> {
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|err| format!("打开浏览器失败：{err}"))
}

pub(crate) fn read_provider_settings(state: &RuntimeState) -> Result<ProviderSettings, String> {
    state
        .providers
        .lock()
        .map_err(|_| "Provider settings lock failed".to_string())
        .map(|v| normalize_settings(v.clone()))
}

/// 只为宿主内置执行链构造带密钥的短生命周期 profile。插件 profile 永不回灌 secret，
/// QuickJS 只能通过受 provider + scope 限制的 RuntimeContext 短生命周期读取本地加密凭据。
pub(crate) fn provider_profile_for_execution(
    state: &RuntimeState,
    provider_id: &str,
) -> Result<ProviderProfile, String> {
    let settings = read_provider_settings(state)?;
    let mut profile = find_profile(&settings, provider_id)
        .cloned()
        .ok_or_else(|| format!("供应商 {provider_id} 不存在"))?;
    if profile.kind.starts_with("plugin:")
        || profile.kind.starts_with("model-pack:")
        || crate::providers::acp::is_acp_provider(&profile)
    {
        return Ok(profile);
    }
    for field in config_fields_for(&profile)
        .into_iter()
        .filter(|field| field.secret)
    {
        let key = crate::providers::credential_store::key_for_profile(&profile, &field.key)?;
        if let Some(value) = state.credentials.get(&key)? {
            let config = profile
                .config
                .as_object_mut()
                .ok_or_else(|| "供应商配置格式异常".to_string())?;
            config.insert(field.key, value.into());
        }
    }
    Ok(profile)
}

pub(crate) fn resolve_provider_id(
    state: &RuntimeState,
    capability: &str,
    provider_id: Option<String>,
) -> Result<String, String> {
    let settings = read_provider_settings(state)?;
    let selected = provider_id
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default_provider_id(&settings, capability));
    if !has_capability(&settings, &selected, capability) {
        return Err(format!("供应商 {selected} 不支持 {capability}"));
    }
    Ok(selected)
}

pub(crate) fn provider_settings_response(
    settings: ProviderSettings,
    credentials: Option<&crate::providers::credential_store::CredentialStoreHandle>,
) -> ProviderSettingsResponse {
    let profiles = settings
        .profiles
        .iter()
        .filter(|profile| {
            profile.kind != crate::providers::apple_speech::PROVIDER_KIND
                || crate::providers::apple_speech::runtime_available()
        })
        .map(|profile| {
            let fields = config_fields_for(profile);
            let configured_secrets = fields
                .iter()
                .filter(|field| field.secret)
                .filter(|field| {
                    credentials.is_some_and(|credentials| {
                        crate::providers::credential_store::key_for_profile(profile, &field.key)
                            .and_then(|key| credentials.get(&key))
                            .is_ok_and(|value| value.is_some_and(|value| !value.trim().is_empty()))
                    })
                })
                .map(|field| field.key.clone())
                .collect::<Vec<_>>();
            let has_key = !configured_secrets.is_empty();
            let configured = if profile.kind == crate::providers::apple_speech::PROVIDER_KIND {
                crate::providers::apple_speech::status().available
            } else if crate::providers::acp::is_acp_provider(profile) {
                crate::providers::acp::acp_profile_ready(profile)
            } else {
                has_key
            };
            ProviderListItem {
                keep_loaded: profile.keep_loaded,
                id: profile.id.clone(),
                kind: profile.kind.clone(),
                display_name: profile.display_name.clone(),
                auth_kind: profile.auth_kind.clone(),
                capabilities: profile.capabilities.clone(),
                enabled: profile.enabled,
                is_default_asr: profile.id == settings.defaults.asr,
                effective_capabilities: profile
                    .capabilities
                    .iter()
                    .filter(|capability| default_provider_id(&settings, capability) == profile.id)
                    .cloned()
                    .collect(),
                config_fields: fields,
                actions: actions_for(profile),
                status: Some(ProviderStatus {
                    has_api_key: Some(has_key),
                    configured: Some(configured),
                    configured_secrets,
                }),
                config: sanitized_config(profile),
            }
        })
        .collect::<Vec<_>>();
    ProviderSettingsResponse {
        profiles,
        defaults: settings.defaults,
    }
}
