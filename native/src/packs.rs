use crate::{
    application::{LocalModelMode, Polish, Preferences, SpeechModel},
    engine::{self, Model},
};
use nsh_core::prelude::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

fn model_packs_root() -> Option<PathBuf> {
    crate::settings_ext::cached_effective_data_dir().map(|d| d.join("model-packs"))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pack {
    Speech(SpeechModel),
    Text(Polish),
    Punctuation,
}

#[derive(Deserialize)]
struct Document {
    manifest: Manifest,
}
#[derive(Deserialize, Clone)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    models: Vec<Capability>,
    #[serde(rename = "modelPack")]
    pub data: Data,
}
#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
struct Capability {
    supports_alignment_timestamps: bool,
    supports_vocabulary: bool,
    supports_context: bool,
}
impl Manifest {
    pub fn word_timing(&self) -> bool {
        self.models.iter().any(|m| m.supports_alignment_timestamps)
    }
    pub fn hotwords(&self) -> bool {
        self.models.iter().any(|m| m.supports_vocabulary)
    }
    pub fn supports_context(&self) -> bool {
        self.models.iter().any(|m| m.supports_context)
    }
}
#[derive(Deserialize, Clone)]
pub struct Data {
    pub engine: String,
    pub params: serde_json::Value,
    pub files: Vec<Entry>,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub path: String,
    pub size_bytes: u64,
    sha256: String,
    download: Download,
}
#[derive(Deserialize, Clone)]
struct Download {
    url: String,
}

impl Pack {
    pub fn mode(self, p: &Preferences) -> LocalModelMode {
        p.local_model_modes
            .get(&self.manifest().id)
            .copied()
            .unwrap_or_default()
    }

    pub fn ensure_enabled(self, p: &Preferences) -> Result<(), String> {
        if self.mode(p) == LocalModelMode::Off {
            return Err(format!(
                "{} 已停用，请在本地模型页启用",
                self.manifest().name
            ));
        }
        Ok(())
    }

