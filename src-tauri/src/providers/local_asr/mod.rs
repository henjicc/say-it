use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::cancellation::CancellationFlag;

use serde_json::Value;
use sherpa_onnx::{
    OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, OnlineRecognizer,
    OnlineRecognizerConfig, SileroVadModelConfig, VadModelConfig, VoiceActivityDetector,
};

use super::model_download;
use super::plugin::{LocalModelSpec, ModelPackManifest};
use super::RequestCustomization;

const SAMPLE_RATE: i32 = 16_000;

pub mod cache;
mod file;
pub(crate) mod itn;
pub(crate) mod opening;
mod punctuation;
pub(crate) mod screen_vocab;
mod transcribe;
mod words;
pub(crate) use file::recognize_audio_file;
pub(crate) use itn::apply_chinese_itn;
pub use punctuation::add_punctuation;

#[derive(Default)]
pub struct LocalAsrOutput {
    pub partial: Option<String>,
    pub finals: Vec<String>,
}

/// 一个 VAD 句段的识别结果与它在整段音频里的位置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalSegment {
    pub text: String,
    pub begin_ms: u64,
    pub end_ms: u64,
    /// 逐字时间；引擎给不出时（transcribe.cpp 的 Qwen3-ASR）为空。
    pub words: Vec<LocalWord>,
}

/// 句段内的一个字（英文为一个词），时间是整段音频里的毫秒。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalWord {
    pub text: String,
    pub begin_ms: u64,
    pub end_ms: u64,
    pub punctuation: Option<String>,
}

/// 整句识别的文字与时间粒度（引擎给不出时为空）。
struct Recognized {
    text: String,
    /// 引擎的原始输出，只有支持草稿验证的引擎给出，其余为空。
    raw_text: String,
    timing: RecognizedTiming,
}

enum RecognizedTiming {
    None,
    SherpaTokens(Vec<(String, f32)>),
    TimedWords(Vec<(String, i64, i64)>),
}

pub struct OnlineSession {
    // 流先析构，最后一个会话释放时识别器仍然有效。
    stream: sherpa_onnx::OnlineStream,
    recognizer: Arc<Mutex<OnlineRecognizer>>,
    last_partial: String,
}

impl OnlineSession {
    pub fn create_realtime(
        spec: &LocalModelSpec,
        cancel: Option<&CancellationFlag>,
    ) -> Result<Self, String> {
        let shared = cache::acquire(spec)?;
        let cache::Recognizer::Online(recognizer) = shared.as_ref() else {
            return Err("模型引擎不是在线 ASR".into());
        };
        let recognizer = recognizer.clone();
        let stream = lock_recognizer(&recognizer, cancel)?.create_stream();
        Ok(Self {
            recognizer,
            stream,
            last_partial: String::new(),
        })
    }

    pub fn accept(
        &mut self,
        samples: &[f32],
        cancel: Option<&CancellationFlag>,
    ) -> Result<LocalAsrOutput, String> {
        self.stream.accept_waveform(SAMPLE_RATE, samples);
        self.decode_ready(cancel)
    }

    pub fn finish(mut self, cancel: Option<&CancellationFlag>) -> Result<LocalAsrOutput, String> {
        // 流式 Paraformer / Zipformer 编码器带右向看窗，收尾前补 400ms 静音以完整吐出尾字。
        let tail_silence = vec![0.0f32; (SAMPLE_RATE as usize) * 400 / 1000];
        self.stream.accept_waveform(SAMPLE_RATE, &tail_silence);
        self.stream.input_finished();
        let mut output = self.decode_ready(cancel)?;
        let recognizer = lock_recognizer(&self.recognizer, cancel)?;
        if let Some(result) = recognizer.get_result(&self.stream) {
            let text = result.text.trim();
            if !text.is_empty() && output.finals.last().is_none_or(|last| last != text) {
                output.finals.push(text.to_string());
            }
        }
        output.partial = None;
        Ok(output)
    }

    fn decode_ready(
        &mut self,
        cancel: Option<&CancellationFlag>,
    ) -> Result<LocalAsrOutput, String> {
        // sherpa 类型声明了 Send/Sync，但未承诺共享识别器并发 decode；每步单独串行化。
        loop {
            let recognizer = lock_recognizer(&self.recognizer, cancel)?;
            if !recognizer.is_ready(&self.stream) {
                break;
            }
            recognizer.decode(&self.stream);
        }
        let recognizer = lock_recognizer(&self.recognizer, cancel)?;
        let mut output = LocalAsrOutput::default();
        let result = recognizer.get_result(&self.stream);
        if recognizer.is_endpoint(&self.stream) {
            if let Some(result) = result {
                let text = result.text.trim();
                if !text.is_empty() {
                    output.finals.push(text.to_string());
                }
            }
            recognizer.reset(&self.stream);
            self.last_partial.clear();
        } else if let Some(result) = result {
            let text = result.text.trim();
            if !text.is_empty() && text != self.last_partial {
                self.last_partial = text.to_string();
                output.partial = Some(text.to_string());
            }
        }
        Ok(output)
    }
}

fn check_cancel(cancel: Option<&CancellationFlag>) -> Result<(), String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        Err("本地语音识别已取消".into())
    } else {
        Ok(())
    }
}

fn lock_recognizer<'a, T>(
    recognizer: &'a Mutex<T>,
    cancel: Option<&CancellationFlag>,
) -> Result<MutexGuard<'a, T>, String> {
    let guard = recognizer.lock().map_err(|_| "本地识别器锁失败")?;
    // 等待另一个实时句段时，停止或超时可能已经取消了本次会话。
    check_cancel(cancel)?;
    Ok(guard)
}

fn create_online_recognizer(spec: &LocalModelSpec) -> Result<OnlineRecognizer, String> {
    ensure_ready(spec)?;
    let mut config = OnlineRecognizerConfig::default();
    config.model_config.paraformer.encoder = Some(param_path(spec, "encoder")?);
    config.model_config.paraformer.decoder = Some(param_path(spec, "decoder")?);
    config.model_config.tokens = Some(param_path(spec, "tokens")?);
    config.model_config.num_threads = int_param(&spec.params, "numThreads", 2);
    config.model_config.provider = Some("cpu".into());
    config.decoding_method = Some(string_param(
        &spec.params,
        "decodingMethod",
        "greedy_search",
    ));
    config.enable_endpoint = true;
    config.rule1_min_trailing_silence = float_param(&spec.params, "rule1MinTrailingSilence", 2.4);
    config.rule2_min_trailing_silence = float_param(&spec.params, "rule2MinTrailingSilence", 1.2);
    config.rule3_min_utterance_length = float_param(&spec.params, "rule3MinUtteranceLength", 20.0);
    let recognizer = OnlineRecognizer::create(&config)
        .ok_or("创建 sherpa-onnx 在线识别器失败；请检查模型包文件与参数")?;
    Ok(recognizer)
}

