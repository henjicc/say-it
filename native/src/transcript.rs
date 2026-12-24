use super::*;
use crate::application::short_clock;
use nsh_core::{
    audio::AudioEvent,
    overlay::{Align, Placement},
};
use std::time::Duration;

pub const RENAME_SPEAKER: (Page, usize) = (Page::Transcript, 5);
const SPEAKER_COLORS: [u32; 6] = [0x2563eb, 0x059669, 0xd97706, 0x7c3aed, 0xe11d48, 0x0891b2];

fn speaker_color(key: &str, all_keys: &[String]) -> u32 {
    let idx = all_keys.iter().position(|k| k == key).unwrap_or(0);
    SPEAKER_COLORS[idx % SPEAKER_COLORS.len()]
}

fn cue_speaker(cue: &application::Cue) -> Option<&str> {
    cue.speaker
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

pub fn rename_speaker_dialog(s: Studio) -> View {
    let t = theme();
    let draft = signal(String::new());
    let input_ref = element_ref();
    let pending_focus = stored(!s.preview);
    effect(move || {
        if let Some(key) = s.renaming_speaker.get() {
            let label = s.transcript.recording.with_untracked(|r| {
                let raw = application::speaker_label(&key, &r.speaker_names);
                if r.speaker_names.contains_key(&key) {
                    raw
                } else {
                    crate::i18n::t(&raw).into_owned()
                }
            });
            draft.set(label);
            if !s.preview {
                pending_focus.replace(true);
            }
        }
    });
    let close = move || {
        s.renaming_speaker.set(None);
        s.modal.set(None);
    };
    let commit = move || {
        if let Some(target) = s.renaming_speaker.get_untracked() {
            let trimmed = draft.get_untracked().trim().to_owned();
            let default_zh = format!("说话人 {target}");
            let default_tw = format!("說話人 {target}");
            let default_en = format!("Speaker {target}");
            s.transcript.recording.update(|r| {
                if trimmed.is_empty()
                    || trimmed == default_zh
                    || trimmed == default_tw
                    || trimmed == default_en
                {
                    r.speaker_names.remove(&target);
                } else {
                    r.speaker_names.insert(target, trimmed);
                }
            });
        }
        close();
    };
    view()
        .child(
            view()
                .p(px(20.))
                .gap(px(12.))
                .child(line(
                    "修改后将同步更新本篇转写中该发言人的全部段落，并在导出与生成 AI 纪要时生效。",
                    12.,
                    t.subtle,
                ))
                .child(
                    editor(
                        "重命名说话人",
                        "输入姓名或角色",
                        32.,
                        move || draft.get(),
                        move |v| draft.set(v.to_owned()),
                    )
                    .element_ref(&input_ref)
                    .on_layout(move |_: &Bounds<Points>| {
                        if pending_focus.replace(false) && s.modal.get_untracked() == Some(RENAME_SPEAKER) {
                            input_ref.focus();
                        }
                    })
                    .max_length(40u32)
                    .text_size(px(13.))
                    .on_submit(move |_: &str| commit()),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(rgb(t.line))
                .child(secondary("取消", close).h(px(26.)))
                .child(button("确定", true, commit).h(px(26.))),
        )
}

enum Command {
    Toggle,
    Seek(u64, bool),
    Mute,
    Rate,
}

#[derive(Clone, Copy)]
pub(super) struct Transport {
    tx: Stored<tokio::sync::mpsc::UnboundedSender<Command>>,
    pub(super) position: Signal<u64>,
    duration: Signal<u64>,
    pub(super) playing: Signal<bool>,
    muted: Signal<bool>,
    rate: Signal<usize>,
    message: Signal<String>,
}
const RATES: [f32; 5] = [0.75, 1., 1.25, 1.5, 2.];

// 播放器每 250 毫秒报告一次进度，帧间按倍速推进，误差以最多 15% 的速度差平滑追齐。
#[derive(Default)]
struct Playhead {
    displayed: f64,
    audio: f64,
}

impl Playhead {
    fn reset(&mut self, ms: u64) {
        self.audio = ms as f64;
        self.displayed = self.audio;
    }

    fn advance(&mut self, step: f64) -> u64 {
        self.audio += step;
        self.displayed += step;
        let drift = self.audio - self.displayed;
        self.displayed += if drift.abs() > 300. {
            drift
        } else {
            drift.clamp(-step * 0.15, step * 0.15)
        };
        self.displayed.round() as u64
    }
}

impl Transport {
    pub(super) fn new(s: Studio, doc: state::Document) -> Option<Self> {
        let file = computed(move || doc.recording.with(|r| r.file.clone()));
        let path = file.get();
        if path.is_none() && (!s.preview || doc.recording.with_untracked(|r| r.peaks.is_empty())) {
            return None;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let ctl = Self {
            tx: stored(tx),
            position: signal(0),
            duration: signal(doc.recording.with_untracked(|r| r.duration)),
            playing: signal(false),
            muted: signal(false),
            rate: signal(1),
            message: s.message,
        };
        if s.preview {
            #[cfg(windows)]
            if std::env::args().nth(11).as_deref() == Some("cuewave") {
                ctl.playing.set(true);
                let length = ctl.duration.get_untracked();
                if let Some(percent) = crate::screenshot::frame() {
                    ctl.position.set((percent * length as f32 / 100.) as u64);
                } else {
                    spawn(async move {
                        let mut frame = std::time::Instant::now();
                        let mut clock = Playhead::default();
                        while ctl.position.get_untracked() < length {
                            let now = nsh_core::element::next_frame().await;
                            let ms = clock.advance(
                                now.saturating_duration_since(frame).as_secs_f64() * 1000.,
                            );
                            ctl.position.set(ms.min(length));
                            frame = now;
                        }
                        ctl.playing.set(false)
                    });
                }
            }
            return Some(ctl);
        }
        let Ok(src) = reqwest::Url::from_file_path(path?) else {
            s.message.set("无法定位回听文件".into());
            return None;
        };
        spawn(async move {
            let mut player = audio_player(src.as_str(), Default::default());
            player.preload();
            let mut pending = None;
            let mut loaded = false;
            let mut clock = Playhead::default();
            let mut frame = std::time::Instant::now();
            let mut buffering = false;
            loop {
                tokio::select! {
                    now=async{nsh_core::element::next_frame().await},if ctl.playing.get_untracked() && !buffering=>{
                        let step=now.saturating_duration_since(frame).as_secs_f64()*1000.*f64::from(RATES[ctl.rate.get_untracked()]);
                        frame=now;
                        let ms=clock.advance(step);
                        let limit=ctl.duration.get_untracked();
                        ctl.position.set(if limit==0 {ms} else {ms.min(limit)});
                    },
                    command=rx.recv()=>match command{
                        None=>break,
                        Some(Command::Toggle)=>{
                            if ctl.playing.get_untracked(){player.pause()}else{
                                if ctl.position.get_untracked()>=ctl.duration.get_untracked(){player.seek(Duration::ZERO);clock.reset(0);ctl.position.set(0)}
                                player.play()
                            }
                        },
                        Some(Command::Seek(ms,play))=>{
                            if loaded{player.seek(Duration::from_millis(ms))}else{pending=Some(ms)}
                            clock.reset(ms);
                            frame=std::time::Instant::now();
                            ctl.position.set(ms);
                            if play{player.play()}
                        },
                        Some(Command::Mute)=>{
                            let mut options=player.settings();
                            let muted=!ctl.muted.get_untracked();
                            options.volume=if muted{0.}else{1.};
                            player.set_settings(options);
                            ctl.muted.set(muted)
                        },
                        Some(Command::Rate)=>{
                            let mut options=player.settings();
                            let i=(ctl.rate.get_untracked()+1)%RATES.len();
                            options.rate=RATES[i];
                            player.set_settings(options);
                            ctl.rate.set(i)
                        }
                    },
                    event=player.next()=>match event{
                        None=>break,
                        Some(AudioEvent::Playing)=>{
                            frame=std::time::Instant::now();
                            ctl.playing.set(true)
                        },
                        Some(AudioEvent::Buffer{buffering:waiting})=>{
                            buffering=waiting;
                            frame=std::time::Instant::now();
                        },
                        Some(AudioEvent::Paused)=>ctl.playing.set(false),
                        Some(AudioEvent::Ended)=>{ctl.playing.set(false);ctl.position.set(ctl.duration.get_untracked())},
                        Some(AudioEvent::Load{duration})=>{loaded=true;if let Some(d)=duration{ctl.duration.set(d.as_millis() as u64)} if let Some(ms)=pending.take(){player.seek(Duration::from_millis(ms))}},
                        Some(AudioEvent::Progress{position,duration})=>{
                            let ms=position.as_millis() as u64;
                            if ctl.playing.get_untracked() && !buffering {
                                clock.audio=ms as f64;
                            } else {
                                clock.reset(ms);
                                ctl.position.set(ms);
                            }
                            if let Some(d)=duration{ctl.duration.set(d.as_millis() as u64)}
                        },
                        Some(AudioEvent::Failed{message,..})=>{loaded=false;ctl.playing.set(false);s.message.set(format!("无法播放音频：{message}"))},
                        _=>{}
                    }
                }
            }
        });
        Some(ctl)
    }

    pub(super) fn seek(self, ms: u64) {
        self.send(Command::Seek(ms, false))
    }
    pub(super) fn toggle(self) {
        self.send(Command::Toggle)
    }
    pub(super) fn play_from(self, ms: u64) {
        self.send(Command::Seek(ms, true))
    }
    fn send(self, cmd: Command) {
        if self.tx.with(|tx| tx.send(cmd)).is_err() {
            self.message.set("播放器已关闭".into())
        }
    }
    pub(super) fn jump(self, delta: i64) {
        self.send(Command::Seek(
            self.position
                .get_untracked()
                .saturating_add_signed(delta)
                .min(self.duration.get_untracked()),
            false,
        ))
    }
    pub(super) fn rate_button(self) -> View {
        let t = theme();
        action("倍速", move || self.send(Command::Rate))
            .px(px(3.))
            .child(
                text(move || format!("{}×", RATES[self.rate.get()]))
                    .text_size(px(11.5))
                    .text_color(rgb(t.muted)),
            )
    }
    pub(super) fn bar(self, doc: state::Document) -> View {
        let t = theme();
        let width = signal(1f32);
        let ratio =
            move || (self.position.get() as f32 / self.duration.get().max(1) as f32).min(1.);
        let seek = move |x: f32| {
            self.send(Command::Seek(
                ((x / width.get_untracked().max(1.)).clamp(0., 1.)
                    * self.duration.get_untracked() as f32)
                    .round() as u64,
                false,
            ))
        };
        let bars = doc.recording.with_untracked(|rec| {
            let n = rec.peaks.len();
            (0..76)
                .map(|i| {
                    let a = i * n / 76;
                    let b = ((i + 1) * n / 76).max(a + 1).min(n);
                    let peak = rec.peaks[a..b].iter().copied().fold(0f32, f32::max);
                    24. * (0.12 + 0.84 * peak.min(1.).powf(0.72))
                })
                .collect::<Vec<_>>()
        });
        let scrubber =
            view()
                .flex_1()
                .min_w(px(0.))
                .relative()
                .flex_row()
                .h(px(34.))
                .items_center()
                .focusable(true)
                .label(crate::i18n::t("播放进度").into_owned())
                .cursor_pointer()
                .pointer_events(nsh_core::PointerEvents::BoxOnly)
                .focus_visible(move |v| v.outline(px(1.)).outline_color(rgb(t.accent)))
                .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
                .claim_touches(TouchClaim::on_move())
                .on_responder_move(move |e: &ResponderEvent| seek(e.location.x.0))
                .on_press(move |e: &PressEvent| seek(e.position.x.0))
                .on_key_down(move |e: &KeyEvent| match e.key.as_ref() {
                    "ArrowLeft" => self.jump(-2000),
                    "ArrowRight" => self.jump(2000),
                    "Home" => seek(0.),
                    "End" => seek(width.get_untracked()),
                    _ => {}
                })
                .child(dynamic(move || {
                    let count = (width.get() / 3.).floor().clamp(1., 76.) as usize;
                    view()
                        .flex_row()
                        .flex_1()
                        .gap(px(2.))
                        .items_center()
                        .children((0..count).map(|i| {
                            let h = bars[i * 76 / count..(i + 1) * 76 / count]
                                .iter()
                                .copied()
                                .fold(0f32, f32::max);
                            view()
                                .flex_1()
                                .rounded_full()
                                .h(px(h))
                                .transition_colors()
                                .duration(duration(100.))
                                .bg(move || {
                                    if i as f32 <= ratio() * count as f32 {
                                        rgb(t.accent)
                                    } else {
                                        rgb(t.edge)
                                    }
                                })
                        }))
                }))
                .child(
                    view()
                        .absolute()
                        .w(px(2.))
                        .h(px(30.))
                        .rounded_full()
                        .bg(rgb(t.accent))
                        .left(move || Length::from(relative(ratio()))),
                )
                .child(dynamic(move || {
                    view()
                        .absolute()
                        .bottom(px(-2.))
                        .w_full()
                        .h(px(6.))
                        .children(doc.recording.with(|r| r.stars.clone()).into_iter().map(
                            move |ms| {
                                view()
                                    .absolute()
                                    .w(px(6.))
                                    .h(px(6.))
                                    .rounded_full()
                                    .bg(rgb(t.warn))
                                    .left(move || {
                                        Length::from(relative(
                                            (ms as f32 / self.duration.get().max(1) as f32).min(1.),
                                        ))
                                    })
                            },
                        ))
                }));
        let time = move |ms: Signal<u64>| {
            text(move || short_clock(ms.get()))
                .font_family(MONO_FONT)
                .text_size(px(11.5))
                .text_color(rgb(t.muted))
        };
        view()
            .flex_none()
            .border_t_1()
            .border_color(rgb(t.line))
            .h(px(64.))
            .px(px(10.))
            .flex_row()
            .gap(px(5.))
            .items_center()
            .child(tool("后退 5 秒", UNDO, move || self.jump(-5000)))
            .child(dynamic(move || {
                let playing = self.playing.get();
                primary_face(action(
                    if playing { "暂停" } else { "播放" },
                    move || self.send(Command::Toggle),
                ))
                .w(px(34.))
                .h(px(34.))
                .px(px(0.))
                .rounded_full()
                .child(glyph(
                    if playing {
                        "M8 5v14M16 5v14"
                    } else {
                        "M6 4v16l14-8z"
                    },
                    on_accent(),
                    15.,
                ))
            }))
            .child(tool(
                "前进 5 秒",
                "M21 4v6h-6M21 10a9 9 0 1 0-2 8",
                move || self.jump(5000),
            ))
            .child(time(self.position))
            .child(scrubber)
            .child(time(self.duration))
            .child(self.rate_button())
            .child(dynamic(move || {
                let muted = self.muted.get();
                tool(
                    if muted { "取消静音" } else { "静音" },
                    if muted {
                        "M3 9v6h4l5 5V4L7 9zm13 0 6 6m0-6-6 6"
                    } else {
                        VOLUME
                    },
                    move || self.send(Command::Mute),
                )
            }))
    }
}
#[cfg(test)]
#[test]
fn playhead_smooths_jitter_and_snaps_on_seek() {
    let mut clock = Playhead::default();
    clock.reset(1200);
    clock.audio = 1190.;
    assert_eq!(clock.advance(20.), 1217);
    clock.audio = 1250.;
    assert_eq!(clock.advance(20.), 1240);
    clock.audio = 200.;
    assert_eq!(clock.advance(20.), 220);
}

fn export_menu(
    s: Studio,
    summary: Signal<bool>,
    _editing: Signal<bool>,
    timestamp: Signal<bool>,
    include_speaker: Signal<bool>,
) -> View {
    let t = theme();
    let anchor = element_ref();
    let doc = s.transcript;
    let opened = signal(s.preview && std::env::args().nth(11).as_deref() == Some("export"));
    let close = move || opened.set(false);
    let export = move |md: bool| {
        close();
        let (title, speaker_names) = doc.recording.with_untracked(|r| {
            let title = r
                .file
                .as_ref()
                .and_then(|p| p.file_stem())
                .and_then(|v| v.to_str())
                .unwrap_or("录音转写")
                .to_owned();
            (title, r.speaker_names.clone())
        });
        let (filename, data) = if summary.get_untracked() {
            (
                format!("{title}_纪要"),
                doc.recording.with_untracked(|r| r.summary.clone()),
            )
        } else {
            match application::transcript_text(
                &title,
                &doc.track(),
                &doc.text.get_untracked(),
                md,
                timestamp.get_untracked(),
                include_speaker.get_untracked(),
                &speaker_names,
            ) {
                Ok(data) => (title, data),
                Err(e) => {
                    s.message.set(e);
                    return;
                }
            }
        };
        s.save_text(
            format!("{filename}.{}", if md { "md" } else { "txt" }),
            data,
        )
    };
    let disabled = move || summary.get() && doc.recording.with(|r| r.summary.is_empty());
    view()
        .child(
            action("导出", move || opened.update(|v| *v = !*v))
                .disabled(disabled)
                .element_ref(&anchor)
                .px(px(6.))
                .child(glyph(panels::UPLOAD, t.muted, 14.))
                .child(line("导出", 12., t.fg)),
        )
        .child(dynamic(move || {
            if !opened.get() || outgoing() {
                return view().into_element();
            }
            let has_speakers = !application::speaker_keys(&doc.track()).is_empty();
            let item = move |name: &'static str, extension: &'static str, md| {
                action(name, move || export(md))
                    .px(px(8.))
                    .child(icon(Page::Transcript, t.subtle, 14.))
                    .child(line(name, 12., t.fg).flex_1())
                    .child(line(extension, 11., t.faint))
            };
            let panel = view()
                .bg(t.overlay_bg())
                .when(t.glass, |v| v.backdrop_blur(px(12.)))
                .border_1()
                .border_color(rgb(t.edge))
                .shadow(menu_shadow())
                .rounded(px(8.))
                .p(px(6.))
                .child(line("导出格式", 11., t.subtle).ml(px(8.)).my(px(4.)))
                .child(item("Markdown", ".md", true))
                .child(item("纯文本", ".txt", false))
                .when(!summary.get(), |v| {
                    v.child(view().h(px(1.)).my(px(6.)).bg(rgb(t.line)))
                        .child(line("导出选项", 11., t.subtle).ml(px(8.)).my(px(4.)))
                        .child(
                            action("包含时间戳", move || timestamp.update(|v| *v = !*v))
                                .px(px(8.))
                                .justify_between()
                                .child(line("包含时间戳", 12., t.fg))
                                .child(when(
                                    move || timestamp.get(),
                                    move || glyph(CHECK, t.accent, 14.),
                                )),
                        )
                        .when(has_speakers, |v| {
                            v.child(
                                action("包含说话人", move || {
                                    include_speaker.update(|v| *v = !*v)
                                })
                                .px(px(8.))
                                .justify_between()
                                .child(line("包含说话人", 12., t.fg))
                                .child(when(
                                    move || include_speaker.get(),
                                    move || glyph(CHECK, t.accent, 14.),
                                )),
                            )
                        })
                })
                .when(
                    !summary.get()
                        && !doc.track().is_empty()
                        && doc.recording.with(|r| r.has_alignment_timestamps),
                    |v| {
                    v.child(view().h(px(1.)).my(px(6.)).bg(rgb(t.line)))
                        .child(line("字幕格式", 11., t.subtle).ml(px(8.)).my(px(4.)))
                        .child(
                            action("SRT 字幕", move || {
                                close();
                                s.export(Page::Transcript, application::Export::Srt)
                            })
                            .px(px(8.))
                            .justify_between()
                            .child(line("SRT 字幕", 12., t.fg))
                            .child(line(".srt", 11., t.subtle)),
                        )
                        .child(
                            action("VTT 字幕", move || {
                                close();
                                s.export(Page::Transcript, application::Export::Vtt)
                            })
                            .px(px(8.))
                            .justify_between()
                            .child(line("VTT 字幕", 12., t.fg))
                            .child(line(".vtt", 11., t.subtle)),
                        )
                        .child(
                            action("LRC 歌词", move || {
                                close();
                                s.export(Page::Transcript, application::Export::Lrc)
                            })
                            .px(px(8.))
                            .justify_between()
                            .child(line("LRC 歌词", 12., t.fg))
                            .child(line(".lrc", 11., t.subtle)),
                        )
                });
            overlay()
                .anchor(&anchor)
                .placement(Placement::Bottom)
                .align(Align::End)
                .offset(px(6.))
                .margin(px(8.))
                .w(px(192.))
                .on_press_outside(move |_: &Point<Points>| close())
                .on_cancel(move || {
                    close();
                    anchor.focus()
                })
                .child(slide(panel, -4., true, 150.))
                .into_element()
        }))
}

fn format_timed_transcript_for_summary(
    cues: &[application::Cue],
    text: &str,
    speaker_names: &std::collections::BTreeMap<String, String>,
) -> String {
    let edited = application::edited_track(cues, text).unwrap_or_default();
    if edited.is_empty() {
        return application::transcript_plain_with_speakers(cues, text, speaker_names);
    }
    edited
        .iter()
        .filter(|c| !c.text.trim().is_empty())
        .map(|c| {
            let clock = short_clock(c.start);
            match cue_speaker(c) {
                Some(key) => format!(
                    "[{clock}] {}：{}",
                    application::speaker_label(key, speaker_names),
                    c.text.trim()
                ),
                None => format!("[{clock}] {}", c.text.trim()),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_summary_timestamp_ms(token: &str) -> Option<u64> {
    let parts: Vec<&str> = token.split(':').collect();
    match parts.as_slice() {
        [mm, ss] if (1..=2).contains(&mm.len()) && ss.len() == 2 => {
            let m: u64 = mm.parse().ok()?;
            let s: u64 = ss.parse().ok()?;
            (s < 60).then_some((m * 60 + s) * 1000)
        }
        [hh, mm, ss] if (1..=2).contains(&hh.len()) && mm.len() == 2 && ss.len() == 2 => {
            let h: u64 = hh.parse().ok()?;
            let m: u64 = mm.parse().ok()?;
            let s: u64 = ss.parse().ok()?;
            (m < 60 && s < 60).then_some((h * 3600 + m * 60 + s) * 1000)
        }
        _ => None,
    }
}

fn find_next_timestamp_token(s: &str) -> Option<(usize, usize, u64)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let bracketed = bytes[i] == b'[';
        let num_start = if bracketed { i + 1 } else { i };
        if num_start >= bytes.len() || !bytes[num_start].is_ascii_digit() {
            i += 1;
            continue;
        }
        // 非方括号时间戳要求左侧为词边界（非 ASCII 字母/数字/冒号）。
        if !bracketed
            && num_start > 0
            && (bytes[num_start - 1].is_ascii_alphanumeric() || bytes[num_start - 1] == b':')
        {
            i += 1;
            continue;
        }
        let mut j = num_start;
        while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b':') {
            j += 1;
        }
        let token = &s[num_start..j];
        if token.contains(':')
            && let Some(ms) = parse_summary_timestamp_ms(token)
        {
            if bracketed {
                if j < bytes.len() && bytes[j] == b']' {
                    return Some((i, j + 1, ms));
                }
            } else {
                let right_ok = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
                if right_ok {
                    return Some((num_start, j, ms));
                }
            }
        }
        i = j.max(i + 1);
    }
    None
}

fn render_summary_with_timestamps(summary: &str, player: Option<Transport>) -> View {
    let t = theme();
    let lines: Vec<View> = summary
        .lines()
        .map(|raw_row| {
            if find_next_timestamp_token(raw_row).is_none() {
                return view().child(raw_line(raw_row.to_owned(), 14., t.fg));
            }
            let mut parts: Vec<View> = Vec::new();
            let mut rest = raw_row;
            while let Some((start, end, ms)) = find_next_timestamp_token(rest) {
                let before = &rest[..start];
                if !before.is_empty() {
                    parts.push(view().child(raw_line(before.to_owned(), 14., t.fg)));
                }
                let label = rest[start..end].to_owned();
                parts.push(
                    action("跳转到此时间点回放", move || {
                        if let Some(p) = player {
                            p.play_from(ms);
                        }
                    })
                    .h(px(22.))
                    .px(px(6.))
                    .rounded(px(4.))
                    .bg(rgb(t.soft))
                    .disabled(player.is_none())
                    .child(raw_line(label, 12., t.accent).font_family(MONO_FONT)),
                );
                rest = &rest[end..];
            }
            if !rest.is_empty() {
                parts.push(view().child(raw_line(rest.to_owned(), 14., t.fg)));
            }
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .children(parts)
        })
        .collect();
    view().gap(px(6.)).children(lines)
}

fn merge_same_speaker_cues(cues: Vec<application::Cue>) -> Vec<application::Cue> {
    let mut merged: Vec<application::Cue> = Vec::with_capacity(cues.len());
    for cue in cues {
        let should_merge = merged.last().is_some_and(|prev| {
            prev.speaker == cue.speaker
                && cue.start.saturating_sub(prev.end) < 3_000
                && prev.text.chars().count() + cue.text.chars().count() < 180
        });
        if should_merge
            && let Some(prev) = merged.last_mut()
        {
            let needs_space = prev.text.chars().last().is_some_and(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, ',' | '.' | '!' | '?' | ';' | ':' | ')' | ']')
            }) && cue
                .text
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '(' | '[' | '"'));
            if needs_space {
                prev.text.push(' ');
            }
            prev.text.push_str(&cue.text);
            prev.end = prev.end.max(cue.end);
        } else {
            merged.push(cue);
        }
    }
    merged
}

