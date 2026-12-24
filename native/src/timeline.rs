use super::*;
use crate::application::{Change, Cue, Export, Page::Captions, short_clock};
use crate::state::{CueEdit, Document};
use crate::transcript::Transport;
use nsh_core::overlay::{Align, Placement};

const SPLIT: &str =
    "M9 5a3 3 0 1 1-6 0 3 3 0 1 1 6 0M9 19a3 3 0 1 1-6 0 3 3 0 1 1 6 0M8 7l13 14M8 17L21 3";
fn precise_clock(ms: u64) -> String {
    format!("{}.{:03}", short_clock(ms), ms % 1000)
}
fn parse_clock(value: &str) -> Option<u64> {
    let clean = value.trim().replace(',', ".");
    let mut seconds = 0.;
    for (i, part) in clean.split(':').enumerate() {
        let part = part.trim();
        if i > 2
            || !part.starts_with(|c: char| c.is_ascii_digit())
            || !part.ends_with(|c: char| c.is_ascii_digit())
            || !part.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            return None;
        }
        seconds = 60. * seconds + part.parse::<f64>().ok()?;
    }
    let ms = (seconds * 1000.).round();
    (ms < 360_000_000.).then_some(ms as u64)
}
const SCALE: f32 = 60.;
const ZOOM: [f32; 6] = [0.5, 0.75, 1., 1.5, 2., 3.];

pub fn menu(s:Studio, shown:Signal<bool>, trigger:View, above:bool, width:f32, body:impl Fn()->View+'static)->View{
    let t=theme();
    let anchor=element_ref();
    let mounted = signal(shown.get_untracked());
    let close = move || shown.set(false);
    effect(move || {
        if shown.get() {
            mounted.set(true)
        } else if mounted.get_untracked() {
            spawn(async move {
                timer(std::time::Duration::from_millis(duration(125.) as u64)).await;
                if shown.try_get() == Some(false) {
                    mounted.try_set(false);
                }
            });
        }
    });
    view().flex_none().child(trigger.element_ref(&anchor))
    .child(dynamic(move||{
        if !mounted.get()||outgoing(){return view().into_element()}
        let phase=animated_value(if s.preview||reduce_motion(){1.}else{0.});
        effect(move||{
            if shown.get(){let _=phase.timing(1.,duration(150.),Easing::Bezier(0.22,1.,0.36,1.));}
            else {let _=phase.timing(0.,duration(125.),Easing::Bezier(0.4,0.,1.,1.));}
        });
        let panel=view().p(px(4.)).bg(t.overlay_bg()).border_1().border_color(rgb(t.edge)).rounded(px(8.)).shadow(menu_shadow())
            .bind_opacity(&phase).child(body());
        overlay().anchor(&anchor).align(Align::End).placement(if above{Placement::Top}else{Placement::Bottom})
            .offset(px(6.)).margin(px(8.)).w(px(width)).closing(move||!shown.get())
            .on_press_outside(move|_:&Point<Points>|close()).on_cancel(move||{close();anchor.focus()}).child(panel).into_element()
    }))
}

pub fn exports(s: Studio, live: bool, above: bool) -> View {
    let t = theme();
    let shown = signal(s.preview && std::env::args().nth(11).as_deref() == Some("captionexport"));
    let close=move||shown.set(false);
    let color = if live { t.muted } else { on_accent() };
    let trigger=action("导出",move||shown.update(|v|*v=!*v))
        .h(px(28.)).gap(px(6.)).when(!live,primary_face)
        .disabled(move|| if live { !s.has_live_captions() } else { s.busy.get().is_some_and(|(p,_)|p==Captions) })
        .child(glyph(panels::UPLOAD,color,14.)).child(line("导出",12.,color))
        .child(view().transition_transform().duration(duration(FAST)).rotate(move||deg(if shown.get(){180.}else{0.})).child(glyph(DOWN,color,12.)));
    menu(s,shown,trigger,above,176.,move||view().children([
                (Export::Srt,"SRT 字幕",".srt",icon_path(Captions)),
                (Export::Vtt,"WebVTT 字幕",".vtt","M5 2h10l5 5v15H5zM10 11l-3 3 3 3m4-6 3 3-3 3"),
                (Export::Text,"TXT 纯文本",".txt",icon_path(Page::Transcript)),
                (Export::Lrc,"LRC 歌词",".lrc","M9 18V5l12-3v13M9 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0M21 15a3 3 0 1 1-6 0 3 3 0 1 1 6 0")
            ].into_iter().filter(move|(k,..)|!live||*k!=Export::Lrc).map(move|(k,name,suffix,path)|{
                let c=if k==Export::Srt{t.accent}else{t.fg};
                action(name,move||{close();if live{s.export_live_captions(k)}else{s.export(Captions,k)}}).h(px(30.)).gap(px(8.))
                    .when(k==Export::Srt,|v|v.bg(rgb(t.soft)))
                    .child(glyph(path,c,14.)).child(line(name,12.,c).flex_1()).child(line(suffix,11.,t.subtle))
            })))
}

#[derive(Clone, Copy)]
struct Timeline {
    s: Studio,
    doc: Document,
    player: Option<Transport>,
    position: Signal<u64>,
    full: bool,
    row: Signal<f32>,
    zoom: Signal<usize>,
    amplitude: Signal<usize>,
    selected: Signal<Option<usize>>,
    seen_revision: Stored<u64>,
    list: ElementRef,
    ruler: ElementRef,
    zoom_handled_at: Stored<Option<std::time::Instant>>,
}

impl Timeline {
    fn row_height(self) -> f32 {
        self.row.get()
    }

