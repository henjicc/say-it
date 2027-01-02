use super::*;
use application::{CueSettings, MicHold};
use nsh_core::platform::Lifecycle;
use picker::{Picker, dropdown};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

#[path = "../../src-tauri/src/desktop/cue_player/audio.rs"]
mod audio;
pub(crate) use audio::output::warm;

const TONES: [(&str, [&str; 2]); 11] = [
    ("经典", ["beep-up", "beep-down"]),
    ("双响", ["beep-double", "beep-double"]),
    ("水滴", ["drop-up", "drop-down"]),
    ("木琴", ["marimba-up", "marimba-down"]),
    ("低沉木琴", ["marimba-low-up", "marimba-low-down"]),
    ("玻璃铃", ["bell-high", "bell-low"]),
    ("轻敲", ["tick-up", "tick-down"]),
    ("柔和单音", ["soft-high", "soft-low"]),
    ("三连音", ["arp-up", "arp-down"]),
    ("无", ["none"; 2]),
    ("自定义文件", ["custom"; 2]),
];
pub const HOLD: [(u8, &str); 6] = [
    (1, "1 分钟"),
    (5, "5 分钟"),
    (10, "10 分钟"),
    (30, "30 分钟"),
    (60, "1 小时"),
    (0, "一直保持"),
];
const PLAY: &str = "M6 4v16l14-8z";
const FILES: [&str; 2] = ["start.wav", "end.wav"];
pub fn directory() -> Option<PathBuf> {
    crate::settings_ext::effective_data_dir().map(|d| d.join("cues"))
}
pub fn hold_label(minutes: u8) -> &'static str {
    HOLD.iter().find(|v| v.0 == minutes).unwrap().1
}
pub fn normalize(c: &mut CueSettings) {
    if !HOLD.iter().any(|v| v.0 == c.minutes) {
        c.minutes = CueSettings::default().minutes;
    }
    for (slot, id) in c.tones.iter_mut().enumerate() {
        if !TONES.iter().any(|v| v.1[slot] == id) {
            *id = TONES[0].1[slot].into();
        }
    }
}
pub fn configure(s: Studio) {
    let config = computed(move || {
        s.prefs
            .with(|p| (p.cues.enabled, p.cues.hold, p.cues.minutes))
    });
    effect(move || {
        let (enabled, hold, min) = config.get();
        let policy = match (enabled && hold, min) {
            (false, _) => audio::CueHold::Off,
            (_, 0) => audio::CueHold::Forever,
            (_, m) => audio::CueHold::For(Duration::from_secs(m as u64 * 60)),
        };
        audio::output::configure(enabled, policy);
    });
}
type Started = oneshot::Receiver<Duration>;
fn samples(dir: Option<&Path>, id: &str, slot: usize) -> Result<(Vec<f32>, u32), String> {
    let file;
    let bytes = if id == "custom" {
        use std::io::Read;
        let path = dir.ok_or("无法打开提示音目录")?.join(FILES[slot]);
        let mut data = Vec::new();
        let limit = crate::engine::MAX_CUE_INPUT_BYTES as usize;
        std::fs::File::open(path)
            .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut data))
            .map_err(|e| format!("无法读取自定义提示音：{e}"))?;
        if data.len() > limit {
            return Err("自定义提示音文件不能超过 20 MB".into());
        }
        file = data;
        &file[..]
    } else {
        audio::BUILTIN_CUES
            .iter()
            .find(|v| v.0 == id)
            .ok_or("未找到提示音")?
            .1
    };
    audio::pcm16_wav_to_mono(bytes)
        .filter(|(pcm, rate)| {
            !pcm.is_empty() && (8000..=192000).contains(rate) && pcm.len() <= *rate as usize * 60
        })
        .ok_or_else(|| "提示音文件格式错误".into())
}
pub fn play(dir: Option<&Path>, id: &str, slot: usize) -> Result<Option<Started>, String> {
    if id == "none" {
        return Ok(None);
    }
    let (pcm, rate) = samples(dir, id, slot)?;
    let (tx, rx) = oneshot::channel();
    if !audio::output::play(pcm, rate, Some(tx)) {
        return Err("提示音输出服务不可用".into());
    }
    Ok(Some(rx))
}

