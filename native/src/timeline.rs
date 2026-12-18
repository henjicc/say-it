use super::*;
use crate::application::{Change, Cue, Export, Page::Captions, short_clock};
use crate::state::{CueEdit, Document};
use crate::transcript::Transport;
use nsh_core::overlay::{Align, Placement};

const SPLIT: &str =
    "M9 5a3 3 0 1 1-6 0 3 3 0 1 1 6 0M9 19a3 3 0 1 1-6 0 3 3 0 1 1 6 0M8 7l13 14M8 17L21 3";
const ROW: f32 = 48.;
const SCALE: f32 = 60.;
const ZOOM: [f32; 6] = [0.5, 0.75, 1., 1.5, 2., 3.];

pub fn exports(s: Studio, live: bool, above: bool) -> View {
    let t = theme();
    let anchor = element_ref();
    let shown = signal(s.preview && std::env::args().nth(11).as_deref() == Some("captionexport"));
    let mounted = signal(shown.get_untracked());
    let close = move || shown.set(false);
    effect(move || {
        if shown.get() {
            mounted.set(true)
        } else if mounted.get_untracked() {
            spawn(async move {
                timer(std::time::Duration::from_millis(duration(125.) as u64)).await;
                if shown.try_get() == Some(false) {
                    mounted.set(false)
                }
            });
        }
    });
    let color = if live { t.muted } else { on_accent() };
    view().flex_none().child(action("导出",move||shown.update(|v|*v=!*v))
        .element_ref(&anchor).h(px(28.)).gap(px(6.)).when(!live,primary_face)
        .disabled(move||s.busy.get().is_some_and(|(p,_)|p==Captions))
        .child(glyph(panels::UPLOAD,color,14.)).child(line("导出",12.,color))
        .child(view().transition_transform().duration(duration(FAST)).rotate(move||deg(if shown.get(){180.}else{0.})).child(glyph(DOWN,color,12.))))
    .child(dynamic(move||{
        if !mounted.get()||outgoing(){return view().into_element()}
        let phase=animated_value(if s.preview||reduce_motion(){1.}else{0.});
        effect(move||{
            if shown.get(){let _=phase.timing(1.,duration(150.),Easing::Bezier(0.22,1.,0.36,1.));}
            else {let _=phase.timing(0.,duration(125.),Easing::Bezier(0.4,0.,1.,1.));}
        });
        let panel=view().p(px(4.)).bg(rgb(t.overlay)).border_1().border_color(rgb(t.edge)).rounded(px(8.)).shadow(menu_shadow())
            .bind_opacity(&phase).children([
                (Export::Srt,"SRT 字幕",".srt",icon_path(Captions)),
                (Export::Vtt,"WebVTT 字幕",".vtt","M5 2h10l5 5v15H5zM10 11l-3 3 3 3m4-6 3 3-3 3"),
                (Export::Text,"TXT 纯文本",".txt",icon_path(Page::Transcript)),
                (Export::Lrc,"LRC 歌词",".lrc","M9 18V5l12-3v13M9 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0M21 15a3 3 0 1 1-6 0 3 3 0 1 1 6 0")
            ].into_iter().filter(move|(k,..)|!live||*k!=Export::Lrc).map(move|(k,name,suffix,path)|{
                let c=if k==Export::Srt{t.accent}else{t.fg};
                action(name,move||{close();s.export(Captions,k)}).h(px(30.)).gap(px(8.))
                    .when(k==Export::Srt,|v|v.bg(rgb(t.soft)))
                    .child(glyph(path,c,14.)).child(line(name,12.,c).flex_1()).child(line(suffix,11.,t.subtle))
            }));
        overlay().anchor(&anchor).align(Align::End).placement(if above{Placement::Top}else{Placement::Bottom})
            .offset(px(6.)).margin(px(8.)).w(px(176.)).closing(move||!shown.get())
            .on_press_outside(move|_:&Point<Points>|close()).on_cancel(move||{close();anchor.focus()}).child(panel).into_element()
    }))
}

#[derive(Clone, Copy)]
struct Timeline {
    s: Studio,
    doc: Document,
    player: Option<Transport>,
    position: Signal<u64>,
    zoom: Signal<usize>,
    selected: Signal<Option<usize>>,
    list: ElementRef,
    ruler: ElementRef,
}

