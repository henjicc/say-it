use super::*;
use sherpa_onnx::{
    OfflinePunctuation, OfflinePunctuationConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineSenseVoiceModelConfig, OnlineRecognizer, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAsrLoadStat {
    pub model_name: String,
    pub device_name: String,
    pub on_gpu: bool,
    pub load_model_ms: u64,
    pub warmup_ms: u64,
}

static LAST_LOCAL_ASR_STAT: std::sync::Mutex<Option<LocalAsrLoadStat>> =
    std::sync::Mutex::new(None);

pub fn last_local_asr_stat() -> Option<LocalAsrLoadStat> {
    LAST_LOCAL_ASR_STAT.lock().ok().and_then(|g| g.clone())
}

fn record_local_asr_stat(model_name: &str, rec: &transcribe::TranscribeRecognizer) {
    let stat = LocalAsrLoadStat {
        model_name: model_name.to_owned(),
        device_name: crate::engine::redact_paths(rec.device_name()),
        on_gpu: rec.on_gpu(),
        load_model_ms: rec.load_model_ms(),
        warmup_ms: rec.warmup_ms(),
    };
    if let Ok(mut guard) = LAST_LOCAL_ASR_STAT.lock() {
        *guard = Some(stat);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Models {
    pub speech: [bool; SpeechModel::ALL.len()],
    pub punctuation: bool,
    pub polish: [Model; 3],
    pub text_engine: bool,
}

impl Models {
    pub fn detect(p: &Preferences) -> Self {
        Self {
            speech: SpeechModel::ALL
                .map(|model| Pack::installed(p, Package::Speech(model)).is_ok()),
            punctuation: Pack::installed(p, Package::Punctuation).is_ok(),
            polish: Polish::ALL
                .map(|model| installed_llm(p, model).map_or(Model::Missing, |(_, kind)| kind)),
            text_engine: engine_path().is_ok(),
        }
    }
    pub fn enabled(mut self, p: &Preferences) -> Self {
        for pack in Package::ALL {
            if pack.mode(p) == crate::application::LocalModelMode::Off {
                match pack {
                    Package::Speech(m) => self.speech[m as usize] = false,
                    Package::Text(m) => self.polish[m as usize] = Model::Missing,
                    Package::Punctuation => self.punctuation = false,
                }
            }
        }
        self
    }
    pub fn local(self, model: Polish) -> Model {
        if self.text_engine {
            self.polish[model as usize]
        } else {
            Model::Missing
        }
    }
    pub fn has(self, model: SpeechModel) -> bool {
        self.speech[model as usize]
    }
}

struct Pack {
    dir: PathBuf,
    manifest: crate::packs::Manifest,
    params: Value,
}
impl Pack {
    fn speech(p: &Preferences, model: SpeechModel) -> Result<Self, String> {
        Self::load(p, Package::Speech(model))
    }
    fn punctuation(p: &Preferences) -> Result<Self, String> {
        Self::load(p, Package::Punctuation)
    }
    fn load(p: &Preferences, package: Package) -> Result<Self, String> {
        package.ensure_enabled(p)?;
        Self::installed(p, package)
    }
    fn installed(p: &Preferences, package: Package) -> Result<Self, String> {
        let manifest = package.manifest_for(p);
        let params = manifest.data.params.clone();
        let dir = package.dir(p);
        if crate::packs::is_dir_marked_corrupt(&dir) {
            return Err("模型文件校验和不一致，请重新下载".into());
        }
        for entry in &manifest.data.files {
            let file = &entry.path;
            let size = std::fs::metadata(dir.join(file))
                .map_err(|_| format!("缺少 {file}，请在本地模型页下载"))?
                .len();
            if size != entry.size_bytes {
                return Err(format!("{file} 大小与模型清单不一致"));
            }
        }
        Ok(Self {
            dir,
            manifest,
            params,
        })
    }
    fn path(&self, key: &str) -> Result<String, String> {
        let name = self.params[key]
            .as_str()
            .ok_or_else(|| format!("缺少模型参数 {key}"))?;
        let name = crate::packs::safe_model_file_path(name)
            .ok_or_else(|| format!("模型参数 {key} 不是包内相对路径"))?;
        self.dir
            .join(name)
            .into_os_string()
            .into_string()
            .map_err(|_| "模型路径不是有效的 Unicode".into())
    }
}

#[derive(Clone)]
enum Weights {
    Streaming(Arc<Mutex<OnlineRecognizer>>),
    Offline(Arc<Mutex<OfflineRecognizer>>),
    Gguf(Arc<transcribe::TranscribeRecognizer>),
}

static SPEECH: [residency::Slot<Weights>; SpeechModel::ALL.len()] =
    [const { residency::Slot::new() }; SpeechModel::ALL.len()];
static EXTRA_SPEECH: std::sync::LazyLock<
    Mutex<std::collections::HashMap<String, Arc<residency::Slot<Weights>>>>,
> = std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));
static PUNCT: residency::Slot<Arc<Mutex<OfflinePunctuation>>> = residency::Slot::new();

fn extra_slot(id: &str) -> Arc<residency::Slot<Weights>> {
    let mut map = EXTRA_SPEECH.lock().unwrap_or_else(|e| e.into_inner());
    map.entry(id.to_owned())
        .or_insert_with(|| Arc::new(residency::Slot::new()))
        .clone()
}

pub(super) fn select(path: impl Fn(Package) -> Option<PathBuf>) {
    for model in SpeechModel::ALL {
        SPEECH[model as usize].select(path(Package::Speech(model)).as_deref());
    }
    PUNCT.select(path(Package::Punctuation).as_deref());
}

pub(super) fn select_extra(active: &[(String, PathBuf)]) {
    let slots: Vec<(String, Arc<residency::Slot<Weights>>)> = EXTRA_SPEECH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (id, slot) in slots {
        let path = active.iter().find(|(k, _)| k == &id).map(|(_, p)| p.as_path());
        slot.select(path);
    }
    for (id, path) in active {
        extra_slot(id).select(Some(path.as_path()));
    }
}

pub(super) fn release_extra(id: &str) {
    if let Some(slot) = EXTRA_SPEECH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .cloned()
    {
        slot.select(None);
    }
}

pub(super) fn loaded_extra(id: &str, path: &Path) -> bool {
    EXTRA_SPEECH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
        .is_some_and(|slot| slot.loaded(path).is_some())
}

pub(super) fn release_one(pack: Package) {
    match pack {
        Package::Speech(model) => SPEECH[model as usize].select(None),
        Package::Punctuation => PUNCT.select(None),
        Package::Text(_) => {}
    }
}

/// 显卡驱动重置后立即驱逐已常驻的 GPU `transcribe-cpp` 模型槽位（保留 CPU 模型不受影响）。
#[cfg(windows)]
pub(super) fn release_gpu_gguf() {
    let is_gpu_gguf = |w: &Weights| matches!(w, Weights::Gguf(rec) if rec.on_gpu());
    for model in SpeechModel::ALL {
        SPEECH[model as usize].clear_if(is_gpu_gguf);
    }
    let slots: Vec<Arc<residency::Slot<Weights>>> = EXTRA_SPEECH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect();
    for slot in slots {
        slot.clear_if(is_gpu_gguf);
    }
}

pub(super) fn loaded(pack: Package, path: &Path) -> bool {
    match pack {
        Package::Punctuation => PUNCT.loaded(path).is_some(),
        Package::Speech(model) => SPEECH[model as usize].loaded(path).is_some(),
        _ => false,
    }
}

pub(super) fn warm(package: Package, p: &Preferences) -> Result<(), String> {
    let pack = Pack::load(p, package)?;
    match package {
        Package::Punctuation => punctuation(&pack).map(drop),
        Package::Speech(model) => weights(&pack, model).map(drop),
        _ => unreachable!(),
    }
}

fn is_streaming_paraformer(engine: &str) -> bool {
    engine == "sherpa-onnx-online" || engine.contains("paraformer")
}

pub(super) fn warm_extra(extra: &crate::packs::ExtraPack, p: &Preferences) -> Result<(), String> {
    extra.ensure_enabled(p)?;
    let pack = Pack {
        dir: extra.dir.clone(),
        params: extra.manifest.data.params.clone(),
        manifest: extra.manifest.clone(),
    };
    let slot = extra_slot(&extra.manifest.id);
    weights_in(&slot, &pack, is_streaming_paraformer(&extra.manifest.data.engine)).map(drop)
}

fn weights(pack: &Pack, model: SpeechModel) -> Result<Weights, String> {
    weights_in(&SPEECH[model as usize], pack, model == SpeechModel::Paraformer)
}

fn weights_in(
    slot: &residency::Slot<Weights>,
    pack: &Pack,
    streaming_paraformer: bool,
) -> Result<Weights, String> {
    slot.get(&pack.dir, || {
        let params = &pack.params;
        let manifest = &pack.manifest;
        if streaming_paraformer {
            let config = online::paraformer_config(
                pack.path("encoder")?,
                pack.path("decoder")?,
                pack.path("tokens")?,
                &pack.params,
            );
            let recognizer = OnlineRecognizer::create(&config).ok_or("无法启动 Paraformer")?;
            Ok(Weights::Streaming(Arc::new(Mutex::new(recognizer))))
        } else if manifest.data.engine == "transcribe-cpp" {
            let loaded =
                transcribe::create_recognizer(&pack.path("model")?, params, &manifest.name)?;
            record_local_asr_stat(&manifest.name, &loaded);
            Ok(Weights::Gguf(Arc::new(loaded)))
        } else {
            let mut config = OfflineRecognizerConfig::default();
            config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
                model: Some(pack.path("model")?),
                language: Some(online::string_param(params, "language", "auto")),
                use_itn: params["useItn"].as_bool().unwrap_or(true),
            };
            config.model_config.tokens = Some(pack.path("tokens")?);
            config.model_config.num_threads = online::int_param(params, "numThreads", 4);
            config.model_config.provider = Some("cpu".into());
            let recognizer = OfflineRecognizer::create(&config).ok_or("无法启动整句识别模型")?;
            Ok(Weights::Offline(Arc::new(Mutex::new(recognizer))))
        }
    })
}

