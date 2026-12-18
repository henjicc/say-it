//! 文件音频解码：下混为单声道 16kHz PCM，供本地文件识别与模型对比使用。
//! 解码器只保留当前包；需要完整音频的调用方显式使用收集接口。

use std::fs::File;
use std::path::Path;

use audiopus::coder::Decoder as OpusDecoder;
use audiopus::{Channels as OpusChannels, SampleRate as OpusSampleRate};
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Duration, TimeBase, Timestamp};

mod resampler;
pub(crate) use resampler::MonoResampler;

#[cfg(all(test, windows))]
mod performance_tests;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
const OPUS_SAMPLE_RATE: u32 = 48_000;
const OPUS_MAX_FRAMES_PER_PACKET: usize = 5_760;

/// 解码任意音视频文件的首个可解码音轨，下混为单声道并重采样到 16kHz。
/// 返回 [-1, 1] 范围的 f32 PCM。
#[cfg(any(test, target_os = "macos"))]
pub fn decode_to_mono_16k(file_path: &str) -> Result<Vec<f32>, String> {
    let mut samples = Vec::new();
    let result = decode_with_symphonia(file_path, &mut || Ok(()), &mut |chunk| {
        samples.extend_from_slice(chunk);
        Ok(())
    });
    match result {
        Ok(_) => Ok(samples),
        #[cfg(target_os = "macos")]
        Err(primary_error) => {
            drop(samples);
            crate::macos_native::decode_audio_file(Path::new(file_path)).map_err(|native_error| {
                format!("{primary_error}；macOS 原生音频解码也失败：{native_error}")
            })
        }
        #[cfg(not(target_os = "macos"))]
        Err(error) => Err(error),
    }
}

/// 同步消费解码块；Windows/Linux 消费速度构成背压，不建立整段 PCM 或积压队列。
/// macOS 目前保留完整输出，以兼容读取中途失败后的原生解码回退。
/// 返回实际输出样本数；失败时调用方必须丢弃本次结果，不能提交部分识别结果。
pub fn decode_mono_16k_chunks(
    file_path: &str,
    mut check_cancel: impl FnMut() -> Result<(), String>,
    mut consume: impl FnMut(&[f32]) -> Result<(), String>,
) -> Result<u64, String> {
    check_cancel()?;
    #[cfg(not(target_os = "macos"))]
    {
        let count = decode_with_symphonia(file_path, &mut check_cancel, &mut consume)?;
        check_cancel()?;
        Ok(count)
    }
    #[cfg(target_os = "macos")]
    {
        // 原生回退可能发生在主解码器已输出部分音频之后。macOS 暂时先完整解码，
        // 保持失败后可从头回退的语义，避免同一段语音重复送入识别器。
        let samples = decode_to_mono_16k(file_path)?;
        for chunk in samples.chunks(4096) {
            check_cancel()?;
            consume(chunk)?;
        }
        check_cancel()?;
        Ok(samples.len() as u64)
    }
}

fn decode_with_symphonia(
    file_path: &str,
    check_cancel: &mut impl FnMut() -> Result<(), String>,
    consume: &mut impl FnMut(&[f32]) -> Result<(), String>,
) -> Result<u64, String> {
    check_cancel()?;
    let file =
        File::open(file_path).map_err(|e| format!("打开待识别音频文件失败：{file_path}（{e}）"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = Path::new(file_path).extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("无法识别音频文件格式：{e}"))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| "音频文件中未找到可解码的音轨".to_string())?
        .clone();
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| "未找到音频编码参数".to_string())?;

    if codec_params.codec == CODEC_ID_OPUS {
        return decode_opus_to_mono_16k(&mut *format, &track, codec_params, check_cancel, consume);
    }

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("创建音频解码器失败：{e}"))?;

    let mut mono: Vec<f32> = Vec::new();
    let mut resampler: Option<MonoResampler> = None;
    let mut has_samples = false;
    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        check_cancel()?;
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) => return Err(format!("读取音频数据失败：{e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        let audio_buf = match decoder.decode(&packet) {
            Ok(buf) => buf,
            Err(SymphoniaError::DecodeError(_)) | Err(SymphoniaError::IoError(_)) => continue,
            Err(e) => return Err(format!("解码音频失败：{e}")),
        };
        let spec = audio_buf.spec();
        let channels = spec.channels().count().max(1);
        if resampler.is_none() {
            resampler = Some(MonoResampler::new(spec.rate())?);
        }

        interleaved.resize(audio_buf.samples_interleaved(), 0.0);
        audio_buf.copy_to_slice_interleaved(&mut interleaved);
        mono.clear();
        downmix_into(&interleaved, channels, &mut mono);
        has_samples |= !mono.is_empty();
        resampler.as_mut().unwrap().push(&mono, consume)?;
    }

    if !has_samples {
        return Err("音频文件中没有可用的音频数据".to_string());
    }
    check_cancel()?;
    resampler.ok_or("无法获取音频采样率")?.finish(consume)
}