/// 把一个 VAD 句段识别成文本的整句识别器。
#[derive(Clone)]
pub(super) enum SegmentRecognizer {
    Sherpa(Arc<Mutex<OfflineRecognizer>>),
    Transcribe(Arc<transcribe::TranscribeRecognizer>),
}

pub struct OfflineEngine {
    recognizer: SegmentRecognizer,
    run_mode: transcribe::RunMode,
    customization: RequestCustomization,
    dynamic_vocab: Option<Arc<Mutex<Vec<String>>>>,
}

impl OfflineEngine {
    fn create_realtime(
        spec: &LocalModelSpec,
        customization: RequestCustomization,
    ) -> Result<Self, String> {
        let shared = cache::acquire(spec)?;
        let cache::Recognizer::Segment(recognizer) = shared.as_ref() else {
            return Err("模型引擎不是整句 ASR".into());
        };
        Ok(Self {
            recognizer: recognizer.clone(),
            run_mode: transcribe::RunMode::Realtime,
            customization,
            dynamic_vocab: None,
        })
    }

    fn fast_enough_for_preview(&self) -> bool {
        match &self.recognizer {
            // 处理器上的整句模型也有几十倍实时；预览间隔随耗时自动拉长，慢机器上只是更新得慢。
            SegmentRecognizer::Sherpa(_) => true,
            SegmentRecognizer::Transcribe(recognizer) => recognizer.fast_enough_for_preview(),
        }
    }

    fn create_temporary(
        spec: &LocalModelSpec,
        customization: RequestCustomization,
    ) -> Result<Self, String> {
        Ok(Self {
            recognizer: create_segment_recognizer(spec)?,
            run_mode: transcribe::RunMode::File,
            customization,
            dynamic_vocab: None,
        })
    }

    pub fn recognize(
        &self,
        samples: &[f32],
        cancel: Option<&CancellationFlag>,
    ) -> Result<String, String> {
        self.recognize_timed(samples, self.run_mode, "", None, cancel)
            .map(|result| result.text)
    }

    /// `draft` 见 `TranscribeRecognizer::recognize`；整句模型在处理器上没有草稿验证，忽略它。
    fn recognize_timed(
        &self,
        samples: &[f32],
        mode: transcribe::RunMode,
        rolling_context: &str,
        draft: Option<&str>,
        cancel: Option<&CancellationFlag>,
    ) -> Result<Recognized, String> {
        if samples.is_empty() {
            return Ok(Recognized {
                text: String::new(),
                raw_text: String::new(),
                timing: RecognizedTiming::None,
            });
        }
        match &self.recognizer {
            SegmentRecognizer::Sherpa(recognizer) => {
                // 只有实时会话共享识别器，锁只覆盖一个句段。
                let recognizer = lock_recognizer(recognizer, cancel)?;
                let stream = recognizer.create_stream();
                stream.accept_waveform(SAMPLE_RATE, samples);
                check_cancel(cancel)?;
                recognizer.decode(&stream);
                let result = stream.get_result().ok_or("离线模型未返回识别结果")?;
                let tokens = match result.timestamps {
                    Some(starts) if starts.len() == result.tokens.len() => {
                        result.tokens.into_iter().zip(starts).collect()
                    }
                    _ => Vec::new(),
                };
                Ok(Recognized {
                    text: result.text.trim().to_string(),
                    raw_text: String::new(),
                    timing: RecognizedTiming::SherpaTokens(tokens),
                })
            }
            SegmentRecognizer::Transcribe(recognizer) => {
                let dynamic_terms = self
                    .dynamic_vocab
                    .as_ref()
                    .and_then(|slot| slot.lock().ok().map(|guard| guard.clone()))
                    .unwrap_or_default();
                let output = recognizer.recognize(
                    samples,
                    mode,
                    &self.customization,
                    &dynamic_terms,
                    rolling_context,
                    draft,
                    cancel,
                )?;
                let timing = if output.words.is_empty() {
                    RecognizedTiming::None
                } else {
                    RecognizedTiming::TimedWords(output.words)
                };
                Ok(Recognized {
                    text: output.text,
                    raw_text: output.raw_text,
                    timing,
                })
            }
        }
    }
}

fn create_segment_recognizer(spec: &LocalModelSpec) -> Result<SegmentRecognizer, String> {
    match spec.engine.as_str() {
        "sherpa-onnx-offline" => create_offline_recognizer(spec)
            .map(|value| SegmentRecognizer::Sherpa(Arc::new(Mutex::new(value)))),
        "transcribe-cpp" => transcribe::create_recognizer(spec)
            .map(|value| SegmentRecognizer::Transcribe(Arc::new(value))),
        engine => Err(format!("模型引擎 {engine} 不是整句 ASR")),
    }
}

fn create_offline_recognizer(spec: &LocalModelSpec) -> Result<OfflineRecognizer, String> {
    ensure_ready(spec)?;
    let mut config = OfflineRecognizerConfig::default();
    config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
        model: Some(param_path(spec, "model")?),
        language: Some(string_param(&spec.params, "language", "auto")),
        use_itn: bool_param(&spec.params, "useItn", true),
    };
    config.model_config.tokens = Some(param_path(spec, "tokens")?);
    config.model_config.num_threads = int_param(&spec.params, "numThreads", 2);
    config.model_config.provider = Some("cpu".into());
    let recognizer = OfflineRecognizer::create(&config)
        .ok_or("创建 sherpa-onnx 离线识别器失败；请检查模型包文件与参数")?;
    Ok(recognizer)
}