    fn select(self, i: usize, ms: u64, seek: bool) {
        let inserted_before = self
            .doc
            .edit
            .with_untracked(|v| v.as_ref().is_some_and(|e| e.insert && e.index < i));
        if !self.s.finish_caption() {
            return;
        }
        self.seen_revision.replace(self.doc.revision.get_untracked());
        let i = i + usize::from(inserted_before);
        self.selected.set(Some(i));
        self.list.scroll_to(
            point(
                px(0.),
                px((i as f32 * self.row_height() - self.row_height()).max(0.)),
            ),
            !reduce_motion(),
        );
        if seek {
            if let Some(player) = self.player {
                player.seek(ms)
            }
            self.position.set(ms);
            self.ruler.scroll_to(
                point(px((ms as f32 * self.scale() / 1000. - 84.).max(0.)), px(0.)),
                false,
            );
        }
    }
    fn scale(self) -> f32 {
        SCALE * ZOOM[self.zoom.get()]
    }
    fn seek(self, ms: u64) {
        if let Some(player) = self.player {
            player.seek(ms)
        }
        self.position.set(ms);
    }
    fn controls(self) -> View {
        let t = theme();
        let gap = signal("500".to_string());
        let attach = |text: &'static str, index: Signal<usize>, hint: &'static str| {
            view()
                .rounded_full()
                .border_1()
                .border_color(rgb(t.line))
                .px(px(8.))
                .py(px(4.))
                .tooltip(line(hint, 12., t.fg))
                .child(
                    nsh_core::prelude::text(move || {
                        format!(
                            "{} {:.0}%",
                            crate::i18n::t(text),
                            100. * ZOOM[index.get()]
                        )
                    })
                    .text_size(px(11.))
                    .text_color(rgb(t.subtle)),
                )
        };
        let apply = move || {
            let Ok(threshold) = gap.get_untracked().parse::<u64>() else {
                self.s.message.set("间隙应为非负整数毫秒".into());
                return;
            };
            if self.s.finish_caption() {
                let mut cues = self.doc.track.get_untracked();
                crate::application::close_gaps(&mut cues, threshold);
                self.selected.set(None);
                self.doc.revise(cues);
            }
        };
        let media = self.player;
        view()
            .flex_row()
            .items_center()
            .flex_wrap()
            .gap(px(10.))
            .px(px(16.))
            .pt(px(12.))
            .child(dynamic(move || {
                button(
                    if media.is_some_and(|p| p.playing.get()) {
                        "暂停"
                    } else {
                        "播放"
                    },
                    true,
                    move || {
                        if let Some(p) = media {
                            p.toggle()
                        }
                    },
                )
                .w(px(64.))
                .h(px(26.))
                .disabled(media.is_none())
            }))
            .children(
                [("−5s", -5000), ("+5s", 5000)]
                    .into_iter()
                    .map(move |(name, delta)| {
                        button(name, false, move || {
                            if let Some(p) = media {
                                p.jump(delta)
                            }
                        })
                        .px(px(5.))
                        .disabled(media.is_none())
                    }),
            )
            .when_some(media, |v, p| v.child(p.rate_button()))
            .when(media.is_none(), |v| {
                v.child(line("1×", 12., t.faint).mx(px(6.)))
            })
            .child(attach(
                "时间轴",
                self.zoom,
                "按住 Ctrl 并滚动鼠标滚轮可缩放时间轴。",
            ))
            .child(attach(
                "波形",
                self.amplitude,
                "按住 Alt 并滚动鼠标滚轮可缩放波形。",
            ))
            .child(
                view()
                    .flex_row()
                    .gap(px(6.))
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(t.line))
                    .px(px(8.))
                    .py(px(4.))
                    .tooltip(line(
                        "把短暂的字幕空白接起来：前一句延长到后一句开始，避免字幕忽隐忽现。",
                        12.,
                        t.fg,
                    ))
                    .child(line("间隙 ≤", 11., t.subtle))
                    .child(
                        editor(
                            "间隙阈值",
                            "0",
                            24.,
                            move || gap.get(),
                            move |v| gap.set(v.into()),
                        )
                        .text_size(px(11.))
                        .px(px(6.))
                        .py(px(2.))
                        .w(px(56.))
                        .rounded(px(4.))
                        .on_key_down(move |e: &KeyEvent| {
                            let delta = match e.key.as_ref() {
                                "ArrowDown" => -10,
                                "ArrowUp" => 10,
                                _ => return,
                            };
                            if let Ok(ms) = gap.get_untracked().parse::<u64>() {
                                gap.set(ms.saturating_add_signed(delta).to_string())
                            }
                        }),
                    )
                    .child(line("ms", 11., t.subtle)),
            )
            .child(
                secondary("合并字幕间隙", apply)
                    .disabled(move || self.doc.track.with(|v| v.len() < 2)),
            )
    }

    fn progress(self) -> View {
        let t = theme();
        let width = signal(1f32);
        let length = computed(move || {
            self.doc
                .track
                .with(|track| track.last().map_or(0, |c| c.end))
                .max(self.doc.recording.with(|r| r.duration))
        });
        let seek = move |x: f32| {
            self.seek(
                (x / width.get_untracked().max(1.) * length.get_untracked() as f32)
                    .clamp(0., length.get_untracked() as f32) as u64,
            )
        };
        view()
            .flex_1()
            .min_w(px(180.))
            .items_center()
            .flex_row()
            .gap(px(12.))
            .child(
                text(move || {
                    format!(
                        "{} / {}",
                        precise_clock(self.position.get()),
                        precise_clock(length.get())
                    )
                })
                .text_color(rgb(t.subtle))
                .text_size(px(12.)),
            )
            .child(
                view()
                    .flex_1()
                    .h(px(22.))
                    .items_center()
                    .justify_center()
                    .label(crate::i18n::t("播放进度").into_owned())
                    .cursor_pointer()
                    .pointer_events(PointerEvents::BoxOnly)
                    .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
                    .claim_touches(TouchClaim::on_move())
                    .on_responder_move(move |e: &ResponderEvent| seek(e.location.x.0))
                    .on_press(move |e: &PressEvent| seek(e.position.x.0))
                    .child(
                        view()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgb(t.line))
                            .child(view().h_full().rounded_full().bg(rgb(t.accent)).w(move || {
                                Length::from(relative(
                                    (self.position.get() as f32 / length.get().max(1) as f32)
                                        .min(1.),
                                ))
                            })),
                    ),
            )
    }

    fn ruler(self) -> View {
        let t = theme();
        let width = signal(620f32);
        let amplitude = self.amplitude;
        let offset = signal(0.);
        let tracks = computed(move || self.doc.track());
        let left = move || self.position.get() as f32 * self.scale() / 1000.;
        let viewport =
            computed(move || ((offset.get() / 128.) as usize, width.get().ceil() as usize));
        if let Some(player) = self.player {
            effect(move || {
                let x = left();
                let start = offset.get_untracked();
                if player.playing.get() && (x < start + 48. || x > start + width.get() - 88.) {
                    self.ruler
                        .scroll_to(point(px((x - width.get() / 3.).max(0.)), px(0.)), false);
                }
            });
        }
        let pan_anchor = stored(None::<(f32, f32)>);
        view()
            .h(px(119.))
            .bg(rgb(t.bg))
            .flex_none()
            .border_b_1()
            .border_color(rgb(t.line))
            .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
            .child(
                scroll()
                    .horizontal()
                    .flex_1()
                    .element_ref(&self.ruler)
                    .on_scroll(move |e: &ScrollEvent| offset.set(e.offset.x.0))
                    .on_mouse_move(move |e: &MouseEvent| {
                        if e.pressed_button == Some(nsh_core::MouseButton::Middle) {
                            let anchor = pan_anchor.with(|a| {
                                *a.get_or_insert((e.page_position.x.0, offset.get_untracked()))
                            });
                            let next = (anchor.1 - (e.page_position.x.0 - anchor.0)).max(0.);
                            self.ruler.scroll_to(point(px(next), px(0.)), false);
                        } else {
                            pan_anchor.replace(None);
                        }
                    })
                    .on_mouse_up(move |e: &MouseEvent| {
                        if e.button == Some(nsh_core::MouseButton::Middle) {
                            pan_anchor.replace(None);
                        }
                    })
                    .on_mouse_leave(move |_: &MouseEvent| {
                        pan_anchor.replace(None);
                    })
                    .child(dynamic(move || {
                        let scale = self.scale() / 1000.;
                        let length = tracks
                            .with(|v| v.last().map_or(0, |c| c.end))
                            .max(self.doc.recording.with(|r| r.duration));
                        let total = width.get().max(length as f32 * scale + 96.);
                        let (tile, w) = viewport.get();
                        let a = tile.saturating_sub(1) as f32 * 128.;
                        let b = (a + w as f32 + 384.).min(total);
                        let secs = (a / self.scale()).floor() as usize
                            ..=(b / self.scale()).min(length as f32 / 1000.).floor() as usize;
                        let peaks = self.doc.recording.with(|r| {
                            if r.peaks.is_empty() || r.duration == 0 {
                                return vec![];
                            }
                            let n = r.peaks.len();
                            let end = r.duration as f32 * scale;
                            ((a / 3.) as usize..(b.min(end) / 3.) as usize)
                                .map(|i| {
                                    let k = ((i * 3) as f32 * n as f32 / end) as usize;
                                    (
                                        i as f32 * 3.,
                                        (r.peaks[k.min(n - 1)].clamp(0., 1.).sqrt()
                                            * 46.
                                            * ZOOM[amplitude.get()])
                                        .clamp(2., 52.),
                                    )
                                })
                                .collect::<Vec<_>>()
                        });
                        view()
                            .relative()
                            .w(px(total))
                            .h(px(118.))
                            .overflow_hidden()
                            .on_wheel(move |e: &WheelEvent| {
                                let delta = e.delta.points(px(32.));
                                let shift = if delta.x.0.abs() > delta.y.0.abs() {
                                    delta.x.0
                                } else {
                                    delta.y.0
                                };
                                if shift == 0. {
                                    return;
                                }
                                let next = |n: usize| {
                                    if shift < 0. {
                                        (n + 1).min(ZOOM.len() - 1)
                                    } else {
                                        n.saturating_sub(1)
                                    }
                                };
                                let current = offset.get_untracked();
                                let x = if e.modifiers.ctrl {
                                    self.zoom_handled_at.replace(Some(std::time::Instant::now()));
                                    let idx = next(self.zoom.get_untracked());
                                    let ratio = ZOOM[idx] / ZOOM[self.zoom.get_untracked()];
                                    self.zoom.set(idx);
                                    current + e.position.x.0 * (ratio - 1.)
                                } else if e.modifiers.alt {
                                    self.zoom_handled_at.replace(Some(std::time::Instant::now()));
                                    amplitude.update(|i| *i = next(*i));
                                    return;
                                } else {
                                    current + shift
                                };
                                self.ruler.scroll_to(point(px(x.max(0.)), px(0.)), false)
                            })
                            .child(
                                view()
                                    .absolute()
                                    .top(px(0.))
                                    .left(px(0.))
                                    .w_full()
                                    .h_full()
                                    .pointer_events(PointerEvents::BoxOnly)
                                    .cursor_pointer()
                                    .on_press(move |e: &PressEvent| {
                                        self.seek(((e.position.x.0 / scale) as u64).min(length))
                                    })
                                    .child(view().h(px(20.)).border_b_1().border_color(rgb(t.line)))
                                    .children(secs.map(move |i| {
                                        view()
                                            .absolute()
                                            .left(px(i as f32 * self.scale()))
                                            .top(px(0.))
                                            .h(px(20.))
                                            .border_l_1()
                                            .border_color(rgb(t.line))
                                            .when(i % 10 == 0, |v| {
                                                v.child(
                                                    line(
                                                        short_clock(i as u64 * 1000),
                                                        10.,
                                                        t.muted,
                                                    )
                                                    .ml(px(3.))
                                                    .mt(px(2.)),
                                                )
                                            })
                                    }))
                                    .when(self.full, |v| {
                                        v.children([(24., 52.), (82., 26.)].into_iter().map(
                                            move |(top, h)| {
                                                view()
                                                    .absolute()
                                                    .top(px(top))
                                                    .left(px(0.))
                                                    .h(px(h))
                                                    .w(px(length as f32 * scale + 80.))
                                                    .border_1()
                                                    .border_color(rgb(t.line))
                                                    .rounded(px(8.))
                                            },
                                        ))
                                    })
                                    .children(peaks.into_iter().map(move |(x, h)| {
                                        view()
                                            .absolute()
                                            .left(px(x))
                                            .top(px(49. - h / 2.))
                                            .h(px(h))
                                            .w(px(2.))
                                            .bg(rgb(t.faint))
                                            .rounded_full()
                                    })),
                            )
                            .children(tracks.with(|v| {
                                let first = v.partition_point(|c| c.end as f32 * scale < a);
                                v.iter()
                                    .enumerate()
                                    .skip(first)
                                    .take_while(|(_, c)| c.start as f32 * scale < b)
                                    .map(|(i, c)| self.block(i, c, scale))
                                    .collect::<Vec<_>>()
                            }))
                            .child(
                                view()
                                    .absolute()
                                    .top(px(0.))
                                    .left(move || Length::from(px(left())))
                                    .h_full()
                                    .w(px(1.))
                                    .bg(rgb(t.accent))
                                    .pointer_events(PointerEvents::None),
                            )
                    })),
            )
    }

    fn playing(self, start: u64, end: u64) -> bool {
        self.player.is_some_and(|p| p.playing.get()) && (start..end).contains(&self.position.get())
    }

    fn block(self, i: usize, c: &Cue, scale: f32) -> View {
        let t = theme();
        let start = c.start;
        let end = c.end;
        let bounds = signal((start, end));
        let handle = stored(0i32);
        let selected = move || self.selected.get() == Some(i) || self.playing(start, end);
        let doc = self.doc;
        let limits = doc.track.with_untracked(|v| {
            (
                if i == 0 { 0 } else { v[i - 1].end },
                v.get(i + 1).map_or(359999999, |v| v.start),
            )
        });
        view()
            .absolute()
            .top(px(81.))
            .h(px(28.))
            .rounded(px(6.))
            .px(px(6.))
            .justify_center()
            .left(move || Length::from(px(bounds.get().0 as f32 * scale)))
            .w(move || {
                let (a, b) = bounds.get();
                Length::from(px(((b - a) as f32 * scale).max(3.)))
            })
            .border_1()
            .border_color(move || rgb(if selected() { t.accent } else { t.edge }))
            .bg(move || if selected() { rgb(t.soft) } else { t.strong_bg() })
            .overflow_hidden()
            .focusable(true)
            .cursor_pointer()
            .label(c.text.clone())
            .pointer_events(PointerEvents::BoxOnly)
            .hover(move |v| v.border_color(rgb(t.accent)))
            .on_press(move |_: &PressEvent| self.select(i, start, true))
            .claim_touches(TouchClaim::on_move())
            .on_responder_grant(move |e: &ResponderEvent| {
                let x = e.location.x.0 - e.gesture.delta.x.0;
                let w = (end - start) as f32 * scale;
                handle.replace(if x < 7. && w > 16. {
                    -1
                } else if x > w - 7. && w > 16. {
                    1
                } else {
                    0
                });
            })
            .on_responder_move(move |e: &ResponderEvent| {
                bounds.set(drag(
                    (start, end),
                    limits,
                    handle.get(),
                    (e.gesture.delta.x.0 / scale).round() as i64,
                    (8. / scale) as u64,
                ))
            })
            .on_responder_terminate(move |_: &ResponderEvent| bounds.set((start, end)))
            .on_responder_release(move |_: &ResponderEvent| {
                let (a, b) = bounds.get_untracked();
                if (a, b) == (start, end) {
                    return;
                }
                if !self.s.finish_caption() {
                    bounds.set((start, end));
                    return;
                }
                let mut cues = doc.track.get_untracked();
                if let Some(cue) = cues.get_mut(i)
                    && (cue.start, cue.end) == (start, end)
                    && limits
                        == (
                            if i == 0 {
                                0
                            } else {
                                doc.track.with_untracked(|v| v[i - 1].end)
                            },
                            doc.track
                                .with_untracked(|v| v.get(i + 1).map_or(359999999, |v| v.start)),
                        )
                {
                    cue.start = a;
                    cue.end = b;
                    doc.revise(cues);
                } else {
                    bounds.set((start, end))
                }
            })
            .child(raw_line(c.text.replace('\u{2028}', " "), 11., t.muted).truncate())
    }

    fn time_control(self, i: usize, start: bool, value: u64) -> View {
        let t = theme();
        let label = if start {
            "开始时间"
        } else {
            "结束时间"
        };
        let draft = signal(None::<String>);
        let apply = move |ms: u64| {
            if self
                .doc
                .edit
                .with_untracked(|v| v.as_ref().is_some_and(|d| d.insert))
                || !self.s.finish_caption()
            {
                return;
            }
            let mut track = self.doc.track.get_untracked();
            let Some(cue) = track.get(i) else {
                return;
            };
            let min = if i > 0 { track[i - 1].end } else { 0 };
            let max = track.get(i + 1).map_or(359999999, |next| next.start);
            if cue.start < min || cue.end > max {
                self.s.message.set("请先处理字幕重叠".into());
                return;
            }
            let duration = 100.min(cue.end - cue.start);
            if start {
                track[i].start = ms.clamp(min, cue.end - duration)
            } else {
                track[i].end = ms.clamp(cue.start + duration, max)
            }
            self.doc.revise(track);
        };
        let commit = move || {
            if let Some(text) = draft.get_untracked() {
                draft.set(None);
                if let Some(ms) = parse_clock(&text) {
                    apply(ms)
                } else {
                    self.s
                        .message
                        .set("请输入有效的字幕时间，例如 00:01.250".into())
                }
            }
        };
        let reference = element_ref();
        view()
            .flex_row()
            .gap(px(2.))
            .items_center()
            .child(
                editor(
                    label,
                    "00:00.000",
                    28.,
                    move || draft.get().unwrap_or_else(|| precise_clock(value)),
                    move |text| draft.set(Some(text.into())),
                )
                .element_ref(&reference)
                .select_text_on_focus(true)
                .w(px(92.))
                .px(px(4.))
                .py(px(3.))
                .rounded(px(4.))
                .text_center()
                .text_size(px(12.))
                .text_color(rgb(t.muted))
                .on_submit(move |_: &str| reference.blur())
                .on_blur(commit)
                .on_key_down(move |e: &KeyEvent| {
                    if e.key.as_ref() == "Escape" {
                        draft.set(None);
                        reference.blur()
                    }
                }),
            )
            .children(
                [
                    (
                        "设为播放头",
                        "M12 2v5m0 10v5M2 12h5m10 0h5M19 12a7 7 0 1 1-14 0 7 7 0 0 1 14 0",
                        0i64,
                    ),
                    ("提前 100 毫秒", "M5 12h14", -100),
                    ("推后 100 毫秒", "M5 12h14M12 5v14", 100),
                ]
                .into_iter()
                .map(move |(name, path, delta)| {
                    tool(&format!("{label}{name}"), path, move || {
                        apply(if delta == 0 {
                            self.position.get_untracked()
                        } else {
                            value.saturating_add_signed(delta)
                        })
                    })
                    .w(px(24.))
                    .h(px(28.))
                }),
            )
    }

    fn edit(self, i: usize, c: Cue, active: bool) -> View {
        let t = theme();
        let doc = self.doc;
        let initial = doc
            .edit
            .get_untracked()
            .filter(|v| v.index == i && active)
            .unwrap_or_else(|| CueEdit {
                insert: false,
                index: i,
                start: c.start.to_string(),
                end: c.end.to_string(),
                text: c.text.replace('\u{2028}', "\n"),
            });
        let inserting = initial.insert;
        let caret = stored(0u32);
        let draft = signal(initial);
        let update = move |which: usize, value: &str| {
            draft.update(|d| {
                let field = match which {
                    0 => &mut d.start,
                    1 => &mut d.end,
                    _ => &mut d.text,
                };
                *field = value.into()
            });
            doc.edit.set(Some(draft.get_untracked()));
        };
        let save = move |change| {
            if !active
                && (doc
                    .edit
                    .with_untracked(|e| e.as_ref().is_some_and(|v| v.insert))
                    || !self.s.finish_caption())
            {
                return;
            }
            if change != Change::Save {
                doc.edit.set(Some(draft.get_untracked()))
            }
            if doc.commit_cue(change, self.s.message) {
                self.selected.set(None);
                if matches!(change, Change::Split { .. }) {
                    self.select(i + 1, 0, false);
                }
                reveal();
            }
        };
        let draft_time_control = move |label: &'static str, k: usize| {
            let text_draft = signal(None::<String>);
            let reference = element_ref();
            let current_ms = move || -> u64 {
                draft.with(|d| {
                    let raw = if k == 0 { &d.start } else { &d.end };
                    raw.trim().parse::<u64>().unwrap_or(if k == 0 { c.start } else { c.end })
                })
            };
            let set_ms = move |ms: u64| {
                let clamped = ms.min(359_999_999);
                update(k, &clamped.to_string());
            };
            let commit = move || {
                if let Some(raw) = text_draft.get_untracked() {
                    text_draft.set(None);
                    if let Some(ms) = parse_clock(&raw) {
                        set_ms(ms);
                    } else {
                        self.s
                            .message
                            .set("请输入有效的字幕时间，例如 00:01.250".into());
                    }
                }
            };
            view()
                .flex_row()
                .gap(px(2.))
                .items_center()
                .child(
                    editor(
                        label,
                        "00:00.000",
                        28.,
                        move || text_draft.get().unwrap_or_else(|| precise_clock(current_ms())),
                        move |v| text_draft.set(Some(v.into())),
                    )
                    .element_ref(&reference)
                    .select_text_on_focus(true)
                    .w(px(92.))
                    .px(px(4.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(rgb(t.muted))
                    .on_submit(move |_: &str| reference.blur())
                    .on_blur(commit)
                    .on_key_down(move |e: &KeyEvent| {
                        if e.key.as_ref() == "Escape" {
                            text_draft.set(None);
                            reference.blur();
                        }
                    }),
                )
                .children(
                    [
                        (
                            "设为播放头",
                            "M12 2v5m0 10v5M2 12h5m10 0h5M19 12a7 7 0 1 1-14 0 7 7 0 0 1 14 0",
                            0i64,
                        ),
                        ("提前 100 毫秒", "M5 12h14", -100),
                        ("推后 100 毫秒", "M5 12h14M12 5v14", 100),
                    ]
                    .into_iter()
                    .map(move |(name, path, delta)| {
                        tool(&format!("{label}{name}"), path, move || {
                            text_draft.set(None);
                            let next = if delta == 0 {
                                self.position.get_untracked()
                            } else {
                                current_ms().saturating_add_signed(delta)
                            };
                            set_ms(next);
                        })
                        .w(px(24.))
                        .h(px(28.))
                    }),
                )
        };
        view()
            .px(px(if self.full { 16. } else { 10. }))
            .py(px(10.))
            .gap(px(6.))
            .border_b_1()
            .border_color(rgb(t.line))
            .bg(move || {
                rgb(if active {
                    t.well
                } else if self.playing(c.start, c.end) {
                    t.soft
                } else {
                    t.surface
                })
            })
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(5.))
                    .flex_wrap()
                    .when(self.full && !inserting, |v| {
                        v.child(
                            action("跳转到字幕", move || self.select(i, c.start, true))
                                .px(px(2.))
                                .w(px(28.))
                                .child(line((i + 1).to_string(), 12., t.subtle)),
                        )
                        .child(self.time_control(i, true, c.start))
                        .child(line("→", 12., t.faint))
                        .child(self.time_control(i, false, c.end))
                    })
                    .when(!self.full || inserting, |v| {
                        v.child(draft_time_control("开始时间", 0))
                            .child(line("→", 12., t.faint))
                            .child(draft_time_control("结束时间", 1))
                    })
                    .child(view().flex_1())
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .when(!inserting, |v| {
                                v.when_some(self.player.filter(|_| !self.full), |v, p| {
                                    v.child(tool("回听", "M6 4l13 8-13 8z", move || {
                                        p.play_from(c.start)
                                    }))
                                })
                                .child(tool(
                                    "拆分字幕，换行可指定拆分位置",
                                    SPLIT,
                                    move || {
                                        save(Change::Split {
                                            caret: caret.get(),
                                            playhead: self.position.get_untracked(),
                                        })
                                    },
                                ))
                                .child(
                                    tool(
                                        "合并下一条",
                                        "M3 4h3l6 7v10m6-17h3m-3 0-6 7",
                                        move || save(Change::Join),
                                    )
                                    .disabled(move || doc.track.with(|v| i + 1 >= v.len())),
                                )
                                .child(tool(
                                    "在下方插入一条",
                                    "M12 4v16M4 12h16",
                                    move || {
                                        doc.insert_below(i, self.s.message);
                                        if doc.edit.with_untracked(|d| {
                                            d.as_ref().is_some_and(|v| v.insert)
                                        }) {
                                            self.selected.set(Some(i));
                                        }
                                    },
                                ))
                                .child(tool(
                                    "删除字幕",
                                    "M3 6h18M9 3h6M5 6l1 15h12l1-15",
                                    move || save(Change::Delete),
                                ))
                            })
                            .when(active, |v| {
                                v.child(tool("取消编辑", CLOSE, move || {
                                    doc.edit.set(None);
                                    self.selected.set(None)
                                }))
                                .child(tool(
                                    "保存",
                                    CHECK,
                                    move || save(Change::Save),
                                ))
                            }),
                    ),
            )
            .when(!active, |v| {
                let meta = doc.recording.with_untracked(|r| {
                    r.alignment
                        .as_ref()
                        .and_then(|(_, _, cur_meta, _, _)| cur_meta.get(i).copied())
                });
                let warn_badge = meta.filter(|m| m.interpolated || m.match_ratio < 0.6);
                let asr_badge = meta.is_some_and(|m| m.asr_replaced);
                v.child(
                    action("编辑字幕", move || self.select(i, c.start, false))
                        .px(px(6.))
                        .gap(px(6.))
                        .justify_start()
                        .child(
                            raw_line(c.text.replace('\u{2028}', " "), 14., t.fg)
                                .flex_1()
                                .truncate(),
                        )
                        .when_some(warn_badge, |v, m| {
                            let lbl = if m.interpolated {
                                "插值".to_owned()
                            } else {
                                format!("{}%", (m.match_ratio * 100.).round() as usize)
                            };
                            v.child(
                                view()
                                    .flex_none()
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(blend(t.bg, t.warn, 36)))
                                    .bg(rgb(blend(t.bg, t.warn, 14)))
                                    .px(px(5.))
                                    .py(px(1.))
                                    .tooltip(line(
                                        "该句音频匹配度较低或来自插值估算，请核对时间轴与文稿",
                                        12.,
                                        t.fg,
                                    ))
                                    .child(line(lbl, 10.5, t.warn)),
                            )
                        })
                        .when(asr_badge, |v| {
                            v.child(
                                view()
                                    .flex_none()
                                    .rounded(px(4.))
                                    .bg(rgb(t.soft))
                                    .px(px(5.))
                                    .py(px(1.))
                                    .tooltip(line(
                                        "该句未在文稿中匹配到，已按语音识别结果补入",
                                        12.,
                                        t.fg,
                                    ))
                                    .child(line("识别", 10.5, t.accent)),
                            )
                        }),
                )
            })
            .when(active, |v| {
                v.child(
                    editor(
                        "字幕内容",
                        "字幕内容",
                        56.,
                        move || draft.with(|d| d.text.clone()),
                        move |v| update(2, v),
                    )
                    .auto_focus(true)
                    .on_selection_change(
                        move |e: &nsh_core::element::Selection| {
                            caret.replace(e.start);
                        },
                    ),
                )
            })
    }

    fn rows(self, inline: bool) -> View {
        let t = theme();
        let first = signal(0usize);
        let height = signal(540.);
        let compact = signal(false);
        let page = computed(move || first.get() / 10);
        let doc = self.doc;
        let player = self.player;
        let inserting = computed(move || {
            doc.edit
                .with(|edit| edit.as_ref().filter(|e| e.insert).map(|e| e.index))
        });
        let playing = computed(move || {
            if !player.is_some_and(|p| p.playing.get()) {
                return None;
            }
            let at = self.position.get();
            doc.track.with(|v| {
                let i = v.partition_point(|c| c.end <= at);
                v.get(i).filter(|c| c.start <= at).map(|_| i)
            })
        });
        effect(move || {
            if let Some(i) = playing.get()
                && self.selected.get_untracked().is_none()
            {
                let start = first.get_untracked();
                if i < start || (i - start + 1) as f32 * self.row_height() > height.get_untracked()
                {
                    self.list.scroll_to(
                        point(
                            px(0.),
                            px((i as f32 * self.row_height() - self.row_height()).max(0.)),
                        ),
                        false,
                    )
                }
            }
        });
        view()
            .min_h(px(0.))
            .when(inline, |v| {
                v.h(move || {
                    let row = self.row_height();
                    let extra = if inserting.get().is_some() {
                        124.
                    } else if self.selected.get().is_some() {
                        (if compact.get() { 160. } else { 124. }) - row
                    } else {
                        0.
                    };
                    Length::from(px((self.doc.track.with(|list| list.len()) as f32 * row
                        + extra)
                        .min(480.)))
                })
            })
            .when(!inline, |v| v.flex_1())
            .child(
                scroll()
                    .flex_1()
                    .element_ref(&self.list)
                    .on_layout(move |b: &Bounds<Points>| {
                        height.set(b.size.height.0);
                        compact.set(b.size.width.0 < if self.full { 660. } else { 478. });
                        if self.full {
                            self.row.set(if b.size.width.0 < 616. { 124. } else { 86. });
                        }
                    })
                    .on_scroll(move |e: &ScrollEvent| {
                        first.set((e.offset.y.0 / self.row_height()) as usize)
                    })
                    .child(dynamic(move || {
                        let start = (page.get() * 10).saturating_sub(10);
                        let edit_height = if compact.get() { 160. } else { 124. };
                        let inserting = inserting.get();
                        let end = start + (height.get() / self.row_height()).ceil() as usize + 32;
                        let selected = self.selected.get();
                        doc.track.with(|track| {
                            let extra = |n| {
                                if selected.is_some_and(|i| i < n) {
                                    if inserting.is_some() {
                                        edit_height
                                    } else {
                                        edit_height - self.row_height()
                                    }
                                } else {
                                    0.
                                }
                            };
                            let h = track.len() as f32 * self.row_height() + extra(track.len());
                            view()
                                .h(px(h))
                                .relative()
                                .when_some(inserting, |v, i| {
                                    if let Some(c) = track.get(i) {
                                        v.child(
                                            self.edit(i, c.clone(), true)
                                                .absolute()
                                                .top(px((i + 1) as f32 * self.row_height()))
                                                .w_full()
                                                .min_h(px(edit_height)),
                                        )
                                    } else {
                                        v
                                    }
                                })
                                .children(
                                    track
                                        .iter()
                                        .enumerate()
                                        .take(end)
                                        .skip(start)
                                        .map(|(i, c)| {
                                            let y = i as f32 * self.row_height() + extra(i);
                                            let start = c.start;
                                            if selected == Some(i) && inserting.is_none() {
                                                return self
                                                    .edit(i, c.clone(), true)
                                                    .absolute()
                                                    .top(px(y))
                                                    .w_full()
                                                    .min_h(px(edit_height));
                                            }
                                            if self.full {
                                                return self
                                                    .edit(i, c.clone(), false)
                                                    .absolute()
                                                    .top(px(y))
                                                    .w_full()
                                                    .h(px(self.row_height()))
                                                    .disabled(inserting.is_some());
                                            }
                                            let hovered = signal(false);
                                            let actions_hovered = signal(false);
                                            let action_focused = signal(false);
                                            let has_bilingual = c.text.contains('\u{2028}');
                                            let row_text = c.text.replace('\u{2028}', " ");
                                            let bilingual_parts: Option<(String, String)> =
                                                has_bilingual.then(|| {
                                                    let mut parts = c.text.splitn(2, '\u{2028}');
                                                    (
                                                        parts.next().unwrap_or_default().to_owned(),
                                                        parts.next().unwrap_or_default().to_owned(),
                                                    )
                                                });
                                            let inline_draft = signal(None::<String>);
                                            let inline_caret = stored(0u32);
                                            let inline_ref = element_ref();
                                            let c_end = c.end;
                                            let quick_commit = move |change: Change| {
                                                if doc.edit.with_untracked(|e| {
                                                    e.as_ref().is_some_and(|v| v.insert)
                                                }) || !self.s.finish_caption()
                                                {
                                                    return;
                                                }
                                                let txt = inline_draft
                                                    .get_untracked()
                                                    .unwrap_or_else(|| {
                                                        doc.track
                                                            .with_untracked(|v| {
                                                                v.get(i)
                                                                    .map(|cue| {
                                                                        cue.text.replace(
                                                                            '\u{2028}', "\n",
                                                                        )
                                                                    })
                                                                    .unwrap_or_default()
                                                            })
                                                    });
                                                doc.edit.set(Some(CueEdit {
                                                    insert: false,
                                                    index: i,
                                                    start: start.to_string(),
                                                    end: c_end.to_string(),
                                                    text: txt,
                                                }));
                                                if doc.commit_cue(change, self.s.message) {
                                                    inline_draft.set(None);
                                                    self.selected.set(None);
                                                    reveal();
                                                }
                                            };
                                            view()
                                                .absolute()
                                                .top(px(y))
                                                .w_full()
                                                .h(px(self.row_height()))
                                                .flex_row()
                                                .items_center()
                                                .border_b_1()
                                                .border_color(rgb(t.line))
                                                .gap(px(10.))
                                                .px(px(16.))
                                                .bg(move || {
                                                    rgb(if playing.get() == Some(i) {
                                                        t.soft
                                                    } else if hovered.get() {
                                                        t.well
                                                    } else {
                                                        t.bg
                                                    })
                                                })
                                                .on_mouse_enter(move |_: &MouseEvent| {
                                                    hovered.set(true)
                                                })
                                                .on_mouse_leave(move |_: &MouseEvent| {
                                                    hovered.set(false)
                                                })
                                                .child(
                                                    action("跳转到字幕", move || {
                                                        self.select(i, start, true);
                                                        self.ruler.scroll_to(
                                                            point(
                                                                px((start as f32 * self.scale()
                                                                    / 1000.
                                                                    - 84.)
                                                                    .max(0.)),
                                                                px(0.),
                                                            ),
                                                            false,
                                                        )
                                                    })
                                                    .px(px(8.))
                                                    .h(px(22.))
                                                    .bg(rgb(t.well))
                                                    .rounded(px(4.))
                                                    .tooltip(line(
                                                        "点击调整起止时间或跳转到播放位置",
                                                        12.,
                                                        t.fg,
                                                    ))
                                                    .child(line(
                                                        format!(
                                                            "{} – {}",
                                                            short_clock(start),
                                                            short_clock(c_end)
                                                        ),
                                                        11.,
                                                        t.muted,
                                                    )),
                                                )
                                                .child({
                                                    let meta = doc.recording.with_untracked(|r| {
                                                        r.alignment.as_ref().and_then(
                                                            |(_, _, cur_meta, _, _)| {
                                                                cur_meta.get(i).copied()
                                                            },
                                                        )
                                                    });
                                                    let warn_badge = meta.filter(|m| {
                                                        m.interpolated || m.match_ratio < 0.6
                                                    });
                                                    let asr_badge =
                                                        meta.is_some_and(|m| m.asr_replaced);
                                                    let initial_text = row_text.clone();
                                                    view()
                                                        .flex_1()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .min_w(px(0.))
                                                        .child(if let Some((top_line, bottom_line)) = bilingual_parts {
                                                            // 双语字幕含 \u{2028} 分隔符，点击后进入无损多行编辑态，避免单行输入框压扁双语结构。
                                                            action("编辑双语字幕", move || {
                                                                self.select(i, start, false);
                                                            })
                                                            .flex_1()
                                                            .min_w(px(0.))
                                                            .h(px(40.))
                                                            .px(px(4.))
                                                            .justify_start()
                                                            .child(
                                                                view()
                                                                    .flex_1()
                                                                    .min_w(px(0.))
                                                                    .gap(px(1.))
                                                                    .child(
                                                                        raw_line(top_line, 13., t.fg)
                                                                            .truncate(),
                                                                    )
                                                                    .child(
                                                                        raw_line(
                                                                            bottom_line,
                                                                            11.5,
                                                                            t.subtle,
                                                                        )
                                                                        .truncate(),
                                                                    ),
                                                            )
                                                            .into_element()
                                                        } else {
                                                            editor(
                                                                "字幕内容",
                                                                "字幕内容",
                                                                30.,
                                                                move || {
                                                                    inline_draft
                                                                        .get()
                                                                        .unwrap_or_else(|| {
                                                                            initial_text.clone()
                                                                        })
                                                                },
                                                                move |v| {
                                                                    inline_draft
                                                                        .set(Some(v.into()))
                                                                },
                                                            )
                                                            .element_ref(&inline_ref)
                                                            .flex_1()
                                                            .min_w(px(0.))
                                                            .h(px(30.))
                                                            .border_color(rgba(0))
                                                            .bg(rgba(0))
                                                            .px(px(4.))
                                                            .text_size(px(14.))
                                                            .on_selection_change(
                                                                move |e: &nsh_core::element::Selection| {
                                                                    inline_caret.replace(e.start);
                                                                },
                                                            )
                                                            .on_submit(move |_: &str| {
                                                                inline_ref.blur();
                                                            })
                                                            .on_blur(move || {
                                                                if !actions_hovered.get_untracked()
                                                                    && inline_draft
                                                                        .get_untracked()
                                                                        .is_some()
                                                                {
                                                                    quick_commit(Change::Save);
                                                                }
                                                            })
                                                            .on_key_down(move |e: &KeyEvent| {
                                                                if e.key.as_ref() == "Escape" {
                                                                    inline_draft.set(None);
                                                                    inline_ref.blur();
                                                                }
                                                            })
                                                            .into_element()
                                                        })
                                                        .when_some(warn_badge, |v, m| {
                                                            let lbl = if m.interpolated {
                                                                "插值".to_owned()
                                                            } else {
                                                                format!(
                                                                    "{}%",
                                                                    (m.match_ratio * 100.).round()
                                                                        as usize
                                                                )
                                                            };
                                                            v.child(
                                                                view()
                                                                    .flex_none()
                                                                    .rounded(px(4.))
                                                                    .border_1()
                                                                    .border_color(rgb(blend(
                                                                        t.bg, t.warn, 36,
                                                                    )))
                                                                    .bg(rgb(blend(
                                                                        t.bg, t.warn, 14,
                                                                    )))
                                                                    .px(px(5.))
                                                                    .py(px(1.))
                                                                    .tooltip(line(
                                                                        "该句音频匹配度较低或来自插值估算，请核对时间轴与文稿",
                                                                        12.,
                                                                        t.fg,
                                                                    ))
                                                                    .child(line(lbl, 10.5, t.warn)),
                                                            )
                                                        })
                                                        .when(asr_badge, |v| {
                                                            v.child(
                                                                view()
                                                                    .flex_none()
                                                                    .rounded(px(4.))
                                                                    .bg(rgb(t.soft))
                                                                    .px(px(5.))
                                                                    .py(px(1.))
                                                                    .tooltip(line(
                                                                        "该句未在文稿中匹配到，已按语音识别结果补入",
                                                                        12.,
                                                                        t.fg,
                                                                    ))
                                                                    .child(line(
                                                                        "识别",
                                                                        10.5,
                                                                        t.accent,
                                                                    )),
                                                            )
                                                        })
                                                        .child(
                                                            view()
                                                                .flex_none()
                                                                .flex_row()
                                                                .items_center()
                                                                .gap(px(2.))
                                                                .on_mouse_enter(move |_: &MouseEvent| {
                                                                    actions_hovered.set(true)
                                                                })
                                                                .on_mouse_leave(move |_: &MouseEvent| {
                                                                    actions_hovered.set(false)
                                                                })
                                                                .opacity(move || {
                                                                    if hovered.get()
                                                                        || action_focused.get()
                                                                    {
                                                                        1.0_f32
                                                                    } else {
                                                                        0.0_f32
                                                                    }
                                                                })
                                                                .when_some(
                                                                    self.player,
                                                                    |v, p| {
                                                                        v.child(
                                                                            tool(
                                                                                "回听",
                                                                                "M6 4l13 8-13 8z",
                                                                                move || {
                                                                                    p.play_from(start)
                                                                                },
                                                                            )
                                                                            .on_focus(move || {
                                                                                action_focused
                                                                                    .set(true)
                                                                            })
                                                                            .on_blur(move || {
                                                                                action_focused
                                                                                    .set(false)
                                                                            })
                                                                            .focus_visible(|v| {
                                                                                v.opacity(1.0)
                                                                            }),
                                                                        )
                                                                    },
                                                                )
                                                                .child(
                                                                    tool(
                                                                        "拆分字幕",
                                                                        SPLIT,
                                                                        move || {
                                                                            quick_commit(
                                                                                Change::Split {
                                                                                    caret: inline_caret
                                                                                        .get(),
                                                                                    playhead: self
                                                                                        .position
                                                                                        .get_untracked(
                                                                                        ),
                                                                                },
                                                                            )
                                                                        },
                                                                    )
                                                                    .on_focus(move || {
                                                                        action_focused.set(true)
                                                                    })
                                                                    .on_blur(move || {
                                                                        action_focused.set(false)
                                                                    })
                                                                    .focus_visible(|v| {
                                                                        v.opacity(1.0)
                                                                    }),
                                                                )
                                                                .child(
                                                                    tool(
                                                                        "合并下一条",
                                                                        "M3 4h3l6 7v10m6-17h3m-3 0-6 7",
                                                                        move || {
                                                                            quick_commit(
                                                                                Change::Join,
                                                                            )
                                                                        },
                                                                    )
                                                                    .on_focus(move || {
                                                                        action_focused.set(true)
                                                                    })
                                                                    .on_blur(move || {
                                                                        action_focused.set(false)
                                                                    })
                                                                    .focus_visible(|v| {
                                                                        v.opacity(1.0)
                                                                    })
                                                                    .disabled(move || {
                                                                        doc.track.with(|v| {
                                                                            i + 1 >= v.len()
                                                                        })
                                                                    }),
                                                                )
                                                                .child(
                                                                    crate::widgets::danger_icon_button(
                                                                        "删除字幕",
                                                                        "M3 6h18M9 3h6M5 6l1 15h12l1-15",
                                                                        16.,
                                                                        move || {
                                                                            quick_commit(
                                                                                Change::Delete,
                                                                            )
                                                                        },
                                                                    )
                                                                    .on_focus(move || {
                                                                        action_focused.set(true)
                                                                    })
                                                                    .on_blur(move || {
                                                                        action_focused.set(false)
                                                                    })
                                                                    .focus_visible(|v| {
                                                                        v.opacity(1.0)
                                                                    }),
                                                                ),
                                                        )
                                                })
                                        })
                                        .collect::<Vec<_>>(),
                                )
                        })
                    })),
            )
    }
}

