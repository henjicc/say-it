//! 采集流留在所属线程。电平订阅只接收数值，预录只在听写结束后、保活期间保留。
use super::*;
use crate::application::MicHold;
use crate::audio_dsp::{DspParams, VoiceLevelMeter};
use std::{collections::VecDeque, time::Instant};
use tokio::sync::watch;

impl MicHold {
    pub const ALL: [Self; 7] = [
        Self::Off,
        Self::Minute,
        Self::FiveMinutes,
        Self::TenMinutes,
        Self::HalfHour,
        Self::Hour,
        Self::Always,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "用完即关",
            Self::Minute => "1 分钟",
            Self::FiveMinutes => "5 分钟",
            Self::TenMinutes => "10 分钟",
            Self::HalfHour => "30 分钟",
            Self::Hour => "1 小时",
            Self::Always => "一直保持（常开）",
        }
    }
    fn active(self, idle: Duration) -> bool {
        idle < Duration::from_secs(
            60 * match self {
                Self::Off => 0,
                Self::Minute => 1,
                Self::FiveMinutes => 5,
                Self::TenMinutes => 10,
                Self::HalfHour => 30,
                Self::Hour => 60,
                Self::Always => return true,
            },
        )
    }
}
#[derive(Clone, Copy, Default)]
pub struct Levels {
    pub display: f32,
    pub rms: f32,
}

type Meter = watch::Sender<Result<Levels, String>>;
enum Command {
    Configure(String, MicHold),
    Meter(String, DspParams, Meter),
    Begin(String, bool, mpsc::Sender<Result<Capture, String>>),
    End,
}
#[derive(Clone, Default)]
pub(crate) struct Input(Option<mpsc::Sender<Command>>);
pub(super) struct Session(mpsc::Sender<Command>);
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.0.send(Command::End);
    }
}
impl Input {
    pub fn new() -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("dictation-input".into())
            .spawn(move || run(rx))
            .map_err(|e| format!("无法启动麦克风：{e}"))?;
        Ok(Self(Some(tx)))
    }
    fn channel(&self) -> Result<&mpsc::Sender<Command>, String> {
        self.0.as_ref().ok_or_else(|| "麦克风不可用".into())
    }
    pub fn configure(&self, name: String, hold: MicHold) -> Result<(), String> {
        self.channel()?
            .send(Command::Configure(name, hold))
            .map_err(|_| "麦克风线程已退出".into())
    }
    pub fn meter(
        &self,
        name: String,
        params: DspParams,
    ) -> Result<watch::Receiver<Result<Levels, String>>, String> {
        let (tx, rx) = watch::channel(Ok(Levels::default()));
        self.channel()?
            .send(Command::Meter(name, params, tx))
            .map_err(|_| "无法监听输入电平")?;
        Ok(rx)
    }
    pub(super) fn record(&self, name: String, preroll: bool) -> Result<(Session, Capture), String> {
        let channel = self.channel()?;
        let (tx, rx) = mpsc::channel();
        channel
            .send(Command::Begin(name, preroll, tx))
            .map_err(|_| "无法开始录音")?;
        let capture = rx.recv().map_err(|_| "麦克风线程已退出")??;
        Ok((Session(channel.clone()), capture))
    }
}

fn current_input_device_names() -> Option<Vec<String>> {
    let mut names: Vec<String> = cpal::default_host()
        .input_devices()
        .ok()?
        .filter_map(|d| d.name().ok())
        .collect();
    names.sort();
    Some(names)
}

fn should_retry_fallback_device(
    requested: &str,
    actual: &str,
    fallback_devices: &mut Option<Vec<String>>,
    current_devices: Option<Vec<String>>,
) -> bool {
    if requested.is_empty() || actual == requested {
        return false;
    }
    let Some(current) = current_devices else {
        return false;
    };
    if !current.iter().any(|n| n == requested) {
        *fallback_devices = Some(current);
        return false;
    }
    // 选定命名设备在打开时已出现却仍回退到默认设备（如被独占/不兼容），
    // 仅在输入设备列表发生真实变化（热插拔）后重试切回，防止每 500ms 死循环销毁重建。
    match fallback_devices.as_deref() {
        Some(prev) if prev == current.as_slice() => false,
        _ => true,
    }
}

