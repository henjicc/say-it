use crate::{
    application::{LocalModelMode, Polish, Preferences, SpeechModel},
    engine::{self, Model},
};
use nsh_core::prelude::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};

fn model_packs_root() -> Option<PathBuf> {
    crate::settings_ext::cached_effective_data_dir().map(|d| d.join("model-packs"))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Pack {
    Speech(SpeechModel),
    Text(Polish),
    Punctuation,
}

#[derive(Deserialize)]
struct Document {
    manifest: Manifest,
}
#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct ProviderMeta {
    pub id: String,
    pub display_name: String,
    pub capabilities: Vec<String>,
}

#[derive(Deserialize, Clone)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub provider: Option<ProviderMeta>,
    #[serde(default)]
    pub models: Vec<Capability>,
    #[serde(rename = "modelPack")]
    pub data: Data,
}
#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Capability {
    pub id: String,
    pub label: String,
    pub category: String,
    pub scenes: Vec<String>,
    pub supports_alignment_timestamps: bool,
    pub supports_vocabulary: bool,
    pub supports_context: bool,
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
    #[serde(default)]
    download: Download,
}
#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Download {
    url: String,
}

fn dir_bytes_no_symlink(dir: &Path) -> u64 {
    let mut sum = 0u64;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_dir() {
                sum = sum.saturating_add(dir_bytes_no_symlink(&p));
            } else if ft.is_file()
                && let Ok(meta) = entry.metadata()
            {
                sum = sum.saturating_add(meta.len());
            }
        }
    }
    sum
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
}

#[derive(Clone)]
pub enum VerifiedOfficialPack {
    Known {
        pack: Pack,
        manifest: Manifest,
        raw_json: Option<String>,
    },
    Extra {
        manifest: Manifest,
        raw_json: String,
    },
}

fn is_safe_pack_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment.contains("..")
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
}

/// 严格匹配指定模型包的目录名，防止如 `cohere-transcribe-2.0` 与 `cohere-transcribe-2.0-nano` 前缀碰撞。
fn pack_dir_matches(path: &Path, dir_name: &str, prefix: &str, expected_id: &str) -> bool {
    let Some(rest) = dir_name.strip_prefix(prefix) else {
        return false;
    };
    if let Ok(bytes) = fs::read(path.join("manifest.json"))
        && let Ok(parsed) = serde_json::from_slice::<Manifest>(&bytes)
    {
        return parsed.id == expected_id;
    }
    rest.chars().next().is_some_and(|c| c.is_ascii_digit())
}

pub(crate) fn is_version_newer(candidate: &str, current: &str) -> bool {
    semver_newer(candidate, current)
}

fn validate_entry_download_url(entry: &Entry) -> Result<(), String> {
    let parsed = reqwest::Url::parse(&entry.download.url)
        .map_err(|_| format!("模型文件 {} 的下载地址无效", entry.path))?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none_or(is_forbidden_redirect_host)
    {
        return Err(format!("拒绝不安全的模型下载地址：{}", entry.path));
    }
    Ok(())
}

fn validate_manifest_entries(
    manifest: &Manifest,
    existing_dir: Option<&Path>,
) -> Result<(), String> {
    if !is_safe_pack_segment(&manifest.id) {
        return Err("模型包标识无效".into());
    }
    if !is_safe_pack_segment(&manifest.version)
        || manifest.data.files.is_empty()
        || !manifest.data.params.is_object()
    {
        return Err("模型包清单内容不完整".into());
    }
    for file in &manifest.data.files {
        if safe_model_file_path(&file.path).is_none()
            || file.size_bytes == 0
            || file.sha256.len() != 64
            || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(format!("模型文件 {} 清单校验失败", file.path));
        }
        let already_verified = existing_dir.is_some_and(|dir| {
            let p = dir.join(&file.path);
            p.is_file()
                && fs::metadata(&p).is_ok_and(|m| m.len() == file.size_bytes)
                && file_sha256_cached(&p).is_ok_and(|h| h.eq_ignore_ascii_case(&file.sha256))
        });
        if !already_verified {
            validate_entry_download_url(file)?;
        }
    }
    Ok(())
}

fn seed_stage_from_existing(manifest: &Manifest, dest: &Path, stage: &Path) {
    if !dest.is_dir() {
        return;
    }
    for entry in &manifest.data.files {
        if safe_model_file_path(&entry.path).is_none() {
            continue;
        }
        let existing = dest.join(&entry.path);
        let staged = stage.join(&entry.path);
        if staged.is_file()
            && fs::metadata(&staged).is_ok_and(|m| m.len() == entry.size_bytes)
            && file_sha256_cached(&staged).is_ok_and(|h| h.eq_ignore_ascii_case(&entry.sha256))
        {
            continue;
        }
        if existing.is_file()
            && fs::metadata(&existing).is_ok_and(|m| m.len() == entry.size_bytes)
            && file_sha256_cached(&existing).is_ok_and(|h| h.eq_ignore_ascii_case(&entry.sha256))
        {
            if let Some(parent) = staged.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if fs::hard_link(&existing, &staged).is_err() {
                let _ = fs::copy(&existing, &staged);
            }
        }
    }
}

fn validate_extra_manifest(manifest: &Manifest) -> Result<(), String> {
    validate_manifest_entries(manifest, None)
}

pub(crate) fn partial_path(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExtraPackKind {
    Asr,
    Polish,
    Punctuation,
    Other,
}

#[derive(Clone)]
pub struct ExtraPack {
    pub manifest: Manifest,
    pub dir: PathBuf,
}

impl ExtraPack {
    pub fn kind(&self) -> ExtraPackKind {
        let eng = self.manifest.data.engine.trim().to_ascii_lowercase();
        let caps = self
            .manifest
            .provider
            .as_ref()
            .map(|p| p.capabilities.as_slice())
            .unwrap_or(&[]);
        if eng == "llama-cpp" || caps.iter().any(|c| c == "polish" || c == "llm") {
            ExtraPackKind::Polish
        } else if eng.contains("punct") || caps.iter().any(|c| c == "punctuation") {
            ExtraPackKind::Punctuation
        } else if eng == "transcribe-cpp"
            || eng.contains("sherpa")
            || eng.contains("paraformer")
            || eng.contains("sensevoice")
            || eng.contains("whisper")
            || caps.iter().any(|c| c == "asr")
            || !self.manifest.models.is_empty()
        {
            ExtraPackKind::Asr
        } else {
            ExtraPackKind::Other
        }
    }

    pub fn display_name(&self) -> String {
        let name = self.manifest.name.trim();
        if !name.is_empty() {
            name.to_owned()
        } else {
            self.manifest.id.clone()
        }
    }

    pub fn mode(&self, p: &Preferences) -> LocalModelMode {
        p.local_model_modes
            .get(&self.manifest.id)
            .copied()
            .unwrap_or_default()
    }

    pub fn ensure_enabled(&self, p: &Preferences) -> Result<(), String> {
        if self.mode(p) == LocalModelMode::Off {
            return Err(format!(
                "{} 已停用，请在本地模型页启用",
                self.display_name()
            ));
        }
        Ok(())
    }

    pub fn supports_scene(&self, usage: crate::application::Recognition) -> bool {
        if self.manifest.models.is_empty() {
            return true;
        }
        self.manifest.models.iter().any(|m| {
            m.scenes.is_empty() || crate::engine::cloud::scene_matches(&m.scenes, usage)
        })
    }

    pub fn is_file_asr(&self, usage: Option<crate::application::Recognition>) -> bool {
        if !self.manifest.models.is_empty() {
            let matching: Vec<_> = self
                .manifest
                .models
                .iter()
                .filter(|m| {
                    usage.is_none_or(|u| {
                        m.scenes.is_empty() || crate::engine::cloud::scene_matches(&m.scenes, u)
                    })
                })
                .collect();
            if !matching.is_empty() {
                return !matching.iter().any(|m| m.category == "realtime");
            }
            return !self
                .manifest
                .models
                .iter()
                .any(|m| m.category == "realtime");
        }
        usage.is_some_and(crate::application::Recognition::uses_file_audio)
    }

    pub fn model_file(&self) -> Result<PathBuf, String> {
        let rel = self.manifest.data.params["model"]
            .as_str()
            .ok_or("缺少整理模型参数")?;
        let safe = safe_model_file_path(rel).ok_or("整理模型参数不是包内相对路径")?;
        let file = self.dir.join(safe);
        let expected = self
            .manifest
            .data
            .files
            .iter()
            .find(|e| e.path == rel)
            .map(|e| e.size_bytes);
        let size = fs::metadata(&file)
            .map_err(|_| format!("未找到 {}，请在本地模型页下载", self.display_name()))?
            .len();
        if expected.is_some_and(|exp| size != exp) {
            return Err("整理模型大小与清单不一致".into());
        }
        Ok(file)
    }

    pub fn is_legacy_polish(&self) -> bool {
        !self.manifest.data.params["multiTask"]
            .as_bool()
            .unwrap_or(true)
    }
}

pub fn installed_extra_packs() -> Vec<ExtraPack> {
    let mut out = Vec::new();
    let Some(root) = model_packs_root() else {
        return out;
    };
    let Ok(entries) = fs::read_dir(&root) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.ends_with(".manifest.json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_slice::<Manifest>(&bytes) else {
            continue;
        };
        if Pack::ALL.into_iter().any(|p| p.manifest().id == manifest.id) {
            continue;
        }
        let dir = root.join(format!("{}-{}", manifest.id, manifest.version));
        let complete = manifest.data.files.iter().all(|f| {
            safe_model_file_path(&f.path).is_some_and(|rel| {
                dir.join(rel)
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() == f.size_bytes)
            })
        });
        if complete {
            out.push(ExtraPack { manifest, dir });
        }
    }
    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    out
}