pub struct OfflineVadSession {
    engine: OfflineEngine,
    vad: VoiceActivityDetector,
    /// 每次喂给 VAD 的样本数，等于 Silero 的窗口大小。
    window_size: usize,
    /// 本轮 VAD（上次 reset 之后）已喂入的样本数。
    fed_samples: u64,
    /// 之前各轮 VAD 累计的样本数。`SpeechSegment::start` 只在本轮内计数，
    /// reset 会清零，因此句段的绝对位置必须由这里补齐。
    base_samples: u64,
    /// 本次会话近期已定稿文本的尾部窗口，作为下一句的上下文提示传给支持 prompt 的引擎。
    recent_context: String,
    preview: Option<Preview>,
    /// 置位后不再预览，正在跑的预览立即中止，见 `AsrStreamHandle::finish`。
    preview_stop: Arc<CancellationFlag>,
    /// 实时会话专用：缩短最短人声门槛，并在向 Sherpa 离线引擎送句段前补短前导静音。
    is_realtime: bool,
}

/// 当前这句话的预览：VAD 还没切出句段时，隔一段时间把已说的部分整体识别一遍。
#[derive(Default)]
struct Preview {
    /// VAD 确认语音前的一小段前导音频，加上确认之后的全部音频。
    speech: Vec<f32>,
    /// 上次预览时 `speech` 的长度。
    previewed_samples: usize,
    last_cost: std::time::Duration,
    text: Option<String>,
    /// 这句话已经有预览被取走，结束时必须给出替换它的结果。
    shown: bool,
    /// 这句话上一次预览的原始输出。下一次预览和最终识别都拿它当草稿：同一句话多听了一点，
    /// 结果几乎都以它开头，模型一次前向就能验证好几个 token。
    draft: Option<String>,
}

impl Preview {
    /// VAD 要听到一小段语音才置位，这段开头靠保留的前导音频补回。
    const LEAD_SAMPLES: usize = SAMPLE_RATE as usize / 2;
    const MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(800);

    fn push(&mut self, window: &[f32], in_speech: bool) {
        self.speech.extend_from_slice(window);
        if !in_speech && self.speech.len() > Self::LEAD_SAMPLES {
            let excess = self.speech.len() - Self::LEAD_SAMPLES;
            self.speech.drain(..excess);
            self.previewed_samples = 0;
            self.draft = None;
        }
    }

    /// 预览占用的时间不超过新增音频时长的四分之一，识别变慢时自动拉长间隔。
    fn due(&self, in_speech: bool) -> bool {
        let interval = Self::MIN_INTERVAL.max(self.last_cost * 4);
        let fresh = self.speech.len().saturating_sub(self.previewed_samples);
        in_speech && fresh as f64 >= interval.as_secs_f64() * SAMPLE_RATE as f64
    }

    /// 最终结果为空（咳嗽、噪声被预览误认成了字）时不会有 final 去替换已显示的预览，
    /// 要用一条空预览把它清掉。
    ///
    /// 预览耗时随这句话的长度增长，新的一句从短音频重新开始，上一句的耗时不再适用；
    /// 留着它的话，一次被显卡争用拖慢的预览会把之后每句的预览间隔都拉长到几秒，说话时一直不出字。
    fn sentence_finished(&mut self, recognized: bool) {
        self.speech.clear();
        if self.speech.capacity() > Self::LEAD_SAMPLES * 8 {
            self.speech.shrink_to(Self::LEAD_SAMPLES * 4);
        }
        self.previewed_samples = 0;
        self.last_cost = std::time::Duration::ZERO;
        self.text = (self.shown && !recognized).then(String::new);
        self.shown = false;
        self.draft = None;
    }
}

/// 实时听写与字幕里，停顿这么久就算一句说完。模型包为整段文件识别配的停顿（1.2 秒）在实时场景下偏长，
/// 按句断开能让前面的句子说话时就定稿、松手后只剩最后一句；而短于 1 秒会把句中正常思考停顿切碎成孤立短段，
/// 导致识别模型在半截话末尾补句号/问号且丢失上下文（实测 1.0 秒兼顾断句完整度与响应速度）。
const REALTIME_MIN_SILENCE_SECONDS: f32 = 1.0;
/// 实时场景下最短人声时长上限：避免「好的」「确定」等短句被 Silero VAD 当噪声滤掉。
const REALTIME_MAX_MIN_SPEECH_SECONDS: f32 = 0.12;
/// 给 SenseVoice（sherpa 离线引擎）在句首和句尾各补一小段静音：
/// 句首避免直接撞上人声峰值导致吞首字；句尾补足 LFR（7 帧堆叠）与 CTC 输出窗口，避免说完立刻停导致丢尾字。
const REALTIME_LEAD_SILENCE_SAMPLES: usize = (SAMPLE_RATE as usize) * 160 / 1000;
const REALTIME_TRAIL_SILENCE_SAMPLES: usize = (SAMPLE_RATE as usize) * 320 / 1000;

fn pad_silence_for_sherpa(samples: &[f32]) -> Vec<f32> {
    let mut padded = Vec::with_capacity(
        REALTIME_LEAD_SILENCE_SAMPLES + samples.len() + REALTIME_TRAIL_SILENCE_SAMPLES,
    );
    padded.resize(REALTIME_LEAD_SILENCE_SAMPLES, 0.0);
    padded.extend_from_slice(samples);
    padded.resize(padded.len() + REALTIME_TRAIL_SILENCE_SAMPLES, 0.0);
    padded
}

/// 跨句段传递给本地识别模型的近期文本窗口上限（按字符数截断），保持术语与语境连贯同时控制提示长度。
const MAX_ROLLING_CONTEXT_CHARS: usize = 80;

impl OfflineVadSession {
    pub fn create_realtime(
        spec: &LocalModelSpec,
        customization: RequestCustomization,
    ) -> Result<Self, String> {
        let engine = OfflineEngine::create_realtime(spec, customization)?;
        let preview = engine.fast_enough_for_preview().then(Preview::default);
        let mut session = Self::with_engine(spec, engine, Some(REALTIME_MIN_SILENCE_SECONDS), true)?;
        session.preview = preview;
        Ok(session)
    }

    pub fn create_temporary(
        spec: &LocalModelSpec,
        customization: RequestCustomization,
    ) -> Result<Self, String> {
        Self::with_engine(spec, OfflineEngine::create_temporary(spec, customization)?, None, false)
    }

    /// 绑定随当前听写屏幕上下文刷新的动态热词槽位；仅对支持热词的引擎生效。
    pub fn set_dynamic_vocabulary(&mut self, vocab: Arc<Mutex<Vec<String>>>) {
        self.engine.dynamic_vocab = Some(vocab);
    }

