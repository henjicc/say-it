//! 跨平台流式 PCM16 音频播放器（用于同声传译译音实时输出到虚拟声卡、耳机或扬声器）。
//!
//! 接收任意采样率（如百炼实时同传的 24 kHz）单声道 16-bit LE PCM 字节块，
//! 线性重采样到目标播放设备的原生采样率与声道数，经有界环形缓冲持续送入 `cpal` 输出流。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};

/// 最多缓冲 6 秒目标采样率单声道采样；超出时丢弃最旧样本，避免网络抖动造成不可控累计延迟。
const MAX_BUFFER_SECONDS: usize = 6;

#[derive(Default)]
struct ResampleRing {
    samples: VecDeque<f32>,
    max_samples: usize,
}

impl ResampleRing {
    fn new(output_sample_rate: u32) -> Self {
        Self {
            samples: VecDeque::with_capacity(output_sample_rate as usize),
            max_samples: (output_sample_rate as usize).saturating_mul(MAX_BUFFER_SECONDS).max(4096),
        }
    }

    fn push_f32_slice(&mut self, slice: &[f32]) {
        if slice.is_empty() {
            return;
        }
        if slice.len() >= self.max_samples {
            self.samples.clear();
            let start = slice.len() - self.max_samples;
            self.samples.extend(&slice[start..]);
            return;
        }
        let total = self.samples.len() + slice.len();
        if total > self.max_samples {
            let drop_count = total - self.max_samples;
            self.samples.drain(..drop_count);
        }
        self.samples.extend(slice);
    }

    fn pop_sample(&mut self) -> f32 {
        self.samples.pop_front().unwrap_or(0.0)
    }

    fn clear(&mut self) {
        self.samples.clear();
    }
}

pub(crate) fn linear_resample_mono(
    input: &[f32],
    input_rate: u32,
    output_rate: u32,
) -> Vec<f32> {
    if input.is_empty() || input_rate == 0 || output_rate == 0 {
        return Vec::new();
    }
    if input_rate == output_rate {
        return input.to_vec();
    }
    if input.len() == 1 {
        let out_len = ((output_rate as u64) / input_rate as u64).max(1) as usize;
        return vec![input[0]; out_len];
    }
    let ratio = input_rate as f64 / output_rate as f64;
    let out_len = ((input.len() as f64 / ratio).round() as usize).max(1);
    let mut output = Vec::with_capacity(out_len);
    let last = input.len() - 1;
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = (pos.floor() as usize).min(last);
        let next = (idx + 1).min(last);
        let frac = (pos - idx as f64).clamp(0.0, 1.0) as f32;
        let value = input[idx] * (1.0 - frac) + input[next] * frac;
        output.push(value);
    }
    output
}

pub(crate) struct StreamingAudioPlayer {
    _stream: Stream,
    ring: Arc<Mutex<ResampleRing>>,
    output_sample_rate: u32,
    channels: usize,
    sample_format_label: &'static str,
    device_name: String,
}

