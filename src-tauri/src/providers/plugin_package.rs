use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
#[cfg(not(sayit_sdk_host))]
use tauri::Emitter;
use uuid::Uuid;
use zip::ZipArchive;

#[cfg(not(sayit_sdk_host))]
use super::plugin::{plugin_staging_dir, plugins_dir, ModelPackManifest};
use super::plugin::{
    safe_model_file_path, validate_plugin_dir, PluginManifest, PluginSignatureManifest,
};

pub mod native;

const TRUST_FILE: &str = "trusted-plugin-keys.json";
pub const SAYIT_PACKAGE_EXTENSION: &str = "sayit";
const PACKAGE_DECLARATION_FILE: &str = "sayit-package.json";
const MAX_ARCHIVE_ENTRIES: usize = 256;
const MAX_ARCHIVE_UNCOMPRESSED_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SayItPackageDeclaration {
    format_version: u32,
    kind: String,
    entry: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub plugin_id: String,
    pub version: String,
    pub runtime_kind: String,
    pub trust: String,
    pub replaced_version: Option<String>,
}

#[derive(Clone, Debug)]
pub struct InstallTargetPeek {
    pub plugin_id: String,
    pub is_model_pack: bool,
}

/// 安装前轻量读取包目标 ID 与类型，决定需要释放的局部资源范围：
/// 在线 JS 插件不应终止运行中的本地 LLM 进程或清空本地 ASR 缓存。
pub fn peek_install_target(source: &Path) -> Option<InstallTargetPeek> {
    const MAX_PEEK_MANIFEST_BYTES: u64 = 1024 * 1024;
    let manifest: PluginManifest = if source.is_dir() {
        super::plugin::read_manifest(source).ok()?
    } else if source.is_file() {
        let file = std::fs::File::open(source).ok()?;
        let mut archive = ZipArchive::new(file).ok()?;
        let entry = archive.by_name("manifest.json").ok()?;
        if entry.size() > MAX_PEEK_MANIFEST_BYTES {
            return None;
        }
        let mut text = String::new();
        entry
            .take(MAX_PEEK_MANIFEST_BYTES)
            .read_to_string(&mut text)
            .ok()?;
        serde_json::from_str(&text).ok()?
    } else {
        return None;
    };
    Some(InstallTargetPeek {
        is_model_pack: manifest.runtime.kind == "model-pack",
        plugin_id: manifest.id,
    })
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackagePreview {
    pub source_path: String,
    pub plugin_id: String,
    pub package_kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub version: String,
    pub capabilities: Vec<String>,
    pub model_labels: Vec<String>,
    pub trust: String,
    pub signing_key_id: Option<String>,
    pub signing_key_fingerprint: Option<String>,
    /// 官方签名扩展插件声明复用的内置供应商 ID（如 `bailian`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_provider_id: Option<String>,
    /// 缺少的模型权重总字节数（非零表示仅清单包，安装后需联网下载或手动拷贝权重）；完整离线包或非模型包为 0。
    pub missing_weight_bytes: u64,
    /// 预览时包文件的大小和修改时间；安装时对不上说明文件在确认后被换过。
    pub archive_stamp: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct TrustedKeyFile {
    #[serde(default)]
    keys: HashMap<String, String>,
}

/// 官方发布者公钥随应用内置：官方模型包不需要用户逐个确认签名密钥。
/// 同名密钥以内置值为准，信任库文件里的记录不能覆盖它。
const OFFICIAL_SIGNING_KEYS: &[(&str, &str)] = &[(
    "henjicc-sayit-publisher-v1",
    "qsVqQy5sxJD6mWhifFug9+jApMdn0ifdecnLzJvRdfo=",
)];

#[cfg(not(sayit_sdk_host))]
pub fn load_trusted_keys(app: &tauri::AppHandle) -> Result<HashMap<String, String>, String> {
    read_trusted_keys(&crate::application::data_root::data_file(app, TRUST_FILE)?)
}

fn read_trusted_keys(path: &Path) -> Result<HashMap<String, String>, String> {
    let mut keys = if path.exists() {
        let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        serde_json::from_str::<TrustedKeyFile>(&text)
            .map(|file| file.keys)
            .map_err(|error| format!("插件信任库格式错误：{error}"))?
    } else {
        HashMap::new()
    };
    for (key_id, public_key) in OFFICIAL_SIGNING_KEYS {
        keys.insert((*key_id).into(), (*public_key).into());
    }
    Ok(keys)
}

/// 信任库文件只存用户确认过的密钥；内置密钥不落盘，轮换或撤销时随应用版本生效。
fn user_trusted_keys(keys: &HashMap<String, String>) -> HashMap<String, String> {
    keys.iter()
        .filter(|(key_id, _)| !OFFICIAL_SIGNING_KEYS.iter().any(|(official, _)| official == key_id))
        .map(|(key_id, public_key)| (key_id.clone(), public_key.clone()))
        .collect()
}

fn save_trusted_keys(path: &Path, keys: &HashMap<String, String>) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(&TrustedKeyFile {
        keys: user_trusted_keys(keys),
    })
    .map_err(|error| error.to_string())?;
    // 原来是「先删除旧文件再改名」：两步之间只要断电或进程被杀，信任库就整份消失，
    // 所有已签名插件同时失效，而且没有备份可恢复。复用 credential_vault 里已有的
    // 原子替换（Windows 走 MoveFileExW REPLACE_EXISTING|WRITE_THROUGH），旧文件在
    // 新文件完整落盘前始终有效。
    crate::providers::credential_vault::write_private_file_atomically(path, &bytes)
        .map_err(|error| format!("保存插件信任库失败：{error}"))
}

pub fn official_signing_keys() -> HashMap<String, String> {
    OFFICIAL_SIGNING_KEYS
        .iter()
        .map(|(key_id, public_key)| ((*key_id).into(), (*public_key).into()))
        .collect()
}

/// 仅当插件已通过签名校验且签名密钥精确命中内置官方发布者公钥时返回 `true`。
/// 用户手动信任的第三方公钥不享有内置供应商凭据复用权限。
pub fn is_official_signed(manifest: &PluginManifest, trust: &str) -> bool {
    if trust != "trusted" {
        return false;
    }
    let Some(signature) = &manifest.signature else {
        return false;
    };
    OFFICIAL_SIGNING_KEYS.iter().any(|(key_id, public_key)| {
        *key_id == signature.key_id.as_str() && *public_key == signature.public_key.as_str()
    })
}

fn public_key_fingerprint(public_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(public_key.trim().as_bytes());
    let digest = hasher.finalize();
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn sha256_file_direct(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn verify_installation(
    root: &Path,
    manifest: &PluginManifest,
    trusted: &HashMap<String, String>,
) -> Result<String, String> {
    ensure_no_native_files(root)?;
    let Some(integrity) = &manifest.integrity else {
        if manifest.signature.is_some() {
            return Err("签名插件必须提供 integrity 文件清单".into());
        }
        return Ok("unsigned".into());
    };
    if !integrity.algorithm.eq_ignore_ascii_case("sha256") {
        return Err(format!("不支持的完整性算法：{}", integrity.algorithm));
    }
    if integrity.files.is_empty() {
        return Err("integrity.files 不能为空".into());
    }
    let actual_files = package_files(root)?;
    let declared_files = integrity
        .files
        .keys()
        .cloned()
        .collect::<std::collections::HashSet<_>>();
    if actual_files != declared_files {
        let missing = actual_files
            .difference(&declared_files)
            .cloned()
            .collect::<Vec<_>>();
        let extra = declared_files
            .difference(&actual_files)
            .cloned()
            .collect::<Vec<_>>();
        return Err(format!(
            "完整性清单与插件文件不一致；未声明={missing:?}，不存在={extra:?}"
        ));
    }
    let use_direct_hash = manifest.runtime.kind != "model-pack";
    for (relative, expected) in &integrity.files {
        let path = safe_package_path(root, relative)?;
        if !path.is_file() {
            return Err(format!("完整性文件不存在：{relative}"));
        }
        let actual = if use_direct_hash {
            sha256_file_direct(&path)?
        } else {
            sha256_file(&path)?
        };
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            return Err(format!("插件文件哈希不匹配：{relative}"));
        }
    }
    let Some(signature) = &manifest.signature else {
        return Ok("integrity-only".into());
    };
    verify_signature(manifest, signature)?;
    match trusted.get(&signature.key_id) {
        Some(public_key) if public_key == &signature.public_key => Ok("trusted".into()),
        Some(_) => Err(format!(
            "签名密钥 ID「{}」与已信任公钥冲突，已拒绝加载或覆盖",
            signature.key_id
        )),
        None => Ok("signed-untrusted".into()),
    }
}

fn verify_signature(
    manifest: &PluginManifest,
    signature: &PluginSignatureManifest,
) -> Result<(), String> {
    if !signature.algorithm.eq_ignore_ascii_case("ed25519") {
        return Err(format!("不支持的签名算法：{}", signature.algorithm));
    }
    let public = STANDARD
        .decode(signature.public_key.trim())
        .map_err(|error| format!("插件公钥不是合法 Base64：{error}"))?;
    let public: [u8; 32] = public
        .try_into()
        .map_err(|_| "Ed25519 公钥必须为 32 字节".to_string())?;
    let key = VerifyingKey::from_bytes(&public).map_err(|error| error.to_string())?;
    let raw = STANDARD
        .decode(signature.value.trim())
        .map_err(|error| format!("插件签名不是合法 Base64：{error}"))?;
    let signature = Signature::from_slice(&raw).map_err(|error| error.to_string())?;
    key.verify_strict(&signing_payload(manifest), &signature)
        .map_err(|_| "插件签名验证失败".to_string())
}

pub fn signing_payload(manifest: &PluginManifest) -> Vec<u8> {
    let mut signable = manifest.clone();
    if let Some(signature) = signable.signature.as_mut() {
        signature.value.clear();
    }
    let mut payload = b"sayit-plugin-signature-v1\n".to_vec();
    let value = serde_json::to_value(&signable).expect("plugin manifest is serializable");
    let value = canonical_json_value(value);
    payload.extend(serde_json::to_vec(&value).expect("plugin manifest value is serializable"));
    payload
}

fn canonical_json_value(value: Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut entries = object.into_iter().collect::<Vec<_>>();
            entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, canonical_json_value(value)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(canonical_json_value).collect()),
        value => value,
    }
}