    pub fn set_preview_stop(&mut self, stop: Arc<CancellationFlag>) {
        self.preview_stop = stop;
    }

    /// `max_silence`：断句停顿不超过它（实时场景用）；模型包配得更短时照模型包。
    fn with_engine(
        spec: &LocalModelSpec,
        engine: OfflineEngine,
        max_silence: Option<f32>,
        is_realtime: bool,
    ) -> Result<Self, String> {
        let packed_silence = float_param(&spec.params, "vadMinSilenceDuration", 0.6);
        let packed_speech = float_param(&spec.params, "vadMinSpeechDuration", 0.25);
        let window_size = int_param(&spec.params, "vadWindowSize", 512).max(1);
        let mut config = VadModelConfig::default();
        config.silero_vad = SileroVadModelConfig {
            model: Some(param_path(spec, "vadModel")?),
            threshold: float_param(&spec.params, "vadThreshold", 0.5),
            min_silence_duration: max_silence.map_or(packed_silence, |limit| packed_silence.min(limit)),
            min_speech_duration: if is_realtime {
                packed_speech.min(REALTIME_MAX_MIN_SPEECH_SECONDS)
            } else {
                packed_speech
            },
            window_size,
            max_speech_duration: float_param(&spec.params, "vadMaxSpeechDuration", 30.0),
        };
        config.sample_rate = SAMPLE_RATE;
        config.num_threads = 1;
        config.provider = Some("cpu".into());
        let vad = VoiceActivityDetector::create(&config, 120.0)
            .ok_or("创建 Silero VAD 失败；请检查 vadModel 参数")?;
        Ok(Self {
            engine,
            vad,
            window_size: window_size as usize,
            fed_samples: 0,
            base_samples: 0,
            recent_context: String::new(),
            preview: None,
            preview_stop: Arc::default(),
            is_realtime,
        })
    }

    /// 调用方可以传入任意长度的音频；这里负责切成 VAD 能正确处理的窗口。
    pub fn accept(
        &mut self,
        samples: &[f32],
        cancel: Option<&CancellationFlag>,
    ) -> Result<Vec<LocalSegment>, String> {
        // 必须按窗口大小小块喂入：单次传入过长音频会让 sherpa VAD 在语音确认前
        // 裁掉缓冲里的开头。实测 5.6s 音频，≤0.3s 的块识别完整，0.5s 的块丢失开头
        // 数字，整段一次性传入只剩一个语气词。
        let mut results = Vec::new();
        for window in samples.chunks(self.window_size) {
            check_cancel(cancel)?;
            self.vad.accept_waveform(window);
            self.fed_samples += window.len() as u64;
            results.extend(self.drain(cancel)?);
            self.update_preview(window, cancel)?;
        }
        Ok(results)
    }

    /// 当前这句话的最新预览；同一份只取得到一次。
    pub fn take_preview(&mut self) -> Option<String> {
        let preview = self.preview.as_mut()?;
        let text = preview.text.take()?;
        preview.shown = !text.is_empty();
        Some(text)
    }

