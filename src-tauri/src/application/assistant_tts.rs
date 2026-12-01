//! 语音助手语音播报（TTS）能力层。
//!
//! 按能力解耦设计：当前实现 DeepSeek `/v1/tools/tts`（服务端自动过滤 Markdown 并返回 16-bit PCM WAV），
//! 后续接入其他厂商 TTS 只需扩展 `TtsBackend` 并在 `resolve_tts_backend` 中映射，不耦合到浮窗或会话逻辑。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::providers::{llm_api_key_field, ProviderProfile};

const DEEPSEEK_DEFAULT_BASE_URL: &str = "https://api.deepseek.com";
const DEEPSEEK_DEFAULT_VOICE_ID: &str = "stella";
/// DeepSeek TTS 单次请求计费字符上限为 10,000（汉字算 2，其余算 1）；留 500 余量避免越界。
const DEEPSEEK_MAX_BILLING_CHARS: usize = 9_500;
const TTS_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const TTS_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

fn is_loopback_http(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "http" {
        return false;
    }
    matches!(
        parsed.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    )
}

#[derive(Clone, Debug)]
pub(crate) enum TtsBackend {
    DeepSeek {
        api_key: String,
        base_url: String,
        voice_id: String,
    },
}

/// 根据当前语音助手所选的大模型供应商自动解析配套的 TTS 能力；无配套能力时返回 `None`。
pub(crate) fn resolve_tts_backend(profile: &ProviderProfile) -> Option<TtsBackend> {
    if profile.kind != "llm:deepseek" {
        return None;
    }
    let key_field = llm_api_key_field(profile);
    let api_key = profile
        .config
        .get(&key_field)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_string();
    let base_url = profile
        .config
        .get("endpoint")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| value.starts_with("https://") || is_loopback_http(value))
        .map(|value| value.trim_end_matches('/').trim_end_matches("/v1").to_string())
        .unwrap_or_else(|| DEEPSEEK_DEFAULT_BASE_URL.to_string());
    Some(TtsBackend::DeepSeek {
        api_key,
        base_url,
        voice_id: DEEPSEEK_DEFAULT_VOICE_ID.to_string(),
    })
}

/// 合成并播放整段回答；支持 `cancellation` 随时打断。
pub(crate) async fn speak_answer(
    backend: TtsBackend,
    text: &str,
    cancellation: CancellationToken,
) -> Result<(), String> {
    let spoken = truncate_deepseek_billing_chars(text.trim(), DEEPSEEK_MAX_BILLING_CHARS);
    if spoken.is_empty() {
        return Err("没有可朗读的内容".into());
    }
    let wav_bytes = match backend {
        TtsBackend::DeepSeek {
            api_key,
            base_url,
            voice_id,
        } => fetch_deepseek_tts(&base_url, &api_key, &voice_id, &spoken, &cancellation).await?,
    };
    if cancellation.is_cancelled() {
        return Ok(());
    }
    let (samples, sample_rate) = decode_pcm16_wav_mono(&wav_bytes)
        .ok_or_else(|| "语音播报返回了无法解析的 WAV 音频".to_string())?;
    tokio::task::spawn_blocking(move || play_mono_samples(samples, sample_rate, cancellation))
        .await
        .map_err(|error| format!("语音播报线程异常：{error}"))?
}

async fn fetch_deepseek_tts(
    base_url: &str,
    api_key: &str,
    voice_id: &str,
    text: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<u8>, String> {
    let url = format!("{}/v1/tools/tts", base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .connect_timeout(TTS_CONNECT_TIMEOUT)
        .timeout(TTS_REQUEST_TIMEOUT)
        .build()
        .map_err(|error| format!("初始化语音播报客户端失败：{error}"))?;
    let request = client
        .post(&url)
        .bearer_auth(api_key)
        .json(&json!({
            "text": text,
            "voice_id": voice_id,
        }))
        .send();
    let response = tokio::select! {
        _ = cancellation.cancelled() => return Ok(Vec::new()),
        res = request => res.map_err(|error| format!("语音播报请求失败：{error}"))?,
    };
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        let brief: String = body.chars().take(180).collect();
        return Err(format!("语音播报接口返回 {status}：{brief}"));
    }
    let bytes = tokio::select! {
        _ = cancellation.cancelled() => return Ok(Vec::new()),
        res = response.bytes() => res.map_err(|error| format!("读取语音播报音频失败：{error}"))?,
    };
    Ok(bytes.to_vec())
}

/// 按 DeepSeek TTS 计费规则（汉字按 2 计，其余按 1 计）安全截断文本。
pub(crate) fn truncate_deepseek_billing_chars(text: &str, max_billing: usize) -> String {
    let mut used = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        let weight = if is_cjk(ch) { 2 } else { 1 };
        if used + weight > max_billing {
            break;
        }
        used += weight;
        out.push(ch);
    }
    out
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2A6DF
            | 0x2A700..=0x2B73F
            | 0x2B740..=0x2B81F
            | 0x2B820..=0x2CEAF
    )
}