pub(crate) fn trigger_summary(s: Studio) {
    let doc = s.transcript;
    let speaker_names = doc.recording.with_untracked(|r| r.speaker_names.clone());
    let formatted = format_timed_transcript_for_summary(
        &doc.track(),
        &doc.text.get_untracked(),
        &speaker_names,
    );
    if formatted.trim().is_empty() {
        s.message.set("转写稿为空，无法生成纪要".into());
        return;
    }
    let cancel = std::sync::Arc::new(crate::cancellation::CancellationFlag::new(false));
    s.summary_cancel.with(|slot| {
        if let Ok(mut guard) = slot.lock()
            && let Some(prev) = guard.replace(cancel.clone())
        {
            prev.store(true, std::sync::atomic::Ordering::Release);
        }
    });
    let prefs = s.prefs.get_untracked();
    let credentials = crate::services::directory();
    let rev = doc.revision.get_untracked();
    s.summary_busy.set(true);
    let worker_cancel = cancel.clone();
    spawn(async move {
        let res = nsh_core::element::blocking(move || {
            crate::engine::run_summary_background(&prefs, credentials, &formatted, &worker_cancel)
        })
        .await
        .unwrap_or_else(|_| Err("会议纪要生成线程异常退出".into()));
        let still_current = s.summary_cancel.with(|slot| {
            slot.lock()
                .ok()
                .and_then(|g| g.as_ref().map(|c| std::sync::Arc::ptr_eq(c, &cancel)))
                .unwrap_or(false)
        });
        if !still_current {
            return;
        }
        s.summary_busy.set(false);
        s.summary_cancel.with(|slot| {
            if let Ok(mut guard) = slot.lock() {
                *guard = None;
            }
        });
        if s.exiting.get() || cancel.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        match res {
            Ok(summary) => {
                if doc.revision.get_untracked() == rev {
                    doc.recording.update(|r| r.summary = summary);
                }
            }
            Err(err) => {
                s.message.set(err);
            }
        }
    });
}

