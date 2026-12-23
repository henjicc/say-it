//! 原生窗口和主程序共用语音处理器。试听在内存中保存，使用实际送给识别器的输出。
include!("../../src-tauri/src/audio_dsp/processor.rs");

const NOISE_FLOOR_FAST_SECONDS: f32 = 2.0;
const VOICE_OVER_NOISE_FLOOR: f32 = 1.41;

impl NoiseFloor {
    pub(crate) fn new() -> Self {
        Self::with_fast_seconds(NOISE_FLOOR_FAST_SECONDS)
    }

    /// 同时满足用户设置的静音阈值和“高出底噪 3dB”才算有声音（对齐主分支 audio_dsp.rs）。
    pub(crate) fn is_voice(&self, level: f32, threshold: f32) -> bool {
        level > threshold.max(self.floor() * VOICE_OVER_NOISE_FLOOR)
    }
}

use std::sync::Arc;
pub struct Param {
    pub label: &'static str,
    pub range: (i32, i32, i32),
    pub field: fn(&mut DspParams) -> &mut f32,
    pub format: fn(i32) -> String,
    pub hint: &'static str,
}
fn db(n: i32) -> String {
    format!("{:.1} dB", n as f32 / 2.)
}
fn gain(n: i32) -> String {
    if n > 0 { format!("+{}", db(n)) } else { db(n) }
}
// 滑块用半分贝为一个刻度。保存、传给处理器时用实际值。
pub const PARAMS: [Param; 5] = [
    Param {
        label: "目标响度",
        range: (-60, -28, 1),
        field: |p| &mut p.target_lufs,
        format: |n| format!("{:.1} LUFS", n as f32 / 2.),
        hint: "让音量更均匀。目标响度建议先用 -20，想更响可试 -18。",
    },
    Param {
        label: "最大提升",
        range: (0, 160, 2),
        field: |p| &mut p.max_gain_db,
        format: db,
        hint: "限制音量放大幅度，避免同时放大背景噪声。",
    },
    Param {
        label: "峰值上限",
        range: (-12, -1, 1),
        field: |p| &mut p.peak_limit_dbfs,
        format: db,
        hint: "限制峰值，避免削波。",
    },
    Param {
        label: "低频增益",
        range: (-24, 24, 1),
        field: |p| &mut p.bass_gain_db,
        format: gain,
        hint: "低频影响声音的厚实程度，数值为 0 时保持原样。",
    },
    Param {
        label: "高频增益",
        range: (-24, 24, 1),
        field: |p| &mut p.treble_gain_db,
        format: gain,
        hint: "高频影响明亮程度，数值为 0 时保持原样。",
    },
];
pub fn normalize(p: &mut DspParams) {
    p.denoise_enabled = false;
    for Param {
        field,
        range: (min, max, step),
        ..
    } in PARAMS
    {
        let x = field(p);
        *x = ((*x * 2. / step as f32).round() * step as f32).clamp(min as f32, max as f32) / 2.;
    }
}
impl StreamDsp {
    pub fn samples(&mut self, input: Option<&[f32]>) -> Vec<f32> {
        let bytes = match input {
            Some(block) => self.process(block),
            None => self.finish(),
        };
        bytes
            .chunks_exact(2)
            .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32768.)
            .collect()
    }
}

pub struct Clip {
    pub pcm: Arc<[f32]>,
    pub rate: u32,
    pub stats: String,
    pub clipped: usize,
    pub wave: Vec<(f32, f32)>,
}
impl Clip {
    pub fn new(samples: Vec<f32>, rate: u32) -> Result<Self, String> {
        if samples.is_empty() {
            return Err("没有录到声音，请重新录音".into());
        }
        let mut ebu = EbuR128::new(1, rate, Mode::I).map_err(|e| e.to_string())?;
        ebu.add_frames_f32(&samples).map_err(|e| e.to_string())?;
        let lufs = ebu.loudness_global().map_err(|e| e.to_string())?;
        let peak = samples.iter().map(|s| s.abs()).fold(0f32, f32::max);
        let level = |x: f32| {
            if x.is_finite() {
                format!("{x:.1}")
            } else {
                "−∞".into()
            }
        };
        let clipped = samples.iter().filter(|&&s| s.abs() >= 0.999).count();
        let stats = format!(
            "LUFS {}｜RMS {} dB｜峰值 {} dB",
            level(lufs as f32),
            level(lin_to_db(rms(&samples))),
            level(lin_to_db(peak))
        );
        let wave = samples
            .chunks(samples.len().div_ceil(860))
            .map(|block| {
                block
                    .iter()
                    .fold((0f32, 0f32), |(low, high), &s| (low.min(s), high.max(s)))
            })
            .collect();
        Ok(Self {
            pcm: samples.into(),
            rate,
            stats,
            clipped,
            wave,
        })
    }
    pub fn processed(
        &self,
        params: DspParams,
        cancel: &crate::cancellation::CancellationFlag,
    ) -> Result<Self, String> {
        let mut dsp = StreamDsp::new(params, self.rate);
        let mut pcm = Vec::new();
        for block in self.pcm.chunks(4096) {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return Err("已取消处理".into());
            }
            pcm.extend(dsp.samples(Some(block)));
        }
        pcm.extend(dsp.samples(None));
        Self::new(pcm, OUTPUT_RATE)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_follows_live_packets_including_the_last_partial_frame() {
        let settings: crate::application::Preferences = serde_json::from_str("{}").unwrap();
        let mut p = settings.dsp;
        assert_eq!(p, DspParams::default());
        p.bass_gain_db = 20.;
        p.peak_limit_dbfs = -5.;
        normalize(&mut p);
        assert_eq!(p.bass_gain_db, 12.);
        let src = Clip::new(
            (0..22070).map(|i| (i as f32 * 0.02).sin() * 0.2).collect(),
            44100,
        )
        .unwrap();
        let mut live = StreamDsp::new(p.clone(), src.rate);
        let mut samples = src
            .pcm
            .chunks(319)
            .flat_map(|v| live.samples(Some(v)))
            .collect::<Vec<_>>();
        samples.extend(live.samples(None));
        let out = src.processed(p, &Default::default()).unwrap();
        assert_eq!(out.pcm.as_ref(), samples.as_slice());
        assert_eq!(samples.len(), 8007);
        assert!(out.wave.iter().any(|&(lo, hi)| lo < 0. && hi > 0.));
        assert_eq!(out.clipped, 0);
    }
}
