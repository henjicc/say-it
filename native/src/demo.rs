//! 演示只绑定原生动画节点。引擎收真实识别事件时，演示整棵卸载，避免示例混入草稿。
use super::*;
use nsh_core::{TransformKind, platform::Lifecycle};
const PHRASE: &str = "下午三点开会，记得带周报";
const SEND: &str = "M12 20V4m-7 7 7-7 7 7";

fn timeline(s: Studio, ms: f32, still: f32) -> AnimatedValue {
    #[cfg(windows)]
    if s.preview {
        if let Some(frame) = screenshot::frame() {
            return animated_value(frame);
        }
    }
    let clock = animated_value(0.);
    let running = computed(move || {
        s.preview
            || (lifecycle() != Lifecycle::Background
                && desk::window_state().is_none_or(|w| w.visible))
    });
    effect(move || {
        if reduce_motion() || !running.get() {
            clock.set(still);
            return;
        }
        clock.set(0.);
        let cycle = Animation::timing(
            &clock,
            100.,
            Timing::new(ms, Easing::Linear).frame_rate(60.),
        )
        .looped(None);
        let _ = cycle.start();
        cleanup(move || cycle.stop());
    });
    clock
}

fn envelope(clock: AnimatedValue, start: f32, end: f32) -> AnimatedNode {
    clock.interpolate(
        &[0., start, start + 3., end - 3., end, 100.],
        &[0., 0., 1., 1., 0., 0.],
    )
}
fn wave(clock: AnimatedValue, small: bool) -> View {
    let t = theme();
    let bars: &[f32] = if small {
        &[6., 12., 17., 11., 6.]
    } else {
        &[6., 10., 14., 8., 18., 12., 22., 16., 10., 20., 12., 8., 4.]
    };
    view()
        .flex_row()
        .gap(px(if small { 2. } else { 4. }))
        .items_center()
        .justify_center()
        .children(bars.iter().enumerate().map(|(i, h)| {
            let period = [10., 8., 12., 9.][i % 4];
            let phase = clock.add(i as f32 * 3.).modulo(period);
            let y = phase.interpolate(
                &[0., period * 0.25, period * 0.5, period * 0.75, period],
                &[0.35, 0.63, 1., 0.63, 0.35],
            );
            view()
                .w(px(2.))
                .h(px(*h))
                .rounded_full()
                .bg(rgb(if small { 0xffffff } else { t.fg }))
                .opacity(if small {
                    1.
                } else {
                    (0.35 + i as f32 * 0.13).min(1.)
                })
                .bind_transform(TransformKind::ScaleY, &y)
        }))
}
fn capsule(clock: AnimatedValue) -> View {
    let t = theme();
    let sound = envelope(clock, 15., 57.);
    let processing = envelope(clock, 54., 66.);
    view()
        .relative()
        .items_center()
        .justify_center()
        .w(px(98.))
        .h(px(34.))
        .bind_opacity(&envelope(clock, 14., 67.))
        .bind_translate_y(
            &clock.interpolate(&[0., 14., 18., 63., 67., 100.], &[8., 8., 0., 0., 8., 8.]),
        )
        .child(
            view()
                .absolute()
                .inset(px(0.))
                .rounded_full()
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.edge))
                .bind_transform(TransformKind::ScaleX, &processing.mul(-0.14).add(1.)),
        )
        .child(wave(clock, false).bind_opacity(&sound))
        .child(
            view()
                .absolute()
                .inset(px(0.))
                .flex_row()
                .justify_center()
                .items_center()
                .gap(px(5.))
                .bind_opacity(&processing)
                .children((0..7).map(|i| {
                    let phase = clock.add((7 - i) as f32 * 1.3).modulo(12.);
                    view()
                        .rounded_full()
                        .w(px(3.))
                        .h(px(3.))
                        .bg(rgb(t.fg))
                        .bind_opacity(&phase.interpolate(&[0., 4., 12.], &[0.22, 1., 0.22]))
                })),
        )
}
fn words(clock: AnimatedValue, phrase: &str, from: f32, to: f32, color: u32, size: f32) -> View {
    let count = phrase.chars().count() as f32;
    view()
        .flex_row()
        .items_center()
        .children(phrase.chars().enumerate().map(|(i, c)| {
            let time = from + (to - from) * i as f32 / count;
            let visible =
                clock.interpolate(&[0., time, time + 2., 96., 100.], &[0., 0., 1., 1., 0.]);
            view()
                .bind_opacity(&visible)
                .bind_translate_y(&visible.mul(-2.).add(2.))
                .child(
                    line(c.to_string(), size, color)
                        .when(size >= 20., |v| v.font_weight(FontWeight::SEMIBOLD)),
                )
        }))
}
fn steps(clock: AnimatedValue, labels: [&str; 3]) -> View {
    let t = theme();
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(15.))
        .children(labels.into_iter().enumerate().map(|(i, label)| {
            let step = clock.interpolate(
                &[0., 16., 18., 63., 66., 99., 100.],
                &match i {
                    0 => [1., 1., 0., 0., 0., 0., 1.],
                    1 => [0., 0., 1., 1., 0., 0., 0.],
                    _ => [0., 0., 0., 0., 1., 1., 0.],
                },
            );
            let color = |a, b| step.interpolate_colors(&[0., 1.], &[rgb(a), rgb(b)]);
            view()
                .flex_row()
                .gap(px(5.))
                .items_center()
                .child(
                    view()
                        .rounded_full()
                        .w(px(18.))
                        .h(px(18.))
                        .items_center()
                        .justify_center()
                        .bind_background(&color(t.line, BLUE))
                        .child(
                            line((i + 1).to_string(), 11., t.muted)
                                .bind_color(&color(t.muted, 0xffffff)),
                        ),
                )
                .child(line(label, 12., t.muted).bind_color(&color(t.muted, t.fg)))
        }))
}