fn summary_panel(s: Studio, player: Option<Transport>) -> View {
    let t = theme();
    let doc = s.transcript;
    view()
        .flex_1()
        .p(px(24.))
        .gap(px(16.))
        .child(dynamic(move || {
            if s.summary_busy.get() {
                return view()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(demo::weave(s, "正在整理会议纪要…"))
                    .child(secondary("取消", move || s.cancel_summary()));
            }
            view()
                .gap(px(12.))
                .child(dynamic(move || {
                    let has_summary = doc.recording.with(|r| !r.summary.trim().is_empty());
                    let trigger = move || trigger_summary(s);
                    let disabled = move || {
                        s.summary_busy.get() || doc.text.with(|text| text.trim().is_empty())
                    };
                    if has_summary {
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(line("已有纪要，可重新生成覆盖", 12., t.subtle))
                            .child(secondary("重新生成", trigger).disabled(disabled))
                    } else {
                        view().child(button("生成 AI 纪要", true, trigger).disabled(disabled))
                    }
                }))
                .child(dynamic(move || {
                    let summary = doc.recording.with(|r| r.summary.clone());
                    if summary.is_empty() {
                        view().py(px(32.)).child(
                            line(
                                "点击上方「生成 AI 纪要」，自动提炼会议摘要、核心观点与待办行动项",
                                12.,
                                t.muted,
                            )
                            .text_center(),
                        )
                    } else {
                        render_summary_with_timestamps(&summary, player)
                    }
                }))
        }))
}

