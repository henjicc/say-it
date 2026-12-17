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
        &[6., 12., 16., 10., 5.]
    } else {
        &[6., 10., 14., 8., 18., 12., 22., 16., 10., 20., 12., 8., 4.]
    };
    view()
        .flex_row()
        .gap(px(if small { 2. } else { 4. }))
        .items_center()
        .justify_center()
        .children(bars.iter().enumerate().map(|(i, h)| {
            let (period, offset) = if small {
                (32., 0.)
            } else if (i + 1) % 3 == 0 {
                (27.5, 7.5)
            } else if (i + 1) % 2 == 0 {
                (17.5, 3.75)
            } else {
                (22.5, 0.)
            };
            let phase = clock.add(offset).modulo(period);
            let y = phase.interpolate(
                &[0., period * 0.25, period * 0.5, period * 0.75, period],
                &[0.30, 0.65, 1., 0.65, 0.30],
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
    let processing = envelope(clock, 55., 66.);
    view()
        .relative()
        .items_center()
        .justify_center()
        .w(px(96.))
        .h(px(32.))
        .bind_opacity(&envelope(clock, 15., 67.))
        .bind_translate_y(&clock.interpolate(
            &[0., 15., 19., 63., 67., 100.],
            &[10., 10., 0., 0., 10., 10.],
        ))
        .child(
            view()
                .absolute()
                .inset(px(0.))
                .rounded_full()
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.edge))
                .bind_transform(
                    TransformKind::ScaleX,
                    &clock.interpolate(&[0., 55., 59., 100.], &[1., 1., 0.875, 0.875]),
                ),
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
fn steps(
    clock: AnimatedValue,
    labels: [&str; 3],
    tab: usize,
    compact: bool,
    current: Option<usize>,
) -> View {
    let t = theme();
    let (first, second) = match tab {
        1 => (12., 53.),
        2 => (20., 53.),
        _ => (16., 64.),
    };
    view()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(if compact { 16. } else { 24. }))
        .children(labels.into_iter().enumerate().map(|(i, label)| {
            let step = clock.interpolate(
                &[0., first, first + 1., second, second + 1., 99., 100.],
                &match i {
                    0 => [1., 1., 0., 0., 0., 0., 1.],
                    1 => [0., 0., 1., 1., 0., 0., 0.],
                    _ => [0., 0., 0., 0., 1., 1., 0.],
                },
            );
            let done = current.is_some_and(|index| i < index);
            let color = |a, b| step.interpolate_colors(&[0., 1.], &[rgb(a), rgb(b)]);
            view()
                .flex_row()
                .gap(px(6.))
                .items_center()
                .child(
                    view()
                        .rounded_full()
                        .w(px(18.))
                        .h(px(18.))
                        .items_center()
                        .justify_center()
                        .when(done, |v| {
                            v.bg(rgba((t.success << 8) | 46))
                                .child(glyph(CHECK, t.success, 12.))
                        })
                        .when(!done, |v| {
                            v.bind_background(&color(t.line, accent())).child(
                                line((i + 1).to_string(), 11., t.muted)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bind_color(&color(t.faint, 0xffffff)),
                            )
                        }),
                )
                .child(
                    line(label, if compact { 12. } else { 13. }, t.muted)
                        .bind_color(&color(if done { t.muted } else { t.faint }, t.fg)),
                )
        }))
}

fn orb(clock: AnimatedValue) -> View {
    let speaking = envelope(clock, 20., 50.);
    let tap = clock.interpolate(
        &[0., 17., 20., 23., 45., 48., 51., 100.],
        &[1., 1., 0.88, 1., 1., 0.88, 1., 1.],
    );
    view()
        .relative()
        .w(px(40.))
        .h(px(40.))
        .rounded_full()
        .bind_background(
            &speaking.interpolate_colors(&[0., 1.], &[rgb(theme().strong), rgb(accent())]),
        )
        .items_center()
        .justify_center()
        .bind_scale(&tap)
        .child(view().bind_opacity(&speaking.mul(-1.).add(1.)).child(icon(
            Page::Dictation,
            theme().fg,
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

fn shortcut(s: Studio, clock: AnimatedValue, live: bool) -> View {
    let t = theme();
    let pressed = if !live && s.page.get() != Page::Assistant && shortcuts::hold(s) {
        clock.interpolate(&[0., 8., 10., 54., 56., 100.], &[0., 0., 1., 1., 0., 0.])
    } else if live {
        clock.interpolate(&[0., 49., 50., 51., 100.], &[0., 0., 1., 0., 0.])
    } else {
        clock.interpolate(
            &[0., 8., 10., 12., 13., 52., 54., 56., 57., 100.],
            &[0., 0., 1., 1., 0., 0., 1., 1., 0., 0.],
        )
    };
    view()
        .absolute()
        .top(px(121.))
        .left(px(20.))
        .h(px(28.))
        .px(px(10.))
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_b(px(2.5))
        .border_color(rgb(t.edge))
        .bind_translate_y(&pressed.mul(2.))
        .bind_background(&pressed.interpolate_colors(&[0., 1.], &[rgb(t.strong), rgb(accent())]))
        .child(
            line(
                if s.page.get() == Page::Assistant {
                    shortcuts::assistant_label(s, s.tab.get())
                        .unwrap_or_else(|| "快捷键".to_owned())
                } else {
                    shortcuts::key_label(s)
                },
                12.,
                t.fg,
            )
            .max_w(px(130.))
            .truncate()
            .bind_color(&pressed.interpolate_colors(&[0., 1.], &[rgb(t.fg), rgb(0xffffff)])),
        )
}

fn bubble(s: Studio) -> View {
    let t = theme();
    action("点这里试说一句", move || s.trying.set(true))
        .absolute()
        .left(px(14.))
        .top(px(-32.))
        .h(px(24.))
        .px(px(11.))
        .rounded_full()
        .border_1()
        .border_color(rgb(t.soft_border))
        .bg(rgb(t.overlay))
        .shadow_2xs()
        .hover(move |v| {
            v.border_color(rgb(t.accent))
                .translate_y(px(-1.))
                .bg(rgb(t.overlay))
        })
        .child(line("点这里试说一句", 11.5, t.accent).font_weight(FontWeight::MEDIUM))
        .child(
            view()
                .absolute()
                .bottom(px(-4.))
                .left(px(22.))
                .w(px(7.))
                .h(px(7.))
                .rotate(deg(45.))
                .border_b_1()
                .border_r_1()
                .border_color(rgb(t.soft_border))
                .bg(rgb(t.overlay)),
        )
}

fn demo_field(s: Studio, tab: usize, live: bool) -> View {
    let t = theme();
    let polish = tab == 1;
    view()
        .absolute()
        .left(px(if polish { 10. } else { 20. }))
        .top(px([14., 54., 58.][tab]))
        .w(px(if polish { 420. } else { 400. }))
        .h(px(if polish { 52. } else { 42. }))
        .px(px(if polish { 16. } else { 3. }))
        .pl(px(if polish { 16. } else { 14. }))
        .flex_row()
        .items_center()
        .gap(px(10.))
        .bg(rgb(t.surface))
        .rounded(px(7.))
        .border_1()
        .border_color(rgb(t.edge))
        .transition_colors()
        .duration(duration(150.))
        .when(
            !live && s.page.get() != Page::Assistant && s.layout.get() != Layout::Pro,
            |v| {
                v.cursor_pointer()
                    .label("现场试说")
                    .on_press(move || s.trying.set(true))
                    .hover(move |v| {
                        v.border_color(rgb(t.accent))
                            .outline(px(2.))
                            .outline_color(rgb(t.soft))
                    })
                    .child(bubble(s))
            },
        )
        .when(live, |v| {
            v.border_color(rgb(t.accent))
                .outline(px(3.))
                .outline_color(rgb(t.soft))
        })
}

fn send(ready: AnimatedNode) -> View {
    let t = theme();
    view()
        .relative()
        .w(px(34.))
        .h(px(34.))
        .rounded(px(4.))
        .items_center()
        .justify_center()
        .bind_background(&ready.interpolate_colors(&[0., 1.], &[rgb(t.strong), rgb(accent())]))
        .child(
            view()
                .bind_opacity(&ready.mul(-1.).add(1.))
                .child(glyph(SEND, t.faint, 15.)),
        )
        .child(
            view()
                .absolute()
                .inset(px(0.))
                .items_center()
                .justify_center()
                .bind_opacity(&ready)
                .child(glyph(SEND, 0xffffff, 15.)),
        )
}

fn spoken(s: Studio, clock: AnimatedValue, tab: usize) -> View {
    let t = theme();
    let ball = tab == 2;
    let end = if ball { 54. } else { 66. };
    let delivered = clock.interpolate(&[0., end - 0.1, end, 100.], &[0., 0., 1., 1.]);
    let blink = clock
        .modulo(if ball { 20. } else { 12.5 })
        .interpolate(&[0., 5., 6., 11., 12.5], &[1., 1., 0., 0., 1.]);
    let show = envelope(clock, 19., 59.);
    view()
        .w_full()
        .h_full()
        .child(
            demo_field(s, tab, false)
                .child(
                    view()
                        .flex_1()
                        .relative()
                        .justify_center()
                        .child(line(PHRASE, 13., t.fg).bind_opacity(&delivered))
                        .child(
                            view()
                                .absolute()
                                .left(px(1.))
                                .w(px(2.))
                                .h(px(15.))
                                .bg(rgb(accent()))
                                .bind_opacity(&blink)
                                .bind_translate_x(&delivered.mul(156.)),
                        ),
                )
                .child(send(delivered)),
        )
        .when(!ball, |v| {
            v.child(shortcut(s, clock, false))
                .child(
                    view()
                        .absolute()
                        .top(px(72.))
                        .w_full()
                        .items_center()
                        .child(
                            view()
                                .h(px(32.))
                                .px(px(12.))
                                .justify_center()
                                .bg(rgb(t.overlay))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(t.edge))
                                .bind_opacity(&show)
                                .bind_translate_y(&show.mul(-10.).add(10.))
                                .child(words(clock, PHRASE, 22., 46., t.fg, 13.5)),
                        ),
                )
                .child(
                    view()
                        .absolute()
                        .top(px(118.))
                        .w_full()
                        .items_center()
                        .child(capsule(clock)),
                )
        })
        .when(ball, |v| {
            v.child(
                orb(clock)
                    .absolute()
                    .left(px(230.))
                    .top(px(60.))
                    .pointer_events(PointerEvents::None),
            )
        })
}

// 每段文字的位置只由前面已删去或替换的字宽决定，动画期间不触发布局重排。
fn polished(s: Studio, clock: AnimatedValue) -> View {
    let t = theme();
    let mut x = 0.;
    let mut shift = clock.mul(0.);
    let mut spans = Vec::new();
    for (old, new, start) in [
        ("嗯那个，", "", 13.),
        ("我们明天下午", "", 0.),
        ("呃大概", "", 22.),
        ("三点", "", 0.),
        ("左右开个会吧", "开会", 31.),
        ("，你看", "", 0.),
        ("行不行啊", "可以吗？", 41.),
    ] {
        let width = old.chars().count() as f32 * 13.;
        let mut block = view()
            .absolute()
            .left(px(x))
            .bind_translate_x(&shift)
            .child(line(old, 13., t.fg));
        if start > 0. {
            let strike = clock.interpolate(&[0., start, start + 4., 100.], &[0., 0., 1., 1.]);
            let gone = clock.interpolate(&[0., start + 4., start + 9., 100.], &[0., 0., 1., 1.]);
            block = block.bind_opacity(&gone.mul(-1.).add(1.)).child(
                view()
                    .absolute()
                    .top(relative(0.5))
                    .h(px(1.))
                    .w_full()
                    .bg(rgb(t.faint))
                    .bind_opacity(&strike),
            );
            let show = clock.interpolate(&[0., start + 8., start + 13., 100.], &[0., 0., 1., 1.]);
            if !new.is_empty() {
                spans.push(
                    view()
                        .absolute()
                        .left(px(x))
                        .bind_translate_x(&shift)
                        .bind_opacity(&show)
                        .child(line(new, 13., t.fg).bind_color(&clock.interpolate_colors(
                            &[0., start + 13., start + 27., 100.],
                            &[rgb(t.accent), rgb(t.accent), rgb(t.fg), rgb(t.fg)],
                        ))),
                );
            }
            shift = shift
                .add(&gone.mul(-width))
                .add(&show.mul(new.chars().count() as f32 * 13.));
        }
        x += width;
        spans.push(block);
    }
    demo_field(s, 1, false).child(
        view()
            .relative()
            .flex_1()
            .h(px(20.))
            .overflow_hidden()
            .bind_opacity(&clock.interpolate(&[0., 4., 91., 97., 100.], &[0., 1., 1., 0., 0.]))
            .children(spans),
    )
}

fn live_capsule(s: Studio) -> View {
    let t = theme();
    let processing = s.busy.get() == Some((Page::Dictation, Activity::Processing));
    let shell = view().absolute().top(px(118.)).items_center().w_full();
    let capsule = view()
        .h(px(32.))
        .rounded_full()
        .border_1()
        .border_color(rgb(t.edge))
        .bg(rgb(t.surface))
        .items_center()
        .justify_center();
    if processing {
        let clock = timeline(s, 1200., 45.);
        return shell.child(
            capsule
                .w(px(84.))
                .flex_row()
                .gap(px(5.))
                .children((0..7).map(|i| {
                    let phase = clock.add(100. - 10. * i as f32).modulo(100.);
                    view()
                        .w(px(3.))
                        .h(px(3.))
                        .rounded_full()
                        .bg(rgb(t.fg))
                        .bind_opacity(&phase.interpolate(&[0., 30., 100.], &[0.25, 1., 0.25]))
                })),
        );
    }
    // 引擎每 80ms 发一次峰值，两次取样对应滚动条的一格。
    let tick = computed(move || s.elapsed.get() / 160);
    let levels = computed(move || {
        tick.get();
        s.peaks.with_untracked(|peaks| {
            let mut prev = 0.;
            std::array::from_fn::<_, 15, _>(|i| {
                let j = i * 2 + 2;
                let level = |v: f32| (v / 0.25).min(1.).powf(0.8);
                let current = (level(peaks[j]) + level(peaks[j + 1])) * 0.5;
                prev = prev * 0.35 + current * 0.65;
                prev
            })
        })
    });
    let shift = timeline(s, 160., 0.);
    shell.child(
        capsule.w(px(96.)).child(
            view()
                .w(px(80.))
                .h_full()
                .justify_center()
                .overflow_hidden()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(4.))
                        .bind_translate_x(&shift.mul(-0.06))
                        .children((0..15).map(|i| {
                            view()
                                .flex_none()
                                .w(px(2.))
                                .rounded_full()
                                .bg(rgb(t.fg))
                                .opacity((0.48 + 0.13 * i as f32).min(1.))
                                .h(move || Length::from(px(2. + 20. * levels.get()[i])))
                        })),
                ),
        ),
    )
}
fn live_scene(s: Studio, tab: usize, clock: AnimatedValue) -> View {
    let t = theme();
    let busy = move || s.busy.get().is_some_and(|v| v.0 == Page::Dictation);
    let text = s.draft.text;
    let prompt = shortcuts::prompt(s);
    let hint = match tab {
        1 => format!("{prompt}，带口头语随口说一句试试润色…"),
        2 => "点桌面悬浮球开始说话…".to_owned(),
        _ => format!("{prompt}，直接开始说话…"),
    };
    let exit = move || {
        if !busy() {
            s.trying.set(false)
        }
    };
    on_key_with(
        "escape",
        KeyOptions {
            when: nsh_core::keymap::When::Always,
            ..Default::default()
        },
        move |_| exit(),
    );
    view()
        .w_full()
        .h_full()
        .child(
            demo_field(s, tab, true)
                .child(
                    nsh_core::element::input()
                        .flex_1()
                        .min_w(px(0.))
                        .h_full()
                        .font_family(FONT)
                        .text_size(px(13.))
                        .text_color(rgb(t.fg))
                        .label("现场试说")
                        .placeholder(hint)
                        .auto_focus(!s.preview)
                        .value(move || text.get())
                        .on_change(move |value: &str| text.set(value.into()))
                        .readonly(busy)
                        .on_blur(exit),
                )
                .when(tab != 1, |v| {
                    v.child(dynamic(move || {
                        let ready = !text.with(String::is_empty);
                        view()
                            .w(px(34.))
                            .h(px(34.))
                            .rounded(px(4.))
                            .items_center()
                            .justify_center()
                            .bg(rgb(if ready { accent() } else { t.strong }))
                            .child(glyph(SEND, if ready { 0xffffff } else { t.faint }, 15.))
                    }))
                }),
        )
        .when(tab != 2, |v| v.child(shortcut(s, clock, true)))
        .child(when(busy, move || dynamic(move || live_capsule(s))))
        .child(when(
            move || tab == 0 && busy() && s.partial.with(|v| !v.is_empty()),
            move || {
                view()
                    .absolute()
                    .top(px(72.))
                    .items_center()
                    .w_full()
                    .child({
                        let phase =
                            animated_value(if s.preview || reduce_motion() { 1. } else { 0. });
                        let _ =
                            phase.timing(1., duration(180.), Easing::Bezier(0.22, 1., 0.36, 1.));
                        view()
                            .max_w(px(380.))
                            .px(px(12.))
                            .h(px(32.))
                            .justify_center()
                            .border_1()
                            .border_color(rgb(t.edge))
                            .rounded(px(6.))
                            .bg(rgb(t.overlay))
                            .bind_opacity(&phase)
                            .bind_translate_y(&phase.mul(-4.).add(4.))
                            .child(
                                nsh_core::element::text(move || s.partial.get())
                                    .font_family(FONT)
                                    .text_size(px(13.5))
                                    .text_color(rgb(t.fg))
                                    .truncate(),
                            )
                    })
            },
        ))
}

pub fn scene(s: Studio) -> AnyElement {
    let layout = signal((1., 44.));
    let pro = s.layout.get_untracked() == Layout::Pro;
    let last = stored(s.tab.get_untracked());
    let filled = computed(move || s.draft.text.with(|v| !v.trim().is_empty()));
    view()
        .w_full()
        .h(px(if pro { 214. } else { 292. }))
        .items_center()
        .relative()
        .on_layout(move |b: &Bounds<Points>| {
            let w = b.size.width.0;
            layout.set(if pro {
                ((w / 440.).min(1.), 16.)
            } else if w > 580. {
                (1.25, 32.)
            } else if w > 510. {
                (1.12, 38.)
            } else if w > 450. {
                (1., 44.)
            } else if w > 390. {
                (0.86, 50.)
            } else {
                (0.74, 56.)
            });
        })
        .child(dynamic(move || {
            let tab = s.tab.get().min(2);
            let live = s.trying.get() || matches!(s.busy.get(), Some((Page::Dictation, _)));
            let clock = if live {
                let clock = animated_value(0.);
                effect(move || {
                    clock.set(
                        if matches!(s.busy.get(), Some((Page::Dictation, Activity::Processing))) {
                            52.
                        } else if matches!(s.busy.get(), Some((Page::Dictation, _))) {
                            50.
                        } else if filled.get() {
                            80.
                        } else {
                            0.
                        },
                    )
                });
                clock
            } else {
                timeline(s, [8000., 6500., 5000.][tab], [50., 82., 37.][tab])
            };
            let field = if live {
                live_scene(s, tab, clock)
            } else if tab == 1 {
                polished(s, clock)
            } else {
                spoken(s, clock, tab)
            };
            let first = shortcuts::prompt(s);
            let end = if shortcuts::hold(s) {
                "说话，松开结束"
            } else {
                "说话，再按一下结束"
            };
            let labels = match tab {
                1 if live => [first.as_str(), end, "润色后的文字出现在框内"],
                1 => ["口语原话", "删掉口头语、改写措辞", "整理好的文字"],
                2 => ["点悬浮球", "说话，再点一下", "文字出现在输入框"],
                _ => [first.as_str(), end, "文字出现在输入框"],
            };
            let labels = labels.map(str::to_owned);
            let (scale, y) = layout.get();
            let content = view()
                .w_full()
                .h_full()
                .items_center()
                .child(
                    view()
                        .absolute()
                        .top(px(y))
                        .w(px(440.))
                        .h(px(160.))
                        .scale(scale)
                        .transform_origin(nsh_core::TransformOrigin {
                            y: px(0.).into(),
                            ..Default::default()
                        })
                        .child(field),
                )
                .child(
                    view()
                        .child(dynamic(move || {
                            let current = if live {
                                Some(if s.busy.get().is_some_and(|v| v.0 == Page::Dictation) {
                                    1
                                } else if filled.get() {
                                    2
                                } else {
                                    0
                                })
                            } else {
                                None
                            };
                            steps(
                                clock,
                                labels.each_ref().map(String::as_str),
                                tab,
                                scale <= 1.,
                                current,
                            )
                        }))
                        .absolute()
                        .bottom(px(12.))
                        .flex_none()
                        .scale(if scale < 1. { scale } else { 1. }),
                );
            let previous = last.replace(tab);
            if tab == previous {
                content
            } else {
                entrance(content, if tab > previous { 16. } else { -16. })
            }
        }))
        .into_element()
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

const SCRIPT: [&str; 4] = [
    "嗨，很高兴认识你，这是实时字幕的预览效果。",
    "你可以在这里调整字体、颜色、位置和动画，所见即所得。",
    "开启字幕翻译后，识别到的内容会实时翻译成你选择的语言。",
    "调整满意后，点击开始字幕就可以正式使用啦。",
];

pub fn subtitle_sample(s: Studio) -> Signal<String> {
    let sample = signal(String::new());
    let rules = s.prefs.with(|p| p.subtitle_rules());
    let lines = s.prefs.with(|p| {
        if p.style.scroll == 1 {
            p.style.lines as usize
        } else {
            1
        }
    });
    let spans = SCRIPT.map(|line| line.chars().count() as u64 * 60 + 900);
    let cycle = spans.iter().sum::<u64>() + 2100;
    let update = move |elapsed: u64| {
        let mut ms = elapsed % cycle;
        let mut index = 0;
        while index + 1 < SCRIPT.len() && ms >= spans[index] {
            ms -= spans[index];
            index += 1
        }
        let sentence = SCRIPT[index];
        let current = sentence
            .chars()
            .take(1 + (ms / 60) as usize)
            .collect::<String>();
        let partial = current != sentence;
        let current = SCRIPT[index.saturating_sub(lines - 1)..index]
            .iter()
            .copied()
            .chain(std::iter::once(current.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        match application::caption_text(&current, &rules, partial) {
            Ok(text) => sample.set(text),
            Err(message) => s.message.set(message),
        }
    };
    #[cfg(windows)]
    if s.preview
        && let Some(frame) = screenshot::frame()
    {
        update((cycle as f32 * frame / 100.) as u64);
        return sample;
    }
    effect(move || {
        if reduce_motion() {
            update(spans[0] - 1);
            return;
        }
        if !s.preview
            && (lifecycle() == Lifecycle::Background
                || desk::window_state().is_some_and(|w| !w.visible))
        {
            return;
        }
        let start = std::time::Instant::now();
        let tick = update.clone();
        tick(0);
        set_interval(std::time::Duration::from_millis(60), move || {
            tick(start.elapsed().as_millis() as u64)
        });
    });
    sample
}

pub struct CaptionFrame {
    pub width: f32,
    pub height: f32,
    pub top: f32,
    font_size: f32,
    lines: i32,
}

impl CaptionFrame {
    pub fn new(style: &application::CaptionStyle, screen_width: f32, screen_height: f32) -> Self {
        let font_size = (screen_height * style.size as f32 / 1000.).round();
        let lines = if style.scroll == 1 { style.lines } else { 1 };
        let width = (screen_width * style.width as f32 / 100.).round();
        let height = (font_size * 1.38 * lines as f32 + 28.).ceil();
        let room = (screen_height - height).max(0.);
        let offset = screen_height * style.offset as f32 / 200.;
        let top = match style.position {
            0 => room - offset,
            1 => room / 2. + offset,
            _ => offset,
        }
        .clamp(0., room)
        .round();
        Self {
            width,
            height,
            top,
            font_size,
            lines,
        }
    }

    pub fn surface(&self, s: Studio, phrase: Signal<String>) -> View {
        let style = s.prefs.with(|p| p.style.clone());
        let family = picker::FONTS[style.font];
        let size = self.font_size;
        let font = format!("600 {size}px {family}");
        let ink = style.ink;
        let back = (style.back << 8) | ((style.opacity * 255 + 50) / 100) as u32;
        let width = self.width;
        let count = self.lines as f32;
        view()
            .w(px(width))
            .h(px(self.height))
            .bg(rgba(back))
            .rounded(px(style.radius as f32))
            .justify_center()
            .px(px(22.))
            .overflow_hidden()
            .child(caption_motion(
                s,
                phrase,
                view().overflow_hidden().justify_end().child(
                    text(move || phrase.get())
                        .flex_none()
                        .when(count > 1., |v| v.w_full().text_center())
                        .when(count == 1., |v| {
                            v.w(move || {
                                Length::from(px(measure_text(
                                    &format!("600 {size}px {family}"),
                                    &phrase.get(),
                                )
                                .0
                                .ceil()
                                    + 2.))
                            })
                        })
                        .font_family(family)
                        .text_size(px(size))
                        .line_height(nsh_core::LineHeight::Multiple(1.38))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(ink))
                        .translate_x(move || {
                            let gap = width - 44. - measure_text(&font, &phrase.get()).0;
                            px(if count > 1. {
                                0.
                            } else if gap < 0. {
                                gap
                            } else {
                                gap * 0.5
                            })
                        }),
                ),
            ))
    }
}

pub fn caption_motion(s: Studio, phrase: Signal<String>, v: View) -> View {
    let style = s.prefs.with(|p| p.style.clone());
    if reduce_motion() || !(style.motion || style.fade) {
        return v;
    }
    let alpha = animated_value(1.);
    let shift = animated_value(0.);
    let prev = stored(String::new());
    effect(move || {
        let next = phrase.get();
        let old = prev.replace(next.clone());
        if next.starts_with(&old) && !old.is_empty() {
            return;
        }
        if style.motion {
            shift.set(8.);
            let _ = shift.timing(
                0.,
                style.motion_ms as f32,
                Easing::Bezier(0.22, 1., 0.36, 1.),
            );
        }
        if style.fade {
            alpha.set(0.);
            let _ = alpha.timing(1., style.fade_ms as f32, Easing::Linear);
        }
    });
    v.bind_translate_y(&shift).bind_opacity(&alpha)
}
pub fn subtitles(s: Studio) -> View {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let monitor = desk::window_state()
        .and_then(|w| w.display)
        .and_then(desk::display)
        .map(|monitor| monitor.bounds.size)
        .unwrap_or_else(|| nsh_core::geometry::size(px(1920.), px(1080.)));
    let ratio = monitor.width.0 / monitor.height.0;
    let frame = s
        .prefs
        .with(|p| CaptionFrame::new(&p.style, monitor.width.0, monitor.height.0));
    let scale = signal(0.35);
    let running = s.busy.get() == Some((Page::Captions, Activity::Mic));
    let floating = s.floating.get();
    let backdrop = include_bytes!("../../ui/public/subtitle-preview-backdrop.webp");
    let src = format!("data:image/webp;base64,{}", STANDARD.encode(backdrop));
    let stage = view()
        .relative()
        .w_full()
        .max_w(px(640f32.min((window().height.0 * 0.68).min(420.) * ratio)))
        .aspect_ratio(ratio)
        .rounded(px(10.))
        .bg(rgb(0x0f172a))
        .overflow_hidden()
        .shadow_sm()
        .on_layout(move |b: &Bounds<Points>| scale.set(b.size.width.0 / monitor.width.0))
        .child(image(src).absolute().inset(px(0.)).w_full().h_full())
        .when(running, |v| {
            v.child(
                view()
                    .absolute()
                    .top(px(12.))
                    .left(px(14.))
                    .bg(rgba(0x00000099))
                    .rounded_full()
                    .px(px(10.))
                    .py(px(2.))
                    .flex_row()
                    .gap(px(6.))
                    .items_center()
                    .child(view().w(px(6.)).h(px(6.)).rounded_full().bg(rgb(RED)))
                    .child(line("字幕运行中", 11., 0xffffff)),
            )
        })
        .when(floating, |v| {
            v.child(
                view()
                    .absolute()
                    .inset(px(0.))
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x00000052))
                    .px(px(24.))
                    .child(
                        view()
                            .max_w(px(340.))
                            .bg(rgba(0x000000ad))
                            .border_1()
                            .border_color(rgba(0xffffff26))
                            .rounded(px(8.))
                            .items_center()
                            .gap(px(8.))
                            .px(px(20.))
                            .py(px(16.))
                            .child(glyph("M2 3H22V17H2ZM12 17V21M8 21H16", 0xffffff, 20.))
                            .child(
                                line(
                                    if running {
                                        "实时字幕已在桌面窗口运行"
                                    } else {
                                        "真实字幕窗口已在桌面打开"
                                    },
                                    13.5,
                                    0xffffff,
                                )
                                .text_center(),
                            )
                            .child(
                                line(
                                    "请直接查看你的桌面窗口，左侧调整样式会实时同步。",
                                    12.,
                                    0xdddddd,
                                )
                                .text_center(),
                            ),
                    ),
            )
        })
        .when(!floating, |v| {
            let phrase = if running {
                s.live_caption
            } else {
                subtitle_sample(s)
            };
            let top = frame.top;
            v.child(
                view().absolute().inset(px(0.)).items_center().child(
                    frame
                        .surface(s, phrase)
                        .flex_none()
                        .mt(move || Length::from(px(top * scale.get())))
                        .scale(move || scale.get())
                        .transform_origin(nsh_core::TransformOrigin {
                            y: px(0.).into(),
                            ..Default::default()
                        }),
                ),
            )
        });
    view()
        .items_center()
        .justify_center()
        .gap(px(14.))
        .child(stage)
        .child(
            segments(
                &["快速预览", "真实预览"],
                move || s.floating.get() as usize,
                move |i| s.floating.set(i == 1),
            )
            .w(px(164.)),
        )
}

pub fn assistant(s: Studio, id: usize) -> View {
    let t = theme();
    let clock = timeline(s, 8000., 85.);
    let say = ["明天下午把方案发你", "改得正式一点", "这段代码在做什么？"][id];
    let labels = match id {
        1 => ["粘贴原文，开始录音", "说出要求，结束录音", "应用修改"],
        2 => ["开始录音", "说出问题，结束录音", "提交问题，查看回答"],
        _ => ["开始录音", "说话，结束录音", "开始翻译，查看译文"],
    };
    let done = clock.interpolate(&[0., 65.9, 66., 100.], &[0., 0., 1., 1.]);
    let sound = envelope(clock, 19., 59.);
    let answer = clock.interpolate(&[0., 63., 65., 67., 100.], &[0., 0., 0.88, 1., 1.]);
    let pro = s.layout.get_untracked() == Layout::Pro;
    let scale = signal(1.);
    let field = if id == 2 {
        view()
            .child(
                view()
                    .absolute()
                    .top(px(6.))
                    .left(px(20.))
                    .w(px(240.))
                    .h(px(62.))
                    .p(px(12.))
                    .gap(px(10.))
                    .rounded(px(6.))
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.line))
                    .children([150., 170., 90.].into_iter().enumerate().map(|(i, w)| {
                        view()
                            .ml(px(if i > 0 { 16. } else { 0. }))
                            .w(px(w))
                            .h(px(6.))
                            .bg(rgb(t.line))
                            .rounded_full()
                    })),
            )
            .child(
                view()
                    .absolute()
                    .top(px(10.))
                    .left(px(244.))
                    .w(px(176.))
                    .px(px(12.))
                    .py(px(8.))
                    .gap(px(2.))
                    .rounded(px(8.))
                    .bg(rgb(t.overlay))
                    .border_1()
                    .border_color(rgb(t.edge))
                    .shadow(menu_shadow())
                    .bind_opacity(&answer)
                    .bind_translate_y(&answer.mul(-10.).add(10.))
                    .child(line("回答", 12., t.subtle))
                    .child(words(
                        clock,
                        "按行读取配置，跳过空行。",
                        68.,
                        82.,
                        t.fg,
                        12.,
                    )),
            )
    } else {
        let content = if id == 1 {
            let selected = clock.interpolate(&[0., 2., 5., 10., 100.], &[0., 0., 0.91, 1., 1.]);
            view()
                .flex_1()
                .justify_center()
                .relative()
                .child(
                    view()
                        .items_start()
                        .bind_opacity(&done.mul(-1.).add(1.))
                        .child(
                            view()
                                .absolute()
                                .w(px(182.))
                                .h(px(20.))
                                .rounded(px(3.))
                                .bg(rgba((t.accent << 8) | 89))
                                .transform_origin(nsh_core::TransformOrigin {
                                    x: px(0.).into(),
                                    ..Default::default()
                                })
                                .bind_transform(TransformKind::ScaleX, &selected),
                        )
                        .child(line("这个方案我觉得还行吧，你看看", 13., t.fg)),
                )
                .child(
                    view()
                        .absolute()
                        .child(line("该方案整体可行，请您审阅。", 13., t.fg))
                        .bind_opacity(&done),
                )
        } else {
            view().flex_1().child(
                line("I'll send you the proposal tomorrow afternoon.", 13., t.fg)
                    .bind_opacity(&done),
            )
        };
        demo_field(s, 0, false).child(content).child(send(done))
    };
    view()
        .w_full()
        .h(px(if pro { 206. } else { 292. }))
        .items_center()
        .justify_center()
        .on_layout(move |b: &Bounds<Points>| {
            scale.set((b.size.width.0 / 460.).min(if pro { 1. } else { 1.25 }))
        })
        .child(
            view()
                .w(px(440.))
                .h(px(160.))
                .relative()
                .scale(move || scale.get())
                .child(field)
                .child(shortcut(s, clock, false))
                .child(
                    view()
                        .absolute()
                        .top(px(72.))
                        .w_full()
                        .items_center()
                        .child(
                            view()
                                .h(px(32.))
                                .justify_center()
                                .px(px(12.))
                                .bg(rgb(t.overlay))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(t.edge))
                                .bind_opacity(&sound)
                                .bind_translate_y(&sound.mul(-10.).add(10.))
                                .child(words(clock, say, 22., 46., t.fg, 13.5)),
                        ),
                )
                .child(
                    view()
                        .absolute()
                        .top(px(118.))
                        .w_full()
                        .items_center()
                        .child(capsule(clock)),
                ),
        )
        .child(
            view()
                .absolute()
                .bottom(px(4.))
                .w(px(540.))
                .scale(move || scale.get().min(1.) * 0.88)
                .child(steps(clock, labels, 0, true, None)),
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
        view()
    })
}