fn decode_opus_to_mono_16k(
    format: &mut dyn symphonia::core::formats::FormatReader,
    track: &symphonia::core::formats::Track,
    codec_params: &symphonia::core::codecs::audio::AudioCodecParameters,
    check_cancel: &mut impl FnMut() -> Result<(), String>,
    consume: &mut impl FnMut(&[f32]) -> Result<(), String>,
) -> Result<u64, String> {
    let channel_count = codec_params
        .channels
        .as_ref()
        .map(|channels| channels.count())
        .or_else(|| opus_header(codec_params.extra_data.as_deref()).map(|header| header.channels))
        .ok_or_else(|| "无法获取 Opus 音轨的声道数".to_string())?;
    let channels = match channel_count {
        1 => OpusChannels::Mono,
        2 => OpusChannels::Stereo,
        other => return Err(format!("暂不支持解码 {other} 声道的 Opus 音轨")),
    };
    let header = opus_header(codec_params.extra_data.as_deref());
    let mut decoder = OpusDecoder::new(OpusSampleRate::Hz48000, channels)
        .map_err(|e| format!("创建 Opus 音频解码器失败：{e}"))?;
    if let Some(header) = header {
        decoder
            .set_gain(i32::from(header.output_gain))
            .map_err(|e| format!("设置 Opus 输出增益失败：{e}"))?;
    }

    let mut mono = Vec::new();
    let mut resampler = MonoResampler::new(OPUS_SAMPLE_RATE)?;
    let mut has_samples = false;
    let mut decoded = vec![0.0_f32; OPUS_MAX_FRAMES_PER_PACKET * channel_count];
    let mut first_packet = true;
    loop {
        check_cancel()?;
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) => return Err(format!("读取 Opus 音频数据失败：{e}")),
        };
        if packet.track_id != track.id {
            continue;
        }
        if packet.data.is_empty() {
            continue;
        }

        let frames = decoder
            .decode_float(Some(packet.data.as_ref()), decoded.as_mut_slice(), false)
            .map_err(|e| format!("解码 Opus 音频失败：{e}"))?;
        let explicit_start_trim = duration_to_opus_frames(packet.trim_start, track.time_base);
        let start_trim = if explicit_start_trim > 0 {
            explicit_start_trim
        } else if first_packet {
            header.map_or(0, |header| usize::from(header.pre_skip))
        } else {
            0
        };
        let end_trim = duration_to_opus_frames(packet.trim_end, track.time_base);
        if start_trim.saturating_add(end_trim) > frames {
            return Err(format!(
                "Opus 音频的延迟或尾部填充信息无效（解码 {frames} 帧，头部跳过 {start_trim} 帧，尾部跳过 {end_trim} 帧；原始裁剪 {:?}/{:?}，时间基 {:?}）",
                packet.trim_start, packet.trim_end, track.time_base
            ));
        }

        let start = start_trim * channel_count;
        let end = (frames - end_trim) * channel_count;
        mono.clear();
        downmix_into(&decoded[start..end], channel_count, &mut mono);
        has_samples |= !mono.is_empty();
        resampler.push(&mono, consume)?;
        first_packet = false;
    }

    if !has_samples {
        return Err("音频文件中没有可用的 Opus 音频数据".to_string());
    }
    check_cancel()?;
    resampler.finish(consume)
}

#[derive(Clone, Copy)]
struct OpusHeader {
    channels: usize,
    pre_skip: u16,
    output_gain: i16,
}