pub struct DelayedMute {
    started: Option<Started>,
    deadline: Option<Instant>,
    guard: Option<crate::system_mute::SystemMuteGuard>,
}
impl DelayedMute {
    pub fn new(started: Option<Started>) -> Self {
        let wait = started.is_some() && crate::system_mute::system_mute_affects_own_cues();
        Self {
            started,
            deadline: Some(Instant::now() + Duration::from_millis(if wait { 250 } else { 0 })),
            guard: None,
        }
    }
    // 在录音循环内轮询，录音提前结束时尚未执行的静音也随之取消。
    pub fn poll(&mut self) {
        let Some(deadline) = self.deadline else {
            return;
        };
        let now = Instant::now();
        if deadline > now {
            let Some(started) = &mut self.started else {
                return;
            };
            match started.try_recv() {
                Ok(length) => {
                    self.started = None;
                    let margin = if cfg!(target_os = "macos") { 30 } else { 70 };
                    self.deadline = Some(
                        now + length.min(Duration::from_millis(450))
                            + Duration::from_millis(margin),
                    );
                    return;
                }
                Err(oneshot::error::TryRecvError::Empty) => return,
                Err(oneshot::error::TryRecvError::Closed) => {}
            }
        }
        self.deadline = None;
        self.guard = crate::system_mute::acquire_system_mute();
    }
}

