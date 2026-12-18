//! 音频处理：神经网络降噪（nnnoiseless / RNNoise）+ 两段搁架 EQ（低/高频）+ EBU R128 响度归一化（ebur128）。
//!
//! 处理顺序固定为：降噪 → EQ → 响度归一化，EQ 造成的电平变化会被后续响度归一化一并拉回目标响度。
//! 两条使用路径共用同一套参数 [`DspParams`]：
//! - 离线：调校台录一段 → [`offline::process_cancellable`] 返回分块存储的 48k PCM 与前后 LUFS/峰值，供 A/B 试听。
//! - 实时：语音输入把麦克风原始音频喂给 [`StreamDsp::process`]，得到可直接送 ASR 的 16k PCM16。
//!
//! RNNoise 固定工作在 48kHz、480 样本/帧，且样本范围是 i16（±32768），而 ebur128 用 [-1,1]。
//! 本模块内部统一以 [-1,1] f32 表示，在喂给 RNNoise 前后做缩放。

pub(crate) mod dev_record;
#[cfg(test)]
mod stream_reference;
#[cfg(test)]
mod stream_tests;
#[cfg(all(test, windows))]
mod performance_tests;

pub(crate) mod offline;

include!("audio_dsp/processor.rs");

/// 简单线性重采样到 48kHz（仅在麦克风非 48k 时用；离线一次性版本）。
#[cfg(test)]
fn resample_to_48k(input: &[f32], in_rate: u32) -> Vec<f32> {
    resample_linear(input, in_rate, RATE_48K)
}

#[cfg(test)]
pub(crate) use crate::audio_prep::resample_linear;

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0f32, |m, &x| m.max(x.abs()))
}

/// 用 ebur128 测整段积分响度（LUFS）。样本不足或无声时返回 NEG_INFINITY。
#[cfg(test)]
fn integrated_lufs(samples: &[f32]) -> f32 {
    let mut m = match EbuR128::new(1, RATE_48K, Mode::I) {
        Ok(m) => m,
        Err(_) => return f32::NEG_INFINITY,
    };
    if m.add_frames_f32(samples).is_err() {
        return f32::NEG_INFINITY;
    }
    match m.loudness_global() {
        Ok(v) if v.is_finite() => v as f32,
        _ => f32::NEG_INFINITY,
    }
}

/// 就地处理 48k 信号；每帧先读入独立输入区，保留干/湿混合和尾帧补零语义。
#[cfg(test)]
fn denoise_all(s48: &mut [f32], strength: f32, vad_gate: f32) {
    let mut st = DenoiseState::new();
    let mut inf = [0f32; FRAME];
    let mut outf = [0f32; FRAME];
    let mut dry_delay = [0f32; FRAME];
    let mut i = 0;
    while i < s48.len() {
        let n = (s48.len() - i).min(FRAME);
        for j in 0..FRAME {
            inf[j] = if j < n { s48[i + j] * 32768.0 } else { 0.0 };
        }
        let vad = st.process_frame(&mut outf, &inf);
        let g = if vad_gate > 0.0 && vad < vad_gate {
            0.0
        } else {
            1.0
        };
        for j in 0..n {
            let wet = outf[j] / 32768.0;
            let dry = std::mem::replace(&mut dry_delay[j], s48[i + j]);
            s48[i + j] = (dry * (1.0 - strength) + wet * strength) * g;
        }
        i += n;
    }
}

/// Rust 内部的离线处理结果。音频所有权直接交给调校会话，不经过 IPC 编码。
#[cfg(test)]
pub struct OfflineResult {
    pub processed: Vec<f32>,
    pub sample_rate: u32,
    pub in_lufs: f32,
    pub out_lufs: f32,
    pub in_peak_db: f32,
    pub out_peak_db: f32,
}

fn nan_to_neg(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        -120.0
    }
}

