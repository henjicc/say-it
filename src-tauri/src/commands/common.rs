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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AssistantOpenTarget {
    Url(String),
    LocalPath {
        path: std::path::PathBuf,
        /// 可执行/脚本类文件不直接运行，仅在文件管理器中定位高亮。
        reveal_only: bool,
    },
}

fn is_unc_or_device_str(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && matches!(bytes[0], b'\\' | b'/') && matches!(bytes[1], b'\\' | b'/')
}

fn is_unc_or_device_path(path: &std::path::Path) -> bool {
    if is_unc_or_device_str(&path.to_string_lossy()) {
        return true;
    }
    matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(
                prefix.kind(),
                std::path::Prefix::UNC(..)
                    | std::path::Prefix::VerbatimUNC(..)
                    | std::path::Prefix::DeviceNS(..)
            )
    )
}

fn is_safe_relative_subpath(raw: &str) -> bool {
    if raw.is_empty() || is_unc_or_device_str(raw) || is_windows_drive_path(raw) {
        return false;
    }
    if raw.starts_with(['/', '\\']) {
        return false;
    }
    !matches!(
        std::path::Path::new(raw).components().next(),
        Some(std::path::Component::Prefix(_) | std::path::Component::RootDir)
    )
}

fn is_windows_drive_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

fn has_non_drive_url_scheme(s: &str) -> bool {
    let Some(colon) = s.find(':') else {
        return false;
    };
    if colon < 2 {
        return false;
    }
    let scheme = &s[..colon];
    scheme.as_bytes()[0].is_ascii_alphabetic()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn strip_path_line_anchor(raw: &str) -> &str {
    // 剥离 `#L12` / `#L12-L34` 等行号锚点。
    let without_hash = match raw.rfind('#') {
        Some(idx)
            if raw[idx + 1..].starts_with(['L', 'l'])
                || raw[idx + 1..].chars().all(|c| c.is_ascii_digit() || c == '-') =>
        {
            &raw[..idx]
        }
        _ => raw,
    };
    // 剥离尾部 `:12` 或 `:12:34` 行列号，保留 Windows 盘符（index 1）冒号。
    let min_colon = if is_windows_drive_path(without_hash) { 2 } else { 0 };
    let mut cur = without_hash;
    for _ in 0..2 {
        let Some(idx) = cur.rfind(':') else {
            break;
        };
        if idx <= min_colon {
            break;
        }
        let suffix = &cur[idx + 1..];
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            cur = &cur[..idx];
        } else {
            break;
        }
    }
    cur
}

fn expand_home_path(raw: &str) -> Option<std::path::PathBuf> {
    let rest = raw
        .strip_prefix("~/")
        .or_else(|| raw.strip_prefix("~\\"))?;
    if !is_safe_relative_subpath(rest) {
        return None;
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)?;
    Some(home.join(rest))
}

/// 从文件名提取标准化扩展名：先去除 Windows/NTFS 会忽略的尾点与尾空格。
fn normalized_extension(path: &std::path::Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let cleaned = name.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    let dot = cleaned.rfind('.')?;
    if dot == 0 || dot + 1 >= cleaned.len() {
        return None;
    }
    Some(cleaned[dot + 1..].to_ascii_lowercase())
}

fn is_bundle_executable_ext(ext: &str) -> bool {
    matches!(
        ext,
        "app"
            | "workflow"
            | "action"
            | "pkg"
            | "mpkg"
            | "bundle"
            | "prefpane"
            | "kext"
            | "plugin"
            | "xpc"
            | "appex"
    )
}

fn is_dangerous_file_ext(ext: &str) -> bool {
    is_bundle_executable_ext(ext)
        || matches!(
            ext,
            "exe"
                | "bat"
                | "cmd"
                | "com"
                | "msi"
                | "msp"
                | "msix"
                | "msixbundle"
                | "appx"
                | "appxbundle"
                | "appref-ms"
                | "ps1"
                | "psm1"
                | "vbs"
                | "vbe"
                | "js"
                | "jse"
                | "wsf"
                | "wsh"
                | "scr"
                | "pif"
                | "hta"
                | "lnk"
                | "url"
                | "scf"
                | "msc"
                | "jar"
                | "chm"
                | "reg"
                | "inf"
                | "cpl"
                | "settingcontent-ms"
                | "library-ms"
                | "searchconnector-ms"
                | "command"
                | "terminal"
                | "tool"
                | "webloc"
                | "inetloc"
                | "sh"
                | "csh"
                | "zsh"
                | "dmg"
                | "scpt"
                | "scptd"
                | "applescript"
                | "osascript"
        )
}

fn has_ntfs_ads(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.contains(':'))
}