    pub const ALL: [Self; 11] = [
        Self::Speech(SpeechModel::Cohere),
        Self::Speech(SpeechModel::Qwen17),
        Self::Speech(SpeechModel::CohereNano),
        Self::Speech(SpeechModel::Qwen06),
        Self::Speech(SpeechModel::FunAsr),
        Self::Speech(SpeechModel::SenseVoice),
        Self::Speech(SpeechModel::Paraformer),
        Self::Text(Polish::Large),
        Self::Text(Polish::Balanced),
        Self::Text(Polish::Light),
        Self::Punctuation,
    ];
    fn source(self) -> (&'static str, &'static str) {
        match self {
            Self::Speech(SpeechModel::Cohere) => (
                "cohere-transcribe-2.0",
                include_str!("../../model-packs/cohere-transcribe-2.0-q5.json"),
            ),
            Self::Speech(SpeechModel::Qwen17) => (
                "qwen3-asr-1.7b",
                include_str!("../../model-packs/qwen3-asr-1.7b-q5.json"),
            ),
            Self::Speech(SpeechModel::CohereNano) => (
                "cohere-transcribe-2.0-nano",
                include_str!("../../model-packs/cohere-transcribe-2.0-nano-q8.json"),
            ),
            Self::Speech(SpeechModel::Qwen06) => (
                "qwen3-asr-0.6b",
                include_str!("../../model-packs/qwen3-asr-0.6b-q5.json"),
            ),
            Self::Speech(SpeechModel::FunAsr) => (
                "funasr-nano-ctc",
                include_str!("../../model-packs/funasr-nano-ctc-int8.json"),
            ),
            Self::Speech(SpeechModel::SenseVoice) => (
                "sensevoice-small",
                include_str!("../../model-packs/sensevoice-small-int8.json"),
            ),
            Self::Speech(SpeechModel::Paraformer) => (
                "paraformer-online",
                include_str!("../../model-packs/paraformer-online-int8.json"),
            ),
            Self::Punctuation => (
                "ct-punct-zh-en",
                include_str!("../../model-packs/ct-punct-zh-en-int8.json"),
            ),
            Self::Text(Polish::Large) => (
                "polish-9b",
                include_str!("../../model-packs/polish-9b-q4.json"),
            ),
            Self::Text(Polish::Balanced) => (
                "polish-4b",
                include_str!("../../model-packs/polish-4b-q4.json"),
            ),
            Self::Text(Polish::Light) => (
                "polish-1.7b",
                include_str!("../../model-packs/polish-1.7b-q5.json"),
            ),
        }
    }
    pub fn manifest(self) -> &'static Manifest {
        static CATALOG: LazyLock<[Manifest; Pack::ALL.len()]> = LazyLock::new(|| {
            Pack::ALL.map(|v| {
                serde_json::from_str::<Document>(v.source().1)
                    .expect("内置模型清单格式错误")
                    .manifest
            })
        });
        &CATALOG[Self::ALL.iter().position(|p| *p == self).unwrap()]
    }
    pub fn from_official_manifest(
        id: &str,
        version: &str,
        files: &std::collections::BTreeMap<String, (u64, String)>,
    ) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|pack| {
                let trusted = pack.manifest();
                trusted.id == id
                    && trusted.version == version
                    && files.len() == trusted.data.files.len()
                    && trusted.data.files.iter().all(|f| {
                        files.get(&f.path).is_some_and(|(bytes, hash)| {
                            *bytes == f.size_bytes && hash.eq_ignore_ascii_case(&f.sha256)
                        })
                    })
            })
            .ok_or_else(|| {
                "模型版本或权重与内置目录不一致，请在「本地模型」中选择支持的版本".into()
            })
    }
    pub fn size(self) -> u64 {
        self.manifest()
            .data
            .files
            .iter()
            .map(|f| f.size_bytes)
            .sum()
    }
    fn validate_manifest(self, manifest: &Manifest) -> bool {
        let catalog = self.manifest();
        manifest.id == catalog.id
            && manifest.data.engine == catalog.data.engine
            && !manifest.data.files.is_empty()
            && manifest.data.params.is_object()
            && manifest.data.files.iter().all(|file| {
                safe_model_file_path(&file.path).is_some()
                    && file.size_bytes > 0
                    && file.sha256.len() == 64
                    && file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    }
    fn beta_manifest_path(self) -> Option<PathBuf> {
        model_packs_root().map(|root| root.join(format!("{}.manifest.json", self.source().0)))
    }
    fn beta_manifest(self) -> Option<Manifest> {
        let root = model_packs_root()?;
        let path = self.beta_manifest_path()?;
        let bytes = fs::read(path).ok()?;
        let manifest = serde_json::from_slice::<Manifest>(&bytes).ok()?;
        (self.validate_manifest(&manifest)
            && self.complete_with(&manifest, &self.installed_with(&manifest, &root)))
        .then_some(manifest)
    }
    fn external_manifest(self, p: &Preferences) -> Option<Manifest> {
        let root = engine::model_root(p);
        let path = root
            .parent()?
            .join("plugins")
            .join(self.manifest().id.clone())
            .join("manifest.json");
        let bytes = fs::read(path).ok()?;
        let manifest = serde_json::from_slice::<Manifest>(&bytes).ok()?;
        self.validate_manifest(&manifest).then_some(manifest)
    }
    pub fn has_external_manifest(self, p: &Preferences) -> bool {
        self.beta_manifest().is_none() && self.external_manifest(p).is_some()
    }
    pub fn manifest_for(self, p: &Preferences) -> Manifest {
        self.beta_manifest()
            .or_else(|| self.external_manifest(p))
            .unwrap_or_else(|| self.manifest().clone())
    }
    pub fn size_for(self, p: &Preferences) -> u64 {
        self.manifest_for(p)
            .data
            .files
            .iter()
            .map(|file| file.size_bytes)
            .sum()
    }
    fn installed_with(self, manifest: &Manifest, root: &Path) -> PathBuf {
        root.join(format!("{}-{}", self.source().0, manifest.version))
    }
    fn installed(self, root: &Path) -> PathBuf {
        self.installed_with(self.manifest(), root)
    }
    fn complete(self, dir: &Path) -> bool {
        self.complete_with(self.manifest(), dir)
    }
    fn complete_with(self, manifest: &Manifest, dir: &Path) -> bool {
        manifest.data.files.iter().all(|entry| {
            dir.join(&entry.path)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == entry.size_bytes)
        })
    }
    fn candidates(self, p: &Preferences) -> Vec<PathBuf> {
        let mut dirs = Vec::with_capacity(4);
        if let Some(root) = crate::settings_ext::cached_effective_data_dir() {
            let packs_dir = root.join("model-packs");
            let active = self.installed_with(&self.manifest_for(p), &packs_dir);
            dirs.push(active.clone());
            let builtin = self.installed(&packs_dir);
            if builtin != active {
                dirs.push(builtin);
            }
        }
        let root = engine::model_root(p);
        dirs.push(root.join(self.source().0));
        dirs.push(root.join(self.manifest().id.as_str()));
        dirs
    }
    /// 只有清单中的全部权重都存在且大小匹配时才算已下载。
    pub fn directory_present(self, p: &Preferences) -> bool {
        let manifest = self.manifest_for(p);
        self.candidates(p)
            .iter()
            .any(|dir| dir.is_dir() && self.complete_with(&manifest, dir))
    }
    pub fn dir(self, p: &Preferences) -> PathBuf {
        let manifest = self.manifest_for(p);
        for dir in self.candidates(p) {
            if self.complete_with(&manifest, &dir) {
                return dir;
            }
        }
        engine::model_root(p).join(self.source().0)
    }
    pub fn status(self, models: engine::Models) -> Model {
        let ready = match self {
            Self::Speech(m) => models.has(m),
            Self::Text(model) => return models.polish[model as usize],
            Self::Punctuation => models.punctuation,
        };
        if ready {
            Model::Current
        } else {
            Model::Missing
        }
    }

    /// 卸载本地模型包：先同步释放常驻句柄与进程，再安全移除本地权重目录及 OTA 清单。
    pub fn uninstall(self, p: &Preferences) -> Result<(), String> {
        let _write_guard = crate::settings_ext::try_enter_data_write()?;
        crate::engine::residency::release_pack_blocking(self);
        let mut removed = false;
        let packs_root = model_packs_root();
        let allowed_roots: Vec<PathBuf> = [
            packs_root.clone(),
            Some(engine::model_root(p)),
        ]
        .into_iter()
        .flatten()
        .filter_map(|r| fs::canonicalize(&r).ok())
        .collect();
        let mut targets = self.candidates(p);
        if let Some(pr) = packs_root.as_ref()
            && let Ok(entries) = fs::read_dir(pr)
        {
            let prefix = format!("{}-", self.source().0);
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir()
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| n.starts_with(&prefix))
                    && !targets.contains(&path)
                {
                    targets.push(path);
                }
            }
        }
        for candidate in targets {
            if !candidate.is_dir() {
                continue;
            }
            let Ok(canon) = fs::canonicalize(&candidate) else {
                continue;
            };
            // 仅允许删除受管模型根目录下的子目录，防止误删符号链接外部路径。
            let safe = allowed_roots
                .iter()
                .any(|root| canon.starts_with(root) && canon != *root);
            if !safe {
                continue;
            }
            fs::remove_dir_all(&canon)
                .map_err(|e| format!("卸载模型失败（请确认模型未在使用中）：{e}"))?;
            removed = true;
        }
        if let Some(mpath) = self.beta_manifest_path()
            && mpath.is_file()
        {
            let _ = fs::remove_file(mpath);
        }
        if !removed {
            return Err("未找到可卸载的本地模型目录".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnlineModelUpdate {
    pub id: String,
    pub version: String,
    pub size_bytes: u64,
    pub notes: String,
}

const OFFICIAL_CATALOG_URL: &str =
    "https://modelscope.cn/models/henjicc/sayit-models/resolve/master/catalog.json";
const MAX_CATALOG_BYTES: usize = 256 * 1024;
const HASH_REMEMBER_MIN_BYTES: u64 = 1024 * 1024;

#[derive(Default)]
struct HashCache {
    loaded_from: Option<PathBuf>,
    entries: std::collections::HashMap<(String, u64, u128), String>,
}

static HASH_CACHE: LazyLock<std::sync::Mutex<HashCache>> = LazyLock::new(Default::default);

fn hash_cache_file() -> Option<PathBuf> {
    crate::settings_ext::cached_effective_data_dir().map(|d| d.join("model-hashes.json"))
}

fn ensure_hash_cache_loaded(cache: &mut HashCache) {
    let Some(file) = hash_cache_file() else {
        return;
    };
    if cache.loaded_from.as_ref() == Some(&file) {
        return;
    }
    cache.entries.clear();
    if let Ok(bytes) = fs::read(&file)
        && let Ok(saved) = serde_json::from_slice::<Vec<(String, u64, String, String)>>(&bytes)
    {
        for (path_key, size, mtime, hash) in saved {
            if let Ok(ns) = mtime.parse::<u128>() {
                cache.entries.insert((path_key, size, ns), hash);
            }
        }
    }
    cache.loaded_from = Some(file);
}

fn persist_hash_cache(cache: &HashCache) {
    let Some(file) = cache.loaded_from.as_ref() else {
        return;
    };
    let Ok(_write_guard) = crate::settings_ext::try_enter_data_write() else {
        return;
    };
    let rows: Vec<(&str, u64, String, &str)> = cache
        .entries
        .iter()
        .map(|((path_key, sz, mt), h)| (path_key.as_str(), *sz, mt.to_string(), h.as_str()))
        .collect();
    if let Ok(bytes) = serde_json::to_vec(&rows) {
        let _ = crate::services::write_private_file_atomically(file, &bytes);
    }
}

fn file_sha256_cached(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0u128, |d| d.as_nanos());
    let path_key = fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned();
    if size >= HASH_REMEMBER_MIN_BYTES
        && let Ok(mut guard) = HASH_CACHE.lock()
    {
        ensure_hash_cache_loaded(&mut guard);
        if let Some(hit) = guard.entries.get(&(path_key.clone(), size, mtime)) {
            return Ok(hit.clone());
        }
    }
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = std::io::Read::read(&mut file, &mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if size >= HASH_REMEMBER_MIN_BYTES
        && let Ok(mut guard) = HASH_CACHE.lock()
    {
        ensure_hash_cache_loaded(&mut guard);
        guard.entries.insert((path_key, size, mtime), hex.clone());
        persist_hash_cache(&guard);
    }
    Ok(hex)
}

/// 重新扫描时核验已安装模型包中所有权重的 SHA256（大文件命中缓存，改动或损坏即检出）。
pub fn verify_installed_hashes(p: &Preferences) -> Vec<(Pack, String)> {
    let mut problems = Vec::new();
    for pack in Pack::ALL {
        let manifest = pack.manifest_for(p);
        let dir = pack.dir(p);
        if !pack.complete_with(&manifest, &dir) {
            continue;
        }
        for entry in &manifest.data.files {
            let file_path = dir.join(&entry.path);
            match file_sha256_cached(&file_path) {
                Ok(actual) if actual.eq_ignore_ascii_case(&entry.sha256) => {}
                Ok(_) => {
                    problems.push((pack, format!("{} 校验和不一致，请重新下载", entry.path)));
                    break;
                }
                Err(e) => {
                    problems.push((pack, format!("校验 {} 失败：{e}", entry.path)));
                    break;
                }
            }
        }
    }
    problems
}

fn is_forbidden_v4(v4: std::net::Ipv4Addr) -> bool {
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_multicast()
        || v4.is_broadcast()
}

fn is_forbidden_redirect_host(host: &str) -> bool {
    let lower = host
        .trim()
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if lower.is_empty()
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
    {
        return true;
    }
    if let Ok(ip) = lower.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => is_forbidden_v4(v4),
            std::net::IpAddr::V6(v6) => {
                if let Some(v4) = v6.to_ipv4_mapped() {
                    return is_forbidden_v4(v4);
                }
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        };
    }
    false
}

fn build_download_client(no_proxy: bool) -> Result<reqwest::Client, String> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("下载重定向次数过多");
        }
        let url = attempt.url();
        if url.scheme() != "https" {
            return attempt.error("拒绝非 HTTPS 下载重定向");
        }
        if url
            .host_str()
            .is_none_or(is_forbidden_redirect_host)
        {
            return attempt.error("拒绝指向本地或私网地址的下载重定向");
        }
        attempt.follow()
    });
    let mut builder = reqwest::Client::builder()
        .https_only(true)
        .user_agent(format!("SayIt/{}", env!("CARGO_PKG_VERSION")))
        .redirect(policy)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(45));
    if no_proxy {
        builder = builder.no_proxy();
    }
    builder.build().map_err(|_| "无法初始化下载".into())
}