fn opus_header(extra_data: Option<&[u8]>) -> Option<OpusHeader> {
    let data = extra_data?;
    if data.len() < 19 || &data[..8] != b"OpusHead" {
        return None;
    }
    // ISO BMFF 的 dOps 字段为大端序，Symphonia 会补上 OpusHead 标记但保留 dOps
    // 的 version=0 与字节序；Ogg/Matroska 中的标准 OpusHead 则是 version=1、小端序。
    let (pre_skip, output_gain) = if data[8] == 0 {
        (
            u16::from_be_bytes([data[10], data[11]]),
            i16::from_be_bytes([data[16], data[17]]),
        )
    } else {
        (
            u16::from_le_bytes([data[10], data[11]]),
            i16::from_le_bytes([data[16], data[17]]),
        )
    };
    Some(OpusHeader {
        channels: usize::from(data[9]),
        pre_skip,
        output_gain,
    })
}

fn duration_to_opus_frames(duration: Duration, time_base: Option<TimeBase>) -> usize {
    if duration.is_zero() {
        return 0;
    }
    let Some(time_base) = time_base else {
        return usize::try_from(duration.get()).unwrap_or(usize::MAX);
    };
    let Ok(ticks) = i64::try_from(duration.get()) else {
        return usize::MAX;
    };
    time_base
        .calc_time(Timestamp::new(ticks))
        .map(|time| (time.as_secs_f64() * f64::from(OPUS_SAMPLE_RATE)).round() as usize)
        .unwrap_or(usize::MAX)
}

fn downmix_into(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    if channels <= 1 {
        out.extend_from_slice(interleaved);
        return;
    }
    for frame in interleaved.chunks_exact(channels) {
        out.push(frame.iter().sum::<f32>() / channels as f32);
    }
}

/// 归一化波形峰值结果：每个柱记录该时间窗内的 min/max，供波形进度条与字幕时间轴直接绘制。
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveformPeaks {
    pub duration_ms: u64,
    pub mins: Vec<f32>,
    pub maxs: Vec<f32>,
}

struct WaveformAccumulator {
    max_buckets: usize,
    frames_per_bin: usize,
    bins: Vec<(f32, f32)>,
    cur_min: f32,
    cur_max: f32,
    cur_frames: usize,
    total_frames: u64,
}

impl WaveformAccumulator {
    fn new(sample_rate: u32, max_buckets: usize) -> Self {
        let safe_max = max_buckets.clamp(64, 16_000);
        // 初始 4ms 一格，满 2*max_buckets 时相邻折半，长文件也保持 O(max_buckets) 常量内存。
        let frames_per_bin = ((sample_rate as usize) / 250).max(1);
        Self {
            max_buckets: safe_max,
            frames_per_bin,
            bins: Vec::with_capacity(safe_max * 2),
            cur_min: 1.0,
            cur_max: -1.0,
            cur_frames: 0,
            total_frames: 0,
        }
    }

    fn push_interleaved(&mut self, interleaved: &[f32], channels: usize) {
        let ch = channels.max(1);
        for frame in interleaved.chunks_exact(ch) {
            for &sample in frame {
                if sample < self.cur_min {
                    self.cur_min = sample;
                }
                if sample > self.cur_max {
                    self.cur_max = sample;
                }
            }
            self.cur_frames += 1;
            self.total_frames += 1;
            if self.cur_frames >= self.frames_per_bin {
                self.bins.push((self.cur_min, self.cur_max));
                self.cur_min = 1.0;
                self.cur_max = -1.0;
                self.cur_frames = 0;
                if self.bins.len() >= self.max_buckets * 2 {
                    self.halve_bins();
                }
            }
        }
    }

    fn halve_bins(&mut self) {
        let mut write = 0usize;
        let mut read = 0usize;
        while read + 1 < self.bins.len() {
            let (a_min, a_max) = self.bins[read];
            let (b_min, b_max) = self.bins[read + 1];
            self.bins[write] = (a_min.min(b_min), a_max.max(b_max));
            write += 1;
            read += 2;
        }
        if read < self.bins.len() {
            self.bins[write] = self.bins[read];
            write += 1;
        }
        self.bins.truncate(write);
        self.frames_per_bin = self.frames_per_bin.saturating_mul(2);
    }