pub(crate) fn ensure_model_pack_installable(manifest: &PluginManifest) -> Result<(), String> {
    if super::plugin::is_superseded_ppocr(manifest) {
        return Err(
            "PP-OCRv6 Tiny 已随应用内置，无需安装此模型包；已安装的旧包可在「模型 › 本地模型」卸载。".into(),
        );
    }
    Ok(())
}

#[cfg(not(sayit_sdk_host))]
pub fn install_from_directory(
    app: &tauri::AppHandle,
    source: &Path,
    allow_unsigned: bool,
    trust_signing_key: bool,
) -> Result<InstallResult, String> {
    install_from_directory_inner(InstallHome::Desktop(app), source, allow_unsigned, trust_signing_key, false)
}

/// `take_source` 为真时安装源是本模块自己解包出来的暂存目录：直接挪过去用，不再复制和重复校验。
#[derive(Clone, Copy)]
enum InstallHome<'a> {
    #[cfg(not(sayit_sdk_host))]
    Desktop(&'a tauri::AppHandle),
    Native(&'a Path),
}

fn install_from_directory_inner(
    home: InstallHome<'_>,
    source: &Path,
    allow_unsigned: bool,
    trust_signing_key: bool,
    take_source: bool,
) -> Result<InstallResult, String> {
    let source = source
        .canonicalize()
        .map_err(|error| format!("插件目录不存在：{error}"))?;
    if !source.is_dir() {
        return Err("插件安装源必须是目录".into());
    }
    let manifest = validate_plugin_dir(&source)?;
    ensure_model_pack_installable(&manifest)?;
    ensure_no_native_files(&source)?;
    let trust_file = match home {
        #[cfg(not(sayit_sdk_host))]
        InstallHome::Desktop(app) => crate::application::data_root::data_file(app, TRUST_FILE)?,
        InstallHome::Native(root) => {
            if manifest.runtime.kind != "javascript" || manifest.model_pack.is_some() {
                return Err("请在本地模型页管理模型包".into());
            }
            root.join(TRUST_FILE)
        }
    };
    let mut trusted = read_trusted_keys(&trust_file)?;
    let trust = verify_installation(&source, &manifest, &trusted)?;
    if manifest.provider.credential_provider_id.is_some()
        && !is_official_signed(&manifest, &trust)
    {
        return Err("仅官方签名插件允许复用内置供应商密钥".into());
    }
    match trust.as_str() {
        "unsigned" | "integrity-only" if !allow_unsigned => {
            return Err("插件未签名；只有明确允许未签名插件后才能安装".into())
        }
        "signed-untrusted" if !trust_signing_key => {
            return Err("插件签名有效，但签名密钥尚未受信任".into())
        }
        "signed-untrusted" => {
            let signature = manifest.signature.as_ref().expect("signature checked");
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
            #[cfg(not(sayit_sdk_host))]
            if matches!(home, InstallHome::Desktop(_)) {
                save_trusted_keys(&trust_file, &trusted)?;
            }
        }
        _ => {}
    }

    let (plugins, staging) = match home {
        #[cfg(not(sayit_sdk_host))]
        InstallHome::Desktop(app) => (plugins_dir(app)?, plugin_staging_dir(app)?),
        InstallHome::Native(root) => (root.join("plugins"), root.join("plugin-staging")),
    };
    let target = plugins.join(&manifest.id);
    let stage = staging.join(format!(".install-{}-{}", manifest.id, Uuid::new_v4()));
    let staged_manifest = if take_source {
        std::fs::rename(&source, &stage).map_err(|error| error.to_string())?;
        manifest.clone()
    } else {
        if let Err(error) = copy_directory(&source, &stage) {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(error);
        }
        match validate_plugin_dir(&stage).and_then(|manifest| {
            let staged_trust = verify_installation(&stage, &manifest, &trusted)?;
            if manifest.provider.credential_provider_id.is_some()
                && !is_official_signed(&manifest, &staged_trust)
            {
                return Err("仅官方签名插件允许复用内置供应商密钥".into());
            }
            Ok(manifest)
        }) {
            Ok(manifest) => manifest,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&stage);
                return Err(error);
            }
        }
    };

    let mut displaced = None;
    let replaced_version = if target.exists() {
        let (current_id, current_version) = installed_identity(&target)?;
        if current_id != manifest.id {
            return Err("已安装插件目录与新插件 ID 不一致".into());
        }
        let temporary = staging.join(format!(".replace-{}-{}", manifest.id, Uuid::new_v4()));
        std::fs::rename(&target, &temporary).map_err(|error| error.to_string())?;
        displaced = Some(temporary);
        Some(current_version)
    } else {
        None
    };
    if let Err(error) = std::fs::rename(&stage, &target) {
        let _ = std::fs::remove_dir_all(&stage);
        if let Some(previous) = displaced {
            let _ = std::fs::rename(previous, &target);
        }
        return Err(format!("启用新插件失败：{error}"));
    }
    #[cfg(not(sayit_sdk_host))]
    if let (InstallHome::Desktop(app), Some(pack)) = (home, &staged_manifest.model_pack) {
        if let Err(error) = install_model_files(app, &target, &staged_manifest.id, pack) {
            let _ = std::fs::remove_dir_all(&target);
            if let Some(previous) = displaced.as_ref() {
                let _ = std::fs::rename(previous, &target);
            }
            return Err(error);
        }
    }
    if matches!(home, InstallHome::Native(_)) && trust == "signed-untrusted" {
        if let Err(error) = save_trusted_keys(&trust_file, &trusted) {
            std::fs::rename(&target, &stage).map_err(|e|format!("{error}，撤回新插件失败：{e}"))?;
            if let Some(previous) = displaced.as_ref() {
                std::fs::rename(previous, &target).map_err(|e|format!("{error}，恢复旧版本失败：{e}"))?;
            }
            std::fs::remove_dir_all(&stage).map_err(|e|format!("{error}，清理暂存文件失败：{e}"))?;
            return Err(error);
        }
    }
    if let Some(previous) = displaced {
        std::fs::remove_dir_all(previous).map_err(|error| error.to_string())?;
    }
    Ok(InstallResult {
        plugin_id: manifest.id,
        version: manifest.version,
        runtime_kind: staged_manifest.runtime.kind.clone(),
        trust: if staged_manifest.runtime.kind == "model-pack" {
            verify_installed_model_pack(&target, &staged_manifest, &trusted)?
        } else {
            verify_installation(&target, &staged_manifest, &trusted)?
        },
        replaced_version,
    })
}

