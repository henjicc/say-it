//! 智能助手语音播报（TTS）能力层。
//!
//! 统一通过 `@henjicc/ai-sdk` 轻量 `speech-synthesis` 能力调用 DeepSeek、阿里云百炼、火山引擎，
//! 不耦合到浮窗或会话逻辑，后续扩展新厂商只需在 `TtsBackend` 与 `resolve_tts_backend` 增加映射。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::providers::credential_store::CredentialStoreHandle;
use crate::providers::sdk_runtime::online::synthesize_sdk_speech;
use crate::providers::ProviderProfile;

const DEEPSEEK_DEFAULT_VOICE_ID: &str = "stella";
const BAILIAN_DEFAULT_VOICE_ID: &str = "Cherry";
const TTS_PCM_SAMPLE_RATE: u32 = 24_000;
/// DeepSeek TTS 单次请求计费字符上限为 10,000（汉字算 2，其余算 1）；留 500 余量避免越界。
const DEEPSEEK_MAX_BILLING_CHARS: usize = 9_500;
/// 百炼 / 火山单次播报最大字符截断，避免长回答超过服务端限制或单次音频响应上限。
const STANDARD_MAX_SPOKEN_CHARS: usize = 1_000;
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

fn has_non_empty_key(profile: &ProviderProfile, field: &str) -> bool {
    profile
        .config
        .get(field)
        .and_then(|value| value.as_str())
        .is_some_and(|value| !value.trim().is_empty())
}

#[derive(Clone, Debug)]
pub(crate) enum TtsBackend {
    DeepSeek {
        profile: ProviderProfile,
        custom_base_url: Option<String>,
        voice_id: String,
    },
    Bailian {
        profile: ProviderProfile,
        voice_id: String,
    },
    Volcengine {
        profile: ProviderProfile,
    },
}

/// 根据当前智能助手所选的大模型供应商自动解析配套的 TTS 能力；无配套能力或缺少对应密钥时返回 `None`。
pub(crate) fn resolve_tts_backend(profile: &ProviderProfile) -> Option<TtsBackend> {
    match profile.kind.as_str() {
        "llm:deepseek" => {
            if !has_non_empty_key(profile, "apiKey") {
                return None;
            }
            let custom_base_url = profile
                .config
                .get("endpoint")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|value| value.starts_with("https://") || is_loopback_http(value))
                .map(|value| value.trim_end_matches('/').trim_end_matches("/v1").to_string());
            Some(TtsBackend::DeepSeek {
                profile: profile.clone(),
                custom_base_url,
                voice_id: DEEPSEEK_DEFAULT_VOICE_ID.to_string(),
            })
        }
        "sdk:bailian" => {
            if !has_non_empty_key(profile, "apiKey") {
                return None;
            }
            Some(TtsBackend::Bailian {
                profile: profile.clone(),
                voice_id: BAILIAN_DEFAULT_VOICE_ID.to_string(),
            })
        }
        "sdk:volcengine" => {
            // 火山 TTS 走豆包语音密钥（`apiKey`），仅配置方舟密钥（`arkApiKey`）时不可用。
            if !has_non_empty_key(profile, "apiKey") {
                return None;
            }
            Some(TtsBackend::Volcengine {
                profile: profile.clone(),
            })
        }
        _ => None,
    }
}

/// 合成并播放整段回答；支持 `cancellation` 随时打断。
pub(crate) async fn speak_answer(
    backend: TtsBackend,
    credentials: CredentialStoreHandle,
    text: &str,
    cancellation: CancellationToken,
) -> Result<(), String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("没有可朗读的内容".into());
    }
    let (bytes, media_type) = match backend {
        TtsBackend::DeepSeek {
            profile,
            custom_base_url,
            voice_id,
        } => {
            let spoken = truncate_deepseek_billing_chars(trimmed, DEEPSEEK_MAX_BILLING_CHARS);
            if spoken.is_empty() {
                return Err("没有可朗读的内容".into());
            }
            let capability_options = custom_base_url
                .as_ref()
                .map(|base| json!({ "deepseekSpeechSynthesis": { "baseUrl": base } }));
            synthesize_sdk_speech(
                profile,
                credentials,
                "deepseek-speech-synthesis",
                "deepseek.speech-synthesis.deepseek-tts",
                json!({
                    "text": spoken,
                    "voice": voice_id,
                    "format": "wav",
                    "options": { "filterMarkdown": true }
                }),
                capability_options,
                custom_base_url,
                cancellation.clone(),
                TTS_REQUEST_TIMEOUT,
            )
            .await?
        }
        TtsBackend::Bailian { profile, voice_id } => {
            let spoken = sanitize_markdown_for_speech(trimmed, STANDARD_MAX_SPOKEN_CHARS);
            if spoken.is_empty() {
                return Err("没有可朗读的内容".into());
            }
            synthesize_sdk_speech(
                profile,
                credentials,
                "bailian-speech-synthesis",
                "bailian.speech-synthesis.qwen3-tts-flash",
                json!({
                    "text": spoken,
                    "voice": voice_id,
                    "format": "wav",
                    "options": { "sampleRate": TTS_PCM_SAMPLE_RATE }
                }),
                None,
                None,
                cancellation.clone(),
                TTS_REQUEST_TIMEOUT,
            )
            .await?
        }
        TtsBackend::Volcengine { profile } => {
            let spoken = sanitize_markdown_for_speech(trimmed, STANDARD_MAX_SPOKEN_CHARS);
            if spoken.is_empty() {
                return Err("没有可朗读的内容".into());
            }
            synthesize_sdk_speech(
                profile,
                credentials,
                "volcengine-speech-synthesis",
                "volcengine.speech-synthesis.seed-tts-3.0",
                json!({
                    "text": spoken,
                    "format": "pcm",
                    "options": { "sampleRate": TTS_PCM_SAMPLE_RATE }
                }),
                None,
                None,
                cancellation.clone(),
                TTS_REQUEST_TIMEOUT,
            )
            .await?
        }
    };
    if cancellation.is_cancelled() || bytes.is_empty() {
        return Ok(());
    }
    let (samples, sample_rate) = if media_type == "audio/pcm" {
        (decode_pcm16_raw_mono(&bytes), TTS_PCM_SAMPLE_RATE)
    } else {
        decode_pcm16_wav_mono(&bytes)
            .ok_or_else(|| "语音播报返回了无法解析的 WAV 音频".to_string())?
    };
    if samples.is_empty() {
        return Ok(());
    }
    tokio::task::spawn_blocking(move || play_mono_samples(samples, sample_rate, cancellation))
        .await
        .map_err(|error| format!("语音播报线程异常：{error}"))?
}

