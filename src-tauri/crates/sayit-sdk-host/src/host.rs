//! 进程内直调宿主 API：取代 `sayit-sdk` 匿名管道子进程协议，直接通过 Rust 回调与通道驱动
//! `@henjicc/ai-sdk`、QuickJS v5 插件、ACP 常驻代理池、百炼热词同步、TTS 朗读与更新器。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::application::customization::{self, CustomizationPrefs};
use crate::application::updater::{
    self, AvailableUpdate as CanonicalAvailableUpdate, StandaloneCheckOutcome, UpdateProductPolicy,
};
use crate::providers::alibabacloud::{HotwordEntry, TranscriptionParams};
use crate::providers::credential_store::{CredentialKey, CredentialStore, CredentialStoreHandle};
use crate::providers::registry::{self, BuiltinSdkAsrRoute};
use crate::providers::sdk_runtime::{
    online::{BuiltinSdkRuntime, BuiltinSdkScope},
    SDK_FILE_RECOGNITION_LIMITS,
};
use crate::providers::shared_http::SharedHttpClient;
use crate::providers::{self, ProviderProfile, RequestCustomization};

pub use crate::nsh_wire::{AcpModelInfo, AcpModelOption, Bailian as BailianOptions};
pub use crate::providers::local_llm;

pub const PRODUCT_ID_PRODUCTION: &str = crate::nsh_wire::PRODUCT_ID_PRODUCTION;
pub const PRODUCT_ID_NSH_BETA: &str = crate::nsh_wire::NSH_PRODUCT_ID;
pub const NSH_UPDATER_CHANNEL: &str = crate::nsh_wire::NSH_UPDATER_CHANNEL;
pub const NSH_UPDATER_DISABLED_REASON: &str = crate::nsh_wire::NSH_UPDATER_DISABLED_REASON;

const OUTPUT_RATE: u32 = 16_000;
const BAILIAN_CUSTOMIZATION_URL: &str =
    "https://dashscope.aliyuncs.com/api/v1/services/audio/asr/customization";
const MAX_CUSTOM_BAILIAN_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

static CUSTOM_BAILIAN_HTTP: SharedHttpClient<reqwest::Client> = SharedHttpClient::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("百炼自定义实例热词 HTTP 客户端初始化失败")
});

// ---------- 语言与基础原语 ----------

pub fn set_ui_locale(pref: &str) {
    crate::i18n::set_preference(crate::i18n::LocalePreference::parse(Some(pref)));
}

pub fn current_ui_locale() -> &'static str {
    crate::i18n::current().as_str()
}

/// 非阻塞读取 Apple 系统本地语音识别可用性（仅读内存缓存，首次或过期时后台异步预热）。
pub fn apple_speech_available() -> bool {
    providers::apple_speech::runtime_available_cached()
}

/// 供关键业务路由读取 Apple 系统本地语音识别可用性：缓存已热则 O(1) 返回，冷缓存时同步探测一次避免空窗期误判。
pub fn apple_speech_available_for_routing() -> bool {
    providers::apple_speech::runtime_available_or_probe()
}

/// 主动在后台异步预热 Apple 系统本地语音识别状态缓存。
pub fn prewarm_apple_speech_available() {
    providers::apple_speech::prewarm_status_async();
}

/// 注册 Apple 系统本地语音识别状态就绪回调，供 UI 在后台异步预热完成或可用性变化时触发重绘。
#[cfg(target_os = "macos")]
pub fn set_apple_speech_ready_callback(cb: std::sync::Arc<dyn Fn() + Send + Sync>) {
    providers::apple_speech::set_ready_callback(cb);
}

/// 在释放时自动清零的敏感字符串包装。
#[derive(Clone, Default)]
pub struct SecretString(pub Zeroizing<String>);

impl SecretString {
    pub fn new(s: String) -> Self {
        Self(Zeroizing::new(s))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn into_zeroizing(self) -> Zeroizing<String> {
        self.0
    }
}

impl From<String> for SecretString {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}

impl From<&str> for SecretString {
    fn from(s: &str) -> Self {
        Self::new(s.to_owned())
    }
}

impl std::ops::Deref for SecretString {
    type Target = str;
    fn deref(&self) -> &str {
        self.0.as_str()
    }
}

impl Serialize for SecretString {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0.as_str())
    }
}

impl<'de> Deserialize<'de> for SecretString {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::new)
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

/// 跨同步/异步边界共享的取消标记句柄。
#[derive(Clone, Default)]
pub struct CancelFlag(Arc<crate::cancellation::CancellationFlag>);

impl CancelFlag {
    pub fn new(cancelled: bool) -> Self {
        Self(Arc::new(crate::cancellation::CancellationFlag::new(
            cancelled,
        )))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub fn load(&self, ordering: Ordering) -> bool {
        self.0.load(ordering)
    }

    pub fn store(&self, value: bool, ordering: Ordering) {
        self.0.store(value, ordering);
    }

    pub fn swap(&self, value: bool, ordering: Ordering) -> bool {
        self.0.swap(value, ordering)
    }

    pub async fn cancelled(&self) {
        self.0.cancelled().await;
    }

    pub(crate) fn inner(&self) -> Arc<crate::cancellation::CancellationFlag> {
        Arc::clone(&self.0)
    }
}

// ---------- 内部凭据隔离与公共辅助 ----------

struct ScopedKeys(Vec<(CredentialKey, Zeroizing<String>)>);

impl CredentialStore for ScopedKeys {
    fn get(&self, key: &CredentialKey) -> Result<Option<String>, String> {
        if let Some((_, secret)) = self.0.iter().find(|(k, _)| k == key) {
            return Ok(Some(secret.to_string()));
        }
        Err("凭据范围不匹配".into())
    }

    fn set(&self, _: &CredentialKey, _: &str) -> Result<(), String> {
        Err("只读凭据".into())
    }

    fn delete(&self, _: &CredentialKey) -> Result<(), String> {
        Err("只读凭据".into())
    }
}

fn credentials(id: &str, key: Zeroizing<String>) -> Result<CredentialStoreHandle, String> {
    if key.trim().is_empty() {
        return Err("请填写 API Key".into());
    }
    Ok(CredentialStoreHandle::from_store(Arc::new(ScopedKeys(
        vec![(CredentialKey::provider(id, "apiKey")?, key)],
    ))))
}

fn sync_connectors_home() {
    let custom = crate::current_hooks()
        .data_root
        .and_then(|cb| cb())
        .map(|root| root.join("connectors"));
    providers::plugin_package::native::set_custom_home(custom);
}

fn merge_non_sensitive_config(
    target: &mut Value,
    extra: serde_json::Map<String, Value>,
) {
    if extra.is_empty() {
        return;
    }
    if !target.is_object() {
        *target = json!({});
    }
    if let Some(obj) = target.as_object_mut() {
        for (k, v) in extra {
            if !providers::is_sensitive_config_key(&k) {
                obj.insert(k, v);
            }
        }
    }
}

fn bind_plugin_credentials(
    spec: providers::plugin::PluginRuntimeSpec,
    provider: &str,
    key: Zeroizing<String>,
    extra_secrets: BTreeMap<String, Zeroizing<String>>,
    browser_session: Option<Zeroizing<String>>,
) -> Result<(CredentialStoreHandle, providers::plugin::PluginRuntimeSpec), String> {
    let primary_field = spec
        .secret_fields
        .first()
        .map(String::as_str)
        .unwrap_or("apiKey");
    if !spec.secret_fields.is_empty()
        && key.trim().is_empty()
        && !extra_secrets
            .get(primary_field)
            .is_some_and(|v| !v.trim().is_empty())
    {
        return Err("请先配置插件密钥".into());
    }
    for field in spec.secret_fields.iter().skip(1) {
        if !extra_secrets
            .get(field)
            .is_some_and(|v| !v.trim().is_empty())
        {
            return Err(format!("请先配置插件密钥字段：{field}"));
        }
    }
    if spec.browser_session.is_some()
        && !browser_session
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty())
    {
        return Err("请先在插件页完成浏览器登录会话".into());
    }
    let mut scoped = Vec::new();
    let make_key = |field: &str| -> Result<CredentialKey, String> {
        match &spec.credential_provider_id {
            Some(shared) if spec.official_signed => CredentialKey::provider(shared, field),
            Some(_) => Err("插件不能使用内置供应商密钥".into()),
            None => CredentialKey::plugin(&spec.plugin_id, provider, field),
        }
    };
    if !key.trim().is_empty() {
        scoped.push((make_key(primary_field)?, key));
    }
    for (field, secret) in extra_secrets {
        if secret.trim().is_empty() || !spec.secret_fields.iter().any(|f| f == &field) {
            continue;
        }
        let ck = make_key(&field)?;
        if !scoped.iter().any(|(existing, _)| existing == &ck) {
            scoped.push((ck, secret));
        }
    }
    if let Some(session_json) = browser_session.filter(|s| !s.trim().is_empty()) {
        let ck = CredentialKey::plugin_session(&spec.plugin_id)?;
        scoped.push((ck, session_json));
    }
    let keys = CredentialStoreHandle::from_store(Arc::new(ScopedKeys(scoped)));
    let bound_spec = spec.bind_credentials(keys.clone());
    Ok((keys, bound_spec))
}

fn zeroize_json_strings(value: &mut Value) {
    match value {
        Value::String(s) => zeroize::Zeroize::zeroize(s),
        Value::Array(items) => {
            for item in items {
                zeroize_json_strings(item);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                zeroize_json_strings(v);
            }
        }
        _ => {}
    }
}

