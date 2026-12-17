use super::*;
use sherpa_onnx::{
    OfflinePunctuation, OfflinePunctuationConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineSenseVoiceModelConfig, OnlineRecognizer, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Models {
    pub paraformer: bool,
    pub sense_voice: bool,
    pub punctuation: bool,
    pub polish: Model,
}

impl Models {
    pub fn detect(p: &Preferences) -> Self {
        Self {
            paraformer: Pack::speech(p, SpeechModel::Paraformer).is_ok(),
            sense_voice: Pack::speech(p, SpeechModel::SenseVoice).is_ok(),
            punctuation: Pack::punctuation(p).is_ok(),
            polish: polish_available(p),
        }
    }
    pub fn has(self, model: SpeechModel) -> bool {
        match model {
            SpeechModel::Paraformer => self.paraformer,
            SpeechModel::SenseVoice => self.sense_voice,
        }
    }
}

struct Pack {
    dir: PathBuf,
    params: Value,
}
impl Pack {
    fn speech(p: &Preferences, model: SpeechModel) -> Result<Self, String> {
        match model {
            SpeechModel::Paraformer => Self::load(
                p,
                "paraformer-online",
                include_str!("../../../model-packs/paraformer-online-int8.json"),
            ),
            SpeechModel::SenseVoice => Self::load(
                p,
                "sensevoice-small",
                include_str!("../../../model-packs/sensevoice-small-int8.json"),
            ),
        }
    }
    fn punctuation(p: &Preferences) -> Result<Self, String> {
        Self::load(
            p,
            "ct-punct-zh-en",
            include_str!("../../../model-packs/ct-punct-zh-en-int8.json"),
        )
    }
    fn load(p: &Preferences, folder: &str, manifest: &str) -> Result<Self, String> {
        let mut data: Value = serde_json::from_str(manifest).map_err(|e| e.to_string())?;
        let pack = &mut data["manifest"]["modelPack"];
        let dir = model_root(p).join(folder);
        for entry in pack["files"].as_array().ok_or("缺少模型文件清单")? {
            let file = entry["path"].as_str().ok_or("缺少模型路径")?;
            let size = std::fs::metadata(dir.join(file))
                .map_err(|_| format!("缺少 {folder}/{file}，请在模型页选择本地模型目录"))?
                .len();
            if Some(size) != entry["sizeBytes"].as_u64() {
                return Err(format!("{folder}/{file} 大小与模型清单不一致"));
            }
        }
        Ok(Self {
            dir,
            params: pack["params"].take(),
        })
    }
    fn path(&self, key: &str) -> Result<String, String> {
        let name = self.params[key]
            .as_str()
            .ok_or_else(|| format!("缺少模型参数 {key}"))?;
        self.dir
            .join(name)
            .into_os_string()
            .into_string()
            .map_err(|_| "模型路径不是有效的 Unicode".into())
    }
}

pub(super) fn punctuate(p: &Preferences, text: &str) -> Result<String, String> {
    if !model_root(p).join("ct-punct-zh-en").exists() {
        return Ok(text.to_owned());
    }
    let pack = Pack::punctuation(p)?;
    let mut config = OfflinePunctuationConfig::default();
    config.model.ct_transformer = Some(pack.path("model")?);
    config.model.num_threads = online::int_param(&pack.params, "numThreads", 1);
    let model = OfflinePunctuation::create(&config).ok_or("标点模型加载失败")?;
    let output = model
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
    pub finals: Vec<Cue>,
    pub partial: Option<String>,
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
                };
                *start = end;
                cue
            })
            .collect();
        Self {
            finals,
            partial: out.partial,
        }
    }
}