fn orb(clock: AnimatedValue) -> View {
    let speaking = envelope(clock, 16., 56.);
    let tap = clock.interpolate(
        &[0., 11., 15., 19., 51., 55., 59., 100.],
        &[1., 1., 0.88, 1., 1., 0.88, 1., 1.],
    );
    view()
        .relative()
        .w(px(40.))
        .h(px(40.))
        .rounded_full()
        .bg(rgb(BLUE))
        .items_center()
        .justify_center()
        .bind_scale(&tap)
        .child(view().bind_opacity(&speaking.mul(-1.).add(1.)).child(icon(
            Page::Dictation,
            0xffffff,
            20.,
        )))
        .child(
            wave(clock, true)
                .absolute()
                .inset(px(0.))
                .bind_opacity(&speaking),
        )
        .child(
            view()
                .absolute()
                .top(px(26.))
                .left(px(26.))
                .bind_translate_x(&clock.interpolate(
                    &[0., 12., 18., 27., 50., 54., 58., 70., 100.],
                    &[50., 0., 0., 22., 22., 0., 0., 48., 50.],
                ))
                .bind_translate_y(&clock.interpolate(
                    &[0., 13., 18., 30., 52., 55., 70., 100.],
                    &[38., 0., 0., 14., 14., 0., 36., 38.],
                ))
                .bind_opacity(&envelope(clock, 1., 70.))
                .child(glyph("M4 3l16 9-7 1 4 7-3 2-4-7-5 5z", theme().fg, 22.)),
        )
}
fn spoken(clock: AnimatedValue, ball: bool) -> View {
    let t = theme();
    let push = clock.interpolate(
        &[0., 10., 14., 18., 50., 54., 58., 100.],
        &[0., 0., 2., 0., 0., 2., 0., 0.],
    );
    let delivered = envelope(clock, 64., 99.);
    let blink = clock
        .modulo(12.)
        .interpolate(&[0., 5., 6., 11., 12.], &[1., 1., 0.08, 0.08, 1.]);
    let key = view()
        .bind_translate_x(&envelope(clock, 13., 68.).mul(-61.).add(61.))
        .bind_translate_y(&push)
        .bind_scale(&push.mul(-0.025).add(1.))
        .child(keycaps());
    let bubble = envelope(clock, 18., 63.);
    view()
        .flex_col()
        .gap(px(18.))
        .max_w(px(438.))
        .w_full()
        .child(
            view()
                .h(px(50.))
                .px(px(6.))
                .pl(px(15.))
                .flex_row()
                .items_center()
                .rounded(px(8.))
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.edge))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .bind_opacity(&delivered)
                                .child(line(PHRASE, 14., t.fg))
                                .child(view().w(px(1.5)).h(px(17.)).ml(px(2.)).bg(rgb(t.accent))),
                        )
                        .child(
                            view()
                                .absolute()
                                .left(px(0.))
                                .top(px(2.))
                                .w(px(1.5))
                                .h(px(17.))
                                .bg(rgb(t.accent))
                                .bind_opacity(&delivered.mul(-1.).add(1.).mul(&blink)),
                        ),
                )
                .child(
                    view()
                        .w(px(36.))
                        .h(px(36.))
                        .rounded(px(5.))
                        .bg(rgb(BLUE))
                        .items_center()
                        .justify_center()
                        .child(glyph(SEND, 0xffffff, 18.)),
                ),
        )
        .child(
            view().flex_row().justify_center().h(px(36.)).child(
                view()
                    .px(px(14.))
                    .justify_center()
                    .bg(rgb(t.surface))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .bind_opacity(&bubble)
                    .bind_translate_y(&bubble.mul(-8.).add(8.))
                    .child(words(clock, PHRASE, 21., 48., t.fg, 14.)),
            ),
        )
        .child(
            view()
                .relative()
                .flex_row()
                .justify_center()
                .gap(px(24.))
                .items_center()
                .h(px(44.))
                .when(!ball, |v| v.child(key).child(capsule(clock)))
                .when(ball, |v| v.child(orb(clock))),
        )
        .child(view().mt(px(16.)).child(steps(
            clock,
            [
                if ball { "点悬浮球" } else { "按快捷键" },
                "说话",
                "文字上屏",
            ],
        )))
}
fn polished(clock: AnimatedValue) -> View {
    let t = theme();
    let cleaned = envelope(clock, 56., 99.);
    let highlight = envelope(clock, 18., 60.);
    view()
        .max_w(px(438.))
        .w_full()
        .flex_col()
        .gap(px(16.))
        .child(
            view()
                .flex_col()
                .gap(px(8.))
                .child(line("口述", 12., t.muted))
                .child(
                    view().flex_row().items_center().flex_wrap().children(
                        [
                            ("嗯那个，", true),
                            ("我们明天下午", false),
                            ("呃大概", true),
                            ("三点", false),
                            ("左右", true),
                            ("开", false),
                            ("个", true),
                            ("会", false),
                            ("吧", true),
                        ]
                        .map(|(word, edit)| {
                            let part = view().relative().child(line(word, 14., t.fg));
                            if !edit {
                                return part;
                            }
                            part.bind_opacity(&highlight.mul(-0.42).add(1.)).child(
                                view()
                                    .absolute()
                                    .left(px(0.))
                                    .right(px(0.))
                                    .top(relative(0.5))
                                    .h(px(1.5))
                                    .bg(rgb(t.accent))
                                    .bind_transform(TransformKind::ScaleX, &highlight),
                            )
                        }),
                    ),
                ),
        )
        .child(
            view()
                .h(px(24.))
                .items_center()
                .justify_center()
                .bind_translate_y(&highlight.mul(4.))
                .child(glyph("M12 3v17m-6-6 6 6 6-6", t.muted, 18.)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .px(px(14.))
                .h(px(54.))
                .rounded(px(8.))
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.edge))
                .child(icon(Page::Assistant, t.accent, 18.))
                .child(words(clock, "我们明天下午三点开会。", 58., 78., t.fg, 14.))
                .child(view().flex_1())
                .child(
                    view()
                        .bind_opacity(&cleaned)
                        .child(glyph(CHECK, t.success, 15.)),
                ),
        )
        .child(
            view()
                .mt(px(16.))
                .child(steps(clock, ["口语原话", "删去口头语", "整理完成"])),
        )
}

