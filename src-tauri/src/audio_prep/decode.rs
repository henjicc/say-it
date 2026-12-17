use std::fs::File;
use std::path::Path;

use super::MonoResampler;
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
pub(super) const OPUS_SAMPLE_RATE: u32 = 48_000;
pub(super) const OPUS_MAX_FRAMES_PER_PACKET: usize = 5_760;

pub(super) fn decode_with_symphonia(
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
pub(super) struct OpusHeader {
    pub(super) channels: usize,
    pub(super) pre_skip: u16,
    pub(super) output_gain: i16,
}

pub(super) fn opus_header(extra_data: Option<&[u8]>) -> Option<OpusHeader> {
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

pub(super) fn duration_to_opus_frames(duration: Duration, time_base: Option<TimeBase>) -> usize {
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