fn punctuation(pack: &Pack) -> Result<Arc<Mutex<OfflinePunctuation>>, String> {
    PUNCT.get(&pack.dir, || {
        let mut config = OfflinePunctuationConfig::default();
        config.model.ct_transformer = Some(pack.path("model")?);
        config.model.num_threads = online::int_param(&pack.params, "numThreads", 1);
        let model = OfflinePunctuation::create(&config).ok_or("标点模型加载失败")?;
        Ok(Arc::new(Mutex::new(model)))
    })
}

pub(super) fn punctuate(p: &Preferences, text: &str) -> Result<String, String> {
    if Package::Punctuation.mode(p) == crate::application::LocalModelMode::Off
        || !Package::Punctuation.dir(p).exists()
    {
        return Ok(text.to_owned());
    }
    let pack = Pack::punctuation(p)?;
    let model = punctuation(&pack)?;
    let output = model
        .lock()
        .map_err(|_| "标点引擎不可用")?
        .add_punctuation(text)
        .filter(|s| !s.trim().is_empty())
        .ok_or("标点模型未返回结果")?;
    let english = !output
        .chars()
        .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
    let mut result = String::new();
    for (i, c) in output.char_indices() {
        let mark = match c {
            '，' => ',',
            '。' => '.',
            '？' => '?',
            '！' => '!',
            _ => {
                result.push(c);
                continue;
            }
        };
        let next = &output[i + c.len_utf8()..];
        let word = |v: char| v.is_ascii_alphabetic() || (english && v.is_ascii_digit());
        let before = output[..i].ends_with(word);
        let after = next.trim_start().chars().next().map_or(english, word);
        if before && after {
            result.push(mark);
            if !next.is_empty() && !next.starts_with(' ') {
                result.push(' ')
            }
        } else {
            result.push(c)
        }
    }
    Ok(result)
}