pub fn scene(s: Studio) -> AnyElement {
    let last = stored(s.tab.get_untracked());
    dynamic(move || {
        let tab = s.tab.get();
        if let Some((Page::Dictation, kind)) = s.busy.get() {
            return activity(s, kind);
        }
        let phase = timeline(
            s,
            if tab == 1 { 6500. } else { 8000. },
            if tab == 1 { 86. } else { 51. },
        );
        let demo = if tab == 1 {
            polished(phase)
        } else {
            spoken(phase, tab == 2)
        };
        let content = view().items_center().justify_center().child(demo);
        match tab.cmp(&last.replace(tab)) {
            std::cmp::Ordering::Equal => content,
            std::cmp::Ordering::Greater => entrance(content, 10.),
            std::cmp::Ordering::Less => entrance(content, -10.),
        }
    })
}

fn activity(s: Studio, kind: Activity) -> View {
    let t = theme();
    view()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(14.))
        .when(kind != Activity::Processing, |v| {
            v.child(
                view()
                    .flex_row()
                    .h(px(48.))
                    .gap(px(4.))
                    .items_center()
                    .children((0..32).map(|i| {
                        view()
                            .rounded_full()
                            .bg(rgb(t.accent))
                            .w(px(3.))
                            .h(move || {
                                Length::from(px(4. + s.peaks.with(|a| a[i]).sqrt().min(1.) * 40.))
                            })
                    })),
            )
        })
        .when(kind == Activity::Processing, |v| {
            v.child(icon(Page::Assistant, t.accent, 26.))
        })
        .child(
            text(move || {
                if s.partial.with(String::is_empty) {
                    s.status.get()
                } else {
                    s.partial.get()
                }
            })
            .font_family(FONT)
            .text_size(px(14.))
            .text_color(rgb(t.fg))
            .number_of_lines(3u32),
        )
}

