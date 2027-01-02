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
const ZOOM: [f32; 9] = [0.25, 0.4, 0.6, 0.85, 1., 1.4, 2., 3., 4.5];
const DEFAULT_ZOOM_IDX: usize = 4;
const AMP_ZOOM: [f32; 8] = [0.5, 0.75, 1., 1.35, 1.8, 2.5, 3.5, 5.];
const DEFAULT_AMP_IDX: usize = 2;
const DEFAULT_WAVE_HEIGHT: f32 = 72.;
const MIN_WAVE_HEIGHT: f32 = 48.;
const MAX_WAVE_HEIGHT: f32 = 260.;

fn timeline_zoom_modifier(mods: nsh_core::keymap::Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        mods.cmd || mods.ctrl
    } else {
        mods.ctrl
    }
}

/// 根据非静音帧的 99 分位峰值自动计算非削顶波形增益（1.0~8.0×），让轻声音频清晰可见同时保留强音细节与谷底起伏。
fn auto_waveform_gain(peaks: &[f32]) -> f32 {
    if peaks.is_empty() {
        return 1.0;
    }
    let mut vals: Vec<f32> = peaks
        .iter()
        .map(|v| v.abs())
        .filter(|&v| v > 0.004)
        .collect();
    if vals.is_empty() {
        let max_v = peaks
            .iter()
            .map(|v| v.abs())
            .fold(0f32, f32::max);
        return if max_v > 0.0005 {
            (0.90 / max_v).clamp(1.0, 8.0)
        } else {
            1.0
        };
    }
    let idx = ((vals.len() - 1) * 99) / 100;
    let (_, p99, _) = vals.select_nth_unstable_by(idx, |a, b| a.total_cmp(b));
    if *p99 <= 0.001 {
        1.0
    } else {
        (0.90 / *p99).clamp(1.0, 8.0)
    }
}

fn split_bilingual(text: &str) -> Option<(&str, &str)> {
    text.split_once('\u{2028}')
}

fn replace_cue_layer(current: &str, layer: usize, edited: &str) -> String {
    let clean = edited.trim();
    if let Some((top, bot)) = split_bilingual(current) {
        let (next_top, next_bot) = if layer == 0 {
            (clean, bot.trim())
        } else {
            (top.trim(), clean)
        };
        match (next_top.is_empty(), next_bot.is_empty()) {
            (false, false) => format!("{next_top}\n{next_bot}"),
            (false, true) => next_top.to_owned(),
            (true, false) => next_bot.to_owned(),
            (true, true) => String::new(),
        }
    } else {
        clean.to_owned()
    }
}

pub fn menu(s:Studio, shown:Signal<bool>, trigger:View, above:bool, width:f32, body:impl Fn()->View+'static)->View{
    let t=theme();
    let anchor=element_ref();
    let mounted = signal(shown.get_untracked());
    let close = move || shown.set(false);
    let body = std::rc::Rc::new(body);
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
        // body 放在内层 dynamic 中，避免内部状态变更（如勾选优化项）触发外层 overlay 销毁重建与淡入闪烁。
        let body_inner = body.clone();
        let panel=view().p(px(4.)).bg(t.overlay_bg()).when(t.glass, |v| v.backdrop_blur(px(12.))).border_1().border_color(rgb(t.edge)).rounded(px(8.)).shadow(menu_shadow())
            .bind_opacity(&phase).child(dynamic(move || body_inner()));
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
    wave_height: Signal<f32>,
    zoom: Signal<usize>,
    amplitude: Signal<usize>,
    selected: Signal<Option<usize>>,
    hovered: Signal<Option<usize>>,
    block_edit: Signal<Option<(usize, usize)>>,
    seen_revision: Stored<u64>,
    list: ElementRef,
    ruler: ElementRef,
}

impl Timeline {
    fn row_height(self) -> f32 {
        self.row.get()
    }

    fn focus_track_cue(self, i: usize, ms: u64) {
        self.block_edit.set(None);
        self.hovered.set(Some(i));
        self.list.scroll_to(
            point(
                px(0.),
                px((i as f32 * self.row_height() - self.row_height()).max(0.)),
            ),
            !reduce_motion(),
        );
        self.seek(ms);
    }