// ---------- 插件包与连接器管理 ----------

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExtensionField {
    pub key: String,
    pub label: String,
    pub field_type: String,
    pub secret: bool,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionLlmModel {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default)]
    pub web_search: bool,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub model_discovery: bool,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExtensionModel {
    pub id: String,
    pub label: String,
    pub category: String,
    pub supports_alignment_timestamps: bool,
    pub scenes: Vec<String>,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Extension {
    pub id: String,
    pub digest: String,
    pub provider: String,
    #[serde(default)]
    pub display_name: String,
    pub credential_provider: Option<String>,
    pub secret: Option<String>,
    #[serde(default)]
    pub secret_fields: Vec<String>,
    #[serde(default)]
    pub config_fields: Vec<ExtensionField>,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub browser_session: bool,
    #[serde(default)]
    pub browser_auto_sync: bool,
    #[serde(default)]
    pub supports_customization: bool,
    pub models: Vec<ExtensionModel>,
    #[serde(default)]
    pub llm_models: Vec<ExtensionLlmModel>,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Connector {
    #[serde(default)]
    pub extension: Option<Extension>,
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub hosts: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub notes: String,
    pub trust: String,
    pub enabled: bool,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inspection {
    pub plugin: Connector,
    pub digest: String,
    pub signer: Option<String>,
    pub previous: Option<String>,
    pub permissions: Vec<String>,
    pub credential_provider: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum PackageOp {
    Scan,
    Catalog,
    Inspect(PathBuf),
    Install {
        file: PathBuf,
        digest: String,
        trust: String,
        #[serde(default)]
        expected_id: Option<String>,
    },
    Official {
        id: String,
        version: String,
    },
    OfficialModelManifest {
        id: String,
        version: String,
    },
    Remove {
        id: String,
        version: String,
    },
    Enable {
        id: String,
        version: String,
        enabled: bool,
    },
    RunAction {
        id: String,
        digest: String,
        provider: String,
        action: String,
        #[serde(default)]
        config: serde_json::Map<String, Value>,
        #[serde(default)]
        secrets: BTreeMap<String, SecretString>,
        #[serde(default)]
        browser_session: Option<SecretString>,
    },
    ClearAllBrowserData,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum PackageResult {
    Catalog(Vec<Connector>),
    Installed(Vec<Connector>, Vec<String>),
    Preview(Inspection),
    ModelPack {
        id: String,
        name: String,
        version: String,
        description: String,
        trust: String,
        official_signed: bool,
        signer: Option<String>,
        digest: String,
        has_embedded_weights: bool,
        missing_weight_bytes: u64,
        files: BTreeMap<String, (u64, String)>,
        manifest_json: Option<String>,
    },
    ModelInstalled {
        id: String,
        name: String,
        version: String,
        missing_download: bool,
        manifest_json: Option<String>,
    },
    OfficialModelManifestJson(String),
    Action(Value),
}

impl From<PackageOp> for crate::nsh_wire::Packages {
    fn from(op: PackageOp) -> Self {
        match op {
            PackageOp::Scan => Self::Scan,
            PackageOp::Catalog => Self::Catalog,
            PackageOp::Inspect(p) => Self::Inspect(p),
            PackageOp::Install {
                file,
                digest,
                trust,
                expected_id,
            } => Self::Install {
                file,
                digest,
                trust,
                expected_id,
            },
            PackageOp::Official { id, version } => Self::Official { id, version },
            PackageOp::OfficialModelManifest { id, version } => {
                Self::OfficialModelManifest { id, version }
            }
            PackageOp::Remove { id, version } => Self::Remove { id, version },
            PackageOp::Enable {
                id,
                version,
                enabled,
            } => Self::Enable {
                id,
                version,
                enabled,
            },
            PackageOp::RunAction {
                id,
                digest,
                provider,
                action,
                config,
                secrets,
                browser_session,
            } => Self::RunAction {
                id,
                digest,
                provider,
                action,
                config,
                secrets: secrets
                    .into_iter()
                    .map(|(k, mut v)| (k, std::mem::take(&mut *v.0)))
                    .collect(),
                browser_session: browser_session.map(|mut s| std::mem::take(&mut *s.0)),
            },
            PackageOp::ClearAllBrowserData => Self::ClearAllBrowserData,
        }
    }
}

impl From<crate::nsh_wire::Extension> for Extension {
    fn from(e: crate::nsh_wire::Extension) -> Self {
        Self {
            id: e.id,
            digest: e.digest,
            provider: e.provider,
            display_name: e.display_name,
            credential_provider: e.credential_provider,
            secret: e.secret,
            secret_fields: e.secret_fields,
            config_fields: e
                .config_fields
                .into_iter()
                .map(|f| ExtensionField {
                    key: f.key,
                    label: f.label,
                    field_type: f.field_type,
                    secret: f.secret,
                })
                .collect(),
            actions: e.actions,
            browser_session: e.browser_session,
            browser_auto_sync: e.browser_auto_sync,
            supports_customization: e.supports_customization,
            models: e
                .models
                .into_iter()
                .map(|m| ExtensionModel {
                    id: m.id,
                    label: m.label,
                    category: m.category,
                    supports_alignment_timestamps: m.supports_alignment_timestamps,
                    scenes: m.scenes,
                })
                .collect(),
            llm_models: e
                .llm_models
                .into_iter()
                .map(|m| ExtensionLlmModel {
                    id: m.id,
                    label: m.label,
                    reasoning: m.reasoning,
                    web_search: m.web_search,
                    vision: m.vision,
                    model_discovery: m.model_discovery,
                })
                .collect(),
        }
    }
}

impl From<crate::nsh_wire::Connector> for Connector {
    fn from(c: crate::nsh_wire::Connector) -> Self {
        Self {
            extension: c.extension.map(Extension::from),
            id: c.id,
            name: c.name,
            description: c.description,
            version: c.version,
            capabilities: c.capabilities,
            hosts: c.hosts,
            permissions: c.permissions,
            notes: c.notes,
            trust: c.trust,
            enabled: c.enabled,
            bytes: c.bytes,
        }
    }
}

impl From<crate::nsh_wire::PackageResult> for PackageResult {
    fn from(res: crate::nsh_wire::PackageResult) -> Self {
        match res {
            crate::nsh_wire::PackageResult::Catalog(list) => {
                Self::Catalog(list.into_iter().map(Connector::from).collect())
            }
            crate::nsh_wire::PackageResult::Installed(list, errs) => {
                Self::Installed(list.into_iter().map(Connector::from).collect(), errs)
            }
            crate::nsh_wire::PackageResult::Preview(i) => Self::Preview(Inspection {
                plugin: Connector::from(i.plugin),
                digest: i.digest,
                signer: i.signer,
                previous: i.previous,
                permissions: i.permissions,
                credential_provider: i.credential_provider,
            }),
            crate::nsh_wire::PackageResult::ModelPack {
                id,
                name,
                version,
                description,
                trust,
                official_signed,
                signer,
                digest,
                has_embedded_weights,
                missing_weight_bytes,
                files,
                manifest_json,
            } => Self::ModelPack {
                id,
                name,
                version,
                description,
                trust,
                official_signed,
                signer,
                digest,
                has_embedded_weights,
                missing_weight_bytes,
                files,
                manifest_json,
            },
            crate::nsh_wire::PackageResult::ModelInstalled {
                id,
                name,
                version,
                missing_download,
                manifest_json,
            } => Self::ModelInstalled {
                id,
                name,
                version,
                missing_download,
                manifest_json,
            },
            crate::nsh_wire::PackageResult::OfficialModelManifestJson(raw) => {
                Self::OfficialModelManifestJson(raw)
            }
            crate::nsh_wire::PackageResult::Action(val) => Self::Action(val),
        }
    }
}

fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn clear_all_plugin_webviews(webviews_root: &Path) -> Result<(), String> {
    let root_meta = match std::fs::symlink_metadata(webviews_root) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(format!(
                "读取插件浏览数据根目录信息失败（{}）：{err}",
                webviews_root.display()
            ));
        }
    };
    if is_symlink_or_reparse_point(&root_meta) {
        return Err(format!(
            "拒绝清理符号链接或重解析点目录：{}",
            webviews_root.display()
        ));
    }
    if !root_meta.is_dir() {
        return Err(format!(
            "插件浏览数据根目录不是有效目录：{}",
            webviews_root.display()
        ));
    }
    let entries = std::fs::read_dir(webviews_root).map_err(|err| {
        format!(
            "读取插件浏览数据根目录失败（{}）：{err}",
            webviews_root.display()
        )
    })?;
    let mut first_err: Option<String> = None;
    for entry in entries.flatten() {
        let entry_path = entry.path();
        let Ok(entry_meta) = std::fs::symlink_metadata(&entry_path) else {
            continue;
        };
        if is_symlink_or_reparse_point(&entry_meta) || !entry_meta.is_dir() {
            continue;
        }
        if let Err(err) = crate::browser_login::clear_profile_data(&entry_path) {
            if first_err.is_none() {
                first_err = Some(err);
            }
        }
    }
    if let Some(err) = first_err {
        return Err(err);
    }
    Ok(())
}

pub fn packages_run(op: PackageOp) -> Result<PackageResult, String> {
    let mut noop = |_percent: u8, _message: String| {};
    packages_run_with_progress(op, &mut noop)
}

pub fn packages_run_with_progress(
    op: PackageOp,
    on_progress: &mut dyn FnMut(u8, String),
) -> Result<PackageResult, String> {
    sync_connectors_home();
    let is_clear_all = matches!(op, PackageOp::ClearAllBrowserData);
    #[cfg(target_os = "macos")]
    let macos_stores_to_remove: Vec<(String, String)> = match &op {
        PackageOp::RunAction {
            id,
            provider,
            action,
            ..
        } if action == "clearSession" => vec![(id.clone(), provider.clone())],
        PackageOp::Remove { id, .. } => providers::plugin::validate_id("插件", id)
            .ok()
            .and_then(|_| providers::plugin_package::native::home().ok())
            .and_then(|root| providers::plugin::read_manifest(&root.join("plugins").join(id)).ok())
            .filter(|manifest| manifest.browser_session.is_some())
            .map(|manifest| vec![(manifest.id, manifest.provider.id)])
            .unwrap_or_default(),
        PackageOp::ClearAllBrowserData => providers::plugin_package::native::home()
            .ok()
            .and_then(|root| std::fs::read_dir(root.join("plugins")).ok())
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.path().is_dir())
                    .filter_map(|entry| providers::plugin::read_manifest(&entry.path()).ok())
                    .filter(|manifest| manifest.browser_session.is_some())
                    .map(|manifest| (manifest.id, manifest.provider.id))
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    #[cfg(target_os = "macos")]
    let strict_store_remove = matches!(
        &op,
        PackageOp::RunAction { action, .. } if action == "clearSession"
    );
    let result =
        providers::plugin_package::native::run_with_progress(op.into(), Some(on_progress))?;
    #[cfg(target_os = "macos")]
    for (plugin_id, provider_id) in macos_stores_to_remove {
        if let Err(err) = crate::browser_login::remove_plugin_data_store(&plugin_id, &provider_id) {
            if strict_store_remove {
                if crate::browser_login::was_plugin_data_cleared(&plugin_id, &provider_id)
                    && crate::browser_login::is_transient_data_store_in_use_error(&err)
                {
                    crate::dlog!(
                        "[browser-login] 插件 {plugin_id} 站点数据已清空，但移除独立数据存储时仍被 WebKit 短暂占用，忽略并继续：{err}"
                    );
                    continue;
                }
                return Err(err);
            }
            crate::dlog!("[browser-login] 清理插件 {plugin_id} 独立数据存储失败：{err}");
        }
    }
    if is_clear_all {
        if let Ok(root) = providers::plugin_package::native::home() {
            clear_all_plugin_webviews(&root.join("plugin-webviews"))?;
        }
    }
    Ok(result.into())
}

// ---------- 浏览器登录会话 ----------

pub fn open_browser_login(
    plugin_id: &str,
    digest: &str,
    provider: &str,
    on_closed: Option<Box<dyn FnOnce() + Send + 'static>>,
) -> Result<crate::browser_login::BrowserLoginSession, String> {
    sync_connectors_home();
    let (_spec, browser, webview_dir) =
        providers::plugin_package::native::open_browser_login(plugin_id, digest, provider)?;
    crate::browser_login::BrowserLoginSession::open(
        plugin_id,
        provider,
        webview_dir,
        browser,
        on_closed,
    )
}

pub fn silent_refresh_browser_session(
    plugin_id: &str,
    digest: &str,
    provider: &str,
) -> Result<(usize, SecretString), String> {
    sync_connectors_home();
    let (_spec, browser, webview_dir) =
        providers::plugin_package::native::open_browser_login(plugin_id, digest, provider)?;
    let (cookie_count, mut session_val) =
        crate::browser_login::silent_refresh(plugin_id, provider, webview_dir, &browser)?;
    let session_json = SecretString::new(session_val.to_string());
    zeroize_json_strings(&mut session_val);
    Ok((cookie_count, session_json))
}

// ---------- 内置 SDK 大模型 / 插件大模型 / 模型发现 ----------

#[derive(Clone, Default, Debug)]
pub struct SdkLlmRequest {
    pub adapter: String,
    pub model: String,
    pub key: SecretString,
    pub endpoint: Option<String>,
    pub workspace_id: Option<String>,
    pub system: String,
    pub user: String,
    pub images: Vec<String>,
    pub reasoning: String,
    pub web_search: bool,
    pub non_stream: bool,
}

#[derive(Clone, Default, Debug)]
pub struct PluginLlmRequest {
    pub plugin_id: String,
    pub digest: String,
    pub provider: String,
    pub model: String,
    pub key: SecretString,
    pub extra_secrets: BTreeMap<String, SecretString>,
    pub browser_session: Option<SecretString>,
    pub provider_config: serde_json::Map<String, Value>,
    pub system_prompt: String,
    pub user_prompt: String,
    pub images: Vec<String>,
    pub reasoning: String,
    pub web_search: bool,
    pub non_stream: bool,
}

#[derive(Clone, Debug)]
pub enum DiscoverLlmRequest {
    Builtin {
        adapter: String,
        key: SecretString,
        endpoint: Option<String>,
        workspace_id: Option<String>,
    },
    Plugin {
        plugin_id: String,
        digest: String,
        provider: String,
        model: String,
        key: SecretString,
        extra_secrets: BTreeMap<String, SecretString>,
        browser_session: Option<SecretString>,
        provider_config: serde_json::Map<String, Value>,
    },
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmDoneInfo {
    pub output: String,
    pub reasoning: String,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub runtime_start_ms: Option<u64>,
    pub http_ms: Option<u64>,
}

fn normalize_custom_sdk_base_url(raw: &str) -> String {
    let mut base = raw.trim().trim_end_matches('/');
    for suffix in ["/chat/completions", "/completions"] {
        if let Some(stripped) = base.strip_suffix(suffix) {
            base = stripped.trim_end_matches('/');
            break;
        }
    }
    base.to_owned()
}

fn sdk_llm_profile_for(adapter: &str, endpoint: Option<&str>) -> Result<ProviderProfile, String> {
    if adapter == "custom"
        || endpoint.is_some_and(|raw| !normalize_custom_sdk_base_url(raw).is_empty())
    {
        let ep = endpoint
            .map(normalize_custom_sdk_base_url)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "自定义大模型缺少接口地址".to_owned())?;
        return Ok(ProviderProfile {
            id: "llm-custom".into(),
            kind: "llm:custom".into(),
            display_name: "custom".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            keep_loaded: false,
            config: json!({ "endpoint": ep }),
            config_fields: Vec::new(),
            actions: Vec::new(),
        });
    }
    if adapter == "anthropic" {
        return Ok(ProviderProfile {
            id: "llm-anthropic".into(),
            kind: "llm:anthropic".into(),
            display_name: "Anthropic".into(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            keep_loaded: false,
            config: json!({}),
            config_fields: Vec::new(),
            actions: Vec::new(),
        });
    }
    match adapter {
        "bailian" => Ok(providers::bailian_profile()),
        "volcengine" => Ok(providers::volcengine_profile()),
        "siliconflow" => Ok(providers::siliconflow_profile()),
        "groq" => Ok(providers::groq_llm_profile()),
        "deepseek" | "mimo" | "bigmodel" | "minimax" | "gemini" | "openai" | "kimi" | "ppio"
        | "open_router" => Ok(ProviderProfile {
            id: format!("llm-{adapter}"),
            kind: format!("llm:{adapter}"),
            display_name: adapter.to_owned(),
            auth_kind: "api-key".into(),
            capabilities: vec!["llm".into()],
            enabled: true,
            keep_loaded: false,
            config: json!({}),
            config_fields: Vec::new(),
            actions: Vec::new(),
        }),
        _ => Err(format!("不支持的 SDK 大模型供应商：{adapter}")),
    }
}

fn parse_sdk_reasoning(raw: &str) -> Option<Value> {
    match raw.trim() {
        "" | "zero" | "off" | "none" => Some(json!({ "enabled": false })),
        "minimal" | "low" => Some(json!({ "enabled": true, "effort": "low" })),
        "med" | "medium" => Some(json!({ "enabled": true, "effort": "medium" })),
        "high" => Some(json!({ "enabled": true, "effort": "high" })),
        "extra" | "extra_high" | "extra-high" | "xhigh" => {
            Some(json!({ "enabled": true, "effort": "xhigh" }))
        }
        "max" => Some(json!({ "enabled": true, "effort": "max" })),
        _ => None,
    }
}

fn build_sdk_llm_payload(
    profile: &ProviderProfile,
    model: &str,
    system: &str,
    user: &str,
    images: &[String],
    reasoning: &str,
    web_search: bool,
) -> Result<(String, Option<String>, Value), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("请先设置模型名称".into());
    }
    let (provider_id, base_url) = providers::sdk_llm_endpoint(profile)?;
    let mut messages = Vec::new();
    if !system.trim().is_empty() {
        messages.push(json!({ "role": "system", "content": system }));
    }
    let inline_images: Vec<&str> = images
        .iter()
        .map(String::as_str)
        .filter(|url| url.starts_with("data:image/") && url.len() <= 12 * 1024 * 1024)
        .collect();
    if inline_images.is_empty() {
        messages.push(json!({ "role": "user", "content": user }));
    } else {
        let mut parts = vec![json!({ "type": "text", "text": user })];
        for url in inline_images {
            parts.push(json!({
                "type": "image_url",
                "imageUrl": { "url": url, "detail": "auto" }
            }));
        }
        messages.push(json!({ "role": "user", "content": parts }));
    }
    let mut request = json!({
        "providerId": provider_id,
        "modelId": model,
        "messages": messages,
        "temperature": providers::DEFAULT_LLM_TEMPERATURE,
    });
    if let Some(url) = &base_url {
        request["baseUrl"] = json!(url);
    }
    if let Some(r) = parse_sdk_reasoning(reasoning) {
        request["reasoning"] = r;
    }
    if web_search {
        request["webSearch"] = json!(true);
        if profile.kind == "llm:deepseek" && model == "deepseek-v4-pro" {
            request["apiProtocol"] = json!("openai-responses");
        } else if profile.kind == "llm:mimo" {
            request["apiProtocol"] = json!("openai-compatible");
        }
    }
    Ok((provider_id, base_url, request))
}

fn build_plugin_llm_payload(
    provider_id: &str,
    capability: &providers::plugin_capability::PluginCapabilityManifest,
    system: &str,
    user: &str,
    images: &[String],
    reasoning: &str,
    web_search: bool,
) -> Result<(bool, Value), String> {
    let model = capability.model_id.trim();
    if model.is_empty() {
        return Err("插件模型名称为空".into());
    }
    let mut messages = Vec::new();
    if !system.trim().is_empty() {
        messages.push(json!({ "role": "system", "content": system }));
    }
    let supports_vision = capability
        .accepted_input_kinds
        .iter()
        .any(|k| k == "image");
    let inline_images: Vec<&str> = if supports_vision {
        images
            .iter()
            .map(String::as_str)
            .filter(|url| url.starts_with("data:image/") && url.len() <= 12 * 1024 * 1024)
            .collect()
    } else {
        Vec::new()
    };
    if inline_images.is_empty() {
        messages.push(json!({ "role": "user", "content": user }));
    } else {
        let mut parts = vec![json!({ "type": "text", "text": user })];
        for url in inline_images {
            parts.push(json!({
                "type": "image_url",
                "imageUrl": { "url": url, "detail": "auto" }
            }));
        }
        messages.push(json!({ "role": "user", "content": parts }));
    }
    let supports_reasoning = capability.features.iter().any(|f| f == "reasoning");
    let supports_web_search = capability.features.iter().any(|f| f == "web-search");
    let streaming = capability
        .execution_modes
        .iter()
        .any(|m| m == "event-stream");
    let mut request = json!({
        "providerId": provider_id,
        "modelId": model,
        "messages": messages,
        "temperature": providers::DEFAULT_LLM_TEMPERATURE,
        "policy": { "maxTokens": 4096 },
    });
    if supports_reasoning {
        if let Some(r) = parse_sdk_reasoning(reasoning) {
            request["reasoning"] = r;
        }
    }
    if web_search && supports_web_search {
        request["webSearch"] = Value::Bool(true);
    }
    Ok((streaming, request))
}

fn consume_sdk_llm_event(
    ev: &Value,
    output: &mut String,
    reasoning: &mut String,
    on_delta: &mut dyn FnMut(String, String),
) {
    if ev.get("event").is_some()
        && ev
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t != "llm")
    {
        return;
    }
    let ev = ev.get("event").unwrap_or(ev);
    match ev.get("type").and_then(Value::as_str).unwrap_or_default() {
        "Token" => {
            let d = ev.get("data").and_then(Value::as_str).unwrap_or_default();
            if !d.is_empty() {
                output.push_str(d);
                on_delta(d.to_owned(), String::new());
            }
        }
        "ReasoningToken" => {
            let d = ev.get("data").and_then(Value::as_str).unwrap_or_default();
            if !d.is_empty() {
                reasoning.push_str(d);
                on_delta(String::new(), d.to_owned());
            }
        }
        _ => {}
    }
}

fn extract_usage_tokens(value: &Value) -> (Option<u64>, Option<u64>, Option<u64>) {
    let usage = value.get("usage");
    let prompt_tokens = usage.and_then(|u| {
        u.get("inputTokens")
            .or_else(|| u.get("promptTokens"))
            .or_else(|| u.get("prompt_tokens"))
            .and_then(Value::as_u64)
    });
    let output_tokens = usage.and_then(|u| {
        u.get("outputTokens")
            .or_else(|| u.get("completionTokens"))
            .or_else(|| u.get("completion_tokens"))
            .and_then(Value::as_u64)
    });
    let reasoning_tokens = usage.and_then(|u| {
        u.get("reasoningTokens")
            .or_else(|| u.get("reasoning_tokens"))
            .or_else(|| u.pointer("/completion_tokens_details/reasoning_tokens"))
            .or_else(|| u.pointer("/output_tokens_details/reasoning_tokens"))
            .or_else(|| u.pointer("/output_tokens_details/thinking_tokens"))
            .and_then(Value::as_u64)
    });
    (prompt_tokens, output_tokens, reasoning_tokens)
}

pub fn run_sdk_llm(
    req: SdkLlmRequest,
    cancel: CancelFlag,
    mut on_delta: impl FnMut(String, String) + Send,
) -> Result<LlmDoneInfo, String> {
    let key = req.key.into_zeroizing();
    if key.trim().is_empty() {
        return Err("请重新填写 API Key".into());
    }
    let adapter = req.adapter.trim();
    if adapter == "anthropic" {
        return Err("Anthropic 聊天不支持 SDK 轻量通道".into());
    }
    let mut profile = sdk_llm_profile_for(adapter, req.endpoint.as_deref())?;
    if profile.id == providers::BAILIAN_PROVIDER_ID {
        if let Some(ws) = req
            .workspace_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(obj) = profile.config.as_object_mut() {
                obj.insert("workspaceId".into(), json!(ws));
            }
        }
    }
    let (provider_id, base_url, payload) = build_sdk_llm_payload(
        &profile,
        &req.model,
        &req.system,
        &req.user,
        &req.images,
        &req.reasoning,
        req.web_search,
    )?;
    let scope = BuiltinSdkScope::llm(&profile, &provider_id, base_url.as_deref())?;
    let key_field = providers::llm_api_key_field(&profile);
    let keys = CredentialStoreHandle::from_store(Arc::new(ScopedKeys(vec![(
        CredentialKey::provider(&profile.id, &key_field)?,
        key,
    )])));
    let cancelled = cancel.inner();
    if cancelled.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }

    let request_id = format!("nsh-llm-{}", uuid::Uuid::new_v4());
    let streaming = !req.non_stream;
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(128);
    let worker_cancelled = Arc::clone(&cancelled);
    let worker_req_id = request_id.clone();
    let mut task_rx = providers::plugin_runtime::spawn_js_worker("nsh-sdk-llm", move || {
        let rt_started = Instant::now();
        let runtime = BuiltinSdkRuntime::create_with_event_sender(
            &profile,
            keys,
            scope,
            worker_req_id.clone(),
            worker_cancelled,
            HashMap::new(),
            streaming.then_some(event_tx),
        )?;
        let runtime_start_ms = rt_started.elapsed().as_millis() as u64;
        let http_started = Instant::now();
        let value = runtime.run_llm(payload, &worker_req_id, streaming, Duration::from_secs(180))?;
        let http_ms = http_started.elapsed().as_millis() as u64;
        Ok::<_, String>((value, runtime_start_ms, http_ms))
    })?;

    let info = crate::async_rt::block_on(async {
        let mut output = String::new();
        let mut reasoning = String::new();
        let mut event_rx_open = streaming;
        loop {
            tokio::select! {
                maybe_ev = event_rx.recv(), if event_rx_open => {
                    match maybe_ev {
                        Some(ev) => consume_sdk_llm_event(&ev, &mut output, &mut reasoning, &mut on_delta),
                        None => event_rx_open = false,
                    }
                }
                res = &mut task_rx => {
                    while let Ok(ev) = event_rx.try_recv() {
                        consume_sdk_llm_event(&ev, &mut output, &mut reasoning, &mut on_delta);
                    }
                    let (value, runtime_start_ms, http_ms) = res
                        .map_err(|_| "大语言模型工作线程退出".to_owned())??;
                    if output.is_empty() {
                        if let Some(text) = value.get("output").and_then(Value::as_str) {
                            output.push_str(text);
                        }
                    }
                    if reasoning.is_empty() {
                        if let Some(r) = value.get("reasoningOutput").and_then(Value::as_str) {
                            reasoning.push_str(r);
                        }
                    }
                    let (prompt_tokens, output_tokens, reasoning_tokens) = extract_usage_tokens(&value);
                    return Ok::<_, String>(LlmDoneInfo {
                        output,
                        reasoning,
                        session_id: None,
                        cwd: None,
                        prompt_tokens,
                        output_tokens,
                        reasoning_tokens,
                        runtime_start_ms: Some(runtime_start_ms),
                        http_ms: Some(http_ms),
                    });
                }
            }
        }
    })?;
    if cancelled.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    if info.output.trim().is_empty() {
        return Err("模型未返回文本".into());
    }
    Ok(info)
}