/// 将 Markdown 回答清理成自然朗读文本（供无服务端 Markdown 过滤的百炼/火山 TTS 使用）。
pub(crate) fn sanitize_markdown_for_speech(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max_chars * 3));
    let mut in_code_fence = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence || trimmed.is_empty() {
            continue;
        }
        // 循环去掉行首嵌套的引用 `>`、标题 `#` 与空白，再去掉无序列表前缀 `- ` / `* `。
        let mut stripped = trimmed;
        loop {
            let next = stripped.trim_start_matches(['>', '#', ' ', '\t']);
            if next.len() == stripped.len() {
                break;
            }
            stripped = next;
        }
        let stripped = stripped
            .strip_prefix("- ")
            .or_else(|| stripped.strip_prefix("* "))
            .unwrap_or(stripped);
        let cleaned = strip_markdown_links(stripped)
            .replace("**", "")
            .replace('`', "");
        let cleaned = cleaned.trim();
        if !cleaned.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(cleaned);
        }
    }
    out.chars().take(max_chars).collect()
}

/// 将 Markdown 链接 `[标题](https://...)` 还原为可见标题（图片 `![alt](url)` 同样只保留 alt），避免朗读 URL。
fn strip_markdown_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open_bracket) = rest.find('[') {
        let is_image = open_bracket > 0 && rest.as_bytes()[open_bracket - 1] == b'!';
        let after_open = &rest[open_bracket + 1..];
        let Some(close_bracket) = after_open.find("](") else {
            out.push_str(&rest[..open_bracket + 1]);
            rest = after_open;
            continue;
        };
        let label = &after_open[..close_bracket];
        let after_url_open = &after_open[close_bracket + 2..];
        let Some(close_paren) = after_url_open.find(')') else {
            out.push_str(&rest[..open_bracket + 1]);
            rest = after_open;
            continue;
        };
        let prefix_end = if is_image { open_bracket - 1 } else { open_bracket };
        out.push_str(&rest[..prefix_end]);
        out.push_str(label);
        rest = &after_url_open[close_paren + 1..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn decode_pcm16_raw_mono(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(2)
        .map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0)
        .collect()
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
    fn resolves_tts_backends_for_deepseek_bailian_and_volcengine_speech_key() {
        let mut bailian = crate::providers::bailian_profile();
        assert!(resolve_tts_backend(&bailian).is_none());
        bailian.config["apiKey"] = json!("sk-bailian");
        assert!(matches!(resolve_tts_backend(&bailian), Some(TtsBackend::Bailian { .. })));

        let mut volc = crate::providers::volcengine_profile();
        volc.config["arkApiKey"] = json!("ark-only");
        assert!(
            resolve_tts_backend(&volc).is_none(),
            "只填方舟密钥、未填豆包语音密钥时不应启用火山 TTS"
        );
        volc.config["apiKey"] = json!("speech-key");
        assert!(matches!(resolve_tts_backend(&volc), Some(TtsBackend::Volcengine { .. })));
    }

    #[test]
    fn sanitizes_markdown_and_decodes_raw_pcm16() {
        let cleaned = sanitize_markdown_for_speech(
            "## 标题\n> ## 引用内标题\n- **重点** `code` 参考[官方文档](https://example.com/a/b)\n```rs\nlet x = 1;\n```\n结尾",
            200,
        );
        assert_eq!(cleaned, "标题\n引用内标题\n重点 code 参考官方文档\n结尾");

        let mut pcm = Vec::new();
        pcm.extend_from_slice(&16384i16.to_le_bytes());
        pcm.extend_from_slice(&(-16384i16).to_le_bytes());
        let samples = decode_pcm16_raw_mono(&pcm);
        assert_eq!(samples.len(), 2);
        assert!((samples[0] - 0.5).abs() < 0.001);
        assert!((samples[1] + 0.5).abs() < 0.001);
    }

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
