use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::plugin_capability::{
    PluginCapabilityManifest, PluginModelManifest, PluginSourceManifest,
};
use super::registry::ModelInfo;
use super::{ProviderConfigField, ProviderProfile, ProviderSettings};

pub const PLUGIN_API_VERSION: u32 = 5;
pub const PLUGIN_HOST_API_VERSION: u32 = 1;
const MANIFEST_FILE_NAME: &str = "manifest.json";
const ALLOWED_PERMISSIONS: &[&str] = &["network", "browserSession", "cookies", "localNetwork"];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub api_version: u32,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub version: String,
    pub provider: PluginProviderManifest,
    pub source: PluginSourceManifest,
    #[serde(default)]
    pub capabilities: Vec<PluginCapabilityManifest>,
    #[serde(default)]
    pub models: Vec<PluginModelDeclaration>,
    pub runtime: PluginRuntimeManifest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_pack: Option<ModelPackManifest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_session: Option<PluginBrowserSessionManifest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integrity: Option<PluginIntegrityManifest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<PluginSignatureManifest>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginBrowserSessionManifest {
    pub login_url: String,
    pub allowed_urls: Vec<String>,
    /// 同步会话前必须能读取到的 Cookie 名称。由插件声明，宿主只做通用完整性校验。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_cookie_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialization_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    /// 可选的短时 URL 捕获规则。捕获 Cookie 的值为 Base64URL 编码 JSON，包含 `issuedAt` 与 `url`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_url_cookie: Option<PluginCapturedUrlCookieManifest>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCapturedUrlCookieManifest {
    pub cookie_name: String,
    pub max_age_ms: u64,
    #[serde(default)]
    pub freshness_slack_ms: u64,
    pub url: PluginCapturedUrlManifest,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCapturedUrlManifest {
    pub scheme: String,
    pub host: String,
    pub path: String,
    #[serde(default)]
    pub required_query_names: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginIntegrityManifest {
    pub algorithm: String,
    pub files: HashMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSignatureManifest {
    pub algorithm: String,
    pub key_id: String,
    pub public_key: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginProviderManifest {
    pub id: String,
    pub display_name: String,
    #[serde(default = "default_auth_kind")]
    pub auth_kind: String,
    #[serde(default = "default_capabilities")]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub config_fields: Vec<ProviderConfigField>,
    #[serde(default)]
    pub actions: Vec<String>,
    /// 仅官方签名插件可声明：复用指定内置供应商（如 `bailian`）的加密密钥与非敏感配置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_provider_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRuntimeManifest {
    #[serde(default = "default_runtime_kind")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<String>,
    #[serde(default = "default_host_api_version")]
    pub host_api_version: u32,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub network: PluginNetworkManifest,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPackManifest {
    pub engine: String,
    pub files: Vec<ModelPackFileManifest>,
    #[serde(default)]
    pub params: Value,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPackFileManifest {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<ModelPackDownloadManifest>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPackDownloadManifest {
    pub url: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginNetworkManifest {
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct InstalledPlugin {
    pub root: PathBuf,
    pub manifest: PluginManifest,
    /// 经 SDK descriptor 或本地模型包规则投影后的应用模型目录。
    pub models: Vec<ModelInfo>,
    pub trust: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum PluginModelDeclaration {
    Capability(PluginModelManifest),
    Local(ModelInfo),
}

impl PluginModelDeclaration {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Capability(model) => &model.id,
            Self::Local(model) => &model.id,
        }
    }

    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Capability(model) => &model.label,
            Self::Local(model) => &model.label,
        }
    }
}

#[derive(Clone)]
pub struct PluginRuntimeSpec {
    pub plugin_id: String,
    pub source_namespace: String,
    pub capabilities: Vec<PluginCapabilityManifest>,
    pub secret_fields: Vec<String>,
    pub credentials: Option<super::credential_store::CredentialStoreHandle>,
    pub root: PathBuf,
    pub entrypoint: PathBuf,
    pub permissions: Vec<String>,
    pub allowed_hosts: Vec<String>,
    pub browser_session: Option<PluginBrowserSessionManifest>,
    pub data_dir: PathBuf,
    pub trust: String,
    pub credential_provider_id: Option<String>,
    pub official_signed: bool,
    /// 仅由宿主为“用户显式填写的私有局域网自定义接口地址”开启；第三方插件恒为 false。
    pub allow_private_lan: bool,
}

impl PluginRuntimeSpec {
    pub fn bind_credentials(
        mut self,
        credentials: super::credential_store::CredentialStoreHandle,
    ) -> Self {
        self.credentials = Some(credentials);
        self
    }

    pub fn capability_id(
        &self,
        model_id: &str,
        kind: &str,
        realtime: bool,
    ) -> Result<&str, String> {
        self.capabilities
            .iter()
            .find(|capability| {
                capability.model_id == model_id
                    && capability.kind == kind
                    && capability
                        .execution_modes
                        .iter()
                        .any(|mode| (mode == "realtime") == realtime)
            })
            .map(|capability| capability.module_id.as_str())
            .ok_or_else(|| {
                format!(
                    "插件 {} 未注册模型 {model_id} 的 {kind} capability",
                    self.plugin_id
                )
            })
    }
}

#[derive(Clone, Debug, Default)]
pub struct PluginRegistry {
    plugins: Vec<InstalledPlugin>,
    errors: Vec<PluginLoadError>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginLoadError {
    pub path: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSummary {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub version: String,
    pub provider_id: String,
    pub capabilities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_provider_id: Option<String>,
    pub permissions: Vec<String>,
    pub models: Vec<String>,
    pub trust: String,
    pub actions: Vec<String>,
    pub has_browser_session: bool,
    pub enabled: bool,
    pub runtime_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_pack: Option<ModelPackSummary>,
}

#[derive(Clone, Debug)]
pub struct LocalModelSpec {
    pub manifest_version: String,
    pub plugin_id: String,
    pub provider_id: String,
    pub engine: String,
    pub model_dir: PathBuf,
    pub files: Vec<ModelPackFileManifest>,
    pub params: Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPackSummary {
    pub engine: String,
    pub state: String,
    pub total_bytes: u64,
    pub ready_bytes: u64,
    pub downloaded_bytes: u64,
    pub downloadable: bool,
    pub keep_loaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub residency: Option<super::local_asr::cache::ResidencyStatus>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRegistrySnapshot {
    pub api_version: u32,
    pub plugins: Vec<PluginSummary>,
    pub errors: Vec<PluginLoadError>,
}

fn default_auth_kind() -> String {
    "custom".into()
}
fn default_capabilities() -> Vec<String> {
    vec!["asr".into()]
}
fn default_runtime_kind() -> String {
    "javascript".into()
}
fn default_host_api_version() -> u32 {
    PLUGIN_HOST_API_VERSION
}

#[cfg(not(sayit_sdk_host))]
pub fn plugins_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::application::data_root::data_subdir(app, "plugins")
}

/// 安装/预览/替换过程中的暂存目录，与 `plugins/` 同级而**不在其内部**。
///
/// 同一个数据根下，所以 `rename` 到 `plugins/` 仍是同卷移动。放在外面是因为
/// `plugins/` 会被 `load_registry_from_with_trust` 当作已安装插件扫描——暂存目录
/// 里有完整的 manifest.json，一旦残留就会被当成已安装插件加载。
#[cfg(not(sayit_sdk_host))]
pub fn plugin_staging_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    crate::application::data_root::data_subdir(app, "plugin-staging")
}

/// 目录名是否是暂存目录：安装流程用的几个前缀都以 `.` 开头，正常插件 ID 不会。
fn is_staging_dir_name(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// 启动时清理遗留的暂存目录。
///
/// 进程被杀、断电或 Windows 下"文件被占用"都会让清理失败，残骸会一直占着磁盘；
/// 旧版本还会把它们建在 `plugins/` 内部，所以这里两个位置都扫。
#[cfg(not(sayit_sdk_host))]
pub fn cleanup_plugin_staging(app: &tauri::AppHandle) -> Result<(), String> {
    let mut failures = Vec::new();
    let mut sweep = |root: PathBuf, only_dot_prefixed: bool| {
        let Ok(entries) = std::fs::read_dir(&root) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            if only_dot_prefixed && !is_staging_dir_name(&entry.file_name()) {
                continue;
            }
            let path = entry.path();
            let removed = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if let Err(error) = removed {
                failures.push(format!("{}: {error}", path.display()));
            }
        }
    };
    sweep(plugin_staging_dir(app)?, false);
    // 旧版本把暂存目录建在 plugins/ 内部，这些残骸同样要清掉。
    sweep(plugins_dir(app)?, true);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("；"))
    }
}

#[cfg(not(sayit_sdk_host))]
pub fn load_registry(app: &tauri::AppHandle) -> Result<PluginRegistry, String> {
    super::model_download::remember_hashes_in(crate::application::data_root::data_file(
        app,
        "model-file-hashes.json",
    )?);
    let trusted = super::plugin_package::load_trusted_keys(app)?;
    load_registry_from_with_trust(&plugins_dir(app)?, &trusted)
}

#[cfg(any(test, feature = "performance-acceptance"))]
pub fn load_registry_from(root: &Path) -> Result<PluginRegistry, String> {
    load_registry_from_with_trust(root, &HashMap::new())
}

pub(crate) fn load_registry_from_with_trust(
    root: &Path,
    trusted: &HashMap<String, String>,
) -> Result<PluginRegistry, String> {
    std::fs::create_dir_all(root).map_err(|error| error.to_string())?;
    let mut registry = PluginRegistry::default();
    let mut entries = std::fs::read_dir(root)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        // 点号前缀是安装/预览/替换过程中的暂存目录（`.install-*`/`.preview-*`/
        // `.archive-*`/`.replace-*`）。它们本不该出现在这里——现在一律建在
        // `plugin-staging/` 下——但进程被杀、断电或清理失败都会留下残骸，而这些
        // 目录里就有完整的 manifest.json。当成已安装插件加载的后果是：用户明确
        // 取消或从未批准的插件被注册、自动启用并执行代码；且 '.'(0x2E) 排在字母
        // 数字之前，`.replace-<id>-*` 还会先于真正的新版本被加载并占用其 ID。
        .filter(|entry| !is_staging_dir_name(&entry.file_name()))
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let plugin_root = entry.path();
        let manifest_path = plugin_root.join(MANIFEST_FILE_NAME);
        if !manifest_path.exists() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().to_string();
        let loaded = load_manifest(&plugin_root, &manifest_path, trusted);
        registry.register_loaded_plugin(&plugin_root, &dir_name, loaded);
    }
    Ok(registry)
}

/// 独立于 `PluginRegistry` 锁在磁盘上加载并校验单个已安装插件目录，供 `apply_loaded_plugin` 原子合入。
pub struct LoadedPluginEntry {
    plugin_root: PathBuf,
    dir_name: String,
    loaded: Result<InstalledPlugin, String>,
}

#[cfg(not(sayit_sdk_host))]
pub fn load_single_installed_plugin(
    app: &tauri::AppHandle,
    plugin_id: &str,
) -> Result<LoadedPluginEntry, String> {
    super::model_download::remember_hashes_in(crate::application::data_root::data_file(
        app,
        "model-file-hashes.json",
    )?);
    let trusted = super::plugin_package::load_trusted_keys(app)?;
    let plugin_root = plugins_dir(app)?.join(plugin_id);
    let manifest_path = plugin_root.join(MANIFEST_FILE_NAME);
    let loaded = load_manifest(&plugin_root, &manifest_path, &trusted);
    Ok(LoadedPluginEntry {
        plugin_root,
        dir_name: plugin_id.to_string(),
        loaded,
    })
}

pub(crate) fn is_superseded_ppocr(manifest: &PluginManifest) -> bool {
    manifest.id == super::LEGACY_PPOCR_PACK_ID
        && manifest.provider.id == super::PPOCR_PROVIDER_ID
        && manifest.runtime.kind == "model-pack"
        && manifest
            .model_pack
            .as_ref()
            .is_some_and(|pack| pack.engine == "ppocr-mnn")
}

fn load_manifest(
    plugin_root: &Path,
    manifest_path: &Path,
    trusted: &HashMap<String, String>,
) -> Result<InstalledPlugin, String> {
    let text = std::fs::read_to_string(manifest_path).map_err(|error| error.to_string())?;
    let manifest: PluginManifest =
        serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let models = validate_manifest(plugin_root, &manifest)?;
    let trust = if is_superseded_ppocr(&manifest) {
        // 文件只保留供用户卸载，不参与推理；缺失的旧权重也不影响显示替代状态。
        super::plugin_package::installed_trust(&manifest, trusted)?
    } else if manifest.runtime.kind == "model-pack" {
        super::plugin_package::verify_installed_model_pack(plugin_root, &manifest, trusted)?
    } else {
        super::plugin_package::verify_installation(plugin_root, &manifest, trusted)?
    };
    if manifest.provider.credential_provider_id.is_some()
        && !super::plugin_package::is_official_signed(&manifest, &trust)
    {
        return Err("仅官方签名插件允许复用内置供应商密钥".into());
    }
    Ok(InstalledPlugin {
        root: plugin_root.to_path_buf(),
        manifest,
        models,
        trust,
    })
}

/// 只解析清单，不检查包里的文件。预览大模型包时权重还没解出来，完整检查留到安装时做。
pub(crate) fn read_manifest(root: &Path) -> Result<PluginManifest, String> {
    let text =
        std::fs::read_to_string(root.join(MANIFEST_FILE_NAME)).map_err(|error| error.to_string())?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

pub(crate) fn validate_plugin_dir(root: &Path) -> Result<PluginManifest, String> {
    let path = root.join(MANIFEST_FILE_NAME);
    let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let manifest: PluginManifest =
        serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let _ = validate_manifest(root, &manifest)?;
    Ok(manifest)
}

fn validate_manifest(root: &Path, manifest: &PluginManifest) -> Result<Vec<ModelInfo>, String> {
    if manifest.api_version != PLUGIN_API_VERSION {
        return Err(format!(
            "插件 API 仅支持 v{PLUGIN_API_VERSION}；当前为 v{}，请用新版 Skill 重新生成",
            manifest.api_version
        ));
    }
    validate_id("插件", &manifest.id)?;
    validate_id("供应商", &manifest.provider.id)?;
    if manifest.name.trim().is_empty() {
        return Err("插件名称和版本不能为空".into());
    }
    validate_version(&manifest.version)?;
    if !manifest.provider.capabilities.iter().any(|capability| {
        matches!(
            capability.as_str(),
            "asr"
                | "translation"
                | "speech-translation"
                | "customization"
                | "ocr"
                | "llm"
                | "punctuation"
                | "polish"
        )
    }) {
        return Err("插件供应商未声明受支持的能力".into());
    }
    if let Some(shared_id) = manifest.provider.credential_provider_id.as_deref() {
        if !matches!(
            shared_id,
            super::BAILIAN_PROVIDER_ID
                | super::VOLCENGINE_PROVIDER_ID
                | super::SILICONFLOW_PROVIDER_ID
        ) {
            return Err(format!(
                "credentialProviderId 仅支持复用受支持内置供应商，当前为：{shared_id}"
            ));
        }
        if shared_id == manifest.provider.id {
            return Err("credentialProviderId 不能与插件自身 provider.id 相同".into());
        }
    }
    if !manifest.provider.config.is_object() {
        return Err("provider.config 必须是 JSON 对象".into());
    }
    let mut config_keys = HashSet::new();
    for field in &manifest.provider.config_fields {
        if field.key.trim().is_empty() || !config_keys.insert(field.key.clone()) {
            return Err(format!("配置字段 key 为空或重复：{}", field.key));
        }
        if !matches!(
            field.field_type.as_str(),
            "text" | "password" | "number" | "boolean"
        ) {
            return Err(format!(
                "配置字段 {} 使用了未知类型：{}",
                field.key, field.field_type
            ));
        }
    }
    let mut actions = HashSet::new();
    for action in &manifest.provider.actions {
        validate_action_id(action)?;
        if !actions.insert(action) {
            return Err(format!("插件操作重复：{action}"));
        }
    }
    if !matches!(manifest.runtime.kind.as_str(), "javascript" | "model-pack") {
        return Err(format!("不支持的插件运行时：{}", manifest.runtime.kind));
    }
    if manifest.runtime.kind == "model-pack"
        && (manifest.provider.capabilities.is_empty()
            || manifest
                .provider
                .capabilities
                .iter()
                .any(|capability| {
                    !matches!(capability.as_str(), "asr" | "ocr" | "punctuation" | "polish")
                }))
    {
        return Err("模型包能力只允许 asr、ocr、punctuation 或 polish".into());
    }
    let is_model_pack = manifest.runtime.kind == "model-pack";
    if !is_model_pack
        && manifest
            .provider
            .capabilities
            .iter()
            .any(|capability| matches!(capability.as_str(), "punctuation" | "polish"))
    {
        return Err("punctuation 和 polish 能力只能由模型包提供".into());
    }
    if !is_model_pack && manifest.runtime.host_api_version != PLUGIN_HOST_API_VERSION {
        return Err(format!(
            "不支持的宿主 API 版本：{}",
            manifest.runtime.host_api_version
        ));
    }
    for permission in &manifest.runtime.permissions {
        if !ALLOWED_PERMISSIONS.contains(&permission.as_str()) {
            return Err(format!("未知插件权限：{permission}"));
        }
    }
    if is_model_pack && !manifest.runtime.permissions.is_empty() {
        return Err("模型包不得声明任何运行时权限".into());
    }
    if manifest
        .runtime
        .permissions
        .iter()
        .any(|value| value == "network")
        && manifest.runtime.network.allowed_hosts.is_empty()
    {
        return Err("声明 network 权限时 runtime.network.allowedHosts 不能为空".into());
    }
    for host in &manifest.runtime.network.allowed_hosts {
        validate_allowed_host(host)?;
    }
    if is_model_pack && manifest.browser_session.is_some() {
        return Err("模型包不得声明 browserSession".into());
    }
    if let Some(browser) = &manifest.browser_session {
        if !manifest
            .runtime
            .permissions
            .iter()
            .any(|permission| permission == "browserSession")
            || !manifest
                .runtime
                .permissions
                .iter()
                .any(|permission| permission == "cookies")
        {
            return Err("browserSession 配置必须同时声明 browserSession 与 cookies 权限".into());
        }
        validate_https_url("loginUrl", &browser.login_url)?;
        if browser.allowed_urls.is_empty() {
            return Err("browserSession.allowedUrls 不能为空".into());
        }
        for value in &browser.allowed_urls {
            validate_https_url("allowedUrls", value)?;
        }
        let mut required_cookie_names = HashSet::new();
        for name in &browser.required_cookie_names {
            if !valid_cookie_name(name) || !required_cookie_names.insert(name) {
                return Err(format!(
                    "browserSession.requiredCookieNames 包含非法或重复 Cookie 名：{name}"
                ));
            }
        }
        if let Some(capture) = &browser.captured_url_cookie {
            validate_captured_url_cookie(capture)?;
            if !required_cookie_names.contains(&capture.cookie_name) {
                return Err(
                    "browserSession.capturedUrlCookie.cookieName 必须同时声明在 requiredCookieNames"
                        .into(),
                );
            }
        }
        if browser
            .initialization_script
            .as_ref()
            .is_some_and(|script| script.len() > 64 * 1024)
        {
            return Err("browserSession.initializationScript 超过 64 KiB".into());
        }
        for required in ["openLogin", "syncSession", "clearSession"] {
            if !manifest
                .provider
                .actions
                .iter()
                .any(|action| action == required)
            {
                return Err(format!("browserSession 插件必须声明操作：{required}"));
            }
        }
    }
    if is_model_pack {
        if manifest.runtime.entrypoint.is_some() {
            return Err("模型包不得声明 entrypoint".into());
        }
        validate_model_pack(root, manifest)?;
    } else {
        if manifest.model_pack.is_some() {
            return Err("JavaScript 插件不得声明 modelPack".into());
        }
        let entrypoint = manifest
            .runtime
            .entrypoint
            .as_deref()
            .ok_or("JavaScript 插件必须声明 entrypoint")?;
        let entrypoint = safe_entrypoint(root, entrypoint)?;
        if !entrypoint.is_file() {
            return Err(format!("插件入口不存在：{}", entrypoint.display()));
        }
        if !matches!(
            entrypoint.extension().and_then(|value| value.to_str()),
            Some("js" | "mjs")
        ) {
            return Err("JavaScript 插件入口必须使用 .js 或 .mjs 后缀".into());
        }
        let canonical_root = root.canonicalize().map_err(|error| error.to_string())?;
        let canonical_entrypoint = entrypoint
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if !canonical_entrypoint.starts_with(&canonical_root) {
            return Err("插件入口不能通过符号链接跳出插件目录".into());
        }
    }
    // OCR、标点和听写整理按供应商而非模型选择，只有这几种能力的插件允许不声明模型；其余能力仍要求至少一个模型。
    let provider_selected_only = manifest.provider.capabilities.iter().all(|capability| {
        matches!(
            capability.as_str(),
            "ocr" | "punctuation" | "polish" | "customization"
        )
    }) && manifest
        .provider
        .capabilities
        .iter()
        .any(|capability| matches!(capability.as_str(), "ocr" | "punctuation" | "polish"));
    if manifest.models.is_empty() && !provider_selected_only {
        return Err("插件至少需要声明一个模型".into());
    }
    if manifest.source.namespace != manifest.id {
        return Err("插件 source.namespace 必须与插件 ID 一致".into());
    }
    if !is_model_pack {
        super::plugin_capability::validate_registry_with_sdk(&[(
            manifest.id.as_str(),
            manifest.source.namespace.as_str(),
            manifest.capabilities.as_slice(),
        )])?;
    }
    let mut declared_model_ids = HashSet::new();
    for model in &manifest.models {
        validate_id("模型", model.id())?;
        if !declared_model_ids.insert(model.id().to_string()) {
            return Err(format!("模型 ID 重复：{}", model.id()));
        }
        if let PluginModelDeclaration::Capability(model) = model {
            if model.provider_id != manifest.provider.id {
                return Err(format!(
                    "模型 {} 的 providerId 必须为 {}",
                    model.id, manifest.provider.id
                ));
            }
        }
    }
    for capability in &manifest.capabilities {
        if capability.kind == "llm" {
            if !manifest
                .provider
                .capabilities
                .iter()
                .any(|value| value == "llm")
            {
                return Err("声明 LLM module 时 provider.capabilities 必须包含 llm".into());
            }
            if !capability
                .module_id
                .starts_with(&format!("{}.", manifest.id))
            {
                return Err(format!(
                    "LLM module {} 必须以插件 namespace 开头",
                    capability.module_id
                ));
            }
            if capability.provider_ids.as_slice() != [manifest.provider.id.as_str()] {
                return Err(format!(
                    "LLM module {} 的 providerId 必须为 {}",
                    capability.module_id, manifest.provider.id
                ));
            }
        }
    }
    let projected_models = project_manifest_models(manifest)?;
    let mut model_ids = HashSet::new();
    for model in &projected_models {
        validate_id("模型", &model.id)?;
        if !model_ids.insert(model.id.clone()) {
            return Err(format!("模型 ID 重复：{}", model.id));
        }
        if model.provider_id != manifest.provider.id {
            return Err(format!(
                "模型 {} 的 providerId 必须为 {}",
                model.id, manifest.provider.id
            ));
        }
        let valid_model =
            if is_model_pack {
                match manifest
                    .model_pack
                    .as_ref()
                    .map(|pack| pack.engine.as_str())
                {
                    Some("sherpa-onnx-online") => {
                        model.category == "realtime"
                            && model.protocol == "local-sherpa-online"
                            && model
                                .scenes
                                .iter()
                                .any(|scene| scene == "dictationRealtime" || scene == "subtitles")
                    }
                    Some(engine @ ("sherpa-onnx-offline" | "transcribe-cpp")) => {
                        let protocol = if engine == "transcribe-cpp" {
                            "local-transcribe"
                        } else {
                            "local-sherpa-offline"
                        };
                        matches!(model.category.as_str(), "realtime" | "file")
                            && model.protocol == protocol
                            && match model.category.as_str() {
                                "realtime" => model.scenes.iter().any(|scene| {
                                    scene == "dictationRealtime" || scene == "subtitles"
                                }),
                                "file" => model.scenes.iter().any(|scene| {
                                    scene == "dictationFile" || scene == "transcription"
                                }),
                                _ => false,
                            }
                    }
                    Some("ppocr-mnn") => {
                        manifest
                            .provider
                            .capabilities
                            .iter()
                            .any(|value| value == "ocr")
                            && model.category == "ocr"
                            && model.protocol == "local-ppocr-mnn"
                            && model.scenes.iter().any(|scene| scene == "activeAppContext")
                    }
                    _ => false,
                }
            } else {
                true
            };
        if !valid_model {
            return Err(format!("模型 {} 的类别、协议或场景组合不受支持", model.id));
        }
    }
    Ok(projected_models)
}

fn project_manifest_models(manifest: &PluginManifest) -> Result<Vec<ModelInfo>, String> {
    if manifest.runtime.kind == "model-pack" {
        // 逐字时间由宿主的引擎产出，能不能给出看引擎与模型架构能力，不单看清单声明：
        // sherpa 离线模型一律支持；transcribe.cpp 需由支持词级时间戳的模型架构声明 `wordTimestamps: true`
        //（如 Cohere Transcribe 2），Qwen3-ASR 等不产词级时间的模型仍保持 false。
        let word_timestamps = manifest.model_pack.as_ref().is_some_and(|pack| {
            pack.engine == "sherpa-onnx-offline"
                || (pack.engine == "transcribe-cpp"
                    && pack
                        .params
                        .get("wordTimestamps")
                        .and_then(Value::as_bool)
                        .unwrap_or(false))
        });
        return manifest
            .models
            .iter()
            .map(|model| match model {
                PluginModelDeclaration::Local(model) => Ok(ModelInfo {
                    supports_alignment_timestamps: model.supports_alignment_timestamps
                        && word_timestamps,
                    ..model.clone()
                }),
                PluginModelDeclaration::Capability(_) => {
                    Err("模型包 models 必须声明本地模型目录字段".into())
                }
            })
            .collect();
    }
    let models = manifest
        .models
        .iter()
        .map(|model| match model {
            PluginModelDeclaration::Capability(model) => Ok(model.clone()),
            PluginModelDeclaration::Local(_) => Err(
                "JavaScript Plugin API v5 models 只允许 id/label/providerId/capabilityId 与默认项"
                    .into(),
            ),
        })
        .collect::<Result<Vec<_>, String>>()?;
    super::plugin_capability::project_models(&manifest.provider.id, &manifest.capabilities, &models)
}

fn validate_model_pack(root: &Path, manifest: &PluginManifest) -> Result<(), String> {
    let pack = manifest
        .model_pack
        .as_ref()
        .ok_or("模型包缺少 modelPack 配置")?;
    if !matches!(
        pack.engine.as_str(),
        "sherpa-onnx-online"
            | "sherpa-onnx-offline"
            | "sherpa-onnx-punctuation"
            | "transcribe-cpp"
            | super::local_llm::ENGINE
    ) && !is_superseded_ppocr(manifest)
    {
        return Err(format!(
            "当前版本不支持模型引擎：{}；请升级软件",
            pack.engine
        ));
    }
    let punctuation_engine = pack.engine == "sherpa-onnx-punctuation";
    let punctuation_capability = manifest.provider.capabilities == ["punctuation"];
    if punctuation_engine != punctuation_capability {
        return Err("标点模型包必须且只能声明 punctuation 能力".into());
    }
    let polish_engine = pack.engine == super::local_llm::ENGINE;
    if polish_engine != (manifest.provider.capabilities == ["polish"]) {
        return Err("听写整理模型包必须且只能声明 polish 能力".into());
    }
    if polish_engine && !cfg!(any(windows, target_os = "macos")) {
        return Err("本地听写整理模型目前只支持 Windows 与 macOS".into());
    }
    if !pack.params.is_object() {
        return Err("modelPack.params 必须是 JSON 对象".into());
    }
    if pack.files.is_empty() {
        return Err("modelPack.files 不能为空".into());
    }
    if !manifest.provider.actions.is_empty()
        || !manifest.provider.config_fields.is_empty()
        || manifest
            .provider
            .config
            .as_object()
            .is_some_and(|value| !value.is_empty())
    {
        return Err("模型包不得声明操作或供应商配置".into());
    }
    let mut paths = HashSet::new();
    for file in &pack.files {
        let relative = safe_model_file_path(&file.path)?;
        if !paths.insert(file.path.clone()) {
            return Err(format!("模型文件路径重复：{}", file.path));
        }
        if file.size_bytes == 0 {
            return Err(format!("模型文件大小必须大于 0：{}", file.path));
        }
        if file.sha256.len() != 64 || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("模型文件 SHA256 非法：{}", file.path));
        }
        if !is_superseded_ppocr(manifest) {
            let embedded = root.join(&relative);
            let installed = models_dir_from_plugin_root(root)
                .join(&manifest.id)
                .join(&relative);
            let installed_ready = installed.is_file()
                && super::model_download::verify_model_file(&installed, file).is_ok();
            if !embedded.is_file() && !installed_ready && file.download.is_none() {
                return Err(format!("模型文件既未内嵌也未提供下载地址：{}", file.path));
            }
        }
        if let Some(download) = &file.download {
            validate_https_url(&format!("模型下载地址（{}）", file.path), &download.url)?;
        }
    }
    let required_params: &[&str] = match pack.engine.as_str() {
        "sherpa-onnx-online" => &["encoder", "decoder", "tokens"],
        "sherpa-onnx-offline" => &["model", "tokens", "vadModel"],
        "sherpa-onnx-punctuation" => &["model"],
        "transcribe-cpp" => &["model", "vadModel"],
        super::local_llm::ENGINE => &["model"],
        "ppocr-mnn" => &["detModel", "recModel", "charset"],
        _ => unreachable!(),
    };
    for key in required_params {
        let path = pack
            .params
            .get(*key)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("modelPack.params 缺少文件参数：{key}"))?;
        if !paths.contains(path) {
            return Err(format!("modelPack.params.{key} 指向未声明文件：{path}"));
        }
    }
    fn visit(root: &Path, directory: &Path, actual: &mut HashSet<String>) -> Result<(), String> {
        for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_symlink() {
                return Err("模型包不能包含符号链接".into());
            }
            if kind.is_dir() {
                visit(root, &entry.path(), actual)?;
            } else if kind.is_file() {
                let relative = entry
                    .path()
                    .strip_prefix(root)
                    .map_err(|error| error.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                if !matches!(relative.as_str(), "manifest.json" | "sayit-package.json") {
                    actual.insert(relative);
                }
            }
        }
        Ok(())
    }
    let mut actual = HashSet::new();
    visit(root, root, &mut actual)?;
    if let Some(unexpected) = actual.difference(&paths).next() {
        return Err(format!("模型包包含未声明的数据或代码文件：{unexpected}"));
    }
    Ok(())
}

pub(crate) fn safe_model_file_path(value: &str) -> Result<PathBuf, String> {
    let relative = Path::new(value);
    if value.trim().is_empty()
        || value.contains('\\')
        || relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(format!("模型文件必须使用包内相对路径：{value}"));
    }
    Ok(relative.to_path_buf())
}

fn valid_cookie_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn validate_captured_url_cookie(capture: &PluginCapturedUrlCookieManifest) -> Result<(), String> {
    if !valid_cookie_name(&capture.cookie_name) {
        return Err("browserSession.capturedUrlCookie.cookieName 非法".into());
    }
    if capture.max_age_ms == 0 || capture.max_age_ms > 24 * 60 * 60 * 1_000 {
        return Err("browserSession.capturedUrlCookie.maxAgeMs 必须介于 1ms 和 24 小时之间".into());
    }
    if capture.freshness_slack_ms > capture.max_age_ms {
        return Err("browserSession.capturedUrlCookie.freshnessSlackMs 不能大于 maxAgeMs".into());
    }
    if !matches!(capture.url.scheme.as_str(), "https" | "wss") {
        return Err("browserSession.capturedUrlCookie.url.scheme 仅支持 https 或 wss".into());
    }
    if capture.url.host.starts_with("*.") {
        return Err("browserSession.capturedUrlCookie.url.host 不支持通配符".into());
    }
    validate_allowed_host(&capture.url.host)?;
    if !capture.url.path.starts_with('/')
        || capture.url.path.contains('?')
        || capture.url.path.contains('#')
    {
        return Err(
            "browserSession.capturedUrlCookie.url.path 必须是不含查询参数的绝对路径".into(),
        );
    }
    let mut query_names = HashSet::new();
    for name in &capture.url.required_query_names {
        if name.is_empty()
            || name.len() > 128
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            || !query_names.insert(name)
        {
            return Err(format!(
                "browserSession.capturedUrlCookie.url.requiredQueryNames 包含非法或重复参数：{name}"
            ));
        }
    }
    Ok(())
}

pub(crate) fn is_forbidden_public_ip_addr(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_public_ip_addr(std::net::IpAddr::V4(v4));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

pub(crate) fn is_forbidden_public_host(host: &str) -> bool {
    let trimmed = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "localhost" || trimmed.ends_with(".localhost") {
        return true;
    }
    trimmed
        .parse::<std::net::IpAddr>()
        .is_ok_and(is_forbidden_public_ip_addr)
}

fn is_forbidden_public_ip(host: &str) -> bool {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    trimmed
        .parse::<std::net::IpAddr>()
        .is_ok_and(is_forbidden_public_ip_addr)
}

fn validate_allowed_host(value: &str) -> Result<(), String> {
    let host = value.strip_prefix("*.").unwrap_or(value);
    if host.is_empty()
        || host.contains('/')
        || host.contains(':')
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
    {
        return Err(format!("非法网络白名单主机：{value}"));
    }
    if host.eq_ignore_ascii_case("localhost")
        || host.to_ascii_lowercase().ends_with(".localhost")
        || is_forbidden_public_ip(host)
    {
        return Err(format!(
            "allowedHosts 不能声明回环、内网或链路本地主机：{value}（本地服务请通过 localNetwork 权限访问）"
        ));
    }
    Ok(())
}

fn validate_https_url(label: &str, value: &str) -> Result<(), String> {
    let url = url::Url::parse(value).map_err(|error| format!("{label} 不是合法 URL：{error}"))?;
    let Some(host) = url.host_str() else {
        return Err(format!("{label} 必须是带主机名的 HTTPS URL"));
    };
    if url.scheme() != "https" {
        return Err(format!("{label} 必须是带主机名的 HTTPS URL"));
    }
    if is_forbidden_public_host(host) {
        return Err(format!("{label} 不能指向回环或内网地址：{host}"));
    }
    Ok(())
}

pub(crate) fn validate_id(label: &str, id: &str) -> Result<(), String> {
    let bytes = id.as_bytes();
    let starts_and_ends_alnum = bytes.first().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && bytes.last().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let stem = id.split('.').next().unwrap_or(id);
    let windows_reserved = matches!(
        stem,
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    );
    let valid = !id.is_empty()
        && id.len() <= 64
        && starts_and_ends_alnum
        && !id.contains("..")
        && !windows_reserved
        && bytes.iter().all(|&byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
        });
    if valid {
        Ok(())
    } else {
        Err(format!(
            "{label} ID 非法（须以小写字母或数字起止，不含连续点号或系统保留名）：{id}"
        ))
    }
}

pub(crate) fn validate_version(version: &str) -> Result<(), String> {
    let trimmed = version.trim();
    let valid = !trimmed.is_empty()
        && trimmed == version
        && trimmed.len() <= 64
        && !trimmed.starts_with('.')
        && !trimmed.contains("..")
        && !trimmed.contains('/')
        && !trimmed.contains('\\')
        && trimmed.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+')
        });
    if valid {
        Ok(())
    } else {
        Err(format!(
            "插件或模型包版本号非法（仅允许字母、数字与 . - _ +，不含路径分隔符或 ..）：{version}"
        ))
    }
}