fn preview(s: Studio, id: String, slot: usize, error: Signal<String>) {
    if id != "none" {
        warm();
    }
    let dir = directory();
    let _ = error.try_set(String::new());
    s.spawn_app(async move {
        match nsh_core::element::blocking(move || play(dir.as_deref(), &id, slot))
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v)
        {
            Ok(Some(started)) => {
                if started.await.is_err() {
                    let _ = error.try_set("无法打开音频输出设备".into());
                }
            }
            Ok(None) => {}
            Err(e) => {
                let _ = error.try_set(e);
            }
        }
    });
}
fn preview_to_toast(s: Studio, id: String, slot: usize) {
    if id != "none" {
        warm();
    }
    let dir = directory();
    s.spawn_app(async move {
        match nsh_core::element::blocking(move || play(dir.as_deref(), &id, slot))
            .await
            .map_err(|e| e.to_string())
            .and_then(|v| v)
        {
            Ok(Some(started)) => {
                if started.await.is_err() {
                    let _ = s.message.try_set("无法打开音频输出设备".into());
                }
            }
            Ok(None) => {}
            Err(e) => {
                let _ = s.message.try_set(e);
            }
        }
    });
}
async fn import_custom_files(slots: &[usize]) -> Result<bool, String> {
    use nsh_core::file_dialog::{FileFilter, OpenDialog};
    let dialog = OpenDialog::files().filter(FileFilter::new(
        "音频文件",
        ["wav", "mp3", "flac", "ogg", "m4a", "aac", "opus"],
    ));
    let Some(file) = pick_paths(dialog).await?.and_then(|v| v.into_iter().next()) else {
        return Ok(false);
    };
    let _ = directory().ok_or("无法打开提示音目录")?;
    let targets: Vec<usize> = slots.to_vec();
    nsh_core::element::blocking(move || {
        let _write_guard = crate::settings_ext::try_enter_data_write()?;
        let dir = crate::settings_ext::cached_effective_data_dir()
            .map(|d| d.join("cues"))
            .ok_or("无法打开提示音目录")?;
        let data = engine::import_sound(&file)?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for slot in targets {
            services::write_private_file_atomically(&dir.join(FILES[slot]), &data)?;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(true)
}
async fn custom(slot: usize) -> Result<bool, String> {
    import_custom_files(&[slot]).await
}
pub(crate) fn tone_options() -> Vec<String> {
    TONES.iter().map(|(name, _)| (*name).to_owned()).collect()
}
pub(crate) fn tone_current(p: &application::Preferences) -> String {
    let start = TONES
        .iter()
        .find(|v| v.1[0] == p.cues.tones[0])
        .map_or(TONES[0].0, |v| v.0);
    let end = TONES
        .iter()
        .find(|v| v.1[1] == p.cues.tones[1])
        .map_or(TONES[0].0, |v| v.0);
    if start == end {
        start.to_owned()
    } else {
        format!("{start} / {end}")
    }
}
pub(crate) fn apply_simple_tone(s: Studio, index: usize) {
    let Some((_, ids)) = TONES.get(index).copied() else {
        return;
    };
    if ids[0] == "custom" {
        if s.preview {
            return;
        }
        if !s.can_save.get_untracked() {
            s.message.set("偏好不可保存，未更改提示音".into());
            return;
        }
        s.spawn_app(async move {
            match import_custom_files(&[0, 1]).await {
                Ok(true) => {
                    s.prefs
                        .update(|p| p.cues.tones = ["custom".into(), "custom".into()]);
                    preview_to_toast(s, "custom".into(), 0);
                }
                Ok(false) => {}
                Err(e) => {
                    let _ = s.message.try_set(e);
                }
            }
        });
        return;
    }
    s.prefs
        .update(|p| p.cues.tones = [ids[0].to_owned(), ids[1].to_owned()]);
    if !s.preview && ids[0] != "none" {
        preview_to_toast(s, ids[0].to_owned(), 0);
    }
}

pub fn meter(s: Studio) -> View {
    input_meter(s, None)
}

fn input_meter(s: Studio, threshold: Option<Signal<f32>>) -> View {
    let t = theme();
    let level = signal(0.);
    let speaking = signal(false);
    let error = signal(String::new());
    let mic_denied = signal(false);
    if !s.preview {
        effect(move || {
            let _ = (s.foreground.get(), lifecycle(), s.recheck.get());
            let _ = s.page.get();
            let _ = s.tab.get();
            mic_denied.set(crate::onboarding::microphone_permission_denied());
        });
    }
    if s.preview {
        #[cfg(windows)]
        if std::env::args_os().nth(11).is_some_and(|v| v == "meter") {
            let shown = screenshot::frame().unwrap_or(65.) / 100.;
            level.set(shown);
            if let Some(rms) = threshold {
                rms.set(shown / 10.);
            }
            speaking.set(true);
        }
    } else {
        let active = computed(move || {
            let shown = if threshold.is_some() {
                let sound_tab = if s.layout.get() == Layout::Pro {
                    1
                } else {
                    crate::panels::SIMPLE_SETTINGS_SOUND
                };
                s.page.get() == Page::Settings
                    && s.tab.get() == sound_tab
                    && s.modal.get().is_none()
            } else {
                s.modal.get() == Some(crate::onboarding::DIALOG)
            };
            (!s.audio_busy()
                && !mic_denied.get()
                && shown
                && s.foreground.get()
                && lifecycle() != Lifecycle::Background)
                .then(|| s.prefs.with(|p| (p.mic.clone(), p.dsp.clone())))
        });
        effect(move || {
            level.set(0.);
            if let Some(rms) = threshold {
                rms.set(0.);
            }
            speaking.set(false);
            error.set(String::new());
            let Some((device, params)) = active.get() else {
                return;
            };
            let mut rx = match s.input.get().meter(device, params) {
                Ok(v) => v,
                Err(e) => {
                    error.set(e);
                    return;
                }
            };
            spawn(async move {
                let mut last = None;
                while rx.changed().await.is_ok() {
                    let value = rx.borrow_and_update().clone();
                    match value {
                        Ok(v) => {
                            if v.display > 0.08 {
                                last = Some(Instant::now())
                            }
                            if let Some(rms) = threshold {
                                rms.try_set(v.rms);
                            }
                            if !level.try_set(v.display) {
                                break;
                            }
                            speaking.try_set(
                                last.is_some_and(|at| at.elapsed() < Duration::from_millis(800)),
                            );
                        }
                        Err(e) => {
                            error.try_set(format!("无法使用麦克风：{e}"));
                            level.try_set(0.);
                            if let Some(rms) = threshold {
                                rms.try_set(0.);
                            }
                            speaking.try_set(false);
                            break;
                        }
                    }
                }
            });
        });
    }
    view().child(dynamic(move || {
        if mic_denied.get() {
            return view()
                .my(px(4.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(t.err))
                .bg(rgb(blend(t.surface, t.err, 8)))
                .px(px(12.))
                .py(px(10.))
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    line(
                        "麦克风权限已被系统拒绝，当前无法录制声音。",
                        12.5,
                        t.err,
                    )
                    .flex_1()
                    .min_w(px(0.)),
                )
                .child(secondary("打开系统设置", move || {
                    let url = if cfg!(windows) {
                        "ms-settings:privacy-microphone"
                    } else {
                        "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
                    };
                    s.spawn_app(async move {
                        let _ = nsh_core::element::open_url(url).await;
                    });
                }));
        }
        view()
            .child(row(
                "输入电平",
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(12.))
                    .max_w(relative(0.7))
                    .child(
                        view()
                            .w(px(176.))
                            .min_w(px(42.))
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgb(t.line))
                            .child(
                                view()
                                    .h_full()
                                    .w(move || Length::from(relative(level.get())))
                                    .rounded_full()
                                    .bg(rgb(t.success))
                                    .transition()
                                    .duration(duration(80.)),
                            ),
                    )
                    .child(
                        view()
                            .w(px(56.))
                            .flex_none()
                            .items_end()
                            .child(dynamic(move || {
                                if speaking.get() {
                                    line("收音正常", 12., t.success)
                                } else {
                                    line("等待收音", 12., t.muted)
                                }
                            })),
                    ),
            ))
            .child(message(error))
    }))
}
fn message(error: Signal<String>) -> AnyElement {
    dynamic(move || {
        if error.get().is_empty() {
            view()
        } else {
            view().child(line(error.get(), 12., theme().err))
        }
    })
}
pub fn guide_wave_meter(
    s: Studio,
    active_step: impl Fn() -> bool + Copy + 'static,
    heard: Signal<bool>,
    error_out: Signal<Option<String>>,
) -> View {
    let t = theme();
    let level = signal(0.0_f32);
    if !s.preview {
        let active = computed(move || {
            (active_step()
                && !s.audio_busy()
                && s.foreground.get()
                && lifecycle() != Lifecycle::Background)
                .then(|| s.prefs.with(|p| (p.mic.clone(), p.dsp.clone())))
        });
        effect(move || {
            level.set(0.);
            error_out.set(None);
            let Some((device, params)) = active.get() else {
                return;
            };
            let mut rx = match s.input.get().meter(device, params) {
                Ok(v) => v,
                Err(e) => {
                    error_out.set(Some(e));
                    return;
                }
            };
            spawn(async move {
                while rx.changed().await.is_ok() {
                    match rx.borrow_and_update().clone() {
                        Ok(v) => {
                            if v.display > 0.08 {
                                let _ = heard.try_set(true);
                            }
                            if !level.try_set(v.display) {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = error_out.try_set(Some(e));
                            let _ = level.try_set(0.);
                            break;
                        }
                    }
                }
            });
        });
    }
    const WEIGHTS: [f32; 7] = [0.42, 0.72, 0.92, 1.0, 0.88, 0.68, 0.45];
    view()
        .flex_row()
        .items_center()
        .gap(px(5.))
        .h(px(26.))
        .children(WEIGHTS.into_iter().map(move |w| {
            view()
                .w(px(4.))
                .rounded_full()
                .bg(move || {
                    rgb(if heard.get() || level.get() > 0.08 {
                        t.success
                    } else {
                        t.edge
                    })
                })
                .h(move || {
                    let h = (5. + level.get().clamp(0., 1.) * 21. * w).round();
                    Length::from(px(h))
                })
                .transition()
                .duration(duration(75.))
        }))
}

pub fn panel(s: Studio, pro: bool) -> View {
    let rms = signal(0.);
    let sub_rms = signal(0.);
    if pro && !s.preview {
        // 实时字幕静音断流电平独立绑定字幕音源（若字幕源与听写麦克风一致则复用 rms；否则另采字幕源电平）。
        let sub_active = computed(move || {
            let shown = s.page.get() == Page::Settings
                && s.tab.get() == 1
                && s.modal.get().is_none()
                && !s.audio_busy()
                && s.foreground.get()
                && lifecycle() != Lifecycle::Background;
            shown.then(|| {
                s.prefs.with(|p| {
                    let sub_dev = engine::Device::selected(p, Page::Captions);
                    let same_mic = matches!(&sub_dev, engine::Device::Input(n) if *n == p.mic);
                    (sub_dev, same_mic, p.dsp.clone())
                })
            })
        });
        effect(move || {
            let Some((sub_dev, same_mic, params)) = sub_active.get() else {
                sub_rms.set(0.);
                return;
            };
            if same_mic {
                return;
            }
            match sub_dev {
                engine::Device::Input(name) => {
                    if let Ok(mut rx) = s.input.get().meter(name, params) {
                        spawn(async move {
                            while rx.changed().await.is_ok() {
                                if let Ok(v) = rx.borrow_and_update().clone() {
                                    if !sub_rms.try_set(v.rms) {
                                        break;
                                    }
                                }
                            }
                        });
                    }
                }
                engine::Device::Output(name) => {
                    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let stop_clean = stop.clone();
                    cleanup(move || stop_clean.store(true, std::sync::atomic::Ordering::Release));
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<f32>();
                    let _ = std::thread::Builder::new()
                        .name("subtitle-loopback-meter".into())
                        .spawn(move || {
                            let _ = crate::engine::meter_output_device(name, stop, tx);
                        });
                    spawn(async move {
                        while let Some(v) = rx.recv().await {
                            if !sub_rms.try_set(v) {
                                break;
                            }
                        }
                    });
                }
            }
        });
        effect(move || {
            let v = rms.get();
            let same_mic = s.prefs.with(|p| {
                matches!(engine::Device::selected(p, Page::Captions), engine::Device::Input(n) if n == p.mic)
            });
            if same_mic {
                sub_rms.set(v);
            }
        });
    }
    view().flex_col()
        .when(pro, |v| v.child(group("麦克风").pt(px(4.)).pb(px(10.))))
        .child(dropdown(s,Picker::Microphone))
        .child(input_meter(s, Some(rms)))
        .child(dropdown(s,Picker::MicHold).tooltip(tip("语音输入结束后保持麦克风待命并保留短暂预录缓冲，避免下次按下快捷键开头吞字。")))
        .child(dynamic(move|| {
            if s.prefs.with(|p|p.mic_hold==MicHold::Always){view().child(line("一直保持时，系统会持续显示麦克风使用状态；使用蓝牙耳机时可能停留在通话模式并降低播放音质。",12.,theme().muted))}else{view()}
        }))
        .child(sound(s,pro))
        .when(pro, |v| v.child(crate::settings_ext::silence_section(s, rms, sub_rms)))
}
pub fn sound(s: Studio, pro: bool) -> View {
    let t = theme();
    let enabled = computed(move || s.prefs.with(|p| p.cues.enabled));
    let hold = computed(move || s.prefs.with(|p| p.cues.hold));
    view()
        .flex_col()
        .child(group("提示音").pt(px(32.)).pb(px(10.)))
        .child(toggle(
            if pro {
                "启用音频提示"
            } else {
                "开始与结束提示音"
            },
            move || enabled.get(),
            move || s.prefs.update(|p| p.cues.enabled = !p.cues.enabled),
        ))
        .child(dynamic(move || {
            if !pro && !enabled.get() {
                return view();
            }
            if !pro {
                return row(
                    "当前音色",
                    view()
                        .flex_row()
                        .gap(px(6.))
                        .items_center()
                        .child(
                            button("试听", false, move || {
                                if s.preview {
                                    return;
                                }
                                let id = s.prefs.with_untracked(|p| p.cues.tones[0].clone());
                                if id == "none" {
                                    s.message.set("当前开始提示音已设为无".into());
                                    return;
                                }
                                preview_to_toast(s, id, 0);
                            })
                            .h(px(26.)),
                        )
                        .child(dropdown(s, Picker::CueTone).mr(px(-8.))),
                );
            }
            let buttons = view()
                .flex_row()
                .gap(px(8.))
                .items_center()
                .child(dynamic(move || {
                    let names = s.prefs.with(|p| {
                        std::array::from_fn::<_, 2, _>(|i| {
                            TONES.iter().find(|v| v.1[i] == p.cues.tones[i]).unwrap().0
                        })
                    });
                    line(names.join(" / "), 12.5, t.muted)
                        .min_w(px(0.))
                        .truncate()
                }))
                .child(
                    secondary("选择…", move || s.modal.set(Some((Page::Settings, 2))))
                        .h(px(26.)),
                );
            row("提示音", buttons).tooltip(tip("开始和结束听写时播放轻提示音。"))
        }))
        .when(pro, |v| {
            v.child(
                toggle(
                    "保持音频输出",
                    move || hold.get(),
                    move || s.prefs.update(|p| p.cues.hold = !p.cues.hold),
                )
                .tooltip(tip("保持音频设备活跃，减少蓝牙或 USB 耳机首次发声延迟或吞字。")),
            )
            .child(
                dropdown(s, Picker::CueHold)
                    .disabled(move || !hold.get())
                    .opacity(move || if hold.get() { 1. } else { 0.5_f32 }),
            )
            .child(dynamic(move || {
                if hold.get() && s.prefs.with(|p| p.cues.minutes == 0) {
                    view().child(line(
                        "一直保持时，系统不会自动睡眠，蓝牙耳机也不会待机。",
                        12.,
                        t.muted,
                    ))
                } else {
                    view()
                }
            }))
        })
}

pub fn picker(s: Studio) -> View {
    let t = theme();
    let error = signal(String::new());
    let importing = signal(false);
    let compact = computed(move || s.width.get() < 500.);
    let column = move || Length::from(px(if compact.get() { 100. } else { 144. }));
    let header = view()
        .flex_row()
        .gap(px(8.))
        .child(view().flex_1())
        .children(
            ["开始", "结束"]
                .map(|label| view().w(column).px(px(4.)).child(line(label, 12., t.muted))),
        );
    view()
        .flex_col()
        .gap(px(4.))
        .child(view().child(message(error)).child(header))
        .children(TONES.into_iter().map(move |(name, ids)| {
            view()
                .flex_row()
                .gap(px(8.))
                .items_center()
                .child(
                    view().flex_1().min_w(px(0.)).px(px(8.)).child(
                        line(name, 13., t.fg)
                            .truncate()
                            .tooltip(tip(name)),
                    ),
                )
                .children([0, 1].map(move |slot| {
                    let id = ids[slot];
                    let custom_file = id == "custom";
                    let mute = id == "none";
                    let active = computed(move || s.prefs.with(|p| p.cues.tones[slot] == id));
                    let label = format!("{}提示音：{}", ["开始", "结束"][slot], name);
                    let select = move || {
                        if !s.can_save.get_untracked() {
                            error.set("偏好不可保存，未更改提示音".into());
                            return;
                        }
                        let apply = move || {
                            s.prefs.update(|p| p.cues.tones[slot] = id.to_string());
                            preview(s, id.to_string(), slot, error);
                        };
                        if custom_file {
                            importing.set(true);
                            s.spawn_app(async move {
                                match custom(slot).await {
                                    Ok(true) => apply(),
                                    Ok(false) => {}
                                    Err(e) => {
                                        let _ = error.try_set(e);
                                    }
                                }
                                let _ = importing.try_set(false);
                            });
                        } else {
                            apply()
                        }
                    };
                    view()
                        .w(column)
                        .h(px(if mute { 26. } else { 35.5 }))
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(6.))
                        .when(!mute, |v| {
                            v.p(px(4.))
                                .border_1()
                                .border_color(move || -> AdaptiveColor {
                                    if active.get() {
                                        rgb(t.accent).into()
                                    } else {
                                        rgba(0).into()
                                    }
                                })
                                .bg(move || -> AdaptiveColor {
                                    if active.get() {
                                        rgb(t.soft).into()
                                    } else {
                                        rgba(0).into()
                                    }
                                })
                                .child(
                                    tool(&format!("试听{label}"), PLAY, move || {
                                        preview(s, id.into(), slot, error)
                                    })
                                    .w(px(24.))
                                    .h(px(24.))
                                    .disabled(move || custom_file && !active.get()),
                                )
                        })
                        .child(
                            action(&label, select)
                                .disabled(move || importing.get())
                                .h(px(26.))
                                .px(px(2.))
                                .flex_1()
                                .border_1()
                                .border_color(move || -> AdaptiveColor {
                                    rgb(if mute && active.get() {
                                        t.accent
                                    } else {
                                        t.edge
                                    })
                                    .into()
                                })
                                .bg(t.surface_bg())
                                .shadow(control_shadow())
                                .child(dynamic(move || {
                                    if active.get() && !custom_file {
                                        return glyph(CHECK, t.accent, 14.).into_element();
                                    }
                                    let title = if custom_file {
                                        if active.get() {
                                            "更换…"
                                        } else if compact.get() {
                                            "文件…"
                                        } else {
                                            "选择文件…"
                                        }
                                    } else if mute {
                                        "不播放"
                                    } else {
                                        "选择"
                                    };
                                    line(title, 12., t.fg).into_element()
                                })),
                        )
                }))
        }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_slot_resolves_its_own_audio_without_opening_devices() {
        for (_, ids) in TONES {
            for (slot, id) in ids.into_iter().enumerate() {
                match id {
                    "none" => assert!(play(None, id, slot).unwrap().is_none()),
                    "custom" => assert!(samples(None, id, slot).is_err()),
                    _ => {
                        let (pcm, _) = samples(None, id, slot).unwrap();
                        assert!(pcm.iter().any(|x| *x != 0.));
                    }
                }
            }
        }
        let mut p = CueSettings {
            tones: ["drop-down".into(), "bell-low".into()],
            ..Default::default()
        };
        normalize(&mut p);
        assert_eq!(p.tones, ["beep-up", "bell-low"]);
    }
}