pub fn weave(s: Studio, label: &'static str) -> View {
    let t = theme();
    let clock = timeline(s, 2500., 55.);
    let bars = [
        8., 18., 12., 24., 15., 28., 12., 20., 26., 14., 22., 10., 16., 24., 12., 19., 14., 9.,
    ];
    let waveform = view()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(4.))
        .h(px(32.))
        .children(bars.into_iter().enumerate().map(|(i, height)| {
            view()
                .rounded_full()
                .w(px(2.5))
                .h(px(height))
                .bg(rgb(if i % 4 == 1 || i % 5 == 3 {
                    t.accent
                } else {
                    t.edge
                }))
                .opacity(if i % 4 == 1 || i % 5 == 3 { 0.7 } else { 1. })
        }));
    let blocks = view().flex_row().gap(px(6.)).px(px(2.)).children(
        [4., 5., 3.].into_iter().enumerate().map(|(i, n)| {
            let progress = clock.add(100. - i as f32 * 16.8).modulo(100.);
            let times = [0., 6., 12., 20., 78., 85., 100.];
            view()
                .w(px(n * 266. / 12. - 6.))
                .h(px(18.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(t.soft_border))
                .bg(rgb(t.soft))
                .transform_origin(nsh_core::TransformOrigin {
                    x: px(0.).into(),
                    ..Default::default()
                })
                .bind_opacity(&progress.interpolate(&times, &[0., 0.68, 0.94, 1., 1., 0.29, 0.]))
                .bind_translate_x(
                    &progress.interpolate(&times, &[-10., -3.2, -0.6, 0., 0., 4.3, 6.]),
                )
                .bind_transform(
                    TransformKind::ScaleX,
                    &progress.interpolate(&times, &[0.75, 0.92, 0.985, 1., 1., 0.965, 0.95]),
                )
        }),
    );
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(20.))
        .min_h(px(154.))
        .child(
            view()
                .relative()
                .w(px(264.))
                .gap(px(10.))
                .py(px(8.))
                .child(waveform)
                .child(blocks)
                .child(
                    view()
                        .absolute()
                        .top(px(0.))
                        .bottom(px(0.))
                        .w(px(1.5))
                        .rounded_full()
                        .bg(rgb(accent()))
                        .opacity(0.7)
                        .bind_translate_x(&clock.interpolate(&[0., 100.], &[10.56, 253.44])),
                ),
        )
        .child(line(label, 13., t.muted))
}