#[cfg(not(sayit_sdk_host))]
fn verify_official_archive(
    app: &tauri::AppHandle,
    source: &Path,
    expected_kind: &str,
    label: &str,
    expected_id: &str,
    expected_version: &str,
) -> Result<(), String> {
    let source = source
        .canonicalize()
        .map_err(|error| format!("{label}不存在：{error}"))?;
    let extracted = plugin_staging_dir(app)?.join(format!(".official-check-{}", Uuid::new_v4()));
    let result = (|| {
        extract_archive(&source, &extracted, Some(app), false)?;
        let declaration = read_package_declaration(&extracted)?;
        if declaration.kind != expected_kind {
            return Err(format!(
                "{label}声明类型非法（期望 {expected_kind}，实际 {}）",
                declaration.kind
            ));
        }
        let manifest = validate_plugin_dir(&extracted)?;
        validate_declared_package_kind(&declaration, &manifest)?;
        if manifest.id != expected_id || manifest.version != expected_version {
            return Err(format!(
                "{label}清单与目录不匹配：期望 {expected_id}@{expected_version}，实际 {}@{}",
                manifest.id, manifest.version
            ));
        }
        let official_keys = official_signing_keys();
        let trust = verify_installation(&extracted, &manifest, &official_keys)?;
        if trust != "trusted" {
            return Err(format!(
                "{label}必须由官方内置公钥签名验证通过（当前状态：{trust}）"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&extracted);
    result
}

#[cfg(not(sayit_sdk_host))]
pub fn verify_official_model_pack_archive(
    app: &tauri::AppHandle,
    source: &Path,
    expected_id: &str,
    expected_version: &str,
) -> Result<(), String> {
    verify_official_archive(
        app,
        source,
        "model-pack",
        "官方模型包",
        expected_id,
        expected_version,
    )
}

#[cfg(not(sayit_sdk_host))]
pub fn verify_official_provider_plugin_archive(
    app: &tauri::AppHandle,
    source: &Path,
    expected_id: &str,
    expected_version: &str,
) -> Result<(), String> {
    verify_official_archive(
        app,
        source,
        "provider-plugin",
        "官方插件包",
        expected_id,
        expected_version,
    )
}

#[cfg(not(sayit_sdk_host))]
pub fn install_from_path(
    app: &tauri::AppHandle,
    source: &Path,
    expected_archive_stamp: Option<&str>,
    allow_unsigned: bool,
    trust_signing_key: bool,
) -> Result<InstallResult, String> {
    let source = source
        .canonicalize()
        .map_err(|error| format!("插件包不存在：{error}"))?;
    if source.is_dir() {
        return install_from_directory(app, &source, allow_unsigned, trust_signing_key);
    }
    if !source.is_file()
        || !source
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(SAYIT_PACKAGE_EXTENSION))
    {
        return Err(format!(
            "请选择 .{SAYIT_PACKAGE_EXTENSION} 说吧包或开发目录"
        ));
    }
    if expected_archive_stamp.is_some_and(|expected| archive_stamp(&source).as_deref() != Ok(expected)) {
        return Err("说吧包在预览后已发生变化，请重新打开并确认".into());
    }
    let extracted = plugin_staging_dir(app)?.join(format!(".archive-{}", Uuid::new_v4()));
    let result = extract_archive(&source, &extracted, Some(app), false)
        .and_then(|_| dispatch_sayit_package(&extracted, app, allow_unsigned, trust_signing_key));
    let _ = std::fs::remove_dir_all(&extracted);
    result
}

/// 包文件的大小加修改时间。只用来发现「预览确认之后文件被换了」，包的内容由安装时的完整性清单和签名把关。
fn archive_stamp(source: &Path) -> Result<String, String> {
    let metadata = std::fs::metadata(source).map_err(|error| error.to_string())?;
    let modified = metadata
        .modified()
        .map_err(|error| error.to_string())?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?;
    Ok(format!("{}-{}", metadata.len(), modified.as_nanos()))
}

#[cfg(not(sayit_sdk_host))]
pub fn preview_from_path(app: &tauri::AppHandle, source: &Path) -> Result<PackagePreview, String> {
    let source = source
        .canonicalize()
        .map_err(|error| format!("插件包不存在：{error}"))?;
    if !source.is_file()
        || !source
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(SAYIT_PACKAGE_EXTENSION))
    {
        return Err(format!("请选择 .{SAYIT_PACKAGE_EXTENSION} 说吧包"));
    }
    let extracted = plugin_staging_dir(app)?.join(format!(".preview-{}", Uuid::new_v4()));
    let archive_stamp = archive_stamp(&source)?;
    let result = (|| {
        let extracted_archive =
            extract_archive_capped(&source, &extracted, None, MAX_PREVIEW_UNCOMPRESSED_BYTES, true)?;
        let declaration = read_package_declaration(&extracted)?;
        let trusted = load_trusted_keys(app)?;
        // 预览只为了告诉用户「这是什么、谁签的」。带权重的模型包不为此解出几个 GB 再逐个算哈希：
        // 清单和签名足够回答，文件内容在安装时对照清单校验。
        let (manifest, trust) = if extracted_archive.skipped_large_files {
            let manifest = super::plugin::read_manifest(&extracted)?;
            super::plugin::validate_id("插件", &manifest.id)?;
            let trust = installed_trust(&manifest, &trusted)?;
            (manifest, trust)
        } else {
            let manifest = validate_plugin_dir(&extracted)?;
            let trust = verify_installation(&extracted, &manifest, &trusted)?;
            (manifest, trust)
        };
        ensure_model_pack_installable(&manifest)?;
        validate_declared_package_kind(&declaration, &manifest)?;
        let mut capabilities = manifest.provider.capabilities.clone();
        capabilities.sort();
        capabilities.dedup();
        let credential_provider_id = is_official_signed(&manifest, &trust)
            .then(|| manifest.provider.credential_provider_id.clone())
            .flatten();
        let existing_model_dir = (manifest.runtime.kind == "model-pack")
            .then(|| {
                crate::application::data_root::data_root(app)
                    .ok()
                    .map(|root| root.join("models").join(&manifest.id))
            })
            .flatten();
        let missing_weight_bytes = missing_model_pack_weight_bytes(
            &extracted_archive.file_entries,
            &manifest,
            existing_model_dir.as_deref(),
        );
        Ok(PackagePreview {
            source_path: source.to_string_lossy().into_owned(),
            plugin_id: manifest.id,
            package_kind: declaration.kind,
            name: manifest.name,
            description: manifest
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            version: manifest.version,
            capabilities,
            model_labels: manifest
                .models
                .into_iter()
                .map(|model| model.label().to_string())
                .collect(),
            trust,
            signing_key_id: manifest.signature.as_ref().map(|signature| signature.key_id.clone()),
            signing_key_fingerprint: manifest
                .signature
                .as_ref()
                .map(|signature| public_key_fingerprint(&signature.public_key)),
            credential_provider_id,
            missing_weight_bytes,
            archive_stamp,
        })
    })();
    let _ = std::fs::remove_dir_all(&extracted);
    result
}

/// 统计模型包清单声明但既未打进 `.sayit` 压缩包、本机模型目录里也未通过校验的权重字节数。
fn missing_model_pack_weight_bytes(
    archive_entries: &std::collections::HashSet<String>,
    manifest: &PluginManifest,
    existing_model_dir: Option<&Path>,
) -> u64 {
    if manifest.runtime.kind != "model-pack" {
        return 0;
    }
    let Some(pack) = manifest.model_pack.as_ref() else {
        return 0;
    };
    let mut missing = 0_u64;
    for file in &pack.files {
        let Ok(relative) = safe_model_file_path(&file.path) else {
            continue;
        };
        let key = relative.to_string_lossy().replace('\\', "/");
        if archive_entries.contains(&key) {
            continue;
        }
        if existing_model_dir.is_some_and(|dir| {
            let existing = dir.join(&relative);
            existing.is_file() && super::model_download::verify_model_file(&existing, file).is_ok()
        }) {
            continue;
        }
        missing = missing.saturating_add(file.size_bytes);
    }
    missing
}

#[cfg(not(sayit_sdk_host))]
fn dispatch_sayit_package(
    root: &Path,
    app: &tauri::AppHandle,
    allow_unsigned: bool,
    trust_signing_key: bool,
) -> Result<InstallResult, String> {
    let declaration = read_package_declaration(root)?;
    let manifest = validate_plugin_dir(root)?;
    validate_declared_package_kind(&declaration, &manifest)?;
    install_from_directory_inner(InstallHome::Desktop(app), root, allow_unsigned, trust_signing_key, true)
}

fn read_package_declaration(root: &Path) -> Result<SayItPackageDeclaration, String> {
    let declaration_path = root.join(PACKAGE_DECLARATION_FILE);
    let declaration_text = std::fs::read_to_string(&declaration_path)
        .map_err(|_| format!("说吧包缺少 {PACKAGE_DECLARATION_FILE}"))?;
    let declaration: SayItPackageDeclaration = serde_json::from_str(&declaration_text)
        .map_err(|error| format!("说吧包声明格式错误：{error}"))?;
    if declaration.format_version != 1 {
        return Err(format!(
            "不支持的说吧包格式版本：{}",
            declaration.format_version
        ));
    }
    if declaration.entry != "manifest.json" {
        return Err("说吧包入口必须是 manifest.json".into());
    }
    if !matches!(declaration.kind.as_str(), "provider-plugin" | "model-pack") {
        return Err(format!("当前版本不支持的说吧包类型：{}", declaration.kind));
    }
    Ok(declaration)
}

fn validate_declared_package_kind(
    declaration: &SayItPackageDeclaration,
    manifest: &PluginManifest,
) -> Result<(), String> {
    let expected = if manifest.runtime.kind == "model-pack" {
        "model-pack"
    } else {
        "provider-plugin"
    };
    if declaration.kind != expected {
        return Err(format!(
            "说吧包声明类型 {} 与 manifest 运行时 {} 不一致",
            declaration.kind, manifest.runtime.kind
        ));
    }
    Ok(())
}

/// 预览时超过这个大小的条目不解出来（模型权重）；清单、声明和插件脚本都远小于它。
const PREVIEW_ENTRY_BYTES: u64 = 8 * 1024 * 1024;
/// 预览阶段（用户尚未确认安装）限制解包写入总大小，防止恶意包在预览时写入数百 MB~2 GB 临时文件。
const MAX_PREVIEW_UNCOMPRESSED_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug)]
struct ExtractedArchive {
    skipped_large_files: bool,
    file_entries: std::collections::HashSet<String>,
}