/// 离线处理一整段录音：降噪 → 响度归一化到目标 LUFS → 峰值限幅。
#[cfg(test)]
pub fn process_offline(input: &[f32], in_rate: u32, params: &DspParams) -> OfflineResult {
    let mut s48 = resample_to_48k(input, in_rate);
    let in_lufs = integrated_lufs(&s48);
    let in_peak_db = lin_to_db(peak(&s48));

    if params.denoise_enabled {
        denoise_all(&mut s48, params.denoise_strength, params.vad_gate);
    }
    let mut wet = s48;
    ShelfEq::new(RATE_48K as f32, params.bass_gain_db, params.treble_gain_db)
        .process_slice(&mut wet);

    // 据降噪后的响度算需要的增益，限制最大提升量。
    let wet_lufs = integrated_lufs(&wet);
    let mut gain_db = if wet_lufs.is_finite() {
        params.target_lufs - wet_lufs
    } else {
        0.0
    };
    if gain_db > params.max_gain_db {
        gain_db = params.max_gain_db;
    }
    let gain = db_to_lin(gain_db);
    let peak_lin = db_to_lin(params.peak_limit_dbfs);

    for sample in &mut wet {
        *sample = (*sample * gain).clamp(-peak_lin, peak_lin);
    }

    let out_lufs = integrated_lufs(&wet);
    let out_peak_db = lin_to_db(peak(&wet));

    OfflineResult {
        processed: wet,
        sample_rate: RATE_48K,
        in_lufs: nan_to_neg(in_lufs),
        out_lufs: nan_to_neg(out_lufs),
        in_peak_db: nan_to_neg(in_peak_db),
        out_peak_db: nan_to_neg(out_peak_db),
    }
}

const NOISE_FLOOR_FAST_SECONDS: f32 = 2.0;
/// 电平高出底噪 3dB 就算有声音：宁可多连一会儿，也不能把小声说话当成静音断开。
const VOICE_OVER_NOISE_FLOOR: f32 = 1.41;

impl NoiseFloor {
    pub(crate) fn new() -> Self {
        Self::with_fast_seconds(NOISE_FLOOR_FAST_SECONDS)
    }

    /// 同时满足用户设置的静音阈值和“高出底噪 3dB”才算有声音。
    pub(crate) fn is_voice(&self, level: f32, threshold: f32) -> bool {
        level > threshold.max(self.floor() * VOICE_OVER_NOISE_FLOOR)
    }
}

impl StreamDsp {
    /// 开发者模式下开了「保存听写录音」时，记下这条识别链路的原始输入和处理结果。
    pub(crate) fn record_for_dev(&mut self) {
        if dev_record::enabled() {
            let mut record = dev_record::DevRecorder::new(self.in_rate);
            self.dev_record = Some(Box::new(move |raw, processed| {
                record.push_raw(raw);
                record.push_processed(processed);
            }));
        }
    }
}

#[cfg(test)]
mod offline_tests {
    use super::*;

    #[test]
    fn processing_preserves_raw_audio_and_partial_frame_duration() {
        for rate in [16_000, 44_100, 48_000] {
            for length in [0, 1, 479, 480, 997] {
                let input: Vec<f32> = (0..length)
                    .map(|index| (index % 31) as f32 / 31.0 - 0.5)
                    .collect();
                let original = input.clone();
                let clean = process_offline(&input, rate, &DspParams {
                    denoise_enabled: false,
                    ..Default::default()
                });
                let dry_mix = process_offline(&input, rate, &DspParams {
                    denoise_enabled: true,
                    denoise_strength: 0.0,
                    vad_gate: 0.0,
                    ..Default::default()
                });
                assert_eq!(input, original, "A/B 试听必须保留原始音频");
                assert_eq!(clean.sample_rate, RATE_48K);
                assert_eq!(clean.processed.len(),
                    (length as f64 * RATE_48K as f64 / rate as f64).round() as usize);
                assert_eq!(dry_mix.processed.len(), clean.processed.len());
                assert!(clean.processed.iter().all(|sample| sample.is_finite()));
            }
        }
    }