    fn commit_layer(self, i: usize, layer: usize, edited: &str) {
        if self
            .doc
            .edit
            .with_untracked(|v| v.as_ref().is_some_and(|e| e.insert))
            || !self.s.finish_caption()
        {
            return;
        }
        let Some((start, end, current_text)) = self
            .doc
            .track
            .with_untracked(|v| v.get(i).map(|c| (c.start, c.end, c.text.clone())))
        else {
            return;
        };
        let next_text = replace_cue_layer(&current_text, layer, edited);
        if next_text.replace('\n', "\u{2028}") == current_text {
            return;
        }
        self.doc.edit.set(Some(CueEdit {
            insert: false,
            index: i,
            start: start.to_string(),
            end: end.to_string(),
            text: next_text,
        }));
        if self.doc.commit_cue(Change::Save, self.s.message) {
            reveal();
        }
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
        let attach = |text: &'static str, index: Signal<usize>, table: &'static [f32], hint: &'static str| {
            view()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t.line))
                .px(px(8.))
                .py(px(4.))
                .tooltip(tip(hint))
                .child(
                    nsh_core::prelude::text(move || {
                        format!(
                            "{} {:.0}%",
                            crate::i18n::t(text),
                            100. * table[index.get().min(table.len() - 1)]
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
                &ZOOM,
                if cfg!(target_os = "macos") {
                    "光标悬停波形区按住 ⌘ 并滚动鼠标滚轮可缩放时间轴。"
                } else {
                    "光标悬停波形区按住 Ctrl 并滚动鼠标滚轮可缩放时间轴。"
                },
            ))
            .child(attach(
                "波形",
                self.amplitude,
                &AMP_ZOOM,
                if cfg!(target_os = "macos") {
                    "光标悬停波形区按住 ⌥ 并滚动鼠标滚轮可缩放波形。"
                } else {
                    "光标悬停波形区按住 Alt 并滚动鼠标滚轮可缩放波形。"
                },
            ))
            .child(
                view()
                    .flex_row()
                    .gap(px(6.))
                    .items_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.line))
                    .px(px(8.))
                    .py(px(4.))
                    .tooltip(tip("把短暂的字幕空白接起来：前一句延长到后一句开始，避免字幕忽隐忽现。"))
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
                    .focusable(false)
                    .pointer_events(PointerEvents::BoxOnly)
                    .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
                    .claim_touches(TouchClaim::on_move())
                    .on_responder_move(move |e: &ResponderEvent| seek(e.location.x.0))
                    .on_press(move |e: &PressEvent| {
                        if e.clicks > 0 {
                            seek(e.position.x.0)
                        }
                    })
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
        let offset = signal(0f32);
        let tracks = computed(move || self.doc.track());
        let has_bilingual = computed(move || {
            tracks.with(|v| v.iter().any(|c| c.text.contains('\u{2028}')))
        });
        let blocks_top = move || 24f32 + self.wave_height.get() + 6f32;
        let track_height = move || {
            blocks_top() + if has_bilingual.get() { 70f32 } else { 42f32 }
        };
        let auto_gain = computed(move || self.doc.recording.with(|r| auto_waveform_gain(&r.peaks)));
        let duration_ms = computed(move || {
            tracks
                .with(|v| v.last().map_or(0, |c| c.end))
                .max(self.doc.recording.with(|r| r.duration))
        });
        let total_width = computed(move || {
            let scale = self.scale() / 1000.;
            width.get().max(duration_ms.get() as f32 * scale + 96.)
        });
        let viewport =
            computed(move || ((offset.get() / 256.) as usize, width.get().ceil() as usize));
        let smooth_target = stored(0f32);
        let smooth_active = stored(false);
        let pan_anchor = stored(None::<(f32, f32)>);

        if let Some(player) = self.player {
            effect(move || {
                let scale = self.scale() / 1000.;
                let x = self.position.get() as f32 * scale;
                let start = offset.get_untracked();
                if player.playing.get() && (x < start + 48. || x > start + width.get() - 88.) {
                    let next = (x - width.get() / 3.).max(0.);
                    smooth_active.replace(false);
                    smooth_target.replace(next);
                    self.ruler.scroll_to(point(px(next), px(0.)), false);
                }
            });
        }

        // 单张视口级 GPU Canvas：合并渲染自适应刻度尺、选中高亮带、高细节单层波形与播放头，
        // 拖拽调高、滚动、Ctrl 缩放与 Alt 调波幅绝不销毁重建节点，零闪烁、零掉帧。
        let backdrop = nsh_core::element::canvas(move || {
            let t = theme();
            let w = width.get().max(1.);
            let wave_h = self.wave_height.get();
            let h = track_height();
            let scroll_x = offset.get();
            let px_per_sec = self.scale();
            let scale = px_per_sec / 1000.;
            let length = duration_ms.get();
            let gain = auto_gain.get() * AMP_ZOOM[amplitude.get().min(AMP_ZOOM.len() - 1)];
            let pos = self.position.get();
            let active_idx = self.hovered.get().or_else(|| self.selected.get());
            let active_span = active_idx.and_then(|i| {
                self.doc
                    .track
                    .with(|v| v.get(i).map(|c| (c.start, c.end)))
            });

            let mut p = nsh_core::element::Painter::new();
            let ruler_h = 22f32;
            let wave_top = 24f32;
            let wave_mid = wave_top + wave_h / 2.;
            let max_half = (wave_h / 2. - 4.).max(8.);

            // 1. 顶部时间刻度尺（按当前缩放自适应 0.5s / 1s / 2s / 5s / 10s 主刻度）
            let line_col = rgb(t.line);
            p = p
                .fill_color(line_col)
                .fill_rect(0., ruler_h, w, 1.);

            let major_ms: u64 = if px_per_sec >= 200. {
                1000
            } else if px_per_sec >= 110. {
                1000
            } else if px_per_sec >= 55. {
                2000
            } else if px_per_sec >= 26. {
                5000
            } else {
                10000
            };
            let minor_ms: u64 = if px_per_sec >= 200. {
                200
            } else if major_ms >= 5000 {
                1000
            } else {
                major_ms / 4
            };
            let start_ms = ((scroll_x / scale).max(0.) as u64 / minor_ms) * minor_ms;
            let end_ms = (((scroll_x + w) / scale).ceil().max(0.) as u64)
                .min(length.saturating_add(minor_ms));
            p = p
                .font("10px ui-monospace, SFMono-Regular, Consolas, monospace")
                .text_baseline(nsh_core::canvas::CanvasTextBaseline::Top);
            let mut tick_ms = start_ms;
            while tick_ms <= end_ms {
                let x = (tick_ms as f32 * scale - scroll_x).round();
                if x >= -2. && x <= w + 48. {
                    let is_major = tick_ms % major_ms == 0;
                    p = p
                        .fill_color(line_col)
                        .fill_rect(
                            x,
                            if is_major { 0. } else { 15. },
                            1.,
                            if is_major { ruler_h } else { ruler_h - 15. },
                        );
                    if is_major {
                        p = p
                            .fill_color(rgb(t.muted))
                            .fill_text(&short_clock(tick_ms), x + 4., 5.);
                    }
                }
                tick_ms = tick_ms.saturating_add(minor_ms);
            }

            // 2. 选中或悬停字幕区间在波形上的联动高亮带
            if let Some((a_start, a_end)) = active_span {
                let x1 = (a_start as f32 * scale - scroll_x).max(0.);
                let x2 = (a_end as f32 * scale - scroll_x).min(w);
                if x2 > x1 {
                    p = p
                        .fill_color(rgba((t.accent << 8) | 0x1A))
                        .fill_rect(x1, wave_top, x2 - x1, wave_h);
                }
            }

            // 3. 波形静音中轴基线
            p = p
                .fill_color(line_col)
                .fill_rect(0., wave_mid.round(), w, 1.);

            // 4. 高细节单层波形竖条（5ms 200Hz 采样 + 峰值/RMS 混合 + 99 分位非削顶动态归一化，放大后音节起伏清晰锐利）
            let play_x = pos as f32 * scale - scroll_x;
            p = self.doc.recording.with(|r| {
                if r.peaks.is_empty() || r.duration == 0 {
                    return p;
                }
                let n = r.peaks.len();
                let ms_per_bucket = r.duration as f32 / n as f32;
                let step = 2.0f32;
                let bar_w = 1.5f32;
                let played_col = rgba((t.accent << 8) | if dark() { 0xC2 } else { 0xB8 });
                let unplayed_col = rgba((t.faint << 8) | if dark() { 0xA8 } else { 0xAE });

                let mut x = 0f32;
                while x < w {
                    let ms0 = (x + scroll_x) / scale;
                    let ms1 = (x + step + scroll_x) / scale;
                    if ms0 >= 0. && ms0 <= r.duration as f32 {
                        let i0 = ((ms0 / ms_per_bucket).floor() as isize)
                            .clamp(0, n as isize - 1) as usize;
                        let i1 = ((ms1 / ms_per_bucket).floor() as isize)
                            .clamp(i0 as isize, n as isize - 1) as usize;
                        let mut peak = 0f32;
                        let mut sum_sq = 0f32;
                        for &v in &r.peaks[i0..=i1] {
                            let a = v.abs();
                            if a > peak {
                                peak = a;
                            }
                            sum_sq += a * a;
                        }
                        let count = (i1 - i0 + 1) as f32;
                        let rms = (sum_sq / count).sqrt();
                        // 缩小时多桶合并采用峰值+RMS混合保留纹理；放大到单桶时自动呈现原始 5ms 瞬态峰值。
                        let val = if i1 > i0 {
                            0.65 * peak + 0.35 * rms
                        } else {
                            peak
                        };
                        let norm = (val * gain).min(1.0);
                        let hh = (norm.powf(1.05) * max_half).clamp(1.0, max_half);
                        let col = if x + bar_w * 0.5 <= play_x {
                            played_col
                        } else {
                            unplayed_col
                        };
                        p = p.fill_color(col).fill_rect(
                            x,
                            (wave_mid - hh).round(),
                            bar_w,
                            (hh * 2.).round().max(2.),
                        );
                    }
                    x += step;
                }
                p
            });

            // 5. 播放头（精准 1.5px 竖线 + 顶部小菱帽）
            if play_x >= -4. && play_x <= w + 4. {
                let px_x = play_x.round();
                p = p
                    .fill_color(rgb(t.accent))
                    .fill_rect(px_x - 0.5, 0., 1.5, h)
                    .begin_path()
                    .move_to(px_x - 4., 0.)
                    .line_to(px_x + 4., 0.)
                    .line_to(px_x + 4., 5.)
                    .line_to(px_x, 9.5)
                    .line_to(px_x - 4., 5.)
                    .close_path()
                    .fill();
            }
            p
        })
        .absolute()
        .inset(px(0.))
        .w_full()
        .h_full()
        .pointer_events(PointerEvents::None);

        // 挂在 scroll() 内部内容节点上：按 nsh-core 约定比 Scroll 更贴近指针，直接接管滚轮并彻底阻止原生横滚，
        // 悬停即生效（无需点击聚焦），Ctrl 缩放与 Alt 调波幅绝不同时滚动时间轴。
        let wheel_scroll = move |e: &WheelEvent| {
            let delta = e.delta.points(px(32.));
            let shift = if delta.x.0.abs() > delta.y.0.abs() {
                delta.x.0
            } else {
                delta.y.0
            };
            if shift == 0. {
                return;
            }
            let step_idx = |n: usize, len: usize| {
                if shift < 0. {
                    (n + 1).min(len - 1)
                } else {
                    n.saturating_sub(1)
                }
            };
            if timeline_zoom_modifier(e.modifiers) {
                let old_idx = self.zoom.get_untracked();
                let new_idx = step_idx(old_idx, ZOOM.len());
                if new_idx == old_idx {
                    return;
                }
                let cur_scroll = offset.get_untracked();
                let vp_w = width.get_untracked().max(1.);
                // e.position.x 在内部内容坐标系中已含当前 scroll_x，换算为视口内光标位置锁定时间点。
                let content_x = e.position.x.0.max(0.);
                let cursor_x = (content_x - cur_scroll).clamp(0., vp_w);
                let ratio = ZOOM[new_idx] / ZOOM[old_idx];
                let new_scale = SCALE * ZOOM[new_idx] / 1000.;
                let new_total = vp_w.max(duration_ms.get_untracked() as f32 * new_scale + 96.);
                let max_scroll = (new_total - vp_w).max(0.);
                let next_scroll = (content_x * ratio - cursor_x).clamp(0., max_scroll);
                smooth_active.replace(false);
                smooth_target.replace(next_scroll);
                self.zoom.set(new_idx);
                offset.set(next_scroll);
                self.ruler.scroll_to(point(px(next_scroll), px(0.)), false);
            } else if e.modifiers.alt {
                amplitude.update(|i| *i = step_idx(*i, AMP_ZOOM.len()));
            } else {
                let max_scroll = (total_width.get_untracked() - width.get_untracked()).max(0.);
                let base = if smooth_active.get() {
                    smooth_target.get()
                } else {
                    offset.get_untracked()
                };
                let target = (base + shift * 1.15).clamp(0., max_scroll);
                smooth_target.replace(target);
                if !smooth_active.replace(true) {
                    spawn(async move {
                        while smooth_active.get() {
                            let _ = nsh_core::element::next_frame().await;
                            let cur = offset.get_untracked();
                            let tgt = smooth_target.get();
                            let diff = tgt - cur;
                            if diff.abs() < 0.6 {
                                smooth_active.replace(false);
                                offset.set(tgt);
                                self.ruler.scroll_to(point(px(tgt), px(0.)), false);
                                break;
                            }
                            let step = cur + diff * 0.28;
                            offset.set(step);
                            self.ruler.scroll_to(point(px(step), px(0.)), false);
                        }
                    });
                }
            }
        };

        // 底部可拖拽分隔条：按住上下拖动自由调整波形轨道高度，双击恢复默认高度。
        let resize_hovered = signal(false);
        let resize_dragging = signal(false);
        let resize_origin = stored(DEFAULT_WAVE_HEIGHT);
        let resize_handle = view()
            .flex_none()
            .h(px(7.))
            .my(px(-3.))
            .z_index(12)
            .w_full()
            .items_center()
            .justify_center()
            .cursor(nsh_core::Cursor::NsResize)
            .pointer_events(PointerEvents::BoxOnly)
            .label(crate::i18n::t("拖动调整波形高度").into_owned())
            .tooltip(tip("上下拖动调整波形区高度，双击恢复默认"))
            .on_mouse_enter(move |_: &MouseEvent| resize_hovered.set(true))
            .on_mouse_leave(move |_: &MouseEvent| resize_hovered.set(false))
            .on_press(move |e: &PressEvent| {
                if e.clicks == 2 {
                    self.wave_height.set(DEFAULT_WAVE_HEIGHT);
                }
            })
            .claim_touches(TouchClaim::on_move())
            .on_responder_grant(move |_: &ResponderEvent| {
                resize_dragging.set(true);
                resize_origin.replace(self.wave_height.get_untracked());
            })
            .on_responder_move(move |e: &ResponderEvent| {
                let next = (resize_origin.get() + e.gesture.delta.y.0)
                    .clamp(MIN_WAVE_HEIGHT, MAX_WAVE_HEIGHT);
                self.wave_height.set(next);
            })
            .on_responder_release(move |_: &ResponderEvent| resize_dragging.set(false))
            .on_responder_terminate(move |_: &ResponderEvent| resize_dragging.set(false))
            .child(
                view()
                    .w_full()
                    .h(move || {
                        Length::from(px(if resize_hovered.get() || resize_dragging.get() {
                            2.
                        } else {
                            1.
                        }))
                    })
                    .bg(move || {
                        rgb(if resize_hovered.get() || resize_dragging.get() {
                            t.accent
                        } else {
                            t.line
                        })
                    }),
            );

        view()
            .flex_none()
            .child(
                view()
                    .relative()
                    .h(move || Length::from(px(track_height())))
                    .bg(t.canvas_bg())
                    .flex_none()
                    .on_layout(move |b: &Bounds<Points>| width.set(b.size.width.0))
                    .child(backdrop)
                    .child(
                        scroll()
                            .horizontal()
                            .flex_1()
                            .element_ref(&self.ruler)
                            .on_scroll(move |e: &ScrollEvent| {
                                let x = e.offset.x.0;
                                offset.set(x);
                                if !smooth_active.get() {
                                    smooth_target.replace(x);
                                }
                            })
                            .on_mouse_move(move |e: &MouseEvent| {
                                if e.pressed_button == Some(nsh_core::MouseButton::Middle) {
                                    smooth_active.replace(false);
                                    let anchor = pan_anchor.with(|a| {
                                        *a.get_or_insert((
                                            e.page_position.x.0,
                                            offset.get_untracked(),
                                        ))
                                    });
                                    let next = (anchor.1 - (e.page_position.x.0 - anchor.0)).max(0.);
                                    smooth_target.replace(next);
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
                            .child(
                                view()
                                    .relative()
                                    .h(move || Length::from(px(track_height())))
                                    .w(move || Length::from(px(total_width.get())))
                                    .overflow_hidden()
                                    .on_wheel(wheel_scroll)
                                    .child(
                                        view()
                                            .absolute()
                                            .inset(px(0.))
                                            .pointer_events(PointerEvents::BoxOnly)
                                            .cursor_pointer()
                                            .focusable(false)
                                            .on_press(move |e: &PressEvent| {
                                                if e.clicks > 0 {
                                                    self.block_edit.set(None);
                                                    let scale = self.scale() / 1000.;
                                                    let length = duration_ms.get_untracked();
                                                    self.seek(
                                                        ((e.position.x.0 / scale) as u64).min(length),
                                                    )
                                                }
                                            }),
                                    )
                                    .child(dynamic(move || {
                                        let scale = self.scale() / 1000.;
                                        let (tile, w) = viewport.get();
                                        let a = tile.saturating_sub(1) as f32 * 256.;
                                        let b = a + w as f32 + 512.;
                                        let bilingual_mode = has_bilingual.get();
                                        view()
                                            .absolute()
                                            .inset(px(0.))
                                            .pointer_events(PointerEvents::BoxNone)
                                            .children(tracks.with(|v| {
                                                let first =
                                                    v.partition_point(|c| c.end as f32 * scale < a);
                                                let mut out = Vec::new();
                                                for (i, c) in v
                                                    .iter()
                                                    .enumerate()
                                                    .skip(first)
                                                    .take_while(|(_, c)| {
                                                        c.start as f32 * scale < b
                                                    })
                                                {
                                                    out.extend(self.blocks(
                                                        i,
                                                        c,
                                                        scale,
                                                        bilingual_mode,
                                                    ));
                                                }
                                                out
                                            }))
                                    }))
                                    // 双击波形字幕块后的顶层就地编辑框（覆盖在被双击层上，宽度自适应，不遮挡、不抖动）
                                    .child(dynamic(move || {
                                        let Some((ei, elayer)) = self.block_edit.get() else {
                                            return view().into_element();
                                        };
                                        let bilingual_mode = has_bilingual.get();
                                        let scale = self.scale() / 1000.;
                                        let base_y = blocks_top();
                                        let Some((start, end, initial_layer)) =
                                            self.doc.track.with(|v| {
                                                v.get(ei).map(|c| {
                                                    let txt = match split_bilingual(&c.text) {
                                                        Some((top, bot)) => {
                                                            if elayer == 0 {
                                                                top.to_owned()
                                                            } else {
                                                                bot.to_owned()
                                                            }
                                                        }
                                                        None => c.text.clone(),
                                                    };
                                                    (c.start, c.end, txt)
                                                })
                                            })
                                        else {
                                            return view().into_element();
                                        };
                                        let top_y = if bilingual_mode {
                                            if elayer == 0 { base_y } else { base_y + 30. }
                                        } else {
                                            base_y
                                        };
                                        let box_h = if bilingual_mode { 26. } else { 28. };
                                        let left_x = start as f32 * scale;
                                        let box_w = ((end - start) as f32 * scale).max(200.);
                                        let draft = signal(initial_layer);
                                        let committed = stored(false);
                                        let input_ref = element_ref();
                                        let finish = move |save: bool| {
                                            if committed.replace(true) {
                                                return;
                                            }
                                            if save {
                                                let txt = draft.get_untracked();
                                                self.commit_layer(ei, elayer, &txt);
                                            }
                                            self.block_edit.set(None);
                                        };
                                        view()
                                            .absolute()
                                            .z_index(25)
                                            .top(px(top_y))
                                            .left(px(left_x))
                                            .w(px(box_w))
                                            .h(px(box_h))
                                            .rounded(px(6.))
                                            .bg(t.surface_bg())
                                            .border_1()
                                            .border_color(rgb(t.accent))
                                            .shadow(menu_shadow())
                                            .child(
                                                nsh_core::element::input()
                                                    .element_ref(&input_ref)
                                                    .label(
                                                        crate::i18n::t("编辑字幕块").into_owned(),
                                                    )
                                                    .multiline(false)
                                                    .auto_focus(true)
                                                    .value(move || draft.get())
                                                    .on_change(move |v: &str| draft.set(v.into()))
                                                    .on_submit(move |_: &str| finish(true))
                                                    .on_blur(move || finish(true))
                                                    .on_key_down(move |e: &KeyEvent| {
                                                        if e.key.as_ref() == "Escape" {
                                                            finish(false);
                                                        }
                                                    })
                                                    .font_family(FONT)
                                                    .text_size(px(12.))
                                                    .text_color(rgb(t.fg))
                                                    .w_full()
                                                    .h_full()
                                                    .px(px(6.))
                                                    .bg(rgba(0)),
                                            )
                                            .into_element()
                                    })),
                            ),
                    ),
            )
            .child(resize_handle)
    }

    fn playing(self, start: u64, end: u64) -> bool {
        self.player.is_some_and(|p| p.playing.get()) && (start..end).contains(&self.position.get())
    }

    fn blocks(self, i: usize, c: &Cue, scale: f32, bilingual_mode: bool) -> Vec<View> {
        let start = c.start;
        let end = c.end;
        let bounds = signal((start, end));
        let handle = stored(0i32);
        let limits = self.doc.track.with_untracked(|v| {
            (
                if i == 0 { 0 } else { v[i - 1].end },
                v.get(i + 1).map_or(359999999, |v| v.start),
            )
        });
        if bilingual_mode && let Some((top, bot)) = split_bilingual(&c.text) {
            vec![
                self.block_layer(
                    i,
                    start,
                    end,
                    bounds,
                    limits,
                    handle,
                    scale,
                    0,
                    top.to_owned(),
                    0.,
                    26.,
                    false,
                ),
                self.block_layer(
                    i,
                    start,
                    end,
                    bounds,
                    limits,
                    handle,
                    scale,
                    1,
                    bot.to_owned(),
                    30.,
                    26.,
                    true,
                ),
            ]
        } else {
            let h = if bilingual_mode { 26. } else { 28. };
            vec![self.block_layer(
                i,
                start,
                end,
                bounds,
                limits,
                handle,
                scale,
                0,
                c.text.replace('\u{2028}', " "),
                0.,
                h,
                false,
            )]
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn block_layer(
        self,
        i: usize,
        start: u64,
        end: u64,
        bounds: Signal<(u64, u64)>,
        limits: (u64, u64),
        handle: Stored<i32>,
        scale: f32,
        layer: usize,
        display_text: String,
        layer_offset: f32,
        box_h: f32,
        secondary_layer: bool,
    ) -> View {
        let t = theme();
        let selected = move || {
            self.selected.get() == Some(i)
                || self.hovered.get() == Some(i)
                || self.playing(start, end)
        };
        let doc = self.doc;
        view()
            .absolute()
            .top(move || Length::from(px(24. + self.wave_height.get() + 6. + layer_offset)))
            .h(px(box_h))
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
            .bg(move || {
                if selected() {
                    rgb(t.soft)
                } else if secondary_layer {
                    t.surface_bg()
                } else {
                    t.strong_bg()
                }
            })
            .overflow_hidden()
            .focusable(true)
            .cursor_pointer()
            .label(display_text.clone())
            .pointer_events(PointerEvents::BoxOnly)
            .hover(move |v| v.border_color(rgb(t.accent)))
            .on_mouse_enter(move |_: &MouseEvent| self.hovered.set(Some(i)))
            .on_mouse_leave(move |_: &MouseEvent| {
                if self.hovered.get_untracked() == Some(i) {
                    self.hovered.set(None);
                }
            })
            .on_press(move |e: &PressEvent| {
                if e.clicks >= 2 {
                    self.focus_track_cue(i, start);
                    self.block_edit.set(Some((i, layer)));
                } else if e.clicks == 1 {
                    self.focus_track_cue(i, start);
                }
            })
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
            .child(
                raw_line(
                    display_text,
                    11.,
                    if secondary_layer { t.subtle } else { t.fg },
                )
                .truncate(),
            )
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
                                    .tooltip(tip("该句音频匹配度较低或来自插值估算，请核对时间轴与文稿"))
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
                                    .tooltip(tip("该句未在文稿中匹配到，已按语音识别结果补入"))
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
        if !self.full {
            effect(move || {
                let show_diff = self.s.optimize_show_diff.get()
                    && self
                        .doc
                        .recording
                        .with(|r| r.optimize_diff.as_ref().is_some_and(|d| !d.translated));
                let bilingual = self
                    .doc
                    .track
                    .with(|v| v.iter().any(|c| c.text.contains('\u{2028}')));
                self.row.set(if bilingual {
                    72.
                } else if show_diff {
                    60.
                } else {
                    48.
                });
            });
        }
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
                                                    if playing.get() == Some(i) {
                                                        rgb(t.soft)
                                                    } else if hovered.get() {
                                                        rgb(t.well)
                                                    } else {
                                                        t.canvas_bg()
                                                    }
                                                })
                                                .on_mouse_enter(move |_: &MouseEvent| {
                                                    hovered.set(true);
                                                    self.hovered.set(Some(i));
                                                })
                                                .on_mouse_leave(move |_: &MouseEvent| {
                                                    hovered.set(false);
                                                    if self.hovered.get_untracked() == Some(i) {
                                                        self.hovered.set(None);
                                                    }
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
                                                    .tooltip(tip("点击调整起止时间或跳转到播放位置"))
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
                                                    let diff_orig = if self.s.optimize_show_diff.get() {
                                                        doc.recording.with(|r| {
                                                            r.optimize_diff
                                                                .as_ref()
                                                                .filter(|d| !d.translated)
                                                                .and_then(|d| {
                                                                    d.original_for(start, c_end)
                                                                })
                                                                .filter(|orig| {
                                                                    let cur_plain = c
                                                                        .text
                                                                        .split('\u{2028}')
                                                                        .next()
                                                                        .unwrap_or(&c.text);
                                                                    orig.as_str() != cur_plain
                                                                        && orig.as_str() != c.text.as_str()
                                                                })
                                                        })
                                                    } else {
                                                        None
                                                    };
                                                    view()
                                                        .flex_1()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .min_w(px(0.))
                                                        .child(
                                                            view()
                                                                .flex_1()
                                                                .min_w(px(0.))
                                                                .gap(px(2.))
                                                                .child(if let Some((top_line, bottom_line)) = bilingual_parts {
                                                                    // 双语字幕在列表内提供独立的两行行内编辑框，输入时实时同步到 inline_draft，直接点拆分/合并也不会丢失刚输入的文字。
                                                                    let top_draft = signal(None::<String>);
                                                                    let bot_draft = signal(None::<String>);
                                                                    let top_ref = element_ref();
                                                                    let bot_ref = element_ref();
                                                                    let top_init = top_line.clone();
                                                                    let bot_init = bottom_line.clone();
                                                                    let top_init_commit = top_line.clone();
                                                                    let bot_init_commit = bottom_line.clone();
                                                                    let bot_for_top_change = bottom_line.clone();
                                                                    let top_for_bot_change = top_line.clone();
                                                                    let top_for_esc = top_line.clone();
                                                                    let bot_for_esc = bottom_line.clone();
                                                                    let commit_bilingual = std::rc::Rc::new(move || {
                                                                        if actions_hovered.get_untracked() {
                                                                            return;
                                                                        }
                                                                        let td = top_draft.get_untracked();
                                                                        let bd = bot_draft.get_untracked();
                                                                        if td.is_none() && bd.is_none() {
                                                                            return;
                                                                        }
                                                                        let next_top = td.unwrap_or_else(|| top_init_commit.clone());
                                                                        let next_bot = bd.unwrap_or_else(|| bot_init_commit.clone());
                                                                        inline_draft.set(Some(compose_bilingual_draft(&next_top, &next_bot)));
                                                                        quick_commit(Change::Save);
                                                                        top_draft.set(None);
                                                                        bot_draft.set(None);
                                                                    });
                                                                    let commit_top = commit_bilingual.clone();
                                                                    let commit_bot = commit_bilingual.clone();
                                                                    view()
                                                                        .flex_1()
                                                                        .min_w(px(0.))
                                                                        .gap(px(2.))
                                                                        .child(
                                                                            inline_editor(
                                                                                "主行字幕",
                                                                                "主行字幕",
                                                                                28.,
                                                                                move || {
                                                                                    top_draft
                                                                                        .get()
                                                                                        .unwrap_or_else(|| top_init.clone())
                                                                                },
                                                                                move |v| {
                                                                                    let val: String = v.into();
                                                                                    let cur_bot = bot_draft
                                                                                        .get_untracked()
                                                                                        .unwrap_or_else(|| bot_for_top_change.clone());
                                                                                    inline_draft.set(Some(compose_bilingual_draft(&val, &cur_bot)));
                                                                                    top_draft.set(Some(val));
                                                                                },
                                                                            )
                                                                            .element_ref(&top_ref)
                                                                            .text_size(px(13.5))
                                                                            .w_full()
                                                                            .on_selection_change(
                                                                                move |e: &nsh_core::element::Selection| {
                                                                                    inline_caret.replace(e.start);
                                                                                },
                                                                            )
                                                                            .on_submit(move |_: &str| top_ref.blur())
                                                                            .on_blur(move || commit_top())
                                                                            .on_key_down(move |e: &KeyEvent| {
                                                                                if e.key.as_ref() == "Escape" {
                                                                                    top_draft.set(None);
                                                                                    if let Some(bd) = bot_draft.get_untracked() {
                                                                                        inline_draft.set(Some(compose_bilingual_draft(&top_for_esc, &bd)));
                                                                                    } else {
                                                                                        inline_draft.set(None);
                                                                                    }
                                                                                    top_ref.blur();
                                                                                }
                                                                            }),
                                                                        )
                                                                        .child(
                                                                            inline_editor(
                                                                                "次行字幕",
                                                                                "次行字幕",
                                                                                24.,
                                                                                move || {
                                                                                    bot_draft
                                                                                        .get()
                                                                                        .unwrap_or_else(|| bot_init.clone())
                                                                                },
                                                                                move |v| {
                                                                                    let val: String = v.into();
                                                                                    let cur_top = top_draft
                                                                                        .get_untracked()
                                                                                        .unwrap_or_else(|| top_for_bot_change.clone());
                                                                                    inline_draft.set(Some(compose_bilingual_draft(&cur_top, &val)));
                                                                                    bot_draft.set(Some(val));
                                                                                },
                                                                            )
                                                                            .element_ref(&bot_ref)
                                                                            .text_size(px(12.))
                                                                            .text_color(rgb(t.subtle))
                                                                            .w_full()
                                                                            .on_submit(move |_: &str| bot_ref.blur())
                                                                            .on_blur(move || commit_bot())
                                                                            .on_key_down(move |e: &KeyEvent| {
                                                                                if e.key.as_ref() == "Escape" {
                                                                                    bot_draft.set(None);
                                                                                    if let Some(td) = top_draft.get_untracked() {
                                                                                        inline_draft.set(Some(compose_bilingual_draft(&td, &bot_for_esc)));
                                                                                    } else {
                                                                                        inline_draft.set(None);
                                                                                    }
                                                                                    bot_ref.blur();
                                                                                }
                                                                            }),
                                                                        )
                                                                        .into_element()
                                                                } else {
                                                                    inline_editor(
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
                                                                .when_some(diff_orig, |v, orig| {
                                                                    v.child(
                                                                        raw_line(
                                                                            format!("原：{orig}"),
                                                                            11.,
                                                                            t.subtle,
                                                                        )
                                                                        .px(px(6.))
                                                                        .truncate(),
                                                                    )
                                                                }),
                                                        )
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
                                                                    .tooltip(tip("该句音频匹配度较低或来自插值估算，请核对时间轴与文稿"))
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
                                                                    .tooltip(tip("该句未在文稿中匹配到，已按语音识别结果补入"))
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

fn compose_bilingual_draft(top: &str, bot: &str) -> String {
    match (top.trim().is_empty(), bot.trim().is_empty()) {
        (false, false) => format!("{}\n{}", top.trim(), bot.trim()),
        (false, true) => top.trim().to_owned(),
        (true, false) => bot.trim().to_owned(),
        (true, true) => String::new(),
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
        wave_height: signal(DEFAULT_WAVE_HEIGHT),
        zoom: signal(DEFAULT_ZOOM_IDX),
        amplitude: signal(DEFAULT_AMP_IDX),
        selected: signal(doc.edit.with_untracked(|v| v.as_ref().map(|e| e.index))),
        hovered: signal(None),
        block_edit: signal(None),
        seen_revision: stored(doc.revision.get_untracked()),
        list: element_ref(),
        ruler: element_ref(),
    };
    effect(move || {
        let rev = doc.revision.get();
        if rev != ctl.seen_revision.replace(rev) {
            ctl.selected.set(None);
            ctl.block_edit.set(None);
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
            || s.system_alert_open.get()
            || s.shortcut_conflict.get().is_some()
            || s.recording_key.get().is_some()
        {
            return;
        }
        if raw.get() {
            return;
        }
        if let Some(p) = player {
            nsh_core::element::on_key_with(
                "space",
                nsh_core::element::KeyOptions {
                    over_focused: nsh_core::keymap::OverFocused::Pointer,
                    ..Default::default()
                },
                move |_| p.toggle(),
            );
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
                .child(dynamic(move || {
                    if s.is_optimizing() {
                        let st = s.status.get();
                        let label = if st.is_empty() {
                            "正在 AI 优化…".to_owned()
                        } else {
                            st
                        };
                        return view()
                            .flex_none()
                            .rounded(px(4.))
                            .bg(rgb(t.soft))
                            .px(px(7.))
                            .py(px(2.))
                            .child(raw_line(label, 11., t.accent).truncate());
                    }
                    let Some(diff) = doc.recording.with(|r| r.optimize_diff.clone()) else {
                        return view();
                    };
                    let total_hits = diff.changed_cues
                        + diff.timeline_refined
                        + diff.pacing_adjusted
                        + usize::from(diff.translated);
                    if total_hits == 0 {
                        return view();
                    }
                    let show = s.optimize_show_diff.get();
                    let summary = if diff.translated && diff.changed_cues > 0 {
                        format!("AI 已优化 · {} 处 · 双语", diff.changed_cues)
                    } else if diff.translated {
                        "AI 已翻译双语".to_owned()
                    } else if diff.timeline_refined > 0 && diff.changed_cues > 0 {
                        format!(
                            "AI 已优化 · 改 {} 处 · 贴合 {} 条",
                            diff.changed_cues, diff.timeline_refined
                        )
                    } else if diff.timeline_refined > 0 {
                        format!("波形已贴合 {} 条", diff.timeline_refined)
                    } else {
                        format!("AI 已优化 {} 处", diff.changed_cues.max(diff.pacing_adjusted))
                    };
                    view()
                        .flex_none()
                        .flex_row()
                        .items_center()
                        .gap(px(5.))
                        .rounded(px(4.))
                        .bg(rgb(blend(t.bg, t.success, 14)))
                        .px(px(7.))
                        .py(px(2.))
                        .child(line(summary, 11., t.success))
                        .when(!diff.translated && diff.changed_cues > 0, |v| {
                            v.child(
                                action(
                                    if show { "隐藏对比" } else { "对比" },
                                    move || s.optimize_show_diff.update(|v| *v = !*v),
                                )
                                .h(px(18.))
                                .px(px(4.))
                                .child(line(
                                    if show { "隐藏对比" } else { "对比" },
                                    10.5,
                                    t.success,
                                )),
                            )
                        })
                }))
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
        .when(full, |v| {
            v.bg(t.surface_bg())
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.line))
                .overflow_hidden()
                .child(ctl.controls())
        })
        .child(header)
        .child(
            view()
                .relative()
                .min_h(px(0.))
                .when(!inline, |v| v.flex_1())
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
                .child(when(
                    move || s.is_optimizing(),
                    move || {
                        let t = theme();
                        view()
                            .absolute()
                            .inset(px(0.))
                            .z_index(40)
                            .bg(rgba((t.bg << 8) | if dark() { 0xE0 } else { 0xE6 }))
                            .when(t.glass, |v| v.backdrop_blur(px(8.)))
                            .items_center()
                            .justify_center()
                            .gap(px(12.))
                            .px(px(24.))
                            .child(
                                view()
                                    .flex_none()
                                    .h(px(140.))
                                    .child(crate::demo::weave(s, "正在 AI 优化字幕…")),
                            )
                            .child(line(
                                "正在结合逐字时间戳深度思考与精修，请稍候…",
                                12.,
                                t.subtle,
                            ))
                            .child(
                                secondary("取消优化", move || s.cancel_optimization())
                                    .h(px(30.))
                                    .px(px(14.)),
                            )
                    },
                )),
        )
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
        .when_some(player.filter(|_| !full), |v, p| v.child(p.bar(doc, false)))
}

#[cfg(test)]
mod tests {
    use super::{
        auto_waveform_gain, compose_bilingual_draft, drag, parse_clock, precise_clock,
        replace_cue_layer,
    };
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
    #[test]
    fn auto_waveform_gain_boosts_quiet_audio_and_preserves_loud_audio() {
        let quiet = vec![0.0, 0.02, 0.12, 0.15, 0.10, 0.14, 0.08, 0.15];
        let gain_quiet = auto_waveform_gain(&quiet);
        assert!(gain_quiet > 4.0 && gain_quiet <= 8.0);

        let loud = vec![0.1, 0.6, 0.9, 0.95, 0.88];
        assert!((auto_waveform_gain(&loud) - 1.0).abs() < 1e-4);

        let silence = vec![0.0, 0.0, 0.0];
        assert!((auto_waveform_gain(&silence) - 1.0).abs() < 1e-4);
    }
    #[test]
    fn replace_cue_layer_updates_target_layer_and_preserves_other_layer() {
        let cue = "Hello world\u{2028}你好世界";
        assert_eq!(replace_cue_layer(cue, 0, "Hi there"), "Hi there\n你好世界");
        assert_eq!(
            replace_cue_layer(cue, 1, "世界你好"),
            "Hello world\n世界你好"
        );
        assert_eq!(replace_cue_layer("Single line", 0, "Updated"), "Updated");
    }
    #[test]
    fn compose_bilingual_draft_preserves_inline_edits_for_immediate_split_or_join() {
        assert_eq!(
            compose_bilingual_draft("修改后的主行", "修改后的次行"),
            "修改后的主行\n修改后的次行"
        );
        assert_eq!(compose_bilingual_draft("仅主行", "  "), "仅主行");
        assert_eq!(compose_bilingual_draft(" ", "仅次行"), "仅次行");
        assert_eq!(compose_bilingual_draft("", "  "), "");
    }
}