/// 返回解包摘要（是否有条目因 `skip_large_files` 被跳过，以及压缩包内全部非目录文件条目）。
#[cfg(not(sayit_sdk_host))]
fn extract_archive(
    archive_path: &Path,
    destination: &Path,
    app: Option<&tauri::AppHandle>,
    skip_large_files: bool,
) -> Result<ExtractedArchive, String> {
    extract_archive_capped(
        archive_path,
        destination,
        app,
        MAX_ARCHIVE_UNCOMPRESSED_BYTES,
        skip_large_files,
    )
}

/// 解包实现。上限做成参数而不是直接读常量，测试才能用一个小额度真实跑到写入上限
/// 那条分支上——4 GB 的用例没法在测试里跑。
#[cfg(not(sayit_sdk_host))]
fn extract_archive_capped(
    archive_path: &Path,
    destination: &Path,
    app: Option<&tauri::AppHandle>,
    max_uncompressed_bytes: u64,
    skip_large_files: bool,
) -> Result<ExtractedArchive, String> {
    let mut emit_cb = |extracted_bytes: u64, total_bytes: u64| {
        if let Some(app) = app {
            let _ = app.emit(
                "plugin-install-progress",
                serde_json::json!({
                    "sourcePath": archive_path.to_string_lossy(),
                    "extractedBytes": extracted_bytes,
                    "totalBytes": total_bytes
                }),
            );
        }
    };
    let on_progress: Option<&mut dyn FnMut(u64, u64)> = app.map(|_| &mut emit_cb as &mut dyn FnMut(u64, u64));
    extract_archive_capped_core(
        archive_path,
        destination,
        max_uncompressed_bytes,
        skip_large_files,
        on_progress,
    )
}

