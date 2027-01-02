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
        if !self.models.is_empty() {
            return self.models.iter().any(|m| m.supports_alignment_timestamps);
        }
        if let Some(flag) = self
            .data
            .params
            .get("wordTimestamps")
            .and_then(serde_json::Value::as_bool)
        {
            return flag;
        }
        self.data
            .engine
            .trim()
            .eq_ignore_ascii_case("sherpa-onnx-offline")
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

fn is_beta_data_dir(root: &Path) -> bool {
    if crate::identity::IS_BETA {
        return true;
    }
    root.join(".sayit-nsh-beta-root.json").is_file()
        || root.components().any(|comp| {
            matches!(comp, Component::Normal(seg) if {
                let s = seg.to_string_lossy();
                s.eq_ignore_ascii_case("com.henjicc.sayit.nshbeta")
                    || s.eq_ignore_ascii_case("SayItBetaData")
            })
        })
}

fn is_formal_model_pack_plugin_dir(dir: &Path, expected_id: &str) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    let Ok(bytes) = fs::read(dir.join("manifest.json")) else {
        return false;
    };
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    val.pointer("/runtime/kind").and_then(serde_json::Value::as_str) == Some("model-pack")
        && val.get("id").and_then(serde_json::Value::as_str) == Some(expected_id)
}

fn extra_pack_dir_complete(manifest: &Manifest, dir: &Path) -> bool {
    !is_dir_marked_corrupt(dir)
        && !manifest.data.files.is_empty()
        && manifest.data.files.iter().all(|f| {
            safe_model_file_path(&f.path).is_some_and(|rel| {
                dir.join(rel)
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() == f.size_bytes)
            })
        })
}

fn installed_extra_packs_in(data_root: &Path) -> Vec<ExtraPack> {
    let mut out = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    // 1. 优先发现原生受管目录 `<data_root>/model-packs/` 中的额外模型包。
    let packs_root = data_root.join("model-packs");
    if let Ok(entries) = fs::read_dir(&packs_root) {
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
            let dir = packs_root.join(format!("{}-{}", manifest.id, manifest.version));
            if extra_pack_dir_complete(&manifest, &dir) && seen_ids.insert(manifest.id.clone()) {
                out.push(ExtraPack { manifest, dir });
            }
        }
    }

    // 2. 透明发现正式版布局 `<data_root>/plugins/<id>/manifest.json` + `<data_root>/models/<id>/`（或内嵌权重）。
    let plugins_root = data_root.join("plugins");
    let formal_models = data_root.join("models");
    if let Ok(entries) = fs::read_dir(&plugins_root) {
        for entry in entries.flatten() {
            let plugin_dir = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            if entry
                .file_name()
                .to_str()
                .is_none_or(|n| n.starts_with('.'))
            {
                continue;
            }
            let manifest_path = plugin_dir.join("manifest.json");
            let Ok(bytes) = fs::read(&manifest_path) else {
                continue;
            };
            let Ok(raw_val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                continue;
            };
            if raw_val
                .pointer("/runtime/kind")
                .and_then(serde_json::Value::as_str)
                != Some("model-pack")
                || !raw_val.get("modelPack").is_some_and(serde_json::Value::is_object)
            {
                continue;
            }
            let Ok(manifest) = serde_json::from_value::<Manifest>(raw_val) else {
                continue;
            };
            if !is_safe_pack_segment(&manifest.id)
                || Pack::ALL.into_iter().any(|p| p.manifest().id == manifest.id)
                || manifest.data.engine == "ppocr-mnn"
                || manifest.id == "official.ppocr-mnn"
                || seen_ids.contains(&manifest.id)
            {
                continue;
            }
            let weight_dir = [formal_models.join(&manifest.id), plugin_dir.clone()]
                .into_iter()
                .find(|dir| dir.is_dir() && extra_pack_dir_complete(&manifest, dir));
            if let Some(dir) = weight_dir
                && seen_ids.insert(manifest.id.clone())
            {
                out.push(ExtraPack { manifest, dir });
            }
        }
    }

    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    out
}