impl StreamingAudioPlayer {
    /// 启动前轻量校验目标播放设备是否存在，避免跨线程传递 `!Send` 的 `cpal::Stream`。
    /// 返回 `Ok(None)` 表示使用系统默认播放设备，`Ok(Some(name))` 表示已校验通过的指定设备名。
    pub(crate) fn validate_device(device_name: Option<&str>) -> Result<Option<String>, String> {
        let host = cpal::default_host();
        let wanted = device_name
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != "default");
        if let Some(target_name) = wanted {
            host.output_devices()
                .map_err(|error| format!("枚举播放设备失败：{error}"))?
                .find(|candidate| candidate.name().ok().as_deref() == Some(target_name))
                .ok_or_else(|| {
                    format!("未找到指定的播放设备「{target_name}」，请检查设备连接或重新选择。")
                })?;
            Ok(Some(target_name.to_string()))
        } else {
            host.default_output_device()
                .ok_or_else(|| "当前系统没有可用的默认播放设备。".to_string())?;
            Ok(None)
        }
    }

    /// 打开指定名称的播放设备；`device_name` 为 `None`、空串或 `"default"` 时使用系统默认播放设备。
    pub(crate) fn open(device_name: Option<&str>) -> Result<Self, String> {
        let host = cpal::default_host();
        let wanted = device_name
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != "default");

        let device = if let Some(target_name) = wanted {
            host.output_devices()
                .map_err(|error| format!("枚举播放设备失败：{error}"))?
                .find(|candidate| candidate.name().ok().as_deref() == Some(target_name))
                .ok_or_else(|| format!("未找到指定的播放设备「{target_name}」，请检查设备连接或重新选择。"))?
        } else {
            host.default_output_device()
                .ok_or_else(|| "当前系统没有可用的默认播放设备。".to_string())?
        };

        let resolved_name = device.name().unwrap_or_else(|_| "默认播放设备".to_string());
        let supported = device
            .default_output_config()
            .map_err(|error| format!("读取播放设备「{resolved_name}」音频配置失败：{error}"))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let output_sample_rate = config.sample_rate.0;
        let channels = usize::from(config.channels.max(1));
        let ring = Arc::new(Mutex::new(ResampleRing::new(output_sample_rate)));

        let (stream, sample_format_label) = match sample_format {
            SampleFormat::F32 => (build_output_stream::<f32>(&device, &config, channels, ring.clone())?, "f32"),
            SampleFormat::I16 => (build_output_stream::<i16>(&device, &config, channels, ring.clone())?, "i16"),
            SampleFormat::U16 => (build_output_stream::<u16>(&device, &config, channels, ring.clone())?, "u16"),
            SampleFormat::I32 => (build_output_stream::<i32>(&device, &config, channels, ring.clone())?, "i32"),
            other => {
                return Err(format!(
                    "播放设备「{resolved_name}」使用暂不支持的采样格式：{other:?}"
                ));
            }
        };
        stream
            .play()
            .map_err(|error| format!("启动播放设备「{resolved_name}」音频流失败：{error}"))?;

        Ok(Self {
            _stream: stream,
            ring,
            output_sample_rate,
            channels,
            sample_format_label,
            device_name: resolved_name,
        })
    }

    pub(crate) fn push_pcm16_mono(&self, bytes: &[u8], input_sample_rate: u32) {
        if bytes.len() < 2 || input_sample_rate == 0 || self.output_sample_rate == 0 {
            return;
        }
        // 在锁外完成解码与线性重采样，避免阻塞实时音频输出回调线程。
        let mut mono = Vec::with_capacity(bytes.len() / 2);
        for chunk in bytes.chunks_exact(2) {
            let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
            mono.push(sample as f32 / 32768.0);
        }
        let samples = if input_sample_rate == self.output_sample_rate {
            mono
        } else {
            linear_resample_mono(&mono, input_sample_rate, self.output_sample_rate)
        };
        if let Ok(mut guard) = self.ring.lock() {
            guard.push_f32_slice(&samples);
        }
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut guard) = self.ring.lock() {
            guard.clear();
        }
    }

    pub(crate) fn device_name(&self) -> &str {
        &self.device_name
    }

    pub(crate) fn output_sample_rate(&self) -> u32 {
        self.output_sample_rate
    }

    pub(crate) fn channels(&self) -> usize {
        self.channels
    }

    pub(crate) fn sample_format_label(&self) -> &'static str {
        self.sample_format_label
    }
}

fn build_output_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    ring: Arc<Mutex<ResampleRing>>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                if let Ok(mut guard) = ring.lock() {
                    for frame in output.chunks_mut(channels) {
                        let sample = T::from_sample(guard.pop_sample());
                        for slot in frame.iter_mut() {
                            *slot = sample;
                        }
                    }
                } else {
                    let silence = T::from_sample(0.0_f32);
                    output.fill(silence);
                }
            },
            |error| {
                eprintln!("[live-interpret-player] output stream error: {error}");
            },
            None,
        )
        .map_err(|error| format!("创建播放音频流失败：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_resample_doubles_length_from_24k_to_48k() {
        let input = vec![0.0_f32, 0.5, 1.0, 0.5];
        let output = linear_resample_mono(&input, 24_000, 48_000);
        assert_eq!(output.len(), 8);
        assert!((output[0] - 0.0).abs() < 1e-6);
        assert!((output[1] - 0.25).abs() < 1e-6);
        assert!((output[2] - 0.5).abs() < 1e-6);
        assert_eq!(linear_resample_mono(&input, 24_000, 24_000), input);
    }

    #[test]
    fn ring_buffer_caps_memory_by_dropping_oldest_samples() {
        let mut ring = ResampleRing {
            samples: VecDeque::new(),
            max_samples: 4,
        };
        ring.push_f32_slice(&[1.0, 2.0, 3.0]);
        ring.push_f32_slice(&[4.0, 5.0, 6.0]);
        let drained: Vec<f32> = (0..4).map(|_| ring.pop_sample()).collect();
        assert_eq!(drained, vec![3.0, 4.0, 5.0, 6.0]);
        assert_eq!(ring.pop_sample(), 0.0);
    }
}