fn check_single_path_reveal_only(path: &std::path::Path) -> bool {
    if has_ntfs_ads(path) {
        return true;
    }
    // macOS `.app` / `.workflow` 等 bundle 在文件系统上是目录，必须先于 `is_dir()` 拦截。
    if let Some(ext) = normalized_extension(path) {
        if is_bundle_executable_ext(&ext) {
            return true;
        }
        if !path.is_dir() && is_dangerous_file_ext(&ext) {
            return true;
        }
    }
    #[cfg(unix)]
    if let Ok(meta) = std::fs::metadata(path) {
        use std::os::unix::fs::PermissionsExt;
        if meta.is_file() && (meta.permissions().mode() & 0o111) != 0 {
            return true;
        }
    }
    false
}

fn should_reveal_instead_of_open(path: &std::path::Path) -> bool {
    if check_single_path_reveal_only(path) {
        return true;
    }
    // 对符号链接或 Windows 尾点/尾空格别名，同时校验规范化后的真实目标。
    if let Ok(canonical) = std::fs::canonicalize(path) {
        if check_single_path_reveal_only(&canonical) {
            return true;
        }
    }
    false
}

pub(crate) fn resolve_assistant_open_target(
    raw: &str,
    base_dir: Option<&std::path::Path>,
) -> Result<AssistantOpenTarget, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("链接或路径无效".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return validate_http_external_url(trimmed).map(AssistantOpenTarget::Url);
    }
    if lower.starts_with("file://") {
        let stripped = trimmed.split(['#', '?']).next().unwrap_or(trimmed);
        let parsed = url::Url::parse(stripped).map_err(|_| "无效的 file:// 路径".to_string())?;
        if let Some(host) = parsed.host_str() {
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return Err("不支持打开远程网络共享路径".to_string());
            }
        }
        let path = parsed
            .to_file_path()
            .map_err(|_| "无法解析本地文件路径".to_string())?;
        if is_unc_or_device_path(&path) || !path.exists() {
            return Err("目标文件或目录不存在".to_string());
        }
        let reveal_only = should_reveal_instead_of_open(&path);
        return Ok(AssistantOpenTarget::LocalPath { path, reveal_only });
    }
    if is_unc_or_device_str(trimmed) {
        return Err("不支持打开远程网络共享路径".to_string());
    }
    let stripped = strip_path_line_anchor(trimmed);
    // 先剥离行号后缀再检查 scheme，避免 `notes.md:42` / `Cargo.toml:10:5` 被误判为未知协议。
    if has_non_drive_url_scheme(stripped) {
        return Err("仅支持打开网页链接或本地文件路径".to_string());
    }
    let mut candidates = Vec::with_capacity(2);
    candidates.push(trimmed);
    if stripped != trimmed && !stripped.is_empty() {
        candidates.push(stripped);
    }
    for candidate in candidates {
        if is_unc_or_device_str(candidate) {
            continue;
        }
        let resolved = if let Some(expanded) = expand_home_path(candidate) {
            Some(expanded)
        } else if is_windows_drive_path(candidate) || candidate.starts_with('/') {
            Some(std::path::PathBuf::from(candidate))
        } else if let Some(dir) = base_dir {
            if !is_unc_or_device_path(dir) && is_safe_relative_subpath(candidate) {
                Some(dir.join(candidate))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(path) = resolved {
            if !is_unc_or_device_path(&path) && path.exists() {
                let reveal_only = should_reveal_instead_of_open(&path);
                return Ok(AssistantOpenTarget::LocalPath { path, reveal_only });
            }
        }
    }
    Err("目标文件或目录不存在".to_string())
}

pub(crate) fn open_assistant_link(
    app: &tauri::AppHandle,
    raw: &str,
    base_dir: Option<&std::path::Path>,
) -> Result<(), String> {
    match resolve_assistant_open_target(raw, base_dir)? {
        AssistantOpenTarget::Url(url) => open_external_url(app, &url),
        AssistantOpenTarget::LocalPath { path, reveal_only } => {
            if reveal_only {
                return app
                    .opener()
                    .reveal_item_in_dir(&path)
                    .map_err(|err| format!("定位本地文件失败：{err}"));
            }
            if app
                .opener()
                .open_path(path.to_string_lossy(), None::<&str>)
                .is_err()
            {
                app.opener()
                    .reveal_item_in_dir(&path)
                    .map_err(|err| format!("打开本地路径失败：{err}"))?;
            }
            Ok(())
        }
    }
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

/// 打开系统设置里对应的隐私授权页：accessibility、microphone、screen-recording、input-monitoring。
pub(crate) fn open_privacy_settings_inner(app: &tauri::AppHandle, kind: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let (pane, helper_kind) = match kind {
            "microphone" => ("Privacy_Microphone", None),
            "accessibility" => {
                if crate::macos_native::prepare_accessibility_permission(false).is_ok() {
                    crate::macos_native::hide_permission_drag_helper();
                    return Ok(());
                }
                // 先清掉升级后可能残留的旧 cdhash 僵尸授权，再把当前二进制重新注册进系统设置列表。
                crate::macos_native::reset_stale_accessibility_tcc();
                let granted = crate::macos_native::prepare_accessibility_permission(true).is_ok();
                (
                    "Privacy_Accessibility",
                    (!granted).then_some(crate::macos_native::MacPermissionHelperKind::Accessibility),
                )
            }
            "screen-recording" => {
                crate::macos_native::request_screen_capture();
                let granted = crate::macos_native::context_ocr_permissions(false).screen_recording;
                (
                    "Privacy_ScreenCapture",
                    (!granted).then_some(crate::macos_native::MacPermissionHelperKind::ScreenRecording),
                )
            }
            "input-monitoring" => {
                crate::macos_native::request_input_monitoring();
                let granted = crate::macos_native::input_monitoring_granted();
                (
                    "Privacy_ListenEvent",
                    (!granted).then_some(crate::macos_native::MacPermissionHelperKind::InputMonitoring),
                )
            }
            _ => return Err(format!("未知的隐私设置：{kind}")),
        };
        app.opener()
            .open_url(
                format!("x-apple.systempreferences:com.apple.preference.security?{pane}"),
                None::<&str>,
            )
            .map_err(|err| format!("打开系统设置失败：{err}"))?;
        if let Some(helper) = helper_kind {
            crate::macos_native::show_permission_drag_helper(app, helper);
        } else {
            crate::macos_native::hide_permission_drag_helper();
        }
        Ok(())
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

#[tauri::command(async)]
pub(crate) fn open_privacy_settings(app: tauri::AppHandle, kind: String) -> Result<(), String> {
    open_privacy_settings_inner(&app, &kind)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_http_urls_and_local_paths_while_blocking_unsafe_schemes_and_unc() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-open-link-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let doc = dir.join("notes.md");
        let script = dir.join("run.ps1");
        let app_bundle = dir.join("Demo.app");
        std::fs::write(&doc, "# hello").unwrap();
        std::fs::write(&script, "Write-Host 1").unwrap();
        let _ = std::fs::create_dir_all(&app_bundle);

        assert_eq!(
            resolve_assistant_open_target("https://example.com/path?q=1", None),
            Ok(AssistantOpenTarget::Url("https://example.com/path?q=1".into()))
        );
        // 裸绝对路径 + 行号后缀。
        let with_line = format!("{}:42:3", doc.display());
        assert_eq!(
            resolve_assistant_open_target(&with_line, None),
            Ok(AssistantOpenTarget::LocalPath {
                path: doc.clone(),
                reveal_only: false,
            })
        );
        // 带行号的相对路径不得被误判为非法 URL scheme。
        assert_eq!(
            resolve_assistant_open_target("notes.md:42:3", Some(&dir)),
            Ok(AssistantOpenTarget::LocalPath {
                path: doc.clone(),
                reveal_only: false,
            })
        );
        // file:// URL + #L 锚点。
        let file_url = format!("{}#L10-L20", url::Url::from_file_path(&doc).unwrap());
        assert_eq!(
            resolve_assistant_open_target(&file_url, None),
            Ok(AssistantOpenTarget::LocalPath {
                path: doc.clone(),
                reveal_only: false,
            })
        );
        // 相对路径按工作目录解析，脚本类文件与 macOS `.app` bundle 目录均仅定位不直接执行。
        assert_eq!(
            resolve_assistant_open_target("run.ps1", Some(&dir)),
            Ok(AssistantOpenTarget::LocalPath {
                path: script.clone(),
                reveal_only: true,
            })
        );
        assert_eq!(
            resolve_assistant_open_target(&app_bundle.to_string_lossy(), None),
            Ok(AssistantOpenTarget::LocalPath {
                path: app_bundle.clone(),
                reveal_only: true,
            })
        );
        // Windows 尾点/尾空格别名无法绕过可执行文件拦截。
        let trailing_dot_script = format!("{}.", script.display());
        assert!(matches!(
            resolve_assistant_open_target(&trailing_dot_script, None),
            Ok(AssistantOpenTarget::LocalPath { reveal_only: true, .. }) | Err(_)
        ));
        // 普通目录直接打开。
        assert_eq!(
            resolve_assistant_open_target(&dir.to_string_lossy(), None),
            Ok(AssistantOpenTarget::LocalPath {
                path: dir.clone(),
                reveal_only: false,
            })
        );
        // 危险协议、混合斜杠 UNC 共享、join 越界与不存在路径一律拒绝。
        assert!(resolve_assistant_open_target("javascript:alert(1)", None).is_err());
        assert!(resolve_assistant_open_target("ms-msdt:/id", None).is_err());
        assert!(resolve_assistant_open_target("\\\\127.0.0.1\\share\\a.txt", None).is_err());
        assert!(resolve_assistant_open_target("/\\127.0.0.1/share/a.txt", None).is_err());
        assert!(resolve_assistant_open_target("\\/127.0.0.1/share/a.txt", Some(&dir)).is_err());
        assert!(resolve_assistant_open_target("~/\\/127.0.0.1/share/a.txt", None).is_err());
        assert!(resolve_assistant_open_target("file://evil.example/share/a.txt", None).is_err());
        assert!(resolve_assistant_open_target("C:\\definitely-nonexistent-sayit-file.md", None).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
