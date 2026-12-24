use super::*;
use crate::audio_dsp::{Clip, DspParams, PARAMS};
use nsh_core::element::{ImageSrc, blocking};
use std::{sync::Arc, time::Duration};
use tokio::sync::{oneshot, watch};

#[derive(Clone, Copy)]
pub struct Lab {
    clips: Stored<[Option<Arc<Clip>>; 2]>,
    pub(crate) recording: Signal<bool>,
    stop: Stored<Option<oneshot::Sender<()>>>,
    revision: Signal<usize>,
    ready: Signal<bool>,
    track: Signal<Option<usize>>,
    playing: Signal<bool>,
    position: Signal<f32>,
    info: Signal<String>,
}
impl Lab {
    fn stop_record(self) {
        if let Some(tx) = self.stop.replace(None) {
            let _ = tx.send(());
        }
    }
    fn reset_player(self) {
        self.track.set(None);
        self.playing.set(false);
        self.position.set(0.);
    }
    pub fn new() -> Self {
        Self {
            clips: stored([None, None]),
            stop: stored(None),
            recording: signal(false),
            revision: signal(0),
            ready: signal(false),
            position: signal(0.),
            playing: signal(false),
            track: signal(None),
            info: signal(String::new()),
        }
    }
    pub fn watch(self, s: Studio) {
        #[cfg(windows)]
        if s.preview && std::env::args().nth(11).as_deref() == Some("lab") {
            let pcm = (0..16000)
                .map(|i| {
                    let x = i as f32;
                    (x * 0.07).sin() * (x * 0.001).sin().abs() * 0.2
                })
                .collect();
            match Clip::new(pcm, 16000) {
                Ok(v) => self.clips.with(|c| c[0] = Some(Arc::new(v))),
                Err(e) => self.info.set(e),
            }
        }

        let visible = computed(move || {
            !s.preview
                && s.page.get() == Page::Settings
                && s.tab.get() == 1
                && s.layout.get() == Layout::Pro
                && s.modal.get().is_none()
                && s.busy.get().is_none()
                && s.meeting_state.get().is_none()
                && desk::window_state().is_some_and(|w| w.visible)
                && lifecycle() != nsh_core::platform::Lifecycle::Background
        });
        effect(move || {
            if !self.recording.get() {
                return;
            }
            if !visible.get_untracked()
                || s.busy.get_untracked().is_some()
                || s.meeting_state.get_untracked().is_some()
            {
                self.recording.set(false);
                return;
            }
            let mic = s.prefs.with_untracked(|p| p.mic.clone());
            self.reset_player();
            let (tx, rx) = oneshot::channel();
            self.stop.replace(Some(tx));
            self.info.set("正在录音，最长 60 秒".into());
            spawn(async move {
                let result = blocking(move || engine::lab::record(mic, rx))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
                self.stop.replace(None);
                self.recording.set(false);
                match result {
                    Ok(clip) => {
                        self.clips.replace([Some(Arc::new(clip)), None]);
                        self.info.set("录音完成".into());
                        self.revision.update(|i| *i += 1);
                    }
                    Err(e) => self.info.set(format!("录音失败：{e}")),
                }
            });
        });
        let mic = computed(move || s.prefs.with(|p| p.mic.clone()));
        effect(move || {
            let _ = mic.get();
            self.stop_record()
        });
        let settings = computed(move || s.prefs.with(|p| p.dsp.clone()));
        effect(move || {
            if !visible.get() {
                self.stop_record();
                self.reset_player()
            }
        });
        effect(move || {
            let _ = self.revision.get();
            let params = settings.get();
            let Some(raw) = self.clips.with(|v| v[0].clone()) else {
                return;
            };
            self.reset_player();
            self.ready.set(false);
            self.clips.with(|v| v[1] = None);
            spawn(async move {
                timer(Duration::from_millis(120)).await;
                let cancel = Arc::new(crate::cancellation::CancellationFlag::default());
                let _guard = cancel.cancel_on_drop();
                match blocking(move || raw.processed(params, &cancel))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r)
                {
                    Ok(clip) => {
                        self.clips.with(|v| v[1] = Some(Arc::new(clip)));
                        self.ready.set(true);
                    }
                    Err(e) => self.info.set(format!("处理失败：{e}")),
                }
            });
        });
        effect(move || {
            if !visible.get() || !self.playing.get() {
                return;
            }
            let Some(i) = self.track.get() else { return };
            let Some(clip) = self.clips.with(|v| v[i].clone()) else {
                return;
            };
            let start = self.position.get_untracked();
            spawn(async move {
                let (tx, mut rx) = watch::channel(start);
                let task = blocking(move || engine::lab::play(clip, start, tx));
                tokio::pin!(task);
                let result = loop {
                    tokio::select! {
                        r=&mut task=>break r,
                        Ok(())=rx.changed()=>self.position.set(*rx.borrow_and_update()),
                    }
                };
                if let Err(e) = result.map_err(|e| e.to_string()).and_then(|r| r) {
                    self.info.set(format!("播放失败：{e}"))
                }
                self.reset_player();
            });
        });
    }
    fn play(self, i: usize) -> AnyElement {
        dynamic(move || {
            let active = self.track.get() == Some(i);
            let playing = active && self.playing.get();
            let caption = format!(
                "{}{}",
                if playing {
                    "❚❚ 暂停"
                } else if active {
                    "▶ 继续"
                } else {
                    "▶ 播放"
                },
                ["原始", "处理后"][i]
            );
            button(&caption, playing, move || {
                if !active {
                    self.position.set(0.);
                    self.track.set(Some(i));
                }
                self.playing.set(!playing);
            })
            .h(px(28.))
            .disabled(move || self.recording.get() || !self.ready.get())
        })
    }
    fn chart(self, i: usize) -> View {
        let t = theme();
        view().gap(px(4.)).child(line(["原始波形","处理后波形（响度 + 均衡）"][i],12.,t.subtle))
         .child(view().w_full().h(px(90.)).relative().overflow_hidden().rounded(px(8.)).border_1().border_color(rgb(t.line)).bg(rgb(t.bg))
          .child(view().absolute().left(px(0.)).right(px(0.)).top(relative(0.5)).h(px(1.)).bg(rgb(t.line)))
          .child(dynamic(move||{
             let _=self.revision.get();
             let _=self.ready.get();
             let mut v=view().absolute().inset(px(0.));
             if let Some(clip)=self.clips.with(|v|v[i].clone()){
                let mut path=String::new();
                use std::fmt::Write;
                for (x,(lo,hi)) in clip.wave.iter().enumerate(){
                    let _=write!(path,"M{x} {:.1}V{:.1}",45.-hi*45.,45.-lo*45.);
                }
                let color=if i==0 {t.faint}else{t.fg};
                let width=clip.wave.len();
                let src=ImageSrc::svg_markup(&format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="90" viewBox="0 0 {width} 90" preserveAspectRatio="none"><path stroke="#{color:06x}" fill="none" d="{path}"/></svg>"##));
                v=v.child(svg(src).w_full().h_full());
             }
             v
          }))
          .child(when(move||self.track.get()==Some(i),move||view().absolute().top(px(0.)).bottom(px(0.)).w(px(2.)).bg(rgb(t.accent)).left(move||Length::from(relative(self.position.get()))))))
    }
}
pub fn panel(s: Studio) -> View {
    let t = theme();
    let lab = s.lab;
    let slider = move |i: usize| {
        let p = &PARAMS[i];
        let read = move |mut v: DspParams| (*((p.field)(&mut v)) * 2.).round() as i32;
        panels::slider(
            p.label,
            p.range,
            read(Default::default()),
            move || s.prefs.with(|v| read(v.dsp.clone())),
            move |n| s.prefs.update(|v| *(p.field)(&mut v.dsp) = n as f32 / 2.),
            2,
            p.format,
        )
        .tooltip(line(p.hint, 12., t.fg))
    };
    view()
        .child(
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .pt(px(26.))
                .pb(px(8.))
                .child(group("响度归一化").pt(px(0.)).tooltip(line(
                    "自动将人声音量拉齐到合适水平，设置会自动用于之后的语音输入。",
                    12.,
                    t.fg,
                )))
                .child(button("恢复默认", false, move || {
                    s.prefs.update(|p| p.dsp = Default::default())
                })),
        )
        .children((0..3).map(slider))
        .child(group("均衡器（高低频）").pt(px(30.)).pb(px(10.)))
        .children((3..5).map(slider))
        .child(
            group("录音试听与波形")
                .pt(px(32.))
                .pb(px(10.))
                .tooltip(line(
                    "先录一段话，再调整参数，分别播放原始和处理后的声音进行比较。",
                    12.,
                    t.fg,
                )),
        )
        .child(row(
            "试听",
            view()
                .flex_row()
                .flex_wrap()
                .max_w(relative(0.85))
                .gap(px(8.))
                .items_center()
                .child(dynamic(move || {
                    if lab.recording.get() {
                        stop_button("停止录音", 28., move || lab.stop_record())
                    } else {
                        button("● 开始录音", true, move || {
                            if !s.preview {
                                lab.recording.set(true)
                            }
                        })
                        .h(px(28.))
                        .disabled(move || {
                            s.busy.get().is_some() || s.meeting_state.get().is_some()
                        })
                    }
                }))
                .child(lab.play(0))
                .child(lab.play(1)),
        ))
        .child(dynamic(move || {
            let msg = lab.info.get();
            if msg.is_empty() {
                return view();
            }
            let is_err = msg.contains("失败") || msg.contains("错误") || msg.contains("无法");
            let is_ok = msg.contains("完成") || msg.contains("成功") || msg.contains("已录制");
            let color = if is_err {
                t.err
            } else if is_ok {
                t.success
            } else {
                t.muted
            };
            view().py(px(4.)).child(line(msg, 12., color))
        }))
        .child(
            view()
                .p(px(14.))
                .gap(px(12.))
                .child(dynamic(move || {
                    let _ = lab.ready.get();
                    let _ = lab.revision.get();
                    let clips = lab.clips.get();
                    let card = |title: &'static str, value: String| {
                        view()
                            .flex_1()
                            .min_w(px(120.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(t.line))
                            .bg(t.surface_bg())
                            .px(px(10.))
                            .py(px(8.))
                            .gap(px(2.))
                            .child(line(title, 11.5, t.subtle))
                            .child(
                                line(value, 12.5, t.fg)
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                    };
                    view()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(card(
                            "原始",
                            clips[0]
                                .as_ref()
                                .map_or("LUFS —｜RMS — dB｜峰值 — dB".into(), |c| c.stats.clone()),
                        ))
                        .child(card(
                            "处理后",
                            clips[1]
                                .as_ref()
                                .map_or("LUFS —｜RMS — dB｜峰值 — dB".into(), |c| c.stats.clone()),
                        ))
                        .child(card(
                            "削波样本",
                            clips[1]
                                .as_ref()
                                .map_or("—".into(), |v| v.clipped.to_string()),
                        ))
                }))
                .child(lab.chart(0))
                .child(lab.chart(1)),
        )
}
