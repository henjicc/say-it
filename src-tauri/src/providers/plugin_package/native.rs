//! NSH 连接器与桌面版共用签名、清单和解包校验，所有写入都在测试版目录中。
use super::*;
use crate::application::official_models;
use crate::nsh_wire::{Connector, Inspection, PackageResult, Packages};
use crate::providers::{model_download, plugin};
use std::fs;

pub fn run(op: Packages) -> Result<PackageResult, String> {
    run_with_progress(op, None)
}

pub fn run_with_progress(
    op: Packages,
    on_progress: Option<&mut dyn FnMut(u8, String)>,
) -> Result<PackageResult, String> {
    if matches!(op, Packages::Catalog) {
        let catalog = crate::async_rt::block_on(async {
            official_models::fetch_plugin_catalog(&model_download::https_client()?).await
        })?;
        return Ok(PackageResult::Catalog(
            catalog
                .into_iter()
                .map(|p| Connector {
                    id: p.id,
                    name: p.name,
                    version: p.version,
                    description: p.description,
                    capabilities: p.capabilities,
                    hosts: p.allowed_hosts,
                    notes: p.notes.unwrap_or_default(),
                    bytes: p.size_bytes,
                    ..Default::default()
                })
                .collect(),
        ));
    }
    if let Packages::OfficialModelManifest { id, version } = op {
        let (pack, bytes) =
            crate::async_rt::block_on(official_models::download_official_model_pack(&id))?;
        if pack.version != version {
            return Err("官方模型目录已更新，请重新扫描".into());
        }
        let root = home()?;
        let staging = root.join("plugin-staging");
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let stage = staging.join(Uuid::new_v4().to_string());
        fs::create_dir(&stage).map_err(|e| e.to_string())?;
        let res = (|| {
            let archive = stage.join("official-model.sayit");
            let dir = stage.join("payload");
            fs::write(&archive, &bytes).map_err(|e| e.to_string())?;
            let extracted = extract_archive_capped_core(
                &archive,
                &dir,
                MAX_PREVIEW_UNCOMPRESSED_BYTES,
                true,
                None,
            )?;
            if extracted.skipped_large_files {
                return Err("模型清单包体积超限".into());
            }
            let declaration = read_package_declaration(&dir)?;
            let manifest = validate_plugin_dir(&dir)?;
            validate_declared_package_kind(&declaration, &manifest)?;
            if manifest.runtime.kind != "model-pack" {
                return Err("官方模型清单类型不匹配".into());
            }
            let trust = verify_installation(&dir, &manifest, &official_signing_keys())?;
            if !is_official_signed(&manifest, &trust)
                || manifest.id != id
                || manifest.version != version
            {
                return Err("模型清单的官方签名、标识或版本与目录不符".into());
            }
            let model_pack = manifest.model_pack.as_ref().ok_or("模型包缺少文件清单")?;
            if model_pack
                .files
                .iter()
                .any(|f| extracted.file_entries.contains(&f.path))
            {
                return Err("官方模型清单包不应内嵌权重文件".into());
            }
            let raw = fs::read_to_string(dir.join("manifest.json")).map_err(|e| e.to_string())?;
            Ok(PackageResult::OfficialModelManifestJson(raw))
        })();
        let _ = fs::remove_dir_all(&stage);
        return res;
    }
    let root = home()?;
    run_in_root(&root, op, on_progress)
}

fn run_in_root(
    root: &Path,
    op: Packages,
    on_progress: Option<&mut dyn FnMut(u8, String)>,
) -> Result<PackageResult, String> {
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    match op {
        Packages::Install {
            file,
            digest,
            trust,
            expected_id,
        } => {
            let staged = stage_install_from_path(
                root,
                &file,
                &trust,
                &digest,
                expected_id.as_deref(),
                on_progress,
            )?;
            return drain_lock_and_commit_install(root, staged);
        }
        Packages::Official { id, version } => {
            let staged = stage_official_install(root, &id, &version, on_progress)?;
            return drain_lock_and_commit_install(root, staged);
        }
        _ => {}
    }
    let shared = matches!(op, Packages::Scan)
        || matches!(&op, Packages::RunAction { action, .. } if action != "clearSession");
    let drained = if !shared {
        drain_plugin_before_mutation(&op)?
    } else {
        false
    };
    let lock = lock_file(root)?;
    if shared {
        fs2::FileExt::try_lock_shared(&lock)
            .map_err(|_| "插件正在使用或更新，请稍后重试".to_string())?;
    } else {
        acquire_exclusive_lock(&lock, drained)?;
    }
    execute(root, op, on_progress)
}

fn drain_target_plugin_id(op: &Packages) -> Option<String> {
    match op {
        Packages::Enable {
            id, enabled: false, ..
        }
        | Packages::Remove { id, .. } => Some(id.clone()),
        Packages::RunAction { id, action, .. } if action == "clearSession" => Some(id.clone()),
        _ => None,
    }
}

fn drain_plugin_by_id(plugin_id: &str) -> Result<bool, String> {
    if plugin::validate_id("插件", plugin_id).is_err() {
        return Ok(false);
    }
    let cancelled = crate::providers::plugin_runtime::drain_plugin_namespace(
        plugin_id,
        std::time::Duration::from_secs(5),
    )?;
    Ok(cancelled > 0)
}

/// 停用/卸载/清理会话前按 plugin_id 取消并排空在途 QuickJS 运行时，避免文件锁直接报忙。
fn drain_plugin_before_mutation(op: &Packages) -> Result<bool, String> {
    let plugin_id = match drain_target_plugin_id(op) {
        Some(id) => id,
        None => return Ok(false),
    };
    drain_plugin_by_id(&plugin_id)
}

fn drain_lock_and_commit_install(
    root: &Path,
    staged: StagedInstall,
) -> Result<PackageResult, String> {
    let drained = if matches!(staged.kind, StagedKind::Javascript { .. }) {
        drain_plugin_by_id(&staged.manifest.id)?
    } else {
        false
    };
    let lock = lock_file(root)?;
    acquire_exclusive_lock(&lock, drained)?;
    commit_staged_install(root, staged)
}

fn acquire_exclusive_lock(lock: &fs::File, drained: bool) -> Result<(), String> {
    if fs2::FileExt::try_lock_exclusive(lock).is_ok() {
        return Ok(());
    }
    // 刚排空在途运行时时，持有共享锁的宿主工作线程可能正退出并释放 Active，短暂等待其回收。
    let wait_ms: u64 = if drained { 1500 } else { 150 };
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
    while std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(25));
        if fs2::FileExt::try_lock_exclusive(lock).is_ok() {
            return Ok(());
        }
    }
    Err("插件正在使用或更新，请稍后重试".into())
}

#[cfg(windows)]
fn is_link_or_junction(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_link_or_junction(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

#[cfg(target_os = "macos")]
fn is_macos_system_root_symlink(path: &Path) -> bool {
    let expected = if path == Path::new("/var") {
        "private/var"
    } else if path == Path::new("/tmp") {
        "private/tmp"
    } else {
        return false;
    };
    fs::read_link(path)
        .ok()
        .is_some_and(|target| target == Path::new(expected) || target == Path::new(&format!("/{expected}")))
}

fn reject_symlink_in_path(path: &Path) -> Result<(), String> {
    let mut probe = PathBuf::new();
    for comp in path.components() {
        probe.push(comp);
        if matches!(
            comp,
            std::path::Component::Prefix(_) | std::path::Component::RootDir
        ) {
            continue;
        }
        match fs::symlink_metadata(&probe) {
            Ok(meta) => {
                if is_link_or_junction(&meta) {
                    #[cfg(target_os = "macos")]
                    if is_macos_system_root_symlink(&probe) {
                        continue;
                    }
                    return Err(format!("拒绝访问符号链接或重解析点目录：{}", probe.display()));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err) => return Err(format!("读取目录信息失败（{}）：{err}", probe.display())),
        }
    }
    Ok(())
}

fn validate_custom_beta_root(candidate: &Path) -> Option<PathBuf> {
    if !candidate.is_absolute() {
        return None;
    }
    // 拒绝路径自身或任一祖先为符号链接 / 目录联接点，防止绕过目录隔离。
    let mut probe = PathBuf::new();
    for comp in candidate.components() {
        probe.push(comp);
        if let Ok(meta) = fs::symlink_metadata(&probe) {
            if is_link_or_junction(&meta) {
                return None;
            }
        }
    }
    let meta = fs::symlink_metadata(candidate).ok()?;
    if is_link_or_junction(&meta) || !meta.is_dir() {
        return None;
    }
    let canon = fs::canonicalize(candidate).ok()?;
    let touches_formal = canon.components().any(|c| {
        matches!(c, std::path::Component::Normal(s) if {
            let t = s.to_string_lossy();
            t.eq_ignore_ascii_case("SayItData")
                || t.eq_ignore_ascii_case("com.henjicc.sayit")
        })
    });
    if touches_formal || canon.join("say-it-state.json").exists() {
        return None;
    }
    // 严格校验原生测试版归属标记文件内容与类型，防止伪造空文件绕过隔离。
    let marker_path = canon.join(".sayit-nsh-beta-root.json");
    let marker_meta = fs::symlink_metadata(&marker_path).ok()?;
    if is_link_or_junction(&marker_meta) || !marker_meta.is_file() || marker_meta.len() > 4096 {
        return None;
    }
    let marker_text = fs::read_to_string(&marker_path).ok()?;
    let marker: serde_json::Value = serde_json::from_str(&marker_text).ok()?;
    let valid_product = marker.get("productId").and_then(serde_json::Value::as_str)
        == Some("com.henjicc.sayit.nshbeta");
    let valid_schema = marker.get("schemaVersion").and_then(serde_json::Value::as_u64) == Some(1);
    if !valid_product || !valid_schema {
        return None;
    }
    Some(canon)
}

static CUSTOM_HOME: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

fn is_beta_isolated_root(root: &Path) -> bool {
    root.join(".sayit-nsh-beta-root.json").is_file()
        || root.components().any(|comp| {
            matches!(comp, std::path::Component::Normal(seg) if {
                let text = seg.to_string_lossy();
                text.eq_ignore_ascii_case("com.henjicc.sayit.nshbeta")
                    || text.eq_ignore_ascii_case("SayItBetaData")
            })
        })
}

fn dir_has_installed_plugins(plugins_dir: &Path) -> bool {
    if plugins_dir.join("registry.json").is_file() {
        return true;
    }
    let Ok(entries) = fs::read_dir(plugins_dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let Ok(ft) = entry.file_type() else {
            return false;
        };
        if ft.is_symlink() || !ft.is_dir() {
            return false;
        }
        entry
            .file_name()
            .to_str()
            .is_some_and(|n| !n.starts_with('.'))
            && entry.path().join("manifest.json").is_file()
    })
}

/// 正式版统一采用 `<data_root>` 单根布局（`<data_root>/plugins`、`trusted-plugin-keys.json`、`plugin-webviews`）：
/// 当宿主传入 `<data_root>/connectors` 且 `<data_root>` 非测试版隔离目录、`connectors/plugins` 尚无已装插件时，
/// 始终直接解析到 `<data_root>`，确保全新安装与正式版升级布局一致且卸载全部插件后不会发生目录翻转。
fn resolve_home_layout(candidate: &Path) -> PathBuf {
    let is_connectors_dir = candidate
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("connectors"));
    if is_connectors_dir {
        if let Some(data_root) = candidate.parent() {
            if !is_beta_isolated_root(data_root)
                && !dir_has_installed_plugins(&candidate.join("plugins"))
            {
                return data_root.to_path_buf();
            }
        }
    }
    candidate.to_path_buf()
}

/// 允许独立 SDK 宿主显式注入隔离的连接器根目录（如 `<nsh_data_root>/connectors`），
/// 传 `None` 恢复按 NSH 测试版默认路径解析。
pub fn set_custom_home(path: Option<PathBuf>) {
    if let Ok(mut guard) = CUSTOM_HOME.write() {
        *guard = path;
    }
}

pub fn home() -> Result<PathBuf, String> {
    if let Ok(guard) = CUSTOM_HOME.read() {
        if let Some(custom) = guard.as_ref() {
            return Ok(resolve_home_layout(custom));
        }
    }
    // 与 NSH 桌面端的 support_dir 及迁移后的自定义数据根目录保持一致，绝不触碰正式版目录。
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base =
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support"));
    let default_root = base
        .filter(|path| path.is_absolute())
        .ok_or("无法定位测试版插件目录")?
        .join("com.henjicc.sayit.nshbeta");
    let custom_root = fs::read_to_string(default_root.join("data-root.json"))
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.get("root").and_then(serde_json::Value::as_str).map(PathBuf::from))
        .and_then(|p| validate_custom_beta_root(&p));
    let root = custom_root.unwrap_or(default_root);
    Ok(root.join("connectors"))
}
fn lock_file(root: &Path) -> Result<fs::File, String> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("packages.lock"))
        .map_err(|e| e.to_string())
}