    #[test]
    fn silence_stays_silent_with_finite_stats() {
        let output = process_offline(&[0.0; 997], RATE_48K, &DspParams::default());
        assert!(output.processed.iter().all(|sample| *sample == 0.0));
        assert!(output.in_lufs.is_finite());
        assert!(output.out_lufs.is_finite());
        assert!(output.in_peak_db.is_finite());
        assert!(output.out_peak_db.is_finite());
    }

    /// 固定信号的全量输出取自优化前的 Windows x64 release 程序；
    /// 同时覆盖降噪开关，防止减少复制时改变样本或处理顺序。
    #[test]
    #[cfg(all(windows, target_arch = "x86_64"))]
    fn output_matches_pre_optimization_reference() {
        let input: Vec<f32> = (0..144_000)
            .map(|index| ((index % 480) as f32 / 480.0 - 0.5) * 0.2)
            .collect();
        for (denoise, expected) in [(false, 0x39ec222cba68af75), (true, 0x85cb3c851ff27b5c)] {
            let output = process_offline(&input, RATE_48K, &DspParams {
                denoise_enabled: denoise,
                ..Default::default()
            });
            let hash = output.processed.iter().fold(0xcbf29ce484222325_u64, |hash, value| {
                (hash ^ u64::from(value.to_bits())).wrapping_mul(0x100000001b3)
            });
            assert_eq!(hash, expected, "降噪开关：{denoise}");
        }
    }
}

#[cfg(test)]
mod noise_floor_tests {
    use super::*;

    #[test]
    fn steady_noise_is_silence_and_speech_above_it_is_voice() {
        let mut floor = NoiseFloor::new();
        for _ in 0..60 {
            floor.update(0.01, 0.085);
        }
        assert!(!floor.is_voice(0.012, 0.0001), "底噪本身不能算有声音");
        assert_eq!(floor.display_gain(0.012), 0.0, "底噪不撑起波形");
        assert!(floor.is_voice(0.016, 0.0001), "高出底噪 3dB 的小声说话不能被当成静音");
        assert!(floor.is_voice(0.03, 0.0001));
        assert_eq!(floor.display_gain(0.05), 1.0);
    }

    #[test]
    fn digital_silence_at_start_does_not_pull_the_floor_down() {
        let mut floor = NoiseFloor::new();
        for _ in 0..5 {
            floor.update(0.0, 0.085);
        }
        for _ in 0..30 {
            floor.update(0.01, 0.085);
        }
        assert_eq!(floor.display_gain(0.012), 0.0);
    }

    #[test]
    fn continuous_speech_does_not_become_the_noise_floor_quickly() {
        let mut floor = NoiseFloor::new();
        for _ in 0..30 {
            floor.update(0.005, 0.085);
        }
        // 连续两秒说话，底噪估计最多抬升约 6dB，说话仍被判为有声音。
        for _ in 0..24 {
            floor.update(0.05, 0.085);
        }
        assert!(floor.is_voice(0.05, 0.0001));
    }
}

#[cfg(test)]
mod gain_tests {
    use super::*;

    /// 回归：抬高增益必须比压低增益慢。
    /// 这两个方向曾被写反（提升 0.08 / 回落 0.03），导致静默后开口的首秒被硬削波。
    #[test]
    fn gain_rises_slower_than_it_falls() {
        let rising = gain_smoothing_coeff(2.0, 1.0);
        let falling = gain_smoothing_coeff(1.0, 2.0);
        assert!(
            rising < falling,
            "抬高增益的系数（{rising}）必须小于压低增益的系数（{falling}）：\
             coeff 越大收敛越快，写反会让说话首秒被钳位削平"
        );
    }

    /// 生成 `seconds` 秒 48k 单声道信号：频率为 0 时是等幅底噪替身（直流小值 + 交替符号）。
    fn tone(seconds: f32, freq: f32, amplitude: f32) -> Vec<f32> {
        let count = (RATE_48K as f32 * seconds) as usize;
        (0..count)
            .map(|i| {
                let t = i as f32 / RATE_48K as f32;
                if freq <= 0.0 {
                    if i % 2 == 0 { amplitude } else { -amplitude }
                } else {
                    amplitude * (2.0 * std::f32::consts::PI * freq * t).sin()
                }
            })
            .collect()
    }