fn validate_action_id(id: &str) -> Result<(), String> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.');
    if valid {
        Ok(())
    } else {
        Err(format!(
            "操作 ID 只能包含 ASCII 字母、数字、点和连字符：{id}"
        ))
    }
}

fn safe_entrypoint(root: &Path, value: &str) -> Result<PathBuf, String> {
    let relative = Path::new(value);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err("插件入口必须是插件目录内的相对路径".into());
    }
    Ok(root.join(relative))
}

fn merge_missing_config(target: &mut Value, defaults: &Value) {
    let (Some(target), Some(defaults)) = (target.as_object_mut(), defaults.as_object()) else {
        return;
    };
    for (key, value) in defaults {
        target.entry(key.clone()).or_insert_with(|| value.clone());
    }
}

impl PluginRegistry {
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty() && self.errors.is_empty()
    }

    /// 要常驻内存的模型包：开了常驻、权重就绪，并且正被某个功能选用。
    /// `models_in_use` 是各功能当前选中的识别模型 ID，以及智能处理选用的大模型供应商 ID；
    /// 没被选用的模型常驻着只是白占内存。标点模型没有可选的模型 ID，有 sherpa 识别模型在用时才算在用；
    /// 整理模型按供应商选用。
    pub fn resident_model_specs(
        &self,
        settings: &ProviderSettings,
        models_in_use: &HashSet<String>,
    ) -> Vec<LocalModelSpec> {
        self.in_use_residency_specs(settings, models_in_use, true)
    }

    /// 处于「按需」模式（已启用但未开常驻）、权重就绪且正被功能选用的模型包，供弹性驻留托管在资源充裕时自动待命。
    pub fn auto_residency_model_specs(
        &self,
        settings: &ProviderSettings,
        models_in_use: &HashSet<String>,
    ) -> Vec<LocalModelSpec> {
        self.in_use_residency_specs(settings, models_in_use, false)
    }

    fn in_use_residency_specs(
        &self,
        settings: &ProviderSettings,
        models_in_use: &HashSet<String>,
        keep_loaded: bool,
    ) -> Vec<LocalModelSpec> {
        let recognizer_in_use = |engines: &[&str]| {
            self.plugins.iter().any(|plugin| {
                plugin
                    .manifest
                    .model_pack
                    .as_ref()
                    .is_some_and(|pack| engines.contains(&pack.engine.as_str()))
                    && plugin
                        .manifest
                        .models
                        .iter()
                        .any(|model| models_in_use.contains(model.id()))
            })
        };
        self.plugins
            .iter()
            .filter_map(|plugin| {
                let spec = self.model_pack_for_plugin(&plugin.manifest.id)?;
                let in_use = if spec.engine == "sherpa-onnx-punctuation" {
                    recognizer_in_use(&["sherpa-onnx-offline", "sherpa-onnx-online"])
                } else if spec.engine == super::local_llm::ENGINE {
                    models_in_use.contains(&spec.provider_id)
                } else {
                    plugin
                        .manifest
                        .models
                        .iter()
                        .any(|model| models_in_use.contains(model.id()))
                };
                if !in_use {
                    return None;
                }
                let matched = settings.profiles.iter().any(|profile| {
                    profile.id == spec.provider_id
                        && profile.kind == format!("model-pack:{}", spec.plugin_id)
                        && profile.enabled
                        && profile.keep_loaded == keep_loaded
                });
                let pack = plugin.manifest.model_pack.as_ref()?;
                (matched
                    && super::local_asr::cache::supports_residency(&spec.engine)
                    && super::model_download::inspect_pack(&spec.model_dir, pack).state == "ready")
                    .then_some(spec)
            })
            .collect()
    }

    /// 已启用且权重就绪的标点模型包；本地识别结果按它补标点。
    pub fn punctuation_model(&self, settings: &ProviderSettings) -> Option<LocalModelSpec> {
        self.plugins.iter().find_map(|plugin| {
            let pack = plugin.manifest.model_pack.as_ref()?;
            if pack.engine != "sherpa-onnx-punctuation" {
                return None;
            }
            let spec = self.model_pack_for_plugin(&plugin.manifest.id)?;
            let enabled = settings.profiles.iter().any(|profile| {
                profile.id == spec.provider_id
                    && profile.kind == format!("model-pack:{}", spec.plugin_id)
                    && profile.enabled
            });
            (enabled && super::model_download::inspect_pack(&spec.model_dir, pack).state == "ready")
                .then_some(spec)
        })
    }

    /// 供应商 `provider_id` 对应的听写整理模型包；已启用且权重就绪才返回。
    pub fn polish_model(
        &self,
        settings: &ProviderSettings,
        provider_id: &str,
    ) -> Option<LocalModelSpec> {
        self.plugins.iter().find_map(|plugin| {
            let pack = plugin.manifest.model_pack.as_ref()?;
            if pack.engine != super::local_llm::ENGINE || plugin.manifest.provider.id != provider_id
            {
                return None;
            }
            let spec = self.model_pack_for_plugin(&plugin.manifest.id)?;
            let enabled = settings.profiles.iter().any(|profile| {
                profile.id == spec.provider_id
                    && profile.kind == format!("model-pack:{}", spec.plugin_id)
                    && profile.enabled
            });
            (enabled && super::model_download::inspect_pack(&spec.model_dir, pack).state == "ready")
                .then_some(spec)
        })
    }

    pub fn set_keep_loaded(
        &self,
        settings: &mut ProviderSettings,
        plugin_id: &str,
        keep_loaded: bool,
    ) -> Result<(), String> {
        let spec = self
            .model_pack_for_plugin(plugin_id)
            .ok_or_else(|| format!("插件 {plugin_id} 不是本地语音模型包"))?;
        if !super::local_asr::cache::supports_residency(&spec.engine) {
            return Err(format!("模型引擎 {} 不支持常驻内存", spec.engine));
        }
        let profile = settings
            .profiles
            .iter_mut()
            .find(|profile| {
                profile.id == spec.provider_id && profile.kind == format!("model-pack:{plugin_id}")
            })
            .ok_or_else(|| format!("模型包 {plugin_id} 的供应商配置不存在"))?;
        if keep_loaded {
            if !profile.enabled {
                return Err("请先启用模型包".into());
            }
            let pack = ModelPackManifest {
                engine: spec.engine,
                files: spec.files,
                params: spec.params,
            };
            if super::model_download::inspect_pack(&spec.model_dir, &pack).state != "ready" {
                return Err("模型尚未就绪，请先下载或重新安装".into());
            }
        }
        profile.keep_loaded = keep_loaded;
        Ok(())
    }

    pub fn snapshot_with_provider_settings(
        &self,
        settings: Option<&super::ProviderSettings>,
    ) -> PluginRegistrySnapshot {
        PluginRegistrySnapshot {
            api_version: PLUGIN_API_VERSION,
            plugins: self
                .plugins
                .iter()
                .map(|plugin| PluginSummary {
                    id: plugin.manifest.id.clone(),
                    name: plugin.manifest.name.clone(),
                    description: plugin
                        .manifest
                        .description
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    version: plugin.manifest.version.clone(),
                    provider_id: plugin.manifest.provider.id.clone(),
                    capabilities: plugin.manifest.provider.capabilities.clone(),
                    credential_provider_id: plugin.manifest.provider.credential_provider_id.clone(),
                    permissions: plugin.manifest.runtime.permissions.clone(),
                    models: plugin.models.iter().map(|model| model.id.clone()).collect(),
                    trust: plugin.trust.clone(),
                    actions: plugin.manifest.provider.actions.clone(),
                    has_browser_session: plugin.manifest.browser_session.is_some(),
                    enabled: !is_superseded_ppocr(&plugin.manifest)
                        && settings
                            .and_then(|settings| {
                                settings
                                    .profiles
                                    .iter()
                                    .find(|profile| profile.id == plugin.manifest.provider.id)
                            })
                            .map(|profile| profile.enabled)
                            .unwrap_or(true),
                    runtime_kind: plugin.manifest.runtime.kind.clone(),
                    model_pack: plugin.manifest.model_pack.as_ref().map(|pack| {
                        if is_superseded_ppocr(&plugin.manifest) {
                            return ModelPackSummary {
                                engine: pack.engine.clone(),
                                state: "superseded".into(),
                                total_bytes: pack.files.iter().map(|file| file.size_bytes).sum(),
                                ready_bytes: 0,
                                downloaded_bytes: 0,
                                downloadable: false,
                                keep_loaded: false,
                                residency: None,
                            };
                        }
                        let model_dir =
                            models_dir_from_plugin_root(&plugin.root).join(&plugin.manifest.id);
                        let status = super::model_download::inspect_pack(&model_dir, pack);
                        ModelPackSummary {
                            engine: pack.engine.clone(),
                            state: if super::model_download::is_downloading(&plugin.manifest.id) {
                                "downloading".into()
                            } else {
                                status.state
                            },
                            total_bytes: status.total_bytes,
                            ready_bytes: status.ready_bytes,
                            downloaded_bytes: status.downloaded_bytes,
                            downloadable: pack.files.iter().any(|file| file.download.is_some()),
                            keep_loaded: settings
                                .and_then(|settings| {
                                    settings.profiles.iter().find(|profile| {
                                        profile.kind == format!("model-pack:{}", plugin.manifest.id)
                                    })
                                })
                                .is_some_and(|profile| profile.keep_loaded),
                            residency: super::local_asr::cache::supports_residency(&pack.engine)
                                .then(|| {
                                    let spec = self
                                        .model_pack_for_plugin(&plugin.manifest.id)
                                        .expect("模型包摘要必有模型规格");
                                    if spec.engine == super::local_llm::ENGINE {
                                        return super::local_llm::residency(&spec);
                                    }
                                    super::local_asr::cache::status(&spec).unwrap_or_else(|error| {
                                        super::local_asr::cache::ResidencyStatus {
                                            state: "failed".into(),
                                            error: Some(error),
                                        }
                                    })
                                }),
                        }
                    }),
                })
                .collect(),
            errors: self.errors.clone(),
        }
    }

    /// 已安装的本地模型包 ID 与版本号（排除已被内置替代的旧包，不访问磁盘）。
    pub(crate) fn installed_model_pack_versions(&self) -> Vec<(String, String)> {
        self.plugins
            .iter()
            .filter(|plugin| {
                plugin.manifest.model_pack.is_some() && !is_superseded_ppocr(&plugin.manifest)
            })
            .map(|plugin| (plugin.manifest.id.clone(), plugin.manifest.version.clone()))
            .collect()
    }

    /// 已安装的 JavaScript 供应商插件 ID 与版本号（不访问磁盘）。
    pub(crate) fn installed_js_plugin_versions(&self) -> Vec<(String, String)> {
        self.plugins
            .iter()
            .filter(|plugin| plugin.manifest.model_pack.is_none())
            .map(|plugin| (plugin.manifest.id.clone(), plugin.manifest.version.clone()))
            .collect()
    }

    pub fn models(&self) -> impl Iterator<Item = &ModelInfo> {
        self.plugins
            .iter()
            .filter(|plugin| !is_superseded_ppocr(&plugin.manifest))
            .flat_map(|plugin| plugin.models.iter())
    }

    pub fn model(&self, id: &str) -> Option<&ModelInfo> {
        self.models().find(|model| model.id == id.trim())
    }

    pub fn provider_id_for_model(&self, model: &str) -> Option<String> {
        self.model(model).map(|model| model.provider_id.clone())
    }

    pub fn credential_provider_id_for_provider(&self, provider_id: &str) -> Option<&str> {
        self.plugins
            .iter()
            .find(|plugin| plugin.manifest.provider.id == provider_id)
            .and_then(|plugin| plugin.manifest.provider.credential_provider_id.as_deref())
    }

    /// 汇总已加载插件在 capability 上声明的可选参考价（moduleId -> CapabilityPricing JSON）。
    pub fn capability_pricing(&self) -> Vec<(String, Value)> {
        self.plugins
            .iter()
            .filter(|plugin| !is_superseded_ppocr(&plugin.manifest))
            .flat_map(|plugin| plugin.manifest.capabilities.iter())
            .filter_map(|capability| {
                capability
                    .pricing
                    .as_ref()
                    .filter(|value| value.is_object())
                    .map(|pricing| (capability.module_id.clone(), pricing.clone()))
            })
            .collect()
    }

    pub fn live_interpret_models(&self, settings: &ProviderSettings) -> Vec<ModelInfo> {
        self.plugins
            .iter()
            .filter(|plugin| {
                !is_superseded_ppocr(&plugin.manifest)
                    && settings
                        .profiles
                        .iter()
                        .find(|profile| profile.id == plugin.manifest.provider.id)
                        .map(|profile| profile.enabled)
                        .unwrap_or(true)
            })
            .flat_map(|plugin| plugin.models.iter())
            .filter(|model| model.category == "liveInterpret")
            .cloned()
            .collect()
    }

    pub fn llm_capability(
        &self,
        provider_id: &str,
        model_id: &str,
    ) -> Option<&PluginCapabilityManifest> {
        self.plugins
            .iter()
            .find(|plugin| plugin.manifest.provider.id == provider_id)
            .and_then(|plugin| {
                plugin.manifest.capabilities.iter().find(|capability| {
                    capability.kind == "llm"
                        && capability.model_id == model_id
                        && capability.provider_ids.as_slice() == [provider_id]
                })
            })
    }

    pub fn llm_model_ids(&self, provider_id: &str) -> Vec<String> {
        self.plugins
            .iter()
            .find(|plugin| plugin.manifest.provider.id == provider_id)
            .map(|plugin| {
                plugin
                    .manifest
                    .capabilities
                    .iter()
                    .filter(|capability| capability.kind == "llm")
                    .map(|capability| capability.model_id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn runtime_for_provider(
        &self,
        provider_id: &str,
    ) -> Result<Option<PluginRuntimeSpec>, String> {
        let Some(plugin) = self
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.provider.id == provider_id)
        else {
            return Ok(None);
        };
        if plugin.manifest.runtime.kind != "javascript" {
            return Ok(None);
        }
        let entrypoint = plugin
            .manifest
            .runtime
            .entrypoint
            .as_deref()
            .ok_or("JavaScript 插件缺少 entrypoint")?;
        let profile = ProviderProfile {
            keep_loaded: false,
            id: plugin.manifest.provider.id.clone(),
            kind: format!("plugin:{}", plugin.manifest.id),
            display_name: plugin.manifest.provider.display_name.clone(),
            auth_kind: plugin.manifest.provider.auth_kind.clone(),
            capabilities: plugin.manifest.provider.capabilities.clone(),
            enabled: true,
            config: plugin.manifest.provider.config.clone(),
            config_fields: plugin.manifest.provider.config_fields.clone(),
            actions: plugin.manifest.provider.actions.clone(),
        };
        let official_signed =
            super::plugin_package::is_official_signed(&plugin.manifest, &plugin.trust);
        let credential_provider_id = if official_signed {
            plugin.manifest.provider.credential_provider_id.clone()
        } else {
            None
        };
        let mut secret_fields: Vec<String> = super::config_fields_for(&profile)
            .into_iter()
            .filter(|field| field.secret)
            .map(|field| field.key)
            .collect();
        if let Some(shared_id) = credential_provider_id.as_deref() {
            if let Some(builtin) = super::builtin_profiles()
                .into_iter()
                .find(|candidate| candidate.id == shared_id)
            {
                for field in super::config_fields_for(&builtin)
                    .into_iter()
                    .filter(|field| field.secret)
                {
                    if !secret_fields.contains(&field.key) {
                        secret_fields.push(field.key);
                    }
                }
            }
        }
        Ok(Some(PluginRuntimeSpec {
            plugin_id: plugin.manifest.id.clone(),
            source_namespace: plugin.manifest.source.namespace.clone(),
            capabilities: plugin.manifest.capabilities.clone(),
            secret_fields,
            credentials: None,
            root: plugin.root.clone(),
            entrypoint: safe_entrypoint(&plugin.root, entrypoint)?,
            permissions: plugin.manifest.runtime.permissions.clone(),
            allowed_hosts: plugin.manifest.runtime.network.allowed_hosts.clone(),
            browser_session: plugin.manifest.browser_session.clone(),
            data_dir: plugin
                .root
                .parent()
                .and_then(Path::parent)
                .unwrap_or(&plugin.root)
                .join("plugin-data")
                .join(&plugin.manifest.id),
            trust: plugin.trust.clone(),
            credential_provider_id,
            official_signed,
            allow_private_lan: false,
        }))
    }

    pub fn local_model_for_model(&self, model_id: &str) -> Option<LocalModelSpec> {
        let plugin = self.plugins.iter().find(|plugin| {
            !is_superseded_ppocr(&plugin.manifest)
                && plugin.manifest.runtime.kind == "model-pack"
                && plugin
                    .models
                    .iter()
                    .any(|model| model.id == model_id.trim())
        })?;
        let pack = plugin.manifest.model_pack.as_ref()?;
        Some(LocalModelSpec {
            manifest_version: plugin.manifest.version.clone(),
            plugin_id: plugin.manifest.id.clone(),
            provider_id: plugin.manifest.provider.id.clone(),
            engine: pack.engine.clone(),
            model_dir: models_dir_from_plugin_root(&plugin.root).join(&plugin.manifest.id),
            files: pack.files.clone(),
            params: pack.params.clone(),
        })
    }

    pub fn model_pack_for_plugin(&self, plugin_id: &str) -> Option<LocalModelSpec> {
        let plugin = self.plugins.iter().find(|plugin| {
            plugin.manifest.id == plugin_id
                && plugin.manifest.runtime.kind == "model-pack"
                && !is_superseded_ppocr(&plugin.manifest)
        })?;
        let pack = plugin.manifest.model_pack.as_ref()?;
        Some(LocalModelSpec {
            manifest_version: plugin.manifest.version.clone(),
            plugin_id: plugin.manifest.id.clone(),
            provider_id: plugin.manifest.provider.id.clone(),
            engine: pack.engine.clone(),
            model_dir: models_dir_from_plugin_root(&plugin.root).join(&plugin.manifest.id),
            files: pack.files.clone(),
            params: pack.params.clone(),
        })
    }

    pub fn browser_for_provider(&self, provider_id: &str) -> Option<PluginBrowserSessionManifest> {
        self.plugins
            .iter()
            .find(|plugin| plugin.manifest.provider.id == provider_id)
            .and_then(|plugin| plugin.manifest.browser_session.clone())
    }

    pub fn runtime_for_provider_id_by_plugin(
        &self,
        plugin_id: &str,
    ) -> Result<Option<(String, Option<PluginRuntimeSpec>)>, String> {
        let Some(plugin) = self
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.id == plugin_id)
        else {
            return Ok(None);
        };
        let provider_id = plugin.manifest.provider.id.clone();
        let spec = self.runtime_for_provider(&provider_id)?;
        Ok(Some((provider_id, spec)))
    }

    pub fn merge_provider_profiles(&self, settings: &mut ProviderSettings) {
        let installed: HashMap<_, _> = self
            .plugins
            .iter()
            .filter(|plugin| !is_superseded_ppocr(&plugin.manifest))
            .map(|plugin| (plugin.manifest.provider.id.clone(), plugin))
            .collect();
        for profile in &mut settings.profiles {
            if (profile.kind.starts_with("plugin:") || profile.kind.starts_with("model-pack:"))
                && !installed.contains_key(&profile.id)
            {
                profile.enabled = false;
            }
        }
        for (provider_id, plugin) in installed {
            let provider = &plugin.manifest.provider;
            let profile_kind = if plugin.manifest.runtime.kind == "model-pack" {
                format!("model-pack:{}", plugin.manifest.id)
            } else {
                format!("plugin:{}", plugin.manifest.id)
            };
            match settings
                .profiles
                .iter_mut()
                .find(|profile| profile.id == provider_id)
            {
                Some(profile) => {
                    profile.keep_loaded = profile.keep_loaded
                        && profile.kind == profile_kind
                        && plugin.manifest.model_pack.as_ref().is_some_and(|pack| {
                            super::local_asr::cache::supports_residency(&pack.engine)
                        });
                    profile.kind = profile_kind.clone();
                    profile.display_name = provider.display_name.clone();
                    profile.auth_kind = provider.auth_kind.clone();
                    profile.capabilities = provider.capabilities.clone();
                    profile.config_fields = provider.config_fields.clone();
                    profile.actions = provider.actions.clone();
                    merge_missing_config(&mut profile.config, &provider.config);
                }
                None => settings.profiles.push(ProviderProfile {
                    // 标点模型小、每次听写都要用，默认常驻，免得每次多等一次加载。
                    keep_loaded: plugin
                        .manifest
                        .model_pack
                        .as_ref()
                        .is_some_and(|pack| pack.engine == "sherpa-onnx-punctuation"),
                    id: provider.id.clone(),
                    kind: profile_kind,
                    display_name: provider.display_name.clone(),
                    auth_kind: provider.auth_kind.clone(),
                    capabilities: provider.capabilities.clone(),
                    enabled: true,
                    config: provider.config.clone(),
                    config_fields: provider.config_fields.clone(),
                    actions: provider.actions.clone(),
                }),
            }
            if provider
                .capabilities
                .iter()
                .any(|capability| capability == "llm")
            {
                let declared = plugin
                    .manifest
                    .capabilities
                    .iter()
                    .filter(|capability| capability.kind == "llm")
                    .map(|capability| super::LlmModelConfig::remote(capability.model_id.clone()))
                    .collect::<Vec<_>>();
                if let Some(profile) = settings
                    .profiles
                    .iter_mut()
                    .find(|profile| profile.id == provider_id)
                {
                    let existing = super::llm_models_from_config(&profile.config);
                    let models = declared
                        .into_iter()
                        .map(|mut model| {
                            if let Some(saved) =
                                existing.iter().find(|saved| saved.name == model.name)
                            {
                                model.reasoning_effort = saved.reasoning_effort.clone();
                                model.temperature = saved.temperature;
                                model.max_tokens = saved.max_tokens;
                            }
                            model
                        })
                        .collect::<Vec<_>>();
                    super::set_llm_models(&mut profile.config, &models).ok();
                    let selected = profile
                        .config
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if !models.iter().any(|model| model.name == selected) {
                        if let Some(first) = models.first() {
                            profile.config["model"] = Value::String(first.name.clone());
                        }
                    }
                }
            }
        }
        *settings = super::normalize_settings(settings.clone());
    }

    /// 首次安装或卸载后重装指定插件时，确保其供应商配置处于启用状态（保留先前保存的非敏感配置）。
    pub fn enable_plugin_profile(&self, settings: &mut ProviderSettings, plugin_id: &str) {
        let Some(plugin) = self
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.id == plugin_id)
        else {
            return;
        };
        let provider_id = &plugin.manifest.provider.id;
        if let Some(profile) = settings.profiles.iter_mut().find(|profile| {
            profile.id == *provider_id
                && (profile.kind.starts_with("plugin:") || profile.kind.starts_with("model-pack:"))
        }) {
            profile.enabled = true;
            *settings = super::normalize_settings(settings.clone());
        }
    }

    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }

    /// 用临时注册表试装候选目录，同 ID 的旧版本由注册入口排除。
    pub(crate) fn check_replacement(mut self, root: &Path, id: &str, keys: &HashMap<String,String>) -> Result<(),String> {
        let loaded = load_manifest(root, &root.join(MANIFEST_FILE_NAME), keys);
        self.errors.clear();
        self.register_loaded_plugin(root, id, loaded);
        match self.errors.pop() {
            Some(error) => Err(error.message),
            None => Ok(()),
        }
    }

    pub fn remove_plugin(&mut self, plugin_id: &str) -> bool {
        let before = self.plugins.len();
        self.plugins.retain(|plugin| plugin.manifest.id != plugin_id);
        self.plugins.len() != before
    }

    /// 原子合入已由 `load_single_installed_plugin` 加载并验签的单个插件，避免跨异步边界覆盖整张注册表。
    pub fn apply_loaded_plugin(&mut self, entry: LoadedPluginEntry) {
        self.register_loaded_plugin(&entry.plugin_root, &entry.dir_name, entry.loaded);
    }

    /// 全量扫描与单包增量安装共用的唯一校验与入表入口（含目录名一致性、去重与 SDK 能力注册校验）。
    fn register_loaded_plugin(
        &mut self,
        plugin_root: &Path,
        dir_name: &str,
        loaded: Result<InstalledPlugin, String>,
    ) {
        let manifest_path = plugin_root.join(MANIFEST_FILE_NAME);
        let root_str = plugin_root.display().to_string();
        let manifest_str = manifest_path.display().to_string();
        self.errors
            .retain(|error| error.path != root_str && error.path != manifest_str);
        self.plugins.retain(|plugin| plugin.manifest.id != dir_name);

        let plugin = match loaded {
            Ok(plugin) => plugin,
            Err(message) => {
                self.errors.push(PluginLoadError {
                    path: manifest_str,
                    message,
                });
                return;
            }
        };
        if plugin.manifest.id != dir_name {
            self.errors.push(PluginLoadError {
                path: root_str,
                message: format!(
                    "插件目录名 {dir_name} 与 manifest.id ({}) 不一致，已拒绝加载",
                    plugin.manifest.id
                ),
            });
            return;
        }
        let manifest = &plugin.manifest;
        // 旧包只进入管理清单，不占用内置供应商与模型的 ID。
        if is_superseded_ppocr(manifest) {
            if !self
                .plugins
                .iter()
                .any(|existing| existing.manifest.id == manifest.id)
            {
                self.plugins.push(plugin);
                self.plugins
                    .sort_by(|left, right| left.manifest.id.cmp(&right.manifest.id));
            }
            return;
        }
        let mut ids = HashSet::new();
        let mut provider_ids = super::builtin_profiles()
            .into_iter()
            .map(|profile| profile.id)
            .collect::<HashSet<_>>();
        let mut model_ids = super::registry::models()
            .iter()
            .map(|model| model.id.clone())
            .collect::<HashSet<_>>();
        for existing in &self.plugins {
            if is_superseded_ppocr(&existing.manifest) {
                continue;
            }
            ids.insert(existing.manifest.id.as_str());
            provider_ids.insert(existing.manifest.provider.id.clone());
            model_ids.extend(existing.models.iter().map(|model| model.id.clone()));
        }
        let duplicate = ids.contains(manifest.id.as_str())
            || provider_ids.contains(&manifest.provider.id)
            || manifest
                .models
                .iter()
                .any(|model| model_ids.contains(model.id()));
        if duplicate {
            self.errors.push(PluginLoadError {
                path: manifest_str,
                message: "插件、供应商或模型 ID 与已加载插件重复".into(),
            });
            return;
        }
        if manifest.runtime.kind == "javascript" {
            let mut definitions = self
                .plugins
                .iter()
                .filter(|installed| installed.manifest.runtime.kind == "javascript")
                .map(|installed| {
                    (
                        installed.manifest.id.as_str(),
                        installed.manifest.source.namespace.as_str(),
                        installed.manifest.capabilities.as_slice(),
                    )
                })
                .collect::<Vec<_>>();
            definitions.push((
                manifest.id.as_str(),
                manifest.source.namespace.as_str(),
                manifest.capabilities.as_slice(),
            ));
            if let Err(message) =
                super::plugin_capability::validate_registry_with_sdk(&definitions)
            {
                self.errors.push(PluginLoadError {
                    path: manifest_str,
                    message,
                });
                return;
            }
        }
        self.plugins.push(plugin);
        self.plugins
            .sort_by(|left, right| left.manifest.id.cmp(&right.manifest.id));
    }

    #[cfg(test)]
    fn upsert_from_dir(
        &mut self,
        plugin_root: &Path,
        trusted: &HashMap<String, String>,
    ) -> Result<(), String> {
        let dir_name = plugin_root
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("非法插件目录：{}", plugin_root.display()))?;
        let manifest_path = plugin_root.join(MANIFEST_FILE_NAME);
        let loaded = load_manifest(plugin_root, &manifest_path, trusted);
        self.register_loaded_plugin(plugin_root, dir_name, loaded);
        Ok(())
    }
}