fn extract_archive_capped_core(
    archive_path: &Path,
    destination: &Path,
    max_uncompressed_bytes: u64,
    skip_large_files: bool,
    mut on_progress: Option<&mut dyn FnMut(u64, u64)>,
) -> Result<ExtractedArchive, String> {
    let file = std::fs::File::open(archive_path).map_err(|error| error.to_string())?;
    let mut archive =
        ZipArchive::new(file).map_err(|error| format!("插件包不是有效 ZIP：{error}"))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(format!("插件包文件数量超过上限：{MAX_ARCHIVE_ENTRIES}"));
    }
    let declared_size = (0..archive.len()).try_fold(0_u64, |total, index| {
        let entry = archive.by_index(index).map_err(|error| error.to_string())?;
        total
            .checked_add(entry.size())
            .ok_or_else(|| "插件包解压大小溢出".to_string())
    })?;
    if !skip_large_files && declared_size > max_uncompressed_bytes {
        return Err("说吧包解压后超过 4 GB 上限".into());
    }
    if skip_large_files && declared_size > MAX_ARCHIVE_UNCOMPRESSED_BYTES {
        return Err("说吧包解压后超过 4 GB 上限".into());
    }
    std::fs::create_dir_all(destination).map_err(|error| error.to_string())?;
    let mut paths = std::collections::HashSet::new();
    let mut file_entries = std::collections::HashSet::new();
    let mut extracted_bytes = 0_u64;
    let mut skipped = false;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        if entry.is_symlink() {
            return Err("插件包不能包含符号链接".into());
        }
        let relative = entry
            .enclosed_name()
            .ok_or_else(|| "插件包包含越界路径".to_string())?;
        if relative.as_os_str().is_empty() {
            return Err("插件包包含空路径".into());
        }
        let key = relative.to_string_lossy().replace('\\', "/");
        if !paths.insert(key.to_ascii_lowercase()) {
            return Err("插件包包含重复路径（含大小写冲突）".into());
        }
        let target = destination.join(&relative);
        if entry.is_dir() {
            std::fs::create_dir_all(target).map_err(|error| error.to_string())?;
            continue;
        }
        file_entries.insert(key.clone());
        let parent = target.parent().ok_or("插件包文件路径无效")?;
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        reject_native_extension(&relative)?;
        if skip_large_files && entry.size() > PREVIEW_ENTRY_BYTES {
            skipped = true;
            continue;
        }
        let mut prefix = [0_u8; 4];
        let prefix_len = entry.read(&mut prefix).map_err(|error| error.to_string())?;
        reject_native_magic(&prefix[..prefix_len], &key)?;
        let mut output = std::fs::File::create(&target).map_err(|error| error.to_string())?;
        output
            .write_all(&prefix[..prefix_len])
            .map_err(|error| error.to_string())?;
        // 边写边算哈希，写完记下来：之后对照完整性清单时不用把几个 GB 再读一遍。
        let mut hasher = Sha256::new();
        hasher.update(&prefix[..prefix_len]);
        // 上面的 4 GB 预检查的是**中央目录里自报的** entry.size()，构造一个 zip
        // 炸弹只要把它填小即可（deflate 压缩比可达 1032:1）。所以真正的写入循环必须
        // 自己数字节：既比对单条目的声明大小，也累计校验整包上限，超出立即中止。
        // 这段解包发生在「预览」阶段、用户点安装之前，而且无法中断。
        let declared_entry_size = entry.size();
        let mut entry_bytes = prefix_len as u64;
        let mut buffer = vec![0_u8; 1024 * 1024];
        loop {
            let count = entry.read(&mut buffer).map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            entry_bytes = entry_bytes.saturating_add(count as u64);
            extracted_bytes = extracted_bytes.saturating_add(count as u64);
            if entry_bytes > declared_entry_size {
                return Err(format!("插件包条目 {key} 的实际大小与清单声明不符"));
            }
            if extracted_bytes > max_uncompressed_bytes {
                return Err(if max_uncompressed_bytes == MAX_ARCHIVE_UNCOMPRESSED_BYTES {
                    "说吧包解压后超过 4 GB 上限".into()
                } else {
                    format!(
                        "说吧包解压后超过 {} MB 预览上限",
                        max_uncompressed_bytes / (1024 * 1024)
                    )
                });
            }
            output
                .write_all(&buffer[..count])
                .map_err(|error| error.to_string())?;
            hasher.update(&buffer[..count]);
            if let Some(cb) = on_progress.as_deref_mut() {
                cb(extracted_bytes, declared_size);
            }
        }
        output.flush().map_err(|error| error.to_string())?;
        drop(output);
        super::model_download::record_sha256(&target, format!("{:x}", hasher.finalize()));
    }
    if let Some(cb) = on_progress.as_deref_mut() {
        cb(declared_size, declared_size);
    }
    Ok(ExtractedArchive {
        skipped_large_files: skipped,
        file_entries,
    })
}

#[cfg(not(sayit_sdk_host))]
pub fn uninstall(app: &tauri::AppHandle, plugin_id: &str) -> Result<(), String> {
    remove_plugin_dir(&plugins_dir(app)?, plugin_id, None)?;
    remove_extra_files(app, plugin_id)
}

fn remove_plugin_dir(plugins: &Path, plugin_id: &str, expected_version: Option<&str>) -> Result<(), String> {
    super::plugin::validate_id("插件", plugin_id)?;
    let target = plugins.join(plugin_id);
    if !target.is_dir() {
        return Err(format!("插件 {plugin_id} 不存在"));
    }
    let (installed_id, version) = installed_identity(&target)?;
    if expected_version.is_some_and(|v| v != version) {
        return Err("插件版本已变化，请重新扫描后确认".into());
    }
    if installed_id != plugin_id {
        return Err("已安装插件目录与插件 ID 不一致".into());
    }
    std::fs::remove_dir_all(&target).map_err(|error| error.to_string())?;

    Ok(())
}