#[derive(Default)]
pub(super) struct Output {
    pub finals: Vec<(Cue, Vec<Cue>)>,
    pub partial: Option<String>,
    pub waiting_for_voice: Option<bool>,
}
impl Output {
    fn online(out: online::LocalAsrOutput, start: &mut u64, elapsed: u64) -> Self {
        let finals = out
            .finals
            .into_iter()
            .map(|text| {
                let end = elapsed.max(*start + 1);
                let cue = Cue {
                    start: *start,
                    end,
                    text,
                    speaker: None,
                };
                *start = end;
                (cue, Vec::new())
            })
            .collect();
        Self {
            finals,
            partial: out.partial,
            waiting_for_voice: None,
        }
    }
}

pub(super) enum Session {
    Cloud(Box<cloud::Session>),
    Streaming(online::OnlineSession, u64),
    Sentence(Sentence),
}
impl Session {
    pub fn prepare(
        p: &Preferences,
        usage: Recognition,
        cancel: Arc<crate::cancellation::CancellationFlag>,
    ) -> Result<impl FnOnce() -> Result<Self, String> + '_, String> {
        enum Prepared {
            Builtin(SpeechModel, Pack),
            Extra(String, Pack),
        }
        let prepared = if let Some(extra_id) = p.selection.extra_local_asr.get(&usage)
            && !extra_id.trim().is_empty()
        {
            let extra = crate::packs::find_installed_extra_pack(extra_id)
                .ok_or_else(|| format!("扩展本地识别模型 {extra_id} 未安装，请在本地模型页安装"))?;
            extra.ensure_enabled(p)?;
            Prepared::Extra(
                extra.manifest.id.clone(),
                Pack {
                    dir: extra.dir,
                    params: extra.manifest.data.params.clone(),
                    manifest: extra.manifest,
                },
            )
        } else {
            let model = p.speech_model(usage);
            Prepared::Builtin(model, Pack::speech(p, model)?)
        };
        Ok(move || {
            let (pack, loaded_weights) = match prepared {
                Prepared::Builtin(model, pack) => {
                    let w = weights(&pack, model)?;
                    (pack, w)
                }
                Prepared::Extra(id, pack) => {
                    let slot = extra_slot(&id);
                    let w = weights_in(&slot, &pack, is_streaming_paraformer(&pack.manifest.data.engine))?;
                    (pack, w)
                }
            };
            match loaded_weights {
                Weights::Streaming(recognizer) => Ok(Self::Streaming(
                    online::OnlineSession::from_recognizer(recognizer, None)?,
                    0,
                )),
                weights => Ok(Self::Sentence(Sentence::new(
                    p,
                    p.speech_model(usage),
                    pack,
                    weights,
                    cancel,
                    !usage.uses_file_audio(),
                )?)),
            }
        })
    }
    pub fn set_dynamic_vocabulary(&mut self, terms: Vec<String>) {
        if terms.is_empty() {
            return;
        }
        if let Self::Sentence(session) = self
            && let Decoder::Gguf(gguf) = &mut session.recognizer
            && gguf.supports_hotwords
        {
            for term in terms {
                let t = term.trim();
                if t.is_empty() {
                    continue;
                }
                if gguf.words.len() >= 120 {
                    break;
                }
                if !gguf.words.iter().any(|existing| existing.eq_ignore_ascii_case(t)) {
                    gguf.words.push(t.to_owned());
                }
            }
        }
    }
    pub fn accept(
        &mut self,
        pcm: &[f32],
        elapsed: u64,
        stop: &AtomicBool,
    ) -> Result<Output, String> {
        match self {
            Self::Cloud(s) => s.accept(pcm, elapsed, stop),
            Self::Streaming(session, start) => {
                Ok(Output::online(session.accept(pcm, None)?, start, elapsed))
            }
            Self::Sentence(session) => session.accept(pcm, stop),
        }
    }
    pub fn take_extracted_waveform(&mut self) -> Option<(Vec<f32>, u64)> {
        match self {
            Self::Cloud(s) => s.take_extracted_waveform(),
            _ => None,
        }
    }
    pub fn finish(self, elapsed: u64) -> Result<Output, String> {
        match self {
            Self::Cloud(s) => s.finish(elapsed),
            Self::Streaming(session, mut start) => {
                Ok(Output::online(session.finish(None)?, &mut start, elapsed))
            }
            Self::Sentence(mut session) => {
                if session.cancel.load(Ordering::Acquire) {
                    return Err("本地语音识别已取消".into());
                }
                if session.live {
                    let padding = vec![0.; session.window];
                    session.vad.accept_waveform(&padding);
                    session.vad.accept_waveform(&padding);
                }
                session.vad.flush();
                let mut out = Output::default();
                session.drain(&mut out)?;
                Ok(out)
            }
        }
    }
}