fn semver_newer(remote: &str, local: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches('v')
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse::<u64>().ok())
            .collect()
    };
    let r = parse(remote);
    let l = parse(local);
    for i in 0..r.len().max(l.len()) {
        let rv = r.get(i).copied().unwrap_or(0);
        let lv = l.get(i).copied().unwrap_or(0);
        if rv != lv {
            return rv > lv;
        }
    }
    false
}

async fn fetch_online_catalog_updates() -> Result<std::collections::BTreeMap<String, OnlineModelUpdate>, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RemoteCatalog {
        #[serde(default = "default_catalog_format")]
        format_version: u32,
        packs: Vec<RemotePack>,
    }
    fn default_catalog_format() -> u32 {
        1
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RemotePack {
        id: String,
        version: String,
        #[serde(default)]
        size_bytes: u64,
        #[serde(default)]
        notes: Option<String>,
    }
    let client = build_download_client(false)?;
    let mut resp = match client.get(OFFICIAL_CATALOG_URL).send().await {
        Ok(r) => r,
        Err(_) => {
            let direct = build_download_client(true)?;
            direct
                .get(OFFICIAL_CATALOG_URL)
                .send()
                .await
                .map_err(|_| "连接官方模型目录失败".to_owned())?
        }
    };
    if !resp.status().is_success() {
        return Err(format!("读取官方模型目录失败（HTTP {}）", resp.status().as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > MAX_CATALOG_BYTES as u64) {
        return Err("官方模型目录体积超限".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| "读取官方模型目录失败".to_owned())?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_CATALOG_BYTES {
            return Err("官方模型目录体积超限".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let catalog: RemoteCatalog =
        serde_json::from_slice(&bytes).map_err(|_| "官方模型目录格式无效".to_owned())?;
    if catalog.format_version != 1 {
        return Err("官方模型目录格式已更新，请升级软件".into());
    }
    let mut updates = std::collections::BTreeMap::new();
    for remote in catalog.packs {
        if Pack::ALL.into_iter().any(|p| p.manifest().id == remote.id) {
            updates.insert(
                remote.id.clone(),
                OnlineModelUpdate {
                    id: remote.id,
                    version: remote.version,
                    size_bytes: remote.size_bytes,
                    notes: remote.notes.unwrap_or_default(),
                },
            );
        }
    }
    Ok(updates)
}

pub(crate) fn safe_model_file_path(value: &str) -> Option<&Path> {
    let path = Path::new(value);
    if value.trim().is_empty()
        || value.contains('\\')
        || path.is_absolute()
        || path.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return None;
    }
    Some(path)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Run,
    Pause,
    Cancel,
}
#[derive(Clone, Copy, PartialEq)]
pub struct Progress {
    pub pack: Pack,
    pub bytes: u64,
    pub command: Command,
}

#[derive(Clone, PartialEq, Debug)]
struct DownloadJob {
    pack: Pack,
    update: Option<OnlineModelUpdate>,
}

#[derive(Clone, Copy)]
pub struct Manager {
    pub progress: Signal<Option<Progress>>,
    pub queued: Signal<Vec<Pack>>,
    pub error: Signal<Option<(Pack, String)>>,
    pub online_updates: Signal<std::collections::BTreeMap<String, OnlineModelUpdate>>,
    pending_jobs: Stored<std::collections::VecDeque<DownloadJob>>,
    start: Stored<mpsc::UnboundedSender<DownloadJob>>,
    control: Stored<watch::Sender<Command>>,
}
impl Manager {
    pub fn new(
        persist: bool,
        available: Signal<engine::Models>,
        prefs: Signal<Preferences>,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<DownloadJob>();
        let (control, _) = watch::channel(Command::Run);
        let manager = Self {
            progress: signal(None),
            queued: signal(Vec::new()),
            error: signal(None),
            online_updates: signal(std::collections::BTreeMap::new()),
            pending_jobs: stored(std::collections::VecDeque::new()),
            start: stored(tx),
            control: stored(control),
        };
        if persist {
            let _ = crate::settings_ext::effective_data_dir();
            manager.refresh_online_catalog();
            // 任务属于托盘应用，切页或关掉主窗口后继续接收进度。
            spawn(async move {
                while let Some(job) = rx.recv().await {
                    let pack = job.pack;
                    let control = manager.control.with(|tx| tx.subscribe());
                    let (report, mut updates) = mpsc::unbounded_channel();
                    let work = nsh_core::element::blocking(move || install(job, control, report));
                    tokio::pin!(work);
                    let result = loop {
                        tokio::select! {
                            Some(bytes)=updates.recv()=>manager.progress.update(|p|if let Some(p)=p{p.bytes=bytes}),
                            done=&mut work=>break done.map_err(|e|e.to_string()).and_then(|r|r)
                        }
                    };
                    if matches!(result, Ok(true)) {
                        available.set(engine::Models::detect(&prefs.get_untracked()));
                    }
                    let next_job = manager.pending_jobs.with(|jobs| {
                        if !matches!(result, Ok(true)) {
                            jobs.clear();
                            None
                        } else {
                            jobs.pop_front()
                        }
                    });
                    let queued_packs: Vec<Pack> = manager
                        .pending_jobs
                        .with(|jobs| jobs.iter().map(|j| j.pack).collect());
                    manager.queued.set(queued_packs);
                    if let Some(next) = next_job {
                        manager.begin(next);
                        continue;
                    }
                    if let Err(e) = result {
                        manager.error.set(Some((pack, e)))
                    }
                    manager.progress.set(None);
                }
            });
        }
        manager
    }
    pub fn visible_update_for(
        self,
        pack: Pack,
        p: &Preferences,
        installed: engine::Models,
    ) -> Option<OnlineModelUpdate> {
        if pack.status(installed) != Model::Current {
            return None;
        }
        let manifest = pack.manifest_for(p);
        self.online_updates.with(|map| {
            let upd = map.get(&manifest.id)?;
            if !semver_newer(&upd.version, &manifest.version) {
                return None;
            }
            if p.ignored_model_updates.get(&upd.id).map(String::as_str)
                == Some(upd.version.as_str())
            {
                return None;
            }
            Some(upd.clone())
        })
    }
    pub fn visible_update_count(self, p: &Preferences, installed: engine::Models) -> usize {
        Pack::ALL
            .into_iter()
            .filter(|&pack| self.visible_update_for(pack, p, installed).is_some())
            .count()
    }
    pub fn visible_update_count_untracked(
        self,
        p: &Preferences,
        installed: engine::Models,
    ) -> usize {
        Pack::ALL
            .into_iter()
            .filter(|&pack| {
                if pack.status(installed) != Model::Current {
                    return false;
                }
                let manifest = pack.manifest_for(p);
                self.online_updates.with_untracked(|map| {
                    map.get(&manifest.id).is_some_and(|upd| {
                        semver_newer(&upd.version, &manifest.version)
                            && p.ignored_model_updates.get(&upd.id).map(String::as_str)
                                != Some(upd.version.as_str())
                    })
                })
            })
            .count()
    }
    pub fn refresh_online_catalog(self) {
        spawn(async move {
            let res = nsh_core::element::blocking(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())
                    .and_then(|rt| rt.block_on(fetch_online_catalog_updates()))
            })
            .await;
            if let Ok(Ok(map)) = res {
                let _ = self.online_updates.try_set(map);
            }
        });
    }
    fn enqueue_jobs(self, jobs: Vec<DownloadJob>) {
        let mut iter = jobs.into_iter();
        let Some(first) = iter.next() else {
            return;
        };
        if let Some(active) = self.progress.get_untracked() {
            // 已在下载中时把新请求的模型包追加进队列，不丢弃用户点击（对齐主分支）。
            let queued_packs = self.pending_jobs.with(|q| {
                for job in std::iter::once(first).chain(iter) {
                    if job.pack != active.pack && !q.iter().any(|x| x.pack == job.pack) {
                        q.push_back(job);
                    }
                }
                q.iter().map(|j| j.pack).collect::<Vec<_>>()
            });
            self.queued.set(queued_packs);
            return;
        }
        self.error.set(None);
        let queued_packs = self.pending_jobs.with(|q| {
            q.clear();
            for job in iter {
                if job.pack != first.pack && !q.iter().any(|x| x.pack == job.pack) {
                    q.push_back(job);
                }
            }
            q.iter().map(|j| j.pack).collect::<Vec<_>>()
        });
        self.queued.set(queued_packs);
        self.begin(first)
    }
    pub fn download(self, packs: &[Pack]) {
        let jobs = packs
            .iter()
            .copied()
            .map(|pack| DownloadJob { pack, update: None })
            .collect();
        self.enqueue_jobs(jobs);
    }
    pub fn update_pack(self, pack: Pack, update: OnlineModelUpdate) {
        self.enqueue_jobs(vec![DownloadJob {
            pack,
            update: Some(update),
        }]);
    }
    pub fn cancel_queued(self, pack: Pack) {
        let queued_packs = self.pending_jobs.with(|q| {
            q.retain(|j| j.pack != pack);
            q.iter().map(|j| j.pack).collect::<Vec<_>>()
        });
        self.queued.set(queued_packs);
    }
    fn begin(self, job: DownloadJob) {
        let pack = job.pack;
        self.control.with(|c| c.send_replace(Command::Run));
        self.progress.set(Some(Progress {
            pack,
            bytes: 0,
            command: Command::Run,
        }));
        if self.start.with(|tx| tx.send(job)).is_err() {
            self.pending_jobs.with(|q| q.clear());
            self.queued.set(Vec::new());
            self.progress.set(None);
            self.error.set(Some((pack, "下载任务不可用".into())))
        }
    }
    pub fn command(self, cmd: Command) {
        if cmd == Command::Cancel {
            self.pending_jobs.with(|q| q.clear());
            self.queued.set(Vec::new())
        }
        self.control.with(|c| c.send_replace(cmd));
        self.progress.update(|p| {
            if let Some(p) = p {
                p.command = cmd
            }
        })
    }
}

#[cfg(test)]
fn advance(pending: &mut Vec<Pack>, result: &Result<bool, String>) -> Option<Pack> {
    if !matches!(result, Ok(true)) {
        pending.clear()
    }
    if pending.is_empty() {
        None
    } else {
        Some(pending.remove(0))
    }
}

fn validate_remote_manifest(pack: Pack, manifest: &Manifest, expected_version: &str) -> Result<(), String> {
    if !pack.validate_manifest(manifest) || manifest.version != expected_version {
        return Err("远端模型清单版本或内容校验失败".into());
    }
    for file in &manifest.data.files {
        let parsed = reqwest::Url::parse(&file.download.url)
            .map_err(|_| format!("模型文件 {} 的下载地址无效", file.path))?;
        if parsed.scheme() != "https"
            || parsed.host_str().is_none_or(is_forbidden_redirect_host)
        {
            return Err(format!("拒绝不安全的模型下载地址：{}", file.path));
        }
    }
    Ok(())
}

fn install(
    job: DownloadJob,
    control: watch::Receiver<Command>,
    report: mpsc::UnboundedSender<u64>,
) -> Result<bool, String> {
    let pack = job.pack;
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let root = model_packs_root().ok_or("无法定位测试版数据目录")?;
    let (manifest, raw_manifest_json): (Manifest, Option<String>) = if let Some(upd) = job.update {
        let raw = crate::plugins::fetch_official_model_manifest(&upd.id, &upd.version)?;
        let parsed: Manifest =
            serde_json::from_str(&raw).map_err(|e| format!("解析官方模型清单失败：{e}"))?;
        validate_remote_manifest(pack, &parsed, &upd.version)?;
        // 更新前同步释放旧模型常驻句柄，防止替换权重目录时文件被占用。
        crate::engine::residency::release_pack_blocking(pack);
        (parsed, Some(raw))
    } else {
        (pack.manifest().clone(), None)
    };
    let dest = pack.installed_with(&manifest, &root);
    if raw_manifest_json.is_none() && pack.complete_with(&manifest, &dest) {
        return Ok(true);
    }
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let stage = root.join(format!(".part-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
        .and_then(|rt| rt.block_on(transfer(&manifest, &stage, control, report)))
        .and_then(|ready| {
            if ready {
                // 损坏的版本保留在同一模型目录，只有新文件全部校验通过才切换。
                if dest.try_exists().map_err(|e| e.to_string())? {
                    let backup = root.join(format!(".incomplete-{}", uuid::Uuid::new_v4()));
                    fs::rename(&dest, &backup).map_err(|e| e.to_string())?;
                    if let Err(error) = fs::rename(&stage, &dest) {
                        fs::rename(&backup, &dest)
                            .map_err(|restore| format!("安装失败：{error}，恢复失败：{restore}"))?;
                        return Err(error.to_string());
                    }
                    // 原子切换成功后清理旧版本备份目录，避免占用数 GB 磁盘空间。
                    let _ = fs::remove_dir_all(&backup);
                } else {
                    fs::rename(&stage, &dest).map_err(|e| e.to_string())?
                }
                if let Some(raw_json) = raw_manifest_json.as_deref()
                    && let Some(mpath) = pack.beta_manifest_path()
                {
                    crate::services::write_private_file_atomically(&mpath, raw_json.as_bytes())?;
                    // 清理同模型包的旧版本目录，释放磁盘空间。
                    let prefix = format!("{}-", pack.source().0);
                    if let Ok(entries) = fs::read_dir(&root) {
                        for entry in entries.flatten() {
                            let path = entry.path();
                            if path.is_dir()
                                && path != dest
                                && entry
                                    .file_name()
                                    .to_str()
                                    .is_some_and(|n| n.starts_with(&prefix))
                            {
                                let _ = fs::remove_dir_all(path);
                            }
                        }
                    }
                }
            }
            Ok(ready)
        });
    if !matches!(result, Ok(true)) {
        fs::remove_dir_all(&stage).map_err(|e| format!("清理未完成的下载失败：{e}"))?;
    }
    result
}

fn checked_write(
    entry: &Entry,
    output: &mut impl Write,
    hasher: &mut Sha256,
    offset: &mut u64,
    chunk: &[u8],
) -> Result<(), String> {
    if chunk.len() as u64 > entry.size_bytes - *offset {
        return Err("下载文件超出清单大小".into());
    }
    output.write_all(chunk).map_err(|e| e.to_string())?;
    hasher.update(chunk);
    *offset += chunk.len() as u64;
    Ok(())
}
fn verify(entry: &Entry, offset: u64, hasher: Sha256) -> Result<(), String> {
    if offset != entry.size_bytes
        || hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            != entry.sha256
    {
        return Err(format!("{} 校验失败，请重新下载", entry.path));
    }
    Ok(())
}

async fn transfer(
    manifest: &Manifest,
    stage: &Path,
    mut control: watch::Receiver<Command>,
    report: mpsc::UnboundedSender<u64>,
) -> Result<bool, String> {
    let mut client = build_download_client(false)?;
    let mut direct_fallback = false;
    let mut total = 0;
    let mut last = Instant::now();
    for entry in &manifest.data.files {
        let file_dest = stage.join(&entry.path);
        if let Some(parent) = file_dest.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut output = fs::File::create_new(&file_dest).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut offset = 0;
        // 暂停时释放连接，恢复时保留本地校验状态。服务端不支持 Range 时从头重读当前文件。
        'resume: loop {
            if control.wait_for(|c| *c != Command::Pause).await.is_err()
                || *control.borrow() == Command::Cancel
            {
                return Ok(false);
            }
            if offset == entry.size_bytes {
                break;
            }
            let send_once = |cli: &reqwest::Client| {
                let mut req = cli.get(&entry.download.url);
                if offset > 0 {
                    req = req.header(reqwest::header::RANGE, format!("bytes={offset}-"));
                }
                req.send()
            };
            let res_attempt = tokio::select! {
                biased;
                _=control.changed()=>continue,
                r=send_once(&client)=>r,
            };
            let mut res = match res_attempt {
                Ok(r) => r,
                Err(_) if !direct_fallback => {
                    // 系统代理失效时自动回退直连客户端重试一次（对齐 shared_http.rs）。
                    client = build_download_client(true)?;
                    direct_fallback = true;
                    tokio::select! {
                        biased;
                        _=control.changed()=>continue,
                        r=send_once(&client)=>r.map_err(|_|"连接下载服务失败，请检查网络")?
                    }
                }
                Err(_) => return Err("连接下载服务失败，请检查网络".into()),
            };
            match res.status() {
                reqwest::StatusCode::OK if offset > 0 => {
                    output.set_len(0).map_err(|e| e.to_string())?;
                    std::io::Seek::rewind(&mut output).map_err(|e| e.to_string())?;
                    offset = 0;
                    hash = Sha256::new()
                }
                reqwest::StatusCode::OK | reqwest::StatusCode::PARTIAL_CONTENT => {}
                code => return Err(format!("下载失败（HTTP {}）", code.as_u16())),
            }
            loop {
                let next = tokio::select! {
                    biased;
                    _=control.changed()=>continue 'resume,
                    chunk=res.chunk()=>chunk.map_err(|_|"下载中断，请重试")?
                };
                let Some(chunk) = next else { break 'resume };
                checked_write(entry, &mut output, &mut hash, &mut offset, &chunk)?;
                if last.elapsed() >= Duration::from_millis(80) {
                    report.send(total + offset).map_err(|_| "下载窗口已退出")?;
                    last = Instant::now();
                }
            }
        }
        verify(entry, offset, hash)?;
        output.sync_all().map_err(|e| e.to_string())?;
        total += offset;
    }
    Ok(control
        .wait_for(|v| *v != Command::Pause)
        .await
        .is_ok_and(|v| *v == Command::Run))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_only_starts_the_next_pack_after_success() {
        let mut pending = vec![Pack::Speech(SpeechModel::SenseVoice), Pack::Punctuation];
        assert_eq!(
            advance(&mut pending, &Ok(true)),
            Some(Pack::Speech(SpeechModel::SenseVoice))
        );
        assert_eq!(pending, [Pack::Punctuation]);
        for end in [Ok(false), Err("校验失败".into())] {
            let mut tail = pending.clone();
            assert_eq!(advance(&mut tail, &end), None);
            assert!(tail.is_empty());
        }
    }
    #[test]
    fn official_manifest_requires_catalog_identity_and_exact_weights() {
        let pack = Pack::Punctuation;
        let m = pack.manifest();
        let mut files = m
            .data
            .files
            .iter()
            .map(|f| (f.path.clone(), (f.size_bytes, f.sha256.clone())))
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(
            Pack::from_official_manifest(&m.id, &m.version, &files).unwrap(),
            pack
        );
        files.values_mut().next().unwrap().1.clear();
        assert!(Pack::from_official_manifest(&m.id, &m.version, &files).is_err());
    }

    #[test]
    fn external_manifest_paths_must_stay_inside_the_model_package() {
        assert!(safe_model_file_path("weights/model.gguf").is_some());
        for path in ["../model.gguf", "weights\\model.gguf", "C:/model.gguf", ""] {
            assert!(safe_model_file_path(path).is_none(), "{path}");
        }
    }

    #[test]
    fn installed_formal_manifest_overrides_catalog_for_existing_model_files() {
        let root =
            std::env::temp_dir().join(format!("sayit-formal-model-{}", uuid::Uuid::new_v4()));
        let models = root.join("models");
        let id = "official.llama-polish-4b";
        let dir = models.join(id);
        fs::create_dir_all(root.join("plugins").join(id)).unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("model.gguf"), b"abc").unwrap();
        fs::write(
            root.join("plugins").join(id).join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": id,
                "name": "SayIt-Polish 4B",
                "version": "2.3.0",
                "models": [],
                "modelPack": {
                    "engine": "llama-cpp",
                    "params": {"model": "model.gguf"},
                "files": [{"path": "model.gguf", "sizeBytes": 3, "sha256": "0000000000000000000000000000000000000000000000000000000000000000", "download": {"url": ""}}]
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let mut prefs = Preferences::default();
        prefs.models = models.to_string_lossy().into_owned();
        let pack = Pack::Text(Polish::Balanced);
        assert_eq!(pack.manifest_for(&prefs).version, "2.3.0");
        assert_eq!(pack.dir(&prefs), dir);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn chunks_are_bounded_and_must_match_the_manifest_before_install() {
        let entry = Entry {
            path: "fixture".into(),
            size_bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            download: Download { url: String::new() },
        };
        let mut output = vec![];
        let mut offset = 0;
        let mut hash = Sha256::new();
        checked_write(&entry, &mut output, &mut hash, &mut offset, b"ab").unwrap();
        assert!(verify(&entry, offset, hash.clone()).is_err());
        assert!(checked_write(&entry, &mut output, &mut hash, &mut offset, b"cd").is_err());
        checked_write(&entry, &mut output, &mut hash, &mut offset, b"c").unwrap();
        assert_eq!(output, b"abc");
        verify(&entry, offset, hash).unwrap();
        assert!(verify(&entry, 3, Sha256::new_with_prefix(b"abd")).is_err());
    }
    #[test]
    fn caption_and_assistant_models_do_not_change_each_others_routes() {
        let mut p = Preferences::default();
        p.selection
            .assistant_models
            .insert(engine::Task::Translate.usage().into(), Polish::Large);
        p.selection.caption_model = Some(Polish::Light);
        assert_eq!(p.subtitle_model(), Polish::Light);
        assert_eq!(p.local_model(None), Polish::Balanced);
        assert_eq!(p.local_model(Some(engine::Task::Translate)), Polish::Large);
        assert_eq!(p.local_model(Some(engine::Task::Summary)), Polish::Balanced);
        assert!(
            Pack::Speech(SpeechModel::Qwen06)
                .manifest()
                .supports_context()
        );
        assert!(
            Pack::Speech(SpeechModel::Qwen17)
                .manifest()
                .supports_context()
        );
        assert!(
            !Pack::Speech(SpeechModel::Cohere)
                .manifest()
                .supports_context()
        );
        assert!(
            !Pack::Speech(SpeechModel::CohereNano)
                .manifest()
                .supports_context()
        );
    }
    #[tokio::test]
    async fn cancelling_paused_download_does_not_connect_or_install() {
        let stage = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&stage).unwrap();
        let (tx, control) = watch::channel(Command::Pause);
        let (report, _) = mpsc::unbounded_channel();
        let (result, _) = tokio::join!(
            transfer(
                Pack::Speech(SpeechModel::SenseVoice).manifest(),
                &stage,
                control,
                report
            ),
            async {
                tokio::task::yield_now().await;
                tx.send(Command::Cancel).unwrap();
            }
        );
        fs::remove_dir_all(&stage).unwrap();
        assert!(!result.unwrap());
    }

    #[test]
    fn forbidden_redirect_hosts_block_mapped_ipv6_and_localhost_variants() {
        for blocked in [
            "localhost",
            "localhost.",
            "api.localhost",
            "api.localhost.",
            "foo.local",
            "127.0.0.1",
            "10.0.0.1",
            "169.254.169.254",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "[::ffff:10.0.0.1]",
            "fc00::1",
            "fe80::1",
        ] {
            assert!(is_forbidden_redirect_host(blocked), "{blocked} must be blocked");
        }
        assert!(!is_forbidden_redirect_host("modelscope.cn"));
        assert!(!is_forbidden_redirect_host("cdn.example.com"));
    }
}