    fn clipped_ratio(pcm16_le: &[u8]) -> f32 {
        if pcm16_le.len() < 2 {
            return 0.0;
        }
        let samples: Vec<i16> = pcm16_le
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let clipped = samples.iter().filter(|s| s.unsigned_abs() >= 28_000).count();
        clipped as f32 / samples.len() as f32
    }

    /// 行为回归：静默段之后突然开口，增益必须迅速回落。
    ///
    /// 这是系数写反的可听后果，比断言常量本身更有说服力。关掉降噪以隔离增益级——
    /// RNNoise 会把合成正弦当噪声抑制掉，那样根本没有信号到达增益级。
    ///
    /// 实测（2 秒近静音 → 0.3 秒 -25 dBFS 正弦）：
    /// - 正确方向：增益 99.8 → 12.1，削波 57%
    /// - 写反方向：增益 100.0 → 43.1，削波 83%
    #[test]
    fn gain_recovers_quickly_when_speech_starts_after_silence() {
        // 固定 40dB，下面的实测数据基于这个上限。
        let params = DspParams {
            denoise_enabled: false,
            max_gain_db: 40.0,
            ..DspParams::default()
        };
        let mut dsp = StreamDsp::new(params, RATE_48K);

        // 两秒极低电平底噪，让增益爬到 max_gain_db（40dB = 100 倍）顶格。
        for _ in 0..20 {
            dsp.process(&tone(0.1, 0.0, 0.0005));
        }
        let peak_gain = dsp.gain;
        assert!(
            peak_gain > 90.0,
            "用例前提：静默段应把增益顶到接近 100 倍，实际 {peak_gain:.1}"
        );

        // 突然开口：-25 dBFS 左右的 300Hz 正弦。
        let speech = dsp.process(&tone(0.3, 300.0, 0.056));
        let recovered_gain = dsp.gain;

        assert!(
            recovered_gain < peak_gain * 0.25,
            "开口 0.3 秒后增益应已回落到峰值的四分之一以下，实际 {recovered_gain:.1}/{peak_gain:.1}：             回落太慢意味着这段音频被硬钳成方波，正好盖住每句话的首字"
        );
        assert!(
            clipped_ratio(&speech) < 0.7,
            "开口后被削到钳位上限的样本比例过高：{:.1}%",
            clipped_ratio(&speech) * 100.0
        );
    }

    /// 增益等于目标时不应再往上抬，按「压低」分支处理即可（差值为 0，不产生变化）。
    #[test]
    fn gain_holds_steady_when_already_at_target() {
        let gain = 1.5_f32;
        let coeff = gain_smoothing_coeff(gain, gain);
        assert_eq!(gain + (gain - gain) * coeff, gain);
    }

    #[test]
    fn voice_level_meter_suppresses_steady_noise_and_boosts_quiet_speech() {
        let mut meter = VoiceLevelMeter::new(DspParams::default(), RATE_48K);
        // 0.6s 低电平稳态底噪：预热收敛后输出必须归零，不会被响度归一化撑满。
        let noise_chunk = tone(0.05, 0.0, 0.001);
        let mut last_noise = 0.0;
        for _ in 0..12 {
            if let Some(level) = meter.push(&noise_chunk) {
                last_noise = level;
            }
        }
        assert_eq!(last_noise, 0.0, "稳态底噪应被压平");

        // 随后输入极轻的远场人声（振幅 0.008，原始 RMS 仅约 0.0056）：响度归一化应把它拉起到清晰可感知电平。
        let quiet_speech = tone(0.05, 300.0, 0.008);
        let raw_speech_rms = rms(&quiet_speech);
        let mut peak_speech = 0.0_f32;
        for _ in 0..8 {
            if let Some(level) = meter.push(&quiet_speech) {
                peak_speech = peak_speech.max(level);
            }
        }
        assert!(
            peak_speech > raw_speech_rms * 5.0,
            "响度归一化应显著抬升轻声说话电平：processed={peak_speech:.4}, raw={raw_speech_rms:.4}"
        );
    }
}