fn dialogue_rows(s: Studio, query: Signal<String>, player: Option<Transport>) -> View {
    let doc = s.transcript;
    let t = theme();
    let only = signal(false);
    let stars = computed(move || doc.recording.with(|r| r.stars.clone()));
    let names = computed(move || doc.recording.with(|r| r.speaker_names.clone()));
    let rows = computed(move || {
        application::edited_track(&doc.track(), &doc.text.get()).unwrap_or_default()
    });
    let speakers = computed(move || application::speaker_keys(&rows.get()));
    let visible = computed(move || {
        let filter = query.get().trim().to_lowercase();
        let name_map = names.get();
        let mut cues = merge_same_speaker_cues(rows.get());
        cues.retain(|cue| {
            let star_ok = !only.get() || stars.with(|set| set.contains(&cue.start));
            if !star_ok {
                return false;
            }
            if filter.is_empty() {
                return true;
            }
            cue.text.to_lowercase().contains(&filter)
                || cue_speaker(cue).is_some_and(|k| {
                    application::speaker_label(k, &name_map)
                        .to_lowercase()
                        .contains(&filter)
                })
        });
        cues
    });
    let open_rename = move |key: String| {
        s.renaming_speaker.set(Some(key));
        s.modal.set(Some(RENAME_SPEAKER));
    };
    view()
        .px(px(24.))
        .py(px(16.))
        .gap(px(10.))
        .child(dynamic(move || {
            let count = stars.with(|set| set.len());
            let all_speakers = speakers.get();
            let name_map = names.get();
            if all_speakers.is_empty() && count == 0 {
                return view();
            }
            let speaker_pills = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .when(!all_speakers.is_empty(), |v| {
                    v.child(line("说话人（点击改名）：", 12., t.subtle))
                })
                .children(all_speakers.iter().cloned().map({
                    let all_keys = all_speakers.clone();
                    let name_map = name_map.clone();
                    move |key| {
                        let color = speaker_color(&key, &all_keys);
                        let label = application::speaker_label(&key, &name_map);
                        let rename_key = key.clone();
                        action(&label, move || open_rename(rename_key.clone()))
                            .h(px(24.))
                            .px(px(8.))
                            .gap(px(6.))
                            .max_w(px(180.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(t.surface_bg())
                            .child(
                                view()
                                    .flex_none()
                                    .w(px(7.))
                                    .h(px(7.))
                                    .rounded_full()
                                    .bg(rgb(color)),
                            )
                            .child(
                                if name_map.contains_key(&key) {
                                    raw_line(label, 11.5, t.fg)
                                } else {
                                    line(label, 11.5, t.fg)
                                }
                                .font_weight(FontWeight::MEDIUM)
                                .min_w(px(0.))
                                .truncate(),
                            )
                    }
                }));
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(speaker_pills)
                .when(count > 0, |v| {
                    let active = only.get();
                    let label = format!("只看重点 ({count})");
                    v.child(
                        action(&label, move || only.update(|v| *v = !*v))
                            .h(px(26.))
                            .px(px(10.))
                            .gap(px(5.))
                            .border_1()
                            .border_color(rgb(if active { t.warn } else { t.edge }))
                            .bg(if active {
                                rgba((t.warn << 8) | 0x1e)
                            } else {
                                t.surface_bg()
                            })
                            .shadow(control_shadow())
                            .accessibility_state(AccessibilityState {
                                pressed: Some(if active {
                                    nsh_core::Checked::True
                                } else {
                                    nsh_core::Checked::False
                                }),
                                ..Default::default()
                            })
                            .child(glyph(
                                "M12 2l3.1 6.4 6.9 1-5 4.9 1.2 6.9L12 18l-6.2 3.2L7 14.3 2 9.4l6.9-1z",
                                if active { t.warn } else { t.subtle },
                                13.,
                            ))
                            .child(line(label, 12., if active { t.warn } else { t.fg })),
                    )
                })
        }))
        .child(dynamic(move || {
            let cues = visible.get();
            let all_speakers = speakers.get();
            let name_map = names.get();
            let starts: std::rc::Rc<Vec<u64>> =
                std::rc::Rc::new(cues.iter().map(|c| c.start).collect());
            let active_idx = computed(move || {
                player.and_then(|p| {
                    if !p.playing.get() {
                        return None;
                    }
                    let pos = p.position.get();
                    // 按 start - 120ms 匹配最后到达的段落，句间短静默不闪烁熄灭。
                    starts.iter().rposition(|&s| pos.saturating_add(120) >= s)
                })
            });
            view()
                .gap(px(10.))
                .when(cues.is_empty(), |v| {
                    v.child(line("没有匹配的发言段落", 12., t.muted).text_center().mt(px(48.)))
                })
                .children(cues.into_iter().enumerate().map(move |(idx, cue)| {
                    let at = cue.start;
                    let playing = move || active_idx.get() == Some(idx);
                    let play = move || {
                        if let Some(p) = player {
                            p.play_from(at)
                        }
                    };
                    let hovered = signal(false);
                    let starred = move || stars.with(|set| set.contains(&at));
                    let speaker_badge = cue_speaker(&cue).map(|key| {
                        let color = speaker_color(key, &all_speakers);
                        let label = application::speaker_label(key, &name_map);
                        let rename_key = key.to_owned();
                        action(&label, move || open_rename(rename_key.clone()))
                            .h(px(22.))
                            .px(px(4.))
                            .gap(px(5.))
                            .max_w(px(220.))
                            .min_w(px(0.))
                            .child(
                                view()
                                    .flex_none()
                                    .w(px(7.))
                                    .h(px(7.))
                                    .rounded_full()
                                    .bg(rgb(color)),
                            )
                            .child(
                                if name_map.contains_key(key) {
                                    raw_line(label, 12., t.fg)
                                } else {
                                    line(label, 12., t.fg)
                                }
                                .font_weight(FontWeight::SEMIBOLD)
                                .min_w(px(0.))
                                .truncate(),
                            )
                    });
                    view()
                        .rounded(px(8.))
                        .border_1()
                        .px(px(16.))
                        .py(px(12.))
                        .gap(px(6.))
                        .transition_colors()
                        .duration(duration(150.))
                        .bg(move || -> AdaptiveColor {
                            if playing() {
                                rgb(t.soft).into()
                            } else {
                                rgba(0).into()
                            }
                        })
                        .border_color(move || -> AdaptiveColor {
                            if playing() {
                                rgb(t.soft_border).into()
                            } else {
                                rgba(0).into()
                            }
                        })
                        .hover(move |v| v.bg(t.hover_bg()))
                        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
                        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    view()
                                        .flex_row()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .items_center()
                                        .gap(px(8.))
                                        .when_some(speaker_badge, |v, badge| v.child(badge))
                                        .child(
                                            action("点击从此句回放原声", play)
                                                .flex_none()
                                                .bg(rgb(t.well))
                                                .h(px(21.))
                                                .px(px(6.))
                                                .disabled(player.is_none())
                                                .child(
                                                    line(short_clock(at), 11., t.subtle)
                                                        .font_family(MONO_FONT),
                                                ),
                                        ),
                                )
                                .child(dynamic(move || {
                                    let marked = starred();
                                    action(
                                        if marked { "取消重点" } else { "标记重点" },
                                        move || {
                                            doc.recording.update(|r| {
                                                if !r.stars.remove(&at) {
                                                    r.stars.insert(at);
                                                }
                                                if r.stars.is_empty() {
                                                    only.set(false)
                                                }
                                            })
                                        },
                                    )
                                    .w(px(24.))
                                    .h(px(24.))
                                    .px(px(0.))
                                    .opacity(move || {
                                        if marked || hovered.get() { 1f32 } else { 0f32 }
                                    })
                                    .focus_visible(|v| v.opacity(1.))
                                    .child(glyph(
                                        "M12 2l3.1 6.4 6.9 1-5 4.9 1.2 6.9L12 18l-6.2 3.2L7 14.3 2 9.4l6.9-1z",
                                        if marked { t.warn } else { t.subtle },
                                        14.,
                                    ))
                                })),
                        )
                        .child(
                            view()
                                .when(player.is_some(), |v| v.cursor_pointer().on_press(play))
                                .child(
                                    raw_line(cue.text, 13.5, t.fg)
                                        .line_height(nsh_core::LineHeight::Multiple(1.7)),
                                ),
                        )
                }))
        }))
}