struct Live {
    name: String,
    actual_name: String,
    fallback_devices: Option<Vec<String>>,
    device: cpal::Device,
    _stream: cpal::Stream,
    capture: Capture,
    sink: Option<mpsc::SyncSender<Result<Chunk, String>>>,
    meter: Option<(Meter, DspParams, VoiceLevelMeter)>,
    idle: Option<Instant>,
    buffer: VecDeque<f32>,
    last_level: Instant,
    last_device_check: Instant,
}
impl Live {
    fn open(name: String) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        crate::macos_native::ensure_microphone_access()?;
        let (device, fmt) = Device::Input(name.clone()).config()?;
        let actual_name = device.name().unwrap_or_default();
        let fallback_devices = (!name.is_empty() && actual_name != name)
            .then(current_input_device_names)
            .flatten();
        let (stream, capture) = Device::open_stream(&device, fmt)?;
        stream.play().map_err(|e| e.to_string())?;
        let now = Instant::now();
        Ok(Self {
            name,
            actual_name,
            fallback_devices,
            device,
            _stream: stream,
            capture,
            sink: None,
            meter: None,
            idle: None,
            buffer: VecDeque::new(),
            last_level: now,
            last_device_check: now,
        })
    }
    fn matches_input(&mut self, name: &str) -> bool {
        if self.name != name {
            return false;
        }
        if !name.is_empty() {
            if self.actual_name == name {
                return true;
            }
            if should_retry_fallback_device(
                name,
                &self.actual_name,
                &mut self.fallback_devices,
                current_input_device_names(),
            ) {
                return false;
            }
        }
        let Some(default) = cpal::default_host().default_input_device() else {
            return false;
        };
        if !self.actual_name.is_empty()
            && default.name().ok().as_deref() != Some(self.actual_name.as_str())
        {
            return false;
        }
        #[cfg(target_os = "macos")]
        use cpal::platform::DeviceInner::CoreAudio as Inner;
        #[cfg(windows)]
        use cpal::platform::DeviceInner::Wasapi as Inner;
        matches!((self.device.as_inner(),default.as_inner()), (Inner(previous),Inner(current)) if previous==current)
    }
    fn begin(&mut self, preroll: bool) -> Result<Capture, String> {
        let rate = self.capture.rate;
        let converter = MonoResampler::new(rate)?;
        let (tx, rx) = mpsc::sync_channel(100);
        if preroll && !self.buffer.is_empty() {
            let samples = self.buffer.drain(..).collect();
            tx.send(Ok(Chunk {
                at: Instant::now(),
                samples,
            }))
            .map_err(|_| "预录传送失败")?;
        } else {
            self.buffer.clear();
            while self.capture.rx.try_recv().is_ok() {}
        }
        self.idle = None;
        self.sink = Some(tx);
        Ok(Capture {
            rate,
            converter,
            rx,
            overrun: self.capture.overrun.clone(),
        })
    }
    fn read(&mut self) -> Result<(), String> {
        if self.capture.overrun.load(Ordering::Acquire) {
            return Err("麦克风输入缓冲已满".into());
        }
        while let Some(chunk) = match self.capture.rx.try_recv() {
            Ok(chunk) => Some(chunk?),
            Err(mpsc::TryRecvError::Disconnected) => return Err("麦克风已断开".into()),
            Err(mpsc::TryRecvError::Empty) => None,
        } {
            if let Some((meter, _, processor)) = &mut self.meter
                && let Some((display, rms)) = processor.levels(&chunk.samples)
                && self.last_level.elapsed() >= Duration::from_millis(45)
            {
                let _ = meter.send(Ok(Levels {
                    display: (display.sqrt() * 1.8).min(1.),
                    rms,
                }));
                self.last_level = Instant::now();
            }
            if let Some(sink) = &self.sink {
                if let Err(mpsc::TrySendError::Full(_)) = sink.try_send(Ok(chunk)) {
                    self.capture.overrun.store(true, Ordering::Release);
                    return Err("识别速度跟不上录音，已中止以避免丢字".into());
                }
            } else if self.idle.is_some() {
                retain_tail(&mut self.buffer, chunk.samples, self.capture.rate);
            }
        }
        Ok(())
    }
}
fn retain_tail(buffer: &mut VecDeque<f32>, samples: Vec<f32>, rate: u32) {
    buffer.extend(samples);
    buffer.drain(..buffer.len().saturating_sub(rate as usize * 300 / 1000));
}
fn run(commands: mpsc::Receiver<Command>) {
    let mut live = None::<Live>;
    // 设备异常可让流先于会话退出。收到对应的 End 前不把设备交给下一次录音。
    let mut recording = false;
    let mut hold = MicHold::Off;
    let mut selected = String::new();
    loop {
        let cmd = if live.is_some() {
            match commands.recv_timeout(Duration::from_millis(10)) {
                Ok(c) => Some(c),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => return,
            }
        } else {
            let Ok(c) = commands.recv() else { return };
            Some(c)
        };
        if let Some(cmd) = cmd {
            match cmd {
                Command::Configure(name, next) => {
                    selected = name;
                    hold = next;
                    if !recording && matches!(hold, MicHold::Always) {
                        if live
                            .as_mut()
                            .is_some_and(|v| v.meter.is_none() && !v.matches_input(&selected))
                        {
                            live = None;
                        }
                        if live.is_none()
                            && let Ok(mut opened) = Live::open(selected.clone())
                        {
                            opened.idle = Some(Instant::now());
                            live = Some(opened);
                        }
                    }
                }
                Command::Begin(_, _, reply) if recording => {
                    let _ = reply.send(Err("麦克风正在录音".into()));
                    continue;
                }
                Command::Meter(_, _, reply) if recording || reply.is_closed() => {
                    let _ = reply.send(Err("正在录音，电平预览已暂停".into()));
                    continue;
                }
                Command::End => {
                    recording = false;
                    if let Some(v) = &mut live {
                        if let Err(e) = v.read() {
                            if let Some(s) = &v.sink {
                                let _ = s.try_send(Err(e));
                            }
                            live = None;
                            continue;
                        }
                        v.sink = None;
                        v.idle = Some(Instant::now());
                    }
                }
                Command::Meter(ref name, _, _) | Command::Begin(ref name, _, _) => {
                    if live
                        .as_mut()
                        .is_some_and(|v| v.sink.is_none() && !v.matches_input(name))
                    {
                        live = None;
                    }
                    if live.is_none() {
                        match Live::open(name.clone()) {
                            Ok(v) => live = Some(v),
                            Err(e) => {
                                match cmd {
                                    Command::Meter(_, _, tx) => {
                                        let _ = tx.send(Err(e));
                                    }
                                    Command::Begin(_, _, tx) => {
                                        let _ = tx.send(Err(e));
                                    }
                                    _ => unreachable!(),
                                }
                                continue;
                            }
                        }
                    }
                    let v = live.as_mut().unwrap();
                    match cmd {
                        Command::Meter(_, params, tx) => {
                            let processor = VoiceLevelMeter::new(params.clone(), v.capture.rate);
                            v.meter = Some((tx, params, processor));
                        }
                        Command::Begin(_, preroll, tx) => {
                            let result = v.begin(preroll);
                            recording = result.is_ok();
                            if tx.send(result).is_err() && recording {
                                recording = false;
                                v.sink = None;
                            }
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
        let Some(v) = &mut live else { continue };
        if v.meter.as_ref().is_some_and(|(m, _, _)| m.is_closed()) {
            v.meter = None;
        }
        let has_meter = v.meter.is_some();
        let target_name = if has_meter {
            v.name.clone()
        } else {
            selected.clone()
        };
        let device_changed = target_name != v.name
            || (v.sink.is_none()
                && v.last_device_check.elapsed() >= Duration::from_millis(500)
                && {
                    v.last_device_check = Instant::now();
                    !v.matches_input(&target_name)
                });
        if v.idle
            .is_some_and(|i| !hold.active(i.elapsed()) || selected != v.name || device_changed)
        {
            v.idle = None;
            v.buffer.clear();
        }
        if v.sink.is_none() && (device_changed || (v.meter.is_none() && v.idle.is_none())) {
            let preserved_meter = v.meter.take();
            let reopen_always = !recording && matches!(hold, MicHold::Always);
            live = None;
            if let Some((meter_tx, params, _)) = preserved_meter {
                match Live::open(target_name) {
                    Ok(mut opened) => {
                        let processor = VoiceLevelMeter::new(params.clone(), opened.capture.rate);
                        opened.meter = Some((meter_tx, params, processor));
                        if reopen_always && opened.name == selected {
                            opened.idle = Some(Instant::now());
                        }
                        live = Some(opened);
                    }
                    Err(e) => {
                        let _ = meter_tx.send(Err(e));
                    }
                }
            } else if device_changed
                && reopen_always
                && let Ok(mut opened) = Live::open(selected.clone())
            {
                opened.idle = Some(Instant::now());
                live = Some(opened);
            }
        } else if let Err(e) = v.read() {
            if let Some((m, _, _)) = &v.meter {
                let _ = m.send(Err(e.clone()));
            }
            if let Some(s) = &v.sink {
                let _ = s.try_send(Err(e));
            }
            live = None;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_capture_does_not_end_the_active_recording() {
        let (tx, commands) = mpsc::channel();
        let input = Input(Some(tx));
        std::thread::scope(|scope| {
            let rejected = scope.spawn(|| input.record(String::new(), true).is_err());
            let Command::Begin(_, _, reply) = commands.recv_timeout(Duration::from_secs(2)).unwrap()
            else {
                panic!("expected Begin");
            };
            reply.send(Err("忙".into())).unwrap();
            assert!(rejected.join().unwrap());
            assert!(matches!(
                commands.try_recv(),
                Err(mpsc::TryRecvError::Empty)
            ));
        });
    }

    #[test]
    fn silence_threshold_follows_the_processed_recognition_signal() {
        let params = DspParams {
            peak_limit_dbfs: -12.,
            ..Default::default()
        };
        let mut meter = VoiceLevelMeter::new(params.clone(), 48000);
        let mut live = crate::audio_dsp::StreamDsp::new(params, 48000);
        let input: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.09).sin() * 0.9).collect();
        let samples = live.samples(Some(&input));
        let expected = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
        let (_, rms) = meter.levels(&input).unwrap();
        assert!(rms > 0. && rms < 0.26);
        assert_eq!(rms, expected);
    }

    #[test]
    fn release_during_model_load_preserves_buffered_audio() {
        let (input, commands) = mpsc::channel();
        let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let mut settings = Preferences::default();
        settings.cues.enabled = false;
        settings.mute_system_audio = false;
        let job = Job {
            page: Page::Dictation,
            source: Source::Live,
            mic: Input(Some(input)),
            settings,
            ask: Default::default(),
            tx,
            corrections: Vec::new(),
            command: String::new(),
            dev_screen: String::new(),
            credentials: None,
            cue_dir: None,
            stop: Arc::default(),
            cancel: Arc::default(),
        };
        let count = job
            .audio(
                || {
                    let Command::Begin(_, _, reply) =
                        commands.recv_timeout(Duration::from_secs(2)).unwrap()
                    else {
                        panic!()
                    };
                    let (audio, rx) = mpsc::channel();
                    reply
                        .send(Ok(Capture {
                            rate: 16000,
                            converter: MonoResampler::new(16000).unwrap(),
                            rx,
                            overrun: Arc::default(),
                        }))
                        .unwrap();
                    audio
                        .send(Ok(Chunk {
                            at: Instant::now(),
                            samples: vec![0.; 3200],
                        }))
                        .unwrap();
                    assert!(matches!(events.blocking_recv(), Some(Event::Recording)));
                    assert!(matches!(events.blocking_recv(), Some(Event::Level(_, _))));
                    job.stop.request();
                    assert!(matches!(
                        commands.recv_timeout(Duration::from_secs(2)),
                        Ok(Command::End)
                    ));
                    drop(audio);
                    Ok(0)
                },
                |count, pcm| {
                    *count += pcm.len();
                    Ok(())
                },
                None,
            )
            .unwrap();
        assert!(count > 0);
    }
    #[test]
    fn standby_keeps_only_the_last_300ms_across_packets() {
        let mut buf = VecDeque::new();
        retain_tail(&mut buf, vec![1.; 250], 1000);
        retain_tail(&mut buf, vec![2.; 200], 1000);
        assert_eq!(buf.len(), 300);
        assert_eq!((buf[99], buf[100]), (1., 2.));
        assert!(!MicHold::Off.active(Duration::ZERO));
        assert!(!MicHold::TenMinutes.active(Duration::from_secs(600)));
    }

    #[test]
    fn fallback_device_only_retries_after_input_device_list_changes() {
        let mut snapshot = Some(vec!["Built-in".to_owned(), "USB Mic".to_owned()]);
        // 打开时目标设备已在列表内但仍回退到默认设备：设备列表未变时不得每 500ms 触发重建。
        assert!(!should_retry_fallback_device(
            "USB Mic",
            "Built-in",
            &mut snapshot,
            Some(vec!["Built-in".to_owned(), "USB Mic".to_owned()]),
        ));
        // 拔掉目标设备后更新快照，仍不触发重建。
        assert!(!should_retry_fallback_device(
            "USB Mic",
            "Built-in",
            &mut snapshot,
            Some(vec!["Built-in".to_owned()]),
        ));
        assert_eq!(snapshot, Some(vec!["Built-in".to_owned()]));
        // 重新插回目标设备后，设备列表变化，立即触发切回目标设备。
        assert!(should_retry_fallback_device(
            "USB Mic",
            "Built-in",
            &mut snapshot,
            Some(vec!["Built-in".to_owned(), "USB Mic".to_owned()]),
        ));
        // 已匹配目标设备或选择默认设备时永不触发回退重试。
        assert!(!should_retry_fallback_device(
            "USB Mic",
            "USB Mic",
            &mut snapshot,
            Some(vec!["Built-in".to_owned(), "USB Mic".to_owned()]),
        ));
        assert!(!should_retry_fallback_device(
            "",
            "Built-in",
            &mut snapshot,
            Some(vec!["Built-in".to_owned()]),
        ));
    }
}