fn models_dir_from_plugin_root(plugin_root: &Path) -> PathBuf {
    plugin_root
        .parent()
        .and_then(Path::parent)
        .unwrap_or(plugin_root)
        .join("models")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn adapt_skill_v5_template_matches_host_manifest_contract() {
        let root = std::env::temp_dir().join(format!(
            "sayit-adapt-skill-template-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(root.join("connector")).unwrap();
        std::fs::write(
            root.join("manifest.json"),
            include_str!(
                "../../../.codex/skills/adapt-sayit-provider/assets/plugin-template/manifest.json"
            ),
        )
        .unwrap();
        std::fs::write(
            root.join("connector/index.js"),
            include_str!("../../../.codex/skills/adapt-sayit-provider/assets/plugin-template/connector/index.js"),
        )
        .unwrap();

        let manifest = validate_plugin_dir(&root).unwrap();
        assert_eq!(manifest.api_version, PLUGIN_API_VERSION);
        assert_eq!(manifest.runtime.kind, "javascript");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn minimal_llm_fixture_matches_v5_sdk_contract() {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = if cfg!(sayit_sdk_host) {
            manifest_dir.join("../../tests/fixtures/plugin-llm-v5")
        } else {
            manifest_dir.join("tests/fixtures/plugin-llm-v5")
        };
        let manifest = validate_plugin_dir(&root).unwrap();
        assert_eq!(manifest.api_version, PLUGIN_API_VERSION);
        assert_eq!(manifest.capabilities[0].kind, "llm");
        assert_eq!(
            manifest.capabilities[0].accepted_input_kinds,
            ["text", "image"]
        );
    }

    #[test]
    fn rejects_entrypoint_escape() {
        let root = std::env::temp_dir();
        assert!(safe_entrypoint(&root, "../bad.js").is_err());
        assert!(safe_entrypoint(&root, "connector/index.js").is_ok());
    }

    #[test]
    fn plugin_ids_are_portable() {
        assert!(validate_id("插件", "web-provider.1").is_ok());
        assert!(validate_id("插件", "供应商").is_err());
        assert!(validate_id("插件", "Upper").is_err());
    }

    pub(crate) fn write_plugin_fixture(dir: &Path, id: &str, version: &str) {
        let connector = dir.join("connector");
        std::fs::create_dir_all(&connector).unwrap();
        std::fs::write(connector.join("index.js"), b"export default () => ({})").unwrap();
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "apiVersion": 5,
                "id": id,
                "name": "Fixture",
                "version": version,
                "provider": {
                    "id": id,
                    "displayName": "Fixture",
                    "capabilities": ["asr"],
                    "config": { "token": "" },
                    "configFields": [{ "key": "token", "label": "Token", "fieldType": "password", "secret": false }]
                },
                "source": { "namespace": id },
                "capabilities": [{
                    "moduleId": format!("{id}.speech-recognition.rt"),
                    "kind": "speech-recognition", "providerIds": [id],
                    "modelId": format!("{id}-rt"), "operations": ["speech-recognition"],
                    "features": ["streaming"], "tags": [],
                    "executionModes": ["realtime"]
                }],
                "models": [{
                    "id": format!("{id}-rt"), "label": "RT",
                    "providerId": id,
                    "capabilityId": format!("{id}.speech-recognition.rt")
                }],
                "runtime": { "kind": "javascript", "entrypoint": "connector/index.js", "hostApiVersion": 1, "permissions": [], "network": {"allowedHosts": []} }
            }))
            .unwrap(),
        )
        .unwrap();
    }

    /// 回归：安装/预览过程中的暂存目录哪怕残留在 plugins/ 里，也绝不能被当成
    /// 已安装插件加载。
    ///
    /// 这些目录里有完整的 manifest.json。预览一个 .sayit 时整包就会被解开，若用户
    /// 随后点了「取消」而清理又失败（Windows 上杀软持句柄很常见）或进程被杀，
    /// 残骸留在这里就等于「预览 == 安装」——未经批准的插件下次启动被注册、
    /// 自动启用并执行代码。
    #[test]
    fn staging_leftovers_are_never_loaded_as_installed_plugins() {
        let root = std::env::temp_dir().join(format!("sayit-staging-skip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        write_plugin_fixture(&root.join(".preview-0f0f"), "previewed", "1.0.0");
        write_plugin_fixture(&root.join(".archive-1a1a"), "archived", "1.0.0");
        write_plugin_fixture(&root.join(".install-x-2b2b"), "installing", "1.0.0");

        let registry = load_registry_from(&root).unwrap();

        assert!(registry.plugins.is_empty(), "暂存目录不得被加载为插件");
        assert!(
            registry.errors.is_empty(),
            "暂存目录应当被直接跳过，而不是当成加载失败的插件报错"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 回归：升级残留的 `.replace-*` 旧副本不得盖过真正的新版本。
    ///
    /// 目录按文件名排序，'.'(0x2E) 排在字母数字之前，所以 `.replace-<id>-*` 会
    /// 先被加载并占用该 ID，真正的新版本随后被判成「ID 重复」丢弃——用户重装
    /// 多少次跑的都还是旧版本。
    #[test]
    fn replace_leftover_does_not_shadow_the_real_plugin() {
        let root =
            std::env::temp_dir().join(format!("sayit-staging-shadow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        write_plugin_fixture(&root.join(".replace-demo-9c9c"), "demo", "1.0.0");
        write_plugin_fixture(&root.join("demo"), "demo", "2.0.0");

        let registry = load_registry_from(&root).unwrap();

        assert_eq!(registry.plugins.len(), 1);
        assert_eq!(
            registry.plugins[0].manifest.version, "2.0.0",
            "应当加载真正的新版本，而不是排序靠前的 .replace-* 旧副本"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn loads_manifest_and_merges_provider_profile() {
        let root = std::env::temp_dir().join(format!("sayit-plugin-test-{}", std::process::id()));
        let plugin = root.join("test-provider");
        let connector = plugin.join("connector");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&connector).unwrap();
        std::fs::write(connector.join("index.js"), b"export default () => ({})").unwrap();
        std::fs::write(
            plugin.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "apiVersion": 5,
                "id": "test-provider",
                "name": "Test Provider",
                "version": "1.0.0",
                "provider": {
                    "id": "test-provider",
                    "displayName": "Test Provider",
                    "capabilities": ["asr"],
                    "config": { "token": "" },
                    "configFields": [{ "key": "token", "label": "Token", "fieldType": "password", "secret": false }]
                },
                "source": { "namespace": "test-provider" },
                "capabilities": [{
                    "moduleId": "test-provider.speech-recognition.test-realtime",
                    "kind": "speech-recognition", "providerIds": ["test-provider"],
                    "modelId": "test-realtime", "operations": ["speech-recognition"],
                    "features": ["streaming", "partial-results"], "tags": [],
                    "executionModes": ["realtime"]
                }],
                "models": [{
                    "id": "test-realtime", "label": "Test Realtime",
                    "providerId": "test-provider",
                    "capabilityId": "test-provider.speech-recognition.test-realtime"
                }],
                "runtime": { "kind": "javascript", "entrypoint": "connector/index.js", "hostApiVersion": 1, "permissions": ["network"], "network": {"allowedHosts": ["api.example.com"]} }
            }))
            .unwrap(),
        )
        .unwrap();
        let mut registry = load_registry_from(&root).unwrap();
        assert_eq!(
            registry.snapshot_with_provider_settings(None).plugins.len(),
            1
        );
        let mut settings = ProviderSettings::default();
        registry.merge_provider_profiles(&mut settings);
        {
            let profile = settings
                .profiles
                .iter_mut()
                .find(|profile| profile.id == "test-provider")
                .unwrap();
            assert_eq!(profile.kind, "plugin:test-provider");
            assert_eq!(profile.config_fields[0].key, "token");
            assert!(super::super::config_fields_for(profile)[0].secret);
            profile.enabled = false;
        }
        assert_eq!(
            registry
                .runtime_for_provider("test-provider")
                .unwrap()
                .unwrap()
                .secret_fields,
            vec!["token"]
        );
        registry.merge_provider_profiles(&mut settings);
        let disabled = settings
            .profiles
            .iter()
            .find(|profile| profile.id == "test-provider")
            .unwrap();
        assert!(!disabled.enabled);
        let snapshot = registry.snapshot_with_provider_settings(Some(&settings));
        assert!(!snapshot.plugins[0].enabled);
        registry.enable_plugin_profile(&mut settings, "test-provider");
        let reenabled = registry.snapshot_with_provider_settings(Some(&settings));
        assert!(reenabled.plugins[0].enabled);

        // 增量更新与移除：无需全盘重扫即可完成版本替换和卸载清理。
        assert!(registry.remove_plugin("test-provider"));
        assert!(registry.snapshot_with_provider_settings(Some(&settings)).plugins.is_empty());
        registry.upsert_from_dir(&plugin, &HashMap::new()).unwrap();
        assert_eq!(registry.snapshot_with_provider_settings(Some(&settings)).plugins.len(), 1);

        // 增量合入遇到冲突（同 providerId）时拒绝入表并记录错误，修复后可自动清掉旧错误。
        let conflict = root.join("conflict-provider");
        std::fs::create_dir_all(conflict.join("connector")).unwrap();
        std::fs::write(conflict.join("connector/index.js"), b"export default () => ({})").unwrap();
        std::fs::write(
            conflict.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "apiVersion": 5,
                "id": "conflict-provider",
                "name": "Conflict Provider",
                "version": "1.0.0",
                "provider": { "id": "test-provider", "displayName": "Conflict", "capabilities": ["asr"], "config": {}, "configFields": [] },
                "source": { "namespace": "conflict-provider" },
                "capabilities": [{
                    "moduleId": "conflict-provider.speech-recognition.conflict-rt",
                    "kind": "speech-recognition", "providerIds": ["test-provider"],
                    "modelId": "conflict-rt", "operations": ["speech-recognition"],
                    "features": ["streaming"], "tags": [], "executionModes": ["realtime"]
                }],
                "models": [{
                    "id": "conflict-rt", "label": "Conflict RT",
                    "providerId": "test-provider",
                    "capabilityId": "conflict-provider.speech-recognition.conflict-rt"
                }],
                "runtime": { "kind": "javascript", "entrypoint": "connector/index.js", "hostApiVersion": 1, "permissions": [], "network": {"allowedHosts": []} }
            }))
            .unwrap(),
        )
        .unwrap();
        registry.upsert_from_dir(&conflict, &HashMap::new()).unwrap();
        assert!(registry.has_errors());
        assert_eq!(registry.snapshot_with_provider_settings(Some(&settings)).plugins.len(), 1);

        // 修复 providerId 后再次增量合入，旧错误应自动清除并成功加载。
        write_plugin_fixture(&conflict, "conflict-provider", "1.0.1");
        registry.upsert_from_dir(&conflict, &HashMap::new()).unwrap();
        assert!(!registry.has_errors());
        assert_eq!(registry.snapshot_with_provider_settings(Some(&settings)).plugins.len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn loads_v5_privileged_multicapability_manifest_without_provider_specific_code() {
        let root = std::env::temp_dir().join(format!("sayit-plugin-v2-{}", uuid::Uuid::new_v4()));
        let plugin = root.join("web-provider");
        std::fs::create_dir_all(plugin.join("connector")).unwrap();
        std::fs::write(
            plugin.join("connector/index.js"),
            b"export default () => ({})",
        )
        .unwrap();
        std::fs::write(
            plugin.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "apiVersion": 5,
                "id": "web-provider", "name": "Web Provider", "version": "1.0.0",
                "provider": {
                    "id": "web-provider", "displayName": "Web Provider",
                    "capabilities": ["asr", "translation", "customization"], "config": {},
                    "actions": ["openLogin", "syncSession", "clearSession", "diagnose"]
                },
                "source": {"namespace":"web-provider"},
                "capabilities": [
                    {"moduleId":"web-provider.speech-recognition.web-live","kind":"speech-recognition","providerIds":["web-provider"],"modelId":"web-live","operations":["speech-recognition"],"features":["streaming","partial-results","vocabulary"],"tags":[],"executionModes":["realtime"]},
                    {"moduleId":"web-provider.speech-recognition.web-file","kind":"speech-recognition","providerIds":["web-provider"],"modelId":"web-file","operations":["speech-recognition"],"features":["timestamps","vocabulary"],"tags":[],"executionModes":["request-response"]},
                    {"moduleId":"web-provider.translation.web-translation","kind":"translation","providerIds":["web-provider"],"modelId":"web-translation","operations":["translation"],"features":["streaming"],"tags":[],"executionModes":["event-stream"]}
                ],
                "models": [
                    {"id":"web-live","label":"Live","providerId":"web-provider","capabilityId":"web-provider.speech-recognition.web-live"},
                    {"id":"web-file","label":"File","providerId":"web-provider","capabilityId":"web-provider.speech-recognition.web-file"},
                    {"id":"web-translation","label":"Translation","providerId":"web-provider","capabilityId":"web-provider.translation.web-translation"}
                ],
                "runtime": {"entrypoint":"connector/index.js","hostApiVersion":1,"permissions":["network","browserSession","cookies"],"network":{"allowedHosts":["vendor.example"]}},
                "browserSession": {
                    "loginUrl":"https://vendor.example/login",
                    "allowedUrls":["https://vendor.example/"],
                    "requiredCookieNames":["sessionid","temporary-url"],
                    "initializationScript":"window.__capture = true;",
                    "capturedUrlCookie": {
                        "cookieName":"temporary-url",
                        "maxAgeMs":60000,
                        "freshnessSlackMs":5000,
                        "url": {"scheme":"wss","host":"stream.vendor.example","path":"/v1/live","requiredQueryNames":["signature"]}
                    }
                }
            })).unwrap(),
        ).unwrap();
        let registry = load_registry_from(&root).unwrap();
        let snapshot = registry.snapshot_with_provider_settings(None);
        assert_eq!(snapshot.plugins.len(), 1);
        assert!(snapshot.plugins[0].has_browser_session);
        assert_eq!(
            registry
                .browser_for_provider("web-provider")
                .unwrap()
                .required_cookie_names,
            vec!["sessionid", "temporary-url"]
        );
        assert_eq!(
            registry
                .runtime_for_provider("web-provider")
                .unwrap()
                .unwrap()
                .browser_session
                .unwrap()
                .captured_url_cookie
                .unwrap()
                .url
                .host,
            "stream.vendor.example"
        );
        assert_eq!(registry.models().count(), 3);
        assert_eq!(
            registry.model("web-translation").unwrap().category,
            "translation"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    fn write_ocr_manifest(root: &Path, api_version: u32) {
        std::fs::create_dir_all(root.join("connector")).unwrap();
        std::fs::write(
            root.join("connector/index.js"),
            b"export default () => ({})",
        )
        .unwrap();
        std::fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "apiVersion": api_version,
                "id": "ocr-provider",
                "name": "OCR Provider",
                "version": "1.0.0",
                "provider": {
                    "id": "ocr-provider",
                    "displayName": "OCR Provider",
                    "capabilities": ["ocr"],
                    "config": {}
                },
                "source": {"namespace":"ocr-provider"},
                "capabilities": [],
                "models": [],
                "runtime": { "kind": "javascript", "entrypoint": "connector/index.js", "hostApiVersion": 1 }
            }))
            .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn v5_ocr_only_plugin_loads_without_models() {
        let root = std::env::temp_dir().join(format!("sayit-plugin-ocr-{}", uuid::Uuid::new_v4()));
        write_ocr_manifest(&root, 5);
        let manifest = validate_plugin_dir(&root).unwrap();
        assert_eq!(manifest.provider.capabilities, vec!["ocr"]);
        assert!(manifest.models.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_v3_and_v4_without_compatibility_branches() {
        for version in [3, 4] {
            let root = std::env::temp_dir().join(format!(
                "sayit-plugin-old-v{version}-{}",
                uuid::Uuid::new_v4()
            ));
            write_ocr_manifest(&root, version);
            let error = validate_plugin_dir(&root).unwrap_err();
            assert!(error.contains("插件 API 仅支持 v5"), "{error}");
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn rejects_api_version_above_current() {
        let root = std::env::temp_dir().join(format!("sayit-plugin-v6-{}", uuid::Uuid::new_v4()));
        write_ocr_manifest(&root, 6);
        let error = validate_plugin_dir(&root).unwrap_err();
        assert!(error.contains("插件 API 仅支持 v5"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_v2_before_runtime_compatibility_checks() {
        let root =
            std::env::temp_dir().join(format!("sayit-plugin-legacy-{}", uuid::Uuid::new_v4()));
        write_ocr_manifest(&root, 2);
        let error = validate_plugin_dir(&root).unwrap_err();
        assert!(error.contains("插件 API 仅支持 v5"));
        std::fs::remove_dir_all(root).unwrap();
    }

    fn model_pack_manifest() -> Value {
        serde_json::json!({
            "apiVersion": 5,
            "id": "local-paraformer",
            "name": "Local Paraformer",
            "version": "1.0.0",
            "provider": {
                "id": "local-paraformer",
                "displayName": "Local Paraformer",
                "capabilities": ["asr"],
                "config": {}
            },
            "source": {"namespace":"local-paraformer"},
            "capabilities": [],
            "models": [{
                "id": "local-paraformer-live",
                "label": "Local Paraformer",
                "providerId": "local-paraformer",
                "category": "realtime",
                "protocol": "local-sherpa-online",
                "supportsVocabulary": false,
                "supportsAlignmentTimestamps": false,
                "scenes": ["dictationRealtime", "subtitles"],
                "isDefaultRealtime": false,
                "isDefaultFile": false
            }],
            "runtime": { "kind": "model-pack" },
            "modelPack": {
                "engine": "sherpa-onnx-online",
                "files": [{
                    "path": "model.bin",
                    "sha256": "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881",
                    "sizeBytes": 1
                }],
                "params": { "encoder": "model.bin", "decoder": "model.bin", "tokens": "model.bin" }
            }
        })
    }

    #[test]
    fn legacy_ppocr_is_listed_as_superseded_without_registering_or_changing_files() {
        let root =
            std::env::temp_dir().join(format!("sayit-legacy-ppocr-{}", uuid::Uuid::new_v4()));
        let plugin_dir = root
            .join("plugins")
            .join(super::super::LEGACY_PPOCR_PACK_ID);
        let model_dir = root.join("models").join(super::super::LEGACY_PPOCR_PACK_ID);
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::create_dir_all(&model_dir).unwrap();
        std::fs::write(model_dir.join("model.bin"), b"keep old bytes").unwrap();
        let mut value = model_pack_manifest();
        value["id"] = serde_json::json!(super::super::LEGACY_PPOCR_PACK_ID);
        value["provider"]["id"] = serde_json::json!(super::super::PPOCR_PROVIDER_ID);
        value["provider"]["capabilities"] = serde_json::json!(["ocr"]);
        value["source"]["namespace"] = value["id"].clone();
        value["models"][0]["id"] = serde_json::json!(super::super::PPOCR_MODEL_ID);
        value["models"][0]["providerId"] = value["provider"]["id"].clone();
        value["models"][0]["category"] = serde_json::json!("ocr");
        value["models"][0]["protocol"] = serde_json::json!("local-ppocr-mnn");
        value["models"][0]["scenes"] = serde_json::json!(["activeAppContext"]);
        value["modelPack"]["engine"] = serde_json::json!("ppocr-mnn");
        value["modelPack"]["params"] = serde_json::json!({"detModel":"model.bin","recModel":"model.bin","charset":"model.bin"});
        let bytes = serde_json::to_vec(&value).unwrap();
        std::fs::write(plugin_dir.join("manifest.json"), &bytes).unwrap();
        let registry = load_registry_from(&root.join("plugins")).unwrap();
        assert!(registry.errors.is_empty(), "{:?}", registry.errors);
        assert_eq!(registry.models().count(), 0);
        assert!(registry
            .local_model_for_model(super::super::PPOCR_MODEL_ID)
            .is_none());
        assert!(registry
            .model_pack_for_plugin(super::super::LEGACY_PPOCR_PACK_ID)
            .is_none());
        let mut settings = ProviderSettings::default();
        let mut old = super::super::ppocr_profile();
        old.kind = format!("model-pack:{}", super::super::LEGACY_PPOCR_PACK_ID);
        settings.profiles.retain(|p| p.id != old.id);
        settings.profiles.push(old);
        registry.merge_provider_profiles(&mut settings);
        let builtin = settings
            .profiles
            .iter()
            .filter(|p| p.id == super::super::PPOCR_PROVIDER_ID)
            .collect::<Vec<_>>();
        assert_eq!(builtin.len(), 1);
        assert_eq!(builtin[0].kind, "builtin-ppocr");
        assert!(builtin[0].enabled);
        let snapshot = registry.snapshot_with_provider_settings(Some(&settings));
        assert_eq!(
            snapshot.plugins[0].model_pack.as_ref().unwrap().state,
            "superseded"
        );
        assert!(!snapshot.plugins[0].enabled);
        assert_eq!(
            std::fs::read(plugin_dir.join("manifest.json")).unwrap(),
            bytes
        );
        assert_eq!(
            std::fs::read(model_dir.join("model.bin")).unwrap(),
            b"keep old bytes"
        );
        let manifest: PluginManifest = serde_json::from_value(value).unwrap();
        assert!(
            super::super::plugin_package::ensure_model_pack_installable(&manifest)
                .unwrap_err()
                .contains("已随应用内置")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn v5_embedded_model_pack_is_valid_without_javascript() {
        let root = std::env::temp_dir().join(format!("sayit-model-pack-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("model.bin"), b"x").unwrap();
        std::fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&model_pack_manifest()).unwrap(),
        )
        .unwrap();
        let manifest = validate_plugin_dir(&root).unwrap();
        assert_eq!(manifest.runtime.kind, "model-pack");
        assert!(manifest.runtime.entrypoint.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn model_pack_rejects_code_network_and_translation() {
        let root =
            std::env::temp_dir().join(format!("sayit-model-pack-bad-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("model.bin"), b"x").unwrap();
        let mut value = model_pack_manifest();
        value["runtime"]["entrypoint"] = Value::String("connector/index.js".into());
        value["runtime"]["permissions"] = serde_json::json!(["network"]);
        value["provider"]["capabilities"] = serde_json::json!(["translation"]);
        std::fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        let error = validate_plugin_dir(&root).unwrap_err();
        assert!(error.contains("模型包能力只允许 asr、ocr、punctuation 或 polish"));
        std::fs::remove_dir_all(root).unwrap();
    }
    fn resident_registry(root: &Path) -> PluginRegistry {
        let manifest: PluginManifest = serde_json::from_value(model_pack_manifest()).unwrap();
        PluginRegistry {
            plugins: vec![InstalledPlugin {
                root: root.join("plugins").join(&manifest.id),
                manifest,
                models: vec![],
                trust: "unsigned".into(),
            }],
            errors: vec![],
        }
    }

    #[test]
    fn provider_id_duplicates_registry_merge_keeps_first_model_pack_settings() {
        let registry = resident_registry(&std::env::temp_dir());
        let provider = &registry.plugins[0].manifest.provider;
        let mut settings: ProviderSettings =
            serde_json::from_str(include_str!("fixtures/duplicate-profiles.json")).unwrap();
        let profile = settings.profiles.last_mut().unwrap();
        profile.id = provider.id.clone();
        profile.kind = format!("model-pack:{}", registry.plugins[0].manifest.id);
        profile.config = serde_json::json!({"sampleRate": 16000});
        let mut duplicate = profile.clone();
        duplicate.keep_loaded = false;
        duplicate.config = serde_json::json!({"sampleRate": 8000});
        settings.profiles.push(duplicate);
        settings.defaults.asr = provider.id.clone();
        let expected_profile_count = super::super::builtin_profiles().len() + 1;
        let mut expected = None;
        for _ in 0..3 {
            registry.merge_provider_profiles(&mut settings);
            assert_eq!(settings.profiles.len(), expected_profile_count);
            assert_eq!(
                settings
                    .profiles
                    .iter()
                    .map(|p| &p.id)
                    .collect::<HashSet<_>>()
                    .len(),
                expected_profile_count
            );
            let profile = super::super::find_profile(&settings, &provider.id).unwrap();
            assert!(profile.keep_loaded);
            assert!(profile.enabled);
            assert_eq!(profile.config["sampleRate"], 16000);
            assert_eq!(settings.defaults.asr, provider.id);
            let snapshot = serde_json::to_value(&settings).unwrap();
            if let Some(expected) = &expected {
                assert_eq!(&snapshot, expected);
            } else {
                expected = Some(snapshot);
            }
        }
    }

    #[test]
    fn keep_loaded_survives_normalization_sync_and_roundtrip() {
        let root = std::env::temp_dir().join(format!("sayit-resident-{}", uuid::Uuid::new_v4()));
        let registry = resident_registry(&root);
        let id = &registry.plugins[0].manifest.id;
        let spec = registry.model_pack_for_plugin(id).unwrap();
        std::fs::create_dir_all(&spec.model_dir).unwrap();
        std::fs::write(spec.model_dir.join("model.bin"), b"x").unwrap();
        let mut settings = ProviderSettings::default();
        registry.merge_provider_profiles(&mut settings);
        let profile = settings
            .profiles
            .iter()
            .find(|profile| profile.id == spec.provider_id)
            .unwrap();
        assert!(!profile.keep_loaded);
        let mut legacy = serde_json::to_value(profile).unwrap();
        legacy.as_object_mut().unwrap().remove("keepLoaded");
        assert!(
            !serde_json::from_value::<ProviderProfile>(legacy)
                .unwrap()
                .keep_loaded
        );
        registry.set_keep_loaded(&mut settings, id, true).unwrap();
        settings = super::super::normalize_settings(settings);
        settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        registry.merge_provider_profiles(&mut settings);
        let in_use = HashSet::from([registry.plugins[0].manifest.models[0].id().to_string()]);
        assert_eq!(registry.resident_model_specs(&settings, &in_use).len(), 1);
        // 开了常驻但没有功能选用它：不加载。
        assert!(registry
            .resident_model_specs(&settings, &HashSet::new())
            .is_empty());
        let snapshot = registry.snapshot_with_provider_settings(Some(&settings));
        assert!(snapshot.plugins[0].model_pack.as_ref().unwrap().keep_loaded);
        registry.set_keep_loaded(&mut settings, id, false).unwrap();
        assert!(registry
            .resident_model_specs(&settings, &in_use)
            .is_empty());
        registry.set_keep_loaded(&mut settings, id, true).unwrap();
        settings
            .profiles
            .iter_mut()
            .find(|profile| profile.id == spec.provider_id)
            .unwrap()
            .enabled = false;
        assert!(registry
            .resident_model_specs(&settings, &in_use)
            .is_empty());
        assert!(registry
            .set_keep_loaded(&mut settings, id, true)
            .unwrap_err()
            .contains("启用"));
        PluginRegistry::default().merge_provider_profiles(&mut settings);
        let retained = settings
            .profiles
            .iter()
            .find(|profile| profile.id == spec.provider_id)
            .unwrap();
        assert!(retained.keep_loaded);
        assert!(!retained.enabled);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn model_pack_settings_survive_missing_registry_and_recovery() {
        let registry = resident_registry(&std::env::temp_dir());
        let provider_id = &registry.plugins[0].manifest.provider.id;
        for enabled in [false, true] {
            let mut settings = ProviderSettings::default();
            registry.merge_provider_profiles(&mut settings);
            let profile = settings
                .profiles
                .iter_mut()
                .find(|profile| &profile.id == provider_id)
                .unwrap();
            profile.keep_loaded = true;
            profile.enabled = enabled;
            let kind = profile.kind.clone();
            PluginRegistry::default().merge_provider_profiles(&mut settings);
            // 模拟扫描后的持久化与再次加载，缺失的包只能被停用，不能丢失设置。
            settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
            let profile = settings
                .profiles
                .iter()
                .find(|profile| &profile.id == provider_id)
                .unwrap();
            assert_eq!(profile.kind, kind);
            assert!(profile.keep_loaded);
            assert!(!profile.enabled);
            registry.merge_provider_profiles(&mut settings);
            let profile = settings
                .profiles
                .iter()
                .find(|profile| &profile.id == provider_id)
                .unwrap();
            assert!(profile.keep_loaded);
            assert!(!profile.enabled, "恢复扫描不能自动重新启用模型包");
        }
    }

    #[test]
    fn keep_loaded_rejects_missing_non_asr_and_not_ready_targets() {
        let root =
            std::env::temp_dir().join(format!("sayit-resident-invalid-{}", uuid::Uuid::new_v4()));
        let mut registry = resident_registry(&root);
        let id = registry.plugins[0].manifest.id.clone();
        let mut settings = ProviderSettings::default();
        registry.merge_provider_profiles(&mut settings);
        assert!(registry
            .set_keep_loaded(&mut settings, "missing", true)
            .is_err());
        assert!(registry
            .set_keep_loaded(&mut settings, "bailian", true)
            .is_err());
        assert!(registry
            .set_keep_loaded(&mut settings, &id, true)
            .unwrap_err()
            .contains("就绪"));
        registry.plugins[0]
            .manifest
            .model_pack
            .as_mut()
            .unwrap()
            .engine = "ppocr-mnn".into();
        assert!(registry
            .set_keep_loaded(&mut settings, &id, true)
            .unwrap_err()
            .contains("不支持"));
        registry.plugins[0].manifest.runtime.kind = "javascript".into();
        assert!(registry.set_keep_loaded(&mut settings, &id, true).is_err());
    }

    #[test]
    fn funasr_descriptor_matches_existing_host_model_pack_contract() {
        let value: Value = serde_json::from_str(include_str!(
            "../../../model-packs/funasr-nano-ctc-int8.json"
        ))
        .unwrap();
        let manifest: PluginManifest = serde_json::from_value(value["manifest"].clone()).unwrap();
        assert_eq!(manifest.id, "official.sherpa-funasr-nano-ctc");
        assert_eq!(manifest.models.len(), 2);
        let pack = manifest.model_pack.as_ref().unwrap();
        assert_eq!(pack.params["numThreads"], 4);
        assert_eq!(pack.engine, "sherpa-onnx-offline");
        assert!(pack
            .files
            .iter()
            .any(|file| file.path == "LICENSE-Fun-ASR.txt"));
        let root =
            std::env::temp_dir().join(format!("sayit-funasr-descriptor-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        validate_plugin_dir(&root).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn qwen3_asr_descriptor_binds_transcribe_engine_to_its_own_protocol() {
        let value: Value =
            serde_json::from_str(include_str!("../../../model-packs/qwen3-asr-1.7b-q5.json"))
                .unwrap();
        let mut manifest = value["manifest"].clone();
        let root =
            std::env::temp_dir().join(format!("sayit-qwen3-descriptor-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let write = |manifest: &Value| {
            std::fs::write(
                root.join("manifest.json"),
                serde_json::to_vec(manifest).unwrap(),
            )
            .unwrap()
        };
        write(&manifest);
        validate_plugin_dir(&root).unwrap();
        // sherpa 协议的模型会被界面当成没有标点、需要外挂标点模型。
        manifest["models"][0]["protocol"] = "local-sherpa-offline".into();
        write(&manifest);
        assert!(validate_plugin_dir(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn word_timestamps_follow_the_engine_not_the_manifest_claim() {
        let project = |json: &str, claim: bool| {
            let value: Value = serde_json::from_str(json).unwrap();
            let mut manifest: PluginManifest = serde_json::from_value(value["manifest"].clone()).unwrap();
            for model in &mut manifest.models {
                if let PluginModelDeclaration::Local(model) = model {
                    model.supports_alignment_timestamps = claim;
                }
            }
            project_manifest_models(&manifest)
                .unwrap()
                .into_iter()
                .find(|model| model.category == "file")
                .unwrap()
                .supports_alignment_timestamps
        };
        let qwen = include_str!("../../../model-packs/qwen3-asr-1.7b-q5.json");
        let cohere = include_str!("../../../model-packs/cohere-transcribe-2.0-q5.json");
        let cohere_nano = include_str!("../../../model-packs/cohere-transcribe-2.0-nano-q8.json");
        let sensevoice = include_str!("../../../model-packs/sensevoice-small-int8.json");
        assert!(!project(qwen, true));
        assert!(project(cohere, true));
        assert!(!project(cohere, false));
        assert!(project(cohere_nano, true));
        assert!(project(sensevoice, true));
        assert!(!project(sensevoice, false));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn polish_descriptor_needs_no_models_but_only_polish_capability() {
        let value: Value =
            serde_json::from_str(include_str!("../../../model-packs/polish-4b-q4.json")).unwrap();
        let mut manifest = value["manifest"].clone();
        let root =
            std::env::temp_dir().join(format!("sayit-polish-descriptor-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let write = |manifest: &Value| {
            std::fs::write(root.join("manifest.json"), serde_json::to_vec(manifest).unwrap())
                .unwrap()
        };
        write(&manifest);
        validate_plugin_dir(&root).unwrap();
        // 它不是通用大模型，不能混进其他用途的大模型列表。
        manifest["provider"]["capabilities"] = serde_json::json!(["polish", "llm"]);
        write(&manifest);
        assert!(validate_plugin_dir(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn punctuation_descriptor_needs_no_models_but_only_punctuation_capability() {
        let value: Value = serde_json::from_str(include_str!(
            "../../../model-packs/ct-punct-zh-en-int8.json"
        ))
        .unwrap();
        let mut manifest = value["manifest"].clone();
        let root =
            std::env::temp_dir().join(format!("sayit-punct-descriptor-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        for file in manifest["modelPack"]["files"].as_array().unwrap() {
            std::fs::write(root.join(file["path"].as_str().unwrap()), b"x").unwrap();
        }
        let write = |manifest: &Value| {
            std::fs::write(root.join("manifest.json"), serde_json::to_vec(manifest).unwrap())
                .unwrap()
        };
        write(&manifest);
        validate_plugin_dir(&root).unwrap();
        manifest["provider"]["capabilities"] = serde_json::json!(["asr", "punctuation"]);
        write(&manifest);
        assert!(validate_plugin_dir(&root)
            .unwrap_err()
            .contains("标点模型包必须且只能声明 punctuation 能力"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