pub fn installed_extra_packs() -> Vec<ExtraPack> {
    let Some(data_root) = crate::settings_ext::cached_effective_data_dir() else {
        return Vec::new();
    };
    installed_extra_packs_in(&data_root)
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
        let data_root = crate::settings_ext::cached_effective_data_dir();
        self.partial_bytes_in(manifest, data_root.as_deref())
    }

    fn partial_bytes_in(self, manifest: &Manifest, data_root: Option<&Path>) -> u64 {
        if let Some(root) = data_root
            && is_safe_pack_segment(&manifest.version)
        {
            let stage = root
                .join("model-packs")
                .join(format!(".part-{}-{}", self.source().0, manifest.version));
            if stage.is_dir() {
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
                if bytes > 0 {
                    return bytes;
                }
            }
        }
        if let Some(data_root) = data_root {
            let formal_dir = data_root.join("models").join(&manifest.id);
            if formal_dir.is_dir() {
                let total: u64 = manifest.data.files.iter().map(|f| f.size_bytes).sum();
                let mut ready = 0u64;
                let mut part = 0u64;
                let mut has_part = false;
                for entry in &manifest.data.files {
                    let Some(rel) = safe_model_file_path(&entry.path) else {
                        continue;
                    };
                    let dest = formal_dir.join(rel);
                    if dest
                        .metadata()
                        .is_ok_and(|m| m.is_file() && m.len() == entry.size_bytes)
                    {
                        ready = ready.saturating_add(entry.size_bytes);
                        continue;
                    }
                    if let Ok(meta) = fs::metadata(partial_path(&dest))
                        && meta.is_file()
                    {
                        has_part = true;
                        part = part.saturating_add(meta.len().min(entry.size_bytes));
                    }
                }
                if ready < total && has_part {
                    return ready.saturating_add(part).min(total);
                }
            }
        }
        0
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
        let data_root = crate::settings_ext::cached_effective_data_dir();
        self.clear_partial_in(p, data_root.as_deref());
    }

    fn formal_dir_has_installed_version(
        self,
        p: &Preferences,
        data_root: &Path,
        formal_dir: &Path,
        active_manifest: &Manifest,
    ) -> bool {
        if Self::files_match_size(active_manifest, formal_dir)
            || Self::files_match_size(self.manifest(), formal_dir)
        {
            return true;
        }
        if self == Self::Text(Polish::Balanced)
            && formal_dir.join("sayit-polish-4b-intent-Q4_K_M.gguf").is_file()
        {
            return true;
        }
        let formal_manifest_path = data_root
            .join("plugins")
            .join(&self.manifest().id)
            .join("manifest.json");
        if formal_manifest_path.try_exists().unwrap_or(true) {
            let Ok(bytes) = fs::read(&formal_manifest_path) else {
                return true;
            };
            let Ok(old_manifest) = serde_json::from_slice::<Manifest>(&bytes) else {
                return true;
            };
            if !self.validate_manifest(&old_manifest)
                || Self::files_match_size(&old_manifest, formal_dir)
            {
                return true;
            }
        }
        self.external_manifest_in(p, Some(data_root))
            .is_some_and(|ext| Self::files_match_size(&ext, formal_dir))
    }

    fn clear_partial_in(self, p: &Preferences, data_root: Option<&Path>) {
        if let Some(data_root) = data_root {
            let root = data_root.join("model-packs");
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
            if !is_beta_data_dir(data_root) {
                let formal_dir = data_root.join("models").join(&self.manifest().id);
                if formal_dir.is_dir() {
                    let manifest = self.manifest_for_in(p, Some(data_root));
                    let mut has_part = false;
                    let mut has_unexpected_file = false;
                    for entry in &manifest.data.files {
                        if let Some(rel) = safe_model_file_path(&entry.path) {
                            let dest = formal_dir.join(&rel);
                            let part = partial_path(&dest);
                            if part.is_file() {
                                has_part = true;
                                let _ = fs::remove_file(part);
                            }
                            if let Ok(meta) = dest.metadata()
                                && meta.is_file()
                                && meta.len() != entry.size_bytes
                            {
                                has_unexpected_file = true;
                            }
                        }
                    }
                    // 仅在目录确属该清单未完成的半下载状态（存在对应 .part、无任何已安装版本占用且无大小不符的旧版正式文件）时才清理已落盘正式文件。
                    let can_clean_formal = has_part
                        && !has_unexpected_file
                        && !self.formal_dir_has_installed_version(
                            p,
                            data_root,
                            &formal_dir,
                            &manifest,
                        );
                    if can_clean_formal {
                        for entry in &manifest.data.files {
                            if let Some(rel) = safe_model_file_path(&entry.path) {
                                let dest = formal_dir.join(&rel);
                                if dest.is_file() {
                                    let _ = fs::remove_file(&dest);
                                }
                            }
                        }
                        let _ = fs::remove_dir(&formal_dir);
                    }
                }
            }
        }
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
    fn beta_manifest_path_in(self, data_root: &Path) -> PathBuf {
        data_root
            .join("model-packs")
            .join(format!("{}.manifest.json", self.source().0))
    }
    fn beta_manifest_path(self) -> Option<PathBuf> {
        crate::settings_ext::cached_effective_data_dir()
            .map(|root| self.beta_manifest_path_in(&root))
    }
    fn beta_manifest_in(self, data_root: &Path) -> Option<Manifest> {
        let packs_root = data_root.join("model-packs");
        let path = self.beta_manifest_path_in(data_root);
        let bytes = fs::read(path).ok()?;
        let manifest = serde_json::from_slice::<Manifest>(&bytes).ok()?;
        (self.validate_manifest(&manifest)
            && self.complete_with(&manifest, &self.installed_with(&manifest, &packs_root)))
        .then_some(manifest)
    }
    fn beta_manifest(self) -> Option<Manifest> {
        let data_root = crate::settings_ext::cached_effective_data_dir()?;
        self.beta_manifest_in(&data_root)
    }
    fn external_manifest_in(self, p: &Preferences, data_root: Option<&Path>) -> Option<Manifest> {
        // 1. 优先检查有效数据根目录下的正式版清单 `<data_root>/plugins/<pack_id>/manifest.json`（需对应权重已就绪，避免未下载旧清单覆盖内置下载地址）。
        if let Some(root) = data_root {
            let formal_manifest_path = root
                .join("plugins")
                .join(&self.manifest().id)
                .join("manifest.json");
            if let Ok(bytes) = fs::read(&formal_manifest_path)
                && let Ok(manifest) = serde_json::from_slice::<Manifest>(&bytes)
                && self.validate_manifest(&manifest)
            {
                let weight_candidates = [
                    root.join("models").join(&manifest.id),
                    root.join("models").join(self.source().0),
                    root.join("plugins").join(&manifest.id),
                ];
                if weight_candidates
                    .iter()
                    .any(|dir| dir.is_dir() && self.complete_with(&manifest, dir))
                {
                    return Some(manifest);
                }
            }
        }
        // 2. 兼容用户显式指定 `Preferences.models` 外部目录旁的 `plugins/<pack_id>/manifest.json`（需对应权重已就绪，避免未下载旧清单覆盖内置下载地址）。
        let root = engine::model_root(p);
        let plugin_dir = root.parent()?.join("plugins").join(&self.manifest().id);
        let bytes = fs::read(plugin_dir.join("manifest.json")).ok()?;
        let manifest = serde_json::from_slice::<Manifest>(&bytes).ok()?;
        if !self.validate_manifest(&manifest) {
            return None;
        }
        let weight_candidates = [
            root.join(&manifest.id),
            root.join(self.source().0),
            plugin_dir,
        ];
        weight_candidates
            .iter()
            .any(|dir| dir.is_dir() && self.complete_with(&manifest, dir))
            .then_some(manifest)
    }
    fn external_manifest(self, p: &Preferences) -> Option<Manifest> {
        let data_root = crate::settings_ext::cached_effective_data_dir();
        self.external_manifest_in(p, data_root.as_deref())
    }
    pub fn has_external_manifest(self, p: &Preferences) -> bool {
        self.beta_manifest().is_none() && self.external_manifest(p).is_some()
    }
    fn manifest_for_in(self, p: &Preferences, data_root: Option<&Path>) -> Manifest {
        data_root
            .and_then(|root| self.beta_manifest_in(root))
            .or_else(|| self.external_manifest_in(p, data_root))
            .unwrap_or_else(|| self.manifest().clone())
    }
    pub fn manifest_for(self, p: &Preferences) -> Manifest {
        let data_root = crate::settings_ext::cached_effective_data_dir();
        self.manifest_for_in(p, data_root.as_deref())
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
    fn candidates_in(self, p: &Preferences, data_root: Option<&Path>) -> Vec<PathBuf> {
        let mut dirs = Vec::with_capacity(7);
        let push_unique = |list: &mut Vec<PathBuf>, candidate: PathBuf| {
            if !list.contains(&candidate) {
                list.push(candidate);
            }
        };
        if let Some(root) = data_root {
            let packs_dir = root.join("model-packs");
            let active = self.installed_with(&self.manifest_for_in(p, Some(root)), &packs_dir);
            push_unique(&mut dirs, active);
            push_unique(&mut dirs, self.installed(&packs_dir));
            // 透明回退正式版 `<data_root>/models/<pack_id>`、`<data_root>/models/<slug>` 与内嵌 `<data_root>/plugins/<pack_id>`。
            push_unique(&mut dirs, root.join("models").join(self.manifest().id.as_str()));
            push_unique(&mut dirs, root.join("models").join(self.source().0));
            push_unique(&mut dirs, root.join("plugins").join(self.manifest().id.as_str()));
        }
        let root = engine::model_root(p);
        push_unique(&mut dirs, root.join(self.source().0));
        push_unique(&mut dirs, root.join(self.manifest().id.as_str()));
        dirs
    }
    fn candidates(self, p: &Preferences) -> Vec<PathBuf> {
        let data_root = crate::settings_ext::cached_effective_data_dir();
        self.candidates_in(p, data_root.as_deref())
    }
    fn directory_present_in(self, p: &Preferences, data_root: Option<&Path>) -> bool {
        let manifest = self.manifest_for_in(p, data_root);
        self.candidates_in(p, data_root)
            .iter()
            .any(|dir| dir.is_dir() && self.complete_with(&manifest, dir))
    }
    /// 只有清单中的全部权重都存在且大小匹配时才算已下载。
    pub fn directory_present(self, p: &Preferences) -> bool {
        let data_root = crate::settings_ext::cached_effective_data_dir();
        self.directory_present_in(p, data_root.as_deref())
    }
    fn dir_in(self, p: &Preferences, data_root: Option<&Path>) -> PathBuf {
        let manifest = self.manifest_for_in(p, data_root);
        let candidates = self.candidates_in(p, data_root);
        for dir in &candidates {
            if self.complete_with(&manifest, dir) {
                return dir.clone();
            }
        }
        // 兼容正式版旧 4B 整理模型目录（文件名为 legacy gguf）
        if self == Self::Text(Polish::Balanced) {
            for dir in &candidates {
                if dir.join("sayit-polish-4b-intent-Q4_K_M.gguf").is_file() {
                    return dir.clone();
                }
            }
        }
        engine::model_root(p).join(self.source().0)
    }
    pub fn dir(self, p: &Preferences) -> PathBuf {
        let data_root = crate::settings_ext::cached_effective_data_dir();
        self.dir_in(p, data_root.as_deref())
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

    fn uninstall_in(self, p: &Preferences, data_root: Option<&Path>) -> Result<(), String> {
        let Some(data_root) = data_root else {
            return Err("无法定位本地模型目录".into());
        };
        let beta_mode = is_beta_data_dir(data_root);
        let packs_root = data_root.join("model-packs");
        let allowed_packs = (!beta_mode || !is_production_model_dir(&packs_root))
            .then(|| fs::canonicalize(&packs_root).ok())
            .flatten()
            .filter(|r| !beta_mode || !is_production_model_dir(r));
        let allowed_formal_models = (!beta_mode)
            .then(|| fs::canonicalize(data_root.join("models")).ok())
            .flatten();
        let allowed_formal_plugins = (!beta_mode)
            .then(|| fs::canonicalize(data_root.join("plugins")).ok())
            .flatten();

        let mut removed = false;
        let mut skipped_external = false;
        let mut targets = self.candidates_in(p, Some(data_root));
        if let Ok(entries) = fs::read_dir(&packs_root) {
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
        let expected_id = self.manifest().id.as_str();
        for candidate in targets {
            let Ok(meta) = fs::symlink_metadata(&candidate) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                continue;
            }
            let Ok(canon) = fs::canonicalize(&candidate) else {
                continue;
            };
            let in_managed_packs = allowed_packs
                .as_ref()
                .is_some_and(|root| canon.starts_with(root) && canon != *root)
                && (!beta_mode
                    || (!is_production_model_dir(&candidate) && !is_production_model_dir(&canon)));
            let in_own_formal_models = allowed_formal_models
                .as_ref()
                .is_some_and(|root| canon.starts_with(root) && canon != *root);
            let in_own_formal_plugins = allowed_formal_plugins
                .as_ref()
                .is_some_and(|root| canon.starts_with(root) && canon != *root)
                && is_formal_model_pack_plugin_dir(&canon, expected_id);
            if !(in_managed_packs || in_own_formal_models || in_own_formal_plugins) {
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
                return Err(if beta_mode {
                    "该模型位于正式版共享目录，为保护正式版数据不可在测试版中删除"
                } else {
                    "该模型位于外部共享目录，无法自动卸载，请手动清理"
                }
                .into());
            }
            return Err("未找到可卸载的本地模型目录".into());
        }
        let mpath = self.beta_manifest_path_in(data_root);
        if mpath.is_file() {
            let _ = fs::remove_file(mpath);
        }
        Ok(())
    }

    /// 卸载本地模型包：全程挂起该包的驻留调度并同步释放常驻句柄与进程；
    /// 仅移除当前有效数据目录受管的模型目录（测试版下严禁删除正式版或外部共享目录权重）。
    pub fn uninstall(self, p: &Preferences) -> Result<(), String> {
        let _write_guard = crate::settings_ext::try_enter_data_write()?;
        let _suspend = crate::engine::residency::suspend_pack_blocking(&self.manifest().id);
        let data_root = crate::settings_ext::cached_effective_data_dir();
        self.uninstall_in(p, data_root.as_deref())?;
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

pub(crate) fn clear_dir_corrupt(dir: &Path) {
    let key = canonical_dir_key(dir);
    if let Ok(mut s) = CORRUPT_DIRS.lock() {
        s.remove(&key);
        s.remove(dir);
    }
}

pub(crate) fn clear_pack_corrupt_marks(
    data_root: &Path,
    prefs: &Preferences,
    pack_id: &str,
    version: &str,
) {
    let packs_root = data_root.join("model-packs");
    clear_dir_corrupt(&packs_root.join(format!("{pack_id}-{version}")));
    clear_dir_corrupt(&data_root.join("models").join(pack_id));
    clear_dir_corrupt(&data_root.join("plugins").join(pack_id));
    if let Some(pack) = Pack::ALL
        .into_iter()
        .find(|p| p.manifest().id == pack_id || p.source().0 == pack_id)
    {
        clear_dir_corrupt(&packs_root.join(format!("{}-{version}", pack.source().0)));
        clear_dir_corrupt(&data_root.join("models").join(pack.source().0));
        clear_dir_corrupt(&pack.dir(prefs));
    }
}

fn is_production_model_dir(path: &Path) -> bool {
    let check_one = |p: &Path| {
        crate::settings_ext::path_is_production_dir(p)
            || crate::settings_ext::dir_has_production_artifacts(p)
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

/// 核验所有非内置（扩展目录 / 离线导入 / 正式版目录）模型包已安装权重的 SHA256。
fn verify_installed_extra_hashes_in(data_root: &Path) -> Vec<(String, String, String)> {
    let mut problems = Vec::new();
    for pack in installed_extra_packs_in(data_root) {
        let label = pack.display_name();
        let mut corrupt = false;
        for file_entry in &pack.manifest.data.files {
            let Some(rel) = safe_model_file_path(&file_entry.path) else {
                corrupt = true;
                problems.push((
                    pack.manifest.id.clone(),
                    label.clone(),
                    format!("{} 路径不合法", file_entry.path),
                ));
                break;
            };
            let file_path = pack.dir.join(rel);
            match file_sha256_cached(&file_path) {
                Ok(actual) if actual.eq_ignore_ascii_case(&file_entry.sha256) => {}
                Ok(_) => {
                    corrupt = true;
                    problems.push((
                        pack.manifest.id.clone(),
                        label.clone(),
                        format!("{} 校验和不一致，请重新下载", file_entry.path),
                    ));
                    break;
                }
                Err(e) => {
                    corrupt = true;
                    problems.push((
                        pack.manifest.id.clone(),
                        label.clone(),
                        format!("校验 {} 失败：{e}", file_entry.path),
                    ));
                    break;
                }
            }
        }
        if corrupt {
            mark_dir_corrupt(&pack.dir);
        } else {
            clear_dir_corrupt(&pack.dir);
        }
    }
    problems
}

pub fn verify_installed_extra_hashes() -> Vec<(String, String, String)> {
    let Some(data_root) = crate::settings_ext::cached_effective_data_dir() else {
        return Vec::new();
    };
    verify_installed_extra_hashes_in(&data_root)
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
    let bytes = value.as_bytes();
    let has_drive_prefix = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let path = Path::new(value);
    if value.trim().is_empty()
        || value.contains('\\')
        || value.starts_with('/')
        || has_drive_prefix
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
    online_catalog_loaded: Stored<bool>,
    pub extra_installed: Signal<BTreeMap<String, String>>,
    extra_manifests: Signal<BTreeMap<String, OnlineModelUpdate>>,
    pub extra_progress: Signal<BTreeMap<String, (u64, u64)>>,
    pub extra_errors: Signal<BTreeMap<String, String>>,
    pub partial_rev: Signal<u64>,
    pending_jobs: Stored<VecDeque<DownloadJob>>,
    pending_extra_jobs: Stored<VecDeque<ExtraDownloadJob>>,
    controls: Stored<BTreeMap<Pack, watch::Sender<Command>>>,
    pack_cancels: Stored<BTreeMap<Pack, std::sync::Arc<crate::cancellation::CancellationFlag>>>,
    extra_controls: Stored<BTreeMap<String, watch::Sender<Command>>>,
    extra_cancels: Stored<BTreeMap<String, std::sync::Arc<crate::cancellation::CancellationFlag>>>,
    available: Signal<engine::Models>,
    prefs: Signal<Preferences>,
    persist: bool,
    owner: nsh_core::element::Owner,
}
impl Manager {
    fn spawn_root<T: 'static>(self, future: impl std::future::Future<Output = T> + 'static) {
        let _ = self.owner.run(|| spawn(future));
    }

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
            online_catalog_loaded: stored(false),
            extra_installed: signal(BTreeMap::new()),
            extra_manifests: signal(BTreeMap::new()),
            extra_progress: signal(BTreeMap::new()),
            extra_errors: signal(BTreeMap::new()),
            partial_rev: signal(0),
            pending_jobs: stored(VecDeque::new()),
            pending_extra_jobs: stored(VecDeque::new()),
            controls: stored(BTreeMap::new()),
            pack_cancels: stored(BTreeMap::new()),
            extra_controls: stored(BTreeMap::new()),
            extra_cancels: stored(BTreeMap::new()),
            available,
            prefs,
            persist,
            owner: nsh_core::element::Owner::current(),
        };
        if persist {
            let _ = crate::settings_ext::effective_data_dir();
            manager.extra_installed.set(scan_extra_installed());
            manager.extra_manifests.set(scan_extra_manifests());
            if !crate::settings::is_storage_corrupt_readonly()
                && prefs.with_untracked(|p| p.updater.auto_check)
            {
                manager.refresh_online_catalog();
            }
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
    pub fn watch(self, s: crate::state::Studio) {
        if s.preview {
            return;
        }
        let on_models = computed(move || s.page.get() == crate::application::Page::Models);
        effect(move || {
            if on_models.get() {
                self.ensure_online_catalog_loaded();
            }
        });
    }

    pub fn ensure_online_catalog_loaded(self) {
        if !self.persist || self.online_catalog_loaded.get() {
            return;
        }
        self.refresh_online_catalog();
    }

    pub fn refresh_online_catalog(self) {
        if self.online_loading.get_untracked() {
            return;
        }
        self.online_catalog_loaded.replace(true);
        let _ = self.online_loading.try_set(true);
        let _ = self.online_error.try_set(None);
        self.spawn_root(async move {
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
        self.spawn_root(async move {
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
        self.spawn_root(async move {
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
        let data_root =
            crate::settings_ext::cached_effective_data_dir().ok_or("无法定位模型目录")?;
        let root = data_root.join("model-packs");
        if root.is_dir() {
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
        }
        if !is_beta_data_dir(&data_root) {
            let formal_models = data_root.join("models");
            let formal_model_dir = formal_models.join(id);
            if let Ok(meta) = fs::symlink_metadata(&formal_model_dir)
                && !meta.file_type().is_symlink()
                && meta.is_dir()
                && let (Ok(canon_models), Ok(canon_target)) = (
                    fs::canonicalize(&formal_models),
                    fs::canonicalize(&formal_model_dir),
                )
                && canon_target.starts_with(&canon_models)
                && canon_target != canon_models
            {
                fs::remove_dir_all(&canon_target)
                    .map_err(|e| format!("卸载正式版模型目录失败（可能仍被占用）：{e}"))?;
                clear_dir_corrupt(&formal_model_dir);
                clear_dir_corrupt(&canon_target);
            }
            let formal_plugins = data_root.join("plugins");
            let formal_plugin_dir = formal_plugins.join(id);
            if is_formal_model_pack_plugin_dir(&formal_plugin_dir, id)
                && let (Ok(canon_plugins), Ok(canon_target)) = (
                    fs::canonicalize(&formal_plugins),
                    fs::canonicalize(&formal_plugin_dir),
                )
                && canon_target.starts_with(&canon_plugins)
                && canon_target != canon_plugins
            {
                fs::remove_dir_all(&canon_target)
                    .map_err(|e| format!("卸载正式版模型包清单失败：{e}"))?;
                clear_dir_corrupt(&formal_plugin_dir);
                clear_dir_corrupt(&canon_target);
            }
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
        self.pack_cancels.with(|map| {
            if let Some(flag) = map.get(&pack) {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        });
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
        self.pack_cancels.with(|map| {
            if let Some(flag) = map.get(&pack) {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        });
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
        self.pack_cancels.with(|map| {
            for flag in map.values() {
                flag.store(true, std::sync::atomic::Ordering::Release);
            }
        });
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
        let manifest_cancel =
            std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
        self.controls.with(|map| {
            map.insert(pack, tx);
        });
        self.pack_cancels.with(|map| {
            map.insert(pack, manifest_cancel.clone());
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
        self.spawn_root(async move {
            let (report, mut updates) = mpsc::unbounded_channel::<(u64, u64)>();
            let work = nsh_core::element::blocking(move || {
                install(job, control, manifest_cancel, report)
            });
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
            self.pack_cancels.with(|map| {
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
                Ok(TransferOutcome::Paused) => {}
                Ok(TransferOutcome::Cancelled) => {
                    let prefs = self.prefs.get_untracked();
                    pack.clear_partial(&prefs);
                    self.errors.update(|m| {
                        m.remove(&pack);
                    });
                }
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

fn cleanup_old_managed_pack_dirs(
    packs_root: &Path,
    keep_dest: &Path,
    prefix: &str,
    expected_id: &str,
) {
    if let Ok(entries) = fs::read_dir(packs_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir()
                && path != keep_dest
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| pack_dir_matches(&path, n, prefix, expected_id))
            {
                clear_dir_corrupt(&path);
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

fn install(
    job: DownloadJob,
    control: watch::Receiver<Command>,
    manifest_cancel: std::sync::Arc<crate::cancellation::CancellationFlag>,
    report: mpsc::UnboundedSender<(u64, u64)>,
) -> Result<TransferOutcome, String> {
    let pack = job.pack;
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let data_root = crate::settings_ext::cached_effective_data_dir().ok_or("无法定位数据目录")?;
    let root = data_root.join("model-packs");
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
        let raw = match crate::plugins::fetch_official_model_manifest(
            &upd.id,
            &upd.version,
            Some(manifest_cancel),
        ) {
            Ok(raw) => raw,
            Err(err) => {
                return match *control.borrow() {
                    Command::Pause => Ok(TransferOutcome::Paused),
                    Command::Cancel => {
                        if is_safe_pack_segment(&upd.version) {
                            let stage = root.join(format!(
                                ".part-{}-{}",
                                pack.source().0,
                                upd.version
                            ));
                            let _ = fs::remove_dir_all(&stage);
                        }
                        Ok(TransferOutcome::Cancelled)
                    }
                    Command::Run => Err(err),
                };
            }
        };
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
    // 复用正式版 `<data_root>/models/<pack_id>` 中未变更的已校验权重，避免重复下载数 GB。
    seed_stage_from_existing(&manifest, &data_root.join("models").join(&manifest.id), &stage);
    seed_stage_from_existing(&manifest, &data_root.join("models").join(pack.source().0), &stage);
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
                // 仅清理同代受管目录 `model-packs/<slug>-*` 中的旧/损坏版本；
                // 保留旧版 WebView 的 `models/<id>` 与 `plugins/<id>` 以保证回退零丢失（未变更权重已通过硬链接复用）。
                let prefix = format!("{}-", pack.source().0);
                let expected_id = pack.manifest().id.as_str();
                cleanup_old_managed_pack_dirs(&root, &dest, &prefix, expected_id);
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
    let root = model_packs_root().ok_or(if crate::identity::IS_BETA {
        "无法定位测试版数据目录"
    } else {
        "无法定位数据目录"
    })?;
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
                clear_dir_corrupt(&dest);
                let mpath = root.join(format!("{}.manifest.json", manifest.id));
                crate::services::write_private_file_atomically(&mpath, raw_json.as_bytes())?;
                // 清理同一额外模型包的旧版本受管目录，防止更新遗留旧权重。
                let prefix = format!("{}-", manifest.id);
                cleanup_old_managed_pack_dirs(&root, &dest, &prefix, &manifest.id);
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

fn check_stream_eof(offset: u64, expected_size: u64, output: &fs::File) -> Result<(), String> {
    if offset < expected_size {
        let _ = output.sync_data();
        return Err("下载中断，请重试".into());
    }
    Ok(())
}

fn finalize_verified_part(
    entry: &Entry,
    offset: u64,
    hash: Sha256,
    output: fs::File,
    part_dest: &Path,
    file_dest: &Path,
) -> Result<(), String> {
    if let Err(err) = verify(entry, offset, hash) {
        drop(output);
        let _ = fs::remove_file(part_dest);
        return Err(err);
    }
    output.sync_all().map_err(|e| e.to_string())?;
    drop(output);
    fs::rename(part_dest, file_dest).map_err(|e| e.to_string())?;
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
                let Some(chunk) = next else {
                    check_stream_eof(offset, entry.size_bytes, &output)?;
                    break 'resume;
                };
                checked_write(entry, &mut output, &mut hash, &mut offset, &chunk)?;
                if last.elapsed() >= Duration::from_millis(80) {
                    report
                        .send((total + offset, manifest_total))
                        .map_err(|_| "下载窗口已退出")?;
                    last = Instant::now();
                }
            }
        }
        finalize_verified_part(entry, offset, hash, output, &part_dest, &file_dest)?;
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
        // 缺少对应权重文件时，外部残留 manifest.json 不得覆盖内置清单
        fs::remove_file(dir.join("model.gguf")).unwrap();
        assert_eq!(pack.manifest_for(&prefs).version, pack.manifest().version);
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
        let prod_dir = PathBuf::from("example-root")
            .join("com.henjicc.sayit")
            .join("models")
            .join("sensevoice");
        assert!(is_production_model_dir(&prod_dir));
        let prod_data = PathBuf::from("example-apps")
            .join("SayItData")
            .join("models")
            .join("paraformer");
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

    #[test]
    fn formal_models_and_plugins_layout_is_discovered_and_uninstalled_safely() {
        let root = std::env::temp_dir().join(format!("sayit-formal-packs-{}", uuid::Uuid::new_v4()));
        let pack = Pack::Punctuation;
        let id = pack.manifest().id.clone();

        // 1. 仅存在正式版 `<root>/plugins/<id>/manifest.json` + `<root>/models/<id>/` 时透明识别，无需设置 Preferences.models
        let formal_model_dir = root.join("models").join(&id);
        let formal_plugin_dir = root.join("plugins").join(&id);
        fs::create_dir_all(&formal_model_dir).unwrap();
        fs::create_dir_all(&formal_plugin_dir).unwrap();
        let weight_bytes = b"formal-punct-weights";
        let weight_hash = {
            let mut hasher = Sha256::new();
            hasher.update(weight_bytes);
            hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        fs::write(formal_model_dir.join("model.onnx"), weight_bytes).unwrap();
        fs::write(
            formal_plugin_dir.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": id,
                "name": pack.manifest().name,
                "version": "2.4.0",
                "runtime": { "kind": "model-pack" },
                "models": [],
                "modelPack": {
                    "engine": pack.manifest().data.engine,
                    "params": pack.manifest().data.params,
                    "files": [{
                        "path": "model.onnx",
                        "sizeBytes": weight_bytes.len() as u64,
                        "sha256": weight_hash,
                        "download": { "url": "" }
                    }]
                }
            }))
            .unwrap(),
        )
        .unwrap();

        let prefs = Preferences::default();
        assert!(pack.directory_present_in(&prefs, Some(&root)));
        assert_eq!(pack.manifest_for_in(&prefs, Some(&root)).version, "2.4.0");
        assert_eq!(pack.dir_in(&prefs, Some(&root)), formal_model_dir);

        // 2. `<root>/model-packs/` 中的原生下载优先于正式版 `<root>/models/`
        let native_dir = root.join("model-packs").join(format!("{}-2.5.0", pack.source().0));
        fs::create_dir_all(&native_dir).unwrap();
        fs::write(native_dir.join("model.onnx"), weight_bytes).unwrap();
        fs::write(
            pack.beta_manifest_path_in(&root),
            serde_json::to_vec(&serde_json::json!({
                "id": id,
                "name": pack.manifest().name,
                "version": "2.5.0",
                "models": [],
                "modelPack": {
                    "engine": pack.manifest().data.engine,
                    "params": pack.manifest().data.params,
                    "files": [{
                        "path": "model.onnx",
                        "sizeBytes": weight_bytes.len() as u64,
                        "sha256": weight_hash,
                        "download": { "url": "" }
                    }]
                }
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(pack.manifest_for_in(&prefs, Some(&root)).version, "2.5.0");
        assert_eq!(pack.dir_in(&prefs, Some(&root)), native_dir);

        // 3. 正式版额外/第三方模型包在 `<root>/plugins/<extra_id>` + `<root>/models/<extra_id>` 中被透明发现，且忽略 JS 插件
        let extra_id = "community.formal-extra-asr";
        let extra_model_dir = root.join("models").join(extra_id);
        let extra_plugin_dir = root.join("plugins").join(extra_id);
        fs::create_dir_all(&extra_model_dir).unwrap();
        fs::create_dir_all(&extra_plugin_dir).unwrap();
        fs::write(extra_model_dir.join("encoder.onnx"), weight_bytes).unwrap();
        fs::write(
            extra_plugin_dir.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": extra_id,
                "name": "Formal Extra ASR",
                "version": "1.1.0",
                "runtime": { "kind": "model-pack" },
                "models": [],
                "modelPack": {
                    "engine": "sherpa-onnx-offline",
                    "params": {},
                    "files": [{
                        "path": "encoder.onnx",
                        "sizeBytes": weight_bytes.len() as u64,
                        "sha256": weight_hash,
                        "download": { "url": "" }
                    }]
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let js_plugin_dir = root.join("plugins").join("community.js-connector");
        fs::create_dir_all(&js_plugin_dir).unwrap();
        fs::write(
            js_plugin_dir.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": "community.js-connector",
                "name": "JS Connector",
                "version": "1.0.0",
                "runtime": { "kind": "javascript", "entrypoint": "index.js" }
            }))
            .unwrap(),
        )
        .unwrap();

        let extras = installed_extra_packs_in(&root);
        assert_eq!(extras.len(), 1);
        assert_eq!(extras[0].manifest.id, extra_id);
        assert_eq!(extras[0].dir, extra_model_dir);
        assert!(verify_installed_extra_hashes_in(&root).is_empty());

        // 4. 正式版原地卸载会清理受管 model-packs、正式版 models 与 model-pack plugins，不误删 JS 插件；
        //    测试版隔离构建下 `is_beta_data_dir` 恒为 true，仅清理受管 model-packs，不触碰正式版目录。
        assert_eq!(is_beta_data_dir(&root), crate::identity::IS_BETA);
        pack.uninstall_in(&prefs, Some(&root)).unwrap();
        assert!(!native_dir.exists());
        if crate::identity::IS_BETA {
            assert!(formal_model_dir.is_dir());
            assert!(formal_plugin_dir.is_dir());
        } else {
            assert!(!formal_model_dir.exists());
            assert!(!formal_plugin_dir.exists());
        }
        assert!(js_plugin_dir.is_dir());

        // 5. 测试版目录运行并挂载外部正式版 `Preferences.models` 时，严禁卸载外部正式版权重
        let beta_root = root.join("com.henjicc.sayit.nshbeta");
        let shared_formal_models = root.join("com.henjicc.sayit").join("models");
        let shared_pack_dir = shared_formal_models.join(pack.source().0);
        fs::create_dir_all(&beta_root).unwrap();
        fs::create_dir_all(&shared_pack_dir).unwrap();
        for entry in &pack.manifest().data.files {
            let p = shared_pack_dir.join(&entry.path);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            let f = fs::File::create(&p).unwrap();
            f.set_len(entry.size_bytes).unwrap();
        }
        let mut beta_prefs = Preferences::default();
        beta_prefs.models = shared_formal_models.to_string_lossy().into_owned();
        assert!(pack.uninstall_in(&beta_prefs, Some(&beta_root)).is_err());
        assert!(shared_pack_dir.is_dir());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn premature_eof_preserves_part_and_verify_failure_removes_corrupted_part() {
        let root = std::env::temp_dir().join(format!("sayit-part-eof-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let entry = Entry {
            path: "weights.bin".into(),
            size_bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            download: Download { url: String::new() },
        };
        let file_dest = root.join(&entry.path);
        let part_dest = partial_path(&file_dest);

        // 1. 提前 EOF：返回网络中断文案且保留 `.part` 以支持断点续传
        let mut partial = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&part_dest)
            .unwrap();
        partial.write_all(b"ab").unwrap();
        let eof_err = check_stream_eof(2, entry.size_bytes, &partial).unwrap_err();
        assert_eq!(eof_err, "下载中断，请重试");
        drop(partial);
        assert!(part_dest.is_file());

        // 2. 完整写入但哈希校验失败：自动清理损坏 `.part`
        let mut corrupt = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&part_dest)
            .unwrap();
        corrupt.write_all(b"abd").unwrap();
        let verify_err = finalize_verified_part(
            &entry,
            3,
            Sha256::new_with_prefix(b"abd"),
            corrupt,
            &part_dest,
            &file_dest,
        )
        .unwrap_err();
        assert!(verify_err.contains("校验失败"));
        assert!(!part_dest.exists());
        assert!(!file_dest.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clear_pack_corrupt_marks_clears_known_and_extra_directories() {
        let root = std::env::temp_dir().join(format!("sayit-corrupt-clear-{}", uuid::Uuid::new_v4()));
        let extra_dir = root.join("model-packs").join("community.asr-1.0.0");
        fs::create_dir_all(&extra_dir).unwrap();
        mark_dir_corrupt(&extra_dir);
        assert!(is_dir_marked_corrupt(&extra_dir));

        let prefs = Preferences::default();
        clear_pack_corrupt_marks(&root, &prefs, "community.asr", "1.0.0");
        assert!(!is_dir_marked_corrupt(&extra_dir));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cleanup_old_managed_pack_dirs_removes_stale_versions_without_touching_legacy_models() {
        let root = std::env::temp_dir().join(format!(
            "sayit-pack-rollback-guard-{}",
            uuid::Uuid::new_v4()
        ));
        let packs_root = root.join("model-packs");
        let old_ver = packs_root.join("ct-punct-zh-en-1.0.0");
        let new_ver = packs_root.join("ct-punct-zh-en-2.0.0");
        let formal_models = root.join("models").join("official.sherpa-ct-punct-zh-en");
        let formal_plugins = root.join("plugins").join("official.sherpa-ct-punct-zh-en");
        fs::create_dir_all(&old_ver).unwrap();
        fs::create_dir_all(&new_ver).unwrap();
        fs::create_dir_all(&formal_models).unwrap();
        fs::create_dir_all(&formal_plugins).unwrap();

        cleanup_old_managed_pack_dirs(
            &packs_root,
            &new_ver,
            "ct-punct-zh-en-",
            "official.sherpa-ct-punct-zh-en",
        );

        assert!(!old_ver.exists(), "同代旧版本目录应被清理");
        assert!(new_ver.is_dir(), "当前新版本目录应保留");
        assert!(formal_models.is_dir(), "旧版 WebView models/<id> 必须保留以支持回退");
        assert!(formal_plugins.is_dir(), "旧版 WebView plugins/<id> 必须保留以支持回退");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clear_partial_removes_stage_dir_and_incomplete_formal_multifile_downloads_only() {
        let root = std::env::temp_dir().join(format!(
            "sayit-pack-clear-partial-{}",
            uuid::Uuid::new_v4()
        ));
        let pack = Pack::Speech(SpeechModel::SenseVoice);
        let manifest = pack.manifest().clone();
        assert!(manifest.data.files.len() >= 2, "SenseVoice 应为多文件模型");

        // 1. 拉清单阶段取消场景：.part-<slug>-<ver> 暂存目录应被清除
        let stage = root
            .join("model-packs")
            .join(format!(".part-{}-9.9.9", pack.source().0));
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("partial.bin.part"), b"1234").unwrap();

        // 2. 正式版多文件半下载场景：小文件已完成、主权重仅 .part，取消后应全部清除使 partial_bytes 归零
        let formal_dir = root.join("models").join(&manifest.id);
        fs::create_dir_all(&formal_dir).unwrap();
        let small = &manifest.data.files[0];
        let main_file = &manifest.data.files[1];
        let small_path = formal_dir.join(safe_model_file_path(&small.path).unwrap());
        if let Some(parent) = small_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&small_path, vec![0u8; small.size_bytes as usize]).unwrap();
        let main_part = partial_path(&formal_dir.join(safe_model_file_path(&main_file.path).unwrap()));
        if let Some(parent) = main_part.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&main_part, b"partial-weight").unwrap();

        let prefs = Preferences::default();
        assert!(pack.partial_bytes_in(&manifest, Some(&root)) > 0);
        pack.clear_partial_in(&prefs, Some(&root));
        assert!(!stage.exists(), "暂存更新目录应被清理");
        assert!(!small_path.exists(), "半下载正式版已落盘小文件应一并清理");
        assert!(!main_part.exists(), "半下载 .part 文件应被清理");
        assert_eq!(pack.partial_bytes_in(&manifest, Some(&root)), 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clear_partial_preserves_installed_old_version_and_partless_incomplete_dir() {
        let root = std::env::temp_dir().join(format!(
            "sayit-pack-cancel-preserve-old-{}",
            uuid::Uuid::new_v4()
        ));
        let pack = Pack::Speech(SpeechModel::SenseVoice);
        let new_manifest = pack.manifest().clone();
        assert!(new_manifest.data.files.len() >= 2, "SenseVoice 应为多文件模型");

        let formal_dir = root.join("models").join(&new_manifest.id);
        fs::create_dir_all(&formal_dir).unwrap();
        let mut old_files = Vec::new();
        let mut manifest_files = Vec::new();
        for (idx, entry) in new_manifest.data.files.iter().enumerate() {
            let rel = safe_model_file_path(&entry.path).unwrap();
            let full = formal_dir.join(&rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            // 旧版本文件大小刻意与新清单不同
            let payload = format!("old-v1-weight-payload-{idx}-{}", entry.path).into_bytes();
            assert_ne!(payload.len() as u64, entry.size_bytes);
            fs::write(&full, &payload).unwrap();
            let hash = {
                let mut h = Sha256::new();
                h.update(&payload);
                h.finalize()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>()
            };
            manifest_files.push(serde_json::json!({
                "path": entry.path,
                "sizeBytes": payload.len() as u64,
                "sha256": hash,
                "download": { "url": "" }
            }));
            old_files.push((full, payload));
        }

        // 写入正式版旧版清单 plugins/<id>/manifest.json
        let formal_plugin_dir = root.join("plugins").join(&new_manifest.id);
        fs::create_dir_all(&formal_plugin_dir).unwrap();
        fs::write(
            formal_plugin_dir.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "id": new_manifest.id,
                "name": new_manifest.name,
                "version": "1.0.0",
                "runtime": { "kind": "model-pack" },
                "models": [],
                "modelPack": {
                    "engine": new_manifest.data.engine,
                    "params": new_manifest.data.params,
                    "files": manifest_files
                }
            }))
            .unwrap(),
        )
        .unwrap();

        // 模拟更新到新版中途取消（暂存目录在 model-packs/.part-<slug>-<ver>）
        let stage = root
            .join("model-packs")
            .join(format!(".part-{}-9.9.9", pack.source().0));
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("model.int8.onnx.part"), b"partial-new-version").unwrap();

        let prefs = Preferences::default();
        pack.clear_partial_in(&prefs, Some(&root));
        assert!(!stage.exists(), "新版暂存目录应被清理");
        for (path, expected) in &old_files {
            assert!(path.is_file(), "旧版正式文件不得被删除：{}", path.display());
            assert_eq!(&fs::read(path).unwrap(), expected);
        }

        // 即使已有 OTA v2 安装在 model-packs/（覆盖 manifest_for_in），再次更新到 v3 中途取消也绝不能删除 models/<id> 中的完整 v1
        let ota_dir = root
            .join("model-packs")
            .join(format!("{}-2.0.0", pack.source().0));
        fs::create_dir_all(&ota_dir).unwrap();
        let ota_payload = b"ota-v2-weight";
        let ota_hash = {
            let mut h = Sha256::new();
            h.update(ota_payload);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let ota_file = &new_manifest.data.files[0];
        let ota_file_path = ota_dir.join(safe_model_file_path(&ota_file.path).unwrap());
        if let Some(parent) = ota_file_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&ota_file_path, ota_payload).unwrap();
        fs::write(
            pack.beta_manifest_path_in(&root),
            serde_json::to_vec(&serde_json::json!({
                "id": new_manifest.id,
                "name": new_manifest.name,
                "version": "2.0.0",
                "models": [],
                "modelPack": {
                    "engine": new_manifest.data.engine,
                    "params": new_manifest.data.params,
                    "files": [{
                        "path": ota_file.path,
                        "sizeBytes": ota_payload.len() as u64,
                        "sha256": ota_hash,
                        "download": { "url": "" }
                    }]
                }
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(pack.manifest_for_in(&prefs, Some(&root)).version, "2.0.0");
        let stray_part = partial_path(&old_files[0].0);
        fs::write(&stray_part, b"stray-part").unwrap();
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("model.int8.onnx.part"), b"partial-v3").unwrap();
        pack.clear_partial_in(&prefs, Some(&root));
        assert!(!stage.exists());
        assert!(!stray_part.exists(), "残留 .part 应被清理");
        for (path, expected) in &old_files {
            assert!(path.is_file(), "OTA v2 覆盖清单下取消 v3 也绝不得删除旧版正式文件：{}", path.display());
            assert_eq!(&fs::read(path).unwrap(), expected);
        }

        // 即使移除旧版 plugins/<id>/manifest.json（只剩 models/<id> 中的旧版文件，无 .part），取消也绝不能删正式文件
        fs::remove_dir_all(&formal_plugin_dir).unwrap();
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("model.int8.onnx.part"), b"partial-new-version-2").unwrap();
        pack.clear_partial_in(&prefs, Some(&root));
        assert!(!stage.exists());
        for (path, expected) in &old_files {
            assert!(path.is_file(), "无旧版清单且无 .part 时也不得删除正式文件：{}", path.display());
            assert_eq!(&fs::read(path).unwrap(), expected);
        }

        // 没有 .part 但缺文件（如仅保留新清单中的单个小文件）：不删正式文件，且 partial_bytes 为 0 不卡在继续下载
        let _ = fs::remove_dir_all(&formal_dir);
        fs::create_dir_all(&formal_dir).unwrap();
        let small = &new_manifest.data.files[0];
        let small_path = formal_dir.join(safe_model_file_path(&small.path).unwrap());
        if let Some(parent) = small_path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&small_path, vec![0u8; small.size_bytes as usize]).unwrap();
        assert_eq!(
            pack.partial_bytes_in(&new_manifest, Some(&root)),
            0,
            "无 .part 但缺文件时不得上报半下载进度导致界面卡在继续下载"
        );
        pack.clear_partial_in(&prefs, Some(&root));
        assert!(small_path.is_file(), "无 .part 时不删除正式文件");

        let _ = fs::remove_dir_all(&root);
    }
}