pub fn dialogue(s: Studio, inline: bool) -> View {
    let t = theme();
    let doc = s.transcript;
    let player = Transport::new(s, doc);
    let query = signal(String::new());
    let summary = signal(
        s.busy.get_untracked() == Some((Page::Transcript, Activity::Processing))
            || doc.recording.with_untracked(|r| !r.summary.is_empty()),
    );
    let editing =
        signal(application::edited_track(&doc.track(), &doc.text.get_untracked()).is_err());
    let export_timestamp = signal(true);
    let export_speaker = signal(true);
    let normal = move || !summary.get() && !editing.get();
    let header = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .min_h(px(46.))
        .px(px(16.))
        .py(px(6.))
        .gap(px(4.))
        .border_b_1()
        .border_color(rgb(t.line))
        .child(
            segments(
                &["对话原文", "AI 纪要"],
                move || summary.get() as usize,
                move |i| {
                    if i == 1
                        && editing.get_untracked()
                        && let Err(e) =
                            application::edited_track(&doc.track(), &doc.text.get_untracked())
                    {
                        s.message.set(e);
                        return;
                    }
                    summary.set(i == 1);
                    if i == 1 {
                        editing.set(false);
                    }
                },
            )
            .w(px(168.)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(4.))
                .child(when(normal, move || {
                    view()
                        .relative()
                        .justify_center()
                        .child(
                            editor(
                                "搜索原话或说话人",
                                "搜索原话或说话人",
                                28.,
                                move || query.get(),
                                move |v| query.set(v.into()),
                            )
                            .w(px(172.))
                            .pl(px(28.))
                            .text_size(px(12.)),
                        )
                        .child(
                            view()
                                .absolute()
                                .left(px(9.))
                                .pointer_events(PointerEvents::None)
                                .child(glyph(
                                    "M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0m-2 6 6 6",
                                    t.faint,
                                    14.,
                                )),
                        )
                }))
                .child(when(
                    move || !summary.get() && s.layout.get() == Layout::Pro,
                    move || {
                        dynamic(move || {
                            let edit = editing.get();
                            tool(
                                if edit { "保存" } else { "编辑" },
                                if edit { CHECK } else { panels::EDIT },
                                move || {
                                    if edit
                                        && let Err(err) = application::edited_track(
                                            &doc.track(),
                                            &doc.text.get_untracked(),
                                        )
                                    {
                                        s.message.set(err);
                                        return;
                                    }
                                    editing.set(!edit)
                                },
                            )
                        })
                    },
                ))
                .child(when(
                    move || {
                        s.layout.get() == Layout::Pro
                            && doc.has_previous()
                            && s.busy.get().is_none()
                    },
                    move || {
                        tool("切换至上一份草稿", SWAP, move || {
                            doc.swap();
                            let need_edit = application::edited_track(
                                &doc.track(),
                                &doc.text.get_untracked(),
                            )
                            .is_err();
                            editing.set(need_edit);
                            if need_edit || doc.recording.with_untracked(|r| r.summary.is_empty()) {
                                summary.set(false);
                            }
                        })
                    },
                ))
                .child(copy_button(
                    move || {
                        if summary.get_untracked() {
                            doc.recording.with_untracked(|r| r.summary.clone())
                        } else {
                            let (title, names) = doc.recording.with_untracked(|r| {
                                let title = r
                                    .file
                                    .as_ref()
                                    .and_then(|p| p.file_stem())
                                    .and_then(|v| v.to_str())
                                    .unwrap_or("录音转写")
                                    .to_owned();
                                (title, r.speaker_names.clone())
                            });
                            application::transcript_text(
                                &title,
                                &doc.track(),
                                &doc.text.get_untracked(),
                                false,
                                export_timestamp.get_untracked(),
                                export_speaker.get_untracked(),
                                &names,
                            )
                            .unwrap_or_else(|_| {
                                application::transcript_plain_with_speakers(
                                    &doc.track(),
                                    &doc.text.get_untracked(),
                                    &names,
                                )
                            })
                        }
                    },
                    s.message,
                ))
                .child(export_menu(s, summary, editing, export_timestamp, export_speaker)),
        );
    let body = cross_slide(
        false,
        move || summary.get(),
        |_, next| SlideMotion::Horizontal(next),
        move |show_summary| {
            if show_summary {
                return summary_panel(s, player).bg(t.canvas_bg());
            }
            if editing.get() {
                return view().p(px(20.)).child(editor(
                    "编辑对话",
                    "每个识别片段一行",
                    300.,
                    move || doc.text.get(),
                    move |v| {
                        doc.text.set(v.to_owned());
                        doc.recording.update(|r| r.summary.clear());
                    },
                ));
            }
            dialogue_rows(s, query, player).bg(t.canvas_bg())
        },
    );
    view()
        .flex_1()
        .min_h(px(350.))
        .child(header)
        .child(if inline {
            view().child(body).into_element()
        } else {
            scroll_fade(s.preview, body).into_element()
        })
        .when_some(player, |v, p| v.child(p.bar(doc)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_token_parser_supports_bracketed_and_bare_anchors() {
        let s = "见 [01:23] 以及 02:45 和 1:02:30 处";
        let first = find_next_timestamp_token(s).expect("bracketed");
        assert_eq!((first.2, &s[first.0..first.1]), (83_000, "[01:23]"));
        let rest1 = &s[first.1..];
        let second = find_next_timestamp_token(rest1).expect("bare mm:ss");
        assert_eq!((second.2, &rest1[second.0..second.1]), (165_000, "02:45"));
        let rest2 = &rest1[second.1..];
        let third = find_next_timestamp_token(rest2).expect("bare h:mm:ss");
        assert_eq!((third.2, &rest2[third.0..third.1]), (3_750_000, "1:02:30"));
        assert!(find_next_timestamp_token("比例 10:200 或 12:99").is_none());
    }
}
