//! 应用内自动检查更新与安装包下载。
//!
//! 更新清单（`update.json`）由发版流水线用官方 Ed25519 私钥签名并同步到 CNB 与 GitHub。
//! 客户端优先从 CNB 国内源拉取清单和安装包，失败自动回退到 GitHub；
//! 清单验签通过后，安装包下载完成和唤起安装前都会强制核对大小与 SHA-256。

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signature, VerifyingKey};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use tokio::io::AsyncWriteExt;

use crate::cancellation::CancellationFlag;
use crate::state::RuntimeState;

pub(crate) const UPDATER_STATE_CHANGED_EVENT: &str = "updater-state-changed";

const UPDATER_FORMAT_VERSION: u32 = 1;
const UPDATER_KEY_ID: &str = "henjicc-sayit-updater-v1";
const UPDATER_PUBLIC_KEY_BASE64: &str = "iO29iBDxg1JKC8L5At9Y953MrChEX0sSjdaLZFILUIk=";
const MAX_MANIFEST_BYTES: usize = 512 * 1024;
const MAX_INSTALLER_BYTES: u64 = 1024 * 1024 * 1024;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(120);
const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(8);
const BACKGROUND_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

const MANIFEST_SOURCES: &[(&str, &str)] = &[
    (
        "cnb",
        "https://cnb.cool/henjicc/say-it/-/releases/download/update-manifest/update.json",
    ),
    (
        "github",
        "https://github.com/henjicc/say-it/releases/download/update-manifest/update.json",
    ),
];

