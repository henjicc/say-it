use crate::cancellation::CancellationFlag;
use serde_json::Value;
use sherpa_onnx::{OnlineRecognizer, OnlineRecognizerConfig};
use std::sync::{atomic::Ordering, Arc, Mutex, MutexGuard};
pub(super) const SAMPLE_RATE: i32 = 16_000;

#[derive(Default)]
pub struct LocalAsrOutput {
    pub partial: Option<String>,
    pub finals: Vec<String>,
}

pub struct OnlineSession {
    // 流先析构，最后一个会话释放时识别器仍然有效。
    stream: sherpa_onnx::OnlineStream,
    recognizer: Arc<Mutex<OnlineRecognizer>>,
    last_partial: String,
}

impl OnlineSession {
    pub(crate) fn from_recognizer(
        recognizer: Arc<Mutex<OnlineRecognizer>>,
        cancel: Option<&CancellationFlag>,
    ) -> Result<Self, String> {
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

pub(super) fn check_cancel(cancel: Option<&CancellationFlag>) -> Result<(), String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        Err("本地语音识别已取消".into())
    } else {
        Ok(())
    }
}

pub(super) fn lock_recognizer<'a, T>(
    recognizer: &'a Mutex<T>,
    cancel: Option<&CancellationFlag>,
) -> Result<MutexGuard<'a, T>, String> {
    let guard = recognizer.lock().map_err(|_| "本地识别器锁失败")?;
    // 等待另一个实时句段时，停止或超时可能已经取消了本次会话。
    check_cancel(cancel)?;
    Ok(guard)
}

pub(crate) fn paraformer_config(
    encoder: String,
    decoder: String,
    tokens: String,
    params: &Value,
) -> OnlineRecognizerConfig {
    let mut config = OnlineRecognizerConfig::default();
    config.model_config.paraformer.encoder = Some(encoder);
    config.model_config.paraformer.decoder = Some(decoder);
    config.model_config.tokens = Some(tokens);
    config.model_config.num_threads = int_param(params, "numThreads", 2);
    config.model_config.provider = Some("cpu".into());
    config.decoding_method = Some(string_param(params, "decodingMethod", "greedy_search"));
    config.enable_endpoint = true;
    config.rule1_min_trailing_silence = float_param(params, "rule1MinTrailingSilence", 2.4);
    config.rule2_min_trailing_silence = float_param(params, "rule2MinTrailingSilence", 1.2);
    config.rule3_min_utterance_length = float_param(params, "rule3MinUtteranceLength", 20.0);
    config
}

pub(super) fn string_param(value: &Value, key: &str, fallback: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_string()
}

pub(super) fn int_param(value: &Value, key: &str, fallback: i32) -> i32 {
    value
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(fallback)
}

pub(super) fn float_param(value: &Value, key: &str, fallback: f32) -> f32 {
    value
        .get(key)
        .and_then(Value::as_f64)
        .map(|value| value as f32)
        .unwrap_or(fallback)
}