enum Decoder {
    Sherpa(Arc<Mutex<OfflineRecognizer>>),
    Gguf(Box<Gguf>),
}

struct Gguf {
    model: Arc<transcribe::TranscribeRecognizer>,
    supports_hotwords: bool,
    words: Vec<String>,
    context: String,
    recent: String,
    draft: String,
    cancel: Arc<crate::cancellation::CancellationFlag>,
}

impl Gguf {
    fn run(
        &mut self,
        samples: &[f32],
        live: bool,
        partial: bool,
    ) -> Result<transcribe::TranscribeOutput, String> {
        let mode = if live {
            transcribe::RunMode::Realtime
        } else {
            transcribe::RunMode::File
        };
        let result = self.model.recognize(
            samples,
            mode,
            self.words.iter().map(String::as_str),
            &self.context,
            &[],
            &self.recent,
            (!self.draft.is_empty()).then_some(self.draft.as_str()),
            Some(&self.cancel),
        )?;
        if partial {
            self.draft.clone_from(&result.raw_text);
        } else {
            self.draft.clear();
            transcribe::append_rolling_context(
                &mut self.recent,
                &result.text,
                transcribe::MAX_ROLLING_CONTEXT_CHARS,
            );
        }
        Ok(result)
    }
}

impl Decoder {
    fn preview(&self) -> bool {
        match self {
            Self::Sherpa(_) => true,
            Self::Gguf(g) => g.model.fast_enough_for_preview(),
        }
    }
    fn decode(
        &mut self,
        pcm: &[f32],
        live: bool,
        partial: bool,
        start: u64,
        end: u64,
    ) -> Result<(String, Vec<words::LocalWord>), String> {
        let mut padded;
        let samples = if live && matches!(self, Self::Sherpa(_)) {
            padded = vec![0.; RATE * 160 / 1000];
            padded.extend_from_slice(pcm);
            padded.resize(padded.len() + RATE * 320 / 1000, 0.);
            padded.as_slice()
        } else {
            pcm
        };
        match self {
            Self::Gguf(g) => {
                let result = g.run(samples, live, partial)?;
                let words = if live {
                    Vec::new()
                } else {
                    words::words_from_timed_words(&result.words, &result.text, start, end)
                };
                Ok((result.text, words))
            }
            Self::Sherpa(recognizer) => {
                let recognizer = recognizer.lock().map_err(|_| "整句识别引擎不可用")?;
                let stream = recognizer.create_stream();
                stream.accept_waveform(RATE as i32, samples);
                recognizer.decode(&stream);
                let result = stream.get_result().ok_or("离线模型未返回识别结果")?;
                let words = match result.timestamps {
                    Some(starts) if !live && starts.len() == result.tokens.len() => {
                        let tokens = result.tokens.into_iter().zip(starts).collect::<Vec<_>>();
                        words::words_from_tokens(&tokens, start, end)
                    }
                    _ => Vec::new(),
                };
                Ok((result.text.trim().to_owned(), words))
            }
        }
    }
}