    fn finish(mut self, sample_rate: u32) -> WaveformPeaks {
        if self.cur_frames > 0 {
            self.bins.push((self.cur_min, self.cur_max));
        }
        let duration_ms = if sample_rate > 0 {
            ((self.total_frames as f64 / f64::from(sample_rate)) * 1000.0).round() as u64
        } else {
            0
        };
        if self.bins.is_empty() {
            return WaveformPeaks {
                duration_ms,
                mins: Vec::new(),
                maxs: Vec::new(),
            };
        }
        let target = self.bins.len().min(self.max_buckets);
        let mut mins = Vec::with_capacity(target);
        let mut maxs = Vec::with_capacity(target);
        let mut global_max = 0.0_f32;
        for idx in 0..target {
            let start = idx * self.bins.len() / target;
            let end = ((idx + 1) * self.bins.len() / target).max(start + 1).min(self.bins.len());
            let mut min_v = 1.0_f32;
            let mut max_v = -1.0_f32;
            for &(b_min, b_max) in &self.bins[start..end] {
                if b_min < min_v {
                    min_v = b_min;
                }
                if b_max > max_v {
                    max_v = b_max;
                }
            }
            global_max = global_max.max(min_v.abs()).max(max_v.abs());
            mins.push(min_v);
            maxs.push(max_v);
        }
        if global_max > 0.0 {
            let inv = 1.0 / global_max;
            for v in &mut mins {
                *v = (*v * inv).clamp(-1.0, 1.0);
            }
            for v in &mut maxs {
                *v = (*v * inv).clamp(-1.0, 1.0);
            }
        } else {
            mins.fill(0.0);
            maxs.fill(0.0);
        }
        WaveformPeaks {
            duration_ms,
            mins,
            maxs,
        }
    }
}

/// 在原生侧以原采样率流式解码音视频音轨并直接汇总归一化波形峰值（跳过重采样与全量 PCM 缓存在内存）。
pub fn extract_waveform_peaks(file_path: &str, max_buckets: usize) -> Result<WaveformPeaks, String> {
    let file =
        File::open(file_path).map_err(|e| format!("打开音频文件失败：{file_path}（{e}）"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = Path::new(file_path).extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("无法识别音频文件格式：{e}"))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| "音频文件中未找到可解码的音轨".to_string())?
        .clone();
    let track_id = track.id;
    let codec_params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .ok_or_else(|| "未找到音频编码参数".to_string())?;

    if codec_params.codec == CODEC_ID_OPUS {
        return extract_opus_waveform(&mut *format, &track, codec_params, max_buckets);
    }

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(codec_params, &AudioDecoderOptions::default())
        .map_err(|e| format!("创建音频解码器失败：{e}"))?;

    let mut acc: Option<WaveformAccumulator> = None;
    let mut sample_rate = codec_params.sample_rate.unwrap_or(0);
    let mut interleaved: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) => return Err(format!("读取音频数据失败：{e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        let audio_buf = match decoder.decode(&packet) {
            Ok(buf) => buf,
            Err(SymphoniaError::DecodeError(_)) | Err(SymphoniaError::IoError(_)) => continue,
            Err(e) => return Err(format!("解码音频失败：{e}")),
        };
        let spec = audio_buf.spec();
        let rate = spec.rate();
        let channels = spec.channels().count().max(1);
        sample_rate = rate;
        let accumulator = acc.get_or_insert_with(|| WaveformAccumulator::new(rate, max_buckets));
        interleaved.resize(audio_buf.samples_interleaved(), 0.0);
        audio_buf.copy_to_slice_interleaved(&mut interleaved);
        accumulator.push_interleaved(&interleaved, channels);
    }

    let accumulator = acc.ok_or_else(|| "音频文件中没有可用的音频数据".to_string())?;
    Ok(accumulator.finish(sample_rate))
}