    fn update_preview(
        &mut self,
        window: &[f32],
        cancel: Option<&CancellationFlag>,
    ) -> Result<(), String> {
        let Some(preview) = &mut self.preview else {
            return Ok(());
        };
        let in_speech = self.vad.detected();
        preview.push(window, in_speech);
        if !preview.due(in_speech) || self.preview_stop.load(Ordering::Acquire) {
            return Ok(());
        }
        check_cancel(cancel)?;
        let started = std::time::Instant::now();
        // 实时会话停止或取消时都会置位 `preview_stop`，所以预览中途只听它；被中止的预览没有结果，不是错误。
        let padded_preview = matches!(self.engine.recognizer, SegmentRecognizer::Sherpa(_))
            .then(|| pad_silence_for_sherpa(&preview.speech));
        let preview_input = padded_preview.as_deref().unwrap_or(&preview.speech);
        let recognized = self.engine.recognize_timed(
            preview_input,
            transcribe::RunMode::Realtime,
            &self.recent_context,
            preview.draft.as_deref(),
            Some(&self.preview_stop),
        );
        if self.preview_stop.load(Ordering::Acquire) {
            // 预览刚跑完时松手：顺手记下这份最新草稿，紧接着的最终识别还能直接复用它。
            if let Ok(Recognized { raw_text, .. }) = recognized {
                if !raw_text.is_empty() {
                    preview.draft = Some(raw_text);
                }
            }
            return Ok(());
        }
        let Recognized { text, raw_text, .. } = recognized?;
        preview.last_cost = started.elapsed();
        trace_recognition("localAsr.preview", preview.speech.len(), preview.last_cost);
        preview.previewed_samples = preview.speech.len();
        preview.draft = (!raw_text.is_empty()).then_some(raw_text);
        // 模型把每次输入都当成完整的话来收尾，而这句话其实还在说。
        let text = text.trim_end_matches(['。', '.']);
        if !text.is_empty() {
            preview.text = Some(text.to_string());
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        cancel: Option<&CancellationFlag>,
    ) -> Result<Vec<LocalSegment>, String> {
        self.flush_and_reset(cancel)
    }

    pub fn flush_and_reset(
        &mut self,
        cancel: Option<&CancellationFlag>,
    ) -> Result<Vec<LocalSegment>, String> {
        check_cancel(cancel)?;
        if self.is_realtime && self.fed_samples > 0 {
            // Silero VAD 按 512 采样窗口处理，收尾前补 2 帧静音把最后不足一窗的尾音推出缓冲。
            let pad = vec![0.0f32; self.window_size];
            self.vad.accept_waveform(&pad);
            self.vad.accept_waveform(&pad);
        }
        self.vad.flush();
        let results = self.drain(cancel)?;
        self.vad.reset();
        // reset 之后 SpeechSegment::start 重新从 0 计数，把本轮长度并入基准偏移。
        self.base_samples += self.fed_samples;
        self.fed_samples = 0;
        Ok(results)
    }

    fn drain(&mut self, cancel: Option<&CancellationFlag>) -> Result<Vec<LocalSegment>, String> {
        let mut results = Vec::new();
        while let Some(segment) = self.vad.front() {
            let started = std::time::Instant::now();
            // 切出的句段就是正在预览的那句话，上一次预览的输出是现成的草稿。
            let draft = self.preview.as_mut().and_then(|preview| preview.draft.take());
            let padded_segment = (self.is_realtime
                && matches!(self.engine.recognizer, SegmentRecognizer::Sherpa(_)))
            .then(|| pad_silence_for_sherpa(segment.samples()));
            let segment_input = padded_segment.as_deref().unwrap_or(segment.samples());
            let Recognized { text, timing, .. } = self.engine.recognize_timed(
                segment_input,
                self.engine.run_mode,
                &self.recent_context,
                draft.as_deref(),
                cancel,
            )?;
            trace_recognition("localAsr.segment", segment_input.len(), started.elapsed());
            if let Some(preview) = &mut self.preview {
                preview.sentence_finished(!text.is_empty());
            }
            if !text.is_empty() {
                append_rolling_context(&mut self.recent_context, &text, MAX_ROLLING_CONTEXT_CHARS);
                let start = self.base_samples + segment.start().max(0) as u64;
                let end = start + segment.n().max(0) as u64;
                let (begin_ms, end_ms) = (samples_to_ms(start), samples_to_ms(end));
                let words = match timing {
                    RecognizedTiming::None => Vec::new(),
                    RecognizedTiming::SherpaTokens(tokens) => {
                        words::words_from_tokens(&tokens, begin_ms, end_ms)
                    }
                    RecognizedTiming::TimedWords(timed) => {
                        words::words_from_timed_words(&timed, &text, begin_ms, end_ms)
                    }
                };
                results.push(LocalSegment {
                    text,
                    begin_ms,
                    end_ms,
                    words,
                });
            }
            drop(segment);
            self.vad.pop();
        }
        // 这里不能 reset：Silero VAD 依赖跨窗口的循环状态累积语音概率，语音刚起始
        // 时 detected() 仍为 false，此刻 reset 会清空模型状态与尚未成段的缓冲，使
        // detected() 永远无法置位、reset 每块反复触发，VAD 再也切不出任何句段。
        // 文件模式的缓冲增长由 file 模块的周期性 flush_and_reset 收口。
        Ok(results)
    }
}

/// 本地识别一次用了多久、识别了多长的音频；开发者追踪靠它区分「句末重识别慢」和「模型加载慢」。
fn trace_recognition(event: &str, samples: usize, cost: std::time::Duration) {
    crate::application::diagnostics::event(
        "debug",
        event,
        serde_json::json!({ "audioMs": samples_to_ms(samples as u64), "recognizeMs": cost.as_millis() as u64 }),
    );
}

// 保留原整段算法作识别质量与时间轴的独立回归参照。
#[cfg(test)]
fn recognize_file_segments(
    spec: &LocalModelSpec,
    samples: &[f32],
) -> Result<Vec<LocalSegment>, String> {
    let mut session = OfflineVadSession::create_temporary(spec, RequestCustomization::default())?;
    let mut results = Vec::new();
    for (index, chunk) in samples.chunks(SAMPLE_RATE as usize * 10).enumerate() {
        results.extend(session.accept(chunk, None)?);
        // 即使输入长时间没有静音，也每分钟强制收口一次，避免 sherpa VAD 的内部
        // 环形缓冲区随整段文件持续增长；边界处 flush 不丢样本，只多一个句段边界。
        if (index + 1) % 6 == 0 {
            results.extend(session.flush_and_reset(None)?);
        }
    }
    results.extend(session.finish(None)?);
    Ok(results)
}

fn append_rolling_context(buf: &mut String, segment_text: &str, max_chars: usize) {
    let text = segment_text.trim();
    if text.is_empty() || max_chars == 0 {
        return;
    }
    if buf.chars().last().is_some_and(|ch| ch.is_ascii_alphanumeric())
        && text.chars().next().is_some_and(|ch| ch.is_ascii_alphanumeric())
    {
        buf.push(' ');
    }
    buf.push_str(text);
    let total = buf.chars().count();
    if total > max_chars {
        if let Some((byte_idx, _)) = buf.char_indices().nth(total - max_chars) {
            buf.drain(..byte_idx);
        }
        // 若截断点落在一句话中间，尽量推进到前 20 字内的子句分隔符后，避免向 ASR 注入残词开头。
        let min_keep = max_chars / 2;
        if let Some(cut_after) = buf
            .char_indices()
            .take(20)
            .find_map(|(idx, ch)| {
                matches!(ch, '。' | '？' | '！' | '，' | '；' | '\n')
                    .then_some(idx + ch.len_utf8())
            })
        {
            let rest = buf[cut_after..].trim_start();
            if rest.chars().count() >= min_keep {
                let trim_offset = buf.len() - rest.len();
                buf.drain(..trim_offset);
            }
        }
    }
}

fn samples_to_ms(samples: u64) -> u64 {
    samples.saturating_mul(1_000) / SAMPLE_RATE as u64
}

fn ensure_ready(spec: &LocalModelSpec) -> Result<(), String> {
    let pack = ModelPackManifest {
        engine: spec.engine.clone(),
        files: spec.files.clone(),
        params: spec.params.clone(),
    };
    model_download::verify_pack(&spec.model_dir, &pack)
        .map_err(|error| format!("本地模型尚未就绪，请在「模型 › 本地模型」中下载或重新安装：{error}"))
}

fn param_path(spec: &LocalModelSpec, key: &str) -> Result<String, String> {
    let relative = spec
        .params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("模型包参数缺少 {key}"))?;
    let declared = spec
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect::<HashSet<_>>();
    if !declared.contains(relative) {
        return Err(format!("模型包参数 {key} 指向未声明文件：{relative}"));
    }
    let path = spec.model_dir.join(PathBuf::from(relative));
    Ok(path.to_string_lossy().into_owned())
}

fn string_param(value: &Value, key: &str, fallback: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_string()
}

fn bool_param(value: &Value, key: &str, fallback: bool) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(fallback)
}

fn int_param(value: &Value, key: &str, fallback: i32) -> i32 {
    value
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(fallback)
}