pub fn subtitles(s: Studio, size: f32) -> View {
    let t = theme();
    let clock = timeline(s, 5600., 75.);
    view()
        .items_center()
        .justify_center()
        .gap(px(14.))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(icon(Page::Captions, t.muted, 16.))
                .child(line("字幕预览", 12., t.muted)),
        )
        .child(
            view()
                .px(px(20.))
                .py(px(12.))
                .rounded(px(8.))
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.line))
                .child(words(clock, "每天进步一点点", 3., 58., t.fg, size)),
        )
}

fn example(s: Studio, tab: usize) -> View {
    let t = theme();
    let (a, b) = match tab {
        1 => match s.prefs.with(|p| p.language) {
            1 => ("Good morning!", "早上好！"),
            2 => ("早上好！", "おはようございます。"),
            _ => ("早上好！", "Good morning!"),
        },
        2 => (
            "周五前记得发一下周报",
            ["周五前发送周报", "本周安排 · 发送周报", "待办 · 发送周报"]
                [s.prefs.with(|p| p.summary_style)],
        ),
        _ => ("嗯那个明天下午见吧", "明天下午见。"),
    };
    let clock = timeline(s, 6000., 72.);
    let show = clock.interpolate(&[0., 18., 28., 92., 100.], &[0., 0., 1., 1., 0.]);
    view()
        .w_full()
        .max_w(px(420.))
        .flex_col()
        .gap(px(10.))
        .child(
            view()
                .flex_row()
                .gap(px(8.))
                .items_center()
                .child(line("示例", 12., t.muted))
                .child(line(a, 14., t.muted)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .px(px(14.))
                .h(px(48.))
                .rounded(px(8.))
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.line))
                .child(icon(Page::Assistant, t.accent, 17.))
                .child(
                    line(b, 14., t.fg)
                        .bind_opacity(&show)
                        .bind_translate_y(&show.mul(-5.).add(5.)),
                ),
        )
}

pub fn overview(s: Studio, page: Page) -> AnyElement {
    let filled = computed(move || s.document(page).text.with(|v| !v.is_empty()));
    let editing =
        computed(move || page == Page::Assistant && s.assistant.text.with(|v| !v.is_empty()));
    dynamic(move || {
        let t = theme();
        if let Some((owner, kind)) = s.busy.get() {
            if owner == page {
                return activity(s, kind);
            }
        }
        let tab = s.tab.get().min(panels::tabs(page).len() - 1);
        if filled.get() {
            let doc = s.document(page).text;
            return view()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(icon(page, t.muted, 18.))
                .child(
                    text(move || {
                        doc.with(|v| {
                            format!("{} 字", v.chars().filter(|c| !c.is_whitespace()).count())
                        })
                    })
                    .font_family(FONT)
                    .text_size(px(13.))
                    .text_color(rgb(t.muted)),
                );
        }
        if editing.get() {
            return view()
                .items_center()
                .child(icon(page, t.accent, 24.))
                .child(line(panels::tabs(page)[tab], 13., t.muted));
        }
        if page == Page::Assistant {
            return example(s, tab);
        }
        let clock = timeline(s, 6800., 48.);
        let file = tab == 0;
        view()
            .flex_col()
            .items_center()
            .gap(px(16.))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(20.))
                    .child(icon(
                        if file {
                            Page::Transcript
                        } else {
                            Page::Dictation
                        },
                        t.accent,
                        24.,
                    ))
                    .child(wave(clock, false))
                    .child(view().flex_col().gap(px(5.)).children(
                        [46., 36., 42.].into_iter().enumerate().map(|(i, w)| {
                            let start = 4. + i as f32 * 16.;
                            view()
                                .w(px(w))
                                .h(px(3.))
                                .rounded_full()
                                .bg(rgb(t.track))
                                .bind_opacity(&clock.interpolate(
                                    &[0., start, start + 10., 90., 100.],
                                    &[0.24, 0.24, 1., 1., 0.24],
                                ))
                        }),
                    )),
            )
            .child(line(
                if file {
                    "选择音视频文件，转写成文字"
                } else {
                    "录制会议，同步生成文字"
                },
                13.,
                t.muted,
            ))
    })
}