pub fn run_plugin_llm(
    req: PluginLlmRequest,
    cancel: CancelFlag,
    mut on_delta: impl FnMut(String, String) + Send,
) -> Result<LlmDoneInfo, String> {
    sync_connectors_home();
    let key = req.key.into_zeroizing();
    let extra_secrets: BTreeMap<String, Zeroizing<String>> = req
        .extra_secrets
        .into_iter()
        .map(|(k, v)| (k, v.into_zeroizing()))
        .collect();
    let browser_session = req.browser_session.map(SecretString::into_zeroizing);
    let active = providers::plugin_package::native::open_llm(
        &req.plugin_id,
        &req.digest,
        &req.provider,
        &req.model,
    )?;
    let (mut streaming, payload) = build_plugin_llm_payload(
        &active.profile.id,
        &active.capability,
        &req.system_prompt,
        &req.user_prompt,
        &req.images,
        &req.reasoning,
        req.web_search,
    )?;
    if req.non_stream {
        streaming = false;
    }
    let mut profile = active.profile;
    let (_keys, bound_spec) = bind_plugin_credentials(
        active.spec,
        &req.provider,
        key,
        extra_secrets,
        browser_session,
    )?;
    merge_non_sensitive_config(&mut profile.config, req.provider_config);
    if let Some(obj) = profile.config.as_object_mut() {
        obj.insert("model".into(), Value::String(req.model));
    }

    let cancelled = cancel.inner();
    if cancelled.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }

    let request_id = format!("nsh-plugin-llm-{}", uuid::Uuid::new_v4());
    let (event_tx, mut event_rx) = tokio::sync::mpsc::channel(128);
    let worker_cancelled = Arc::clone(&cancelled);
    let worker_req_id = request_id.clone();
    let module_id = active.capability.module_id;
    let sender = streaming.then_some(event_tx);
    let mut task_rx = providers::plugin_runtime::spawn_js_worker("nsh-plugin-llm", move || {
        let rt_started = Instant::now();
        let runtime = providers::plugin_runtime::create_plugin_llm_runtime(
            bound_spec,
            &profile,
            &worker_req_id,
            Duration::from_secs(180),
            worker_cancelled,
            sender,
        )?;
        let runtime_start_ms = rt_started.elapsed().as_millis() as u64;
        let http_started = Instant::now();
        let value = runtime.execute_llm(
            &module_id,
            &payload,
            &worker_req_id,
            streaming,
            Duration::from_secs(180),
        )?;
        let http_ms = http_started.elapsed().as_millis() as u64;
        Ok::<_, String>((value, runtime_start_ms, http_ms))
    })?;

    let info = crate::async_rt::block_on(async {
        let mut output = String::new();
        let mut reasoning = String::new();
        let mut event_rx_open = streaming;
        loop {
            tokio::select! {
                maybe_ev = event_rx.recv(), if event_rx_open => {
                    match maybe_ev {
                        Some(ev) => consume_sdk_llm_event(&ev, &mut output, &mut reasoning, &mut on_delta),
                        None => event_rx_open = false,
                    }
                }
                res = &mut task_rx => {
                    while let Ok(ev) = event_rx.try_recv() {
                        consume_sdk_llm_event(&ev, &mut output, &mut reasoning, &mut on_delta);
                    }
                    let (value, runtime_start_ms, http_ms) = res
                        .map_err(|_| "插件大语言模型工作线程退出".to_owned())??;
                    if output.is_empty() {
                        if let Some(text) = value.get("output").and_then(Value::as_str) {
                            output.push_str(text);
                        }
                    }
                    if reasoning.is_empty() {
                        if let Some(r) = value.get("reasoningOutput").and_then(Value::as_str) {
                            reasoning.push_str(r);
                        }
                    }
                    let (prompt_tokens, output_tokens, reasoning_tokens) = extract_usage_tokens(&value);
                    return Ok::<_, String>(LlmDoneInfo {
                        output,
                        reasoning,
                        session_id: None,
                        cwd: None,
                        prompt_tokens,
                        output_tokens,
                        reasoning_tokens,
                        runtime_start_ms: Some(runtime_start_ms),
                        http_ms: Some(http_ms),
                    });
                }
            }
        }
    })?;
    if cancelled.load(Ordering::Acquire) {
        return Err("已取消处理".into());
    }
    if info.output.trim().is_empty() {
        return Err("模型未返回文本".into());
    }
    Ok(info)
}

pub fn discover_llm_models(
    req: DiscoverLlmRequest,
    cancel: CancelFlag,
) -> Result<Vec<String>, String> {
    const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(20);
    let cancelled = cancel.inner();
    if cancelled.load(Ordering::Acquire) {
        return Err("已取消模型发现".into());
    }
    match req {
        DiscoverLlmRequest::Builtin {
            adapter,
            key,
            endpoint,
            workspace_id,
        } => {
            let key = key.into_zeroizing();
            if key.trim().is_empty() {
                return Err("请先填写 API Key".into());
            }
            let mut profile = sdk_llm_profile_for(adapter.trim(), endpoint.as_deref())?;
            if profile.id == providers::BAILIAN_PROVIDER_ID {
                if let Some(ws) = workspace_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if let Some(obj) = profile.config.as_object_mut() {
                        obj.insert("workspaceId".into(), json!(ws));
                    }
                }
            }
            let (provider_id, base_url) = providers::sdk_llm_endpoint(&profile)?;
            let scope = BuiltinSdkScope::llm(&profile, &provider_id, base_url.as_deref())?;
            let key_field = providers::llm_api_key_field(&profile);
            let keys = CredentialStoreHandle::from_store(Arc::new(ScopedKeys(vec![(
                CredentialKey::provider(&profile.id, &key_field)?,
                key,
            )])));
            let worker_cancelled = Arc::clone(&cancelled);
            let request_id = format!("nsh-llm-discovery-{}", uuid::Uuid::new_v4());
            let task_rx = providers::plugin_runtime::spawn_js_worker(
                "nsh-builtin-llm-discovery",
                move || {
                    let runtime = BuiltinSdkRuntime::create(
                        &profile,
                        keys,
                        scope,
                        request_id,
                        worker_cancelled,
                        HashMap::new(),
                    )?;
                    runtime.discover_llm(&provider_id, base_url.as_deref(), DISCOVERY_TIMEOUT)
                },
            )?;
            let value = crate::async_rt::block_on(async {
                tokio::select! {
                    _ = cancelled.cancelled() => Err("已取消模型发现".to_owned()),
                    res = task_rx => res
                        .map_err(|e| format!("模型发现工作线程失败：{e}"))?
                        .map_err(|e| format!("获取模型列表失败：{e}")),
                }
            })?;
            let names: Vec<String> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item.get("modelId").and_then(Value::as_str))
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
            Ok(names)
        }
        DiscoverLlmRequest::Plugin {
            plugin_id,
            digest,
            provider,
            model,
            key,
            extra_secrets,
            browser_session,
            provider_config,
        } => {
            sync_connectors_home();
            let key = key.into_zeroizing();
            let extra_secrets: BTreeMap<String, Zeroizing<String>> = extra_secrets
                .into_iter()
                .map(|(k, v)| (k, v.into_zeroizing()))
                .collect();
            let browser_session = browser_session.map(SecretString::into_zeroizing);
            let active =
                providers::plugin_package::native::open_llm(&plugin_id, &digest, &provider, &model)?;
            if !active.capability.model_discovery {
                return Ok(active.declared);
            }
            let mut profile = active.profile;
            let (_keys, bound_spec) = bind_plugin_credentials(
                active.spec,
                &provider,
                key,
                extra_secrets,
                browser_session,
            )?;
            merge_non_sensitive_config(&mut profile.config, provider_config);
            if let Some(obj) = profile.config.as_object_mut() {
                obj.insert("model".into(), Value::String(model));
            }
            let request_id = format!("nsh-plugin-llm-discovery-{}", uuid::Uuid::new_v4());
            let module_id = active.capability.module_id;
            let declared = active.declared;
            let worker_cancelled = Arc::clone(&cancelled);
            let task_rx = providers::plugin_runtime::spawn_js_worker(
                "nsh-plugin-llm-discovery",
                move || {
                    let runtime = providers::plugin_runtime::create_plugin_llm_runtime(
                        bound_spec,
                        &profile,
                        &request_id,
                        DISCOVERY_TIMEOUT,
                        worker_cancelled,
                        None,
                    )?;
                    runtime.discover_llm(&module_id, &request_id, DISCOVERY_TIMEOUT)
                },
            )?;
            let value = crate::async_rt::block_on(async {
                tokio::select! {
                    _ = cancelled.cancelled() => Err("已取消模型发现".to_owned()),
                    res = task_rx => res
                        .map_err(|e| format!("插件 LLM 模型发现工作线程失败：{e}"))?,
                }
            })?;
            let names: Vec<String> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item.get("modelId").and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            if let Some(undeclared) = names.iter().find(|name| !declared.contains(name)) {
                return Err(format!(
                    "插件模型发现返回未静态注册的模型 {undeclared}；Plugin API v5 要求先声明对应 module"
                ));
            }
            Ok(names)
        }
    }
}