const ALLOWED_DOWNLOAD_HOSTS: &[&str] = &["cnb.cool", "github.com"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UpdaterPrefs {
    pub(crate) auto_check: bool,
    pub(crate) channel: Option<String>,
    pub(crate) ignored_version: Option<String>,
    pub(crate) ignored_model_versions: HashMap<String, String>,
}

impl Default for UpdaterPrefs {
    fn default() -> Self {
        Self {
            auto_check: true,
            channel: None,
            ignored_version: None,
            ignored_model_versions: HashMap::new(),
        }
    }
}

pub(crate) fn default_updater_prefs_value() -> Value {
    serde_json::json!({
        "autoCheck": true,
        "channel": null,
        "ignoredVersion": null,
        "ignoredModelVersions": {}
    })
}

pub(crate) fn validate_updater_prefs_patch(value: &Value) -> Result<(), String> {
    let Some(obj) = value.as_object() else {
        return Err("更新设置必须是对象".into());
    };
    if let Some(v) = obj.get("autoCheck") {
        if !v.is_boolean() {
            return Err("自动检查更新开关必须是布尔值".into());
        }
    }
    if let Some(v) = obj.get("channel") {
        match v {
            Value::Null => {}
            Value::String(s) if s == "stable" || s == "beta" => {}
            _ => return Err("更新通道只能是自动、正式版或测试版".into()),
        }
    }
    if let Some(v) = obj.get("ignoredVersion") {
        if !v.is_null() && !v.is_string() {
            return Err("忽略版本号必须是字符串或空".into());
        }
    }
    if let Some(v) = obj.get("ignoredModelVersions") {
        let Some(map) = v.as_object() else {
            return Err("忽略的模型版本必须是映射对象".into());
        };
        for (pack_id, ver) in map {
            if pack_id.trim().is_empty() || !ver.is_string() {
                return Err("忽略的模型版本条目格式无效".into());
            }
        }
    }
    Ok(())
}

fn parse_updater_prefs(value: &Value) -> UpdaterPrefs {
    let auto_check = value
        .get("autoCheck")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let channel = value
        .get("channel")
        .and_then(Value::as_str)
        .filter(|s| *s == "stable" || *s == "beta")
        .map(str::to_owned);
    let ignored_version = value
        .get("ignoredVersion")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let ignored_model_versions = value
        .get("ignoredModelVersions")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| {
                    let key = k.trim();
                    let val = v.as_str()?.trim();
                    if key.is_empty() || val.is_empty() {
                        None
                    } else {
                        Some((key.to_owned(), val.to_owned()))
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    UpdaterPrefs {
        auto_check,
        channel,
        ignored_version,
        ignored_model_versions,
    }
}

pub(crate) fn effective_channel(current_version: &str, channel_preference: Option<&str>) -> &'static str {
    match channel_preference {
        Some("stable") => "stable",
        Some("beta") => "beta",
        _ => {
            if is_prerelease(current_version) {
                "beta"
            } else {
                "stable"
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AvailableUpdate {
    pub(crate) version: String,
    pub(crate) tag: String,
    pub(crate) pub_date: String,
    pub(crate) prerelease: bool,
    pub(crate) notes: String,
    pub(crate) release_url: String,
    pub(crate) filename: String,
    pub(crate) size_bytes: u64,
    pub(crate) sha256: String,
    pub(crate) urls: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UpdaterSnapshot {
    pub(crate) current_version: String,
    pub(crate) effective_channel: String,
    pub(crate) channel_preference: Option<String>,
    pub(crate) auto_check: bool,
    pub(crate) ignored_version: Option<String>,
    pub(crate) ignored_model_versions: HashMap<String, String>,
    pub(crate) prompted_version: Option<String>,
    pub(crate) phase: String,
    pub(crate) last_checked_at_ms: Option<u64>,
    pub(crate) source: Option<String>,
    pub(crate) available: Option<AvailableUpdate>,
    pub(crate) downloaded_bytes: u64,
    pub(crate) total_bytes: u64,
    pub(crate) downloaded_path: Option<String>,
    pub(crate) error: Option<String>,
}

pub(crate) struct UpdaterRuntime {
    inner: Mutex<UpdaterInner>,
    /// 串行化对 `.part` 和安装包目录的磁盘写操作，避免取消后立即重下时与收尾中的旧任务并发写同一文件。
    download_io_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Default for UpdaterRuntime {
    fn default() -> Self {
        Self {
            inner: Mutex::new(UpdaterInner::default()),
            download_io_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }
}

impl UpdaterRuntime {
    pub(crate) fn has_active_download(&self) -> bool {
        self.inner.lock().is_ok_and(|g| {
            g.active_download_id.is_some() || g.phase == "downloading" || g.phase == "verifying"
        })
    }
}

struct UpdaterInner {
    phase: String,
    last_checked_at_ms: Option<u64>,
    source: Option<String>,
    available: Option<AvailableUpdate>,
    downloaded_bytes: u64,
    total_bytes: u64,
    downloaded_path: Option<PathBuf>,
    error: Option<String>,
    prompted_version: Option<String>,
    check_generation: u64,
    next_download_id: u64,
    active_download_id: Option<u64>,
    cancel_flag: Option<Arc<CancellationFlag>>,
}

impl Default for UpdaterInner {
    fn default() -> Self {
        Self {
            phase: "idle".into(),
            last_checked_at_ms: None,
            source: None,
            available: None,
            downloaded_bytes: 0,
            total_bytes: 0,
            downloaded_path: None,
            error: None,
            prompted_version: None,
            check_generation: 0,
            next_download_id: 0,
            active_download_id: None,
            cancel_flag: None,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignedManifestEnvelope {
    format_version: u32,
    key_id: String,
    payload: String,
    signature: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateManifest {
    format_version: u32,
    #[allow(dead_code)]
    generated_at: String,
    channels: UpdateChannels,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateChannels {
    #[serde(default)]
    stable: Option<ManifestRelease>,
    #[serde(default)]
    beta: Option<ManifestRelease>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestRelease {
    version: String,
    tag: String,
    pub_date: String,
    prerelease: bool,
    notes: String,
    release_url: String,
    assets: HashMap<String, ManifestAsset>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestAsset {
    filename: String,
    size_bytes: u64,
    sha256: String,
    urls: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PrereleasePart {
    Numeric(u64),
    Alpha(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<PrereleasePart>,
}

fn parse_semver(input: &str) -> Result<SemVer, String> {
    let trimmed = input.trim();
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| format!("版本号格式错误：{input}"))?;
    let minor = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| format!("版本号格式错误：{input}"))?;
    let patch = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| format!("版本号格式错误：{input}"))?;
    if parts.next().is_some() {
        return Err(format!("版本号格式错误：{input}"));
    }
    let mut prerelease = Vec::new();
    if let Some(pre) = pre {
        if pre.is_empty() {
            return Err(format!("版本号格式错误：{input}"));
        }
        for segment in pre.split('.') {
            if segment.is_empty()
                || !segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                return Err(format!("版本号格式错误：{input}"));
            }
            if segment.bytes().all(|b| b.is_ascii_digit()) {
                let num = segment
                    .parse::<u64>()
                    .map_err(|_| format!("版本号格式错误：{input}"))?;
                prerelease.push(PrereleasePart::Numeric(num));
            } else {
                prerelease.push(PrereleasePart::Alpha(segment.to_owned()));
            }
        }
    }
    Ok(SemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn is_prerelease(version: &str) -> bool {
    parse_semver(version).is_ok_and(|v| !v.prerelease.is_empty())
}

fn compare_semver(left: &str, right: &str) -> Result<std::cmp::Ordering, String> {
    let a = parse_semver(left)?;
    let b = parse_semver(right)?;
    let core_ord = (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch));
    if core_ord != std::cmp::Ordering::Equal {
        return Ok(core_ord);
    }
    match (a.prerelease.is_empty(), b.prerelease.is_empty()) {
        (true, true) => Ok(std::cmp::Ordering::Equal),
        (true, false) => Ok(std::cmp::Ordering::Greater),
        (false, true) => Ok(std::cmp::Ordering::Less),
        (false, false) => {
            let max_len = a.prerelease.len().max(b.prerelease.len());
            for i in 0..max_len {
                match (a.prerelease.get(i), b.prerelease.get(i)) {
                    (None, Some(_)) => return Ok(std::cmp::Ordering::Less),
                    (Some(_), None) => return Ok(std::cmp::Ordering::Greater),
                    (Some(x), Some(y)) => {
                        let ord = match (x, y) {
                            (PrereleasePart::Numeric(nx), PrereleasePart::Numeric(ny)) => {
                                nx.cmp(ny)
                            }
                            (PrereleasePart::Numeric(_), PrereleasePart::Alpha(_)) => {
                                std::cmp::Ordering::Less
                            }
                            (PrereleasePart::Alpha(_), PrereleasePart::Numeric(_)) => {
                                std::cmp::Ordering::Greater
                            }
                            (PrereleasePart::Alpha(sx), PrereleasePart::Alpha(sy)) => sx.cmp(sy),
                        };
                        if ord != std::cmp::Ordering::Equal {
                            return Ok(ord);
                        }
                    }
                    (None, None) => break,
                }
            }
            Ok(std::cmp::Ordering::Equal)
        }
    }
}

fn verify_signed_manifest_with_key(
    bytes: &[u8],
    expected_key_id: &str,
    public_key_base64: &str,
) -> Result<UpdateManifest, String> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err("更新清单体积超出限制".into());
    }
    let envelope: SignedManifestEnvelope =
        serde_json::from_slice(bytes).map_err(|e| format!("更新清单格式错误：{e}"))?;
    if envelope.format_version != UPDATER_FORMAT_VERSION {
        return Err("更新清单版本不兼容，请前往官网手动更新".into());
    }
    if envelope.key_id != expected_key_id {
        return Err("更新清单签名密钥不受信任".into());
    }
    let key_bytes = STANDARD
        .decode(public_key_base64.trim())
        .map_err(|_| "内置更新公钥解码失败".to_string())?;
    let key_array: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| "内置更新公钥长度无效".to_string())?;
    let verifying_key =
        VerifyingKey::from_bytes(&key_array).map_err(|_| "内置更新公钥无效".to_string())?;

    let sig_bytes = STANDARD
        .decode(envelope.signature.trim())
        .map_err(|_| "更新清单签名编码错误".to_string())?;
    let sig_array: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "更新清单签名长度无效".to_string())?;
    let signature = Signature::from_bytes(&sig_array);
    verifying_key
        .verify_strict(envelope.payload.as_bytes(), &signature)
        .map_err(|_| "更新清单签名验证失败，已拒绝使用".to_string())?;

    let manifest: UpdateManifest =
        serde_json::from_str(&envelope.payload).map_err(|e| format!("更新清单内容无效：{e}"))?;
    if manifest.format_version != UPDATER_FORMAT_VERSION {
        return Err("更新清单内容版本不兼容".into());
    }
    Ok(manifest)
}

fn verify_signed_manifest(bytes: &[u8]) -> Result<UpdateManifest, String> {
    verify_signed_manifest_with_key(bytes, UPDATER_KEY_ID, UPDATER_PUBLIC_KEY_BASE64)
}

fn current_platform_spec() -> Option<(&'static str, &'static str)> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        return Some(("windows-x86_64", ".exe"));
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        return Some(("macos-aarch64", ".dmg"));
    }
    #[allow(unreachable_code)]
    None
}

fn select_channel_release(manifest: &UpdateManifest, channel: &str) -> Result<Option<ManifestRelease>, String> {
    match channel {
        "beta" => match (&manifest.channels.stable, &manifest.channels.beta) {
            (Some(stable), Some(beta)) => {
                if compare_semver(&beta.version, &stable.version)? == std::cmp::Ordering::Greater {
                    Ok(Some(beta.clone()))
                } else {
                    Ok(Some(stable.clone()))
                }
            }
            (None, Some(beta)) => Ok(Some(beta.clone())),
            (Some(stable), None) => Ok(Some(stable.clone())),
            (None, None) => Ok(None),
        },
        _ => Ok(manifest.channels.stable.clone()),
    }
}

fn validate_https_allowed_url(raw: &str) -> Result<(), String> {
    let parsed = url::Url::parse(raw).map_err(|_| format!("更新地址格式无效：{raw}"))?;
    if parsed.scheme() != "https" {
        return Err(format!("更新地址必须使用 HTTPS：{raw}"));
    }
    let host = parsed.host_str().unwrap_or("");
    if !ALLOWED_DOWNLOAD_HOSTS.contains(&host) {
        return Err(format!("更新地址域名不在允许列表：{host}"));
    }
    Ok(())
}

fn validate_safe_installer_filename(filename: &str, expected_ext: &str) -> Result<(), String> {
    if filename.is_empty()
        || filename == "."
        || filename == ".."
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
    {
        return Err(format!("安装包文件名非法：{filename}"));
    }
    if !filename
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(format!("安装包文件名包含不支持字符：{filename}"));
    }
    if !filename.to_ascii_lowercase().ends_with(expected_ext) {
        return Err(format!("安装包扩展名与当前系统不匹配：{filename}"));
    }
    Ok(())
}

fn validate_and_build_available(
    release: ManifestRelease,
    platform_key: &str,
    expected_ext: &str,
) -> Result<AvailableUpdate, String> {
    let _ = parse_semver(&release.version)?;
    validate_https_allowed_url(&release.release_url)?;
    let asset = release
        .assets
        .get(platform_key)
        .ok_or_else(|| format!("版本 {} 暂未提供当前系统（{platform_key}）的安装包", release.version))?;
    validate_safe_installer_filename(&asset.filename, expected_ext)?;
    if asset.size_bytes == 0 || asset.size_bytes > MAX_INSTALLER_BYTES {
        return Err("安装包大小超出允许范围".into());
    }
    let sha = asset.sha256.trim().to_ascii_lowercase();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("安装包校验哈希格式无效".into());
    }
    if asset.urls.is_empty() {
        return Err("更新清单未提供安装包下载地址".into());
    }
    for url in &asset.urls {
        validate_https_allowed_url(url)?;
    }
    Ok(AvailableUpdate {
        version: release.version,
        tag: release.tag,
        pub_date: release.pub_date,
        prerelease: release.prerelease,
        notes: release.notes,
        release_url: release.release_url,
        filename: asset.filename.clone(),
        size_bytes: asset.size_bytes,
        sha256: sha,
        urls: asset.urls.clone(),
    })
}

fn current_app_version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn updates_dir(app: &AppHandle) -> Result<PathBuf, String> {
    crate::application::data_root::data_subdir(app, "updates")
}

fn compute_sha256_blocking(path: PathBuf) -> Result<(u64, String), String> {
    let metadata = std::fs::metadata(&path).map_err(|e| format!("读取安装包信息失败：{e}"))?;
    let size = metadata.len();
    let mut file = std::fs::File::open(&path).map_err(|e| format!("打开安装包失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 1024 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取安装包校验失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok((size, format!("{:x}", hasher.finalize())))
}

fn read_prefs_from_state(state: &RuntimeState) -> UpdaterPrefs {
    state
        .app_settings
        .lock()
        .map(|settings| parse_updater_prefs(&settings.updater_prefs))
        .unwrap_or_default()
}

fn build_snapshot(app: &AppHandle, state: &RuntimeState) -> Result<UpdaterSnapshot, String> {
    let current_version = current_app_version(app);
    let prefs = read_prefs_from_state(state);
    let eff_channel = effective_channel(&current_version, prefs.channel.as_deref()).to_string();
    let guard = state
        .updater_runtime
        .inner
        .lock()
        .map_err(|_| "更新状态锁失败".to_string())?;
    Ok(UpdaterSnapshot {
        current_version,
        effective_channel: eff_channel,
        channel_preference: prefs.channel,
        auto_check: prefs.auto_check,
        ignored_version: prefs.ignored_version,
        ignored_model_versions: prefs.ignored_model_versions,
        prompted_version: guard.prompted_version.clone(),
        phase: guard.phase.clone(),
        last_checked_at_ms: guard.last_checked_at_ms,
        source: guard.source.clone(),
        available: guard.available.clone(),
        downloaded_bytes: guard.downloaded_bytes,
        total_bytes: guard.total_bytes,
        downloaded_path: guard
            .downloaded_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string()),
        error: guard.error.clone(),
    })
}

fn emit_snapshot(app: &AppHandle, state: &RuntimeState) -> Result<UpdaterSnapshot, String> {
    let snapshot = build_snapshot(app, state)?;
    let _ = app.emit(UPDATER_STATE_CHANGED_EVENT, &snapshot);
    Ok(snapshot)
}

fn build_http_client(
    connect_timeout: Duration,
    read_timeout: Duration,
) -> Result<reqwest::Client, String> {
    build_http_client_inner(connect_timeout, read_timeout, false)
}

fn build_http_client_inner(
    connect_timeout: Duration,
    read_timeout: Duration,
    direct: bool,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .user_agent("SayIt")
        .connect_timeout(connect_timeout)
        .read_timeout(read_timeout)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("更新请求重定向次数过多")
            } else if attempt.url().scheme() != "https" {
                attempt.error("更新请求禁止重定向到非 HTTPS 地址")
            } else {
                attempt.follow()
            }
        }));
    if direct {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))
}

async fn read_bounded_bytes(resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>, String> {
    if resp.content_length().is_some_and(|len| len > max_bytes as u64) {
        return Err("更新清单体积超出限制".into());
    }
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk
            .map_err(|e| format!("读取响应失败：{}", crate::providers::shared_http::format_error_chain(&e)))?;
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err("更新清单体积超出限制".into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

enum ManifestFetchOutcome {
    Found { source: &'static str, manifest: UpdateManifest },
    NotPublishedYet,
}

async fn fetch_verified_manifest() -> Result<ManifestFetchOutcome, String> {
    let mut errors = Vec::new();
    let mut not_found_count = 0usize;

    for (source, url) in MANIFEST_SOURCES {
        let (connect_t, read_t) = if *source == "cnb" {
            (Duration::from_secs(5), Duration::from_secs(10))
        } else {
            (Duration::from_secs(8), Duration::from_secs(15))
        };
        let client = build_http_client(connect_t, read_t)?;
        let resp = match crate::providers::shared_http::send_get_with_proxy_fallback(
            &client,
            || build_http_client_inner(connect_t, read_t, true),
            url,
            None,
        )
        .await
        {
            Ok(resp) => resp,
            Err(error) => {
                errors.push(format!("{source}: {}", error.format_chain()));
                continue;
            }
        };
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            not_found_count += 1;
            continue;
        }
        if !resp.status().is_success() {
            errors.push(format!("{source}: HTTP {}", resp.status().as_u16()));
            continue;
        }
        let bytes = match read_bounded_bytes(resp, MAX_MANIFEST_BYTES).await {
            Ok(bytes) => bytes,
            Err(error) => {
                errors.push(format!("{source}: {error}"));
                continue;
            }
        };
        match verify_signed_manifest(&bytes) {
            Ok(manifest) => {
                return Ok(ManifestFetchOutcome::Found { source, manifest });
            }
            Err(error) => {
                errors.push(format!("{source}: {error}"));
            }
        }
    }

    if not_found_count == MANIFEST_SOURCES.len() {
        return Ok(ManifestFetchOutcome::NotPublishedYet);
    }
    Err(format!("检查更新失败，无法连接更新服务器（{}）", errors.join("；")))
}

enum EvaluatedUpdate {
    UpToDate { source: Option<&'static str> },
    Available { source: &'static str, available: AvailableUpdate, ready_path: Option<PathBuf> },
}

async fn evaluate_check(
    app: &AppHandle,
    current_version: &str,
    channel: &str,
) -> Result<EvaluatedUpdate, String> {
    let (source, manifest) = match fetch_verified_manifest().await? {
        ManifestFetchOutcome::Found { source, manifest } => (source, manifest),
        ManifestFetchOutcome::NotPublishedYet => {
            return Ok(EvaluatedUpdate::UpToDate { source: None });
        }
    };
    let Some(release) = select_channel_release(&manifest, channel)? else {
        return Ok(EvaluatedUpdate::UpToDate { source: Some(source) });
    };
    if compare_semver(&release.version, current_version)? != std::cmp::Ordering::Greater {
        return Ok(EvaluatedUpdate::UpToDate { source: Some(source) });
    }
    let Some((platform_key, expected_ext)) = current_platform_spec() else {
        return Err("当前系统暂不支持应用内下载安装包".into());
    };
    let available = validate_and_build_available(release, platform_key, expected_ext)?;

    // 检查是否已在本地完整下载并校验过同一安装包
    let mut ready_path = None;
    if let Ok(dir) = updates_dir(app) {
        let candidate = dir.join(&available.filename);
        if candidate.is_file() {
            let expected_size = available.size_bytes;
            let expected_sha = available.sha256.clone();
            let check_path = candidate.clone();
            if let Ok(Ok((size, sha))) =
                tokio::task::spawn_blocking(move || compute_sha256_blocking(check_path)).await
            {
                if size == expected_size && sha == expected_sha {
                    ready_path = Some(candidate);
                }
            }
        }
    }
    Ok(EvaluatedUpdate::Available {
        source,
        available,
        ready_path,
    })
}

async fn run_check_for_updates(app: &AppHandle, manual: bool) -> Result<UpdaterSnapshot, String> {
    let state = app.state::<RuntimeState>();
    let current_version = current_app_version(app);
    let prefs = read_prefs_from_state(&state);
    let channel = effective_channel(&current_version, prefs.channel.as_deref());

    let my_gen = {
        let mut guard = state
            .updater_runtime
            .inner
            .lock()
            .map_err(|_| "更新状态锁失败".to_string())?;
        if guard.active_download_id.is_some()
            || guard.phase == "downloading"
            || guard.phase == "verifying"
        {
            drop(guard);
            return build_snapshot(app, &state);
        }
        guard.check_generation = guard.check_generation.wrapping_add(1);
        guard.phase = "checking".into();
        guard.error = None;
        guard.check_generation
    };
    let _ = emit_snapshot(app, &state);

    let result = evaluate_check(app, &current_version, channel).await;

    let mut applied = false;
    if let Ok(mut guard) = state.updater_runtime.inner.lock() {
        // 丢弃过期检查，避免慢响应覆盖更新后的通道切换或进行中的下载。
        if guard.check_generation == my_gen
            && guard.active_download_id.is_none()
            && guard.phase != "downloading"
            && guard.phase != "verifying"
        {
            applied = true;
            guard.last_checked_at_ms = Some(now_ms());
            match &result {
                Ok(EvaluatedUpdate::UpToDate { source }) => {
                    guard.source = source.map(str::to_owned);
                    guard.phase = "upToDate".into();
                    guard.available = None;
                    guard.downloaded_path = None;
                    guard.downloaded_bytes = 0;
                    guard.total_bytes = 0;
                    guard.error = None;
                }
                Ok(EvaluatedUpdate::Available {
                    source,
                    available,
                    ready_path,
                }) => {
                    guard.source = Some((*source).into());
                    guard.total_bytes = available.size_bytes;
                    guard.error = None;
                    if let Some(path) = ready_path {
                        guard.phase = "ready".into();
                        guard.downloaded_bytes = available.size_bytes;
                        guard.downloaded_path = Some(path.clone());
                    } else {
                        guard.phase = "available".into();
                        guard.downloaded_bytes = 0;
                        guard.downloaded_path = None;
                    }
                    guard.available = Some(available.clone());
                }
                Err(error) => {
                    if manual {
                        guard.phase = "error".into();
                        guard.error = Some(error.clone());
                    } else {
                        guard.phase = if guard.available.is_some() {
                            if guard.downloaded_path.is_some() {
                                "ready".into()
                            } else {
                                "available".into()
                            }
                        } else {
                            "idle".into()
                        };
                        guard.error = None;
                    }
                }
            }
        }
    }

    if applied {
        let snapshot = emit_snapshot(app, &state)?;
        crate::desktop::tray_menu::refresh_now(app);
        if let Err(error) = result {
            if manual {
                return Err(error);
            }
        }
        return Ok(snapshot);
    }

    build_snapshot(app, &state)
}

fn content_range_matches_offset(resp: &reqwest::Response, expected_start: u64) -> bool {
    resp.headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .is_some_and(|raw| {
            let prefix = format!("bytes {expected_start}-");
            raw.starts_with(&prefix)
        })
}

async fn download_from_url_core<F>(
    url: &str,
    part_path: &Path,
    expected_size: u64,
    cancel_flag: &CancellationFlag,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64),
{
    let connect_t = Duration::from_secs(8);
    let read_t = Duration::from_secs(30);
    let client = build_http_client(connect_t, read_t)?;
    let mut existing = tokio::fs::metadata(part_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    if existing == expected_size {
        return Ok(());
    }
    if existing > expected_size {
        let _ = tokio::fs::remove_file(part_path).await;
        existing = 0;
    }

    for attempt in 0..2 {
        if cancel_flag.load(Ordering::Acquire) {
            return Err("CANCELLED".into());
        }
        let resp = tokio::select! {
            _ = cancel_flag.cancelled() => return Err("CANCELLED".into()),
            res = crate::providers::shared_http::send_get_with_proxy_fallback(
                &client,
                || build_http_client_inner(connect_t, read_t, true),
                url,
                (existing > 0).then_some(existing),
            ) => res.map_err(|e| format!("连接失败：{}", e.format_chain()))?,
        };
        if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
            && existing > 0
            && attempt == 0
        {
            let _ = tokio::fs::remove_file(part_path).await;
            existing = 0;
            continue;
        }
        let status = resp.status();
        let append = status == reqwest::StatusCode::PARTIAL_CONTENT && existing > 0;
        if append && !content_range_matches_offset(&resp, existing) {
            let _ = tokio::fs::remove_file(part_path).await;
            existing = 0;
            if attempt == 0 {
                continue;
            }
            return Err("断点续传响应范围与本地偏移不一致".into());
        }
        if !append && status != reqwest::StatusCode::OK {
            return Err(format!("服务器返回 HTTP {}", status.as_u16()));
        }

        let mut file = if append {
            tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(part_path)
                .await
                .map_err(|e| format!("打开临时安装包失败：{e}"))?
        } else {
            existing = 0;
            tokio::fs::File::create(part_path)
                .await
                .map_err(|e| format!("创建临时安装包失败：{e}"))?
        };

        let mut downloaded = existing;
        let mut last_emit = Instant::now()
            .checked_sub(PROGRESS_EMIT_INTERVAL)
            .unwrap_or_else(Instant::now);
        let mut stream = resp.bytes_stream();

        loop {
            let chunk_opt = tokio::select! {
                _ = cancel_flag.cancelled() => {
                    let _ = file.flush().await;
                    drop(file);
                    return Err("CANCELLED".into());
                }
                next = stream.next() => next,
            };
            let Some(chunk_res) = chunk_opt else {
                break;
            };
            let chunk = chunk_res.map_err(|e| {
                format!(
                    "下载中断：{}",
                    crate::providers::shared_http::format_error_chain(&e)
                )
            })?;
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("写入安装包失败：{e}"))?;
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if downloaded > expected_size {
                drop(file);
                let _ = tokio::fs::remove_file(part_path).await;
                return Err("下载文件体积超出清单声明".into());
            }
            if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
                on_progress(downloaded);
                last_emit = Instant::now();
            }
        }
        file.flush()
            .await
            .map_err(|e| format!("保存安装包失败：{e}"))?;
        drop(file);
        on_progress(downloaded);
        return Ok(());
    }
    Err("断点续传失败".into())
}

async fn download_from_url(
    app: &AppHandle,
    task_id: u64,
    url: &str,
    part_path: &Path,
    expected_size: u64,
    cancel_flag: &CancellationFlag,
) -> Result<(), String> {
    let state = app.state::<RuntimeState>();
    download_from_url_core(url, part_path, expected_size, cancel_flag, |downloaded| {
        let updated = state
            .updater_runtime
            .inner
            .lock()
            .map(|mut guard| {
                if guard.active_download_id == Some(task_id) {
                    guard.downloaded_bytes = downloaded;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if updated {
            let _ = emit_snapshot(app, &state);
        }
    })
    .await
}

fn source_label_from_url(url: &str) -> &'static str {
    if url.contains("cnb.cool") {
        "cnb"
    } else {
        "github"
    }
}

fn prune_other_installers(dir: &Path, keep_filename: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == keep_filename {
            continue;
        }
        let _ = std::fs::remove_file(entry.path());
    }
}

fn finish_download_if_owner<F>(app: &AppHandle, state: &RuntimeState, task_id: u64, apply: F)
where
    F: FnOnce(&mut UpdaterInner),
{
    let changed = state
        .updater_runtime
        .inner
        .lock()
        .map(|mut guard| {
            if guard.active_download_id == Some(task_id) {
                apply(&mut guard);
                guard.active_download_id = None;
                guard.cancel_flag = None;
                true
            } else {
                false
            }
        })
        .unwrap_or(false);
    if changed {
        let _ = emit_snapshot(app, state);
    }
}

async fn run_download_task(
    app: AppHandle,
    task_id: u64,
    available: AvailableUpdate,
    cancel_flag: Arc<CancellationFlag>,
) {
    let state = app.state::<RuntimeState>();
    let io_lock = state.updater_runtime.download_io_lock.clone();
    let _io_guard = io_lock.lock().await;

    if cancel_flag.load(Ordering::Acquire) {
        finish_download_if_owner(&app, &state, task_id, |guard| {
            guard.phase = "available".into();
            guard.error = None;
        });
        return;
    }

    let dir = match updates_dir(&app) {
        Ok(dir) => dir,
        Err(error) => {
            finish_download_if_owner(&app, &state, task_id, |guard| {
                guard.phase = "error".into();
                guard.error = Some(error);
            });
            return;
        }
    };
    if let Err(error) = tokio::fs::create_dir_all(&dir).await {
        finish_download_if_owner(&app, &state, task_id, |guard| {
            guard.phase = "error".into();
            guard.error = Some(format!("创建更新缓存目录失败：{error}"));
        });
        return;
    }

    let final_path = dir.join(&available.filename);
    let part_path = dir.join(format!("{}.part", available.filename));

    let mut last_errors = Vec::new();
    let mut verified_ok = false;

    for url in &available.urls {
        if cancel_flag.load(Ordering::Acquire) {
            break;
        }
        let src = source_label_from_url(url);
        let owned = state
            .updater_runtime
            .inner
            .lock()
            .map(|mut guard| {
                if guard.active_download_id == Some(task_id) {
                    guard.phase = "downloading".into();
                    guard.source = Some(src.into());
                    guard.total_bytes = available.size_bytes;
                    guard.error = None;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if !owned {
            return;
        }
        let _ = emit_snapshot(&app, &state);

        match download_from_url(&app, task_id, url, &part_path, available.size_bytes, &cancel_flag).await {
            Ok(()) => {}
            Err(error) if error == "CANCELLED" => {
                finish_download_if_owner(&app, &state, task_id, |guard| {
                    guard.phase = "available".into();
                    guard.error = None;
                });
                return;
            }
            Err(error) => {
                last_errors.push(format!("{src}: {error}"));
                continue;
            }
        }

        let still_owned = state
            .updater_runtime
            .inner
            .lock()
            .map(|mut guard| {
                if guard.active_download_id == Some(task_id) {
                    guard.phase = "verifying".into();
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if !still_owned {
            return;
        }
        let _ = emit_snapshot(&app, &state);

        let verify_path = part_path.clone();
        let verify_result = tokio::task::spawn_blocking(move || compute_sha256_blocking(verify_path))
            .await
            .map_err(|e| format!("校验任务异常：{e}"))
            .and_then(|res| res);

        match verify_result {
            Ok((size, hash)) if size == available.size_bytes && hash == available.sha256 => {
                #[cfg(windows)]
                if final_path.exists() {
                    let _ = tokio::fs::remove_file(&final_path).await;
                }
                if let Err(error) = tokio::fs::rename(&part_path, &final_path).await {
                    // 文件已通过 SHA-256 校验，重命名失败通常是本地文件占用，无需重下备用源。
                    last_errors.push(format!("保存安装包失败：{error}"));
                    break;
                }
                prune_other_installers(&dir, &available.filename);
                verified_ok = true;
                break;
            }
            Ok((size, _)) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                last_errors.push(format!(
                    "{src}: 校验失败（大小或 SHA-256 不匹配，收到 {size} 字节）"
                ));
            }
            Err(error) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                last_errors.push(format!("{src}: {error}"));
            }
        }
    }

    if verified_ok {
        finish_download_if_owner(&app, &state, task_id, |guard| {
            guard.phase = "ready".into();
            guard.downloaded_bytes = available.size_bytes;
            guard.total_bytes = available.size_bytes;
            guard.downloaded_path = Some(final_path);
            guard.error = None;
        });
        return;
    }

    if cancel_flag.load(Ordering::Acquire) {
        finish_download_if_owner(&app, &state, task_id, |guard| {
            guard.phase = "available".into();
            guard.error = None;
        });
        return;
    }

    finish_download_if_owner(&app, &state, task_id, |guard| {
        guard.phase = "error".into();
        guard.error = Some(format!("下载安装包失败（{}）", last_errors.join("；")));
    });
}

#[tauri::command]
pub(crate) fn get_updater_status(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<UpdaterSnapshot, String> {
    build_snapshot(&app, &state)
}

#[tauri::command]
pub(crate) async fn check_for_updates(
    app: AppHandle,
    manual: Option<bool>,
) -> Result<UpdaterSnapshot, String> {
    run_check_for_updates(&app, manual.unwrap_or(true)).await
}

#[tauri::command]
pub(crate) fn download_app_update(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<UpdaterSnapshot, String> {
    crate::application::data_root::ensure_writable(&app)?;
    let (task_id, available, cancel_flag) = {
        let mut guard = state
            .updater_runtime
            .inner
            .lock()
            .map_err(|_| "更新状态锁失败".to_string())?;
        // 在锁内反向检查迁移标记，与 `data_root::migrate_data_root` 构成线性化互斥。
        if crate::application::data_root::is_migrating() {
            return Err("正在迁移数据目录，完成后再下载更新".into());
        }
        if guard.active_download_id.is_some()
            || guard.phase == "downloading"
            || guard.phase == "verifying"
        {
            drop(guard);
            return build_snapshot(&app, &state);
        }
        if guard.phase == "ready" && guard.downloaded_path.as_ref().is_some_and(|p| p.is_file()) {
            drop(guard);
            return build_snapshot(&app, &state);
        }
        let available = guard
            .available
            .clone()
            .ok_or_else(|| "当前没有可下载的新版本，请先检查更新".to_string())?;
        guard.check_generation = guard.check_generation.wrapping_add(1);
        guard.next_download_id = guard.next_download_id.wrapping_add(1);
        let task_id = guard.next_download_id;
        let cancel_flag = Arc::new(CancellationFlag::new(false));
        guard.active_download_id = Some(task_id);
        guard.phase = "downloading".into();
        guard.error = None;
        guard.total_bytes = available.size_bytes;
        guard.cancel_flag = Some(cancel_flag.clone());
        (task_id, available, cancel_flag)
    };

    let snapshot = emit_snapshot(&app, &state)?;
    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        run_download_task(app_handle, task_id, available, cancel_flag).await;
    });
    Ok(snapshot)
}

#[tauri::command]
pub(crate) fn cancel_app_update_download(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<UpdaterSnapshot, String> {
    {
        let mut guard = state
            .updater_runtime
            .inner
            .lock()
            .map_err(|_| "更新状态锁失败".to_string())?;
        // 仅在下载阶段允许取消；进入校验阶段说明已下完，等待校验落盘即可。
        if guard.phase == "downloading" {
            if let Some(flag) = guard.cancel_flag.take() {
                flag.store(true, Ordering::Release);
            }
            guard.active_download_id = None;
            guard.phase = "available".into();
            guard.error = None;
        }
    }
    emit_snapshot(&app, &state)
}

#[tauri::command]
pub(crate) fn dismiss_app_update_prompt(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    version: String,
) -> Result<UpdaterSnapshot, String> {
    let trimmed = version.trim().to_string();
    if !trimmed.is_empty() {
        let mut guard = state
            .updater_runtime
            .inner
            .lock()
            .map_err(|_| "更新状态锁失败".to_string())?;
        guard.prompted_version = Some(trimmed);
    }
    emit_snapshot(&app, &state)
}

#[tauri::command]
pub(crate) async fn install_app_update(app: AppHandle) -> Result<(), String> {
    let state = app.state::<RuntimeState>();
    let (path, available) = {
        let guard = state
            .updater_runtime
            .inner
            .lock()
            .map_err(|_| "更新状态锁失败".to_string())?;
        let available = guard
            .available
            .clone()
            .ok_or_else(|| "没有待安装的新版本".to_string())?;
        let path = guard
            .downloaded_path
            .clone()
            .ok_or_else(|| "安装包尚未下载完成".to_string())?;
        (path, available)
    };

    let dir = updates_dir(&app)?;
    let expected_path = dir.join(&available.filename);
    if path != expected_path || !path.is_file() {
        return Err("安装包文件已丢失，请重新下载".into());
    }
    let dir_check = dir.clone();
    let filename = available.filename.clone();
    let expected_size = available.size_bytes;
    let expected_sha = available.sha256.clone();
    tokio::task::spawn_blocking(move || {
        verify_and_launch_installer(&dir_check, &filename, expected_size, &expected_sha)
    })
    .await
    .map_err(|e| format!("安装前校验失败：{e}"))??;
    #[cfg(windows)]
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub(crate) fn reveal_app_update_file(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    let path = {
        let guard = state
            .updater_runtime
            .inner
            .lock()
            .map_err(|_| "更新状态锁失败".to_string())?;
        guard
            .downloaded_path
            .clone()
            .ok_or_else(|| "尚未下载安装包".to_string())?
    };
    if !path.is_file() {
        return Err("安装包文件不存在".into());
    }
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|e| format!("打开文件夹失败：{e}"))
}

/// 通知前端更新设置变化；切换通道时先清空旧通道的检查结果，避免广播旧版本误弹窗。
pub(crate) fn notify_prefs_changed(app: &AppHandle, state: &RuntimeState, channel_changed: bool) {
    if channel_changed {
        if let Ok(mut guard) = state.updater_runtime.inner.lock() {
            if guard.active_download_id.is_none()
                && guard.phase != "downloading"
                && guard.phase != "verifying"
            {
                guard.check_generation = guard.check_generation.wrapping_add(1);
                guard.phase = "idle".into();
                guard.available = None;
                guard.downloaded_path = None;
                guard.downloaded_bytes = 0;
                guard.total_bytes = 0;
                guard.error = None;
                guard.prompted_version = None;
            }
        }
    }
    let _ = emit_snapshot(app, state);
    crate::desktop::tray_menu::refresh_now(app);
}

/// 供系统托盘菜单展示的聚合更新摘要（不发网络请求、不阻塞）。
pub(crate) fn tray_update_summary(state: &RuntimeState) -> Option<String> {
    let prefs = read_prefs_from_state(state);
    let app_version = state.updater_runtime.inner.lock().ok().and_then(|guard| {
        if guard.phase != "available" && guard.phase != "ready" {
            return None;
        }
        let version = guard.available.as_ref()?.version.clone();
        if prefs.ignored_version.as_deref() == Some(version.as_str()) {
            None
        } else {
            Some(version)
        }
    });
    let model_count =
        crate::application::official_models::count_available_model_updates(state, &prefs.ignored_model_versions);
    let plugin_count =
        crate::application::official_models::count_available_plugin_updates(state, &prefs.ignored_model_versions);
    let locale = crate::i18n::current();
    match (app_version, model_count, plugin_count) {
        (Some(_), m, p) if m > 0 && p > 0 => Some(match locale {
            crate::i18n::Locale::En => format!("Updates available (App + {m} models + {p} plugins)…"),
            crate::i18n::Locale::ZhHant => format!("發現可用更新（軟體 + {m} 個模型 + {p} 個外掛）…"),
            crate::i18n::Locale::ZhHans => format!("发现可用更新（软件 + {m} 个模型 + {p} 个插件）…"),
        }),
        (Some(_), m, 0) if m > 0 => Some(match locale {
            crate::i18n::Locale::En => format!("Updates available (App + {m} models)…"),
            crate::i18n::Locale::ZhHant => format!("發現可用更新（軟體 + {m} 個模型）…"),
            crate::i18n::Locale::ZhHans => format!("发现可用更新（软件 + {m} 个模型）…"),
        }),
        (Some(_), 0, p) if p > 0 => Some(match locale {
            crate::i18n::Locale::En => format!("Updates available (App + {p} plugins)…"),
            crate::i18n::Locale::ZhHant => format!("發現可用更新（軟體 + {p} 個外掛）…"),
            crate::i18n::Locale::ZhHans => format!("发现可用更新（软件 + {p} 个插件）…"),
        }),
        (Some(ver), 0, 0) => Some(match locale {
            crate::i18n::Locale::En => format!("New version v{ver} available…"),
            crate::i18n::Locale::ZhHant => format!("發現軟體新版本 v{ver}…"),
            crate::i18n::Locale::ZhHans => format!("发现软件新版本 v{ver}…"),
        }),
        (None, m, p) if m > 0 && p > 0 => Some(match locale {
            crate::i18n::Locale::En => format!("{m} model & {p} plugin updates available…"),
            crate::i18n::Locale::ZhHant => format!("發現 {m} 個模型與 {p} 個外掛更新…"),
            crate::i18n::Locale::ZhHans => format!("发现 {m} 个模型与 {p} 个插件更新…"),
        }),
        (None, m, 0) if m > 0 => Some(match locale {
            crate::i18n::Locale::En => format!("{m} local model updates available…"),
            crate::i18n::Locale::ZhHant => format!("發現 {m} 個本機模型更新…"),
            crate::i18n::Locale::ZhHans => format!("发现 {m} 个本地模型更新…"),
        }),
        (None, 0, p) if p > 0 => Some(match locale {
            crate::i18n::Locale::En => format!("{p} official plugin updates available…"),
            crate::i18n::Locale::ZhHant => format!("發現 {p} 個官方外掛更新…"),
            crate::i18n::Locale::ZhHans => format!("发现 {p} 个官方插件更新…"),
        }),
        _ => None,
    }
}

pub(crate) enum StandaloneCheckOutcome {
    UpToDate {
        source: Option<String>,
    },
    Available {
        source: String,
        available: AvailableUpdate,
        ready_path: Option<PathBuf>,
    },
}

pub(crate) async fn check_for_updates_standalone(
    current_version: &str,
    channel_pref: Option<&str>,
    updates_dir: &Path,
) -> Result<StandaloneCheckOutcome, String> {
    let channel = effective_channel(current_version, channel_pref);
    let (source, manifest) = match fetch_verified_manifest().await? {
        ManifestFetchOutcome::Found { source, manifest } => (source, manifest),
        ManifestFetchOutcome::NotPublishedYet => {
            return Ok(StandaloneCheckOutcome::UpToDate { source: None });
        }
    };
    let Some(release) = select_channel_release(&manifest, channel)? else {
        return Ok(StandaloneCheckOutcome::UpToDate {
            source: Some(source.into()),
        });
    };
    if compare_semver(&release.version, current_version)? != std::cmp::Ordering::Greater {
        return Ok(StandaloneCheckOutcome::UpToDate {
            source: Some(source.into()),
        });
    }
    let Some((platform_key, expected_ext)) = current_platform_spec() else {
        return Err("当前系统暂不支持应用内下载安装包".into());
    };
    let available = validate_and_build_available(release, platform_key, expected_ext)?;
    let mut ready_path = None;
    let candidate = updates_dir.join(&available.filename);
    if candidate.is_file() {
        let expected_size = available.size_bytes;
        let expected_sha = available.sha256.clone();
        let check_path = candidate.clone();
        if let Ok(Ok((size, sha))) =
            tokio::task::spawn_blocking(move || compute_sha256_blocking(check_path)).await
        {
            if size == expected_size && sha == expected_sha {
                ready_path = Some(candidate);
            }
        }
    }
    Ok(StandaloneCheckOutcome::Available {
        source: source.into(),
        available,
        ready_path,
    })
}

pub(crate) async fn download_update_standalone(
    available: &AvailableUpdate,
    updates_dir: &Path,
    cancel_flag: &CancellationFlag,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let Some((_, expected_ext)) = current_platform_spec() else {
        return Err("当前系统暂不支持应用内下载安装包".into());
    };
    validate_safe_installer_filename(&available.filename, expected_ext)?;
    if available.size_bytes == 0 || available.size_bytes > MAX_INSTALLER_BYTES {
        return Err("安装包大小超出允许范围".into());
    }
    let expected_sha = available.sha256.trim().to_ascii_lowercase();
    if expected_sha.len() != 64 || !expected_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("安装包校验哈希格式无效".into());
    }
    if available.urls.is_empty() {
        return Err("更新清单未提供安装包下载地址".into());
    }
    for url in &available.urls {
        validate_https_allowed_url(url)?;
    }

    tokio::fs::create_dir_all(updates_dir)
        .await
        .map_err(|e| format!("创建更新缓存目录失败：{e}"))?;
    let final_path = updates_dir.join(&available.filename);
    let part_path = updates_dir.join(format!("{}.part", available.filename));

    if final_path.is_file() {
        let check = final_path.clone();
        if let Ok(Ok((size, sha))) =
            tokio::task::spawn_blocking(move || compute_sha256_blocking(check)).await
        {
            if size == available.size_bytes && sha == expected_sha {
                on_progress(available.size_bytes, available.size_bytes);
                return Ok(final_path);
            }
        }
    }

    let mut last_errors = Vec::new();
    for url in &available.urls {
        let src = source_label_from_url(url);
        for fresh_retry in 0..2 {
            if cancel_flag.load(Ordering::Acquire) {
                return Err("CANCELLED".into());
            }
            let had_partial = tokio::fs::metadata(&part_path)
                .await
                .map(|m| m.len() > 0)
                .unwrap_or(false);
            if let Err(err) = download_from_url_core(
                url,
                &part_path,
                available.size_bytes,
                cancel_flag,
                |downloaded| on_progress(downloaded, available.size_bytes),
            )
            .await
            {
                if err == "CANCELLED" || cancel_flag.load(Ordering::Acquire) {
                    return Err("CANCELLED".into());
                }
                last_errors.push(format!("{src}: {err}"));
                break;
            }
            let check = part_path.clone();
            match tokio::task::spawn_blocking(move || compute_sha256_blocking(check))
                .await
                .map_err(|e| format!("校验任务异常：{e}"))
                .and_then(|res| res)
            {
                Ok((size, hash)) if size == available.size_bytes && hash == expected_sha => {
                    #[cfg(windows)]
                    if final_path.exists() {
                        let _ = tokio::fs::remove_file(&final_path).await;
                    }
                    tokio::fs::rename(&part_path, &final_path)
                        .await
                        .map_err(|e| format!("保存安装包失败：{e}"))?;
                    prune_other_installers(updates_dir, &available.filename);
                    return Ok(final_path);
                }
                Ok((size, _)) => {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    if had_partial && fresh_retry == 0 {
                        // 上一镜像残留的 .part 可能已损坏，清零后在本镜像重下一次。
                        continue;
                    }
                    last_errors.push(format!(
                        "{src}: 校验失败（大小或 SHA-256 不匹配，收到 {size} 字节）"
                    ));
                    break;
                }
                Err(e) => {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    last_errors.push(format!("{src}: {e}"));
                    break;
                }
            }
        }
    }
    Err(format!("下载安装包失败（{}）", last_errors.join("；")))
}

pub(crate) fn verify_and_launch_installer(
    updates_dir: &Path,
    filename: &str,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<(), String> {
    let Some((_, expected_ext)) = current_platform_spec() else {
        return Err("当前平台暂不支持自动唤起安装".into());
    };
    validate_safe_installer_filename(filename, expected_ext)?;
    let path = updates_dir.join(filename);
    if !path.is_file() {
        return Err("安装包文件已丢失，请重新下载".into());
    }
    let expected_sha = expected_sha256.trim().to_ascii_lowercase();
    let (size, sha) = compute_sha256_blocking(path.clone())?;
    if size != expected_size || sha != expected_sha {
        return Err("安装包完整性校验未通过，请重新下载".into());
    }
    #[cfg(windows)]
    {
        std::process::Command::new(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("启动安装程序失败：{e}"))?;
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("打开安装包失败：{e}"))?;
        return Ok(());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err("当前平台暂不支持自动唤起安装".into())
    }
}

/// 供测试和启动延迟检查使用。
pub(crate) fn schedule_startup_check(app: AppHandle) {
    #[cfg(feature = "performance-acceptance")]
    {
        let _ = app;
        return;
    }
    #[cfg(not(feature = "performance-acceptance"))]
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STARTUP_CHECK_DELAY).await;
        loop {
            let (auto_check, has_local_models, has_js_plugins) = {
                let state = app.state::<RuntimeState>();
                let auto = read_prefs_from_state(&state).auto_check;
                let (has_models, has_plugins) = state
                    .plugin_registry
                    .lock()
                    .map(|registry| {
                        (
                            !registry.installed_model_pack_versions().is_empty(),
                            !registry.installed_js_plugin_versions().is_empty(),
                        )
                    })
                    .unwrap_or((false, false));
                (auto, has_models, has_plugins)
            };
            if auto_check {
                let _ = run_check_for_updates(&app, false).await;
                if has_local_models {
                    let _ = crate::application::official_models::refresh_official_catalog(&app).await;
                }
                if has_js_plugins {
                    let _ = crate::application::official_models::refresh_official_plugin_catalog(&app).await;
                }
            }
            tokio::time::sleep(BACKGROUND_CHECK_INTERVAL).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn semver_comparison_handles_stable_and_prerelease() {
        assert_eq!(
            compare_semver("2.0.0", "2.0.0-beta.1").unwrap(),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_semver("2.0.0-beta.10", "2.0.0-beta.2").unwrap(),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_semver("2.0.1-beta.1", "2.0.0").unwrap(),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            compare_semver("2.0.0", "2.0.0").unwrap(),
            std::cmp::Ordering::Equal
        );
    }

    #[test]
    fn default_channel_follows_current_build() {
        assert_eq!(effective_channel("2.0.0", None), "stable");
        assert_eq!(effective_channel("2.0.0-beta.1", None), "beta");
        assert_eq!(effective_channel("2.0.0", Some("beta")), "beta");
        assert_eq!(effective_channel("2.0.0-beta.1", Some("stable")), "stable");
    }

    #[test]
    fn signed_manifest_verifies_and_rejects_tampering() {
        let signing_key = SigningKey::from_bytes(&[7_u8; 32]);
        let pub_b64 = STANDARD.encode(signing_key.verifying_key().to_bytes());
        let payload = serde_json::json!({
            "formatVersion": 1,
            "generatedAt": "2026-12-06T00:00:00.000Z",
            "channels": {
                "stable": {
                    "version": "2.0.0",
                    "tag": "v2.0.0",
                    "pubDate": "2026-12-06T00:00:00.000Z",
                    "prerelease": false,
                    "notes": "- 正式版",
                    "releaseUrl": "https://github.com/henjicc/say-it/releases/tag/v2.0.0",
                    "assets": {}
                },
                "beta": null
            }
        })
        .to_string();
        let sig = signing_key.sign(payload.as_bytes());
        let envelope = serde_json::json!({
            "formatVersion": 1,
            "keyId": "test-key",
            "payload": payload,
            "signature": STANDARD.encode(sig.to_bytes())
        });
        let raw = serde_json::to_vec(&envelope).unwrap();
        let manifest = verify_signed_manifest_with_key(&raw, "test-key", &pub_b64).unwrap();
        assert_eq!(manifest.channels.stable.as_ref().unwrap().version, "2.0.0");

        let tampered_env = serde_json::json!({
            "formatVersion": 1,
            "keyId": "test-key",
            "payload": payload.replace("2.0.0", "9.9.9"),
            "signature": STANDARD.encode(sig.to_bytes())
        });
        let tampered_raw = serde_json::to_vec(&tampered_env).unwrap();
        assert!(verify_signed_manifest_with_key(&tampered_raw, "test-key", &pub_b64).is_err());
    }

    #[test]
    fn channel_selection_picks_highest_for_beta_and_only_stable_for_stable() {
        let make_rel = |version: &str, prerelease: bool| ManifestRelease {
            version: version.into(),
            tag: format!("v{version}"),
            pub_date: "2026-12-06T00:00:00.000Z".into(),
            prerelease,
            notes: "- note".into(),
            release_url: format!("https://github.com/henjicc/say-it/releases/tag/v{version}"),
            assets: HashMap::new(),
        };
        let manifest = UpdateManifest {
            format_version: 1,
            generated_at: "2026-12-06T00:00:00.000Z".into(),
            channels: UpdateChannels {
                stable: Some(make_rel("2.0.0", false)),
                beta: Some(make_rel("2.0.1-beta.1", true)),
            },
        };
        assert_eq!(
            select_channel_release(&manifest, "stable").unwrap().unwrap().version,
            "2.0.0"
        );
        assert_eq!(
            select_channel_release(&manifest, "beta").unwrap().unwrap().version,
            "2.0.1-beta.1"
        );

        let stable_newer = UpdateManifest {
            format_version: 1,
            generated_at: "2026-12-06T00:00:00.000Z".into(),
            channels: UpdateChannels {
                stable: Some(make_rel("2.1.0", false)),
                beta: Some(make_rel("2.0.1-beta.1", true)),
            },
        };
        assert_eq!(
            select_channel_release(&stable_newer, "beta").unwrap().unwrap().version,
            "2.1.0"
        );
    }

    #[test]
    fn validates_urls_and_installer_filename() {
        assert!(validate_https_allowed_url("https://cnb.cool/henjicc/say-it/-/releases/download/v2.0.0/a.exe").is_ok());
        assert!(validate_https_allowed_url("https://github.com/henjicc/say-it/releases/download/v2.0.0/a.exe").is_ok());
        assert!(validate_https_allowed_url("http://cnb.cool/a.exe").is_err());
        assert!(validate_https_allowed_url("https://evil.example/a.exe").is_err());
        assert!(validate_safe_installer_filename("SayIt_2.0.0_x64-setup.exe", ".exe").is_ok());
        assert!(validate_safe_installer_filename("../SayIt.exe", ".exe").is_err());
        assert!(validate_safe_installer_filename("SayIt.dmg", ".exe").is_err());
    }

    #[test]
    fn validates_and_parses_ignored_model_versions() {
        let valid = serde_json::json!({
            "ignoredModelVersions": {
                "official.llama-polish-4b": "2.3.0"
            }
        });
        assert!(validate_updater_prefs_patch(&valid).is_ok());
        let parsed = parse_updater_prefs(&valid);
        assert_eq!(
            parsed.ignored_model_versions.get("official.llama-polish-4b").map(String::as_str),
            Some("2.3.0")
        );
        assert!(validate_updater_prefs_patch(&serde_json::json!({
            "ignoredModelVersions": "bad"
        })).is_err());
        assert!(validate_updater_prefs_patch(&serde_json::json!({
            "ignoredModelVersions": { "": "2.3.0" }
        })).is_err());
    }
}