fn float_param(value: &Value, key: &str, fallback: f32) -> f32 {
    value
        .get(key)
        .and_then(Value::as_f64)
        .map(|value| value as f32)
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::super::plugin::ModelPackFileManifest;
    use super::*;

    /// 一次慢预览只拉长它所在这句话的预览间隔，下一句照常每 0.8 秒出字。
    #[test]
    fn slow_preview_does_not_slow_down_the_next_sentence() {
        let mut preview = Preview { last_cost: std::time::Duration::from_millis(2400), ..Default::default() };
        let second = vec![0.0; SAMPLE_RATE as usize];
        preview.push(&second, true);
        assert!(!preview.due(true), "同一句里按上次耗时拉长间隔");
        preview.sentence_finished(true);
        preview.push(&second, true);
        assert!(preview.due(true), "新的一句不受上一句的慢预览影响");
    }

    #[test]
    fn cancellation_while_waiting_for_recognizer_skips_decode_after_lock() {
        use std::sync::atomic::AtomicBool;
        let recognizer = Arc::new(Mutex::new(()));
        let cancel = Arc::new(CancellationFlag::new(false));
        let decoded = Arc::new(AtomicBool::new(false));
        let held = recognizer.lock().unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let task = {
            let recognizer = recognizer.clone();
            let cancel = cancel.clone();
            let decoded = decoded.clone();
            std::thread::spawn(move || {
                started_tx.send(()).unwrap();
                lock_recognizer(&recognizer, Some(&cancel)).map(|_guard| {
                    decoded.store(true, Ordering::Release);
                })
            })
        };
        started_rx.recv().unwrap();
        cancel.store(true, Ordering::Release);
        drop(held);
        assert_eq!(task.join().unwrap().unwrap_err(), "本地语音识别已取消");
        assert!(!decoded.load(Ordering::Acquire));
        assert!(
            lock_recognizer(&recognizer, None).is_ok(),
            "取消必须释放识别器锁"
        );
    }

    #[test]
    fn shown_preview_is_cleared_when_its_sentence_turns_out_empty() {
        let mut preview = Preview {
            shown: true,
            ..Default::default()
        };
        preview.sentence_finished(false);
        assert_eq!(preview.text.as_deref(), Some(""));
        // 有最终结果的句子由 final 替换预览，不需要再发清除。
        preview.shown = true;
        preview.sentence_finished(true);
        assert_eq!(preview.text, None);
    }

    #[test]
    fn rolling_context_keeps_tail_on_utf8_boundary_and_separates_ascii() {
        let mut buf = String::new();
        append_rolling_context(&mut buf, "  Qwen3 ", 16);
        append_rolling_context(&mut buf, "ASR模型", 16);
        assert_eq!(buf, "Qwen3 ASR模型");

        append_rolling_context(&mut buf, "本地语音识别跨段上下文测试", 10);
        assert_eq!(buf.chars().count(), 10);
        assert_eq!(buf, "语音识别跨段上下文测试".chars().skip(1).collect::<String>());

        let before = buf.clone();
        append_rolling_context(&mut buf, "   ", 10);
        assert_eq!(buf, before);

        let mut punctuated = String::new();
        append_rolling_context(
            &mut punctuated,
            "前面铺垫了一大段关于本地客户端架构的背景说明，然后进入正题：我想知道扩展插件能不能直接完成自动操作。",
            36,
        );
        assert!(punctuated.starts_with("然后进入正题"));
    }

    #[test]
    fn merge_prompt_context_combines_base_and_rolling_cleanly() {
        assert_eq!(transcribe::merge_prompt_context("", ""), None);
        assert_eq!(
            transcribe::merge_prompt_context("项目背景", ""),
            Some("项目背景".into())
        );
        assert_eq!(
            transcribe::merge_prompt_context("  ", "上一句上下文"),
            Some("上一句上下文".into())
        );
        assert_eq!(
            transcribe::merge_prompt_context("项目背景", "上一句上下文"),
            Some("项目背景\n上一句上下文".into())
        );
    }

    #[test]
    fn sherpa_silence_padding_covers_both_leading_and_trailing_windows() {
        let speech = vec![0.25f32; 320];
        let padded = pad_silence_for_sherpa(&speech);
        assert_eq!(
            padded.len(),
            REALTIME_LEAD_SILENCE_SAMPLES + speech.len() + REALTIME_TRAIL_SILENCE_SAMPLES
        );
        assert!(padded[..REALTIME_LEAD_SILENCE_SAMPLES].iter().all(|&s| s == 0.0));
        assert_eq!(
            &padded[REALTIME_LEAD_SILENCE_SAMPLES..REALTIME_LEAD_SILENCE_SAMPLES + speech.len()],
            speech.as_slice()
        );
        assert!(padded[REALTIME_LEAD_SILENCE_SAMPLES + speech.len()..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn rejects_params_that_reference_undeclared_files() {
        let spec = LocalModelSpec {
            manifest_version: "1.0.0".into(),
            plugin_id: "test".into(),
            provider_id: "test".into(),
            engine: "sherpa-onnx-online".into(),
            model_dir: PathBuf::from("models"),
            files: Vec::new(),
            params: serde_json::json!({ "encoder": "missing.onnx" }),
        };
        assert!(param_path(&spec, "encoder").is_err());
    }

    #[test]
    #[ignore = "需要 SAYIT_SHERPA_POC_DIR 指向官方 Paraformer 模型与 test.wav"]
    fn recognizes_official_paraformer_wave() {
        let model_dir = PathBuf::from(std::env::var("SAYIT_SHERPA_POC_DIR").unwrap());
        let spec = LocalModelSpec {
            manifest_version: "1.0.0".into(),
            plugin_id: "poc".into(),
            provider_id: "poc".into(),
            engine: "sherpa-onnx-online".into(),
            model_dir: model_dir.clone(),
            files: vec![
                ModelPackFileManifest {
                    path: "encoder.int8.onnx".into(),
                    sha256: "81a70226a8934e6ed92aa1d4fc486b428b5398e2f2619ed4897b7294cab90e9a"
                        .into(),
                    size_bytes: 165_462_184,
                    download: None,
                },
                ModelPackFileManifest {
                    path: "decoder.int8.onnx".into(),
                    sha256: "f3cca9f77bb9d93c8fcbfb63ae617b6b1ee96818df3aa3b151c40658fe38594f"
                        .into(),
                    size_bytes: 71_664_561,
                    download: None,
                },
                ModelPackFileManifest {
                    path: "tokens.txt".into(),
                    sha256: "59aba8873a2ed1e122c25fee421e25f283b63290efbde85c1f01a853d83cb6e6"
                        .into(),
                    size_bytes: 75_756,
                    download: None,
                },
            ],
            params: serde_json::json!({
                "encoder": "encoder.int8.onnx",
                "decoder": "decoder.int8.onnx",
                "tokens": "tokens.txt",
                "numThreads": 2
            }),
        };
        let wave_path = model_dir.join("test.wav");
        let wave = sherpa_onnx::Wave::read(wave_path.to_str().unwrap()).unwrap();
        let mut session = OnlineSession::create_realtime(&spec, None).unwrap();
        let mut text = String::new();
        for chunk in wave.samples().chunks(3_200) {
            let output = session.accept(chunk, None).unwrap();
            if let Some(partial) = output.partial {
                text = partial;
            }
            if let Some(final_text) = output.finals.last() {
                text = final_text.clone();
            }
        }
        if let Some(final_text) = session.finish(None).unwrap().finals.last() {
            text = final_text.clone();
        }
        assert!(!text.trim().is_empty(), "Paraformer PoC 应输出非空文本");
        println!("Paraformer PoC: {text}");
    }

    pub(super) fn sensevoice_spec() -> LocalModelSpec {
        let model_dir = PathBuf::from(std::env::var("SAYIT_SENSEVOICE_POC_DIR").unwrap());
        LocalModelSpec {
            manifest_version: "1.0.0".into(),
            plugin_id: "poc".into(),
            provider_id: "poc".into(),
            engine: "sherpa-onnx-offline".into(),
            model_dir: model_dir.clone(),
            files: vec![
                ModelPackFileManifest {
                    path: "model.int8.onnx".into(),
                    sha256: "12ca1a2ae7ecf3e0019ef2822307ee0b5cadc9196569e379b4c4026f8205276d"
                        .into(),
                    size_bytes: 237_115_547,
                    download: None,
                },
                ModelPackFileManifest {
                    path: "tokens.txt".into(),
                    sha256: "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc"
                        .into(),
                    size_bytes: 315_894,
                    download: None,
                },
                ModelPackFileManifest {
                    path: "silero_vad.onnx".into(),
                    sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6"
                        .into(),
                    size_bytes: 643_854,
                    download: None,
                },
            ],
            params: serde_json::json!({
                "model": "model.int8.onnx",
                "tokens": "tokens.txt",
                "vadModel": "silero_vad.onnx",
                "language": "auto",
                "useItn": true,
                "numThreads": 2
            }),
        }
    }

    #[test]
    #[ignore = "需要 SAYIT_SENSEVOICE_POC_DIR 指向官方 SenseVoice 模型与 test.wav"]
    fn recognizes_official_sensevoice_wave_and_vad_segment() {
        let spec = sensevoice_spec();
        let wave_path = spec.model_dir.join("test.wav");
        let wave = sherpa_onnx::Wave::read(wave_path.to_str().unwrap()).unwrap();
        let direct = OfflineEngine::create_temporary(&spec, RequestCustomization::default())
            .unwrap()
            .recognize(wave.samples(), None)
            .unwrap();
        assert!(
            !direct.trim().is_empty(),
            "SenseVoice 直接整句识别应输出文本"
        );
        let segments = recognize_file_segments(&spec, wave.samples()).unwrap();
        let segmented = joined(&segments);
        assert!(
            !segmented.trim().is_empty(),
            "SenseVoice VAD 分段识别应输出文本"
        );
        // 只断言"非空"会放过退化结果：历史上 VAD 丢掉开头、只切出一个语气词也算
        // 通过，因此要求分段结果与整句识别的长度相当。
        let expected_len = direct.trim().chars().count();
        assert!(
            segmented.trim().chars().count() * 2 >= expected_len,
            "VAD 分段结果明显短于整句识别，疑似丢弃语音：分段={segmented:?} 整句={direct:?}"
        );
        let wave_ms = samples_to_ms(wave.samples().len() as u64);
        assert_timeline(&segments, wave_ms);
        assert_word_timeline(&segments);

        // 实时听写按小块喂入，是 VAD 状态最容易被破坏的路径（drain 里误加 reset 会
        // 让这里一个句段都切不出来），必须与文件模式分开回归。
        let mut session =
            OfflineVadSession::create_temporary(&spec, RequestCustomization::default()).unwrap();
        let mut realtime = Vec::new();
        for chunk in wave.samples().chunks(1_600) {
            realtime.extend(session.accept(chunk, None).unwrap());
        }
        realtime.extend(session.finish(None).unwrap());
        let realtime = joined(&realtime);
        assert!(
            !realtime.trim().is_empty(),
            "SenseVoice 实时小块喂入应输出文本（VAD 未切出任何句段）"
        );
        assert!(
            realtime.trim().chars().count() * 2 >= expected_len,
            "实时小块识别结果明显偏短：实时={realtime:?} 整句={direct:?}"
        );

        let ten_minutes = SAMPLE_RATE as usize * 10 * 60;
        let repeats = ten_minutes.div_ceil(wave.samples().len());
        let mut long_audio = Vec::with_capacity(ten_minutes);
        for _ in 0..repeats {
            long_audio.extend_from_slice(wave.samples());
        }
        long_audio.truncate(ten_minutes);
        let long_segments = recognize_file_segments(&spec, &long_audio).unwrap();
        assert!(
            !joined(&long_segments).trim().is_empty(),
            "SenseVoice 十分钟音频分段识别应输出文本"
        );
        // 十分钟音频会多次触发 flush_and_reset，reset 后 SpeechSegment::start 重新从 0
        // 计数。若基准偏移没补齐，这里的时间轴会突然回退或整体压缩到前一分钟内。
        assert_timeline(&long_segments, samples_to_ms(long_audio.len() as u64));
        let last_begin = long_segments.last().unwrap().begin_ms;
        assert!(
            last_begin > 9 * 60 * 1_000,
            "十分钟音频的末句起点应接近尾部，实际 {last_begin}ms —— 疑似 reset 后基准偏移丢失"
        );
        println!("SenseVoice PoC: {segmented}");
        println!("SenseVoice 首句时间轴: {:?}", segments.first());
    }

    #[test]
    #[ignore = "需要 SAYIT_QWEN3_ASR_POC_DIR 指向 Qwen3-ASR 1.7B Q5 权重、silero_vad.onnx 与中文 test.wav"]
    fn recognizes_qwen3_asr_wave_with_punctuation_through_vad() {
        let model_dir = PathBuf::from(std::env::var("SAYIT_QWEN3_ASR_POC_DIR").unwrap());
        let spec = LocalModelSpec {
            manifest_version: "1.0.0".into(),
            plugin_id: "poc".into(),
            provider_id: "poc".into(),
            engine: "transcribe-cpp".into(),
            model_dir: model_dir.clone(),
            files: vec![
                ModelPackFileManifest {
                    path: "Qwen3-ASR-1.7B-Q5_K_M.gguf".into(),
                    sha256: "034c557fe92ff8fcd9a9c041cbdaad347be0a86a58d3a348f63cf3f0180879d0"
                        .into(),
                    size_bytes: 1_517_290_464,
                    download: None,
                },
                ModelPackFileManifest {
                    path: "silero_vad.onnx".into(),
                    sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6"
                        .into(),
                    size_bytes: 643_854,
                    download: None,
                },
            ],
            params: serde_json::json!({
                "model": "Qwen3-ASR-1.7B-Q5_K_M.gguf",
                "vadModel": "silero_vad.onnx"
            }),
        };
        let wave_path = model_dir.join("test.wav");
        let wave = sherpa_onnx::Wave::read(wave_path.to_str().unwrap()).unwrap();
        let direct = OfflineEngine::create_temporary(&spec, RequestCustomization::default())
            .unwrap()
            .recognize(wave.samples(), None)
            .unwrap();
        assert!(
            direct.contains(['，', '。', '？']),
            "Qwen3-ASR 应自带标点：{direct:?}"
        );
        let mut session =
            OfflineVadSession::create_realtime(&spec, RequestCustomization::default()).unwrap();
        let previewing = session.preview.is_some();
        let mut segments = Vec::new();
        let mut previews = Vec::new();
        for chunk in wave.samples().chunks(1_600) {
            segments.extend(session.accept(chunk, None).unwrap());
            previews.extend(session.take_preview());
        }
        segments.extend(session.finish(None).unwrap());
        let segmented = joined(&segments);
        assert!(
            segmented.chars().count() * 2 >= direct.chars().count(),
            "VAD 分段结果明显短于整段识别：分段={segmented:?} 整段={direct:?}"
        );
        assert_eq!(
            previewing,
            !previews.is_empty(),
            "有 GPU 时说话过程中应给出预览，纯 CPU 时不应预览"
        );
        println!("预览: {previews:#?}");
        println!("Qwen3-ASR 整段: {direct}\nQwen3-ASR 分段: {segmented}");
    }

    #[test]
    #[ignore = "需要 SAYIT_COHERE_ASR_POC_DIR 指向 Cohere Transcribe 2 权重、silero_vad.onnx 与中文 test.wav"]
    fn recognizes_cohere_transcribe_2_with_word_timestamps_through_vad() {
        let model_dir = PathBuf::from(std::env::var("SAYIT_COHERE_ASR_POC_DIR").unwrap());
        let descriptor = std::env::var("SAYIT_COHERE_ASR_DESCRIPTOR")
            .unwrap_or_else(|_| "model-packs/cohere-transcribe-2.0-nano-q8.json".into());
        let value: Value =
            serde_json::from_slice(&std::fs::read(&descriptor).unwrap()).unwrap();
        let manifest: crate::providers::plugin::PluginManifest =
            serde_json::from_value(value["manifest"].clone()).unwrap();
        let pack = manifest.model_pack.unwrap();
        let spec = LocalModelSpec {
            manifest_version: manifest.version,
            plugin_id: manifest.id,
            provider_id: manifest.provider.id,
            engine: pack.engine,
            model_dir: model_dir.clone(),
            files: pack.files,
            params: pack.params,
        };
        let wave_path = model_dir.join("test.wav");
        let wave = sherpa_onnx::Wave::read(wave_path.to_str().unwrap()).unwrap();
        let segments = recognize_file_segments(&spec, wave.samples()).unwrap();
        let text = joined(&segments);
        assert!(
            !text.trim().is_empty(),
            "Cohere Transcribe 2 文件分段识别应输出文本"
        );
        assert_timeline(&segments, samples_to_ms(wave.samples().len() as u64));
        assert_word_timeline(&segments);
        let word_count: usize = segments.iter().map(|s| s.words.len()).sum();
        assert!(
            word_count >= 5,
            "Cohere Transcribe 2 中文在 auto 模式下也应自动拆出逐字时间戳，实际 {word_count} 词：{segments:?}"
        );
        // 实时模式默认 clean 且不产出词级时间，带预览。
        let mut session =
            OfflineVadSession::create_realtime(&spec, RequestCustomization::default()).unwrap();
        let mut realtime = Vec::new();
        for chunk in wave.samples().chunks(1_600) {
            realtime.extend(session.accept(chunk, None).unwrap());
        }
        realtime.extend(session.finish(None).unwrap());
        assert!(!joined(&realtime).trim().is_empty(), "实时模式应输出文本");
        assert!(
            realtime.iter().all(|s| s.words.is_empty()),
            "实时模式应跳过词级时间戳以节省耗时"
        );
    }

    fn joined(segments: &[LocalSegment]) -> String {
        segments
            .iter()
            .map(|item| item.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 句段时间轴必须单调、不重叠，且落在音频时长内。
    fn assert_timeline(segments: &[LocalSegment], total_ms: u64) {
        assert!(!segments.is_empty(), "应至少切出一个句段");
        let mut previous_end = 0;
        for segment in segments {
            assert!(
                segment.begin_ms < segment.end_ms,
                "句段起止时间非法：{segment:?}"
            );
            assert!(
                segment.begin_ms >= previous_end,
                "句段时间轴回退或重叠：{segment:?} 上一句结束于 {previous_end}ms"
            );
            assert!(
                segment.end_ms <= total_ms + 1_000,
                "句段超出音频时长 {total_ms}ms：{segment:?}"
            );
            previous_end = segment.end_ms;
        }
    }

    /// sherpa 句段带逐字时间，且每个字落在句段内、按时间先后排列。
    fn assert_word_timeline(segments: &[LocalSegment]) {
        for segment in segments {
            assert!(!segment.words.is_empty(), "句段缺逐字时间：{segment:?}");
            let mut previous = segment.begin_ms;
            for word in &segment.words {
                assert!(
                    word.begin_ms >= previous && word.begin_ms <= word.end_ms && word.end_ms <= segment.end_ms,
                    "逐字时间越界或回退：{word:?} 所在句段 {}..{}",
                    segment.begin_ms,
                    segment.end_ms
                );
                previous = word.begin_ms;
            }
        }
    }
}