fn extract_opus_waveform(
    format: &mut dyn symphonia::core::formats::FormatReader,
    track: &symphonia::core::formats::Track,
    codec_params: &symphonia::core::codecs::audio::AudioCodecParameters,
    max_buckets: usize,
) -> Result<WaveformPeaks, String> {
    let channel_count = codec_params
        .channels
        .as_ref()
        .map(|channels| channels.count())
        .or_else(|| opus_header(codec_params.extra_data.as_deref()).map(|header| header.channels))
        .ok_or_else(|| "无法获取 Opus 音轨的声道数".to_string())?;
    let channels = match channel_count {
        1 => OpusChannels::Mono,
        2 => OpusChannels::Stereo,
        other => return Err(format!("暂不支持解码 {other} 声道的 Opus 音轨")),
    };
    let header = opus_header(codec_params.extra_data.as_deref());
    let mut decoder = OpusDecoder::new(OpusSampleRate::Hz48000, channels)
        .map_err(|e| format!("创建 Opus 音频解码器失败：{e}"))?;
    if let Some(header) = header {
        decoder
            .set_gain(i32::from(header.output_gain))
            .map_err(|e| format!("设置 Opus 输出增益失败：{e}"))?;
    }
    let mut acc = WaveformAccumulator::new(OPUS_SAMPLE_RATE, max_buckets);
    let mut decoded = vec![0.0_f32; OPUS_MAX_FRAMES_PER_PACKET * channel_count];
    let mut first_packet = true;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) => return Err(format!("读取 Opus 音频数据失败：{e}")),
        };
        if packet.track_id != track.id || packet.data.is_empty() {
            continue;
        }
        let frames = decoder
            .decode_float(Some(packet.data.as_ref()), decoded.as_mut_slice(), false)
            .map_err(|e| format!("解码 Opus 音频失败：{e}"))?;
        let explicit_start_trim = duration_to_opus_frames(packet.trim_start, track.time_base);
        let start_trim = if explicit_start_trim > 0 {
            explicit_start_trim
        } else if first_packet {
            header.map_or(0, |header| usize::from(header.pre_skip))
        } else {
            0
        };
        let end_trim = duration_to_opus_frames(packet.trim_end, track.time_base);
        if start_trim.saturating_add(end_trim) <= frames {
            let start = start_trim * channel_count;
            let end = (frames - end_trim) * channel_count;
            acc.push_interleaved(&decoded[start..end], channel_count);
        }
        first_packet = false;
    }
    if acc.total_frames == 0 {
        return Err("音频文件中没有可用的 Opus 音频数据".to_string());
    }
    Ok(acc.finish(OPUS_SAMPLE_RATE))
}

/// 转成 16-bit PCM（Opus/MP3 编码器的标准输入格式）。
pub fn f32_to_i16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)
        .collect()
}