impl Timeline {
    fn select(self, i: usize, ms: u64, seek: bool) {
        if !self.s.finish_caption() {
            return;
        }
        self.selected.set(Some(i));
        self.list.scroll_to(
            point(px(0.), px((i as f32 * ROW - ROW).max(0.))),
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
    fn ruler(self) -> View {
        let t = theme();
        let width = signal(620f32);
        let amplitude = signal(2usize);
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
        view()
            .h(px(119.))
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
                                    let idx = next(self.zoom.get_untracked());
                                    let ratio = ZOOM[idx] / ZOOM[self.zoom.get_untracked()];
                                    self.zoom.set(idx);
                                    current + e.position.x.0 * (ratio - 1.)
                                } else if e.modifiers.alt {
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

    fn block(self, i: usize, c: &Cue, scale: f32) -> View {
        let t = theme();
        let start = c.start;
        let end = c.end;
        let bounds = signal((start, end));
        let handle = stored(0i32);
        let selected = move || self.selected.get() == Some(i);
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
            .bg(move || rgb(if selected() { t.soft } else { t.strong }))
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
            .child(line(c.text.replace('\u{2028}', " "), 11., t.muted).truncate())
    }

    fn edit(self, i: usize, c: Cue) -> View {
        let t = theme();
        let doc = self.doc;
        let initial = doc
            .edit
            .get_untracked()
            .filter(|v| v.index == i)
            .unwrap_or_else(|| CueEdit {
                index: i,
                start: c.start.to_string(),
                end: c.end.to_string(),
                text: c.text.replace('\u{2028}', "\n"),
            });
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
            if change != Change::Save {
                doc.edit.set(Some(draft.get_untracked()))
            }
            if doc.commit_cue(change, self.s.message) {
                self.selected.set(None);
                reveal();
            }
        };
        let field = move |name: &'static str, k| {
            editor(
                name,
                "毫秒",
                28.,
                move || {
                    draft.with(|d| {
                        if k == 0 {
                            d.start.clone()
                        } else {
                            d.end.clone()
                        }
                    })
                },
                move |s| update(k, s),
            )
            .w(px(82.))
            .text_size(px(12.))
        };
        view()
            .p(px(10.))
            .gap(px(6.))
            .bg(rgb(t.well))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(5.))
                    .flex_wrap()
                    .child(field("开始时间（毫秒）", 0))
                    .child(line("–", 12., t.muted))
                    .child(field("结束时间（毫秒）", 1))
                    .child(view().flex_1())
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .when_some(self.player, |v, p| {
                                v.child(tool("回听", "M6 4l13 8-13 8z", move || {
                                    p.play_from(c.start)
                                }))
                            })
                            .child(tool(
                                "拆分字幕，换行可指定拆分位置",
                                SPLIT,
                                move || save(Change::Split),
                            ))
                            .child(
                                tool(
                                    "合并下一条",
                                    "M3 4h3l6 7v10m6-17h3m-3 0-6 7",
                                    move || save(Change::Join),
                                )
                                .disabled(move || doc.track.with(|v| i + 1 >= v.len())),
                            )
                            .child(
                                tool(
                                    "删除字幕",
                                    "M3 6h18M9 3h6M5 6l1 15h12l1-15",
                                    move || save(Change::Delete),
                                )
                                .disabled(move || doc.track.with(|v| v.len() < 2)),
                            )
                            .child(tool("取消编辑", CLOSE, move || {
                                doc.edit.set(None);
                                self.selected.set(None)
                            }))
                            .child(tool("保存", CHECK, move || save(Change::Save))),
                    ),
            )
            .child(editor(
                "字幕内容",
                "字幕内容",
                56.,
                move || draft.with(|d| d.text.clone()),
                move |v| update(2, v),
            ))
    }

    fn rows(self, inline: bool) -> View {
        let t = theme();
        let first = signal(0usize);
        let height = signal(540.);
        let compact = signal(false);
        let page = computed(move || first.get() / 10);
        let doc = self.doc;
        let player = self.player;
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
                if i < start || (i - start + 1) as f32 * ROW > height.get_untracked() {
                    self.list
                        .scroll_to(point(px(0.), px((i as f32 * ROW - ROW).max(0.))), false)
                }
            }
        });
        view()
            .min_h(px(0.))
            .when(inline, |v| v.h(px(286.)))
            .when(!inline, |v| v.flex_1())
            .child(
                scroll()
                    .flex_1()
                    .element_ref(&self.list)
                    .on_layout(move |b: &Bounds<Points>| {
                        height.set(b.size.height.0);
                        compact.set(b.size.width.0 < 450.)
                    })
                    .on_scroll(move |e: &ScrollEvent| first.set((e.offset.y.0 / ROW) as usize))
                    .child(dynamic(move || {
                        let start = (page.get() * 10).saturating_sub(10);
                        let edit_height = if compact.get() { 160. } else { 124. };
                        let end = start + (height.get() / ROW).ceil() as usize + 32;
                        let selected = self.selected.get();
                        doc.track.with(|track| {
                            let extra = |n| {
                                if selected.is_some_and(|i| i < n) {
                                    edit_height - ROW
                                } else {
                                    0.
                                }
                            };
                            let h = track.len() as f32 * ROW + extra(track.len());
                            view().h(px(h)).relative().children(
                                track
                                    .iter()
                                    .enumerate()
                                    .take(end)
                                    .skip(start)
                                    .map(|(i, c)| {
                                        let y = i as f32 * ROW + extra(i);
                                        let start = c.start;
                                        if selected == Some(i) {
                                            return self
                                                .edit(i, c.clone())
                                                .absolute()
                                                .top(px(y))
                                                .w_full()
                                                .min_h(px(edit_height));
                                        }
                                        view()
                                            .absolute()
                                            .top(px(y))
                                            .w_full()
                                            .h(px(ROW))
                                            .flex_row()
                                            .items_center()
                                            .border_b_1()
                                            .border_color(rgb(t.line))
                                            .gap(px(12.))
                                            .px(px(20.))
                                            .bg(move || {
                                                rgb(if playing.get() == Some(i) {
                                                    t.soft
                                                } else {
                                                    t.bg
                                                })
                                            })
                                            .hover(move |v| v.bg(rgb(t.well)))
                                            .child(
                                                action("跳转到字幕", move || {
                                                    self.seek(start);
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
                                                .child(line(
                                                    format!(
                                                        "{} – {}",
                                                        short_clock(start),
                                                        short_clock(c.end)
                                                    ),
                                                    11.,
                                                    t.muted,
                                                )),
                                            )
                                            .child(
                                                action("编辑字幕", move || {
                                                    self.select(i, start, false)
                                                })
                                                .flex_1()
                                                .min_w(px(0.))
                                                .justify_start()
                                                .px(px(6.))
                                                .h(px(36.))
                                                .child(
                                                    line(
                                                        c.text.replace('\u{2028}', " "),
                                                        14.,
                                                        t.fg,
                                                    )
                                                    .truncate()
                                                    .flex_1(),
                                                ),
                                            )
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
        zoom: signal(2),
        selected: signal(doc.edit.with_untracked(|v| v.as_ref().map(|e| e.index))),
        list: element_ref(),
        ruler: element_ref(),
    };
    let raw = signal(false);
    let valid = computed(move || {
        doc.track.with(|cues| {
            doc.text.with(|text| {
                text.lines().count() == cues.len() && text.lines().all(|v| !v.trim().is_empty())
            })
        })
    });
    let imported = tab == 2;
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
        .child(dynamic(move || {
            let align = doc.recording.with(|r| r.alignment.as_ref().map(|v| v.0));
            if let Some(idx) = align {
                return segments(
                    &["完全按文稿", "识别修正"],
                    move || idx,
                    move |i| {
                        doc.select_alignment(i, s.message);
                        if doc.edit.get_untracked().is_none() {
                            ctl.selected.set(None)
                        }
                    },
                )
                .w(px(190.));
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
                    line(name, 12., t.muted)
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
                            text(move || doc.track.with(|v| format!("{} 条", v.len())))
                                .text_size(px(11.))
                                .text_color(rgb(t.muted)),
                        ),
                )
        }))
        .child(view().flex_1())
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
                    .child(
                        action("本地优化", move || s.adjust_captions(false))
                            .px(px(6.))
                            .h(px(28.))
                            .child(glyph(icon_path(Page::Lexicon), t.muted, 14.))
                            .child(line("本地优化", 12., t.fg)),
                    )
                    .child(
                        tool("管理本地规则", DOWN, move || {
                            s.modal.set(Some((Page::Lexicon, 1)))
                        })
                        .w(px(22.)),
                    )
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
        .child(exports(s, false, false));
    view()
        .min_h(px(0.))
        .when(!inline, |v| v.flex_1())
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
        .when_some(player, |v, p| v.child(p.bar(doc)))
}

#[cfg(test)]
mod tests {
    use super::drag;
    #[test]
    fn dragging_snaps_at_neighbors_and_keeps_positive_duration() {
        let change = |handle, delta| drag((500, 1000), (100, 1500), handle, delta, 80);
        assert_eq!(change(0, 470), (1000, 1500));
        assert_eq!(change(-1, 900), (900, 1000));
        assert_eq!(change(1, -1000), (500, 600));
        assert_eq!(change(0, -5000), (100, 600));
    }
}