// ---------- 云端 ASR（文件转写 / 实时听写 / 同声传译）与翻译 ----------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationPair {
    pub source: String,
    pub target: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterpretOptions {
    pub target: String,
    pub voice: String,
    pub preset: String,
    pub audio: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InterpretedEvent {
    Source { text: String, is_final: bool },
    Translation { text: String, is_final: bool },
    Audio { sample_rate: u32, data_base64: String },
}

#[derive(Clone, Default, Debug)]
pub struct SpeechRequest {
    pub product_id: String,
    pub interpret: Option<InterpretOptions>,
    pub extension: Option<(String, String)>,
    pub translation: Option<TranslationPair>,
    pub model: String,
    pub provider: String,
    pub key: SecretString,
    pub extra_secrets: BTreeMap<String, SecretString>,
    pub browser_session: Option<SecretString>,
    pub provider_config: serde_json::Map<String, Value>,
    pub audio: Option<PathBuf>,
    pub weighted_terms: Vec<(String, i32)>,
    pub context: String,
    pub bailian: BailianOptions,
    pub bailian_vocab_ids: BTreeMap<String, String>,
    pub language_hints: Option<Vec<String>>,
    pub diarization_enabled: bool,
    pub speaker_count: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start: u64,
    pub end: u64,
    pub text: String,
    pub words: Vec<(u64, u64, String)>,
    pub speaker_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RealtimeEvent {
    Ready,
    Partial(String),
    Final(String),
    Interpreted(InterpretedEvent),
    Done,
    Error(String),
}

fn asr_profile_for(req: &SpeechRequest) -> Result<(ProviderProfile, BuiltinSdkAsrRoute), String> {
    let route = registry::builtin_sdk_asr_route(&req.model).ok_or("不支持的云端识别模型")?;
    if route.provider_id != req.provider || route.realtime == req.audio.is_some() {
        return Err("云端模型与任务不匹配".into());
    }
    let profile = if let Some(kind) = providers::catalog_provider_id_to_llm_kind(&route.provider_id)
    {
        let mut p = providers::groq_llm_profile();
        p.id = route.provider_id.clone();
        p.kind = kind.into();
        p.display_name = p.id.clone();
        p.config = json!({});
        p
    } else {
        providers::builtin_profiles()
            .into_iter()
            .find(|p| p.id == route.provider_id)
            .ok_or("不支持的供应商")?
    };
    BuiltinSdkScope::speech_recognition(&profile)?;
    Ok((profile, route))
}

fn translation_profile(model: &str, provider: &str) -> Result<ProviderProfile, String> {
    if provider == providers::BAILIAN_PROVIDER_ID
        && crate::nsh_wire::QWEN_MT
            .iter()
            .any(|m| m.value == model && !m.label.is_empty())
    {
        return Ok(providers::bailian_profile());
    }
    if provider == providers::VOLCENGINE_PROVIDER_ID
        && registry::builtin_translation_model(model).is_some_and(|m| m.provider_id == provider)
    {
        return Ok(providers::volcengine_profile());
    }
    Err("供应商与翻译模型不匹配".into())
}

fn resolve_file_params(
    req_language_hints: Option<Vec<String>>,
    bailian_language_hints: Vec<String>,
    diarization_enabled: bool,
    speaker_count: Option<u32>,
) -> (Vec<String>, Option<u32>) {
    let hints = match req_language_hints {
        Some(list) => list
            .into_iter()
            .filter(|v| matches!(v.as_str(), "zh" | "en" | "ja"))
            .collect(),
        None => bailian_language_hints,
    };
    let count = diarization_enabled
        .then_some(speaker_count)
        .flatten()
        .filter(|n| (2..=100).contains(n));
    (hints, count)
}

fn speaker_id_to_string(value: Option<Value>) -> Option<String> {
    match value {
        Some(Value::String(v)) => {
            let trimmed = v.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn vocabulary_targets_for_product(product_id: &str) -> Result<&'static [(&'static str, &'static str)], String> {
    match product_id.trim() {
        PRODUCT_ID_PRODUCTION => Ok(providers::alibabacloud::VOCABULARY_TARGETS),
        PRODUCT_ID_NSH_BETA => Ok(crate::nsh_wire::NSH_BETA_VOCABULARY_TARGETS),
        other => Err(format!("云端热词同步缺少有效的产品身份：{other}")),
    }
}

fn is_vocab_id_for_targets(
    targets: &[(&str, &str)],
    model: &str,
    vocabulary_id: &str,
) -> bool {
    let id = vocabulary_id.trim();
    if id.is_empty() {
        return false;
    }
    let Some((_, prefix)) = targets.iter().find(|(m, _)| *m == model) else {
        return false;
    };
    id.starts_with(&format!("vocab-{prefix}-")) || id.starts_with(&format!("{prefix}-"))
}

/// 按产品身份过滤阿里云百炼热词词表 ID（正式版用 `deskhw*`，测试版用 `nshbhw*`，未指定时保守按测试版过滤）。
pub fn filter_bailian_vocab_ids(
    product_id: &str,
    ids: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let targets = if product_id.trim() == PRODUCT_ID_PRODUCTION {
        providers::alibabacloud::VOCABULARY_TARGETS
    } else {
        crate::nsh_wire::NSH_BETA_VOCABULARY_TARGETS
    };
    ids.iter()
        .filter(|(model, id)| is_vocab_id_for_targets(targets, model, id))
        .map(|(model, id)| (model.clone(), id.trim().to_owned()))
        .collect()
}

fn apply_bailian_vocab_ids(
    cfg: &mut Value,
    product_id: &str,
    bailian_vocab_ids: &BTreeMap<String, String>,
) -> Result<(), String> {
    let vocab_ids = filter_bailian_vocab_ids(product_id, bailian_vocab_ids);
    if !cfg.is_object() {
        *cfg = Value::Object(serde_json::Map::new());
    }
    if let Some(obj) = cfg.as_object_mut() {
        obj.remove("vocabularyIds");
        obj.remove("vocabularyWorkspace");
        if !vocab_ids.is_empty() {
            obj.insert(
                "vocabularyIds".into(),
                serde_json::to_value(&vocab_ids).map_err(|_| "热词词表配置无效")?,
            );
        }
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SdkRealtimeAsrInput {
    media_type: &'static str,
    sample_rate_hz: u32,
    channels: u8,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    hints: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<SdkRealtimeOptions>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum SdkRealtimeOptions {
    Bailian(SdkBailianRealtimeOptions),
    Volcengine {
        hotwords: Vec<String>,
    },
    Google {
        #[serde(rename = "customVocabulary")]
        custom_vocabulary: Vec<String>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SdkBailianRealtimeOptions {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    vocabulary: BTreeMap<String, i32>,
    format: &'static str,
    max_sentence_silence_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    vocabulary_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    semantic_punctuation_enabled: Option<bool>,
    multi_threshold_mode_enabled: bool,
    heartbeat: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    speech_noise_threshold: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    intermediate_result_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disfluency_removal_enabled: Option<bool>,
}

fn realtime_input_with_customization(
    profile: &ProviderProfile,
    model: &str,
    customization: &RequestCustomization,
) -> Value {
    let mut input = SdkRealtimeAsrInput {
        media_type: "audio/pcm",
        sample_rate_hz: OUTPUT_RATE,
        channels: 1,
        hints: Vec::new(),
        options: None,
    };
    if profile.kind == "sdk:volcengine" {
        let hotwords = customization
            .hotwords
            .iter()
            .map(|word| word.text.clone())
            .collect::<Vec<_>>();
        if !hotwords.is_empty() {
            input.options = Some(SdkRealtimeOptions::Volcengine { hotwords });
        }
        return serde_json::to_value(input).expect("SDK 实时识别输入只包含可序列化基础类型");
    }
    if profile.kind == "llm:gemini" {
        let custom_vocabulary = customization
            .hotwords
            .iter()
            .map(|word| word.text.trim().to_string())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>();
        if !custom_vocabulary.is_empty() {
            input.options = Some(SdkRealtimeOptions::Google { custom_vocabulary });
        }
        return serde_json::to_value(input).expect("SDK 实时识别输入只包含可序列化基础类型");
    }
    if profile.kind != "sdk:bailian" {
        return serde_json::to_value(input).expect("SDK 实时识别输入只包含可序列化基础类型");
    }
    let is_qwen_audio_31 = matches!(
        model,
        "qwen-audio-3.1-asr-flash-streaming" | "qwen-audio-3.1-asr-flash-message"
    );
    let is_message_model = model == "qwen-audio-3.1-asr-flash-message";
    let default_silence_ms = if is_message_model { 800 } else { 1300 };
    let config = &profile.config;
    let semantic_punctuation_requested = config
        .get("semanticPunctuationEnabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let vocabulary_id = config
        .get("vocabularyIds")
        .and_then(|value| value.get(model))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    input.hints = config
        .get("languageHints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect();
    input.options = Some(SdkRealtimeOptions::Bailian(SdkBailianRealtimeOptions {
        vocabulary: providers::sdk_runtime::online::sdk_inline_vocabulary(model, customization),
        format: "pcm",
        max_sentence_silence_ms: config
            .get("maxSentenceSilence")
            .and_then(Value::as_u64)
            .unwrap_or(default_silence_ms)
            .clamp(200, 6000),
        vocabulary_id: vocabulary_id.map(str::to_string),
        semantic_punctuation_enabled: (!is_qwen_audio_31).then_some(semantic_punctuation_requested),
        multi_threshold_mode_enabled: !semantic_punctuation_requested
            && config
                .get("multiThresholdModeEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        heartbeat: config
            .get("heartbeat")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        speech_noise_threshold: config
            .get("speechNoiseThreshold")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(-1.0, 1.0)),
        intermediate_result_enabled: is_message_model.then_some(true),
        disfluency_removal_enabled: is_message_model.then_some(true),
    }));
    serde_json::to_value(input).expect("SDK 实时识别输入只包含可序列化基础类型")
}

struct PreparedSpeech {
    profile: ProviderProfile,
    keys: CredentialStoreHandle,
    route: Option<BuiltinSdkAsrRoute>,
    spec: Option<providers::plugin::PluginRuntimeSpec>,
    model: String,
    custom: RequestCustomization,
    bailian_language_hints: Vec<String>,
    _active_lock: Option<providers::plugin_package::native::Active>,
}

fn prepare_speech(req: &mut SpeechRequest) -> Result<PreparedSpeech, String> {
    sync_connectors_home();
    let key = std::mem::take(&mut req.key).into_zeroizing();
    let extra_secrets: BTreeMap<String, Zeroizing<String>> =
        std::mem::take(&mut req.extra_secrets)
            .into_iter()
            .map(|(k, v)| (k, v.into_zeroizing()))
            .collect();
    let browser_session =
        std::mem::take(&mut req.browser_session).map(SecretString::into_zeroizing);
    let provider_config = std::mem::take(&mut req.provider_config);

    let active = req
        .extension
        .as_ref()
        .map(|(id, digest)| {
            providers::plugin_package::native::open(id, digest, &req.provider, &req.model)
        })
        .transpose()?;

    let (mut profile, route) = if req.interpret.is_some() {
        let plugin = active.as_ref().ok_or("同声传译需要插件")?;
        if req.audio.is_some()
            || req.translation.is_some()
            || plugin.model.category != "liveInterpret"
        {
            return Err("同传任务与插件用途不匹配".into());
        }
        (plugin.profile.clone(), None)
    } else if let Some(plugin) = &active {
        let (kind, category) = match (&req.translation, &req.audio) {
            (Some(_), None) => ("translation", "translation"),
            (Some(_), Some(_)) => return Err("翻译任务不接受音频".into()),
            (None, None) => ("speech-recognition", "realtime"),
            (None, Some(_)) => ("speech-recognition", "file"),
        };
        if plugin.model.category != category {
            return Err("插件模型用途不匹配".into());
        }
        plugin
            .spec
            .capability_id(&req.model, kind, category == "realtime")?;
        (plugin.profile.clone(), None)
    } else if req.translation.is_some() {
        if req.audio.is_some() {
            return Err("翻译任务不接受音频".into());
        }
        (translation_profile(&req.model, &req.provider)?, None)
    } else {
        let (p, route) = asr_profile_for(req)?;
        (p, Some(route))
    };

    let (keys, spec) = if let Some(plugin) = &active {
        let (keys, bound) = bind_plugin_credentials(
            plugin.spec.clone(),
            &req.provider,
            key,
            extra_secrets,
            browser_session,
        )?;
        (keys, Some(bound))
    } else {
        (credentials(&profile.id, key)?, None)
    };
    merge_non_sensitive_config(&mut profile.config, provider_config.clone());

    let mut bailian_language_hints = Vec::new();
    let uses_bailian_vocab = profile.id == providers::BAILIAN_PROVIDER_ID
        || spec.as_ref().is_some_and(|s| {
            s.official_signed
                && s.credential_provider_id.as_deref() == Some(providers::BAILIAN_PROVIDER_ID)
        });
    if req.interpret.is_none()
        && req.translation.is_none()
        && profile.id == providers::BAILIAN_PROVIDER_ID
    {
        let mut options = req.bailian.clone();
        options
            .language_hints
            .retain(|v| matches!(v.as_str(), "zh" | "en" | "ja"));
        bailian_language_hints = options.language_hints.clone();
        let mut cfg = serde_json::to_value(options).map_err(|_| "识别配置无效")?;
        merge_non_sensitive_config(&mut cfg, provider_config);
        apply_bailian_vocab_ids(&mut cfg, &req.product_id, &req.bailian_vocab_ids)?;
        profile.config = cfg;
    } else if req.interpret.is_some() && uses_bailian_vocab {
        apply_bailian_vocab_ids(&mut profile.config, &req.product_id, &req.bailian_vocab_ids)?;
    }

    let hotwords = std::mem::take(&mut req.weighted_terms)
        .into_iter()
        .map(|(text, weight)| HotwordEntry {
            text,
            weight: weight.clamp(1, 5),
        })
        .collect();
    let prefs = customization::normalize(&CustomizationPrefs {
        hotwords,
        context_template: std::mem::take(&mut req.context),
    });
    let custom = RequestCustomization {
        context: if active.as_ref().map_or_else(
            || registry::supports_context(&req.model),
            |v| v.model.supports_context.unwrap_or(false),
        ) {
            customization::render_context(&prefs)
        } else {
            String::new()
        },
        hotwords: if active.as_ref().map_or_else(
            || registry::supports_vocabulary(&req.model),
            |v| v.model.supports_vocabulary,
        ) {
            prefs.hotwords
        } else {
            Vec::new()
        },
    };

    Ok(PreparedSpeech {
        profile,
        keys,
        route,
        spec,
        model: req.model.clone(),
        custom,
        bailian_language_hints,
        _active_lock: active,
    })
}

pub fn transcribe_file(
    mut req: SpeechRequest,
    cancel: CancelFlag,
) -> Result<Vec<TranscriptSegment>, String> {
    let path = req.audio.clone().ok_or("文件转写缺少音频路径")?;
    let prepared = prepare_speech(&mut req)?;
    let size = path.metadata().map_err(|_| "无法读取待识别音频")?.len();
    if let Some(limits) = prepared
        .route
        .as_ref()
        .and_then(|r| SDK_FILE_RECOGNITION_LIMITS.get(&r.module_id))
    {
        if limits.max_bytes > 0 && size > limits.max_bytes {
            return Err("音频超过该模型的大小限制".into());
        }
        if !limits.extensions.is_empty() {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .trim_start_matches('.');
            if ext.is_empty() {
                return Err("该音频文件缺少扩展名，无法识别格式".into());
            }
            if !limits
                .extensions
                .iter()
                .any(|s| s.trim_start_matches('.').eq_ignore_ascii_case(ext))
            {
                return Err(format!("该模型不支持 .{ext} 格式音频"));
            }
        }
    }
    let (file_language_hints, speaker_count) = resolve_file_params(
        req.language_hints,
        prepared.bailian_language_hints,
        req.diarization_enabled,
        req.speaker_count,
    );
    let service = providers::capabilities::file_recognition_for_with_extensions(
        &prepared.profile,
        prepared.spec,
        None,
        prepared.keys,
        prepared.custom,
    )
    .map_err(|e| e.to_string())?;
    let result = crate::async_rt::block_on(service.recognize_short(
        path.to_str().ok_or("音频路径无效")?,
        &TranscriptionParams {
            model: prepared.model,
            language_hints: file_language_hints,
            diarization_enabled: Some(req.diarization_enabled),
            speaker_count,
            ..Default::default()
        },
        Some(cancel.inner()),
    ))
    .map_err(|e| {
        let msg = e.to_string();
        if msg.trim().is_empty() {
            "云端转写失败，请检查密钥、额度、音频限制与网络".to_owned()
        } else {
            msg
        }
    })?;

    let mut segments = Vec::new();
    for track in result.transcripts {
        if track.sentences.is_empty() && !track.text.trim().is_empty() {
            segments.push(TranscriptSegment {
                start: 0,
                end: result.duration_ms.unwrap_or_default(),
                text: track.text,
                words: Vec::new(),
                speaker_id: None,
            });
        } else {
            segments.extend(track.sentences.into_iter().map(|s| TranscriptSegment {
                start: s.begin_time,
                end: s.end_time,
                text: s.text,
                words: s
                    .words
                    .into_iter()
                    .map(|w| {
                        (
                            w.begin_time,
                            w.end_time,
                            w.text + &w.punctuation.unwrap_or_default(),
                        )
                    })
                    .collect(),
                speaker_id: speaker_id_to_string(s.speaker_id),
            }));
        }
    }
    Ok(segments)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RealtimeLoopAction {
    Continue,
    FinishNow,
    Cancel,
}

/// 当检测到结束信号时，先无阻塞排空音频队列中已入队的帧再触发 finish，
/// 避免有界音频通道背压满载时丢失 `finish()` 信号或尾帧。
fn drain_pending_audio_for_finish<E>(
    rx: &mut tokio::sync::mpsc::Receiver<Vec<u8>>,
    finish_requested: &AtomicBool,
    cancelled: &crate::cancellation::CancellationFlag,
    mut on_audio: impl FnMut(Vec<u8>) -> Result<(), E>,
) -> Result<RealtimeLoopAction, E> {
    if !finish_requested.load(Ordering::Acquire) {
        return Ok(RealtimeLoopAction::Continue);
    }
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Ok(RealtimeLoopAction::Cancel);
        }
        match rx.try_recv() {
            Ok(data) => on_audio(data)?,
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
            | Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                return Ok(RealtimeLoopAction::FinishNow);
            }
        }
    }
}

enum RealtimeOutcome {
    /// 启动阶段已通过 `startup_tx` 向调用方返回错误，不重复发送 `RealtimeEvent::Error`。
    StartupFailed,
    Done,
    RuntimeError(String),
}

/// 进程内云端实时识别 / 同声传译 / macOS Apple Speech 实时会话。
pub struct RealtimeSession {
    tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    finish_requested: Arc<AtomicBool>,
    finish_notify: Arc<tokio::sync::Notify>,
    cancel_flag: CancelFlag,
    finished: AtomicBool,
}

impl RealtimeSession {
    pub fn start(
        req: SpeechRequest,
        on_event: impl FnMut(RealtimeEvent) + Send + 'static,
    ) -> Result<Self, String> {
        Self::start_with_cancel(req, CancelFlag::new(false), on_event)
    }

    pub fn start_with_cancel(
        mut req: SpeechRequest,
        cancel_flag: CancelFlag,
        on_event: impl FnMut(RealtimeEvent) + Send + 'static,
    ) -> Result<Self, String> {
        if cancel_flag.is_cancelled() {
            return Err("识别已取消".into());
        }
        if req.audio.is_some() {
            return Err("实时识别会话不接受音频文件路径".into());
        }
        if req.translation.is_some() {
            return Err("翻译任务请使用 TranslationSession".into());
        }

        #[cfg(target_os = "macos")]
        if req.extension.is_none()
            && req.interpret.is_none()
            && req.provider == providers::apple_speech::PROVIDER_ID
        {
            return Self::start_apple_speech(cancel_flag, on_event);
        }

        let interpret = req.interpret.clone();
        let prepared = prepare_speech(&mut req)?;
        let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
        let finish_requested = Arc::new(AtomicBool::new(false));
        let finish_notify = Arc::new(tokio::sync::Notify::new());
        let worker_cancel = cancel_flag.inner();
        let worker_finish_flag = Arc::clone(&finish_requested);
        let worker_finish_notify = Arc::clone(&finish_notify);
        let (startup_tx, startup_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let role = if interpret.is_some() {
            "nsh-interpret"
        } else {
            "nsh-asr"
        };
        providers::plugin_runtime::spawn_js_worker(role, move || {
            let mut on_event = on_event;
            match run_realtime_js_session(
                prepared,
                interpret,
                worker_cancel,
                rx,
                worker_finish_flag,
                worker_finish_notify,
                startup_tx,
                &mut on_event,
            ) {
                RealtimeOutcome::StartupFailed => {}
                RealtimeOutcome::Done => on_event(RealtimeEvent::Done),
                RealtimeOutcome::RuntimeError(err) => on_event(RealtimeEvent::Error(err)),
            }
        })?;

        startup_rx
            .recv()
            .map_err(|_| "实时识别工作线程启动失败".to_owned())??;

        Ok(Self {
            tx,
            finish_requested,
            finish_notify,
            cancel_flag,
            finished: AtomicBool::new(false),
        })
    }

    #[cfg(target_os = "macos")]
    fn start_apple_speech(
        cancel_flag: CancelFlag,
        on_event: impl FnMut(RealtimeEvent) + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
        let finish_requested = Arc::new(AtomicBool::new(false));
        let finish_notify = Arc::new(tokio::sync::Notify::new());
        let worker_cancel = cancel_flag.inner();
        let worker_finish_flag = Arc::clone(&finish_requested);
        let worker_finish_notify = Arc::clone(&finish_notify);
        let (startup_tx, startup_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);
        std::thread::Builder::new()
            .name("nsh-apple-speech".into())
            .spawn(move || {
                let mut on_event = on_event;
                match run_apple_speech_realtime(
                    rx,
                    worker_finish_flag,
                    worker_finish_notify,
                    worker_cancel,
                    startup_tx,
                    &mut on_event,
                ) {
                    RealtimeOutcome::StartupFailed => {}
                    RealtimeOutcome::Done => on_event(RealtimeEvent::Done),
                    RealtimeOutcome::RuntimeError(err) => on_event(RealtimeEvent::Error(err)),
                }
            })
            .map_err(|e| format!("无法启动 Apple 语音识别线程：{e}"))?;

        startup_rx
            .recv()
            .map_err(|_| "Apple 语音识别线程启动失败".to_owned())??;

        Ok(Self {
            tx,
            finish_requested,
            finish_notify,
            cancel_flag,
            finished: AtomicBool::new(false),
        })
    }

    pub fn send_audio(&self, pcm_i16_bytes: Vec<u8>) -> Result<(), String> {
        if pcm_i16_bytes.is_empty() {
            return Ok(());
        }
        if pcm_i16_bytes.len() > 65_536 || pcm_i16_bytes.len() % 2 != 0 {
            return Err("实时音频帧长度无效".into());
        }
        if tokio::runtime::Handle::try_current().is_ok() {
            self.tx
                .try_send(pcm_i16_bytes)
                .map_err(|_| "实时识别通道已关闭或背压已满".to_owned())
        } else {
            self.tx
                .blocking_send(pcm_i16_bytes)
                .map_err(|_| "实时识别通道已关闭".to_owned())
        }
    }

    pub fn finish(&self) -> Result<(), String> {
        self.finished.store(true, Ordering::Release);
        if self.tx.is_closed() {
            return Err("实时识别通道已关闭".into());
        }
        self.finish_requested.store(true, Ordering::Release);
        self.finish_notify.notify_one();
        Ok(())
    }

    pub fn cancel(&self) {
        self.finished.store(true, Ordering::Release);
        self.cancel_flag.cancel();
    }
}

impl Drop for RealtimeSession {
    fn drop(&mut self) {
        if !self.finished.load(Ordering::Acquire) {
            self.cancel();
        }
    }
}

fn interpret_event(e: &Value, audio: bool) -> Result<Option<InterpretedEvent>, String> {
    let text = || {
        e["text"]
            .as_str()
            .filter(|s| s.len() <= 65_536)
            .map(str::to_owned)
            .ok_or("同传文本无效")
    };
    Ok(Some(match e["type"].as_str().unwrap_or_default() {
        kind @ ("sourceDelta" | "sourceFinal") => InterpretedEvent::Source {
            text: text()?,
            is_final: kind == "sourceFinal",
        },
        kind @ ("translationDelta" | "translationFinal") => InterpretedEvent::Translation {
            text: if kind == "translationFinal" && e["text"].is_null() {
                String::new()
            } else {
                text()?
            },
            is_final: kind == "translationFinal",
        },
        "audio" if audio => {
            let rate = match e.get("sampleRate") {
                None => 24_000,
                Some(rate) => rate
                    .as_u64()
                    .filter(|r| (8_000..=96_000).contains(r))
                    .ok_or("采样率无效")? as u32,
            };
            let data = e["dataBase64"]
                .as_str()
                .filter(|s| s.len() <= 524_288)
                .ok_or("同传音频帧无效")?;
            InterpretedEvent::Audio {
                sample_rate: rate,
                data_base64: data.to_owned(),
            }
        }
        _ => return Ok(None),
    }))
}

#[allow(clippy::too_many_arguments)]
fn run_realtime_js_session(
    prepared: PreparedSpeech,
    interpret: Option<InterpretOptions>,
    cancelled: Arc<crate::cancellation::CancellationFlag>,
    mut rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    finish_requested: Arc<AtomicBool>,
    finish_notify: Arc<tokio::sync::Notify>,
    startup_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
    on_event: &mut dyn FnMut(RealtimeEvent),
) -> RealtimeOutcome {
    let id = uuid::Uuid::new_v4().to_string();
    enum Session {
        Builtin(BuiltinSdkRuntime),
        Connector(providers::plugin_runtime::JsProviderRuntime),
        Interpreter(providers::plugin_runtime::JsProviderRuntime),
    }

    let PreparedSpeech {
        profile,
        keys,
        route,
        spec,
        model,
        custom,
        _active_lock,
        ..
    } = prepared;

    let init_res = (|| -> Result<Session, String> {
        if let Some(options) = &interpret {
            let rt = providers::plugin_runtime::JsProviderRuntime::create(
                spec.ok_or("缺少同传插件")?,
                &profile,
                Duration::from_secs(20),
                Arc::clone(&cancelled),
                Default::default(),
            )?;
            let mut input = json!({
                "providerId": profile.id,
                "model": model,
                "sampleRate": OUTPUT_RATE,
                "targetLanguage": options.target,
                "voiceMode": options.voice,
                "presetVoice": options.preset,
                "outputAudio": options.audio,
                "config": profile.config
            });
            if let Value::Object(ref mut payload) = input {
                custom.write_into(payload);
            }
            rt.call("realtimeStart", &input, Duration::from_secs(20))?;
            Ok(Session::Interpreter(rt))
        } else if let Some(spec) = spec {
            let module = spec
                .capability_id(&model, "speech-recognition", true)?
                .to_string();
            let rt = providers::plugin_runtime::create_plugin_capability_runtime(
                spec,
                &profile,
                &id,
                Duration::from_secs(20),
                Arc::clone(&cancelled),
                Default::default(),
            )?;
            let mut input = serde_json::Map::new();
            input.insert("providerId".into(), json!(profile.id));
            input.insert("model".into(), json!(model));
            input.insert("sampleRate".into(), json!(OUTPUT_RATE));
            input.insert("config".into(), profile.config);
            custom.write_into(&mut input);
            rt.open_capability_session(&module, &Value::Object(input), &id, Duration::from_secs(20))?;
            Ok(Session::Connector(rt))
        } else {
            let route = route.ok_or("缺少内置模型信息")?;
            let rt = BuiltinSdkRuntime::create(
                &profile,
                keys,
                BuiltinSdkScope::speech_recognition(&profile)?,
                id.clone(),
                Arc::clone(&cancelled),
                Default::default(),
            )?;
            let input = realtime_input_with_customization(&profile, &model, &custom);
            rt.realtime_start(&route.source, &route.module_id, input, &id)?;
            Ok(Session::Builtin(rt))
        }
    })();

    let runtime = match init_res {
        Ok(rt) => {
            let _ = startup_tx.send(Ok(()));
            rt
        }
        Err(err) => {
            let _ = startup_tx.send(Err(err));
            return RealtimeOutcome::StartupFailed;
        }
    };

    let mut ready = interpret.is_none();
    if ready {
        on_event(RealtimeEvent::Ready);
    }

    let loop_res: Result<(), String> = (|| {
        let mut deadline: Option<Instant> = None;
        let mut last_keepalive = Instant::now();
        let event_error = |e: &Value, fallback: &str| -> String {
            e.get("message")
                .and_then(Value::as_str)
                .or_else(|| e.get("error").and_then(Value::as_str))
                .or_else(|| {
                    e.get("error")
                        .and_then(|err| err.get("message"))
                        .and_then(Value::as_str)
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback)
                .to_owned()
        };

        loop {
            if cancelled.load(Ordering::Acquire) {
                let _ = match &runtime {
                    Session::Builtin(r) => r.realtime_stop(),
                    Session::Connector(r) => r.close_capability_session(),
                    Session::Interpreter(r) => r
                        .call("realtimeStop", &json!({}), Duration::from_secs(2))
                        .map(|_| ()),
                };
                return Err("识别已取消".into());
            }

            let (events, notify) = match &runtime {
                Session::Builtin(r) => {
                    r.dispatch_host_events()?;
                    (r.take_events(), r.host_events_ready())
                }
                Session::Connector(r) | Session::Interpreter(r) => {
                    r.dispatch_host_events()?;
                    (r.take_events(), r.host_events_ready())
                }
            };

            for value in events {
                let e = value.get("event").unwrap_or(&value);
                if let Some(options) = &interpret {
                    match e["type"].as_str() {
                        Some("ready") if !ready => {
                            ready = true;
                            on_event(RealtimeEvent::Ready);
                        }
                        Some("finished") if deadline.is_some() => return Ok(()),
                        Some("error" | "finished") => {
                            return Err(event_error(e, "同传会话提前结束"));
                        }
                        _ if ready => {
                            if let Some(part) = interpret_event(e, options.audio)? {
                                on_event(RealtimeEvent::Interpreted(part));
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                let text = || e["text"].as_str().unwrap_or_default().to_owned();
                match e["type"].as_str() {
                    Some("final") => on_event(RealtimeEvent::Final(text())),
                    Some("partial") => on_event(RealtimeEvent::Partial(text())),
                    Some("completed" | "finished") if deadline.is_some() => return Ok(()),
                    Some("error" | "completed" | "finished") => {
                        return Err(event_error(e, "会话提前结束"));
                    }
                    _ => {}
                }
            }

            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err("等待识别结果超时".into());
            }

            if last_keepalive.elapsed() >= Duration::from_secs(1) {
                match &runtime {
                    Session::Connector(r) | Session::Interpreter(r) => {
                        let _ = r.refresh_deadline(Duration::from_secs(15));
                    }
                    Session::Builtin(r) => {
                        let _ = r.refresh_deadline(Duration::from_secs(15));
                    }
                }
                last_keepalive = Instant::now();
            }

            if deadline.is_none() && finish_requested.load(Ordering::Acquire) {
                match drain_pending_audio_for_finish(
                    &mut rx,
                    &finish_requested,
                    &cancelled,
                    |data| match &runtime {
                        Session::Builtin(r) => r.realtime_audio(data),
                        Session::Connector(r) => r.send_capability_audio(data),
                        Session::Interpreter(r) if ready => r.call_audio(data),
                        Session::Interpreter(_) => Err("同传尚未就绪".into()),
                    },
                )? {
                    RealtimeLoopAction::FinishNow => {
                        match &runtime {
                            Session::Interpreter(r) => {
                                r.call("realtimeFinish", &json!({}), Duration::from_secs(8))?;
                            }
                            Session::Builtin(r) => {
                                r.realtime_finish()?;
                            }
                            Session::Connector(r) => {
                                r.finish_capability_session(Duration::from_secs(8))?;
                            }
                        }
                        deadline = Some(Instant::now() + Duration::from_secs(8));
                        continue;
                    }
                    RealtimeLoopAction::Cancel => {
                        let _ = match &runtime {
                            Session::Builtin(r) => r.realtime_stop(),
                            Session::Connector(r) => r.close_capability_session(),
                            Session::Interpreter(r) => r
                                .call("realtimeStop", &json!({}), Duration::from_secs(2))
                                .map(|_| ()),
                        };
                        return Err("识别已取消".into());
                    }
                    RealtimeLoopAction::Continue => {}
                }
            }

            enum SelectOutcome {
                Cancel,
                Audio(Vec<u8>),
                ChannelClosed,
                FinishSignaled,
                Wake,
            }

            let keepalive_wait = Duration::from_secs(1).saturating_sub(last_keepalive.elapsed());
            let outcome = crate::async_rt::block_on(async {
                let mut keepalive = tokio::time::interval_at(
                    tokio::time::Instant::now() + keepalive_wait,
                    Duration::from_secs(1),
                );
                tokio::select! {
                    biased;
                    _ = cancelled.cancelled() => SelectOutcome::Cancel,
                    _ = finish_notify.notified(), if deadline.is_none() => SelectOutcome::FinishSignaled,
                    input = rx.recv(), if deadline.is_none() => match input {
                        Some(data) => SelectOutcome::Audio(data),
                        None => SelectOutcome::ChannelClosed,
                    },
                    _ = notify.notified() => SelectOutcome::Wake,
                    _ = keepalive.tick(), if deadline.is_none() => SelectOutcome::Wake,
                    _ = tokio::time::sleep(Duration::from_millis(250)), if deadline.is_some() => SelectOutcome::Wake,
                }
            });

            match outcome {
                SelectOutcome::FinishSignaled => {
                    match drain_pending_audio_for_finish(
                        &mut rx,
                        &finish_requested,
                        &cancelled,
                        |data| match &runtime {
                            Session::Builtin(r) => r.realtime_audio(data),
                            Session::Connector(r) => r.send_capability_audio(data),
                            Session::Interpreter(r) if ready => r.call_audio(data),
                            Session::Interpreter(_) => Err("同传尚未就绪".into()),
                        },
                    )? {
                        RealtimeLoopAction::FinishNow => {
                            match &runtime {
                                Session::Interpreter(r) => {
                                    r.call("realtimeFinish", &json!({}), Duration::from_secs(8))?;
                                }
                                Session::Builtin(r) => {
                                    r.realtime_finish()?;
                                }
                                Session::Connector(r) => {
                                    r.finish_capability_session(Duration::from_secs(8))?;
                                }
                            }
                            deadline = Some(Instant::now() + Duration::from_secs(8));
                        }
                        RealtimeLoopAction::Cancel => {
                            let _ = match &runtime {
                                Session::Builtin(r) => r.realtime_stop(),
                                Session::Connector(r) => r.close_capability_session(),
                                Session::Interpreter(r) => r
                                    .call("realtimeStop", &json!({}), Duration::from_secs(2))
                                    .map(|_| ()),
                            };
                            return Err("识别已取消".into());
                        }
                        RealtimeLoopAction::Continue => {}
                    }
                }
                SelectOutcome::Audio(data) => match &runtime {
                    Session::Builtin(r) => r.realtime_audio(data)?,
                    Session::Connector(r) => r.send_capability_audio(data)?,
                    Session::Interpreter(r) if ready => r.call_audio(data)?,
                    Session::Interpreter(_) => return Err("同传尚未就绪".into()),
                },
                SelectOutcome::ChannelClosed if finish_requested.load(Ordering::Acquire) => {
                    match &runtime {
                        Session::Interpreter(r) => {
                            r.call("realtimeFinish", &json!({}), Duration::from_secs(8))?;
                        }
                        Session::Builtin(r) => {
                            r.realtime_finish()?;
                        }
                        Session::Connector(r) => {
                            r.finish_capability_session(Duration::from_secs(8))?;
                        }
                    }
                    deadline = Some(Instant::now() + Duration::from_secs(8));
                }
                SelectOutcome::Cancel | SelectOutcome::ChannelClosed => {
                    let _ = match &runtime {
                        Session::Builtin(r) => r.realtime_stop(),
                        Session::Connector(r) => r.close_capability_session(),
                        Session::Interpreter(r) => r
                            .call("realtimeStop", &json!({}), Duration::from_secs(2))
                            .map(|_| ()),
                    };
                    return Err("识别已取消".into());
                }
                SelectOutcome::Wake => {}
            }
        }
    })();

    match loop_res {
        Ok(()) => RealtimeOutcome::Done,
        Err(err) => RealtimeOutcome::RuntimeError(err),
    }
}

#[cfg(target_os = "macos")]
fn handle_apple_speech_line(
    raw: &str,
    opened: &mut bool,
    on_event: &mut dyn FnMut(RealtimeEvent),
) -> Option<Result<(), String>> {
    let Ok(ev) = serde_json::from_str::<Value>(raw) else {
        return None;
    };
    match ev["kind"].as_str().unwrap_or_default() {
        "opened" if !*opened => {
            *opened = true;
            on_event(RealtimeEvent::Ready);
            None
        }
        "result" => {
            let text = ev["text"].as_str().unwrap_or_default().to_owned();
            if !text.is_empty() {
                if ev["final"].as_bool().unwrap_or(false) {
                    on_event(RealtimeEvent::Final(text));
                } else {
                    on_event(RealtimeEvent::Partial(text));
                }
            }
            None
        }
        "finish" => Some(Ok(())),
        "error" => {
            let msg = ev["message"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Apple 系统本地识别失败");
            Some(Err(msg.to_owned()))
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn run_apple_speech_realtime(
    mut rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    finish_requested: Arc<AtomicBool>,
    finish_notify: Arc<tokio::sync::Notify>,
    cancelled: Arc<crate::cancellation::CancellationFlag>,
    startup_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
    on_event: &mut dyn FnMut(RealtimeEvent),
) -> RealtimeOutcome {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

    const OPEN_TIMEOUT: Duration = Duration::from_secs(12);
    const FINISH_TIMEOUT: Duration = Duration::from_secs(10);

    type DynReader = Box<dyn AsyncRead + Unpin + Send>;
    type DynWriter = Box<dyn AsyncWrite + Unpin + Send>;

    struct SocketCleanup(PathBuf);
    impl Drop for SocketCleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    let mut capability = providers::apple_speech::refresh_status();
    let check_err = if !capability.identity_valid {
        Some(if capability.message.trim().is_empty() {
            "Apple 语音识别助手缺少 macOS 权限身份，请重新安装应用".into()
        } else {
            capability.message.clone()
        })
    } else if !capability.available {
        Some(if capability.message.trim().is_empty() {
            "当前设备或系统语言不支持 Apple 系统本地识别".into()
        } else {
            capability.message.clone()
        })
    } else if matches!(capability.authorization.as_str(), "denied" | "restricted") {
        Some(if capability.message.trim().is_empty() {
            "请在 macOS「系统设置 → 隐私与安全性 → 语音识别」中允许说吧!".into()
        } else {
            capability.message.clone()
        })
    } else {
        None
    };
    if let Some(err) = check_err {
        let _ = startup_tx.send(Err(err));
        return RealtimeOutcome::StartupFailed;
    }
    if cancelled.load(Ordering::Acquire) {
        let _ = startup_tx.send(Err("识别已取消".into()));
        return RealtimeOutcome::StartupFailed;
    }
    if !capability.installed {
        let prepared = crate::async_rt::block_on(async {
            tokio::select! {
                biased;
                _ = cancelled.cancelled() => Err("识别已取消".to_owned()),
                res = providers::apple_speech::prepare() => {
                    res.map_err(|e| format!("准备 Apple 本地语音识别资源失败：{e}"))
                }
            }
        });
        match prepared {
            Ok(next) => capability = next,
            Err(err) => {
                let _ = startup_tx.send(Err(err));
                return RealtimeOutcome::StartupFailed;
            }
        }
    }
    if cancelled.load(Ordering::Acquire) {
        let _ = startup_tx.send(Err("识别已取消".into()));
        return RealtimeOutcome::StartupFailed;
    }
    if !capability.available || !capability.installed {
        let err = "macOS 未能准备当前系统语言的本地语音识别资源".to_owned();
        let _ = startup_tx.send(Err(err));
        return RealtimeOutcome::StartupFailed;
    }
    let _ = startup_tx.send(Ok(()));

    let res = crate::async_rt::block_on(async move {
        let mut socket_guard: Option<SocketCleanup> = None;
        let (mut writer, mut lines, mut child, mut stderr): (
            Option<DynWriter>,
            tokio::io::Lines<tokio::io::BufReader<DynReader>>,
            Option<tokio::process::Child>,
            Option<tokio::process::ChildStderr>,
        ) = if providers::apple_speech::uses_development_bundle() {
            use std::os::unix::fs::PermissionsExt;
            let socket_dir = PathBuf::from(format!("/tmp/sayit-asr-{}", std::process::id()));
            std::fs::create_dir_all(&socket_dir)
                .map_err(|e| format!("创建 Apple 开发语音目录失败：{e}"))?;
            let _ = std::fs::set_permissions(&socket_dir, std::fs::Permissions::from_mode(0o700));
            let short_id = &uuid::Uuid::new_v4().simple().to_string()[..12];
            let socket_path = socket_dir.join(format!("{short_id}.sock"));
            let listener = tokio::net::UnixListener::bind(&socket_path)
                .map_err(|e| format!("创建 Apple 开发语音通道失败：{e}"))?;
            socket_guard = Some(SocketCleanup(socket_path.clone()));
            let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
            let bundle = providers::apple_speech::development_bundle_path();
            let open_child = tokio::process::Command::new("/usr/bin/open")
                .args(["-n", "-g"])
                .arg(&bundle)
                .args(["--args", "--socket"])
                .arg(&socket_path)
                .args(["--sample-rate", "16000"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("启动 Apple 开发语音辅助进程失败：{e}"))?;
            let output = tokio::select! {
                biased;
                _ = cancelled.cancelled() => {
                    return Err("识别已取消".into());
                }
                res = open_child.wait_with_output() => {
                    res.map_err(|e| format!("启动 Apple 开发语音辅助进程失败：{e}"))?
                }
            };
            if !output.status.success() {
                return Err(format!(
                    "启动 Apple 开发语音辅助进程失败：{}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
            let accepted = tokio::select! {
                biased;
                _ = cancelled.cancelled() => {
                    return Err("识别已取消".into());
                }
                res = tokio::time::timeout(Duration::from_secs(15), listener.accept()) => res,
            };
            let (stream, _) = accepted
                .map_err(|_| "等待 Apple 开发语音辅助进程连接超时".to_string())?
                .map_err(|e| format!("Apple 开发语音辅助进程连接失败：{e}"))?;
            socket_guard.take();
            if let Ok(cred) = stream.peer_cred() {
                extern "C" {
                    fn geteuid() -> u32;
                }
                let expected_uid = unsafe { geteuid() };
                if cred.uid() != expected_uid {
                    return Err("拒绝非当前用户的 Apple 开发语音连接".into());
                }
            }
            let (reader, writer) = stream.into_split();
            (
                Some(Box::new(writer) as DynWriter),
                tokio::io::BufReader::new(Box::new(reader) as DynReader).lines(),
                None,
                None,
            )
        } else {
            let mut cmd = providers::apple_speech::command(OUTPUT_RATE);
            let mut proc = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("启动 Apple 语音识别助手失败：{e}"))?;
            let w = proc
                .stdin
                .take()
                .ok_or_else(|| "Apple 语音识别标准输入不可用".to_string())?;
            let r = proc
                .stdout
                .take()
                .ok_or_else(|| "无法读取 Apple 语音识别输出".to_string())?;
            let err = proc.stderr.take();
            (
                Some(Box::new(w) as DynWriter),
                tokio::io::BufReader::new(Box::new(r) as DynReader).lines(),
                Some(proc),
                err,
            )
        };

        enum StreamPhase {
            WaitFinish,
            Completed(Result<(), String>),
        }

        let mut opened = false;
        let open_deadline = tokio::time::Instant::now() + OPEN_TIMEOUT;
        let phase: StreamPhase = loop {
            if opened && writer.is_some() && finish_requested.load(Ordering::Acquire) {
                let mut pending = Vec::new();
                while let Ok(bytes) = rx.try_recv() {
                    if !bytes.is_empty() {
                        pending.push(bytes);
                    }
                }
                let mut write_err = None;
                for bytes in pending {
                    if cancelled.load(Ordering::Acquire) {
                        write_err = Some("识别已取消".to_owned());
                        break;
                    }
                    let mut f32_bytes = Vec::with_capacity(bytes.len() * 2);
                    for chunk in bytes.chunks_exact(2) {
                        let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
                        f32_bytes.extend_from_slice(&sample.to_le_bytes());
                    }
                    if let Some(w) = writer.as_mut() {
                        if let Err(e) = w.write_all(&f32_bytes).await {
                            write_err = Some(format!("发送音频到 Apple 本地识别失败：{e}"));
                            break;
                        }
                    }
                }
                if let Some(err) = write_err {
                    break StreamPhase::Completed(Err(err));
                }
                if let Some(mut w) = writer.take() {
                    let _ = w.shutdown().await;
                }
                break StreamPhase::WaitFinish;
            }
            tokio::select! {
                biased;
                _ = cancelled.cancelled() => break StreamPhase::Completed(Err("识别已取消".into())),
                _ = tokio::time::sleep_until(open_deadline), if !opened => {
                    break StreamPhase::Completed(Err("等待 Apple 系统本地识别就绪超时".into()));
                }
                _ = finish_notify.notified(), if opened && writer.is_some() => {
                    continue;
                }
                frame = rx.recv(), if opened && writer.is_some() => match frame {
                    Some(bytes) if !bytes.is_empty() => {
                        let mut f32_bytes = Vec::with_capacity(bytes.len() * 2);
                        for chunk in bytes.chunks_exact(2) {
                            let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
                            f32_bytes.extend_from_slice(&sample.to_le_bytes());
                        }
                        if let Some(w) = writer.as_mut() {
                            if let Err(e) = w.write_all(&f32_bytes).await {
                                break StreamPhase::Completed(Err(format!("发送音频到 Apple 本地识别失败：{e}")));
                            }
                        }
                    }
                    Some(_) => {}
                    None => {
                        if let Some(mut w) = writer.take() {
                            let _ = w.shutdown().await;
                        }
                        break StreamPhase::WaitFinish;
                    }
                },
                line = lines.next_line() => match line {
                    Ok(Some(raw)) => {
                        if let Some(outcome) = handle_apple_speech_line(&raw, &mut opened, &mut *on_event) {
                            break StreamPhase::Completed(outcome);
                        }
                    }
                    Ok(None) => {
                        let mut err_buf = String::new();
                        if let Some(mut err_pipe) = stderr.take() {
                            let _ = tokio::time::timeout(
                                Duration::from_millis(500),
                                err_pipe.read_to_string(&mut err_buf),
                            )
                            .await;
                        }
                        let detail = err_buf.trim();
                        if !detail.is_empty() {
                            break StreamPhase::Completed(Err(format!("Apple 语音识别助手异常退出：{detail}")));
                        }
                        break StreamPhase::Completed(Err("Apple 语音识别助手提前结束，未返回完成信号".into()));
                    }
                    Err(e) => break StreamPhase::Completed(Err(format!("读取 Apple 本地识别输出失败：{e}"))),
                }
            }
        };

        let res: Result<(), String> = match phase {
            StreamPhase::Completed(outcome) => outcome,
            StreamPhase::WaitFinish => {
                match tokio::time::timeout(FINISH_TIMEOUT, async {
                    loop {
                        tokio::select! {
                            biased;
                            _ = cancelled.cancelled() => return Err("识别已取消".to_owned()),
                            line = lines.next_line() => match line {
                                Ok(Some(raw)) => {
                                    if let Some(outcome) = handle_apple_speech_line(&raw, &mut opened, &mut *on_event) {
                                        return outcome;
                                    }
                                }
                                Ok(None) => {
                                    let mut err_buf = String::new();
                                    if let Some(mut err_pipe) = stderr.take() {
                                        let _ = tokio::time::timeout(
                                            Duration::from_millis(500),
                                            err_pipe.read_to_string(&mut err_buf),
                                        )
                                        .await;
                                    }
                                    let detail = err_buf.trim();
                                    if !detail.is_empty() {
                                        return Err(format!("Apple 语音识别助手异常退出：{detail}"));
                                    }
                                    return Err("Apple 语音识别助手提前结束，未返回完成信号".into());
                                }
                                Err(e) => return Err(format!("读取 Apple 本地识别输出失败：{e}")),
                            }
                        }
                    }
                })
                .await
                {
                    Ok(inner) => inner,
                    Err(_) => Err("等待 Apple 系统本地识别收尾超时".into()),
                }
            }
        };

        drop(writer);
        if let Some(mut proc) = child.take() {
            let _ = proc.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(2), proc.wait()).await;
        }
        drop(socket_guard);
        res
    });
    match res {
        Ok(()) => RealtimeOutcome::Done,
        Err(err) => RealtimeOutcome::RuntimeError(err),
    }
}

/// 进程内持久化云端翻译会话（免重复建运行时与鉴权）。
pub struct TranslationSession {
    service: providers::capabilities::TranslationProvider,
    model: String,
    pair: TranslationPair,
    _active_lock: Option<providers::plugin_package::native::Active>,
}

impl TranslationSession {
    pub fn start(mut req: SpeechRequest) -> Result<Self, String> {
        let pair = req.translation.clone().ok_or("翻译会话缺少源/目标语言配置")?;
        if req.audio.is_some() {
            return Err("翻译任务不接受音频".into());
        }
        let prepared = prepare_speech(&mut req)?;
        let service = providers::capabilities::translation_for_with_plugin(
            &prepared.profile,
            prepared.spec,
            prepared.keys,
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            service,
            model: prepared.model,
            pair,
            _active_lock: prepared._active_lock,
        })
    }

    pub fn translate(
        &self,
        text: &str,
        cancel: CancellationToken,
        mut on_delta: impl FnMut(&str) + Send,
    ) -> Result<String, String> {
        crate::async_rt::block_on(self.service.translate_streaming(
            &self.model,
            text,
            &self.pair.source,
            &self.pair.target,
            cancel,
            |partial| on_delta(partial),
        ))
        .map_err(|e| {
            let msg = e.trim();
            if msg.is_empty() {
                "翻译失败，请检查语言组合、密钥、额度与网络".to_owned()
            } else {
                msg.to_owned()
            }
        })
    }
}

// ---------- 智能助手语音播报（TTS） ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceProvider {
    DeepSeek,
    Bailian,
    Volcengine,
}

#[derive(Clone, Debug)]
pub struct ReadAloudRequest {
    pub voice_provider: VoiceProvider,
    pub key: SecretString,
    pub answer: String,
    pub workspace_id: Option<String>,
    pub endpoint: Option<String>,
}

fn normalize_deepseek_tts_endpoint(raw: &str) -> Option<String> {
    let mut ep = raw.trim().trim_end_matches('/');
    if ep.is_empty() {
        return None;
    }
    for suffix in ["/chat/completions", "/messages", "/completions"] {
        if let Some(stripped) = ep.strip_suffix(suffix) {
            ep = stripped.trim_end_matches('/');
            break;
        }
    }
    if let Some(stripped) = ep.strip_suffix("/v1") {
        ep = stripped.trim_end_matches('/');
    }
    (!ep.is_empty()).then(|| ep.to_owned())
}

pub fn read_aloud(req: ReadAloudRequest, cancel: CancellationToken) -> Result<(), String> {
    use crate::application::assistant_tts;

    let key = req.key.into_zeroizing();
    let mut profile = match req.voice_provider {
        VoiceProvider::Bailian => providers::bailian_profile(),
        VoiceProvider::Volcengine => providers::volcengine_profile(),
        VoiceProvider::DeepSeek => ProviderProfile {
            id: "llm-deepseek".into(),
            kind: "llm:deepseek".into(),
            display_name: "DeepSeek".into(),
            auth_kind: "api-key".into(),
            enabled: true,
            keep_loaded: false,
            capabilities: vec!["llm".into()],
            config: json!({}),
            config_fields: Vec::new(),
            actions: Vec::new(),
        },
    };
    if req.voice_provider == VoiceProvider::DeepSeek {
        if let Some(ep) = req
            .endpoint
            .as_deref()
            .and_then(normalize_deepseek_tts_endpoint)
        {
            if let Some(obj) = profile.config.as_object_mut() {
                obj.insert("endpoint".into(), json!(ep));
            }
        }
    }
    if req.voice_provider == VoiceProvider::Bailian {
        if let Some(ws) = req
            .workspace_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(obj) = profile.config.as_object_mut() {
                obj.insert("workspaceId".into(), json!(ws));
            }
        }
    }
    let keys = credentials(&profile.id, key)?;
    let backend = assistant_tts::with_speech_key(&profile).ok_or("当前服务不支持语音播报")?;
    crate::async_rt::block_on(assistant_tts::speak_answer(backend, keys, &req.answer, cancel))
        .map_err(|e| {
            let msg = e.to_string();
            if msg.trim().is_empty() {
                "播报失败，请检查语音权限、额度和输出设备".to_owned()
            } else {
                msg
            }
        })
}

// ---------- 云端热词同步（正式版 deskhw* + 测试版 nshbhw* + 百炼自定义实例 + 插件） ----------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum CustomizationOp {
    Push {
        hotwords: Vec<(String, i32)>,
        existing_ids: BTreeMap<String, String>,
    },
    Pull,
    Clear {
        existing_ids: BTreeMap<String, String>,
    },
}

#[derive(Clone, Debug)]
pub struct CustomizationRequest {
    pub product_id: String,
    pub provider: String,
    pub key: SecretString,
    pub extension: Option<(String, String)>,
    pub extra_secrets: BTreeMap<String, SecretString>,
    pub browser_session: Option<SecretString>,
    pub provider_config: serde_json::Map<String, Value>,
    pub op: CustomizationOp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomizationResult {
    pub ok: bool,
    pub vocabulary_ids: BTreeMap<String, String>,
    pub hotwords: Option<Vec<(String, i32)>>,
    pub message: String,
}

trait VocabularyApi {
    fn create(
        &self,
        model: &str,
        prefix: &str,
        words: &[HotwordEntry],
    ) -> impl std::future::Future<Output = Result<String, String>>;
    fn update(
        &self,
        id: &str,
        words: &[HotwordEntry],
    ) -> impl std::future::Future<Output = Result<(), String>>;
    fn delete(&self, id: &str) -> impl std::future::Future<Output = Result<(), String>>;
    fn list(
        &self,
        prefix: &str,
        only_ok: bool,
    ) -> impl std::future::Future<Output = Result<Vec<String>, String>>;
    fn query(
        &self,
        id: &str,
    ) -> impl std::future::Future<Output = Result<Vec<HotwordEntry>, String>>;
}

fn sanitize_bailian_workspace_id(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("阿里云百炼业务空间 ID（workspaceId）不能包含控制字符".into());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    http::HeaderValue::from_str(trimmed)
        .map_err(|_| "阿里云百炼业务空间 ID（workspaceId）包含非法请求头字符".to_owned())?;
    Ok(Some(trimmed.to_owned()))
}

async fn race_customization_cancel<T>(
    cancel: &CancelFlag,
    fut: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    if cancel.is_cancelled() {
        return Err("已取消热词同步".into());
    }
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("已取消热词同步".into()),
        res = fut => res,
    }
}

async fn read_response_text_capped(
    mut resp: reqwest::Response,
    max_bytes: usize,
    cancel: &CancelFlag,
) -> Result<String, String> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(format!("热词接口响应体超过 {max_bytes} 字节上限"));
        }
    }
    let mut buf = Vec::new();
    loop {
        if cancel.is_cancelled() {
            return Err("已取消热词同步".into());
        }
        let next = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("已取消热词同步".into()),
            chunk = resp.chunk() => chunk,
        }
        .map_err(|e| {
            format!(
                "读取热词接口响应失败：{}",
                providers::shared_http::format_error_chain(&e)
            )
        })?;
        let Some(bytes) = next else {
            break;
        };
        if buf.len().saturating_add(bytes.len()) > max_bytes {
            return Err(format!("热词接口响应体超过 {max_bytes} 字节上限"));
        }
        buf.extend_from_slice(&bytes);
    }
    String::from_utf8(buf).map_err(|e| format!("热词接口响应不是有效 UTF-8：{e}"))
}

struct BailianVocabApi<'a> {
    key: &'a str,
    workspace_id: Option<String>,
    custom_url: Option<String>,
    cancel: CancelFlag,
}

impl<'a> BailianVocabApi<'a> {
    fn uses_standard_endpoint(&self) -> bool {
        self.workspace_id.is_none() && self.custom_url.is_none()
    }

    async fn post_custom(&self, body: Value) -> Result<Value, String> {
        if self.cancel.is_cancelled() {
            return Err("已取消热词同步".into());
        }
        let workspace_id = sanitize_bailian_workspace_id(self.workspace_id.as_deref())?;
        let url = self
            .custom_url
            .as_deref()
            .unwrap_or(BAILIAN_CUSTOMIZATION_URL);
        let client = CUSTOM_BAILIAN_HTTP.get();
        let mut req = client
            .post(url)
            .header("Authorization", format!("Bearer {}", self.key.trim()))
            .header("Content-Type", "application/json");
        if let Some(ws) = workspace_id.as_deref() {
            req = req.header("X-DashScope-WorkSpace", ws);
        }
        let resp = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err("已取消热词同步".into()),
            res = req.json(&body).send() => res,
        }
        .map_err(|e| {
            format!(
                "请求热词接口失败：{}",
                providers::shared_http::format_error_chain(&e)
            )
        })?;
        let status = resp.status();
        let text =
            read_response_text_capped(resp, MAX_CUSTOM_BAILIAN_RESPONSE_BYTES, &self.cancel)
                .await?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| format!("热词接口响应解析失败：{e}"))?;
        if !status.is_success() {
            let message = value
                .get("message")
                .or_else(|| value.get("msg"))
                .and_then(Value::as_str)
                .unwrap_or(&text);
            return Err(format!("热词接口返回 {status}：{message}"));
        }
        Ok(value)
    }
}

impl VocabularyApi for BailianVocabApi<'_> {
    async fn create(
        &self,
        model: &str,
        prefix: &str,
        words: &[HotwordEntry],
    ) -> Result<String, String> {
        if self.cancel.is_cancelled() {
            return Err("已取消热词同步".into());
        }
        if self.uses_standard_endpoint() {
            return race_customization_cancel(
                &self.cancel,
                providers::alibabacloud::create_vocabulary(self.key, model, prefix, words),
            )
            .await;
        }
        let value = self
            .post_custom(json!({
                "model": "speech-biasing",
                "input": {
                    "action": "create_vocabulary",
                    "target_model": model,
                    "prefix": prefix,
                    "vocabulary": words,
                }
            }))
            .await?;
        value
            .pointer("/output/vocabulary_id")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .ok_or_else(|| "创建热词列表失败：响应缺少 vocabulary_id".to_string())
    }

    async fn update(&self, id: &str, words: &[HotwordEntry]) -> Result<(), String> {
        if self.cancel.is_cancelled() {
            return Err("已取消热词同步".into());
        }
        if self.uses_standard_endpoint() {
            return race_customization_cancel(
                &self.cancel,
                providers::alibabacloud::update_vocabulary(self.key, id, words),
            )
            .await;
        }
        self.post_custom(json!({
            "model": "speech-biasing",
            "input": {
                "action": "update_vocabulary",
                "vocabulary_id": id,
                "vocabulary": words,
            }
        }))
        .await?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<(), String> {
        if self.cancel.is_cancelled() {
            return Err("已取消热词同步".into());
        }
        if self.uses_standard_endpoint() {
            return race_customization_cancel(
                &self.cancel,
                providers::alibabacloud::delete_vocabulary(self.key, id),
            )
            .await;
        }
        self.post_custom(json!({
            "model": "speech-biasing",
            "input": {
                "action": "delete_vocabulary",
                "vocabulary_id": id,
            }
        }))
        .await?;
        Ok(())
    }

    async fn list(&self, prefix: &str, only_ok: bool) -> Result<Vec<String>, String> {
        if self.cancel.is_cancelled() {
            return Err("已取消热词同步".into());
        }
        if self.uses_standard_endpoint() {
            return race_customization_cancel(
                &self.cancel,
                providers::alibabacloud::list_vocabulary_all_pages(self.key, prefix, only_ok),
            )
            .await;
        }
        #[derive(Deserialize)]
        struct Summary {
            vocabulary_id: String,
            status: String,
            #[serde(default)]
            gmt_modified: String,
        }
        const PAGE_SIZE: usize = 50;
        const MAX_PAGES: usize = 20;
        let mut summaries = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for page_index in 0..MAX_PAGES {
            if self.cancel.is_cancelled() {
                return Err("已取消热词同步".into());
            }
            let value = self
                .post_custom(json!({
                    "model": "speech-biasing",
                    "input": {
                        "action": "list_vocabulary",
                        "prefix": prefix,
                        "page_index": page_index,
                        "page_size": PAGE_SIZE,
                    }
                }))
                .await?;
            let list = value
                .pointer("/output/vocabulary_list")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let page_len = list.len();
            for item in list {
                let Ok(summary) = serde_json::from_value::<Summary>(item) else {
                    continue;
                };
                if only_ok && summary.status != "OK" {
                    continue;
                }
                if seen.insert(summary.vocabulary_id.clone()) {
                    summaries.push(summary);
                }
            }
            if page_len < PAGE_SIZE {
                break;
            }
        }
        summaries.sort_by(|a, b| b.gmt_modified.cmp(&a.gmt_modified));
        Ok(summaries.into_iter().map(|s| s.vocabulary_id).collect())
    }

    async fn query(&self, id: &str) -> Result<Vec<HotwordEntry>, String> {
        if self.cancel.is_cancelled() {
            return Err("已取消热词同步".into());
        }
        if self.uses_standard_endpoint() {
            return race_customization_cancel(
                &self.cancel,
                providers::alibabacloud::query_vocabulary(self.key, id),
            )
            .await;
        }
        let value = self
            .post_custom(json!({
                "model": "speech-biasing",
                "input": {
                    "action": "query_vocabulary",
                    "vocabulary_id": id,
                }
            }))
            .await?;
        value
            .pointer("/output/vocabulary")
            .and_then(|v| serde_json::from_value::<Vec<HotwordEntry>>(v.clone()).ok())
            .ok_or_else(|| "查询热词列表失败：响应缺少 vocabulary".to_string())
    }
}

fn is_bailian_customization_target(
    provider: &str,
    provider_config: &serde_json::Map<String, Value>,
) -> bool {
    let p = provider.trim().to_ascii_lowercase();
    if p == providers::BAILIAN_PROVIDER_ID
        || p.starts_with("bailian-")
        || p.starts_with("bailian_")
        || p.starts_with("llm-bailian")
    {
        return true;
    }
    if provider_config
        .get("adapter")
        .and_then(Value::as_str)
        .is_some_and(|a| a.eq_ignore_ascii_case("bailian"))
    {
        return true;
    }
    if provider_config
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|k| k.eq_ignore_ascii_case("sdk:bailian") || k.eq_ignore_ascii_case("llm:bailian"))
    {
        return true;
    }
    if provider_config
        .get("workspaceId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return true;
    }
    false
}

fn resolve_bailian_custom_url(
    provider_config: &serde_json::Map<String, Value>,
) -> Result<Option<String>, String> {
    let Some(raw) = provider_config
        .get("customizationEndpoint")
        .or_else(|| provider_config.get("endpoint"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(None);
    };
    let parsed = providers::plugin_runtime::validate_custom_http_endpoint(raw)?;
    let normalized = raw.trim_end_matches('/');
    if normalized.ends_with("/customization") {
        return Ok(Some(normalized.to_owned()));
    }
    let origin = parsed.origin().ascii_serialization();
    Ok(Some(format!(
        "{origin}/api/v1/services/audio/asr/customization"
    )))
}

async fn clear_bailian_vocabularies<A: VocabularyApi>(
    api: &A,
    targets: &[(&str, &str)],
    is_beta: bool,
    existing_ids: BTreeMap<String, String>,
    ok_message: &str,
    err_prefix: &str,
    cancel: &CancelFlag,
) -> Result<CustomizationResult, String> {
    if cancel.is_cancelled() {
        return Err("已取消热词同步".into());
    }
    let mut remaining = BTreeMap::new();
    let mut failures = Vec::new();
    let mut detached_foreign = 0usize;
    let mut deleted_cloud = 0usize;

    for (model, raw_id) in &existing_ids {
        let trimmed = raw_id.trim();
        if !trimmed.is_empty() && !is_vocab_id_for_targets(targets, model, trimmed) {
            detached_foreign += 1;
        }
    }

    for &(target_model, prefix) in targets {
        if cancel.is_cancelled() {
            return Err("已取消热词同步".into());
        }
        let local_id = existing_ids
            .get(target_model)
            .map(|v| v.trim().to_owned())
            .filter(|v| is_vocab_id_for_targets(targets, target_model, v));

        let cloud_ids = match api.list(prefix, false).await {
            Ok(ids) => ids
                .into_iter()
                .filter(|id| is_vocab_id_for_targets(targets, target_model, id))
                .collect::<Vec<_>>(),
            Err(err) => {
                if cancel.is_cancelled() {
                    return Err("已取消热词同步".into());
                }
                if let Some(id) = local_id {
                    remaining.insert(target_model.to_owned(), id);
                }
                failures.push(format!("{target_model}：核验云端词表失败（{err}）"));
                continue;
            }
        };

        let mut model_failed = None;
        for id in cloud_ids {
            if cancel.is_cancelled() {
                return Err("已取消热词同步".into());
            }
            match api.delete(&id).await {
                Ok(()) => deleted_cloud += 1,
                Err(err) => {
                    if cancel.is_cancelled() {
                        return Err("已取消热词同步".into());
                    }
                    if model_failed.is_none() {
                        model_failed = Some(id.clone());
                    }
                    failures.push(format!("{target_model}：{err}"));
                }
            }
        }
        if let Some(failed_id) = model_failed {
            remaining.insert(target_model.to_owned(), failed_id);
        }
    }

    if failures.is_empty() {
        let message = if detached_foreign > 0 && deleted_cloud == 0 && is_beta {
            "已解绑旧共享词表（未删除正式版云端资源）".into()
        } else if detached_foreign > 0 {
            format!("{ok_message}（已安全跳过 {detached_foreign} 条非当前命名空间词表）")
        } else {
            ok_message.into()
        };
        Ok(CustomizationResult {
            ok: true,
            vocabulary_ids: remaining,
            hotwords: None,
            message,
        })
    } else {
        Ok(CustomizationResult {
            ok: false,
            vocabulary_ids: remaining,
            hotwords: None,
            message: format!("{err_prefix}：{}", failures.join("；")),
        })
    }
}

async fn execute_bailian_customization<A: VocabularyApi>(
    api: &A,
    targets: &[(&str, &str)],
    is_beta: bool,
    op: CustomizationOp,
    cancel: &CancelFlag,
) -> Result<CustomizationResult, String> {
    if cancel.is_cancelled() {
        return Err("已取消热词同步".into());
    }
    match op {
        CustomizationOp::Push {
            hotwords,
            existing_ids,
        } => {
            let prefs = customization::normalize(&CustomizationPrefs {
                hotwords: hotwords
                    .into_iter()
                    .map(|(text, weight)| HotwordEntry { text, weight })
                    .collect(),
                context_template: String::new(),
            });
            if prefs.hotwords.is_empty() {
                return clear_bailian_vocabularies(
                    api,
                    targets,
                    is_beta,
                    existing_ids,
                    "热词已清空，云端词表同步清除",
                    "部分云端词表清除失败",
                    cancel,
                )
                .await;
            }

            let mut vocabulary_ids = BTreeMap::new();
            let mut failures = Vec::new();
            for &(target_model, prefix) in targets {
                if cancel.is_cancelled() {
                    return Err("已取消热词同步".into());
                }
                let local_id = existing_ids
                    .get(target_model)
                    .map(|v| v.trim().to_owned())
                    .filter(|v| is_vocab_id_for_targets(targets, target_model, v));

                let cloud_ids = match api.list(prefix, false).await {
                    Ok(ids) => ids
                        .into_iter()
                        .filter(|id| is_vocab_id_for_targets(targets, target_model, id))
                        .collect::<Vec<_>>(),
                    Err(err) => {
                        if cancel.is_cancelled() {
                            return Err("已取消热词同步".into());
                        }
                        if let Some(id) = local_id {
                            vocabulary_ids.insert(target_model.to_owned(), id);
                        }
                        failures.push(format!("{target_model}：核验云端词表失败（{err}）"));
                        continue;
                    }
                };

                if cancel.is_cancelled() {
                    return Err("已取消热词同步".into());
                }

                let chosen_existing = local_id
                    .as_deref()
                    .filter(|id| cloud_ids.iter().any(|c| c == id))
                    .map(str::to_owned)
                    .or_else(|| cloud_ids.first().cloned());

                let result = if let Some(target_id) = chosen_existing {
                    match api.update(&target_id, &prefs.hotwords).await {
                        Ok(()) => Ok(target_id),
                        Err(err) => {
                            if cancel.is_cancelled() {
                                return Err("已取消热词同步".into());
                            }
                            vocabulary_ids.insert(target_model.to_owned(), target_id);
                            Err(err)
                        }
                    }
                } else {
                    match api.create(target_model, prefix, &prefs.hotwords).await {
                        Ok(created_id)
                            if is_vocab_id_for_targets(targets, target_model, &created_id) =>
                        {
                            Ok(created_id)
                        }
                        Ok(created_id) => Err(format!(
                            "服务端返回的词表 ID「{created_id}」不符合命名空间（{prefix}），已拒绝绑定"
                        )),
                        Err(err) => {
                            if cancel.is_cancelled() {
                                return Err("已取消热词同步".into());
                            }
                            Err(err)
                        }
                    }
                };

                match result {
                    Ok(id) => {
                        vocabulary_ids.insert(target_model.to_owned(), id);
                    }
                    Err(err) => failures.push(format!("{target_model}：{err}")),
                }
            }

            Ok(if failures.is_empty() {
                CustomizationResult {
                    ok: true,
                    vocabulary_ids,
                    hotwords: None,
                    message: format!("已同步 {} 条热词", prefs.hotwords.len()),
                }
            } else {
                CustomizationResult {
                    ok: false,
                    vocabulary_ids,
                    hotwords: None,
                    message: format!(
                        "部分模型的热词同步失败，已成功的部分不受影响，可重试：{}",
                        failures.join("；")
                    ),
                }
            })
        }
        CustomizationOp::Pull => {
            let mut vocabulary_ids = BTreeMap::new();
            let mut hotwords: Option<Vec<HotwordEntry>> = None;
            let mut query_err: Option<String> = None;
            let mut list_err: Option<String> = None;
            let mut list_ok = false;
            let mut found_any_id = false;
            for &(target_model, prefix) in targets {
                if cancel.is_cancelled() {
                    return Err("已取消热词同步".into());
                }
                let ids = match api.list(prefix, true).await {
                    Ok(ids) => {
                        list_ok = true;
                        ids.into_iter()
                            .filter(|id| is_vocab_id_for_targets(targets, target_model, id))
                            .collect::<Vec<_>>()
                    }
                    Err(err) => {
                        if cancel.is_cancelled() {
                            return Err("已取消热词同步".into());
                        }
                        if list_err.is_none() {
                            list_err = Some(err);
                        }
                        continue;
                    }
                };
                let Some(vocab_id) = ids.into_iter().next() else {
                    continue;
                };
                found_any_id = true;
                if hotwords.is_none() {
                    if cancel.is_cancelled() {
                        return Err("已取消热词同步".into());
                    }
                    match api.query(&vocab_id).await {
                        Ok(content) => hotwords = Some(content),
                        Err(err) => {
                            if cancel.is_cancelled() {
                                return Err("已取消热词同步".into());
                            }
                            query_err = Some(err);
                        }
                    }
                }
                vocabulary_ids.insert(target_model.to_owned(), vocab_id);
            }
            let entries = match hotwords {
                Some(content) => content,
                None if found_any_id => {
                    return Err(query_err.unwrap_or_else(|| "查询热词列表内容失败".into()));
                }
                None if !list_ok => {
                    return Err(list_err.unwrap_or_else(|| "查询云端热词列表失败".into()));
                }
                None => {
                    return Err(if is_beta {
                        "云端未找到测试版独立命名空间下的热词列表".into()
                    } else {
                        "云端未找到已同步的热词列表".into()
                    });
                }
            };
            let normalized = customization::normalize(&CustomizationPrefs {
                hotwords: entries,
                context_template: String::new(),
            });
            let words = normalized
                .hotwords
                .into_iter()
                .map(|h| (h.text, h.weight))
                .collect::<Vec<_>>();
            Ok(CustomizationResult {
                ok: true,
                vocabulary_ids,
                hotwords: Some(words),
                message: "获取热词完成".into(),
            })
        }
        CustomizationOp::Clear { existing_ids } => clear_bailian_vocabularies(
            api,
            targets,
            is_beta,
            existing_ids,
            "云端词表已清除",
            "清除云端词表失败",
            cancel,
        )
        .await,
    }
}

pub fn sync_customization(
    req: CustomizationRequest,
    cancel: CancelFlag,
) -> Result<CustomizationResult, String> {
    if cancel.is_cancelled() {
        return Err("已取消热词同步".into());
    }
    let targets = vocabulary_targets_for_product(&req.product_id)?;
    let is_beta = req.product_id.trim() == PRODUCT_ID_NSH_BETA;
    let key = req.key.into_zeroizing();

    if let Some((plugin_id, digest)) = req.extension {
        sync_connectors_home();
        let extra_secrets: BTreeMap<String, Zeroizing<String>> = req
            .extra_secrets
            .into_iter()
            .map(|(k, v)| (k, v.into_zeroizing()))
            .collect();
        let browser_session = req.browser_session.map(SecretString::into_zeroizing);
        let active = providers::plugin_package::native::open_customization(
            &plugin_id,
            &digest,
            &req.provider,
        )?;
        let mut profile = active.profile;
        let (keys, bound_spec) = bind_plugin_credentials(
            active.spec,
            &req.provider,
            key,
            extra_secrets,
            browser_session,
        )?;
        merge_non_sensitive_config(&mut profile.config, req.provider_config);
        let provider =
            providers::capabilities::customization_for_with_plugin(&profile, Some(bound_spec), keys)
                .map_err(|e| e.to_string())?;
        return crate::async_rt::block_on(async {
            if cancel.is_cancelled() {
                return Err("已取消热词同步".into());
            }
            match req.op {
                CustomizationOp::Push { hotwords, .. } => {
                    let prefs = customization::normalize(&CustomizationPrefs {
                        hotwords: hotwords
                            .into_iter()
                            .map(|(text, weight)| HotwordEntry { text, weight })
                            .collect(),
                        context_template: String::new(),
                    });
                    if prefs.hotwords.is_empty() {
                        race_customization_cancel(&cancel, provider.clear_hotwords()).await?;
                        Ok(CustomizationResult {
                            ok: true,
                            vocabulary_ids: Default::default(),
                            hotwords: None,
                            message: "热词已清空，云端词表同步清除".into(),
                        })
                    } else {
                        let count = prefs.hotwords.len();
                        race_customization_cancel(&cancel, provider.set_hotwords(&prefs.hotwords))
                            .await?;
                        Ok(CustomizationResult {
                            ok: true,
                            vocabulary_ids: Default::default(),
                            hotwords: None,
                            message: format!("已同步 {count} 条热词"),
                        })
                    }
                }
                CustomizationOp::Pull => {
                    let entries =
                        race_customization_cancel(&cancel, provider.get_hotwords()).await?;
                    let normalized = customization::normalize(&CustomizationPrefs {
                        hotwords: entries,
                        context_template: String::new(),
                    });
                    let words = normalized
                        .hotwords
                        .into_iter()
                        .map(|h| (h.text, h.weight))
                        .collect();
                    Ok(CustomizationResult {
                        ok: true,
                        vocabulary_ids: Default::default(),
                        hotwords: Some(words),
                        message: "获取热词完成".into(),
                    })
                }
                CustomizationOp::Clear { .. } => {
                    race_customization_cancel(&cancel, provider.clear_hotwords()).await?;
                    Ok(CustomizationResult {
                        ok: true,
                        vocabulary_ids: Default::default(),
                        hotwords: None,
                        message: "云端词表已清除".into(),
                    })
                }
            }
        });
    }

    if !is_bailian_customization_target(&req.provider, &req.provider_config) {
        return Err("暂不支持该供应商的云端词表同步".into());
    }
    if key.trim().is_empty() {
        return Err("请先配置阿里云百炼 API Key".into());
    }
    let workspace_id = sanitize_bailian_workspace_id(
        req.provider_config
            .get("workspaceId")
            .and_then(Value::as_str),
    )?;
    let custom_url = resolve_bailian_custom_url(&req.provider_config)?;
    let api = BailianVocabApi {
        key: &key,
        workspace_id,
        custom_url,
        cancel: cancel.clone(),
    };
    crate::async_rt::block_on(execute_bailian_customization(
        &api,
        targets,
        is_beta,
        req.op,
        &cancel,
    ))
}

// ---------- 插件云端 OCR ----------

#[derive(Clone, Debug)]
pub struct OcrRequest {
    pub plugin_id: String,
    pub digest: String,
    pub provider: String,
    pub model: String,
    pub key: SecretString,
    pub extra_secrets: BTreeMap<String, SecretString>,
    pub browser_session: Option<SecretString>,
    pub provider_config: serde_json::Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OcrBlock {
    pub text: String,
    pub confidence: f32,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

pub fn recognize_plugin_ocr(
    req: OcrRequest,
    image_png: Vec<u8>,
    cancel: CancelFlag,
) -> Result<Vec<OcrBlock>, String> {
    const MAX_OCR_IMAGE_BYTES: usize = 8 * 1024 * 1024;
    if image_png.is_empty() || image_png.len() > MAX_OCR_IMAGE_BYTES {
        return Err("OCR 截图数据大小无效".into());
    }
    let cancelled = cancel.inner();
    if cancelled.load(Ordering::Acquire) {
        return Err("已取消 OCR 识别".into());
    }
    sync_connectors_home();
    let key = req.key.into_zeroizing();
    let extra_secrets: BTreeMap<String, Zeroizing<String>> = req
        .extra_secrets
        .into_iter()
        .map(|(k, v)| (k, v.into_zeroizing()))
        .collect();
    let browser_session = req.browser_session.map(SecretString::into_zeroizing);

    let plugin = providers::plugin_package::native::open(
        &req.plugin_id,
        &req.digest,
        &req.provider,
        &req.model,
    )?;
    if plugin.model.category != "ocr" {
        return Err("插件模型用途不是屏幕文字识别".into());
    }
    plugin.spec.capability_id(&req.model, "ocr", false)?;
    let mut profile = plugin.profile;
    let (_keys, bound_spec) = bind_plugin_credentials(
        plugin.spec,
        &req.provider,
        key,
        extra_secrets,
        browser_session,
    )?;
    merge_non_sensitive_config(&mut profile.config, req.provider_config);
    if let Some(m) = profile.config.as_object_mut() {
        m.insert("model".into(), Value::String(req.model));
    }
    let ocr_provider = providers::capabilities::OcrProvider::Plugin {
        spec: bound_spec,
        profile,
    };
    let blocks = crate::async_rt::block_on(async {
        tokio::select! {
            _ = cancelled.cancelled() => Err("已取消 OCR 识别".to_owned()),
            res = tokio::time::timeout(
                Duration::from_secs(15),
                ocr_provider.recognize(&image_png, "activeAppContext"),
            ) => res.map_err(|_| "OCR 插件识别超时".to_owned())?,
        }
    })?;
    Ok(blocks
        .into_iter()
        .map(|b| OcrBlock {
            text: b.text,
            confidence: b.confidence,
            left: b.bounds.left,
            top: b.bounds.top,
            right: b.bounds.right,
            bottom: b.bounds.bottom,
        })
        .collect())
}

// ---------- ACP 本地 Agent（进程内持久化 AcpRuntime） ----------

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcpProfile {
    pub id: String,
    pub kind: String,
    pub display_name: String,
    #[serde(default)]
    pub keep_loaded: bool,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub acp_snapshot: Option<serde_json::Value>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpPresetInfo {
    pub id: String,
    pub name: String,
    pub detected: bool,
    pub runtime_label: String,
    pub missing_hint: String,
    pub needs_node: bool,
    pub compliance_warning: bool,
    pub compliance_note: String,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcpProbeInfo {
    pub ready: bool,
    pub auth_required: bool,
    pub agent_name: String,
    pub agent_title: String,
    pub agent_version: String,
    pub detected_runtime: String,
    pub supports_image: bool,
    pub auth_hint: String,
    pub last_error: String,
    pub models: Vec<AcpModelInfo>,
}

#[derive(Clone, Default, Debug)]
pub struct AcpPromptRequest {
    pub request_id: String,
    pub profile: AcpProfile,
    pub system_prompt: String,
    pub user_prompt: String,
    pub images: Vec<String>,
    pub history_prefix: String,
    pub model: String,
    pub reasoning_effort: String,
    pub permission_mode: String,
    pub allow_web: bool,
    pub workspace_dir: Option<String>,
    pub resume_session_id: Option<String>,
    pub resume_cwd: Option<String>,
    pub resume_permission_mode: Option<String>,
    pub resume_allow_web: Option<bool>,
    pub reuse_session_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcpEvent {
    Delta {
        text: String,
        reasoning: String,
    },
    ToolStep {
        id: String,
        title: String,
        status: String,
    },
    PermissionRequest {
        request_id: String,
        title: String,
        detail: String,
    },
}

fn acp_profile_to_provider(wire: AcpProfile) -> Result<ProviderProfile, String> {
    let preset = providers::acp::presets::acp_preset_from_kind(&wire.kind)
        .ok_or_else(|| format!("无效的 ACP 供应商类型：{}", wire.kind))?;
    let id = if wire.id.trim().is_empty() {
        format!("acp-{}", preset.as_str())
    } else {
        wire.id.trim().to_owned()
    };
    let display_name = if wire.display_name.trim().is_empty() {
        preset.default_display_name().to_owned()
    } else {
        wire.display_name.trim().to_owned()
    };
    let mut cfg = serde_json::Map::new();
    let command = wire.command.trim();
    if !command.is_empty() {
        cfg.insert("command".into(), json!(command));
    }
    if !wire.args.is_empty() {
        cfg.insert("args".into(), json!(wire.args));
    }
    if let Some(snap) = wire.acp_snapshot.filter(|v| !v.is_null()) {
        cfg.insert("acpSnapshot".into(), snap);
    }
    Ok(ProviderProfile {
        id,
        kind: preset.kind().into(),
        display_name,
        auth_kind: "external".into(),
        capabilities: vec!["llm".into()],
        enabled: true,
        keep_loaded: wire.keep_loaded,
        config: Value::Object(cfg),
        config_fields: Vec::new(),
        actions: Vec::new(),
    })
}

pub fn acp_detect_presets() -> Vec<AcpPresetInfo> {
    providers::acp::detect_acp_presets()
        .into_iter()
        .map(|p| AcpPresetInfo {
            id: p.id,
            name: p.name,
            detected: p.detected,
            runtime_label: p.runtime_label,
            missing_hint: p.missing_hint,
            needs_node: p.needs_node,
            compliance_warning: p.compliance_warning,
            compliance_note: p.compliance_note,
        })
        .collect()
}

pub fn acp_probe(profile: AcpProfile) -> Result<AcpProbeInfo, String> {
    let provider = acp_profile_to_provider(profile)?;
    let runtime = providers::acp::AcpRuntime::default();
    let result = crate::async_rt::block_on(async {
        match tokio::time::timeout(Duration::from_secs(55), runtime.probe_profile(&provider)).await
        {
            Ok(res) => res,
            Err(_) => Err("ACP Agent 连接探测超时".into()),
        }
    });
    runtime.invalidate_provider_blocking(&provider.id);
    let probe = result?;
    let models = probe
        .models
        .into_iter()
        .map(|m| {
            let meta = probe.snapshot.model_reasoning.get(&m.id);
            AcpModelInfo {
                label: m.label.unwrap_or_else(|| m.id.clone()),
                default_reasoning: meta
                    .and_then(|x| x.default_value.clone())
                    .unwrap_or_default(),
                reasoning_options: meta
                    .map(|x| {
                        x.options
                            .iter()
                            .map(|o| AcpModelOption {
                                value: o.value.clone(),
                                label: o.label.clone(),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                id: m.id,
            }
        })
        .collect();
    Ok(AcpProbeInfo {
        ready: probe.snapshot.ready,
        auth_required: probe.snapshot.auth_required,
        agent_name: probe.snapshot.agent_name,
        agent_title: probe.snapshot.agent_title,
        agent_version: probe.snapshot.agent_version,
        detected_runtime: probe.snapshot.detected_runtime,
        supports_image: probe.snapshot.supports_image,
        auth_hint: probe.snapshot.auth_hint,
        last_error: probe.snapshot.last_error,
        models,
    })
}

pub fn acp_launch_login(profile: AcpProfile) -> Result<String, String> {
    let provider = acp_profile_to_provider(profile)?;
    providers::acp::launch_acp_login(&provider)
}

/// 进程内持久化 ACP 宿主（直接持有 `AcpRuntime` 与审批/取消注册表，零 `sayit-sdk` 常驻包装进程）。
pub struct AcpHost {
    runtime: Arc<providers::acp::AcpRuntime>,
    pending: Arc<Mutex<HashMap<String, (String, oneshot::Sender<bool>)>>>,
    active_cancels: Arc<Mutex<HashMap<String, CancellationToken>>>,
    reclaim_stop: CancellationToken,
}

impl Default for AcpHost {
    fn default() -> Self {
        Self::new()
    }
}

impl AcpHost {
    pub fn new() -> Self {
        let runtime = Arc::new(providers::acp::AcpRuntime::default());
        let reclaim_stop = CancellationToken::new();
        let rt_reclaim = Arc::clone(&runtime);
        let stop_signal = reclaim_stop.clone();
        crate::async_rt::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(30));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = stop_signal.cancelled() => break,
                    _ = tick.tick() => rt_reclaim.reclaim_idle(),
                }
            }
        });
        Self {
            runtime,
            pending: Arc::new(Mutex::new(HashMap::new())),
            active_cancels: Arc::new(Mutex::new(HashMap::new())),
            reclaim_stop,
        }
    }

    pub fn prompt(
        &self,
        req: AcpPromptRequest,
        cancel: CancellationToken,
        on_event: impl FnMut(AcpEvent) + Send,
    ) -> Result<LlmDoneInfo, String> {
        use providers::acp::{
            AcpImageInput, AcpPermissionMode, AcpPromptInput, AcpResumeSession, AcpStreamEvent,
        };

        let profile = acp_profile_to_provider(req.profile)?;
        if req.model.trim().is_empty() {
            return Err("请先选择 ACP Agent 模型".into());
        }
        let req_id = if req.request_id.trim().is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            req.request_id.trim().to_owned()
        };
        let turn_cancel = cancel.child_token();
        if let Ok(mut map) = self.active_cancels.lock() {
            map.insert(req_id.clone(), turn_cancel.clone());
        }

        let permission_mode = AcpPermissionMode::from_str_lossy(&req.permission_mode);
        let images: Vec<AcpImageInput> = req
            .images
            .iter()
            .filter_map(|url| AcpImageInput::from_data_url(url))
            .collect();
        let workspace_dir = req
            .workspace_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let resume_session = match (
            req.resume_session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            req.resume_cwd
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            req.resume_permission_mode.as_deref(),
            req.resume_allow_web,
        ) {
            (Some(sid), Some(cwd), Some(saved_mode), Some(saved_web)) => Some(AcpResumeSession {
                session_id: sid.to_owned(),
                cwd: cwd.to_owned(),
                permission_mode: AcpPermissionMode::from_str_lossy(saved_mode),
                allow_web: saved_web,
            }),
            _ => None,
        };
        let reuse_session_key = req
            .reuse_session_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let input = AcpPromptInput {
            system_prompt: req.system_prompt,
            user_prompt: req.user_prompt,
            images,
            history_prefix: req.history_prefix,
            model: req.model.trim().to_owned(),
            reasoning_effort: req.reasoning_effort.trim().to_owned(),
            permission_mode,
            allow_web: req.allow_web,
            workspace_dir,
            reuse_session_key,
            resume_session,
        };

        let on_event_shared = Mutex::new(on_event);
        let pending_cb = Arc::clone(&self.pending);
        let owner_req_id = req_id.clone();

        let res = crate::async_rt::block_on(self.runtime.run_prompt(
            &profile,
            input,
            turn_cancel,
            |event| {
                let mapped = match event {
                    AcpStreamEvent::TextDelta(text) if !text.is_empty() => Some(AcpEvent::Delta {
                        text,
                        reasoning: String::new(),
                    }),
                    AcpStreamEvent::ThoughtDelta(reasoning) if !reasoning.is_empty() => {
                        Some(AcpEvent::Delta {
                            text: String::new(),
                            reasoning,
                        })
                    }
                    AcpStreamEvent::ToolStep(step) => Some(AcpEvent::ToolStep {
                        id: step.id,
                        title: step.title,
                        status: step.status,
                    }),
                    _ => None,
                };
                if let Some(ev) = mapped {
                    if let Ok(mut cb) = on_event_shared.lock() {
                        (*cb)(ev);
                    }
                }
            },
            |prompt| {
                let perm_id = prompt.request_id.clone();
                if let Ok(mut map) = pending_cb.lock() {
                    map.insert(perm_id.clone(), (owner_req_id.clone(), prompt.decision));
                }
                if let Ok(mut cb) = on_event_shared.lock() {
                    (*cb)(AcpEvent::PermissionRequest {
                        request_id: perm_id,
                        title: prompt.title,
                        detail: prompt.detail,
                    });
                }
            },
        ));

        if let Ok(mut map) = self.active_cancels.lock() {
            map.remove(&req_id);
        }
        if let Ok(mut map) = self.pending.lock() {
            map.retain(|_, (owner, _)| owner != &req_id);
        }
        if !profile.keep_loaded {
            self.runtime.reclaim_idle();
        }

        let done = res?;
        Ok(LlmDoneInfo {
            output: done.output,
            reasoning: done.reasoning,
            session_id: (!done.session_id.trim().is_empty()).then_some(done.session_id),
            cwd: (!done.cwd.trim().is_empty()).then_some(done.cwd),
            prompt_tokens: None,
            output_tokens: None,
            reasoning_tokens: None,
            runtime_start_ms: None,
            http_ms: None,
        })
    }

    pub fn respond_permission(&self, request_id: &str, allow: bool) -> bool {
        if let Ok(mut map) = self.pending.lock() {
            if let Some((_, tx)) = map.remove(request_id) {
                return tx.send(allow).is_ok();
            }
        }
        false
    }

    pub fn cancel(&self, request_id: Option<&str>) {
        match request_id.map(str::trim).filter(|s| !s.is_empty()) {
            None => {
                if let Ok(map) = self.active_cancels.lock() {
                    for tok in map.values() {
                        tok.cancel();
                    }
                }
                if let Ok(mut map) = self.pending.lock() {
                    map.clear();
                }
            }
            Some(rid) => {
                if let Ok(map) = self.active_cancels.lock() {
                    if let Some(tok) = map.get(rid) {
                        tok.cancel();
                    }
                }
                if let Ok(mut map) = self.pending.lock() {
                    map.retain(|_, (owner, _)| owner != rid);
                }
            }
        }
    }

    pub fn close_session(&self, key: &str) {
        self.runtime.close_session_by_key(key);
    }

    pub fn set_keep_loaded(&self, id: &str, keep_loaded: bool) {
        self.runtime.set_provider_keep_loaded(id, keep_loaded);
    }

    pub fn invalidate(&self, id: &str) {
        self.runtime.invalidate_provider(id);
    }

    pub fn invalidate_blocking(&self, id: &str) {
        self.runtime.invalidate_provider_blocking(id);
    }

    pub fn reclaim_idle(&self) {
        self.runtime.reclaim_idle();
    }

    pub fn shutdown(&self) {
        self.reclaim_stop.cancel();
        self.cancel(None);
        self.runtime.shutdown_all();
    }

    pub fn shutdown_blocking(&self) {
        self.reclaim_stop.cancel();
        self.cancel(None);
        self.runtime.shutdown_all_blocking();
    }
}

impl Drop for AcpHost {
    fn drop(&mut self) {
        self.shutdown_blocking();
    }
}

// ---------- 应用更新器（支持正式版全自动更新与测试版隔离策略） ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdatePolicy(UpdateProductPolicy);

impl UpdatePolicy {
    /// 官方正式版更新策略（`com.henjicc.sayit`，`install_supported: true`）。
    pub const fn production() -> Self {
        Self(UpdateProductPolicy::PRODUCTION)
    }

    /// 原生测试版隔离策略（`com.henjicc.sayit.nshbeta`，`install_supported: false`）。
    pub const fn nsh_beta() -> Self {
        Self(UpdateProductPolicy::NSH_BETA)
    }

    /// 按 NSH 测试版工作进程隔离规则解析策略（拒绝以正式版身份运行）。
    pub fn for_nsh_worker(product_id: &str) -> Result<Self, String> {
        UpdateProductPolicy::for_nsh_worker(product_id).map(Self)
    }

    /// 按产品 ID 解析策略（同时支持正式版与测试版）。
    pub fn for_product(product_id: &str) -> Result<Self, String> {
        match product_id.trim() {
            PRODUCT_ID_PRODUCTION => Ok(Self::production()),
            PRODUCT_ID_NSH_BETA => Ok(Self::nsh_beta()),
            other => Err(format!("未知或不受支持的更新产品身份：{other}")),
        }
    }

    pub const fn product_id(&self) -> &'static str {
        self.0.product_id
    }

    pub const fn install_supported(&self) -> bool {
        self.0.install_supported
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableUpdate {
    pub version: String,
    pub tag: String,
    pub pub_date: String,
    pub prerelease: bool,
    pub notes: String,
    pub release_url: String,
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub urls: Vec<String>,
}

impl From<CanonicalAvailableUpdate> for AvailableUpdate {
    fn from(a: CanonicalAvailableUpdate) -> Self {
        Self {
            version: a.version,
            tag: a.tag,
            pub_date: a.pub_date,
            prerelease: a.prerelease,
            notes: a.notes,
            release_url: a.release_url,
            filename: a.filename,
            size_bytes: a.size_bytes,
            sha256: a.sha256,
            urls: a.urls,
        }
    }
}

impl From<&AvailableUpdate> for CanonicalAvailableUpdate {
    fn from(a: &AvailableUpdate) -> Self {
        Self {
            version: a.version.clone(),
            tag: a.tag.clone(),
            pub_date: a.pub_date.clone(),
            prerelease: a.prerelease,
            notes: a.notes.clone(),
            release_url: a.release_url.clone(),
            filename: a.filename.clone(),
            size_bytes: a.size_bytes,
            sha256: a.sha256.clone(),
            urls: a.urls.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    Disabled {
        reason: String,
    },
    UpToDate {
        source: Option<String>,
    },
    Available {
        source: String,
        available: AvailableUpdate,
        ready_path: Option<PathBuf>,
    },
}

fn validate_updates_dir(policy: &UpdatePolicy, updates_dir: &Path) -> Result<(), String> {
    if !updates_dir.is_absolute() {
        return Err("更新缓存目录必须为绝对路径".into());
    }
    if policy.product_id() == PRODUCT_ID_NSH_BETA {
        let touches_prod = updates_dir.components().any(|comp| {
            if let std::path::Component::Normal(seg) = comp {
                let text = seg.to_string_lossy();
                text.eq_ignore_ascii_case("SayItData")
                    || text.eq_ignore_ascii_case(PRODUCT_ID_PRODUCTION)
            } else {
                false
            }
        });
        if touches_prod {
            return Err("原生测试版更新缓存目录不得指向正式版目录".into());
        }
    }
    Ok(())
}

pub fn effective_update_channel(current_version: &str, channel_pref: Option<&str>) -> &'static str {
    updater::effective_channel(current_version, channel_pref)
}

pub fn updater_check(
    policy: &UpdatePolicy,
    current_version: &str,
    channel: Option<&str>,
    updates_dir: &Path,
) -> Result<UpdateCheckOutcome, String> {
    validate_updates_dir(policy, updates_dir)?;
    if !policy.install_supported() {
        return Ok(UpdateCheckOutcome::Disabled {
            reason: NSH_UPDATER_DISABLED_REASON.into(),
        });
    }
    let outcome = crate::async_rt::block_on(updater::check_for_updates_standalone(
        &policy.0,
        current_version,
        channel,
        updates_dir,
    ))?;
    Ok(match outcome {
        StandaloneCheckOutcome::UpToDate { source } => UpdateCheckOutcome::UpToDate { source },
        StandaloneCheckOutcome::Available {
            source,
            available,
            ready_path,
        } => UpdateCheckOutcome::Available {
            source,
            available: available.into(),
            ready_path,
        },
    })
}

pub fn updater_download(
    policy: &UpdatePolicy,
    available: &AvailableUpdate,
    updates_dir: &Path,
    cancel: &CancelFlag,
    on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    validate_updates_dir(policy, updates_dir)?;
    if !policy.install_supported() {
        return Err(NSH_UPDATER_DISABLED_REASON.into());
    }
    let canonical = CanonicalAvailableUpdate::from(available);
    let flag = cancel.inner();
    crate::async_rt::block_on(updater::download_update_standalone(
        &policy.0,
        &canonical,
        updates_dir,
        &flag,
        on_progress,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bailian_workspace_id_rejects_control_chars_and_trims_valid_value() {
        assert_eq!(sanitize_bailian_workspace_id(None).unwrap(), None);
        assert_eq!(sanitize_bailian_workspace_id(Some("   ")).unwrap(), None);
        assert_eq!(
            sanitize_bailian_workspace_id(Some("  ws-prod-01  ")).unwrap(),
            Some("ws-prod-01".to_owned())
        );
        for bad in [
            "ws-bad\r\nX-Injected: 1",
            "ws-bad\n",
            "ws-bad\r",
            "ws-bad\t1",
            "ws-bad\x00",
            "ws-bad\x7f",
        ] {
            assert!(
                sanitize_bailian_workspace_id(Some(bad)).is_err(),
                "expected control-char workspaceId to be rejected: {bad:?}"
            );
        }

        let mut cfg = serde_json::Map::new();
        cfg.insert("workspaceId".into(), json!("ws-bad\r\nX-Injected: 1"));
        let err = sync_customization(
            CustomizationRequest {
                product_id: PRODUCT_ID_NSH_BETA.into(),
                provider: "bailian".into(),
                key: SecretString::from("sk-example"),
                extension: None,
                extra_secrets: Default::default(),
                browser_session: None,
                provider_config: cfg,
                op: CustomizationOp::Pull,
            },
            CancelFlag::new(false),
        )
        .unwrap_err();
        assert!(err.contains("控制字符"), "unexpected error: {err}");

        let cancel_err = sync_customization(
            CustomizationRequest {
                product_id: PRODUCT_ID_NSH_BETA.into(),
                provider: "bailian".into(),
                key: SecretString::from("sk-example"),
                extension: None,
                extra_secrets: Default::default(),
                browser_session: None,
                provider_config: Default::default(),
                op: CustomizationOp::Pull,
            },
            CancelFlag::new(true),
        )
        .unwrap_err();
        assert!(cancel_err.contains("已取消"), "unexpected error: {cancel_err}");
    }

    #[test]
    fn realtime_session_start_with_cancel_aborts_immediately_when_pre_cancelled() {
        let cancel = CancelFlag::new(true);
        let req = SpeechRequest {
            product_id: PRODUCT_ID_PRODUCTION.into(),
            interpret: None,
            extension: None,
            translation: None,
            model: "fun-asr-realtime".into(),
            provider: "bailian".into(),
            key: SecretString::default(),
            extra_secrets: BTreeMap::new(),
            browser_session: None,
            provider_config: serde_json::Map::new(),
            audio: None,
            weighted_terms: Vec::new(),
            context: String::new(),
            bailian: BailianOptions::default(),
            bailian_vocab_ids: BTreeMap::new(),
            language_hints: None,
            diarization_enabled: false,
            speaker_count: None,
        };
        let err = match RealtimeSession::start_with_cancel(req, cancel, |_| {}) {
            Ok(_) => panic!("预取消的实时会话不应继续启动"),
            Err(err) => err,
        };
        assert!(err.contains("已取消"), "实际错误：{err}");
    }

    #[test]
    fn realtime_session_finish_succeeds_and_drains_when_audio_queue_is_full() {
        crate::async_rt::block_on(async {
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
            let finish_requested = Arc::new(AtomicBool::new(false));
            let finish_notify = Arc::new(tokio::sync::Notify::new());
            let cancel_flag = CancelFlag::new(false);
            let session = RealtimeSession {
                tx,
                finish_requested: Arc::clone(&finish_requested),
                finish_notify: Arc::clone(&finish_notify),
                cancel_flag: cancel_flag.clone(),
                finished: AtomicBool::new(false),
            };

            for i in 0..64u8 {
                session
                    .send_audio(vec![i, 0])
                    .expect("填满 64 槽音频队列应成功");
            }
            assert!(
                session.send_audio(vec![99, 0]).is_err(),
                "第 65 帧在队列满载时应返回背压错误"
            );

            // 即使在 Tokio 线程且 64 槽音频队列全满时，finish() 也绝不能丢信号。
            session
                .finish()
                .expect("满载音频队列上的 finish() 必须成功投递");
            tokio::time::timeout(Duration::from_secs(1), finish_notify.notified())
                .await
                .expect("finish_notify 必须立即唤醒工作循环");

            let mut drained = Vec::new();
            let action = drain_pending_audio_for_finish(
                &mut rx,
                &finish_requested,
                &cancel_flag.inner(),
                |frame| {
                    drained.push(frame[0]);
                    Ok::<(), String>(())
                },
            )
            .unwrap();
            assert_eq!(action, RealtimeLoopAction::FinishNow);
            assert_eq!(drained, (0..64u8).collect::<Vec<_>>());

            drop(rx);
            assert!(
                session.finish().is_err(),
                "工作线程关闭通道后 finish() 应返回通道已关闭错误"
            );
        });
    }

    #[test]
    fn clear_all_plugin_webviews_handles_missing_and_rejects_non_dir() {
        let dir = std::env::temp_dir().join(format!(
            "sayit-webviews-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(clear_all_plugin_webviews(&dir.join("plugin-webviews")).is_ok());
        let file = dir.join("plugin-webviews");
        std::fs::write(&file, b"not-a-dir").unwrap();
        assert!(clear_all_plugin_webviews(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn acp_profile_to_provider_forwards_acp_snapshot_and_sdk_profile_honors_custom_proxy() {
        let snap = json!({
            "ready": true,
            "supportsImage": true,
            "modelConfigId": "model",
            "reasoningConfigId": "thought_level"
        });
        let provider = acp_profile_to_provider(AcpProfile {
            id: "acp-codex-1".into(),
            kind: "acp:codex".into(),
            display_name: "Codex".into(),
            keep_loaded: true,
            command: String::new(),
            args: Vec::new(),
            acp_snapshot: Some(snap.clone()),
        })
        .unwrap();
        assert_eq!(provider.config.get("acpSnapshot"), Some(&snap));

        let proxy_profile = sdk_llm_profile_for(
            "openai",
            Some("https://proxy.example.org/v1/chat/completions"),
        )
        .unwrap();
        assert_eq!(proxy_profile.kind, "llm:custom");
        assert_eq!(
            proxy_profile.config["endpoint"],
            json!("https://proxy.example.org/v1")
        );
    }

    #[test]
    fn apply_bailian_vocab_ids_preserves_interpret_plugin_config_and_filters_by_product() {
        let mut cfg = json!({
            "workspaceId": "ws-demo",
            "vocabularyWorkspace": "ws-stale",
            "vocabularyIds": { "stale": "vocab-old" },
            "customOpt": true
        });
        let mut ids = BTreeMap::new();
        ids.insert(
            "fun-asr-realtime-2026-02-28".into(),
            "vocab-deskhwrl-123".into(),
        );
        ids.insert("fun-asr".into(), "vocab-nshbhwfa-999".into());

        apply_bailian_vocab_ids(&mut cfg, PRODUCT_ID_PRODUCTION, &ids).unwrap();
        assert_eq!(cfg["workspaceId"], json!("ws-demo"));
        assert_eq!(cfg["customOpt"], json!(true));
        assert!(cfg.get("vocabularyWorkspace").is_none());
        assert_eq!(
            cfg["vocabularyIds"],
            json!({ "fun-asr-realtime-2026-02-28": "vocab-deskhwrl-123" })
        );

        apply_bailian_vocab_ids(&mut cfg, PRODUCT_ID_NSH_BETA, &ids).unwrap();
        assert_eq!(
            cfg["vocabularyIds"],
            json!({ "fun-asr": "vocab-nshbhwfa-999" })
        );
    }
}
