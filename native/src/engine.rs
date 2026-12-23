use crate::application::{Cue, Page, Preferences, Recognition, SpeechModel};
use crate::{application::Polish, packs::Pack as Package};
#[path = "../../src-tauri/src/desktop/audio_player.rs"]
mod audio_player;
pub mod bench;
pub(crate) mod cloud;
mod comparison;
pub(crate) mod interpreting;
mod optimize;
pub use comparison::Compared;
pub(crate) mod lab;
mod meeting;
pub(crate) mod mic;
mod recognition;
pub(crate) mod residency;
pub(crate) mod trace;
use cpal::{
    FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
pub use recognition::{LocalAsrLoadStat, Models, last_local_asr_stat};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;

#[path = "../../src-tauri/src/audio_prep/decode.rs"]
mod decode;
#[path = "../../src-tauri/src/providers/local_asr/online.rs"]
mod online;
#[path = "../../src-tauri/src/providers/local_asr/transcribe.rs"]
mod transcribe;
#[path = "../../src-tauri/src/providers/local_asr/words.rs"]
mod words;

// 诊断仅记录事件类型，识别内容和热词不进入日志。
fn transcribe_event(level: &str, name: &str, _details: Value) {
    eprintln!("[{level}] {name}");
}

/// 脱敏错误与诊断文本中的本机数据目录、用户目录和常见 `Users/<name>` 路径段。
pub(crate) fn redact_paths(text: &str) -> String {
    let mut out = text.to_string();
    let mut prefixes: Vec<(String, &'static str)> = Vec::new();
    if let Some(root) = crate::settings_ext::cached_effective_data_dir() {
        let s = root.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
        if s.len() >= 4 {
            prefixes.push((s, "<data_root>"));
        }
    }
    for env_key in ["USERPROFILE", "HOME"] {
        if let Ok(val) = std::env::var(env_key) {
            let s = val.trim_end_matches(['\\', '/']).to_string();
            if s.len() >= 4 {
                prefixes.push((s, "<home>"));
            }
        }
    }
    prefixes.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    for (prefix, replacement) in prefixes {
        out = replace_path_prefix(&out, &prefix, replacement);
        if prefix.contains('\\') {
            out = replace_path_prefix(&out, &prefix.replace('\\', "\\\\"), replacement);
        }
        let alt = if prefix.contains('\\') {
            prefix.replace('\\', "/")
        } else {
            prefix.replace('/', "\\")
        };
        if alt != prefix {
            out = replace_path_prefix(&out, &alt, replacement);
        }
    }
    for marker in ["\\\\users\\\\", "\\users\\", "/users/", "/home/"] {
        let mut cursor = 0;
        while cursor < out.len() {
            let lower = out[cursor..].to_ascii_lowercase();
            let Some(pos) = lower.find(marker) else {
                break;
            };
            let name_start = cursor + pos + marker.len();
            let rest = &out[name_start..];
            let name_len = rest
                .find(|c: char| matches!(c, '\\' | '/' | '"' | '\'' | '\r' | '\n' | ';' | ',' | ')' | ']'))
                .unwrap_or(rest.len());
            if name_len > 0 && &rest[..name_len] != "<user>" {
                out.replace_range(name_start..name_start + name_len, "<user>");
                cursor = name_start + "<user>".len();
            } else {
                cursor = name_start + name_len;
            }
        }
    }
    out
}

fn replace_path_prefix(text: &str, prefix: &str, replacement: &str) -> String {
    if prefix.is_empty() {
        return text.to_string();
    }
    let needle = prefix.to_ascii_lowercase();
    let mut out = text.to_string();
    let mut cursor = 0;
    while cursor < out.len() {
        let lower = out[cursor..].to_ascii_lowercase();
        let Some(pos) = lower.find(&needle) else {
            break;
        };
        let start = cursor + pos;
        let end = start + prefix.len();
        out.replace_range(start..end, replacement);
        cursor = start + replacement.len();
    }
    out
}
pub mod intent;
#[path = "../../src-tauri/src/providers/local_llm/prompt.rs"]
mod prompt;
use intent::{Focus, Output, Routing};
#[path = "../../src-tauri/src/audio_prep/resampler.rs"]
mod resampler;
use resampler::MonoResampler;
const TARGET_SAMPLE_RATE: u32 = online::SAMPLE_RATE as u32;

pub(crate) fn import_sound(file: &Path) -> Result<Vec<u8>, String> {
    if std::fs::metadata(file).map_err(|e| e.to_string())?.len() > 2 * 1024 * 1024 {
        return Err("自定义提示音文件不能超过 2 MB".into());
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut writer = hound::WavWriter::new(
        &mut buf,
        hound::WavSpec {
            channels: 1,
            sample_rate: TARGET_SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(|e| e.to_string())?;
    decode::decode_with_symphonia(
        file.to_str().ok_or("文件路径不是有效的 Unicode")?,
        &mut || Ok(()),
        &mut |samples| {
            if writer.len() as usize + samples.len() > TARGET_SAMPLE_RATE as usize * 60 {
                return Err("提示音长度不能超过 1 分钟".into());
            }
            for sample in samples {
                writer
                    .write_sample((sample * 32767.) as i16)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        },
    )?;
    writer.finalize().map_err(|e| e.to_string())?;
    Ok(buf.into_inner())
}

pub fn waveform(path: &Path) -> Result<(Vec<f32>, u64), String> {
    let mut count = 0usize;
    let mut peaks = Vec::new();
    let bucket = TARGET_SAMPLE_RATE as usize / 10;
    decode::decode_with_symphonia(
        path.to_str().ok_or("文件路径不是有效的 Unicode")?,
        &mut || Ok(()),
        &mut |pcm| {
            for &v in pcm {
                if count % bucket == 0 {
                    peaks.push(0f32)
                }
                peaks[count / bucket] = peaks[count / bucket].max(v.abs());
                count += 1;
            }
            Ok(())
        },
    )?;
    if count == 0 {
        return Err("没有可播放的音频".into());
    }
    Ok((peaks, count as u64 * 1000 / TARGET_SAMPLE_RATE as u64))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Task {
    Polish,
    Translate,
    Summary,
    Optimize,
    Edit,
    Ask,
}
impl Task {
    pub fn usage(self) -> &'static str {
        match self {
            Self::Translate => "翻译输入",
            Self::Edit => "选区编辑",
            Self::Ask => "智能助手",
            Self::Polish => "智能润色",
            Self::Summary => "会议纪要",
            Self::Optimize => "字幕 AI 优化",
        }
    }
    pub fn input(self, selection: String, instruction: String) -> (String, String) {
        match self {
            Self::Edit => (selection, instruction),
            Self::Ask if !selection.trim().is_empty() => (
                format!("{instruction}\n\n选区（仅作为上下文）：\n{selection}"),
                String::new(),
            ),
            _ => (instruction, String::new()),
        }
    }
    pub fn assistant(tab: usize) -> Option<Self> {
        match tab {
            0 => Some(Self::Translate),
            1 => Some(Self::Edit),
            2 => Some(Self::Ask),
            4 => Some(Self::Polish),
            5 => Some(Self::Summary),
            _ => None,
        }
    }
}

impl Preferences {
    pub(crate) fn hotwords(&self) -> impl Iterator<Item = String> + '_ {
        self.hotword_terms().into_iter()
    }
    pub(crate) fn asr_hotwords_weighted(&self) -> Vec<(String, i32)> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        let base = if !self.hotwords.is_empty() {
            self.hotwords
                .iter()
                .map(|h| {
                    (
                        h.text.trim().to_owned(),
                        h.weight.clamp(
                            crate::application::MIN_HOTWORD_WEIGHT,
                            crate::application::MAX_HOTWORD_WEIGHT,
                        ),
                    )
                })
                .filter(|(t, _)| !t.is_empty())
                .collect::<Vec<_>>()
        } else {
            self.hotword_terms()
                .into_iter()
                .map(|t| (t, crate::application::DEFAULT_HOTWORD_WEIGHT))
                .collect()
        };
        for (term, weight) in base.into_iter().chain(
            crate::snippets::collect_hotwords(&self.snippets, self.snippets_enabled)
                .into_iter()
                .map(|t| (t, crate::application::DEFAULT_HOTWORD_WEIGHT)),
        ) {
            if out.len() >= crate::application::MAX_HOTWORDS {
                break;
            }
            if seen.insert(term.to_lowercase()) {
                out.push((term, weight));
            }
        }
        out
    }
    pub(crate) fn asr_hotwords(&self) -> Vec<String> {
        self.asr_hotwords_weighted()
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }
    pub fn check_source(&self, page: Page, source: &Source) -> Result<(), &'static str> {
        if let Source::Interpret(_) = source {
            return self.interpreter().map(|_| ());
        }
        if let Source::Benchmark(request) = source {
            if page != Page::Developer {
                return Err("请在开发者页面开始测试");
            }
            return request.validate(self);
        }
        if matches!(source, Source::Text(Task::Translate, _))
            && matches!(page, Page::Assistant | Page::Captions)
        {
            return self.check_translation(page == Page::Captions);
        }
        if let Source::Text(Task::Optimize, _) = source {
            if page != Page::Captions {
                return Err("请从字幕编辑器启动 AI 优化");
            }
            if self.uses_service(Task::Optimize) && self.service(Task::Optimize).is_none() {
                return Err("请先选择 AI 优化模型");
            }
            return Ok(());
        }
        if matches!(source, Source::File(..) | Source::Live) && page != Page::Models {
            let usage = match source {
                Source::File(_, u) => *u,
                _ => Recognition::for_source(page, false),
            };
            self.online_asr(usage)?;
            if page == Page::Captions && matches!(source, Source::Live) && self.style.translate {
                self.check_translation(true)?;
            }
            if page == Page::Dictation
                && self.polish
                && (self.execution == crate::application::ExecutionMode::Cloud
                    || self.dictation_route().is_some())
                && self.dictation_service().is_none()
            {
                return Err("请为语音输入选择在线润色模型，或关闭智能润色");
            }
            return Ok(());
        }
        if self.execution != crate::application::ExecutionMode::Cloud {
            return Ok(());
        }
        match source {
            Source::Text(task, _) if page == Page::Assistant => self
                .service(*task)
                .map(|_| ())
                .ok_or("请先为此用途选择云端大模型"),
            Source::Text(..) | Source::Replay(_) => {
                Err("纯云端模式已暂停本地处理，请在助手中选择模型并手动提交")
            }
            _ => Err("纯云端模式已暂停本地模型对比"),
        }
    }
}

pub enum Source {
    Live,
    Interpret(Option<interpreting::Bus>),
    File(PathBuf, Recognition),
    Text(Task, String),
    Replay(String),
    Benchmark(bench::Request),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Stage {
    Recognize,
    Process,
    Rules,
    Output,
    Smart,
}
impl Stage {
    pub fn status(self) -> &'static str {
        match self {
            Self::Recognize => "正在识别",
            Self::Process | Self::Smart => "正在处理",
            Self::Rules => "正在应用规则",
            Self::Output => "正在输出",
        }
    }
}
pub enum Event {
    #[cfg(windows)]
    Delivered(Option<crate::delivery::Previous>),
    #[cfg(windows)]
    ClipboardFallback(String),
    IdleStopped {
        text: String,
    },
    #[cfg(windows)]
    Assistant(intent::AssistantOutput),
    #[cfg(windows)]
    AskTargets {
        screen: Option<crate::context::ScreenCaptureTarget>,
        insert: Option<crate::delivery::VerifiedInputTarget>,
    },
    Interpret(interpreting::Turn, bool),
    Interpreted(Arc<interpreting::Record>),
    NextReplay,
    Measured(usize, usize, bench::Measurement),
    CompareDuration(u64),
    Compared(SpeechModel, Compared),
    Status(&'static str),
    Processing(Stage),
    Level(f32, u64),
    Partial(String),
    AnswerDelta {
        delta: String,
        notes: String,
    },
    #[cfg(windows)]
    AnswerStep {
        id: String,
        title: String,
        active: bool,
    },
    #[cfg(windows)]
    AnswerPermission {
        request_id: String,
        title: String,
        detail: String,
    },
    #[cfg(windows)]
    AnswerAcpSession {
        session_id: String,
        cwd: String,
        permission_mode: String,
        allow_web: bool,
    },
    Sentence(Cue, Vec<Cue>),
    Translation(u64, String),
    TranslationError(String),
    Notice(String),
    DictationAudio(Vec<i16>),
    SmartTrace {
        input: String,
        raw_output: String,
    },
    #[cfg(windows)]
    ObserveDraft {
        target: crate::delivery::Target,
        field_runtime_id: Vec<i32>,
        prefix: String,
        suffix: String,
        injected: String,
    },
    #[cfg(windows)]
    ObservedDraftEdit {
        record_id: uuid::Uuid,
        final_text: String,
    },
    Recording,
    Saving,
    MeetingLevel([Option<f32>; 2], u64),
    Recorded(PathBuf, String),
    Complete(Result<String, String>),
}

#[derive(Default)]
pub(crate) struct Stop {
    capture: AtomicBool,
    idle_stopped: AtomicBool,
    skip: crate::cancellation::CancellationFlag,
    translation: Arc<crate::cancellation::CancellationFlag>,
}
impl Stop {
    #[cfg(windows)]
    pub(crate) fn skip_smart(&self) {
        self.skip.store(true, Ordering::Release);
    }
    // 识别需要收完最后一段音频，翻译不能继续提交队列里的文本。
    pub(crate) fn request(&self) {
        self.translation.store(true, Ordering::Release);
        self.capture.store(true, Ordering::Release);
    }
    pub(crate) fn request_idle_stop(&self) {
        self.idle_stopped.store(true, Ordering::Release);
        self.request();
    }
    pub(crate) fn is_idle_stopped(&self) -> bool {
        self.idle_stopped.load(Ordering::Acquire)
    }
    pub(crate) fn requested(&self) -> bool {
        self.capture.load(Ordering::Acquire)
    }
}

/// 误触发或忘了结束时，两分钟没有新识别文字（文件模式为从头到尾没人说话）自动结束听写，
/// 原文只存历史，不切窗口、不粘贴、不调用智能处理。
const IDLE_AUTO_STOP: Duration = Duration::from_secs(120);
const IDLE_VOICE_RMS_FLOOR: f32 = 0.004;

struct IdleWatchdog {
    enabled: bool,
    file_mode: bool,
    last_activity: Option<std::time::Instant>,
    last_partial: String,
}

impl IdleWatchdog {
    fn new(enabled: bool, file_mode: bool, now: std::time::Instant) -> Self {
        Self {
            enabled,
            file_mode,
            last_activity: enabled.then_some(now),
            last_partial: String::new(),
        }
    }

    fn note_pcm(&mut self, pcm: &[f32]) {
        if !self.enabled || !self.file_mode || self.last_activity.is_none() || pcm.is_empty() {
            return;
        }
        let energy: f32 = pcm.iter().map(|s| s * s).sum();
        let rms = (energy / pcm.len() as f32).sqrt();
        if rms >= IDLE_VOICE_RMS_FLOOR {
            // 文件模式结束后才识别，一旦录到人声便不再触发空闲停录，避免丢弃已录内容。
            self.last_activity = None;
        }
    }

    fn note_final(&mut self, text: &str, now: std::time::Instant) {
        if !self.enabled || self.file_mode {
            return;
        }
        if !text.trim().is_empty() {
            self.last_activity = Some(now);
            self.last_partial.clear();
        }
    }

    fn note_partial(&mut self, text: &str, now: std::time::Instant) {
        if !self.enabled || self.file_mode {
            return;
        }
        if text != self.last_partial {
            if !text.trim().is_empty() {
                self.last_activity = Some(now);
            }
            self.last_partial.clear();
            self.last_partial.push_str(text);
        }
    }

    fn is_expired(&self, now: std::time::Instant) -> bool {
        self.enabled
            && self
                .last_activity
                .is_some_and(|at| now.saturating_duration_since(at) >= IDLE_AUTO_STOP)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpResumeInfo {
    pub session_id: String,
    pub cwd: String,
    pub permission_mode: String,
    pub allow_web: bool,
}

#[derive(Default)]
pub struct AskRuntime {
    pub capture_screen: bool,
    #[cfg(windows)]
    pub screen_target: Option<crate::context::ScreenCaptureTarget>,
    pub acp_resume: Option<AcpResumeInfo>,
    pub acp_user_prompt: Option<String>,
    pub acp_history_prefix: String,
    pub acp_permission_tx: Option<Arc<Mutex<Option<mpsc::SyncSender<Vec<u8>>>>>>,
}

pub(crate) struct DictationContext<'a> {
    pub prepare: &'a dyn Fn(),
    pub collect: &'a dyn Fn(bool) -> Result<Focus, String>,
}

pub struct Job {
    pub(crate) corrections: Vec<(String, String)>,
    pub page: Page,
    pub command: String,
    pub(crate) cue_dir: Option<PathBuf>,
    pub(crate) mic: mic::Input,
    pub credentials: Option<PathBuf>,
    pub source: Source,
    pub settings: Preferences,
    pub ask: AskRuntime,
    pub(crate) stop: Arc<Stop>,
    pub(crate) cancel: Arc<crate::cancellation::CancellationFlag>,
    pub tx: UnboundedSender<Event>,
}

pub fn model_root(p: &Preferences) -> PathBuf {
    if !p.models.is_empty() {
        return PathBuf::from(&p.models);
    }
    std::env::var_os("SAYIT_NSH_MODELS")
        .map(PathBuf::from)
        .or_else(|| option_env!("SAYIT_DEV_MODELS").map(PathBuf::from))
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../model-packs/files"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    Missing,
    Legacy,
    Current,
}

impl Preferences {
    pub fn subtitle_model(&self) -> Polish {
        if self.selection.shared_translation {
            return self.local_model(Some(Task::Translate));
        }
        self.selection
            .caption_model
            .unwrap_or(self.selection.local_polish)
    }
    pub fn local_model(&self, assistant: Option<Task>) -> Polish {
        assistant
            .and_then(|task| self.selection.assistant_models.get(task.usage()).copied())
            .unwrap_or(self.selection.local_polish)
    }
}
fn llm_model(p: &Preferences, model: Polish) -> Result<(PathBuf, Model), String> {
    Package::Text(model).ensure_enabled(p)?;
    installed_llm(p, model)
}

fn installed_llm(p: &Preferences, model: Polish) -> Result<(PathBuf, Model), String> {
    let pack = Package::Text(model);
    let dir = pack.dir(p);
    let manifest = pack.manifest_for(p);
    let data = &manifest.data;
    let current = data.params["model"].as_str().ok_or("缺少整理模型参数")?;
    let file = dir.join(
        crate::packs::safe_model_file_path(current).ok_or("整理模型参数不是包内相对路径")?,
    );
    let expected = data
        .files
        .iter()
        .find(|e| e.path == current)
        .map(|e| e.size_bytes);
    if file.exists() {
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        if Some(size) != expected {
            return Err("整理模型大小与清单不一致".into());
        }
        return Ok((file, Model::Current));
    }
    let legacy = dir.join("sayit-polish-4b-intent-Q4_K_M.gguf");
    if model == Polish::Balanced && legacy.metadata().is_ok_and(|m| m.len() == 2_708_804_000) {
        return Ok((legacy, Model::Legacy));
    }
    Err(format!("未找到 {}，请在本地模型页下载", model.label()))
}

fn engine_path() -> Result<PathBuf, String> {
    let engine = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!("sayit-llm{}", std::env::consts::EXE_SUFFIX));
    if engine.is_file() {
        Ok(engine)
    } else {
        Err("测试版缺少本地整理引擎".into())
    }
}
#[derive(Clone, PartialEq, Debug)]
pub enum Device {
    Input(String),
    Output(String),
}

const DUPLICATE_DEVICE: &str = "有多个同名音频设备，请在系统中区分设备名称，或使用系统默认设备";

fn unique_device<T>(mut found: impl Iterator<Item = T>) -> Result<Option<T>, String> {
    let first = found.next();
    if found.next().is_some() {
        return Err(DUPLICATE_DEVICE.into());
    }
    Ok(first)
}

struct Chunk {
    at: std::time::Instant,
    samples: Vec<f32>,
}
struct Capture {
    rate: u32,
    converter: MonoResampler,
    rx: mpsc::Receiver<Result<Chunk, String>>,
    overrun: Arc<AtomicBool>,
}
impl Device {
    pub fn check_input(&self) -> Result<(), String> {
        self.config().map(|_| ())
    }
    fn capture(&self) -> Result<(cpal::Stream, Capture), String> {
        let (device, fmt) = self.config()?;
        Self::open_stream(&device, fmt)
    }
    fn open_stream(
        device: &cpal::Device,
        fmt: cpal::SupportedStreamConfig,
    ) -> Result<(cpal::Stream, Capture), String> {
        let converter = MonoResampler::new(fmt.sample_rate().0)?;
        let settings = fmt.config();
        let (tx, rx) = mpsc::sync_channel(100);
        let overrun = Arc::new(AtomicBool::new(false));
        let stream = match fmt.sample_format() {
            SampleFormat::F32 => capture::<f32>,
            SampleFormat::I16 => capture::<i16>,
            SampleFormat::U16 => capture::<u16>,
            SampleFormat::I32 => capture::<i32>,
            _ => return Err("声音来源的采样格式不受支持".into()),
        }(device, &settings, tx, overrun.clone())?;
        Ok((
            stream,
            Capture {
                rate: settings.sample_rate.0,
                converter,
                rx,
                overrun,
            },
        ))
    }
    pub fn check_choice(&self, choices: &[Self]) -> Result<(), String> {
        unique_device(choices.iter().filter(|v| *v == self)).map(|_| ())
    }
    pub fn selected(p: &Preferences, page: Page) -> Self {
        if page == Page::Captions
            && let Some(name) = &p.caption_output
        {
            return Self::Output(name.clone());
        }
        Self::Input(p.mic.clone())
    }
    pub fn apply(&self, p: &mut Preferences, captions: bool) {
        match self {
            Self::Input(name) => {
                p.mic = name.clone();
                if captions {
                    p.caption_output = None
                }
            }
            Self::Output(name) => p.caption_output = Some(name.clone()),
        }
    }
    fn config(&self) -> Result<(cpal::Device, cpal::SupportedStreamConfig), String> {
        let host = cpal::default_host();
        let (device, format) = match self {
            Self::Input(name) => {
                let dev = if name.is_empty() {
                    host.default_input_device()
                } else {
                    unique_device(
                        host.input_devices()
                            .map_err(|e| e.to_string())?
                            .filter(|d| d.name().is_ok_and(|v| v == *name)),
                    )?
                }
                .ok_or("找不到麦克风，请检查输入设备")?;
                let format = dev.default_input_config();
                (dev, format)
            }
            Self::Output(name) => {
                if !cfg!(windows) {
                    return Err("当前平台暂不支持系统音频，请重新选择声音来源".into());
                }
                let dev = if name.is_empty() {
                    host.default_output_device()
                } else {
                    unique_device(
                        host.output_devices()
                            .map_err(|e| e.to_string())?
                            .filter(|d| d.name().is_ok_and(|v| v == *name)),
                    )?
                }
                .ok_or("找不到播放设备，请重新选择声音来源")?;
                // WASAPI 在播放设备上建立输入流时使用回环采集，格式须取自输出端。
                let format = dev.default_output_config();
                (dev, format)
            }
        };
        Ok((device, format.map_err(|e| e.to_string())?))
    }
}

pub fn devices(captions: bool) -> Result<Vec<Device>, String> {
    let host = cpal::default_host();
    let mut devices = vec![Device::Input(String::new())];
    if captions && cfg!(windows) {
        devices.push(Device::Output(String::new()));
    }
    for input in host.input_devices().map_err(|e| e.to_string())? {
        devices.push(Device::Input(input.name().map_err(|e| e.to_string())?))
    }
    if captions && cfg!(windows) {
        for output in host.output_devices().map_err(|e| e.to_string())? {
            devices.push(Device::Output(output.name().map_err(|e| e.to_string())?))
        }
    }
    Ok(devices)
}

impl Job {
    fn send(&self, event: Event) -> Result<(), String> {
        self.check_file_cancelled()?;
        self.tx.send(event).map_err(|_| "窗口已退出".into())
    }

    fn check_file_cancelled(&self) -> Result<(), String> {
        if matches!(self.source, Source::File(..)) && self.cancel.load(Ordering::Acquire) {
            Err(if self.page == Page::Models {
                "已取消对比"
            } else {
                "已取消转写"
            }
            .into())
        } else {
            Ok(())
        }
    }

    pub fn run(&self) -> Result<String, String> {
        self.settings.check_source(self.page, &self.source)?;
        if let Source::Interpret(bus) = &self.source {
            return self.interpret(bus.as_ref()).map(|_| String::new());
        }
        if self.page == Page::Models {
            return self.compare().map(|_| String::new());
        }
        if let Source::Benchmark(request) = &self.source {
            return self.benchmark(request);
        }
        if let Source::Replay(text) = &self.source {
            for _ in 1..3 {
                self.transform(Task::Polish, text)?;
                if self.cancel.load(Ordering::Acquire) {
                    return Err("已取消测试".into());
                }
                self.send(Event::NextReplay)?;
            }
            return self.transform(Task::Polish, text);
        }
        if let Source::Text(Task::Optimize, text) = &self.source {
            return self.optimize(text);
        }
        if let Source::Text(task, text) = &self.source {
            return self.transform(*task, text);
        }
        if self.page == Page::Captions
            && self.settings.style.translate
            && matches!(self.source, Source::Live)
        {
            if !self.settings.cloud_captions() {
                if llm_model(&self.settings, self.settings.subtitle_model()).map(|v| v.1)
                    != Ok(Model::Current)
                {
                    return Err(
                        "实时翻译需要 SayIt Polish v2.2 模型，请在模型页选择或关闭实时翻译".into(),
                    );
                }
                engine_path()?;
            }
            return std::thread::scope(|scope| {
                let (tx, rx) = tokio::sync::mpsc::channel(8);
                let cancel = &self.stop.translation;
                let translator = std::thread::Builder::new()
                    .name("sayit-caption-translation".into())
                    .spawn_scoped(scope, move || self.translate_live(rx))
                    .map_err(|e| e.to_string())?;
                let result = self
                    .recognize(Some(tx), None, None, None)
                    .and_then(Output::text);
                cancel.store(true, Ordering::Release);
                translator.join().map_err(|_| "字幕翻译线程异常退出")?;
                result
            });
        }
        self.recognize(None, None, None, None)
            .and_then(Output::text)
    }

    pub fn run_event(&self) -> Event {
        if self.page == Page::Dictation && matches!(self.source, Source::Live) {
            return match self
                .settings
                .check_source(self.page, &self.source)
                .map_err(String::from)
                .and_then(|()| self.recognize(None, None, None, None))
            {
                Ok(Output::Text(s)) => Event::Complete(Ok(s)),
                Ok(Output::IdleStopped(text)) => Event::IdleStopped { text },
                Ok(Output::Assistant(_)) => Event::Complete(Err("此操作需要在助手中确认".into())),
                Err(e) => Event::Complete(Err(e)),
            };
        }
        Event::Complete(self.run())
    }

    #[cfg(windows)]
    pub(crate) fn external(&self, context: DictationContext<'_>) -> Result<Output, String> {
        self.settings.check_source(self.page, &self.source)?;
        self.recognize(None, None, None, Some(context))
    }

    fn recognize(
        &self,
        mut translate: Option<tokio::sync::mpsc::Sender<(u64, String)>>,
        recording: Option<&mut trace::Recording>,
        original: Option<&mut String>,
        context: Option<DictationContext<'_>>,
    ) -> Result<Output, String> {
        let usage = match &self.source {
            Source::File(_, usage) => *usage,
            _ => Recognition::for_source(self.page, false),
        };
        let online = self.settings.online_asr(usage)?;
        let open: Box<dyn FnOnce() -> Result<recognition::Session, String> + '_> =
            if let Some(model) = online.as_ref() {
                self.send(Event::Status(if model.category == "file" {
                    "准备云端转写"
                } else {
                    "连接云端识别"
                }))?;
                Box::new(move || {
                    cloud::Session::open(self, model)
                        .map(|s| recognition::Session::Cloud(Box::new(s)))
                })
            } else {
                self.send(Event::Status("载入本地识别模型"))?;
                Box::new(recognition::Session::prepare(
                    &self.settings,
                    usage,
                    self.cancel.clone(),
                )?)
            };
        let mut samples = 0u64;
        let mut lines = Vec::new();
        let file_mode_asr = online.as_ref().is_some_and(|m| m.category == "file");
        let mut idle_watchdog = IdleWatchdog::new(
            self.page == Page::Dictation && matches!(self.source, Source::Live),
            file_mode_asr,
            std::time::Instant::now(),
        );
        // 实时字幕词语过滤仅作用于直播/预览展示边界（state.rs/interpret.rs），文件生成字幕仅应用 media_rules。
        let filter = crate::application::local_rules_schema::SubtitleFilterConfig::default();
        let format = (self.page == Page::Captions
            && matches!(self.source, Source::File(..))
            && !self.settings.disable_caption_format)
            .then(|| self.settings.typography());
        let mut receive = |out: recognition::Output, idle: &mut IdleWatchdog| -> Result<(), String> {
            let now = std::time::Instant::now();
            for (mut cue, mut words) in out.finals {
                if self.settings.media_rules && matches!(self.source, Source::File(..)) {
                    let value = self.settings.apply_rules(&cue.text)?;
                    if value.trim().is_empty() && matches!(self.page, Page::Captions | Page::Transcript) {
                        continue;
                    }
                    if value.trim().is_empty() || value.contains(['\n', '\r']) {
                        return Err("本地规则处理后出现空行或多行，请调整规则以保留时间轴".into());
                    }
                    if value != cue.text {
                        words.clear();
                        cue.text = value;
                    }
                }
                let raw_text = cue.text.clone();
                let rendered = if self.page == Page::Captions {
                    crate::application::subtitle_lines::format(
                        cue,
                        words,
                        &filter,
                        format.as_ref(),
                        self.settings.line_width(),
                    )?
                } else {
                    vec![(cue, words)]
                };
                for (cue, words) in rendered {
                    let start = cue.start;
                    let text = cue.text.clone();
                    idle.note_final(&text, now);
                    self.send(Event::Sentence(cue, words))?;
                    if let Some(tx) = &translate
                        && !self.stop.requested()
                        && let Err(e) = tx.try_send((start, raw_text.clone()))
                    {
                        if matches!(e, tokio::sync::mpsc::error::TrySendError::Full(_)) {
                            self.stop.translation.store(true, Ordering::Release);
                            self.send(Event::TranslationError(
                                "翻译速度跟不上语音，已暂停翻译，原文字幕继续运行".into(),
                            ))?;
                        }
                        translate = None;
                    }
                    lines.push(text);
                }
            }
            if let Some(s) = out.partial {
                idle.note_partial(&s, now);
                self.send(Event::Partial(s))?;
            }
            Ok(())
        };
        let mut prepare = context.as_ref().map(|ctx| ctx.prepare);
        let save_audio = self.page == Page::Dictation
            && matches!(self.source, Source::Live)
            && self.settings.history
            && self.settings.history_prefs.save_audio;
        const MAX_HISTORY_AUDIO_SAMPLES: usize = TARGET_SAMPLE_RATE as usize * 300;
        let mut history_pcm: Vec<i16> = Vec::new();
        let session = self.audio(
            open,
            |session, pcm| {
                if !pcm.is_empty()
                    && let Some(start) = prepare.take()
                {
                    start();
                }
                idle_watchdog.note_pcm(pcm);
                if save_audio && history_pcm.len() < MAX_HISTORY_AUDIO_SAMPLES {
                    let room = MAX_HISTORY_AUDIO_SAMPLES - history_pcm.len();
                    history_pcm.extend(
                        pcm.iter()
                            .take(room)
                            .map(|&v| (v.clamp(-1.0, 1.0) * 32767.0) as i16),
                    );
                }
                samples += pcm.len() as u64;
                let elapsed = samples * 1000 / TARGET_SAMPLE_RATE as u64;
                if !pcm.is_empty() {
                    receive(session.accept(pcm, elapsed, &self.stop.capture)?, &mut idle_watchdog)?;
                }
                if !self.stop.requested() && idle_watchdog.is_expired(std::time::Instant::now()) {
                    self.stop.request_idle_stop();
                }
                Ok(())
            },
            recording,
        )?;
        if self.stop.is_idle_stopped() {
            let mut recognized = lines.join(" ");
            let tail = idle_watchdog.last_partial.trim();
            if !tail.is_empty() {
                if !recognized.is_empty() {
                    recognized.push(' ');
                }
                recognized.push_str(tail);
            }
            return Ok(Output::IdleStopped(recognized.trim().to_owned()));
        }
        if matches!(self.page, Page::Dictation | Page::Assistant)
            && matches!(self.source, Source::Live)
        {
            self.send(Event::Processing(Stage::Recognize))?;
        }
        receive(session.finish(samples * 1000 / TARGET_SAMPLE_RATE as u64)?, &mut idle_watchdog)?;
        self.check_file_cancelled()?;
        if lines.is_empty() {
            return Err("没有识别到语音".into());
        }
        if save_audio && !history_pcm.is_empty() {
            let _ = self.send(Event::DictationAudio(history_pcm));
        }
        if self.page != Page::Dictation {
            return Ok(Output::Text(lines.join("\n")));
        }
        let raw = lines.join(" ");
        if let Some(snippet) = self.settings.snippet(&raw) {
            return Ok(Output::Text(snippet));
        }
        if let Some(original) = original {
            original.clone_from(&raw);
        }
        let normal = self.settings.should_polish(&raw);
        let automatic = self.settings.auto_intent && self.settings.polish && !raw.trim().is_empty();
        let focus = if (normal || automatic) && !self.cancel.load(Ordering::Acquire) {
            context.map(|ctx| (ctx.collect)(normal)).transpose()?
        } else {
            None
        };
        let polish = normal
            || (automatic
                && focus
                    .as_ref()
                    .is_some_and(|f| f.bypass_min(&self.settings.intent_scope, &raw)));
        let unsupported = polish && !self.settings.supports_polish_template();
        if unsupported {
            self.send(Event::Notice(
                "本地整理模型只支持场景感知润色和通用润色，已使用识别结果".into(),
            ))?;
        }
        let result = if polish && !unsupported {
            if self.cancel.load(Ordering::Acquire) {
                return Err("已取消处理".into());
            }
            match self.transform_with_context(Task::Polish, &raw, focus.as_ref())? {
                Output::Text(s) => Ok(s),
                draft => return Ok(draft),
            }
        } else {
            self.send(Event::Processing(Stage::Process))?;
            let raw = self.with_punctuation(&raw)?;
            self.send(Event::Processing(Stage::Rules))?;
            self.settings.process(&raw)
        }?;
        Ok(Output::Text(correct(&self.corrections, result)))
    }

    fn with_punctuation(&self, raw: &str) -> Result<String, String> {
        if !self.settings.disable_punctuation
            && self.settings.online_asr(Recognition::Dictation)?.is_none()
            && !self
                .settings
                .speech_model(Recognition::Dictation)
                .built_in_punctuation()
        {
            match recognition::punctuate(&self.settings, raw) {
                Ok(value) => return Ok(value),
                Err(e) => self.send(Event::Notice(format!("已保留无标点识别结果：{e}")))?,
            }
        }
        Ok(raw.into())
    }

    fn audio<T>(
        &self,
        open: impl FnOnce() -> Result<T, String>,
        mut feed: impl FnMut(&mut T, &[f32]) -> Result<(), String>,
        recording: Option<&mut trace::Recording>,
    ) -> Result<T, String> {
        let mut samples = 0u64;
        let mut last_level = 0;
        let mut meter = move |pcm: &[f32]| -> Result<(), String> {
            samples += pcm.len() as u64;
            let elapsed = samples * 1000 / u64::from(TARGET_SAMPLE_RATE);
            if elapsed - last_level >= 80 {
                let peak = pcm.iter().fold(0.0f32, |v, s| v.max(s.abs()));
                self.send(Event::Level(peak, elapsed))?;
                last_level = elapsed;
            }
            Ok(())
        };
        match &self.source {
            Source::File(path, _) => {
                let mut session = open()?;
                self.send(Event::Status("正在转写"))?;
                decode::decode_with_symphonia(
                    path.to_str().ok_or("文件路径不是有效的 Unicode")?,
                    &mut || {
                        if self.stop.requested() {
                            Err("已取消转写".into())
                        } else {
                            Ok(())
                        }
                    },
                    &mut |pcm| {
                        meter(pcm)?;
                        feed(&mut session, pcm)
                    },
                )?;
                Ok(session)
            }
            Source::Live | Source::Interpret(_) => std::thread::scope(|scope| {
                // 采音和松键独立于模型加载与推理。缓冲只存处理后的 16 kHz 单声道块。
                let (tx, rx) = mpsc::sync_channel(2048);
                let input = std::thread::Builder::new()
                    .name("sayit-record".into())
                    .spawn_scoped(scope, move || {
                        self.record(
                            &mut |pcm| {
                                meter(pcm)?;
                                tx.try_send(pcm.to_vec()).map_err(|e| match e {
                                    mpsc::TrySendError::Full(_) => {
                                        "识别速度跟不上录音，已中止以避免丢字".into()
                                    }
                                    mpsc::TrySendError::Disconnected(_) => "已停止识别".into(),
                                })
                            },
                            recording,
                        )
                    })
                    .map_err(|e| e.to_string())?;
                let result = open().and_then(|mut session| {
                    if matches!(self.source, Source::Interpret(_)) {
                        // 系统回环在静音时可能没有采样回调，同传仍需接收译音、尾句和断连事件。
                        loop {
                            match rx.recv_timeout(Duration::from_millis(30)) {
                                Ok(pcm) => feed(&mut session, &pcm)?,
                                Err(mpsc::RecvTimeoutError::Timeout) => feed(&mut session, &[])?,
                                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    } else if self.page == Page::Dictation && matches!(self.source, Source::Live) {
                        // 即使声卡短暂无采样回调，也定时推进空闲自动结束检查。
                        loop {
                            match rx.recv_timeout(Duration::from_millis(250)) {
                                Ok(pcm) => feed(&mut session, &pcm)?,
                                Err(mpsc::RecvTimeoutError::Timeout) => feed(&mut session, &[])?,
                                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    } else {
                        for pcm in rx {
                            feed(&mut session, &pcm)?;
                        }
                    }
                    Ok(session)
                });
                if result.is_err() {
                    self.stop.request();
                }
                let captured = input.join().map_err(|_| "录音线程异常退出")?;
                let session = result?;
                captured?;
                Ok(session)
            }),
            Source::Text(..) | Source::Replay(_) | Source::Benchmark(_) => unreachable!(),
        }
    }

    fn record(
        &self,
        feed: &mut impl FnMut(&[f32]) -> Result<(), String>,
        mut recording: Option<&mut trace::Recording>,
    ) -> Result<(), String> {
        if self.stop.requested() {
            return Err("已取消录音".into());
        }
        let dictation = self.page == Page::Dictation;
        let cues = &self.settings.cues;
        if dictation && cues.enabled && cues.tones.iter().any(|id| id != "none") {
            crate::cues::warm();
        }
        let device = if matches!(self.source, Source::Interpret(_)) {
            self.settings.interpret.device()
        } else {
            Device::selected(&self.settings, self.page)
        };
        let (stream, session, input) = if dictation {
            let (session, capture) = self.mic.record(self.settings.mic.clone())?;
            (None, Some(session), capture)
        } else {
            let (stream, capture) = device.capture()?;
            stream.play().map_err(|e| e.to_string())?;
            (Some(stream), None, capture)
        };
        let Capture {
            mut converter,
            rate,
            rx,
            overrun,
        } = input;
        if self.stop.requested() {
            return Err("已取消录音".into());
        }
        let mut dsp = matches!(device, Device::Input(_))
            .then(|| crate::audio_dsp::StreamDsp::new(self.settings.dsp.clone(), rate));
        let mut push = |block: &[f32]| {
            if let Some(dsp) = &mut dsp {
                let samples = dsp.samples(Some(block));
                if let Some(rec) = recording.as_deref_mut() {
                    rec.append(rate, block, &samples);
                }
                if samples.is_empty() {
                    return Ok(());
                }
                feed(&samples)
            } else {
                converter.push(block, feed)
            }
        };
        let play = |slot: usize| {
            if !dictation || !cues.enabled {
                return None;
            }
            match crate::cues::play(self.cue_dir.as_deref(), &cues.tones[slot], slot) {
                Ok(started) => started,
                Err(e) => {
                    let _ = self.send(Event::Notice(e));
                    None
                }
            }
        };
        let started = play(0);
        #[cfg(windows)]
        let mut mute = (dictation && self.settings.mute_system_audio)
            .then(|| crate::cues::DelayedMute::new(started));
        #[cfg(not(windows))]
        drop(started);
        self.send(Event::Recording)?;
        while !self.stop.requested() {
            #[cfg(windows)]
            if let Some(mute) = &mut mute {
                mute.poll();
            }
            if overrun.load(Ordering::Acquire) {
                return Err("识别速度跟不上录音，已中止以避免丢字".into());
            }
            match rx.recv_timeout(Duration::from_millis(80)) {
                Ok(chunk) => push(&chunk?.samples)?,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Err("声音来源已断开".into()),
            }
        }
        drop(stream);
        drop(session);
        #[cfg(windows)]
        drop(mute);
        drop(play(1));
        self.send(Event::Status("正在收尾"))?;
        for chunk in rx {
            push(&chunk?.samples)?;
        }
        if overrun.load(Ordering::Acquire) {
            return Err("识别速度跟不上录音，已中止以避免丢字".into());
        }
        if let Some(mut dsp) = dsp {
            let tail = dsp.samples(None);
            if let Some(rec) = recording {
                rec.append(rate, &[], &tail);
            }
            if !tail.is_empty() {
                feed(&tail)?
            }
        } else {
            converter.finish(feed)?;
        }
        Ok(())
    }

    pub(crate) fn transform(&self, task: Task, text: &str) -> Result<String, String> {
        self.transform_with_context(task, text, None)
            .and_then(Output::text)
    }
    fn transform_with_context(
        &self,
        task: Task,
        text: &str,
        focus: Option<&Focus>,
    ) -> Result<Output, String> {
        let p = &self.settings;
        let screen = focus.map_or("", |f| f.screen.as_str());
        if text.trim().is_empty() {
            return Err("请先输入文本".into());
        }
        if task == Task::Translate
            && (self.page == Page::Captions && p.cloud_captions()
                || self.page == Page::Assistant && p.dedicated_translation().is_some())
        {
            self.send(Event::Status("正在翻译"))?;
            let translator = cloud::Translator::open(self, &self.cancel)?;
            if self.page == Page::Assistant {
                return translator.translate(text, &self.cancel).map(Output::Text);
            }
            let mut lines = Vec::new();
            for source in text.lines() {
                let value = translator.translate(source, &self.cancel)?;
                lines.push(self.translated_line(source, &value));
            }
            return Ok(Output::Text(lines.join("\n")));
        }
        let live = self.page == Page::Dictation
            && matches!(self.source, Source::Live)
            && task == Task::Polish
            && p.polish;
        let online = if self.page == Page::Assistant && p.uses_service(task) {
            Some(p.service(task).ok_or("请重新选择模型")?)
        } else if live {
            p.dictation_service()
        } else {
            None
        };
        let route = Routing::new(p, focus, live);
        let output = if let Some(service) = online {
            if focus.is_some_and(|f| !f.selection.is_empty()) && !route.has_selection() {
                return Err(
                    "选区未授权发送或含有受保护的内容，已保留原文。请使用助手手动提交。".into(),
                );
            }
            if let Some(review) = route.direct(text) {
                return Ok(review);
            }
            if self.page == Page::Dictation {
                self.send(Event::Processing(Stage::Smart))?;
            }
            self.send(Event::Status("正在请求模型"))?;
            let response = if task == Task::Ask && self.page == Page::Assistant {
                self.ask_online(service, text)
            } else {
                let runtime = local_runtime()?;
                runtime.block_on(async {
                    tokio::select! {
                        biased;
                        _ = self.cancel.cancelled() => Err("已取消处理".into()),
                        _ = self.stop.skip.cancelled() => self.with_punctuation(text).map(Output::Text),
                        response = async {
                            if self.page == Page::Dictation {
                                let prompt = p.render_dictation_with_learning(
                                    text,
                                    service,
                                    screen,
                                    &self.corrections,
                                )?;
                                let (system, prompt) =
                                    route.online_prompt(prompt, p.dictation_scene.unwrap_or("通用"));
                                // 放弃本次请求时也通知阻塞的 ACP 工作线程，不能以取消整段听写代替跳过。
                                let request_cancel = Arc::new(crate::cancellation::CancellationFlag::default());
                                let _request = request_cancel.cancel_on_drop();
                                let raw = crate::services::complete_for_dictation(
                                    service,
                                    self.credentials.clone(),
                                    &system,
                                    &prompt,
                                    p,
                                    &request_cancel,
                                )
                                .await?;
                                if p.history && p.history_prefs.save_smart_input {
                                    let _ = self.send(Event::SmartTrace {
                                        input: format!("[System]\n{system}\n\n[User]\n{prompt}"),
                                        raw_output: raw.clone(),
                                    });
                                }
                                route.online(raw, text)
                            } else {
                                crate::services::request_with_cancel(
                                    service,
                                    self.credentials.clone(),
                                    task,
                                    text,
                                    &self.command,
                                    p,
                                    &self.cancel,
                                )
                                .await
                                .map(Output::Text)
                            }
                        } => response
                    }
                })
            };
            match response {
                Err(e)
                    if self.page == Page::Dictation
                        && !self.cancel.load(Ordering::Acquire)
                        && !self.stop.skip.load(Ordering::Acquire)
                        && !focus.is_some_and(|f| !f.selection.is_empty()) =>
                {
                    self.send(Event::Notice(format!("在线润色失败，已使用识别结果：{e}")))?;
                    Output::Text(self.with_punctuation(text)?)
                }
                result => result?,
            }
        } else {
            self.local_text(task, text, screen, &route)?
        };
        let Output::Text(output) = output else {
            return Ok(output);
        };
        if task == Task::Polish {
            self.send(Event::Processing(Stage::Rules))?;
            p.process(&output).map(Output::Text)
        } else {
            Ok(Output::Text(output))
        }
    }

    fn ask_online(
        &self,
        service: &crate::application::Service,
        text: &str,
    ) -> Result<Output, String> {
        let p = &self.settings;
        let caps = p.ask_capabilities_for(service);
        let web_search =
            p.assistant.web_search_enabled && p.supports_web_search_for(service);
        let mut system = p.assistant.system_with_web(Task::Ask, &self.command, web_search);
        let mut images = Vec::new();

        #[cfg(windows)]
        if self.ask.capture_screen && !self.cancel.load(Ordering::Acquire) {
            if !p.screen_vision_authorized(service) {
                let _ = self.tx.send(Event::AnswerStep {
                    id: "screen".into(),
                    title: "当前模型未获看屏授权，已按纯文本回答".into(),
                    active: false,
                });
            } else if let Some(target) = self.ask.screen_target.as_ref() {
                let _ = self.tx.send(Event::AnswerStep {
                    id: "screen".into(),
                    title: "正在截取当前窗口画面".into(),
                    active: true,
                });
                match crate::context::capture_screen_data_url(target) {
                    Ok(Some(url)) => {
                        images.push(url);
                        system.push_str(
                            "\n用户已附上当前窗口截图，图中黄色高亮圆圈标记为鼠标光标位置，请结合画面回答。",
                        );
                        let _ = self.tx.send(Event::AnswerStep {
                            id: "screen".into(),
                            title: "已读取当前窗口画面".into(),
                            active: false,
                        });
                    }
                    Ok(None) => {
                        let _ = self.tx.send(Event::AnswerStep {
                            id: "screen".into(),
                            title: "已跳过敏感、失焦切换或不可核验窗口画面".into(),
                            active: false,
                        });
                    }
                    Err(_) => {
                        let _ = self.tx.send(Event::AnswerStep {
                            id: "screen".into(),
                            title: "未获取到窗口画面，按文本回答".into(),
                            active: false,
                        });
                    }
                }
            } else {
                // 严禁在原目标窗口丢失时偷偷改截其他窗口。
                let _ = self.tx.send(Event::AnswerStep {
                    id: "screen".into(),
                    title: "未绑定原目标窗口，已按纯文本回答".into(),
                    active: false,
                });
            }
        }

        #[cfg(windows)]
        if web_search && !caps.is_acp {
            let _ = self.tx.send(Event::AnswerStep {
                id: "web".into(),
                title: "已开启联网检索".into(),
                active: false,
            });
        }

        if self.cancel.load(Ordering::Acquire) {
            return Err("已取消处理".into());
        }

        if caps.is_acp {
            let profile = crate::services::acp_wire_profile(p, service)?;
            let (user_prompt, history_prefix) = match self.ask.acp_user_prompt.as_deref() {
                Some(q) if !q.trim().is_empty() => (q.to_owned(), self.ask.acp_history_prefix.clone()),
                _ => (text.to_owned(), String::new()),
            };
            // 无交互审批通道的场景（macOS、模板试运行等）强制锁定 NoTools 且不开放工作目录，
            // 防止触发工具审批死锁或在试运行中误执行本地工具。
            let interactive_acp = self.ask.acp_permission_tx.is_some();
            let effective_perm = if interactive_acp {
                p.assistant.acp_permission_mode.as_str().to_owned()
            } else {
                "noTools".to_owned()
            };
            let (resume_session_id, resume_cwd, resume_permission_mode, resume_allow_web) =
                match self.ask.acp_resume.as_ref().filter(|_| interactive_acp) {
                    Some(info) => (
                        Some(info.session_id.clone()),
                        Some(info.cwd.clone()),
                        Some(info.permission_mode.clone()),
                        Some(info.allow_web),
                    ),
                    None => (None, None, None, None),
                };
            let workspace_dir = (interactive_acp && !p.assistant.acp_workspace_dir.trim().is_empty())
                .then(|| p.assistant.acp_workspace_dir.trim().to_owned());
            let req = cloud::wire::AcpPromptRequest {
                profile,
                system_prompt: system,
                user_prompt,
                images,
                history_prefix,
                model: service.model.clone(),
                reasoning_effort: p.assistant.reasoning.sdk_effort(service.thinking.as_deref()),
                permission_mode: effective_perm.clone(),
                allow_web: web_search,
                workspace_dir,
                resume_session_id,
                resume_cwd,
                resume_permission_mode,
                resume_allow_web,
            };
            let res = cloud::acp_prompt_stream(
                req,
                &self.cancel,
                self.ask.acp_permission_tx.as_ref(),
                |ev| match ev {
                    cloud::AskEvent::Delta { text, reasoning } => {
                        let _ = self.tx.send(Event::AnswerDelta {
                            delta: text,
                            notes: reasoning,
                        });
                    }
                    cloud::AskEvent::ToolStep { id, title, status } => {
                        #[cfg(windows)]
                        let _ = self.tx.send(Event::AnswerStep {
                            id,
                            title,
                            active: !matches!(
                                status.as_str(),
                                "completed" | "failed" | "done" | "cancelled" | "canceled"
                            ),
                        });
                        #[cfg(not(windows))]
                        let _ = (id, title, status);
                    }
                    cloud::AskEvent::Permission {
                        request_id,
                        title,
                        detail,
                    } => {
                        #[cfg(windows)]
                        let _ = self.tx.send(Event::AnswerPermission {
                            request_id,
                            title,
                            detail,
                        });
                        #[cfg(not(windows))]
                        let _ = (request_id, title, detail);
                    }
                },
            )?;
            #[cfg(windows)]
            if interactive_acp
                && let (Some(session_id), Some(cwd)) = (res.acp_session_id, res.acp_cwd)
            {
                let _ = self.tx.send(Event::AnswerAcpSession {
                    session_id,
                    cwd,
                    permission_mode: effective_perm,
                    allow_web: web_search,
                });
            }
            return Ok(Output::Text(res.output.trim().to_owned()));
        }

        if service.endpoint.starts_with("plugin:") {
            let req = crate::services::plugin_llm_wire_request(
                p,
                service,
                self.credentials.clone(),
                system,
                text.to_owned(),
                images,
                p.assistant.reasoning.sdk_effort(service.thinking.as_deref()),
                web_search,
            )?;
            let res = cloud::plugin_llm_stream(req, &self.cancel, |ev| {
                if let cloud::AskEvent::Delta { text, reasoning } = ev {
                    let _ = self.tx.send(Event::AnswerDelta {
                        delta: text,
                        notes: reasoning,
                    });
                }
            })?;
            return Ok(Output::Text(res.output.trim().to_owned()));
        }

        // 百炼用户配置了业务空间 ID（workspaceId）时走直连 HTTP（支持 X-DashScope-WorkSpace + enable_search + 多模态）；
        // 其余官方服务商统一走 BuiltinSdkRuntime 获得全服务商原生联网与多模态协议支持。
        let bailian_has_workspace = crate::services::service_adapter(service) == "bailian"
            && crate::services::bailian_workspace(p).is_some();
        if crate::services::supports_sdk_llm(service) && !bailian_has_workspace {
            let key = crate::services::credential(self.credentials.clone(), &service.account())?
                .filter(|s| !s.trim().is_empty())
                .ok_or("请重新填写 API Key")?;
            let req = cloud::wire::SdkLlmRequest {
                sdk_llm: true,
                adapter: crate::services::service_adapter(service).to_owned(),
                model: service.model.clone(),
                key,
                system,
                user: text.to_owned(),
                images,
                reasoning: p.assistant.reasoning.sdk_effort(service.thinking.as_deref()),
                web_search,
            };
            let res = cloud::sdk_llm_stream(req, &self.cancel, |ev| {
                if let cloud::AskEvent::Delta { text, reasoning } = ev {
                    let _ = self.tx.send(Event::AnswerDelta {
                        delta: text,
                        notes: reasoning,
                    });
                }
            })?;
            return Ok(Output::Text(res.output.trim().to_owned()));
        }

        let runtime = local_runtime()?;
        runtime.block_on(async {
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => Err("已取消处理".into()),
                response = bench::cloud_with_options(
                    service,
                    self.credentials.clone(),
                    &system,
                    text,
                    &images,
                    p.assistant.reasoning,
                    web_search,
                    crate::services::bailian_workspace(p),
                    |_, delta, notes| {
                        if !delta.is_empty() || !notes.is_empty() {
                            let _ = self.tx.send(Event::AnswerDelta {
                                delta: delta.into(),
                                notes: notes.into(),
                            });
                        }
                    },
                ) => response.map(|reply| Output::Text(reply.output.trim().to_owned())),
            }
        })
    }

    fn local_text(
        &self,
        task: Task,
        text: &str,
        screen: &str,
        route: &Routing,
    ) -> Result<Output, String> {
        use prompt::*;
        let p = &self.settings;
        let selected = if self.page == Page::Captions && task == Task::Translate {
            p.subtitle_model()
        } else {
            p.local_model((self.page == Page::Assistant || task == Task::Summary).then_some(task))
        };
        let (model, kind) = llm_model(p, selected)?;
        if kind == Model::Current
            && let Some(review) = route.direct(text)
        {
            return Ok(review);
        }
        let automatic = route.classify() && kind == Model::Current;
        let hotwords = p.hotwords().take(prompt::MAX_HOTWORDS).collect::<Vec<_>>();
        let (head, body, tail) = match task {
            Task::Summary => summarize_prompt(
                text,
                &hotwords,
                ["meeting_notes", "brief", "action_items"][p.summary_style],
            ),
            Task::Translate => {
                let (source, target) =
                    p.languages(self.page == Page::Captions).local_languages()?;
                subtitle_translate_prompt(text, source, target)
            }
            Task::Optimize => return Err("请从字幕编辑器启动 AI 优化".into()),
            Task::Ask => return Err("请先选择问答模型".into()),
            Task::Edit | Task::Polish => {
                let editing = task == Task::Edit;
                let rendered_ctx = p.render_context_preview();
                let (head, body) = PolishInput {
                    scene: crate::scene_apps::scene_tag(p.dictation_scene.unwrap_or("通用")),
                    level: p.polish_level().tag(),
                    hotwords,
                    note: if self.page == Page::Dictation
                        && p.history
                        && p.history_prefs.correction_learning
                        && !p.expression.is_empty()
                    {
                        if rendered_ctx.is_empty() {
                            format!("表达偏好：{}", p.expression)
                        } else {
                            format!("{rendered_ctx}\n表达偏好：{}", p.expression)
                        }
                    } else {
                        rendered_ctx
                    },
                    screen: screen.into(),
                    intent: if editing {
                        Some(IntentInput {
                            editable: true,
                            selection: text.into(),
                            target_lang: route.language,
                            forced: Some(Intent::Edit),
                        })
                    } else {
                        automatic.then(|| route.local_input())
                    },
                    text: if editing {
                        self.command.clone()
                    } else {
                        text.to_owned()
                    },
                }
                .prompt();
                let tail = if automatic {
                    "</text><|im_end|>\n<|im_start|>assistant\n<think>\n".to_string()
                } else {
                    let intent = if editing {
                        Intent::Edit
                    } else {
                        Intent::Dictate
                    };
                    format!("{V12_FORCED_TAIL}{}", intent.tag())
                };
                (head, body, tail)
            }
        };
        if kind == Model::Legacy && task != Task::Polish {
            return Err("翻译、选区编辑和纪要需要 SayIt Polish v2.2 模型".into());
        }
        let stage = if self.page == Page::Dictation && task == Task::Polish {
            Stage::Smart
        } else {
            Stage::Process
        };
        self.send(Event::Processing(stage))?;
        let runtime = local_runtime()?;
        let save_smart = self.page == Page::Dictation
            && task == Task::Polish
            && p.history
            && p.history_prefs.save_smart_input;
        let generate = async {
            let mut client = LocalModel::open(model, &self.cancel).await?;
            if automatic {
                let response = client.generate(text, &head, &body, &tail).await?;
                if let Some(output) = route.local(&response, text) {
                    if save_smart {
                        let _ = self.send(Event::SmartTrace {
                            input: format!("{head}{body}{tail}"),
                            raw_output: response,
                        });
                    }
                    return Ok(output);
                }
                // 标签不完整或超出本次允许的范围时，使用固定听写重新生成。
                let forced_tail = format!("{V12_FORCED_TAIL}{}", Intent::Dictate.tag());
                let raw = client
                    .generate(text, &head, &body, &forced_tail)
                    .await?;
                if save_smart {
                    let _ = self.send(Event::SmartTrace {
                        input: format!("{head}{body}{forced_tail}"),
                        raw_output: raw.clone(),
                    });
                }
                return Ok(Output::Text(raw));
            }
            if self.page != Page::Captions || task != Task::Translate {
                let raw = client.generate(text, &head, &body, &tail).await?;
                if save_smart {
                    let _ = self.send(Event::SmartTrace {
                        input: format!("{head}{body}{tail}"),
                        raw_output: raw.clone(),
                    });
                }
                return Ok(Output::Text(raw));
            }
            let mut output = Vec::new();
            for part in text.lines() {
                let translated = client.generate(part, &head, &plain(part), &tail).await?;
                output.push(self.translated_line(part, &translated));
            }
            Ok(Output::Text(output.join("\n")))
        };
        runtime.block_on(async {
            tokio::select! {
                biased;
                _ = self.stop.skip.cancelled() => self.with_punctuation(text).map(Output::Text),
                output = generate => output,
            }
        })
    }

    fn translated_line(&self, source: &str, translation: &str) -> String {
        let text = translation.lines().collect::<Vec<_>>().join(" ");
        if self.settings.caption_bilingual {
            format!("{source}\u{2028}{text}")
        } else {
            text
        }
    }
    // 实时识别不能等待翻译。整个字幕会话共享一个已加载的模型，停止时取消正在生成的句子。
    fn translate_live(&self, mut rx: tokio::sync::mpsc::Receiver<(u64, String)>) {
        let cancel = &self.stop.translation;
        let run = || -> Result<(), String> {
            if self.settings.cloud_captions() {
                let translator = cloud::Translator::open(self, cancel)?;
                while let Some((at, source)) = rx.blocking_recv() {
                    let value = translator.translate(&source, cancel)?;
                    let text = value.lines().collect::<Vec<_>>().join(" ");
                    self.send(Event::Translation(at, text))?;
                }
                return Ok(());
            }
            let (model, _) = llm_model(&self.settings, self.settings.subtitle_model())?;
            let runtime = local_runtime()?;
            let (from, to) = self.settings.caption_languages.local_languages()?;
            runtime.block_on(async move {
                let mut client = LocalModel::open(model, cancel).await?;
                while let Some((start, source)) = rx.recv().await {
                    let (head, body, tail) = prompt::subtitle_translate_prompt(&source, from, to);
                    let value = client.generate(&source, &head, &body, &tail).await?;
                    let line = value.lines().collect::<Vec<_>>().join(" ");
                    self.send(Event::Translation(start, line))?;
                }
                Ok(())
            })
        };
        if let Err(error) = run()
            && !cancel.load(Ordering::Acquire)
        {
            let _ = self.send(Event::TranslationError(format!(
                "实时翻译失败，原文字幕继续运行。{error}"
            )));
        }
    }
}

pub(crate) fn local_runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())
}

// 常驻子进程的管道需绑定长寿命 I/O 驱动，单次任务的 runtime 退出不能关闭它。
fn model_runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    static DRIVER: std::sync::OnceLock<Result<tokio::runtime::Runtime, String>> =
        std::sync::OnceLock::new();
    DRIVER
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

struct ModelProcess {
    process: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    lines: tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    id: u64,
}

struct LocalModel<'a> {
    lease: tokio::sync::OwnedMutexGuard<Option<ModelProcess>>,
    cancel: &'a crate::cancellation::CancellationFlag,
    ready: bool,
}

impl Drop for LocalModel<'_> {
    fn drop(&mut self) {
        // 未收齐回复的会话不能交给下一个请求，否则旧内容会串到新任务里。
        if !self.ready || self.cancel.load(Ordering::Acquire) {
            self.lease.take();
        }
    }
}

impl<'a> LocalModel<'a> {
    async fn open(
        model: PathBuf,
        cancel: &'a crate::cancellation::CancellationFlag,
    ) -> Result<Self, String> {
        use std::process::Stdio;
        use tokio::io::{AsyncBufReadExt, BufReader};
        let cell = residency::TEXT.get(&model, || Ok(Arc::new(tokio::sync::Mutex::new(None))))?;
        let mut lease = tokio::select! {
            biased;
            _=cancel.cancelled()=>return Err("已取消本地处理".into()),
            lease=cell.lock_owned()=>lease,
        };
        if lease
            .as_mut()
            .is_some_and(|p| matches!(p.process.try_wait(), Ok(None)))
        {
            return Ok(Self {
                lease,
                cancel,
                ready: true,
            });
        }
        let mut child = {
            let _driver = model_runtime()?.enter();
            let mut command = tokio::process::Command::new(engine_path()?);
            #[cfg(windows)]
            command.creation_flags(0x08000000);
            command
                .kill_on_drop(true)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?
        };
        let stdin = child.stdin.take().ok_or("整理引擎未启动")?;
        let lines = BufReader::new(child.stdout.take().ok_or("整理引擎没有输出")?).lines();
        *lease = Some(ModelProcess {
            process: child,
            stdin,
            lines,
            id: 0,
        });
        let mut client = Self {
            lease,
            cancel,
            ready: false,
        };
        client.exchange(json!({"op":"load","model":model,"gpu":true,"threads":4,"contextTokens":8192,"draftTokens":7})).await?;
        Ok(client)
    }

    async fn exchange(&mut self, mut request: Value) -> Result<Value, String> {
        use tokio::io::AsyncWriteExt;
        self.ready = false;
        let io = self.lease.as_mut().ok_or("整理引擎未启动")?;
        io.id += 1;
        request["id"] = json!(io.id);
        let reply = async {
            io.stdin
                .write_all(format!("{request}\n").as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            io.lines
                .next_line()
                .await
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "本地模型进程已退出".to_owned())
        };
        let line = tokio::select! {
            biased;
            _=self.cancel.cancelled()=>return Err("已取消本地处理".into()),
            response=tokio::time::timeout(Duration::from_secs(90),reply)=>response,
        }
        .map_err(|_| "本地模型响应超时")??;
        let reply: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if let Some(error) = reply["error"].as_str() {
            return Err(error.to_owned());
        }
        if reply["id"].as_u64() != Some(io.id) {
            return Err("本地模型响应序号不匹配".into());
        }
        self.ready = true;
        Ok(reply)
    }

    async fn generate(
        &mut self,
        source: &str,
        head: &str,
        body: &str,
        tail: &str,
    ) -> Result<String, String> {
        let reply = self.generate_reply(source, head, body, tail).await?;
        complete_text(&reply)
    }
    async fn generate_reply(
        &mut self,
        source: &str,
        head: &str,
        body: &str,
        tail: &str,
    ) -> Result<Value, String> {
        self.exchange(json!({"op":"run","head":head,"body":body,"tail":tail,"source":source,"previous":"","maxTokens":MAX_OUTPUT_TOKENS,"speculative":false})).await
    }
}

const MAX_OUTPUT_TOKENS: u64 = 2048;
fn complete_text(reply: &Value) -> Result<String, String> {
    if reply["cancelled"] == true {
        return Err("已取消本地处理".into());
    }
    let tokens = reply["outputTokens"]
        .as_u64()
        .ok_or("无法确认本地模型输出长度")?;
    if tokens >= MAX_OUTPUT_TOKENS {
        return Err("本地模型输出达到长度上限，请缩短输入后重试".into());
    }
    reply["text"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "本地模型未返回文本".to_owned())
}

pub(crate) fn correct(rules: &[(String, String)], text: String) -> String {
    if rules.is_empty() {
        return text;
    }
    let mut result = text.clone();
    let mut seen = std::collections::HashSet::from([text.clone()]);
    for (before, after) in rules {
        if text.contains(before)
            && let Some(next) = crate::correction::replace_once_safe(&result, before, after)
            && seen.insert(next.clone())
        {
            result = next;
        }
    }
    result
}

fn capture<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    tx: mpsc::SyncSender<Result<Chunk, String>>,
    overflow: Arc<AtomicBool>,
) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let errors = tx.clone();
    let error_overflow = overflow.clone();
    let channels = config.channels as usize;
    device
        .build_input_stream(
            config,
            move |data: &[T], info| {
                let stamp = info.timestamp();
                let now = std::time::Instant::now();
                let delay = stamp
                    .callback
                    .duration_since(&stamp.capture)
                    .unwrap_or_default();
                let at = now.checked_sub(delay).unwrap_or(now);
                let mono = data
                    .chunks_exact(channels)
                    .map(|frame| {
                        frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32
                    })
                    .collect();
                if tx.try_send(Ok(Chunk { at, samples: mono })).is_err() {
                    overflow.store(true, Ordering::Release)
                }
            },
            move |err| {
                if errors.try_send(Err(err.to_string())).is_err() {
                    error_overflow.store(true, Ordering::Release)
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dictation_polish_uses_only_the_mock_text_service_and_keeps_raw_on_failure() {
        use std::io::{Read, Write};
        let (listener, service, dir) = crate::services::tests::mock_service();
        let mut settings = Preferences {
            polish: true,
            disable_punctuation: true,
            ..Default::default()
        };
        settings
            .selection
            .routes
            .insert(crate::services::DICTATION_POLISH.into(), service.id.clone());
        settings.services.push(service);
        let (tx, _events) = tokio::sync::mpsc::unbounded_channel();
        let job = Job {
            corrections: vec![],
            page: Page::Dictation,
            source: Source::Live,
            settings,
            ask: Default::default(),
            command: String::new(),
            cue_dir: None,
            mic: Default::default(),
            credentials: Some(dir.clone()),
            stop: Default::default(),
            cancel: Default::default(),
            tx,
        };
        let worker = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            conn.set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut input = [0; 16384];
            let mut size = 0;
            while !input[..size].windows(7).any(|s| s == b"example") {
                let n = conn.read(&mut input[size..]).unwrap();
                assert!(n > 0);
                size += n;
            }
            let body = r#"{"choices":[{"message":{"content":"processed"}}]}"#;
            write!(conn,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        });
        let response = job.transform(Task::Polish, "example");
        assert_eq!(response.unwrap(), "processed");
        worker.join().unwrap();
        assert_eq!(job.transform(Task::Polish, "original").unwrap(), "original");
        #[cfg(windows)]
        let job = {
            let mut job = job;
            job.settings.rules = true;
            job.settings.substitutions = "示列 → 示例".into();
            job.stop.skip_smart();
            assert_eq!(job.transform(Task::Polish, "示列").unwrap(), "示例");
            job
        };
        job.cancel.store(true, Ordering::Release);
        assert!(job.transform(Task::Polish, "cancelled").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn local_response_rejects_truncated_output_before_delivery() {
        let mut reply = json!({"text":"部分内容","outputTokens":MAX_OUTPUT_TOKENS});
        assert!(complete_text(&reply).is_err());
        reply["outputTokens"] = json!(10);
        assert_eq!(complete_text(&reply).unwrap(), "部分内容");
    }
    #[test]
    fn local_intent_only_emits_completed_dictation_and_translation() {
        let settings = Preferences {
            auto_intent: true,
            ..Default::default()
        };
        let route = Routing::new(&settings, None, true);
        let dictated_output = |s: &str| route.local(s, "示例").and_then(|v| v.text().ok());
        assert_eq!(
            dictated_output("内部文字\n</think>\n<translate> Hello!").as_deref(),
            Some("Hello!")
        );
        assert_eq!(
            dictated_output("</think>\n<dictate>明天见").as_deref(),
            Some("明天见")
        );
        assert_eq!(dictated_output("</think><ask>提问"), None);
        assert_eq!(dictated_output("</think><translate>"), None);
        assert_eq!(dictated_output("未完成"), None);
    }
    #[test]
    fn ambiguous_devices_are_not_routed_to_the_first_match() {
        let input = Device::Input("同名设备".into());
        let output = Device::Output("同名设备".into());
        let list = vec![input.clone(), output.clone(), output.clone()];
        assert!(input.check_choice(&list).is_ok());
        assert!(output.check_choice(&list).is_err());
    }
    #[test]
    fn caption_output_is_independent_of_the_shared_microphone() {
        let mut prefs = Preferences::default();
        Device::Input("设备甲".into()).apply(&mut prefs, true);
        Device::Output("设备甲".into()).apply(&mut prefs, true);
        Device::Input("设备乙".into()).apply(&mut prefs, false);
        assert_eq!(
            Device::selected(&prefs, Page::Dictation),
            Device::Input("设备乙".into())
        );
        assert_eq!(
            Device::selected(&prefs, Page::Captions),
            Device::Output("设备甲".into())
        );
        Device::Input(String::new()).apply(&mut prefs, true);
        assert_eq!(
            Device::selected(&prefs, Page::Captions),
            Device::Input(String::new())
        );
    }
    #[test]
    fn stop_cancels_queued_translation_without_aborting_recognition() {
        let stop = Stop::default();
        stop.request();
        assert!(stop.translation.load(Ordering::Acquire));
        assert!(stop.requested());
    }
    #[test]
    fn unsupported_live_translation_stops_before_audio_capture() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut settings = Preferences::default();
        settings.models = std::env::temp_dir()
            .join(uuid::Uuid::new_v4().to_string())
            .to_string_lossy()
            .into_owned();
        settings.style.translate = true;
        let job = Job {
            corrections: Vec::new(),
            page: Page::Captions,
            command: String::new(),
            cue_dir: None,
            mic: Default::default(),
            credentials: None,
            source: Source::Live,
            settings,
            ask: Default::default(),
            stop: Arc::default(),
            cancel: Arc::default(),
            tx,
        };
        job.stop.request();
        assert!(job.run().unwrap_err().contains("v2.2"));
        assert!(rx.try_recv().is_err());
    }
    #[test]
    #[ignore = "需要本机 Paraformer 文件和运行库"]
    fn silent_wave_goes_through_local_decoder_and_recognizer() {
        let path = std::env::temp_dir().join(format!("sayit-{}.wav", uuid::Uuid::new_v4()));
        let mut data = b"RIFF".to_vec();
        data.extend(32036u32.to_le_bytes());
        data.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        data.extend(16000u32.to_le_bytes());
        data.extend(32000u32.to_le_bytes());
        data.extend(b"\x02\0\x10\0data");
        data.extend(32000u32.to_le_bytes());
        data.resize(32044, 0);
        std::fs::write(&path, data).unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let job = Job {
            corrections: Vec::new(),
            page: Page::Transcript,
            command: String::new(),
            cue_dir: None,
            mic: Default::default(),
            credentials: None,
            source: Source::File(path.clone(), Recognition::File),
            settings: Preferences::default(),
            ask: Default::default(),
            stop: Arc::default(),
            cancel: Arc::default(),
            tx,
        };
        let (peaks, duration) = waveform(&path).unwrap();
        assert_eq!(duration, 1000);
        assert_eq!(peaks, vec![0.; 10]);
        let result = job.run();
        std::fs::remove_file(path).unwrap();
        assert_eq!(result.unwrap_err(), "没有识别到语音");
        assert!(
            std::iter::from_fn(|| rx.try_recv().ok())
                .any(|event| matches!(event,Event::Level(_,ms) if ms>0))
        );
    }

    #[test]
    fn symphonia_registers_alac_decoder_for_apple_voice_memos() {
        use symphonia::core::codecs::audio::well_known::CODEC_ID_ALAC;
        assert!(
            symphonia::default::get_codecs()
                .get_audio_decoder(CODEC_ID_ALAC)
                .is_some()
        );
    }

    #[test]
    fn redact_paths_masks_windows_and_unix_usernames() {
        let win = format!(r"failed to open C:\{}\{}\AppData\Local\model.gguf", "Users", "example");
        assert_eq!(
            redact_paths(&win),
            r"failed to open C:\Users\<user>\AppData\Local\model.gguf"
        );
        let unix = format!("/home/{}/models/qwen.gguf", "example");
        assert_eq!(redact_paths(&unix), "/home/<user>/models/qwen.gguf");
    }

    #[test]
    fn idle_watchdog_tracks_new_text_in_streaming_and_disarms_after_voice_in_file_mode() {
        let t0 = std::time::Instant::now();
        let mut streaming = IdleWatchdog::new(true, false, t0);
        // 仅声音不重置实时模式空闲计时，重复相同 partial 也不重置。
        streaming.note_pcm(&[0.5; 320]);
        streaming.note_partial("你好", t0 + Duration::from_secs(10));
        streaming.note_partial("你好", t0 + Duration::from_secs(125));
        assert!(!streaming.is_expired(t0 + Duration::from_secs(129)));
        assert!(streaming.is_expired(t0 + Duration::from_secs(130)));
        streaming.note_final("世界", t0 + Duration::from_secs(130));
        assert!(!streaming.is_expired(t0 + Duration::from_secs(249)));
        assert!(streaming.is_expired(t0 + Duration::from_secs(250)));

        // 文件模式从头静音两分钟过期，但一旦检测到人声即永久撤防避免丢弃已录内容。
        let mut silent_file = IdleWatchdog::new(true, true, t0);
        silent_file.note_pcm(&[0.0; 320]);
        assert!(silent_file.is_expired(t0 + IDLE_AUTO_STOP));
        let mut voiced_file = IdleWatchdog::new(true, true, t0);
        voiced_file.note_pcm(&[0.05; 320]);
        assert!(!voiced_file.is_expired(t0 + IDLE_AUTO_STOP + Duration::from_secs(600)));
    }
}