use crate::nsh_wire::{Extension, ExtensionField, ExtensionLlmModel, ExtensionModel};
use crate::providers::credential_store::{CredentialKey, CredentialStore, CredentialStoreHandle};
use std::sync::Arc;
use zeroize::Zeroizing;

struct PluginScopedCredentials {
    values: Vec<(CredentialKey, Zeroizing<String>)>,
    allowed_empty: Vec<CredentialKey>,
}

impl CredentialStore for PluginScopedCredentials {
    fn get(&self, key: &CredentialKey) -> Result<Option<String>, String> {
        if let Some((_, secret)) = self.values.iter().find(|(k, _)| k == key) {
            return Ok(Some(secret.to_string()));
        }
        if self.allowed_empty.iter().any(|k| k == key) {
            return Ok(None);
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

fn connector_spec(
    registry: &plugin::PluginRegistry,
    id: &str,
) -> Result<Option<(String, plugin::PluginRuntimeSpec)>, String> {
    let Some((provider, Some(spec))) = registry.runtime_for_provider_id_by_plugin(id)? else {
        return Ok(None);
    };
    if spec.credential_provider_id.is_some() {
        // 官方签名插件允许共享内置供应商的任意声明密钥字段（如 apiKey、arkApiKey 等）。
        if !spec.official_signed {
            return Ok(None);
        }
    }
    Ok(Some((provider, spec)))
}

fn extension(registry: &plugin::PluginRegistry, id: &str) -> Result<Option<Extension>, String> {
    let Some((provider, spec)) = connector_spec(registry, id)? else {
        return Ok(None);
    };
    if spec.trust == "signed-untrusted" {
        return Ok(None);
    }
    let mut settings = crate::providers::ProviderSettings::default();
    registry.merge_provider_profiles(&mut settings);
    let profile = settings
        .profiles
        .iter()
        .find(|p| p.id == provider && p.kind == format!("plugin:{id}"));
    let display_name = profile
        .map(|p| p.display_name.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| provider.clone());
    let has_llm_cap = profile.is_some_and(|p| p.capabilities.iter().any(|c| c == "llm"));
    let config_fields = profile
        .map(|p| {
            crate::providers::config_fields_for(p)
                .into_iter()
                .map(|f| ExtensionField {
                    key: f.key,
                    label: f.label,
                    field_type: f.field_type,
                    secret: f.secret,
                })
                .collect()
        })
        .unwrap_or_default();
    let actions = profile
        .map(crate::providers::actions_for)
        .unwrap_or_default();
    let supports_customization = profile
        .is_some_and(|p| p.capabilities.iter().any(|c| c == "customization"))
        || actions.iter().any(|a| a == "manageHotwords");
    let browser_session = spec.browser_session.is_some();
    let browser_auto_sync = spec
        .browser_session
        .as_ref()
        .is_some_and(crate::providers::browser_session_capture::requires_capture);
    let secret_fields = spec.secret_fields.clone();
    let models = registry
        .models()
        .filter(|m| {
            m.provider_id == provider
                && matches!(
                    m.category.as_str(),
                    "realtime" | "file" | "translation" | "liveInterpret" | "ocr"
                )
        })
        .map(|m| ExtensionModel {
            id: m.id.clone(),
            label: m.label.clone(),
            category: m.category.clone(),
            supports_alignment_timestamps: m.supports_alignment_timestamps,
            scenes: m.scenes.clone(),
        })
        .collect();
    let llm_models = if has_llm_cap {
        spec.capabilities
            .iter()
            .filter(|c| c.kind == "llm" && c.provider_ids.as_slice() == [provider.as_str()])
            .map(|c| {
                let label = registry
                    .model(&c.model_id)
                    .filter(|m| m.provider_id == provider && !m.label.trim().is_empty())
                    .map(|m| m.label.clone())
                    .unwrap_or_else(|| c.model_id.clone());
                ExtensionLlmModel {
                    id: c.model_id.clone(),
                    label,
                    reasoning: c.features.iter().any(|f| f == "reasoning"),
                    web_search: c.features.iter().any(|f| f == "web-search"),
                    vision: c.accepted_input_kinds.iter().any(|k| k == "image"),
                    model_discovery: c.model_discovery,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(Some(Extension {
        id: id.to_owned(),
        digest: fingerprint(&spec.root)?,
        provider,
        display_name,
        credential_provider: spec.credential_provider_id,
        secret: secret_fields.first().cloned(),
        secret_fields,
        config_fields,
        actions,
        browser_session,
        browser_auto_sync,
        supports_customization,
        models,
        llm_models,
    }))
}

fn fingerprint(dir: &Path) -> Result<String, String> {
    let mut paths: Vec<_> = package_files(dir)?.into_iter().collect();
    paths.push("manifest.json".into());
    paths.sort();
    let mut digest = Sha256::new();
    for name in paths {
        digest.update((name.len() as u64).to_le_bytes());
        digest.update(name.as_bytes());
        digest.update(sha256_file_direct(&safe_package_path(dir, &name)?)?.as_bytes());
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub struct Active {
    pub profile: crate::providers::ProviderProfile,
    pub spec: plugin::PluginRuntimeSpec,
    pub model: crate::providers::registry::ModelInfo,
    _lock: fs::File,
}

pub struct ActiveLlm {
    pub profile: crate::providers::ProviderProfile,
    pub spec: plugin::PluginRuntimeSpec,
    pub capability: crate::providers::plugin_capability::PluginCapabilityManifest,
    pub declared: Vec<String>,
    _lock: fs::File,
}

pub fn open(id: &str, digest: &str, provider: &str, model: &str) -> Result<Active, String> {
    let root = home()?;
    let lock = lock_file(&root)?;
    fs2::FileExt::try_lock_shared(&lock).map_err(|_| "插件正在更新，请稍后重试")?;
    resolve(&root, lock, id, digest, provider, model)
}

pub struct ActiveCustomization {
    pub profile: crate::providers::ProviderProfile,
    pub spec: plugin::PluginRuntimeSpec,
    _lock: fs::File,
}

pub fn open_customization(
    id: &str,
    digest: &str,
    provider: &str,
) -> Result<ActiveCustomization, String> {
    let root = home()?;
    let lock = lock_file(&root)?;
    fs2::FileExt::try_lock_shared(&lock).map_err(|_| "插件正在更新，请稍后重试")?;
    let (_registry, profile, spec) = resolve_base(&root, id, digest, provider)?;
    let has_cap = profile.capabilities.iter().any(|c| c == "customization")
        || crate::providers::actions_for(&profile)
            .iter()
            .any(|a| a == "manageHotwords");
    if !has_cap {
        return Err("所选插件未声明热词同步能力".into());
    }
    Ok(ActiveCustomization {
        profile,
        spec,
        _lock: lock,
    })
}

pub fn open_llm(
    id: &str,
    digest: &str,
    provider: &str,
    model: &str,
) -> Result<ActiveLlm, String> {
    let root = home()?;
    let lock = lock_file(&root)?;
    fs2::FileExt::try_lock_shared(&lock).map_err(|_| "插件正在更新，请稍后重试")?;
    let (registry, profile, spec) = resolve_base(&root, id, digest, provider)?;
    if !profile.capabilities.iter().any(|c| c == "llm") {
        return Err("所选插件未声明大模型能力".into());
    }
    let capability = registry
        .llm_capability(provider, model)
        .cloned()
        .ok_or("插件未注册该大模型能力")?;
    let declared = registry.llm_model_ids(provider);
    Ok(ActiveLlm {
        profile,
        spec,
        capability,
        declared,
        _lock: lock,
    })
}

fn resolve_base(
    root: &Path,
    id: &str,
    digest: &str,
    provider: &str,
) -> Result<
    (
        plugin::PluginRegistry,
        crate::providers::ProviderProfile,
        plugin::PluginRuntimeSpec,
    ),
    String,
> {
    plugin::validate_id("插件", id)?;
    if root
        .join(format!("disabled-{id}"))
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err("所选插件已停用".into());
    }
    let keys = read_trusted_keys(&root.join(TRUST_FILE))?;
    let registry = plugin::load_registry_from_with_trust(&root.join("plugins"), &keys)?;
    let (actual, spec) =
        connector_spec(&registry, id)?.ok_or("插件不可用，请检查登录方式并重新扫描")?;
    if actual != provider || fingerprint(&spec.root)? != digest {
        return Err("插件已变化，请重新选择模型".into());
    }
    if spec.trust == "signed-untrusted" {
        return Err("插件签名密钥尚未受信任，请先确认发布者".into());
    }
    let mut settings = crate::providers::ProviderSettings::default();
    registry.merge_provider_profiles(&mut settings);
    let profile = settings
        .profiles
        .into_iter()
        .find(|p| p.id == provider && p.kind == format!("plugin:{id}"))
        .ok_or("未找到插件服务")?;
    Ok((registry, profile, spec))
}

fn resolve(
    root: &Path,
    lock: fs::File,
    id: &str,
    digest: &str,
    provider: &str,
    model: &str,
) -> Result<Active, String> {
    let (registry, profile, spec) = resolve_base(root, id, digest, provider)?;
    let model = registry
        .model(model)
        .filter(|m| m.provider_id == provider)
        .cloned()
        .ok_or("插件与模型不匹配")?;
    Ok(Active {
        profile,
        spec,
        model,
        _lock: lock,
    })
}

fn execute(
    root: &Path,
    op: Packages,
    on_progress: Option<&mut dyn FnMut(u8, String)>,
) -> Result<PackageResult, String> {
    let plugins = root.join("plugins");
    let staging = root.join("plugin-staging");
    for dir in [&plugins, &staging] {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    match op {
        Packages::Catalog | Packages::OfficialModelManifest { .. } => {
            unreachable!("目录查询与官方模型清单校验不获取插件写锁")
        }
        Packages::Inspect(file) => {
            validate_sayit_path(&file)?;
            return preview_from_path(root, &file);
        }
        Packages::Install {
            file,
            digest,
            trust,
            expected_id,
        } => {
            let staged = stage_install_from_path(
                root,
                &file,
                &trust,
                &digest,
                expected_id.as_deref(),
                on_progress,
            )?;
            return commit_staged_install(root, staged);
        }
        Packages::Official { id, version } => {
            let staged = stage_official_install(root, &id, &version, on_progress)?;
            return commit_staged_install(root, staged);
        }
        Packages::Enable {
            id,
            version,
            enabled,
        } => {
            plugin::validate_id("插件", &id)?;
            if installed_identity(&plugins.join(&id))? != (id.clone(), version) {
                return Err("插件已变化，请重新扫描".into());
            }
            let flag = root.join(format!("disabled-{id}"));
            if enabled {
                let keys = read_trusted_keys(&root.join(TRUST_FILE))?;
                let registry = plugin::load_registry_from_with_trust(&plugins, &keys)?;
                let snapshot = registry.snapshot_with_provider_settings(None);
                if snapshot
                    .plugins
                    .iter()
                    .any(|p| p.id == id && p.trust == "signed-untrusted")
                {
                    return Err(
                        "该插件的发布者签名尚未受信任，无法启用；请重新导入 .sayit 包并在安装确认中信任该发布者密钥"
                            .into(),
                    );
                }
                clear_disabled(root, &id)?;
            } else {
                match fs::symlink_metadata(&flag) {
                    Ok(meta) => {
                        if is_link_or_junction(&meta) || meta.is_dir() {
                            return Err(format!("拒绝写入非法停用标记：{}", flag.display()));
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.to_string()),
                }
                fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(&flag)
                    .map_err(|e| e.to_string())?;
            }
        }
        Packages::Remove { id, version } => {
            #[cfg(target_os = "macos")]
            let browser_hosts = plugin::read_manifest(&plugins.join(&id))
                .ok()
                .and_then(|m| m.browser_session)
                .map(|b| browser_session_hosts(&b))
                .unwrap_or_default();
            remove_plugin_dir(&plugins, &id, Some(&version))?;
            clear_disabled(root, &id)?;
            #[cfg(target_os = "macos")]
            if !browser_hosts.is_empty() {
                let _ = crate::macos_native::clear_webkit_browsing_data_for_hosts(&browser_hosts);
            }
            let data = root.join("plugin-data").join(&id);
            if data.exists() {
                remove_dir_with_retry(&data).map_err(|e| format!("未能清理插件数据：{e}"))?;
            }
            let webview = root.join("plugin-webviews").join(&id);
            if webview.exists() {
                remove_dir_with_retry(&webview)
                    .map_err(|e| format!("未能清理插件浏览器数据：{e}"))?;
            }
        }
        Packages::RunAction {
            id,
            digest,
            provider,
            action,
            config,
            secrets,
            browser_session,
        } => {
            return run_action(
                root,
                &id,
                &digest,
                &provider,
                &action,
                config,
                secrets,
                browser_session,
            )
            .map(PackageResult::Action);
        }
        Packages::ClearAllBrowserData => {
            #[cfg(target_os = "macos")]
            {
                let mut all_hosts: Vec<String> = Vec::new();
                if let Ok(entries) = fs::read_dir(&plugins) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if !path.is_dir() {
                            continue;
                        }
                        if let Ok(manifest) = plugin::read_manifest(&path) {
                            if let Some(browser) = manifest.browser_session.as_ref() {
                                for h in browser_session_hosts(browser) {
                                    if !all_hosts.contains(&h) {
                                        all_hosts.push(h);
                                    }
                                }
                            }
                        }
                    }
                }
                if !all_hosts.is_empty() {
                    let _ = crate::macos_native::clear_webkit_browsing_data_for_hosts(&all_hosts);
                }
            }
            return Ok(PackageResult::Action(
                serde_json::json!({ "status": "cleared" }),
            ));
        }
        Packages::Scan => {}
    }
    scan_installed(root)
}

fn scan_installed(root: &Path) -> Result<PackageResult, String> {
    let plugins = root.join("plugins");
    fs::create_dir_all(&plugins).map_err(|e| e.to_string())?;
    let keys = read_trusted_keys(&root.join(TRUST_FILE))?;
    let registry = plugin::load_registry_from_with_trust(&plugins, &keys)?;
    let snapshot = registry.snapshot_with_provider_settings(None);
    let installed = snapshot
        .plugins
        .into_iter()
        .filter(|p| p.runtime_kind == "javascript")
        .map(|p| {
            Ok(Connector {
                extension: extension(&registry, &p.id)?,
                enabled: p.enabled
                    && p.trust != "signed-untrusted"
                    && !root.join(format!("disabled-{}", p.id)).exists(),
                id: p.id,
                name: p.name,
                description: p.description.unwrap_or_default(),
                version: p.version,
                capabilities: p.capabilities,
                permissions: p.permissions,
                trust: p.trust,
                ..Default::default()
            })
        })
        .collect::<Result<_, String>>()?;
    Ok(PackageResult::Installed(
        installed,
        snapshot.errors.into_iter().map(|e| e.message).collect(),
    ))
}

fn clear_disabled(root: &Path, id: &str) -> Result<(), String> {
    match fs::remove_file(root.join(format!("disabled-{id}"))) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn remove_dir_with_retry(path: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..8 {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 7 {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("删除目录失败")))
}

pub fn open_browser_login(
    id: &str,
    digest: &str,
    provider: &str,
) -> Result<(plugin::PluginRuntimeSpec, plugin::PluginBrowserSessionManifest, PathBuf), String> {
    let root = home()?;
    reject_symlink_in_path(&root)?;
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let lock = lock_file(&root)?;
    fs2::FileExt::try_lock_shared(&lock).map_err(|_| "插件正在使用或更新，请稍后重试")?;
    plugin::validate_id("插件", id)?;
    if root
        .join(format!("disabled-{id}"))
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err("所选插件已停用".into());
    }
    let keys = read_trusted_keys(&root.join(TRUST_FILE))?;
    let registry = plugin::load_registry_from_with_trust(&root.join("plugins"), &keys)?;
    let (actual, mut spec) =
        connector_spec(&registry, id)?.ok_or("插件不可用，请重新扫描后重试")?;
    if actual != provider || fingerprint(&spec.root)? != digest {
        return Err("插件已变化，请重新扫描后重试".into());
    }
    if spec.trust == "signed-untrusted" {
        return Err("插件签名密钥尚未受信任，请先确认发布者".into());
    }
    let browser = spec
        .browser_session
        .clone()
        .ok_or("该插件没有声明 browserSession")?;
    spec.data_dir = root.join("plugin-data").join(id);
    let webview_dir = root.join("plugin-webviews").join(id);
    reject_symlink_in_path(&webview_dir)?;
    fs::create_dir_all(&webview_dir).map_err(|e| format!("创建插件登录目录失败：{e}"))?;
    Ok((spec, browser, webview_dir))
}

fn run_action(
    root: &Path,
    id: &str,
    digest: &str,
    provider: &str,
    action: &str,
    config: serde_json::Map<String, Value>,
    secrets: std::collections::BTreeMap<String, String>,
    browser_session: Option<String>,
) -> Result<Value, String> {
    // 入口立即将全部密钥纳入 Zeroizing 托管，任何提前返回分支都会自动清零。
    let secrets: Vec<(String, Zeroizing<String>)> = secrets
        .into_iter()
        .map(|(k, v)| (k, Zeroizing::new(v)))
        .collect();
    let browser_session = browser_session.map(Zeroizing::new);
    plugin::validate_id("插件", id)?;
    if root
        .join(format!("disabled-{id}"))
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err("所选插件已停用".into());
    }
    let keys = read_trusted_keys(&root.join(TRUST_FILE))?;
    let registry = plugin::load_registry_from_with_trust(&root.join("plugins"), &keys)?;
    let (actual, mut spec) =
        connector_spec(&registry, id)?.ok_or("插件不可用，请重新扫描后重试")?;
    if actual != provider || fingerprint(&spec.root)? != digest {
        return Err("插件已变化，请重新扫描后重试".into());
    }
    if spec.trust == "signed-untrusted" {
        return Err("插件签名密钥尚未受信任，请先确认发布者".into());
    }
    let mut settings = crate::providers::ProviderSettings::default();
    registry.merge_provider_profiles(&mut settings);
    let mut profile = settings
        .profiles
        .into_iter()
        .find(|p| p.id == provider && p.kind == format!("plugin:{id}"))
        .ok_or("未找到插件服务")?;
    if !profile.actions.iter().any(|declared| declared == action) {
        return Err(format!("插件未声明操作：{action}"));
    }
    if let Some(target) = profile.config.as_object_mut() {
        for (k, v) in config {
            if !crate::providers::is_sensitive_config_key(&k) {
                target.insert(k, v);
            }
        }
    }
    let mut scoped = Vec::new();
    for (field, raw) in secrets {
        if raw.trim().is_empty() || !spec.secret_fields.iter().any(|f| f == &field) {
            continue;
        }
        let key = match &spec.credential_provider_id {
            Some(shared) if spec.official_signed => CredentialKey::provider(shared, &field)?,
            Some(_) => return Err("插件不能使用内置供应商密钥".into()),
            None => CredentialKey::plugin(&spec.plugin_id, provider, &field)?,
        };
        scoped.push((key, raw));
    }
    let mut allowed_empty = Vec::new();
    if spec.browser_session.is_some() {
        let session_key = CredentialKey::plugin_session(&spec.plugin_id)?;
        if let Some(session_json) = browser_session.filter(|s| !s.trim().is_empty()) {
            scoped.push((session_key, session_json));
        } else {
            allowed_empty.push(session_key);
        }
    }
    let creds = CredentialStoreHandle::from_store(Arc::new(PluginScopedCredentials {
        values: scoped,
        allowed_empty,
    }));
    spec = spec.bind_credentials(creds);
    spec.data_dir = root.join("plugin-data").join(id);

    match action {
        "clearSession" => {
            // 仅按该插件声明的登录域名定向清理 macOS WKWebsiteDataStore，避免误清其他已登录插件。
            #[cfg(target_os = "macos")]
            if let Some(browser) = spec.browser_session.as_ref() {
                let hosts = browser_session_hosts(browser);
                if !hosts.is_empty() {
                    let _ = crate::macos_native::clear_webkit_browsing_data_for_hosts(&hosts);
                }
            }
            let webview_dir = root.join("plugin-webviews").join(id);
            if webview_dir.exists() {
                remove_dir_with_retry(&webview_dir)
                    .map_err(|e| format!("清理插件浏览器数据失败：{e}"))?;
            }
            for name in ["session.json", "cookies.json", "browser-session.json"] {
                let file = spec.data_dir.join(name);
                if file.is_file() {
                    fs::remove_file(&file).map_err(|e| format!("清理插件会话文件失败：{e}"))?;
                }
            }
            Ok(serde_json::json!({ "status": "cleared", "message": "已清除插件会话数据" }))
        }
        "openLogin" | "syncSession" => {
            Err("请通过插件登录窗口通道执行此操作".into())
        }
        other => {
            crate::async_rt::block_on(crate::providers::plugin_runtime::invoke(
                &spec,
                &profile,
                "action",
                serde_json::json!({ "action": other }),
                crate::providers::plugin_runtime::DEFAULT_INVOKE_TIMEOUT,
                |_| {},
            ))
        }
    }
}

fn validate_sayit_path(path: &Path) -> Result<(), String> {
    if !path.is_file()
        || !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(SAYIT_PACKAGE_EXTENSION))
    {
        return Err("请选择 .sayit 说吧包".into());
    }
    Ok(())
}

fn known_model_pack_slug(id: &str) -> &str {
    match id {
        "official.transcribe-cohere-2.0" => "cohere-transcribe-2.0",
        "official.transcribe-qwen3-asr-1.7b" => "qwen3-asr-1.7b",
        "official.transcribe-cohere-2.0-nano" => "cohere-transcribe-2.0-nano",
        "official.transcribe-qwen3-asr-0.6b" => "qwen3-asr-0.6b",
        "official.sherpa-funasr-nano-ctc" => "funasr-nano-ctc",
        "official.sherpa-sensevoice-small" => "sensevoice-small",
        "official.sherpa-paraformer-online" => "paraformer-online",
        "official.sherpa-ct-punct-zh-en" => "ct-punct-zh-en",
        "official.llama-polish-9b" => "polish-9b",
        "official.llama-polish-4b" => "polish-4b",
        "official.llama-polish-1.7b" => "polish-1.7b",
        other => other,
    }
}

fn native_data_root(connectors_root: &Path) -> &Path {
    let is_nested_dir = connectors_root
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("connectors") || n.eq_ignore_ascii_case("plugins"));
    if is_nested_dir {
        connectors_root.parent().unwrap_or(connectors_root)
    } else {
        connectors_root
    }
}

fn native_model_packs_root(connectors_root: &Path) -> PathBuf {
    native_data_root(connectors_root).join("model-packs")
}

fn formal_model_weight_dirs(data_root: &Path, manifest_id: &str, slug: &str) -> Vec<PathBuf> {
    let mut dirs = vec![data_root.join("models").join(manifest_id)];
    if slug != manifest_id {
        let by_slug = data_root.join("models").join(slug);
        if !dirs.contains(&by_slug) {
            dirs.push(by_slug);
        }
    }
    dirs
}

fn install_native_model_pack(
    connectors_root: &Path,
    extracted_dir: &Path,
    manifest: &PluginManifest,
    trust: &str,
    trusted: &mut HashMap<String, String>,
) -> Result<bool, String> {
    let pack = manifest.model_pack.as_ref().ok_or("模型包缺少文件清单")?;
    ensure_model_pack_installable(manifest)?;
    ensure_no_native_files(extracted_dir)?;
    let trust_file = connectors_root.join(TRUST_FILE);
    if trust == "signed-untrusted" {
        let signature = manifest.signature.as_ref().ok_or("模型包缺少签名信息")?;
        if OFFICIAL_SIGNING_KEYS
            .iter()
            .any(|(official_id, _)| *official_id == signature.key_id)
            || trusted
                .get(&signature.key_id)
                .is_some_and(|existing| existing != &signature.public_key)
        {
            return Err(format!(
                "签名密钥 ID「{}」已被占用且公钥不匹配，拒绝覆盖受信任密钥",
                signature.key_id
            ));
        }
        trusted.insert(signature.key_id.clone(), signature.public_key.clone());
    }
    let data_root = native_data_root(connectors_root);
    let models_root = native_model_packs_root(connectors_root);
    fs::create_dir_all(&models_root).map_err(|e| e.to_string())?;
    plugin::validate_version(&manifest.version)?;
    let slug = known_model_pack_slug(&manifest.id);
    plugin::validate_id("模型包", slug)?;
    let target = models_root.join(format!("{slug}-{}", manifest.version));
    let formal_dirs = formal_model_weight_dirs(data_root, &manifest.id, slug);
    let stage = models_root.join(format!(".install-{}-{}", slug, Uuid::new_v4()));
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let mut missing_download = false;
    let prepared = (|| {
        for file in &pack.files {
            let relative = safe_model_file_path(&file.path)?;
            let embedded = extracted_dir.join(&relative);
            let destination = stage.join(&relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            if embedded.is_file() {
                model_download::verify_model_file(&embedded, file)?;
                if fs::rename(&embedded, &destination).is_err() {
                    fs::copy(&embedded, &destination).map_err(|e| e.to_string())?;
                    let _ = fs::remove_file(&embedded);
                }
            } else {
                let reusable = std::iter::once(&target)
                    .chain(formal_dirs.iter())
                    .map(|dir| dir.join(&relative))
                    .find(|candidate| {
                        candidate.is_file()
                            && model_download::verify_model_file(candidate, file).is_ok()
                    });
                if let Some(existing) = reusable {
                    if fs::hard_link(&existing, &destination).is_err() {
                        fs::copy(&existing, &destination).map_err(|e| e.to_string())?;
                    }
                } else if file.download.is_some() {
                    missing_download = true;
                } else {
                    return Err(format!("离线模型包缺少权重文件：{}", file.path));
                }
            }
        }
        Ok::<(), String>(())
    })();
    if let Err(err) = prepared {
        let _ = fs::remove_dir_all(&stage);
        return Err(err);
    }
    // 先完成新清单读取与旧清单备份，再移走旧目标目录，保证任意一步出错都能无损回滚。
    let manifest_bytes = match fs::read(extracted_dir.join("manifest.json")) {
        Ok(b) => b,
        Err(err) => {
            let _ = fs::remove_dir_all(&stage);
            return Err(err.to_string());
        }
    };
    let manifest_dest = models_root.join(format!("{slug}.manifest.json"));
    let old_version_dir = fs::read_to_string(&manifest_dest)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|v| v.get("version").and_then(|s| s.as_str()).map(str::to_owned))
        .filter(|ver| ver != &manifest.version && plugin::validate_version(ver).is_ok())
        .map(|ver| models_root.join(format!("{slug}-{ver}")));
    let manifest_backup = if manifest_dest.is_file() {
        let bak = models_root.join(format!(".{slug}.manifest.bak.{}", Uuid::new_v4()));
        if let Err(err) = fs::copy(&manifest_dest, &bak) {
            let _ = fs::remove_dir_all(&stage);
            return Err(err.to_string());
        }
        Some(bak)
    } else {
        None
    };
    let displaced = if target.exists() {
        let previous = models_root.join(format!(".replace-{}-{}", slug, Uuid::new_v4()));
        if let Err(err) = fs::rename(&target, &previous) {
            let _ = fs::remove_dir_all(&stage);
            if let Some(bak) = manifest_backup {
                let _ = fs::remove_file(bak);
            }
            return Err(err.to_string());
        }
        Some(previous)
    } else {
        None
    };
    if let Err(err) = fs::rename(&stage, &target) {
        let _ = fs::remove_dir_all(&stage);
        if let Some(previous) = displaced {
            let _ = fs::rename(previous, &target);
        }
        if let Some(bak) = manifest_backup {
            let _ = fs::remove_file(bak);
        }
        return Err(err.to_string());
    }
    let restore_all = |displaced: Option<PathBuf>, manifest_backup: Option<PathBuf>| {
        if let Some(bak) = manifest_backup {
            let _ = fs::rename(&bak, &manifest_dest);
        } else {
            let _ = fs::remove_file(&manifest_dest);
        }
        let _ = fs::remove_dir_all(&target);
        if let Some(previous) = displaced {
            let _ = fs::rename(previous, &target);
        }
    };
    let manifest_tmp = models_root.join(format!(".{slug}.manifest.{}.tmp", Uuid::new_v4()));
    if let Err(err) = fs::write(&manifest_tmp, &manifest_bytes)
        .and_then(|()| fs::rename(&manifest_tmp, &manifest_dest))
    {
        let _ = fs::remove_file(&manifest_tmp);
        restore_all(displaced, manifest_backup);
        return Err(err.to_string());
    }
    if trust == "signed-untrusted" {
        if let Err(err) = save_trusted_keys(&trust_file, trusted) {
            restore_all(displaced, manifest_backup);
            return Err(err);
        }
    }
    if let Some(bak) = manifest_backup {
        let _ = fs::remove_file(bak);
    }
    if let Some(previous) = displaced {
        let _ = fs::remove_dir_all(previous);
    }
    if let Some(old_dir) = old_version_dir {
        if old_dir != target && old_dir.is_dir() {
            let _ = fs::remove_dir_all(old_dir);
        }
    }
    // 清理同代受管目录 `model-packs/<slug>-*` 下的其余旧版本，避免重复堆积；
    // 保留旧版 WebView 的 `models/<id>` 以保证回退零丢失（未变更权重已通过硬链接共享存储）。
    let slug_prefix = format!("{slug}-");
    if let Ok(entries) = fs::read_dir(&models_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || path == target {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(rest) = name.strip_prefix(&slug_prefix) else {
                continue;
            };
            let matches_same_pack = fs::read(path.join("manifest.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|val| {
                    val.get("id")
                        .and_then(serde_json::Value::as_str)
                        .map(|id| id == manifest.id)
                })
                .unwrap_or_else(|| rest.chars().next().is_some_and(|c| c.is_ascii_digit()));
            if matches_same_pack {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
    Ok(missing_download)
}

#[cfg(target_os = "macos")]
fn browser_session_hosts(browser: &plugin::PluginBrowserSessionManifest) -> Vec<String> {
    let mut hosts = Vec::new();
    for raw in std::iter::once(browser.login_url.as_str())
        .chain(browser.allowed_urls.iter().map(String::as_str))
    {
        if let Ok(url) = reqwest::Url::parse(raw.trim()) {
            if let Some(host) = url.host_str() {
                let h = host.trim().to_ascii_lowercase();
                if !h.is_empty() && !hosts.contains(&h) {
                    hosts.push(h);
                }
            }
        }
    }
    hosts
}

struct StageCleanup {
    dir: PathBuf,
}

impl Drop for StageCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

enum StagedKind {
    ModelPack {
        expected_trust: String,
        manifest_json: Option<String>,
    },
    Javascript {
        allow_unsigned: bool,
        trust_signing_key: bool,
        expected_trust: Option<String>,
    },
}

struct StagedInstall {
    _stage: StageCleanup,
    payload_dir: PathBuf,
    manifest: PluginManifest,
    kind: StagedKind,
}

enum InstallApproval<'a> {
    Local(&'a str, &'a str, Option<&'a str>),
    Official(&'a str, &'a str),
}

fn create_staging_dir(root: &Path) -> Result<StageCleanup, String> {
    let staging = root.join("plugin-staging");
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let stage = staging.join(Uuid::new_v4().to_string());
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    Ok(StageCleanup { dir: stage })
}

fn stage_official_install(
    root: &Path,
    id: &str,
    version: &str,
    on_progress: Option<&mut dyn FnMut(u8, String)>,
) -> Result<StagedInstall, String> {
    let (plugin, bytes) =
        crate::async_rt::block_on(official_models::download_official_plugin(id))?;
    if plugin.version != version {
        return Err("官方目录已更新，请重新扫描".into());
    }
    let stage = create_staging_dir(root)?;
    let archive = stage.dir.join("official.sayit");
    fs::write(&archive, &bytes).map_err(|e| e.to_string())?;
    stage_install_inner(
        root,
        stage,
        &archive,
        InstallApproval::Official(id, version),
        on_progress,
    )
}

fn stage_install_from_path(
    root: &Path,
    source_path: &Path,
    expected_trust: &str,
    expected_digest: &str,
    expected_id: Option<&str>,
    on_progress: Option<&mut dyn FnMut(u8, String)>,
) -> Result<StagedInstall, String> {
    validate_sayit_path(source_path)?;
    let stage = create_staging_dir(root)?;
    stage_install_inner(
        root,
        stage,
        source_path,
        InstallApproval::Local(expected_trust, expected_digest, expected_id),
        on_progress,
    )
}

fn stage_install_inner(
    root: &Path,
    stage: StageCleanup,
    source_path: &Path,
    approval: InstallApproval<'_>,
    mut on_progress: Option<&mut dyn FnMut(u8, String)>,
) -> Result<StagedInstall, String> {
    let dir = stage.dir.join("payload");
    let mut last_pct: Option<u8> = None;
    let mut cb = |done: u64, total: u64| {
        if let Some(report) = on_progress.as_deref_mut() {
            let pct = if total > 0 {
                ((done.saturating_mul(100)) / total).min(100) as u8
            } else {
                0
            };
            if last_pct != Some(pct) {
                last_pct = Some(pct);
                report(pct, format!("正在解包并校验安装包… {pct}%"));
            }
        }
    };
    let extracted = extract_archive_capped_core(
        source_path,
        &dir,
        MAX_ARCHIVE_UNCOMPRESSED_BYTES,
        false,
        Some(&mut cb),
    )?;
    let declaration = read_package_declaration(&dir)?;
    let keys = read_trusted_keys(&root.join(TRUST_FILE))?;
    let manifest = validate_plugin_dir(&dir)?;
    let trust = verify_installation(&dir, &manifest, &keys)?;
    validate_declared_package_kind(&declaration, &manifest)?;
    let official = is_official_signed(&manifest, &trust);
    if manifest.runtime.kind == "model-pack" {
        ensure_model_pack_installable(&manifest)?;
        let _pack = manifest.model_pack.as_ref().ok_or("模型包缺少文件清单")?;
        let stamp = archive_stamp(source_path)?;
        match approval {
            InstallApproval::Local(expected_trust, expected_digest, expected_id) => {
                if expected_id.is_some_and(|eid| manifest.id != eid) {
                    return Err("模型包标识与确认项不一致，请重新预览".into());
                }
                if expected_digest != stamp {
                    return Err("所选文件已变化，请重新预览".into());
                }
                if expected_trust != trust {
                    return Err("模型包信任状态已变化，请重新确认".into());
                }
                let manifest_json = fs::read_to_string(dir.join("manifest.json")).ok();
                return Ok(StagedInstall {
                    _stage: stage,
                    payload_dir: dir,
                    manifest,
                    kind: StagedKind::ModelPack {
                        expected_trust: expected_trust.to_owned(),
                        manifest_json,
                    },
                });
            }
            InstallApproval::Official(..) => {
                return Err("模型包不能作为连接器安装".into());
            }
        }
    }
    if extracted.skipped_large_files {
        return Err("插件文件过大，模型包请在本地模型页管理".into());
    }
    if manifest.provider.credential_provider_id.is_some() && !official {
        return Err("仅官方签名插件允许复用内置供应商密钥".into());
    }
    let file_meta = fs::metadata(source_path).map_err(|e| e.to_string())?;
    if file_meta.len() > MAX_PREVIEW_UNCOMPRESSED_BYTES {
        return Err("连接器插件包过大。模型包请在本地模型页管理".into());
    }
    let file_digest = sha256_file(source_path)?;
    let (allow_unsigned, trust_signing_key, expected_trust) = match approval {
        InstallApproval::Official(id, version) => {
            if !official || manifest.id != id || manifest.version != version {
                return Err("插件的官方签名、标识或版本与目录不符".into());
            }
            (false, false, None)
        }
        InstallApproval::Local(expected_trust, expected_digest, expected_id) => {
            if expected_id.is_some_and(|eid| manifest.id != eid) {
                return Err("插件标识与确认项不一致，请重新预览".into());
            }
            if expected_digest != file_digest {
                return Err("所选文件已变化，请重新预览".into());
            }
            if expected_trust != trust {
                return Err("插件信任状态已变化，请重新确认".into());
            }
            (
                matches!(expected_trust, "unsigned" | "integrity-only"),
                expected_trust == "signed-untrusted",
                Some(expected_trust.to_owned()),
            )
        }
    };
    Ok(StagedInstall {
        _stage: stage,
        payload_dir: dir,
        manifest,
        kind: StagedKind::Javascript {
            allow_unsigned,
            trust_signing_key,
            expected_trust,
        },
    })
}

fn commit_staged_install(root: &Path, staged: StagedInstall) -> Result<PackageResult, String> {
    let plugins = root.join("plugins");
    let staging = root.join("plugin-staging");
    for dir in [&plugins, &staging] {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut keys = read_trusted_keys(&root.join(TRUST_FILE))?;
    let current_trust = verify_installation(&staged.payload_dir, &staged.manifest, &keys)?;
    match staged.kind {
        StagedKind::ModelPack {
            expected_trust,
            manifest_json,
        } => {
            if current_trust != expected_trust {
                return Err("模型包信任状态已变化，请重新确认".into());
            }
            let missing_download = install_native_model_pack(
                root,
                &staged.payload_dir,
                &staged.manifest,
                &current_trust,
                &mut keys,
            )?;
            Ok(PackageResult::ModelInstalled {
                id: staged.manifest.id,
                name: staged.manifest.name,
                version: staged.manifest.version,
                missing_download,
                manifest_json,
            })
        }
        StagedKind::Javascript {
            allow_unsigned,
            trust_signing_key,
            expected_trust,
        } => {
            if let Some(expected) = expected_trust.as_deref() {
                if current_trust != expected {
                    return Err("插件信任状态已变化，请重新确认".into());
                }
            }
            plugin::load_registry_from_with_trust(&plugins, &keys)?.check_replacement(
                &staged.payload_dir,
                &staged.manifest.id,
                &keys,
            )?;
            install_from_directory_inner(
                InstallHome::Native(root),
                &staged.payload_dir,
                allow_unsigned,
                trust_signing_key,
                true,
            )?;
            scan_installed(root)
        }
    }
}

fn preview_from_path(root: &Path, source_path: &Path) -> Result<PackageResult, String> {
    let stage = create_staging_dir(root)?;
    let dir = stage.dir.join("payload");
    let extracted = extract_archive_capped_core(
        source_path,
        &dir,
        MAX_PREVIEW_UNCOMPRESSED_BYTES,
        true,
        None,
    )?;
    let declaration = read_package_declaration(&dir)?;
    let keys = read_trusted_keys(&root.join(TRUST_FILE))?;
    let (manifest, trust) = if extracted.skipped_large_files {
        let manifest = plugin::read_manifest(&dir)?;
        plugin::validate_id("插件", &manifest.id)?;
        plugin::validate_version(&manifest.version)?;
        let trust = installed_trust(&manifest, &keys)?;
        (manifest, trust)
    } else {
        let manifest = validate_plugin_dir(&dir)?;
        let trust = verify_installation(&dir, &manifest, &keys)?;
        (manifest, trust)
    };
    validate_declared_package_kind(&declaration, &manifest)?;
    let official = is_official_signed(&manifest, &trust);
    if manifest.runtime.kind == "model-pack" {
        ensure_model_pack_installable(&manifest)?;
        let pack = manifest.model_pack.as_ref().ok_or("模型包缺少文件清单")?;
        let stamp = archive_stamp(source_path)?;
        let has_embedded_weights = pack
            .files
            .iter()
            .any(|f| extracted.file_entries.contains(&f.path));
        let slug = known_model_pack_slug(&manifest.id);
        let existing_model_dir =
            native_model_packs_root(root).join(format!("{slug}-{}", manifest.version));
        let formal_dirs =
            formal_model_weight_dirs(native_data_root(root), &manifest.id, slug);
        let mut effective_entries = extracted.file_entries.clone();
        for file in &pack.files {
            let Ok(relative) = safe_model_file_path(&file.path) else {
                continue;
            };
            let key = relative.to_string_lossy().replace('\\', "/");
            if effective_entries.contains(&key) {
                continue;
            }
            if formal_dirs.iter().any(|dir| {
                let candidate = dir.join(&relative);
                candidate.is_file()
                    && model_download::verify_model_file(&candidate, file).is_ok()
            }) {
                effective_entries.insert(key);
            }
        }
        let missing_weight_bytes = missing_model_pack_weight_bytes(
            &effective_entries,
            &manifest,
            Some(&existing_model_dir),
        );
        let signer = manifest.signature.as_ref().map(|s| {
            format!("{} · {}", s.key_id, public_key_fingerprint(&s.public_key))
        });
        let files = pack
            .files
            .iter()
            .map(|f| (f.path.clone(), (f.size_bytes, f.sha256.clone())))
            .collect::<std::collections::BTreeMap<_, _>>();
        let manifest_json = fs::read_to_string(dir.join("manifest.json")).ok();
        return Ok(PackageResult::ModelPack {
            id: manifest.id,
            name: manifest.name,
            version: manifest.version,
            description: manifest.description.unwrap_or_default(),
            trust,
            official_signed: official,
            signer,
            digest: stamp,
            has_embedded_weights,
            missing_weight_bytes,
            files,
            manifest_json,
        });
    }
    if extracted.skipped_large_files {
        return Err("插件文件过大，模型包请在本地模型页管理".into());
    }
    if manifest.provider.credential_provider_id.is_some() && !official {
        return Err("仅官方签名插件允许复用内置供应商密钥".into());
    }
    let file_meta = fs::metadata(source_path).map_err(|e| e.to_string())?;
    if file_meta.len() > MAX_PREVIEW_UNCOMPRESSED_BYTES {
        return Err("连接器插件包过大。模型包请在本地模型页管理".into());
    }
    let file_digest = sha256_file(source_path)?;
    let target = root.join("plugins").join(&manifest.id);
    let previous = target
        .exists()
        .then(|| installed_identity(&target))
        .transpose()?
        .map(|(_, v)| v);
    let signer = manifest.signature.as_ref().map(|s| {
        format!("{} · {}", s.key_id, public_key_fingerprint(&s.public_key))
    });
    let preview_models: Vec<ExtensionModel> = manifest
        .models
        .iter()
        .map(|m| ExtensionModel {
            id: m.id().to_owned(),
            label: m.label().to_owned(),
            category: String::new(),
            supports_alignment_timestamps: false,
            scenes: Vec::new(),
        })
        .collect();
    let preview_llm_models: Vec<ExtensionLlmModel> = manifest
        .capabilities
        .iter()
        .filter(|c| c.kind == "llm")
        .map(|c| {
            let label = manifest
                .models
                .iter()
                .find(|m| m.id() == c.model_id && !m.label().trim().is_empty())
                .map(|m| m.label().to_owned())
                .unwrap_or_else(|| c.model_id.clone());
            ExtensionLlmModel {
                id: c.model_id.clone(),
                label,
                reasoning: c.features.iter().any(|f| f == "reasoning"),
                web_search: c.features.iter().any(|f| f == "web-search"),
                vision: c.accepted_input_kinds.iter().any(|k| k == "image"),
                model_discovery: c.model_discovery,
            }
        })
        .collect();
    let preview_ext = (!preview_models.is_empty() || !preview_llm_models.is_empty()).then(|| {
        Extension {
            id: manifest.id.clone(),
            digest: file_digest.clone(),
            provider: manifest.provider.id.clone(),
            display_name: manifest.provider.display_name.clone(),
            credential_provider: manifest.provider.credential_provider_id.clone(),
            models: preview_models,
            llm_models: preview_llm_models,
            ..Default::default()
        }
    });
    Ok(PackageResult::Preview(Inspection {
        previous,
        signer,
        digest: file_digest,
        permissions: manifest.runtime.permissions.clone(),
        credential_provider: manifest.provider.credential_provider_id,
        plugin: Connector {
            id: manifest.id,
            name: manifest.name,
            description: manifest.description.unwrap_or_default(),
            version: manifest.version,
            capabilities: manifest.provider.capabilities,
            hosts: manifest.runtime.network.allowed_hosts,
            permissions: manifest.runtime.permissions,
            notes: String::new(),
            trust,
            bytes: file_meta.len(),
            enabled: false,
            extension: preview_ext,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicting_update_keeps_the_installed_connector() {
        let root = std::env::temp_dir().join(format!("nsh-update-{}", Uuid::new_v4()));
        let plugins = root.join("plugins");
        let id = "demo-speech";
        let dir = plugins.join(id);
        plugin::tests::write_plugin_fixture(&dir, id, "1");
        let next = root.join("candidate");
        plugin::tests::write_plugin_fixture(&next, id, "2");
        let keys = HashMap::new();
        plugin::load_registry_from(&plugins)
            .unwrap()
            .check_replacement(&next, id, &keys)
            .unwrap();
        let path = next.join("manifest.json");
        let text = fs::read_to_string(&path)
            .unwrap()
            .replace("demo-speech-rt", "seed-asr-realtime-2.0");
        fs::write(path, text).unwrap();
        assert!(plugin::load_registry_from(&plugins)
            .unwrap()
            .check_replacement(&next, id, &keys)
            .is_err());
        assert_eq!(installed_identity(&dir).unwrap().1, "1");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_connector_requires_the_reviewed_bytes_and_confirmed_version() {
        let root = std::env::temp_dir().join(format!("nsh-plugins-{}", Uuid::new_v4()));
        let id = "example-provider";
        let version = "1.0.0";
        let source = root.join("source");
        plugin::tests::write_plugin_fixture(&source, id, version);
        fs::write(
            source.join(PACKAGE_DECLARATION_FILE),
            br#"{"formatVersion":1,"kind":"provider-plugin","entry":"manifest.json"}"#,
        )
        .unwrap();
        let file = root.join("example.sayit");
        let mut zip = zip::ZipWriter::new(fs::File::create(&file).unwrap());
        for name in [
            PACKAGE_DECLARATION_FILE,
            "manifest.json",
            "connector/index.js",
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&fs::read(source.join(name)).unwrap())
                .unwrap();
        }
        drop(zip.finish().unwrap());
        let PackageResult::Preview(p) =
            execute(&root, Packages::Inspect(file.clone()), None).unwrap()
        else {
            panic!()
        };
        assert!(!root.join("plugins").join(id).exists());
        let install = || Packages::Install {
            file: file.clone(),
            digest: p.digest.clone(),
            trust: p.plugin.trust.clone(),
            expected_id: Some(id.into()),
        };
        let bytes = fs::read(&file).unwrap();
        fs::write(&file, b"changed").unwrap();
        assert!(execute(&root, install(), None).is_err());
        fs::write(&file, bytes).unwrap();
        let PackageResult::Installed(list, errors) = execute(&root, install(), None).unwrap()
        else {
            panic!()
        };
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(list[0].id, id);
        let ext = list[0].extension.as_ref().unwrap();
        let open = |digest: &str| {
            resolve(
                &root,
                lock_file(&root).unwrap(),
                id,
                digest,
                id,
                &ext.models[0].id,
            )
        };
        assert!(open("changed").is_err());
        let active = open(&ext.digest).unwrap();
        assert_eq!(active.model.category, "realtime");
        drop(active);
        let PackageResult::Installed(list, _) = execute(
            &root,
            Packages::Enable {
                id: id.into(),
                version: version.into(),
                enabled: false,
            },
            None,
        )
        .unwrap() else {
            panic!()
        };
        assert!(!list[0].enabled);
        assert!(open(&ext.digest).is_err());
        assert!(execute(
            &root,
            Packages::Remove {
                id: id.into(),
                version: "0".into()
            },
            None,
        )
        .is_err());
        let PackageResult::Installed(list, _) = execute(
            &root,
            Packages::Remove {
                id: id.into(),
                version: version.into(),
            },
            None,
        )
        .unwrap() else {
            panic!()
        };
        assert!(list.is_empty());
        assert!(source.join("manifest.json").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_offline_model_pack_previews_and_installs_into_model_packs() {
        let base = std::env::temp_dir().join(format!("nsh-model-pack-{}", Uuid::new_v4()));
        let connectors_root = base.join("plugins");
        fs::create_dir_all(&connectors_root).unwrap();
        let weight_bytes = b"offline-model-weights-fixture-payload";
        let weight_hash = {
            let mut hasher = Sha256::new();
            hasher.update(weight_bytes);
            format!("{:x}", hasher.finalize())
        };
        let manifest_json = serde_json::json!({
            "apiVersion": 5,
            "id": "community.demo-offline-asr",
            "name": "Demo Offline ASR",
            "version": "1.2.0",
            "provider": {
                "id": "local-demo-punct",
                "displayName": "Demo Offline Punctuation",
                "capabilities": ["punctuation"],
                "config": {},
                "configFields": []
            },
            "source": { "namespace": "community.demo-offline-asr" },
            "capabilities": [],
            "models": [],
            "runtime": { "kind": "model-pack" },
            "modelPack": {
                "engine": "sherpa-onnx-punctuation",
                "files": [
                    {
                        "path": "model.onnx",
                        "sha256": weight_hash,
                        "sizeBytes": weight_bytes.len() as u64,
                        "download": {
                            "url": "https://modelscope.cn/models/example/resolve/master/model.onnx"
                        }
                    }
                ],
                "params": {
                    "model": "model.onnx"
                }
            }
        });
        let manifest_bytes = serde_json::to_vec(&manifest_json).unwrap();
        let archive = base.join("demo-offline-asr.sayit");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        zip.start_file(
            PACKAGE_DECLARATION_FILE,
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(br#"{"formatVersion":1,"kind":"model-pack","entry":"manifest.json"}"#)
            .unwrap();
        zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&manifest_bytes).unwrap();
        zip.start_file("model.onnx", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(weight_bytes).unwrap();
        drop(zip.finish().unwrap());

        let PackageResult::ModelPack {
            id,
            version,
            digest,
            trust,
            has_embedded_weights,
            missing_weight_bytes,
            ..
        } = execute(&connectors_root, Packages::Inspect(archive.clone()), None).unwrap()
        else {
            panic!("expected ModelPack preview");
        };
        assert_eq!(id, "community.demo-offline-asr");
        assert_eq!(version, "1.2.0");
        assert_eq!(trust, "unsigned");
        assert!(has_embedded_weights);
        assert_eq!(missing_weight_bytes, 0);

        let PackageResult::ModelInstalled {
            id: installed_id,
            version: installed_version,
            missing_download,
            ..
        } = execute(
            &connectors_root,
            Packages::Install {
                file: archive,
                digest,
                trust,
                expected_id: None,
            },
            None,
        )
        .unwrap()
        else {
            panic!("expected ModelInstalled");
        };
        assert_eq!(installed_id, "community.demo-offline-asr");
        assert_eq!(installed_version, "1.2.0");
        assert!(!missing_download);
        let models_root = base.join("model-packs");
        assert_eq!(
            fs::read(
                models_root
                    .join("community.demo-offline-asr-1.2.0")
                    .join("model.onnx")
            )
            .unwrap(),
            weight_bytes
        );
        assert!(models_root
            .join("community.demo-offline-asr.manifest.json")
            .is_file());
        // 含路径穿越字符的版本号必须被拒绝
        assert!(plugin::validate_version("../escape").is_err());
        assert!(plugin::validate_version("1.0.0/evil").is_err());
        assert!(plugin::validate_version("2.2.12-beta.1+build").is_ok());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn scoped_credentials_allow_missing_own_browser_session_but_reject_foreign_keys() {
        let own_session = CredentialKey::plugin_session("com.example.own").unwrap();
        let foreign_session = CredentialKey::plugin_session("com.example.other").unwrap();
        let foreign_secret = CredentialKey::provider("openai", "apiKey").unwrap();

        let creds = PluginScopedCredentials {
            values: Vec::new(),
            allowed_empty: vec![own_session.clone()],
        };
        assert_eq!(creds.get(&own_session).unwrap(), None);
        assert_eq!(
            creds.get(&foreign_session).unwrap_err(),
            "凭据范围不匹配"
        );
        assert_eq!(
            creds.get(&foreign_secret).unwrap_err(),
            "凭据范围不匹配"
        );
    }

    #[test]
    fn resolve_home_layout_adopts_formal_plugins_root_and_preserves_beta_isolation() {
        let base = std::env::temp_dir().join(format!("nsh-formal-home-{}", Uuid::new_v4()));

        // 1. 正式版目录含 plugins/registry.json 或已装插件 manifest 时，原地解析至 `<data_root>`
        let formal_root = base.join("com.henjicc.sayit");
        let formal_connectors = formal_root.join("connectors");
        let formal_plugins = formal_root.join("plugins");
        fs::create_dir_all(&formal_plugins).unwrap();
        fs::write(formal_plugins.join("registry.json"), b"{}").unwrap();
        assert_eq!(resolve_home_layout(&formal_connectors), formal_root);
        assert_eq!(
            native_model_packs_root(&formal_root),
            formal_root.join("model-packs")
        );

        // 正式版目录中同时包含 JS 插件与 model-pack 清单时，仅将 JS 插件暴露到连接器列表
        let js_id = "formal-demo-speech";
        plugin::tests::write_plugin_fixture(&formal_plugins.join(js_id), js_id, "1.0.0");
        let pack_id = "official.demo-model-pack";
        let pack_plugin_dir = formal_plugins.join(pack_id);
        let pack_model_dir = formal_root.join("models").join(pack_id);
        fs::create_dir_all(&pack_plugin_dir).unwrap();
        fs::create_dir_all(&pack_model_dir).unwrap();
        let weight_bytes = b"formal-model-bytes";
        let weight_hash = {
            let mut hasher = Sha256::new();
            hasher.update(weight_bytes);
            format!("{:x}", hasher.finalize())
        };
        fs::write(pack_model_dir.join("model.onnx"), weight_bytes).unwrap();
        fs::write(
            pack_plugin_dir.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "apiVersion": 5,
                "id": pack_id,
                "name": "Demo Model Pack",
                "version": "1.0.0",
                "provider": {
                    "id": "local-demo-punct",
                    "displayName": "Demo Punct",
                    "capabilities": ["punctuation"],
                    "config": {},
                    "configFields": []
                },
                "source": { "namespace": pack_id },
                "capabilities": [],
                "models": [],
                "runtime": { "kind": "model-pack" },
                "modelPack": {
                    "engine": "sherpa-onnx-punctuation",
                    "files": [{
                        "path": "model.onnx",
                        "sha256": weight_hash,
                        "sizeBytes": weight_bytes.len() as u64
                    }],
                    "params": { "model": "model.onnx" }
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let PackageResult::Installed(list, errors) =
            execute(&formal_root, Packages::Scan, None).unwrap()
        else {
            panic!("expected Installed scan result");
        };
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, js_id);

        // 若 connectors/plugins 已存在插件，则保持 connectors 子目录不迁移孤立已有插件
        fs::create_dir_all(formal_connectors.join("plugins")).unwrap();
        fs::write(formal_connectors.join("plugins").join("registry.json"), b"{}").unwrap();
        assert_eq!(resolve_home_layout(&formal_connectors), formal_connectors);

        // 2. Beta 隔离目录（com.henjicc.sayit.nshbeta 或含归属标记）绝不逃逸到父目录
        let beta_root = base.join("com.henjicc.sayit.nshbeta");
        let beta_connectors = beta_root.join("connectors");
        fs::create_dir_all(beta_root.join("plugins")).unwrap();
        fs::write(beta_root.join("plugins").join("registry.json"), b"{}").unwrap();
        assert_eq!(resolve_home_layout(&beta_connectors), beta_connectors);
        assert_eq!(
            native_model_packs_root(&beta_connectors),
            beta_root.join("model-packs")
        );

        let marked_beta = base.join("custom-beta");
        let marked_connectors = marked_beta.join("connectors");
        fs::create_dir_all(marked_beta.join("plugins")).unwrap();
        fs::write(marked_beta.join("plugins").join("registry.json"), b"{}").unwrap();
        fs::write(
            marked_beta.join(".sayit-nsh-beta-root.json"),
            br#"{"productId":"com.henjicc.sayit.nshbeta","schemaVersion":1}"#,
        )
        .unwrap();
        assert_eq!(resolve_home_layout(&marked_connectors), marked_connectors);

        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn repeated_disable_is_idempotent_and_rejects_non_regular_flag() {
        let root = std::env::temp_dir().join(format!("nsh-disable-idemp-{}", Uuid::new_v4()));
        let id = "example-idemp";
        let version = "1.0.0";
        plugin::tests::write_plugin_fixture(&root.join("plugins").join(id), id, version);

        // 连续两次停用同一插件必须幂等成功，不能报 AlreadyExists
        for _ in 0..2 {
            let PackageResult::Installed(list, errors) = execute(
                &root,
                Packages::Enable {
                    id: id.into(),
                    version: version.into(),
                    enabled: false,
                },
                None,
            )
            .unwrap() else {
                panic!("expected Installed result");
            };
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(list.len(), 1);
            assert!(!list[0].enabled);
        }

        // 重新启用两次同样幂等
        for _ in 0..2 {
            let PackageResult::Installed(list, _) = execute(
                &root,
                Packages::Enable {
                    id: id.into(),
                    version: version.into(),
                    enabled: true,
                },
                None,
            )
            .unwrap() else {
                panic!("expected Installed result");
            };
            assert!(list[0].enabled);
        }

        // 若 disabled-<id> 为目录或符号链接/重解析点，拒绝写入
        let flag = root.join(format!("disabled-{id}"));
        fs::create_dir(&flag).unwrap();
        assert!(execute(
            &root,
            Packages::Enable {
                id: id.into(),
                version: version.into(),
                enabled: false,
            },
            None,
        )
        .is_err());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn production_single_root_layout_never_flips_on_fresh_install_or_full_uninstall() {
        let base = std::env::temp_dir().join(format!("nsh-single-root-{}", Uuid::new_v4()));
        let prod_root = base.join("com.henjicc.sayit");
        let prod_connectors = prod_root.join("connectors");
        fs::create_dir_all(&prod_root).unwrap();

        // 1. 全新空正式版目录（无 plugins/、无 registry.json、无 say-it-state.json）也始终解析到 `<data_root>`
        assert_eq!(resolve_home_layout(&prod_connectors), prod_root);

        // 2. 安装唯一插件后再卸载，清空全部插件后 resolve_home_layout 仍稳定指向 `<data_root>` 不翻转
        let id = "solo-plugin";
        let version = "1.0.0";
        let resolved_before = resolve_home_layout(&prod_connectors);
        assert_eq!(resolved_before, prod_root);
        plugin::tests::write_plugin_fixture(&resolved_before.join("plugins").join(id), id, version);
        let PackageResult::Installed(list, errors) = execute(
            &resolved_before,
            Packages::Remove {
                id: id.into(),
                version: version.into(),
            },
            None,
        )
        .unwrap() else {
            panic!("expected Installed result");
        };
        assert!(errors.is_empty(), "{errors:?}");
        assert!(list.is_empty());
        assert_eq!(resolve_home_layout(&prod_connectors), prod_root);

        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn model_pack_reuses_formal_models_weights_and_preserves_rollback_dirs() {
        let base = std::env::temp_dir().join(format!("nsh-formal-reuse-{}", Uuid::new_v4()));
        let weight_bytes = b"shared-formal-model-weight-payload";
        let weight_hash = {
            let mut hasher = Sha256::new();
            hasher.update(weight_bytes);
            format!("{:x}", hasher.finalize())
        };
        let pack_id = "community.reuse-offline-punct";
        let write_archive = |version: &str, filename: &str| -> PathBuf {
            let manifest_json = serde_json::json!({
                "apiVersion": 5,
                "id": pack_id,
                "name": "Reuse Punct",
                "version": version,
                "provider": {
                    "id": "local-reuse-punct",
                    "displayName": "Reuse Punct",
                    "capabilities": ["punctuation"],
                    "config": {},
                    "configFields": []
                },
                "source": { "namespace": pack_id },
                "capabilities": [],
                "models": [],
                "runtime": { "kind": "model-pack" },
                "modelPack": {
                    "engine": "sherpa-onnx-punctuation",
                    "files": [
                        {
                            "path": "model.onnx",
                            "sha256": weight_hash,
                            "sizeBytes": weight_bytes.len() as u64,
                            "download": {
                                "url": "https://modelscope.cn/models/example/resolve/master/model.onnx"
                            }
                        }
                    ],
                    "params": {
                        "model": "model.onnx"
                    }
                }
            });
            let manifest_bytes = serde_json::to_vec(&manifest_json).unwrap();
            let archive = base.join(filename);
            fs::create_dir_all(&base).unwrap();
            let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            zip.start_file(
                PACKAGE_DECLARATION_FILE,
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(br#"{"formatVersion":1,"kind":"model-pack","entry":"manifest.json"}"#)
                .unwrap();
            zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&manifest_bytes).unwrap();
            drop(zip.finish().unwrap());
            archive
        };
        let archive_v20 = write_archive("2.0.0", "manifest-only-2.0.0.sayit");
        let archive_v21 = write_archive("2.1.0", "manifest-only-2.1.0.sayit");

        // 1. 正式版原地安装：复用 `<data_root>/models/<id>/model.onnx`（缺口为 0），同时保留旧版目录支持回退；
        //    再次更新到 2.1.0 时自动清理同代旧版本 `model-packs/<id>-2.0.0`，不删旧版 `models/<id>`。
        let prod_root = base.join("com.henjicc.sayit");
        let prod_formal_dir = prod_root.join("models").join(pack_id);
        fs::create_dir_all(&prod_formal_dir).unwrap();
        fs::write(prod_formal_dir.join("model.onnx"), weight_bytes).unwrap();

        let PackageResult::ModelPack {
            digest,
            trust,
            has_embedded_weights,
            missing_weight_bytes,
            ..
        } = execute(&prod_root, Packages::Inspect(archive_v20.clone()), None).unwrap()
        else {
            panic!("expected ModelPack preview");
        };
        assert!(!has_embedded_weights);
        assert_eq!(missing_weight_bytes, 0);

        let PackageResult::ModelInstalled {
            missing_download, ..
        } = execute(
            &prod_root,
            Packages::Install {
                file: archive_v20.clone(),
                digest,
                trust,
                expected_id: Some(pack_id.into()),
            },
            None,
        )
        .unwrap()
        else {
            panic!("expected ModelInstalled");
        };
        assert!(!missing_download);
        let v20_dir = prod_root.join("model-packs").join(format!("{pack_id}-2.0.0"));
        assert_eq!(fs::read(v20_dir.join("model.onnx")).unwrap(), weight_bytes);
        assert!(
            prod_formal_dir.is_dir(),
            "更新/安装模型包必须保留旧版 WebView models/<id> 目录以支持无损回退"
        );

        let PackageResult::ModelPack {
            digest: d21,
            trust: t21,
            missing_weight_bytes: m21,
            ..
        } = execute(&prod_root, Packages::Inspect(archive_v21.clone()), None).unwrap()
        else {
            panic!("expected ModelPack v2.1 preview");
        };
        assert_eq!(m21, 0);
        let PackageResult::ModelInstalled {
            missing_download: md21,
            ..
        } = execute(
            &prod_root,
            Packages::Install {
                file: archive_v21,
                digest: d21,
                trust: t21,
                expected_id: Some(pack_id.into()),
            },
            None,
        )
        .unwrap()
        else {
            panic!("expected ModelInstalled v2.1");
        };
        assert!(!md21);
        assert!(!v20_dir.exists(), "更新后应清理同代旧版本 model-packs/<id>-2.0.0");
        assert!(
            prod_root
                .join("model-packs")
                .join(format!("{pack_id}-2.1.0"))
                .join("model.onnx")
                .is_file()
        );
        assert!(prod_formal_dir.is_dir());

        // 2. 测试版隔离目录：同样复用权重且不清理 `<beta_root>/models/<id>`
        let beta_root = base.join("com.henjicc.sayit.nshbeta");
        let beta_connectors = beta_root.join("connectors");
        let beta_formal_dir = beta_root.join("models").join(pack_id);
        fs::create_dir_all(&beta_formal_dir).unwrap();
        fs::write(beta_formal_dir.join("model.onnx"), weight_bytes).unwrap();

        let PackageResult::ModelPack {
            digest: beta_digest,
            trust: beta_trust,
            missing_weight_bytes: beta_missing,
            ..
        } = execute(&beta_connectors, Packages::Inspect(archive_v20.clone()), None).unwrap()
        else {
            panic!("expected ModelPack preview");
        };
        assert_eq!(beta_missing, 0);
        let PackageResult::ModelInstalled {
            missing_download: beta_missing_dl,
            ..
        } = execute(
            &beta_connectors,
            Packages::Install {
                file: archive_v20,
                digest: beta_digest,
                trust: beta_trust,
                expected_id: Some(pack_id.into()),
            },
            None,
        )
        .unwrap()
        else {
            panic!("expected ModelInstalled");
        };
        assert!(!beta_missing_dl);
        assert!(beta_formal_dir.is_dir());

        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn enable_signed_untrusted_plugin_returns_clear_error() {
        let base = std::env::temp_dir().join(format!(
            "sayit-untrusted-enable-{}",
            Uuid::new_v4().simple()
        ));
        let root = base.join("connectors");
        let plugin_dir = root.join("plugins").join("demo.untrusted");
        plugin::tests::write_plugin_fixture(&plugin_dir, "demo.untrusted", "1.0.0");

        let mut manifest = plugin::read_manifest(&plugin_dir).unwrap();
        let entry_bytes = fs::read(plugin_dir.join("connector/index.js")).unwrap();
        let mut hasher = Sha256::new();
        hasher.update(&entry_bytes);
        let entry_hash = format!("{:x}", hasher.finalize());
        manifest.integrity = Some(plugin::PluginIntegrityManifest {
            algorithm: "sha256".into(),
            files: HashMap::from([("connector/index.js".into(), entry_hash)]),
        });
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let pub_b64 = STANDARD.encode(signing_key.verifying_key().to_bytes());
        manifest.signature = Some(plugin::PluginSignatureManifest {
            algorithm: "ed25519".into(),
            key_id: "third-party-untrusted-key".into(),
            public_key: pub_b64,
            value: String::new(),
        });
        let payload = super::signing_payload(&manifest);
        let sig = ed25519_dalek::Signer::sign(&signing_key, &payload);
        if let Some(sig_manifest) = manifest.signature.as_mut() {
            sig_manifest.value = STANDARD.encode(sig.to_bytes());
        }
        fs::write(
            plugin_dir.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let err = match execute(
            &root,
            Packages::Enable {
                id: "demo.untrusted".into(),
                version: "1.0.0".into(),
                enabled: true,
            },
            None,
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected signed-untrusted enable to fail"),
        };
        assert!(
            err.contains("尚未受信任"),
            "expected untrusted reason, got: {err}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn drain_target_plugin_id_only_pre_drains_disable_remove_and_clear_session() {
        assert_eq!(
            drain_target_plugin_id(&Packages::Enable {
                id: "p1".into(),
                version: "1.0.0".into(),
                enabled: false,
            })
            .as_deref(),
            Some("p1")
        );
        assert_eq!(
            drain_target_plugin_id(&Packages::Enable {
                id: "p1".into(),
                version: "1.0.0".into(),
                enabled: true,
            }),
            None
        );
        assert_eq!(
            drain_target_plugin_id(&Packages::Remove {
                id: "p2".into(),
                version: "1.0.0".into(),
            })
            .as_deref(),
            Some("p2")
        );
        assert_eq!(
            drain_target_plugin_id(&Packages::RunAction {
                id: "p4".into(),
                digest: "d".into(),
                provider: "p4".into(),
                action: "clearSession".into(),
                config: Default::default(),
                secrets: Default::default(),
                browser_session: None,
            })
            .as_deref(),
            Some("p4")
        );
        // 安装与官方更新先完成下载、解包、签名与版本校验后再按 plugin_id 排空，不在入口预排空。
        assert_eq!(
            drain_target_plugin_id(&Packages::Official {
                id: "p3".into(),
                version: "2.0.0".into(),
            }),
            None
        );
        assert_eq!(
            drain_target_plugin_id(&Packages::Install {
                file: PathBuf::from("demo.sayit"),
                digest: "d".into(),
                trust: "unsigned".into(),
                expected_id: Some("p5".into()),
            }),
            None
        );
    }

    #[test]
    fn install_validation_runs_before_lock_and_keeps_running_plugin_untouched_on_failure() {
        let root = std::env::temp_dir().join(format!("nsh-install-order-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let id = "example-running";
        plugin::tests::write_plugin_fixture(&root.join("plugins").join(id), id, "1.0.0");

        // 模拟插件正在运行并持有 packages.lock 共享锁
        let shared_lock = lock_file(&root).unwrap();
        fs2::FileExt::try_lock_shared(&shared_lock).unwrap();

        // 构造一个有效 zip 但 digest 不匹配的安装请求：应在校验阶段直接返回错误，而不碰锁或报忙
        let source = root.join("source");
        plugin::tests::write_plugin_fixture(&source, id, "2.0.0");
        fs::write(
            source.join(PACKAGE_DECLARATION_FILE),
            br#"{"formatVersion":1,"kind":"provider-plugin","entry":"manifest.json"}"#,
        )
        .unwrap();
        let file = root.join("bad-digest.sayit");
        let mut zip = zip::ZipWriter::new(fs::File::create(&file).unwrap());
        for name in [
            PACKAGE_DECLARATION_FILE,
            "manifest.json",
            "connector/index.js",
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&fs::read(source.join(name)).unwrap())
                .unwrap();
        }
        drop(zip.finish().unwrap());

        let err = match run_in_root(
            &root,
            Packages::Install {
                file: file.clone(),
                digest: "wrong-digest".into(),
                trust: "unsigned".into(),
                expected_id: Some(id.into()),
            },
            None,
        ) {
            Err(e) => e,
            Ok(_) => panic!("expected digest mismatch to fail"),
        };
        assert!(
            err.contains("已变化"),
            "校验失败应早于排空与加锁返回校验错误，而非锁忙：{err}"
        );
        assert_eq!(installed_identity(&root.join("plugins").join(id)).unwrap().1, "1.0.0");

        // 释放共享锁后，用正确 digest 走完整 run_in_root 安装流程应成功升级到 2.0.0
        drop(shared_lock);
        let PackageResult::Preview(preview) =
            run_in_root(&root, Packages::Inspect(file.clone()), None).unwrap()
        else {
            panic!("expected preview");
        };
        let PackageResult::Installed(list, errors) = run_in_root(
            &root,
            Packages::Install {
                file,
                digest: preview.digest,
                trust: preview.plugin.trust,
                expected_id: Some(id.into()),
            },
            None,
        )
        .unwrap()
        else {
            panic!("expected installed");
        };
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].version, "2.0.0");

        let _ = fs::remove_dir_all(&root);
    }
}