fn drag(
    (a, b): (u64, u64),
    (prev, next): (u64, u64),
    handle: i32,
    delta: i64,
    snap: u64,
) -> (u64, u64) {
    if a < prev || b > next || b <= a {
        return (a, b);
    }
    let min = 100.min(b - a);
    let adjust = |x: u64, boundary: u64| {
        if x.abs_diff(boundary) <= snap {
            boundary
        } else {
            x
        }
    };
    match handle {
        -1 => (
            adjust(a.saturating_add_signed(delta), prev).clamp(prev, b - min),
            b,
        ),
        1 => (
            a,
            adjust(b.saturating_add_signed(delta), next).clamp(a + min, next),
        ),
        _ => {
            let len = b - a;
            let x = a.saturating_add_signed(delta).clamp(prev, next - len);
            let start = if x - prev <= snap {
                prev
            } else if next - x - len <= snap {
                next - len
            } else {
                x
            };
            (start, start + len)
        }
    }
}

pub fn workbench(s: Studio, doc: Document, tab: usize, inline: bool) -> View {
    let t = theme();
    let player = Transport::new(s, doc);
    let ctl = Timeline {
        s,
        doc,
        player,
        position: player.map(|p| p.position).unwrap_or_else(|| signal(0)),
        full: s.layout.get_untracked() == Layout::Pro,
        row: signal(48.),
        zoom: signal(2),
        amplitude: signal(2),
        selected: signal(doc.edit.with_untracked(|v| v.as_ref().map(|e| e.index))),
        seen_revision: stored(doc.revision.get_untracked()),
        list: element_ref(),
        ruler: element_ref(),
        zoom_handled_at: stored(None),
    };
    effect(move || {
        let rev = doc.revision.get();
        if rev != ctl.seen_revision.replace(rev) {
            ctl.selected.set(None);
        }
    });
    let raw = signal(false);
    let valid = computed(move || {
        doc.track.with(|cues| {
            doc.text.with(|text| {
                text.lines().count() == cues.len() && text.lines().all(|v| !v.trim().is_empty())
            })
        })
    });
    let imported = tab == 2;
    let full = ctl.full;
    let undo = move |redo: bool| {
        if s.finish_caption() {
            ctl.selected.set(None);
            if doc.can_revert(redo) {
                doc.revert(redo)
            } else if !redo && !doc.can_revert(true) && doc.has_previous() {
                doc.swap()
            }
        }
    };
    effect(move || {
        if outgoing()
            || s.page.get() != Captions
            || s.tab.get() != tab
            || s.modal.get().is_some()
            || s.recording_key.get().is_some()
        {
            return;
        }
        if raw.get() {
            return;
        }
        if let Some(p) = player {
            on_key("space", move |_| p.toggle())
        }
        on_key("mod+z", move |_| undo(false));
        on_key("mod+shift+z", move |_| undo(true));
        on_key("mod+y", move |_| undo(true));
    });
    let header = view()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(6.))
        .px(px(20.))
        .py(px(9.))
        .min_h(px(46.))
        .border_b_1()
        .border_color(rgb(t.line))
        .when(full, |v| v.child(ctl.progress()))
        .child(dynamic(move || {
            let align_info = doc.recording.with(|r| {
                r.alignment.as_ref().map(|(idx, _, cur_meta, alt_meta, _)| {
                    let total = doc.track.with(Vec::len);
                    let (avg_ratio, low_count) = if cur_meta.is_empty() {
                        (100usize, 0usize)
                    } else {
                        let sum: f32 = cur_meta.iter().map(|m| m.match_ratio.clamp(0., 1.)).sum();
                        let avg = ((sum / cur_meta.len() as f32) * 100.).round() as usize;
                        let lows = cur_meta
                            .iter()
                            .filter(|m| m.interpolated || m.match_ratio < 0.6)
                            .count();
                        (avg, lows)
                    };
                    let replaced = if *idx == 1 {
                        cur_meta.iter().filter(|m| m.asr_replaced).count()
                    } else {
                        alt_meta.iter().filter(|m| m.asr_replaced).count()
                    };
                    (*idx, total, replaced, avg_ratio, low_count)
                })
            });
            if let Some((idx, total, replaced, ratio, low_count)) = align_info {
                let low_match = total > 0 && (ratio < 60 || low_count > 0);
                return view()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        segments(
                            &["完全按文稿", "识别修正"],
                            move || idx,
                            move |i| {
                                doc.select_alignment(i, s.message);
                                if doc.edit.get_untracked().is_none() {
                                    ctl.selected.set(None)
                                }
                            },
                        )
                        .w(px(190.)),
                    )
                    .when(replaced > 0, |v| {
                        v.child(
                            view()
                                .rounded(px(4.))
                                .bg(rgb(t.soft))
                                .px(px(6.))
                                .py(px(1.))
                                .child(line(format!("修正 {replaced} 处"), 11., t.accent)),
                        )
                    })
                    .child(line(
                        if low_count > 0 {
                            format!("共 {total} 句 · 匹配度 {ratio}% · {low_count} 句偏低")
                        } else {
                            format!("共 {total} 句 · 匹配度 {ratio}%")
                        },
                        11.5,
                        if low_match { t.warn } else { t.subtle },
                    ))
                    .when(total > 0 && ratio < 60, |v| {
                        v.child(
                            view()
                                .rounded(px(4.))
                                .border_1()
                                .border_color(rgb(blend(t.bg, t.warn, 36)))
                                .bg(rgb(blend(t.bg, t.warn, 12)))
                                .px(px(6.))
                                .py(px(1.))
                                .child(line("匹配度偏低，请核对音频与文稿是否一致", 11., t.warn)),
                        )
                    });
            }
            if full {
                return view();
            }
            let name = doc.recording.with(|r| {
                r.subtitle_file
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|v| v.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "字幕工作台".into())
            });
            view()
                .max_w(relative(0.45))
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    raw_line(name, 12., t.muted)
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .min_w(px(0.)),
                )
                .child(
                    view()
                        .flex_none()
                        .rounded(px(4.))
                        .bg(rgb(t.well))
                        .px(px(6.))
                        .py(px(2.))
                        .child(
                            text(move || {
                                doc.track
                                    .with(|v| crate::i18n::t(&format!("{} 条", v.len())).into_owned())
                            })
                                .text_size(px(11.))
                                .text_color(rgb(t.muted)),
                        ),
                )
        }))
        .when(!full, |v| v.child(view().flex_1()))
        .child(when(
            move || doc.can_revert(false) || doc.has_previous() && !doc.can_revert(true),
            move || tool("撤销", UNDO, move || undo(false)),
        ))
        .child(when(
            move || doc.can_revert(true),
            move || {
                tool(
                    "重做",
                    "M21 10H9a6 6 0 1 0 0 12h4M15 4l6 6-6 6",
                    move || undo(true),
                )
            },
        ))
        .child(when(
            move || !imported && doc.recording.with(|r| r.alignment.is_none()),
            move || {
                view()
                    .flex_row()
                    .items_center()
                    .child(crate::rule_panel::optimize(s, doc))
                    .child(crate::picker::optimize(s))
            },
        ))
        .child(when(
            move || ctl.selected.get().is_some() && !raw.get(),
            move || {
                tool("全文", icon_path(Page::Transcript), move || {
                    if s.finish_caption() {
                        ctl.selected.set(None);
                        raw.set(true)
                    }
                })
            },
        ))
        .when(!full, |v| v.child(exports(s, false, false)));
    view()
        .min_h(px(0.))
        .when(!inline, |v| v.flex_1())
        .on_wheel(move |e: &WheelEvent| {
            if !e.modifiers.ctrl && !e.modifiers.alt {
                return;
            }
            if ctl
                .zoom_handled_at
                .with(|at| at.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(10)))
            {
                return;
            }
            let delta = e.delta.points(px(32.));
            let shift = if delta.x.0.abs() > delta.y.0.abs() {
                delta.x.0
            } else {
                delta.y.0
            };
            if shift == 0. {
                return;
            }
            let next = |n: usize| {
                if shift < 0. {
                    (n + 1).min(ZOOM.len() - 1)
                } else {
                    n.saturating_sub(1)
                }
            };
            if e.modifiers.ctrl {
                ctl.zoom.update(|z| *z = next(*z));
            } else if e.modifiers.alt {
                ctl.amplitude.update(|a| *a = next(*a));
            }
        })
        .child(when(
            move || {
                !imported
                    && s.timed_subtitles()
                    && s.prefs.with(|p| p.uses_service(engine::Task::Optimize))
            },
            move || {
                line(
                    "AI 优化会分段发送字幕和热词到云端，可能产生费用。",
                    12.,
                    t.muted,
                )
                .mx(px(20.))
                .mt(px(6.))
            },
        ))
        .when(full, |v| {
            v.bg(t.surface_bg())
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.line))
                .overflow_hidden()
                .child(ctl.controls())
        })
        .child(header)
        .child(dynamic(move || {
            if raw.get() || !valid.get() {
                return view()
                    .flex_1()
                    .p(px(12.))
                    .child(editor(
                        "全文",
                        "每条字幕一行",
                        180.,
                        move || doc.text.get(),
                        move |v| doc.text.set(v.into()),
                    ))
                    .child(line(
                        "每条字幕保留一行，行数一致后可切回时间轴。",
                        12.,
                        t.muted,
                    ))
                    .child(
                        button("时间轴", false, move || {
                            if s.finish_caption() {
                                raw.set(false)
                            }
                        })
                        .disabled(move || !valid.get()),
                    );
            }
            view()
                .when(!inline, |v| v.flex_1().min_h(px(0.)))
                .child(ctl.ruler())
                .child(ctl.rows(inline))
        }))
        .when(imported && player.is_none(), |v| {
            v.child(
                view()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .flex_row()
                    .items_center()
                    .min_h(px(48.))
                    .px(px(20.))
                    .gap(px(8.))
                    .child(
                        line(
                            "纯字幕编辑模式 · 关联对应音视频后将自动启用底部波形播放器",
                            12.,
                            t.subtle,
                        )
                        .flex_1(),
                    )
                    .child(button("关联音视频", false, move || s.link_media())),
            )
        })
        .when(full, |v| {
            v.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .child(
                        text(move || {
                            doc.track.with(|track| {
                                crate::i18n::t(&format!("共 {} 条字幕", track.len())).into_owned()
                            })
                        })
                            .text_size(px(12.))
                            .text_color(rgb(t.subtle)),
                    )
                    .child(view().flex_1())
                    .child(copy_text_button(
                        move || {
                            if s.finish_caption() {
                                doc.text.get_untracked().replace('\u{2028}', "\n")
                            } else {
                                String::new()
                            }
                        },
                        s.message,
                    ))
                    .child(exports(s, false, true)),
            )
        })
        .when_some(player.filter(|_| !full), |v, p| v.child(p.bar(doc)))
}

#[cfg(test)]
mod tests {
    use super::{drag, parse_clock, precise_clock};
    #[test]
    fn time_input_accepts_fractional_seconds_and_hours() {
        assert_eq!(parse_clock(&precise_clock(3723456)), Some(3723456));
        assert_eq!(parse_clock("1:02,5"), Some(62500));
        assert_eq!(parse_clock("7.25"), Some(7250));
        assert_eq!(parse_clock("-1"), None);
    }
    #[test]
    fn dragging_snaps_at_neighbors_and_keeps_positive_duration() {
        let change = |handle, delta| drag((500, 1000), (100, 1500), handle, delta, 80);
        assert_eq!(change(0, 470), (1000, 1500));
        assert_eq!(change(-1, 900), (900, 1000));
        assert_eq!(change(1, -1000), (500, 600));
        assert_eq!(change(0, -5000), (100, 600));
    }
}