#[cfg(not(sayit_sdk_host))]
fn remove_extra_files(app: &tauri::AppHandle, plugin_id: &str) -> Result<(), String> {
    let model_dir = super::model_download::models_dir(app)?.join(plugin_id);
    if model_dir.exists() {
        std::fs::remove_dir_all(model_dir).map_err(|error| error.to_string())?;
    }

    let data_dir = crate::application::data_root::data_root(app)?
        .join("plugin-data")
        .join(plugin_id);
    if data_dir.exists() {
        std::fs::remove_dir_all(data_dir).map_err(|error| error.to_string())?;
    }

    let webview_data_dir = crate::application::data_root::data_root(app)?
        .join("plugin-webviews")
        .join(plugin_id);
    if webview_data_dir.exists() {
        std::fs::remove_dir_all(webview_data_dir).map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub fn installed_trust(
    manifest: &PluginManifest,
    trusted: &HashMap<String, String>,
) -> Result<String, String> {
    let Some(integrity) = &manifest.integrity else {
        if manifest.signature.is_some() {
            return Err("签名插件必须提供 integrity 文件清单".into());
        }
        return Ok("unsigned".into());
    };
    if !integrity.algorithm.eq_ignore_ascii_case("sha256") || integrity.files.is_empty() {
        return Err("模型包 integrity 必须使用 sha256 且文件清单不能为空".into());
    }
    let Some(signature) = &manifest.signature else {
        return Ok("integrity-only".into());
    };
    verify_signature(manifest, signature)?;
    match trusted.get(&signature.key_id) {
        Some(public_key) if public_key == &signature.public_key => Ok("trusted".into()),
        Some(_) => Err(format!("签名密钥 {} 与本机已信任公钥不一致", signature.key_id)),
        None => Ok("signed-untrusted".into()),
    }
}

pub fn verify_installed_model_pack(
    plugin_root: &Path,
    manifest: &PluginManifest,
    trusted: &HashMap<String, String>,
) -> Result<String, String> {
    ensure_no_native_files(plugin_root)?;
    let trust = installed_trust(manifest, trusted)?;
    let integrity = manifest.integrity.as_ref();
    if let Some(integrity) = integrity {
        let declared_models = manifest
            .model_pack
            .as_ref()
            .map(|pack| {
                pack.files
                    .iter()
                    .map(|file| file.path.as_str())
                    .collect::<std::collections::HashSet<_>>()
            })
            .unwrap_or_default();
        let model_root = plugin_root
            .parent()
            .and_then(Path::parent)
            .unwrap_or(plugin_root)
            .join("models")
            .join(&manifest.id);
        for (relative, expected) in &integrity.files {
            let plugin_path = safe_package_path(plugin_root, relative)?;
            let path = if plugin_path.is_file() {
                plugin_path
            } else if declared_models.contains(relative.as_str()) {
                model_root.join(safe_model_file_path(relative)?)
            } else {
                return Err(format!("已安装模型包完整性文件不存在：{relative}"));
            };
            let actual = sha256_file(&path)?;
            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(format!("已安装模型包文件哈希不匹配：{relative}"));
            }
        }
        for actual in package_files(plugin_root)? {
            if !integrity.files.contains_key(&actual) {
                return Err(format!("已安装模型包包含未声明文件：{actual}"));
            }
        }
    }
    if let Some(pack) = &manifest.model_pack {
        for file in &pack.files {
            let path =
                model_root_for(plugin_root, &manifest.id).join(safe_model_file_path(&file.path)?);
            if path.exists() {
                super::model_download::verify_model_file(&path, file)?;
            } else if file.download.is_none() {
                return Err(format!("已安装模型文件不存在：{}", file.path));
            }
        }
    }
    Ok(trust)
}

fn model_root_for(plugin_root: &Path, plugin_id: &str) -> PathBuf {
    plugin_root
        .parent()
        .and_then(Path::parent)
        .unwrap_or(plugin_root)
        .join("models")
        .join(plugin_id)
}

#[cfg(not(sayit_sdk_host))]
fn install_model_files(
    app: &tauri::AppHandle,
    plugin_root: &Path,
    plugin_id: &str,
    pack: &ModelPackManifest,
) -> Result<(), String> {
    let models = super::model_download::models_dir(app)?;
    let target = models.join(plugin_id);
    let stage = models.join(format!(".install-{plugin_id}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&stage).map_err(|error| error.to_string())?;
    let prepared = (|| {
        for file in &pack.files {
            let relative = safe_model_file_path(&file.path)?;
            let embedded = plugin_root.join(&relative);
            let destination = stage.join(&relative);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            if embedded.is_file() {
                super::model_download::verify_model_file(&embedded, file)?;
                std::fs::rename(&embedded, &destination).map_err(|error| error.to_string())?;
            } else {
                let existing = target.join(&relative);
                if existing.is_file()
                    && super::model_download::verify_model_file(&existing, file).is_ok()
                {
                    std::fs::copy(existing, destination).map_err(|error| error.to_string())?;
                }
            }
        }
        Ok::<(), String>(())
    })();
    if let Err(error) = prepared {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(error);
    }
    let displaced = if target.exists() {
        let previous = models.join(format!(".replace-{plugin_id}-{}", Uuid::new_v4()));
        std::fs::rename(&target, &previous).map_err(|error| error.to_string())?;
        Some(previous)
    } else {
        None
    };
    if let Err(error) = std::fs::rename(&stage, &target) {
        let _ = std::fs::remove_dir_all(&stage);
        if let Some(previous) = &displaced {
            let _ = std::fs::rename(previous, &target);
        }
        return Err(error.to_string());
    }
    if let Some(previous) = displaced {
        std::fs::remove_dir_all(previous).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn installed_identity(root: &Path) -> Result<(String, String), String> {
    let value: Value = serde_json::from_slice(
        &std::fs::read(root.join("manifest.json")).map_err(|error| error.to_string())?,
    )
    .map_err(|error| format!("已安装插件清单损坏：{error}"))?;
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .ok_or("已安装插件缺少 id")?;
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .ok_or("已安装插件缺少 version")?;
    Ok((id.to_string(), version.to_string()))
}

fn safe_package_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let relative = Path::new(relative);
    if relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(format!("完整性文件路径越界：{}", relative.display()));
    }
    Ok(root.join(relative))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    super::model_download::sha256_of(path)
}

fn ensure_no_native_files(root: &Path) -> Result<(), String> {
    fn visit(root: &Path, directory: &Path) -> Result<(), String> {
        for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_symlink() {
                return Err(format!(
                    "插件包不能包含符号链接：{}",
                    entry.path().display()
                ));
            }
            if kind.is_dir() {
                visit(root, &entry.path())?;
                continue;
            }
            if kind.is_file() {
                let path = entry.path();
                let relative = path.strip_prefix(root).map_err(|error| error.to_string())?;
                reject_native_extension(relative)?;
                let mut file =
                    std::fs::File::open(entry.path()).map_err(|error| error.to_string())?;
                let mut prefix = [0_u8; 4];
                let size = file.read(&mut prefix).map_err(|error| error.to_string())?;
                reject_native_magic(&prefix[..size], &relative.to_string_lossy())?;
            }
        }
        Ok(())
    }
    visit(root, root)
}

fn reject_native_extension(path: &Path) -> Result<(), String> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(
        extension.as_str(),
        "exe" | "dll" | "so" | "dylib" | "com" | "scr" | "msi" | "node"
    ) {
        return Err(format!(
            ".sayit 不能包含原生可执行文件或动态库：{}",
            path.display()
        ));
    }
    Ok(())
}

fn reject_native_magic(prefix: &[u8], path: &str) -> Result<(), String> {
    let is_pe = prefix.starts_with(b"MZ");
    let is_elf = prefix.starts_with(b"\x7fELF");
    let is_macho = matches!(
        prefix,
        [0xfe, 0xed, 0xfa, 0xce, ..]
            | [0xce, 0xfa, 0xed, 0xfe, ..]
            | [0xfe, 0xed, 0xfa, 0xcf, ..]
            | [0xcf, 0xfa, 0xed, 0xfe, ..]
            | [0xca, 0xfe, 0xba, 0xbe, ..]
            | [0xbe, 0xba, 0xfe, 0xca, ..]
    );
    if is_pe || is_elf || is_macho {
        return Err(format!(".sayit 检测到原生二进制文件：{path}"));
    }
    Ok(())
}

fn package_files(root: &Path) -> Result<std::collections::HashSet<String>, String> {
    fn visit(
        root: &Path,
        directory: &Path,
        files: &mut std::collections::HashSet<String>,
    ) -> Result<(), String> {
        for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let kind = entry.file_type().map_err(|error| error.to_string())?;
            if kind.is_symlink() {
                return Err(format!(
                    "插件包不能包含符号链接：{}",
                    entry.path().display()
                ));
            }
            if kind.is_dir() {
                visit(root, &entry.path(), files)?;
            } else if kind.is_file() {
                let relative = entry
                    .path()
                    .strip_prefix(root)
                    .map_err(|error| error.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                if relative != "manifest.json" {
                    files.insert(relative);
                }
            }
        }
        Ok(())
    }
    let mut files = std::collections::HashSet::new();
    visit(root, root, &mut files)?;
    Ok(files)
}

fn copy_directory(source: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(source).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_symlink() {
            return Err(format!(
                "插件包不能包含符号链接：{}",
                entry.path().display()
            ));
        }
        let destination = target.join(entry.file_name());
        if kind.is_dir() {
            copy_directory(&entry.path(), &destination)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), destination).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[cfg(all(test, not(sayit_sdk_host)))]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use zip::{write::SimpleFileOptions, ZipWriter};

    #[test]
    fn official_keys_are_never_persisted_to_trust_file() {
        let mut keys = HashMap::new();
        keys.insert("third-party".to_string(), "abc".to_string());
        for (key_id, public_key) in OFFICIAL_SIGNING_KEYS {
            keys.insert((*key_id).into(), (*public_key).into());
        }
        let persisted = user_trusted_keys(&keys);
        assert_eq!(persisted.len(), 1);
        assert_eq!(persisted["third-party"], "abc");
    }

    #[test]
    fn archive_stamp_changes_when_the_previewed_package_is_replaced() {
        let root = std::env::temp_dir().join(format!("sayit-package-stamp-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let package = root.join("plugin.sayit");
        std::fs::write(&package, b"previewed").unwrap();
        let previewed = archive_stamp(&package).unwrap();
        assert_eq!(archive_stamp(&package).unwrap(), previewed);

        std::fs::write(&package, b"changed").unwrap();
        assert_ne!(archive_stamp(&package).unwrap(), previewed);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(not(sayit_sdk_host))]
    #[test]
    fn rejects_native_executable_in_archive() {
        let root = std::env::temp_dir().join(format!("sayit-plugin-archive-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let archive_path = root.join("plugin.sayit");
        let mut writer = ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        writer
            .start_file(PACKAGE_DECLARATION_FILE, SimpleFileOptions::default())
            .unwrap();
        writer
            .write_all(br#"{"formatVersion":1,"kind":"provider-plugin","entry":"manifest.json"}"#)
            .unwrap();
        writer
            .start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"{}").unwrap();
        writer
            .start_file("bin/connector.exe", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"connector").unwrap();
        writer.finish().unwrap();
        let extracted = root.join("extracted");
        assert!(extract_archive(&archive_path, &extracted, None, false).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// 信任库原来是「先 `remove_file` 再 `rename`」：两步之间断电或进程被杀就整份
    /// 消失，所有已签名插件同时失效，而且没有 `.bak` 可恢复。原子替换必须保证
    /// 替换失败时旧文件原样还在，且不留临时残骸。
    #[test]
    fn trusted_key_store_survives_a_failed_replace() {
        use crate::providers::credential_vault::{fail_next_replace, write_private_file_atomically};

        let root = std::env::temp_dir().join(format!("sayit-trust-atomic-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(TRUST_FILE);
        let original = serde_json::to_vec_pretty(&TrustedKeyFile {
            keys: HashMap::from([("key-1".to_string(), "pubkey".to_string())]),
        })
        .unwrap();
        write_private_file_atomically(&path, &original).unwrap();

        fail_next_replace(&path);
        write_private_file_atomically(&path, br#"{"keys":{}}"#)
            .expect_err("注入的替换失败必须向上报错");

        assert_eq!(
            std::fs::read(&path).unwrap(),
            original,
            "替换失败后旧信任库必须原封不动"
        );
        assert_eq!(
            std::fs::read_dir(&root).unwrap().count(),
            1,
            "替换失败后不应留下临时文件"
        );

        // 确认 save_trusted_keys 走的就是这条原子路径，而不是又退回先删后改名。
        // 归一化行尾：按 core.autocrlf 检出时工作区是 CRLF，含 \n 的切片会失配。
        let source = include_str!("plugin_package.rs").replace("\r\n", "\n");
        let body = &source[source
            .find("fn save_trusted_keys")
            .expect("save_trusted_keys 必须仍然存在")..];
        let body = &body[..body.find("\n}\n").expect("函数体未闭合")];
        assert!(
            body.contains("write_private_file_atomically"),
            "信任库必须用原子替换写入"
        );
        assert!(
            !body.contains("remove_file("),
            "信任库不得先删除旧文件再改名"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    /// 构造一枚真正的 zip 炸弹：中央目录自报 1 KiB，实际解出 ~977 KiB。
    ///
    /// 4 GB 预检查只看 `entry.size()`，也就是攻击者自己填的数字，所以必须由写入
    /// 循环自己数字节。这段解包发生在**预览**阶段、用户点安装之前且无法中断，
    /// 没有写入上限就意味着拖进一个 .sayit 就能写满磁盘。
    #[cfg(not(sayit_sdk_host))]
    #[test]
    fn extraction_stops_when_real_bytes_exceed_the_declared_size() {
        const REAL_SIZE: usize = 999_983;
        const FAKE_SIZE: u32 = 1_024;

        let root = std::env::temp_dir().join(format!("sayit-zip-bomb-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let archive_path = root.join("bomb.sayit");
        let mut writer = ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        writer
            .start_file(
                "payload.bin",
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        // 全 0 的内容压缩比极高，成品包只有几百字节。
        writer.write_all(&vec![0_u8; REAL_SIZE]).unwrap();
        writer.finish().unwrap();

        // 把本地头与中央目录里声明的解压大小改小，模拟被篡改的清单。
        let mut bytes = std::fs::read(&archive_path).unwrap();
        let truth = (REAL_SIZE as u32).to_le_bytes();
        let lie = FAKE_SIZE.to_le_bytes();
        let mut patched = 0;
        let mut cursor = 0;
        while cursor + 4 <= bytes.len() {
            if bytes[cursor..cursor + 4] == truth {
                bytes[cursor..cursor + 4].copy_from_slice(&lie);
                patched += 1;
                cursor += 4;
            } else {
                cursor += 1;
            }
        }
        assert_eq!(patched, 2, "应当恰好改掉本地头和中央目录各一处声明大小");
        std::fs::write(&archive_path, &bytes).unwrap();

        let extracted = root.join("extracted");
        // 声明大小 1 KiB 远低于上限，预检查放行；必须由写入循环拦下。
        let error = extract_archive_capped(&archive_path, &extracted, None, 8 * 1024, false)
            .expect_err("实际写入超过声明大小时必须中止解包");
        assert!(error.contains("payload.bin"), "错误信息应指明是哪个条目：{error}");

        let written = std::fs::metadata(extracted.join("payload.bin"))
            .map(|meta| meta.len())
            .unwrap_or(0);
        assert!(
            written < REAL_SIZE as u64,
            "中止后落盘的字节数不应达到完整体积，实际 {written}"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(not(sayit_sdk_host))]
    #[test]
    fn rejects_archive_path_escape() {
        let root = std::env::temp_dir().join(format!("sayit-plugin-archive-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let archive_path = root.join("malicious.sayit");
        let mut writer = ZipWriter::new(std::fs::File::create(&archive_path).unwrap());
        writer
            .start_file("../outside.txt", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"nope").unwrap();
        writer.finish().unwrap();
        assert!(extract_archive(&archive_path, &root.join("extracted"), None, false).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn signing_payload_is_stable_across_hash_map_order() {
        let mut left: PluginManifest = serde_json::from_value(serde_json::json!({
            "apiVersion": 5,
            "id": "test", "name": "Test", "version": "1.0.0",
            "provider": {"id":"test","displayName":"Test","config":{}},
            "source": {"namespace":"test"},
            "capabilities": [],
            "models": [],
            "runtime": {"entrypoint":"connector/index.js","hostApiVersion":1},
            "integrity": {"algorithm":"sha256","files":{"b":"02","a":"01"}}
        }))
        .unwrap();
        let mut right = left.clone();
        right.integrity.as_mut().unwrap().files =
            HashMap::from([("a".into(), "01".into()), ("b".into(), "02".into())]);
        assert_eq!(signing_payload(&left), signing_payload(&right));
        left.integrity
            .as_mut()
            .unwrap()
            .files
            .insert("c".into(), "03".into());
        assert_ne!(signing_payload(&left), signing_payload(&right));
    }

    #[test]
    fn signing_payload_serializes_only_v5_model_reference_contract() {
        let source: serde_json::Value = serde_json::json!({
            "apiVersion": 5,
            "id": "test", "name": "Test", "version": "1.0.0",
            "provider": {"id":"test","displayName":"Test","config":{}},
            "source": {"namespace":"test"},
            "capabilities": [{
                "moduleId":"test.speech-recognition.m","kind":"speech-recognition",
                "providerIds":["test"],"modelId":"m","operations":["speech-recognition"],
                "features":["partial-results"],"tags":[],"executionModes":["realtime"]
            }],
            "models": [{
                "id":"m","label":"M","providerId":"test",
                "capabilityId":"test.speech-recognition.m"
            }],
            "runtime": {"entrypoint":"connector/index.js","hostApiVersion":1}
        });
        let manifest: PluginManifest = serde_json::from_value(source).unwrap();
        let reserialized = serde_json::to_value(&manifest).unwrap();
        let model = &reserialized["models"][0];
        assert_eq!(model["capabilityId"], "test.speech-recognition.m");
        for deprecated in ["category", "protocol", "scenes", "supportsVocabulary"] {
            assert!(
                model.get(deprecated).is_none(),
                "v5 不应序列化旧字段 {deprecated}"
            );
        }
        assert!(
            reserialized.get("description").is_none(),
            "未声明 description 时不得写入签名载荷，避免既有插件签名失效"
        );
    }

    #[test]
    fn signed_package_detects_tampering_and_trusts_pinned_key() {
        let root = std::env::temp_dir().join(format!("sayit-signed-plugin-{}", Uuid::new_v4()));
        std::fs::create_dir_all(root.join("connector")).unwrap();
        std::fs::write(
            root.join("connector/index.js"),
            b"export default () => ({})",
        )
        .unwrap();
        let mut manifest: PluginManifest = serde_json::from_value(serde_json::json!({
            "apiVersion": 5,
            "id": "signed-test", "name": "Signed Test", "version": "1.0.0",
            "provider": {"id":"signed-test","displayName":"Signed Test","capabilities":["asr"],"config":{}},
            "source": {"namespace":"signed-test"},
            "capabilities": [{
                "moduleId":"signed-test.speech-recognition.signed-live","kind":"speech-recognition",
                "providerIds":["signed-test"],"modelId":"signed-live","operations":["speech-recognition"],
                "features":["partial-results"],"tags":[],"executionModes":["realtime"]
            }],
            "models": [{
                "id":"signed-live","label":"Signed Live","providerId":"signed-test",
                "capabilityId":"signed-test.speech-recognition.signed-live"
            }],
            "runtime": {"entrypoint":"connector/index.js","hostApiVersion":1},
            "integrity": {"algorithm":"sha256","files":{"connector/index.js": sha256_file(&root.join("connector/index.js")).unwrap()}},
            "signature": {"algorithm":"ed25519","keyId":"test-key","publicKey":"","value":""}
        })).unwrap();
        let signing = SigningKey::from_bytes(&[7_u8; 32]);
        let public = STANDARD.encode(signing.verifying_key().as_bytes());
        manifest.signature.as_mut().unwrap().public_key = public.clone();
        manifest.signature.as_mut().unwrap().value =
            STANDARD.encode(signing.sign(&signing_payload(&manifest)).to_bytes());
        let trusted = HashMap::from([("test-key".into(), public)]);
        assert_eq!(
            verify_installation(&root, &manifest, &trusted).unwrap(),
            "trusted"
        );
        std::fs::write(root.join("connector/index.js"), b"tampered").unwrap();
        assert!(verify_installation(&root, &manifest, &trusted).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_native_magic_without_executable_extension() {
        let root = std::env::temp_dir().join(format!("sayit-native-magic-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("connector.bin"), b"\x7fELFpayload").unwrap();
        assert!(ensure_no_native_files(&root).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "需要 SAYIT_MODEL_PACK_ARCHIVE 指向 build_model_pack 产物"]
    fn builder_archive_matches_host_signature_and_integrity_contract() {
        let archive = PathBuf::from(std::env::var("SAYIT_MODEL_PACK_ARCHIVE").unwrap());
        let root = std::env::temp_dir().join(format!("sayit-built-pack-{}", Uuid::new_v4()));
        extract_archive(&archive, &root, None, false).unwrap();
        let manifest = validate_plugin_dir(&root).unwrap();
        assert_eq!(manifest.runtime.kind, "model-pack");
        assert_eq!(
            verify_installation(&root, &manifest, &HashMap::new()).unwrap(),
            "signed-untrusted"
        );
        let pack = manifest.model_pack.as_ref().unwrap();
        let embedded = pack
            .files
            .iter()
            .all(|file| root.join(&file.path).is_file());
        if !embedded {
            assert!(pack.files.iter().all(|file| {
                !root.join(&file.path).exists()
                    && file
                        .download
                        .as_ref()
                        .is_some_and(|download| download.url.starts_with("https://"))
            }));
            std::fs::remove_dir_all(root).unwrap();
            return;
        }

        let data = std::env::temp_dir().join(format!("sayit-installed-pack-{}", Uuid::new_v4()));
        let installed = data.join("plugins").join(&manifest.id);
        let models = data.join("models").join(&manifest.id);
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::create_dir_all(&models).unwrap();
        std::fs::copy(root.join("manifest.json"), installed.join("manifest.json")).unwrap();
        std::fs::copy(
            root.join("sayit-package.json"),
            installed.join("sayit-package.json"),
        )
        .unwrap();
        for file in &pack.files {
            std::fs::copy(root.join(&file.path), models.join(&file.path)).unwrap();
        }
        assert_eq!(
            verify_installed_model_pack(&installed, &manifest, &HashMap::new()).unwrap(),
            "signed-untrusted"
        );
        let first = &pack.files[0];
        std::fs::write(models.join(&first.path), b"tampered").unwrap();
        assert!(verify_installed_model_pack(&installed, &manifest, &HashMap::new()).is_err());
        std::fs::remove_dir_all(data).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn peek_install_target_identifies_directory_and_archive_runtime_kind() {
        let root = std::env::temp_dir().join(format!("sayit-peek-{}", Uuid::new_v4()));
        let dir = root.join("demo-js");
        std::fs::create_dir_all(dir.join("connector")).unwrap();
        let manifest = serde_json::json!({
            "apiVersion": 5,
            "id": "demo-js",
            "name": "Demo JS",
            "version": "1.0.0",
            "provider": { "id": "demo-js", "displayName": "Demo", "capabilities": ["asr"], "config": {}, "configFields": [] },
            "source": { "namespace": "demo-js" },
            "capabilities": [],
            "models": [],
            "runtime": { "kind": "javascript", "entrypoint": "connector/index.js", "hostApiVersion": 1, "permissions": [] }
        });
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        std::fs::write(dir.join("manifest.json"), &manifest_bytes).unwrap();

        let dir_peek = peek_install_target(&dir).expect("directory peek");
        assert_eq!(dir_peek.plugin_id, "demo-js");
        assert!(!dir_peek.is_model_pack);

        let archive_path = root.join("demo-pack.sayit");
        let pack_manifest = serde_json::json!({
            "apiVersion": 5,
            "id": "demo-pack",
            "name": "Demo Pack",
            "version": "1.0.0",
            "provider": { "id": "demo-pack", "displayName": "Demo Pack", "capabilities": ["asr"], "config": {}, "configFields": [] },
            "source": { "namespace": "demo-pack" },
            "capabilities": [],
            "models": [],
            "runtime": { "kind": "model-pack" }
        });
        let file = std::fs::File::create(&archive_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&serde_json::to_vec(&pack_manifest).unwrap())
            .unwrap();
        zip.finish().unwrap();

        let zip_peek = peek_install_target(&archive_path).expect("archive peek");
        assert_eq!(zip_peek.plugin_id, "demo-pack");
        assert!(zip_peek.is_model_pack);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_model_pack_weight_bytes_distinguishes_manifest_only_and_bundled_archives() {
        let manifest: PluginManifest = serde_json::from_value(serde_json::json!({
            "apiVersion": 5,
            "id": "demo-pack",
            "name": "Demo Pack",
            "version": "1.0.0",
            "provider": { "id": "local-demo", "displayName": "Demo", "capabilities": ["asr"], "config": {}, "configFields": [] },
            "source": { "namespace": "demo-pack" },
            "capabilities": [],
            "models": [],
            "runtime": { "kind": "model-pack" },
            "modelPack": {
                "engine": "sherpa-onnx-offline",
                "files": [
                    { "path": "model.onnx", "sha256": "00", "sizeBytes": 1000, "download": { "url": "https://example.com/model.onnx" } },
                    { "path": "tokens.txt", "sha256": "11", "sizeBytes": 200, "download": { "url": "https://example.com/tokens.txt" } }
                ],
                "params": {}
            }
        }))
        .unwrap();

        let manifest_only: std::collections::HashSet<String> = ["manifest.json".to_string()].into();
        assert_eq!(missing_model_pack_weight_bytes(&manifest_only, &manifest, None), 1200);

        let bundled: std::collections::HashSet<String> = [
            "manifest.json".to_string(),
            "model.onnx".to_string(),
            "tokens.txt".to_string(),
        ]
        .into();
        assert_eq!(missing_model_pack_weight_bytes(&bundled, &manifest, None), 0);

        // 大小写不一致时与安装期校验保持一致，不误判为已内嵌。
        let wrong_case: std::collections::HashSet<String> =
            ["Model.onnx".to_string(), "tokens.txt".to_string()].into();
        assert_eq!(missing_model_pack_weight_bytes(&wrong_case, &manifest, None), 1000);
    }
}
