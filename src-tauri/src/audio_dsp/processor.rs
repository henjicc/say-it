use ebur128::{EbuR128, Mode};
use nnnoiseless::DenoiseState;
use serde::{Deserialize, Serialize};

const FRAME: usize = 480; // 48kHz 下 10ms
const RATE_48K: u32 = 48_000;
const RATE_16K: u32 = 16_000;
/// 响度极低（接近数字静音）时不再据此调增益，避免把纯底噪顶上来。
/// 这里不能太高：远麦克风的弱语音可能低于 -50 LUFS，实时链路仍应把它拉起来。
const SILENCE_LUFS: f32 = -90.0;
/// 简单两段搁架 EQ 的固定拐点频率：低于/高于该频率的部分整体提升或衰减。
const EQ_BASS_FREQ: f32 = 150.0;
const EQ_TREBLE_FREQ: f32 = 4000.0;
const EQ_SHELF_Q: f32 = 0.707;

fn d_strength() -> f32 {
    1.0
}
fn d_target() -> f32 {
    -20.0
}
fn d_peak() -> f32 {
    -1.0
}
fn d_maxgain() -> f32 {
    50.0
}
fn d_vad() -> f32 {
    0.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DspParams {
    /// 是否启用 RNNoise 降噪。默认关闭：远场/低电平模拟测试中，降噪留下的失真让本地与云端识别的字错率
    /// 明显上升（远场 4.9% → 15.6%），不如直接交给识别模型。
    #[serde(default)]
    pub denoise_enabled: bool,
    /// 降噪强度（干/湿混合，0=不降噪，1=全降噪）。RNNoise 输出比输入晚一帧，干声同样延迟一帧再混合，
    /// 否则两路错开 10ms 相加会形成每 100Hz 一个凹口的梳状失真。
    #[serde(default = "d_strength")]
    pub denoise_strength: f32,
    /// 目标整体响度（LUFS），归一化把语音拉到这个水平。
    #[serde(default = "d_target")]
    pub target_lufs: f32,
    /// 输出峰值上限（dBFS），硬限幅避免削波。
    #[serde(default = "d_peak")]
    pub peak_limit_dbfs: f32,
    /// 最大允许提升的增益（dB），防止把近似静音的底噪放大过头。
    #[serde(default = "d_maxgain")]
    pub max_gain_db: f32,
    /// 语音门：RNNoise 给出的 VAD 概率低于此值的帧直接静音（0=关闭，需开降噪才生效）。
    #[serde(default = "d_vad")]
    pub vad_gate: f32,
    /// 低频搁架增益（dB），拐点约 150Hz，正值增厚、负值减薄。0=不调整。
    #[serde(default)]
    pub bass_gain_db: f32,
    /// 高频搁架增益（dB），拐点约 4000Hz，正值提亮、负值柔化。0=不调整。
    #[serde(default)]
    pub treble_gain_db: f32,
}

impl Default for DspParams {
    fn default() -> Self {
        Self {
            denoise_enabled: false,
            denoise_strength: d_strength(),
            target_lufs: d_target(),
            peak_limit_dbfs: d_peak(),
            max_gain_db: d_maxgain(),
            vad_gate: d_vad(),
            bass_gain_db: 0.0,
            treble_gain_db: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    /// RBJ Audio EQ Cookbook 低频搁架系数。
    fn low_shelf(rate: f32, freq: f32, gain_db: f32, q: f32) -> Self {
        if gain_db == 0.0 {
            return Self::identity();
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / rate;
        let (sin_w0, cos_w0) = w0.sin_cos();
        let alpha = sin_w0 / 2.0 * ((a + 1.0 / a) * (1.0 / q - 1.0) + 2.0).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha;
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    /// RBJ Audio EQ Cookbook 高频搁架系数。
    fn high_shelf(rate: f32, freq: f32, gain_db: f32, q: f32) -> Self {
        if gain_db == 0.0 {
            return Self::identity();
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f32::consts::PI * freq / rate;
        let (sin_w0, cos_w0) = w0.sin_cos();
        let alpha = sin_w0 / 2.0 * ((a + 1.0 / a) * (1.0 / q - 1.0) + 2.0).sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha;
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
}

struct Biquad {
    c: BiquadCoeffs,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn new(c: BiquadCoeffs) -> Self {
        Self {
            c,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let c = self.c;
        let y = c.b0 * x + c.b1 * self.x1 + c.b2 * self.x2 - c.a1 * self.y1 - c.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// 简单两段搁架 EQ（低频 + 高频），对应设置里"调整高低频"的诉求。
/// 增益为 0 时对应恒等系数，`active` 直接跳过处理，零开销也不引入浮点误差。
struct ShelfEq {
    bass: Biquad,
    treble: Biquad,
    active: bool,
}

impl ShelfEq {
    fn new(rate: f32, bass_gain_db: f32, treble_gain_db: f32) -> Self {
        Self {
            bass: Biquad::new(BiquadCoeffs::low_shelf(
                rate,
                EQ_BASS_FREQ,
                bass_gain_db,
                EQ_SHELF_Q,
            )),
            treble: Biquad::new(BiquadCoeffs::high_shelf(
                rate,
                EQ_TREBLE_FREQ,
                treble_gain_db,
                EQ_SHELF_Q,
            )),
            active: bass_gain_db != 0.0 || treble_gain_db != 0.0,
        }
    }

    fn process_slice(&mut self, samples: &mut [f32]) {
        if !self.active {
            return;
        }
        for s in samples.iter_mut() {
            *s = self.treble.process(self.bass.process(*s));
        }
    }
}

fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

fn lin_to_db(x: f32) -> f32 {
    if x <= 1e-9 {
        f32::NEG_INFINITY
    } else {
        20.0 * x.log10()
    }
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum = samples.iter().fold(0.0, |acc, &x| acc + x * x);
    (sum / samples.len() as f32).sqrt()
}

type RecordingSink = Box<dyn FnMut(&[f32], &[u8]) + Send + Sync>;

/// 实时流式处理器：把麦克风原始音频转成可直接送 ASR 的 16k PCM16。
/// 内部维持降噪状态、动量响度计与平滑增益，跨多次 `process` 连续。
pub struct StreamDsp {
    params: DspParams,
    denoise: Option<Box<DenoiseState<'static>>>,
    eq: ShelfEq,
    meter: EbuR128,
    gain: f32,
    in_rate: u32,
    input_samples: u64,
    output_samples: u64,
    finished: bool,
    // 线性重采样到 48k 的连续状态（仅非 48k 时使用）。
    rs_step: f64,
    rs_t: f64,
    rs_prev: f32,
    rs_init: bool,
    rs_in_idx: u64,
    // 只积累当前 10ms 帧；输入包再大也不扩展处理工作区。
    buf48: [f32; FRAME],
    filled48: usize,
    denoise_input: [f32; FRAME],
    denoise_output: [f32; FRAME],
    dry_delay: [f32; FRAME],
    decimator: Decimator3,
    peak_lin: f32,
    dev_record: Option<RecordingSink>,
}

/// 底噪估计每秒最多抬升的幅度。说话时音节间隙会把估计拉回底噪，持续说话不会被当成底噪。
const NOISE_FLOOR_RISE_DB_PER_SEC: f32 = 3.0;
/// 开始采集后的头两秒快速爬升，尽快从保守的初值追上真实底噪。
const NOISE_FLOOR_FAST_RISE_DB_PER_SEC: f32 = 30.0;
/// 波形从高出底噪 6dB 开始显示，到 12dB 显示满幅。
const DISPLAY_OVER_NOISE_FLOOR: f32 = 2.0;
/// 低于这个电平视为数字静音（设备刚启动、静音键），不参与底噪估计。
const NOISE_FLOOR_MIN: f32 = 1e-5;

/// 按原始采集电平跟踪底噪，只用于静音判断和波形显示，不改变送去识别的音频。
///
/// 固定阈值在底噪大的环境里永远判不出静音；这里改为相对底噪判断。
pub(crate) struct NoiseFloor {
    floor: Option<f32>,
    elapsed: f32,
    fast_seconds: f32,
}

impl NoiseFloor {
    pub(crate) fn with_fast_seconds(fast_seconds: f32) -> Self {
        Self {
            floor: None,
            elapsed: 0.0,
            fast_seconds,
        }
    }

    pub(crate) fn update(&mut self, level: f32, seconds: f32) {
        if level <= NOISE_FLOOR_MIN {
            return;
        }
        let rise = if self.elapsed < self.fast_seconds {
            NOISE_FLOOR_FAST_RISE_DB_PER_SEC
        } else {
            NOISE_FLOOR_RISE_DB_PER_SEC
        };
        self.elapsed += seconds;
        self.floor = Some(match self.floor {
            // 第一块可能已经在说话，先按低 12dB 估计，头两秒快速爬到真实底噪。
            None => level / 4.0,
            Some(floor) => level.min(floor * 10f32.powf(rise * seconds / 20.0)),
        });
    }

    fn floor(&self) -> f32 {
        self.floor.unwrap_or(NOISE_FLOOR_MIN)
    }

    /// 波形显示的缩放：高出底噪 6dB 以内为 0，12dB 以上为 1，中间平滑过渡。
    pub(crate) fn display_gain(&self, level: f32) -> f32 {
        let t = ((level / self.floor() - DISPLAY_OVER_NOISE_FLOOR) / DISPLAY_OVER_NOISE_FLOOR)
            .clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    pub(crate) fn elapsed_seconds(&self) -> f32 {
        self.elapsed
    }
}

/// 预览测音初始底噪收敛窗口：NoiseFloor 首帧按 low-12dB 估计并以 30dB/s 爬升，
/// 约 0.21s 即压平安静环境的稳态底噪，0.45s 爬满 13.5dB 完成收敛并切回慢速 3dB/s，
/// 既避免刚打开页面瞬间跳起，也不会把紧接着说出的连续话语当成底噪压掉。
const PREVIEW_WARMUP_SECONDS: f32 = 0.25;
const PREVIEW_FAST_FLOOR_SECONDS: f32 = 0.45;

fn pcm16le_rms(bytes: &[u8]) -> f32 {
    let count = bytes.len() / 2;
    if count == 0 {
        return 0.0;
    }
    let sum: f32 = bytes
        .chunks_exact(2)
        .map(|chunk| {
            let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
            sample * sample
        })
        .sum();
    (sum / count as f32).sqrt()
}

/// 与实时语音输入波形同源的麦克风测音处理器：
/// 经过同一套 StreamDsp（降噪 / EQ / EBU R128 响度归一化）并按 NoiseFloor 压掉安静底噪。
pub(crate) struct VoiceLevelMeter {
    dsp: StreamDsp,
    noise_floor: NoiseFloor,
    sample_rate: u32,
}

impl VoiceLevelMeter {
    pub(crate) fn new(params: DspParams, sample_rate: u32) -> Self {
        let sample_rate = if sample_rate == 0 {
            RATE_48K
        } else {
            sample_rate
        };
        Self {
            dsp: StreamDsp::new(params, sample_rate),
            noise_floor: NoiseFloor::with_fast_seconds(PREVIEW_FAST_FLOOR_SECONDS),
            sample_rate,
        }
    }

    pub(crate) fn push(&mut self, samples: &[f32]) -> Option<f32> {
        self.levels(samples).map(|(display, _)| display)
    }

    /// 同一帧的波形显示电平和断流判定使用的处理后 RMS。底噪抑制只作用于显示。
    pub(crate) fn levels(&mut self, samples: &[f32]) -> Option<(f32, f32)> {
        if samples.is_empty() {
            return None;
        }
        let raw_rms = rms(samples);
        self.noise_floor
            .update(raw_rms, samples.len() as f32 / self.sample_rate as f32);
        let processed = self.dsp.process(samples);
        if processed.is_empty() {
            return None;
        }
        let rms = pcm16le_rms(&processed);
        let display = if self.noise_floor.elapsed_seconds() < PREVIEW_WARMUP_SECONDS {
            0.0
        } else {
            rms * self.noise_floor.display_gain(raw_rms)
        };
        Some((display, rms))
    }
}

const DECIMATOR_TAPS: usize = 97;

/// 48k→16k 抗混叠抽取：Blackman 窗 sinc 低通（截止 7kHz，约 8.4kHz 起进入阻带）后每 3 点取 1 点。
/// 简单的三点平均挡不住 8kHz 以上的成分，它们会折回语音频段，实测会抬高远场识别的字错率。
/// 群延迟 48 个 48k 样本（1ms）。
struct Decimator3 {
    taps: [f32; DECIMATOR_TAPS],
    history: [f32; DECIMATOR_TAPS],
    next: usize,
    phase: u8,
}

impl Decimator3 {
    fn coefficients() -> &'static [f32; DECIMATOR_TAPS] {
        static TAPS: std::sync::OnceLock<[f32; DECIMATOR_TAPS]> = std::sync::OnceLock::new();
        TAPS.get_or_init(|| {
            let mut taps = [0f32; DECIMATOR_TAPS];
            let m = (DECIMATOR_TAPS - 1) as f32 / 2.0;
            let cutoff = 7_000.0 / RATE_48K as f32;
            let pi = std::f32::consts::PI;
            for (n, tap) in taps.iter_mut().enumerate() {
                let x = n as f32 - m;
                let sinc = if x == 0.0 {
                    2.0 * cutoff
                } else {
                    (2.0 * pi * cutoff * x).sin() / (pi * x)
                };
                let phase = 2.0 * pi * n as f32 / (DECIMATOR_TAPS - 1) as f32;
                *tap = sinc * (0.42 - 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos());
            }
            let sum: f32 = taps.iter().sum();
            taps.iter_mut().for_each(|tap| *tap /= sum);
            taps
        })
    }

    fn new() -> Self {
        Self {
            taps: *Self::coefficients(),
            history: [0.0; DECIMATOR_TAPS],
            next: 0,
            phase: 0,
        }
    }

    fn push(&mut self, sample: f32) -> Option<f32> {
        self.history[self.next] = sample;
        self.next = (self.next + 1) % DECIMATOR_TAPS;
        self.phase += 1;
        if self.phase < 3 {
            return None;
        }
        self.phase = 0;
        // history[next..] 是较旧的一段，history[..next] 是较新的一段；系数对称，按先旧后新相乘即可。
        let (newest, oldest) = self.history.split_at(self.next);
        Some(
            oldest
                .iter()
                .chain(newest)
                .zip(&self.taps)
                .map(|(x, h)| x * h)
                .sum(),
        )
    }
}

/// 自适应增益的一阶平滑系数：越大收敛越快。
///
/// 抬高增益（`desired > current`，通常是进入安静段）走慢速，避免静默期把底噪迅速
/// 放大造成抽气感；压低增益（进入说话段）走快速，好让增益尽快跟上、避免被
/// `peak_lin` 硬钳削平。
///
/// 这两个方向**不能写反**：反过来的话静默期增益会飞快爬到 `max_gain_db` 顶格，
/// 用户开口后又迟迟落不下来，每句话开头约一秒被硬削波，首字识别率明显下降。
/// 该链路在 local/plugin/sdk/apple 全部实时识别路径上，且默认参数即生效。
const GAIN_RISE_COEFF: f32 = 0.03;
const GAIN_FALL_COEFF: f32 = 0.08;

fn gain_smoothing_coeff(desired: f32, current: f32) -> f32 {
    if desired > current {
        GAIN_RISE_COEFF
    } else {
        GAIN_FALL_COEFF
    }
}

impl StreamDsp {
    pub fn new(params: DspParams, in_rate: u32) -> Self {
        let meter = EbuR128::new(1, RATE_48K, Mode::M).expect("ebur128 init");
        let peak_lin = db_to_lin(params.peak_limit_dbfs);
        let in_rate = if in_rate == 0 { RATE_48K } else { in_rate };
        let eq = ShelfEq::new(RATE_48K as f32, params.bass_gain_db, params.treble_gain_db);
        let denoise = params.denoise_enabled.then(DenoiseState::new);
        Self {
            params,
            denoise,
            eq,
            meter,
            gain: 1.0,
            in_rate,
            input_samples: 0,
            output_samples: 0,
            finished: false,
            rs_step: in_rate as f64 / RATE_48K as f64,
            rs_t: 0.0,
            rs_prev: 0.0,
            rs_init: false,
            rs_in_idx: 0,
            buf48: [0.0; FRAME],
            filled48: 0,
            denoise_input: [0.0; FRAME],
            denoise_output: [0.0; FRAME],
            dry_delay: [0.0; FRAME],
            decimator: Decimator3::new(),
            peak_lin,
            dev_record: None,
        }
    }

    /// 输入麦克风原始 f32，输出 16k PCM16；不足一帧留到下次调用，不补零。
    pub fn process(&mut self, input: &[f32]) -> Vec<u8> {
        let bytes = self.process_input(input);
        if let Some(record) = self.dev_record.as_mut() {
            record(input, &bytes);
        }
        bytes
    }

    fn process_input(&mut self, input: &[f32]) -> Vec<u8> {
        if input.is_empty() || self.finished {
            return Vec::new();
        }
        self.input_samples += input.len() as u64;
        // 只为本次返回的 PCM 预留空间；估计值不参与重采样或输出长度计算。
        let estimated48 = if self.in_rate == RATE_48K {
            input.len()
        } else {
            (input.len() as f64 * RATE_48K as f64 / self.in_rate as f64).ceil() as usize
        };
        let frames = estimated48.saturating_add(self.filled48) / FRAME;
        let mut bytes = Vec::with_capacity(frames.saturating_mul(FRAME / 3 * 2));
        if self.in_rate == RATE_48K {
            let mut remaining = input;
            while !remaining.is_empty() {
                let count = remaining.len().min(FRAME - self.filled48);
                self.buf48[self.filled48..self.filled48 + count]
                    .copy_from_slice(&remaining[..count]);
                self.filled48 += count;
                remaining = &remaining[count..];
                if self.filled48 == FRAME {
                    self.process_frame(&mut bytes);
                    self.filled48 = 0;
                }
            }
        } else {
            // 保留原实现的累计位置和运算顺序，改变分包不能改变插值相位。
            for &x in input {
                if !self.rs_init {
                    self.rs_init = true;
                    self.rs_prev = x;
                    self.rs_in_idx = 1;
                    self.rs_t = self.rs_step;
                    self.push_resampled(x, &mut bytes);
                    continue;
                }
                let cur = self.rs_in_idx as f64;
                while self.rs_t <= cur {
                    let frac = (self.rs_t - (cur - 1.0)) as f32;
                    self.push_resampled(self.rs_prev + (x - self.rs_prev) * frac, &mut bytes);
                    self.rs_t += self.rs_step;
                }
                self.rs_prev = x;
                self.rs_in_idx += 1;
            }
        }
        self.output_samples += (bytes.len() / 2) as u64;
        bytes
    }

    /// 正常结束时输出重采样和不足一帧的尾部；补齐计算帧，但不延长音频时长。
    /// 取消时不调用。重复结束不重复发送，结束后也不再接收音频。
    pub fn finish(&mut self) -> Vec<u8> {
        let bytes = self.finish_output();
        if let Some(record) = self.dev_record.as_mut() {
            record(&[], &bytes);
        }
        bytes
    }

    fn finish_output(&mut self) -> Vec<u8> {
        if self.finished {
            return Vec::new();
        }
        self.finished = true;
        let rounded_length = |rate: u32| {
            (self.input_samples * u64::from(rate) + u64::from(self.in_rate / 2))
                / u64::from(self.in_rate)
        };
        let remaining = rounded_length(RATE_16K).saturating_sub(self.output_samples) as usize;
        let missing48 = rounded_length(RATE_48K)
            .saturating_sub(self.output_samples * 3 + self.filled48 as u64);
        let mut bytes = Vec::with_capacity(FRAME / 3 * 2);
        // 最后一输入样本之后没有下一个插值端点，按离线重采样规则延展末值。
        for _ in 0..missing48 {
            self.push_resampled(self.rs_prev, &mut bytes);
        }
        if bytes.len() / 2 < remaining {
            self.buf48[self.filled48..].fill(0.0);
            self.filled48 = FRAME;
            self.process_frame(&mut bytes);
        }
        self.filled48 = 0;
        bytes.truncate(remaining * 2);
        self.output_samples += (bytes.len() / 2) as u64;
        bytes
    }

    #[inline]
    fn push_resampled(&mut self, sample: f32, bytes: &mut Vec<u8>) {
        self.buf48[self.filled48] = sample;
        self.filled48 += 1;
        if self.filled48 == FRAME {
            self.process_frame(bytes);
            self.filled48 = 0;
        }
    }

    fn process_frame(&mut self, bytes: &mut Vec<u8>) {
        debug_assert_eq!(self.filled48, FRAME);
        if self.params.denoise_enabled {
            let denoise = self.denoise.get_or_insert_with(DenoiseState::new);
            for j in 0..FRAME {
                self.denoise_input[j] = self.buf48[j] * 32768.0;
            }
            let vad = denoise.process_frame(&mut self.denoise_output, &self.denoise_input);
            let vadg = if self.params.vad_gate > 0.0 && vad < self.params.vad_gate {
                0.0
            } else {
                1.0
            };
            let strength = self.params.denoise_strength;
            for j in 0..FRAME {
                let wet = self.denoise_output[j] / 32768.0;
                let dry = std::mem::replace(&mut self.dry_delay[j], self.buf48[j]);
                self.buf48[j] = (dry * (1.0 - strength) + wet * strength) * vadg;
            }
        }
        self.eq.process_slice(&mut self.buf48);

        // 动量响度和每帧 RMS 回退、增益平滑的顺序保持不变。
        let _ = self.meter.add_frames_f32(&self.buf48);
        let meter_lufs = self
            .meter
            .loudness_momentary()
            .ok()
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .unwrap_or(f32::NEG_INFINITY);
        let frame_lufs = lin_to_db(rms(&self.buf48));
        let m = if meter_lufs > SILENCE_LUFS {
            meter_lufs
        } else {
            frame_lufs
        };
        let desired = if m > SILENCE_LUFS {
            let mut gdb = self.params.target_lufs - m;
            if gdb > self.params.max_gain_db {
                gdb = self.params.max_gain_db;
            }
            if gdb < -12.0 {
                gdb = -12.0;
            }
            db_to_lin(gdb)
        } else {
            self.gain
        };
        let coeff = gain_smoothing_coeff(desired, self.gain);
        self.gain += (desired - self.gain) * coeff;

        for &wet in &self.buf48 {
            let mut sample = wet * self.gain;
            if sample > self.peak_lin {
                sample = self.peak_lin;
            } else if sample < -self.peak_lin {
                sample = -self.peak_lin;
            }
            if let Some(value) = self.decimator.push(sample) {
                let value = value.clamp(-1.0, 1.0);
                let pcm = (if value < 0.0 {
                    value * 32768.0
                } else {
                    value * 32767.0
                }) as i16;
                bytes.extend_from_slice(&pcm.to_le_bytes());
            }
        }
    }
}

// 16k 是输出采样率常量，导出供主模块在日志里引用（统计时长）。
pub const OUTPUT_RATE: u32 = RATE_16K;