pub(super) enum Session {
    Streaming(online::OnlineSession, u64),
    Sentence(Sentence),
}
impl Session {
    pub fn new(p: &Preferences, usage: Recognition) -> Result<Self, String> {
        let model = p.speech_model(usage);
        let pack = Pack::speech(p, model)?;
        match model {
            SpeechModel::Paraformer => {
                let config = online::paraformer_config(
                    pack.path("encoder")?,
                    pack.path("decoder")?,
                    pack.path("tokens")?,
                    &pack.params,
                );
                let recognizer = OnlineRecognizer::create(&config).ok_or("无法启动 Paraformer")?;
                Ok(Self::Streaming(
                    online::OnlineSession::from_recognizer(Arc::new(Mutex::new(recognizer)), None)?,
                    0,
                ))
            }
            SpeechModel::SenseVoice => Ok(Self::Sentence(Sentence::new(
                pack,
                usage != Recognition::File,
            )?)),
        }
    }
    pub fn accept(
        &mut self,
        pcm: &[f32],
        elapsed: u64,
        stop: &AtomicBool,
    ) -> Result<Output, String> {
        match self {
            Self::Streaming(session, start) => {
                Ok(Output::online(session.accept(pcm, None)?, start, elapsed))
            }
            Self::Sentence(session) => session.accept(pcm, stop),
        }
    }
    pub fn finish(self, elapsed: u64) -> Result<Output, String> {
        match self {
            Self::Streaming(session, mut start) => {
                Ok(Output::online(session.finish(None)?, &mut start, elapsed))
            }
            Self::Sentence(mut session) => {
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

pub(super) struct Sentence {
    recognizer: OfflineRecognizer,
    vad: VoiceActivityDetector,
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
    fn new(pack: Pack, live: bool) -> Result<Self, String> {
        let params = &pack.params;
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
            model: Some(pack.path("model")?),
            language: Some(online::string_param(params, "language", "auto")),
            use_itn: params["useItn"].as_bool().unwrap_or(true),
        };
        config.model_config.tokens = Some(pack.path("tokens")?);
        config.model_config.num_threads = online::int_param(params, "numThreads", 4);
        config.model_config.provider = Some("cpu".into());
        let recognizer = OfflineRecognizer::create(&config).ok_or("无法启动 SenseVoice Small")?;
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
            live,
            window: window as usize,
            samples: 0,
            base: 0,
            preview: Vec::new(),
            next_preview: PREVIEW,
        })
    }
    fn decode(&self, pcm: &[f32]) -> Result<String, String> {
        let stream = self.recognizer.create_stream();
        if self.live {
            // 实时语音的首尾补静音，保留短句的起音和松开按键前的尾音。
            let mut padded = vec![0.; RATE * 160 / 1000];
            padded.extend_from_slice(pcm);
            padded.resize(padded.len() + RATE * 320 / 1000, 0.);
            stream.accept_waveform(RATE as i32, &padded);
        } else {
            stream.accept_waveform(RATE as i32, pcm)
        }
        self.recognizer.decode(&stream);
        Ok(stream
            .get_result()
            .ok_or("离线模型未返回识别结果")?
            .text
            .trim()
            .to_owned())
    }
    fn drain(&mut self, out: &mut Output) -> Result<(), String> {
        while let Some(segment) = self.vad.front() {
            let text = self.decode(segment.samples())?;
            let start = self.base + segment.start().max(0) as u64;
            let end = (start + segment.n().max(0) as u64).min(self.samples);
            if !text.is_empty() && end > start {
                out.finals.push(Cue {
                    start: start * 1000 / RATE as u64,
                    end: end * 1000 / RATE as u64,
                    text,
                });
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
            if !self.live || stop.load(Ordering::Acquire) {
                continue;
            }
            self.preview.extend_from_slice(chunk);
            let speech = self.vad.detected();
            if !speech && self.preview.len() > RATE / 2 {
                self.preview.drain(..self.preview.len() - RATE / 2);
            }
            if speech && self.preview.len() >= self.next_preview {
                let begin = std::time::Instant::now();
                let text = self.decode(&self.preview)?;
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
    #[ignore = "需要本地 SenseVoice 和 CT-Transformer 模型文件"]
    fn offline_silence_and_punctuation_use_local_packs() {
        let mut prefs = Preferences::default();
        prefs
            .recognition
            .insert(Recognition::File, SpeechModel::SenseVoice);
        let mut session = Session::new(&prefs, Recognition::File).unwrap();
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