pub(super) struct Sentence {
    recognizer: Decoder,
    vad: VoiceActivityDetector,
    cancel: Arc<crate::cancellation::CancellationFlag>,
    live: bool,
    window: usize,
    samples: u64,
    base: u64,
    preview: Vec<f32>,
    next_preview: usize,
}

const RATE: usize = TARGET_SAMPLE_RATE as usize;
const PREVIEW: usize = RATE * 8 / 10;
impl Sentence {
    fn new(
        p: &Preferences,
        _model: SpeechModel,
        pack: Pack,
        weights: Weights,
        cancel: Arc<crate::cancellation::CancellationFlag>,
        live: bool,
    ) -> Result<Self, String> {
        let params = &pack.params;
        let manifest = &pack.manifest;
        let recognizer = match weights {
            Weights::Streaming(_) => unreachable!(),
            Weights::Gguf(loaded) => Decoder::Gguf(Box::new(Gguf {
                model: loaded,
                supports_hotwords: manifest.hotwords(),
                words: if manifest.hotwords() {
                    p.asr_hotwords()
                } else {
                    Vec::new()
                },
                context: if live && manifest.supports_context() {
                    p.render_context_preview()
                } else {
                    String::new()
                },
                recent: String::new(),
                draft: String::new(),
                cancel: Arc::clone(&cancel),
            })),
            Weights::Offline(recognizer) => Decoder::Sherpa(recognizer),
        };
        let window = online::int_param(params, "vadWindowSize", 512);
        let silence = online::float_param(params, "vadMinSilenceDuration", 1.2);
        let speech = online::float_param(params, "vadMinSpeechDuration", 0.25);
        let mut vad_config = VadModelConfig::default();
        vad_config.sample_rate = RATE as i32;
        vad_config.num_threads = 1;
        vad_config.provider = Some("cpu".into());
        vad_config.silero_vad = SileroVadModelConfig {
            model: Some(pack.path("vadModel")?),
            threshold: online::float_param(params, "vadThreshold", 0.5),
            min_silence_duration: if live { silence.min(1.) } else { silence },
            min_speech_duration: if live { speech.min(0.12) } else { speech },
            window_size: window,
            max_speech_duration: online::float_param(params, "vadMaxSpeechDuration", 30.),
        };
        let vad = VoiceActivityDetector::create(&vad_config, 120.).ok_or("无法启动 Silero VAD")?;
        Ok(Self {
            recognizer,
            vad,
            cancel,
            live,
            window: window as usize,
            samples: 0,
            base: 0,
            preview: Vec::new(),
            next_preview: PREVIEW,
        })
    }
    fn drain(&mut self, out: &mut Output) -> Result<(), String> {
        while let Some(segment) = self.vad.front() {
            if self.cancel.load(Ordering::Acquire) {
                return Err("本地语音识别已取消".into());
            }
            let first = self.base + segment.start().max(0) as u64;
            let last = (first + segment.n().max(0) as u64).min(self.samples);
            let start = first * 1000 / RATE as u64;
            let end = last * 1000 / RATE as u64;
            let (text, timing) =
                self.recognizer
                    .decode(segment.samples(), self.live, false, start, end)?;
            if !text.is_empty() && end > start {
                let mut cue = Cue {
                    start,
                    end,
                    text,
                    speaker: None,
                };
                let words = timing
                    .into_iter()
                    .map(|w| Cue {
                        start: w.begin_ms,
                        end: w.end_ms,
                        text: w.text,
                        speaker: None,
                    })
                    .collect::<Vec<_>>();
                if let (Some(first), Some(last)) = (words.first(), words.last()) {
                    if first.start < last.end {
                        cue.start = first.start;
                        cue.end = last.end;
                    }
                }
                out.finals.push((cue, words));
            }
            drop(segment);
            self.vad.pop();
            self.preview.clear();
            self.next_preview = PREVIEW;
            if self.live {
                out.partial = Some(String::new())
            }
        }
        Ok(())
    }
    fn accept(&mut self, pcm: &[f32], stop: &AtomicBool) -> Result<Output, String> {
        let mut out = Output::default();
        for chunk in pcm.chunks(self.window) {
            if self.cancel.load(Ordering::Acquire) {
                return Err("本地语音识别已取消".into());
            }
            self.vad.accept_waveform(chunk);
            self.samples += chunk.len() as u64;
            let previous = out.finals.len();
            self.drain(&mut out)?;
            // 只在自然分句后重置计数，避免跨分钟起音被截掉。
            if !self.live
                && out.finals.len() > previous
                && !self.vad.detected()
                && self.samples - self.base >= 60 * RATE as u64
            {
                self.vad.reset();
                self.base = self.samples;
            }
            if !self.live || !self.recognizer.preview() || stop.load(Ordering::Acquire) {
                continue;
            }
            self.preview.extend_from_slice(chunk);
            let speech = self.vad.detected();
            if !speech && self.preview.len() > RATE / 2 {
                self.preview.drain(..self.preview.len() - RATE / 2);
            }
            if speech && self.preview.len() >= self.next_preview {
                if self.cancel.load(Ordering::Acquire) {
                    return Err("本地语音识别已取消".into());
                }
                let begin = std::time::Instant::now();
                let text = self.recognizer.decode(&self.preview, true, true, 0, 0)?.0;
                self.next_preview = self.preview.len()
                    + PREVIEW.max((begin.elapsed().as_secs_f32() * RATE as f32 * 4.) as usize);
                if !text.is_empty() {
                    out.partial = Some(text.trim_end_matches(['。', '.']).to_string())
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gguf_catalog_matches_its_decoders_and_scope() {
        for model in SpeechModel::ALL {
            let pack = Package::Speech(model).manifest();
            let params = &pack.data.params;
            assert_eq!(
                model.built_in_punctuation(),
                pack.data.engine == "transcribe-cpp"
            );
            if !model.built_in_punctuation() {
                continue;
            }
            assert_eq!(pack.word_timing(), params["wordTimestamps"] == true);
            for key in ["model", "vadModel"] {
                assert!(
                    pack.data
                        .files
                        .iter()
                        .any(|entry| entry.path == params[key])
                );
            }
        }
    }
    #[test]
    #[ignore = "需要本地 GGUF 语音模型及 Silero VAD"]
    fn gguf_local_session_accepts_silence_without_emitting_text() {
        let mut prefs = Preferences::default();
        for model in [SpeechModel::CohereNano, SpeechModel::Qwen06] {
            prefs.selection.recognition.insert(Recognition::File, model);
            let mut session =
                Session::prepare(&prefs, Recognition::File, Arc::default()).unwrap()().unwrap();
            let stop = AtomicBool::new(false);
            assert!(
                session
                    .accept(&[0.; RATE], 1000, &stop)
                    .unwrap()
                    .finals
                    .is_empty()
            );
            assert!(session.finish(1000).unwrap().finals.is_empty());
        }
    }
    #[test]
    #[ignore = "需要本地 Fun-ASR-Nano 模型文件"]
    fn fun_asr_offline_accepts_silent_audio() {
        let mut prefs = Preferences::default();
        prefs
            .selection
            .recognition
            .insert(Recognition::File, SpeechModel::FunAsr);
        let mut session =
            Session::prepare(&prefs, Recognition::File, Arc::default()).unwrap()().unwrap();
        let stop = AtomicBool::new(false);
        assert!(
            session
                .accept(&[0f32; RATE], 1000, &stop)
                .unwrap()
                .finals
                .is_empty()
        );
        assert!(session.finish(1000).unwrap().finals.is_empty())
    }
    #[test]
    #[ignore = "需要本地 SenseVoice 和 CT-Transformer 模型文件"]
    fn offline_silence_and_punctuation_use_local_packs() {
        let mut prefs = Preferences::default();
        prefs
            .selection
            .recognition
            .insert(Recognition::File, SpeechModel::SenseVoice);
        let mut session =
            Session::prepare(&prefs, Recognition::File, Arc::default()).unwrap()().unwrap();
        let silence = [0f32; RATE];
        let stop = AtomicBool::new(false);
        for _ in 0..61 {
            assert!(
                session
                    .accept(&silence, 0, &stop)
                    .unwrap()
                    .finals
                    .is_empty()
            )
        }
        assert!(session.finish(61000).unwrap().finals.is_empty());
        assert_eq!(
            prefs.speech_model(Recognition::Captions),
            SpeechModel::Paraformer
        );
        let result = punctuate(&prefs, "这是一个标点测试").unwrap();
        assert!(result.ends_with(['。', '！', '？']));
    }
}
