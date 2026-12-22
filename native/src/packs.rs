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
    crate::settings_ext::cached_effective_data_dir()
        .or_else(crate::settings_ext::effective_data_dir)
        .map(|d| d.join("model-packs"))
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
    fn external_manifest(self, p: &Preferences) -> Option<Manifest> {
        let root = engine::model_root(p);
        let path = root
            .parent()?
            .join("plugins")
            .join(self.manifest().id.clone())
            .join("manifest.json");
        let bytes = fs::read(path).ok()?;
        let manifest = serde_json::from_slice::<Manifest>(&bytes).ok()?;
        let catalog = self.manifest();
        (manifest.id == catalog.id
            && manifest.data.engine == catalog.data.engine
            && !manifest.data.files.is_empty()
            && manifest.data.params.is_object()
            && manifest.data.files.iter().all(|file| {
                safe_model_file_path(&file.path).is_some()
                    && file.size_bytes > 0
                    && file.sha256.len() == 64
                    && file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            }))
        .then_some(manifest)
    }
    pub fn has_external_manifest(self, p: &Preferences) -> bool {
        self.external_manifest(p).is_some()
    }
    pub fn manifest_for(self, p: &Preferences) -> Manifest {
        self.external_manifest(p)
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
    fn installed(self, root: &Path) -> PathBuf {
        root.join(format!("{}-{}", self.source().0, self.manifest().version))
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
        let mut dirs = Vec::with_capacity(3);
        if let Some(root) = crate::settings_ext::cached_effective_data_dir() {
            dirs.push(self.installed(&root.join("model-packs")));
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

#[derive(Clone, Copy)]
pub struct Manager {
    pub progress: Signal<Option<Progress>>,
    pub queued: Signal<Vec<Pack>>,
    pub error: Signal<Option<(Pack, String)>>,
    start: Stored<mpsc::UnboundedSender<Pack>>,
    control: Stored<watch::Sender<Command>>,
}
impl Manager {
    pub fn new(
        persist: bool,
        available: Signal<engine::Models>,
        prefs: Signal<Preferences>,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (control, _) = watch::channel(Command::Run);
        let manager = Self {
            progress: signal(None),
            queued: signal(Vec::new()),
            error: signal(None),
            start: stored(tx),
            control: stored(control),
        };
        if persist {
            let _ = crate::settings_ext::effective_data_dir();
            // 任务属于托盘应用，切页或关掉主窗口后继续接收进度。
            spawn(async move {
                while let Some(pack) = rx.recv().await {
                    let control = manager.control.with(|tx| tx.subscribe());
                    let (report, mut updates) = mpsc::unbounded_channel();
                    let work = nsh_core::element::blocking(move || install(pack, control, report));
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
                    let mut pending = manager.queued.get_untracked();
                    let next = advance(&mut pending, &result);
                    manager.queued.set(pending);
                    if let Some(next) = next {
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
    pub fn download(self, packs: &[Pack]) {
        let Some((&pack, rest)) = packs.split_first() else {
            return;
        };
        if self.progress.get_untracked().is_some() {
            return;
        }
        self.error.set(None);
        self.queued.set(rest.to_vec());
        self.begin(pack)
    }
    fn begin(self, pack: Pack) {
        self.control.with(|c| c.send_replace(Command::Run));
        self.progress.set(Some(Progress {
            pack,
            bytes: 0,
            command: Command::Run,
        }));
        if self.start.with(|tx| tx.send(pack)).is_err() {
            self.queued.set(Vec::new());
            self.progress.set(None);
            self.error.set(Some((pack, "下载任务不可用".into())))
        }
    }
    pub fn command(self, cmd: Command) {
        if cmd == Command::Cancel {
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

fn install(
    pack: Pack,
    control: watch::Receiver<Command>,
    report: mpsc::UnboundedSender<u64>,
) -> Result<bool, String> {
    let _write_guard = crate::settings_ext::try_enter_data_write()?;
    let root = model_packs_root().ok_or("无法定位测试版数据目录")?;
    let dest = pack.installed(&root);
    if pack.complete(&dest) {
        return Ok(true);
    }
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let stage = root.join(format!(".part-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
        .and_then(|rt| rt.block_on(transfer(pack, &stage, control, report)))
        .and_then(|ready| {
            if ready {
                // 损坏的版本保留在同一模型目录，只有新文件全部校验通过才切换。
                if dest.try_exists().map_err(|e| e.to_string())? {
                    let backup = root.join(format!(".incomplete-{}", uuid::Uuid::new_v4()));
                    fs::rename(&dest, &backup).map_err(|e| e.to_string())?;
                    if let Err(error) = fs::rename(&stage, &dest) {
                        fs::rename(backup, &dest)
                            .map_err(|restore| format!("安装失败：{error}，恢复失败：{restore}"))?;
                        return Err(error.to_string());
                    }
                } else {
                    fs::rename(&stage, &dest).map_err(|e| e.to_string())?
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
    pack: Pack,
    stage: &Path,
    mut control: watch::Receiver<Command>,
    report: mpsc::UnboundedSender<u64>,
) -> Result<bool, String> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| "无法初始化下载")?;
    let mut total = 0;
    let mut last = Instant::now();
    for entry in &pack.manifest().data.files {
        let mut output =
            fs::File::create_new(stage.join(&entry.path)).map_err(|e| e.to_string())?;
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
            let mut req = client.get(&entry.download.url);
            if offset > 0 {
                req = req.header(reqwest::header::RANGE, format!("bytes={offset}-"))
            }
            let mut res = tokio::select! {
                biased;
                _=control.changed()=>continue,
                r=req.send()=>r.map_err(|_|"连接下载服务失败，请检查网络")?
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
                Pack::Speech(SpeechModel::SenseVoice),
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
}