pub fn find_installed_extra_pack(id: &str) -> Option<ExtraPack> {
    installed_extra_packs()
        .into_iter()
        .find(|p| p.manifest.id == id)
}

fn scan_extra_manifests() -> BTreeMap<String, OnlineModelUpdate> {
    installed_extra_packs()
        .into_iter()
        .map(|pack| {
            let size_bytes = pack.manifest.data.files.iter().map(|f| f.size_bytes).sum();
            let display_name = pack.display_name();
            let description = if pack.manifest.description.trim().is_empty() {
                format!("本地模型包（{}）", pack.manifest.data.engine)
            } else {
                pack.manifest.description.clone()
            };
            let id = pack.manifest.id;
            (
                id.clone(),
                OnlineModelUpdate {
                    id,
                    name: display_name,
                    description,
                    version: pack.manifest.version,
                    size_bytes,
                    notes: String::new(),
                },
            )
        })
        .collect()
}

fn scan_extra_installed() -> BTreeMap<String, String> {
    scan_extra_manifests()
        .into_iter()
        .map(|(id, info)| (id, info.version))
        .collect()
}

impl Pack {
    pub fn from_official_manifest(
        id: &str,
        version: &str,
        files: &BTreeMap<String, (u64, String)>,
        manifest_json: Option<&str>,
    ) -> Result<VerifiedOfficialPack, String> {
        if let Some(raw) = manifest_json {
            let parsed: Manifest =
                serde_json::from_str(raw).map_err(|e| format!("解析官方模型清单失败：{e}"))?;
            if parsed.id != id || parsed.version != version {
                return Err("模型清单标识或版本与包内信息不一致".into());
            }
            let files_match = files.len() == parsed.data.files.len()
                && parsed.data.files.iter().all(|f| {
                    files.get(&f.path).is_some_and(|(bytes, hash)| {
                        *bytes == f.size_bytes && hash.eq_ignore_ascii_case(&f.sha256)
                    })
                });
            if !files_match {
                return Err("模型清单文件哈希与验签信息不一致".into());
            }
            if let Some(pack) = Self::ALL.into_iter().find(|p| p.manifest().id == id) {
                validate_remote_manifest(pack, &parsed, version)?;
                return Ok(VerifiedOfficialPack::Known {
                    pack,
                    manifest: parsed,
                    raw_json: Some(raw.to_owned()),
                });
            }
            validate_extra_manifest(&parsed)?;
            return Ok(VerifiedOfficialPack::Extra {
                manifest: parsed,
                raw_json: raw.to_owned(),
            });
        }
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
            .map(|pack| VerifiedOfficialPack::Known {
                pack,
                manifest: pack.manifest().clone(),
                raw_json: None,
            })
            .ok_or_else(|| {
                "模型版本或权重与内置目录不一致，请在「本地模型」中选择支持的版本".into()
            })
    }
    pub fn stage_dir_for(self, version: &str) -> Option<PathBuf> {
        model_packs_root().map(|r| r.join(format!(".part-{}-{version}", self.source().0)))
    }
    pub fn partial_bytes_for(self, manifest: &Manifest) -> u64 {
        let Some(stage) = self.stage_dir_for(&manifest.version) else {
            return 0;
        };
        if !stage.is_dir() {
            return 0;
        }
        let mut bytes = 0u64;
        for entry in &manifest.data.files {
            let dest = stage.join(&entry.path);
            if dest
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == entry.size_bytes)
            {
                bytes = bytes.saturating_add(entry.size_bytes);
                continue;
            }
            if let Ok(meta) = fs::metadata(partial_path(&dest))
                && meta.is_file()
            {
                bytes = bytes.saturating_add(meta.len().min(entry.size_bytes));
            }
        }
        bytes
    }
    pub fn partial_bytes(self, p: &Preferences) -> u64 {
        self.partial_bytes_for(&self.manifest_for(p))
    }
    /// 统计指定目标版本暂存目录 `.part-<source>-<version>` 中已下载的断点字节数（用于内置模型在线更新暂停态）。
    pub fn partial_bytes_for_version(self, version: &str) -> u64 {
        if !is_safe_pack_segment(version) {
            return 0;
        }
        let Some(stage) = self.stage_dir_for(version) else {
            return 0;
        };
        if !stage.is_dir() {
            return 0;
        }
        dir_bytes_no_symlink(&stage)
    }
    pub fn clear_partial(self, p: &Preferences) {
        let Some(root) = model_packs_root() else {
            return;
        };
        let prefix = format!(".part-{}-", self.source().0);
        let expected_id = self.manifest().id.as_str();
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir()
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| pack_dir_matches(&path, n, &prefix, expected_id))
                {
                    let _ = fs::remove_dir_all(path);
                }
            }
        }
        let _ = p;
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
    fn files_match_size(manifest: &Manifest, dir: &Path) -> bool {
        manifest.data.files.iter().all(|entry| {
            dir.join(&entry.path)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == entry.size_bytes)
        })
    }
    fn complete_with(self, manifest: &Manifest, dir: &Path) -> bool {
        !is_dir_marked_corrupt(dir) && Self::files_match_size(manifest, dir)
    }
    fn complete_verified(self, manifest: &Manifest, dir: &Path) -> bool {
        if !Self::files_match_size(manifest, dir) {
            return false;
        }
        manifest.data.files.iter().all(|entry| {
            file_sha256_cached(&dir.join(&entry.path))
                .is_ok_and(|actual| actual.eq_ignore_ascii_case(&entry.sha256))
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

    /// 卸载本地模型包：全程挂起该包的驻留调度并同步释放常驻句柄与进程，仅移除测试版受管 `model-packs` 目录（严禁删除正式版或外部共享目录权重）。
    pub fn uninstall(self, p: &Preferences) -> Result<(), String> {
        let _write_guard = crate::settings_ext::try_enter_data_write()?;
        let _suspend = crate::engine::residency::suspend_pack_blocking(&self.manifest().id);
        let mut removed = false;
        let mut skipped_external = false;
        let packs_root = model_packs_root().filter(|r| !is_production_model_dir(r));
        let allowed_root = packs_root
            .as_ref()
            .and_then(|r| fs::canonicalize(r).ok())
            .filter(|r| !is_production_model_dir(r));
        let mut targets = self.candidates(p);
        if let Some(pr) = packs_root.as_ref()
            && let Ok(entries) = fs::read_dir(pr)
        {
            let prefix = format!("{}-", self.source().0);
            let expected_id = self.manifest().id.as_str();
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir()
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| pack_dir_matches(&path, n, &prefix, expected_id))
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
            let safe = allowed_root
                .as_ref()
                .is_some_and(|root| canon.starts_with(root) && canon != *root)
                && !is_production_model_dir(&candidate)
                && !is_production_model_dir(&canon);
            if !safe {
                skipped_external = true;
                continue;
            }
            fs::remove_dir_all(&canon)
                .map_err(|e| format!("卸载模型失败（请确认模型未在使用中）：{e}"))?;
            clear_dir_corrupt(&candidate);
            clear_dir_corrupt(&canon);
            removed = true;
        }
        if !removed {
            if skipped_external {
                return Err("该模型位于正式版共享目录，为保护正式版数据不可在测试版中删除".into());
            }
            return Err("未找到可卸载的本地模型目录".into());
        }
        if let Some(mpath) = self.beta_manifest_path()
            && mpath.is_file()
        {
            let _ = fs::remove_file(mpath);
        }
        self.clear_partial(p);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnlineModelUpdate {
    pub id: String,
    pub name: String,
    pub description: String,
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
static CORRUPT_DIRS: LazyLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
    LazyLock::new(Default::default);

fn canonical_dir_key(dir: &Path) -> PathBuf {
    fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

pub(crate) fn is_dir_marked_corrupt(dir: &Path) -> bool {
    let key = canonical_dir_key(dir);
    CORRUPT_DIRS
        .lock()
        .map(|s| s.contains(&key) || s.contains(dir))
        .unwrap_or(false)
}

fn mark_dir_corrupt(dir: &Path) {
    let key = canonical_dir_key(dir);
    if let Ok(mut s) = CORRUPT_DIRS.lock() {
        s.insert(key);
    }
}

fn clear_dir_corrupt(dir: &Path) {
    let key = canonical_dir_key(dir);
    if let Ok(mut s) = CORRUPT_DIRS.lock() {
        s.remove(&key);
        s.remove(dir);
    }
}

fn is_production_model_dir(path: &Path) -> bool {
    let check_one = |p: &Path| {
        crate::settings_ext::touches_production_dir(p)
            || crate::settings_ext::has_production_artifacts(p)
    };
    if check_one(path) {
        return true;
    }
    let mut cur = path.parent();
    for _ in 0..3 {
        let Some(p) = cur else { break };
        if check_one(p) {
            return true;
        }
        cur = p.parent();
    }
    false
}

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

/// 重新扫描时核验已安装模型包中所有权重的 SHA256（大文件命中缓存，改动或损坏即检出并标记为损坏以允许重下修复）。
pub fn verify_installed_hashes(p: &Preferences) -> Vec<(Pack, String)> {
    let mut problems = Vec::new();
    for pack in Pack::ALL {
        let manifest = pack.manifest_for(p);
        let mut checked = std::collections::HashSet::new();
        let mut reported = false;
        for dir in pack.candidates(p) {
            if !dir.is_dir() || !Pack::files_match_size(&manifest, &dir) {
                continue;
            }
            let key = canonical_dir_key(&dir);
            if !checked.insert(key) {
                continue;
            }
            let mut corrupt = false;
            for entry in &manifest.data.files {
                let file_path = dir.join(&entry.path);
                match file_sha256_cached(&file_path) {
                    Ok(actual) if actual.eq_ignore_ascii_case(&entry.sha256) => {}
                    Ok(_) => {
                        corrupt = true;
                        if !reported {
                            problems.push((pack, format!("{} 校验和不一致，请重新下载", entry.path)));
                            reported = true;
                        }
                        break;
                    }
                    Err(e) => {
                        corrupt = true;
                        if !reported {
                            problems.push((pack, format!("校验 {} 失败：{e}", entry.path)));
                            reported = true;
                        }
                        break;
                    }
                }
            }
            if corrupt {
                mark_dir_corrupt(&dir);
            } else {
                clear_dir_corrupt(&dir);
            }
        }
    }
    problems
}

/// 核验所有非内置（扩展目录 / 离线导入）模型包已安装权重的 SHA256。
pub fn verify_installed_extra_hashes() -> Vec<(String, String, String)> {
    let mut problems = Vec::new();
    let Some(root) = model_packs_root() else {
        return problems;
    };
    let Ok(entries) = fs::read_dir(&root) else {
        return problems;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(fname) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(pack_id) = fname.strip_suffix(".manifest.json") else {
            continue;
        };
        if Pack::ALL.into_iter().any(|p| p.manifest().id == pack_id) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<Manifest>(&raw) else {
            continue;
        };
        let dir = root.join(format!("{}-{}", manifest.id, manifest.version));
        if !dir.is_dir() {
            continue;
        }
        let label = if manifest.name.trim().is_empty() {
            manifest.id.clone()
        } else {
            manifest.name.clone()
        };
        for file_entry in &manifest.data.files {
            let Some(rel) = safe_model_file_path(&file_entry.path) else {
                problems.push((
                    manifest.id.clone(),
                    label.clone(),
                    format!("{} 路径不合法", file_entry.path),
                ));
                break;
            };
            let file_path = dir.join(rel);
            match file_sha256_cached(&file_path) {
                Ok(actual) if actual.eq_ignore_ascii_case(&file_entry.sha256) => {}
                Ok(_) => {
                    problems.push((
                        manifest.id.clone(),
                        label.clone(),
                        format!("{} 校验和不一致，请重新下载", file_entry.path),
                    ));
                    break;
                }
                Err(e) => {
                    problems.push((
                        manifest.id.clone(),
                        label.clone(),
                        format!("校验 {} 失败：{e}", file_entry.path),
                    ));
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
        #[serde(default)]
        name: String,
        #[serde(default)]
        description: String,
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
    let mut updates = BTreeMap::new();
    for remote in catalog.packs {
        if remote.id.trim().is_empty() || remote.version.trim().is_empty() {
            continue;
        }
        let name = if remote.name.trim().is_empty() {
            remote.id.clone()
        } else {
            remote.name
        };
        updates.insert(
            remote.id.clone(),
            OnlineModelUpdate {
                id: remote.id,
                name,
                description: remote.description,
                version: remote.version,
                size_bytes: remote.size_bytes,
                notes: remote.notes.unwrap_or_default(),
            },
        );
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

pub const MAX_PARALLEL_DOWNLOADS: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Run,
    Pause,
    Cancel,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TransferOutcome {
    Completed,
    Paused,
    Cancelled,
}
#[derive(Clone, Copy, PartialEq)]
pub struct Progress {
    pub pack: Pack,
    pub bytes: u64,
    pub total: u64,
    pub command: Command,
}

#[derive(Clone)]
struct DownloadJob {
    pack: Pack,
    update: Option<OnlineModelUpdate>,
    verified: Option<(Manifest, Option<String>)>,
}

#[derive(Clone)]
enum ExtraDownloadJob {
    Verified {
        manifest: Manifest,
        raw_json: String,
    },
    Catalog {
        id: String,
        version: String,
    },
}

impl ExtraDownloadJob {
    fn id(&self) -> &str {
        match self {
            Self::Verified { manifest, .. } => &manifest.id,
            Self::Catalog { id, .. } => id,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Manager {
    pub active: Signal<Vec<Progress>>,
    pub queued: Signal<Vec<Pack>>,
    pub extra_queued: Signal<Vec<String>>,
    pub errors: Signal<BTreeMap<Pack, String>>,
    pub online_updates: Signal<BTreeMap<String, OnlineModelUpdate>>,
    pub online_loading: Signal<bool>,
    pub online_error: Signal<Option<String>>,
    pub extra_installed: Signal<BTreeMap<String, String>>,
    extra_manifests: Signal<BTreeMap<String, OnlineModelUpdate>>,
    pub extra_progress: Signal<BTreeMap<String, (u64, u64)>>,
    pub extra_errors: Signal<BTreeMap<String, String>>,
    pub partial_rev: Signal<u64>,
    pending_jobs: Stored<VecDeque<DownloadJob>>,
    pending_extra_jobs: Stored<VecDeque<ExtraDownloadJob>>,
    controls: Stored<BTreeMap<Pack, watch::Sender<Command>>>,
    extra_controls: Stored<BTreeMap<String, watch::Sender<Command>>>,
    extra_cancels: Stored<BTreeMap<String, std::sync::Arc<crate::cancellation::CancellationFlag>>>,
    available: Signal<engine::Models>,
    prefs: Signal<Preferences>,
    persist: bool,
}
impl Manager {
    pub fn new(
        persist: bool,
        available: Signal<engine::Models>,
        prefs: Signal<Preferences>,
    ) -> Self {
        let manager = Self {
            active: signal(Vec::new()),
            queued: signal(Vec::new()),
            extra_queued: signal(Vec::new()),
            errors: signal(BTreeMap::new()),
            online_updates: signal(BTreeMap::new()),
            online_loading: signal(false),
            online_error: signal(None),
            extra_installed: signal(BTreeMap::new()),
            extra_manifests: signal(BTreeMap::new()),
            extra_progress: signal(BTreeMap::new()),
            extra_errors: signal(BTreeMap::new()),
            partial_rev: signal(0),
            pending_jobs: stored(VecDeque::new()),
            pending_extra_jobs: stored(VecDeque::new()),
            controls: stored(BTreeMap::new()),
            extra_controls: stored(BTreeMap::new()),
            extra_cancels: stored(BTreeMap::new()),
            available,
            prefs,
            persist,
        };
        if persist {
            let _ = crate::settings_ext::effective_data_dir();
            manager.extra_installed.set(scan_extra_installed());
            manager.extra_manifests.set(scan_extra_manifests());
            manager.refresh_online_catalog();
        }
        manager
    }
    pub fn refresh_extra_installed(self) {
        self.extra_installed.set(scan_extra_installed());
        self.extra_manifests.set(scan_extra_manifests());
    }
    pub fn any_active(self) -> bool {
        !self.active.with(Vec::is_empty) || !self.extra_progress.with(BTreeMap::is_empty)
    }
    pub fn any_active_untracked(self) -> bool {
        !self.active.with_untracked(Vec::is_empty)
            || !self.extra_progress.with_untracked(BTreeMap::is_empty)
    }
    pub fn try_any_active(self) -> bool {
        self.active.try_get().is_some_and(|v| !v.is_empty())
            || self.extra_progress.try_get().is_some_and(|v| !v.is_empty())
    }
    pub fn progress_for(self, pack: Pack) -> Option<Progress> {
        self.active
            .with(|list| list.iter().copied().find(|p| p.pack == pack))
    }
    pub fn error_for(self, pack: Pack) -> Option<String> {
        self.errors.with(|m| m.get(&pack).cloned())
    }
    pub fn first_active(self) -> Option<Progress> {
        self.active.with_untracked(|list| list.first().copied())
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
    pub fn visible_updates(
        self,
        p: &Preferences,
        installed: engine::Models,
    ) -> Vec<(Pack, OnlineModelUpdate)> {
        Pack::ALL
            .into_iter()
            .filter_map(|pack| {
                self.visible_update_for(pack, p, installed)
                    .map(|upd| (pack, upd))
            })
            .collect()
    }
    pub fn extra_catalog_packs(self) -> Vec<OnlineModelUpdate> {
        // 合并远端目录与本机已安装的离线/第三方模型包，确保断网或离线导入的额外模型包始终可见、可启停、可卸载。
        let mut merged = BTreeMap::<String, OnlineModelUpdate>::new();
        let installed_ids = self.extra_installed.get();
        if !installed_ids.is_empty() {
            let local_manifests = self.extra_manifests.get();
            for (id, ver) in installed_ids {
                if let Some(info) = local_manifests.get(&id) {
                    merged.insert(id, info.clone());
                } else {
                    merged.insert(
                        id.clone(),
                        OnlineModelUpdate {
                            id: id.clone(),
                            name: id,
                            description: String::new(),
                            version: ver,
                            size_bytes: 0,
                            notes: String::new(),
                        },
                    );
                }
            }
        }
        self.online_updates.with(|map| {
            for u in map.values() {
                if !Pack::ALL.into_iter().any(|p| p.manifest().id == u.id) {
                    merged.insert(u.id.clone(), u.clone());
                }
            }
        });
        merged.into_values().collect()
    }
    pub fn visible_extra_updates(self, p: &Preferences) -> Vec<(String, OnlineModelUpdate)> {
        self.extra_installed.with(|inst| {
            self.online_updates.with(|map| {
                inst.iter()
                    .filter_map(|(id, cur_ver)| {
                        let upd = map.get(id)?;
                        if !semver_newer(&upd.version, cur_ver) {
                            return None;
                        }
                        if p.ignored_model_updates.get(id).map(String::as_str)
                            == Some(upd.version.as_str())
                        {
                            return None;
                        }
                        Some((cur_ver.clone(), upd.clone()))
                    })
                    .collect()
            })
        })
    }
    pub(crate) fn refresh_extra(self) {
        if self.persist {
            let _ = self.extra_installed.try_set(scan_extra_installed());
            let _ = self.extra_manifests.try_set(scan_extra_manifests());
        }
    }
    pub fn has_installed_extra_display_name(self, name: &str) -> bool {
        let installed = self.extra_installed.get();
        if installed.is_empty() {
            return false;
        }
        self.extra_manifests.with(|map| {
            installed.keys().any(|id| {
                map.get(id).is_some_and(|upd| {
                    let label = if upd.name.trim().is_empty() {
                        upd.id.as_str()
                    } else {
                        upd.name.trim()
                    };
                    label == name
                })
            })
        })
    }
    pub fn extra_partial_bytes(self, id: &str) -> u64 {
        if !is_safe_pack_segment(id) {
            return 0;
        }
        let Some(root) = model_packs_root() else {
            return 0;
        };
        let part_prefix = format!(".part-{id}-");
        let mut total = 0u64;
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir()
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|n| pack_dir_matches(&path, n, &part_prefix, id))
                {
                    total = total.saturating_add(dir_bytes_no_symlink(&path));
                }
            }
        }
        total
    }
    pub fn visible_update_count(self, p: &Preferences, installed: engine::Models) -> usize {
        let known = Pack::ALL
            .into_iter()
            .filter(|&pack| self.visible_update_for(pack, p, installed).is_some())
            .count();
        let extra = self.extra_installed.with(|inst| {
            self.online_updates.with(|map| {
                inst.iter()
                    .filter(|(id, cur_ver)| {
                        map.get(*id).is_some_and(|upd| {
                            semver_newer(&upd.version, cur_ver)
                                && p.ignored_model_updates.get(*id).map(String::as_str)
                                    != Some(upd.version.as_str())
                        })
                    })
                    .count()
            })
        });
        known + extra
    }
    pub fn visible_update_count_untracked(
        self,
        p: &Preferences,
        installed: engine::Models,
    ) -> usize {
        let known = Pack::ALL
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
            .count();
        let extra = self.extra_installed.with_untracked(|inst| {
            self.online_updates.with_untracked(|map| {
                inst.iter()
                    .filter(|(id, cur_ver)| {
                        map.get(*id).is_some_and(|upd| {
                            semver_newer(&upd.version, cur_ver)
                                && p.ignored_model_updates.get(*id).map(String::as_str)
                                    != Some(upd.version.as_str())
                        })
                    })
                    .count()
            })
        });
        known + extra
    }
    pub fn refresh_online_catalog(self) {
        if self.online_loading.try_get() == Some(true) {
            return;
        }
        let _ = self.online_loading.try_set(true);
        let _ = self.online_error.try_set(None);
        spawn(async move {
            let res = nsh_core::element::blocking(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())
                    .and_then(|rt| rt.block_on(fetch_online_catalog_updates()))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            let _ = self.online_loading.try_set(false);
            match res {
                Ok(map) => {
                    let _ = self.online_updates.try_set(map);
                    let _ = self.online_error.try_set(None);
                }
                Err(e) => {
                    let _ = self.online_error.try_set(Some(e));
                }
            }
        });
    }
    fn enqueue_jobs(self, jobs: Vec<DownloadJob>) {
        if !self.persist {
            return;
        }
        let queued_packs = self.pending_jobs.with(|q| {
            let active_packs: Vec<Pack> = self
                .active
                .with_untracked(|list| list.iter().map(|p| p.pack).collect());
            for job in jobs {
                if !active_packs.contains(&job.pack) && !q.iter().any(|x| x.pack == job.pack) {
                    self.errors.update(|m| {
                        m.remove(&job.pack);
                    });
                    q.push_back(job);
                }
            }
            q.iter().map(|j| j.pack).collect::<Vec<_>>()
        });
        self.queued.set(queued_packs);
        self.pump();
    }
    pub fn download(self, packs: &[Pack]) {
        let jobs = packs
            .iter()
            .copied()
            .map(|pack| DownloadJob {
                pack,
                update: None,
                verified: None,
            })
            .collect();
        self.enqueue_jobs(jobs);
    }
    pub fn update_pack(self, pack: Pack, update: OnlineModelUpdate) {
        self.enqueue_jobs(vec![DownloadJob {
            pack,
            update: Some(update),
            verified: None,
        }]);
    }
    pub fn install_verified_known(self, pack: Pack, manifest: Manifest, raw_json: Option<String>) {
        self.enqueue_jobs(vec![DownloadJob {
            pack,
            update: None,
            verified: Some((manifest, raw_json)),
        }]);
    }
    fn enqueue_extra_job(self, job: ExtraDownloadJob) {
        if !self.persist {
            return;
        }
        let id = job.id().to_owned();
        if self.extra_progress.with_untracked(|m| m.contains_key(&id)) {
            return;
        }
        let queued_ids = self.pending_extra_jobs.with(|q| {
            if !q.iter().any(|existing| existing.id() == id) {
                self.extra_errors.update(|m| {
                    m.remove(&id);
                });
                q.push_back(job);
            }
            q.iter().map(|j| j.id().to_owned()).collect::<Vec<_>>()
        });
        self.extra_queued.set(queued_ids);
        self.pump();
    }
    pub fn install_verified_extra(self, manifest: Manifest, raw_json: String) {
        self.enqueue_extra_job(ExtraDownloadJob::Verified { manifest, raw_json });
    }
    fn start_extra_verified(self, manifest: Manifest, raw_json: String) {
        if !self.persist {
            return;
        }
        let id = manifest.id.clone();
        let total: u64 = manifest.data.files.iter().map(|f| f.size_bytes).sum();
        let (tx, rx) = watch::channel(Command::Run);
        self.extra_controls.with(|m| {
            m.insert(id.clone(), tx);
        });
        self.extra_errors.update(|m| {
            m.remove(&id);
        });
        self.extra_progress.update(|m| {
            m.insert(id.clone(), (0, total));
        });
        spawn(async move {
            let (report, mut updates) = mpsc::unbounded_channel::<(u64, u64)>();
            let id_done = id.clone();
            let work = nsh_core::element::blocking(move || {
                install_extra_manifest(manifest, raw_json, rx, report)
            });
            tokio::pin!(work);
            let result = loop {
                tokio::select! {
                    Some((bytes, live_total)) = updates.recv() => {
                        self.extra_progress.update(|m| {
                            if let Some(slot) = m.get_mut(&id_done) {
                                slot.0 = bytes;
                                if live_total > 0 {
                                    slot.1 = live_total;
                                }
                            }
                        });
                    }
                    done = &mut work => break done.map_err(|e| e.to_string()).and_then(|r| r),
                }
            };
            self.extra_controls.with(|m| {
                m.remove(&id_done);
            });
            self.extra_progress.update(|m| {
                m.remove(&id_done);
            });
            match result {
                Ok(TransferOutcome::Completed) => {
                    let _ = self.extra_installed.try_set(scan_extra_installed());
                    let _ = self.extra_manifests.try_set(scan_extra_manifests());
                }
                Ok(_) => {}
                Err(e) => {
                    self.extra_errors.update(|m| {
                        m.insert(id_done, e);
                    });
                }
            }
            let _ = self
                .partial_rev
                .try_set(self.partial_rev.try_get().unwrap_or(0).wrapping_add(1));
            self.pump();
        });
    }
    pub fn download_extra_catalog(self, id: String, version: String) {
        if !self.persist {
            return;
        }
        if !is_safe_pack_segment(&id) || !is_safe_pack_segment(&version) {
            self.extra_errors.update(|m| {
                m.insert(id, "模型包标识或版本无效".into());
            });
            return;
        }
        self.enqueue_extra_job(ExtraDownloadJob::Catalog { id, version });
    }
    fn start_extra_catalog(self, id: String, version: String) {
        let size = self
            .online_updates
            .with_untracked(|m| m.get(&id).map_or(0, |u| u.size_bytes));
        let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        self.extra_cancels.with(|m| {
            m.insert(id.clone(), cancel.clone());
        });
        self.extra_errors.update(|m| {
            m.remove(&id);
        });
        self.extra_progress.update(|m| {
            m.insert(id.clone(), (0, size));
        });
        spawn(async move {
            let id_fetch = id.clone();
            let ver_fetch = version.clone();
            let cancel_fetch = cancel.clone();
            let manifest_res = nsh_core::element::blocking(move || {
                let raw = crate::plugins::fetch_official_model_manifest(
                    &id_fetch,
                    &ver_fetch,
                    Some(cancel_fetch),
                )?;
                let parsed: Manifest = serde_json::from_str(&raw)
                    .map_err(|e| format!("解析官方模型清单失败：{e}"))?;
                if parsed.id != id_fetch || parsed.version != ver_fetch {
                    return Err("远端模型清单标识或版本不匹配".into());
                }
                validate_extra_manifest(&parsed)?;
                Ok::<_, String>((parsed, raw))
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
            self.extra_cancels.with(|m| {
                m.remove(&id);
            });
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                self.extra_progress.update(|m| {
                    m.remove(&id);
                });
                self.pump();
                return;
            }
            match manifest_res {
                Ok((manifest, raw)) => self.start_extra_verified(manifest, raw),
                Err(e) => {
                    self.extra_progress.update(|m| {
                        m.remove(&id);
                    });
                    self.extra_errors.update(|m| {
                        m.insert(id, e);
                    });
                    self.pump();
                }
            }
        });
    }
    pub fn cancel_queued_extra(self, id: &str) {
        let queued_ids = self.pending_extra_jobs.with(|q| {
            q.retain(|j| j.id() != id);
            q.iter().map(|j| j.id().to_owned()).collect::<Vec<_>>()
        });
        self.extra_queued.set(queued_ids);
    }
    pub fn pause_extra(self, id: &str) {
        if self.extra_queued.with_untracked(|q| q.iter().any(|x| x == id)) {
            self.cancel_queued_extra(id);
            return;
        }
        self.extra_cancels.with(|m| {
            if let Some(flag) = m.get(id) {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        });
        self.extra_controls.with(|m| {
            if let Some(tx) = m.get(id) {
                tx.send_replace(Command::Pause);
            }
        });
    }
    pub fn cancel_extra(self, id: &str) {
        if self.extra_queued.with_untracked(|q| q.iter().any(|x| x == id)) {
            self.cancel_queued_extra(id);
            return;
        }
        self.extra_cancels.with(|m| {
            if let Some(flag) = m.get(id) {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        });
        let was_active = self.extra_controls.with(|m| {
            if let Some(tx) = m.get(id) {
                tx.send_replace(Command::Cancel);
                true
            } else {
                false
            }
        });
        if !was_active && is_safe_pack_segment(id) && let Some(root) = model_packs_root() {
            let part_prefix = format!(".part-{id}-");
            if let Ok(canon_root) = fs::canonicalize(&root)
                && let Ok(entries) = fs::read_dir(&root)
            {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir()
                        && entry
                            .file_name()
                            .to_str()
                            .is_some_and(|n| pack_dir_matches(&path, n, &part_prefix, id))
                        && fs::canonicalize(&path)
                            .is_ok_and(|c| c.starts_with(&canon_root) && c != canon_root)
                    {
                        let _ = fs::remove_dir_all(path);
                    }
                }
            }
        }
        let _ = self
            .partial_rev
            .try_set(self.partial_rev.try_get().unwrap_or(0).wrapping_add(1));
    }
    pub(crate) fn remove_extra_pack_files(id: &str) -> Result<(), String> {
        if !is_safe_pack_segment(id) {
            return Err("模型包标识无效".into());
        }
        let _suspend = crate::engine::residency::suspend_pack_blocking(id);
        let _write_guard = crate::settings_ext::try_enter_data_write()?;
        let root = model_packs_root().ok_or("无法定位模型目录")?;
        let canon_root = fs::canonicalize(&root).map_err(|e| e.to_string())?;
        let prefix = format!("{id}-");
        let part_prefix = format!(".part-{id}-");
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name();
                let Some(s) = name.to_str() else { continue };
                if path.is_dir()
                    && (pack_dir_matches(&path, s, &prefix, id)
                        || pack_dir_matches(&path, s, &part_prefix, id))
                    && fs::canonicalize(&path)
                        .is_ok_and(|c| c.starts_with(&canon_root) && c != canon_root)
                {
                    fs::remove_dir_all(&path)
                        .map_err(|e| format!("卸载模型目录失败（可能仍被占用）：{e}"))?;
                }
            }
        }
        let mpath = root.join(format!("{id}.manifest.json"));
        if mpath.is_file()
            && fs::canonicalize(&mpath).is_ok_and(|c| c.starts_with(&canon_root))
        {
            fs::remove_file(&mpath).map_err(|e| format!("移除模型清单失败：{e}"))?;
        }
        Ok(())
    }
    pub(crate) fn validate_uninstall_extra_pack(self, id: &str) -> Result<(), String> {
        if !is_safe_pack_segment(id) {
            return Err("模型包标识无效".into());
        }
        if self.extra_progress.with_untracked(|m| m.contains_key(id)) {
            return Err("该模型正在下载，请先取消下载".into());
        }
        Ok(())
    }
    pub(crate) fn finish_uninstall_extra_pack(self) {
        let _ = self.extra_installed.try_set(scan_extra_installed());
        let _ = self.extra_manifests.try_set(scan_extra_manifests());
        let _ = self
            .partial_rev
            .try_set(self.partial_rev.try_get().unwrap_or(0).wrapping_add(1));
    }
    pub fn cancel_queued(self, pack: Pack) {
        let queued_packs = self.pending_jobs.with(|q| {
            q.retain(|j| j.pack != pack);
            q.iter().map(|j| j.pack).collect::<Vec<_>>()
        });
        self.queued.set(queued_packs);
    }
    pub fn pause_pack(self, pack: Pack) {
        if self.queued.with_untracked(|q| q.contains(&pack)) {
            self.cancel_queued(pack);
            return;
        }
        self.controls.with(|map| {
            if let Some(tx) = map.get(&pack) {
                tx.send_replace(Command::Pause);
            }
        });
        self.active.update(|list| {
            if let Some(p) = list.iter_mut().find(|p| p.pack == pack) {
                p.command = Command::Pause;
            }
        });
    }
    pub fn cancel_pack(self, pack: Pack) {
        if self.queued.with_untracked(|q| q.contains(&pack)) {
            self.cancel_queued(pack);
            return;
        }
        let was_active = self.controls.with(|map| {
            if let Some(tx) = map.get(&pack) {
                tx.send_replace(Command::Cancel);
                true
            } else {
                false
            }
        });
        if was_active {
            self.active.update(|list| {
                if let Some(p) = list.iter_mut().find(|p| p.pack == pack) {
                    p.command = Command::Cancel;
                }
            });
        } else {
            let p = self.prefs.get_untracked();
            pack.clear_partial(&p);
            self.errors.update(|m| {
                m.remove(&pack);
            });
            self.partial_rev.update(|v| *v = v.wrapping_add(1));
        }
    }
    pub fn cancel_all(self) {
        self.pending_jobs.with(|q| q.clear());
        self.pending_extra_jobs.with(|q| q.clear());
        self.queued.set(Vec::new());
        self.extra_queued.set(Vec::new());
        // 退出应用时按暂停方式收尾，保留磁盘 `.part` 断点以便下次续传。
        self.controls.with(|map| {
            for tx in map.values() {
                tx.send_replace(Command::Pause);
            }
        });
        self.extra_cancels.with(|map| {
            for flag in map.values() {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        });
        self.extra_controls.with(|map| {
            for tx in map.values() {
                tx.send_replace(Command::Pause);
            }
        });
        self.active.update(|list| {
            for p in list.iter_mut() {
                p.command = Command::Pause;
            }
        });
    }
    pub fn command_for(self, pack: Pack, cmd: Command) {
        match cmd {
            Command::Pause => self.pause_pack(pack),
            Command::Cancel => self.cancel_pack(pack),
            Command::Run => self.download(&[pack]),
        }
    }
    fn pump(self) {
        loop {
            let active_count = self.active.with_untracked(Vec::len)
                + self.extra_progress.with_untracked(BTreeMap::len);
            if active_count >= MAX_PARALLEL_DOWNLOADS {
                break;
            }
            if let Some(job) = self.pending_jobs.with(|q| q.pop_front()) {
                let queued_packs: Vec<Pack> = self
                    .pending_jobs
                    .with(|q| q.iter().map(|j| j.pack).collect());
                self.queued.set(queued_packs);
                self.spawn_job(job);
                continue;
            }
            if let Some(extra_job) = self.pending_extra_jobs.with(|q| q.pop_front()) {
                let queued_ids: Vec<String> = self
                    .pending_extra_jobs
                    .with(|q| q.iter().map(|j| j.id().to_owned()).collect());
                self.extra_queued.set(queued_ids);
                match extra_job {
                    ExtraDownloadJob::Verified { manifest, raw_json } => {
                        self.start_extra_verified(manifest, raw_json);
                    }
                    ExtraDownloadJob::Catalog { id, version } => {
                        self.start_extra_catalog(id, version);
                    }
                }
                continue;
            }
            break;
        }
    }
    fn spawn_job(self, job: DownloadJob) {
        let pack = job.pack;
        let initial_total = if let Some((ref m, _)) = job.verified {
            m.data.files.iter().map(|f| f.size_bytes).sum()
        } else if let Some(ref upd) = job.update
            && upd.size_bytes > 0
        {
            upd.size_bytes
        } else {
            let prefs = self.prefs.get_untracked();
            pack.size_for(&prefs)
        };
        let initial_bytes = if let Some((ref m, _)) = job.verified {
            pack.partial_bytes_for(m)
        } else if let Some(ref upd) = job.update {
            pack.partial_bytes_for_version(&upd.version)
        } else {
            let prefs = self.prefs.get_untracked();
            pack.partial_bytes(&prefs)
        };
        let (tx, control) = watch::channel(Command::Run);
        self.controls.with(|map| {
            map.insert(pack, tx);
        });
        self.active.update(|list| {
            list.retain(|p| p.pack != pack);
            list.push(Progress {
                pack,
                bytes: initial_bytes,
                total: initial_total,
                command: Command::Run,
            });
        });
        spawn(async move {
            let (report, mut updates) = mpsc::unbounded_channel::<(u64, u64)>();
            let work = nsh_core::element::blocking(move || install(job, control, report));
            tokio::pin!(work);
            let result = loop {
                tokio::select! {
                    Some((bytes, live_total)) = updates.recv() => {
                        self.active.update(|list| {
                            if let Some(p) = list.iter_mut().find(|p| p.pack == pack) {
                                p.bytes = bytes;
                                if live_total > 0 {
                                    p.total = live_total;
                                }
                            }
                        });
                    }
                    done = &mut work => break done.map_err(|e| e.to_string()).and_then(|r| r),
                }
            };
            self.controls.with(|map| {
                map.remove(&pack);
            });
            self.active.update(|list| {
                list.retain(|p| p.pack != pack);
            });
            match result {
                Ok(TransferOutcome::Completed) => {
                    let prefs = self.prefs.get_untracked();
                    let _ = self.available.try_set(engine::Models::detect(&prefs));
                    self.errors.update(|m| {
                        m.remove(&pack);
                    });
                }
                Ok(TransferOutcome::Paused | TransferOutcome::Cancelled) => {}
                Err(e) => {
                    self.errors.update(|m| {
                        m.insert(pack, e);
                    });
                }
            }
            self.partial_rev.update(|v| *v = v.wrapping_add(1));
            self.pump();
        });
    }
}

#[cfg(test)]
fn advance(pending: &mut Vec<Pack>, _result: &Result<bool, String>) -> Option<Pack> {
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
    report: mpsc::UnboundedSender<(u64, u64)>,
) -> Result<TransferOutcome, String> {
    let pack = job.pack;
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let root = model_packs_root().ok_or("无法定位测试版数据目录")?;
    let mut _suspend = None;
    let (manifest, raw_manifest_json): (Manifest, Option<String>) = if let Some((m, raw)) =
        job.verified
    {
        let existing_dest = pack.installed_with(&m, &root);
        validate_manifest_entries(&m, Some(&existing_dest))?;
        _suspend = Some(crate::engine::residency::suspend_pack_blocking(
            &pack.manifest().id,
        ));
        (m, raw)
    } else if let Some(upd) = job.update {
        let raw = crate::plugins::fetch_official_model_manifest(&upd.id, &upd.version, None)?;
        let parsed: Manifest =
            serde_json::from_str(&raw).map_err(|e| format!("解析官方模型清单失败：{e}"))?;
        validate_remote_manifest(pack, &parsed, &upd.version)?;
        // 更新全程挂起该模型驻留调度并同步释放旧模型句柄，防止下载/切换权重目录期间被重新加载占用。
        _suspend = Some(crate::engine::residency::suspend_pack_blocking(
            &pack.manifest().id,
        ));
        (parsed, Some(raw))
    } else {
        (pack.manifest().clone(), None)
    };
    let dest = pack.installed_with(&manifest, &root);
    if raw_manifest_json.is_none() && pack.complete_verified(&manifest, &dest) {
        clear_dir_corrupt(&dest);
        return Ok(TransferOutcome::Completed);
    }
    if dest.exists() && _suspend.is_none() {
        _suspend = Some(crate::engine::residency::suspend_pack_blocking(
            &pack.manifest().id,
        ));
    }
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let stage = root.join(format!(".part-{}-{}", pack.source().0, manifest.version));
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    seed_stage_from_existing(&manifest, &dest, &stage);
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
        .and_then(|rt| rt.block_on(transfer(&manifest, &stage, control, report)))
        .and_then(|outcome| {
            if outcome == TransferOutcome::Completed {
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
                clear_dir_corrupt(&dest);
                if let Some(mpath) = pack.beta_manifest_path() {
                    if let Some(raw_json) = raw_manifest_json.as_deref() {
                        crate::services::write_private_file_atomically(&mpath, raw_json.as_bytes())?;
                    } else if mpath.is_file() {
                        // 重装内置版修复损坏的旧 OTA 包后清理残留 OTA 清单，避免重启后回滚选中损坏版本。
                        let _ = fs::remove_file(&mpath);
                    }
                }
                // 清理同模型包的旧/损坏版本目录，释放磁盘空间并防止重启回滚。
                let prefix = format!("{}-", pack.source().0);
                let expected_id = pack.manifest().id.as_str();
                if let Ok(entries) = fs::read_dir(&root) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_dir()
                            && path != dest
                            && entry
                                .file_name()
                                .to_str()
                                .is_some_and(|n| pack_dir_matches(&path, n, &prefix, expected_id))
                        {
                            clear_dir_corrupt(&path);
                            let _ = fs::remove_dir_all(path);
                        }
                    }
                }
            }
            Ok(outcome)
        });
    if matches!(result, Ok(TransferOutcome::Cancelled)) {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

fn install_extra_manifest(
    manifest: Manifest,
    raw_json: String,
    control: watch::Receiver<Command>,
    report: mpsc::UnboundedSender<(u64, u64)>,
) -> Result<TransferOutcome, String> {
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let root = model_packs_root().ok_or("无法定位测试版数据目录")?;
    let dest = root.join(format!("{}-{}", manifest.id, manifest.version));
    validate_manifest_entries(&manifest, Some(&dest))?;
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let stage = root.join(format!(".part-{}-{}", manifest.id, manifest.version));
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    seed_stage_from_existing(&manifest, &dest, &stage);
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
        .and_then(|rt| rt.block_on(transfer(&manifest, &stage, control, report)))
        .and_then(|outcome| {
            if outcome == TransferOutcome::Completed {
                let _suspend = crate::engine::residency::suspend_pack_blocking(&manifest.id);
                if dest.try_exists().map_err(|e| e.to_string())? {
                    let backup = root.join(format!(".incomplete-{}", uuid::Uuid::new_v4()));
                    fs::rename(&dest, &backup).map_err(|e| e.to_string())?;
                    if let Err(error) = fs::rename(&stage, &dest) {
                        fs::rename(&backup, &dest)
                            .map_err(|restore| format!("安装失败：{error}，恢复失败：{restore}"))?;
                        return Err(error.to_string());
                    }
                    let _ = fs::remove_dir_all(&backup);
                } else {
                    fs::rename(&stage, &dest).map_err(|e| e.to_string())?;
                }
                let mpath = root.join(format!("{}.manifest.json", manifest.id));
                crate::services::write_private_file_atomically(&mpath, raw_json.as_bytes())?;
                // 清理同一额外模型包的旧版本目录，防止更新遗留 GB 级旧权重。
                let prefix = format!("{}-", manifest.id);
                if let Ok(entries) = fs::read_dir(&root) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_dir()
                            && path != dest
                            && entry
                                .file_name()
                                .to_str()
                                .is_some_and(|n| pack_dir_matches(&path, n, &prefix, &manifest.id))
                        {
                            let _ = fs::remove_dir_all(path);
                        }
                    }
                }
            }
            Ok(outcome)
        });
    if matches!(result, Ok(TransferOutcome::Cancelled)) {
        let _ = fs::remove_dir_all(&stage);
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
        || !hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            .eq_ignore_ascii_case(&entry.sha256)
    {
        return Err(format!("{} 校验失败，请重新下载", entry.path));
    }
    Ok(())
}

async fn transfer(
    manifest: &Manifest,
    stage: &Path,
    mut control: watch::Receiver<Command>,
    report: mpsc::UnboundedSender<(u64, u64)>,
) -> Result<TransferOutcome, String> {
    let mut client = build_download_client(false)?;
    let mut direct_fallback = false;
    let manifest_total: u64 = manifest.data.files.iter().map(|f| f.size_bytes).sum();
    let mut total = 0u64;
    let mut last = Instant::now();
    let _ = report.send((0, manifest_total));
    for entry in &manifest.data.files {
        match *control.borrow() {
            Command::Pause => return Ok(TransferOutcome::Paused),
            Command::Cancel => return Ok(TransferOutcome::Cancelled),
            Command::Run => {}
        }
        let file_dest = stage.join(&entry.path);
        if let Some(parent) = file_dest.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if file_dest.is_file()
            && fs::metadata(&file_dest).is_ok_and(|m| m.len() == entry.size_bytes)
            && file_sha256_cached(&file_dest)
                .is_ok_and(|h| h.eq_ignore_ascii_case(&entry.sha256))
        {
            total += entry.size_bytes;
            let _ = report.send((total, manifest_total));
            continue;
        }
        if file_dest.exists() {
            let _ = fs::remove_file(&file_dest);
        }
        validate_entry_download_url(entry)?;
        let part_dest = partial_path(&file_dest);
        let mut offset = fs::metadata(&part_dest).map(|m| m.len()).unwrap_or(0);
        if offset > entry.size_bytes {
            let _ = fs::remove_file(&part_dest);
            offset = 0;
        }
        if offset > 0 && offset == entry.size_bytes {
            if file_sha256_cached(&part_dest)
                .is_ok_and(|h| h.eq_ignore_ascii_case(&entry.sha256))
            {
                fs::rename(&part_dest, &file_dest).map_err(|e| e.to_string())?;
                total += entry.size_bytes;
                let _ = report.send((total, manifest_total));
                continue;
            }
            let _ = fs::remove_file(&part_dest);
            offset = 0;
        }
        let mut output = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&part_dest)
            .map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        if offset > 0 {
            let mut buf = vec![0u8; 256 * 1024];
            let mut remaining = offset;
            while remaining > 0 {
                let to_read = (remaining as usize).min(buf.len());
                let n = output.read(&mut buf[..to_read]).map_err(|e| e.to_string())?;
                if n == 0 {
                    offset -= remaining;
                    output.set_len(offset).map_err(|e| e.to_string())?;
                    break;
                }
                hash.update(&buf[..n]);
                remaining -= n as u64;
            }
            output
                .seek(SeekFrom::Start(offset))
                .map_err(|e| e.to_string())?;
            let _ = report.send((total + offset, manifest_total));
        }
        // 断点续传：暂停或网络失败时保留磁盘 `.part` 文件；仅显式取消时清理。
        'resume: loop {
            match *control.borrow() {
                Command::Pause => {
                    let _ = output.sync_data();
                    return Ok(TransferOutcome::Paused);
                }
                Command::Cancel => return Ok(TransferOutcome::Cancelled),
                Command::Run => {}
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
                    output.rewind().map_err(|e| e.to_string())?;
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
                    report
                        .send((total + offset, manifest_total))
                        .map_err(|_| "下载窗口已退出")?;
                    last = Instant::now();
                }
            }
        }
        verify(entry, offset, hash)?;
        output.sync_all().map_err(|e| e.to_string())?;
        drop(output);
        fs::rename(&part_dest, &file_dest).map_err(|e| e.to_string())?;
        total += offset;
        let _ = report.send((total, manifest_total));
    }
    Ok(match *control.borrow() {
        Command::Run => TransferOutcome::Completed,
        Command::Pause => TransferOutcome::Paused,
        Command::Cancel => TransferOutcome::Cancelled,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_continues_remaining_packs_after_single_failure_or_cancel() {
        let mut pending = vec![Pack::Speech(SpeechModel::SenseVoice), Pack::Punctuation];
        assert_eq!(
            advance(&mut pending, &Ok(true)),
            Some(Pack::Speech(SpeechModel::SenseVoice))
        );
        assert_eq!(pending, [Pack::Punctuation]);
        for end in [Ok(false), Err("校验失败".into())] {
            let mut tail = pending.clone();
            assert_eq!(advance(&mut tail, &end), Some(Pack::Punctuation));
            assert!(tail.is_empty());
        }
    }
    #[test]
    fn official_manifest_accepts_verified_newer_version_and_rejects_bad_hash() {
        let pack = Pack::Punctuation;
        let m = pack.manifest();
        let mut files = m
            .data
            .files
            .iter()
            .map(|f| (f.path.clone(), (f.size_bytes, f.sha256.clone())))
            .collect::<std::collections::BTreeMap<_, _>>();
        assert!(matches!(
            Pack::from_official_manifest(&m.id, &m.version, &files, None).unwrap(),
            VerifiedOfficialPack::Known { pack: p, .. } if p == pack
        ));
        let newer_json = serde_json::json!({
            "id": m.id,
            "name": m.name,
            "version": "9.9.9",
            "models": [],
            "modelPack": {
                "engine": m.data.engine,
                "params": m.data.params,
                "files": [{
                    "path": "model.onnx",
                    "sizeBytes": 128,
                    "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
                    "download": { "url": "https://modelscope.cn/models/henjicc/sayit-models/resolve/master/model.onnx" }
                }]
            }
        })
        .to_string();
        let mut newer_files = BTreeMap::new();
        newer_files.insert(
            "model.onnx".into(),
            (
                128,
                "0000000000000000000000000000000000000000000000000000000000000000".into(),
            ),
        );
        assert!(matches!(
            Pack::from_official_manifest(&m.id, "9.9.9", &newer_files, Some(&newer_json)).unwrap(),
            VerifiedOfficialPack::Known { pack: p, manifest, .. } if p == pack && manifest.version == "9.9.9"
        ));
        files.values_mut().next().unwrap().1.clear();
        assert!(Pack::from_official_manifest(&m.id, &m.version, &files, None).is_err());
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
    async fn paused_download_exits_without_connecting_and_preserves_stage() {
        let stage = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&stage).unwrap();
        let (_tx, control) = watch::channel(Command::Pause);
        let (report, _) = mpsc::unbounded_channel();
        let result = transfer(
            Pack::Speech(SpeechModel::SenseVoice).manifest(),
            &stage,
            control,
            report,
        )
        .await;
        fs::remove_dir_all(&stage).unwrap();
        assert_eq!(result.unwrap(), TransferOutcome::Paused);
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

    #[test]
    fn pack_dir_matching_avoids_cohere_and_cohere_nano_collision() {
        let tmp = std::env::temp_dir().join(format!("sayit-pack-match-{}", uuid::Uuid::new_v4()));
        let cohere = tmp.join("cohere-transcribe-2.0-1.0.0");
        let nano = tmp.join("cohere-transcribe-2.0-nano-1.0.0");
        let _ = fs::create_dir_all(&cohere);
        let _ = fs::create_dir_all(&nano);
        assert!(pack_dir_matches(
            &cohere,
            "cohere-transcribe-2.0-1.0.0",
            "cohere-transcribe-2.0-",
            "cohere-transcribe-2.0"
        ));
        assert!(!pack_dir_matches(
            &nano,
            "cohere-transcribe-2.0-nano-1.0.0",
            "cohere-transcribe-2.0-",
            "cohere-transcribe-2.0"
        ));
        assert!(!pack_dir_matches(
            &nano,
            ".part-cohere-transcribe-2.0-nano-1.0.0",
            ".part-cohere-transcribe-2.0-",
            "cohere-transcribe-2.0"
        ));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn extra_manifest_rejects_traversal_and_verify_ignores_hex_case() {
        assert!(!is_safe_pack_segment(""));
        assert!(!is_safe_pack_segment("."));
        assert!(!is_safe_pack_segment(".."));
        assert!(!is_safe_pack_segment("../evil"));
        assert!(!is_safe_pack_segment("foo/bar"));
        assert!(is_safe_pack_segment("1.2.3-beta_1"));

        let mut hasher = Sha256::new();
        hasher.update(b"abc");
        let upper = format!(
            "{}",
            hasher
                .clone()
                .finalize()
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<String>()
        );
        let entry = Entry {
            path: "model.bin".into(),
            size_bytes: 3,
            sha256: upper,
            download: Download {
                url: "https://cdn.example.com/model.bin".into(),
            },
        };
        assert!(verify(&entry, 3, hasher).is_ok());
    }

    #[test]
    fn production_model_dir_guard_blocks_formal_app_and_shared_data_paths() {
        let prod_dir = PathBuf::from(r"C:\Users\example\AppData\Roaming\com.henjicc.sayit\models\sensevoice");
        assert!(is_production_model_dir(&prod_dir));
        let prod_data = PathBuf::from(r"D:\Apps\SayItData\models\paraformer");
        assert!(is_production_model_dir(&prod_data));

        let beta_tmp = std::env::temp_dir().join(format!("sayit-nshbeta-guard-{}", uuid::Uuid::new_v4()));
        let beta_pack = beta_tmp.join("SayItBetaData").join("model-packs").join("sensevoice-1.0.0");
        assert!(!is_production_model_dir(&beta_pack));

        // 含正式版 say-it-state.json 的任意自定义目录及其子目录也必须拦截。
        let custom_formal = beta_tmp.join("custom-root");
        let custom_models = custom_formal.join("models").join("sensevoice");
        let _ = fs::create_dir_all(&custom_models);
        let _ = fs::write(custom_formal.join("say-it-state.json"), b"{}");
        assert!(is_production_model_dir(&custom_models));
        let _ = fs::remove_dir_all(&beta_tmp);
    }

    #[test]
    fn corrupt_dir_marks_pack_incomplete_and_clear_restores_it() {
        let tmp = std::env::temp_dir().join(format!("sayit-corrupt-pack-{}", uuid::Uuid::new_v4()));
        let pack = Pack::Punctuation;
        let manifest = pack.manifest();
        let dir = tmp.join(pack.source().0);
        for entry in &manifest.data.files {
            let p = dir.join(&entry.path);
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let f = fs::File::create(&p).unwrap();
            f.set_len(entry.size_bytes).unwrap();
        }
        assert!(pack.complete_with(manifest, &dir));
        assert!(!pack.complete_verified(manifest, &dir));
        mark_dir_corrupt(&dir);
        assert!(is_dir_marked_corrupt(&dir));
        assert!(!pack.complete_with(manifest, &dir));
        clear_dir_corrupt(&dir);
        assert!(!is_dir_marked_corrupt(&dir));
        assert!(pack.complete_with(manifest, &dir));
        let _ = fs::remove_dir_all(&tmp);
    }
}