/// 写一个最小的立体声 16-bit PCM WAV 文件，供本模块及其它模块的测试复用（无需额外依赖）。
#[cfg(test)]
pub(crate) fn write_test_stereo_wav(path: &Path, seconds: f32, rate: u32) {
    use std::io::Write;
    let num_frames = (rate as f32 * seconds) as u32;
    let data_len = num_frames * 4; // 2 channels * 2 bytes
    let mut f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + data_len).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap(); // fmt chunk size
    f.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
    f.write_all(&2u16.to_le_bytes()).unwrap(); // channels
    f.write_all(&rate.to_le_bytes()).unwrap();
    f.write_all(&(rate * 4).to_le_bytes()).unwrap(); // byte rate
    f.write_all(&4u16.to_le_bytes()).unwrap(); // block align
    f.write_all(&16u16.to_le_bytes()).unwrap(); // bits per sample
    f.write_all(b"data").unwrap();
    f.write_all(&data_len.to_le_bytes()).unwrap();
    for i in 0..num_frames {
        let t = i as f32 / rate as f32;
        let sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.5;
        let s16 = (sample * i16::MAX as f32) as i16;
        f.write_all(&s16.to_le_bytes()).unwrap();
        f.write_all(&s16.to_le_bytes()).unwrap();
    }
    f.flush().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_decode_cancels_without_committing_or_leaking_the_file() {
        use std::cell::Cell;
        let path =
            std::env::temp_dir().join(format!("say-it-decode-cancel-{}.wav", uuid::Uuid::new_v4()));
        write_test_stereo_wav(&path, 2.0, 44_100);
        let cancelled = Cell::new(false);
        let mut calls = 0;
        let error = decode_mono_16k_chunks(
            path.to_str().unwrap(),
            || {
                if cancelled.get() {
                    Err("cancelled".into())
                } else {
                    Ok(())
                }
            },
            |_| {
                calls += 1;
                cancelled.set(true);
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error, "cancelled");
        assert_eq!(calls, 1);

        let error = decode_mono_16k_chunks(
            path.to_str().unwrap(),
            || Ok(()),
            |_| Err("sink failed".into()),
        )
        .unwrap_err();
        assert_eq!(error, "sink failed");
        let mut samples = Vec::new();
        let count = decode_mono_16k_chunks(
            path.to_str().unwrap(),
            || Ok(()),
            |part| {
                assert!(!part.is_empty() && part.len() <= 4096);
                samples.extend_from_slice(part);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(count, 32_000);
        assert_eq!(samples, decode_to_mono_16k(path.to_str().unwrap()).unwrap());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn streaming_decode_rejects_missing_and_empty_audio() {
        let path =
            std::env::temp_dir().join(format!("say-it-decode-empty-{}.wav", uuid::Uuid::new_v4()));
        let error = decode_mono_16k_chunks(
            path.to_str().unwrap(),
            || Err("cancelled".into()),
            |_| unreachable!(),
        )
        .unwrap_err();
        assert_eq!(error, "cancelled");
        assert!(
            decode_mono_16k_chunks(path.to_str().unwrap(), || Ok(()), |_| unreachable!()).is_err()
        );
        write_test_stereo_wav(&path, 0.0, 48_000);
        assert!(
            decode_mono_16k_chunks(path.to_str().unwrap(), || Ok(()), |_| unreachable!()).is_err()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn decode_downmixes_and_resamples_to_16k() {
        let dir = std::env::temp_dir();
        let path = dir.join("say_it_audio_prep_test.wav");
        write_test_stereo_wav(&path, 2.0, 44_100);

        let mono16k = decode_to_mono_16k(path.to_str().unwrap()).expect("decode should succeed");
        let expected_len = (2.0 * TARGET_SAMPLE_RATE as f32) as usize;
        // 允许一点重采样引入的长度误差。
        assert!(
            (mono16k.len() as i64 - expected_len as i64).abs() < (TARGET_SAMPLE_RATE / 10) as i64,
            "unexpected decoded length: {} (expected ~{})",
            mono16k.len(),
            expected_len
        );
        assert!(
            mono16k.iter().any(|&s| s.abs() > 0.01),
            "decoded audio should not be silent"
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn decode_supports_ogg_opus() {
        let path = std::env::temp_dir().join("say_it_audio_prep_test.opus");
        let samples: Vec<i16> = (0..(2 * OPUS_SAMPLE_RATE))
            .map(|i| {
                let t = i as f32 / OPUS_SAMPLE_RATE as f32;
                ((t * 440.0 * std::f32::consts::TAU).sin() * 0.5 * i16::MAX as f32) as i16
            })
            .collect();
        let encoded = encode_test_ogg_opus(&samples);
        std::fs::write(&path, encoded).expect("write opus fixture");

        let mono16k = decode_to_mono_16k(path.to_str().unwrap()).expect("decode should succeed");
        assert_eq!(mono16k.len(), 2 * TARGET_SAMPLE_RATE as usize);
        assert!(
            mono16k.iter().any(|&s| s.abs() > 0.01),
            "decoded audio should not be silent"
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn opus_header_reads_ogg_and_mp4_byte_order() {
        let mut ogg = [0_u8; 19];
        ogg[..8].copy_from_slice(b"OpusHead");
        ogg[8] = 1;
        ogg[9] = 2;
        ogg[10..12].copy_from_slice(&312_u16.to_le_bytes());
        ogg[16..18].copy_from_slice(&(-256_i16).to_le_bytes());
        let parsed = opus_header(Some(&ogg)).unwrap();
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.pre_skip, 312);
        assert_eq!(parsed.output_gain, -256);

        let mut mp4 = ogg;
        mp4[8] = 0;
        mp4[10..12].copy_from_slice(&312_u16.to_be_bytes());
        mp4[16..18].copy_from_slice(&(-256_i16).to_be_bytes());
        let parsed = opus_header(Some(&mp4)).unwrap();
        assert_eq!(parsed.pre_skip, 312);
        assert_eq!(parsed.output_gain, -256);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn decode_uses_macos_fallback_for_alac() {
        let formats = std::process::Command::new("/usr/bin/afconvert")
            .arg("-hf")
            .output()
            .expect("query afconvert formats");
        if !String::from_utf8_lossy(&formats.stdout).contains("'alac'") {
            eprintln!("skip ALAC fallback test: this macOS afconvert cannot encode ALAC fixtures");
            return;
        }
        let root = std::env::temp_dir().join(format!("say-it-alac-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let wav = root.join("source.wav");
        let alac = root.join("source.m4a");
        write_test_stereo_wav(&wav, 1.0, 44_100);
        let output = std::process::Command::new("/usr/bin/afconvert")
            .args(["-f", "m4af", "-d", "alac"])
            .arg(&wav)
            .arg(&alac)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "afconvert failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let samples = decode_to_mono_16k(alac.to_str().unwrap()).unwrap();
        assert!((samples.len() as i64 - 16_000).abs() < 1_600);
        assert!(samples.iter().any(|sample| sample.abs() > 0.01));

        std::fs::remove_dir_all(root).unwrap();
    }

    fn encode_test_ogg_opus(samples: &[i16]) -> Vec<u8> {
        use audiopus::coder::Encoder;
        use audiopus::Application;
        use ogg::writing::{PacketWriteEndInfo, PacketWriter};

        const FRAME_SIZE: usize = 960;
        let encoder = Encoder::new(
            OpusSampleRate::Hz48000,
            OpusChannels::Mono,
            Application::Audio,
        )
        .unwrap();
        let mut output = Vec::new();
        let mut writer = PacketWriter::new(&mut output);
        let mut head = [0_u8; 19];
        head[..8].copy_from_slice(b"OpusHead");
        head[8] = 1;
        head[9] = 1;
        head[12..16].copy_from_slice(&OPUS_SAMPLE_RATE.to_le_bytes());
        writer
            .write_packet(Box::new(head), 1, PacketWriteEndInfo::EndPage, 0)
            .unwrap();

        let mut tags = Vec::new();
        tags.extend_from_slice(b"OpusTags");
        tags.extend_from_slice(&6_u32.to_le_bytes());
        tags.extend_from_slice(b"say-it");
        tags.extend_from_slice(&0_u32.to_le_bytes());
        writer
            .write_packet(tags.into_boxed_slice(), 1, PacketWriteEndInfo::EndPage, 0)
            .unwrap();

        let frame_count = samples.len().div_ceil(FRAME_SIZE);
        for (index, source) in samples.chunks(FRAME_SIZE).enumerate() {
            let mut frame = [0_i16; FRAME_SIZE];
            frame[..source.len()].copy_from_slice(source);
            let mut packet = vec![0_u8; 4_000];
            let packet_len = encoder.encode(&frame, packet.as_mut_slice()).unwrap();
            packet.truncate(packet_len);
            let end = if index + 1 == frame_count {
                PacketWriteEndInfo::EndStream
            } else {
                PacketWriteEndInfo::NormalPacket
            };
            writer
                .write_packet(
                    packet.into_boxed_slice(),
                    1,
                    end,
                    ((index + 1) * FRAME_SIZE) as u64,
                )
                .unwrap();
        }
        drop(writer);
        output
    }

    #[test]
    fn extract_waveform_peaks_streams_wav_with_accurate_duration_and_normalized_range() {
        let path = std::env::temp_dir().join(format!(
            "sayit-waveform-test-{}.wav",
            uuid::Uuid::new_v4()
        ));
        let path_str = path.to_string_lossy().to_string();
        write_test_stereo_wav(&path, 1.0, 16_000);

        let peaks = extract_waveform_peaks(&path_str, 200).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!((peaks.duration_ms as i64 - 1000).abs() <= 20);
        assert!(!peaks.mins.is_empty() && peaks.mins.len() <= 200);
        assert_eq!(peaks.mins.len(), peaks.maxs.len());
        let peak_max = peaks.maxs.iter().copied().fold(0.0_f32, f32::max);
        let peak_min = peaks.mins.iter().copied().fold(0.0_f32, f32::min);
        assert!(peak_max > 0.9 && peak_max <= 1.0);
        assert!(peak_min < -0.9 && peak_min >= -1.0);
    }

    #[test]
    fn symphonia_registers_alac_decoder_for_apple_voice_memos_m4a() {
        use symphonia::core::codecs::audio::well_known::CODEC_ID_ALAC;
        assert!(symphonia::default::get_codecs()
            .get_audio_decoder(CODEC_ID_ALAC)
            .is_some());
    }
}