/// 解析 16-bit PCM WAV（兼容标准 WAV 与流式 WAV 的 `0` / `0xFFFFFFFF` 未知长度 data 块）。
pub(crate) fn decode_pcm16_wav_mono(bytes: &[u8]) -> Option<(Vec<f32>, u32)> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let (mut format, mut pos) = (None, 12usize);
    while pos + 8 <= bytes.len() {
        let raw_size = u32_at(pos + 4);
        let body = pos + 8;
        let chunk_id = &bytes[pos..pos + 4];
        if chunk_id == b"data" {
            let (tag, channels, rate, bits) = format?;
            if tag != 1 || bits != 16 || channels == 0 || rate == 0 {
                return None;
            }
            let end = if raw_size == 0 || raw_size == u32::MAX {
                bytes.len()
            } else {
                body.checked_add(raw_size as usize)?.min(bytes.len())
            };
            let channels = channels as usize;
            let samples: Vec<f32> = bytes[body..end]
                .chunks_exact(2 * channels)
                .map(|frame| {
                    frame
                        .chunks_exact(2)
                        .map(|s| i16::from_le_bytes([s[0], s[1]]) as f32)
                        .sum::<f32>()
                        / (channels as f32 * 32768.0)
                })
                .collect();
            return Some((samples, rate));
        }
        let size = raw_size as usize;
        let end = body.checked_add(size)?.min(bytes.len());
        if chunk_id == b"fmt " && size >= 16 && end >= body + 16 {
            format = Some((u16_at(body), u16_at(body + 2), u32_at(body + 4), u16_at(body + 14)));
        }
        pos = end.saturating_add(size & 1);
    }
    None
}

fn resample_linear(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if src_rate == dst_rate || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((samples.len() as f64) / ratio).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for idx in 0..out_len {
        let pos = idx as f64 * ratio;
        let left = (pos.floor() as usize).min(samples.len() - 1);
        let right = (left + 1).min(samples.len() - 1);
        let frac = (pos - left as f64) as f32;
        out.push(samples[left] + (samples[right] - samples[left]) * frac);
    }
    out
}

fn play_mono_samples(
    samples: Vec<f32>,
    sample_rate: u32,
    cancellation: CancellationToken,
) -> Result<(), String> {
    if samples.is_empty() || cancellation.is_cancelled() {
        return Ok(());
    }
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "未找到可用的音频输出设备".to_string())?;
    let supported = device
        .default_output_config()
        .map_err(|error| format!("读取默认音频输出配置失败：{error}"))?;
    let stream_config: cpal::StreamConfig = supported.clone().into();
    let channels = stream_config.channels.max(1) as usize;
    let resampled = resample_linear(&samples, sample_rate, stream_config.sample_rate.0);
    let state = Arc::new(Mutex::new((resampled, 0usize)));

    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => build_output_stream::<f32>(&device, &stream_config, channels, state.clone()),
        cpal::SampleFormat::I16 => build_output_stream::<i16>(&device, &stream_config, channels, state.clone()),
        cpal::SampleFormat::U16 => build_output_stream::<u16>(&device, &stream_config, channels, state.clone()),
        other => return Err(format!("不支持的音频输出采样格式：{other:?}")),
    }?;
    stream
        .play()
        .map_err(|error| format!("启动语音播报输出流失败：{error}"))?;

    loop {
        if cancellation.is_cancelled() {
            break;
        }
        let finished = state
            .lock()
            .map(|guard| guard.1 >= guard.0.len())
            .unwrap_or(true);
        if finished {
            // 留一小段尾音让硬件缓冲区把最后一帧播完。
            std::thread::sleep(Duration::from_millis(120));
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    drop(stream);
    Ok(())
}

fn build_output_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    state: Arc<Mutex<(Vec<f32>, usize)>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                let mut guard = match state.lock() {
                    Ok(guard) => guard,
                    Err(_) => {
                        output.fill(T::EQUILIBRIUM);
                        return;
                    }
                };
                let (ref buf, ref mut cursor) = *guard;
                for frame in output.chunks_mut(channels) {
                    let sample = if *cursor < buf.len() {
                        let s = buf[*cursor];
                        *cursor += 1;
                        T::from_sample(s)
                    } else {
                        T::EQUILIBRIUM
                    };
                    for slot in frame {
                        *slot = sample;
                    }
                }
            },
            |error| crate::dlog!("[assistant-tts] 输出流异常：{error}"),
            None,
        )
        .map_err(|error| format!("创建语音播报输出流失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_using_deepseek_han_double_weight() {
        let s = truncate_deepseek_billing_chars("你好abc", 5);
        assert_eq!(s, "你好a");
        assert_eq!(truncate_deepseek_billing_chars("中文", 3), "中");
    }

    #[test]
    fn decodes_streaming_wav_with_unknown_data_size() {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&u32::MAX.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&24000u32.to_le_bytes());
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&u32::MAX.to_le_bytes());
        wav.extend_from_slice(&16384i16.to_le_bytes());
        wav.extend_from_slice(&(-16384i16).to_le_bytes());
        let (samples, rate) = decode_pcm16_wav_mono(&wav).expect("应能解析流式 WAV");
        assert_eq!(rate, 24000);
        assert_eq!(samples.len(), 2);
        assert!((samples[0] - 0.5).abs() < 0.001);
        assert!((samples[1] + 0.5).abs() < 0.001);
    }
}
